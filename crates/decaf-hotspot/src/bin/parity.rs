//! Versioned output for `decaf-hotspot run --facts-json`. Keep the census independent
//! of the benchmark report and snapshot facts before any benchmark fires a listener.
use super::bridge::State;
use horizon_native_java::{NativeJar, verdict};
use serde_json::{Value, json};
use std::time::Instant;

pub(super) fn facts_json(
    state: &mut State,
    jar: &NativeJar,
    server: bool,
    ran: usize,
    failures: &[String],
    bootstrap: Option<Value>,
    start: Instant,
) -> Value {
    let registrations = verdict::registration_facts(state.backend.host());
    let events = event_facts(state, jar, server);
    // The Fabric loader reports the interpreted bootstrap as its own phase. A
    // throwing bootstrap callback prevents entrypoints, which then never ran.
    let mut phases = Vec::new();
    let booted = bootstrap
        .as_ref()
        .is_none_or(|b| b["failures"] == json!([]));
    if let Some(phase) = bootstrap {
        phases.push(phase);
    }
    if booted && (ran > 0 || !failures.is_empty()) {
        phases.push(json!({"stage": "entrypoints", "failures": failures,
                           "registrations": registrations, "events": events}));
    }
    let mut missing = vec!["inject_event_subscribers".into()];
    for stage in horizon_native_java::neoforge_lifecycle::LoadingStage::ALL {
        missing.push(format!("lifecycle.{stage:?}"));
    }
    missing.push("content_defaults".into());
    census(state, jar, server, ran, failures, phases, missing, start)
}

/// The facts of a NeoForge load. The loader names the phases it ran (see
/// [`phase_json`]); the census it is compared with also runs a mixin bootstrap
/// and computes content defaults, which this loader does not. Every other phase
/// it names as missing only when it did not run it, as the interpreter does.
pub(super) fn neoforge_facts_json(
    state: &mut State,
    jar: &NativeJar,
    server: bool,
    ran: usize,
    failures: &[String],
    phases: Vec<Value>,
    start: Instant,
) -> Value {
    let ran_phases: Vec<&str> = phases.iter().filter_map(|p| p["stage"].as_str()).collect();
    let mut census_phases = vec![
        "bootstrap_mixins",
        "entrypoints",
        "inject_event_subscribers",
    ];
    let lifecycle: Vec<String> = horizon_native_java::neoforge_lifecycle::LoadingStage::ALL
        .iter()
        .map(|stage| format!("lifecycle.{stage:?}"))
        .collect();
    census_phases.extend(lifecycle.iter().map(String::as_str));
    census_phases.push("content_defaults");
    let missing = census_phases
        .iter()
        .filter(|stage| !ran_phases.contains(*stage))
        .map(|stage| (*stage).to_owned())
        .collect();
    census(state, jar, server, ran, failures, phases, missing, start)
}

/// The host's event facts over `jar` (`verdict::event_facts`), read through
/// [`State::read_jar`]: a refused re-parse of a dropped class (lazyparse, a jar changed on
/// disk) gives `{"refused": why}` in their place, counted, and the census's verdict is
/// `refused`.
fn event_facts(state: &mut State, jar: &NativeJar, server: bool) -> Value {
    state
        .read_jar(|state| verdict::event_facts(state.backend.host(), jar, server))
        .unwrap_or_else(|refused| json!({ "refused": refused }))
}

/// One lifecycle phase as the census records it: what failed in it, and the
/// host's registrations and listeners as they stood when it ended.
pub(super) fn phase_json(
    state: &mut State,
    jar: &NativeJar,
    server: bool,
    stage: &str,
    failures: Vec<String>,
) -> Value {
    let registrations = verdict::registration_facts(state.backend.host());
    let events = event_facts(state, jar, server);
    json!({"stage": stage, "failures": failures, "registrations": registrations, "events": events})
}

/// The stage a refused census names (r21 re-review FU2): `hotspot_parity.py`'s `normalize`
/// makes a phase-less refusal's stage and reason the stop, and refuses a refused census
/// without a stage. A refused report (a mutated `facts.bin`, a jar changed on disk) is
/// `report`; no entrypoint at all is `discover`, the bare refusal. Entrypoints that failed
/// are stops their phase already names, so the census names no stage for them, as every
/// census with phase stops does (`fabric_entrypoints`' `stage: null` launches). `None` too
/// for a run that is not refused.
fn refusal_stage(report_refused: bool, ran: usize, failures: usize) -> Option<&'static str> {
    if report_refused {
        Some("report")
    } else if ran == 0 && failures == 0 {
        Some("discover")
    } else {
        None
    }
}

/// The report both loaders publish: the phases they ran, then the verdict,
/// the counted calls and the host's final state.
#[allow(clippy::too_many_arguments, reason = "one field per reported fact")]
fn census(
    state: &mut State,
    jar: &NativeJar,
    server: bool,
    ran: usize,
    failures: &[String],
    phases: Vec<Value>,
    missing: Vec<String>,
    start: Instant,
) -> Value {
    // Re-verify mapped facts.bin and read the jar first: a mutated facts.bin or refused
    // re-parse (lazyparse, a jar changed on disk) is counted and refuses the verdict, so
    // the counts and the label below include it.
    let _ = state.verify_facts();
    let events = event_facts(state, jar, server);
    let counted: std::collections::BTreeMap<_, _> = state.unknown_calls().into_iter().collect();
    let outside = super::bridge::outside_context_refusals();
    // A re-entrant call refused by the bridge is counted too.
    let n = state.unknown_count()
        + state.refusals.len()
        + outside
        + super::bridge::reentrant_refusals();
    let label = match state.report_refused() {
        Some(_) => "refused",
        None => verdict::verdict(ran, failures.len(), n),
    };
    let reason = if let Some(refused) = state.report_refused() {
        Some(refused.to_owned())
    } else if !failures.is_empty() {
        Some(failures.join("\n"))
    } else if ran == 0 {
        Some("no entrypoint".into())
    } else if n > 0 {
        Some(format!("{n} counted calls"))
    } else {
        None
    };
    let stage = refusal_stage(state.report_refused().is_some(), ran, failures.len());
    // The route-table bridge keeps the host in its backend.
    let registrations = verdict::registration_facts(state.backend.host());
    json!({
        "schema_version": 2, "phases": phases, "stage": stage,
        "bridge_diagnostics": state.refusals.as_slice(), "outside_context_refusals": outside,
        "missing_phases": missing,
        "verdict": match label { "ran-hollow" => "hollow", "ran-partial" => "partial", other => other },
        "reason": reason,
        "registrations": registrations,
        "counted_calls": counted,
        "events": events,
        "timings_ms": { "wall": super::ms(start) }, "peak_rss_kib": super::rss().1,
    })
}

use horizon_native_java::StdHost;
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use std::path::Path;

// All three measurements of each jar share one process on each side. Scope JNI
// local refs per load so neither class objects nor exceptions retain a previous loader.
pub(super) fn warm(args: &super::Args, mut env: Option<&mut JNIEnv>) -> Result<Value, String> {
    use std::io::Write;

    let manifest = args.jars.first().ok_or("missing warm manifest")?;
    let rows: Vec<Value> =
        serde_json::from_slice(&std::fs::read(manifest).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    // Precondition each loader family, then repeat the same corpus ordering.
    let mut seen = std::collections::HashSet::new();
    for row in rows
        .iter()
        .filter(|r| seen.insert(r["facts"].as_str()))
        .chain((0..args.n).flat_map(|_| rows.iter()))
    {
        // The supervisor can attribute a killed worker to exactly this jar.
        println!("{}", json!({"warm_start": row["jar"]}));
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        let sample = if let Some(env) = env.as_deref_mut() {
            env.with_local_frame(64, |env| -> jni::errors::Result<_> {
                Ok(warm_load(row, Some(env)))
            })
            .map_err(|e| e.to_string())
            .and_then(|sample| sample)
        } else {
            warm_load(row, None)
        };
        // A malformed jar is a per-mod result, including during warmup. Clean
        // extracted resources even when resolution or host initialization failed.
        let nested = std::env::temp_dir().join(format!("warm-parity-{}", std::process::id()));
        if nested.exists() {
            std::fs::remove_dir_all(nested).map_err(|e| e.to_string())?;
        }
        out.push(sample.unwrap_or_else(|error| json!({"jar": row["jar"], "error": error})));
        println!("{}", json!({"warm_end": row["jar"]}));
        std::io::stdout().flush().map_err(|e| e.to_string())?;
    }
    Ok(json!(out.split_off(seen.len())))
}

// Look up the optional glibc counter at runtime to preserve compatibility with
// systems predating mallinfo2. Both samples surround a single native load.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn allocated_bytes() -> Option<i64> {
    // SAFETY: malloc.h declares this symbol with precisely this C ABI.
    unsafe {
        let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"mallinfo2".as_ptr());
        if symbol.is_null() {
            return None;
        }
        let get: unsafe extern "C" fn() -> libc::mallinfo2 = std::mem::transmute(symbol);
        let info = get();
        Some((info.uordblks + info.hblkhd) as i64)
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn allocated_bytes() -> Option<i64> {
    None
}

fn jvm_memory(env: &mut JNIEnv) -> Result<(i64, i64), String> {
    let mut read = |method| {
        env.call_static_method("decaf/rt/Driver", method, "()J", &[])
            .and_then(|v| v.j())
            .map_err(|e| e.to_string())
    };
    let heap = read("heapUsedAfterGc")?;
    let metaspace = read("metaspaceUsed")?;
    if metaspace < 0 {
        return Err("Metaspace pool unavailable".into());
    }
    Ok((heap, metaspace))
}

fn warm_load(row: &Value, mut env: Option<&mut JNIEnv>) -> Result<Value, String> {
    let field = |name: &str| row[name].as_str().ok_or_else(|| format!("missing {name}"));
    let path = Path::new(field("path")?);
    let kind = field("kind")?;
    let side = if kind.contains("client") {
        "CLIENT"
    } else {
        "SERVER"
    };
    let baseline = env.as_deref_mut().map(jvm_memory).transpose()?;
    let allocated = if env.is_none() {
        allocated_bytes()
    } else {
        None
    };
    let start = Instant::now();
    let jar = NativeJar::from_path(path).map_err(|e| e.to_string())?;
    let entries = jar.discover_entrypoints_on(kind.trim_end_matches("-client"), side);
    let is_neoforge = kind.starts_with("neoforge");
    let mut host = jar
        .try_seed_host(
            StdHost::with_counted_history()
                .with_environment_type(side)
                .with_neoforge_game_classes(is_neoforge),
        )
        .map_err(|e| e.to_string())?;
    let mut errors = Vec::new();
    let nested = std::env::temp_dir().join(format!("warm-parity-{}", std::process::id()));
    let loaded = if let Some(e) = env.as_deref_mut() {
        let mut jars = vec![path.display().to_string()];
        super::extract_nested(path, &nested, &mut jars)?;
        let jars = super::jstrings(e, &jars)?;
        let facts = e.new_string(field("facts")?).map_err(|x| x.to_string())?;
        let shims = e.new_string(field("shims")?).map_err(|x| x.to_string())?;
        let loader = e
            .new_object(
                "decaf/rt/ParityLoader",
                "([Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(&jars),
                    JValue::Object(&facts),
                    JValue::Object(&shims),
                ],
            )
            .map_err(|_| super::java_error(e))?;
        for entry in &entries {
            let name = e.new_string(&entry.class).map_err(|x| x.to_string())?;
            let error = e
                .call_method(
                    &loader,
                    "resolve",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&name)],
                )
                .and_then(|v| v.l())
                .map_err(|_| super::java_error(e))?;
            if !error.is_null() {
                let msg: String = e
                    .get_string((&error).into())
                    .map_err(|x| x.to_string())?
                    .into();
                errors.push(msg);
            }
        }
        loader
    } else {
        for e in &entries {
            if !verdict::entry_class_loaded(&jar, &e.class) {
                errors.push(format!("missing {}", e.class));
            }
        }
        JObject::null()
    };
    let elapsed = super::ms(start);
    host.parity_gc_checkpoint();
    let native_delta = allocated.and_then(|base| allocated_bytes().map(|end| end - base));
    let mut sample =
        json!({"jar":row["jar"],"entries":entries.len(),"errors":errors,"load_ms":elapsed});
    if let Some(delta) = native_delta {
        sample["native_allocated_delta_bytes"] = delta.into();
    }
    if let Some(e) = env {
        let (heap, meta) = jvm_memory(e)?;
        let (base_heap, base_meta) = baseline.expect("JVM baseline");
        sample["heap_after_gc_delta_bytes"] = (heap - base_heap).into();
        sample["metaspace_delta_bytes"] = (meta - base_meta).into();
        e.call_method(&loaded, "close", "()V", &[])
            .map_err(|_| super::java_error(e))?;
    }
    std::hint::black_box((&jar, &host));
    Ok(sample)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Every phase-less refused census names its stage; a census whose phases name its stops,
    /// or one that is not refused, names none (r21 re-review FU2).
    #[test]
    fn a_refused_census_names_its_stage() {
        assert_eq!(refusal_stage(true, 3, 0), Some("report"));
        assert_eq!(refusal_stage(true, 0, 0), Some("report"));
        assert_eq!(refusal_stage(false, 0, 0), Some("discover"));
        assert_eq!(refusal_stage(false, 0, 2), None);
        assert_eq!(refusal_stage(false, 1, 0), None);
        assert_eq!(refusal_stage(false, 2, 1), None);
        // A refused verdict with no failure to name it always has a stage.
        for (ran, failures) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            if verdict::verdict(ran, failures, 0) == "refused" && failures == 0 {
                assert!(
                    refusal_stage(false, ran, failures).is_some(),
                    "ran {ran}, failures {failures}"
                );
            }
        }
    }

    #[test]
    fn warm_worker_keeps_later_samples_after_a_bad_jar() {
        let dir = std::env::temp_dir().join(format!("parity-warm-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mod.jar");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"demo","version":"1","entrypoints":{"main":["demo.Missing"]}}"#).unwrap();
        zip.finish().unwrap();
        let manifest = dir.join("manifest.json");
        let rows = json!([
            {"jar": "missing.jar", "path": dir.join("missing.jar"), "kind":"main", "facts":"fabric"},
            {"jar": "mod.jar", "path": path, "kind":"main", "facts":"fabric"}
        ]);
        std::fs::write(&manifest, rows.to_string()).unwrap();
        let args = super::super::Args {
            n: 2,
            jars: vec![manifest.display().to_string()],
            ..super::super::parse_args()
        };
        let result = warm(&args, None).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let samples = result.as_array().unwrap();
        assert_eq!(samples.len(), 4);
        for pair in samples.as_chunks::<2>().0 {
            assert!(pair[0]["error"].is_string());
            assert_eq!(pair[1]["entries"], 1);
            assert_eq!(pair[1]["errors"], json!(["missing demo.Missing"]));
            assert!(pair[1]["load_ms"].is_number());
            assert!(pair[1].get("metaspace_delta_bytes").is_none());
        }
    }
}
