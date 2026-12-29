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

use super::{
    Facts, Fail, State, install, outside_context_refusals, reentrant_refusals, retrying, with,
};
use crate::facts::Shim;
use horizon_native_java::{HostKind, HostRef, StdHost, Value};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JString, JValue};
use std::path::{Path, PathBuf};
use std::process::Command;

mod break_window;
mod frame_window;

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
const CONNECTION: &str = "Lnet/minecraft/server/network/ServerGamePacketListenerImpl;";
const DISPATCHER: &str = "Lcom/mojang/brigadier/CommandDispatcher;";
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

/// The player's connection (`ServerPlayer.connection`), as the façade keys it for every
/// world's player of this UUID: a transient, its own object each time the game makes one.
fn connection() -> Value {
    Value::Host(HostRef::new(
        HostKind::GameTransient,
        format!("game/connection/{UUID:032x}"),
    ))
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
    try_cross(env, value, descriptor).unwrap_or_else(|e| panic!("{value:?} did not cross: {e}"))
}

/// Cross `value` where the bridge may refuse it: the refusal's reason, which the bridge throws
/// as a counted `decaf.rt.Refused` on a real crossing.
fn try_cross(env: &mut JNIEnv, value: &Value, descriptor: &str) -> Result<Crossed, String> {
    let before = with(|s| s.backend.host().unknown_host_call_count());
    let encoded = retrying(env, |s, env| s.encode_value(env, value.clone(), descriptor));
    let object = match encoded {
        Ok(object) => object,
        Err(Fail::Refuse(reason)) => return Err(reason),
        Err(other) => panic!("{value:?} failed: {other:?}"),
    };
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
    Ok(Crossed {
        object: held,
        class,
        identity,
        counted,
    })
}

/// What the bridge decodes `object` to when Java hands it back, or the refusal's reason.
fn hand_back(env: &mut JNIEnv, object: &GlobalRef) -> Result<Value, String> {
    let decoded = retrying(env, |s, env| {
        s.decode_value(env, object.as_obj(), "Ljava/lang/Object;")
    });
    match decoded {
        Ok(value) => Ok(value),
        Err(Fail::Refuse(reason)) => Err(reason),
        Err(other) => panic!("handing back failed: {other:?}"),
    }
}

fn refusals() -> usize {
    with(|s| s.refusals.len())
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
    // The cold-level fixture must initialize with the bridge borrow released.
    let cold = SERVER_LEVEL_SOURCE.replace(
        "public class ServerLevel {",
        r#"public class ServerLevel {
        static { Bridge.linkVirtual("java/util/Collection", "size", "()I"); } // reenter"#,
    );
    let failing = cold.replace("; } // reenter",r#"; if (Boolean.parseBoolean("true")) throw new IllegalStateException("init"); } // reenter"#);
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
            if tag == "ma3-throw" {
                &failing
            } else if tag == "ma3-cold" {
                &cold
            } else {
                SERVER_LEVEL_SOURCE
            },
        ),
        (
            "net/minecraft/world/entity/player/Player.java",
            "package net.minecraft.world.entity.player;\npublic abstract class Player extends net.minecraft.world.entity.Entity {\n    public net.minecraft.world.item.ItemStack getMainHandItem() { return (net.minecraft.world.item.ItemStack) decaf.rt.Bridge.call(14, this, new Object[0]); }\n}\n",
        ),
        (
            "net/minecraft/server/level/ServerPlayer.java",
            "package net.minecraft.server.level;\npublic class ServerPlayer extends net.minecraft.world.entity.player.Player { }\n",
        ),
        (
            "net/minecraft/server/network/ServerGamePacketListenerImpl.java",
            "package net.minecraft.server.network;\npublic class ServerGamePacketListenerImpl { }\n",
        ),
        (
            "com/mojang/brigadier/CommandDispatcher.java",
            "package com.mojang.brigadier;\npublic class CommandDispatcher<S> { }\n",
        ),
        (
            "net/minecraft/stats/StatType.java",
            "package net.minecraft.stats;\npublic class StatType<T> { }\n",
        ),
        (
            "net/minecraft/stats/Stat.java",
            "package net.minecraft.stats;\npublic class Stat<T> { }\n",
        ),
        (
            "net/minecraft/world/item/component/Bees.java",
            "package net.minecraft.world.item.component;\npublic class Bees { }\n",
        ),
        (
            "net/minecraft/world/phys/HitResult.java",
            "package net.minecraft.world.phys;\npublic abstract class HitResult { }\n",
        ),
        (
            "net/minecraft/world/entity/decoration/BlockAttachedEntity.java",
            "package net.minecraft.world.entity.decoration;\npublic abstract class BlockAttachedEntity extends net.minecraft.world.entity.Entity { }\n",
        ),
        (
            "net/minecraft/world/entity/decoration/HangingEntity.java",
            "package net.minecraft.world.entity.decoration;\npublic abstract class HangingEntity extends BlockAttachedEntity { }\n",
        ),
        (
            "net/minecraft/world/entity/decoration/ItemFrame.java",
            ITEM_FRAME_SOURCE,
        ),
        (
            "net/minecraft/world/entity/decoration/GlowItemFrame.java",
            "package net.minecraft.world.entity.decoration;\npublic class GlowItemFrame extends ItemFrame { }\n",
        ),
        ("net/minecraft/world/item/ItemStack.java", ITEM_STACK_SOURCE),
        ("decaf/rt/WorldThreadsProbe.java", WORLD_THREADS_PROBE),
        ("decaf/rt/TypedProbe.java", TYPED_PROBE),
        (
            "net/minecraft/server/MinecraftServer.java",
            r#"package net.minecraft.server;
        public class MinecraftServer {
            public Iterable<?> getAllLevels() { return (Iterable<?>) decaf.rt.Bridge.call(4, this, new Object[0]); }
            public int getTickCount() { return decaf.rt.Bridge.unI(decaf.rt.Bridge.call(6, this, new Object[0])); }
            public int getPlayerCount() { return decaf.rt.Bridge.unI(decaf.rt.Bridge.call(7, this, new Object[0])); }
        } // MinecraftServer
        "#,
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
    public java.util.Set<?> entityTags() { return (java.util.Set<?>) Bridge.call(13, this, new Object[0]); }
} // Entity
"#;

/// `ServerLevel`'s `equals`, routed as the shim routes it (route 3, after `Entity`'s): the host
/// answers a level's `equals` by identity.
const SERVER_LEVEL_SOURCE: &str = r#"package net.minecraft.server.level;

import decaf.rt.Bridge;

public class ServerLevel {
    public boolean equals(Object o) { return Bridge.unZ(Bridge.call(3, this, new Object[] { o })); }
    public long getGameTime() { return Bridge.unJ(Bridge.call(5, this, new Object[0])); }
} // ServerLevel
"#;

/// `ItemFrame.getItem` and what an attacked frame's stack answers (routes 8 to 10, after the
/// server's), then its visibility (11 and 12), which javac names through `ItemFrame` too.
const ITEM_FRAME_SOURCE: &str = r#"package net.minecraft.world.entity.decoration;

import decaf.rt.Bridge;
import net.minecraft.world.item.ItemStack;

public class ItemFrame extends HangingEntity {
    public ItemStack getItem() { return (ItemStack) Bridge.call(8, this, new Object[0]); }
    public boolean isInvisible() { return Bridge.unZ(Bridge.call(11, this, new Object[0])); }
    public void setInvisible(boolean on) { Bridge.call(12, this, new Object[] { on }); }
} // ItemFrame
"#;

const ITEM_STACK_SOURCE: &str = r#"package net.minecraft.world.item;

import decaf.rt.Bridge;

public final class ItemStack {
    public boolean isEmpty() { return Bridge.unZ(Bridge.call(9, this, new Object[0])); }
    public String toString() { return (String) Bridge.call(10, this, new Object[0]); }
    public int getDamageValue() { return Bridge.unI(Bridge.call(15, this, new Object[0])); }
    public void shrink(int count) { Bridge.call(16, this, new Object[] { count }); }
} // ItemStack
"#;

fn facts() -> Facts {
    let mut facts = Facts::default();
    for name in [
        "net/minecraft/server/players/PlayerList",
        "net/minecraft/server/MinecraftServer",
        "net/minecraft/server/dedicated/DedicatedPlayerList",
        "net/minecraft/client/server/IntegratedPlayerList",
        "net/minecraft/world/entity/Entity",
        "net/minecraft/world/entity/player/Player",
        "net/minecraft/server/level/ServerPlayer",
        "net/minecraft/server/level/ServerLevel",
        "net/minecraft/server/network/ServerGamePacketListenerImpl",
        "com/mojang/brigadier/CommandDispatcher",
        "net/minecraft/stats/StatType",
        "net/minecraft/stats/Stat",
        "net/minecraft/world/item/component/Bees",
        "net/minecraft/world/phys/HitResult",
        "net/minecraft/world/entity/decoration/BlockAttachedEntity",
        "net/minecraft/world/entity/decoration/HangingEntity",
        "net/minecraft/world/entity/decoration/ItemFrame",
        "net/minecraft/world/entity/decoration/GlowItemFrame",
        "net/minecraft/world/item/ItemStack",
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
    facts.push_member(
        false,
        false,
        "net/minecraft/server/MinecraftServer",
        "getAllLevels",
        "()Ljava/lang/Iterable;",
    );
    facts.push_member(
        false,
        false,
        "net/minecraft/server/level/ServerLevel",
        "getGameTime",
        "()J",
    );
    for name in ["getTickCount", "getPlayerCount"] {
        facts.push_member(
            false,
            false,
            "net/minecraft/server/MinecraftServer",
            name,
            "()I",
        );
    }
    for (owner, name, descriptor) in [
        (
            "net/minecraft/world/entity/decoration/ItemFrame",
            "getItem",
            "()Lnet/minecraft/world/item/ItemStack;",
        ),
        ("net/minecraft/world/item/ItemStack", "isEmpty", "()Z"),
        (
            "net/minecraft/world/item/ItemStack",
            "toString",
            "()Ljava/lang/String;",
        ),
        (
            "net/minecraft/world/entity/decoration/ItemFrame",
            "isInvisible",
            "()Z",
        ),
        (
            "net/minecraft/world/entity/decoration/ItemFrame",
            "setInvisible",
            "(Z)V",
        ),
        // Route 13, after the frame's (`ENTITY`).
        (
            "net/minecraft/world/entity/Entity",
            "entityTags",
            "()Ljava/util/Set;",
        ),
        // Routes 14 to 16: a breaking player's main hand.
        (
            "net/minecraft/world/entity/player/Player",
            "getMainHandItem",
            "()Lnet/minecraft/world/item/ItemStack;",
        ),
        (
            "net/minecraft/world/item/ItemStack",
            "getDamageValue",
            "()I",
        ),
        ("net/minecraft/world/item/ItemStack", "shrink", "(I)V"),
    ] {
        facts.push_member(false, false, owner, name, descriptor);
    }
    facts
}

/// FallingTree's `player.entityTags().contains("fallingtree-disabled")` over a real `Set`: one
/// object per body, which reads the running break's tags and refuses what would be a guess.
#[test]
fn a_breaking_players_tags_are_one_live_set() {
    if in_child("bridge::player_tests::a_breaking_players_tags_are_one_live_set") {
        return;
    }
    with_vm("break-tags", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent,
        };
        const OFF: &str = "fallingtree-disabled";
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let strike = |tags: Option<&[&str]>| {
            let facade = EventFacade {
                players: vec![FacadePlayer {
                    uuid: UUID,
                    name: "Alex".into(),
                    level: Some("minecraft:overworld".into()),
                    entity_id: Some(7),
                    session: 2,
                    life: 1,
                }],
                ..EventFacade::default()
            };
            let context = EventContext {
                level: Some("minecraft:overworld".into()),
                player: Some(UUID),
                break_tags: tags.map(|tags| tags.iter().map(ToString::to_string).collect()),
                ..EventContext::default()
            };
            let firing = EventFiring::new(GameEvent::BlockBreakBefore, facade.into(), context);
            with(|s| s.backend.host().set_game_event_firing(Some(firing)));
        };
        let holds = |env: &mut JNIEnv, set: &GlobalRef, tag: Option<&str>| {
            let tag = match tag {
                Some(tag) => env.new_string(tag).unwrap().into(),
                None => jni::objects::JObject::null(),
            };
            let answer = env
                .call_method(
                    set.as_obj(),
                    "contains",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(&tag)],
                )
                .and_then(|v| v.z());
            if answer.is_err() {
                env.exception_clear().unwrap();
            }
            env.delete_local_ref(tag).unwrap();
            answer.ok()
        };
        let refuses = |env: &mut JNIEnv, set: &GlobalRef, name: &str, descriptor: &str| {
            let before = refusals();
            let value = env.new_string(OFF).unwrap();
            let args = [JValue::Object(&value)];
            let args = if descriptor.starts_with("()") {
                &args[..0]
            } else {
                &args[..]
            };
            assert!(
                env.call_method(set.as_obj(), name, descriptor, args)
                    .is_err(),
                "{name}"
            );
            env.exception_clear().unwrap();
            env.delete_local_ref(value).unwrap();
            assert!(refusals() > before, "{name} was not counted");
        };

        strike(Some(&[]));
        let alex = cross(env, &player(2, 1, 7), SERVER_PLAYER).object;
        let read = |env: &mut JNIEnv| object_method(env, &alex, "entityTags", "()Ljava/util/Set;");
        let before = refusals();
        let set = read(env);
        let again = read(env);
        assert!(same(env, &set, &again), "entityTags made a second set");
        drop(again);
        assert_eq!(holds(env, &set, Some(OFF)), Some(false));
        assert_eq!(holds(env, &set, None), Some(false));

        // The next break, after `/tag @s add fallingtree-disabled`.
        strike(Some(&[OFF]));
        assert_eq!(holds(env, &set, Some(OFF)), Some(true));
        assert_eq!(holds(env, &set, Some("other")), Some(false));
        let now = read(env);
        assert!(same(env, &set, &now));
        drop(now);
        assert_eq!(refusals(), before);
        assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);

        for (name, descriptor) in [
            ("add", "(Ljava/lang/Object;)Z"),
            ("remove", "(Ljava/lang/Object;)Z"),
            ("clear", "()V"),
            ("iterator", "()Ljava/util/Iterator;"),
            ("stream", "()Ljava/util/stream/Stream;"),
            ("toArray", "()[Ljava/lang/Object;"),
        ] {
            strike(Some(&[OFF]));
            assert_eq!(holds(env, &set, Some(OFF)), Some(true), "{name}");
            refuses(env, &set, name, descriptor);
            // What was refused may have changed the real set.
            assert_eq!(holds(env, &set, Some(OFF)), None, "{name}");
        }

        strike(None);
        assert_eq!(
            holds(env, &set, Some(OFF)),
            None,
            "an unread set is not empty"
        );
        drop((set, alex));
        drop(session);
        Ok(())
    });
}

/// Kiwi's `instanceof ItemFrame`, then `getItem().isEmpty()`, then
/// `setInvisible(!isInvisible())`, each value read back at once.
#[test]
fn an_attacked_item_frame_is_an_item_frame_that_holds_its_stack() {
    if in_child(
        "bridge::player_tests::an_attacked_item_frame_is_an_item_frame_that_holds_its_stack",
    ) {
        return;
    }
    with_vm("item-frame", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, FacadeEntity, FacadeFrame, FacadeStack,
            GameEvent,
        };
        const ENTITY_TYPE: &str = "Lnet/minecraft/world/entity/Entity;";
        const STACK_TYPE: &str = "Lnet/minecraft/world/item/ItemStack;";
        const FRAME_CLASS: &str = "net.minecraft.world.entity.decoration.ItemFrame";
        const GLOW_CLASS: &str = "net.minecraft.world.entity.decoration.GlowItemFrame";
        const FRAME: &str = "minecraft:item_frame";
        const GLOW: &str = "minecraft:glow_item_frame";
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let attack = |id: i32, kind: &str, item: Option<&str>| {
            let facade = EventFacade {
                entity_incarnations: [(id, 1)].into(),
                ..EventFacade::default()
            };
            let context = EventContext {
                entity: Some(FacadeEntity {
                    id,
                    kind: kind.into(),
                    level: None,
                }),
                frame: Some(FacadeFrame {
                    item: Some(item.map(|item| FacadeStack {
                        item: item.into(),
                        count: 1,
                    })),
                    invisible: Some(false),
                    writable: true,
                    ..FacadeFrame::default()
                }),
                ..EventContext::default()
            };
            let firing = EventFiring::new(GameEvent::AttackEntity, facade.into(), context);
            with(|s| s.backend.host().set_game_event_firing(Some(firing)));
        };
        let entity = |id: i32| {
            Value::Host(HostRef::new(
                HostKind::GameEntity,
                format!("game/entity/{id}/1"),
            ))
        };

        for (id, kind, class, item) in [
            (9, FRAME, FRAME_CLASS, Some("minecraft:map")),
            (10, FRAME, FRAME_CLASS, None),
            // ItemStack's item is final. Use another item so the previous
            // frame's map cannot be the same object, even if still live.
            (13, GLOW, GLOW_CLASS, Some("minecraft:quartz")),
            (14, GLOW, GLOW_CLASS, None),
        ] {
            attack(id, kind, item);
            let frame = cross(env, &entity(id), ENTITY_TYPE);
            assert_eq!((frame.class.as_str(), frame.counted), (class, 0));
            for (tested, expected) in [
                (super::ITEM_FRAME, true),
                (super::GLOW_ITEM_FRAME, kind == GLOW),
            ] {
                let is = env.is_instance_of(frame.object.as_obj(), tested).unwrap();
                assert_eq!(is, expected, "{kind} instanceof {tested}");
            }
            assert!(!session_pinned(&entity(id)));
            let before = with(|s| s.backend.host().unknown_host_call_count());
            let get = |env: &mut JNIEnv| {
                let stack = env
                    .call_method(
                        frame.object.as_obj(),
                        "getItem",
                        format!("(){STACK_TYPE}"),
                        &[],
                    )
                    .and_then(|v| v.l())
                    .unwrap_or_else(|err| {
                        if env.exception_check().unwrap() {
                            env.exception_describe().unwrap();
                        }
                        panic!("{class} {id} getItem for {item:?}: {err}");
                    });
                env.new_global_ref(stack).unwrap()
            };
            let (stack, again) = (get(env), get(env));
            assert!(same(env, &stack, &again), "getItem made a second stack");
            let empty = env
                .call_method(stack.as_obj(), "isEmpty", "()Z", &[])
                .and_then(|v| v.z())
                .unwrap();
            assert_eq!(empty, item.is_none());
            for on in [true, false] {
                env.call_method(
                    frame.object.as_obj(),
                    "setInvisible",
                    "(Z)V",
                    &[JValue::Bool(on.into())],
                )
                .unwrap();
                let read = env
                    .call_method(frame.object.as_obj(), "isInvisible", "()Z", &[])
                    .and_then(|v| v.z())
                    .unwrap();
                assert_eq!(read, on);
            }
            let counted = with(|s| s.backend.host().unknown_host_call_count()) - before;
            assert_eq!(counted, 0, "{kind} {item:?}");
            if item.is_some() {
                // Retain the first stack. Another read on a later attack might be the same
                // stack or a new one. Do not tell Java they are different by manufacturing one.
                attack(id, kind, item);
                let read = env.call_method(
                    frame.object.as_obj(),
                    "getItem",
                    format!("(){STACK_TYPE}"),
                    &[],
                );
                let threw = env.exception_check().unwrap();
                env.exception_clear().unwrap();
                assert!(
                    threw && read.is_err(),
                    "manufactured a second stack for a later attack"
                );
                assert!(same(env, &stack, &again));
                if kind == FRAME {
                    // Even another entity id cannot prove a new stack. Keep
                    // the original map alive across the glow frame's attack.
                    attack(15, GLOW, item);
                    let glow = cross(env, &entity(15), ENTITY_TYPE);
                    assert_eq!(glow.class, GLOW_CLASS);
                    assert!(
                        env.call_method(
                            glow.object.as_obj(),
                            "getItem",
                            format!("(){STACK_TYPE}"),
                            &[],
                        )
                        .is_err()
                    );
                    let error = crate::java_error(env);
                    assert!(error.contains("unresolved host identity"), "{error}");
                    assert!(same(env, &stack, &again));
                }
            }
        }

        // A painting is no item frame: no exact object, so no answer about its class.
        attack(11, "minecraft:painting", None);
        let painting = cross(env, &entity(11), ENTITY_TYPE);
        assert!(
            !painting.class.starts_with("net.minecraft."),
            "{}",
            painting.class
        );
        // Nor is an entity no firing names a frame, or a stack no frame handed out.
        with(|s| s.backend.host().set_game_event_firing(None));
        let unnamed = cross(env, &entity(12), ENTITY_TYPE);
        assert!(
            !unnamed.class.starts_with("net.minecraft."),
            "{}",
            unnamed.class
        );
        let loose = Value::Host(HostRef::new(
            HostKind::GameTransient,
            "game/stack/frame/9/1/1",
        ));
        assert!(try_cross(env, &loose, STACK_TYPE).is_err());
        drop((painting, unnamed));
        drop(session);
        Ok(())
    });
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
            // The test lets go of it: the pin keeps it, as the server's `playerList` field does.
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

/// Two single player worlds in one client (ingame-r5 review M1, r22 review B1 and M2): each
/// world is a new `IntegratedServer` with its own `IntegratedPlayerList`, `ServerPlayer`s, player
/// connections and command dispatcher, though the host keys both worlds' alike.
/// `State::end_server` at world 1's `SERVER_STOPPED` must leave world 2 new objects, hold nothing
/// of world 1's, refuse world 1's objects handed back, and let nothing of a server's cross until
/// `State::start_server` starts world 2.
#[test]
fn a_second_world_gets_a_new_player_list_and_new_players() {
    if in_child("bridge::player_tests::a_second_world_gets_a_new_player_list_and_new_players") {
        return;
    }
    with_vm("two-worlds", |env| {
        const LIST: &str = "net.minecraft.client.server.IntegratedPlayerList";
        const CLASS: &str = "net.minecraft.server.level.ServerPlayer";
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        // The session's first server is no second one: world 1 starts clean.
        assert_eq!(refusals(), 0, "world 1's start counted");

        // World 1: its list and its player, held by the bridge, its overworld (an integrated
        // server's level: a carrier, which the test holds), the player's connection
        // (`player1.connection`) and the server's command dispatcher, which a mod keeps.
        let list1 = cross(env, &player_list(), PLAYER_LIST);
        let player1 = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let level1 = cross(env, &overworld(), SERVER_LEVEL);
        let conn1 = cross(env, &connection(), CONNECTION);
        let dispatcher1 = cross(env, &horizon_native_java::server_dispatcher(), DISPATCHER);
        assert_eq!(
            (list1.class.as_str(), player1.class.as_str()),
            (LIST, CLASS)
        );
        assert!(session_pinned(&player_list()));
        assert!(pinned_life().is_some());
        // The host's state of world 1: its level streams went unknown.
        let overworld_stream = "game/level/minecraft:overworld";
        with(|s| {
            s.backend.host().mark_sound_stream_unknown(
                horizon_native_java::level_sound::ANY_SERVER_LEVEL_SOUND_STREAM,
            );
        });
        assert!(!with(|s| s
            .backend
            .host()
            .sound_stream_known(overworld_stream)));

        // World 1 stops: the five handles go, nothing is held, the list's class is unsaid, and
        // the host forgets world 1's state (B1: its streams here; its saved data, levels and
        // command tree in `horizon_native_java`'s own tests).
        assert_eq!(with(|s| s.end_server()), 5, "handles released");
        assert!(
            !session_pinned(&player_list()),
            "world 1's list still pinned"
        );
        assert_eq!(pinned_life(), None, "world 1's player still held");
        assert!(
            with(|s| s.backend.host().sound_stream_known(overworld_stream)),
            "the host kept world 1's state"
        );
        assert_eq!(
            with(|s| s.end_server()),
            0,
            "a second stop released something"
        );

        // Between the worlds no server runs (M2). A late firing's player, list, connection or
        // dispatcher is refused at the crossing (counted when thrown), never minted or held.
        for (value, descriptor, what) in [
            (player(1, 0, 42), SERVER_PLAYER, "player"),
            (player_list(), PLAYER_LIST, "list"),
            (connection(), CONNECTION, "connection"),
            (
                horizon_native_java::server_dispatcher(),
                DISPATCHER,
                "dispatcher",
            ),
        ] {
            match try_cross(env, &value, descriptor) {
                Err(reason) => assert!(reason.contains("after its server stopped"), "{reason}"),
                Ok(late) => panic!("a late {what} crossed as {} between worlds", late.class),
            }
        }
        assert_eq!(pinned_life(), None, "a player was held between worlds");
        // A client-side caller naming a server (or a late firing's embedder) starts nothing: it
        // is refused and counted, and the stop stays.
        let before = refusals();
        let named = with(|s| s.set_player_list_class(false)).unwrap_err();
        assert!(named.contains("start_server"), "{named}");
        assert_eq!(
            refusals() - before,
            1,
            "naming a stopped server was not counted"
        );
        assert!(
            try_cross(env, &player_list(), PLAYER_LIST).is_err(),
            "naming a server re-opened the stopped one"
        );

        // World 2 starts (it could be the other kind; it is not here). Its list, its player and
        // the player's connection, even under world 1's very keys, are new objects, held for
        // world 2; its dispatcher crosses as a new object (B1: world 1's no longer stands in
        // its key's way). The start is counted once, as a second server in the session (r22
        // second read), and stops nothing: world 2 crosses and answers below as world 1 did.
        let before = refusals();
        with(|s| s.start_server(false))?;
        assert_eq!(refusals() - before, 1, "world 2's start was not counted");
        assert_eq!(
            with(|s| s.refusals.last().cloned()).as_deref(),
            Some(horizon_native_java::SECOND_SERVER)
        );
        let list2 = cross(env, &player_list(), PLAYER_LIST);
        let player2 = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let level2 = cross(env, &overworld(), SERVER_LEVEL);
        let conn2 = cross(env, &connection(), CONNECTION);
        let dispatcher2 = cross(env, &horizon_native_java::server_dispatcher(), DISPATCHER);
        for (new, old, what) in [
            (&level2, &level1, "overworld"),
            (&list2, &list1, "list"),
            (&player2, &player1, "player"),
            (&conn2, &conn1, "connection"),
            (&dispatcher2, &dispatcher1, "dispatcher"),
        ] {
            assert!(
                !same(env, &new.object, &old.object),
                "world 2 got world 1's {what}"
            );
        }
        assert_eq!(
            (list2.class.as_str(), player2.class.as_str()),
            (LIST, CLASS)
        );
        assert_eq!((list2.counted, player2.counted), (0, 0));
        assert!(session_pinned(&player_list()), "world 2's list not pinned");
        assert_eq!(
            pinned_life().as_deref(),
            Some(format!("game/player/{UUID:032x}/1.0/42").as_str())
        );
        // World 2's connection and dispatcher are known; world 1's, handed back, are refused,
        // never answered from world 2's server.
        assert_eq!(hand_back(env, &conn2.object), Ok(connection()));
        assert_eq!(
            hand_back(env, &dispatcher2.object),
            Ok(horizon_native_java::server_dispatcher())
        );
        for (old, what) in [(&conn1, "connection"), (&dispatcher1, "dispatcher")] {
            assert!(
                hand_back(env, &old.object).is_err(),
                "world 1's {what} was known in world 2"
            );
        }

        // The in-game embedder names the kind each time a server listener runs, so the same kind
        // said again mid-server is a no-op: nothing is swept, and the list, the player and the
        // level cross as the very objects that crossed before, still held. The other kind is
        // refused (and counted), and the kind said first stays (ingame-r5's question for r22).
        let before = refusals();
        with(|s| s.set_player_list_class(false))?;
        assert_eq!(refusals(), before, "naming the same kind again counted");
        let before = refusals();
        let refused = with(|s| s.set_player_list_class(true)).unwrap_err();
        assert!(refused.contains("IntegratedPlayerList"), "{refused}");
        assert_eq!(refusals() - before, 1, "the other kind was not counted");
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
        // The refusal is a counted `decaf.rt.Refused` thrown into the caller, one per stale call;
        // the live control counts nothing (second read m1: the one assertion that notices the
        // refusal logging going away).
        let before = refusals();
        let hash = env
            .call_method(player2.object.as_obj(), "hashCode", "()I", &[])
            .and_then(|v| v.i());
        assert_eq!(hash.ok(), Some(42), "world 2's player");
        assert_eq!(refusals(), before, "world 2's live player counted");
        for call in 1..=2 {
            let stale = env.call_method(player1.object.as_obj(), "hashCode", "()I", &[]);
            let thrown = env.exception_occurred().unwrap();
            env.exception_clear().unwrap();
            assert!(
                !thrown.is_null() && stale.is_err(),
                "world 1's player answered after its server stopped: {stale:?}"
            );
            let class = env.get_object_class(&thrown).unwrap();
            let name = env
                .call_method(&class, "getName", "()Ljava/lang/String;", &[])
                .and_then(|v| v.l())
                .unwrap();
            let name: String = env.get_string(&JString::from(name)).unwrap().into();
            assert_eq!(name, "decaf.rt.Refused", "world 1's stale call threw");
            assert_eq!(
                refusals(),
                before + call,
                "each stale call counts one refusal"
            );
        }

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
            list1,
            player1,
            list2,
            player2,
            level1,
            level2,
            conn1,
            conn2,
            dispatcher1,
            dispatcher2,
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
        let before = refusals();
        with(|s| s.start_server(false))?;
        assert_eq!(refusals() - before, 1, "a later real start must count once");
        assert!(!session_pinned(&overworld()));
        drop(session);
        Ok(())
    });
}

/// The transients that are no server's (r22 second read B4) outlive a restart: `Stats.ITEM_*`
/// (one `StatType` per class loader, `Stats.<clinit>`), a `Stat` that `StatType.get` keeps,
/// `Bees.EMPTY` (a static constant) and the client's frame pick (`Minecraft.hitResult`). Each
/// is the same Java object in world 1, between the worlds and in world 2, and reading it costs
/// nothing at any point. The server's own transient (a player's connection) is the control: it
/// is refused between the worlds.
#[test]
fn what_is_no_servers_is_the_same_object_after_a_restart() {
    if in_child("bridge::player_tests::what_is_no_servers_is_the_same_object_after_a_restart") {
        return;
    }
    with_vm("restart-identity", |env| {
        let transient = |key: &str| Value::Host(HostRef::new(HostKind::GameTransient, key));
        let families = [
            (
                transient("game/stat-type/minecraft:used"),
                "Lnet/minecraft/stats/StatType;",
                "Stats.ITEM_USED",
            ),
            (
                transient("game/stat/minecraft:used/minecraft:stone"),
                "Lnet/minecraft/stats/Stat;",
                "ITEM_USED.get(STONE)",
            ),
            (
                transient("game/bees/EMPTY"),
                "Lnet/minecraft/world/item/component/Bees;",
                "Bees.EMPTY",
            ),
            (
                transient("game/hit-result/miss/0.5,64.0,0.5"),
                "Lnet/minecraft/world/phys/HitResult;",
                "the client's hit result",
            ),
        ];
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        let first: Vec<Crossed> = families
            .iter()
            .map(|(value, descriptor, _)| cross(env, value, descriptor))
            .collect();
        let conn = cross(env, &connection(), CONNECTION);
        let counted = || refusals() + with(|s| s.backend.host().unknown_host_call_count());

        // World 1 stops: only the connection is let go of.
        assert_eq!(with(|s| s.end_server()), 1, "only the connection ends");
        let before = counted();
        for ((value, descriptor, what), first) in families.iter().zip(&first) {
            let gap = try_cross(env, value, descriptor)
                .unwrap_or_else(|reason| panic!("{what} refused between the worlds: {reason}"));
            assert!(
                same(env, &gap.object, &first.object),
                "{what} is a new object between the worlds"
            );
        }
        assert_eq!(counted(), before, "reading them between the worlds counted");
        assert!(
            try_cross(env, &connection(), CONNECTION).is_err(),
            "the server's connection crossed between the worlds"
        );

        // A stopped server's handle that got in by a route the crossing check does not see
        // (none does today; `install_constructor` refuses one too) is let go of when the next
        // server starts (re-review §5, END_START).
        let stray = player(9, 0, 9);
        with(|s| {
            s.backend.host().retain(&stray);
            // A slot no crossing in this test reaches, under a generation of its own.
            s.handles
                .insert((1_i64 << 40) | 60_000, stray.clone(), false);
        });
        assert!(with(|s| s.handles.id(&stray).is_some()));

        // World 2: the very same objects, nothing counted.
        with(|s| s.start_server(false))?;
        assert!(
            with(|s| s.handles.id(&stray).is_none()),
            "the next start kept a stopped server's handle"
        );
        let before = counted();
        for ((value, descriptor, what), first) in families.iter().zip(&first) {
            let again = cross(env, value, descriptor);
            assert!(
                same(env, &again.object, &first.object),
                "{what} is a new object in world 2"
            );
        }
        assert_eq!(counted(), before, "reading them in world 2 counted");
        drop((first, conn));
        drop(session);
        Ok(())
    });
}

/// What the dispatch thread sees from Java (threads Stage 0): its name, and a Java thread the
/// bridge never admitted asking for its counted total.
const WORLD_THREADS_PROBE: &str = r#"package decaf.rt;

import decaf.rt.mixin.Counted;
import java.util.concurrent.atomic.AtomicReference;

public final class WorldThreadsProbe {
    public static String name() { return Thread.currentThread().getName(); }

    public static String offThreadTotal() throws InterruptedException {
        AtomicReference<String> out = new AtomicReference<>();
        Thread t = new Thread(() -> {
            try {
                out.set("returned:" + Counted.total());
            } catch (Throwable e) {
                out.set(e.getClass().getName());
            }
        }, "world-threads-off");
        t.start();
        t.join();
        return out.get();
    }
} // WorldThreadsProbe
"#;

fn thread_name(env: &mut JNIEnv) -> String {
    let name = env
        .call_static_method(
            "decaf/rt/WorldThreadsProbe",
            "name",
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .unwrap();
    env.get_string(&JString::from(name)).unwrap().into()
}

/// `Counted.total()` as the weaver reads it: the dispatch thread's counted calls this session.
fn counted_total(env: &mut JNIEnv) -> i64 {
    env.call_static_method("decaf/rt/mixin/Counted", "total", "()J", &[])
        .and_then(|v| v.j())
        .unwrap()
}

/// `Boundary.refusalCount()`: the refusals raised to Java on this thread this session.
fn refusal_window(env: &mut JNIEnv) -> i32 {
    env.call_static_method("decaf/rt/sandbox/Boundary", "refusalCount", "()I", &[])
        .and_then(|v| v.i())
        .unwrap()
}

/// The dispatch context and the per-context ledger must agree with the Java windows.
fn ledger_contexts() -> (usize, usize, u64, bool) {
    with(|s| {
        let ledger = s.ledger.lock().unwrap();
        let mine = super::current_exec_context();
        assert_eq!(mine, super::ExecContextId::Thread(0));
        assert!(ledger.context_refusals.contains_key(&mine));
        (
            ledger.context_refusals.len(),
            ledger.context_counted.len(),
            ledger.context_counted.get(&mine).copied().unwrap_or(0),
            ledger.closed,
        )
    })
}

/// Two worlds in one session (r22's `end_server`/`start_server` inside threads Stage 0's session
/// open and close). A world is not a session: stopping world 1 and starting world 2 leaves the
/// dispatch thread named `"main"` (M23), keeps the session's id and ledger, and keeps this
/// thread's windows, so world 2 starts with world 1's counted total (`Counted.total()`) and
/// world 1's raised refusal (`Boundary.refusalCount()`/`refusalAt`) still in them. The refusals
/// the bridge makes for the embedder between and in the worlds (a stopped server or the other
/// kind named) are the verdict's (`State::refusals`): raised to no Java code and no host call,
/// they move neither window. A server's start admits no other thread, and closing the session
/// still restores the thread's own name.
#[test]
fn two_worlds_in_one_session_keep_the_dispatch_threads_stage0_state() {
    if in_child(
        "bridge::player_tests::two_worlds_in_one_session_keep_the_dispatch_threads_stage0_state",
    ) {
        return;
    }
    with_vm("two-worlds-threads", |env| {
        crate::mixin::register(env)?;
        let before_session = thread_name(env);
        assert!(before_session.starts_with("Thread-"), "{before_session}");
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        let (session_id, ledger) = with(|s| (s.session_id, std::sync::Arc::clone(&s.ledger)));

        // World 1: its list and player cross, one call is counted on this thread (as a mod's
        // skipped trusted call is), and one refusal is raised to Java on it.
        assert_eq!(thread_name(env), "main", "world 1");
        let list1 = cross(env, &player_list(), PLAYER_LIST);
        let player1 = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        let total_before = counted_total(env);
        let (owner, name, desc) = (
            env.new_string("java/lang/Thread").unwrap(),
            env.new_string("world1Call").unwrap(),
            env.new_string("()V").unwrap(),
        );
        env.call_static_method(
            "decaf/rt/sandbox/Boundary",
            "countTrusted",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
            &[
                JValue::Object(&owner),
                JValue::Object(&name),
                JValue::Object(&desc),
            ],
        )
        .unwrap();
        let world1_total = counted_total(env);
        assert_eq!(world1_total, total_before + 1, "world 1's counted call");
        let message = env.new_string("world 1's refusal").unwrap();
        env.call_static_method(
            "decaf/rt/sandbox/Boundary",
            "logRefusal",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&message)],
        )
        .unwrap();
        let world1_window = refusal_window(env);
        assert_eq!(world1_window, 1, "world 1's window");
        assert_eq!(
            ledger_contexts(),
            (1, 1, world1_total as u64, false),
            "world 1's ledger: one thread, this one"
        );

        // World 1 stops. Between the worlds the thread is still the session's "main"; a stopped
        // server named again is the verdict's refusal, and neither window moves.
        assert_eq!(with(|s| s.end_server()), 2, "world 1's handles");
        assert_eq!(thread_name(env), "main", "between the worlds");
        let before = refusals();
        assert!(with(|s| s.set_player_list_class(false)).is_err());
        assert_eq!(refusals() - before, 1, "the refusal between the worlds");
        assert_eq!(
            (counted_total(env), refusal_window(env)),
            (world1_total, world1_window),
            "between the worlds"
        );

        // World 2 starts in the same session: new objects, the same id and ledger, and this
        // thread's windows carried on, world 1's raised refusal still its first.
        with(|s| s.start_server(false))?;
        let list2 = cross(env, &player_list(), PLAYER_LIST);
        let player2 = cross(env, &player(1, 0, 42), SERVER_PLAYER);
        assert!(!same(env, &list2.object, &list1.object), "world 2's list");
        assert!(
            !same(env, &player2.object, &player1.object),
            "world 2's player"
        );
        assert_eq!(thread_name(env), "main", "world 2");
        assert_eq!(with(|s| s.session_id), session_id, "world 2's session");
        assert!(
            with(|s| std::sync::Arc::ptr_eq(&s.ledger, &ledger)),
            "world 2 got a new ledger"
        );
        let before = refusals();
        assert!(with(|s| s.set_player_list_class(true)).is_err());
        assert_eq!(refusals() - before, 1, "world 2's other kind");
        let world2_total = counted_total(env);
        assert_eq!(world2_total, world1_total, "world 2's counted total");
        assert_eq!(refusal_window(env), world1_window, "world 2's window");
        let first = env
            .call_static_method(
                "decaf/rt/sandbox/Boundary",
                "refusalAt",
                "(I)Ljava/lang/String;",
                &[JValue::Int(0)],
            )
            .and_then(|v| v.l())
            .unwrap();
        let first: String = env.get_string(&JString::from(first)).unwrap().into();
        assert!(first.contains("world 1's refusal"), "{first}");
        assert_eq!(
            ledger_contexts(),
            (1, 1, world2_total as u64, false),
            "world 2's ledger: one thread, this one"
        );
        assert_eq!(
            (outside_context_refusals(), reentrant_refusals()),
            (0, 0),
            "world 2's outside and reentrant counts"
        );

        // Starting world 2 admitted no other thread: one asking for its total is refused and
        // counted outside the context, and this thread's total does not move.
        let off = env
            .call_static_method(
                "decaf/rt/WorldThreadsProbe",
                "offThreadTotal",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .unwrap();
        let off: String = env.get_string(&JString::from(off)).unwrap().into();
        assert_eq!(off, "decaf.rt.Refused", "an un-admitted thread in world 2");
        assert_eq!(
            outside_context_refusals(),
            1,
            "the un-admitted thread's call"
        );
        assert_eq!(
            counted_total(env),
            world2_total,
            "another thread moved this one's total"
        );

        drop((list1, player1, list2, player2));
        drop(session);
        assert!(
            ledger.lock().unwrap().closed,
            "closing the session closes its ledger"
        );
        assert_eq!(
            thread_name(env),
            before_session,
            "closing restores the thread's name"
        );
        Ok(())
    });
}

/// A server's list that crossed before the server was named (r22 review M3) is a carrier of
/// `PlayerList`, and stays that object: naming the server then is refused and counted, so the
/// list is never pinned as the exact class it is not, and keeps crossing as the same carrier.
/// The next server (after `end_server`) names its own list as usual.
#[test]
fn a_list_that_crossed_unnamed_stays_a_carrier() {
    if in_child("bridge::player_tests::a_list_that_crossed_unnamed_stays_a_carrier") {
        return;
    }
    with_vm("unnamed-list", |env| {
        const LIST: &str = "net.minecraft.client.server.IntegratedPlayerList";
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let carrier = cross(env, &player_list(), PLAYER_LIST);
        assert_ne!(carrier.class, LIST);
        let before = refusals();
        let refused = with(|s| s.start_server(false)).unwrap_err();
        assert!(refused.contains("carrier"), "{refused}");
        assert_eq!(refusals() - before, 1, "the refusal was not counted");
        assert!(
            !session_pinned(&player_list()),
            "the carrier was pinned as the server's exact list"
        );
        let again = cross(env, &player_list(), PLAYER_LIST);
        assert!(
            same(env, &again.object, &carrier.object),
            "the list became another object"
        );
        assert_ne!(again.class, LIST);
        assert!(!session_pinned(&player_list()));
        drop((carrier, again));

        // The next server is named before its list crosses: its exact class, pinned.
        with(|s| s.end_server());
        with(|s| s.start_server(false))?;
        let next = cross(env, &player_list(), PLAYER_LIST);
        assert_eq!(next.class, LIST);
        assert!(session_pinned(&player_list()));
        drop(next);
        drop(session);
        Ok(())
    });
}

fn collection_method(key: &str, name: &str) -> Value {
    use horizon_native_java::{Host, MethodRef};
    let (kind, owner, descriptor) = match name {
        "getAllLevels" => (
            HostKind::GameSingleton,
            "net/minecraft/server/MinecraftServer",
            "()Ljava/lang/Iterable;",
        ),
        "getPlayers" => (
            HostKind::GameSingleton,
            "net/minecraft/server/players/PlayerList",
            "()Ljava/util/List;",
        ),
        _ => (
            HostKind::GameLevel,
            "net/minecraft/server/level/ServerLevel",
            "()Ljava/util/List;",
        ),
    };
    with(|s| {
        let receiver = s
            .backend
            .host()
            .scope_server_level(Value::Host(HostRef::new(kind, key)));
        s.backend
            .host()
            .invoke_instance(
                &MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
                &receiver,
                &[],
            )
            .unwrap()
    })
}

fn object_method(env: &mut JNIEnv, receiver: &GlobalRef, name: &str, desc: &str) -> GlobalRef {
    let local = env
        .call_method(receiver, name, desc, &[])
        .and_then(|v| v.l())
        .unwrap_or_else(|e| {
            let _ = env.exception_describe();
            panic!("{name}: {e:?}")
        });
    let obj = env.new_global_ref(&local).unwrap();
    env.delete_local_ref(local).unwrap();
    obj
}

/// What `List.copyOf(server.getPlayerList().getPlayers())` does in a tick listener.
#[test]
fn a_ticks_player_list_copies_to_the_same_players_in_order() {
    if in_child("bridge::player_tests::a_ticks_player_list_copies_to_the_same_players_in_order") {
        return;
    }
    with_vm("player-array", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent,
        };
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        let listed = |uuid, entity_id| FacadePlayer {
            uuid,
            name: format!("p{entity_id}"),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(entity_id),
            session: 1,
            life: 0,
        };
        let facade = EventFacade {
            players: vec![listed(UUID, 42), listed(3, 7)],
            players_in_order: true,
            ..EventFacade::default()
        };
        with(|s| {
            s.backend
                .host()
                .set_game_event_firing(Some(EventFiring::new(
                    GameEvent::ServerTickEnd,
                    facade.into(),
                    EventContext::default(),
                )));
        });
        let view = cross(
            env,
            &collection_method("game/player-list", "getPlayers"),
            "Ljava/util/List;",
        );
        let first = object_method(env, &view.object, "toArray", "()[Ljava/lang/Object;");
        let second = object_method(env, &view.object, "toArray", "()[Ljava/lang/Object;");
        assert!(!same(env, &first, &second));
        drop((first, second));
        let copy = env
            .call_static_method(
                "java/util/List",
                "copyOf",
                "(Ljava/util/Collection;)Ljava/util/List;",
                &[JValue::Object(view.object.as_obj())],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let copy = env.new_global_ref(&copy).unwrap();
        let live = object_method(env, &view.object, "iterator", "()Ljava/util/Iterator;");
        let copied = object_method(env, &copy, "iterator", "()Ljava/util/Iterator;");
        for _ in 0..2 {
            let a = object_method(env, &live, "next", "()Ljava/lang/Object;");
            let b = object_method(env, &copied, "next", "()Ljava/lang/Object;");
            assert!(same(env, &a, &b));
        }
        let more = env.call_method(&copied, "hasNext", "()Z", &[]).unwrap();
        assert!(!more.z().unwrap());
        assert_eq!(refusals(), 0);
        assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
        // A retained list cannot use the preceding tick's snapshot.
        with(|s| s.backend.host().set_game_event_firing(None));
        assert!(
            env.call_method(
                view.object.as_obj(),
                "toArray",
                "()[Ljava/lang/Object;",
                &[]
            )
            .is_err()
        );
        let error = crate::java_error(env);
        assert!(error.contains("Refused"), "{error}");
        assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 1);
        drop((view, copy, live, copied));
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_level_views_own_only_their_closed_members() {
    if in_child("bridge::player_tests::ma3_level_views_own_only_their_closed_members") {
        return;
    }
    with_vm("ma3-views", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, GameEvent, ServerLevels,
        };
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        let levels = ServerLevels {
            epoch: 8,
            ordered: vec![
                ("minecraft:the_nether".into(), 0),
                ("minecraft:overworld".into(), 0),
            ],
        };
        state.start_server(false)?;
        let session = install(state);
        with(|s| {
            s.backend
                .host()
                .set_game_event_firing(Some(EventFiring::new(
                    GameEvent::ServerStopping,
                    EventFacade::default().into(),
                    EventContext::default(),
                )));
        });
        super::set_server_levels(env, Some(&levels))?;
        let nether = cross(
            env,
            &Value::Host(HostRef::new(
                HostKind::GameLevel,
                "game/level/minecraft:the_nether",
            )),
            SERVER_LEVEL,
        );
        let overworld1 = cross(env, &overworld(), SERVER_LEVEL);
        let view = cross(
            env,
            &collection_method("game/server", "getAllLevels"),
            "Ljava/lang/Iterable;",
        );
        let players = cross(
            env,
            &collection_method("game/player-list", "getPlayers"),
            "Ljava/util/List;",
        );
        let local = cross(
            env,
            &collection_method("game/level/minecraft:overworld", "players"),
            "Ljava/util/List;",
        );
        let iter = |env: &mut JNIEnv, v: &GlobalRef| {
            object_method(env, v, "iterator", "()Ljava/util/Iterator;")
        };
        let next =
            |env: &mut JNIEnv, v: &GlobalRef| object_method(env, v, "next", "()Ljava/lang/Object;");
        let cursor = iter(env, &view.object);
        let held = iter(env, &local.object);
        let live = next(env, &cursor);
        assert!(same(env, &live, &nether.object));
        drop(live);
        assert_eq!(refusals(), 0);
        let counts = || with(|s| s.backend.host().unknown_host_call_count());
        assert_eq!(counts(), 0);
        super::begin_server_stopped(env, Some(&levels))?;
        super::begin_server_stopped(env, None)?;
        let fresh = cross(
            env,
            &collection_method("game/server", "getAllLevels"),
            "Ljava/lang/Iterable;",
        );
        assert!(same(env, &fresh.object, &view.object));
        let fresh_cursor = iter(env, &fresh.object);
        let first = next(env, &fresh_cursor);
        drop(fresh_cursor);
        assert!(same(env, &first, &nether.object));
        drop((first, fresh));
        let check_players = |env: &mut JNIEnv| {
            let before = counts();
            for p in [&players.object, &local.object] {
                let _ = env.call_method(p, "size", "()I", &[]);
                env.exception_clear().unwrap();
            }
            let _ = env.call_method(&held, "hasNext", "()Z", &[]);
            env.exception_clear().unwrap();
            assert_eq!(counts() - before, 3, "retained players and cursor");
        };
        check_players(env);
        assert!(hand_back(env, &overworld1.object).is_err());
        with(|s| s.end_server());
        assert!(with(|s| s.handles.id(&overworld()).is_none()));
        assert!(try_cross(env, &overworld(), SERVER_LEVEL).is_err());
        check_players(env);
        let weak = env
            .new_weak_ref(overworld1.object.as_obj())
            .unwrap()
            .unwrap();
        drop((nether, overworld1, view));
        gc(env);
        assert!(
            !weak.is_garbage_collected(env).unwrap(),
            "iterator dropped the closed level"
        );
        let level = next(env, &cursor);
        assert!(same(
            env,
            &weak.upgrade_global(env).unwrap().unwrap(),
            &level
        ));
        assert!(hand_back(env, &level).is_err());
        let before = refusals();
        assert!(
            env.call_method(
                &level,
                "equals",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(&level)]
            )
            .is_err()
        );
        env.exception_clear().unwrap();
        assert_eq!(refusals(), before + 1);
        with(|s| s.start_server(false))?;
        let new = cross(env, &overworld(), SERVER_LEVEL);
        assert!(!same(env, &level, &new.object));
        let before = counts();
        let _ = env.call_method(&cursor, "hasNext", "()Z", &[]);
        env.exception_clear().unwrap();
        assert_eq!(
            counts(),
            before + 1,
            "stale iterator reactivated at restart"
        );
        drop(level);
        gc(env);
        assert!(
            weak.is_garbage_collected(env).unwrap(),
            "restart kept the old array"
        );
        drop((session, cursor));
        Ok(())
    });
}

#[test]
fn ma3_failed_open_seals_unknown_without_synthesizing_a_start() {
    if in_child("bridge::player_tests::ma3_failed_open_seals_unknown_without_synthesizing_a_start")
    {
        return;
    }
    with_vm("ma3-failed", |env| {
        let state = State::try_new(StdHost::with_counted_history(), facts())?;
        let session = install(state);
        for _ in 0..2 {
            super::begin_server_stopped(env, None)?;
            assert!(with(|s| s.backend.host().server_level_members().is_none()));
            with(|s| s.end_server());
        }
        assert_eq!(with(|s| s.servers_started), 0);
        assert_eq!(refusals(), 0);
        with(|s| s.start_server(false))?;
        assert_eq!(
            refusals(),
            1,
            "a failed open still precedes the next integrated start"
        );
        assert_eq!(
            with(|s| s.refusals.last().cloned()).as_deref(),
            Some(horizon_native_java::SECOND_SERVER)
        );
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_gap_drops_members_with_the_last_java_owner() {
    if in_child("bridge::player_tests::ma3_gap_drops_members_with_the_last_java_owner") {
        return;
    }
    with_vm("ma3-owners", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, GameEvent, ServerLevels,
        };
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        let levels = ServerLevels {
            epoch: 19,
            ordered: vec![("minecraft:overworld".into(), 0)],
        };
        state.start_server(false)?;
        let session = install(state);
        with(|s| {
            s.backend
                .host()
                .set_game_event_firing(Some(EventFiring::new(
                    GameEvent::ServerStopping,
                    EventFacade::default().into(),
                    EventContext::default(),
                )));
        });
        super::set_server_levels(env, Some(&levels))?;
        let world = cross(env, &overworld(), SERVER_LEVEL);
        let weak = env.new_weak_ref(world.object.as_obj()).unwrap().unwrap();
        let view = cross(
            env,
            &collection_method("game/server", "getAllLevels"),
            "Ljava/lang/Iterable;",
        );
        super::begin_server_stopped(env, Some(&levels))?;
        with(|s| s.end_server());
        drop(world);
        gc(env);
        assert!(
            !weak.is_garbage_collected(env).unwrap(),
            "held map lost its member"
        );
        let iter = object_method(env, &view.object, "iterator", "()Ljava/util/Iterator;");
        let member = object_method(env, &iter, "next", "()Ljava/lang/Object;");
        assert!(same(
            env,
            &member,
            &weak.upgrade_global(env).unwrap().unwrap()
        ));
        drop((member, view, iter));
        gc(env);
        assert!(
            weak.is_garbage_collected(env).unwrap(),
            "a bridge pin outlived every holder"
        );
        assert_eq!(refusals(), 0);
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_cold_first_level_after_a_verified_empty_start() {
    if in_child("bridge::player_tests::ma3_cold_first_level_after_a_verified_empty_start") {
        return;
    }
    with_vm("ma3-cold", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, GameEvent, ServerLevels,
        };
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(true)?;
        let session = install(state);
        let empty = ServerLevels {
            epoch: 0,
            ordered: vec![],
        };
        let proof = ServerLevels {
            epoch: 42,
            ordered: vec![("minecraft:overworld".into(), 0)],
        };
        with(|s| {
            s.backend
                .host()
                .set_game_event_firing(Some(EventFiring::new(
                    GameEvent::ServerStarting,
                    EventFacade::default().into(),
                    EventContext::default(),
                )))
        });
        super::set_server_levels(env, Some(&empty))?;
        let view = cross(
            env,
            &collection_method("game/server", "getAllLevels"),
            "Ljava/lang/Iterable;",
        );
        assert_eq!(
            env.call_method(&view.object, "size", "()I", &[])
                .unwrap()
                .i()
                .unwrap(),
            0
        );
        let class = "net/minecraft/server/level/ServerLevel";
        assert!(!with(|s| s.initialized.contains(class)));
        let visit = super::set_server_levels(env, Some(&proof));
        assert!(visit.is_ok(), "cold level visit failed: {visit:?}");
        assert!(with(|s| s.initialized.contains(class)));
        assert_eq!(reentrant_refusals(), 0);
        let world = cross(env, &overworld(), SERVER_LEVEL);
        super::begin_server_stopped(env, Some(&proof))?;
        super::set_server_levels(env, Some(&empty))?;
        let cursor = object_method(env, &view.object, "iterator", "()Ljava/util/Iterator;");
        let closed = object_method(env, &cursor, "next", "()Ljava/lang/Object;");
        assert!(same(env, &closed, &world.object));
        assert!(try_cross(env, &overworld(), SERVER_LEVEL).is_err());
        assert!(hand_back(env, &closed).is_err());
        assert_eq!(refusals(), 0);
        drop(session);
        Ok(())
    });
}

const TYPED_PROBE: &str = r#"package decaf.rt;

import decaf.rt.sandbox.ClassInputs;
import decaf.rt.sandbox.Rewrite;
import java.lang.classfile.*;
import java.lang.invoke.MethodHandles;
import java.util.Iterator;
import net.minecraft.server.level.ServerLevel;

public class TypedProbe {
    public static void install() throws Exception {
        var cf = ClassFile.of();
        var rewrite = new Rewrite(new ClassInputs(n -> null));
        try (var in = TypedProbe.class.getResourceAsStream("TypedLoop.class")) {
            var model = cf.parse(in.readAllBytes());
            rewrite.forClass(model);
            byte[] guarded = cf.transformClass(model, ClassTransform.transformingMethodBodies(
                (builder, element) -> {
                    if (!rewrite.rewrite(builder, element)) builder.with(element);
                }));
            if (!new String(guarded, java.nio.charset.StandardCharsets.ISO_8859_1).contains("checkCast"))
                throw new AssertionError("missing cast guard");
            MethodHandles.lookup().defineClass(guarded);
        } finally { Rewrite.clearSuperclass(); }
    } // install
} // TypedProbe

class TypedLoop {
    public static boolean read(Iterable<ServerLevel> levels, Object expected) {
        ServerLevel element = levels.iterator().next();
        if (element != expected) return false;
        int n = 0;
        for (ServerLevel level : levels) {
            if (level != expected) return false;
            n++;
        } // loop
        return n == 1;
    } // read
} // TypedLoop
"#;

fn ma3_world(epoch: u64) -> horizon_native_java::ServerLevels {
    horizon_native_java::ServerLevels {
        epoch,
        ordered: vec![("minecraft:overworld".into(), 0)],
    }
}
fn ma3_fire() {
    use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
    with(|s| {
        s.backend
            .host()
            .set_game_event_firing(Some(EventFiring::new(
                GameEvent::ServerStopping,
                EventFacade::default().into(),
                EventContext::default(),
            )))
    });
}
fn ma3_view(env: &mut JNIEnv) -> Crossed {
    cross(
        env,
        &collection_method("game/server", "getAllLevels"),
        "Ljava/lang/Iterable;",
    )
}

#[test]
fn ma3_rewritten_assignment_and_loop_keep_references_after_stop() {
    if in_child(
        "bridge::player_tests::ma3_rewritten_assignment_and_loop_keep_references_after_stop",
    ) {
        return;
    }
    with_vm("ma3-typed", |env| {
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        ma3_fire();
        super::set_server_levels(env, Some(&ma3_world(41)))?;
        let view = ma3_view(env);
        let level = cross(env, &overworld(), SERVER_LEVEL);
        env.call_static_method("decaf/rt/TypedProbe", "install", "()V", &[])
            .unwrap_or_else(|e| {
                let _ = env.exception_describe();
                panic!("rewrite: {e:?}")
            });
        for phase in ["live", "stopped", "gap"] {
            match phase {
                "stopped" => super::begin_server_stopped(env, Some(&ma3_world(41)))?,
                "gap" => {
                    with(|s| s.end_server());
                }
                _ => {}
            }
            let before = refusals();
            let read = env
                .call_static_method(
                    "decaf/rt/TypedLoop",
                    "read",
                    "(Ljava/lang/Iterable;Ljava/lang/Object;)Z",
                    &[JValue::Object(&view.object), JValue::Object(&level.object)],
                )
                .and_then(|v| v.z());
            if read.is_err() {
                let _ = env.exception_describe();
            }
            assert_eq!(read.ok(), Some(true), "typed loop during {phase}");
            assert_eq!(refusals(), before);
            assert_eq!(with(|s| s.backend.host().unknown_host_call_count()), 0);
            if phase != "live" {
                assert!(hand_back(env, &level.object).is_err());
                assert!(
                    env.call_method(
                        &level.object,
                        "equals",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&level.object)]
                    )
                    .is_err()
                );
                env.exception_clear().unwrap();
                assert_eq!(refusals(), before + 1);
            }
        }
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_missed_stop_retires_levels_in_either_crossing_order() {
    if in_child("bridge::player_tests::ma3_missed_stop_retires_levels_in_either_crossing_order") {
        return;
    }
    with_vm("ma3-missed", |env| {
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        for epoch in [1, 3] {
            ma3_fire();
            super::set_server_levels(env, Some(&ma3_world(epoch)))?;
            let server = Value::Host(HostRef::new(HostKind::GameSingleton, "game/server"));
            let ty = "Lnet/minecraft/server/MinecraftServer;";
            let old_server = cross(env, &server, ty);
            let stamped = hand_back(env, &old_server.object).unwrap();
            let old_list = cross(env, &player_list(), PLAYER_LIST);
            let early = (epoch == 1).then(|| cross(env, &overworld(), SERVER_LEVEL));
            let view = ma3_view(env);
            let old = cross(env, &overworld(), SERVER_LEVEL);
            let cursor = object_method(env, &view.object, "iterator", "()Ljava/util/Iterator;");
            let before = refusals();
            with(|s| s.start_server(false))?;
            assert_eq!(refusals(), before + 1);
            assert!(
                with(|s| s.handles.id(&overworld()).is_none()),
                "old level survived a missed stop"
            );
            assert!(hand_back(env, &old.object).is_err());
            ma3_fire();
            super::set_server_levels(env, Some(&ma3_world(epoch + 1)))?;
            assert!(
                hand_back(env, &old_server.object).is_err(),
                "old server survived a missed stop"
            );
            assert!(
                try_cross(env, &stamped, ty).is_err(),
                "a stale Rust alias encoded as the new server"
            );
            let new_server = cross(env, &server, ty);
            assert!(
                !same(env, &old_server.object, &new_server.object),
                "a missed stop reused the server"
            );
            assert!(hand_back(env, &old_list.object).is_err());
            let new_list = cross(env, &player_list(), PLAYER_LIST);
            assert!(!same(env, &old_list.object, &new_list.object));
            let next = ma3_view(env);
            let iter = object_method(env, &next.object, "iterator", "()Ljava/util/Iterator;");
            let fresh = object_method(env, &iter, "next", "()Ljava/lang/Object;");
            let tick = cross(env, &overworld(), SERVER_LEVEL);
            assert!(same(env, &fresh, &tick.object));
            assert!(!same(env, &fresh, &old.object));
            let before = with(|s| s.backend.host().unknown_host_call_count());
            let _ = env.call_method(&cursor, "hasNext", "()Z", &[]);
            env.exception_clear().unwrap();
            assert_eq!(
                with(|s| s.backend.host().unknown_host_call_count()),
                before + 1
            );
            drop(early);
            with(|s| s.end_server());
            with(|s| s.start_server(false))?;
        }
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_failed_attempt_after_ended_world_has_its_own_server() {
    if in_child("bridge::player_tests::ma3_failed_attempt_after_ended_world_has_its_own_server") {
        return;
    }
    with_vm("ma3-failed-after", |env| {
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        for epoch in [21, 22] {
            with(|s| s.start_server(false))?;
            ma3_fire();
            let mut proof = ma3_world(epoch);
            if epoch == 22 {
                proof.ordered.clear();
            }
            super::set_server_levels(env, Some(&proof))?;
            let server = Value::Host(HostRef::new(HostKind::GameSingleton, "game/server"));
            let ty = "Lnet/minecraft/server/MinecraftServer;";
            let a = cross(env, &server, ty);
            let held = ma3_view(env);
            super::begin_server_stopped(env, Some(&proof))?;
            with(|s| s.end_server());
            let starts = with(|s| s.servers_started);
            let before = refusals();
            for _ in 0..2 {
                super::begin_failed_server_stopped(env)?;
            }
            ma3_fire();
            assert_eq!(with(|s| s.servers_started), starts);
            assert_eq!(refusals(), before);
            let b = cross(env, &server, ty);
            assert!(!same(env, &a.object, &b.object));
            assert!(hand_back(env, &a.object).is_err());
            assert!(hand_back(env, &b.object).is_ok());
            let count = || with(|s| s.backend.host().unknown_host_call_count());
            let old = count();
            let _ = env.call_method(&b.object, "getAllLevels", "()Ljava/lang/Iterable;", &[]);
            env.exception_clear().unwrap();
            assert_eq!(count(), old + 1, "fresh failed-open read");
            let _ = env.call_method(&held.object, "size", "()I", &[]);
            env.exception_clear().unwrap();
            assert_eq!(count(), old + 2, "retained failed-open read");
            with(|s| s.end_server());
        }
        let before = refusals();
        with(|s| s.start_server(false))?;
        assert_eq!(refusals(), before + 1);
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_failed_initializer_counts_once_and_discards_evidence() {
    if in_child("bridge::player_tests::ma3_failed_initializer_counts_once_and_discards_evidence") {
        return;
    }
    with_vm("ma3-throw", |env| {
        let mut state = State::try_new(StdHost::with_counted_history(), facts())?;
        state.start_server(false)?;
        let session = install(state);
        ma3_fire();
        let empty = horizon_native_java::ServerLevels {
            epoch: 0,
            ordered: vec![],
        };
        super::set_server_levels(env, Some(&empty))?;
        let view = ma3_view(env);
        assert!(super::set_server_levels(env, Some(&ma3_world(42))).is_err());
        let thrown = env.exception_occurred().unwrap();
        env.exception_clear().unwrap();
        assert!(
            env.is_instance_of(thrown, "java/lang/ExceptionInInitializerError")
                .unwrap()
        );
        assert_eq!(refusals(), 1);
        assert_eq!(reentrant_refusals(), 0);
        assert!(with(|s| s.backend.host().server_level_members().is_none()));
        let before = with(|s| s.backend.host().unknown_host_call_count());
        let _ = env.call_method(&view.object, "size", "()I", &[]);
        env.exception_clear().unwrap();
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()),
            before + 1
        );
        super::set_server_levels(env, Some(&empty))?;
        assert_eq!(
            env.call_method(&view.object, "size", "()I", &[])
                .unwrap()
                .i()
                .unwrap(),
            0
        );
        super::begin_server_stopped(env, None)?;
        with(|s| s.end_server());
        assert_eq!(refusals(), 1);
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_fresh_map_member_does_not_inherit_the_previous_clock() {
    if in_child("bridge::player_tests::ma3_fresh_map_member_does_not_inherit_the_previous_clock") {
        return;
    }
    with_vm("ma3-clock", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, FacadeLevel, GameEvent, ServerLevels,
        };
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let end = "minecraft:the_end";
        let fire = |clock: Option<i64>| {
            let mut facade = EventFacade::default();
            let mut context = EventContext::default();
            let event = if let Some(game_time) = clock {
                facade.levels.push(FacadeLevel {
                    id: end.into(),
                    game_time,
                    ..Default::default()
                });
                context.level = Some(end.into());
                GameEvent::LevelTickStart
            } else {
                GameEvent::ServerStarted
            };
            with(|s| {
                s.backend
                    .host()
                    .set_game_event_firing(Some(EventFiring::new(event, facade.into(), context)))
            });
        };
        let start = |env: &mut JNIEnv, epoch| -> Result<(), String> {
            with(|s| s.start_server(false))?;
            super::set_server_levels(
                env,
                Some(&ServerLevels {
                    epoch,
                    ordered: vec![(end.into(), 0)],
                }),
            )
        };
        let time = |env: &mut JNIEnv, level: &GlobalRef| {
            let answer = env
                .call_method(level, "getGameTime", "()J", &[])
                .and_then(|v| v.j());
            env.exception_clear().unwrap();
            answer.ok()
        };
        let count = || with(|s| s.backend.host().unknown_host_call_count());
        start(env, 41)?;
        fire(Some(101));
        let tick = StdHost::server_level_handle(end);
        let old = cross(env, &tick, SERVER_LEVEL);
        assert_eq!(time(env, &old.object), Some(101));
        assert_eq!((count(), refusals()), (0, 0));
        start(env, 42)?;
        fire(None);
        let map = ma3_view(env);
        let iter = object_method(env, &map.object, "iterator", "()Ljava/util/Iterator;");
        let fresh = object_method(env, &iter, "next", "()Ljava/lang/Object;");
        assert!(!same(env, &old.object, &fresh));
        assert_eq!((count(), refusals()), (0, 1));
        let answer = time(env, &fresh);
        assert_ne!(answer, Some(101), "B read A's clock after a missed stop");
        assert_eq!(
            (count(), refusals()),
            (1, 1),
            "B's missing clock must count exactly once"
        );
        fire(Some(902));
        let current = cross(env, &tick, SERVER_LEVEL);
        assert!(same(env, &fresh, &current.object));
        assert_eq!(time(env, &fresh), Some(902));
        assert_eq!((count(), refusals()), (1, 1));
        assert_eq!(time(env, &old.object), None);
        assert_eq!((count(), refusals()), (1, 2));
        drop(session);
        Ok(())
    });
}

#[test]
fn ma3_failed_b_server_cannot_reinstall_a_facts() {
    if in_child("bridge::player_tests::ma3_failed_b_server_cannot_reinstall_a_facts") {
        return;
    }
    with_vm("ma3-replay", |env| {
        use horizon_native_java::events::{
            EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent,
        };
        use horizon_native_java::{Host, MethodRef};
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let server = Value::Host(HostRef::new(HostKind::GameSingleton, "game/server"));
        let ty = "Lnet/minecraft/server/MinecraftServer;";
        let mut prior: Vec<Crossed> = vec![];
        let mut deltas = vec![];
        for stage in ["A", "failed B", "C"] {
            let failed = stage == "failed B";
            if failed {
                super::begin_failed_server_stopped(env)?;
            } else {
                with(|s| s.start_server(false))?;
            }
            let mut f = EventFacade {
                tick_count: if stage == "C" { 902 } else { 731 },
                ..Default::default()
            };
            if stage != "C" {
                f.players.push(FacadePlayer {
                    uuid: 57,
                    ..Default::default()
                });
            }
            with(|s| {
                s.backend
                    .host()
                    .set_game_event_firing(Some(EventFiring::new(
                        if failed {
                            GameEvent::ServerStopped
                        } else {
                            GameEvent::ServerStopping
                        },
                        f.clone().into(),
                        EventContext::default(),
                    )))
            });
            let current = cross(env, &server, ty);
            for old in &prior {
                assert!(!same(env, &old.object, &current.object));
                assert!(hand_back(env, &old.object).is_err());
            }
            assert!(hand_back(env, &current.object).is_ok());
            let count = || with(|s| s.backend.host().unknown_host_call_count());
            for (name, expected) in [
                ("getTickCount", f.tick_count),
                ("getPlayerCount", f.players.len() as i32),
            ] {
                let r = MethodRef {
                    owner: "net/minecraft/server/MinecraftServer".into(),
                    name: name.into(),
                    descriptor: "()I".into(),
                };
                let named = || with(|s| s.backend.host().counted_unknown_method_calls(&r));
                let key = named();
                let before = count();
                let answer = env
                    .call_method(&current.object, name, "()I", &[])
                    .unwrap()
                    .i()
                    .unwrap();
                let delta = count() - before;
                assert_eq!(named() - key, usize::from(failed), "{stage} {name}");
                if failed {
                    assert_eq!(answer, 0, "counted primitive placeholder for {name}");
                    deltas.push(delta);
                } else {
                    assert_eq!((answer, delta), (expected, 0));
                }
            }
            assert_eq!(refusals(), usize::from(stage == "C"));
            prior.push(current);
            if !failed {
                super::begin_server_stopped(env, None)?;
            }
            with(|s| s.end_server());
        }
        assert_eq!(
            deltas,
            [1, 1],
            "fresh failed JVM server trusted the previous facts"
        );
        drop(session);
        Ok(())
    });
}
