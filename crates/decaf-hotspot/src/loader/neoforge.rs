//! FML loading on the VM that owns the mod's objects. Never hold bridge state while invoking
//! mod bytecode: class initialization, listeners and work can all call back into the host.
//!
//! This is the whole of `decaf-hotspot run --kind neoforge[-client]`: `main.rs` only dispatches
//! to it, so Fabric and H1 runs keep their own path.
use crate::{Args, bridge, facts, facts::split_method, java_error, sandbox};
use horizon_native_java::{
    Host, MethodRef, NativeJar, StdHost, Value, events::ListenerCallback,
    neoforge_bus::BusListener, neoforge_imc::set_active, neoforge_lifecycle::LoadingStage,
};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JObject, JValue};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const DRIVER: &str = "decaf/rt/neoforge/Lifecycle";
const BUS: &str = "Lnet/neoforged/bus/api/IEventBus;";
const CONTAINER: &str = "Lnet/neoforged/fml/ModContainer;";
const DIST: &str = "Lnet/neoforged/api/distmarker/Dist;";

/// The census a load publishes when it refuses before the VM: the stage that refused, with
/// nothing run, and why. `hotspot_parity.py`'s `normalize` makes the stage and reason the
/// stop, and refuses a refused census that names no stage (r21 review F2: without one, the
/// stale-surface refusal read as "no entrypoint" on every NeoForge row).
fn refused_census(stage: &str, reason: &str, started: Instant) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 2, "verdict": "refused", "stage": stage, "reason": reason,
        "phases": [], "registrations": [], "counted_calls": {},
        "events": {"events": {}, "unsupported": {}},
        "missing_phases": [
            "bootstrap_mixins", "entrypoints", "inject_event_subscribers",
            "lifecycle.Construct", "lifecycle.CommonSetup", "lifecycle.SidedSetup",
            "lifecycle.EnqueueImc", "lifecycle.ProcessImc", "lifecycle.LoadComplete",
            "lifecycle.NetworkSetup", "content_defaults",
        ],
        "timings_ms": {"wall": crate::ms(started)}, "peak_rss_kib": crate::rss().1,
    })
}

/// One root jar per process, as the interpreter's NeoForge probe runs it. The root jar
/// supplies the entrypoints; `--link` adds a sibling's metadata, resources and class path.
pub fn run(
    args: &Args,
    owner: &mut Option<decaf_hotspot::vm::Vm>,
) -> Result<serde_json::Value, String> {
    let started = Instant::now();
    let rss_start = crate::rss().0;
    // The shim surface first: on a stale release nothing of the pack is opened, seeded or run.
    let facts = facts::Facts::read(&args.facts)?;
    if let Some(release) = facts.stale_release() {
        let reason = facts::stale_surface_reason(release);
        if args.facts_json {
            return Ok(refused_census(facts::STALE_SURFACE_STAGE, &reason, started));
        }
        return Err(format!("refused: {reason}"));
    }
    let path = PathBuf::from(args.jars.first().ok_or("no jar")?);
    let server = !args.kind.contains("client");
    let side = if server { "SERVER" } else { "CLIENT" };
    let jar = Arc::new(NativeJar::from_path(&path).map_err(|e| format!("load: {e}"))?);
    let entrypoints = jar.discover_entrypoints_on("neoforge", side);
    if entrypoints.is_empty() {
        if args.facts_json {
            // The same census a Fabric load publishes when it refuses before the VM:
            // a discovered stage with nothing to run.
            return Ok(refused_census("discover", "no entrypoint", started));
        }
        return Ok(serde_json::json!({
            "status": "error", "stage": "discover", "kind": args.kind, "error": "no entrypoint",
        }));
    }
    // HotSpot runs the mod's bytecode. The host models get metadata, resources and service
    // providers only; linked classes stay off their class path.
    let mut host = jar.try_seed_host(
        StdHost::new()
            .with_environment_type(side)
            .with_metadata_only_classpath()
            .with_neoforge_game_classes(true),
    )?;
    // What the real launch makes in the game folder before any mod code, and after it: this
    // path marks both from the start. FML's own files are not listed here.
    host.mark_presented_paths_unknown(
        crate::launch_folder::made_before_mod_code(!server)
            .iter()
            .chain(&crate::launch_folder::made_after_entrypoints(
                !server, false,
            ))
            .map(String::as_str),
    );
    let mut paths = ClassPath::new();
    paths.add(&jar, &path, side)?;
    for link in &args.links {
        let path = Path::new(link);
        let sibling = NativeJar::from_path(path).map_err(|e| format!("{link}: {e}"))?;
        paths.add(&sibling, path, side)?;
        host.link_jar(link, &sibling)
            .map_err(|e| format!("{link}: {e}"))?;
    }

    let seed_ms = crate::ms(started);
    let rss_before_vm = crate::rss();
    let (vm, create_ms) = crate::create_vm(owner, &args.cp)?;
    let rss_after_vm = crate::rss();
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    // SAFETY: this loader retains no independent VM handles or environments.
    let mut env = unsafe { attachment.raw_env() };
    // H6's natives. The bridge registers its own when the session opens.
    sandbox::register(&mut env)?;
    // One bridge session for the whole load. Mod code that calls back into
    // the bridge during a native borrows the state only after it is released.
    let report = bridge::scope(&mut env, |env| -> Result<serde_json::Value, String> {
        let mut state = bridge::State::try_new(host, facts)?;
        // The bridge classifies this jar's event subscribers itself, and
        // answers for objects the JVM allocates from its shim classes.
        state.set_neoforge_jar(Arc::clone(&jar));
        let _session = bridge::try_install(state)?;

        let t = Instant::now();
        // FML installs its own log4j2.xml on a server; a client keeps the launcher's.
        super::install_game_logging(env, if server { "FML_SERVER" } else { "FML_CLIENT" })?;
        let jjars = crate::jstrings(env, &paths.paths)?;
        let jfacts = env.new_string(&args.facts).map_err(|e| e.to_string())?;
        env.call_static_method(
            "decaf/rt/Driver",
            "open",
            "([Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jjars), JValue::Object(&jfacts)],
        )
        .map_err(|_| java_error(env))?;
        // Stock-launch condition 4: the (b1)/(b2) system property tables model a Fabric
        // dedicated server. FML's launcher sets its own properties, so here they all count
        // (docs/hotspot/sandbox.md, "System properties").
        let model = env.new_string("neoforge").map_err(|e| e.to_string())?;
        env.call_static_method(
            "decaf/rt/sandbox/SystemProperties",
            "useLaunchModel",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&model)],
        )
        .map_err(|_| java_error(env))?;

        let (ran, phases) = load(env, &jar, &entrypoints, server)?;
        let entry_ms = crate::ms(t);
        let rss_after_entry = crate::rss();
        let transformed = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
            .and_then(|l| l.l())
            .and_then(|l| env.get_field(&l, "transformed", "I"))
            .and_then(|v| v.i())
            .map_err(|e| format!("{e}: {}", java_error(env)))?;
        // A class the JVM could not load counts once per failed lookup, also when mod code
        // caught the error. Same record and same `<load>` key as the Fabric launcher.
        crate::loader::fabric::record_missing_loads(env)?;
        bridge::verify_rewrite_cache(env)?;

        let failures: Vec<String> = phases
            .iter()
            .filter_map(|phase| phase["failures"].as_array())
            .flatten()
            .filter_map(|failure| failure.as_str())
            .map(str::to_owned)
            .collect();
        // As the Fabric launcher does (`run.rs`).
        bridge::with(|s| {
            let _ = s.read_jar(|s| jar.link_block_items(s.backend.host()));
        });
        if args.facts_json {
            // The census: the phases this loader ran, in the interpreter's terms.
            return Ok(bridge::with(|s| {
                crate::parity::neoforge_facts_json(s, &jar, server, ran, &failures, phases, started)
            }));
        }
        let mut report = bridge::with(|s| {
            let _ = s.verify_facts();
            let outside = bridge::outside_context_refusals();
            let reentrant = bridge::reentrant_refusals();
            let unknown_calls = s.unknown_calls();
            let unknown_count = s.unknown_count();
            let counted = unknown_count + s.refusals.len() + outside + reentrant;
            let listeners = s.backend.host().game_listeners(&jar, server);
            let verdict = match s.report_refused() {
                Some(_) => "refused",
                None => horizon_native_java::verdict::verdict(ran, failures.len(), counted),
            };
            let (registrations, unordered) = crate::bridge::registration_order::report(s);
            let (random_sources, timing_dependent) = crate::bridge::launch_notes::report(s);
            serde_json::json!({
                "status": "ok",
                "runtime": "hotspot",
                "kind": args.kind,
                "entrypoints": entrypoints.iter().map(|e| &e.class).collect::<Vec<_>>(),
                "verdict": verdict,
                "report_refused": s.report_refused(),
                "failed": failures,
                "host_calls": s.backend.host_calls,
                "unknown_host_call_count": unknown_count,
                "unknown_host_calls": unknown_calls,
                "bridge_refusals": s.refusals,
                "bridge_poisoned": s.poisoned(),
                "outside_context_refusals": outside,
                "reentrant_bridge_refusals": reentrant,
                "registrations": registrations,
                "registration_order_unknown": unordered,
                // Counted nowhere (`bridge/launch_notes.rs`).
                "random_sources": random_sources,
                "timing_dependent": timing_dependent,
                "listeners": s.backend.host().listener_registrations().count(),
                "game_listeners": serde_json::json!({
                    "events": listeners.listeners.iter().fold(std::collections::BTreeMap::<String, usize>::new(), |mut m, l| {
                        *m.entry(l.event.name().to_owned()).or_default() += 1; m
                    }),
                    "unsupported": listeners.unsupported,
                }),
                "lambdas_crossed": s.lambdas_crossed(),
                "lambdas_live": s.live_lambdas(),
                "model_pins": s.model_pin_count(),
                "timing": {
                    "seed_ms": seed_ms, "jvm_create_ms": create_ms, "load_and_entry_ms": entry_ms,
                    "total_ms": crate::ms(started), "classes_transformed": transformed,
                },
                "rss_kib": {
                    "start": rss_start, "before_vm": rss_before_vm.0, "after_vm": rss_after_vm.0,
                    "after_entry": rss_after_entry.0, "hwm": rss_after_entry.1,
                },
            })
        });
        // H9 (docs/hotspot/scale.md): class-loading phases and memory pools, read last.
        report["scale"] = crate::scale::snapshot(env)?;
        Ok(report)
    })?;
    attachment.detach().map_err(|e| e.to_string())?;
    Ok(report)
}

/// Constructs each entry class, then runs the lifecycle stages for the containers that succeeded.
/// Each phase is recorded as it ends.
fn load(
    env: &mut JNIEnv,
    jar: &NativeJar,
    entrypoints: &[horizon_native_java::Entrypoint],
    server: bool,
) -> Result<(usize, Vec<serde_json::Value>), String> {
    let mut ran = 0;
    let mut phases = Vec::new();
    let mut failures = Vec::new();
    let mut failed_classes = Vec::new();
    for entry in entrypoints {
        bridge::launch_notes::entrypoint(Some(format!("neoforge {}", entry.class)));
        match construct(env, jar, &entry.class, server) {
            Ok(()) => ran += 1,
            Err(e) => {
                failed_classes.push(entry.class.replace('.', "/"));
                failures.push(format!("neoforge {}: {e}", entry.class));
            }
        }
    }
    bridge::launch_notes::entrypoint(None);
    phases.push(phase(jar, server, "entrypoints", failures));
    if ran > 0 {
        phases.extend(finish(env, jar, server, &failed_classes));
    }
    Ok((ran, phases))
}

/// One lifecycle phase as the census records it, once it has run: what failed
/// in it, and the host's registrations and listeners as they stood at its end.
fn phase(jar: &NativeJar, server: bool, stage: &str, failures: Vec<String>) -> serde_json::Value {
    bridge::with(|s| crate::parity::phase_json(s, jar, server, stage, failures))
}

fn local_frame(
    env: &mut JNIEnv,
    run: impl FnOnce(&mut JNIEnv) -> Result<(), String>,
) -> Result<(), String> {
    env.with_local_frame(16, |env| Ok::<_, jni::errors::Error>(run(env)))
        .map_err(|e| format!("{e}: {}", java_error(env)))?
}

fn active<T>(id: Option<&str>, run: impl FnOnce() -> T) -> T {
    let previous = bridge::with(|state| set_active(state.backend.host(), id));
    let result = run();
    bridge::with(|state| set_active(state.backend.host(), previous.as_deref()));
    result
}

fn refuse(message: String) -> String {
    bridge::with(|s| s.refusals.push(message.clone()));
    message
}

fn java<'l>(env: &mut JNIEnv<'l>, value: Value, ty: &str) -> Result<JObject<'l>, String> {
    let object = bridge::java_for(env, value, ty)
        .ok_or_else(|| refuse(format!("cannot materialize {ty}: {}", java_error(env))))?;
    env.new_local_ref(object).map_err(|e| e.to_string())
}

fn retained(value: &Value) -> Result<GlobalRef, String> {
    bridge::with(|state| state.pinned_object_for(value))
        .ok_or_else(|| refuse(format!("NeoForge callback object unavailable: {value:?}")))
}

pub fn construct(
    env: &mut JNIEnv,
    jar: &NativeJar,
    class: &str,
    server: bool,
) -> Result<(), String> {
    let class = class.replace('.', "/");
    let id = jar.neoforge_mod_id(&class);
    let ctor = jar
        .neoforge_constructor(&class)
        .ok_or_else(|| format!("missing {class}#<init>"))?;
    let name = env.new_string(&class).map_err(|e| e.to_string())?;
    let desc = env
        .new_string(&ctor.descriptor)
        .map_err(|e| e.to_string())?;
    let (args, _) = split_method(&ctor.descriptor);
    let mut bus = JObject::null();
    let mut container = JObject::null();
    let mut dist = JObject::null();
    for ty in args {
        match ty.as_str() {
            BUS | CONTAINER => {
                let container_value = jar.neoforge_container(
                    id.ok_or_else(|| refuse(format!("missing @Mod id for {class}")))?,
                );
                if ty == CONTAINER {
                    container = java(env, container_value, CONTAINER)?;
                } else {
                    let value = bridge::with(|s| {
                        s.backend.host().invoke_instance(
                            &MethodRef {
                                owner: "net/neoforged/fml/ModContainer".into(),
                                name: "getEventBus".into(),
                                descriptor: format!("(){BUS}"),
                            },
                            &container_value,
                            &[],
                        )
                    })
                    .map_err(|e| e.to_string())?;
                    bus = java(env, value, BUS)?;
                }
            }
            DIST => {
                let value = bridge::with(|s| {
                    s.backend.host().get_static(&MethodRef {
                        owner: "net/neoforged/api/distmarker/Dist".into(),
                        name: if server { "DEDICATED_SERVER" } else { "CLIENT" }.into(),
                        descriptor: DIST.into(),
                    })
                })
                .map_err(|e| e.to_string())?;
                dist = java(env, value, DIST)?;
            }
            _ => {}
        }
    }
    active(id, || {
        bridge::mod_call(|| env.call_static_method(DRIVER, "construct",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)V",
        &[(&name).into(), (&desc).into(), (&bus).into(), (&container).into(), (&dist).into()]))
        .map(|_| ()).map_err(|_| java_error(env))
    })
}

fn inject(env: &mut JNIEnv, jar: &NativeJar, id: &str, server: bool) -> Result<(), String> {
    for class in jar.neoforge_subscriber_classes(id, server) {
        local_frame(env, |env| {
            let name = env.new_string(&class).map_err(|e| e.to_string())?;
            bridge::mod_call(|| {
                env.call_static_method(
                    DRIVER,
                    "initialize",
                    "(Ljava/lang/String;)Ljava/lang/Class;",
                    &[(&name).into()],
                )
            })
            .map_err(|_| java_error(env))?;
            Ok(())
        })?;
        bridge::with(|state| jar.register_initialized_subscriber(state.backend.host(), &class, id))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn call_listener(env: &mut JNIEnv, listener: &BusListener, event: &JObject) -> Result<(), String> {
    let (method, receiver) = match &listener.callback {
        ListenerCallback::Indy { .. } => {
            let consumer = retained(&listener.consumer)?;
            return bridge::mod_call(|| {
                env.call_static_method(
                    DRIVER,
                    "accept",
                    "(Ljava/lang/Object;Ljava/lang/Object;)V",
                    &[consumer.as_obj().into(), event.into()],
                )
            })
            .map(|_| ())
            .map_err(|_| java_error(env));
        }
        ListenerCallback::Object { method, receiver } => (method, Some(retained(receiver)?)),
        ListenerCallback::Static { method } => (method, None),
    };
    let owner = env.new_string(&method.owner).map_err(|e| e.to_string())?;
    let name = env.new_string(&method.name).map_err(|e| e.to_string())?;
    let desc = env
        .new_string(&method.descriptor)
        .map_err(|e| e.to_string())?;
    let null = JObject::null();
    let target = receiver.as_ref().map_or(&null, |r| r.as_obj());
    bridge::mod_call(|| env.call_static_method(DRIVER, "invoke",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Object;)V",
        &[(&owner).into(), (&name).into(), (&desc).into(), target.into(), event.into()]))
        .map(|_| ()).map_err(|_| java_error(env))
}

fn post(
    env: &mut JNIEnv,
    jar: &NativeJar,
    stage: LoadingStage,
    id: &str,
    server: bool,
    priority: Option<u8>,
) -> Result<(), String> {
    let class = stage.event(server);
    let listeners = bridge::with(|s| jar.posted_listeners(s.backend.host(), class, id, priority));
    if listeners.is_empty() {
        return Ok(());
    }
    let event = java(env, stage.event_value(server, id), &format!("L{class};"))?;
    active((stage != LoadingStage::NetworkSetup).then_some(id), || {
        for listener in &listeners {
            local_frame(env, |env| call_listener(env, listener, &event)).map_err(|error| {
                let method = match &listener.callback {
                    ListenerCallback::Indy { target, .. } => target,
                    ListenerCallback::Object { method, .. }
                    | ListenerCallback::Static { method } => method,
                };
                format!(
                    "{} listener {}#{}: {error}",
                    listener.class, method.owner, method.name
                )
            })?;
        }
        Ok(())
    })
}

fn run_work(env: &mut JNIEnv, jar: &NativeJar, errors: &mut Vec<String>) {
    // Drain in a loop so tasks enqueued from inside running deferred work execute in exact
    // FIFO order (matching NeoForge's `ConcurrentLinkedDeque.forEach`).
    for _ in 0..10_000 {
        let tasks = bridge::with(|s| s.backend.host().take_neoforge_deferred_work());
        if tasks.is_empty() {
            break;
        }
        for task in tasks {
            let pin = bridge::with(|s| s.take_deferred_work(task.serial));
            if bridge::with(|s| jar.deferred_callback(s.backend.host(), &task)).is_none() {
                continue;
            }
            let run = active(Some(&task.container), || {
                let Some(pin) = pin else {
                    return Err("missing deferred work runner".into());
                };
                bridge::mod_call(|| {
                    env.call_static_method(
                        DRIVER,
                        "runWork",
                        "(Ljava/lang/Runnable;Ljava/util/concurrent/CompletableFuture;)V",
                        &[pin.runner.as_obj().into(), pin.future.as_obj().into()],
                    )
                })
                .map(|_| ())
                .map_err(|_| java_error(env))
            });
            if let Err(e) = run {
                errors.push(format!("deferred work of {}: {e}", task.container));
            }
        }
    }
}

fn register_attachments(env: &mut JNIEnv, failures: &mut Vec<String>) {
    for entry in bridge::with(|s| s.backend.host().take_attachment_registrations()) {
        let result = retained(&entry.supplier).and_then(|supplier| {
            let made = bridge::mod_call(|| {
                env.call_static_method(
                    DRIVER,
                    "attachmentType",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[supplier.as_obj().into()],
                )
            })
            .and_then(|v| v.l());
            let object = match made {
                Ok(object) => object,
                Err(_) => {
                    let (why, refusal) = rethrow(env)?;
                    // The supplier returned normally after catching a sandbox refusal.
                    if refusal {
                        failures.push(format!("attachment {}: {why}", entry.id));
                    }
                    return Err(why);
                }
            };
            if object.is_null() {
                return Ok((None, Value::Ref(None)));
            }
            let id = env
                .call_static_method(
                    "decaf/rt/Bridge",
                    "adopt",
                    "(Ljava/lang/Object;)J",
                    &[(&object).into()],
                )
                .and_then(|v| v.j())
                .map_err(|_| java_error(env))?;
            let global = env.new_global_ref(&object).map_err(|e| e.to_string())?;
            env.delete_local_ref(object).map_err(|e| e.to_string())?;
            bridge::with(|state| state.adopted_value(id)).map(|val| (Some((id, global)), val))
        });
        let id = entry.id.clone();
        if let Err(why) = result.and_then(|(adopted, value)| {
            bridge::with(|s| {
                entry.bind(s.backend.host(), Some(value))?;
                // Registered AttachmentTypes stay strongly reachable from
                // NeoForgeRegistries.ATTACHMENT_TYPES for the JVM's lifetime: pin the exact
                // Java object returned by the supplier so GC between stages never re-mints it.
                if let Some((handle_id, global)) = adopted {
                    s.pin_global_for_session(handle_id, global);
                }
                Ok(())
            })
        }) {
            eprintln!("attachment type {id} not registered: {why}");
        }
    }
}

/// Describes the pending exception, puts it back and clears the pending state, and says
/// whether it is H6's stage guard (`Boundary.stageGuard`).
fn rethrow(env: &mut JNIEnv) -> Result<(String, bool), String> {
    let exception = env.exception_occurred().map_err(|e| e.to_string())?;
    // JNI permits few calls while an exception is pending: clear it, look, then throw it back.
    env.exception_clear().map_err(|e| e.to_string())?;
    let mut guard = env
        .is_instance_of(&exception, "java/lang/IllegalStateException")
        .unwrap_or(false);
    if guard {
        let message = env
            .call_method(&exception, "getMessage", "()Ljava/lang/String;", &[])
            .and_then(|m| m.l());
        guard = match message {
            Ok(message) => env
                .get_string((&message).into())
                .is_ok_and(|m| <String as From<_>>::from(m).starts_with("sandbox refusal: ")),
            Err(_) => false,
        };
    }
    env.throw(exception).map_err(|e| e.to_string())?;
    Ok((java_error(env), guard))
}

pub fn finish(
    env: &mut JNIEnv,
    jar: &NativeJar,
    server: bool,
    failed: &[String],
) -> Vec<serde_json::Value> {
    let ids = jar.neoforge_container_ids();
    let mut phases = Vec::new();
    let mut errors = Vec::new();
    for id in &ids {
        if failed
            .iter()
            .any(|class| jar.neoforge_mod_id(class) == Some(id))
        {
            continue;
        }
        if let Err(e) = inject(env, jar, id, server) {
            errors.push(format!("{id}: @EventBusSubscriber injection: {e}"));
        }
    }
    phases.push(phase(jar, server, "inject_event_subscribers", errors));
    for stage in LoadingStage::ALL {
        let mut errors = Vec::new();
        // Listeners and work registered in an earlier frame are only retained, not reachable
        // from the JVM. A collection here proves they survive until their stage runs.
        let _ = env.call_static_method("java/lang/System", "gc", "()V", &[]);
        bridge::with(|s| stage.begin(s.backend.host()));
        let priorities: &[Option<u8>] = if stage == LoadingStage::NetworkSetup {
            &[Some(0), Some(1), Some(2), Some(3), Some(4)]
        } else {
            &[None]
        };
        'priorities: for &priority in priorities {
            for id in &ids {
                if let Err(e) = post(env, jar, stage, id, server, priority) {
                    errors.push(format!("{}: {id}: {e}", stage.name()));
                    if priority.is_some() {
                        break 'priorities;
                    }
                }
            }
        }
        run_work(env, jar, &mut errors);
        if stage == LoadingStage::Construct {
            // mod/src/content.rs logs a supplier failure and keeps loading. Its holder remains unbound.
            register_attachments(env, &mut errors);
        }
        // The census names each lifecycle stage this way.
        phases.push(phase(jar, server, &format!("lifecycle.{stage:?}"), errors));
    }
    phases
}

/// Staged files live until the VM finishes with its class path. ZIP member names are used
/// only inside their archives. Disk names are generated in a private directory.
pub struct ClassPath {
    pub paths: Vec<String>,
    temp_dir: Option<tempfile::TempDir>,
}

impl ClassPath {
    pub fn new() -> Self {
        Self {
            paths: Vec::new(),
            temp_dir: None,
        }
    }

    pub fn add(
        &mut self,
        jar: &NativeJar,
        path: &std::path::Path,
        side: &str,
    ) -> Result<(), String> {
        self.paths.push(path.display().to_string());
        for (_, bytes) in jar.selected_nested_archives(side)? {
            let dir = match &self.temp_dir {
                Some(dir) => dir,
                None => {
                    let dir = tempfile::Builder::new()
                        .prefix("decaf-neoforge-")
                        .tempdir()
                        .map_err(|e| e.to_string())?;
                    self.temp_dir.insert(dir)
                }
            };
            let output = dir.path().join(format!("{}.jar", self.paths.len()));
            std::fs::write(&output, bytes).map_err(|e| e.to_string())?;
            self.paths.push(output.display().to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod stale_surface_tests {
    //! A NeoForge run on the stale `70d9b323f` shim surface is refused before anything of the
    //! pack runs: the jar is never opened (it does not exist here) and no VM is created. A
    //! surface with any other digest goes on to open the jar.

    use super::{Args, run};

    fn args(dir: &std::path::Path, digest: &str, facts_json: bool) -> Args {
        let facts = dir.join(format!("facts-{digest}.txt"));
        std::fs::write(&facts, format!("# decaf-shims 1 {digest}\n")).unwrap();
        Args {
            cmd: "run".into(),
            report_file: None,
            facts: facts.display().to_string(),
            cp: String::new(),
            kind: "neoforge".into(),
            facts_json,
            bench_listener: None,
            crossings: false,
            mixin_selection: Vec::new(),
            tick_loop: None,
            collect_per_firing: false,
            gc_between: false,
            use_block: false,
            clicked: None,
            player: false,
            respawns: Vec::new(),
            leave: None,
            join: None,
            n: 1,
            jars: vec![dir.join("absent-mod.jar").display().to_string()],
            links: Vec::new(),
            fabric_config: Default::default(),
            config_error: None,
        }
    }

    #[test]
    fn a_neoforge_run_on_the_stale_70d9b323f_surface_is_refused_before_the_pack() {
        let dir = tempfile::tempdir().unwrap();
        // Its own facts cache: the facts files here are written by this test, and a shared cache
        // once answered another test's digest for them (wave 1220 stale-surface flake).
        let _cache = crate::facts::PrivateFactsCache::under(&dir.path().join("cache"));
        let stale = "b8440b0423862e692c5784b8fa4811f7eeeaeee5658c04484d25a1314ba47b10";
        let mut owner = None;
        let refused = run(&args(dir.path(), stale, false), &mut owner).unwrap_err();
        assert!(
            refused.starts_with("refused: stale NeoForge shim release 70d9b323f:"),
            "{refused}"
        );
        assert!(owner.is_none(), "a VM was created");
        let census = run(&args(dir.path(), stale, true), &mut owner).unwrap();
        assert_eq!(census["verdict"], "refused");
        // The stage the parity board makes the stop (r21 review F2): without it the refusal
        // read as "no entrypoint" on all 30 NeoForge rows.
        assert_eq!(census["stage"], "shims", "{census}");
        assert!(
            census["reason"]
                .as_str()
                .unwrap()
                .starts_with("stale NeoForge shim release 70d9b323f:"),
            "{census}"
        );
        assert!(owner.is_none(), "a VM was created");

        // Any other surface is not refused here: it goes on to open the (absent) jar.
        let other = "0".repeat(64);
        let opened = run(&args(dir.path(), &other, false), &mut owner).unwrap_err();
        assert!(opened.starts_with("load: "), "{opened}");
    }
}
