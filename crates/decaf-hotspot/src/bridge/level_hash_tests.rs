//! `ServerLevel#hashCode` on HotSpot (gamemodels r21): `ServerLevel` keeps `Object.hashCode`
//! (26.3), an identity hash. A dedicated server's three vanilla levels are one object each for
//! the whole run, so the bridge answers their `hashCode` with the identity hash of the one
//! Java object standing for each, pinned for the session (`State::level_identity_hash`). Every
//! other level stays counted: a mod's dimension (made and removed at run time), a client's
//! integrated server (new levels for every world it opens) and a call outside a firing.
//!
//! A real JVM: the carrier's `hashCode()` runs `Bridge.hostHashCode`, the path a mod's
//! `HashMap<ServerLevel, …>` takes. One HotSpot VM per process, so the test runs itself in a
//! child process.

use super::{Facts, State, install, retrying, with};
use crate::facts::Shim;
use horizon_native_java::StdHost;
use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
use jni::JNIEnv;
use jni::objects::JValue;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

const LEVEL: &str = "Lnet/minecraft/server/level/ServerLevel;";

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

/// A firing of a level tick on a dedicated server or a client's integrated one.
fn firing(dedicated: bool) -> EventFiring {
    EventFiring::new(
        GameEvent::LevelTickStart,
        Arc::new(EventFacade {
            dedicated,
            ..EventFacade::default()
        }),
        EventContext::default(),
    )
}

/// What one `level.hashCode()` from Java did: its answer, the calls the host counted, the
/// object's own identity hash, and whether the bridge pinned the object for the session.
struct Hashed {
    hash: i32,
    counted: usize,
    identity: i32,
    pinned: bool,
}

fn hash_once(env: &mut JNIEnv, dimension: &str, dedicated: Option<bool>) -> Hashed {
    let value = StdHost::server_level_handle(dimension);
    with(|s| {
        s.backend
            .host()
            .set_game_event_firing(dedicated.map(firing))
    });
    // `retrying` lets the carrier's class initializer run, as every native's encode does.
    let object = retrying(env, |s, env| s.encode_value(env, value.clone(), LEVEL))
        .unwrap_or_else(|e| panic!("a level object: {e:?}"));
    let before = with(|s| s.backend.host().unknown_host_call_count());
    let hash = env
        .call_method(&object, "hashCode", "()I", &[])
        .and_then(|v| v.i())
        .unwrap_or_else(|_| panic!("hashCode threw: {}", crate::java_error(env)));
    let counted = with(|s| s.backend.host().unknown_host_call_count()) - before;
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
    with(|s| s.backend.host().set_game_event_firing(None));
    Hashed {
        hash,
        counted,
        identity,
        pinned,
    }
}

/// Java's garbage collected, so an object nothing holds would be gone.
fn collect(env: &mut JNIEnv) {
    for _ in 0..3 {
        env.call_static_method("java/lang/System", "gc", "()V", &[])
            .unwrap();
    }
}

#[test]
fn a_dedicated_servers_vanilla_level_hashes_by_its_pinned_objects_identity() {
    if std::env::var_os("DECAF_LEVEL_HASH_CHILD").is_none() {
        let name = "bridge::level_hash_tests::\
                    a_dedicated_servers_vanilla_level_hashes_by_its_pinned_objects_identity";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_LEVEL_HASH_CHILD", "1")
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
    let out = crate_dir.join(format!("../../scratch/level-hash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    // The shims a level's carrier extends (`ServerLevel` keeps `Object`'s identity methods).
    sources.push(write_java(
        &src,
        "net/minecraft/world/level/Level.java",
        "package net.minecraft.world.level;\npublic abstract class Level {\n    public abstract long getGameTime();\n}\n",
    ));
    sources.push(write_java(
        &src,
        "net/minecraft/server/level/ServerLevel.java",
        "package net.minecraft.server.level;\npublic class ServerLevel extends net.minecraft.world.level.Level {\n    public long getGameTime() { return 0; }\n}\n",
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
        for name in [
            "net/minecraft/world/level/Level",
            "net/minecraft/server/level/ServerLevel",
        ] {
            facts.insert_class(name, Shim::default());
        }
        let state = State::try_new(StdHost::with_counted_history(), facts)?;
        let session = install(state);

        // Pinned when it crosses, before any `hashCode()` (r21 review F6.3): a mod that takes
        // `System.identityHashCode(level)` and drops the level sees the same object, with the
        // same hash, after a collection.
        let crossed = |env: &mut JNIEnv| -> (i32, bool) {
            let value = StdHost::server_level_handle("minecraft:overworld");
            with(|s| s.backend.host().set_game_event_firing(Some(firing(true))));
            let object = retrying(env, |s, env| s.encode_value(env, value.clone(), LEVEL))
                .unwrap_or_else(|e| panic!("a level object: {e:?}"));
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
            with(|s| s.backend.host().set_game_event_firing(None));
            (identity, pinned)
        };
        let (identity, pinned) = crossed(env);
        assert!(pinned, "the overworld was not pinned when it crossed");
        collect(env);
        assert_eq!(
            crossed(env).0,
            identity,
            "the overworld is a new object after a collection"
        );

        // A dedicated server's vanilla levels: the object's own identity hash, nothing
        // counted, the object pinned; and the same hash after a collection, though the
        // test held the object nowhere.
        for dimension in [
            "minecraft:overworld",
            "minecraft:the_nether",
            "minecraft:the_end",
        ] {
            let first = hash_once(env, dimension, Some(true));
            assert_eq!(first.counted, 0, "{dimension}: counted");
            assert_eq!(
                first.hash, first.identity,
                "{dimension}: not the identity hash"
            );
            assert!(first.pinned, "{dimension}: not pinned for the session");
            collect(env);
            let again = hash_once(env, dimension, Some(true));
            assert_eq!(again.counted, 0, "{dimension}: counted the second time");
            assert_eq!(again.hash, first.hash, "{dimension}: the hash changed");
            assert_eq!(again.identity, first.identity, "{dimension}: a new object");
        }

        // Everything else is counted, and nothing pinned for it.
        for (dimension, dedicated, why) in [
            ("demo:mining", Some(true), "a mod's dimension"),
            ("minecraft:overworld", Some(false), "an integrated server"),
            ("minecraft:the_end", None, "outside a firing"),
        ] {
            let hashed = hash_once(env, dimension, dedicated);
            assert_eq!(hashed.counted, 1, "{why}: not counted");
            if dimension == "demo:mining" {
                assert!(!hashed.pinned, "{why}: pinned");
            }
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
