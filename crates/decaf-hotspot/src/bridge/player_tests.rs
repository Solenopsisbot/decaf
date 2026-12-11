//! The server's player list and its players on HotSpot (gamemodels r22).
//!
//! Before r22 both crossed as carriers: `game/player-list` as a carrier of the abstract
//! `PlayerList` ("`PlayerList`: no shim class" in the in-game census), and every
//! `game/player/…` as a carrier of `ServerPlayer`, whose `getClass()` was counted.
//!
//! Vanilla 26.3 makes exactly one player list per server (`MinecraftServer.playerList`, set in
//! the constructor): an `IntegratedPlayerList` in a single player game, a `DedicatedPlayerList`
//! on a dedicated server. It makes a new `ServerPlayer` at each login
//! (`PlayerList#placeNewPlayer`) and at each `PlayerList#respawn`, which runs after a death
//! (`KILLED`) and on the End exit that shows the credits (`keepAllPlayerData = true`,
//! `CHANGED_DIMENSION`). A dimension change through a portal or a teleport keeps the object
//! (`ServerPlayer#teleport` returns `this`). The host keys a player by
//! `game/player/<uuid>/<session>.<life>[/<id>]`, and the game's bridge counts the session at
//! login and the life at the clone moment (`FacadePlayer`), so one key is one object.
//!
//! These tests drive the bridge's crossing directly with those keys: what each one crosses
//! as, whether it is the same Java object as before, and which object the bridge holds.
//!
//! A real JVM, one per process, so each test runs itself in a child process.

use super::{Facts, State, install, retrying, with};
use crate::facts::Shim;
use horizon_native_java::{HostKind, HostRef, StdHost, Value};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JString, JValue};
use std::path::{Path, PathBuf};
use std::process::Command;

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

const PLAYER_LIST: &str = "Lnet/minecraft/server/players/PlayerList;";
const SERVER_PLAYER: &str = "Lnet/minecraft/server/level/ServerPlayer;";
const SERVER_LEVEL: &str = "Lnet/minecraft/server/level/ServerLevel;";
const UUID: u128 = 0x1234_5678_9abc_def0_1122_3344_5566_7788;

/// The overworld, as every world's integrated server keys it.
fn overworld() -> Value {
    Value::Host(HostRef::new(
        HostKind::GameLevel,
        "game/level/minecraft:overworld",
    ))
}

fn player_list() -> Value {
    Value::Host(HostRef::new(HostKind::GameSingleton, "game/player-list"))
}

/// The player's object for one session and life, with the entity id the façade knows.
fn player(session: u32, life: u32, id: i32) -> Value {
    Value::Host(HostRef::new(
        HostKind::GameEntity,
        format!("game/player/{UUID:032x}/{session}.{life}/{id}"),
    ))
}

/// One value handed to Java: its object (held by the test), class name, identity hash, and how
/// many calls the host counted for it.
struct Crossed {
    object: GlobalRef,
    class: String,
    identity: i32,
    counted: usize,
}

fn cross(env: &mut JNIEnv, value: &Value, descriptor: &str) -> Crossed {
    let before = with(|s| s.backend.host().unknown_host_call_count());
    let encoded = retrying(env, |s, env| s.encode_value(env, value.clone(), descriptor));
    let object = encoded.unwrap_or_else(|e| panic!("{value:?} did not cross: {e:?}"));
    let counted = with(|s| s.backend.host().unknown_host_call_count()) - before;
    let class = env.get_object_class(&object).unwrap();
    let name = env
        .call_method(&class, "getName", "()Ljava/lang/String;", &[])
        .and_then(|v| v.l())
        .unwrap();
    let class: String = env.get_string(&JString::from(name)).unwrap().into();
    let identity = env
        .call_static_method(
            "java/lang/System",
            "identityHashCode",
            "(Ljava/lang/Object;)I",
            &[JValue::Object(&object)],
        )
        .and_then(|v| v.i())
        .unwrap();
    let held = env.new_global_ref(&object).unwrap();
    env.delete_local_ref(object).unwrap();
    Crossed {
        object: held,
        class,
        identity,
        counted,
    }
}

fn gc(env: &mut JNIEnv) {
    for _ in 0..3 {
        env.call_static_method("java/lang/System", "gc", "()V", &[])
            .unwrap();
    }
}

fn same(env: &JNIEnv, a: &GlobalRef, b: &GlobalRef) -> bool {
    env.is_same_object(a.as_obj(), b.as_obj()).unwrap()
}

fn session_pinned(value: &Value) -> bool {
    with(|s| {
        s.handles
            .id(value)
            .is_some_and(|id| s.session_pins.contains_key(&id))
    })
}

fn pinned_life() -> Option<String> {
    with(|s| s.pinned_player_life(UUID).map(str::to_owned))
}

/// Run the named test in a child process (one JVM per process) and see it pass there.
fn in_child(name: &str) -> bool {
    if std::env::var_os("DECAF_PLAYER_CHILD").is_some() {
        return false;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("DECAF_PLAYER_CHILD", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

/// Compile the shapes that matter (the two player lists over the abstract one, and
/// `ServerPlayer` over `Player` and `Entity`) with the runtime, start a JVM on them, and run
/// `body` in a bridge scope.
fn with_vm(tag: &str, body: impl FnOnce(&mut JNIEnv) -> Result<(), String>) {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = crate_dir.join(format!("../../scratch/{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    for (rel, body) in [
        (
            "net/minecraft/server/players/PlayerList.java",
            "package net.minecraft.server.players;\npublic abstract class PlayerList { }\n",
        ),
        (
            "net/minecraft/server/dedicated/DedicatedPlayerList.java",
            "package net.minecraft.server.dedicated;\npublic class DedicatedPlayerList extends net.minecraft.server.players.PlayerList { }\n",
        ),
        (
            "net/minecraft/client/server/IntegratedPlayerList.java",
            "package net.minecraft.client.server;\npublic class IntegratedPlayerList extends net.minecraft.server.players.PlayerList { }\n",
        ),
        ("net/minecraft/world/entity/Entity.java", ENTITY),
        (
            "net/minecraft/server/level/ServerLevel.java",
            SERVER_LEVEL_SOURCE,
        ),
        (
            "net/minecraft/world/entity/player/Player.java",
            "package net.minecraft.world.entity.player;\npublic abstract class Player extends net.minecraft.world.entity.Entity { }\n",
        ),
        (
            "net/minecraft/server/level/ServerPlayer.java",
            "package net.minecraft.server.level;\npublic class ServerPlayer extends net.minecraft.world.entity.player.Player { }\n",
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
        body(env)
    });
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
    result.unwrap();
}

/// `Entity`'s `Object` members, one route each, as the generated shim routes them.
const ENTITY_ROUTES: &[(&str, &str)] = &[
    ("toString", "()Ljava/lang/String;"),
    ("equals", "(Ljava/lang/Object;)Z"),
    ("hashCode", "()I"),
];

const ENTITY: &str = r#"package net.minecraft.world.entity;

import decaf.rt.Bridge;

public abstract class Entity {
    public String toString() { return (String) Bridge.call(0, this, new Object[0]); }
    public boolean equals(Object o) { return Bridge.unZ(Bridge.call(1, this, new Object[] { o })); }
    public int hashCode() { return Bridge.unI(Bridge.call(2, this, new Object[0])); }
} // Entity
"#;

/// `ServerLevel`'s `equals`, routed as the shim routes it (route 3, after `Entity`'s): the host
/// answers a level's `equals` by identity.
const SERVER_LEVEL_SOURCE: &str = r#"package net.minecraft.server.level;

import decaf.rt.Bridge;

public class ServerLevel {
    public boolean equals(Object o) { return Bridge.unZ(Bridge.call(3, this, new Object[] { o })); }
} // ServerLevel
"#;

fn facts() -> Facts {
    let mut facts = Facts::default();
    for name in [
        "net/minecraft/server/players/PlayerList",
        "net/minecraft/server/dedicated/DedicatedPlayerList",
        "net/minecraft/client/server/IntegratedPlayerList",
        "net/minecraft/world/entity/Entity",
        "net/minecraft/world/entity/player/Player",
        "net/minecraft/server/level/ServerPlayer",
        "net/minecraft/server/level/ServerLevel",
    ] {
        facts.insert_class(name, Shim::default());
    }
    for (name, descriptor) in ENTITY_ROUTES {
        facts.push_member(
            false,
            false,
            "net/minecraft/world/entity/Entity",
            name,
            descriptor,
        );
    }
    facts.push_member(
        false,
        false,
        "net/minecraft/server/level/ServerLevel",
        "equals",
        "(Ljava/lang/Object;)Z",
    );
    facts
}

#[test]
fn the_player_list_crosses_as_the_servers_exact_pinned_class() {
    if in_child("bridge::player_tests::the_player_list_crosses_as_the_servers_exact_pinned_class") {
        return;
    }
    with_vm("player-list", |env| {
        // Unsaid, the list crosses as before: a carrier, never a guessed class.
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let unsaid = cross(env, &player_list(), PLAYER_LIST);
        assert!(
            !unsaid.class.starts_with("net.minecraft."),
            "an unsaid server's list crossed as {}",
            unsaid.class
        );
        drop(unsaid);
        drop(session);

        for (dedicated, class) in [
            (true, "net.minecraft.server.dedicated.DedicatedPlayerList"),
            (false, "net.minecraft.client.server.IntegratedPlayerList"),
        ] {
            let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
            state.set_player_list_class(dedicated)?;
            // Said again, the same: fine. The other kind: refused, and the first stays.
            state.set_player_list_class(dedicated)?;
            let refused = state.set_player_list_class(!dedicated).unwrap_err();
            assert!(refused.contains(&class.replace('.', "/")), "{refused}");
            let session = install(state);
            let first = cross(env, &player_list(), PLAYER_LIST);
            assert_eq!(first.class, class);
            assert_eq!(first.counted, 0, "{class}: counted");
            assert!(session_pinned(&player_list()), "{class}: not pinned");
            let identity = first.identity;
            // The test lets go of it: the pin keeps it, as the server's final field does.
            drop(first);
            gc(env);
            let again = cross(env, &player_list(), PLAYER_LIST);
            assert_eq!(again.identity, identity, "{class}: a new object");
            assert_eq!(again.counted, 0, "{class}: counted the second time");
            drop(again);
            drop(session);
        }
        Ok(())
    });
}

#[test]
fn a_server_player_is_one_object_per_life_as_vanilla_makes_them() {
    if in_child(
        "bridge::player_tests::a_server_player_is_one_object_per_life_as_vanilla_makes_them",
    ) {
        return;
    }
    with_vm("server-player", |env| {
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        const CLASS: &str = "net.minecraft.server.level.ServerPlayer";

        // Login: session 1, life 0. A `ServerPlayer`, nothing counted, held for the life.
        let login = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        assert_eq!(login.class, CLASS);
        assert_eq!(login.counted, 0);
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/1.0/42").as_str())
        );
        // `Entity`'s `toString`, `equals` and `hashCode` (javap 26.3: no subclass down to
        // `ServerPlayer` overrides them) go through the shim's routes to the host's entity model:
        // `hashCode` is the id, `equals` compares ids (a respawn keeps it, a relog does not),
        // and `toString` needs the live name, level and position, which the host does not
        // have: counted, never a made-up string.
        let before = with(|s| s.backend.host().unknown_host_call_count());
        let hash = env
            .call_method(login.object.as_obj(), "hashCode", "()I", &[])
            .and_then(|v| v.i());
        assert_eq!(hash.ok(), Some(42), "hashCode");
        let same_id = cross(env, &player(1, 1, 42), SERVER_PLAYER);
        let other_id = cross(env, &player(2, 0, 57), SERVER_PLAYER);
        let equals = |env: &mut JNIEnv, other: &GlobalRef| {
            env.call_method(
                login.object.as_obj(),
                "equals",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(other.as_obj())],
            )
            .and_then(|v| v.z())
            .ok()
        };
        assert_eq!(equals(env, &same_id.object), Some(true), "equals, same id");
        assert_eq!(
            equals(env, &other_id.object),
            Some(false),
            "equals, another id"
        );
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()) - before,
            0,
            "hashCode or equals counted"
        );
        let printed = env.call_method(
            login.object.as_obj(),
            "toString",
            "()Ljava/lang/String;",
            &[],
        );
        let threw = env.exception_check().unwrap();
        env.exception_clear().unwrap();
        assert!(
            threw && printed.is_err(),
            "toString answered without the entity's position: {printed:?}"
        );
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()) - before,
            1,
            "toString was not counted"
        );
        drop(same_id);
        drop(other_id);
        // Those crossings were later lives: start this player's story again from login.
        drop(session);
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let login = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let login_identity = login.identity;
        let login_weak = env.new_weak_ref(login.object.as_obj()).unwrap().unwrap();
        drop(login);
        gc(env);
        // A nether portal or a teleport keeps the object: the key does not change.
        let moved = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        assert_eq!(
            moved.identity, login_identity,
            "a dimension change made a new object"
        );

        // Death: `PlayerList#respawn(…, false, KILLED)`, a new object with the old id.
        let respawned = cross(env, &player(1, 1, 42), SERVER_PLAYER);
        assert_eq!(respawned.class, CLASS);
        assert_eq!(respawned.counted, 0);
        assert!(
            !same(env, &respawned.object, &moved.object),
            "a respawn kept the object"
        );
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/1.1/42").as_str())
        );
        // The clone's `oldPlayer` crosses again in the same firing: the old object, which the
        // listener still holds, and the bridge keeps holding the new one.
        let old = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        assert!(
            same(env, &old.object, &moved.object),
            "the old life became a new object"
        );
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/1.1/42").as_str()),
            "the old life took the pin back"
        );
        // Once nothing holds the old life, Java may collect it: the bridge does not keep it.
        // The current life, which the test lets go of too, is the control: the same collection
        // must leave it, held by the bridge alone. A collection that ran is the only way both
        // hold (one gone, one kept); one that did not run fails the first.
        let respawned_weak = env
            .new_weak_ref(respawned.object.as_obj())
            .unwrap()
            .unwrap();
        let respawned_identity = respawned.identity;
        drop(old);
        drop(moved);
        drop(respawned);
        gc(env);
        assert!(
            login_weak.is_garbage_collected(env).unwrap(),
            "the previous life's object is still held after the respawn (or no collection ran)"
        );
        assert!(
            !respawned_weak.is_garbage_collected(env).unwrap(),
            "the current life's object was collected: the bridge did not hold it"
        );
        let respawned = cross(env, &player(1, 1, 42), SERVER_PLAYER);
        assert_eq!(respawned.identity, respawned_identity);

        // The End exit that shows the credits: `PlayerList#respawn(…, true, CHANGED_DIMENSION)`,
        // a new object again, as after a death.
        let end_exit = cross(env, &player(1, 2, 42), SERVER_PLAYER);
        assert_eq!(end_exit.class, CLASS);
        assert!(
            !same(env, &end_exit.object, &respawned.object),
            "the End exit kept the object"
        );
        let end_identity = end_exit.identity;
        drop(end_exit);
        drop(respawned);
        gc(env);
        let after_end = cross(env, &player(1, 2, 42), SERVER_PLAYER);
        assert_eq!(
            after_end.identity, end_identity,
            "the current life was not held"
        );
        drop(after_end);

        // A relog: a new session, a new object with a new id.
        let relog = cross(env, &player(2, 0, 57), SERVER_PLAYER);
        assert_eq!(relog.class, CLASS);
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/2.0/57").as_str())
        );

        // The player leaves: the bridge lets go, and a late crossing of that life holds nothing.
        assert!(with(|s| s.player_left(UUID)));
        assert_eq!(pinned_life(), None);
        let late = cross(env, &player(2, 0, 57), SERVER_PLAYER);
        assert!(same(env, &late.object, &relog.object));
        assert_eq!(pinned_life(), None, "a left player's life was held again");
        assert!(!with(|s| s.player_left(UUID)), "left twice");
        drop(late);
        drop(relog);

        // A player whose session the façade does not know may be any of their objects: never
        // the exact class, never held.
        let unlisted = Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{:032x}", UUID + 1),
        ));
        let unknown = cross(env, &unlisted, SERVER_PLAYER);
        assert_ne!(unknown.class, CLASS, "an unlisted player crossed as exact");
        assert_eq!(
            with(|s| s.pinned_player_life(UUID + 1).map(str::to_owned)),
            None
        );
        drop(unknown);
        drop(session);
        Ok(())
    });
}

/// Two single player worlds in one client (ingame-r5 review M1): each world is a new
/// `IntegratedServer` with its own `IntegratedPlayerList` and its own `ServerPlayer`s, though
/// the host keys both worlds' alike. `State::end_server` at world 1's `SERVER_STOPPED` must leave
/// world 2 new objects, hold nothing of world 1's, and refuse world 1's objects handed back.
#[test]
fn a_second_world_gets_a_new_player_list_and_new_players() {
    if in_child("bridge::player_tests::a_second_world_gets_a_new_player_list_and_new_players") {
        return;
    }
    with_vm("two-worlds", |env| {
        const LIST: &str = "net.minecraft.client.server.IntegratedPlayerList";
        const CLASS: &str = "net.minecraft.server.level.ServerPlayer";
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.set_player_list_class(false)?;
        let session = install(state);

        // World 1: its list and its player, held by the bridge, and its overworld (an integrated
        // server's level: a carrier, which the test holds).
        let list1 = cross(env, &player_list(), PLAYER_LIST);
        let player1 = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let level1 = cross(env, &overworld(), SERVER_LEVEL);
        assert_eq!(
            (list1.class.as_str(), player1.class.as_str()),
            (LIST, CLASS)
        );
        assert!(session_pinned(&player_list()));
        assert!(pinned_life().is_some());

        // World 1 stops: the three handles go, nothing is held, and the list's class is unsaid.
        assert_eq!(with(|s| s.end_server()), 3, "handles released");
        assert!(
            !session_pinned(&player_list()),
            "world 1's list still pinned"
        );
        assert_eq!(pinned_life(), None, "world 1's player still held");
        assert_eq!(
            with(|s| s.end_server()),
            0,
            "a second stop released something"
        );

        // Between the worlds no server runs: a late crossing of world 1's player is no running
        // server's `ServerPlayer`, and is not held onto a dead server.
        let late = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        assert_ne!(late.class, CLASS, "a player crossed as a stopped server's");
        assert_eq!(pinned_life(), None, "a player was held between worlds");
        // Crossing again takes the existing handle's path, which holds a current life whatever
        // class it crossed as: still nothing is held.
        let late_again = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        assert!(same(env, &late_again.object, &late.object));
        assert_eq!(
            pinned_life(),
            None,
            "a player crossing twice was held between worlds"
        );
        drop(late_again);
        let late_list = cross(env, &player_list(), PLAYER_LIST);
        assert_ne!(
            late_list.class, LIST,
            "the list kept a stopped server's class"
        );

        // World 2 is named afresh (it could be the other kind; it is not here). Its list and its
        // player, even under world 1's very keys, are new objects, held for world 2.
        with(|s| s.set_player_list_class(false))?;
        let list2 = cross(env, &player_list(), PLAYER_LIST);
        let player2 = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let level2 = cross(env, &overworld(), SERVER_LEVEL);
        assert!(
            !same(env, &level2.object, &level1.object),
            "world 2 got world 1's overworld"
        );
        assert_eq!(
            (list2.class.as_str(), player2.class.as_str()),
            (LIST, CLASS)
        );
        assert_eq!((list2.counted, player2.counted), (0, 0));
        for (old, what) in [(&list1, "list"), (&late_list, "between-worlds list")] {
            assert!(
                !same(env, &list2.object, &old.object),
                "world 2 got world 1's {what}"
            );
        }
        for (old, what) in [(&player1, "player"), (&late, "between-worlds player")] {
            assert!(
                !same(env, &player2.object, &old.object),
                "world 2 got world 1's {what}"
            );
        }
        assert!(session_pinned(&player_list()), "world 2's list not pinned");
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/1.0/42").as_str())
        );

        // The in-game embedder names the kind each time a server listener runs, so the same kind
        // said again mid-server is a no-op: nothing is swept, and the list, the player and the
        // level cross as the very objects that crossed before, still held. The other kind is
        // refused, and the kind said first stays (ingame-r5's question for r22).
        with(|s| s.set_player_list_class(false))?;
        let refused = with(|s| s.set_player_list_class(true)).unwrap_err();
        assert!(refused.contains("IntegratedPlayerList"), "{refused}");
        let list2_again = cross(env, &player_list(), PLAYER_LIST);
        let player2_again = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let level2_again = cross(env, &overworld(), SERVER_LEVEL);
        assert_eq!(
            list2_again.class, LIST,
            "the other kind changed the list's class"
        );
        for (again, first, what) in [
            (&list2_again, &list2, "list"),
            (&player2_again, &player2, "player"),
            (&level2_again, &level2, "level"),
        ] {
            assert!(
                same(env, &again.object, &first.object),
                "naming the same kind again let go of world 2's {what}"
            );
            assert_eq!(
                again.counted, 0,
                "world 2's {what} counted after the repeat"
            );
        }
        assert!(
            session_pinned(&player_list()),
            "the repeat unpinned world 2's list"
        );
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/1.0/42").as_str()),
            "the repeat let go of world 2's player"
        );
        drop((list2_again, player2_again, level2_again));

        // World 2's player answers; world 1's, handed back, is refused, not answered from a
        // dead server.
        let hash = env
            .call_method(player2.object.as_obj(), "hashCode", "()I", &[])
            .and_then(|v| v.i());
        assert_eq!(hash.ok(), Some(42), "world 2's player");
        let stale = env.call_method(player1.object.as_obj(), "hashCode", "()I", &[]);
        let threw = env.exception_check().unwrap();
        env.exception_clear().unwrap();
        assert!(
            threw && stale.is_err(),
            "world 1's player answered after its server stopped: {stale:?}"
        );

        // The same for the level: world 2's answers its own `equals`; world 1's, handed back, is
        // refused.
        let level_equals = |env: &mut JNIEnv, level: &GlobalRef| {
            let result = env
                .call_method(
                    level.as_obj(),
                    "equals",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(level.as_obj())],
                )
                .and_then(|v| v.z());
            let threw = env.exception_check().unwrap();
            env.exception_clear().unwrap();
            (result.ok(), threw)
        };
        assert_eq!(
            level_equals(env, &level2.object),
            (Some(true), false),
            "world 2's level"
        );
        let (_, threw) = level_equals(env, &level1.object);
        assert!(threw, "world 1's level answered after its server stopped");

        // Nothing of world 1's is held by the bridge any more: once the test lets go, Java may
        // collect it. World 2's list, which the test lets go of too, is the control.
        let weak =
            |env: &mut JNIEnv, c: &Crossed| env.new_weak_ref(c.object.as_obj()).unwrap().unwrap();
        let (list1_weak, player1_weak, list2_weak) =
            (weak(env, &list1), weak(env, &player1), weak(env, &list2));
        drop((
            list1, player1, late, late_list, list2, player2, level1, level2,
        ));
        gc(env);
        assert!(
            list1_weak.is_garbage_collected(env).unwrap()
                && player1_weak.is_garbage_collected(env).unwrap(),
            "world 1's list or player is still held (or no collection ran)"
        );
        assert!(
            !list2_weak.is_garbage_collected(env).unwrap(),
            "world 2's list was collected: the bridge did not hold it"
        );
        drop(session);
        Ok(())
    });
}
