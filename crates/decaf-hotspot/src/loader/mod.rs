pub mod exact;
pub mod fabric;
pub mod neoforge;
pub mod real;
mod run;
pub(super) use run::run;

use jni::JNIEnv;
use jni::objects::JValue;

/// Bind slf4j to the game's Log4j with the launcher's configuration before the first mod
/// loader opens (docs/hotspot/sandbox.md, "Game logging"). `config` names a
/// `decaf.rt.logging.GameLogging.Config`: `SERVER` (vanilla and Fabric dedicated servers),
/// `FML_SERVER` (NeoForge's dedicated server) or `CLIENT` (either loader's client). A loader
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
