//! H7: Mixin on HotSpot (docs/hotspot/mixin.md).
//!
//! The JVM runs the real SpongePowered Mixin (`java/decaf/rt/mixin/`) over the classes the
//! Fabric mod loader defines. This side tells it which configs to load, decorated exactly as
//! Fabric Loader 0.19.3 decorates them, and turns what the weave could not answer into
//! counted calls:
//!
//! - [`config_rows`]: every selected mod's configs for this side, in Fabric's order, with
//!   the mod id and its `fabric-compat` level ([`compat::level`]);
//! - [`record_loads`]: one `Owner#<load>()V` per load of a mod class the weave left
//!   incomplete (a mixin that also targets a game class stays with H5a's guards), and per
//!   failed transformation (Mixin rejected the weave; the class load was refused).
//!
//! Game (shim) targets are not woven: they keep H5a's counted loads and Decaf's
//! mixin-to-hook routing, unchanged.
pub mod compat;

use horizon_native_java::{Host, MethodRef};
use jni::JNIEnv;
use jni::objects::{JObjectArray, JString};
use serde_json::Value;
use std::io::Read;

/// The four strings per config that `decaf.rt.mixin.Weaving.open` takes: mod id, config
/// path, `fabric-compat` (or -1 when Decaf cannot compute Fabric's level) and the jar's
/// index in `paths`. `order` lists the jars in `FabricLoader.getModsInternal()` order (mod
/// id order), which is the order Fabric adds their configs in.
pub fn config_rows(
    paths: &[String],
    order: impl IntoIterator<Item = usize>,
    client: bool,
) -> Result<Vec<String>, String> {
    let mut rows = Vec::new();
    for index in order {
        let path = &paths[index];
        let metadata = fabric_metadata(path)?;
        let Some(id) = metadata.get("id").and_then(Value::as_str) else {
            continue;
        };
        let compat = compat::level(&metadata).unwrap_or(-1);
        for config in side_configs(&metadata, client) {
            rows.extend([id.to_owned(), config, compat.to_string(), index.to_string()]);
        }
    }
    Ok(rows)
}

/// `LoaderModMetadata.getMixinConfigs(env)`: a string entry applies on both sides; an
/// object `{config, environment}` applies on its environment (`*` or absent: both).
fn side_configs(metadata: &Value, client: bool) -> Vec<String> {
    let Some(entries) = metadata.get("mixins").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|entry| match entry {
            Value::String(path) => Some(path.clone()),
            Value::Object(fields) => {
                let path = fields.get("config")?.as_str()?;
                let applies = match fields.get("environment").and_then(Value::as_str) {
                    None | Some("*") => true,
                    Some("client") => client,
                    Some("server") => !client,
                    Some(_) => false,
                };
                applies.then(|| path.to_owned())
            }
            _ => None,
        })
        .collect()
}

fn fabric_metadata(path: &str) -> Result<Value, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{path}: {e}"))?;
    let mut text = String::new();
    zip.by_name("fabric.mod.json")
        .map_err(|e| format!("{path}: fabric.mod.json: {e}"))?
        .read_to_string(&mut text)
        .map_err(|e| format!("{path}: fabric.mod.json: {e}"))?;
    // Fabric's metadata parser accepts what serde_json does for these keys; a document it
    // cannot read never got this far (H5a's resolver parsed it already).
    serde_json::from_str(&text).map_err(|e| format!("{path}: fabric.mod.json: {e}"))
}

/// Count every load the weave could not answer, read once outside any JNI callback (see
/// `loader::fabric::record_refused_loads`).
pub fn record_loads(env: &mut JNIEnv) -> Result<(), String> {
    let names = strings(env, "mixinCounts")?;
    if names.is_empty() {
        return Ok(());
    }
    crate::bridge::with(|s| {
        for name in names {
            let call = MethodRef {
                owner: name.replace('.', "/"),
                name: "<load>".into(),
                descriptor: "()V".into(),
            };
            s.host
                .unknown_operand_call(&call)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}

/// Why Mixin's config selection failed, or `None`. A config plugin's `onLoad` runs during
/// selection; if it fails (a refused host answer, an exception) Mixin's state is unknown, so
/// the launch stops there like a failed bootstrap and every later weave refuses.
pub fn start_failure(env: &mut JNIEnv) -> Result<Option<String>, String> {
    let value = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "mixinFailure",
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    if value.is_null() {
        return Ok(None);
    }
    let text: String = env
        .get_string(&JString::from(value))
        .map_err(|e| e.to_string())?
        .into();
    Ok(Some(format!("mixin config selection: {text}")))
}

/// The weave's summary for the report, or `None` when the real Mixin did not run.
pub fn summary(env: &mut JNIEnv) -> Result<Option<Value>, String> {
    let value = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "mixinSummary",
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    if value.is_null() {
        return Ok(None);
    }
    let text: String = env
        .get_string(&JString::from(value))
        .map_err(|e| e.to_string())?
        .into();
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| e.to_string())
}

fn strings(env: &mut JNIEnv, method: &str) -> Result<Vec<String>, String> {
    let array = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            method,
            "()[Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let array = JObjectArray::from(array);
    let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(length as usize);
    for i in 0..length {
        let element = env
            .get_object_array_element(&array, i)
            .map_err(|e| e.to_string())?;
        out.push(
            env.get_string((&element).into())
                .map_err(|e| e.to_string())?
                .into(),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::side_configs;
    use serde_json::json;

    #[test]
    fn configs_follow_fabric_environment_entries() {
        let metadata = json!({"mixins": [
            "both.json",
            {"config": "client.json", "environment": "client"},
            {"config": "server.json", "environment": "server"},
            {"config": "star.json", "environment": "*"},
            {"config": "plain.json"}
        ]});
        assert_eq!(
            side_configs(&metadata, false),
            ["both.json", "server.json", "star.json", "plain.json"]
        );
        assert_eq!(
            side_configs(&metadata, true),
            ["both.json", "client.json", "star.json", "plain.json"]
        );
    }
}
