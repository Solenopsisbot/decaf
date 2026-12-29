//! Which game classes the JVM has initialized, and when, up to the end of `preLaunch`.
//!
//! The trace is part of `--fabric-epoch-ladder` and report only (`fabric_game_initialization`). No
//! answer, mark or refusal reads it, and nothing is recorded without the flag. The one thing here
//! that decides is [`possible_game_use`], which `--fabric-hold-bootstrap-effects` asks.
//!
//! A shim's `<clinit>` does not cross the bridge, so the ladder cannot see a silent
//! initialization (an enum constant, `Class.forName`, a mod subclass). JVMTI can, without
//! causing one. It has no event for it, so this samples: at named stages, and in each native a
//! modelled file operation reaches, before that operation is decided.
//!
//! - **An unread status is never "not initialized".** A sample that JVMTI refused, or read only in
//!   part, says `unknown` unless it did find an initialized class.
//! - `none_reported` is JVMTI's word. An initializer still running is not reported.
//! - A class stays initialized, so a complete sample with none covers the samples before it,
//!   scanned or not. Only a class unloaded in between escapes it.
//! - The order of the names within one sample is not known.

use crate::hotspot::bridge::hold_causes::{Cause, Causes, Seen};
use crate::hotspot::facts::Facts;
use crate::runtime::MethodRef;
use crate::runtime::cow_io::FilesChange;
use jni::JNIEnv;
use jni::objects::JObject;
use jni::sys::{jclass, jint, jobject};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// File operations scanned in each phase. The later phase has its own budget, so a busy
/// selection cannot hide a `preLaunch` write.
const FILE_SCANS: usize = 256;
/// Stage samples kept.
const STAGE_SCANS: usize = 64;
/// New names kept in one sample, for each set of classes.
const NAMES: usize = 64;
/// Distinct bridge crossings kept, by stage, kind and member.
const CROSSINGS: usize = 512;
/// Changed paths kept from the bootstrap pass.
const PATHS: usize = 256;
/// Bytes kept of one class, member or stage name.
const TEXT: usize = 512;

static ON: AtomicBool = AtomicBool::new(false);
/// How many traces were started.
static TRACES: AtomicU64 = AtomicU64::new(0);
static TRACE: Mutex<Option<Trace>> = Mutex::new(None);
static BOOTSTRAP: Mutex<Option<FilesChange>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Open = 0,
    PreLaunch = 1,
}

impl Phase {
    fn text(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::PreLaunch => "preLaunch",
        }
    }
}

/// How Java reached the bridge. A `Fast*` crossing is also counted as a [`Crossing::Call`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Crossing {
    Call,
    /// A fast path whose route the epoch rules noted.
    FastNoted,
    /// A fast path after the root was unknown (the ladder's `unnamed_fast_calls`).
    FastUnnamed,
    StaticRead,
    FieldRead,
}

impl Crossing {
    fn text(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::FastNoted => "fast_call_noted",
            Self::FastUnnamed => "fast_call_unnamed",
            Self::StaticRead => "static_read",
            Self::FieldRead => "field_read",
        }
    }
}

/// JVMTI's class status bits.
const INITIALIZED: jint = 4;
const ERROR: jint = 8;

/// The two types an Axiom launch asks the loader for, then each type their members, nests and inner
/// classes name, by the pinned shims' bytes. Reflection should reach no further game class from the
/// first two without loading one of the others. Report only: no decision reads which are loaded.
const RELOAD_LISTENER: [&str; 6] = [
    "net/fabricmc/fabric/api/resource/IdentifiableResourceReloadListener",
    "net/minecraft/server/packs/resources/PreparableReloadListener",
    "net/minecraft/resources/Identifier",
    "net/minecraft/server/packs/resources/PreparableReloadListener$PreparationBarrier",
    "net/minecraft/server/packs/resources/PreparableReloadListener$SharedState",
    "net/minecraft/server/packs/resources/PreparableReloadListener$StateKey",
];

/// What one scan found in one set of classes.
#[derive(Debug, Default)]
struct Found {
    loaded: u64,
    initialized: Vec<String>,
    /// Their initializer threw. It ran, so it counts as a trigger.
    failed: Vec<String>,
    status_unread: u64,
}

impl Found {
    fn add(&mut self, name: String, status: Result<jint, jint>) {
        self.loaded += 1;
        match status {
            Ok(status) if status & ERROR != 0 => self.failed.push(name),
            Ok(status) if status & INITIALIZED != 0 => self.initialized.push(name),
            Ok(_) => {}
            Err(_) => self.status_unread += 1,
        }
    }

    fn state(&self, complete: bool) -> &'static str {
        if !self.initialized.is_empty() || !self.failed.is_empty() {
            "initialized"
        } else if complete && self.status_unread == 0 {
            "none_reported"
        } else {
            "unknown"
        }
    }
}

#[derive(Debug, Default)]
struct Scan {
    /// Why the class list could not be read at all.
    error: Option<String>,
    /// Loaded classes in the JVM, arrays included.
    classes: u64,
    /// Classes whose name could not be read: any of them may be a game class.
    names_unread: u64,
    /// Whether the shim facts were there to name the second set.
    facts: bool,
    minecraft: Found,
    other_shims: Found,
    /// Which of [`RELOAD_LISTENER`] are loaded, whatever their status and loader.
    reload_listener: BTreeSet<&'static str>,
}

impl Scan {
    fn loaded(&mut self, signature: &str) {
        let name = signature
            .strip_prefix('L')
            .and_then(|name| name.strip_suffix(';'));
        self.reload_listener
            .extend(RELOAD_LISTENER.iter().find(|known| Some(**known) == name));
    }

    fn unavailable(why: String) -> Self {
        Self {
            error: Some(why),
            ..Self::default()
        }
    }

    fn listed(&self) -> bool {
        self.error.is_none() && self.names_unread == 0
    }
}

struct FileOperation {
    member: String,
    /// Null when the file model named none, or one outside the virtual game.
    path: Option<String>,
    worker: bool,
    /// `None` when the operation ended before the model answered or counted it.
    counted: Option<bool>,
}

struct Sample {
    stage: usize,
    phase: Phase,
    file: Option<FileOperation>,
    scan: Scan,
    /// The names no earlier sample had, for `minecraft` and `other_shims`.
    new: [Vec<String>; 2],
    new_total: [u64; 2],
}

struct Skipped {
    count: u64,
    first: Option<(usize, String)>,
}

struct CrossingRow {
    stage: usize,
    kind: Crossing,
    id: jint,
    count: u64,
}

struct Trace {
    facts: Option<Arc<Facts>>,
    phase: Phase,
    /// Stage labels. A sample and a crossing belong to the last one before them.
    stages: Vec<String>,
    stages_skipped: u64,
    samples: Vec<Sample>,
    file_scans: [usize; 2],
    skipped: [Skipped; 2],
    seen: BTreeSet<String>,
    crossings: Vec<CrossingRow>,
    crossing_index: HashMap<(usize, Crossing, jint), usize>,
    crossings_dropped: u64,
    java_signal: Option<(usize, String)>,
    count_signals: std::collections::BTreeMap<(usize, String), u64>,
    signals_dropped: u64,
    causes: Causes,
    scanning: Duration,
    closed: bool,
}

impl Trace {
    fn new(facts: Option<Arc<Facts>>) -> Self {
        let none = || Skipped {
            count: 0,
            first: None,
        };
        Self {
            facts,
            phase: Phase::Open,
            stages: Vec::new(),
            stages_skipped: 0,
            samples: Vec::new(),
            file_scans: [0; 2],
            skipped: [none(), none()],
            seen: BTreeSet::new(),
            crossings: Vec::new(),
            crossing_index: HashMap::new(),
            crossings_dropped: 0,
            java_signal: None,
            count_signals: Default::default(),
            signals_dropped: 0,
            causes: Causes::new(TRACES.fetch_add(1, Ordering::Relaxed)),
            scanning: Duration::ZERO,
            closed: false,
        }
    }

    fn stage_now(&self) -> usize {
        self.stages.len().saturating_sub(1)
    }

    fn stage(&mut self, phase: Phase, label: &str, scan: impl FnOnce(Option<&Facts>) -> Scan) {
        self.phase = phase;
        if self.stages.len() == STAGE_SCANS {
            self.stages_skipped += 1;
            return;
        }
        self.stages.push(bounded(label));
        self.sample(None, scan);
    }

    fn file_operation(
        &mut self,
        member: String,
        worker: bool,
        scan: impl FnOnce(Option<&Facts>) -> Scan,
    ) -> Option<usize> {
        let phase = self.phase as usize;
        if self.file_scans[phase] == FILE_SCANS {
            let stage = self.stage_now();
            let skipped = &mut self.skipped[phase];
            skipped.count += 1;
            skipped.first.get_or_insert((stage, member));
            return None;
        }
        self.file_scans[phase] += 1;
        let file = FileOperation {
            member,
            path: None,
            worker,
            counted: None,
        };
        Some(self.sample(Some(file), scan))
    }

    fn sample(
        &mut self,
        file: Option<FileOperation>,
        scan: impl FnOnce(Option<&Facts>) -> Scan,
    ) -> usize {
        let start = Instant::now();
        let scan = scan(self.facts.as_deref());
        self.scanning += start.elapsed();
        let mut new = [Vec::new(), Vec::new()];
        let mut new_total = [0; 2];
        for (set, found) in [&scan.minecraft, &scan.other_shims].into_iter().enumerate() {
            for name in found.initialized.iter().chain(&found.failed) {
                if self.seen.insert(name.clone()) {
                    new_total[set] += 1;
                    if new[set].len() < NAMES {
                        new[set].push(bounded(name));
                    }
                }
            }
        }
        self.samples.push(Sample {
            stage: self.stage_now(),
            phase: self.phase,
            file,
            scan,
            new,
            new_total,
        });
        self.samples.len() - 1
    }

    fn crossing(&mut self, kind: Crossing, id: jint) {
        let stage = self.stage_now();
        if let Some(at) = self.crossing_index.get(&(stage, kind, id)) {
            self.crossings[*at].count += 1;
        } else if self.crossings.len() < CROSSINGS {
            self.crossing_index
                .insert((stage, kind, id), self.crossings.len());
            self.crossings.push(CrossingRow {
                stage,
                kind,
                id,
                count: 1,
            });
        } else {
            self.crossings_dropped += 1;
        }
    }

    fn count_signal(&mut self, why: &str) {
        let key = (self.stage_now(), bounded(why));
        if let Some(n) = self.count_signals.get_mut(&key) {
            *n += 1;
        } else if self.count_signals.len() < CROSSINGS {
            self.count_signals.insert(key, 1);
        } else {
            self.signals_dropped += 1;
        }
    }

    fn json(&self, member: impl Fn(jint) -> String) -> Value {
        let state = |sample: &Sample| sample.scan.minecraft.state(sample.scan.listed());
        let stage = |at: usize| self.stages.get(at);
        let found = |found: &Found, new: &[String], new_total: u64, complete: bool| {
            json!({
                "state": found.state(complete),
                "loaded": found.loaded,
                "initialized": found.initialized.len(),
                "initializer_failed": found.failed.len(),
                "status_unread": found.status_unread,
                "new_names": new,
                "new_total": new_total,
            })
        };
        let first = self
            .samples
            .iter()
            .position(|sample| state(sample) == "initialized");
        let incomplete = |sample: &Sample| {
            !sample.scan.listed()
                || !sample.scan.facts
                || sample.scan.minecraft.status_unread + sample.scan.other_shims.status_unread != 0
        };
        let not_scanned = [Phase::Open, Phase::PreLaunch].map(|phase| {
            let skipped = &self.skipped[phase as usize];
            json!({
                "phase": phase.text(),
                "count": skipped.count,
                "first": skipped.first.as_ref().map(|(at, member)| json!({
                    "stage": stage(*at), "member": member,
                })),
            })
        });
        json!({
            "samples": self.samples.iter().enumerate().map(|(seq, sample)| json!({
                "seq": seq,
                "phase": sample.phase.text(),
                "stage": stage(sample.stage),
                "file_operation": sample.file.as_ref().map(|file| json!({
                    "member": file.member,
                    "path": file.path,
                    "worker": file.worker,
                    "counted": file.counted,
                })),
                "error": sample.scan.error,
                "loaded_classes": sample.scan.classes,
                "names_unread": sample.scan.names_unread,
                "minecraft": found(&sample.scan.minecraft, &sample.new[0], sample.new_total[0],
                    sample.scan.listed()),
                "other_shims": found(&sample.scan.other_shims, &sample.new[1],
                    sample.new_total[1], sample.scan.listed() && sample.scan.facts),
                // Null: the class list is incomplete, so an absent name proves nothing.
                "reload_listener_loaded": sample.scan.listed()
                    .then_some(&sample.scan.reload_listener),
            })).collect::<Vec<_>>(),
            // Null: no sample found one. That alone does not say that none was initialized.
            "first_minecraft": first.map(|seq| json!({
                "seq": seq,
                "stage": stage(self.samples[seq].stage),
                // It happened after this sample. Null: no complete sample came before.
                "after_seq": self.samples[..seq].iter()
                    .rposition(|sample| state(sample) == "none_reported"),
                "names": self.samples[seq].new[0],
                "total": self.samples[seq].new_total[0],
                "order_known": false,
            })),
            "pre_launch_output_streams": self.samples.iter().enumerate()
                .filter(|(_, sample)| sample.phase == Phase::PreLaunch)
                .filter_map(|(seq, sample)| Some((seq, sample, sample.file.as_ref()?)))
                .filter(|(_, _, file)| {
                    file.member.starts_with("java/nio/file/Files#newOutputStream(")
                })
                .map(|(seq, sample, file)| json!({
                    "seq": seq,
                    "stage": stage(sample.stage),
                    "path": file.path,
                    "worker": file.worker,
                    "counted": file.counted,
                    "minecraft": state(sample),
                })).collect::<Vec<_>>(),
            "first_java_signal": self.java_signal.as_ref().map(|(at, cause)| json!({
                "observed_by": stage(*at), "cause": cause
            })),
            "count_signals": self.count_signals.iter().map(|((at, why), n)| json!({
                "stage": stage(*at), "reason": why, "count": n
            })).collect::<Vec<_>>(),
            // `hold_causes::report` moves this to a report of its own.
            "hold_triggers": self.causes.json(&self.stages, &member),
            "crossings": self.crossings.iter().map(|row| json!({
                "stage": stage(row.stage),
                "route": row.id,
                "kind": row.kind.text(),
                "member": bounded(&member(row.id)),
                "count": row.count,
            })).collect::<Vec<_>>(),
            "gaps": {
                "window_closed": self.closed,
                "incomplete_samples": self.samples.iter().enumerate()
                    .filter(|(_, sample)| incomplete(sample)).map(|(seq, _)| seq)
                    .collect::<Vec<_>>(),
                "file_operations_not_scanned": not_scanned,
                "stage_samples_not_taken": self.stages_skipped,
                "crossings_dropped": self.crossings_dropped,
                "count_signals_dropped": self.signals_dropped,
                "never_observed": [
                    "an initializer that is still running",
                    "the order of the names in one sample",
                    "a class initialized and unloaded between two samples",
                    "a file call counted in Java without reaching the file model",
                    "what the body of a counted call would have initialized",
                    "the interpreter's bootstrap pass and entrypoint checks",
                ],
            },
            "limits": {"file_scans_per_phase": FILE_SCANS, "stage_scans": STAGE_SCANS,
                "names_per_sample": NAMES, "crossings": CROSSINGS},
            "scan_ms": self.scanning.as_secs_f64() * 1e3,
        })
    }
}

fn bounded(text: &str) -> String {
    let end = (0..=text.len().min(TEXT))
        .rev()
        .find(|at| text.is_char_boundary(*at));
    text[..end.unwrap_or(0)].to_owned()
}

fn trace() -> MutexGuard<'static, Option<Trace>> {
    TRACE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[inline]
fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// What the interpreter's bootstrap pass did to the file model, before the JVM opens.
pub(crate) fn bootstrap_changed(change: FilesChange) {
    *BOOTSTRAP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(change);
}

/// Start recording. `facts`: the session's shim classes.
pub(crate) fn start(facts: Option<Arc<Facts>>) {
    *trace() = Some(Trace::new(facts));
    ON.store(true, Ordering::Release);
}

/// Name what runs from now on, and sample.
pub(crate) fn stage(env: &mut JNIEnv, phase: Phase, label: &str) {
    if on() {
        crate::hotspot::native::catch(|| {
            crate::hotspot::first_touch::stage(env, label);
            let cause = crate::hotspot::first_touch::possible_cause(env);
            if let Some(trace) = trace().as_mut() {
                trace.stage(phase, label, |facts| scan(env, facts));
                if let Some(cause) = cause {
                    trace
                        .java_signal
                        .get_or_insert((trace.stage_now(), bounded(&cause)));
                }
            }
        });
    }
}

/// `preLaunch` is over: take the last sample and stop.
pub(crate) fn close(env: &mut JNIEnv) {
    if on() {
        stage(env, Phase::PreLaunch, "end of preLaunch");
        crate::hotspot::first_touch::stop(env);
        ON.store(false, Ordering::Release);
        if let Some(trace) = trace().as_mut() {
            trace.closed = true;
        }
    }
}

/// A file operation reached its native and is not decided yet. Call it without the bridge
/// state. The number is for [`file_result`].
pub(crate) fn file_operation(env: &mut JNIEnv, call: &MethodRef, worker: bool) -> Option<usize> {
    if !on() {
        return None;
    }
    crate::hotspot::native::catch(|| {
        let member = format!("{}#{}{}", call.owner, call.name, call.descriptor);
        trace()
            .as_mut()?
            .file_operation(bounded(&member), worker, |facts| scan(env, facts))
    })
    .flatten()
}

/// Which file the operation named, and whether it was counted.
pub(crate) fn file_result(sample: Option<usize>, path: Option<&str>, counted: bool) {
    let Some(at) = sample else {
        return;
    };
    if let Some(trace) = trace().as_mut()
        && let Some(sample) = trace.samples.get_mut(at)
        && let Some(file) = &mut sample.file
    {
        // As the ladder's counted reads: nothing outside the virtual game.
        file.path = path
            .filter(|path| path.starts_with("/horizon/game/") && path.len() <= 4095)
            .map(str::to_owned);
        file.counted = Some(counted);
    }
}

/// Counts that would trip the Rust latch, including those after the first crossing.
pub(crate) fn count_signal(why: impl FnOnce() -> String) {
    if on() {
        let why = why();
        if let Some(trace) = trace().as_mut() {
            trace.count_signal(&why);
        }
    }
}

/// Whether triggers are recorded now.
#[inline]
pub(crate) fn recording() -> bool {
    on()
}

/// Something set the latch, or would have (`bridge/hold_causes.rs`).
pub(crate) fn hold_cause(cause: &Cause) -> Seen {
    let mut trace = trace();
    let Some(trace) = trace.as_mut() else {
        return Seen::default();
    };
    let stage = trace.stage_now();
    trace
        .causes
        .add(stage, trace.phase, trace.facts.as_deref(), cause)
}

/// How a recorded trigger ended, also after the window closed.
pub(crate) fn hold_outcome(seen: Seen, receiver: Option<&str>, outcome: &'static str) {
    if let Some(trace) = trace().as_mut() {
        trace
            .causes
            .finish(seen, trace.facts.as_deref(), receiver, outcome);
    }
}

/// Java asked the bridge for route `id`.
#[inline]
pub(crate) fn crossing(kind: Crossing, id: jint) {
    if on()
        && id >= 0
        && let Some(trace) = trace().as_mut()
    {
        trace.crossing(kind, id);
    }
}

/// Stop, and give the report's `fabric_game_initialization`. `member` names a route.
pub(crate) fn report(member: impl Fn(i32) -> String) -> Value {
    ON.store(false, Ordering::Release);
    // Not held while `member` borrows the bridge state.
    let taken = trace().take();
    let bootstrap = BOOTSTRAP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    let mut report = taken.map_or(Value::Null, |trace| trace.json(member));
    if report.is_object() {
        report["bootstrap_pass_changed"] = bootstrap.as_ref().map(bootstrap_json).into();
    }
    report
}

fn bootstrap_json(change: &FilesChange) -> Value {
    let shown = |path: &str| {
        (path == "/" || path == "/horizon/game" || path.starts_with("/horizon/game/"))
            && path.len() <= 4095
    };
    let rows: Vec<_> = change
        .paths
        .iter()
        .filter(|(path, _)| shown(path))
        .collect();
    json!({
        "paths": rows.iter().take(PATHS)
            .map(|(path, what)| json!({"path": path, "what": what})).collect::<Vec<_>>(),
        "paths_dropped": rows.len().saturating_sub(PATHS),
        "outside_game": change.paths.len() - rows.len(),
        "other_rows": change.other_rows,
    })
}

/// Ask JVMTI for every loaded class. It runs no Java and initializes nothing.
fn scan(env: &mut JNIEnv, facts: Option<&Facts>) -> Scan {
    crate::hotspot::bridge::set_aside_pending(env, |env| {
        // JVMTI makes one local reference for each class.
        let read = env.with_local_frame(16, |env| -> jni::errors::Result<Scan> {
            Ok(read_classes(env, facts).unwrap_or_else(Scan::unavailable))
        });
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        read.unwrap_or_else(|e| Scan::unavailable(format!("local frame: {e}")))
    })
}

/// An environment of its own, so nothing here touches `bridge/block_states.rs`'s. One for the
/// process, since each `GetEnv` makes a new one.
fn environment(env: &JNIEnv) -> Result<*mut c_void, String> {
    const JVMTI_VERSION_1_2: jint = 0x3001_0200;
    static JVMTI: OnceLock<Result<usize, String>> = OnceLock::new();
    JVMTI
        .get_or_init(|| {
            let vm = env.get_java_vm().map_err(|e| format!("GetJavaVM: {e}"))?;
            let raw = vm.get_java_vm_pointer();
            let mut jvmti: *mut c_void = std::ptr::null_mut();
            // SAFETY: `raw` is this process's live JavaVM; GetEnv only writes the out pointer.
            let code = unsafe {
                let get_env = (**raw).GetEnv.ok_or("no GetEnv")?;
                get_env(raw, &mut jvmti, JVMTI_VERSION_1_2)
            };
            if code != 0 || jvmti.is_null() {
                return Err(format!("no JVMTI environment: GetEnv answered {code}"));
            }
            Ok(jvmti as usize)
        })
        .clone()
        .map(|jvmti| jvmti as *mut c_void)
}

/// The signature of `object`'s class. It runs no Java and initializes nothing.
pub(crate) fn class_signature(env: &JNIEnv, object: &JObject) -> Option<String> {
    let jvmti = environment(env).ok()?;
    let class = env.get_object_class(object).ok()?;
    let mut text: *mut c_char = std::ptr::null_mut();
    // SAFETY: the function numbers are [`Jvmti`]'s, and each is checked before its use.
    // `class` is a live local reference, and JVMTI's terminated string is read before it is freed.
    let name = unsafe {
        let table = *(jvmti as *const *const *const c_void);
        let (free, signature) = (*table.add(47 - 1), *table.add(48 - 1));
        if free.is_null() || signature.is_null() {
            None
        } else {
            let free = std::mem::transmute::<*const c_void, Deallocate>(free);
            let signature = std::mem::transmute::<*const c_void, GetClassSignature>(signature);
            let error = signature(jvmti, class.as_raw(), &mut text, std::ptr::null_mut());
            (error == 0 && !text.is_null()).then(|| {
                let name = CStr::from_ptr(text).to_string_lossy().into_owned();
                free(jvmti, text.cast());
                name
            })
        }
    };
    let _ = env.delete_local_ref(class);
    name
}

type GetLoadedClasses = unsafe extern "system" fn(*mut c_void, *mut jint, *mut *mut jclass) -> jint;
type GetClassSignature =
    unsafe extern "system" fn(*mut c_void, jclass, *mut *mut c_char, *mut *mut c_char) -> jint;
type GetClassStatus = unsafe extern "system" fn(*mut c_void, jclass, *mut jint) -> jint;
type GetClassLoader = unsafe extern "system" fn(*mut c_void, jclass, *mut jobject) -> jint;
type Deallocate = unsafe extern "system" fn(*mut c_void, *mut u8) -> jint;

/// JVMTI's class queries. JDK 25's `jvmti.h` numbers the functions from 1: Deallocate 47,
/// GetClassSignature 48, GetClassStatus 49, GetClassLoader 57 and GetLoadedClasses 78. None
/// needs a capability, runs Java or initializes a class.
struct Jvmti {
    env: *mut c_void,
    free: Deallocate,
    signature: GetClassSignature,
    status: GetClassStatus,
    loader: GetClassLoader,
    list: GetLoadedClasses,
}

impl Jvmti {
    fn of(env: &JNIEnv) -> Result<Self, String> {
        let jvmti = environment(env)?;
        // SAFETY: a jvmtiEnv points at its function table, whose numbering is fixed for every
        // JVMTI 1.x. Each pointer is checked before it gets that function's declared type.
        unsafe {
            let table = *(jvmti as *const *const *const c_void);
            let function = |number: usize| {
                let function = *table.add(number - 1);
                if function.is_null() {
                    Err(format!("no JVMTI function {number}"))
                } else {
                    Ok(function)
                }
            };
            Ok(Self {
                env: jvmti,
                free: std::mem::transmute::<*const c_void, Deallocate>(function(47)?),
                signature: std::mem::transmute::<*const c_void, GetClassSignature>(function(48)?),
                status: std::mem::transmute::<*const c_void, GetClassStatus>(function(49)?),
                loader: std::mem::transmute::<*const c_void, GetClassLoader>(function(57)?),
                list: std::mem::transmute::<*const c_void, GetLoadedClasses>(function(78)?),
            })
        }
    }

    /// Show `visit` each loaded class and its signature (`None`: unreadable), until it answers
    /// false. Answers how many are loaded. The references belong to the caller's local frame.
    fn classes(&self, mut visit: impl FnMut(jclass, Option<&str>) -> bool) -> Result<u64, String> {
        let mut count: jint = 0;
        let mut classes: *mut jclass = std::ptr::null_mut();
        // SAFETY: both out pointers are live.
        let error = unsafe { (self.list)(self.env, &mut count, &mut classes) };
        if error != 0 {
            return Err(format!("GetLoadedClasses: JVMTI error {error}"));
        }
        if classes.is_null() || count <= 0 {
            return Err(format!("GetLoadedClasses gave {count} classes"));
        }
        for at in 0..count as usize {
            // SAFETY: JVMTI answered `count` references at `classes`, freed after the loop.
            let class = unsafe { *classes.add(at) };
            let mut text: *mut c_char = std::ptr::null_mut();
            // SAFETY: `class` is a live local reference; a null generic pointer is allowed.
            let error =
                unsafe { (self.signature)(self.env, class, &mut text, std::ptr::null_mut()) };
            let more = if error != 0 || text.is_null() {
                visit(class, None)
            } else {
                // SAFETY: JVMTI answered a terminated string, read before it is freed once.
                unsafe {
                    let more = visit(class, Some(&CStr::from_ptr(text).to_string_lossy()));
                    (self.free)(self.env, text.cast());
                    more
                }
            };
            if !more {
                break;
            }
        }
        // SAFETY: the list JVMTI allocated above, freed once.
        unsafe { (self.free)(self.env, classes.cast()) };
        Ok(count as u64)
    }

    /// `class`'s status bits, or JVMTI's error. `class` must be a live reference.
    fn status(&self, class: jclass) -> Result<jint, jint> {
        let mut bits: jint = 0;
        // SAFETY: `class` is live; so is the out pointer.
        let error = unsafe { (self.status)(self.env, class, &mut bits) };
        if error == 0 { Ok(bits) } else { Err(error) }
    }

    /// A new local reference to `class`'s defining loader, null for the boot loader, or JVMTI's
    /// error. `class` must be a live reference.
    fn loader(&self, class: jclass) -> Result<jobject, jint> {
        let mut loader: jobject = std::ptr::null_mut();
        // SAFETY: `class` is live; so is the out pointer.
        let error = unsafe { (self.loader)(self.env, class, &mut loader) };
        if error == 0 { Ok(loader) } else { Err(error) }
    }
}

fn read_classes(env: &JNIEnv, facts: Option<&Facts>) -> Result<Scan, String> {
    let jvmti = Jvmti::of(env)?;
    let mut scan = Scan {
        facts: facts.is_some(),
        ..Scan::default()
    };
    let classes = jvmti.classes(|class, signature| {
        let Some(signature) = signature else {
            scan.names_unread += 1;
            return true;
        };
        scan.loaded(signature);
        let is_shim = |name: &str| facts.is_some_and(|facts| facts.contains_class(name));
        if let Some((minecraft, name)) = game_class(signature, is_shim) {
            let status = jvmti.status(class);
            if minecraft {
                scan.minecraft.add(name, status);
            } else {
                scan.other_shims.add(name, status);
            }
        }
        true
    })?;
    scan.classes = classes;
    Ok(scan)
}

/// `GameTouch.GAME`: whose classes' initialization the held effects wait for.
const GAME: [&str; 4] = [
    "net/minecraft/",
    "com/mojang/",
    "net/fabricmc/fabric/",
    "net/fabricmc/loader/impl/game/",
];

/// Why a game class may have been initialized by now, or `None` if none was. This one decides:
/// `bridge/prelaunch_hold.rs` asks it before a file decision may leave effects waiting, with or
/// without the trace. It sees an initialization no hook can, such as `Class#getEnumConstants` on
/// a class found through a method's signature.
///
/// Anything unread is a yes. An initializer still running is not reported. A shim's own runs no
/// mod code, so it is another thread's, and nothing that thread did after it has reached this
/// one. Call it without the bridge state.
pub(crate) fn possible_game_use(env: &mut JNIEnv) -> Option<String> {
    crate::hotspot::bridge::set_aside_pending(env, |env| {
        // JVMTI makes one local reference for each class.
        let read = env.with_local_frame(16, |env| -> jni::errors::Result<Option<String>> {
            Ok(initialized_game_class(env)
                .unwrap_or_else(|why| Some(format!("game classes unread: {why}"))))
        });
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        read.unwrap_or_else(|e| Some(format!("game classes unread: {e}")))
    })
}

fn initialized_game_class(env: &mut JNIEnv) -> Result<Option<String>, String> {
    let jvmti = Jvmti::of(env)?;
    // The shims' loader is the runtime's own.
    let runtime = env
        .find_class("decaf/rt/sandbox/GameTouch")
        .map_err(|e| format!("GameTouch: {e}"))?;
    let shims = jvmti
        .loader(runtime.as_raw())
        .map_err(|e| format!("GetClassLoader: JVMTI error {e}"))?;
    // SAFETY: a local reference JVMTI made for this frame, or null.
    let shims = unsafe { JObject::from_raw(shims) };
    let env = &*env;
    let mut why = None;
    jvmti.classes(|class, signature| {
        why = game_use(
            signature,
            || jvmti.status(class),
            || separate_copy(env, &jvmti, class, &shims),
        );
        why.is_none()
    })?;
    Ok(why)
}

/// Whether `class` is a copy the launch cannot reach by a shim's signature and Mixin never
/// changed: one a plain `URLClassLoader` other than the shims' defined. Decaf's resolver runs
/// the real Fabric Loader in one before any mod exists. Unknown is no.
fn separate_copy(env: &JNIEnv, jvmti: &Jvmti, class: jclass, shims: &JObject) -> bool {
    let Ok(loader) = jvmti.loader(class) else {
        return false;
    };
    if loader.is_null() {
        return false;
    }
    // SAFETY: a local reference JVMTI made for this frame, deleted once below.
    let loader = unsafe { JObject::from_raw(loader) };
    let separate = !env.is_same_object(&loader, shims).unwrap_or(true)
        && class_signature(env, &loader).as_deref() == Some("Ljava/net/URLClassLoader;");
    let _ = env.delete_local_ref(loader);
    separate
}

/// [`possible_game_use`] for one loaded class. An array is no use: making one initializes nothing.
fn game_use(
    signature: Option<&str>,
    status: impl FnOnce() -> Result<jint, jint>,
    separate: impl FnOnce() -> bool,
) -> Option<String> {
    let Some(signature) = signature else {
        return Some("a loaded class without a name".to_owned());
    };
    let name = signature.strip_prefix('L')?.strip_suffix(';')?;
    if !GAME.iter().any(|package| name.starts_with(package)) {
        return None;
    }
    let what = match status() {
        Ok(bits) if bits & ERROR != 0 => "failed initializer of",
        Ok(bits) if bits & INITIALIZED != 0 => "initialized",
        Ok(_) => return None,
        Err(_) => "unread status of",
    };
    (!separate()).then(|| bounded(&format!("{what} {name}")))
}

/// A class signature's internal name, and whether it is Minecraft's. `None` for an array and
/// for a class that is neither Minecraft's nor in the shim facts.
fn game_class(signature: &str, is_shim: impl Fn(&str) -> bool) -> Option<(bool, String)> {
    let name = signature.strip_prefix('L')?.strip_suffix(';')?;
    if name.starts_with("net/minecraft/") {
        return Some((true, name.to_owned()));
    }
    let platform = ["java/", "jdk/", "sun/"]
        .iter()
        .any(|package| name.starts_with(package));
    (!platform && is_shim(name)).then(|| (false, name.to_owned()))
}
