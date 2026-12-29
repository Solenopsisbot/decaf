//! File ordering lives under STATE, alongside the model. An access is ordered before another
//! only through program order, a start or submission, an untimed observed completion, or the
//! task order of a JDK single-thread executor (threads.md §7.2). Which call ran first never
//! decides anything.
//!
//! [`FileOrder`] is the bookkeeping alone, with the context passed in, so its rules are tested
//! without a JVM. The `State` half reads the model and does the counting.
//!
//! Every limit below loses order or refuses, never invents an order: a clock that cannot grow
//! leaves accesses unordered, and a log that cannot grow sends worker writes back to rule E3.
use super::{ExecContextId, State, current_exec_context, off_dispatch_origin};
use horizon_native_java::{Host, MethodRef, OperandTier};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

const DISPATCH: ExecContextId = ExecContextId::Thread(0);

/// Contexts with a clock. A later one has the empty clock: ordered after nothing.
const MAX_CONTEXTS: usize = 1 << 16;
/// Clock entries ever copied, over the session. After that no clock changes.
const MAX_CLOCK_CELLS: usize = 1 << 18;
/// Logged events and path bytes. Dispatch reads may use half of each.
const MAX_EVENTS: usize = 1 << 15;
const MAX_TEXT: usize = 4 << 20;
/// Submissions remembered over all single-thread executors.
const MAX_SUBMISSIONS: usize = 1 << 14;
/// Tasks one task start may look through (only cancelled ones make it more than a few).
const MAX_PREDECESSORS: usize = 1 << 10;

/// The last published tick of each context whose accesses are ordered before the owner.
type Clock = BTreeMap<ExecContextId, u64>;

/// What a call does to the files it names (threads.md §7.2, "Effects").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileEffect {
    /// Whether the path is there, and as what.
    Exists,
    /// Contents, size or time as well.
    Read,
    /// A default input open also distinguishes ENOENT from ENOTDIR.
    Input,
    /// The names directly below the path.
    List,
    /// The names at any depth below the path.
    Walk,
    /// `Files.createDirectories` without attributes.
    Directories,
    /// A create-or-truncate open.
    Open,
    /// Contents written through an open stream.
    Bytes,
    /// `flush` of a stream that buffers nothing: no effect when it is answered.
    Flush,
    /// `close` of a stream that buffers nothing.
    Close,
    /// Any other change, at the path, above it or below it.
    Change,
}

impl FileEffect {
    fn writes(self) -> bool {
        matches!(
            self,
            Self::Directories | Self::Open | Self::Bytes | Self::Change
        )
    }
}

/// One file call as the sandbox sees it, before the model runs it.
pub(crate) struct FileUse {
    pub(crate) effect: FileEffect,
    /// Canonical.
    pub(crate) paths: Vec<String>,
    /// The marker of the stream the call is made on.
    pub(crate) stream: Option<String>,
}

/// [`State::file_prepare`]'s decision, for [`State::file_commit`].
pub(crate) struct FilePlan {
    access: FileUse,
    /// A worker write inside rule E3's exception. It still has to be answered.
    ordered: bool,
    /// The paths the model did not hold before the call.
    absent: HashSet<String>,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    context: ExecContextId,
    tick: u64,
    sequence: u64,
}

/// A listing keeps the clock it ran with, to tell later which names it was sure to show.
struct Listing {
    at: Event,
    clock: Arc<Clock>,
    creations: u64,
}

impl Listing {
    fn covers(&self, event: &Event) -> bool {
        if event.context == self.at.context {
            event.sequence < self.at.sequence
        } else {
            before(event, self.at.context, &self.clock)
        }
    }
}

/// The latest access of each kind by each context.
#[derive(Default)]
struct PathLog {
    /// Made or kept as a directory.
    ensured: Vec<Event>,
    written: Vec<Event>,
    /// Looked for while no creation was ordered before the look.
    absent: Vec<Event>,
    missing_input: Vec<Event>,
    exists: Vec<Event>,
    read: Vec<Event>,
    listed: Vec<Listing>,
    walked: Vec<Listing>,
}

impl PathLog {
    fn len(&self) -> usize {
        self.ensured.len()
            + self.written.len()
            + self.absent.len()
            + self.missing_input.len()
            + self.exists.len()
            + self.read.len()
            + self.listed.len()
            + self.walked.len()
    }
}

struct Context {
    /// Holds this context's own last published tick too. Its events carry the next one.
    clock: Arc<Clock>,
    /// Whether an event carries the next tick.
    dirty: bool,
    creations: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Conflict {
    path: String,
    other: ExecContextId,
    /// It involves a worker write the model holds, or would hold: recorded before the call,
    /// which is then counted. The others are rule E2's, recorded after the answer.
    early: bool,
}

/// Per submitting context, its submissions in order.
type Submissions = HashMap<ExecContextId, Vec<(u64, ExecContextId)>>;

#[derive(Default)]
pub(super) struct FileOrder {
    contexts: HashMap<ExecContextId, Context>,
    clock_cells: usize,
    sequence: u64,
    /// Set by the first start or submission. Every dispatch read before it is ordered before
    /// every worker.
    tracking: bool,
    /// Whether a context other than dispatch has an event.
    worker_events: bool,
    /// Created paths, with each context's first creation.
    created: BTreeMap<String, Vec<Event>>,
    changed: BTreeMap<String, Vec<Event>>,
    paths: BTreeMap<String, PathLog>,
    events: usize,
    text: usize,
    /// A dispatch read was not logged: no worker write can be proven ordered any more.
    reads_dropped: bool,
    /// Some other access was not logged.
    full: bool,
    /// `full` met a worker read, and every file is unknown.
    exhausted: bool,
    /// Output streams a worker opened under the exception to rule E3.
    streams: HashSet<String>,
    /// The tasks Mixin's selection waits for ([`State::file_awaited`]).
    awaited: HashSet<ExecContextId>,
    /// The owners of each worker with an event.
    owners: HashMap<ExecContextId, Vec<String>>,
    conflicts: HashSet<(ExecContextId, ExecContextId, String)>,
    /// Single-thread executors.
    pools: HashMap<u64, Submissions>,
    submissions: usize,
    /// The predecessors of each submitted task that has not started.
    waiting: HashMap<ExecContextId, Vec<ExecContextId>>,
}

fn before(event: &Event, context: ExecContextId, clock: &Clock) -> bool {
    event.context == context
        || clock
            .get(&event.context)
            .is_some_and(|tick| *tick >= event.tick)
}

fn parent(path: &str) -> Option<&str> {
    match path.rfind('/')? {
        0 if path.len() > 1 => Some("/"),
        0 => None,
        at => Some(&path[..at]),
    }
}

/// The paths below `path`, at any depth.
fn below<'a, T>(
    map: &'a BTreeMap<String, T>,
    path: &str,
) -> impl Iterator<Item = (&'a String, &'a T)> + use<'a, T> {
    // '0' is the character after '/'.
    let (from, to) = if path == "/" {
        ("/".to_owned(), "0".to_owned())
    } else {
        (format!("{path}/"), format!("{path}0"))
    };
    let root = path == "/";
    map.range(from..to).filter(move |(p, _)| !root || *p != "/")
}

/// `path`, everything above it and everything below it.
fn overlapping<'a, T>(map: &'a BTreeMap<String, T>, path: &str) -> Vec<(&'a String, &'a T)> {
    let mut found: Vec<_> = below(map, path).collect();
    let mut at = Some(path);
    while let Some(path) = at {
        found.extend(map.get_key_value(path));
        at = parent(path);
    }
    found
}

/// Of two overlapping paths the one above, so both orders of a conflict name the same.
fn upper<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.len() <= b.len() { a } else { b }
}

/// Record `event`, over its context's older one. Whether it is a new row.
fn latest(events: &mut Vec<Event>, event: Event) -> bool {
    match events.iter_mut().find(|e| e.context == event.context) {
        Some(old) => {
            *old = event;
            false
        }
        None => {
            events.push(event);
            true
        }
    }
}

fn row<'a, T: Default>(
    map: &'a mut BTreeMap<String, T>,
    text: &mut usize,
    path: &str,
) -> &'a mut T {
    if !map.contains_key(path) {
        *text += path.len();
        map.insert(path.to_owned(), T::default());
    }
    map.get_mut(path).expect("inserted above")
}

/// Drop `path` and everything below it. `len` counts a row's events.
fn prune<T>(
    map: &mut BTreeMap<String, T>,
    path: &str,
    len: impl Fn(&T) -> usize,
) -> (usize, usize) {
    let mut gone: Vec<String> = below(map, path).map(|(p, _)| p.clone()).collect();
    gone.push(path.to_owned());
    let (mut events, mut text) = (0, 0);
    for path in gone {
        if let Some(row) = map.remove(&path) {
            events += len(&row);
            text += path.len();
        }
    }
    (events, text)
}

impl FileOrder {
    fn clock(&self, id: ExecContextId) -> Arc<Clock> {
        self.contexts
            .get(&id)
            .map(|context| Arc::clone(&context.clock))
            .unwrap_or_default()
    }

    fn context(&mut self, id: ExecContextId) -> Option<&mut Context> {
        if !self.contexts.contains_key(&id) && self.contexts.len() >= MAX_CONTEXTS {
            return None;
        }
        Some(self.contexts.entry(id).or_insert_with(|| Context {
            clock: Arc::default(),
            dirty: false,
            creations: 0,
        }))
    }

    /// The tick `id`'s next event carries. Publishing makes it visible to other contexts.
    fn tick(&mut self, id: ExecContextId) -> u64 {
        // Without a row it can never be published, so tick 1 is ordered before nothing.
        self.context(id).map_or(1, |context| {
            context.dirty = true;
            context.clock.get(&id).copied().unwrap_or(0) + 1
        })
    }

    fn event(&mut self, id: ExecContextId) -> Event {
        let tick = self.tick(id);
        self.sequence += 1;
        Event {
            context: id,
            tick,
            sequence: self.sequence,
        }
    }

    /// `id`'s clock with everything it did so far. With no room left, without its latest
    /// events, which then stay unordered.
    fn publish(&mut self, id: ExecContextId) -> Arc<Clock> {
        let Some(context) = self.contexts.get_mut(&id) else {
            return Arc::default();
        };
        if context.dirty {
            let cells = context.clock.len() + 1;
            if self.clock_cells + cells <= MAX_CLOCK_CELLS {
                self.clock_cells += cells;
                *Arc::make_mut(&mut context.clock).entry(id).or_insert(0) += 1;
                context.dirty = false;
            }
        }
        Arc::clone(&context.clock)
    }

    /// `parent` starts or submits `id`.
    fn start(&mut self, parent: ExecContextId, id: ExecContextId) {
        self.tracking = true;
        let clock = self.publish(parent);
        if let Some(context) = self.context(id) {
            context.clock = clock;
        }
    }

    /// `id` completed before `observer` goes on.
    fn join(&mut self, observer: ExecContextId, id: ExecContextId) {
        let done = self.publish(id);
        let room = MAX_CLOCK_CELLS - self.clock_cells;
        let Some(context) = self.context(observer) else {
            return;
        };
        if done
            .iter()
            .all(|(id, tick)| context.clock.get(id).is_some_and(|own| own >= tick))
        {
            return;
        }
        let cells = context.clock.len() + done.len();
        if cells > room {
            return;
        }
        let clock = Arc::make_mut(&mut context.clock);
        for (&id, &tick) in done.iter() {
            let own = clock.entry(id).or_insert(0);
            *own = (*own).max(tick);
        }
        self.clock_cells += cells;
    }

    /// `submitter` gives `task` to the single-thread executor `pool`. The JDK runs a
    /// submission after another only when the two submissions were themselves ordered, so
    /// only those are its predecessors: each submitter's last one ordered before this.
    fn submit(&mut self, submitter: ExecContextId, pool: u64, task: ExecContextId) {
        if self.submissions >= MAX_SUBMISSIONS {
            // `start_task` finds no predecessors: no order between this task and any other.
            return;
        }
        self.submissions += 1;
        let clock = self.clock(submitter);
        let tick = self.tick(submitter);
        let submissions = self.pools.entry(pool).or_default();
        let predecessors = submissions
            .iter()
            .filter_map(|(&other, tasks)| {
                let ordered = if other == submitter {
                    tasks.len()
                } else {
                    let seen = clock.get(&other).copied().unwrap_or(0);
                    tasks.partition_point(|(tick, _)| *tick <= seen)
                };
                Some(tasks[..ordered].last()?.1)
            })
            .collect();
        submissions.entry(submitter).or_default().push((tick, task));
        self.waiting.insert(task, predecessors);
    }

    /// `task` starts on its executor's only thread, after its predecessors. One that never
    /// started (cancelled, or refused by the executor) stands for its own predecessors.
    fn start_task(&mut self, task: ExecContextId) {
        let mut next = self.waiting.remove(&task).unwrap_or_default();
        let mut seen = HashSet::new();
        while let Some(id) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            if seen.len() > MAX_PREDECESSORS {
                return;
            }
            match self.waiting.get(&id) {
                Some(earlier) => next.extend(earlier),
                None => self.join(task, id),
            }
        }
    }

    /// Whether `path` was certainly there for `me`, or certainly created before it.
    fn settled(
        &self,
        path: &str,
        clock: &Clock,
        me: ExecContextId,
        absent: &HashSet<String>,
    ) -> bool {
        match self.created.get(path) {
            Some(events) => events.iter().any(|event| before(event, me, clock)),
            None => !absent.contains(path),
        }
    }

    /// The creations of a path that only contexts unordered with `me` created.
    fn unsettled(&self, path: &str, me: ExecContextId, clock: &Clock) -> &[Event] {
        match self.created.get(path) {
            Some(events) if !events.iter().any(|event| before(event, me, clock)) => events,
            _ => &[],
        }
    }

    /// `createDirectories(path)`: the path and each folder above it that it may create.
    fn creates<'p>(
        &self,
        path: &'p str,
        clock: &Clock,
        me: ExecContextId,
        absent: &HashSet<String>,
    ) -> Vec<&'p str> {
        let mut made = Vec::new();
        let mut at = Some(path);
        while let Some(path) = at {
            if !self.settled(path, clock, me, absent) {
                made.push(path);
            }
            at = parent(path);
        }
        made
    }

    /// Every logged access `me`'s call conflicts with. Two accesses conflict when neither is
    /// ordered before the other and one reads what the other creates or writes, or both write
    /// one file's contents. Two creations of a folder agree.
    fn conflicts(
        &self,
        me: ExecContextId,
        effect: FileEffect,
        path: &str,
        absent: &HashSet<String>,
    ) -> Vec<Conflict> {
        let mut found = Vec::new();
        // All the events are dispatch's own.
        if (me == DISPATCH && !self.worker_events)
            || matches!(effect, FileEffect::Flush | FileEffect::Close)
        {
            return found;
        }
        let clock = self.clock(me);
        let clock = &*clock;
        let ordered_write = me != DISPATCH && effect.writes();
        let mut hit = |event: &Event, name: &str, write: bool| {
            if !before(event, me, clock) {
                found.push(Conflict {
                    path: name.to_owned(),
                    other: event.context,
                    early: ordered_write || (write && event.context != DISPATCH),
                });
            }
        };
        let made = match effect {
            FileEffect::Directories => self.creates(path, clock, me, absent),
            FileEffect::Open if !self.settled(path, clock, me, absent) => vec![path],
            _ => Vec::new(),
        };
        let mut targets = made.clone();
        if !targets.contains(&path) {
            targets.push(path);
        }
        for &target in &targets {
            for (at, events) in overlapping(&self.changed, target) {
                let name = if effect.writes() {
                    upper(target, at)
                } else {
                    path
                };
                events.iter().for_each(|event| hit(event, name, true));
            }
        }
        for &target in &made {
            // Someone looked before this creation, with none ordered before the look.
            if let Some(log) = self.paths.get(target) {
                log.absent
                    .iter()
                    .for_each(|event| hit(event, target, false));
            }
            let creations = self.created.get(target);
            let mut shown = |folder: &str, listings: &[Listing]| {
                for listing in listings {
                    if !creations.is_some_and(|all| all.iter().any(|e| listing.covers(e))) {
                        hit(&listing.at, folder, false);
                    }
                }
            };
            let mut above = parent(target);
            if let Some(folder) = above
                && let Some(log) = self.paths.get(folder)
            {
                shown(folder, &log.listed);
            }
            while let Some(folder) = above {
                if let Some(log) = self.paths.get(folder) {
                    shown(folder, &log.walked);
                }
                above = parent(folder);
            }
        }
        match effect {
            FileEffect::Exists => self
                .unsettled(path, me, clock)
                .iter()
                .for_each(|event| hit(event, path, true)),
            FileEffect::Input | FileEffect::Read => {
                if effect == FileEffect::Input {
                    // A concurrent mkdir of a parent preserves ENOENT. Creating
                    // a regular file there instead changes the exception.
                    let mut at = parent(path);
                    while let Some(folder) = at {
                        if self
                            .paths
                            .get(folder)
                            .is_some_and(|log| !log.written.is_empty())
                        {
                            for event in self.unsettled(folder, me, clock) {
                                hit(event, folder, true);
                            }
                        }
                        at = parent(folder);
                    }
                }
                self.unsettled(path, me, clock)
                    .iter()
                    .for_each(|event| hit(event, path, true));
                if let Some(log) = self.paths.get(path) {
                    log.written.iter().for_each(|event| hit(event, path, true));
                }
            }
            FileEffect::List | FileEffect::Walk => {
                self.unsettled(path, me, clock)
                    .iter()
                    .for_each(|event| hit(event, path, true));
                for (name, _) in below(&self.created, path) {
                    if effect == FileEffect::Walk || parent(name) == Some(path) {
                        self.unsettled(name, me, clock)
                            .iter()
                            .for_each(|event| hit(event, path, true));
                    }
                }
            }
            FileEffect::Directories => {
                for &target in &targets {
                    // A file there, not a folder.
                    if let Some(log) = self.paths.get(target) {
                        log.written
                            .iter()
                            .for_each(|event| hit(event, target, true));
                    }
                }
            }
            FileEffect::Open | FileEffect::Bytes => {
                if effect == FileEffect::Open && !made.is_empty() {
                    for (_, log) in below(&self.paths, path) {
                        for event in &log.missing_input {
                            hit(event, path, false);
                        }
                    }
                }
                if effect == FileEffect::Open
                    && let Some(folder) = parent(path)
                {
                    self.unsettled(folder, me, clock)
                        .iter()
                        .for_each(|event| hit(event, folder, true));
                }
                if let Some(log) = self.paths.get(path) {
                    if effect == FileEffect::Open {
                        log.ensured.iter().for_each(|event| hit(event, path, true));
                    }
                    log.written.iter().for_each(|event| hit(event, path, true));
                    log.read.iter().for_each(|event| hit(event, path, false));
                }
            }
            FileEffect::Change => {
                for (at, events) in overlapping(&self.created, path) {
                    let name = upper(path, at);
                    events.iter().for_each(|event| hit(event, name, true));
                }
                for (at, log) in overlapping(&self.paths, path) {
                    let name = upper(path, at);
                    for event in log.ensured.iter().chain(&log.written) {
                        hit(event, name, true);
                    }
                    for event in log.absent.iter().chain(&log.exists).chain(&log.read) {
                        hit(event, at, false);
                    }
                    for listing in log.listed.iter().chain(&log.walked) {
                        hit(&listing.at, at, false);
                    }
                }
            }
            FileEffect::Flush | FileEffect::Close => {}
        }
        found
    }

    /// The one conflict recorded before a call: the uppermost, so that the call which came
    /// second names the same path in either order.
    fn first_early(conflicts: Vec<Conflict>) -> Option<Conflict> {
        conflicts
            .into_iter()
            .filter(|conflict| conflict.early)
            .min_by(|a, b| (a.path.len(), &a.path, a.other).cmp(&(b.path.len(), &b.path, b.other)))
    }

    /// Whether another access may be logged. Dispatch reads leave half of the room.
    fn room(&mut self, me: ExecContextId, effect: FileEffect) -> bool {
        let used = |part: usize| self.events >= MAX_EVENTS / part || self.text >= MAX_TEXT / part;
        if me == DISPATCH && !effect.writes() {
            self.reads_dropped |= used(2);
            return !self.reads_dropped;
        }
        self.full |= used(1);
        !self.full
    }

    /// Whether a worker write can still be checked against everything it may conflict with.
    fn complete(&self) -> bool {
        !self.reads_dropped && !self.full && !self.exhausted
    }

    /// Log one access. The caller has asked [`Self::conflicts`] and [`Self::room`].
    fn log(&mut self, me: ExecContextId, effect: FileEffect, path: &str, absent: &HashSet<String>) {
        if matches!(effect, FileEffect::Flush | FileEffect::Close) {
            return;
        }
        let clock = self.clock(me);
        let settled = self.settled(path, &clock, me, absent);
        // A dispatch look at a path that was certainly there conflicts with no ordered write.
        if effect == FileEffect::Exists && me == DISPATCH && settled {
            return;
        }
        let made: Vec<&str> = match effect {
            FileEffect::Directories => self.creates(path, &clock, me, absent),
            FileEffect::Open if !settled => vec![path],
            _ => Vec::new(),
        };
        self.worker_events |= me != DISPATCH;
        let event = self.event(me);
        if effect == FileEffect::Change {
            // Everything at or below it is ordered before this event, or in conflict with it.
            let (events, text) = prune(&mut self.created, path, Vec::len);
            self.events -= events;
            self.text -= text;
            let (events, text) = prune(&mut self.changed, path, Vec::len);
            self.events -= events;
            self.text -= text;
            let (events, text) = prune(&mut self.paths, path, PathLog::len);
            self.events -= events;
            self.text -= text;
            let changed = row(&mut self.changed, &mut self.text, path);
            self.events += usize::from(latest(changed, event));
            return;
        }
        for &target in &made {
            let events = row(&mut self.created, &mut self.text, target);
            // The first creation decides what a listing or a look was sure to see.
            if !events.iter().any(|old| old.context == me) {
                events.push(event);
                self.events += 1;
            }
        }
        if !made.is_empty()
            && let Some(context) = self.contexts.get_mut(&me)
        {
            context.creations += 1;
        }
        if effect == FileEffect::Directories {
            for target in made.iter().copied().filter(|made| *made != path) {
                let log = row(&mut self.paths, &mut self.text, target);
                self.events += usize::from(latest(&mut log.ensured, event));
            }
        }
        let creations = self.contexts.get(&me).map(|context| context.creations);
        let log = row(&mut self.paths, &mut self.text, path);
        let added = match effect {
            FileEffect::Directories => latest(&mut log.ensured, event),
            FileEffect::Open | FileEffect::Bytes => latest(&mut log.written, event),
            FileEffect::Input | FileEffect::Read => latest(&mut log.read, event),
            FileEffect::Exists if me != DISPATCH => latest(&mut log.exists, event),
            FileEffect::List | FileEffect::Walk => {
                let listings = if effect == FileEffect::List {
                    &mut log.listed
                } else {
                    &mut log.walked
                };
                // The same clock and no creation of its own since: the same names were sure.
                let last = listings.iter().rev().find(|l| l.at.context == me);
                let same = last.is_some_and(|l| {
                    Arc::ptr_eq(&l.clock, &clock) && Some(l.creations) == creations
                });
                if !same {
                    listings.push(Listing {
                        at: event,
                        clock,
                        creations: creations.unwrap_or(0),
                    });
                }
                !same
            }
            _ => false,
        };
        self.events += usize::from(added);
        if !effect.writes() && !settled {
            self.events += usize::from(latest(&mut log.absent, event));
            if effect == FileEffect::Input {
                self.events += usize::from(latest(&mut log.missing_input, event));
            }
        }
    }

    /// Paths a worker created or wrote with no order before dispatch.
    fn unordered(&self) -> Vec<String> {
        if !self.worker_events {
            return Vec::new();
        }
        let clock = self.clock(DISPATCH);
        let open = |events: &[Event]| events.iter().any(|e| !before(e, DISPATCH, &clock));
        let created = self.created.iter().filter(|(_, events)| {
            // One ordered creation is enough for the path to be there.
            !events.iter().any(|e| before(e, DISPATCH, &clock))
        });
        let written = self.paths.iter().filter(|(_, log)| open(&log.written));
        let mut paths: Vec<String> = created
            .map(|(path, _)| path.clone())
            .chain(written.map(|(path, _)| path.clone()))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }
}

impl State {
    /// A start or submission by the current context, or its untimed observed completion.
    pub(crate) fn file_edge(&mut self, id: ExecContextId, observed: bool) {
        let me = current_exec_context();
        if observed {
            self.file_order.join(me, id);
        } else {
            self.file_order.start(me, id);
        }
    }

    /// Mixin's selection does not end before `task` does, so its writes come at one place in the
    /// launch: they may be ordered writes on any path that is still known. `None` ends that.
    /// It orders nothing. A dispatch access of the same file still conflicts.
    pub(crate) fn file_awaited(&mut self, task: Option<ExecContextId>) {
        match task {
            Some(task) => {
                self.file_order.awaited.insert(task);
            }
            None => self.file_order.awaited.clear(),
        }
    }

    /// Whether a worker opened the output stream `marker` as an ordered write.
    pub(crate) fn ordered_stream(&self, marker: &str) -> bool {
        self.file_order.streams.contains(marker)
    }

    /// `task` is submitted to the single-thread executor `pool`, or starts on its only thread.
    pub(crate) fn file_pool_edge(&mut self, pool: u64, task: ExecContextId, started: bool) {
        let me = current_exec_context();
        if !started {
            self.file_order.submit(me, pool, task);
        } else if me == task {
            self.file_order.start_task(task);
        }
    }

    /// Before the model runs a file call. Decides whether a worker write is inside rule E3's
    /// exception, and records a conflict with one, which makes the path unknown: the call is
    /// then counted. A path already unknown needs no conflict, since no answer depends on it.
    pub(crate) fn file_prepare(&mut self, mut access: FileUse) -> FilePlan {
        let me = current_exec_context();
        let worker = me != DISPATCH;
        for path in &mut access.paths {
            let end = path.trim_end_matches('/').len().max(1);
            path.truncate(end);
        }
        let mut plan = FilePlan {
            access,
            ordered: false,
            absent: HashSet::new(),
        };
        let mut effect = plan.access.effect;
        if self.file_order.exhausted || (!worker && !effect.writes() && !self.file_order.tracking) {
            if worker && effect == FileEffect::Flush {
                plan.access.effect = FileEffect::Change;
            }
            return plan;
        }
        let awaited = self.file_order.awaited.contains(&me);
        let known = {
            let ctx = self.model_context();
            // `createDirectories` may create what is above its path too.
            for path in &plan.access.paths {
                let mut at = Some(path.as_str());
                while let Some(path) = at {
                    if !ctx.file_present(path) {
                        plan.absent.insert(path.to_owned());
                    }
                    at = (effect == FileEffect::Directories)
                        .then(|| parent(path))
                        .flatten();
                }
            }
            // Off a session path, only a write no epoch can come before or after: selection waits
            // for the task, and dispatch has made nothing unknown so far.
            let awaited = awaited && !ctx.file_unknown("/");
            let owned = plan.access.paths.len() == 1
                && plan
                    .access
                    .paths
                    .iter()
                    .all(|p| ctx.session_path_known(p) || (awaited && !ctx.file_unknown(p)));
            plan.ordered = worker && owned;
            !plan.access.paths.is_empty() && !plan.access.paths.iter().any(|p| ctx.file_unknown(p))
        };
        if worker && effect == FileEffect::Close {
            let ours = |marker: &String| self.file_order.streams.contains(marker);
            if !plan.access.stream.as_ref().is_some_and(ours) {
                effect = FileEffect::Read;
            }
        } else if worker && (effect.writes() || effect == FileEffect::Flush) {
            let ours = plan
                .access
                .stream
                .as_ref()
                .is_none_or(|marker| self.file_order.streams.contains(marker));
            plan.ordered &= ours && effect != FileEffect::Change && self.file_order.complete();
            if !plan.ordered {
                effect = FileEffect::Change;
            }
        }
        plan.access.effect = effect;
        // Rule E3 records its own count after the call.
        if !known || (worker && effect == FileEffect::Change) {
            return plan;
        }
        let conflicts: Vec<Conflict> = plan
            .access
            .paths
            .iter()
            .flat_map(|path| self.file_order.conflicts(me, effect, path, &plan.absent))
            .collect();
        if let Some(conflict) = FileOrder::first_early(conflicts) {
            let mut taint = plan.access.paths.clone();
            taint.push(conflict.path.clone());
            self.model_context().taint_session_files(&taint);
            self.record_conflict(me, conflict);
        }
        plan
    }

    /// After the answer, before releasing STATE or marshalling it. `counted`: the call was
    /// counted. `ok`: it did not throw. `opened`: the stream it answered.
    pub(crate) fn file_commit(
        &mut self,
        plan: FilePlan,
        counted: bool,
        ok: bool,
        opened: Option<String>,
    ) {
        let me = current_exec_context();
        let worker = me != DISPATCH;
        let FilePlan {
            access,
            ordered,
            absent,
        } = plan;
        let mut effect = access.effect;
        if worker && (effect.writes() || effect == FileEffect::Flush || access.paths.is_empty()) {
            let done = ordered
                && !counted
                && ok
                && effect != FileEffect::Change
                && (effect != FileEffect::Open || opened.is_some())
                && self.file_order.room(me, effect);
            if !done {
                // Rule E3. Nothing below the write is known, and later calls count.
                let mods = off_dispatch_origin().expect("worker context").1;
                self.model_context().taint_session_files(&access.paths);
                self.file_conflict(mods, "worker file mutation".into());
                return;
            }
        } else if !worker && effect.writes() && (counted || !ok) {
            // What it did is not known, or it stopped part way.
            effect = FileEffect::Change;
        }
        if self.file_order.exhausted || (!worker && !effect.writes() && !self.file_order.tracking) {
            return;
        }
        // Rule E2: a conflict with no worker write in it leaves this call's own answer.
        if !(worker && effect.writes()) {
            for path in &access.paths {
                let conflicts = self.file_order.conflicts(me, effect, path, &absent);
                for conflict in conflicts.into_iter().filter(|conflict| !conflict.early) {
                    self.model_context()
                        .taint_session_files(std::slice::from_ref(&conflict.path));
                    self.record_conflict(me, conflict);
                }
            }
        }
        // A counted dispatch read told the mod nothing. Worker reads keep rule E2's log.
        if (!worker && !effect.writes() && counted) || effect == FileEffect::Close {
            return;
        }
        if !self.file_order.room(me, effect) {
            // An unlogged dispatch access only matters to a later worker access, and those
            // are refused: writes by `complete`, reads here.
            if worker {
                let mods = off_dispatch_origin().expect("worker context").1;
                self.file_order.exhausted = true;
                self.model_context().taint_session_files(&[]);
                self.file_conflict(mods, "file order log full".into());
            }
            return;
        }
        if worker && !self.file_order.owners.contains_key(&me) {
            let mods = off_dispatch_origin().expect("worker context").1;
            self.file_order.owners.insert(me, mods);
        }
        for path in &access.paths {
            self.file_order.log(me, effect, path, &absent);
        }
        if worker && let Some(marker) = opened.filter(|_| effect == FileEffect::Open) {
            self.file_order.streams.insert(marker);
        }
    }

    /// Java collected these streams.
    pub(crate) fn forget_file_streams(&mut self, markers: &[String]) {
        for marker in markers {
            self.file_order.streams.remove(marker);
        }
    }

    /// Paths whose worker writes dispatch cannot rely on, for reports.
    pub(crate) fn unordered_files(&self) -> Vec<String> {
        self.file_order.unordered()
    }

    /// The host leaves this session, whose order goes with it. Make unknown what no reader
    /// after it may rely on. Nothing is counted: a later read of such a path counts itself.
    pub(crate) fn settle_file_order(&mut self) {
        let paths = self.file_order.unordered();
        if !paths.is_empty() {
            let mut ctx = self.model_context();
            for path in paths {
                ctx.mark_path_unknown(&path);
            }
        }
    }

    /// Count one conflict of the current context, once for each pair of contexts and path.
    fn record_conflict(&mut self, me: ExecContextId, conflict: Conflict) {
        let Conflict { path, other, .. } = conflict;
        if !self
            .file_order
            .conflicts
            .insert((me.min(other), me.max(other), path.clone()))
        {
            return;
        }
        let mut mods = off_dispatch_origin().map_or_else(Vec::new, |origin| origin.1);
        if let Some(owners) = self.file_order.owners.get(&other) {
            mods.extend(owners.iter().cloned());
        }
        mods.sort();
        mods.dedup();
        self.file_conflict(mods, format!("concurrent file access ({path})"));
    }

    fn file_conflict(&mut self, mods: Vec<String>, reason: String) {
        let call = MethodRef {
            owner: "hotspot".into(),
            name: format!("{reason} ({})", mods.join(",")),
            descriptor: "()V".into(),
        };
        let _ = self.host().unknown_operand_call(&call);
        self.model_context()
            .note_counted_call(&call, OperandTier::Other);
        let key = format!("hotspot#{}()V", call.name);
        let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        *ledger.off_thread_counts.entry((mods, key)).or_default() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::FileEffect::*;
    use super::*;

    const T: ExecContextId = ExecContextId::Thread(1);
    const U: ExecContextId = ExecContextId::Thread(2);
    const DIR: &str = "/g/saves";
    const A: &str = "/g/saves/a";
    const B: &str = "/g/saves/b";

    fn task(id: u64) -> ExecContextId {
        ExecContextId::Task(id)
    }

    /// The order and the paths a model would hold.
    struct Files {
        order: FileOrder,
        held: HashSet<String>,
    }

    impl Files {
        fn new() -> Self {
            Self {
                order: FileOrder::default(),
                held: ["/", "/g"].map(str::to_owned).into(),
            }
        }

        /// Run one answered call. The path of its conflict, when it has one: then it is not
        /// logged, as the bridge makes its files unknown.
        fn call(&mut self, me: ExecContextId, effect: FileEffect, path: &str) -> Option<String> {
            let mut absent = HashSet::new();
            let mut at = Some(path);
            while let Some(path) = at {
                if !self.held.contains(path) {
                    absent.insert(path.to_owned());
                }
                at = parent(path);
            }
            let conflicts = self.order.conflicts(me, effect, path, &absent);
            let late = conflicts.iter().map(|c| c.path.clone()).min();
            if let Some(conflict) = FileOrder::first_early(conflicts) {
                return Some(conflict.path);
            }
            if late.is_some() {
                return late;
            }
            assert!(self.order.room(me, effect));
            self.order.log(me, effect, path, &absent);
            match effect {
                Directories => self.held.extend(absent),
                Open | Change => self.held.extend([path.to_owned()]),
                _ => {}
            }
            None
        }

        fn all(&mut self, me: ExecContextId, calls: &[(FileEffect, &str)]) -> Option<String> {
            calls
                .iter()
                .find_map(|(effect, path)| self.call(me, *effect, path))
        }

        fn save(&mut self, me: ExecContextId, path: &str) -> Option<String> {
            self.all(me, &[(Directories, DIR), (Open, path), (Bytes, path)])
        }
    }

    /// Case 8. One number per context took the parent's late write for an earlier one.
    #[test]
    fn a_grandchild_is_not_ordered_after_a_write_its_parent_never_saw() {
        for seen in [false, true] {
            let mut files = Files::new();
            assert_eq!(files.call(DISPATCH, Change, A), None);
            if seen {
                assert_eq!(files.call(DISPATCH, Change, A), None);
            }
            files.order.start(DISPATCH, T);
            if !seen {
                assert_eq!(files.call(DISPATCH, Change, A), None);
            }
            files.order.start(T, U);
            let conflict = files.call(U, Read, A);
            assert_eq!(conflict.as_deref(), (!seen).then_some(A));
        }
    }

    #[test]
    fn a_join_carries_what_the_joined_context_had_joined() {
        let mut files = Files::new();
        files.order.start(DISPATCH, T);
        files.order.start(T, U);
        assert_eq!(files.save(U, A), None);
        assert_eq!(files.order.unordered(), [DIR, A]);
        files.order.join(T, U);
        assert_eq!(files.order.unordered(), [DIR, A], "dispatch joined nothing");
        files.order.join(DISPATCH, T);
        assert!(files.order.unordered().is_empty());
        for (effect, path) in [
            (Exists, DIR),
            (Read, A),
            (List, DIR),
            (Walk, "/g"),
            (Change, A),
        ] {
            assert_eq!(files.call(DISPATCH, effect, path), None, "{effect:?}");
        }
    }

    #[test]
    fn a_missing_input_observes_no_regular_file_above_it() {
        for first in [true, false] {
            for reader in [DISPATCH, U] {
                for (effect, expected) in [(Open, Some(A.to_owned())), (Directories, None)] {
                    let mut files = Files::new();
                    assert_eq!(files.call(DISPATCH, Directories, DIR), None);
                    files.order.start(DISPATCH, T);
                    files.order.start(DISPATCH, U);
                    let read = (reader, Input, "/g/saves/a/deep/file");
                    let create = (T, effect, A);
                    let [(me, op, p), (other, next, q)] = if first {
                        [read, create]
                    } else {
                        [create, read]
                    };
                    assert_eq!(files.call(me, op, p), None);
                    assert_eq!(files.call(other, next, q), expected);
                }
            }
        }
    }

    /// The same conflict, under the same path, whichever side runs first.
    #[test]
    fn a_race_names_one_path_in_both_orders() {
        type Calls = &'static [(FileEffect, &'static str)];
        let races: &[(Calls, Calls, &str)] = &[
            (&[], &[(Exists, DIR)], DIR),
            (&[], &[(Exists, A)], A),
            (&[], &[(Read, A)], A),
            (&[], &[(List, DIR)], DIR),
            (&[], &[(List, "/g")], "/g"),
            (&[], &[(Walk, "/g")], "/g"),
            (&[(Directories, DIR)], &[(List, DIR)], DIR),
            (&[(Directories, DIR)], &[(Exists, A)], A),
            (&[(Directories, DIR)], &[(Open, A), (Bytes, A)], A),
            (&[(Directories, DIR)], &[(Change, A)], DIR),
            (&[(Directories, DIR), (Open, A)], &[(Bytes, A)], A),
            (&[(Directories, DIR), (Open, A)], &[(Read, A)], A),
            (&[(Directories, DIR), (Open, A)], &[(Change, DIR)], DIR),
        ];
        for (before, race, path) in races {
            for worker_first in [true, false] {
                let mut files = Files::new();
                assert_eq!(files.all(DISPATCH, before), None);
                files.order.start(DISPATCH, T);
                let found = if worker_first {
                    assert_eq!(files.save(T, A), None);
                    files.all(DISPATCH, race)
                } else {
                    assert_eq!(files.all(DISPATCH, race), None);
                    files.save(T, A)
                };
                assert_eq!(
                    found.as_deref(),
                    Some(*path),
                    "{before:?} {race:?} worker first: {worker_first}"
                );
            }
        }
    }

    #[test]
    fn siblings_and_agreeing_folders_do_not_conflict() {
        let mut files = Files::new();
        assert_eq!(files.call(DISPATCH, Exists, A), None);
        files.order.start(DISPATCH, T);
        assert_eq!(files.save(T, A), None);
        assert_eq!(files.call(DISPATCH, Exists, B), None, "a missing sibling");
        files.order.start(DISPATCH, U);
        assert_eq!(files.save(U, B), None);
        assert_eq!(files.call(DISPATCH, Directories, "/g"), None);
        // Dispatch made the folder itself too, so it was there in every schedule.
        assert_eq!(files.call(DISPATCH, Directories, DIR), None);
        assert_eq!(files.call(DISPATCH, Exists, DIR), None);
        assert_eq!(files.save(DISPATCH, "/g/saves/c"), None);
        assert_eq!(files.call(DISPATCH, Read, "/g/saves/c"), None);
        assert_eq!(files.call(DISPATCH, List, DIR).as_deref(), Some(DIR));
    }

    /// A listing is judged by what it was sure to show when it ran, not by a later one.
    #[test]
    fn an_older_listing_still_conflicts_with_a_creation_it_could_miss() {
        let mut files = Files::new();
        assert_eq!(files.call(DISPATCH, Directories, DIR), None);
        files.order.start(DISPATCH, T);
        assert_eq!(files.call(DISPATCH, List, DIR), None);
        assert_eq!(files.call(DISPATCH, List, DIR), None);
        let events = files.order.events;
        assert_eq!(files.call(DISPATCH, List, DIR), None);
        assert_eq!(
            files.order.events, events,
            "a repeated listing takes no room"
        );
        // Its own later file, then a folder both make.
        assert_eq!(files.call(DISPATCH, Directories, "/g/saves/d"), None);
        assert_eq!(files.call(DISPATCH, List, DIR), None);
        let conflict = files.call(T, Directories, "/g/saves/d");
        assert_eq!(conflict.as_deref(), Some(DIR));
    }

    #[test]
    fn a_single_thread_executor_orders_only_ordered_submissions() {
        let mut files = Files::new();
        let submit = |files: &mut Files, by, pool, id| {
            files.order.start(by, task(id));
            files.order.submit(by, pool, task(id));
        };
        // The same submitter, with a cancelled task between its two saves.
        for id in 1..=3 {
            submit(&mut files, DISPATCH, 7, id);
        }
        files.order.start_task(task(1));
        assert_eq!(files.save(task(1), A), None);
        files.order.start_task(task(3));
        assert_eq!(files.save(task(3), A), None);
        files.order.join(DISPATCH, task(3));
        assert_eq!(files.call(DISPATCH, Read, A), None, "both saves");

        // Another submitter, first unordered with dispatch, then ordered after it.
        for ordered in [false, true] {
            let mut files = Files::new();
            if !ordered {
                files.order.start(DISPATCH, T);
            }
            submit(&mut files, DISPATCH, 7, 1);
            if ordered {
                files.order.start(DISPATCH, T);
            }
            submit(&mut files, T, 7, 2);
            files.order.start_task(task(1));
            assert_eq!(files.save(task(1), A), None);
            files.order.start_task(task(2));
            let conflict = files.save(task(2), A);
            assert_eq!(conflict.as_deref(), (!ordered).then_some(A));
        }

        // Two executors, and a task whose start was never reported (its worker was replaced).
        for (pool, reported) in [(8, true), (7, false)] {
            let mut files = Files::new();
            submit(&mut files, DISPATCH, 7, 1);
            submit(&mut files, DISPATCH, pool, 2);
            files.order.start_task(task(1));
            assert_eq!(files.save(task(1), A), None);
            if reported {
                files.order.start_task(task(2));
            }
            assert_eq!(files.save(task(2), A).as_deref(), Some(A));
        }
    }

    /// Each limit makes order disappear. None makes one up.
    #[test]
    fn a_full_table_leaves_accesses_unordered() {
        let race = |spoil: fn(&mut FileOrder)| {
            let mut files = Files::new();
            assert_eq!(files.call(DISPATCH, Directories, DIR), None);
            spoil(&mut files.order);
            files.order.start(DISPATCH, T);
            assert_eq!(files.call(T, Exists, B), None);
            files.order.join(DISPATCH, T);
            files.call(DISPATCH, Change, B)
        };
        assert_eq!(race(|_| {}), None);
        let full = race(|order| order.clock_cells = MAX_CLOCK_CELLS);
        assert_eq!(full.as_deref(), Some(B));
        let full = race(|order| {
            for id in 0..MAX_CONTEXTS as u64 {
                order.start(DISPATCH, task(id));
            }
        });
        assert_eq!(full.as_deref(), Some(B));

        let mut files = Files::new();
        files.order.submissions = MAX_SUBMISSIONS;
        for id in [1, 2] {
            files.order.start(DISPATCH, task(id));
            files.order.submit(DISPATCH, 7, task(id));
            files.order.start_task(task(id));
        }
        assert_eq!(files.save(task(1), A), None);
        assert_eq!(files.save(task(2), A).as_deref(), Some(A));
    }

    #[test]
    fn a_full_log_ends_ordered_writes() {
        let mut order = FileOrder {
            events: MAX_EVENTS / 2,
            ..FileOrder::default()
        };
        assert!(order.complete());
        assert!(order.room(T, Read) && order.room(DISPATCH, Change));
        assert!(order.complete());
        assert!(!order.room(DISPATCH, Read));
        assert!(!order.complete(), "an unlogged dispatch read");
        order.events = 0;
        assert!(!order.room(DISPATCH, Read) && !order.complete(), "for good");

        for (events, text) in [(MAX_EVENTS, 0), (0, MAX_TEXT)] {
            let mut order = FileOrder {
                events,
                text,
                ..FileOrder::default()
            };
            assert!(!order.room(DISPATCH, Change));
            assert!(!order.complete() && !order.room(T, Read));
        }
    }

    #[test]
    fn a_change_replaces_what_it_covers() {
        let mut files = Files::new();
        assert_eq!(files.save(DISPATCH, A), None);
        assert_eq!(files.call(DISPATCH, Change, DIR), None);
        assert_eq!((files.order.events, files.order.text), (1, DIR.len()));
        // `/g/saves2` is no part of it.
        assert_eq!(files.call(DISPATCH, Change, "/g/saves2"), None);
        assert_eq!(files.call(DISPATCH, Change, DIR), None);
        assert_eq!(files.order.changed.len(), 2);
    }
}
