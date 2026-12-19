pub mod exact;
pub mod fabric;
/// H10 in-game r4 B5: a dual-loader jar on a Fabric launch, as Fabric reads its Mixin configs.
pub mod fabric_view;
pub mod neoforge;
pub mod real;
mod run;
pub(super) use run::run;
/// H10 round 1: the start and synthetic ticks through `embed` (`decaf-hotspot ticks`).
mod ticks;
pub(super) use ticks::run as ticks;

use jni::JNIEnv;
use jni::objects::JValue;

/// Reserve an initially empty, private parent-loader resource directory before
/// starting the one-shot VM. The trusted runtime receives its path directly from
/// this invocation. No option or system property can opt an embedded VM in.
fn create_fabric_vm<'vm>(
    owner: &'vm mut Option<crate::vm::Vm>,
    cp: &str,
    overlay: &mut Option<tempfile::TempDir>,
    declared_tmpdir: bool,
) -> Result<(&'vm crate::vm::Vm, f64), String> {
    // Application archives require an immutable all-jar class path. Keep the
    // ordinary shared surface for these launches and the reusable embedder.
    if std::env::var_os("DECAF_ARCHIVE_MODE").is_some() {
        return crate::create_vm_with_tmpdir(owner, cp, declared_tmpdir);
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
    crate::create_vm_with_tmpdir(
        owner,
        class_path
            .to_str()
            .ok_or("non-Unicode Fabric shim class path")?,
        declared_tmpdir,
    )
}

/// Use the resolver's existing attachment only after a successful selection.
/// A launch refused by the resolver must keep its original diagnostic.
fn reserve_game_access(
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
    let exact: Vec<String> = crate::bridge::EXACT_SHIM_OBJECT_OVERRIDDEN
        .iter()
        .chain(crate::bridge::EXACT_SHIM_IDENTITY_OBJECT)
        .chain(crate::bridge::EXACT_SHIM_DFU_CODEC)
        .map(|entry| entry.class.to_owned())
        .collect();
    let protected = crate::jstrings(env, &exact)?;
    env.call_static_method(
        "decaf/rt/sandbox/LaunchAccess",
        "reserve",
        "(Ljava/lang/String;[Ljava/lang/String;)V",
        &[JValue::Object(&location), JValue::Object(&protected)],
    )
    .map_err(|_| crate::java_error(env))?;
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
    .map_err(|_| crate::java_error(env))?;
    Ok(())
}
