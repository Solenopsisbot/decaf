//! Single private refusal, bridge-counter, and session-ledger recording primitives for
//! `decaf-hotspot`.
//!
//! `RefusalList`, `BridgeCounterMap`, and `LedgerCounters` keep every underlying collection and
//! counter private to this module (and deliberately omit `Default` so `std::mem::take` cannot
//! replace them). Outside this module, code can only read them via read-only accessors and must
//! record every refusal, constructor count, poison count, or off-thread/outside/reentrant ledger
//! counter through the primitives here, which unconditionally apply session-file taint whenever
//! declared session files or folders exist.

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;

use horizon_native_java::StdHost;

use super::{AttributedEvent, ExecContextId};

/// Append-only list of refusal strings whose inner `Vec<String>` is private to this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusalList(Vec<String>);

impl RefusalList {
    pub(super) fn new() -> Self {
        Self(Vec::new())
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

impl Deref for RefusalList {
    type Target = [String];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Bridge-local counter table (`constructor_counts`, `poison_counts`) whose inner map and
/// running total are private to this module.
#[derive(Clone, Debug)]
pub(super) struct BridgeCounterMap {
    counts: BTreeMap<String, usize>,
    total: usize,
}

impl BridgeCounterMap {
    pub(super) fn new() -> Self {
        Self {
            counts: BTreeMap::new(),
            total: 0,
        }
    }

    pub(super) fn total(&self) -> usize {
        self.total
    }

    pub(super) fn iter(&self) -> std::collections::btree_map::Iter<'_, String, usize> {
        self.counts.iter()
    }
}

/// All counter and refusal collections owned by `SessionLedger`, kept private to this module.
/// Every write method atomically notifies `note_buffered_loader_count()` so declared session
/// files are tainted before the next `State` entry.
#[derive(Debug)]
pub(super) struct LedgerCounters {
    context_refusals: HashMap<ExecContextId, Vec<String>>,
    context_counted: HashMap<ExecContextId, u64>,
    off_thread_refusals: Vec<AttributedEvent>,
    off_thread_counts: BTreeMap<(Vec<String>, String), usize>,
    off_thread_bridge_refusals: Vec<AttributedEvent>,
    late_events: Vec<AttributedEvent>,
    teardown_diagnostics: Vec<AttributedEvent>,
    outside_context_refusals: usize,
    reentrant_refusals: usize,
}

impl LedgerCounters {
    pub(super) fn new() -> Self {
        Self {
            context_refusals: HashMap::new(),
            context_counted: HashMap::new(),
            off_thread_refusals: Vec::new(),
            off_thread_counts: BTreeMap::new(),
            off_thread_bridge_refusals: Vec::new(),
            late_events: Vec::new(),
            teardown_diagnostics: Vec::new(),
            outside_context_refusals: 0,
            reentrant_refusals: 0,
        }
    }

    pub(super) fn context_refusals(&self) -> &HashMap<ExecContextId, Vec<String>> {
        &self.context_refusals
    }

    pub(super) fn context_counted(&self) -> &HashMap<ExecContextId, u64> {
        &self.context_counted
    }

    pub(super) fn off_thread_refusals(&self) -> &[AttributedEvent] {
        &self.off_thread_refusals
    }

    pub(super) fn off_thread_counts(&self) -> &BTreeMap<(Vec<String>, String), usize> {
        &self.off_thread_counts
    }

    pub(super) fn off_thread_bridge_refusals(&self) -> &[AttributedEvent] {
        &self.off_thread_bridge_refusals
    }

    pub(super) fn late_events(&self) -> &[AttributedEvent] {
        &self.late_events
    }

    pub(super) fn outside_context_refusals(&self) -> usize {
        self.outside_context_refusals
    }

    pub(super) fn reentrant_refusals(&self) -> usize {
        self.reentrant_refusals
    }

    pub(super) fn record_context_counted(&mut self, exec_ctx: ExecContextId, delta: u64) {
        if delta > 0 {
            super::note_buffered_loader_count();
        }
        *self.context_counted.entry(exec_ctx).or_insert(0) += delta;
    }

    pub(super) fn push_context_refusal(&mut self, exec_ctx: ExecContextId, text: String) {
        super::note_buffered_loader_count();
        self.context_refusals
            .entry(exec_ctx)
            .or_default()
            .push(text);
    }

    pub(super) fn take_context_window(&mut self, key: ExecContextId) -> (u64, Vec<String>) {
        let counted = self.context_counted.remove(&key).unwrap_or(0);
        let refusals = self.context_refusals.remove(&key).unwrap_or_default();
        (counted, refusals)
    }

    pub(super) fn merge_context_window(
        &mut self,
        exec_ctx: ExecContextId,
        counted_delta: u64,
        refusals: Vec<String>,
    ) -> usize {
        if counted_delta > 0 {
            super::note_buffered_loader_count();
            *self.context_counted.entry(exec_ctx).or_insert(0) += counted_delta;
        }
        if refusals.is_empty() {
            return 0;
        }
        super::note_buffered_loader_count();
        let window = self.context_refusals.entry(exec_ctx).or_default();
        let start = window.len();
        window.extend(refusals);
        start
    }

    pub(super) fn record_off_thread_count(&mut self, mods: Vec<String>, key: String) {
        super::note_buffered_loader_count();
        *self.off_thread_counts.entry((mods, key)).or_default() += 1;
    }

    pub(super) fn push_off_thread_refusal(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.off_thread_refusals.push(event);
    }

    pub(super) fn push_off_thread_bridge_refusal(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.off_thread_bridge_refusals.push(event);
    }

    pub(super) fn push_late_event(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.late_events.push(event);
    }

    pub(super) fn push_teardown_diagnostic(&mut self, event: AttributedEvent) {
        super::note_buffered_loader_count();
        self.teardown_diagnostics.push(event);
    }

    pub(super) fn record_outside_context_refusal(&mut self) {
        super::note_buffered_loader_count();
        self.outside_context_refusals += 1;
    }

    pub(super) fn record_reentrant_refusal(&mut self) {
        super::note_buffered_loader_count();
        self.reentrant_refusals += 1;
    }
}

/// The single private refusal-recording primitive in `decaf-hotspot`.
///
/// Every refusal (from `Refusal::record`, `SECOND_SERVER`, `State::counted_refusal`, or
/// `loader::neoforge::refuse`) reaches `refusals` / `raised` only through this function.
/// Whenever `!already_counted`, it unconditionally taints declared session files (directly
/// on `host` if present, or via `note_buffered_loader_count()` if `host` is `None`).
pub(super) fn record_refusal_primitive(
    refusals: &mut RefusalList,
    raised: &mut RefusalList,
    host: Option<&mut StdHost>,
    text: String,
    already_counted: bool,
    record_in_raised: bool,
) {
    if !already_counted {
        if let Some(host) = host {
            host.note_refusal_taint();
        } else {
            super::note_buffered_loader_count();
        }
        refusals.0.push(text.clone());
    }
    if record_in_raised {
        raised.0.push(text);
    }
}

/// The single private bridge-counter primitive in `decaf-hotspot` (for `constructor_counts`
/// and `poison_counts`). Always taints declared session files when a count is added (directly
/// on `host` if present, or via `note_buffered_loader_count()` if `host` is `None`).
pub(super) fn record_bridge_count_primitive(
    map: &mut BridgeCounterMap,
    host: Option<&mut StdHost>,
    key: String,
    once: bool,
) {
    let added = if once {
        if let std::collections::btree_map::Entry::Vacant(entry) = map.counts.entry(key) {
            entry.insert(1);
            map.total += 1;
            true
        } else {
            false
        }
    } else {
        *map.counts.entry(key).or_default() += 1;
        map.total += 1;
        true
    };
    if added {
        if let Some(host) = host {
            host.note_refusal_taint();
        } else {
            super::note_buffered_loader_count();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{State, record_attributed_count, try_install};
    use crate::facts::Facts;
    use horizon_native_java::{HostKind, HostRef, NativeJar, Value};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read_dir src") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    /// Source-level guard (secondary to Rust module privacy): no code in `crates/decaf-hotspot/src`
    /// outside `counted_record.rs` may directly mutate refusal/raised lists, constructor/poison
    /// counters, `SessionLedger` counter fields, or reintroduce removed proof/confined-taint APIs.
    #[test]
    fn no_code_outside_counted_record_touches_raw_refusals_or_counters() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        assert!(!files.is_empty(), "expected rust sources under {src_dir:?}");

        let forbidden = [
            ".refusals.push(",
            ".refusals.extend(",
            ".raised.push(",
            ".raised.extend(",
            "constructor_counts.entry(",
            "constructor_counts_total",
            "poison_counts.entry(",
            "poison_counts_total",
            "RefusalList(",
            "BridgeCounterMap {",
            "LedgerCounters {",
            "unknown_host_calls.count(",
            "NoSessionTaint",
            "ConfinedSessionTaint",
            "CountSessionTaint",
            "last_non_mutating_count",
            "taint_confined_paths",
            "taint_confined_file_paths",
            "mutates_files",
            ".off_thread_counts.entry(",
            ".off_thread_refusals.push(",
            ".off_thread_bridge_refusals.push(",
            ".late_events.push(",
            ".teardown_diagnostics.push(",
            ".outside_context_refusals +=",
            ".reentrant_refusals +=",
            ".context_counted.entry(",
            ".context_refusals.entry(",
        ];

        let mut violations = Vec::new();
        for path in files {
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if file_name == "counted_record.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            for (idx, raw_line) in text.lines().enumerate() {
                let code = raw_line.split("//").next().unwrap_or("");
                for pat in forbidden {
                    if code.contains(pat) {
                        violations.push(format!(
                            "{}:{}: forbidden `{pat}`",
                            path.display(),
                            idx + 1
                        ));
                    }
                }
            }
        }
        assert!(
            violations.is_empty(),
            "raw refusal/counter bypasses found outside counted_record.rs:\n{}",
            violations.join("\n")
        );
    }

    fn session_host() -> StdHost {
        let mut host = StdHost::new();
        host.seed_fabric_files(
            &BTreeMap::from([("mod/foo.json".into(), "old".into())]),
            &BTreeSet::from(["mod/foo.json".into()]),
        )
        .unwrap();
        host.declare_session_folders(&BTreeSet::from(["packs".into()]))
            .unwrap();
        host
    }

    /// Execute all 5 real read/delete routes (`Files.readString`, `Files.exists` on file and
    /// parent directory, `File.length`, `File.list()` on parent directory, `Files.delete` on
    /// parent directory) through the model and assert every one is counted and never returns
    /// stale data.
    fn assert_real_read_counted(state: &mut State, label: &str) {
        let foo = "/horizon/game/config/mod/foo.json";
        let parent = "/horizon/game/config/mod";

        // 1. Files.readString(mod/foo.json)
        let before = state.host().unknown_host_call_count();
        let read_res = state
            .with_host_io(|host| {
                let jar = NativeJar::default();
                let path = Value::Host(HostRef::new(HostKind::Path, foo));
                jar.invoke_static_site_with_args(
                    "java/nio/file/Files",
                    "readString",
                    "(Ljava/nio/file/Path;)Ljava/lang/String;",
                    &[path],
                    host,
                )
            })
            .unwrap();
        assert_ne!(
            read_res.ok(),
            Some(Value::Ref(Some("old".into()))),
            "{label}: stale bytes returned from Files.readString"
        );
        assert!(
            state.host().unknown_host_call_count() > before,
            "{label}: Files.readString was not counted"
        );

        // 2. File.exists() on declared file and parent directory
        for target in [foo, parent] {
            let before = state.host().unknown_host_call_count();
            let exists_res = state
                .with_host_io(|host| {
                    let jar = NativeJar::default();
                    let path = Value::Host(HostRef::new(HostKind::Path, target));
                    let file = jar
                        .invoke_virtual_with_args(
                            "java/nio/file/Path",
                            "toFile",
                            "()Ljava/io/File;",
                            path,
                            &[],
                            host,
                        )
                        .unwrap();
                    jar.invoke_virtual_with_args("java/io/File", "exists", "()Z", file, &[], host)
                })
                .unwrap();
            assert_ne!(
                exists_res.ok(),
                Some(Value::Int(1)),
                "{label}: File.exists({target}) returned stale true"
            );
            assert!(
                state.host().unknown_host_call_count() > before,
                "{label}: File.exists({target}) was not counted"
            );
        }

        // 3. File.length() on declared file
        let before = state.host().unknown_host_call_count();
        let len_res = state
            .with_host_io(|host| {
                let jar = NativeJar::default();
                let path = Value::Host(HostRef::new(HostKind::Path, foo));
                let file = jar
                    .invoke_virtual_with_args(
                        "java/nio/file/Path",
                        "toFile",
                        "()Ljava/io/File;",
                        path,
                        &[],
                        host,
                    )
                    .unwrap();
                jar.invoke_virtual_with_args("java/io/File", "length", "()J", file, &[], host)
            })
            .unwrap();
        assert_ne!(
            len_res.ok(),
            Some(Value::Long(3)),
            "{label}: File.length returned stale 3"
        );
        assert!(
            state.host().unknown_host_call_count() > before,
            "{label}: File.length was not counted"
        );

        // 4. File.list() on parent directory
        let before = state.host().unknown_host_call_count();
        let _ = state
            .with_host_io(|host| {
                let jar = NativeJar::default();
                let path = Value::Host(HostRef::new(HostKind::Path, parent));
                let file = jar
                    .invoke_virtual_with_args(
                        "java/nio/file/Path",
                        "toFile",
                        "()Ljava/io/File;",
                        path,
                        &[],
                        host,
                    )
                    .unwrap();
                jar.invoke_virtual_with_args(
                    "java/io/File",
                    "list",
                    "()[Ljava/lang/String;",
                    file,
                    &[],
                    host,
                )
            })
            .unwrap();
        assert!(
            state.host().unknown_host_call_count() > before,
            "{label}: File.list() on parent dir was not counted"
        );

        // 5. Files.delete() on parent directory
        let before = state.host().unknown_host_call_count();
        let del_res = state
            .with_host_io(|host| {
                let path = Value::Host(HostRef::new(HostKind::Path, parent));
                NativeJar::default().invoke_static_site_with_args(
                    "java/nio/file/Files",
                    "delete",
                    "(Ljava/nio/file/Path;)V",
                    &[path],
                    host,
                )
            })
            .unwrap();
        assert!(
            !matches!(
                del_res,
                Err(horizon_native_java::NativeError::UncaughtException { ref class, .. })
                    if class == "java/nio/file/DirectoryNotEmptyException"
            ),
            "{label}: Files.delete(parent) threw model DirectoryNotEmptyException instead of counting"
        );
        assert!(
            state.host().unknown_host_call_count() > before,
            "{label}: Files.delete(parent) was not counted"
        );
    }

    #[test]
    fn refusal_and_bridge_counts_taint_declared_session_files() {
        // 1. State::record_refusal_only (used by loader::neoforge::refuse) taints and blocks real reads.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        assert!(
            !state.model_context().file_epoch().0,
            "no other unknown marks"
        );
        assert!(
            !state
                .host()
                .io_file_unknown("/horizon/game/config/mod/foo.json")
        );
        state.record_refusal_only("unmodelled neoforge callback".into());
        assert_real_read_counted(&mut state, "record_refusal_only");
        assert!(state.host().io_file_unknown("/horizon/game/config/mod"));
        assert!(state.host().io_file_unknown("/horizon/game/packs"));

        // 2. State::counted_refusal taints and blocks real reads.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        assert!(!state.model_context().file_epoch().0);
        let _ = state.counted_refusal("bridge refusal".into());
        assert_real_read_counted(&mut state, "counted_refusal");
        assert!(state.host().io_file_unknown("/horizon/game/packs"));

        // 3. Constructor count taints and blocks real reads.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        assert!(!state.model_context().file_epoch().0);
        state.record_constructor_count("demo/Sub#<init>()V".into());
        assert_real_read_counted(&mut state, "record_constructor_count");
        assert!(state.host().io_file_unknown("/horizon/game/packs"));

        // 4. Poison count taints and blocks real reads.
        let mut state = State::try_new(session_host(), Facts::default()).unwrap();
        assert!(!state.model_context().file_epoch().0);
        state.record_poison_count("bridge: poisoned");
        assert_real_read_counted(&mut state, "record_poison_count");
        assert!(state.host().io_file_unknown("/horizon/game/packs"));
    }

    #[test]
    fn attributed_file_inert_count_still_taints_declared_session_files() {
        let _install_lock = crate::bridge::installing();
        // Part A: with session files declared and NO other unknown marks present, a file_inert
        // attributed count latches taint and causes a real Files.readString to be counted.
        {
            let state = State::try_new(session_host(), Facts::default()).unwrap();
            let _guard = try_install(state).unwrap();
            let sid = crate::bridge::active_session_id();
            let (before_file, before_epoch) = crate::bridge::with_active_state(|s| {
                Ok((
                    s.host()
                        .io_file_unknown("/horizon/game/config/mod/foo.json"),
                    s.model_context().file_epoch().0,
                ))
            })
            .unwrap();
            assert!(!before_file);
            assert!(!before_epoch, "must start with no other unknown marks");
            record_attributed_count(
                sid,
                vec!["demo".into()],
                "java/util/concurrent/ExecutorService".into(),
                "invokeAll".into(),
                "(Ljava/util/Collection;)Ljava/util/List;".into(),
                true,
            );
            crate::bridge::with_active_state(|s| {
                assert!(
                    s.host()
                        .io_file_unknown("/horizon/game/config/mod/foo.json"),
                    "file_inert attributed count must taint mod/foo.json"
                );
                assert!(
                    s.host().io_file_unknown("/horizon/game/config/mod"),
                    "parent directory of declared file must be unknown"
                );
                assert!(
                    s.host().io_file_unknown("/horizon/game/packs"),
                    "file_inert attributed count must taint packs"
                );
                assert_real_read_counted(s, "attributed_file_inert");
                Ok(())
            })
            .unwrap();
        }
        // Part B: with NO session files declared, file_inert attributed count leaves the global
        // unknown-path epoch unchanged.
        {
            let state = State::try_new(StdHost::new(), Facts::default()).unwrap();
            let _guard = try_install(state).unwrap();
            let sid = crate::bridge::active_session_id();
            record_attributed_count(
                sid,
                vec!["demo".into()],
                "java/util/concurrent/ExecutorService".into(),
                "invokeAll".into(),
                "(Ljava/util/Collection;)Ljava/util/List;".into(),
                true,
            );
            let global_unknown =
                crate::bridge::with_active_state(|s| Ok(s.model_context().file_epoch().0)).unwrap();
            assert!(
                !global_unknown,
                "global epoch without session files must remain unchanged by file_inert"
            );
        }
    }

    #[test]
    fn ledger_counter_mutation_latches_session_taint_on_next_state_entry() {
        let _install_lock = crate::bridge::installing();
        let state = State::try_new(session_host(), Facts::default()).unwrap();
        let _guard = try_install(state).unwrap();
        let sid = crate::bridge::active_session_id();
        let ledger = crate::bridge::ledger_for_session(sid).unwrap();
        assert!(
            !crate::bridge::with_active_state(|s| Ok(s.model_context().file_epoch().0)).unwrap()
        );
        // Any SessionLedger counter write goes through counted_record::LedgerCounters and
        // bumps BUFFERED_LOADER_COUNTS so the very next State entry taints declared session files.
        ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_outside_context_refusal();
        crate::bridge::with_active_state(|s| {
            assert!(
                s.host()
                    .io_file_unknown("/horizon/game/config/mod/foo.json")
            );
            assert_real_read_counted(s, "ledger_outside_context_refusal");
            Ok(())
        })
        .unwrap();
    }
}
