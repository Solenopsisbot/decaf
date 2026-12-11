//! A `GameRules` field read on HotSpot (gamemodels r21). 26.3's `GameRule` is `final`, so no
//! carrier can subclass it, and before r21 every rule a mod read (`GameRules.KEEP_INVENTORY`
//! and the rest, 150 reads in 50 ticks of greedy-188) failed to encode with "no shim class".
//! The host now names a rule's exact class (`game_object::exact_registry_class`), and
//! `GameRule` is on the audited exact-shim allow-list (`EXACT_SHIM_IDENTITY_OBJECT`), so a
//! rule is one bare-allocated `GameRule` shim. Every rule is a `GameRules` static final, so
//! the object is pinned for the session: it is the same object, with the same identity hash
//! (`GameRule` keeps `Object`'s `equals` and `hashCode`), on every read.
//!
//! A real JVM, one per process, so the test runs itself in a child process.

use super::{Facts, State, install, retrying, with};
use crate::facts::Shim;
use horizon_native_java::{MethodRef, StdHost, Value};
use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use std::path::{Path, PathBuf};
use std::process::Command;

const RULE_CLASS: &str = "net/minecraft/world/level/gamerules/GameRule";
const RULE: &str = "Lnet/minecraft/world/level/gamerules/GameRule;";

fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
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

/// What the host answers for a mod's `GameRules.<field>` read, as the bridge's own
/// `getstatic` upcall asks it.
fn rule_field(field: &str) -> Value {
    let r = MethodRef {
        owner: "net/minecraft/world/level/gamerules/GameRules".into(),
        name: field.into(),
        descriptor: RULE.into(),
    };
    with(|s| s.backend.static_field(&r)).unwrap_or_else(|e| panic!("GameRules.{field}: {e:?}"))
}

/// One read of `GameRules.<field>` handed to Java: the object, its class's name, its own
/// identity hash and `hashCode()`, and whether the bridge pinned it for the session.
struct Read<'l> {
    object: JObject<'l>,
    class: String,
    identity: i32,
    hash: i32,
    pinned: bool,
}

fn read<'l>(env: &mut JNIEnv<'l>, field: &str) -> Read<'l> {
    let value = rule_field(field);
    // `retrying` lets the shim's class initializer run, as every native's encode does.
    let encoded = retrying(env, |s, env| s.encode_value(env, value.clone(), RULE));
    assert!(
        encoded.is_ok(),
        "GameRules.{field} did not cross to Java: {encoded:?}"
    );
    let object = encoded.unwrap();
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
    let hash = env
        .call_method(&object, "hashCode", "()I", &[])
        .and_then(|v| v.i())
        .unwrap_or_else(|_| panic!("hashCode threw: {}", crate::java_error(env)));
    let pinned = with(|s| {
        s.handles
            .id(&value)
            .is_some_and(|id| s.session_pins.contains_key(&id))
    });
    Read {
        object,
        class: class_name,
        identity,
        hash,
        pinned,
    }
}

#[test]
fn a_game_rule_crosses_as_one_pinned_game_rule_object() {
    if std::env::var_os("DECAF_GAME_RULE_CHILD").is_none() {
        let name = "bridge::game_rule_tests::a_game_rule_crosses_as_one_pinned_game_rule_object";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_GAME_RULE_CHILD", "1")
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
    let out = crate_dir.join(format!("../../scratch/game-rule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    // The shim's shape that matters here: `final`, and `Object`'s `equals`/`hashCode`.
    sources.push(write_java(
        &src,
        "net/minecraft/world/level/gamerules/GameRule.java",
        "package net.minecraft.world.level.gamerules;\npublic final class GameRule<T> { private GameRule() {} }\n",
    ));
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
        facts.insert_class(RULE_CLASS, Shim::default());
        let state = State::try_new(StdHost::with_counted_history(), facts)?;
        let session = install(state);

        let first = read(env, "KEEP_INVENTORY");
        assert_eq!(first.class, "net.minecraft.world.level.gamerules.GameRule");
        assert!(first.pinned, "GameRules.KEEP_INVENTORY: not pinned");
        assert_eq!(first.hash, first.identity, "not Object's identity hash");
        let first_identity = first.identity;
        env.delete_local_ref(first.object).unwrap();
        // The test holds the object nowhere: the pin keeps it, so a later read is the same
        // object, as a static final is.
        for _ in 0..3 {
            env.call_static_method("java/lang/System", "gc", "()V", &[])
                .unwrap();
        }
        let again = read(env, "KEEP_INVENTORY");
        assert_eq!(
            again.identity, first_identity,
            "a new object after a collection"
        );
        // Another rule is another object, and `equals` (`Object`'s) tells them apart.
        let other = read(env, "PVP");
        assert_eq!(other.class, "net.minecraft.world.level.gamerules.GameRule");
        assert!(other.pinned, "GameRules.PVP: not pinned");
        let same = env
            .call_method(
                &again.object,
                "equals",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(&other.object)],
            )
            .and_then(|v| v.z())
            .unwrap();
        assert!(!same, "KEEP_INVENTORY equals PVP");
        env.delete_local_ref(again.object).unwrap();
        env.delete_local_ref(other.object).unwrap();
        drop(session);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
    result.unwrap();
}
