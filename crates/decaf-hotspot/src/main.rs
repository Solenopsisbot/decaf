//! Spike: run mod jars on an embedded HotSpot JVM (the real JDK), with every Minecraft,
//! Fabric and NeoForge class they reference replaced by a generated shim whose methods call
//! Decaf's Rust `StdHost`. No Mojang code, no Minecraft or loader bootstrap.
//!
//! See `docs/spikes/decaf-on-hotspot.md` for what was measured and what it means.
//!
//! ```text
//! decaf-hotspot bare
//! decaf-hotspot run --facts F --cp CP --kind fabric|fabric-client|STAGES|neoforge [--bench-listener S]
//!     [--crossings] [--tick-loop TICKS,CALLS,KIB,RETAIN,RING] JAR
//! decaf-hotspot copies --facts F --cp CP --n N JAR...
//! ```
//! JVM options come from `DECAF_JVM_OPTS` (space separated). Pass --report-file PATH for a dedicated JSON
//! report. By default the CLI prints the report to stdout alongside Java output.

mod bridge;
mod facts;
#[path = "bin/parity.rs"]
mod parity;
mod loader;
mod sandbox;

use decaf_hotspot::vm::{Vm, VmConfig, VmError};
use horizon_native_java::{Host, MethodRef, NativeJar, StdHost, Value};
use jni::objects::{JObject, JObjectArray, JValue};
use jni::{JNIEnv, NativeMethod};
use serde_json::json;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// (VmRSS, VmHWM) of this process, KiB.
fn rss() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let read = |key: &str| {
        status
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    (read("VmRSS:"), read("VmHWM:"))
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

struct Args {
    cmd: String,
    report_file: Option<PathBuf>,
    facts: String,
    cp: String,
    kind: String,
    facts_json: bool,
    bench_listener: Option<String>,
    crossings: bool,
    tick_loop: Option<Vec<i32>>,
    n: i32,
    jars: Vec<String>,
}

fn parse_args() -> Args {
    let mut it = std::env::args().skip(1);
    let mut a = Args {
        cmd: it.next().unwrap_or_default(),
        report_file: None,
        facts: String::new(),
        cp: String::new(),
        kind: "fabric".into(),
        facts_json: false,
        bench_listener: None,
        crossings: false,
        tick_loop: None,
        n: 1,
        jars: Vec::new(),
    };
    while let Some(x) = it.next() {
        match x.as_str() {
            "--report-file" => a.report_file = Some(it.next().unwrap_or_default().into()),
            "--facts-json" => a.facts_json = true,
            "--facts" => a.facts = it.next().unwrap_or_default(),
            "--cp" => a.cp = it.next().unwrap_or_default(),
            "--kind" => a.kind = it.next().unwrap_or_default(),
            "--bench-listener" => a.bench_listener = it.next(),
            "--crossings" => a.crossings = true,
            "--tick-loop" => {
                a.tick_loop = it
                    .next()
                    .map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect())
            }
            "--n" => a.n = it.next().and_then(|v| v.parse().ok()).unwrap_or(1),
            _ => a.jars.push(x),
        }
    }
    a
}

/// Create the JVM in this process (JNI Invocation API) and bind `decaf.rt.Bridge`'s natives.
fn create_vm(cp: &str) -> Result<(JavaVM, f64), String> {
    let class_path = format!("-Djava.class.path={cp}");
    let extra = std::env::var("DECAF_JVM_OPTS").unwrap_or_default();
    let mut b = InitArgsBuilder::new()
        .version(JNIVersion::V8)
        .option(class_path.as_str());
    // An unoptimized interpreter model on a JNI callback needs more than the JVM's
    // default native stack. The explicit profile still takes precedence.
    if cfg!(debug_assertions)
        && !extra
            .split_whitespace()
            .any(|o| o.starts_with("-Xss") || o.starts_with("-XX:ThreadStackSize="))
    {
        b = b.option("-Xss4m");
    }
    for o in extra.split_whitespace() {
        b = b.option(o);
    }
    let init = b.build().map_err(|e| format!("jvm args: {e}"))?;
    let t = Instant::now();
    let vm = owner.insert(Vm::create(&config).map_err(|e| e.to_string())?);
    Ok((vm, ms(t)))
}

fn register(env: &mut JNIEnv) -> Result<(), String> {
    let n = |name: &str, sig: &str, f: *mut c_void| NativeMethod {
        name: name.into(),
        sig: sig.into(),
        fn_ptr: f,
    };
    let methods = [
        n(
            "call",
            "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            bridge::call as *mut c_void,
        ),
        n(
            "callNamed",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            bridge::call_named as *mut c_void,
        ),
        n(
            "getStatic",
            "(I)Ljava/lang/Object;",
            bridge::get_static as *mut c_void,
        ),
        n(
            "getField",
            "(ILjava/lang/Object;)Ljava/lang/Object;",
            bridge::get_field as *mut c_void,
        ),
        n(
            "refuse",
            "(Ljava/lang/String;)Ldecaf/rt/Refused;",
            bridge::refuse as *mut c_void,
        ),
        n(
            "alias",
            "(ILjava/lang/String;)I",
            bridge::alias as *mut c_void,
        ),
        n(
            "refuseConstructor",
            "(ILjava/lang/String;)Ldecaf/rt/Refused;",
            bridge::refuse_constructor as *mut c_void,
        ),
        n("nop", "()V", bridge::nop as *mut c_void),
        n("hot", "(J)J", bridge::hot as *mut c_void),
    ];
    env.register_native_methods("decaf/rt/Bridge", &methods)
        .map_err(|e| format!("RegisterNatives: {e}"))?;
    sandbox::register(env)
}

/// A pending Java exception as text (and cleared).
fn java_error(env: &mut JNIEnv) -> String {
    if !env.exception_check().unwrap_or(false) {
        return "no Java exception".into();
    }
    let ex = env.exception_occurred().ok();
    let _ = env.exception_clear();
    ex.and_then(|ex| {
        let s = env
            .call_method(&ex, "toString", "()Ljava/lang/String;", &[])
            .ok()?
            .l()
            .ok()?;
        env.get_string((&s).into()).ok().map(Into::into)
    })
    .unwrap_or_else(|| "unprintable Java exception".into())
}

fn jstrings<'l>(env: &mut JNIEnv<'l>, items: &[String]) -> Result<JObjectArray<'l>, String> {
    let arr = env
        .new_object_array(items.len() as i32, "java/lang/String", JObject::null())
        .map_err(|e| e.to_string())?;
    for (i, s) in items.iter().enumerate() {
        let js = env.new_string(s).map_err(|e| e.to_string())?;
        env.set_object_array_element(&arr, i as i32, js)
            .map_err(|e| e.to_string())?;
    }
    Ok(arr)
}

/// The jar's nested jars (`META-INF/jars/*.jar`, recursively) as files beside it, for the
/// mod class loader: Decaf's host loads the same nested jars into the same host.
fn extract_nested(jar: &Path, out: &Path, found: &mut Vec<String>) -> Result<(), String> {
    let file = std::fs::File::open(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if name.starts_with("META-INF/jars/") && name.ends_with(".jar") {
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            let path = out.join(name.rsplit('/').next().unwrap_or("nested.jar"));
            let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
            drop(f);
            found.push(path.display().to_string());
            extract_nested(&path, out, found)?;
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    // JNI, HotSpot and debug interpreter callbacks share this native stack.
    let status = std::thread::Builder::new()
        .name("decaf-jvm".to_owned())
        .stack_size(32 * 1024 * 1024)
        .spawn(driver)
        .expect("start JVM worker")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    std::process::ExitCode::from(status)
}

fn driver() -> u8 {
    let args = parse_args();
    use std::io::Write;
    let mut output: Box<dyn Write> = match args.report_file {
        Some(ref path) => match std::fs::File::create(path) {
            Ok(file) => Box::new(file),
            Err(e) => {
                eprintln!("opening report {}: {e}", path.display());
                return 1;
            }
        },
        None => Box::new(std::io::stdout()),
    };
    let mut owner = None;
    let result = match args.cmd.as_str() {
        "bare" => bare(&args, &mut owner),
        "run" => run(&args, &mut owner),
        "copies" => copies(&args, &mut owner),
        other => Err(format!("unknown command {other:?}")),
    };
    let (report, mut status) = match result {
        Ok(report) => (report, 0),
        Err(e) => (json!({"status": "error", "error": e}), 1),
    };
    if writeln!(output, "{report}")
        .and_then(|_| output.flush())
        .is_err()
    {
        status = 1;
    }
    drop(output);
    if let Some(vm) = owner {
        // SAFETY: command-owned JNI refs and workers have finished. Hooks enter the
        // guarded native boundary on Java-managed threads.
        if let Err(e) = unsafe { vm.destroy() } {
            if matches!(e, VmError::ShutdownTimeout) {
                // Even a single stderr write can block. The report is already flushed.
                unsafe extern "C" {
                    fn _exit(status: i32) -> !;
                }
                unsafe { _exit(124) }
            }
            eprintln!("Decaf: {e}");
            return 1;
        }
    }
    status
}

fn bare(args: &Args, owner: &mut Option<Vm>) -> Result<serde_json::Value, String> {
    let before = rss();
    let (vm, create_ms) = create_vm(owner, &args.cp)?;
    let after = rss();
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    // SAFETY: this driver retains no independent VM handles or environments.
    let mut env = unsafe { attachment.raw_env() };
    let t = Instant::now();
    if args.facts_json {
        let report = parity::warm(args, Some(&mut env))?;
        attachment.detach().map_err(|e| e.to_string())?;
        return Ok(report);
    }
    env.find_class("java/util/ArrayList")
        .map_err(|e| e.to_string())?;
    let report = json!({
        "status": "ok", "cmd": "bare", "jvm_create_ms": create_ms, "first_find_class_ms": ms(t),
        "rss_before_kib": before.0, "rss_after_create_kib": after.0, "hwm_kib": rss().1,
    });
    attachment.detach().map_err(|e| e.to_string())?;
    Ok(report)
}

fn copies(args: &Args, owner: &mut Option<Vm>) -> Result<serde_json::Value, String> {
    let (vm, create_ms) = create_vm(owner, &args.cp)?;
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    // SAFETY: this driver retains no independent VM handles or environments.
    let mut env = unsafe { attachment.raw_env() };
    register(&mut env)?;
    let facts = facts::Facts::read(&args.facts)?;
    let bridge_installation = bridge::install(bridge::State::new(
        StdHost::new().with_environment_type("SERVER"),
        facts,
    ));
    let rss0 = rss();
    let jars = jstrings(&mut env, &args.jars)?;
    let facts = env.new_string(&args.facts).map_err(|e| e.to_string())?;
    let t = Instant::now();
    let out = env
        .call_static_method(
            "decaf/rt/Driver",
            "loadCopies",
            "([Ljava/lang/String;Ljava/lang/String;I)[J",
            &[
                JValue::Object(&jars),
                JValue::Object(&facts),
                JValue::Int(args.n),
            ],
        )
        .map_err(|_| java_error(&mut env))?
        .l()
        .map_err(|e| e.to_string())?;
    let load_ms = ms(t);
    let rss1 = rss();
    let mut counts = [0i64; 3];
    env.get_long_array_region(jni::objects::JLongArray::from(out), 0, &mut counts)
        .map_err(|e| e.to_string())?;
    let metaspace = env
        .call_static_method("decaf/rt/Driver", "metaspaceUsed", "()J", &[])
        .and_then(|v| v.j())
        .map_err(|e| format!("{e}: {}", java_error(&mut env)))?;
    let heap = env
        .call_static_method("decaf/rt/Driver", "heapUsedAfterGc", "()J", &[])
        .and_then(|v| v.j())
        .map_err(|e| format!("{e}: {}", java_error(&mut env)))?;
    let report = json!({
        "status": "ok", "cmd": "copies", "n": args.n, "jvm_create_ms": create_ms,
        "classes_loaded": counts[0], "classes_failed": counts[1], "class_bytes": counts[2],
        "load_link_ms": load_ms, "rss_before_kib": rss0.0, "rss_after_kib": rss1.0, "hwm_kib": rss1.1,
        "metaspace_used_bytes": metaspace, "heap_used_after_gc_bytes": heap,
    });
    drop(bridge_installation);
    attachment.detach().map_err(|e| e.to_string())?;
    Ok(report)
}

fn run(args: &Args, owner: &mut Option<Vm>) -> Result<serde_json::Value, String> {
    let t_all = Instant::now();
    let rss_start = rss();
    let path = PathBuf::from(args.jars.first().ok_or("no jar")?);
    let server = !loader::fabric::stages(&args.kind).0;
    let side = if server { "SERVER" } else { "CLIENT" };
    let neoforge = matches!(args.kind.as_str(), "neoforge" | "neoforge-client");

    if args.facts_json && args.kind == "decaf" {
        return parity::warm(args, None);
    }

    // 1. Decaf's own reading of the jar: metadata, entrypoints, and the host seeded with
    // the jar (resources, mod list), exactly as `horizon-native-java`'s probe does.
    let t = Instant::now();
    let (jar, host, mut fabric) = if neoforge {
        let jar = NativeJar::from_path(&path).map_err(|e| format!("load: {e}"))?;
        let host = jar
            .try_seed_host(StdHost::new().with_environment_type(side))
            .map_err(|e| format!("seed: {e}"))?;
        (jar, host, None)
    } else {
        match loader::fabric::prepare(&args.jars, &args.kind) {
            Ok((jar, host, plan)) => (jar, host, Some(plan)),
            Err(error) => {
                return Ok(json!({
                    "status": "error", "runtime": "hotspot", "stage": "load", "error": error,
                    "verdict": "refused", "entrypoints": [], "registrations": [],
                    "unknown_host_call_count": 0, "unknown_host_calls": [], "bridge_refusals": [],
                }));
            }
        }
    };
    let entrypoints = if let Some(plan) = &mut fabric {
        std::mem::take(&mut plan.entries)
    } else {
        jar.discover_entrypoints_on("neoforge", side)
            .into_iter()
            .map(|e| ("neoforge".to_owned(), e))
            .collect()
    };
    let seed_ms = ms(t);
    let facts = facts::Facts::read(&args.facts)?;

    // 2. The JVM, the natives, the mod class loader.
    let rss_before_vm = rss();
    let (vm, create_ms) = create_vm(owner, &args.cp)?;
    let rss_after_vm = rss();
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    // SAFETY: this driver retains no independent VM handles or environments.
    let mut env = unsafe { attachment.raw_env() };
    register(&mut env)?;
    let bridge_installation = bridge::install(bridge::State::new(host, facts));

    let t = Instant::now();
    let nested_dir = std::env::temp_dir().join(format!("decaf-hotspot-{}", std::process::id()));
    let jfacts = env.new_string(&args.facts).map_err(|e| e.to_string())?;
    if let Some(plan) = &fabric {
        plan.open(&mut env, &jfacts)?;
    } else {
        let mut paths = vec![path.display().to_string()];
        extract_nested(&path, &nested_dir, &mut paths)?;
        let jjars = jstrings(&mut env, &paths)?;
        env.call_static_method(
            "decaf/rt/Driver",
            "open",
            "([Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jjars), JValue::Object(&jfacts)],
        )
        .map_err(|_| java_error(&mut env))?;
    }

    // 3. The entrypoints, in Decaf's order.
    let mut ran = 0usize;
    let mut failures = fabric
        .as_mut()
        .map(|p| std::mem::take(&mut p.bootstrap_failures))
        .unwrap_or_default();
    let booted = failures.is_empty();
    for (index, (kind, entry)) in entrypoints.iter().enumerate().filter(|_| booted) {
        if let Some(reason) = fabric
            .as_ref()
            .and_then(|plan| plan.entry_failures.get(&index))
        {
            failures.push(format!("{kind} {}: {reason}", entry.class));
            continue;
        }
        if let Some(adapter) = &entry.adapter {
            failures.push(format!("{}: adapter {adapter} not supported", entry.class));
            continue;
        }
        let cls = env.new_string(&entry.class).map_err(|e| e.to_string())?;
        let outcome = if neoforge {
            neoforge_args(&mut env, &jar).and_then(|(bus, container, dist)| {
                env.call_static_method(
                    "decaf/rt/Driver",
                    "neoforge",
                    "(Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/String;",
                    &[JValue::Object(&cls), JValue::Object(&bus), JValue::Object(&container), JValue::Object(&dist)],
                )
                .map_err(|_| java_error(&mut env))
            })
        } else {
            loader::fabric::invoke(&mut env, &cls, entry, kind)
        };
        match outcome.and_then(|v| v.l().map_err(|e| e.to_string())) {
            Ok(o) if o.is_null() => ran += 1,
            Ok(o) => {
                let text: String = env
                    .get_string((&o).into())
                    .map(Into::into)
                    .unwrap_or_default();
                failures.push(format!("{kind} {}: {text}", entry.class));
            }
            Err(e) => failures.push(format!("{kind} {}: {e}", entry.class)),
        }
    }
    let entry_ms = ms(t);
    let rss_after_entry = rss();
    if args.facts_json {
        let report = bridge::with(|s| parity::facts_json(s, &jar, server, ran, &failures, t_all));
        let _ = std::fs::remove_dir_all(&nested_dir);
        drop(bridge_installation);
        attachment.detach().map_err(|e| e.to_string())?;
        return Ok(report);
    }
    let transformed = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .and_then(|l| l.l())
        .and_then(|l| env.get_field(&l, "transformed", "I"))
        .and_then(|v| v.i())
        .map_err(|e| format!("{e}: {}", java_error(&mut env)))?;

    if let Some(plan) = &fabric {
        loader::fabric::record_refused_loads(&mut env, plan)?;
    }

    // 4. The report, in the probe's terms.
    let mut report = bridge::with(|s| {
        let outside = bridge::outside_context_refusals();
        let counted = s.host.unknown_host_call_count() + s.refusals.len() + outside;
        let unknown_calls = s.unknown_calls();
        let listeners = s.host.game_listeners(&jar, server);
        json!({
            "status": "ok",
            "runtime": "hotspot",
            "kind": args.kind,
            "entrypoints": entrypoints.iter().map(|(_, e)| &e.class).collect::<Vec<_>>(),
            "verdict": horizon_native_java::verdict::verdict(ran, failures.len(), counted),
            "failed": failures,
            "host_calls": s.host_calls,
            "unknown_host_call_count": s.unknown_count(),
            "unknown_host_calls": unknown_calls,
            "bridge_refusals": s.refusals,
            "outside_context_refusals": outside,
            "registrations": s.host.registrations().iter()
                .map(|e| json!({"registry": e.registry, "id": e.id, "typed": e.declaration.is_some()}))
                .collect::<Vec<_>>(),
            "listeners": s.host.listener_registrations().count(),
            "game_listeners": json!({
                "events": listeners.listeners.iter().fold(std::collections::BTreeMap::<String, usize>::new(), |mut m, l| {
                    *m.entry(l.event.name().to_owned()).or_default() += 1; m
                }),
                "unsupported": listeners.unsupported,
            }),
            "lambdas_crossed": s.lambdas.len(),
            "timing": {
                "seed_ms": seed_ms, "jvm_create_ms": create_ms, "load_and_entry_ms": entry_ms,
                "total_ms": ms(t_all), "classes_transformed": transformed,
            },
            "rss_kib": {
                "start": rss_start.0, "before_vm": rss_before_vm.0, "after_vm": rss_after_vm.0,
                "after_entry": rss_after_entry.0, "hwm": rss_after_entry.1,
            },
        })
    });
    if let Some(plan) = &fabric {
        report["mixin_configs"] = json!(plan.configs);
        report["entrypoint_stages"] =
            json!(entrypoints.iter().map(|(kind, _)| kind).collect::<Vec<_>>());
    } else {
        let _ = std::fs::remove_dir_all(&nested_dir);
    }

    if let Some(substr) = &args.bench_listener {
        report["tick_bench"] = tick_bench(&mut env, substr, args.tick_loop.as_deref())
            .unwrap_or_else(|e| json!({"error": e}));
    }
    if args.crossings {
        report["crossings"] = crossings(&mut env).unwrap_or_else(|e| json!({"error": e}));
    }
    report["rss_kib"]["end"] = rss().0.into();
    report["rss_kib"]["hwm_end"] = rss().1.into();
    // `DECAF_JAVA_EXIT=1`: print, then leave through `System.exit`, so the JVM's own exit
    // hooks run (an AOT training run writes its configuration there).
    if std::env::var("DECAF_JAVA_EXIT").is_ok_and(|v| v == "1") {
        println!("{report}");
        use std::io::Write as _;
        let _ = std::io::stdout().flush();
        let _ = env.call_static_method("java/lang/System", "exit", "(I)V", &[JValue::Int(0)]);
    }
    // `DECAF_DESTROY_VM=1`: print, then `DestroyJavaVM`, the launcher's own way out.
    if std::env::var("DECAF_DESTROY_VM").is_ok_and(|v| v == "1") {
        println!("{report}");
        use std::io::Write as _;
        let _ = std::io::stdout().flush();
        // SAFETY: nothing touches the VM after this; the process exits right after.
        let _ = unsafe { vm.destroy() };
        std::process::exit(0);
    }
    Ok(report)
}

/// FML's injectables for a NeoForge `@Mod` constructor: the mod bus, the container, the dist,
/// as Decaf's host models them (`neoforge_loader.rs` `entry_constructor_args`).
fn neoforge_args<'l>(
    env: &mut JNIEnv<'l>,
    jar: &NativeJar,
) -> Result<(JObject<'l>, JObject<'l>, JObject<'l>), String> {
    let id = jar.neoforge_id.clone().unwrap_or_default();
    let container = horizon_native_java::neoforge_mod_container(&id, true);
    let bus = bridge::with(|s| {
        s.host.invoke_instance(
            &MethodRef {
                owner: "net/neoforged/fml/ModContainer".into(),
                name: "getEventBus".into(),
                descriptor: "()Lnet/neoforged/bus/api/IEventBus;".into(),
            },
            &container,
            &[],
        )
    })
    .map_err(|e| format!("getEventBus: {e}"))?;
    let dist = bridge::with(|s| {
        s.host.get_static(&MethodRef {
            owner: "net/neoforged/api/distmarker/Dist".into(),
            name: "DEDICATED_SERVER".into(),
            descriptor: "Lnet/neoforged/api/distmarker/Dist;".into(),
        })
    })
    .map_err(|e| format!("Dist: {e}"))?;
    // A type no shim exists for is one the constructor can't take (the facts hold every
    // type the jar names): null, never used.
    let mut java = |v: Value, ty: &str| -> Result<JObject<'l>, String> {
        let _ = env.exception_clear();
        match bridge::with(|s| s.java_for(env, v, ty)) {
            Some(g) => env.new_local_ref(g.as_obj()).map_err(|e| e.to_string()),
            None => Ok(JObject::null()),
        }
    };
    Ok((
        java(bus, "Lnet/neoforged/bus/api/IEventBus;")?,
        java(container, "Lnet/neoforged/fml/ModContainer;")?,
        java(dist, "Lnet/neoforged/api/distmarker/Dist;")?,
    ))
}

/// A mod's tick listener on warm HotSpot, the way `docs/spikes/embedded-jvm.md` §3b timed
/// Collective's: cold = first 1,000 calls; warm = median of 7 rounds of 100,000 calls after
/// 50,000 warm-up calls. Then the same listener fired from Rust (one JNI crossing per call),
/// and optionally a tick loop for GC pauses.
fn tick_bench(
    env: &mut JNIEnv,
    substr: &str,
    tick_loop: Option<&[i32]>,
) -> Result<serde_json::Value, String> {
    let listener = bridge::with(|s| {
        s.lambdas
            .iter()
            .find(|(k, _)| k.contains(substr))
            .map(|(k, g)| (k.clone(), g.clone()))
    })
    .ok_or_else(|| format!("no lambda crossed matching {substr}"))?;
    // The level the listener gets. StdHost's own overworld handle (`server_level_handle`)
    // does not model `getGameTime` and the runtime door refuses it, which ends the listener;
    // an unmodelled level handle makes that one call a counted unknown answering `0L`, as an
    // unmodelled call does in Decaf. The bench therefore times the listener plus one counted
    // host call per firing.
    let level_value = Value::Host(horizon_native_java::HostRef::new(
        horizon_native_java::HostKind::JarObject,
        "net/minecraft/server/level/ServerLevel#900000000",
    ));
    let level =
        bridge::with(|s| s.java_for(env, level_value, "Lnet/minecraft/server/level/ServerLevel;"))
            .ok_or("no ServerLevel shim")?;
    let invoker = env
        .call_static_method(
            "decaf/rt/Driver",
            "invoker",
            "(Ljava/lang/Object;)Ljava/util/function/Consumer;",
            &[JValue::Object(listener.1.as_obj())],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let (calls0, unknown0) = bridge::with(|s| (s.host_calls, s.host.unknown_host_call_count()));
    let out = env
        .call_static_method(
            "decaf/rt/Driver",
            "bench",
            "(Ljava/util/function/Consumer;Ljava/lang/Object;III)[J",
            &[
                JValue::Object(&invoker),
                JValue::Object(level.as_obj()),
                JValue::Int(50_000),
                JValue::Int(7),
                JValue::Int(100_000),
            ],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut v = [0i64; 8];
    env.get_long_array_region(jni::objects::JLongArray::from(out), 0, &mut v)
        .map_err(|e| e.to_string())?;
    let mut rounds: Vec<f64> = v[1..].iter().map(|&ns| ns as f64 / 100_000.0).collect();
    rounds.sort_by(f64::total_cmp);
    let (calls1, unknown1) = bridge::with(|s| (s.host_calls, s.host.unknown_host_call_count()));
    let java_calls = 1000 + 50_000 + 7 * 100_000;

    // Fired from Rust: the per-tick shape inside Sunrise (Rust → Java → mod code).
    let class = env
        .find_class("decaf/rt/Driver")
        .map_err(|e| e.to_string())?;
    let mid = env
        .get_static_method_id(
            &class,
            "fire",
            "(Ljava/util/function/Consumer;Ljava/lang/Object;)V",
        )
        .map_err(|e| e.to_string())?;
    let fire = |env: &mut JNIEnv, n: u32| -> Result<f64, String> {
        let t = Instant::now();
        for _ in 0..n {
            // SAFETY: `mid` is `fire`'s id on `class`, called with its exact argument types.
            unsafe {
                env.call_static_method_unchecked(
                    &class,
                    mid,
                    jni::signature::ReturnType::Primitive(jni::signature::Primitive::Void),
                    &[
                        JValue::Object(&invoker).as_jni(),
                        JValue::Object(level.as_obj()).as_jni(),
                    ],
                )
            }
            .map_err(|e| e.to_string())?;
        }
        Ok(t.elapsed().as_nanos() as f64 / f64::from(n))
    };
    fire(env, 100_000)?;
    let mut from_rust: Vec<f64> = (0..7)
        .map(|_| fire(env, 100_000))
        .collect::<Result<_, _>>()?;
    from_rust.sort_by(f64::total_cmp);

    // One full shim call (two String arguments in, an Identifier value out) per get().
    let shim_ns = shim_call_ns(env)?;

    let mut out = json!({
        "listener": listener.0,
        "cold_ms_per_1000": v[0] as f64 / 1e6,
        "warm_ns_per_call_median": rounds[3],
        "warm_ns_per_call_min_max": [rounds[0], rounds[6]],
        "host_calls_per_listener_call": (calls1 - calls0) as f64 / java_calls as f64,
        "unknown_calls_during_bench": unknown1 - unknown0,
        "fired_from_rust_ns_per_call_median": from_rust[3],
        "shim_static_call_2_strings_ns": shim_ns,
    });
    if let Some(&[ticks, calls, kib, retain, ring]) = tick_loop {
        // Match the timemillis decorator in unified GC logs, excluding the warmup.
        let epoch_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .map_err(|e| e.to_string())
        };
        let start_ms = epoch_ms()?;
        let t = env
            .call_static_method(
                "decaf/rt/Driver",
                "tickLoop",
                "(Ljava/util/function/Consumer;Ljava/lang/Object;IIIII)[J",
                &[
                    JValue::Object(&invoker),
                    JValue::Object(level.as_obj()),
                    JValue::Int(ticks),
                    JValue::Int(calls),
                    JValue::Int(kib),
                    JValue::Int(retain),
                    JValue::Int(ring),
                ],
            )
            .map_err(|_| java_error(env))?
            .l()
            .map_err(|e| e.to_string())?;
        let end_ms = epoch_ms()?;
        let mut ns = vec![0i64; ticks as usize];
        env.get_long_array_region(jni::objects::JLongArray::from(t), 0, &mut ns)
            .map_err(|e| e.to_string())?;
        ns.sort_unstable();
        let pct = |p: f64| ns[((ns.len() as f64 - 1.0) * p) as usize] as f64 / 1e6;
        out["tick_loop"] = json!({
            "epoch_ms": [start_ms, end_ms], "ticks": ticks, "listener_calls_per_tick": calls, "garbage_kib_per_tick": kib,
            "tick_ms_p50": pct(0.5), "tick_ms_p99": pct(0.99), "tick_ms_max": pct(1.0),
        });
    }
    Ok(out)
}

fn shim_call_ns(env: &mut JNIEnv) -> Result<f64, String> {
    let args = env
        .new_object_array(2, "java/lang/Object", JObject::null())
        .map_err(|e| e.to_string())?;
    let a = env.new_string("spike").map_err(|e| e.to_string())?;
    let b = env.new_string("probe").map_err(|e| e.to_string())?;
    env.set_object_array_element(&args, 0, a)
        .map_err(|e| e.to_string())?;
    env.set_object_array_element(&args, 1, b)
        .map_err(|e| e.to_string())?;
    let owner = env
        .new_string("net/minecraft/resources/Identifier")
        .map_err(|e| e.to_string())?;
    let name = env
        .new_string("fromNamespaceAndPath")
        .map_err(|e| e.to_string())?;
    let desc = env
        .new_string("(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;")
        .map_err(|e| e.to_string())?;
    let supplier = env
        .call_static_method(
            "decaf/rt/Driver",
            "shimSupplier",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)Ljava/util/function/Supplier;",
            &[JValue::Object(&owner), JValue::Object(&name), JValue::Object(&desc), JValue::Object(&args)],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    env.call_static_method(
        "decaf/rt/Driver",
        "timeSupplier",
        "(Ljava/util/function/Supplier;I)D",
        &[JValue::Object(&supplier), JValue::Int(200_000)],
    )
    .map_err(|_| java_error(env))?
    .d()
    .map_err(|e| e.to_string())
}

/// Java → Rust natives timed in a Java loop, and Rust → Java (a static `void()` through a
/// cached method id) timed in Rust.
fn crossings(env: &mut JNIEnv) -> Result<serde_json::Value, String> {
    let out = env
        .call_static_method(
            "decaf/rt/Driver",
            "crossings",
            "(I)[D",
            &[JValue::Int(5_000_000)],
        )
        .map_err(|_| java_error(env))?
        .l()
        .map_err(|e| e.to_string())?;
    let mut v = [0f64; 3];
    env.get_double_array_region(jni::objects::JDoubleArray::from(out), 0, &mut v)
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "java_to_rust_native_void_ns": v[0],
        "java_to_rust_native_long_long_ns": v[1],
        "java_static_call_baseline_ns": v[2],
    }))
}
