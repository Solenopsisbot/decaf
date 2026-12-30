//! A registry keeps every value registered in it (`State::retain_registered_value`). The real
//! `MappedRegistry` holds its values strongly for as long as it lives, and the static ones and
//! those a mod put in the root live for the run. The host keeps an id, so before the pin a
//! collection between the registration and the read decided the answer: `getValue`, `get` and a
//! walk were refused. The `Identifier` or `ResourceKey` a registration was given is kept too. A
//! `String` value is refused: the host knows only its text.
//!
//! A real JVM, one per process, so the test runs itself in a child process.

use super::registry_tests::java_sources;
use super::{Facts, RouteKind, RouteSpec, State, install, java_for_or_why, with};
use crate::facts::Shim;
use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost, Value};
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use std::path::Path;
use std::process::Command;

const REGISTRY: &str = "net/minecraft/core/Registry";
const MAPPED: &str = "net/minecraft/core/MappedRegistry";
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
const BUILDER: &str = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";
const FIXTURE: &str = "decaf/rt/RegistryPins";
const L_REGISTRY: &str = "Lnet/minecraft/core/Registry;";
const L_ID: &str = "Lnet/minecraft/resources/Identifier;";
const L_KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
const L_REFERENCE: &str = "Lnet/minecraft/core/Holder$Reference;";

/// `RegistryPins`'s kinds of value.
const KINDS: [(i32, &str); 4] = [(0, "plain"), (1, "lambda"), (2, "array"), (3, "text")];

fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

/// Every overload that writes a registry, then the reads. A route's id is its place here.
fn routes() -> Vec<RouteSpec> {
    let fixed = |name: &str, key: &str, result: &str| RouteSpec {
        kind: RouteKind::Static,
        member: member(
            REGISTRY,
            name,
            &format!("({L_REGISTRY}{key}Ljava/lang/Object;){result}"),
        ),
    };
    let read = |owner: &str, name: &str, descriptor: &str| RouteSpec {
        kind: RouteKind::Virtual,
        member: member(owner, name, descriptor),
    };
    const OBJECT: &str = "Ljava/lang/Object;";
    vec![
        fixed("register", L_ID, OBJECT),
        fixed("register", L_KEY, OBJECT),
        fixed("register", "Ljava/lang/String;", OBJECT),
        fixed("registerForHolder", L_ID, L_REFERENCE),
        fixed("registerForHolder", L_KEY, L_REFERENCE),
        read(
            MAPPED,
            "register",
            &format!("({L_KEY}{OBJECT}Lnet/minecraft/core/RegistrationInfo;){L_REFERENCE}"),
        ),
        read(MAPPED, "getValue", &format!("({L_ID}){OBJECT}")),
        read(MAPPED, "getValue", &format!("({L_KEY}){OBJECT}")),
        read(MAPPED, "get", &format!("({L_ID})Ljava/util/Optional;")),
        read(REFERENCE, "value", &format!("(){OBJECT}")),
        read(MAPPED, "getKey", &format!("({OBJECT}){L_ID}")),
        read(
            MAPPED,
            "getResourceKey",
            &format!("({OBJECT})Ljava/util/Optional;"),
        ),
    ]
}

/// The writing routes: id, name, and which key they take.
const WRITES: [(i32, &str, Operand); 6] = [
    (0, "id", Operand::Id),
    (1, "key", Operand::Key),
    (2, "string", Operand::Text),
    (3, "holder_id", Operand::Id),
    (4, "holder_key", Operand::Key),
    (5, "mapped", Operand::Key),
];
const VALUE_BY_ID: i32 = 6;
const VALUE_BY_KEY: i32 = 7;
const GET: i32 = 8;
const HOLDER_VALUE: i32 = 9;
const GET_KEY: i32 = 10;
const GET_RESOURCE_KEY: i32 = 11;
/// `RegistryPins`'s `String` kind.
const TEXT: i32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Operand {
    Id,
    Key,
    Text,
}

fn invoke(owner: &str, name: &str, descriptor: &str, args: &[Value]) -> Value {
    with(|s| {
        s.backend
            .host()
            .invoke(&member(owner, name, descriptor), args)
    })
    .unwrap()
}

fn text(value: &str) -> Value {
    Value::Ref(Some(value.into()))
}

fn identifier(path: &str) -> Value {
    let descriptor = format!("(Ljava/lang/String;Ljava/lang/String;){L_ID}");
    let args = [text("demo"), text(path)];
    invoke(IDENTIFIER, "fromNamespaceAndPath", &descriptor, &args)
}

// The standalone fixture uses local route numbers. A pinned session must dispatch
// through the declarations from the same facts as its real shims.
fn route_id(index: i32) -> i32 {
    with(|s| {
        if !s.pinned_fabric_surface() {
            return index;
        }
        let row = &routes()[index as usize].member;
        s.routes
            .declared(&row.owner, &row.name, &row.descriptor)
            .unwrap_or_else(|| panic!("missing declared route {row:?}"))
    })
}

fn call<'l>(
    env: &mut JNIEnv<'l>,
    route: i32,
    receiver: &JObject,
    args: &[&JObject],
) -> Result<JObject<'l>, String> {
    let array = env
        .new_object_array(args.len() as i32, "java/lang/Object", JObject::null())
        .unwrap();
    for (i, arg) in args.iter().enumerate() {
        env.set_object_array_element(&array, i as i32, arg).unwrap();
    }
    env.call_static_method(
        "decaf/rt/Bridge",
        "call",
        "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
        &[
            JValue::Int(route_id(route)),
            JValue::Object(receiver),
            JValue::Object(&array),
        ],
    )
    .and_then(|v| v.l())
    .map_err(|_| crate::java_error(env))
}

/// `RegistryPins.register`: one new object, which nothing in Java keeps afterwards.
#[allow(clippy::too_many_arguments)]
fn register(
    env: &mut JNIEnv,
    route: i32,
    lanes: bool,
    registry: &JObject,
    key: &JObject,
    kind: i32,
    times: i32,
) -> Result<i32, String> {
    let null = JObject::null();
    // `MappedRegistry#register(key, value, info)`. The host reads a `RegistrationInfo` as text.
    let info = env.new_string("registration/stable").unwrap();
    let (receiver, first, other, slot): (&JObject, &JObject, &JObject, i32) = if route == 5 {
        (registry, key, &info, 1)
    } else {
        (&null, registry, key, 2)
    };
    let object = "Ljava/lang/Object;";
    env.call_static_method(
        FIXTURE,
        "register",
        format!("(IZ{object}{object}{object}III)I"),
        &[
            JValue::Int(route_id(route)),
            JValue::Bool(lanes.into()),
            JValue::Object(receiver),
            JValue::Object(first),
            JValue::Object(other),
            JValue::Int(slot),
            JValue::Int(kind),
            JValue::Int(times),
        ],
    )
    .and_then(|v| v.i())
    .map_err(|_| crate::java_error(env))
}

/// Whether `object` is the very one registered as `number`.
fn is(env: &mut JNIEnv, number: i32, object: &JObject) -> bool {
    env.call_static_method(
        FIXTURE,
        "is",
        "(ILjava/lang/Object;)Z",
        &[JValue::Int(number), JValue::Object(object)],
    )
    .and_then(|v| v.z())
    .unwrap()
}

fn collected(env: &mut JNIEnv, number: i32) -> bool {
    env.call_static_method(FIXTURE, "collected", "(I)Z", &[JValue::Int(number)])
        .and_then(|v| v.z())
        .unwrap()
}

fn collect(env: &mut JNIEnv) {
    env.call_static_method(FIXTURE, "collect", "()V", &[])
        .unwrap_or_else(|_| panic!("{}", crate::java_error(env)));
}

/// Hold `object` weakly in Java, by number.
fn remember(env: &mut JNIEnv, object: &JObject) -> i32 {
    env.call_static_method(
        FIXTURE,
        "remember",
        "(Ljava/lang/Object;)I",
        &[JValue::Object(object)],
    )
    .and_then(|v| v.i())
    .unwrap()
}

fn pins() -> usize {
    with(|s| s.session_pins.len())
}

/// The registry's values in walk order, each encoded as Java gets it from the iterator.
fn walk<'l>(env: &mut JNIEnv<'l>, registry: &Value) -> Vec<Result<JObject<'l>, String>> {
    let step = |receiver: &Value, owner: &str, name: &str, descriptor: &str| {
        with(|s| {
            s.backend
                .host()
                .invoke_instance(&member(owner, name, descriptor), receiver, &[])
        })
        .unwrap()
    };
    let iterator = step(registry, MAPPED, "iterator", "()Ljava/util/Iterator;");
    let mut out = Vec::new();
    while step(&iterator, "java/util/Iterator", "hasNext", "()Z") == Value::Int(1) {
        let next = step(
            &iterator,
            "java/util/Iterator",
            "next",
            "()Ljava/lang/Object;",
        );
        let object = java_for_or_why(env, next, "Ljava/lang/Object;")
            .map(|object| env.new_local_ref(object.as_obj()).unwrap());
        out.push(object);
    }
    out
}

#[test]
fn a_registry_keeps_what_was_registered_across_a_collection() {
    run_fixture(
        "a_registry_keeps_what_was_registered_across_a_collection",
        None,
    );
}

#[test]
#[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
fn registered_keys_survive_collection_on_the_pinned_surface() {
    let dir = std::env::var_os("DECAF_MODMETA_SHIMS").unwrap();
    run_fixture(
        "registered_keys_survive_collection_on_the_pinned_surface",
        Some(Path::new(&dir)),
    );
}

fn run_fixture(test: &str, shims: Option<&Path>) {
    if std::env::var_os("DECAF_REGISTRY_PIN_CHILD").is_none() {
        let name = format!("bridge::registry_pin_tests::{test}");
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--include-ignored", "--nocapture"])
            .env("DECAF_REGISTRY_PIN_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = tempfile::tempdir().unwrap();
    let (src, classes) = (out.path().join("src"), out.path().join("classes"));
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    sources.push(crate_dir.join("src/bridge/fixtures/decaf/rt/RegistryPins.java"));
    if shims.is_none() {
        // Stand-ins with the shapes the bridge checks; no body of theirs runs.
        let holder = "package net.minecraft.core; public interface Holder<T> {\n";
        let reference = "public static class Reference<T> implements Holder<T> {} }\n";
        let mapped = "package net.minecraft.core; public class MappedRegistry<T> implements Registry<T> {\n\
        public java.util.Iterator<T> iterator() { throw new AssertionError(); } }\n";
        for (name, body) in [
            (
                REGISTRY,
                "package net.minecraft.core; public interface Registry<T> extends Iterable<T> {}\n",
            ),
            (MAPPED, mapped),
            ("net/minecraft/core/Holder", &format!("{holder}{reference}")),
            (
                IDENTIFIER,
                "package net.minecraft.resources; public final class Identifier {}\n",
            ),
            (
                RESOURCE_KEY,
                "package net.minecraft.resources; public class ResourceKey<T> {}\n",
            ),
        ] {
            let path = src.join(format!("{name}.java"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, body).unwrap();
            sources.push(path);
        }
    }
    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-d"])
        .arg(&classes)
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );

    use decaf_hotspot::vm::{Vm, VmConfig};
    let mut cp = vec![classes];
    if let Some(dir) = shims {
        cp.push(dir.join("shims.jar"));
        cp.extend(std::env::split_paths(
            &std::env::var_os("DECAF_SCAN_LIBS_CP").unwrap(),
        ));
    }
    let mut config =
        VmConfig::from_env(&std::env::join_paths(cp).unwrap().to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference the test makes is released before detaching.
    let mut env = unsafe { attachment.raw_env() };
    // The reads below hand out local references, which would hold the values past the session.
    env.push_local_frame(4096).unwrap();
    let result = super::scope(&mut env, |env| -> Result<Vec<i32>, String> {
        crate::sandbox::register(env)?;
        let state = if let Some(dir) = shims {
            let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
            State::try_new(StdHost::with_counted_history(), facts)?
        } else {
            let mut facts = Facts::default();
            for name in [
                REGISTRY,
                MAPPED,
                "net/minecraft/core/Holder",
                REFERENCE,
                IDENTIFIER,
                RESOURCE_KEY,
            ] {
                facts.insert_class(name, Shim::default());
            }
            State::try_new(StdHost::with_counted_history(), facts)?.with_routes(routes())?
        };
        assert_eq!(state.pinned_fabric_surface(), shims.is_some());
        let _session = install(state);
        with(|s| s.backend.host().set_root_registry_open(true));

        let static_registry = |name: &str| {
            with(|s| {
                let field = member(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    name,
                    L_REGISTRY,
                );
                s.backend.static_field(&field)
            })
            .unwrap()
        };
        let create_key = format!("({L_KEY}{L_ID}){L_KEY}");
        let registry_key = |path: &str| {
            let descriptor = format!("({L_ID}){L_KEY}");
            invoke(
                RESOURCE_KEY,
                "createRegistryKey",
                &descriptor,
                &[identifier(path)],
            )
        };
        // `FabricRegistryBuilder.create(key).buildAndRegister()`.
        let own_key = registry_key("own");
        let builder = invoke(
            BUILDER,
            "create",
            &format!("({L_KEY})L{BUILDER};"),
            std::slice::from_ref(&own_key),
        );
        let own = with(|s| {
            let build = member(
                BUILDER,
                "buildAndRegister",
                "()Lnet/minecraft/core/WritableRegistry;",
            );
            s.backend.host().invoke_instance(&build, &builder, &[])
        })
        .unwrap();
        let Value::Host(handle) = &own else {
            panic!("{own:?}")
        };
        assert_eq!(handle.kind(), HostKind::Registry);
        let structure_key = with(|s| {
            let field = member(
                "net/minecraft/core/registries/Registries",
                "STRUCTURE_TYPE",
                L_KEY,
            );
            s.backend.host().get_static(&field)
        })
        .unwrap();
        // A registry no root holds: the host cannot say how long it lives.
        let loose = format!("{}demo:loose", &handle.key()[..1]);
        let loose = Value::Host(HostRef::new(HostKind::Registry, loose));

        let mut rows = Vec::new();
        let mut twins = Vec::new();
        // The second write of one key and value is what `MappedRegistry.register` rejects
        // (`IllegalStateException: Adding duplicate key`): it is counted, never answered.
        let mut doubled = 0;
        for (registry, parent, tag) in [
            (&own, &own_key, "own"),
            (&static_registry("STRUCTURE_TYPE"), &structure_key, "static"),
        ] {
            let object = java_for_or_why(env, registry.clone(), L_REGISTRY)?;
            for (route, name, takes) in WRITES {
                for (kind, what) in KINDS {
                    for lanes in [false, true] {
                        if kind == TEXT {
                            continue;
                        }
                        // Only the registry and the pins may hold what is made for this row.
                        env.push_local_frame(64).unwrap();
                        let path = format!("{tag}/{name}/{what}/{lanes}");
                        let id = identifier(&path);
                        let args = [parent.clone(), id.clone()];
                        let key = invoke(RESOURCE_KEY, "create", &create_key, &args);
                        let id = java_for_or_why(env, id, L_ID)?;
                        let key = java_for_or_why(env, key, L_KEY)?;
                        let string = env.new_string(format!("demo:{path}")).unwrap();
                        let operand: &JObject = match takes {
                            Operand::Id => id.as_obj(),
                            Operand::Key => key.as_obj(),
                            Operand::Text => &string,
                        };
                        // A registration made twice is held once.
                        let before = pins();
                        let twice = if route < 2 { 2 } else { 1 };
                        doubled += twice - 1;
                        let number =
                            register(env, route, lanes, object.as_obj(), operand, kind, twice)
                                .map_err(|why| format!("{path}: {why}"))?;
                        // The pinned surface also roots the key and its locations.
                        if shims.is_none() {
                            assert!(pins() <= before + 1 + usize::from(route > 2), "{path}");
                        }
                        // The key object the registration was given. A `String` route has none.
                        // Custom route tables deliberately disable registered key retention.
                        let passed = match takes {
                            _ if shims.is_none() => None,
                            Operand::Id => Some(remember(env, id.as_obj())),
                            Operand::Key => Some(remember(env, key.as_obj())),
                            Operand::Text => None,
                        };
                        // An equal `Identifier` that is another object crosses afterwards, and
                        // stays alive. It must not take the registered one's place.
                        if takes == Operand::Id {
                            let twin = java_for_or_why(env, identifier(&path), L_ID)?;
                            assert!(!env.is_same_object(&twin, &id).unwrap(), "{path}");
                            let found = call(env, VALUE_BY_ID, object.as_obj(), &[twin.as_obj()])?;
                            assert!(is(env, number, &found), "{path}");
                            twins.push(twin);
                        }
                        let id_text = identifier(&path);
                        let args = [parent.clone(), id_text.clone()];
                        let key_value = invoke(RESOURCE_KEY, "create", &create_key, &args);
                        drop((id, key, string));
                        // SAFETY: the frame's references are not used again. What is read
                        // after it is made anew or held weakly.
                        unsafe { env.pop_local_frame(&JObject::null()) }.unwrap();
                        rows.push((
                            path,
                            number,
                            object.clone(),
                            id_text,
                            key_value,
                            takes,
                            passed,
                        ));
                    }
                }
            }
        }
        assert_eq!(with(|s| s.unknown_count()), doubled as usize);

        // Equal and distinct `String`s, by every write and both transports: refused before the
        // host records them, counted nowhere, pinned nowhere.
        let mut texts = Vec::new();
        let before = pins();
        let written = with(|s| s.backend.host().registrations().len());
        let own_object = java_for_or_why(env, own.clone(), L_REGISTRY)?;
        for (route, name, takes) in WRITES {
            for lanes in [false, true] {
                let path = format!("own/{name}/text/{lanes}");
                let id = identifier(&path);
                let args = [own_key.clone(), id.clone()];
                let key = invoke(RESOURCE_KEY, "create", &create_key, &args);
                let id = java_for_or_why(env, id, L_ID)?;
                let key = java_for_or_why(env, key, L_KEY)?;
                let string = env.new_string(format!("demo:{path}")).unwrap();
                let operand: &JObject = match takes {
                    Operand::Id => id.as_obj(),
                    Operand::Key => key.as_obj(),
                    Operand::Text => &string,
                };
                for _ in 0..2 {
                    let refused = with(|s| s.refusals.len());
                    let registry = own_object.as_obj();
                    let why =
                        register(env, route, lanes, registry, operand, TEXT, 1).expect_err(&path);
                    assert!(why.contains("String registry value"), "{path}: {why}");
                    assert_eq!(with(|s| s.refusals.len()), refused + 1, "{path}");
                    texts.push(
                        env.call_static_method(FIXTURE, "last", "()I", &[])
                            .and_then(|v| v.i())
                            .unwrap(),
                    );
                }
            }
        }
        assert_eq!(pins(), before);
        assert_eq!(with(|s| s.unknown_count()), doubled as usize);
        assert_eq!(with(|s| s.backend.host().registrations().len()), written);

        // Nothing is held for a registration that was counted, or for a registry that may end.
        let null = JObject::null();
        let id = java_for_or_why(env, identifier("dropped"), L_ID)?;
        let object = java_for_or_why(env, loose, L_REGISTRY)?;
        let root = java_for_or_why(env, static_registry("REGISTRY"), L_REGISTRY)?;
        let before = pins();
        let mut dropped = Vec::new();
        for (kind, _) in KINDS {
            for lanes in [false, true] {
                for registry in [&object, &root] {
                    let registry = registry.as_obj();
                    dropped.push(register(env, 0, lanes, registry, id.as_obj(), kind, 1)?);
                }
            }
        }
        let _ = call(env, 0, &null, &[own_object.as_obj(), id.as_obj(), &null]);
        assert_eq!(pins(), before);
        // Counted: the doubled writes; the writes into a registry that may end; the `null`
        // value; and each write of the one key after the first that the other registry took
        // (`Adding duplicate key`, which `MappedRegistry.register` throws).
        let kept = dropped.len() / 2;
        assert_eq!(
            with(|s| s.unknown_count()),
            doubled as usize + kept + 1 + (kept - 1)
        );

        collect(env);
        let mut lost = Vec::new();
        for (path, number, registry, id, key, takes, passed) in &rows {
            let registry = registry.as_obj();
            let id = java_for_or_why(env, id.clone(), L_ID)?;
            let key = java_for_or_why(env, key.clone(), L_KEY)?;
            if let Some(passed) = *passed {
                let found = call(env, VALUE_BY_ID, registry, &[id.as_obj()]);
                let answer = found.and_then(|value| {
                    if *takes == Operand::Id {
                        return call(env, GET_KEY, registry, &[&value]);
                    }
                    let optional = call(env, GET_RESOURCE_KEY, registry, &[&value])?;
                    env.call_method(&optional, "get", "()Ljava/lang/Object;", &[])
                        .and_then(|v| v.l())
                        .map_err(|_| crate::java_error(env))
                });
                match answer {
                    Ok(answer) if is(env, passed, &answer) => {}
                    Ok(_) => lost.push(format!("{path} key read: another object")),
                    Err(why) => lost.push(format!("{path} key read: {why}")),
                }
            }
            for (read, route, operand) in [
                ("getValue(id)", VALUE_BY_ID, &id),
                ("getValue(key)", VALUE_BY_KEY, &key),
            ] {
                match call(env, route, registry, &[operand.as_obj()]) {
                    Ok(value) if is(env, *number, &value) => {}
                    Ok(_) => lost.push(format!("{path} {read}: another object")),
                    Err(why) => lost.push(format!("{path} {read}: {why}")),
                }
            }
            let held = call(env, GET, registry, &[id.as_obj()]).and_then(|found| {
                let holder = env
                    .call_method(&found, "get", "()Ljava/lang/Object;", &[])
                    .and_then(|v| v.l())
                    .map_err(|_| crate::java_error(env))?;
                call(env, HOLDER_VALUE, &holder, &[])
            });
            match held {
                Ok(value) if is(env, *number, &value) => {}
                Ok(_) => lost.push(format!("{path} get(id).value(): another object")),
                Err(why) => lost.push(format!("{path} get(id).value(): {why}")),
            }
        }
        // The registry's own order. The second write of a value the host answered twice is a
        // second row, so each row is looked for from where the last one was found.
        let walked = walk(env, &own);
        let mut at = walked.iter();
        for (path, number, ..) in rows.iter().filter(|row| row.0.starts_with("own/")) {
            if !at.any(|value| matches!(value, Ok(value) if is(env, *number, value))) {
                lost.push(format!("{path} walk"));
                at = walked.iter();
            }
        }
        assert!(lost.is_empty(), "{} lost:\n{}", lost.len(), lost.join("\n"));
        for number in texts {
            assert!(collected(env, number), "refused String {number} is held");
        }
        drop(twins);
        for number in dropped {
            assert!(collected(env, number), "{number} is held");
        }
        Ok(rows.into_iter().map(|row| row.1).collect())
    });
    // SAFETY: nothing made in the frame is used after it.
    unsafe { env.pop_local_frame(&JObject::null()) }.unwrap();
    // The session let go of every one.
    let numbers = result.unwrap();
    assert!(!numbers.is_empty());
    collect(&mut env);
    for number in numbers {
        assert!(collected(&mut env, number), "{number} outlived the session");
    }
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
}
