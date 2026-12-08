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

/// Why [`config_rows`] gave no rows: a mod set whose MixinExtras is not the host's
/// ([`mixinextras_matches`], a resolve-time refusal: Fabric's resolver is where the choice is
/// made) or a `fabric.mod.json` the reader could not take (a load-time one).
#[derive(Debug)]
pub enum RowsError {
    MixinExtras(String),
    Metadata(String),
}

impl std::fmt::Display for RowsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MixinExtras(reason) | Self::Metadata(reason) => f.write_str(reason),
        }
    }
}

/// The four strings per config that `decaf.rt.mixin.Weaving.open` takes: mod id, config
/// path, `fabric-compat` (or -1 when Decaf cannot compute Fabric's level) and the jar's
/// index in `paths`. `order` lists the jars in `FabricLoader.getModsInternal()` order (mod
/// id order), which is the order Fabric adds their configs in.
pub fn config_rows(
    paths: &[String],
    order: impl IntoIterator<Item = usize>,
    client: bool,
) -> Result<Vec<String>, RowsError> {
    let indices: Vec<usize> = order.into_iter().collect();
    let per_jar = |index: usize| -> Result<Vec<String>, RowsError> {
        let path = &paths[index];
        let metadata = fabric_metadata(path).map_err(RowsError::Metadata)?;
        let Some(id) = metadata.get("id").and_then(Value::as_str) else {
            return Ok(Vec::new());
        };
        mixinextras_matches(path, id, &metadata).map_err(RowsError::MixinExtras)?;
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
    let mut results: Vec<Option<Result<Vec<String>, RowsError>>> =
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

/// The ids Fabric Loader 0.20.1's own nested MixinExtras answers to: its `id` and its one
/// `provides` alias (`fabric-loader-0.20.1.jar`'s `META-INF/jars/mixinextras-fabric-0.5.5.jar`).
pub(crate) const MIXINEXTRAS_IDS: [&str; 2] = ["mixinextras", "com_github_llamalad7_mixinextras"];

/// The MixinExtras id a mod jar itself answers to, through its `id` or `provides`, or `None`.
///
/// hotspot-compat review: Fabric resolves those ids among every provider, the loader's own
/// 0.5.5 included, and may pick another (a nested `mixinextras 0.4.1` providing the alias
/// that a mod's range then needs, or `fake_mx` providing `mixinextras` at 0.9.0). Decaf runs
/// only the host's copy and does not model that choice: any other provider refuses the
/// launch at resolve. Compared without case, so a near-miss refuses too.
pub(crate) fn mixinextras_provider<'a>(
    id: Option<&'a str>,
    provides: &'a [String],
) -> Option<&'a str> {
    id.into_iter()
        .chain(provides.iter().map(String::as_str))
        .find(|name| {
            MIXINEXTRAS_IDS
                .iter()
                .any(|ours| name.eq_ignore_ascii_case(ours))
        })
}

/// Whether Fabric Loader 0.20.1 provably drops this *nested* jar in favour of its own
/// MixinExtras 0.5.5, given its `fabric.mod.json` (`metadata`), so Decaf may drop it too.
///
/// hotspot-mixinextras-jij: checked against the real resolver (`tests/oracle/JijOracle.java`,
/// `loader::fabric` tests `nested_mixinextras_*`). Fabric keeps the newest copy of an id, so
/// a nested older `mixinextras` loses to the loader's 0.5.5, unless selecting it would load
/// more: its own nested jars, or an extra `provides` some mod needs, make Fabric take the
/// older copy instead. So the allow-list is: `id` exactly `mixinextras`; a `version` the
/// strict grammar reads, strictly before 0.5.5; `provides` at most the alias; no `jars`; and
/// no `depends`/`breaks` of its own on either MixinExtras id. The caller only asks this of
/// a nested jar (a top-level copy beats the builtin one in Fabric whatever its version) and
/// still checks every remaining range on either id against 0.5.5 ([`config_rows`]).
pub(crate) fn dropped_for_builtin(metadata: &Value) -> bool {
    let names_ours = |key: &str| {
        metadata.get(key).is_some_and(|entries| {
            entries.as_object().is_none_or(|entries| {
                entries.keys().any(|id| {
                    MIXINEXTRAS_IDS
                        .iter()
                        .any(|ours| id.eq_ignore_ascii_case(ours))
                })
            })
        })
    };
    metadata.get("id").and_then(Value::as_str) == Some(MIXINEXTRAS_IDS[0])
        && metadata
            .get("version")
            .and_then(Value::as_str)
            .and_then(|version| compat::before(version, MIXINEXTRAS_VERSION))
            == Some(true)
        && metadata.get("provides").is_none_or(|provides| {
            provides.as_array().is_some_and(|names| {
                names
                    .iter()
                    .all(|name| name.as_str() == Some(MIXINEXTRAS_IDS[1]))
            })
        })
        && metadata
            .get("jars")
            .is_none_or(|jars| jars.as_array().is_some_and(Vec::is_empty))
        && !names_ours("depends")
        && !names_ours("breaks")
}

/// Refuse a mod set in which Fabric would run another MixinExtras than the host's.
///
/// Fabric resolves `mixinextras` and its alias like any mod id: another provider of either
/// competes with the loader's own copy ([`mixinextras_provider`]), and a mod whose `depends`
/// range for either id leaves the builtin version out, or whose `breaks` range takes it in,
/// selects another copy or fails. The host's MixinExtras is fixed on the parent class path
/// when the JVM starts, and H10's embedded launch shares that JVM, so Decaf cannot swap the
/// copy per mod set; it refuses the launch instead of running the builtin copy silently. A
/// range `compat::admits` cannot read exactly refuses too.
fn mixinextras_matches(path: &str, id: &str, metadata: &Value) -> Result<(), String> {
    let provides: Vec<String> = metadata
        .get("provides")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if let Some(name) = mixinextras_provider(Some(id), &provides) {
        let version = metadata
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("?");
        return Err(format!(
            "{path}: mod {id} {version} provides {name}, so Fabric would choose between it and \
             the loader's own MixinExtras {MIXINEXTRAS_VERSION}; Decaf runs only that one"
        ));
    }
    for (key, wanted) in [("depends", true), ("breaks", false)] {
        let Some(entries) = metadata.get(key).and_then(Value::as_object) else {
            continue;
        };
        for (dependency, matcher) in entries {
            if MIXINEXTRAS_IDS
                .iter()
                .any(|ours| dependency.eq_ignore_ascii_case(ours))
                && compat::admits(matcher, MIXINEXTRAS_VERSION) != Some(wanted)
            {
                return Err(format!(
                    "{path}: mod {id} {key} {dependency} {matcher}, so Fabric would not run the \
                     builtin MixinExtras {MIXINEXTRAS_VERSION}, the only one Decaf runs"
                ));
            }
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
    let mut bytes = Vec::new();
    zip.by_name("fabric.mod.json")
        .map_err(|e| format!("{path}: fabric.mod.json: {e}"))?
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{path}: fabric.mod.json: {e}"))?;
    // Real pack: the shared reader, which accepts exactly the JSON Fabric Loader 0.20.1's
    // reader does (raw control characters in strings and the rest of its oracle-checked
    // allow-list) and refuses anything else, so this agrees with the resolver's own read.
    horizon_native_java::fabric_mod_json(&bytes)
        .map_err(|e| format!("{path}: fabric.mod.json: {e}"))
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
        // hotspot-compat review: any other provider of either MixinExtras id refuses, older
        // copies included (Fabric picks among providers; Decaf does not model the pick).
        for version in ["0.5.4", "0.4.1", "0.5.5", "0.9.0", "${version}"] {
            assert!(check("mixinextras", json!({"version": version})).is_err());
        }
        assert!(check("MixinExtras", json!({"version": "0.5.5"})).is_err());
        assert!(check("com_github_llamalad7_mixinextras", json!({})).is_err());
        assert!(check("fake_mx", json!({"provides": ["mixinextras"]})).is_err());
        assert!(
            check(
                "fake_mx",
                json!({"provides": ["com_github_llamalad7_mixinextras"]})
            )
            .is_err()
        );
        assert!(check("other", json!({"provides": ["something_else"]})).is_ok());
        // Both ids are read alike in depends and breaks.
        let alias = "com_github_llamalad7_mixinextras";
        assert!(check("user", json!({"depends": {alias: "*"}})).is_ok());
        assert!(check("user", json!({"depends": {alias: ">=0.6.0"}})).is_err());
        assert!(check("user", json!({"breaks": {alias: ">=0.5.0"}})).is_err());
        assert!(check("user", json!({"breaks": {alias: "<0.5.0"}})).is_ok());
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
                // order[2] == 7 -> first error: another MixinExtras provider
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
            let err = config_rows(&fail_paths, order.iter().copied(), false)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains(first_fail_path) && err.contains("mod mixinextras 0.9.0 provides"),
                "expected first-in-order error for {first_fail_path}, got: {err}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
