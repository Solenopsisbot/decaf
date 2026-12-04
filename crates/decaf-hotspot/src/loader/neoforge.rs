//! FML loading on the VM that owns the mod's objects. Never hold bridge state while invoking
//! mod bytecode: class initialization, listeners and work can all call back into the host.
//!
//! This is the whole of `decaf-hotspot run --kind neoforge[-client]`: `main.rs` only dispatches
//! to it, so Fabric and H1 runs keep their own path.
use crate::{Args, bridge, facts, facts::split_method, java_error};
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

/// One root jar per process, as the interpreter's NeoForge probe runs it. The root jar
/// supplies the entrypoints; `--link` adds a sibling's metadata, resources and class path.
pub fn run(
    args: &Args,
    owner: &mut Option<decaf_hotspot::vm::Vm>,
) -> Result<serde_json::Value, String> {
    let started = Instant::now();
    let rss_start = crate::rss().0;
    let path = PathBuf::from(args.jars.first().ok_or("no jar")?);
    let server = !args.kind.contains("client");
    let side = if server { "SERVER" } else { "CLIENT" };
    let jar = Arc::new(NativeJar::from_path(&path).map_err(|e| format!("load: {e}"))?);
    let entrypoints = jar.discover_entrypoints_on("neoforge", side);
    if entrypoints.is_empty() {
        if args.facts_json {
            // The same census a Fabric load publishes when it refuses before the VM:
            // a discovered stage with nothing to run (`normalize` names the stop).
            return Ok(serde_json::json!({
                "schema_version": 2, "verdict": "refused", "reason": "no entrypoint",
                "phases": [], "registrations": [], "counted_calls": {},
                "events": {"events": {}, "unsupported": {}},
                "missing_phases": [
                    "bootstrap_mixins", "entrypoints", "inject_event_subscribers",
                    "lifecycle.Construct", "lifecycle.CommonSetup", "lifecycle.SidedSetup",
                    "lifecycle.EnqueueImc", "lifecycle.ProcessImc", "lifecycle.LoadComplete",
                    "lifecycle.NetworkSetup", "content_defaults",
                ],
                "timings_ms": {"wall": crate::ms(started)}, "peak_rss_kib": crate::rss().1,
            }));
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
            .with_metadata_only_classpath(),
    )?;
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
    let facts = facts::Facts::read(&args.facts)?;
    let rss_before_vm = crate::rss();
    let (vm, create_ms) = crate::create_vm(owner, &args.cp)?;
    let rss_after_vm = crate::rss();
    let mut attachment = vm.attach().map_err(|e| e.to_string())?;
    // SAFETY: this loader retains no independent VM handles or environments.
    let mut env = unsafe { attachment.raw_env() };
    crate::register(&mut env)?;
    let installation = bridge::install(bridge::State::new(host, facts));

    let t = Instant::now();
    let jjars = crate::jstrings(&mut env, &paths.paths)?;
    let jfacts = env.new_string(&args.facts).map_err(|e| e.to_string())?;
    env.call_static_method(
        "decaf/rt/Driver",
        "open",
        "([Ljava/lang/String;Ljava/lang/String;)V",
        &[JValue::Object(&jjars), JValue::Object(&jfacts)],
    )
    .map_err(|_| java_error(&mut env))?;

    bridge::with(|s| s.set_neoforge_jar(jar.clone()));
    let (ran, phases, failures) = load(&mut env, &jar, &entrypoints, server)?;
    let entry_ms = crate::ms(t);
    let rss_after_entry = crate::rss();
    let transformed = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .and_then(|l| l.l())
        .and_then(|l| env.get_field(&l, "transformed", "I"))
        .and_then(|v| v.i())
        .map_err(|e| format!("{e}: {}", java_error(&mut env)))?;
    // A class the JVM could not load counts once per failed lookup, also when mod code
    // caught the error. Same record and same `<load>` key as the Fabric launcher.
    crate::loader::fabric::record_missing_loads(&mut env)?;

    if args.facts_json {
        // The census: the phases this loader ran, named as the interpreter names them.
        let report = bridge::with(|s| {
            crate::parity::neoforge_facts_json(s, &jar, server, ran, &failures, phases, started)
        });
        drop(installation);
        attachment.detach().map_err(|e| e.to_string())?;
        return Ok(report);
    }

    let report = bridge::with(|s| {
        let outside = bridge::outside_context_refusals();
        let unknown_calls = s.unknown_calls();
        let unknown_count = s.unknown_count();
        let counted = unknown_count + s.refusals.len() + outside;
        let listeners = s.host.game_listeners(&jar, server);
        serde_json::json!({
            "status": "ok",
            "runtime": "hotspot",
            "kind": args.kind,
            "entrypoints": entrypoints.iter().map(|e| &e.class).collect::<Vec<_>>(),
            "verdict": horizon_native_java::verdict::verdict(ran, failures.len(), counted),
            "failed": failures,
            "host_calls": s.host_calls,
            "unknown_host_call_count": unknown_count,
            "unknown_host_calls": unknown_calls,
            "bridge_refusals": s.refusals,
            "outside_context_refusals": outside,
            "registrations": horizon_native_java::verdict::registration_facts(&s.host),
            "listeners": s.host.listener_registrations().count(),
            "game_listeners": serde_json::json!({
                "events": listeners.listeners.iter().fold(std::collections::BTreeMap::<String, usize>::new(), |mut m, l| {
                    *m.entry(l.event.name().to_owned()).or_default() += 1; m
                }),
                "unsupported": listeners.unsupported,
            }),
            "lambdas_crossed": s.lambdas.len(),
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
    drop(installation);
    attachment.detach().map_err(|e| e.to_string())?;
    Ok(report)
}

/// Constructs each entry class, then runs the lifecycle stages for the containers that succeeded.
/// Each phase is recorded as it ends, as the interpreter's census records it.
fn load(
    env: &mut JNIEnv,
    jar: &NativeJar,
    entrypoints: &[horizon_native_java::Entrypoint],
    server: bool,
) -> Result<(usize, Vec<serde_json::Value>, Vec<String>), String> {
    let mut ran = 0;
    let mut failures = Vec::new();
    let mut failed_classes = Vec::new();
    for entry in entrypoints {
        match construct(env, jar, &entry.class, server) {
            Ok(()) => ran += 1,
            Err(e) => {
                failed_classes.push(entry.class.replace('.', "/"));
                failures.push(format!("neoforge {}: {e}", entry.class));
            }
        }
    }
    let mut phases = vec![phase(jar, server, "entrypoints", failures)];
    if ran > 0 {
        phases.extend(finish(env, jar, server, &failed_classes));
    }
    // The verdict and the reason name every failure, in the order the phases ran.
    let failures = phases
        .iter()
        .filter_map(|phase| phase["failures"].as_array())
        .flatten()
        .filter_map(|failure| failure.as_str())
        .map(str::to_owned)
        .collect();
    Ok((ran, phases, failures))
}

/// One phase as the census records it, once it has run: what failed in it, and
/// the host's registrations and listeners as they stood at its end.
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
    let previous = bridge::with(|state| set_active(&mut state.host, id));
    let result = run();
    bridge::with(|state| set_active(&mut state.host, previous.as_deref()));
    result
}

fn refuse(message: String) -> String {
    bridge::with(|s| s.refusals.push(message.clone()));
    message
}

fn java<'l>(env: &mut JNIEnv<'l>, value: Value, ty: &str) -> Result<JObject<'l>, String> {
    let object = bridge::with(|state| state.java_for(env, value, ty))
        .ok_or_else(|| refuse(format!("cannot materialize {ty}: {}", java_error(env))))?;
    env.new_local_ref(object).map_err(|e| e.to_string())
}

fn retained(value: &Value) -> Result<GlobalRef, String> {
    bridge::with(|state| state.retained_object(value))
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
                        s.host.invoke_instance(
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
                    s.host.get_static(&MethodRef {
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
        env.call_static_method(DRIVER, "construct",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)V",
        &[(&name).into(), (&desc).into(), (&bus).into(), (&container).into(), (&dist).into()])
        .map(|_| ()).map_err(|_| java_error(env))
    })
}

fn inject(env: &mut JNIEnv, jar: &NativeJar, id: &str, server: bool) -> Result<(), String> {
    for class in jar.neoforge_subscriber_classes(id, server) {
        local_frame(env, |env| {
            let name = env.new_string(&class).map_err(|e| e.to_string())?;
            env.call_static_method(
                DRIVER,
                "initialize",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[(&name).into()],
            )
            .map_err(|_| java_error(env))?;
            Ok(())
        })?;
        bridge::with(|state| jar.register_initialized_subscriber(&mut state.host, &class, id))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn call_listener(env: &mut JNIEnv, listener: &BusListener, event: &JObject) -> Result<(), String> {
    let (method, receiver) = match &listener.callback {
        ListenerCallback::Indy { .. } => {
            let consumer = retained(&listener.consumer)?;
            return env
                .call_static_method(
                    DRIVER,
                    "accept",
                    "(Ljava/lang/Object;Ljava/lang/Object;)V",
                    &[consumer.as_obj().into(), event.into()],
                )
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
    env.call_static_method(DRIVER, "invoke",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;Ljava/lang/Object;)V",
        &[(&owner).into(), (&name).into(), (&desc).into(), target.into(), event.into()])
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
    let listeners = bridge::with(|s| jar.posted_listeners(&s.host, class, id, priority));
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
    let tasks = bridge::with(|s| s.host.take_neoforge_deferred_work());
    for task in tasks {
        if bridge::with(|s| jar.deferred_callback(&mut s.host, &task)).is_none() {
            continue;
        }
        let run = active(Some(&task.container), || {
            let work = retained(&task.work)?;
            env.call_static_method(
                DRIVER,
                "runWork",
                "(Ljava/lang/Object;Z)V",
                &[work.as_obj().into(), JValue::Bool(task.supplier.into())],
            )
            .map(|_| ())
            .map_err(|_| java_error(env))
        });
        if let Err(e) = run {
            errors.push(format!("deferred work of {}: {e}", task.container));
        }
    }
}

pub fn register_listener(
    jar: &NativeJar,
    host: &mut horizon_native_java::StdHost,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> Option<Result<Value, horizon_native_java::NativeError>> {
    if r.owner != "net/neoforged/bus/api/IEventBus"
        || !matches!(r.name.as_str(), "register" | "unregister" | "addListener")
    {
        return None;
    }
    Some(jar.invoke_virtual_with_args(
        &r.owner,
        &r.name,
        &r.descriptor,
        receiver?.clone(),
        args,
        host,
    ))
}

pub enum CallResult<'l> {
    Returned(JObject<'l>),
    ImcRead(ImcRead),
}

pub fn message_read<'l>(
    state: &mut bridge::State,
    env: &mut JNIEnv<'l>,
    r: &MethodRef,
    values: &[Value],
) -> Result<Option<CallResult<'l>>, bridge::Fail> {
    if r.owner != "net/neoforged/fml/InterModComms"
        || r.name != "getMessages"
        || !matches!(
            r.descriptor.as_str(),
            "(Ljava/lang/String;)Ljava/util/stream/Stream;"
                | "(Ljava/lang/String;Ljava/util/function/Predicate;)Ljava/util/stream/Stream;"
        )
    {
        return Ok(None);
    }
    let Some(Value::Ref(Some(id))) = values.first() else {
        return Ok(None);
    };
    if values.get(1) == Some(&Value::Ref(None)) {
        // Decaf counts the null predicate and leaves the queue in place.
        state.invoke(r, None, values)?;
        let empty = env
            .call_static_method(
                "java/util/stream/Stream",
                "empty",
                "()Ljava/util/stream/Stream;",
                &[],
            )?
            .l()?;
        return Ok(Some(CallResult::Returned(empty)));
    }
    state.host_calls += 1;
    Ok(Some(CallResult::ImcRead(ImcRead::new(
        state,
        id,
        values.get(1),
    )?)))
}

/// Operations whose host model saves a Java callback beyond the registering JNI frame.
pub fn holds_callback(method: &MethodRef) -> bool {
    let owner = method.owner.as_str();
    match method.name.as_str() {
        "register" => {
            owner == "net/neoforged/bus/api/IEventBus"
                || (owner.starts_with("net/neoforged/neoforge/registries/DeferredRegister")
                    && method.descriptor.contains("Ljava/util/function/"))
        }
        "addListener" => owner == "net/neoforged/bus/api/IEventBus",
        "enqueueWork" => owner.starts_with("net/neoforged/fml/event/lifecycle/"),
        "sendTo" => owner == "net/neoforged/fml/InterModComms",
        _ => false,
    }
}

fn register_attachments(env: &mut JNIEnv, failures: &mut Vec<String>) {
    for entry in bridge::with(|s| s.host.take_attachment_registrations()) {
        let result = retained(&entry.supplier).and_then(|supplier| {
            let object = match env
                .call_static_method(
                    DRIVER,
                    "attachmentType",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[supplier.as_obj().into()],
                )
                .and_then(|v| v.l())
            {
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
                return Ok(Value::Ref(None));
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
            env.delete_local_ref(object).map_err(|e| e.to_string())?;
            bridge::with(|state| state.retained_value(id))
        });
        let id = entry.id.clone();
        if let Err(why) =
            result.and_then(|value| bridge::with(|s| entry.bind(&mut s.host, Some(value))))
        {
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
        bridge::with(|s| stage.begin(&mut s.host));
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

/// The host owns the IMC queue. Its predicate and the Stream returned to a mod run on the JVM.
/// Splitting the two steps lets a predicate call back into the bridge while the queue is open.
pub struct ImcRead {
    bus: horizon_native_java::neoforge_imc::ImcHandle,
    receiver: String,
    predicate: Option<GlobalRef>,
}

impl ImcRead {
    pub fn new(
        state: &mut bridge::State,
        receiver: &str,
        predicate: Option<&Value>,
    ) -> Result<Self, bridge::Fail> {
        let predicate = predicate
            .map(|value| {
                state
                    .retained_object(value)
                    .ok_or_else(|| bridge::Fail::Refuse("IMC predicate has no JVM object".into()))
            })
            .transpose()?;
        let (bus, _) = state
            .host
            .neoforge_imc()
            .expect("StdHost has an IMC handle");
        Ok(Self {
            bus: bus.clone(),
            receiver: receiver.to_owned(),
            predicate,
        })
    }

    pub fn stream<'l>(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, bridge::Fail> {
        let mut taken = Vec::new();
        for (id, method) in self.bus.pending(&self.receiver) {
            if let Some(predicate) = &self.predicate {
                let matches = env.with_local_frame(2, |env| {
                    let name = match method {
                        Some(name) => JObject::from(env.new_string(name)?),
                        None => JObject::null(),
                    };
                    env.call_method(
                        predicate.as_obj(),
                        "test",
                        "(Ljava/lang/Object;)Z",
                        &[(&name).into()],
                    )?
                    .z()
                })?;
                if !matches {
                    continue;
                }
            }
            taken.push(id);
        }
        let messages = self.bus.take_messages(&self.receiver, &taken);
        let array =
            env.new_object_array(messages.len() as i32, "java/lang/Object", JObject::null())?;
        for (index, value) in messages.into_iter().enumerate() {
            let object = bridge::with(|state| {
                state.encode_value(env, value, "Lnet/neoforged/fml/InterModComms$IMCMessage;")
            })?;
            env.set_object_array_element(&array, index as i32, &object)?;
            env.delete_local_ref(object)?;
        }
        Ok(env
            .call_static_method(
                "java/util/Arrays",
                "stream",
                "([Ljava/lang/Object;)Ljava/util/stream/Stream;",
                &[(&array).into()],
            )?
            .l()?)
    }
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
