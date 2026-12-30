//! What happened in the launch, as Fabric Loader's own calls told it, and the ways it can end.
//!
//! `Gate`'s natives write here, from whichever thread runs `invokeEntrypoints`. Three things end a
//! launch from inside the JVM: the stop, a refusal, and the JVM's exit hook. Each hands one
//! [`Event`] to the process's first thread and then keeps its own thread for good.

use super::jvmti;
use super::stop::{self, AtStop};
use jni::objects::{GlobalRef, JClass, JObjectArray, JString};
use jni::{JNIEnv, NativeMethod};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// How a launch ended, or what its shutdown then did.
pub(super) enum Event {
    /// The game's `main` is past its entrypoints and its registry freeze, and Rust has its thread.
    Stopped(Box<AtStop>),
    /// `KnotServer.main` returned: the game's own `main` came to an end before the stop, which is
    /// what it does when an entrypoint throws.
    Returned,
    /// `KnotServer.main` threw.
    Threw(String),
    /// `System.exit` or `Runtime.halt`, on any thread.
    Exited(i32),
    /// Decaf could not make its own part sure.
    Refused(String),
    /// The launch did not get as far as `KnotServer.main`.
    NoJvm(String),
}

/// One link of a thrown exception's cause chain.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Thrown {
    pub class: String,
    pub message: String,
    pub frames: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Outcome {
    Running,
    Returned,
    Threw(Vec<Thrown>),
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub stage: String,
    pub provider: String,
    pub definition: String,
    /// How many `invokeEntrypoints` calls enclose this entrypoint's own.
    pub depth: usize,
    pub thread: String,
    pub started_ms: f64,
    pub ms: Option<f64>,
    pub outcome: Outcome,
}

#[derive(Clone, Debug)]
pub(super) struct Stage {
    pub name: String,
    pub depth: usize,
    pub started_ms: f64,
    pub ended_ms: Option<f64>,
    pub threw: bool,
    /// `VmRSS` when it ended, KiB.
    pub rss_kib: Option<u64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Stage(usize),
    Entry(usize),
}

/// Everything recorded so far.
#[derive(Default)]
pub(super) struct Record {
    pub stages: Vec<Stage>,
    pub entries: Vec<Entry>,
    open: HashMap<ThreadId, Vec<Frame>>,
    /// The stage each thread ended last.
    ended: HashMap<ThreadId, usize>,
    pub jvm_create: Option<Duration>,
    /// Classes whose definition carries Decaf's change.
    pub changed: Vec<&'static str>,
    /// `Patch.main`'s rows about the game's `Main`.
    pub main: Vec<String>,
    /// The game's class loader.
    game: Option<GlobalRef>,
    keys: Option<String>,
    data_packs: Option<super::data::Measure>,
    pub stopped: bool,
}

impl Record {
    fn stage(&mut self, thread: ThreadId, name: String, now: f64) {
        let open = self.open.entry(thread).or_default();
        let depth = open.iter().filter(|f| matches!(f, Frame::Stage(_))).count();
        open.push(Frame::Stage(self.stages.len()));
        self.stages.push(Stage {
            name,
            depth,
            started_ms: now,
            ended_ms: None,
            threw: false,
            rss_kib: None,
        });
    }

    fn stage_done(
        &mut self,
        thread: ThreadId,
        threw: bool,
        now: f64,
        rss_kib: u64,
    ) -> Result<(), String> {
        match self.open.entry(thread).or_default().pop() {
            Some(Frame::Stage(at)) => {
                let stage = &mut self.stages[at];
                stage.ended_ms = Some(now);
                stage.threw = threw;
                stage.rss_kib = Some(rss_kib);
                self.ended.insert(thread, at);
                Ok(())
            }
            _ => Err("an entrypoint stage ended that this thread is not in".into()),
        }
    }

    fn enter(
        &mut self,
        thread: ThreadId,
        thread_name: String,
        provider: String,
        definition: String,
        now: f64,
    ) -> Result<(), String> {
        let open = self.open.entry(thread).or_default();
        let Some(&Frame::Stage(stage)) = open.last() else {
            return Err(format!("entrypoint {definition} is in no stage"));
        };
        open.push(Frame::Entry(self.entries.len()));
        self.entries.push(Entry {
            stage: self.stages[stage].name.clone(),
            provider,
            definition,
            depth: self.stages[stage].depth,
            thread: thread_name,
            started_ms: now,
            ms: None,
            outcome: Outcome::Running,
        });
        Ok(())
    }

    fn done(&mut self, thread: ThreadId, outcome: Outcome, now: f64) -> Result<(), String> {
        match self.open.entry(thread).or_default().pop() {
            Some(Frame::Entry(at)) => {
                let entry = &mut self.entries[at];
                entry.ms = Some(now - entry.started_ms);
                entry.outcome = outcome;
                Ok(())
            }
            _ => Err("an entrypoint ended that this thread is not in".into()),
        }
    }

    /// Whether this thread is where Fabric's hook leaves the game's `main`: the last stage it ran
    /// is `server`, which returned, and it is inside no stage. `Gate.stop` is public, so its caller
    /// is checked.
    fn may_stop(&self, thread: ThreadId) -> Result<(), String> {
        let open = self.open.get(&thread).is_some_and(|open| !open.is_empty());
        let server = self.ended.get(&thread).is_some_and(|&at| {
            let stage = &self.stages[at];
            stage.name == "server" && stage.depth == 0 && !stage.threw
        });
        if self.stopped {
            Err("the stop was reached twice".into())
        } else if open || !server {
            Err("the stop was reached from another place than the game's main after its server entrypoints".into())
        } else {
            Ok(())
        }
    }
}

struct Shared {
    started: Option<Instant>,
    events: Option<Sender<Event>>,
    record: Record,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn shared() -> MutexGuard<'static, Option<Shared>> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Begin the one launch of this process.
pub(super) fn start(started: Instant) -> Receiver<Event> {
    let (events, received) = channel();
    *shared() = Some(Shared {
        started: Some(started),
        events: Some(events),
        record: Record::default(),
    });
    received
}

/// The record, for the report. The launch may still write to it afterwards, unseen.
pub(super) fn read<T>(read: impl FnOnce(&Record) -> T) -> Option<T> {
    shared().as_ref().map(|s| read(&s.record))
}

fn write<T>(write: impl FnOnce(&mut Record, f64) -> T) -> Result<T, String> {
    let mut shared = shared();
    let shared = shared.as_mut().ok_or("no launch is running")?;
    let now = shared
        .started
        .map_or(0.0, |s| s.elapsed().as_secs_f64() * 1e3);
    Ok(write(&mut shared.record, now))
}

pub(super) fn send(event: Event) {
    if let Some(events) = shared().as_ref().and_then(|s| s.events.as_ref()) {
        let _ = events.send(event);
    }
}

/// Keep this thread in Rust for good.
pub(super) fn park() -> ! {
    loop {
        // SAFETY: waits for a signal; the JVM's own handlers may run and return.
        unsafe { libc::pause() };
    }
}

pub(super) fn jvm_created(took: Duration) {
    let _ = write(|record, _| record.jvm_create = Some(took));
}

pub(super) fn changed(class: &'static str) {
    let _ = write(|record, _| record.changed.push(class));
}

pub(super) fn is_changed(class: &str) -> bool {
    read(|record| record.changed.contains(&class)).unwrap_or(false)
}

pub(super) fn checked(rows: Vec<String>, game: GlobalRef) {
    let _ = write(|record, _| {
        record.main = rows;
        record.game = Some(game);
    });
}

/// Run one native's body. Whatever goes wrong in it ends the launch here: the caller is Java code
/// that must not go on past a step Decaf did not see.
pub(super) fn guarded(body: impl FnOnce() -> Result<(), String>) {
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    let why = match ran {
        Ok(Ok(())) => return,
        Ok(Err(why)) => why,
        Err(_) => "a native of the launch panicked".into(),
    };
    send(Event::Refused(why));
    park()
}

/// The JVM's `exit` hook, called for `System.exit` and `Runtime.halt` alike once the shutdown
/// hooks are done, with every Java thread at a safepoint. It does not return, so the JVM never
/// ends the process and the report can still be written.
pub(super) extern "C" fn exit_hook(code: i32) {
    send(Event::Exited(code));
    park()
}

/// Bind `Gate`'s natives.
pub(super) fn register(
    env: &mut JNIEnv,
    gate: &str,
    keys: Option<String>,
    data_packs: Option<super::data::Measure>,
) -> Result<(), String> {
    write(|record, _| (record.keys, record.data_packs) = (keys, data_packs))?;
    let native = |name: &str, sig: &str, function: *mut c_void| NativeMethod {
        name: name.into(),
        sig: sig.into(),
        fn_ptr: function,
    };
    env.register_native_methods(
        gate,
        &[
            native("stage", "(Ljava/lang/String;)V", stage as *mut c_void),
            native("stageEnd", "()V", stage_end as *mut c_void),
            native("stageThrew", "()V", stage_threw as *mut c_void),
            native(
                "enter",
                "(Ljava/lang/String;Ljava/lang/String;)V",
                enter as *mut c_void,
            ),
            native("returned", "()V", returned as *mut c_void),
            native("threwRows", "([Ljava/lang/String;)V", threw as *mut c_void),
            native("stop", "()V", reached_stop as *mut c_void),
        ],
    )
    .map_err(|e| format!("binding {gate}: {e}: {}", crate::hotspot::java_error(env)))
}

fn text(env: &mut JNIEnv, from: &JString) -> Result<String, String> {
    if from.is_null() {
        return Ok(String::new());
    }
    Ok(env.get_string(from).map_err(|e| e.to_string())?.into())
}

fn me() -> ThreadId {
    std::thread::current().id()
}

extern "system" fn stage(mut env: JNIEnv, _: JClass, name: JString) {
    guarded(|| {
        let name = text(&mut env, &name)?;
        write(|record, now| record.stage(me(), name, now))
    });
}

extern "system" fn stage_end(_: JNIEnv, _: JClass) {
    guarded(|| write(|record, now| record.stage_done(me(), false, now, crate::hotspot::rss().0))?);
}

extern "system" fn stage_threw(_: JNIEnv, _: JClass) {
    guarded(|| write(|record, now| record.stage_done(me(), true, now, crate::hotspot::rss().0))?);
}

extern "system" fn enter(mut env: JNIEnv, _: JClass, provider: JString, definition: JString) {
    guarded(|| {
        let provider = text(&mut env, &provider)?;
        let definition = text(&mut env, &definition)?;
        let thread = thread_name(&mut env)?;
        write(|record, now| record.enter(me(), thread, provider, definition, now))?
    });
}

fn thread_name(env: &mut JNIEnv) -> Result<String, String> {
    let name = env
        .call_static_method(
            "java/lang/Thread",
            "currentThread",
            "()Ljava/lang/Thread;",
            &[],
        )
        .and_then(|v| v.l())
        .and_then(|t| env.call_method(t, "getName", "()Ljava/lang/String;", &[]))
        .and_then(|v| v.l())
        .map_err(|_| crate::hotspot::java_error(env))?;
    text(env, &JString::from(name))
}

extern "system" fn returned(_: JNIEnv, _: JClass) {
    guarded(|| write(|record, now| record.done(me(), Outcome::Returned, now))?);
}

extern "system" fn threw(mut env: JNIEnv, _: JClass, rows: JObjectArray) {
    guarded(|| {
        let rows = jvmti::strings(&mut env, rows.into())?;
        write(|record, now| record.done(me(), Outcome::Threw(chain(&rows)), now))?
    });
}

/// `Gate.threw`'s rows as a cause chain.
fn chain(rows: &[String]) -> Vec<Thrown> {
    let mut links: Vec<Thrown> = Vec::new();
    for row in rows {
        let (kind, text) = row.split_once(' ').unwrap_or((row, ""));
        if kind == "class" || links.is_empty() {
            links.push(Thrown::default());
        }
        let link = links.last_mut().expect("a link");
        match kind {
            "class" => link.class = text.into(),
            "message" => link.message = text.into(),
            _ => link.frames.push(text.into()),
        }
    }
    links
}

/// `Gate.stop`: the end of the launch. What Rust wants of the JVM is read here, on the main
/// thread, below every frame of the game; then the thread stays.
extern "system" fn reached_stop(mut env: JNIEnv, _: JClass) {
    guarded(|| {
        let (game, keys, data, now) = write(|record, now| {
            record.may_stop(me())?;
            record.stopped = true;
            let game = record
                .game
                .clone()
                .ok_or("the game's Main was never checked")?;
            Ok::<_, String>((game, record.keys.clone(), record.data_packs, now))
        })??;
        let read = stop::at_stop(&mut env, game.as_obj(), keys.as_deref(), data, now)?;
        send(Event::Stopped(Box::new(read)));
        Ok(())
    });
    park()
}
