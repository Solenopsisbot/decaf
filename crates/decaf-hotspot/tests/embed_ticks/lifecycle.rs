//! The same boundary calls as the owner and ticks. Each child owns one JVM.
//! A held collection is read in mod code even in the gap, with no made-up server firing.
use super::{Inputs, Work, command_fixture, inputs};
use decaf_hotspot::embed::{self, ServerBoundary, Session};
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::events::{
    EventContext, EventFacade, EventFiring, FacadeEntity, FacadeLevel, FacadePlayer, FacadeStack,
    GameEvent, GameListener, HeldItems,
};
use jni::JNIEnv;
use jni::objects::{JClass, JValue};
use std::{cell::RefCell, path::Path, process::Command, sync::Arc};

const OVER: &str = "minecraft:overworld";
const END: &str = "minecraft:the_end";
const CASE: &str = "DECAF_TEST_STOP_CASE";

// with_host alone cannot see bridge::State::refusals. Drain exactly as the mod does.
fn counts(session: &mut Session) -> Vec<(String, usize)> {
    let slot = RefCell::new(None);
    session
        .hand_over(
            |host, _, _| *slot.borrow_mut() = Some(host),
            || slot.borrow_mut().take().map(|host| (host, ())),
        )
        .unwrap()
        .expect("host came back");
    session.with_host(|host| host.unknown_host_calls()).unwrap()
}

pub(super) fn assert_starts(session: &mut Session, later: usize) {
    let key = format!("bridge: hotspot: {}", horizon_native_java::SECOND_SERVER);
    let all = counts(session);
    assert_eq!(
        all.iter().find(|(k, _)| *k == key).map_or(0, |(_, n)| *n),
        later,
        "{all:?}"
    );
}

fn delta(session: &mut Session, before: &[(String, usize)], expected: usize, label: &str) {
    let after = counts(session);
    let sum = |c: &[(String, usize)]| c.iter().map(|(_, n)| n).sum::<usize>();
    assert_eq!(
        sum(&after),
        sum(before) + expected,
        "{label}: {before:?} -> {after:?}"
    );
}

// Only w/ is packaged. Use one listener per player-list read so an exception from one
// cannot hide the other. Java returns 1 if the stop check was accidentally removed.
const SOURCES: &[(&str, &str)] = &[
    (
        "net/minecraft/server/MinecraftServer",
        r#"package net.minecraft.server;
public class MinecraftServer {
    public net.minecraft.server.players.PlayerList getPlayerList() { return null; }
    public Iterable<net.minecraft.server.level.ServerLevel> getAllLevels() { return null; }
}"#,
    ),
    (
        "net/minecraft/server/players/PlayerList",
        r#"package net.minecraft.server.players;
public class PlayerList { public java.util.List<?> getPlayers() { return null; } }"#,
    ),
    (
        "net/minecraft/server/level/ServerPlayer",
        r#"package net.minecraft.server.level;
public class ServerPlayer {
    public int getId() { return 0; }
    public java.util.UUID getUUID() { return null; }
}"#,
    ),
    (
        "net/minecraft/server/level/ServerLevel",
        r#"package net.minecraft.server.level;
public class ServerLevel { public long getGameTime() { return 0; } public java.util.List<?> players() { return null; } }"#,
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerLifecycleEvents",
        r#"package net.fabricmc.fabric.api.event.lifecycle.v1;
import net.fabricmc.fabric.api.event.Event;
import net.minecraft.server.MinecraftServer;
public final class ServerLifecycleEvents {
    public interface ServerStarting { void onServerStarting(MinecraftServer s); }
    public interface ServerStarted { void onServerStarted(MinecraftServer s); }
    public interface ServerStopping { void onServerStopping(MinecraftServer s); }
    public interface ServerStopped { void onServerStopped(MinecraftServer s); }
    public static final Event<ServerStarting> SERVER_STARTING = null;
    public static final Event<ServerStarted> SERVER_STARTED = null;
    public static final Event<ServerStopping> SERVER_STOPPING = null;
    public static final Event<ServerStopped> SERVER_STOPPED = null;
}"#,
    ),
    (
        "w/Views",
        r#"package w;
import java.util.Iterator;
import java.util.List;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
public class Views implements ModInitializer {
    static MinecraftServer live, failedServer;
    static ServerLevel first, second, mapped, ticked;
    static boolean tickFirst, failedAttempt;
    static boolean readBeforeTick;
    public static void probeClock() { readBeforeTick = true; }
    public static long beforeTick = -1;
    static int failedReads;
    public static void tickFirst() { tickFirst = true; }
    public static void failNext() { failedAttempt = true; }
    public static boolean distinct() { return mapped != null && ticked == mapped && mapped != second; }
    static List<?> global, local;
    static int swap;
    static Iterator<?> oldPlayers;
    static Object x;
    static java.util.UUID firstPlayerId;
    static java.util.UUID playerId(Object value, long low) {
        var player = (net.minecraft.server.level.ServerPlayer)value;
        java.util.UUID uuid = player.getUUID();
        if (!new java.util.UUID(0L, low).equals(uuid) || uuid != player.getUUID())
            throw new AssertionError("wrong player UUID or identity");
        return uuid;
    }
    public static void replacePlayers() { swap = 1; }
    static Iterable<ServerLevel> held;
    static Iterator<ServerLevel> cursor, gapCursor;
    static int starts, registrations, ticks, stops;
    static boolean check(Iterator<ServerLevel> i) {
        if (!i.hasNext()) return false;
        ServerLevel a = i.next();
        if (!i.hasNext()) return false;
        ServerLevel b = i.next();
        return a == first && b == second && !i.hasNext();
    }
    public static boolean enhanced() {
        int n = 0;
        for (ServerLevel value : held) {
            if (value != (n == 0 ? first : second)) return false;
            n++;
        }
        return n == 2;
    }
    public static boolean view() { return check(held.iterator()); }
    static boolean remaining(Iterator<ServerLevel> i) {
        if (!i.hasNext()) return false;
        ServerLevel actual = i.next();
        return actual == second && !i.hasNext();
    }
    public static boolean oldCursor() { return remaining(cursor); }
    public static boolean afterClose() { return remaining(gapCursor); }
    public static long closedTime() { return second.getGameTime(); }
    public static int globalSize() { return global.size(); }
    public static int localSize() { return local.size(); }
    public static boolean iteratorPresent() { return held.iterator() != null; }
    public static boolean empty() { return !held.iterator().hasNext(); }
    public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((d, c, s) -> registrations++);
        ServerLifecycleEvents.SERVER_STARTING.register(s -> {
            live = s;
            if (starts == 0 && !tickFirst) {
                held = s.getAllLevels();
                if (!empty()) throw new AssertionError("before the first level");
            }
            System.out.println("LIST " + s.getPlayerList().getClass().getName());
            starts++;
        });
        ServerLifecycleEvents.SERVER_STARTED.register(s -> {
            if (s != live) throw new AssertionError("server released before the final hook");
            if (starts > 1) {
                Iterator<ServerLevel> fresh = s.getAllLevels().iterator();
                ServerLevel a = fresh.next();
                mapped = fresh.next();
                if (a == first || a == second || mapped == first || mapped == second || a == mapped || fresh.hasNext())
                    throw new AssertionError("B map reused A");
                if (readBeforeTick) beforeTick = mapped.getGameTime();
            }
        });
        ServerTickEvents.START_LEVEL_TICK.register(l -> {
            if (starts > 1) {
                ticked = l;
                if (l == first || l == second) throw new AssertionError("B tick reused A");
                if (l.getGameTime() != 902) throw new AssertionError("B clock");
                return;
            }
            if (first == null) { first = l; local = l.players(); }
            else if (second == null) {
                second = l;
                if (readBeforeTick && l.getGameTime() != 101) throw new AssertionError("A clock");
            }
            else if (second != l) throw new AssertionError("level changed before final cleanup");
        });
        ServerTickEvents.START_SERVER_TICK.register(s -> {
            if (s != live) throw new AssertionError("server changed mid-world");
            if (swap != 0) {
                if (swap == 1) {
                    global = s.getPlayerList().getPlayers();
                    oldPlayers = global.iterator();
                    x = global.get(0);
                    if (((net.minecraft.server.level.ServerPlayer)x).getId() != 101)
                        throw new AssertionError("wrong X");
                    firstPlayerId = playerId(x, 1);
                } else if (swap == 2) {
                    Object y = global.get(0);
                    if (global.size() != 1 || y == x || y != local.get(0)
                            || ((net.minecraft.server.level.ServerPlayer)y).getId() != 102)
                        throw new AssertionError("held list did not replace X with Y");
                    if (playerId(y, 2) == firstPlayerId || !firstPlayerId.equals(new java.util.UUID(0L, 1L)))
                        throw new AssertionError("player UUID changed with the list");
                } else {
                    // A counted next() may return a placeholder. Force its use.
                    Object stale = oldPlayers.next();
                    if (stale == x || stale == global.get(0)) throw new AssertionError("old cursor yielded a player");
                    ((net.minecraft.server.level.ServerPlayer)stale).getId();
                    throw new AssertionError("old cursor answered");
                }
                swap++;
                return;
            }
            if (starts > 1) { second.getGameTime(); return; }
            ticks++;
            global = s.getPlayerList().getPlayers();
            held = s.getAllLevels();
            cursor = held.iterator();
            gapCursor = held.iterator();
            if (cursor.next() != first || gapCursor.next() != first)
                throw new AssertionError("wrong first level before stop");
            if (!view() || globalSize() != 1 || localSize() != 1) throw new AssertionError("tick");
        });
        ServerLifecycleEvents.SERVER_STOPPING.register(s -> {
            if (s != live || !view() || globalSize() != 1 || localSize() != 1)
                throw new AssertionError("too early");
        });
        ServerLifecycleEvents.SERVER_STOPPED.register(s -> {
            if (failedAttempt) {
                if (s == live || s == failedServer) throw new AssertionError("failed attempt reused a server");
                failedServer = s;
                failedReads++;
                s.getAllLevels();
                return;
            }
            if (s != live) throw new AssertionError("first batch");
            stops++;
            globalSize();
        });
        ServerLifecycleEvents.SERVER_STOPPED.register(s -> {
            if (s != live) throw new AssertionError("second batch");
            stops++;
            localSize();
        });
        ServerLifecycleEvents.SERVER_STOPPED.register(s -> {
            if (failedAttempt) {
                if (s != failedServer) throw new AssertionError("duplicate retirement lost the failed server");
                return;
            }
            if (s != live) throw new AssertionError("last batch");
            stops++;
        });
    }
}"#,
    ),
];

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn server_boundaries() {
    probe_cases(
        "server_boundaries",
        &[
            "integrated",
            "dedicated",
            "integrated-register-first",
            "dedicated-start-first",
            "integrated-empty",
            "dedicated-empty",
            "empty-between",
            "missed-stop-map-first",
            "missed-stop-tick-first",
            "failed-after-empty",
            "failed-after-populated",
            "failed-open",
            "consecutive-failures",
            "dedicated-failure",
        ],
    );
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn fresh_level_without_a_clock_after_missed_stop() {
    probe_cases(
        "fresh_level_without_a_clock_after_missed_stop",
        &["missed-stop-map-first-no-clock"],
    );
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn held_player_replacement() {
    probe_cases("held_player_replacement", &["player-swap"]);
}

/// A Fabric server dig gets the main hand even though Sunrise's dig hook has no hand.
/// Missing level and player facts still prevent the whole callback.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn block_attack_receives_the_main_hand_on_the_server() {
    probe_cases(
        "block_attack_receives_the_main_hand_on_the_server",
        &["dig"],
    );
}

const DIG: &[(&str, &str)] = &[
    (
        "net/fabricmc/fabric/api/event/player/AttackBlockCallback",
        r#"package net.fabricmc.fabric.api.event.player;
import net.fabricmc.fabric.api.event.Event;
public interface AttackBlockCallback {
    Event<AttackBlockCallback> EVENT = null;
    net.minecraft.world.InteractionResult interact(net.minecraft.world.entity.player.Player player,
        net.minecraft.world.level.Level level, net.minecraft.world.InteractionHand hand,
        net.minecraft.core.BlockPos pos, net.minecraft.core.Direction face);
}"#,
    ),
    (
        "w/Views",
        r#"package w;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.AttackBlockCallback;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
public class Views implements ModInitializer {
    public static int digs;
    public void onInitialize() {
        AttackBlockCallback.EVENT.register((player, level, hand, pos, face) -> {
            if (hand != InteractionHand.MAIN_HAND || player == null || level == null || pos == null || face == null)
                throw new AssertionError("missing server dig argument");
            digs++;
            return InteractionResult.PASS;
        });
    }
}"#,
    ),
];

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn use_block_reads_the_clicked_hand_on_the_server() {
    probe_cases("use_block_reads_the_clicked_hand_on_the_server", &["click"]);
}

const CLICK: &[(&str, &str)] = &[
    (
        "net/minecraft/world/entity/player/Player",
        "package net.minecraft.world.entity.player; public abstract class Player { \
         public abstract net.minecraft.world.item.ItemStack getItemInHand(net.minecraft.world.InteractionHand hand); \
         public abstract net.minecraft.world.item.ItemStack getMainHandItem(); \
         public abstract net.minecraft.world.item.ItemStack getOffhandItem(); }",
    ),
    (
        "net/minecraft/world/item/ItemStack",
        "package net.minecraft.world.item; public abstract class ItemStack { \
         public abstract boolean isEmpty(); public abstract int getCount(); public abstract boolean is(net.minecraft.tags.TagKey key); }",
    ),
    (
        "net/minecraft/resources/ResourceKey",
        "package net.minecraft.resources; public final class ResourceKey {}",
    ),
    (
        "net/minecraft/core/registries/Registries",
        "package net.minecraft.core.registries; public final class Registries { public static final net.minecraft.resources.ResourceKey ITEM = null; }",
    ),
    (
        "net/minecraft/tags/TagKey",
        "package net.minecraft.tags; public final class TagKey { public static TagKey create(net.minecraft.resources.ResourceKey registry, net.minecraft.resources.Identifier id) { return null; } }",
    ),
    (
        "w/Views",
        r#"package w;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.UseBlockCallback;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
public class Views implements ModInitializer {
    public static int clicks, empty, items, members;
    public static net.minecraft.world.item.ItemStack retained;
    private static final net.minecraft.tags.TagKey TOOLS = net.minecraft.tags.TagKey.create(
        net.minecraft.core.registries.Registries.ITEM,
        net.minecraft.resources.Identifier.fromNamespaceAndPath("tick-w", "tools"));
    public void onInitialize() {
        UseBlockCallback.EVENT.register((player, level, hand, hit) -> {
            var held = player.getItemInHand(hand);
            var direct = hand == InteractionHand.MAIN_HAND ? player.getMainHandItem() : player.getOffhandItem();
            if (held != direct) throw new AssertionError("different hand stacks");
            if (retained == null) retained = held;
            if (held.is(TOOLS)) members++;
            if (held.isEmpty()) empty++;
            else items += held.getCount();
            clicks++;
            return InteractionResult.PASS;
        });
    }
}"#,
    ),
];

/// A server attack reaches its Fabric listener with the main hand and a null hit, and Kiwi's test
/// of the held item (`KUtil.onAttackEntity` offsets 40-52) reads the live stack.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn entity_attack_reads_the_held_item_on_the_server() {
    probe_cases(
        "entity_attack_reads_the_held_item_on_the_server",
        &["attack"],
    );
}

const ATTACK: &[(&str, &str)] = &[
    (
        "net/minecraft/world/entity/Entity",
        "package net.minecraft.world.entity; public abstract class Entity {}",
    ),
    (
        "net/minecraft/world/entity/player/Player",
        "package net.minecraft.world.entity.player; \
         public abstract class Player extends net.minecraft.world.entity.Entity { \
         public net.minecraft.world.item.ItemStack getItemInHand( \
         net.minecraft.world.InteractionHand hand) { return null; } }",
    ),
    (
        "net/minecraft/world/phys/EntityHitResult",
        "package net.minecraft.world.phys; public class EntityHitResult {}",
    ),
    (
        "net/minecraft/world/item/Item",
        "package net.minecraft.world.item; public class Item {}",
    ),
    (
        "net/minecraft/world/item/Items",
        "package net.minecraft.world.item; public class Items { \
         public static final Item END_PORTAL_FRAME = null; }",
    ),
    (
        "net/minecraft/world/item/ItemStack",
        "package net.minecraft.world.item; public final class ItemStack { \
         public boolean is(Object item) { return false; } }",
    ),
    (
        "net/fabricmc/fabric/api/event/player/AttackEntityCallback",
        r#"package net.fabricmc.fabric.api.event.player;
import net.fabricmc.fabric.api.event.Event;
public interface AttackEntityCallback {
    Event<AttackEntityCallback> EVENT = null;
    net.minecraft.world.InteractionResult interact(net.minecraft.world.entity.player.Player player,
        net.minecraft.world.level.Level level, net.minecraft.world.InteractionHand hand,
        net.minecraft.world.entity.Entity entity, net.minecraft.world.phys.EntityHitResult hit);
}"#,
    ),
    (
        "w/Views",
        r#"package w;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.AttackEntityCallback;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.item.Items;
public class Views implements ModInitializer {
    public static int attacks, frames;
    public void onInitialize() {
        AttackEntityCallback.EVENT.register((player, level, hand, entity, hit) -> {
            if (hand != InteractionHand.MAIN_HAND || level == null || entity == null || hit != null)
                throw new AssertionError("wrong server attack argument");
            var held = player.getItemInHand(hand);
            if (held != player.getItemInHand(hand)) throw new AssertionError("two hand stacks");
            if (held.is(Items.END_PORTAL_FRAME)) frames++;
            attacks++;
            return InteractionResult.PASS;
        });
    }
}"#,
    ),
];

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn uncertain_retirement() {
    probe_cases(
        "uncertain_retirement",
        &[
            "unknown",
            "known-empty",
            "dedicated-unknown",
            "dedicated-known-empty",
        ],
    );
}

fn probe_cases(test: &str, cases: &[&str]) {
    let Some(inputs) = inputs() else { return };
    if let Some(case) = std::env::var_os(CASE) {
        let jar = std::env::var_os("DECAF_TEST_STOP_JAR").unwrap();
        run(&inputs, Path::new(&jar), case.to_str().unwrap());
        return;
    }
    let work =
        Work(std::env::temp_dir().join(format!("decaf-views-{test}-{}", std::process::id())));
    std::fs::create_dir_all(&work.0).unwrap();
    let brigadier = inputs
        .cp
        .split(':')
        .find(|s| s.contains("brigadier"))
        .unwrap();
    let jar = if cases == ["dig"] {
        super::fixture(&work.0, DIG, "w", "Views")
    } else if cases == ["click"] {
        super::fixture(&work.0, CLICK, "w", "Views")
    } else if cases == ["attack"] {
        super::fixture(&work.0, ATTACK, "w", "Views")
    } else {
        command_fixture(&work.0, brigadier, SOURCES, "w", "Views")
    };
    let mut failures = Vec::new();
    for &case in cases {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("lifecycle::{test}"),
                "--nocapture",
                "--include-ignored",
            ])
            .env(CASE, case)
            .env("DECAF_TEST_STOP_JAR", &jar)
            .output()
            .unwrap();
        // An obsolete --exact name exits successfully having run zero tests.
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        eprintln!("{case} {} {stderr}", child.status);
        if !child.status.success() || !stdout.contains("1 passed") {
            failures.push(format!("{case}: {stdout} {stderr}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

pub(super) fn mod_class<'a>(env: &mut JNIEnv<'a>, name: &str) -> JClass<'a> {
    let loader = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .unwrap()
        .l()
        .unwrap();
    let name = env.new_string(name).unwrap();
    JClass::from(
        env.call_method(
            loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )
        .unwrap()
        .l()
        .unwrap(),
    )
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn block_entity_keys_live_until_session_close() {
    let Some(inputs) = inputs() else { return };
    const CHILD: &str = "DECAF_TEST_BLOCK_ENTITY_KEYS";
    if std::env::var_os(CHILD).is_none() {
        // HotSpot permits one VM per process. Use a full collection between reads.
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "lifecycle::block_entity_keys_live_until_session_close",
                "--include-ignored",
            ])
            .env(CHILD, "1")
            .env("DECAF_JVM_OPTS", "-XX:+UseSerialGC -Xmx160m")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&child.stderr)
        );
        return;
    }

    let work = tempfile::tempdir().unwrap();
    let jar = super::shim_compiled(
        work.path(),
        &inputs,
        "fx/BlockEntityKeys",
        include_str!("../fixtures/BlockEntityKeys.java"),
        "block_entity_keys",
    );
    let launch = embed::FabricLaunch {
        jars: &[jar.to_str().unwrap().to_owned()],
        kind: "fabric",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap(),
        game_version: Some("26.3"),
    };
    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    // SAFETY: the environment and all local references stay on this attachment.
    let mut env = unsafe { att.raw_env() };
    let (start, mut session) = embed::start_fabric(&mut env, &launch).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);
    // Hold the fixture class across close. Its only references to the identifiers are weak.
    let class = mod_class(&mut env, "fx.BlockEntityKeys");
    let check = |env: &mut JNIEnv<'_>, method: &str| {
        env.call_static_method("java/lang/System", "gc", "()V", &[])
            .unwrap();
        assert!(
            env.call_static_method(&class, method, "()Z", &[])
                .unwrap()
                .z()
                .unwrap(),
            "{method}"
        );
    };
    for _ in 0..2 {
        session.collection_point().unwrap();
        check(&mut env, "retained");
    }
    assert_eq!(counts(&mut session), []);
    assert_eq!(session.close(&mut env), None);
    check(&mut env, "released");
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    unsafe { vm.destroy() }.unwrap();
}

fn run(inputs: &Inputs, jar: &Path, case: &str) {
    let dedicated = case.starts_with("dedicated");
    let missed = case.starts_with("missed-stop-");
    let tick_first = case.ends_with("-tick-first");
    let mut faults = Vec::new();
    let clock = std::cell::Cell::new(101);
    let player = std::cell::Cell::new(1u128);
    let empty_batch = case.ends_with("-empty") || case.ends_with("unknown");
    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    let mut env = unsafe { att.raw_env() };
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let jars = [jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &resolver,
        game_version: Some("26.3"),
    };
    let selection = embed::select_fabric(&mut env, &launch).unwrap();
    att.detach().unwrap();
    let prepared = embed::prepare_fabric(&launch, selection).unwrap();
    let mut att = vm.attach().unwrap();
    let mut env = unsafe { att.raw_env() };
    let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);
    let listeners = session
        .with_host(|h| h.game_listeners_in_jvm(&start.jar, true))
        .unwrap()
        .listeners;
    let class = mod_class(&mut env, "w.Views");
    let number = |env: &mut JNIEnv<'_>, field: &str| {
        env.get_static_field(&class, field, "I")
            .unwrap()
            .i()
            .unwrap()
    };
    let of = |event| {
        listeners
            .iter()
            .filter(|l| l.event == event)
            .collect::<Vec<_>>()
    };
    let fire = |env: &mut JNIEnv<'_>, event, level: Option<&str>, batch: &[&GameListener]| {
        let mut facade = EventFacade {
            dedicated,
            players: vec![FacadePlayer {
                uuid: player.get(),
                entity_id: (case == "player-swap").then(|| player.get() as i32 + 100),
                session: 1,
                life: 1,
                level: Some(OVER.into()),
                ..Default::default()
            }],
            levels: [OVER, END]
                .map(|id| FacadeLevel {
                    id: id.into(),
                    game_time: clock.get(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        if matches!(event, ServerStarting | ServerStarted | ServerStopped) {
            facade.players.clear();
            facade.levels.clear();
        }
        let mut firing = EventFiring::new(
            event,
            Arc::new(facade),
            EventContext {
                level: level.map(str::to_owned),
                ..Default::default()
            },
        );
        embed::run_listeners(env, batch.iter().copied(), &mut firing)
    };
    let one = |env: &mut JNIEnv<'_>, event, level: Option<&str>| {
        let out = fire(env, event, level, &of(event));
        assert!(
            matches!(out.as_slice(), [Ok(r)] if r.ran && !r.stop),
            "{event:?}: {out:?}"
        );
    };
    use GameEvent::*;
    let map = |epoch, ids: &[&str]| {
        Arc::new(horizon_native_java::events::ServerLevels {
            epoch,
            ordered: ids.iter().map(|id| ((*id).to_owned(), 0)).collect(),
        })
    };
    let missing_clock = case == "missed-stop-map-first-no-clock";
    if missing_clock {
        env.call_static_method(&class, "probeClock", "()V", &[])
            .unwrap();
    }
    if tick_first {
        env.call_static_method(&class, "tickFirst", "()V", &[])
            .unwrap();
    }
    if case == "click" {
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        embed::server_boundary(
            &mut env,
            ServerBoundary::Levels(Some(map(17, &[OVER, END]))),
        )
        .unwrap();
        let batch = of(UseBlock);
        assert_eq!(batch.len(), 1);
        let facade = Arc::new(EventFacade {
            players: vec![FacadePlayer {
                uuid: 1,
                session: 1,
                life: 1,
                level: Some(OVER.into()),
                ..Default::default()
            }],
            levels: vec![FacadeLevel {
                id: OVER.into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let hands = HeldItems {
            main_hand: Some(FacadeStack {
                item: "minecraft:bread".into(),
                count: 3,
            }),
            ..Default::default()
        };
        let mut filled = hands.clone();
        filled.off_hand = Some(FacadeStack {
            item: "minecraft:stick".into(),
            count: 2,
        });
        let with_item = |id: &str| {
            let mut other = hands.clone();
            other.main_hand.as_mut().unwrap().item = id.into();
            Some(other)
        };
        let tags = |member| {
            Some(Arc::new(std::collections::BTreeMap::from([(
                "tick-w:tools".to_owned(),
                member,
            )])))
        };
        let unbound = Some(Arc::new(std::collections::BTreeMap::new()));
        // Java keeps the first stack. On a later click the same item could be
        // held in that very stack or a new one. Require the identity refusal
        // independently of GC. Use different items to reach the same Java tag
        // key with both bindings and with the binding removed.
        for (off, held, clicked_item_tags, clicks, items, members, failure) in [
            (false, Some(hands.clone()), tags(false), 1, 3, 0, None),
            (true, Some(filled), tags(true), 2, 5, 1, None),
            (
                false,
                Some(hands.clone()),
                tags(true),
                2,
                5,
                1,
                Some("unresolved host identity"),
            ),
            (
                false,
                with_item("minecraft:apple"),
                tags(true),
                3,
                8,
                2,
                None,
            ),
            (
                false,
                with_item("minecraft:carrot"),
                unbound,
                3,
                8,
                2,
                Some("#is("),
            ),
            // An empty hand cannot prove identity with ItemStack.EMPTY.
            (true, Some(hands), None, 3, 8, 2, Some("no shim class")),
            (false, None, None, 3, 8, 2, Some("getItemInHand")),
        ] {
            let mut firing = EventFiring::new(
                UseBlock,
                facade.clone(),
                EventContext {
                    player: Some(1),
                    level: Some(OVER.into()),
                    pos: Some([4, 64, -2]),
                    face: Some([0, 1, 0]),
                    off_hand: Some(off),
                    held,
                    clicked_item_tags,
                    ..Default::default()
                },
            );
            let before = counts(&mut session);
            let result = embed::run_listeners(&mut env, batch.iter().copied(), &mut firing);
            if let Some(message) = failure {
                assert!(
                    matches!(result.as_slice(), [Err(reason)] if reason.contains(message)),
                    "{result:?}"
                );
            } else {
                assert!(
                    matches!(result.as_slice(), [Ok(r)] if r.ran && !r.stop),
                    "{result:?}"
                );
            }
            delta(
                &mut session,
                &before,
                usize::from(failure.is_some()),
                "click",
            );
            assert_eq!(number(&mut env, "clicks"), clicks);
            assert_eq!(number(&mut env, "members"), members);
            assert_eq!(number(&mut env, "empty"), 0);
            assert_eq!(number(&mut env, "items"), items);
        }
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    if case == "attack" {
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        embed::server_boundary(
            &mut env,
            ServerBoundary::Levels(Some(map(17, &[OVER, END]))),
        )
        .unwrap();
        let batch = of(AttackEntity);
        assert_eq!(batch.len(), 1);
        // The held item, then how many attacks ran and how many saw the frame. An unread hand
        // fails the listener.
        for (held, attacks, frames) in [
            (Some("minecraft:end_portal_frame"), 1, 1),
            (Some("minecraft:stick"), 2, 1),
            (None, 2, 1),
        ] {
            let facade = EventFacade {
                entity_incarnations: [(42, 1)].into(),
                players: vec![FacadePlayer {
                    uuid: 1,
                    session: 1,
                    life: 1,
                    level: Some(OVER.into()),
                    ..Default::default()
                }],
                levels: vec![FacadeLevel {
                    id: OVER.into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let mut firing = EventFiring::new(
                AttackEntity,
                Arc::new(facade),
                EventContext {
                    player: Some(1),
                    level: Some(OVER.into()),
                    entity: Some(FacadeEntity {
                        id: 42,
                        kind: "minecraft:item_frame".into(),
                        level: None,
                    }),
                    frame: Some(horizon_native_java::events::FacadeFrame {
                        item: Some(Some(FacadeStack {
                            item: "minecraft:map".into(),
                            count: 1,
                        })),
                        ..Default::default()
                    }),
                    held: held.map(|item| HeldItems {
                        main_hand: Some(FacadeStack {
                            item: item.into(),
                            count: 1,
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            let result = embed::run_listeners(&mut env, batch.iter().copied(), &mut firing);
            if held.is_some() {
                assert!(
                    matches!(result.as_slice(), [Ok(r)] if r.ran && !r.stop),
                    "{held:?}: {result:?}"
                );
            } else {
                assert!(matches!(result.as_slice(), [Err(_)]), "{result:?}");
            }
            assert_eq!(number(&mut env, "attacks"), attacks, "{held:?}");
            assert_eq!(number(&mut env, "frames"), frames, "{held:?}");
        }
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    if case == "dig" {
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        embed::server_boundary(
            &mut env,
            ServerBoundary::Levels(Some(map(17, &[OVER, END]))),
        )
        .unwrap();
        let batch = of(AttackBlock);
        assert_eq!(batch.len(), 1);
        for (player, level, expected) in [
            (Some(1), Some(OVER), true),
            (None, Some(OVER), false),
            (Some(1), None, false),
        ] {
            let facade = EventFacade {
                players: vec![FacadePlayer {
                    uuid: 1,
                    session: 1,
                    life: 1,
                    level: Some(OVER.into()),
                    ..Default::default()
                }],
                levels: vec![FacadeLevel {
                    id: OVER.into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let mut firing = EventFiring::new(
                AttackBlock,
                Arc::new(facade),
                EventContext {
                    player,
                    level: level.map(str::to_owned),
                    pos: Some([4, 64, -2]),
                    face: Some([0, 1, 0]),
                    ..Default::default()
                },
            );
            let before = counts(&mut session);
            let result = embed::run_listeners(&mut env, batch.iter().copied(), &mut firing);
            if expected {
                assert!(
                    matches!(result.as_slice(), [Ok(r)] if r.ran && !r.stop),
                    "{result:?}"
                );
            } else {
                assert!(matches!(result.as_slice(), [Err(_)]), "{result:?}");
            }
            delta(&mut session, &before, usize::from(!expected), "dig");
            assert_eq!(number(&mut env, "digs"), 1);
        }
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    if case == "player-swap" {
        env.call_static_method(&class, "replacePlayers", "()V", &[])
            .unwrap();
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        embed::server_boundary(&mut env, ServerBoundary::Levels(Some(map(0, &[])))).unwrap();
        one(&mut env, ServerStarting, None);
        embed::server_boundary(
            &mut env,
            ServerBoundary::Levels(Some(map(17, &[OVER, END]))),
        )
        .unwrap();
        one(&mut env, LevelTickStart, Some(OVER));
        one(&mut env, ServerTickStart, None);
        assert_eq!(number(&mut env, "swap"), 2);
        player.set(2);
        one(&mut env, ServerTickStart, None);
        assert_eq!(number(&mut env, "swap"), 3);
        assert!(counts(&mut session).is_empty(), "X and Y must be exact");
        let stale = fire(&mut env, ServerTickStart, None, &of(ServerTickStart));
        eprintln!("old player cursor: {stale:?} {:?}", counts(&mut session));
        assert!(
            matches!(stale.as_slice(),[Err(e)] if e.contains("decaf.rt.Refused")),
            "{stale:?}"
        );
        assert_eq!(
            counts(&mut session),
            vec![("java/util/Iterator#next()Ljava/lang/Object;".to_owned(), 1)]
        );
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    if case.starts_with("failed-after-") {
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        let a = if case.ends_with("empty") {
            map(0, &[])
        } else {
            map(17, &[OVER, END])
        };
        embed::server_boundary(&mut env, ServerBoundary::Levels(Some(map(0, &[])))).unwrap();
        one(&mut env, ServerStarting, None);
        embed::server_boundary(&mut env, ServerBoundary::Levels(Some(a.clone()))).unwrap();
        embed::server_boundary(
            &mut env,
            ServerBoundary::BeforeStopped {
                dedicated,
                levels: Some(a),
            },
        )
        .unwrap();
        embed::server_boundary(&mut env, ServerBoundary::EndIntegrated).unwrap();
        assert!(counts(&mut session).is_empty());
        env.call_static_method(&class, "failNext", "()V", &[])
            .unwrap();
        // New failed SDK attempt B. No start or STOPPING was observed.
        embed::server_boundary(&mut env, ServerBoundary::FailedBeforeStart { dedicated }).unwrap();
        let before = counts(&mut session);
        assert!(before.is_empty(), "failed attempt counted before a read");
        let result = fire(&mut env, ServerStopped, None, &of(ServerStopped)[..1]);
        let calls = number(&mut env, "failedReads");
        eprintln!(
            "B listener visits={calls} outcome={result:?} counts={:?}",
            counts(&mut session)
        );
        delta(&mut session, &before, 1, "B fresh lookup");
        embed::server_boundary(&mut env, ServerBoundary::EndIntegrated).unwrap();
        assert_starts(&mut session, 0);
        let before = counts(&mut session);
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        embed::server_boundary(
            &mut env,
            ServerBoundary::Levels(Some(map(19, &[OVER, END]))),
        )
        .unwrap();
        one(&mut env, ServerStarting, None);
        assert_starts(&mut session, 1);
        delta(&mut session, &before, 1, "C after failed B");
        assert_eq!(number(&mut env, "starts"), 2);
        assert_eq!(calls, 1, "B must reach its own fresh lookup");
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    if matches!(case, "consecutive-failures" | "dedicated-failure") {
        env.call_static_method(&class, "failNext", "()V", &[])
            .unwrap();
        let stopped = of(ServerStopped);
        for attempt in 1..=if dedicated { 1 } else { 2 } {
            let before = counts(&mut session);
            embed::server_boundary(&mut env, ServerBoundary::FailedBeforeStart { dedicated })
                .unwrap();
            delta(
                &mut session,
                &before,
                0,
                "a failed attempt has no start marker",
            );
            let read = fire(&mut env, ServerStopped, None, &stopped[..1]);
            assert_eq!(number(&mut env, "failedReads"), attempt, "{read:?}");
            delta(&mut session, &before, 1, "one fresh failed lookup");
            // Low-level duplicate within the same attempt. Only the next SDK
            // callback after final cleanup must receive a new server object.
            embed::server_boundary(&mut env, ServerBoundary::FailedBeforeStart { dedicated })
                .unwrap();
            let tail = fire(&mut env, ServerStopped, None, &stopped[2..]);
            assert!(matches!(tail.as_slice(), [Ok(r)] if r.ran), "{tail:?}");
            if !dedicated {
                embed::server_boundary(&mut env, ServerBoundary::EndIntegrated).unwrap();
            }
            assert_starts(&mut session, 0);
            delta(
                &mut session,
                &before,
                1,
                "no synthetic start or duplicate count",
            );
        }
        assert_eq!(number(&mut env, "starts"), 0);
        if !dedicated {
            let before = counts(&mut session);
            embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
            embed::server_boundary(&mut env, ServerBoundary::Levels(Some(map(0, &[])))).unwrap();
            one(&mut env, ServerStarting, None);
            assert_eq!(number(&mut env, "starts"), 1);
            assert_starts(&mut session, 1);
            delta(
                &mut session,
                &before,
                1,
                "first real start after two failed attempts",
            );
        }
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    if case == "failed-open" {
        embed::server_boundary(&mut env, ServerBoundary::FailedBeforeStart { dedicated }).unwrap();
        embed::server_boundary(&mut env, ServerBoundary::EndIntegrated).unwrap();
        assert_eq!(number(&mut env, "starts"), 0);
        assert!(counts(&mut session).is_empty());
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
        assert_starts(&mut session, 1);
        embed::server_boundary(&mut env, ServerBoundary::Levels(Some(map(0, &[])))).unwrap();
        one(&mut env, ServerStarting, None);
        assert_eq!(number(&mut env, "starts"), 1);
        assert_starts(&mut session, 1);
        session.close(&mut env);
        att.detach().unwrap();
        let _ = unsafe { vm.destroy() };
        return;
    }
    embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
    embed::server_boundary(&mut env, ServerBoundary::Levels(Some(map(0, &[])))).unwrap();
    let order =
        if case == "integrated-register-first" || (dedicated && case != "dedicated-start-first") {
            [RegisterCommands, ServerStarting]
        } else {
            [ServerStarting, RegisterCommands]
        };
    for event in order {
        one(&mut env, event, None);
        assert_starts(&mut session, 0);
    }
    {
        // Keep this cold. Views already holds the empty root, but no ServerLevel has
        // crossed. Filling the first array must handle class initialization outside the
        // bridge borrow. No level tick or explicit class warmup may precede this update.
        embed::server_boundary(
            &mut env,
            ServerBoundary::Levels(Some(map(17, &[OVER, END]))),
        )
        .unwrap();
        one(&mut env, LevelTickStart, Some(OVER));
        one(&mut env, LevelTickStart, Some(END));
        one(&mut env, ServerTickStart, None);
        if case == "empty-between" {
            // The map changes, so discard the old iterators before testing cursor position.
            embed::server_boundary(&mut env, ServerBoundary::Levels(Some(map(17, &[])))).unwrap();
            assert!(
                env.call_static_method(&class, "empty", "()Z", &[])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            embed::server_boundary(
                &mut env,
                ServerBoundary::Levels(Some(map(17, &[OVER, END]))),
            )
            .unwrap();
            assert!(
                env.call_static_method(&class, "view", "()Z", &[])
                    .unwrap()
                    .z()
                    .unwrap()
            );
            one(&mut env, ServerTickStart, None);
        }
        assert_eq!(
            number(&mut env, "ticks"),
            if case == "empty-between" { 2 } else { 1 }
        );
    }
    assert_eq!(number(&mut env, "registrations"), 1);
    let list = if dedicated {
        "net.minecraft.server.dedicated.DedicatedPlayerList"
    } else {
        "net.minecraft.client.server.IntegratedPlayerList"
    };
    assert_eq!(
        session.with_host(|h| h.take_stdout()).unwrap().trim(),
        format!("LIST {list}")
    );
    assert!(counts(&mut session).is_empty(), "no count before STOPPING");

    if !missed {
        let case = case.strip_prefix("dedicated-").unwrap_or(case);
        let levels = match case {
            "unknown" => None,
            "known-empty" => Some(map(17, &[])),
            _ => Some(map(17, &[OVER, END])),
        };
        // The facade ledger still contains two levels in both the empty and unknown cases.
        embed::server_boundary(&mut env, ServerBoundary::Levels(levels.clone())).unwrap();
        if !matches!(case, "unknown" | "known-empty") {
            one(&mut env, ServerStopping, None);
            assert!(counts(&mut session).is_empty(), "STOPPING remains live");
        }
        embed::server_boundary(
            &mut env,
            ServerBoundary::BeforeStopped { dedicated, levels },
        )
        .unwrap();
        assert!(
            counts(&mut session).is_empty(),
            "entering STOPPED is not a read"
        );
        let stopped = of(ServerStopped);
        assert_eq!(stopped.len(), 3);
        assert!(fire(&mut env, ServerStopped, None, &[]).is_empty());
        if !empty_batch {
            for (i, listener) in stopped.iter().enumerate() {
                let before = counts(&mut session);
                let out = fire(&mut env, ServerStopped, None, &[*listener]);
                if i < 2 {
                    // An uncertain primitive may be refused or counted with a placeholder.
                    assert!(
                        matches!(out.as_slice(), [Ok(r)] if r.ran)
                            || matches!(out.as_slice(), [Err(e)] if e.contains("decaf.rt.Refused: ")),
                        "{out:?}"
                    );
                    delta(&mut session, &before, 1, "one uncertain STOPPED read");
                } else {
                    assert!(matches!(out.as_slice(), [Ok(r)] if r.ran), "{out:?}");
                    delta(&mut session, &before, 0, "held levels in last batch");
                }
                assert_eq!(number(&mut env, "stops"), i as i32 + 1);
            }
        }
        // Synthetic server-only argument for the hook window. Its original object is still
        // available. In contrast a normal level argument has already closed at STOPPED.
        let before = counts(&mut session);
        one(&mut env, ServerStarted, None);
        delta(
            &mut session,
            &before,
            0,
            "server before java_server_stopped",
        );
        let refused = fire(&mut env, LevelTickStart, Some(END), &of(LevelTickStart));
        assert!(
            matches!(refused.as_slice(),[Err(e)] if e.contains("closed server level")),
            "{refused:?}"
        );
        delta(
            &mut session,
            &before,
            1,
            "ordinary level argument during STOPPED",
        );
        probe(
            &mut env,
            &class,
            &mut session,
            case,
            "oldCursor",
            &mut faults,
        );
        if !dedicated {
            embed::server_boundary(&mut env, ServerBoundary::EndIntegrated).unwrap();
            probe(
                &mut env,
                &class,
                &mut session,
                case,
                "afterClose",
                &mut faults,
            );
            {
                let before = counts(&mut session);
                // Same key as the held element, but here it came from a late firing.
                let late = fire(&mut env, LevelTickStart, Some(END), &of(LevelTickStart));
                assert!(
                    matches!(late.as_slice(), [Err(e)] if e.contains("stopped")),
                    "{late:?}"
                );
                delta(&mut session, &before, 1, "late level argument");
            }
        }
    }
    if !dedicated {
        assert_starts(&mut session, 0);
        // No command registration in world 2 (sticky in the mod). A third start deliberately
        // misses STOPPED. The missed-stop case has never observed a stop, even at start two.
        // Each contributes one count and still delivers its starting listener.
        for later in 1..=2 {
            let baseline = counts(&mut session);
            embed::server_boundary(&mut env, ServerBoundary::Start { dedicated }).unwrap();
            delta(
                &mut session,
                &baseline,
                1,
                "later start counted exactly once",
            );
            assert_starts(&mut session, later);
            embed::server_boundary(
                &mut env,
                ServerBoundary::Levels(Some(map(17 + later as u64, &[OVER, END]))),
            )
            .unwrap();
            let before = counts(&mut session);
            one(&mut env, ServerStarting, None);
            delta(&mut session, &before, 0, "dispatch after counted start");
            assert_eq!(number(&mut env, "starts"), later as i32 + 1);
            if later == 1 {
                clock.set(902);
                let map_read = (ServerStarted, None);
                let tick_read = (LevelTickStart, Some(END));
                for (event, id) in if tick_first {
                    [tick_read, map_read]
                } else {
                    [map_read, tick_read]
                } {
                    let before = total(&mut session);
                    let out = fire(&mut env, event, id, &of(event));
                    let diff = total(&mut session) - before;
                    eprintln!("B {event:?} result={out:?} delta={diff}");
                    // ServerStarted clears facade.levels. The ordered map proves B's
                    // fresh END identity, but says nothing about its clock. Keep going
                    // on failure so the live tick and stale A checks remain independent.
                    if missing_clock && event == ServerStarted {
                        let answer = env
                            .get_static_field(&class, "beforeTick", "J")
                            .unwrap()
                            .j()
                            .unwrap();
                        let calls = counts(&mut session);
                        eprintln!(
                            "fresh B before first tick: clock={answer} delta={diff} {calls:?}"
                        );
                        let counted = calls
                            .iter()
                            .any(|(key, n)| key.contains("getGameTime") && *n == 1);
                        let dispatched = matches!(out.as_slice(), [Ok(r)] if r.ran)
                            || matches!(out.as_slice(), [Err(e)] if e.contains("decaf.rt.Refused"));
                        if diff != 1 || !counted || !dispatched || answer == 101 {
                            faults.push(format!(
                                "fresh B clock before tick: {answer}, counts {diff}, {out:?}"
                            ));
                        }
                    } else if !matches!(out.as_slice(),[Ok(r)] if r.ran) || diff != 0 {
                        faults.push(format!("B {event:?} {out:?} counts {diff}"));
                    }
                }
                if !env
                    .call_static_method(&class, "distinct", "()Z", &[])
                    .unwrap()
                    .z()
                    .unwrap()
                {
                    faults.push("B map/tick identity".into());
                }
                let before = total(&mut session);
                let read = fire(&mut env, ServerTickStart, None, &of(ServerTickStart));
                let diff = total(&mut session) - before;
                eprintln!("A clock inside B {read:?} delta={diff}");
                if diff != 1 || !matches!(read.as_slice(),[Err(e)] if e.contains("Refused")) {
                    faults.push(format!("A clock in B {read:?} counts {diff}"));
                }
                probe(
                    &mut env,
                    &class,
                    &mut session,
                    "restart",
                    "restart",
                    &mut faults,
                );
            }
            assert_starts(&mut session, later);
        }
    }
    session.close(&mut env);
    att.detach().unwrap();
    let _ = unsafe { vm.destroy() };
    assert!(faults.is_empty(), "{case}: {faults:?}");
}

fn total(session: &mut Session) -> usize {
    counts(session).into_iter().map(|(_, n)| n).sum()
}

fn probe(
    env: &mut JNIEnv<'_>,
    class: &JClass<'_>,
    session: &mut Session,
    case: &str,
    cursor: &str,
    faults: &mut Vec<String>,
) {
    let reads = match case {
        "restart" => vec![
            ("globalSize", "()I", true),
            ("localSize", "()I", true),
            ("closedTime", "()J", true),
            ("iteratorPresent", "()Z", true),
        ],
        "known-empty" => vec![
            ("empty", "()Z", false),
            ("globalSize", "()I", true),
            ("localSize", "()I", true),
        ],
        "unknown" => vec![
            ("globalSize", "()I", true),
            ("localSize", "()I", true),
            ("iteratorPresent", "()Z", true),
        ],
        _ => vec![
            ("globalSize", "()I", true),
            ("localSize", "()I", true),
            ("view", "()Z", false),
            ("enhanced", "()Z", false),
            (cursor, "()Z", false),
        ],
    };
    let mut reads = reads;
    if cursor != "restart" {
        reads.push(("closedTime", "()J", true));
    }
    for (method, sig, counted) in reads {
        let before = total(session);
        let answer = env.call_static_method(class, method, sig, &[]);
        let ok = match answer {
            Ok(_) if counted => method != "closedTime",
            Ok(value) => value.z().unwrap(),
            Err(jni::errors::Error::JavaException) => {
                let thrown = env.exception_occurred().unwrap();
                env.exception_clear().unwrap();
                counted && env.is_instance_of(thrown, "decaf/rt/Refused").unwrap()
            }
            Err(e) => panic!("{method}: {e}"),
        };
        let diff = total(session) - before;
        eprintln!("{cursor} {method} valid={ok} delta={diff}");
        if !ok || diff != usize::from(counted) {
            faults.push(format!("{cursor} {method} valid={ok} delta={diff}"));
        }
    }
}

// Exercise the actual dedicated producer independently of the explicit boundary calls above.
// Even this synthetic empty player list is uncertain at TAIL, where disconnects can race.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn ticks_starts_before_commands_and_marks_stopped_before_dispatch() {
    let Some(inputs) = inputs() else { return };
    let work = Work(std::env::temp_dir().join(format!("decaf-ticks-start-{}", std::process::id())));
    std::fs::create_dir_all(&work.0).unwrap();
    let brigadier = inputs
        .cp
        .split(':')
        .find(|s| s.contains("brigadier"))
        .unwrap();
    let mut sources = SOURCES[..SOURCES.len() - 1].to_vec();
    sources.push(("w/Tail", r#"package w;
import java.util.List;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
public class Tail implements ModInitializer {
    static List<?> held;
    static int registration;
    public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((d,c,s) -> registration++);
        ServerLifecycleEvents.SERVER_STARTING.register(s -> {
            System.out.println("FIRST " + registration + " " + s.getPlayerList().getClass().getName());
            held = s.getPlayerList().getPlayers();
        });
        ServerLifecycleEvents.SERVER_STOPPING.register(s -> System.out.println("HEAD " + held.size()));
        ServerLifecycleEvents.SERVER_STOPPED.register(s -> held.size());
        ServerLifecycleEvents.SERVER_STOPPED.register(s -> System.out.println("TAIL continued"));
    }
}"#));
    let jar = command_fixture(&work.0, brigadier, &sources, "w", "Tail");
    let report = super::ticks(&inputs, &[jar], 1, &[]);
    for line in [
        "FIRST 1 net.minecraft.server.dedicated.DedicatedPlayerList",
        "HEAD 0",
        "TAIL continued",
    ] {
        assert_eq!(super::console_lines(&report, line), [line], "{report}");
    }
    assert_eq!(report["lifecycle"]["server_stopped"]["dispatched"], 2);
    let gaps = report["gaps"].as_object().unwrap();
    assert_eq!(gaps.len(), 1, "{report}");
    let (key, n) = gaps.iter().next().unwrap();
    assert!(
        !key.contains(horizon_native_java::SECOND_SERVER),
        "{report}"
    );
    assert_eq!(n.as_u64(), Some(1), "{report}");
}
