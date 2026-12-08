//! H7: Mixin on HotSpot (docs/hotspot/mixin.md).
//!
//! The JVM runs the real SpongePowered Mixin (`java/decaf/rt/mixin/`) over the classes the
//! Fabric mod loader defines. This side tells it which configs to load, decorated exactly as
//! Fabric Loader 0.20.1 decorates them, and turns what the weave could not answer into
//! counted calls:
//!
//! - [`config_rows`]: every selected mod's configs for this side, in Fabric's order, with
//!   the mod id and its `fabric-compat` level ([`compat::level`]); it refuses a mod set in
//!   which Fabric would run another MixinExtras than the host's;
//! - [`register`]: the counted-call total the weaver reads around selection and each weave;
//! - [`start_failure`]: why Mixin could not open or select, as a bootstrap failure;
//! - [`record_loads`]: one `Owner#<load>()V` per load of a class whose weave is uncertain
//!   (see `MixinWeaver`), and per failed transformation (Mixin rejected the weave; the class
//!   load was refused).
//!
//! `loader::fabric::Plan::open` calls [`register`] and [`start_failure`] itself, so every
//! launcher that opens a plan (`loader::run`, H10's embedded launch) gets both.
//!
//! Game (shim) targets are not woven: they keep H5a's counted loads and Decaf's
//! mixin-to-hook routing, unchanged.
pub mod compat;

use horizon_native_java::{Host, MethodRef};
use jni::objects::{JClass, JObjectArray, JString};
use jni::{JNIEnv, NativeMethod};
use serde_json::Value;
use std::ffi::c_void;
use std::io::Read;

/// The MixinExtras the host runs: the copy Fabric Loader 0.20.1 bundles as the builtin mod
/// `mixinextras` (`META-INF/jars/mixinextras-fabric-0.5.5.jar`; `scripts/fetch_mixin.sh` pins
/// the same jar). Fabric Loader 0.19.3's 0.5.4 until 2026-12-08.
pub const MIXINEXTRAS_VERSION: &str = "0.5.5";

/// Register `decaf.rt.mixin.Counted`'s native. The weaver calls it once while opening and
/// fails closed (a recorded launch failure) when it is missing.
pub fn register(env: &mut JNIEnv) -> Result<(), String> {
    env.register_native_methods(
        "decaf/rt/mixin/Counted",
        &[NativeMethod {
            name: "total".into(),
            sig: "()J".into(),
            fn_ptr: counted_total as *mut c_void,
        }],
    )
    .map_err(|e| format!("RegisterNatives (mixin): {e}"))
}

extern "system" fn counted_total(mut env: JNIEnv<'_>, _: JClass<'_>) -> i64 {
    decaf_hotspot::native::boundary(&mut env, -1, |_| {
        crate::bridge::with(|s| s.unknown_count() as i64)
    })
}

/// The four strings per config that `decaf.rt.mixin.Weaving.open` takes: mod id, config
/// path, `fabric-compat` (or -1 when Decaf cannot compute Fabric's level) and the jar's
/// index in `paths`. `order` lists the jars in `FabricLoader.getModsInternal()` order (mod
/// id order), which is the order Fabric adds their configs in.
pub fn config_rows(
    paths: &[String],
    order: impl IntoIterator<Item = usize>,
    client: bool,
) -> Result<Vec<String>, String> {
    let indices: Vec<usize> = order.into_iter().collect();
    let per_jar = |index: usize| -> Result<Vec<String>, String> {
        let path = &paths[index];
        let metadata = fabric_metadata(path)?;
        let Some(id) = metadata.get("id").and_then(Value::as_str) else {
            return Ok(Vec::new());
        };
        mixinextras_matches(path, id, &metadata)?;
        let compat = compat::level(&metadata).unwrap_or(-1);
        let configs = side_configs(&metadata, client);
        let mut out = Vec::with_capacity(configs.len() * 4);
        for config in configs {
            out.extend([id.to_owned(), config, compat.to_string(), index.to_string()]);
        }
        Ok(out)
    };
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1)
        .clamp(1, 4)
        .min(indices.len());
    if workers <= 1 || indices.len() < 4 {
        let mut rows = Vec::new();
        for index in indices {
            rows.extend(per_jar(index)?);
        }
        return Ok(rows);
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut results: Vec<Option<Result<Vec<String>, String>>> =
        (0..indices.len()).map(|_| None).collect();
    let results_mu = std::sync::Mutex::new(&mut results);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let pos = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if pos >= indices.len() {
                        break;
                    }
                    local.push((pos, per_jar(indices[pos])));
                }
                let mut guard = results_mu.lock().unwrap();
                for (pos, res) in local {
                    guard[pos] = Some(res);
                }
            });
        }
    });
    let mut rows = Vec::new();
    for slot in results {
        rows.extend(slot.expect("every jar index processed")?);
    }
    Ok(rows)
}

/// Refuse a mod set in which Fabric would run another MixinExtras than the host's.
///
/// Fabric resolves `mixinextras` like any mod id: a mod that nests a newer copy replaces the
/// builtin one, and a mod whose `depends` range leaves the builtin version out, or whose
/// `breaks` range takes it in, selects another copy or fails. The host's MixinExtras is fixed on the parent class path
/// when the JVM starts, and H10's embedded launch shares that JVM, so Decaf cannot swap the
/// copy per mod set; it refuses the launch instead of running the builtin copy silently.
fn mixinextras_matches(path: &str, id: &str, metadata: &Value) -> Result<(), String> {
    if id == "mixinextras" {
        let version = metadata
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("");
        if compat::newer(version, MIXINEXTRAS_VERSION) != Some(false) {
            return Err(format!(
                "{path}: Fabric would run the bundled MixinExtras {version} (the newest copy \
                 wins); Decaf runs only MixinExtras {MIXINEXTRAS_VERSION}"
            ));
        }
    }
    for (key, wanted) in [("depends", true), ("breaks", false)] {
        if let Some(matcher) = metadata.get(key).and_then(|deps| deps.get("mixinextras"))
            && compat::admits(matcher, MIXINEXTRAS_VERSION) != Some(wanted)
        {
            return Err(format!(
                "{path}: mod {id} {key} mixinextras {matcher}, so Fabric would not run the \
                 builtin MixinExtras {MIXINEXTRAS_VERSION}, the only one Decaf runs"
            ));
        }
    }
    Ok(())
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

pub(crate) fn fabric_metadata(path: &str) -> Result<Value, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut zip =
        zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| format!("{path}: {e}"))?;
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
            s.backend
                .host()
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
    use super::{config_rows, mixinextras_matches, side_configs};
    use serde_json::json;
    use std::io::Write;
    use std::path::Path;

    fn write_fabric_jar(path: &Path, metadata: Option<&str>) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        if let Some(json_text) = metadata {
            zip.start_file("fabric.mod.json", opts).unwrap();
            zip.write_all(json_text.as_bytes()).unwrap();
        } else {
            zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
            zip.write_all(b"Manifest-Version: 1.0\n").unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn only_the_hosts_mixinextras_runs() {
        let check =
            |id: &str, metadata: serde_json::Value| mixinextras_matches("m.jar", id, &metadata);
        assert!(check("mixinextras", json!({"version": "0.5.4"})).is_ok());
        assert!(check("mixinextras", json!({"version": "0.4.1"})).is_ok());
        assert!(check("mixinextras", json!({"version": "0.9.0"})).is_err());
        assert!(check("mixinextras", json!({"version": "${version}"})).is_err());
        assert!(check("user", json!({"depends": {"mixinextras": ">=0.3.5"}})).is_ok());
        assert!(check("user", json!({"depends": {"mixinextras": ">=0.9.0"}})).is_err());
        assert!(check("user", json!({"depends": {"mixinextras": 5}})).is_err());
        assert!(check("user", json!({"depends": {"fabricloader": ">=0.15"}})).is_ok());
        assert!(check("user", json!({"breaks": {"mixinextras": ">=0.5.0"}})).is_err());
        assert!(check("user", json!({"breaks": {"mixinextras": "<0.5.0"}})).is_ok());
        assert!(check("user", json!({"breaks": {"mixinextras": ">=banana"}})).is_err());
    }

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

    #[test]
    fn config_rows_parallel_order_and_first_error_are_deterministic() {
        let dir = std::env::temp_dir().join(format!(
            "decaf-mixin-config-rows-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // 8 valid jars in non-sequential order: verify parallel config_rows preserves exact order
        // on both server and client sides across repeated runs.
        let mut paths = Vec::new();
        for i in 0..8usize {
            let p = dir.join(format!("mod_{i}.jar"));
            let meta = json!({
                "id": format!("mod_{i}"),
                "version": "1.0.0",
                "mixins": [
                    format!("m{i}_both.json"),
                    {"config": format!("m{i}_server.json"), "environment": "server"},
                    {"config": format!("m{i}_client.json"), "environment": "client"}
                ]
            });
            write_fabric_jar(&p, Some(&meta.to_string()));
            paths.push(p.to_string_lossy().into_owned());
        }
        let order = [5, 2, 7, 0, 4, 1, 6, 3];
        for client in [false, true] {
            let mut expected = Vec::new();
            for &idx in &order {
                expected.extend(config_rows(&paths, [idx], client).unwrap());
            }
            assert_eq!(expected.len(), order.len() * 2 * 4);
            for _ in 0..16 {
                let actual = config_rows(&paths, order.iter().copied(), client).unwrap();
                assert_eq!(actual, expected);
            }
        }

        // 8 jars where multiple entries in `order` fail (positions 2, 4, and 6): must always report
        // the exact first failing jar in `order` regardless of worker thread scheduling.
        let mut fail_paths = Vec::new();
        for i in 0..8usize {
            let p = dir.join(format!("fail_{i}.jar"));
            match i {
                // order[2] == 7 -> first error: incompatible bundled MixinExtras
                7 => write_fabric_jar(
                    &p,
                    Some(&json!({"id": "mixinextras", "version": "0.9.0"}).to_string()),
                ),
                // order[4] == 4 -> second error: missing fabric.mod.json
                4 => write_fabric_jar(&p, None),
                // order[6] == 6 -> third error: malformed JSON
                6 => write_fabric_jar(&p, Some("{not valid json")),
                _ => write_fabric_jar(
                    &p,
                    Some(&json!({"id": format!("ok_{i}"), "version": "1.0.0"}).to_string()),
                ),
            }
            fail_paths.push(p.to_string_lossy().into_owned());
        }
        let first_fail_path = &fail_paths[order[2]];
        for _ in 0..16 {
            let err = config_rows(&fail_paths, order.iter().copied(), false).unwrap_err();
            assert!(
                err.contains(first_fail_path) && err.contains("MixinExtras 0.9.0"),
                "expected first-in-order error for {first_fail_path}, got: {err}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
