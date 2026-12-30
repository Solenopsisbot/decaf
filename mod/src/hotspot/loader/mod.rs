/// wave-1220 P2: the roots of Fabric Loader 0.20.1's built-in containers.
pub(crate) mod builtin_roots;
pub mod exact;
pub mod fabric;
/// H10 in-game r4 B5: a dual-loader jar on a Fabric launch, as Fabric reads its Mixin configs.
pub mod fabric_view;
pub(crate) mod launch_classpath;
pub mod neoforge;
pub mod real;
mod run;
pub(super) use run::run;
/// H10 round 1: the start and synthetic ticks through `embed` (`decaf-hotspot ticks`).
mod ticks;
pub(super) use ticks::run as ticks;

use jni::JNIEnv;
use jni::objects::JValue;

/// The tasks the entrypoints left with `Minecraft.submit`, when this command ends its start.
/// It has no client tick to run them on, so each is counted and none is run.
fn count_undrained_client_tasks() -> Result<usize, String> {
    crate::hotspot::bridge::try_with(|state| {
        let host = state.backend.host();
        let pending = host.pending_client_tasks();
        for _ in 0..pending {
            host.note_unknown_game_hook(
                "hotspot: Minecraft.submit task not run: this command has no client tick",
            );
        }
        pending
    })
    .map_err(|fail| format!("bridge session: {fail:?}"))
}

/// The report's `client_tasks`, left out when nothing was submitted.
fn report_undrained_client_tasks(report: &mut serde_json::Value, pending: usize) {
    if pending > 0 {
        report["client_tasks"] = serde_json::json!({
            "queued": pending,
            "ran": 0,
            "pending": pending,
            "reason": "this command has no client tick; the tasks' futures are still pending",
        });
    }
}

/// The command owns one VM for one Fabric pack.
fn create_fabric_vm<'vm>(
    owner: &'vm mut Option<crate::hotspot::vm::Vm>,
    cp: &str,
    overlay: &mut Option<tempfile::TempDir>,
    declared_tmpdir: bool,
) -> Result<(&'vm crate::hotspot::vm::Vm, f64), String> {
    let cp = single_pack_class_path(cp, overlay)?;
    crate::hotspot::create_vm_with_tmpdir(owner, &cp, declared_tmpdir)
}

/// A fresh VM dedicated to one pack can put its own private resource directory
/// first. Keep it alive through VM shutdown, including the last listener.
/// Application archives require an immutable all-jar class path.
pub(crate) fn single_pack_class_path(
    cp: &str,
    overlay: &mut Option<tempfile::TempDir>,
) -> Result<String, String> {
    if std::env::var_os("DECAF_ARCHIVE_MODE").is_some() {
        return Ok(cp.to_owned());
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("decaf-access-");
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let dir = overlay.insert(
        builder
            .tempdir()
            .map_err(|e| format!("creating Fabric shim directory: {e}"))?,
    );
    let path = dir.path().canonicalize().map_err(|e| e.to_string())?;
    let class_path = std::env::join_paths(std::iter::once(path).chain(std::env::split_paths(cp)))
        .map_err(|e| format!("Fabric shim class path: {e}"))?;
    class_path
        .into_string()
        .map_err(|_| "non-Unicode Fabric shim class path".into())
}

/// Use the resolver's existing attachment only after a successful selection.
/// A launch refused by the resolver must keep its original diagnostic.
pub(crate) fn reserve_game_access(
    env: &mut JNIEnv,
    overlay: Option<&tempfile::TempDir>,
) -> Result<(), String> {
    let Some(dir) = overlay else {
        return Ok(());
    };
    let path = dir.path().canonicalize().map_err(|e| e.to_string())?;
    let location = env
        .new_string(path.to_str().ok_or("non-Unicode Fabric shim directory")?)
        .map_err(|e| e.to_string())?;
    // Exact carriers were audited against the original shim surface.
    // A selected access row cannot change that proof's class or method flags.
    let exact: Vec<String> = crate::hotspot::bridge::EXACT_SHIM_OBJECT_OVERRIDDEN
        .iter()
        .chain(crate::hotspot::bridge::EXACT_SHIM_IDENTITY_OBJECT)
        .chain(crate::hotspot::bridge::EXACT_SHIM_DFU_CODEC)
        .map(|entry| entry.class.to_owned())
        .collect();
    let protected = crate::hotspot::jstrings(env, &exact)?;
    env.call_static_method(
        "decaf/rt/sandbox/LaunchAccess",
        "reserve",
        "(Ljava/lang/String;[Ljava/lang/String;)V",
        &[JValue::Object(&location), JValue::Object(&protected)],
    )
    .map_err(|_| crate::hotspot::java_error(env))?;
    Ok(())
}

/// Bind slf4j to the game's Log4j with the launcher's configuration before the first mod
/// loader opens (docs/hotspot/sandbox.md, "Game logging"). `config` names a
/// `decaf.rt.logging.GameLogging.Config`: `SERVER` (vanilla and Fabric dedicated servers),
/// `FML_SERVER` (NeoForge's dedicated server), `CLIENT` (vanilla and Fabric clients) or
/// `FML_CLIENT` (NeoForge's client: the launcher's configuration plus FML's markers). A loader
/// opened without this gets the dedicated server's (`GameLogging.ensure`).
pub fn install_game_logging(env: &mut JNIEnv, config: &str) -> Result<(), String> {
    let name = env.new_string(config).map_err(|e| e.to_string())?;
    env.call_static_method(
        "decaf/rt/logging/GameLogging",
        "install",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&name)],
    )
    .map_err(|_| crate::hotspot::java_error(env))?;
    Ok(())
}
