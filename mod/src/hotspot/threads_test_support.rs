//! Minimal internal bridge/sandbox hooks for dedicated Stage 1 integration test binaries
//! (`tests/threads_destroy_bounded.rs`, `tests/threads_poison_gate.rs`,
//! `tests/threads_session_reuse.rs`). Not part of the public embedder API.

use crate::hotspot::{bridge, facts, sandbox};
use crate::runtime::StdHost;
use jni::JNIEnv;
use std::path::{Path, PathBuf};
use std::process::Command;

pub use crate::hotspot::bridge::AttributedEvent;

pub fn register_sandbox(env: &mut JNIEnv<'_>) -> Result<(), String> {
    sandbox::register(env)
}

pub fn register_mixin(env: &mut JNIEnv<'_>) -> Result<(), String> {
    crate::hotspot::mixin::register(env)
}

pub fn scope<'l, T>(
    env: &mut JNIEnv<'l>,
    run: impl FnOnce(&mut JNIEnv<'l>) -> Result<T, String>,
) -> Result<T, String> {
    bridge::scope(env, run)
}

pub fn try_install_empty() -> Result<bridge::Installation, String> {
    let state = bridge::State::try_new(StdHost::new(), facts::Facts::default())?;
    bridge::try_install(state)
}

/// A session with one declared absent folder, `/horizon/game/<name>`.
pub fn try_install_with_folder(name: &str) -> Result<bridge::Installation, String> {
    let mut host = StdHost::new();
    host.declare_session_folders(&std::collections::BTreeSet::from([name.to_owned()]))?;
    let state = bridge::State::try_new(host, facts::Facts::default())?;
    bridge::try_install(state)
}

/// Make every file but the declared ones unknown, as a counted mod call would.
pub fn mark_files_unknown() -> Result<(), String> {
    bridge::try_with(|state| {
        let skipped = crate::runtime::MethodRef {
            owner: "demo/Plugin".into(),
            name: "skipped".into(),
            descriptor: "()V".into(),
        };
        state
            .model_context()
            .note_counted_call(&skipped, crate::runtime::OperandTier::Other);
    })
    .map_err(|fail| format!("mark files: {fail:?}"))
}

/// The paths a report calls `unordered`.
pub fn unordered_files() -> Result<Vec<String>, String> {
    bridge::try_with(|state| state.unordered_files()).map_err(|fail| format!("order: {fail:?}"))
}

pub fn finish_window(env: &mut JNIEnv<'_>) -> Result<Option<String>, String> {
    bridge::finish_window(env)
}

pub fn close_empty_session() -> Result<(usize, usize, usize, StdHost), String> {
    let ((unknown, refusals, outside), host) = bridge::close_with_host(|s| {
        (
            s.backend.host().unknown_host_call_count(),
            s.refusals.len(),
            bridge::outside_context_refusals(),
        )
    })?;
    Ok((unknown, refusals, outside, host))
}

pub fn teardown_threads(
    env: &mut JNIEnv<'_>,
    session_id: u64,
    single_launch: bool,
) -> Result<(), String> {
    bridge::teardown_threads(env, session_id, single_launch)
}

pub fn active_session_id() -> u64 {
    bridge::active_session_id()
}

pub fn jvm_poisoned() -> Option<String> {
    bridge::jvm_poisoned()
}

pub fn late_events_for(session_id: u64) -> Vec<AttributedEvent> {
    bridge::ledger_for_session(session_id).map_or_else(Vec::new, |l| {
        l.lock()
            .unwrap_or_else(|e| e.into_inner())
            .late_events
            .clone()
    })
}

pub fn off_thread_counts_for(session_id: u64) -> Vec<(Vec<String>, String, usize)> {
    bridge::ledger_for_session(session_id).map_or_else(Vec::new, |l| {
        l.lock()
            .unwrap_or_else(|e| e.into_inner())
            .off_thread_counts
            .iter()
            .map(|((mods, key), &n)| (mods.clone(), key.clone(), n))
            .collect()
    })
}

pub fn bridge_events_for(session_id: u64) -> Vec<AttributedEvent> {
    bridge::ledger_for_session(session_id).map_or_else(Vec::new, |l| {
        l.lock()
            .unwrap_or_else(|e| e.into_inner())
            .off_thread_bridge_refusals
            .clone()
    })
}

pub fn off_thread_refusals_for(session_id: u64) -> Vec<AttributedEvent> {
    bridge::ledger_for_session(session_id).map_or_else(Vec::new, |l| {
        l.lock()
            .unwrap_or_else(|e| e.into_inner())
            .off_thread_refusals
            .clone()
    })
}

pub fn java_error(env: &mut JNIEnv<'_>) -> String {
    crate::hotspot::java_error(env)
}

pub(crate) fn collect_java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(name, "fixtures" | "impl" | "tests") {
                continue;
            }
            collect_java_sources(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("java") {
            out.push(path);
        }
    }
}

/// Compile `java/decaf/rt` plus `probe_rel_path` containing `probe_source` into `classes_dir`.
pub fn compile_runtime_with_probe(
    work_dir: &Path,
    probe_rel_path: &str,
    probe_source: &str,
) -> PathBuf {
    let src_dir = work_dir.join("src");
    let classes_dir = work_dir.join("classes");
    std::fs::create_dir_all(&classes_dir).unwrap();
    let probe_path = src_dir.join(probe_rel_path);
    std::fs::create_dir_all(probe_path.parent().unwrap()).unwrap();
    std::fs::write(&probe_path, probe_source).unwrap();

    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    collect_java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    sources.push(probe_path);

    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-d"])
        .arg(&classes_dir)
        .args(&sources)
        .output()
        .expect("invoke javac");
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    classes_dir
}

/// Hold the same admission ticket acquired by a registered JNI callback.
pub fn native_ticket() -> Option<impl Drop> {
    crate::hotspot::vm::enter_worker_native()
}

/// Exercise the CLI interval between snapshotting the report and closing admission.
pub fn seal_empty_report() -> Result<(), String> {
    bridge::try_with(|state| bridge::seal_report(state, &mut Vec::new()))
        .map_err(|fail| format!("seal report: {fail:?}"))
}

/// Install a session seeded with a custom `StdHost` (for collection-point benchmarks and leak checks).
pub fn try_install_host(host: StdHost) -> Result<bridge::Installation, String> {
    let state = bridge::State::try_new(host, facts::Facts::default())?;
    bridge::try_install(state)
}

/// Run `bridge::collection_point()` on the installed session.
pub fn collection_point() -> Result<(), String> {
    bridge::collection_point()
}

/// Borrow the installed session's `HostContext` for host-side test setup or tick work.
pub fn with_model_context<R>(
    f: impl FnOnce(&mut crate::runtime::hotspot_api::HostContext<'_, 'static>) -> R,
) -> Result<R, String> {
    bridge::try_with(|state| {
        let mut ctx = state.model_context();
        f(&mut ctx)
    })
    .map_err(|fail| format!("model context: {fail:?}"))
}

/// Snapshot host-side leak & collection counters: `(retained_count, freed_object_ranges, collection_count, live_io_paths)`.
pub fn host_leak_stats() -> Result<(usize, usize, usize, usize), String> {
    use crate::runtime::Host;
    bridge::try_with(|state| {
        let h = state.backend.host();
        (
            h.retained_count(),
            h.freed_object_ranges(),
            h.collection_count(),
            h.persistent_io_state().0.len(),
        )
    })
    .map_err(|fail| format!("host stats: {fail:?}"))
}
