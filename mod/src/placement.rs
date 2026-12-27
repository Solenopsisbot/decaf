//! `getStateForPlacement` and `updateShape` of a pack on HotSpot, for the sloped roofs of Macaw's Roofs only.
//!
//! The interpreter's blocks get [`crate::JavaPlacementPart`] whatever their class
//! (`content::register_placement_parts`). A HotSpot pack's blocks got no placement at all, so each
//! was placed in its template's default state. This module binds the same part to the blocks whose
//! Java override was read and whose world reads can be handed over in advance: the ones whose class
//! inherits `RoofBlock#getStateForPlacement` ([`REVIEWED`]). It reads the context, and the states
//! of the clicked position's four horizontal neighbours, and nothing else.
//!
//! [`select`] proves the choice at the start, from the bytes of the jar the pack loaded and the
//! class of each registered object. No other block is bound: not another jar's, not one of vanilla's
//! classes (a door, a slab), not another class of this jar. Those of this jar are named in the
//! report with why ([`Tally::json`]).
//!
//! What a placement gives the game ([`answer`]):
//!
//! * the state Java returned, only when it is the block's own with exactly [`PROPERTIES`];
//! * a refusal, when Java returned null or threw, as on the interpreter;
//! * nothing, for every other outcome, as on the interpreter for a counted call: the block's
//!   template then places its default. Each is counted in the pack's host, logged and tallied.
//!
//! The same blocks run their `updateShape` when a neighbour changes ([`reshape`], through
//! [`crate::JavaShapePart`]). It was read with the same classes: each of the four declares its own
//! and calls `RoofBlock`'s, all with one body. A horizontal neighbour of the very same block gives
//! `state.setValue(SHAPE, getStairsShape(level, pos, facing, half))`, which reads the same four
//! horizontal neighbours from the live level, not the position itself. Every other update goes up
//! to `BlockBehaviour`'s, which returns the state it was given. Nothing is written and no tick is
//! scheduled. So an update of the second kind is not sent to the JVM: the block's template
//! (`minecraft:stone`, the only one the runtime infers) keeps the state as Java would.
//!
//! What an update sent to the JVM gives the game: the block's own state with another `shape`, or
//! the state as it is. Null, a throw and no exact answer all keep the state, because vanilla would
//! crash on the first two and the hook's air would break the block. Each is counted.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mod_api::{BlockState, Direction, LevelHost, LevelSide, PlacementContext};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::game_dispatch::{NotLocked, StateHandle};
use crate::hotspot::embed::placement::Placement;
use crate::runtime::events::ClickedState;
use crate::runtime::{self, HostKind, HostRef, RegistryEntry, Value};
use crate::{LOG, LoadedJar, State};

/// The one mod whose blocks are bound.
const MOD: &str = "mcwroofs";
/// The method every bound block runs, for the report and the log.
const OVERRIDE: &str = "net/kikoz/mcwroofs/objects/roofs/RoofBlock#getStateForPlacement";
/// The class declaring it, then the classes that inherit it (none declares it again; javap of
/// mcw-roofs-2.3.3-mc26.3fabric.jar), each with its class file's SHA-256. All must match: a
/// changed one may read more of the world than [`neighbours`] hands over, or answer an update
/// [`reshape`] does not send it.
const REVIEWED: [(&str, &str); 5] = [
    (
        "net/kikoz/mcwroofs/objects/roofs/RoofBlock",
        "c8dabeac37f74e8e8b9a8cfcf778c5bf073ac385e90ec9ed854101469ca54baf",
    ),
    (
        "net/kikoz/mcwroofs/objects/roofs/BaseRoof",
        "6f6b49d0e121634ac50b1940907ec05eef6ce980c32e32603b6d9fc8b0cd1af1",
    ),
    (
        "net/kikoz/mcwroofs/objects/roofs/Lower",
        "1a3623f0588f0af5c852e8fe0e3a5020973392d471e2649a0d29dee3aab123c6",
    ),
    (
        "net/kikoz/mcwroofs/objects/roofs/Steep",
        "fd5a96a2c7e839ecba154688319c70472d8b9632a328f30ace94df2ecc4f2b52",
    ),
    (
        "net/kikoz/mcwroofs/objects/roofs/SteepRoof",
        "6985fca33c068b2aa15284b29195378f43f2a7f6f11c2d852413e8e06f27a315",
    ),
];
/// The properties of a sloped roof, all of which the override sets.
const PROPERTIES: [&str; 3] = ["facing", "half", "shape"];
/// The most distinct refusals, states and [`Case`]s a [`Tally`] keeps; later ones are only in the
/// totals.
const KEPT: usize = 256;
/// The call counted for a shape update without an exact answer.
const UNSHAPED: &str = "hotspot: shape update not answered";

/// One jar the pack loaded.
pub(crate) struct Member<'a> {
    pub(crate) id: &'a str,
    pub(crate) file: &'a str,
    pub(crate) bytes: &'a [u8],
}

/// Which of the pack's blocks have their Java placement, and what became of each placement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// The jar the blocks are of.
    jar: String,
    /// The blocks whose object runs [`OVERRIDE`].
    bound: Arc<BTreeSet<String>>,
    /// The bound blocks this mod could attach its part to.
    attached: usize,
    /// The jar's other registered blocks: how many, by why.
    not_bound: BTreeMap<String, usize>,
    /// Placements Java answered with a state, returned null for, threw out of, and did not answer.
    answered: usize,
    null: usize,
    threw: usize,
    refused: usize,
    /// Client predictions left to the server: no server of this process has that level.
    left_to_server: usize,
    /// The states Java answered, and why there was none, each with how often.
    states: BTreeMap<String, usize>,
    reasons: BTreeMap<String, usize>,
    /// What became of the shape updates.
    shape: Shape,
}

/// The shape updates of the bound blocks whose horizontal neighbour is of the same block; no other
/// is the JVM's. Each is in exactly one of `changed`, `unchanged`, `null`, `threw` and `refused`,
/// so those add up to `asked`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Shape {
    /// True only if the uncalled superclass path is also known to keep the state.
    super_keeps_state: bool,
    attached: usize,
    asked: usize,
    changed: usize,
    unchanged: usize,
    null: usize,
    threw: usize,
    refused: usize,
    /// Why the last three have no answer, each with how often.
    reasons: BTreeMap<String, usize>,
    /// The updates the JVM was asked, by what they were and gave.
    cases: BTreeMap<Case, Seen>,
    /// Those with a case past [`KEPT`].
    unlisted: usize,
    /// The updates kept without the mod's state, until [`drain`] adds them to `refused`.
    missed: Arc<Missed>,
}

/// One kind of shape update: the block's state and its neighbour's as the game handed them, and
/// what the block has now.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Case {
    state: String,
    direction: String,
    neighbour: String,
    outcome: &'static str,
    became: String,
}

/// How often a [`Case`] came, and where first and last.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    count: usize,
    first: (String, [i32; 3]),
    last: (String, [i32; 3]),
}

impl Shape {
    /// List `case`. `true` when it is new.
    fn list(&mut self, case: Case, dimension: &str, pos: [i32; 3]) -> bool {
        let at = (dimension.to_owned(), pos);
        if let Some(seen) = self.cases.get_mut(&case) {
            seen.count += 1;
            seen.last = at;
            return false;
        }
        if self.cases.len() >= KEPT {
            self.unlisted += 1;
            return false;
        }
        let seen = Seen {
            count: 1,
            first: at.clone(),
            last: at,
        };
        self.cases.insert(case, seen);
        true
    }

    fn json(&self) -> serde_json::Value {
        let overrides: Vec<String> = (REVIEWED.iter().skip(1))
            .map(|(class, _)| format!("{class}#updateShape"))
            .collect();
        let place =
            |(dimension, pos): &(String, [i32; 3])| json!({ "dimension": dimension, "pos": pos });
        let cases: Vec<serde_json::Value> = (self.cases.iter())
            .map(|(case, seen)| {
                json!({
                    "state": case.state,
                    "direction": case.direction,
                    "neighbour": case.neighbour,
                    "outcome": case.outcome,
                    "became": case.became,
                    "count": seen.count,
                    "first": place(&seen.first),
                    "last": place(&seen.last),
                })
            })
            .collect();
        json!({
            "overrides": overrides,
            "super_keeps_state": self.super_keeps_state,
            "attached": self.attached,
            "asked": self.asked,
            "changed": self.changed,
            "unchanged": self.unchanged,
            "null": self.null,
            "threw": self.threw,
            "refused": self.refused,
            "reasons": self.reasons,
            "cases": cases,
            "unlisted": self.unlisted,
        })
    }
}

/// Shape updates that kept their state because the mod's state could not be had. They are counted
/// here, outside that state, until someone who has it calls [`drain`].
#[derive(Debug, Default)]
pub(crate) struct Missed {
    this_thread: AtomicUsize,
    busy: AtomicUsize,
}

impl Missed {
    fn note(&self, why: NotLocked, block: &str) {
        let (count, text) = match why {
            NotLocked::ThisThread => (&self.this_thread, Self::THIS_THREAD),
            NotLocked::Busy => (&self.busy, Self::BUSY),
        };
        if count.fetch_add(1, Ordering::Relaxed) == 0 {
            log::warn!(
                "{LOG}: {block}: shape update not asked on HotSpot, its state stays: {text}"
            );
        }
    }

    const THIS_THREAD: &'static str =
        "not asked: the update came inside a call this mod made with its state held";
    const BUSY: &'static str = "not asked: another thread kept this mod's state";

    fn take(&self) -> [(&'static str, usize); 2] {
        [
            (
                Self::THIS_THREAD,
                self.this_thread.swap(0, Ordering::Relaxed),
            ),
            (Self::BUSY, self.busy.swap(0, Ordering::Relaxed)),
        ]
    }
}

impl PartialEq for Missed {
    fn eq(&self, other: &Self) -> bool {
        let counts = |missed: &Self| {
            [&missed.this_thread, &missed.busy].map(|count| count.load(Ordering::Relaxed))
        };
        counts(self) == counts(other)
    }
}

impl Eq for Missed {}

/// Add the updates kept without the mod's state ([`Missed`]) to the tally and to the host's counted
/// calls. Whoever reports or resets the counts calls it first.
pub(crate) fn drain(loaded: &mut LoadedJar) {
    let Some(placement) = &mut loaded.row.placement else {
        return;
    };
    let shape = &mut placement.shape;
    for (why, count) in shape.missed.take() {
        if count == 0 {
            continue;
        }
        shape.asked += count;
        shape.refused += count;
        *shape.reasons.entry(why.to_owned()).or_default() += count;
        for _ in 0..count {
            loaded.host.note_unknown_game_hook(UNSHAPED);
        }
        loaded.row.callback_unknown_host_calls += count;
    }
}

/// Require the actual loader of this session to have defined all five reviewed
/// classes from their original bytes. A missing digest also covers a woven class.
/// This asks for no new class and never invokes a mod method.
pub(crate) fn loaded_sources_match(env: &mut jni::JNIEnv<'_>) -> bool {
    use jni::objects::{JString, JValue};
    let check = env.with_local_frame(24, |env| -> jni::errors::Result<bool> {
        let loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")?
            .l()?;
        if loader.is_null() {
            return Ok(false);
        }
        for (name, digest) in REVIEWED {
            let name = env.new_string(name.replace('/', "."))?;
            let actual = env
                .call_method(
                    &loader,
                    "sourceDigest",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(name.as_ref())],
                )?
                .l()?;
            if actual.is_null() {
                return Ok(false);
            }
            let actual = JString::from(actual);
            let text: String = env.get_string(&actual)?.into();
            if text != digest {
                return Ok(false);
            }
        }
        Ok(true)
    });
    if let Err(error) = &check {
        let _ = env.exception_clear();
        log::warn!("{LOG}: could not verify the loaded roof classes: {error}");
    }
    check.unwrap_or(false)
}

impl Tally {
    /// Keep the jar check independent from the actual post-Mixin source check.
    pub(crate) fn confirm_loaded(&mut self, matched: bool, host: &runtime::StdHost) {
        const SHAPE_DESCRIPTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/LevelReader;Lnet/minecraft/world/level/ScheduledTickAccess;Lnet/minecraft/core/BlockPos;Lnet/minecraft/core/Direction;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/util/RandomSource;)Lnet/minecraft/world/level/block/state/BlockState;";
        if self.bound.is_empty() {
            return;
        }
        if !matched {
            let why = "loaded roof classes were missing, woven or unverified";
            *self.not_bound.entry(why.into()).or_default() += self.bound.len();
            self.bound = Arc::default();
            log::warn!("{LOG}: Java roof callbacks withheld: {why}");
            return;
        }
        // Only the unhandled directions or other block types reach super.
        // Keep those in java_not_run if a Mixin could change that branch.
        self.shape.super_keeps_state = [
            "net/minecraft/world/level/block/Block",
            "net/minecraft/world/level/block/state/BlockBehaviour",
        ]
        .iter()
        .all(|class| host.game_method_exact(class, "updateShape", SHAPE_DESCRIPTOR));
    }

    pub(crate) fn super_keeps_state(&self) -> bool {
        self.shape.super_keeps_state
    }

    /// Whether `block` has its Java placement.
    pub(crate) fn covers(&self, block: &str) -> bool {
        self.bound.contains(block)
    }

    /// The blocks a part belongs on.
    pub(crate) fn bound(&self) -> impl Iterator<Item = &str> {
        self.bound.iter().map(String::as_str)
    }

    /// Both parts are on `count` blocks.
    pub(crate) fn attached(&mut self, count: usize) {
        self.attached = count;
        self.shape.attached = count;
    }

    /// Where the shape part counts what it could not put in this tally.
    pub(crate) fn missed(&self) -> Arc<Missed> {
        Arc::clone(&self.shape.missed)
    }

    /// A tally that binds `blocks`, whatever they are.
    #[cfg(test)]
    pub(crate) fn of<const N: usize>(blocks: [&str; N]) -> Self {
        Self {
            bound: Arc::new(blocks.map(str::to_owned).into()),
            ..Self::default()
        }
    }

    pub(crate) fn json(&self) -> serde_json::Value {
        json!({
            "jar": self.jar,
            "override": OVERRIDE,
            "bound": self.bound.len(),
            "attached": self.attached,
            "not_bound": self.not_bound,
            "answered": self.answered,
            "null": self.null,
            "threw": self.threw,
            "refused": self.refused,
            "left_to_server": self.left_to_server,
            "states": self.states,
            "reasons": self.reasons,
            "shape": self.shape.json(),
        })
    }
}

/// Take the placement and the `updateShape` of `attached` blocks out of the report of Java that
/// does not run (`content.java_not_run`). A class with one block left out keeps them, one that
/// declares another neighbour method keeps that, and a class with nothing else to report goes.
pub(crate) fn delivered(
    classes: &mut Vec<runtime::UndeliveredBlockCode>,
    attached: &[String],
    super_keeps_state: bool,
) {
    classes.retain_mut(|class| {
        if !class.blocks.iter().all(|block| attached.contains(block)) {
            return true;
        }
        class.methods.remove("placement");
        if super_keeps_state && let Some(neighbours) = class.methods.get_mut("neighbours") {
            neighbours.retain(|method| *method != "updateShape");
            if neighbours.is_empty() {
                class.methods.remove("neighbours");
            }
        }
        !class.methods.is_empty() || !class.complete()
    });
}

/// Add one to `key`'s count. `true` the first time; `false` too when [`KEPT`] keys are held.
fn note(kept: &mut BTreeMap<String, usize>, key: String) -> bool {
    if let Some(count) = kept.get_mut(&key) {
        *count += 1;
        return false;
    }
    if kept.len() >= KEPT {
        return false;
    }
    kept.insert(key, 1);
    true
}

/// The blocks of the pack to bind, `None` when it has no [`MOD`] jar. `members` are the jars Fabric
/// loaded and `entries` everything their start registered.
pub(crate) fn select<'a>(
    members: impl Iterator<Item = Member<'a>>,
    entries: &[RegistryEntry],
) -> Option<Tally> {
    select_reviewed(members, entries, &REVIEWED)
}

/// [`select`] with injected digests, for the tests.
fn select_reviewed<'a>(
    members: impl Iterator<Item = Member<'a>>,
    entries: &[RegistryEntry],
    reviewed: &[(&str, &str)],
) -> Option<Tally> {
    let members: Vec<Member<'a>> = members.collect();
    let own = members.iter().find(|member| member.id == MOD)?;
    let refusal = unreviewed(own, &members, reviewed);
    // The first is the declaring class, which the jar registers no block of.
    let inherits = |class: &str| reviewed.iter().skip(1).any(|(name, _)| *name == class);
    let typed: BTreeSet<String> = runtime::content::declarations(entries)
        .iter()
        .filter(|declaration| declaration.is_block())
        .map(|declaration| declaration.id().to_owned())
        .collect();
    let blocks: Vec<&RegistryEntry> = entries
        .iter()
        .filter(|entry| {
            entry.registry == "minecraft:block"
                && (entry.id.split_once(':')).is_some_and(|(namespace, _)| namespace == MOD)
        })
        .collect();
    let mut times = BTreeMap::<&str, usize>::new();
    for entry in &blocks {
        *times.entry(entry.id.as_str()).or_default() += 1;
    }
    let mut bound = BTreeSet::new();
    let mut tally = Tally {
        jar: own.file.to_owned(),
        ..Tally::default()
    };
    for entry in blocks {
        let why = match object_class(&entry.value) {
            None => "its object is not one the jar built".to_owned(),
            Some(class) if !inherits(class) => {
                format!("{class}: its placement is not {OVERRIDE}")
            }
            Some(_) if times[entry.id.as_str()] > 1 => "registered more than once".to_owned(),
            Some(_) if !typed.contains(&entry.id) => "no typed block declaration".to_owned(),
            Some(_) => match &refusal {
                Some(why) => why.clone(),
                None => {
                    bound.insert(entry.id.clone());
                    continue;
                }
            },
        };
        *tally.not_bound.entry(why).or_default() += 1;
    }
    tally.bound = Arc::new(bound);
    Some(tally)
}

/// Why the classes in `own` are not the reviewed ones, `None` when they are, and no other jar of
/// the pack brings a class of the same name.
fn unreviewed(
    own: &Member<'_>,
    members: &[Member<'_>],
    reviewed: &[(&str, &str)],
) -> Option<String> {
    for member in members {
        let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(member.bytes)) else {
            return Some(format!("{} cannot be read", member.file));
        };
        let mine = std::ptr::eq(member, own);
        for (class, digest) in reviewed {
            let mut bytes = Vec::new();
            let found = match zip.by_name(&format!("{class}.class")) {
                Ok(mut file) => {
                    if std::io::copy(&mut file, &mut bytes).is_err() {
                        return Some(format!("{class} of {} cannot be read", member.file));
                    }
                    true
                }
                Err(_) => false,
            };
            match (mine, found) {
                (true, true) if format!("{:x}", Sha256::digest(&bytes)) == *digest => {}
                (true, true) => return Some(format!("{class} is not the reviewed one")),
                (true, false) => return Some(format!("{class} is not in the jar")),
                (false, true) => return Some(format!("{} has {class} too", member.file)),
                (false, false) => {}
            }
        }
    }
    None
}

/// The class of an object the pack's Java allocated: the `class` of its key `class#0n`, whose
/// leading zero marks the JVM's own numbering.
fn object_class(value: &Value) -> Option<&str> {
    let Value::Host(handle) = value else {
        return None;
    };
    let (class, serial) = handle.key().rsplit_once('#')?;
    (handle.kind() == HostKind::JarObject
        && serial.len() > 1
        && serial.starts_with('0')
        && serial.bytes().all(|byte| byte.is_ascii_digit()))
    .then_some(class)
}

/// The read-only level of either side.
fn view<'a>(level: &LevelSide<'a>) -> &'a dyn LevelHost {
    match level {
        LevelSide::Server(host) | LevelSide::Client(host) => *host,
    }
}

/// The jar (an index into `state.jars`) on HotSpot whose Java places the block of `current`.
/// `None` for every other block: the interpreter's path answers those as it always did.
pub(crate) fn covering(state: &State, level: &LevelSide<'_>, current: BlockState) -> Option<usize> {
    covering_block(state, view(level).state_block(current)?)
}

fn covering_block(state: &State, block: &str) -> Option<usize> {
    state.jars.iter().position(|jar| {
        let placement = jar.row.placement.as_ref();
        placement.is_some_and(|placement| placement.covers(block))
    })
}

/// The states Java may read: the clicked position's horizontal neighbours. One whose chunk is not
/// loaded is left out, because Sunrise would call it air; Java's read of it is then refused.
fn neighbours(level: &dyn LevelHost, [x, y, z]: [i32; 3]) -> BTreeMap<[i32; 3], ClickedState> {
    [(0, -1), (1, 0), (0, 1), (-1, 0)]
        .into_iter()
        .filter_map(|(dx, dz)| {
            let at = [x.checked_add(dx)?, y, z.checked_add(dz)?];
            if !level.is_loaded(at) {
                return None;
            }
            let state = level.state_string(level.block_state(at)?)?;
            Some((at, ClickedState::parse(&state)?))
        })
        .collect()
}

/// Answer the hook for a block [`covering`] found in `state.jars[at]`, by running its Java on the
/// JVM's owner thread while this thread waits.
pub(crate) fn answer(
    state: &mut State,
    at: usize,
    level: LevelSide<'_>,
    dimension: &str,
    current: BlockState,
    context: &PlacementContext,
) -> Option<Option<BlockState>> {
    let host = view(&level);
    let block = host.state_block(current)?.to_owned();
    // A guest's process has no server level for Java to be handed; the server's answer follows.
    if matches!(level, LevelSide::Client(_))
        && !state.levels.iter().any(|known| known.id == dimension)
    {
        if let Some(placement) = &mut state.jars[at].row.placement {
            placement.left_to_server += 1;
        }
        return None;
    }
    let facade = Arc::new(state.facade());
    let mut context = crate::placement_data(context);
    context.level = Value::Host(HostRef::new(
        HostKind::GameLevel,
        format!("game/level/{dimension}"),
    ));
    let states = neighbours(host, context.clicked_pos);
    let loaded = &mut state.jars[at];
    let before = loaded.host.unknown_host_call_count();
    let placed = crate::engine_hotspot::placement::place(loaded, &block, context, states, facade);
    let mut refused = None;
    let mut answer = None;
    let mut tally = loaded.row.placement.take().unwrap_or_default();
    match settle(&block, placed) {
        Settled::State(properties) => {
            let named = named(&block, &properties);
            let returned = (block.clone(), properties);
            answer = crate::finish_placement_state(level, &block, current, returned);
            if answer.is_some() {
                tally.answered += 1;
                if note(&mut tally.states, named.clone()) {
                    log::info!("{LOG}: {OVERRIDE} on HotSpot answered {named}");
                }
            } else {
                refused = Some(format!("the game does not take {named}"));
            }
        }
        Settled::Null => {
            tally.null += 1;
            answer = Some(None);
        }
        Settled::Threw(why) => {
            log::warn!("{LOG}: {block}: placement override threw on HotSpot: {why}; not placed");
            tally.threw += 1;
            note(&mut tally.reasons, format!("threw: {why}"));
            answer = Some(None);
        }
        Settled::Refused(why) => refused = Some(why),
    }
    if let Some(why) = refused {
        tally.refused += 1;
        if note(&mut tally.reasons, why.clone()) {
            log::warn!(
                "{LOG}: {block}: placement not answered on HotSpot, its template places it \
                 (logged once): {why}"
            );
        }
        // Counted once, by the bridge or here, so the pack never reads clean over it.
        if loaded.host.unknown_host_call_count() <= before {
            loaded
                .host
                .note_unknown_game_hook("hotspot: placement not answered");
        }
    }
    loaded.row.placement = Some(tally);
    loaded.row.callback_unknown_host_calls +=
        loaded.host.unknown_host_call_count().saturating_sub(before);
    answer
}

/// One shape update, as the game's hook tells it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Update<'a> {
    pub(crate) dimension: &'a str,
    pub(crate) pos: [i32; 3],
    /// The block's state. It may not be in the world yet, so the block at `pos` is never read.
    pub(crate) state: BlockState,
    pub(crate) direction: Direction,
    pub(crate) neighbour_pos: [i32; 3],
    /// The neighbour's state when the update was queued. The live one may be another by now, and
    /// Java is handed both: this as its argument, the live ones as the level's.
    pub(crate) neighbour: BlockState,
}

/// Answer the hook for a bound block by running its `updateShape` on the JVM's owner thread while
/// this thread waits. `None`, before any lock, for an update the reviewed Java hands up to
/// `BlockBehaviour` (see the module's docs).
///
/// It runs inside the game's `setBlock`, which this mod's own code may one day call with its state
/// held. The state is then left alone and the update keeps the block as it is ([`Missed`]); one held
/// elsewhere is waited for, up to `wait`.
pub(crate) fn reshape(
    shared: &StateHandle,
    missed: &Missed,
    wait: Duration,
    level: &dyn LevelHost,
    update: &Update<'_>,
) -> Option<BlockState> {
    if matches!(update.direction, Direction::Up | Direction::Down) {
        return None;
    }
    let block = level.state_block(update.state)?;
    if level.state_block(update.neighbour) != Some(block) {
        return None;
    }
    let mut state = match shared.lock_unheld(wait) {
        Ok(state) => state,
        Err(why) => {
            missed.note(why, block);
            return Some(update.state);
        }
    };
    let at = covering_block(&state, block)?;
    Some(run_reshape(&mut state, at, level, block, update))
}

/// [`reshape`] with the state in hand, for a block of `state.jars[at]`: the state the block has now.
fn run_reshape(
    state: &mut State,
    at: usize,
    level: &dyn LevelHost,
    block: &str,
    update: &Update<'_>,
) -> BlockState {
    let facade = Arc::new(state.facade());
    let loaded = &mut state.jars[at];
    drain(loaded);
    let before = loaded.host.unknown_host_call_count();
    let read = |state: BlockState| ClickedState::parse(&level.state_string(state)?);
    let (own, neighbour) = (read(update.state), read(update.neighbour));
    let text = |state: &Option<ClickedState>| {
        (state.as_ref()).map_or_else(
            || "(not named by the game)".to_owned(),
            |state| named(&state.block, &state.properties),
        )
    };
    let mut case = Case {
        state: text(&own),
        direction: format!("{:?}", update.direction).to_lowercase(),
        neighbour: text(&neighbour),
        outcome: "refused",
        became: text(&own),
    };
    let fixed = own.as_ref().map(|own| own.properties.clone());
    let placed = match (own, neighbour) {
        (Some(own), Some(neighbour)) => crate::engine_hotspot::placement::reshape(
            loaded,
            block,
            crate::engine_hotspot::placement::Reshape {
                level: Value::Host(HostRef::new(
                    HostKind::GameLevel,
                    format!("game/level/{}", update.dimension),
                )),
                pos: update.pos,
                neighbour_pos: update.neighbour_pos,
                direction: crate::placement_direction(update.direction),
                state: own,
                neighbour,
                states: neighbours(level, update.pos),
            },
            facade,
        ),
        _ => Placement::NotRun("the game does not name both states".to_owned()),
    };
    let mut now = update.state;
    let mut unanswered = None;
    let mut tally = loaded.row.placement.take().unwrap_or_default();
    let shape = &mut tally.shape;
    shape.asked += 1;
    match settle(block, placed) {
        Settled::State(properties) => {
            let answer = named(block, &properties);
            let kept = |name: &str| {
                (fixed.as_ref()).is_some_and(|own| own.get(name) == properties.get(name))
            };
            if !kept("facing") || !kept("half") {
                unanswered = Some(format!("Java changed more than the shape: {answer}"));
            } else {
                let returned = (block.to_owned(), properties);
                let side = LevelSide::Server(level);
                match crate::finish_placement_state(side, block, update.state, returned) {
                    Some(Some(state)) => {
                        now = state;
                        case.became = answer;
                    }
                    _ => unanswered = Some(format!("the game does not take {answer}")),
                }
            }
            if unanswered.is_some() {
                shape.refused += 1;
            } else if now == update.state {
                shape.unchanged += 1;
                case.outcome = "unchanged";
            } else {
                shape.changed += 1;
                case.outcome = "changed";
            }
        }
        Settled::Null => {
            shape.null += 1;
            case.outcome = "null";
            unanswered = Some("Java returned null".to_owned());
        }
        Settled::Threw(why) => {
            shape.threw += 1;
            case.outcome = "threw";
            unanswered = Some(format!("threw: {why}"));
        }
        Settled::Refused(why) => {
            shape.refused += 1;
            unanswered = Some(why);
        }
    }
    if let Some(why) = unanswered {
        if note(&mut shape.reasons, why.clone()) {
            log::warn!(
                "{LOG}: {block}: shape update not answered on HotSpot, its state stays \
                 (logged once): {why}"
            );
        }
        // Counted once, by the bridge or here. A null or a throw too: vanilla would not go on.
        if loaded.host.unknown_host_call_count() <= before {
            loaded.host.note_unknown_game_hook(UNSHAPED);
        }
    }
    let line = (case.outcome == "changed").then(|| {
        format!(
            "{} beside {} ({}) became {}",
            case.state, case.neighbour, case.direction, case.became
        )
    });
    if shape.list(case, update.dimension, update.pos)
        && let Some(line) = line
    {
        log::info!("{LOG}: updateShape on HotSpot: {line}");
    }
    loaded.row.placement = Some(tally);
    loaded.row.callback_unknown_host_calls +=
        loaded.host.unknown_host_call_count().saturating_sub(before);
    now
}

/// A placement's outcome once it is held against what a sloped roof can return.
#[derive(Debug, PartialEq, Eq)]
enum Settled {
    State(BTreeMap<String, String>),
    Null,
    Threw(String),
    Refused(String),
}

fn settle(block: &str, placed: Placement) -> Settled {
    match placed {
        Placement::State(state)
            if state.block == block && state.properties.keys().eq(PROPERTIES.iter()) =>
        {
            Settled::State(state.properties)
        }
        Placement::State(state) => Settled::Refused(format!(
            "Java returned {}, not a whole state of the block",
            named(&state.block, &state.properties)
        )),
        Placement::VanillaDefault(id) => Settled::Refused(format!("Java returned {id}")),
        Placement::Null => Settled::Null,
        Placement::Threw(why) => Settled::Threw(why),
        Placement::NotRun(why) => Settled::Refused(format!("not run: {why}")),
        Placement::Refused { why, .. } => Settled::Refused(why),
    }
}

/// `block[name=value,...]`, as `BlockStateParser.serialize` writes it.
fn named(block: &str, properties: &BTreeMap<String, String>) -> String {
    let listed: Vec<String> = properties
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    if listed.is_empty() {
        return block.to_owned();
    }
    format!("{block}[{}]", listed.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::RegistryDeclaration;

    #[test]
    fn missing_live_digests_withhold_both_roof_callbacks() {
        let host = runtime::StdHost::new();
        let mut row = Tally::of(["m:first", "m:second"]);
        row.confirm_loaded(true, &host);
        assert_eq!(row.bound().count(), 2);
        assert!(row.super_keeps_state());
        let mut refused = Tally::of(["m:first", "m:second"]);
        refused.confirm_loaded(false, &host);
        assert_eq!(refused.bound().count(), 0);
        assert_eq!(refused.not_bound.values().sum::<usize>(), 2);
        assert!(!refused.super_keeps_state());
    }

    use std::io::Write as _;

    const ROOF: &str = "net/kikoz/mcwroofs/objects/roofs/RoofBlock";
    const BASE: &str = "net/kikoz/mcwroofs/objects/roofs/BaseRoof";

    fn jar(classes: &[&str]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for class in classes {
            zip.start_file(
                format!("{class}.class"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(class.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn block(id: &str, class: &str, serial: &str) -> RegistryEntry {
        RegistryEntry {
            registry: "minecraft:block".to_owned(),
            id: id.to_owned(),
            value: Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("{class}#{serial}"),
            )),
            declaration: Some(RegistryDeclaration::Block {
                template: "minecraft:stone".to_owned(),
                properties: BTreeMap::new(),
                item: false,
            }),
        }
    }

    fn select_from(jars: &[(&str, Vec<u8>)], entries: &[RegistryEntry]) -> Option<Tally> {
        // The test classes' bytes are their own names.
        let digests: Vec<(&str, String)> = [ROOF, BASE]
            .map(|class| (class, format!("{:x}", Sha256::digest(class.as_bytes()))))
            .into();
        let reviewed: Vec<(&str, &str)> = digests
            .iter()
            .map(|(class, digest)| (*class, digest.as_str()))
            .collect();
        let members = jars.iter().map(|(id, bytes)| Member {
            id,
            file: id,
            bytes,
        });
        select_reviewed(members, entries, &reviewed)
    }

    #[test]
    fn only_the_reviewed_roofs_of_the_roofs_jar_are_bound() {
        let mut untyped = block("mcwroofs:untyped", BASE, "04");
        untyped.declaration = None;
        let mut text = block("mcwroofs:text", BASE, "05");
        text.value = Value::Ref(Some(format!("{BASE}#05")));
        let mut item = block("mcwroofs:item", BASE, "06");
        item.registry = "minecraft:item".to_owned();
        let entries = [
            block("mcwroofs:oak_roof", BASE, "01"),
            block(
                "mcwroofs:door",
                "net/minecraft/world/level/block/DoorBlock",
                "02",
            ),
            block(
                "mcwroofs:gutter",
                "net/kikoz/mcwroofs/objects/gutters/RainGutter",
                "03",
            ),
            untyped,
            text,
            item,
            // An interpreter's object, another mod's block of the class, and vanilla's own id.
            block("mcwroofs:interpreted", BASE, "7"),
            block("other:oak_roof", BASE, "08"),
            block("minecraft:oak_door", BASE, "09"),
            block("mcwroofs:twice", BASE, "010"),
            block("mcwroofs:twice", BASE, "011"),
        ];
        let tally = select_from(&[("mcwroofs", jar(&[ROOF, BASE]))], &entries).unwrap();
        assert_eq!(tally.bound().collect::<Vec<_>>(), ["mcwroofs:oak_roof"]);
        assert!(tally.covers("mcwroofs:oak_roof"));
        for other in ["mcwroofs:door", "other:oak_roof", "minecraft:oak_door"] {
            assert!(!tally.covers(other), "{other}");
        }
        assert_eq!(tally.not_bound.values().sum::<usize>(), 7);
        assert_eq!(tally.not_bound["registered more than once"], 2);
        assert_eq!(tally.not_bound["no typed block declaration"], 1);
        assert_eq!(tally.not_bound["its object is not one the jar built"], 2);
    }

    #[test]
    fn an_attached_placement_leaves_the_report_of_java_not_run() {
        let class =
            |name: &str, blocks: &[&str], what: &[&'static str]| runtime::UndeliveredBlockCode {
                class: name.to_owned(),
                base: "net/minecraft/world/level/block/Block".to_owned(),
                blocks: blocks.iter().map(|id| (*id).to_owned()).collect(),
                methods: what.iter().map(|what| (*what, vec!["method"])).collect(),
            };
        let mut classes = vec![
            class("Roof", &["m:a", "m:b"], &["placement", "shape"]),
            class("Only", &["m:a"], &["placement"]),
            class("Part", &["m:a", "m:c"], &["placement"]),
            class("Other", &["m:c"], &["placement", "use"]),
        ];
        delivered(&mut classes, &["m:a".to_owned(), "m:b".to_owned()], true);
        assert_eq!(
            classes,
            [
                class("Roof", &["m:a", "m:b"], &["shape"]),
                class("Part", &["m:a", "m:c"], &["placement"]),
                class("Other", &["m:c"], &["placement", "use"]),
            ]
        );
    }

    /// `updateShape` shares its group with methods that still don't run.
    #[test]
    fn only_update_shape_leaves_the_neighbour_methods_not_run() {
        let class = |methods: &[&'static str]| runtime::UndeliveredBlockCode {
            class: "Roof".to_owned(),
            base: "net/minecraft/world/level/block/Block".to_owned(),
            blocks: vec!["m:a".to_owned()],
            methods: BTreeMap::from([
                ("neighbours", methods.to_vec()),
                ("placement", vec!["getStateForPlacement"]),
            ]),
        };
        let left = |methods: &[&'static str]| {
            let mut classes = vec![class(methods)];
            delivered(&mut classes, &["m:a".to_owned()], true);
            classes.pop().map(|class| class.methods)
        };
        assert_eq!(left(&["updateShape"]), None);
        assert_eq!(
            left(&["neighborChanged", "updateShape"]),
            Some(BTreeMap::from([("neighbours", vec!["neighborChanged"])]))
        );
        // A block without its part keeps both in the report.
        let mut classes = vec![class(&["updateShape"])];
        delivered(&mut classes, &[], true);
        assert_eq!(classes, [class(&["updateShape"])]);
    }

    /// Past the cap a case is only counted, and the list says how many it leaves out.
    #[test]
    fn a_full_list_of_cases_says_what_it_leaves_out() {
        let case = |at: usize| Case {
            state: format!("m:roof[at={at}]"),
            direction: "north".to_owned(),
            neighbour: "m:roof".to_owned(),
            outcome: "unchanged",
            became: format!("m:roof[at={at}]"),
        };
        let mut shape = Shape::default();
        for at in 0..KEPT {
            assert!(shape.list(case(at), "m:level", [0, 0, 0]));
        }
        assert!(!shape.list(case(KEPT), "m:level", [0, 0, 0]));
        assert!(!shape.list(case(0), "m:level", [1, 2, 3]));
        let report = shape.json();
        assert_eq!(report["unlisted"], 1);
        assert_eq!(report["cases"].as_array().unwrap().len(), KEPT);
        let first = (report["cases"].as_array().unwrap().iter())
            .find(|case| case["state"] == "m:roof[at=0]")
            .unwrap();
        assert_eq!(first["count"], 2);
        assert_eq!(first["first"]["pos"], json!([0, 0, 0]));
        assert_eq!(first["last"]["pos"], json!([1, 2, 3]));
    }

    #[test]
    fn a_changed_or_doubled_class_binds_nothing_and_says_why() {
        let entries = [block("mcwroofs:oak_roof", BASE, "01")];
        let refused = |jars: &[(&str, Vec<u8>)]| {
            let tally = select_from(jars, &entries).unwrap();
            assert_eq!(tally.bound().count(), 0);
            tally.not_bound.into_keys().next().unwrap()
        };
        let good = || jar(&[ROOF, BASE]);
        assert!(refused(&[("mcwroofs", jar(&[ROOF]))]).contains("is not in the jar"));
        assert!(refused(&[("mcwroofs", b"no zip".to_vec())]).contains("cannot be read"));
        assert!(
            refused(&[("mcwroofs", good()), ("other", jar(&[BASE]))]).contains("other has"),
            "a second copy of the class"
        );
        // Another build of the class: the real digests against the test's bytes.
        let bytes = good();
        let member = Member {
            id: MOD,
            file: "roofs.jar",
            bytes: &bytes,
        };
        let tally = select([member].into_iter(), &entries).unwrap();
        assert_eq!(tally.bound().count(), 0);
        assert!(
            tally
                .not_bound
                .keys()
                .all(|why| why.contains("not the reviewed one"))
        );
        // No Macaw's Roofs, no tally, even for a pack that registers in its namespace.
        assert_eq!(select_from(&[("other", good())], &entries), None);
    }

    /// The pinned jar's own bytes: `MCWROOFS_JAR` names mcw-roofs-2.3.3-mc26.3fabric.jar.
    #[test]
    fn the_real_jar_has_the_reviewed_classes() {
        let Some(path) = std::env::var_os("MCWROOFS_JAR") else {
            eprintln!("MCWROOFS_JAR is unset; the reviewed classes were not compared");
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let entries: Vec<RegistryEntry> = REVIEWED[1..]
            .iter()
            .enumerate()
            .map(|(at, (class, _))| block(&format!("mcwroofs:roof_{at}"), class, "01"))
            .collect();
        let member = Member {
            id: MOD,
            file: "roofs.jar",
            bytes: &bytes,
        };
        let tally = select([member].into_iter(), &entries).unwrap();
        assert_eq!(tally.bound().count(), 4, "{:?}", tally.not_bound);
    }

    #[test]
    fn only_a_whole_state_of_the_block_itself_is_an_answer() {
        let roof = "mcwroofs:oak_roof";
        let state = |text: &str| Placement::State(ClickedState::parse(text).unwrap());
        let whole = "mcwroofs:oak_roof[facing=east,half=top,shape=inner_left]";
        let Settled::State(properties) = settle(roof, state(whole)) else {
            panic!("a whole state is an answer");
        };
        assert_eq!(named(roof, &properties), whole);
        for other in [
            state("mcwroofs:oak_roof"),
            state("mcwroofs:oak_roof[facing=east,half=top]"),
            state("mcwroofs:oak_roof[facing=east,half=top,shape=straight,water=false]"),
            state("mcwroofs:birch_roof[facing=east,half=top,shape=straight]"),
            Placement::VanillaDefault("minecraft:stone".into()),
            Placement::NotRun("not a pack block".into()),
            Placement::Refused {
                why: "gap".into(),
                counted: 1,
            },
        ] {
            assert!(matches!(settle(roof, other), Settled::Refused(_)));
        }
        assert_eq!(settle(roof, Placement::Null), Settled::Null);
        assert_eq!(
            settle(roof, Placement::Threw("x".into())),
            Settled::Threw("x".into())
        );
    }
}
