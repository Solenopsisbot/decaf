//! Wave 1220 I2: the game-class island in a launch (docs/hotspot/island.md, "Launch
//! integration").
//!
//! A launch that declares the player's game jar (`--fabric-game-jar`, [`GameJar`]) hands the
//! island its inputs before the mod loader opens ([`declare`]): the declaration
//! (`data/island/shapes-26.3.txt`), the jar, the player's cache directory, the pinned resolver
//! class path (Fabric's own class-tweaker reader) and the declared config files with the launch's
//! config key. `decaf.rt.island.LaunchIsland` then prepares the island where `FabricClassLoader`
//! opens Mixin (so the weaver keeps the selected Mixins on island classes), builds it after
//! Mixin's config selection and before entrypoint slot 0 (`Entrypoints.open`), and publishes its
//! status, key, classes and open entries to the host once (`Bridge.islandReport`). [`summary`]
//! reads the outcome back for the report.
//!
//! Only a server launch has an island: the declaration pins the 26.3 server jar, and a client
//! launch runs the client jar, whose classes nothing has compared. A launch without a declared
//! jar declares nothing, and the island stays absent: every shape call counts as P9 counts it.

use crate::fabric_config::GameJar;
use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use serde_json::{Value, json};

/// The island declaration the launch hands over (names only, no game code).
const DECLARATION: &str = include_str!("../../data/island/shapes-26.3.txt");

const LAUNCH_ISLAND: &str = "decaf/rt/island/LaunchIsland";

/// What a launch declares for its island ([`declare`]).
#[derive(Clone, Debug)]
pub(crate) struct Inputs {
    pub game_jar: GameJar,
    /// `Declared.configInputs`: `config/NAME`, SHA-256 pairs (`FabricConfig::config_inputs`).
    pub config_inputs: Vec<String>,
}

/// The player's island cache: the bundler's inner jar is copied there once (`GameJar`), on the
/// player's machine only. `DECAF_CACHE_DIR/island`, else `~/.cache/decaf/hotspot/island`, as the
/// facts cache (`facts::cache_dir`).
fn cache_dir() -> Option<String> {
    let dir = match std::env::var_os("DECAF_CACHE_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => std::path::PathBuf::from(dir).join("island"),
        None => {
            std::path::PathBuf::from(std::env::var_os("HOME")?).join(".cache/decaf/hotspot/island")
        }
    };
    dir.to_str().map(str::to_owned)
}

/// Hand the island its inputs before `Entrypoints.open`, or reset it when this launch has none
/// (a server launch without a declared jar, or any client launch). Never refuses the launch: a
/// missing cache directory or resolver class path closes the island, with the reason.
pub(crate) fn declare(
    env: &mut JNIEnv,
    inputs: Option<&Inputs>,
    side: &str,
    config_key: Option<&str>,
) -> Result<(), String> {
    let Some(inputs) = inputs.filter(|_| side == "SERVER") else {
        return env
            .call_static_method(LAUNCH_ISLAND, "reset", "()V", &[])
            .map(drop)
            .map_err(|_| crate::java_error(env));
    };
    let declaration = jstring(env, Some(DECLARATION))?;
    let jar = jstring(env, Some(&inputs.game_jar.path))?;
    let cache = jstring(env, cache_dir().as_deref())?;
    let resolver = jstring(env, std::env::var(super::real::CLASS_PATH).ok().as_deref())?;
    let configs = crate::jstrings(env, &inputs.config_inputs)?;
    let key = jstring(env, Some(config_key.unwrap_or("")))?;
    // The running host joins the island's launch key by content, so a Decaf update misses the
    // island's caches (`LaunchIsland`, "Caches"). Unknown: nothing is cached.
    let host = std::env::current_exe().ok();
    let host = jstring(env, host.as_deref().and_then(std::path::Path::to_str))?;
    env.call_static_method(
        LAUNCH_ISLAND,
        "declare",
        concat!(
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;",
            "[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"
        ),
        &[
            JValue::Object(&declaration),
            JValue::Object(&jar),
            JValue::Object(&cache),
            JValue::Object(&resolver),
            JValue::Object(&configs),
            JValue::Object(&key),
            JValue::Object(&host),
        ],
    )
    .map(drop)
    .map_err(|_| crate::java_error(env))
}

/// A Java string, or null for `None`.
fn jstring<'l>(env: &mut JNIEnv<'l>, s: Option<&str>) -> Result<JObject<'l>, String> {
    match s {
        Some(s) => env
            .new_string(s)
            .map(JObject::from)
            .map_err(|e| e.to_string()),
        None => Ok(JObject::null()),
    }
}

/// The island's outcome for the report (`island`): `None` when the launch declared no game jar;
/// for a client launch, a closed island with the reason; otherwise what
/// `LaunchIsland.summary` says (status, key, classes, open entries, reasons, timing).
pub(crate) fn summary(
    env: &mut JNIEnv,
    inputs: Option<&Inputs>,
    side: &str,
) -> Result<Option<Value>, String> {
    if inputs.is_none() {
        return Ok(None);
    }
    if side != "SERVER" {
        return Ok(Some(json!({
            "status": "CLOSED",
            "reasons": ["the declaration pins the 26.3 server jar; a client launch runs the client jar"],
        })));
    }
    let text = env
        .call_static_method(LAUNCH_ISLAND, "summary", "()Ljava/lang/String;", &[])
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    if text.is_null() {
        return Ok(Some(
            json!({"status": "CLOSED", "reasons": ["the island was never built"]}),
        ));
    }
    let text = JString::from(text);
    let text: String = env.get_string(&text).map_err(|e| e.to_string())?.into();
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("island summary: {e}"))
}
