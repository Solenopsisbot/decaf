//! `BuiltInRegistries.*` on HotSpot (gamemodels r21). The host knows each vanilla registry's
//! exact class: `DefaultedMappedRegistry` for the 10 defaulted ones, `MappedRegistry` for the
//! rest. But neither class was on the exact-shim allow-list, because both inherit the JDK's
//! `Iterable#forEach` and `#spliterator` defaults. So every registry read was counted, and
//! every `Registry.register(BuiltInRegistries.X, id, value)` was counted with it (91 in
//! greedy-188, plus the reads: SOUND_EVENT 47, PARTICLE_TYPE 12, BLOCK 10, ITEM 9...).
//!
//! The real classes inherit the very same two defaults (`REAL_INHERITED_DEFAULTS`), so the
//! registries are on the list now. A registry crosses as its exact class, pinned for the
//! session (a `BuiltInRegistries` field is a static final), and is the same object on every
//! read. A registry whose class the host does not know still stays counted.
//!
//! A real JVM, one per process, so the test runs itself in a child process.

use super::{Facts, State, install, retrying, with};
use crate::facts::Shim;
use horizon_native_java::{MethodRef, StdHost, Value};
use jni::JNIEnv;
use jni::objects::{JString, JValue};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.ends_with("mixin/impl") || path.ends_with("logging/impl") {
                continue;
            }
            java_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "java") {
            out.push(path);
        }
    }
}

fn write_java(base: &Path, rel: &str, content: &str) -> PathBuf {
    let path = base.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, content).unwrap();
    path
}

/// What the host answers for `BuiltInRegistries.<field>` (declared `descriptor`).
fn registry_field(field: &str, descriptor: &str) -> Value {
    let r = MethodRef {
        owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
        name: field.into(),
        descriptor: descriptor.into(),
    };
    with(|s| s.backend.static_field(&r))
        .unwrap_or_else(|e| panic!("BuiltInRegistries.{field}: {e:?}"))
}

/// One read handed to Java: the object's class name and identity hash, whether the bridge
/// pinned it, and how many calls the host counted.
struct Read {
    class: String,
    identity: i32,
    pinned: bool,
    counted: usize,
}

fn read(env: &mut JNIEnv, field: &str, descriptor: &str) -> Read {
    let before = with(|s| s.backend.host().unknown_host_call_count());
    let value = registry_field(field, descriptor);
    let encoded = retrying(env, |s, env| s.encode_value(env, value.clone(), descriptor));
    assert!(
        encoded.is_ok(),
        "BuiltInRegistries.{field} did not cross to Java: {encoded:?}"
    );
    let object = encoded.unwrap();
    let counted = with(|s| s.backend.host().unknown_host_call_count()) - before;
    let class = env.get_object_class(&object).unwrap();
    let name = env
        .call_method(&class, "getName", "()Ljava/lang/String;", &[])
        .and_then(|v| v.l())
        .unwrap();
    let class_name: String = env.get_string(&JString::from(name)).unwrap().into();
    let identity = env
        .call_static_method(
            "java/lang/System",
            "identityHashCode",
            "(Ljava/lang/Object;)I",
            &[JValue::Object(&object)],
        )
        .and_then(|v| v.i())
        .unwrap();
    let pinned = with(|s| {
        s.handles
            .id(&value)
            .is_some_and(|id| s.session_pins.contains_key(&id))
    });
    env.delete_local_ref(object).unwrap();
    Read {
        class: class_name,
        identity,
        pinned,
        counted,
    }
}

const REGISTRY: &str = "Lnet/minecraft/core/Registry;";
const DEFAULTED: &str = "Lnet/minecraft/core/DefaultedRegistry;";

#[test]
fn a_built_in_registry_crosses_as_its_exact_pinned_class() {
    if std::env::var_os("DECAF_REGISTRY_CHILD").is_none() {
        let name = "bridge::registry_tests::a_built_in_registry_crosses_as_its_exact_pinned_class";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_REGISTRY_CHILD", "1")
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
    let out = crate_dir.join(format!("../../scratch/registry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    // The shapes that matter: the two classes, their `Iterable` (through `Registry`), and
    // `Object`'s `equals`/`hashCode`.
    for (rel, body) in [
        (
            "net/minecraft/core/Registry.java",
            "package net.minecraft.core;\npublic interface Registry<T> extends Iterable<T> { }\n",
        ),
        (
            "net/minecraft/core/DefaultedRegistry.java",
            "package net.minecraft.core;\npublic interface DefaultedRegistry<T> extends Registry<T> { }\n",
        ),
        (
            "net/minecraft/core/MappedRegistry.java",
            "package net.minecraft.core;\npublic class MappedRegistry<T> implements Registry<T> { public java.util.Iterator<T> iterator() { throw new UnsupportedOperationException(); } }\n",
        ),
        (
            "net/minecraft/core/DefaultedMappedRegistry.java",
            "package net.minecraft.core;\npublic class DefaultedMappedRegistry<T> extends MappedRegistry<T> implements DefaultedRegistry<T> { }\n",
        ),
    ] {
        sources.push(write_java(&src, rel, body));
    }
    let javac = Command::new("javac")
        .args(["--release", "25", "-d"])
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
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference the test makes is released before detaching.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        let mut facts = Facts::default();
        for name in [
            "net/minecraft/core/Registry",
            "net/minecraft/core/DefaultedRegistry",
            "net/minecraft/core/MappedRegistry",
            "net/minecraft/core/DefaultedMappedRegistry",
        ] {
            facts.insert_class(name, Shim::default());
        }
        let state = State::try_new(StdHost::with_counted_history(), facts)?;
        let session = install(state);

        for (field, descriptor, class) in [
            (
                "ITEM",
                DEFAULTED,
                "net.minecraft.core.DefaultedMappedRegistry",
            ),
            ("SOUND_EVENT", REGISTRY, "net.minecraft.core.MappedRegistry"),
            ("REGISTRY", REGISTRY, "net.minecraft.core.MappedRegistry"),
        ] {
            let first = read(env, field, descriptor);
            assert_eq!(first.class, class, "{field}");
            assert_eq!(first.counted, 0, "{field}: counted");
            assert!(first.pinned, "{field}: not pinned for the session");
            // The test holds the object nowhere: the pin keeps it, as the static final does.
            for _ in 0..3 {
                env.call_static_method("java/lang/System", "gc", "()V", &[])
                    .unwrap();
            }
            let again = read(env, field, descriptor);
            assert_eq!(again.identity, first.identity, "{field}: a new object");
            assert_eq!(again.counted, 0, "{field}: counted the second time");
        }
        drop(session);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
    result.unwrap();
}

/// A counted numeric answer makes subsequent, unproven stack sizes unknown. Export
/// must count the missing item settings, but register still returns its argument.
#[test]
fn keyed_registration_keeps_identity_and_counts_unknown_settings() {
    use super::{RouteKind, RouteSpec};
    use horizon_native_java::{Host, HostKind, HostRef};

    const PROPS: &str = "net/minecraft/world/item/Item$Properties";
    let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    const REGISTER: &str = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;";
    const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";
    let mut state = State::new(StdHost::with_counted_history(), Facts::default())
        .with_routes([RouteSpec {
            kind: RouteKind::Static,
            member: member("net/minecraft/core/Registry", "register", REGISTER),
        }])
        .unwrap();
    state.ensure_models_bound().unwrap();
    let route = std::sync::Arc::clone(state.route(0).unwrap());
    let item = state.java_object("demo/Item").unwrap();
    let props = state.java_object(PROPS).unwrap();
    let host = state.host();
    let registry = host
        .get_static(&member(
            "net/minecraft/core/registries/BuiltInRegistries",
            "ITEM",
            DEFAULTED,
        ))
        .unwrap();
    let items = host
        .get_static(&member(
            "net/minecraft/core/registries/Registries",
            "ITEM",
            "Lnet/minecraft/resources/ResourceKey;",
        ))
        .unwrap();
    let id = Value::Host(HostRef::new(HostKind::Identifier, "demo:test"));
    let key = host
        .invoke(
            &member("net/minecraft/resources/ResourceKey", "create", CREATE),
            &[items, id.clone()],
        )
        .unwrap();
    host.invoke(&member("demo/Gauges", "base", "()I"), &[])
        .unwrap();
    host.invoke_instance(&member(PROPS, "<init>", "()V"), &props, &[])
        .unwrap();
    host.invoke_instance(
        &member(
            PROPS,
            "setId",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/item/Item$Properties;",
        ),
        &props,
        std::slice::from_ref(&key),
    )
    .unwrap();
    host.invoke_instance(
        &member(
            PROPS,
            "stacksTo",
            "(I)Lnet/minecraft/world/item/Item$Properties;",
        ),
        &props,
        &[Value::Int(1)],
    )
    .unwrap();
    host.invoke_instance(
        &member(
            "net/minecraft/world/item/Item",
            "<init>",
            "(Lnet/minecraft/world/item/Item$Properties;)V",
        ),
        &item,
        &[props],
    )
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 1);
    let args = [registry.clone(), key, item.clone()];
    let answer = state.backend.dispatch(&route, None, &args, &[]).unwrap();
    assert_eq!(answer, item);
    let host = state.host();
    assert_eq!(host.registrations().len(), 1);
    let row = &host.registrations()[0];
    assert_eq!(row.id, "demo:test");
    assert!(row.declaration.is_none());
    assert_eq!(host.unknown_host_call_count(), 2);
    assert!(host.unknown_host_calls().contains(&(
        "net/minecraft/core/Registry#register minecraft:item: Item$Properties settings the declaration carries are not known".into(), 1)));
    assert!(!route.returns_registered_object(&answer, &[registry, id, item]));
    let other = state.java_object("demo/Item").unwrap();
    assert!(!route.returns_registered_object(&other, &args));
}

/// 26.3's `WoodType.register` and `BlockSetType.register` return their argument, and the two codec
/// setters of a component builder return the builder. The calls stay counted, and any other
/// counted call still answers its placeholder.
#[test]
fn counted_calls_that_return_an_operand_answer_it() {
    use super::{RouteKind, RouteSpec, placeholder_call, placeholder_value};

    const TYPE: &str = "net/minecraft/core/component/DataComponentType";
    const BUILDER: &str = "net/minecraft/core/component/DataComponentType$Builder";
    const CODEC: &str = "com/mojang/serialization/Codec";
    const STREAM: &str = "net/minecraft/network/codec/StreamCodec";
    let member = |owner: &str, name: &str, descriptor: String| MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor,
    };
    let route = |kind, member| RouteSpec { kind, member };
    let [wood, set] = ["WoodType", "BlockSetType"]
        .map(|name| format!("net/minecraft/world/level/block/state/properties/{name}"));
    let mut state = State::new(StdHost::with_counted_history(), Facts::default())
        .with_routes([
            route(
                RouteKind::Static,
                member(&wood, "register", format!("(L{wood};)L{wood};")),
            ),
            route(
                RouteKind::Static,
                member(&set, "register", format!("(L{set};)L{set};")),
            ),
            route(
                RouteKind::Static,
                member(&wood, "other", format!("(L{wood};)L{wood};")),
            ),
            route(
                RouteKind::Static,
                member(TYPE, "builder", format!("()L{BUILDER};")),
            ),
            route(
                RouteKind::Virtual,
                member(BUILDER, "persistent", format!("(L{CODEC};)L{BUILDER};")),
            ),
            route(
                RouteKind::Virtual,
                member(
                    BUILDER,
                    "networkSynchronized",
                    format!("(L{STREAM};)L{BUILDER};"),
                ),
            ),
        ])
        .unwrap();
    state.ensure_models_bound().unwrap();
    let route = |state: &State, id| std::sync::Arc::clone(state.route(id).unwrap());
    for (id, class, answered) in [(0, &wood, true), (1, &set, true), (2, &wood, false)] {
        let made = state.java_object(class).unwrap();
        let route = route(&state, id);
        let before = state.host().unknown_host_call_count();
        let answer = state
            .backend
            .dispatch(&route, None, std::slice::from_ref(&made), &[])
            .unwrap();
        assert_eq!(answer == made, answered, "{:?}", route.member);
        assert_eq!(placeholder_call(&answer).is_none(), answered);
        assert_eq!(state.host().unknown_host_call_count(), before + 1);
        // The game throws for a null type.
        if let Ok(answer) = state
            .backend
            .dispatch(&route, None, &[Value::Ref(None)], &[])
        {
            assert!(placeholder_call(&answer).is_some());
        }
    }
    let factory = route(&state, 3);
    let builder = state.backend.dispatch(&factory, None, &[], &[]).unwrap();
    for (id, codec) in [(4, CODEC), (5, STREAM)] {
        let setter = route(&state, id);
        let unknown = placeholder_value(&member("demo/Host", "codec", format!("()L{codec};")));
        let before = state.host().unknown_host_call_count();
        let answer = state
            .backend
            .dispatch(&setter, Some(&builder), &[unknown], &[])
            .unwrap();
        assert!(
            placeholder_call(&answer).is_some(),
            "counted codec setter must return a refusing placeholder, not the builder: {answer:?}"
        );
        assert_eq!(state.host().unknown_host_call_count(), before + 1);
    }
}
