//! Which game classes the JVM has initialized, and when, up to the end of `preLaunch`.
//!
//! Part of `--fabric-epoch-ladder` and report only (`fabric_game_initialization`). No answer, mark
//! or refusal reads anything here, and nothing is recorded without the flag.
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

use crate::facts::Facts;
use horizon_native_java::MethodRef;
use horizon_native_java::cow_io::FilesChange;
use jni::JNIEnv;
use jni::objects::JObject;
use jni::signature::{Primitive, ReturnType};
use jni::sys::{jclass, jint, jobject, jvalue};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
static TRACE: Mutex<Option<Trace>> = Mutex::new(None);
static FILES: Mutex<Value> = Mutex::new(Value::Null);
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
        const INITIALIZED: jint = 4;
        const ERROR: jint = 8;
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
}

impl Scan {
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
            "crossings": self.crossings.iter().map(|row| json!({
                "stage": stage(row.stage),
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

/// The first loaded class of the game's, or of Fabric API's shims, that is initialized or has a
/// failed initializer. A class that cannot be asked counts as one. An initializer still running
/// does not: what it does crosses the bridge, or initializes something itself.
pub(crate) fn game_use(env: &mut JNIEnv, facts: &Facts) -> Option<String> {
    first_used(&scan(env, Some(facts)))
}

fn first_used(scan: &Scan) -> Option<String> {
    if !scan.listed() {
        let why = scan.error.as_deref().unwrap_or("a class without a name");
        return Some(format!("initialized classes unread: {why}"));
    }
    for found in [&scan.minecraft, &scan.other_shims] {
        if found.status_unread > 0 {
            return Some("a class whose state is unread".into());
        }
        if let Some(name) = found
            .initialized
            .iter()
            .chain(&found.failed)
            .find(|name| crate::bridge::bootstrap_hold::game_owner(name))
        {
            return Some(format!("{name} is initialized"));
        }
    }
    None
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
        crate::native::catch(|| {
            crate::first_touch::stage(env, label);
            if let Some(trace) = trace().as_mut() {
                trace.stage(phase, label, |facts| scan(env, facts));
            }
        });
    }
}

/// `preLaunch` is over: take the last sample and `files`, the game folder's, and stop.
pub(crate) fn close(env: &mut JNIEnv, files: impl FnOnce() -> Value) {
    if on() {
        stage(env, Phase::PreLaunch, "end of preLaunch");
        *FILES.lock().unwrap_or_else(|e| e.into_inner()) = files();
        crate::first_touch::stop(env);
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
    crate::native::catch(|| {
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
        report["files_at_end"] =
            std::mem::take(&mut *FILES.lock().unwrap_or_else(|e| e.into_inner()));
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
    crate::bridge::set_aside_pending(env, |env| {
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

type GetLoadedClasses = unsafe extern "system" fn(*mut c_void, *mut jint, *mut *mut jclass) -> jint;
type GetClassSignature =
    unsafe extern "system" fn(*mut c_void, jclass, *mut *mut c_char, *mut *mut c_char) -> jint;
type GetClassStatus = unsafe extern "system" fn(*mut c_void, jclass, *mut jint) -> jint;
type Deallocate = unsafe extern "system" fn(*mut c_void, *mut u8) -> jint;

/// JDK 25's `jvmti.h` numbers the functions from 1: Deallocate 47, GetClassSignature 48,
/// GetClassStatus 49 and GetLoadedClasses 78. None needs a capability.
fn read_classes(env: &JNIEnv, facts: Option<&Facts>) -> Result<Scan, String> {
    let jvmti = environment(env)?;
    // SAFETY: a jvmtiEnv points at its function table, whose numbering is fixed for every
    // JVMTI 1.x. Each pointer is checked before it gets that function's declared type.
    let (free, signature, status, list) = unsafe {
        let table = *(jvmti as *const *const *const c_void);
        let function = |number: usize| {
            let function = *table.add(number - 1);
            if function.is_null() {
                Err(format!("no JVMTI function {number}"))
            } else {
                Ok(function)
            }
        };
        (
            std::mem::transmute::<*const c_void, Deallocate>(function(47)?),
            std::mem::transmute::<*const c_void, GetClassSignature>(function(48)?),
            std::mem::transmute::<*const c_void, GetClassStatus>(function(49)?),
            std::mem::transmute::<*const c_void, GetLoadedClasses>(function(78)?),
        )
    };
    let mut count: jint = 0;
    let mut classes: *mut jclass = std::ptr::null_mut();
    // SAFETY: both out pointers are live. The references belong to the caller's local frame.
    let error = unsafe { list(jvmti, &mut count, &mut classes) };
    if error != 0 {
        return Err(format!("GetLoadedClasses: JVMTI error {error}"));
    }
    if classes.is_null() || count <= 0 {
        return Err(format!("GetLoadedClasses gave {count} classes"));
    }
    let mut scan = Scan {
        classes: count as u64,
        facts: facts.is_some(),
        ..Scan::default()
    };
    for at in 0..count as usize {
        // SAFETY: JVMTI answered `count` references at `classes`, freed after the loop.
        let class = unsafe { *classes.add(at) };
        let mut text: *mut c_char = std::ptr::null_mut();
        // SAFETY: `class` is a live local reference; a null generic pointer is allowed.
        let error = unsafe { signature(jvmti, class, &mut text, std::ptr::null_mut()) };
        if error != 0 || text.is_null() {
            scan.names_unread += 1;
            continue;
        }
        // SAFETY: JVMTI answered a terminated string, read before it is freed once.
        let named = unsafe {
            let named = game_class(&CStr::from_ptr(text).to_string_lossy(), |name| {
                facts.is_some_and(|facts| facts.contains_class(name))
            });
            free(jvmti, text.cast());
            named
        };
        let Some((minecraft, name)) = named else {
            continue;
        };
        let mut bits: jint = 0;
        // SAFETY: as above; the out pointer is live.
        let error = unsafe { status(jvmti, class, &mut bits) };
        let status = if error == 0 { Ok(bits) } else { Err(error) };
        if minecraft {
            scan.minecraft.add(name, status);
        } else {
            scan.other_shims.add(name, status);
        }
    }
    // SAFETY: the list JVMTI allocated above, freed once.
    unsafe { free(jvmti, classes.cast()) };
    Ok(scan)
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

// ---- Fail-closed inverted class classification for `exact_returns` ----

/// Single fail-closed classification of every class loaded or initialized during a launch.
/// By default any class that cannot be positively proven to be JDK, a mod's own class, or on
/// the short proven-inert list is [`ClassOrigin::Outside`] and ends `exact_returns`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClassOrigin {
    /// Defined by the JVM bootstrap (`null`) or platform (`ClassLoader.getPlatformClassLoader()`) loader.
    Jdk,
    /// Defined by the launch's mod class loader (`decaf.rt.Driver.loader`).
    Mod,
    /// Defined by the parent/application loader and on the short proven-inert list.
    ProvenInert,
    /// Anything else: game shims, Fabric API, real parent libraries (`com.mojang.*`, non-shim
    /// `net.fabricmc.*`, `com.google.*`, unknown jars on `--cp`), custom loaders, or unread state.
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoaderKind {
    BootOrPlatform,
    Mod,
    Parent,
    Other,
}

/// Strip array dimensions and `L...;` from a JVM class signature. Primitive arrays return `None`.
fn signature_internal_name(signature: &str) -> Option<&str> {
    let stripped = signature.trim_start_matches('[');
    stripped.strip_prefix('L')?.strip_suffix(';')
}

/// The short proven-inert list for classes defined by the parent/application class loader.
/// Each entry has a three-sentence proof in `docs/hotspot/mixin.md`, is code-source-verified in
/// `RealLoads.isVerifiedInertClass`, and has a dedicated test.
///
/// Explicitly NOT on this list:
/// - `jdk/proxy*` / `jdk/MHProxy*` (B2: never trusted by name; verified live via module/proxy/hidden)
/// - `org/apache/logging/log4j/core/*`, `log4j/util/{Constants,PropertiesUtil,StackLocator}`,
///   `log4j/status/*`, `log4j/spi/*` except `StandardLevel` (B4: read host system properties)
/// - `net/fabricmc/loader/impl/*` except Decaf's `MixinServiceKnot` (NB3)
/// - `com/google/*`, `org/slf4j/*`, `org/apache/logging/slf4j/*` (B3)
pub(crate) fn is_proven_inert(name: &str, facts: Option<&Facts>) -> bool {
    // 1. Decaf's own runtime (bridge, sandbox, loader, Mixin service — code-source-verified
    //    against `decaf.rt.Driver.class` in `RealLoads.isVerifiedInertClass`).
    if name.starts_with("decaf/rt/")
        || name == "net/fabricmc/loader/impl/launch/knot/MixinServiceKnot"
        || name.starts_with("net/fabricmc/loader/impl/launch/knot/MixinServiceKnot$")
    {
        return true;
    }
    // 2-4. Knot-excluded Mixin framework on the parent loader (code-source-verified against
    //      pinned ASM 9.10.1 / sponge-mixin 0.17.5+mixin.0.8.7 / MixinExtras 0.5.5 jars).
    if name.starts_with("org/objectweb/asm/")
        || name.starts_with("org/spongepowered/")
        || name.starts_with("com/llamalad7/mixinextras/")
    {
        return true;
    }
    // 5. Three `javap`-verified constant/utility classes from pinned `log4j-api-2.26.0.jar`
    //    (Level and StandardLevel read zero host properties; Strings.<clinit> calls
    //    System.lineSeparator(), matching SystemProperties' intrinsic snapshot; B4 excludes
    //    all of `log4j/core/*`, `log4j/util/Constants`, `PropertiesUtil`, `StackLocator`,
    //    `status/*`, and `spi/*` except `StandardLevel`).
    if matches!(
        name,
        "org/apache/logging/log4j/Level"
            | "org/apache/logging/log4j/spi/StandardLevel"
            | "org/apache/logging/log4j/util/Strings"
    ) {
        return true;
    }
    // 6. Fabric Loader public API markers and modelled public API shims (`net/fabricmc/api/*`
    //    and `net/fabricmc/loader/api/*` in `facts.txt`; NB3 excludes `net/fabricmc/loader/impl/*`
    //    and non-shim `net/fabricmc/*` / `net/fabricmc/fabric/*`).
    if matches!(
        name,
        "net/fabricmc/api/ModInitializer"
            | "net/fabricmc/api/ClientModInitializer"
            | "net/fabricmc/api/DedicatedServerModInitializer"
            | "net/fabricmc/api/EnvType"
            | "net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint"
    ) {
        return true;
    }
    if (name.starts_with("net/fabricmc/api/") || name.starts_with("net/fabricmc/loader/api/"))
        && facts.is_some_and(|f| f.contains_class(name))
    {
        return true;
    }
    false
}

/// Fast-path candidate filter for JDK dynamic proxy classes (`jdk/proxy<N>/$Proxy...` or
/// `jdk/MHProxy<N>/...`). NEVER sufficient on its own (B2): every candidate is queued as a
/// `GlobalRef` and verified live via `RealLoads.isVerifiedJdkProxy(jclass)` (checking named
/// dynamic module `jdk.proxy*` + `Proxy.isProxyClass` + null `CodeSource`, or named dynamic
/// module `jdk.MHProxy*` + `Class.isHidden`).
fn is_jdk_dynamic_proxy_candidate(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("jdk/proxy")
        && let Some((digits, tail)) = rest.split_once('/')
    {
        return !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && tail.starts_with("$Proxy");
    }
    if let Some(rest) = name.strip_prefix("jdk/MHProxy")
        && let Some((digits, tail)) = rest.split_once('/')
    {
        return !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && !tail.is_empty();
    }
    false
}

/// Classify a class by its defining loader and internal name. Defaults to [`ClassOrigin::Outside`].
pub(crate) fn classify_class(
    internal_name: &str,
    loader: LoaderKind,
    facts: Option<&Facts>,
) -> ClassOrigin {
    match loader {
        LoaderKind::BootOrPlatform => ClassOrigin::Jdk,
        LoaderKind::Mod => ClassOrigin::Mod,
        LoaderKind::Parent if is_proven_inert(internal_name, facts) => ClassOrigin::ProvenInert,
        LoaderKind::Parent | LoaderKind::Other => ClassOrigin::Outside,
    }
}

/// Parent libraries loaded internally by Decaf's `install_game_logging` and Sponge Mixin's own
/// config JSON parser during `WatchPhase::Open` strictly while `PLUGIN_WINDOW_DEPTH == 0` (B3).
/// Excludes `com/google/common/io/` and `com/google/common/util/concurrent/` (`Family.COUNT`).
/// Any class recorded here is:
/// 1. Rejected if loaded while a Mixin config plugin or deferred handler runs (`PLUGIN_WINDOW_DEPTH > 0`);
/// 2. Verified against pinned jar SHA-256s in `exact_class_outside`;
/// 3. Snapshotted for initialization at `finish_open_watch` so post-`open` `<clinit>` marks the run;
/// 4. Blocked on any mod/plugin access via `FabricClassLoader.lookUp` / `RealLoads.checkParentClass`.
fn is_open_internal_parent(name: &str) -> bool {
    if name.starts_with("com/google/common/io/")
        || name.starts_with("com/google/common/util/concurrent/")
    {
        return false;
    }
    name.starts_with("com/google/gson/")
        || name.starts_with("com/google/common/")
        || name.starts_with("com/google/thirdparty/")
        || name.starts_with("com/google/errorprone/")
        || name.starts_with("org/slf4j/")
        || name.starts_with("org/apache/logging/slf4j/")
        || name.starts_with("org/apache/logging/log4j/")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WatchPhase {
    Inactive,
    Open,
    Launch,
}

/// Fast-path gate for `on_class_load` (NB4): true once `error` is set or `first_outside` is
/// already latched at entrypoint `0` (so no earlier rollback is possible).
static WATCH_DONE: AtomicBool = AtomicBool::new(true);
/// Entrypoint currently executing on the dispatch thread (`0` during `open` and before ep 0).
static CURRENT_ENTRYPOINT: AtomicUsize = AtomicUsize::new(0);
/// Nesting depth of active Mixin config plugin / deferred handler windows during `open` (B3).
static PLUGIN_WINDOW_DEPTH: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn set_current_entrypoint(index: usize) {
    CURRENT_ENTRYPOINT.store(index, Ordering::Release);
}

pub(crate) fn plugin_window_enter() {
    PLUGIN_WINDOW_DEPTH.fetch_add(1, Ordering::AcqRel);
}

pub(crate) fn plugin_window_exit() {
    let mut cur = PLUGIN_WINDOW_DEPTH.load(Ordering::Acquire);
    while cur > 0 {
        match PLUGIN_WINDOW_DEPTH.compare_exchange_weak(
            cur,
            cur - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(next) => cur = next,
        }
    }
}

struct ExactClassWatch {
    phase: WatchPhase,
    facts: Option<Arc<Facts>>,
    /// GlobalRefs as raw usize (`0` = null). Freed only after JVMTI `ClassLoad` is disabled.
    platform_loader: usize,
    parent_loader: usize,
    mod_loader: usize,
    dispatch_thread: usize,
    /// Supervised mod threads `(GlobalRef, born_ep)` for B1 thread-origin rollback.
    mod_threads: Vec<(usize, usize)>,
    /// Candidate `Parent`-loaded `jdk/proxy*` / `jdk/MHProxy*` classes queued for live JNI
    /// verification (`GlobalRef`, `name`, `event_ep`) (B2).
    pending_proxy_checks: Vec<(usize, String, usize)>,
    /// Classes already loaded before `begin_exact_watch` (`name -> was_initialized`).
    before_open: Arc<BTreeMap<String, bool>>,
    /// `is_open_internal_parent` classes loaded internally by logging/Mixin during `open` while
    /// `PLUGIN_WINDOW_DEPTH == 0`, mapped to `was_initialized` at `finish_open_watch` (B3).
    open_internal_loaded: BTreeMap<String, bool>,
    open_internal_snapshot: Arc<BTreeMap<String, bool>>,
    /// First unclassified class seen by `JVMTI_EVENT_CLASS_LOAD` on any thread.
    first_outside: Option<String>,
    /// Earliest entrypoint index potentially affected by an unclassified class load (B1).
    first_outside_ep: Option<usize>,
    /// Process-wide taint latch (Rule 4): if an earlier run in the same JVM loaded an `Outside`
    /// class into the shared JVM, a later run in the same process cannot start clean.
    jvm_tainted_by_prior_run: Option<String>,
    /// First JVMTI setup or read error (fail closed).
    error: Option<String>,
}

impl ExactClassWatch {
    fn new() -> Self {
        Self {
            phase: WatchPhase::Inactive,
            facts: None,
            platform_loader: 0,
            parent_loader: 0,
            mod_loader: 0,
            dispatch_thread: 0,
            mod_threads: Vec::new(),
            pending_proxy_checks: Vec::new(),
            before_open: Arc::new(BTreeMap::new()),
            open_internal_loaded: BTreeMap::new(),
            open_internal_snapshot: Arc::new(BTreeMap::new()),
            first_outside: None,
            first_outside_ep: None,
            jvm_tainted_by_prior_run: None,
            error: None,
        }
    }

    fn record_outside(&mut self, reason: String, ep: usize) {
        let earlier = self.first_outside_ep.is_none_or(|prev| ep < prev);
        if earlier {
            self.first_outside = Some(reason.clone());
            self.first_outside_ep = Some(ep);
        } else {
            self.first_outside.get_or_insert_with(|| reason.clone());
        }
        let earliest = self.first_outside_ep.unwrap_or(ep);
        self.jvm_tainted_by_prior_run.get_or_insert(reason);
        if earliest == 0 {
            WATCH_DONE.store(true, Ordering::Release);
        }
    }
}

static EXACT_WATCH: OnceLock<Mutex<ExactClassWatch>> = OnceLock::new();

fn watch() -> MutexGuard<'static, ExactClassWatch> {
    EXACT_WATCH
        .get_or_init(|| Mutex::new(ExactClassWatch::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether JVMTI `ClassLoad` queued any proxy-named candidates not yet verified live (NB1).
pub(crate) fn has_pending_proxy_checks() -> bool {
    !watch().pending_proxy_checks.is_empty()
}

/// Earliest entrypoint index and reason recorded by JVMTI `ClassLoad` / proxy verification (B1).
pub(crate) fn first_outside_event() -> Option<(usize, String)> {
    let guard = watch();
    Some((guard.first_outside_ep?, guard.first_outside.clone()?))
}

type SetEventNotificationMode = unsafe extern "system" fn(*mut c_void, jint, jint, jobject) -> jint;
type GetClassLoader = unsafe extern "system" fn(*mut c_void, jclass, *mut jobject) -> jint;
type SetEventCallbacks = unsafe extern "system" fn(*mut c_void, *const c_void, jint) -> jint;

/// Dedicated JVMTI environment for `ExactClassWatch` event callbacks so `game_init_trace` and
/// `block_states` are untouched.
fn watch_jvmti(env: &JNIEnv) -> Result<*mut c_void, String> {
    const JVMTI_VERSION_1_2: jint = 0x3001_0200;
    static WATCH_JVMTI: OnceLock<Result<usize, String>> = OnceLock::new();
    WATCH_JVMTI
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
                return Err(format!(
                    "no JVMTI watch environment: GetEnv answered {code}"
                ));
            }
            Ok(jvmti as usize)
        })
        .clone()
        .map(|p| p as *mut c_void)
}

unsafe fn jvmti_fn(jvmti: *mut c_void, number: usize) -> Result<*const c_void, String> {
    // SAFETY: `jvmti` points at the fixed JVMTI 1.x function table (1-based function numbers).
    let table = unsafe { *(jvmti as *const *const *const c_void) };
    let f = unsafe { *table.add(number - 1) };
    if f.is_null() {
        Err(format!("no JVMTI function {number}"))
    } else {
        Ok(f)
    }
}

/// Classify `loader` against cached GlobalRefs using raw JNI `IsSameObject` (no Java calls).
unsafe fn classify_loader_raw(
    jni_raw: *mut jni::sys::JNIEnv,
    loader: jobject,
    platform_loader: usize,
    parent_loader: usize,
    mod_loader: usize,
) -> LoaderKind {
    if loader.is_null() {
        return LoaderKind::BootOrPlatform;
    }
    let Some(is_same) = (unsafe { (**jni_raw).IsSameObject }) else {
        return LoaderKind::Other;
    };
    if platform_loader != 0 && unsafe { is_same(jni_raw, loader, platform_loader as jobject) } != 0
    {
        return LoaderKind::BootOrPlatform;
    }
    if mod_loader != 0 && unsafe { is_same(jni_raw, loader, mod_loader as jobject) } != 0 {
        return LoaderKind::Mod;
    }
    if parent_loader != 0 && unsafe { is_same(jni_raw, loader, parent_loader as jobject) } != 0 {
        return LoaderKind::Parent;
    }
    LoaderKind::Other
}

/// Compute the earliest entrypoint index potentially affected by a JVMTI event arriving on
/// `thread` (B1 ordering argument). Leaf-locked: uses raw JNI `IsSameObject` only.
unsafe fn event_entrypoint_raw(
    jni_raw: *mut jni::sys::JNIEnv,
    thread: jobject,
    guard: &ExactClassWatch,
) -> usize {
    if guard.phase == WatchPhase::Open {
        return 0;
    }
    let Some(is_same) = (unsafe { (**jni_raw).IsSameObject }) else {
        return 0;
    };
    if !thread.is_null()
        && guard.dispatch_thread != 0
        && unsafe { is_same(jni_raw, thread, guard.dispatch_thread as jobject) } != 0
    {
        return CURRENT_ENTRYPOINT.load(Ordering::Acquire);
    }
    if !thread.is_null() {
        for &(gref, born_ep) in &guard.mod_threads {
            if gref != 0 && unsafe { is_same(jni_raw, thread, gref as jobject) } != 0 {
                return born_ep;
            }
        }
    }
    // Unsupervised / unknown thread (e.g. HotSpot Finalizer, library thread): cannot place in
    // time relative to earlier entrypoints, so roll back conservatively to 0.
    0
}

/// JVMTI `JVMTI_EVENT_CLASS_LOAD` callback (event 55). Runs on any thread (including background
/// mod threads and HotSpot internal threads). Leaf-locked: calls only JVMTI
/// `GetClassSignature`/`GetClassLoader`/`Deallocate` and raw JNI
/// `IsSameObject`/`NewGlobalRef`/`DeleteLocalRef`, never Java or the bridge lock.
unsafe extern "system" fn on_class_load(
    jvmti: *mut c_void,
    jni_raw: *mut jni::sys::JNIEnv,
    thread: jobject,
    klass: jclass,
) {
    if WATCH_DONE.load(Ordering::Acquire) {
        return;
    }
    let mut guard = watch();
    if guard.phase == WatchPhase::Inactive || guard.error.is_some() {
        return;
    }
    let event_ep = unsafe { event_entrypoint_raw(jni_raw, thread, &guard) };
    if guard.first_outside.is_some() && guard.first_outside_ep.is_some_and(|ep| ep <= event_ep) {
        return;
    }
    let (Ok(free_p), Ok(sig_p), Ok(loader_p)) = (
        unsafe { jvmti_fn(jvmti, 47) },
        unsafe { jvmti_fn(jvmti, 48) },
        unsafe { jvmti_fn(jvmti, 57) },
    ) else {
        guard.error = Some("JVMTI class-load helpers missing".into());
        WATCH_DONE.store(true, Ordering::Release);
        return;
    };
    let free: Deallocate = unsafe { std::mem::transmute(free_p) };
    let get_sig: GetClassSignature = unsafe { std::mem::transmute(sig_p) };
    let get_loader: GetClassLoader = unsafe { std::mem::transmute(loader_p) };

    let mut sig_ptr: *mut c_char = std::ptr::null_mut();
    let err = unsafe { get_sig(jvmti, klass, &mut sig_ptr, std::ptr::null_mut()) };
    if err != 0 || sig_ptr.is_null() {
        guard.error = Some(format!("ClassLoad GetClassSignature failed: {err}"));
        WATCH_DONE.store(true, Ordering::Release);
        return;
    }
    let sig_owned = unsafe {
        let text = CStr::from_ptr(sig_ptr).to_string_lossy().into_owned();
        free(jvmti, sig_ptr.cast());
        text
    };
    let Some(name) = signature_internal_name(&sig_owned) else {
        return;
    };

    let mut loader: jobject = std::ptr::null_mut();
    let err = unsafe { get_loader(jvmti, klass, &mut loader) };
    if err != 0 {
        guard.error = Some(format!("ClassLoad GetClassLoader({name}) failed: {err}"));
        WATCH_DONE.store(true, Ordering::Release);
        return;
    }
    let kind = unsafe {
        classify_loader_raw(
            jni_raw,
            loader,
            guard.platform_loader,
            guard.parent_loader,
            guard.mod_loader,
        )
    };
    if !loader.is_null()
        && let Some(del_local) = unsafe { (**jni_raw).DeleteLocalRef }
    {
        unsafe { del_local(jni_raw, loader) };
    }

    if classify_class(name, kind, guard.facts.as_deref()) == ClassOrigin::Outside {
        if kind == LoaderKind::Parent && is_jdk_dynamic_proxy_candidate(name) {
            // B2: never accept `jdk/proxy*` / `jdk/MHProxy*` by name alone; retain a GlobalRef
            // so `exact_class_outside` verifies live module + `isProxyClass`/`isHidden`.
            let gref = unsafe { (**jni_raw).NewGlobalRef }
                .map_or(0, |f| unsafe { f(jni_raw, klass) as usize });
            if gref == 0 {
                guard.record_outside(
                    format!("unverified proxy candidate {name} loaded (no GlobalRef)"),
                    event_ep,
                );
            } else {
                guard
                    .pending_proxy_checks
                    .push((gref, name.to_owned(), event_ep));
            }
            return;
        }
        if guard.phase == WatchPhase::Open
            && kind == LoaderKind::Parent
            && PLUGIN_WINDOW_DEPTH.load(Ordering::Acquire) == 0
            && is_open_internal_parent(name)
        {
            guard.open_internal_loaded.insert(name.to_owned(), false);
            return;
        }
        guard.record_outside(format!("unclassified class {name} loaded"), event_ep);
    }
}

fn new_global_ref_raw(env: &mut JNIEnv, obj: &JObject) -> usize {
    if obj.is_null() {
        return 0;
    }
    let raw = env.get_raw();
    let Some(new_global) = (unsafe { (**raw).NewGlobalRef }) else {
        return 0;
    };
    unsafe { new_global(raw, obj.as_raw()) as usize }
}

fn delete_global_ref_raw(env: &mut JNIEnv, gref: &mut usize) {
    let ptr = std::mem::take(gref);
    if ptr != 0
        && let Some(del_global) = unsafe { (**env.get_raw()).DeleteGlobalRef }
    {
        unsafe { del_global(env.get_raw(), ptr as jobject) };
    }
}

/// Snapshot all currently loaded classes `(internal_name -> initialized_or_error)`.
fn snapshot_loaded_classes(env: &mut JNIEnv) -> Result<BTreeMap<String, bool>, String> {
    const INITIALIZED_OR_ERROR: jint = 4 | 8;
    let jvmti = environment(env)?;
    let (free, signature, status, list) = unsafe {
        (
            std::mem::transmute::<*const c_void, Deallocate>(jvmti_fn(jvmti, 47)?),
            std::mem::transmute::<*const c_void, GetClassSignature>(jvmti_fn(jvmti, 48)?),
            std::mem::transmute::<*const c_void, GetClassStatus>(jvmti_fn(jvmti, 49)?),
            std::mem::transmute::<*const c_void, GetLoadedClasses>(jvmti_fn(jvmti, 78)?),
        )
    };
    env.with_local_frame(
        16,
        |_env| -> jni::errors::Result<Result<BTreeMap<String, bool>, String>> {
            let mut count: jint = 0;
            let mut classes: *mut jclass = std::ptr::null_mut();
            let error = unsafe { list(jvmti, &mut count, &mut classes) };
            if error != 0 || classes.is_null() || count <= 0 {
                return Ok(Err(format!(
                    "GetLoadedClasses snapshot failed: {error} ({count})"
                )));
            }
            let mut out = BTreeMap::new();
            for at in 0..count as usize {
                let class = unsafe { *classes.add(at) };
                let mut text: *mut c_char = std::ptr::null_mut();
                let err = unsafe { signature(jvmti, class, &mut text, std::ptr::null_mut()) };
                if err != 0 || text.is_null() {
                    continue;
                }
                let sig = unsafe {
                    let s = CStr::from_ptr(text).to_string_lossy().into_owned();
                    free(jvmti, text.cast());
                    s
                };
                let Some(name) = signature_internal_name(&sig) else {
                    continue;
                };
                let mut bits: jint = 0;
                let init = unsafe { status(jvmti, class, &mut bits) } == 0
                    && (bits & INITIALIZED_OR_ERROR) != 0;
                out.entry(name.to_owned())
                    .and_modify(|prev| *prev |= init)
                    .or_insert(init);
            }
            unsafe { free(jvmti, classes.cast()) };
            Ok(Ok(out))
        },
    )
    .map_err(|e| format!("local frame: {e}"))?
}

/// Enable fail-closed JVMTI `ClassLoad` watching before `plan.open`.
pub(crate) fn begin_exact_watch(env: &mut JNIEnv, facts: Option<Arc<Facts>>) {
    const JVMTI_ENABLE: jint = 1;
    const JVMTI_EVENT_CLASS_LOAD: jint = 55;
    crate::bridge::set_aside_pending(env, |env| {
        let mut err: Option<String> = None;
        let platform_gref = env
            .call_static_method(
                "java/lang/ClassLoader",
                "getPlatformClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )
            .and_then(|v| v.l())
            .map(|o| {
                let g = new_global_ref_raw(env, &o);
                let _ = env.delete_local_ref(o);
                g
            })
            .unwrap_or(0);
        let parent_gref = env
            .call_static_method(
                "java/lang/ClassLoader",
                "getSystemClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )
            .and_then(|v| v.l())
            .map(|o| {
                let g = new_global_ref_raw(env, &o);
                let _ = env.delete_local_ref(o);
                g
            })
            .unwrap_or(0);
        let dispatch_gref = env
            .call_static_method(
                "java/lang/Thread",
                "currentThread",
                "()Ljava/lang/Thread;",
                &[],
            )
            .and_then(|v| v.l())
            .map(|o| {
                let g = new_global_ref_raw(env, &o);
                let _ = env.delete_local_ref(o);
                g
            })
            .unwrap_or(0);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        let before_open = match snapshot_loaded_classes(env) {
            Ok(map) => map,
            Err(why) => {
                err = Some(why);
                BTreeMap::new()
            }
        };
        CURRENT_ENTRYPOINT.store(0, Ordering::Release);
        PLUGIN_WINDOW_DEPTH.store(0, Ordering::Release);
        {
            let mut guard = watch();
            delete_global_ref_raw(env, &mut guard.platform_loader);
            delete_global_ref_raw(env, &mut guard.parent_loader);
            delete_global_ref_raw(env, &mut guard.mod_loader);
            delete_global_ref_raw(env, &mut guard.dispatch_thread);
            for (mut gref, _) in std::mem::take(&mut guard.mod_threads) {
                delete_global_ref_raw(env, &mut gref);
            }
            for (mut gref, _, _) in std::mem::take(&mut guard.pending_proxy_checks) {
                delete_global_ref_raw(env, &mut gref);
            }
            guard.platform_loader = platform_gref;
            guard.parent_loader = parent_gref;
            guard.mod_loader = 0;
            guard.dispatch_thread = dispatch_gref;
            guard.facts = facts;
            guard.before_open = Arc::new(before_open);
            guard.open_internal_loaded.clear();
            guard.open_internal_snapshot = Arc::new(BTreeMap::new());
            // Rule 4: if a prior run in this same JVM loaded an Outside class into the shared JVM,
            // carry that mark into this run at entrypoint 0 so a second run can never appear clean.
            if let Some(prior) = guard.jvm_tainted_by_prior_run.clone() {
                guard.first_outside = Some(format!("shared JVM tainted by prior run: {prior}"));
                guard.first_outside_ep = Some(0);
            } else {
                guard.first_outside = None;
                guard.first_outside_ep = None;
            }
            guard.error = err.clone();
            guard.phase = WatchPhase::Open;
            WATCH_DONE.store(
                guard.error.is_some()
                    || (guard.first_outside.is_some() && guard.first_outside_ep == Some(0)),
                Ordering::Release,
            );
        }
        if err.is_some() {
            return;
        }
        let install = (|| -> Result<(), String> {
            let jvmti = watch_jvmti(env)?;
            let set_cb: SetEventCallbacks = unsafe { std::mem::transmute(jvmti_fn(jvmti, 122)?) };
            let set_mode: SetEventNotificationMode =
                unsafe { std::mem::transmute(jvmti_fn(jvmti, 2)?) };
            // `jvmtiEventCallbacks` is 39 function pointers (events 50..=88); ClassLoad (55) is slot 5.
            let mut callbacks = [std::ptr::null::<c_void>(); 39];
            callbacks[5] = on_class_load as *const c_void;
            let rc = unsafe {
                set_cb(
                    jvmti,
                    callbacks.as_ptr().cast(),
                    std::mem::size_of_val(&callbacks) as jint,
                )
            };
            if rc != 0 {
                return Err(format!("SetEventCallbacks failed: {rc}"));
            }
            let rc = unsafe {
                set_mode(
                    jvmti,
                    JVMTI_ENABLE,
                    JVMTI_EVENT_CLASS_LOAD,
                    std::ptr::null_mut(),
                )
            };
            if rc != 0 {
                return Err(format!("SetEventNotificationMode(ClassLoad) failed: {rc}"));
            }
            Ok(())
        })();
        if let Err(why) = install {
            watch().error = Some(why);
            WATCH_DONE.store(true, Ordering::Release);
        }
    });
}

/// Record a supervised mod thread (`child`) with the entrypoint in which it (or the earliest of
/// its mod-started ancestors) was started (B1).
pub(crate) fn register_mod_thread(env: &mut JNIEnv, child: &JObject) {
    crate::bridge::set_aside_pending(env, |env| {
        let current = env
            .call_static_method(
                "java/lang/Thread",
                "currentThread",
                "()Ljava/lang/Thread;",
                &[],
            )
            .and_then(|v| v.l())
            .ok();
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        let child_gref = new_global_ref_raw(env, child);
        if child_gref == 0 {
            if let Some(c) = current {
                let _ = env.delete_local_ref(c);
            }
            return;
        }
        let jni_raw = env.get_raw();
        let mut guard = watch();
        if guard.phase == WatchPhase::Inactive {
            drop(guard);
            let mut g = child_gref;
            delete_global_ref_raw(env, &mut g);
            if let Some(c) = current {
                let _ = env.delete_local_ref(c);
            }
            return;
        }
        let born_ep = match &current {
            Some(cur) if !cur.is_null() => unsafe {
                event_entrypoint_raw(jni_raw, cur.as_raw(), &guard)
            },
            _ => 0,
        };
        guard.mod_threads.push((child_gref, born_ep));
        drop(guard);
        if let Some(c) = current {
            let _ = env.delete_local_ref(c);
        }
    });
}

/// Record the launch's `ModClassLoader` (`Driver.loader`) so its classes classify as `ClassOrigin::Mod`.
pub(crate) fn register_mod_loader(env: &mut JNIEnv, loader: &JObject) {
    let gref = new_global_ref_raw(env, loader);
    let mut guard = watch();
    delete_global_ref_raw(env, &mut guard.mod_loader);
    guard.mod_loader = gref;
}

/// Backstop after `plan.open`: ensure `Driver.loader` is registered even if Java did not call native.
pub(crate) fn register_mod_loader_from_driver(env: &mut JNIEnv) {
    crate::bridge::set_aside_pending(env, |env| {
        if let Ok(val) =
            env.get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
            && let Ok(obj) = val.l()
            && !obj.is_null()
        {
            register_mod_loader(env, &obj);
            let _ = env.delete_local_ref(obj);
        }
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
    });
}

/// Transition from `open` (where Decaf's logging binding and Mixin's own internal JSON parser run)
/// to `Launch`. Snapshots initialization status (`GetClassStatus`) of every `open_internal_loaded`
/// class so any class merely loaded during `open` and initialized during `Launch` marks the run (B3).
pub(crate) fn finish_open_watch(env: &mut JNIEnv) {
    register_mod_loader_from_driver(env);
    let init_snap = snapshot_loaded_classes(env);
    let mut guard = watch();
    if guard.phase == WatchPhase::Open {
        match init_snap {
            Ok(snap) => {
                for (name, was_init) in &mut guard.open_internal_loaded {
                    *was_init = snap.get(name).copied().unwrap_or(false);
                }
                guard.open_internal_snapshot = Arc::new(guard.open_internal_loaded.clone());
            }
            Err(why) => {
                guard.error.get_or_insert(why);
                WATCH_DONE.store(true, Ordering::Release);
            }
        }
        guard.phase = WatchPhase::Launch;
    }
}

/// Disable JVMTI `ClassLoad` notifications and release GlobalRefs at end of launch.
pub(crate) fn stop_exact_watch(env: &mut JNIEnv) {
    const JVMTI_DISABLE: jint = 0;
    const JVMTI_EVENT_CLASS_LOAD: jint = 55;
    WATCH_DONE.store(true, Ordering::Release);
    crate::bridge::set_aside_pending(env, |env| {
        if let Ok(jvmti) = watch_jvmti(env)
            && let Ok(mode_p) = unsafe { jvmti_fn(jvmti, 2) }
        {
            let set_mode: SetEventNotificationMode = unsafe { std::mem::transmute(mode_p) };
            let _ = unsafe {
                set_mode(
                    jvmti,
                    JVMTI_DISABLE,
                    JVMTI_EVENT_CLASS_LOAD,
                    std::ptr::null_mut(),
                )
            };
        }
        let mut guard = watch();
        guard.phase = WatchPhase::Inactive;
        delete_global_ref_raw(env, &mut guard.platform_loader);
        delete_global_ref_raw(env, &mut guard.parent_loader);
        delete_global_ref_raw(env, &mut guard.mod_loader);
        delete_global_ref_raw(env, &mut guard.dispatch_thread);
        for (mut gref, _) in std::mem::take(&mut guard.mod_threads) {
            delete_global_ref_raw(env, &mut gref);
        }
        for (mut gref, _, _) in std::mem::take(&mut guard.pending_proxy_checks) {
            delete_global_ref_raw(env, &mut gref);
        }
        guard.facts = None;
        guard.before_open = Arc::new(BTreeMap::new());
        guard.open_internal_loaded.clear();
        guard.open_internal_snapshot = Arc::new(BTreeMap::new());
        guard.first_outside = None;
        guard.first_outside_ep = None;
        guard.error = None;
        // Note: `jvm_tainted_by_prior_run` is intentionally NEVER cleared (Rule 4).
    });
}

/// Fail-closed check for `exact_returns`: returns `Some(reason)` if ANY class outside
/// `{JDK, mod's own class, verified proven-inert, verified JDK dynamic proxy}` became loaded or
/// initialized during this launch (via JVMTI `ClassLoad` events or `GetLoadedClasses` +
/// `GetClassLoader` + `GetClassStatus` + code-source/module verification), or if JVMTI could not
/// read class state.
pub(crate) fn exact_class_outside(env: &mut JNIEnv, facts: &Facts) -> Option<String> {
    const INITIALIZED: jint = 4;
    const ERROR: jint = 8;
    let (
        active,
        platform_loader,
        parent_loader,
        mod_loader,
        before_open,
        open_internal,
        pending_proxies,
        prior_outside,
    ) = {
        let mut guard = watch();
        if let Some(why) = &guard.error {
            return Some(format!("class watch unread: {why}"));
        }
        if let Some(why) = &guard.first_outside
            && (guard.first_outside_ep == Some(0) || guard.pending_proxy_checks.is_empty())
        {
            return Some(why.clone());
        }
        (
            guard.phase != WatchPhase::Inactive,
            guard.platform_loader,
            guard.parent_loader,
            guard.mod_loader,
            Arc::clone(&guard.before_open),
            Arc::clone(&guard.open_internal_snapshot),
            std::mem::take(&mut guard.pending_proxy_checks),
            guard.first_outside.clone(),
        )
    };
    if !active {
        // Fallback when called outside `begin_exact_watch` (e.g. unit tests): keep fail-closed scan.
        return game_use(env, facts);
    }
    crate::bridge::set_aside_pending(env, |env| {
        let res = env.with_local_frame(32, |env| -> jni::errors::Result<Option<String>> {
            let real_loads = match env.find_class("decaf/rt/sandbox/RealLoads") {
                Ok(c) => c,
                Err(_) => {
                    if env.exception_check().unwrap_or(false) {
                        let _ = env.exception_clear();
                    }
                    for (mut gref, _, _) in pending_proxies {
                        delete_global_ref_raw(env, &mut gref);
                    }
                    return Ok(Some("RealLoads verifier unavailable".into()));
                }
            };
            let (proxy_mid, inert_mid, open_mid) = match (
                env.get_static_method_id(&real_loads, "isVerifiedJdkProxy", "(Ljava/lang/Class;)Z"),
                env.get_static_method_id(
                    &real_loads,
                    "isVerifiedInertClass",
                    "(Ljava/lang/Class;)Z",
                ),
                env.get_static_method_id(
                    &real_loads,
                    "isVerifiedOpenInternalClass",
                    "(Ljava/lang/Class;)Z",
                ),
            ) {
                (Ok(p), Ok(i), Ok(o)) => (p, i, o),
                _ => {
                    if env.exception_check().unwrap_or(false) {
                        let _ = env.exception_clear();
                    }
                    for (mut gref, _, _) in pending_proxies {
                        delete_global_ref_raw(env, &mut gref);
                    }
                    return Ok(Some("RealLoads verifier methods unavailable".into()));
                }
            };
            let check_bool = |env: &mut JNIEnv, mid, cls: jclass| -> Result<bool, String> {
                // SAFETY: `real_loads` is a live local class ref; `mid` takes `(Class)Z`; `cls` is live.
                let res = unsafe {
                    env.call_static_method_unchecked(
                        &real_loads,
                        mid,
                        ReturnType::Primitive(Primitive::Boolean),
                        &[jvalue { l: cls }],
                    )
                };
                if env.exception_check().unwrap_or(false) {
                    let msg = env
                        .exception_occurred()
                        .ok()
                        .and_then(|exc| {
                            let _ = env.exception_clear();
                            env.call_method(&exc, "toString", "()Ljava/lang/String;", &[])
                                .ok()
                                .and_then(|v| v.l().ok())
                                .and_then(|s| {
                                    env.get_string((&s).into())
                                        .ok()
                                        .map(|js| js.to_string_lossy().into_owned())
                                })
                        })
                        .unwrap_or_else(|| "java exception".into());
                    let _ = env.exception_clear();
                    return Err(msg);
                }
                match res.and_then(|v| v.z()) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(format!("jni error: {e}")),
                }
            };

            // B2: verify every queued proxy candidate captured by `on_class_load` via live
            // module + `Proxy.isProxyClass`/`Class.isHidden` checks, then release its GlobalRef.
            let mut proxy_fail: Option<(String, usize)> = None;
            for (mut gref, name, ep) in pending_proxies {
                let verified =
                    gref != 0 && check_bool(env, proxy_mid, gref as jclass).unwrap_or(false);
                delete_global_ref_raw(env, &mut gref);
                if !verified {
                    let reason = format!("unverified proxy-named class {name} loaded");
                    match &mut proxy_fail {
                        None => proxy_fail = Some((reason, ep)),
                        Some((_, prev_ep)) if ep < *prev_ep => *prev_ep = ep,
                        _ => {}
                    }
                }
            }
            if let Some((reason, ep)) = proxy_fail {
                watch().record_outside(reason.clone(), ep);
                return Ok(Some(reason));
            }
            if prior_outside.is_some() {
                return Ok(prior_outside);
            }

            let jvmti = match environment(env) {
                Ok(p) => p,
                Err(why) => return Ok(Some(format!("loaded classes unread: {why}"))),
            };
            let (free, signature, status, get_loader, list) = match (|| unsafe {
                Ok::<_, String>((
                    std::mem::transmute::<*const c_void, Deallocate>(jvmti_fn(jvmti, 47)?),
                    std::mem::transmute::<*const c_void, GetClassSignature>(jvmti_fn(jvmti, 48)?),
                    std::mem::transmute::<*const c_void, GetClassStatus>(jvmti_fn(jvmti, 49)?),
                    std::mem::transmute::<*const c_void, GetClassLoader>(jvmti_fn(jvmti, 57)?),
                    std::mem::transmute::<*const c_void, GetLoadedClasses>(jvmti_fn(jvmti, 78)?),
                ))
            })() {
                Ok(fns) => fns,
                Err(why) => return Ok(Some(format!("loaded classes unread: {why}"))),
            };
            let mut count: jint = 0;
            let mut classes: *mut jclass = std::ptr::null_mut();
            let err = unsafe { list(jvmti, &mut count, &mut classes) };
            if err != 0 || classes.is_null() || count <= 0 {
                return Ok(Some(format!("GetLoadedClasses failed: {err} ({count})")));
            }
            let jni_raw = env.get_raw();
            let mut found: Option<String> = None;
            for at in 0..count as usize {
                let class = unsafe { *classes.add(at) };
                let mut text: *mut c_char = std::ptr::null_mut();
                let err = unsafe { signature(jvmti, class, &mut text, std::ptr::null_mut()) };
                if err != 0 || text.is_null() {
                    found = Some("a loaded class has an unread signature".into());
                    break;
                }
                let sig = unsafe {
                    let s = CStr::from_ptr(text).to_string_lossy().into_owned();
                    free(jvmti, text.cast());
                    s
                };
                let Some(name) = signature_internal_name(&sig) else {
                    continue;
                };
                let mut loader: jobject = std::ptr::null_mut();
                let err = unsafe { get_loader(jvmti, class, &mut loader) };
                if err != 0 {
                    found = Some(format!("class loader unread for {name}: {err}"));
                    break;
                }
                let kind = unsafe {
                    classify_loader_raw(jni_raw, loader, platform_loader, parent_loader, mod_loader)
                };
                if !loader.is_null()
                    && let Some(del_local) = unsafe { (**jni_raw).DeleteLocalRef }
                {
                    unsafe { del_local(jni_raw, loader) };
                }
                match classify_class(name, kind, Some(facts)) {
                    ClassOrigin::Jdk | ClassOrigin::Mod => continue,
                    ClassOrigin::ProvenInert => {
                        // Rule 2: verify code source / pinned jar digest, not name alone.
                        match check_bool(env, inert_mid, class) {
                            Ok(true) => continue,
                            Ok(false) => {
                                found = Some(format!(
                                    "parent class {name} failed pinned code-source verification"
                                ));
                                break;
                            }
                            Err(why) => {
                                found = Some(format!("parent class {name} verifier error: {why}"));
                                break;
                            }
                        }
                    }
                    ClassOrigin::Outside => {}
                }
                if kind == LoaderKind::Parent && is_jdk_dynamic_proxy_candidate(name) {
                    if check_bool(env, proxy_mid, class).unwrap_or(false) {
                        continue;
                    }
                    found = Some(format!("unverified proxy-named class {name} loaded"));
                    break;
                }
                let mut bits: jint = 0;
                let err = unsafe { status(jvmti, class, &mut bits) };
                if err != 0 {
                    found = Some(format!("class status unread for {name}: {err}"));
                    break;
                }
                let initialized = (bits & (INITIALIZED | ERROR)) != 0;
                if kind == LoaderKind::Parent
                    && let Some(&was_init) = open_internal.get(name)
                {
                    if !check_bool(env, open_mid, class).unwrap_or(false) {
                        found = Some(format!(
                            "open-loaded class {name} failed pinned code-source verification"
                        ));
                        break;
                    }
                    // B3: a class merely loaded during `open` that initializes during `Launch`
                    // MUST end `exact_returns`.
                    if initialized && !was_init {
                        found = Some(format!(
                            "open-loaded class {name} initialized during launch"
                        ));
                        break;
                    }
                    continue;
                }
                match before_open.get(name) {
                    Some(&was_init) => {
                        if initialized && !was_init {
                            found = Some(format!("unclassified class {name} initialized"));
                            break;
                        }
                    }
                    None => {
                        let what = if initialized { "initialized" } else { "loaded" };
                        found = Some(format!("unclassified class {name} {what}"));
                        break;
                    }
                }
            }
            unsafe { free(jvmti, classes.cast()) };
            if let Some(why) = &found {
                let ep = CURRENT_ENTRYPOINT.load(Ordering::Acquire);
                watch().record_outside(why.clone(), ep);
            }
            Ok(found)
        });
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        res.unwrap_or_else(|e| Some(format!("loaded classes local frame: {e}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: &str = "java/nio/file/Files#newOutputStream(Ljava/nio/file/Path;)V";

    fn clean() -> Scan {
        Scan {
            classes: 9,
            facts: true,
            ..Scan::default()
        }
    }

    fn with(name: &str, status: Result<jint, jint>) -> Scan {
        let mut scan = clean();
        scan.minecraft.add(name.to_owned(), status);
        scan
    }

    fn minecraft(report: &Value, seq: usize) -> &Value {
        &report["samples"][seq]["minecraft"]["state"]
    }

    /// Only what is initialized, failed or unread ends the wait. A loaded class, and one of the
    /// Loader's own, does not.
    #[test]
    fn a_loaded_class_is_no_use_and_an_initialized_one_is() {
        const LOADED: jint = 3;
        const INITIALIZED: jint = 7;
        const FAILED: jint = 11;
        let block = "net/minecraft/world/level/block/Block";
        assert_eq!(first_used(&clean()), None);
        assert_eq!(first_used(&with(block, Ok(LOADED))), None);
        for status in [Ok(INITIALIZED), Ok(FAILED), Err(21)] {
            assert!(first_used(&with(block, status)).is_some(), "{status:?}");
        }
        let mut shims = clean();
        let mut add = |name: &str| {
            shims.other_shims.add(name.to_owned(), Ok(INITIALIZED));
            first_used(&shims)
        };
        assert_eq!(add("net/fabricmc/loader/api/FabricLoader"), None);
        assert!(add("net/fabricmc/fabric/api/event/Event").is_some());
        let mut unnamed = clean();
        unnamed.names_unread = 1;
        assert!(first_used(&unnamed).is_some());
        assert!(first_used(&Scan::unavailable("no JVMTI".into())).is_some());
    }

    #[test]
    fn missing_data_is_never_not_initialized() {
        let mut unnamed = clean();
        unnamed.names_unread = 1;
        for (scan, expected) in [
            (Scan::unavailable("no JVMTI".into()), "unknown"),
            (unnamed, "unknown"),
            (with("net/minecraft/A", Err(112)), "unknown"),
            // Loaded and linked only.
            (with("net/minecraft/A", Ok(3)), "none_reported"),
            (with("net/minecraft/A", Ok(7)), "initialized"),
            (with("net/minecraft/A", Ok(8)), "initialized"),
            (clean(), "none_reported"),
        ] {
            assert_eq!(scan.minecraft.state(scan.listed()), expected, "{scan:?}");
        }
        // One class found is an answer, whatever could not be read beside it.
        let mut partial = with("net/minecraft/A", Ok(7));
        partial.names_unread = 3;
        assert_eq!(partial.minecraft.state(partial.listed()), "initialized");
        // Without the facts, the second set cannot be named.
        let mut trace = Trace::new(None);
        trace.stage(Phase::Open, "before open", |facts| {
            assert!(facts.is_none());
            Scan {
                facts: false,
                ..clean()
            }
        });
        let report = trace.json(|_| String::new());
        assert_eq!(minecraft(&report, 0), "none_reported");
        assert_eq!(report["samples"][0]["other_shims"]["state"], "unknown");
        assert_eq!(report["gaps"]["incomplete_samples"], json!([0]));
    }

    #[test]
    fn the_first_class_is_placed_after_the_last_complete_sample() {
        let mut trace = Trace::new(None);
        trace.stage(Phase::Open, "before open", |_| clean());
        trace.stage(Phase::PreLaunch, "slot 0 a.A", |_| {
            Scan::unavailable("gone".into())
        });
        let write = trace.file_operation(OPEN.into(), false, |_| with("net/minecraft/A", Ok(7)));
        assert_eq!(write, Some(2));
        trace.file_operation(OPEN.into(), true, |_| with("net/minecraft/A", Ok(7)));
        let report = trace.json(|_| String::new());
        assert_eq!(
            report["first_minecraft"],
            json!({"seq": 2, "stage": "slot 0 a.A", "after_seq": 0,
                "names": ["net/minecraft/A"], "total": 1, "order_known": false})
        );
        assert_eq!(report["samples"][3]["minecraft"]["new_total"], 0);
        assert_eq!(report["samples"][3]["minecraft"]["initialized"], 1);
        assert_eq!(report["gaps"]["window_closed"], false);
        let writes = report["pre_launch_output_streams"].as_array().unwrap();
        assert_eq!(writes.len(), 2);
        assert_eq!(writes[0]["minecraft"], "initialized");
        assert_eq!(writes[0]["counted"], Value::Null);
        assert_eq!(writes[1]["worker"], true);
    }

    #[test]
    fn every_list_is_bounded_and_says_what_it_left_out() {
        let mut trace = Trace::new(None);
        trace.stage(Phase::Open, "before open", |_| {
            let mut scan = clean();
            for i in 0..NAMES + 3 {
                scan.minecraft.add(format!("net/minecraft/C{i}"), Ok(7));
            }
            scan
        });
        for _ in 0..FILE_SCANS {
            assert!(
                trace
                    .file_operation("x".into(), false, |_| clean())
                    .is_some()
            );
        }
        let late = trace.file_operation("late".into(), false, |_| panic!("over budget"));
        assert_eq!(late, None);
        // A busy selection leaves `preLaunch` its own budget.
        trace.stage(Phase::PreLaunch, "slot 0 a.A", |_| clean());
        assert!(
            trace
                .file_operation(OPEN.into(), false, |_| clean())
                .is_some()
        );
        for id in 0..CROSSINGS as jint + 2 {
            trace.crossing(Crossing::Call, id);
        }
        trace.crossing(Crossing::Call, 0);
        for i in 0..STAGE_SCANS {
            trace.stage(Phase::PreLaunch, &format!("slot {i}"), |_| clean());
        }
        let report = trace.json(|id| format!("m{id}"));
        let first = &report["samples"][0]["minecraft"];
        assert_eq!(first["new_names"].as_array().unwrap().len(), NAMES);
        assert_eq!(first["new_total"], NAMES as u64 + 3);
        let gaps = &report["gaps"];
        assert_eq!(
            gaps["file_operations_not_scanned"][0],
            json!({"phase": "open", "count": 1,
                "first": {"stage": "before open", "member": "late"}})
        );
        assert_eq!(gaps["file_operations_not_scanned"][1]["count"], 0);
        assert_eq!(gaps["stage_samples_not_taken"], 2);
        assert_eq!(gaps["crossings_dropped"], 2);
        assert_eq!(
            report["crossings"][0],
            json!({"stage": "slot 0 a.A", "kind": "call", "member": "m0", "count": 2})
        );
        assert_eq!(bounded(&"é".repeat(TEXT)).len(), TEXT);
        assert_eq!(bounded(&format!("a{}", "é".repeat(TEXT))).len(), TEXT - 1);
    }

    #[test]
    fn a_signature_names_a_game_class() {
        let shim = |name: &str| name.starts_with("net/fabricmc/") || name == "java/lang/Object";
        for (signature, expected) in [
            ("Lnet/minecraft/A;", Some((true, "net/minecraft/A"))),
            ("Lnet/fabricmc/B;", Some((false, "net/fabricmc/B"))),
            ("Lnet/minecraftforge/C;", None),
            ("[Lnet/minecraft/A;", None),
            ("Ljava/lang/Object;", None),
            ("Ldemo/Main;", None),
            ("I", None),
        ] {
            let named = game_class(signature, shim);
            assert_eq!(
                named
                    .as_ref()
                    .map(|(minecraft, name)| (*minecraft, name.as_str())),
                expected,
                "{signature}"
            );
        }
    }

    #[test]
    fn a_changed_path_outside_the_game_is_only_counted() {
        let report = bootstrap_json(&FilesChange {
            paths: vec![
                ("/horizon/game/config/a.toml".into(), "text"),
                ("/etc/x".into(), "text"),
                ("/".into(), "path_unknown"),
            ],
            other_rows: 4,
        });
        assert_eq!(
            report,
            json!({"paths": [{"path": "/horizon/game/config/a.toml", "what": "text"},
                    {"path": "/", "what": "path_unknown"}],
                "paths_dropped": 0, "outside_game": 1, "other_rows": 4})
        );
    }

    /// Every entry on the short proven-inert list is tested, and everything else (including
    /// non-shim `com.mojang.*`, non-shim `net.fabricmc.*`, `net.minecraft.*`, unknown parent jars,
    /// and custom class loaders) classifies as `ClassOrigin::Outside` (fail closed).
    #[test]
    fn inverted_class_classification_defaults_to_outside_and_tests_every_inert_entry() {
        let dir = tempfile::tempdir().unwrap();
        let facts_path = dir.path().join("facts.txt");
        std::fs::write(
            &facts_path,
            "C 0x21 net/fabricmc/loader/api/FabricLoader java/lang/Object\n\
             C 0x21 net/fabricmc/loader/impl/discovery/ModSolver java/lang/Object\n\
             C 0x21 net/fabricmc/fabric/api/event/Event java/lang/Object\n\
             C 0x21 net/minecraft/world/item/Items java/lang/Object\n",
        )
        .unwrap();
        let facts = Facts::read(&facts_path.display().to_string()).unwrap();

        // 1. JDK classes (boot or platform loader) -> Jdk.
        assert_eq!(
            classify_class("java/lang/String", LoaderKind::BootOrPlatform, Some(&facts)),
            ClassOrigin::Jdk
        );
        // 2. Mod classes (Driver.loader) -> Mod.
        assert_eq!(
            classify_class("demo/MyMod", LoaderKind::Mod, Some(&facts)),
            ClassOrigin::Mod
        );
        // 3. Every entry on the short proven-inert list (Parent loader only; runtime also verifies
        //    pinned code-source jar digest):
        for inert in [
            "decaf/rt/Bridge",
            "net/fabricmc/loader/impl/launch/knot/MixinServiceKnot",
            "net/fabricmc/loader/impl/launch/knot/MixinServiceKnot$1",
            "org/objectweb/asm/ClassVisitor",
            "org/spongepowered/asm/mixin/Mixins",
            "com/llamalad7/mixinextras/MixinExtrasBootstrap",
            "org/apache/logging/log4j/Level",
            "org/apache/logging/log4j/spi/StandardLevel",
            "org/apache/logging/log4j/util/Strings",
            "net/fabricmc/api/ModInitializer",
            "net/fabricmc/api/ClientModInitializer",
            "net/fabricmc/api/DedicatedServerModInitializer",
            "net/fabricmc/api/EnvType",
            "net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint",
            "net/fabricmc/loader/api/FabricLoader",
        ] {
            assert_eq!(
                classify_class(inert, LoaderKind::Parent, Some(&facts)),
                ClassOrigin::ProvenInert,
                "expected ProvenInert for {inert}"
            );
            // Even a proven-inert name from an unknown custom class loader fails closed!
            assert_eq!(
                classify_class(inert, LoaderKind::Other, Some(&facts)),
                ClassOrigin::Outside,
                "custom loader must fail closed for {inert}"
            );
        }
        // 4. Anything else -> Outside (fail closed!), including B2 proxy names, B4 log4j/core &
        //    log4j/util/Constants, and NB3 loader/impl shims:
        for outside in [
            "jdk/proxy3/$Proxy5",
            "jdk/MHProxy1/PreLaunchEntrypoint$1",
            "org/apache/logging/log4j/core/util/Constants",
            "org/apache/logging/log4j/util/Constants",
            "org/apache/logging/log4j/util/PropertiesUtil",
            "org/apache/logging/log4j/status/StatusLogger",
            "org/apache/logging/log4j/LogManager",
            "net/fabricmc/loader/impl/discovery/ModSolver",
            "net/minecraft/world/item/Items",
            "net/minecraft/CharPredicate",
            "net/minecraft/server/MinecraftServer",
            "com/mojang/brigadier/StringReader",
            "com/mojang/datafixers/util/Pair",
            "com/mojang/logging/LogUtils",
            "net/fabricmc/extra/RealHelper",
            "net/fabricmc/fabric/api/event/Event",
            "net/fabricmc/fabric/api/resource/IdentifiableResourceReloadListener",
            "net/fabricmc/loader/extra/NotAShim",
            "com/google/gson/JsonPrimitive",
            "org/apache/commons/lang3/StringUtils",
            "com/example/unknown/ExternalLib",
        ] {
            assert_eq!(
                classify_class(outside, LoaderKind::Parent, Some(&facts)),
                ClassOrigin::Outside,
                "expected Outside for {outside}"
            );
        }
        // B3: `is_open_internal_parent` explicitly excludes Family.COUNT Guava packages.
        assert!(!is_open_internal_parent("com/google/common/io/Files"));
        assert!(!is_open_internal_parent(
            "com/google/common/util/concurrent/MoreExecutors"
        ));
    }
}
