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
//! mixin-to-hook routing, unchanged. [`game`] hands their selection to the host, whose
//! captured vanilla answers check it (w1220-p1b).
pub mod compat;
pub mod game;

use crate::runtime::{Host, MethodRef};
use jni::objects::{JClass, JObjectArray, JString, JValue};
use jni::sys::jobjectArray;
use jni::{JNIEnv, NativeMethod};
use serde_json::Value;
use std::ffi::c_void;
use std::io::Read;

/// The MixinExtras the host runs: the copy Fabric Loader 0.20.1 bundles as the builtin mod
/// `mixinextras` (`META-INF/jars/mixinextras-fabric-0.5.5.jar`; `scripts/fetch_mixin.sh` pins
/// the same jar). Fabric Loader 0.19.3's 0.5.4 until 2026-12-08.
pub const MIXINEXTRAS_VERSION: &str = "0.5.5";

/// Register `decaf.rt.mixin.Counted`'s natives. The weaver calls it once while opening and
/// fails closed (a recorded launch failure) when it is missing.
pub fn register(env: &mut JNIEnv) -> Result<(), String> {
    env.register_native_methods(
        "decaf/rt/mixin/Counted",
        &[
            NativeMethod {
                name: "total".into(),
                sig: "()J".into(),
                fn_ptr: counted_total as *mut c_void,
            },
            NativeMethod {
                name: "changed".into(),
                sig: "()[Ljava/lang/String;".into(),
                fn_ptr: counted_changed as *mut c_void,
            },
            NativeMethod {
                name: "decided".into(),
                sig: "([Ljava/lang/String;)V".into(),
                fn_ptr: counted_decided as *mut c_void,
            },
        ],
    )
    .map_err(|e| format!("RegisterNatives (mixin): {e}"))?;
    env.call_static_method("decaf/rt/mixin/Counted", "markBound", "()V", &[])
        .map_err(|e| format!("Counted.markBound: {e}"))?;
    Ok(())
}

extern "system" fn counted_total(mut env: JNIEnv<'_>, _: JClass<'_>) -> i64 {
    crate::hotspot::bridge::worker_boundary(
        &mut env,
        -1,
        |env| match crate::hotspot::bridge::try_with_thread_counted() {
            Ok(total) => total as i64,
            Err(fail) => {
                crate::hotspot::bridge::reject(env, fail);
                -1
            }
        },
    )
}

/// M1: `Counted.changed` ([`crate::hotspot::bridge::State::changed_counts`]). Called on the dispatch
/// thread only, while Mixin selects.
extern "system" fn counted_changed(mut env: JNIEnv<'_>, _: JClass<'_>) -> jobjectArray {
    crate::hotspot::bridge::worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        let names = match crate::hotspot::bridge::try_with(|s| s.changed_counts()) {
            Ok(names) => names,
            Err(fail) => {
                crate::hotspot::bridge::reject(env, fail);
                return std::ptr::null_mut();
            }
        };
        // A JNI failure leaves its exception pending.
        crate::hotspot::jstrings(env, &names).map_or(std::ptr::null_mut(), |array| array.into_raw())
    })
}

/// M1: `Counted.decided` (docs/hotspot/mixin.md, "The host's index"): the model session's Mixin
/// index follows the launch's real selection from here on (or clears it when `rows` is null).
/// Rows the host cannot read refuse the launch. Uses `try_with_context` so late `reselect()` or
/// `Mixins.addConfiguration` from a supervised worker thread can also update or invalidate the
/// host's selection.
extern "system" fn counted_decided<'l>(mut env: JNIEnv<'l>, _: JClass<'l>, rows: JObjectArray<'l>) {
    crate::hotspot::bridge::worker_boundary(&mut env, (), |env| {
        if rows.is_null() {
            if let Err(fail) = crate::hotspot::bridge::try_with_context(|s| s.clear_launch_mixin_decisions())
            {
                crate::hotspot::bridge::reject(env, fail);
            }
            return;
        }
        let decisions = match string_array(env, &rows)
            .and_then(|rows| crate::runtime::LaunchMixinDecisions::parse(&rows))
        {
            Ok(decisions) => decisions,
            Err(why) => {
                let why = format!("the launch's Mixin decisions: {why}");
                crate::hotspot::bridge::reject(env, crate::hotspot::bridge::Fail::Refuse(why));
                return;
            }
        };
        if let Err(fail) =
            crate::hotspot::bridge::try_with_context(|s| s.follow_launch_mixin_decisions(decisions))
        {
            crate::hotspot::bridge::reject(env, fail);
        }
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

/// Refuse a mod set in which a selected mod is itself a MixinExtras (by `id` or `provides`).
///
/// The host's MixinExtras is fixed on the parent class path when the JVM starts, and H10's
/// embedded launch shares that JVM, so Decaf cannot swap the copy per mod set. Fabric Loader
/// 0.20.1 selects the set (`loader::real`), and `real::parse` already refuses a selection
/// without the loader's own MixinExtras 0.5.5, which covers a `depends` range that leaves
/// 0.5.5 out and a `breaks` that takes it in (review round 3: the hand-read ranges that
/// stood in for Fabric's choice are gone). This check stays as the guard that no other copy
/// reaches the mod class loader beside it.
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
    crate::runtime::fabric_mod_json(&bytes)
        .map_err(|e| format!("{path}: fabric.mod.json: {e}"))
}

/// Count every load the weave could not answer, read once outside any JNI callback (see
/// `loader::fabric::record_refused_loads`).
pub fn record_loads(env: &mut JNIEnv) -> Result<(), String> {
    let names = strings(env, "mixinCounts")?;
    if names.is_empty() {
        return Ok(());
    }
    crate::hotspot::bridge::with(|s| {
        for name in names {
            let call = if let Some((owner, rest)) = name.split_once('#')
                && let Some(paren) = rest.find('(')
            {
                MethodRef {
                    owner: owner.to_owned(),
                    name: rest[..paren].to_owned(),
                    descriptor: rest[paren..].to_owned(),
                }
            } else {
                MethodRef {
                    owner: name.replace('.', "/"),
                    name: "<load>".into(),
                    descriptor: "()V".into(),
                }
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
        .map_err(|_| crate::hotspot::java_error(env))?;
    if value.is_null() {
        return Ok(None);
    }
    let text: String = env
        .get_string(&JString::from(value))
        .map_err(|e| e.to_string())?
        .into();
    Ok(Some(format!("mixin config selection: {text}")))
}

/// The weave's summary for the report, or `None` when the real Mixin did not run. Reading it
/// also checks the selected game Mixins the host installed are still the weaver's
/// ([`game::check_late`]).
pub fn summary(env: &mut JNIEnv) -> Result<Option<Value>, String> {
    let summary = summary_value(env)?;
    if let Some(value) = &summary {
        game::check_late(value);
    }
    Ok(summary)
}

/// The weave's summary as the weaver writes it.
pub(crate) fn summary_value(env: &mut JNIEnv) -> Result<Option<Value>, String> {
    let value = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "mixinSummary",
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::hotspot::java_error(env))?;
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

pub(crate) fn strings(env: &mut JNIEnv, method: &str) -> Result<Vec<String>, String> {
    let array = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            method,
            "()[Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::hotspot::java_error(env))?;
    string_array(env, &JObjectArray::from(array))
}

/// [`strings`] of `Entrypoints.<method>(String[])`.
pub(crate) fn strings_for(
    env: &mut JNIEnv,
    method: &str,
    asked: &[String],
) -> Result<Vec<String>, String> {
    let asked = crate::hotspot::jstrings(env, asked)?;
    let array = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            method,
            "([Ljava/lang/String;)[Ljava/lang/String;",
            &[JValue::Object(&asked)],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::hotspot::java_error(env))?;
    string_array(env, &JObjectArray::from(array))
}

/// The elements of a Java `String[]`; a null element is an error.
pub(crate) fn string_array(env: &mut JNIEnv, array: &JObjectArray) -> Result<Vec<String>, String> {
    let length = env.get_array_length(array).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(length as usize);
    for i in 0..length {
        let element = env
            .get_object_array_element(array, i)
            .map_err(|e| e.to_string())?;
        out.push(
            env.get_string((&element).into())
                .map_err(|e| e.to_string())?
                .into(),
        );
    }
    Ok(out)
}
