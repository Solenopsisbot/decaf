//! Real tick-listener parity test fixture (`opt-verify` Task 2):
//! Runs `TickParityMod` for 2,000 server + world ticks via `decaf-hotspot ticks`
//! and verifies every deterministic per-tick observation (model allocations,
//! HashMap/WeakHashMap/IdentityHashMap retention & identity, dropped-object
//! ReferenceQueue cleanup callbacks, Cleaner refusal parity, static fields,
//! virtual config file R/W, all 8 primitive types boxed/unboxed through model
//! calls, worker-thread admitted & refused bridge crossings, and exception
//! types/messages).
use super::{inputs, javac, mod_jar, sources, ticks};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

const TICK_PARITY_MOD: &str = include_str!("../fixtures/tick_parity/TickParityMod.java");

/// Compile-only stand-ins for the Fabric and game APIs `TickParityMod` compiles against.
/// At runtime, Decaf's shims and models answer every call.
const PARITY_API: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/fabricmc/fabric/api/event/Event",
        "package net.fabricmc.fabric.api.event; public abstract class Event<T> { \
         public abstract void register(T listener); \
         public void register(net.minecraft.resources.Identifier phase, T listener) {} \
         public void addPhaseOrdering(net.minecraft.resources.Identifier first, \
         net.minecraft.resources.Identifier second) {} }",
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents",
        "package net.fabricmc.fabric.api.event.lifecycle.v1; \
         import net.fabricmc.fabric.api.event.Event; \
         import net.minecraft.server.MinecraftServer; \
         import net.minecraft.server.level.ServerLevel; \
         public final class ServerTickEvents { \
           public static final Event<StartTick> START_SERVER_TICK = null; \
           public static final Event<EndTick> END_SERVER_TICK = null; \
           public static final Event<StartLevelTick> START_LEVEL_TICK = null; \
           public static final Event<EndLevelTick> END_LEVEL_TICK = null; \
           public interface StartTick { void onStartTick(MinecraftServer server); } \
           public interface EndTick { void onEndTick(MinecraftServer server); } \
           public interface StartLevelTick { void onStartTick(ServerLevel level); } \
           public interface EndLevelTick { void onEndTick(ServerLevel level); } }",
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerLifecycleEvents",
        "package net.fabricmc.fabric.api.event.lifecycle.v1; \
         import net.fabricmc.fabric.api.event.Event; \
         import net.minecraft.server.MinecraftServer; \
         public final class ServerLifecycleEvents { \
           public static final Event<ServerStarted> SERVER_STARTED = null; \
           public static final Event<ServerStopped> SERVER_STOPPED = null; \
           public interface ServerStarted { void onServerStarted(MinecraftServer server); } \
           public interface ServerStopped { void onServerStopped(MinecraftServer server); } }",
    ),
    (
        "net/fabricmc/loader/api/Version",
        "package net.fabricmc.loader.api; public interface Version { String getFriendlyString(); }",
    ),
    (
        "net/fabricmc/loader/api/metadata/ModMetadata",
        "package net.fabricmc.loader.api.metadata; \
         public interface ModMetadata { net.fabricmc.loader.api.Version getVersion(); }",
    ),
    (
        "net/fabricmc/loader/api/ModContainer",
        "package net.fabricmc.loader.api; \
         public interface ModContainer { net.fabricmc.loader.api.metadata.ModMetadata getMetadata(); }",
    ),
    (
        "net/fabricmc/loader/api/FabricLoader",
        "package net.fabricmc.loader.api; \
         import java.nio.file.Path; import java.util.Optional; \
         public interface FabricLoader { \
           static FabricLoader getInstance() { return null; } \
           boolean isModLoaded(String id); \
           Optional<ModContainer> getModContainer(String id); \
           Path getConfigDir(); }",
    ),
    (
        "net/minecraft/ChatFormatting",
        "package net.minecraft; public enum ChatFormatting { \
           BLACK, DARK_BLUE, DARK_GREEN, DARK_AQUA, DARK_RED, DARK_PURPLE, GOLD, GRAY, \
           DARK_GRAY, BLUE, GREEN, AQUA, RED, LIGHT_PURPLE, YELLOW, WHITE; \
           public static ChatFormatting getByCode(char code) { return null; } }",
    ),
    (
        "net/minecraft/core/Vec3i",
        "package net.minecraft.core; public class Vec3i { \
           public Vec3i(int x, int y, int z) {} \
           public int getX() { return 0; } \
           public int getY() { return 0; } \
           public int getZ() { return 0; } }",
    ),
    (
        "net/minecraft/core/BlockPos",
        "package net.minecraft.core; public class BlockPos extends Vec3i { \
           public BlockPos(int x, int y, int z) { super(x, y, z); } }",
    ),
    (
        "net/minecraft/nbt/Tag",
        "package net.minecraft.nbt; public interface Tag {}",
    ),
    (
        "net/minecraft/nbt/ListTag",
        "package net.minecraft.nbt; public class ListTag implements Tag { \
           public ListTag() {} \
           public boolean isEmpty() { return false; } \
           public int size() { return 0; } }",
    ),
    (
        "net/minecraft/nbt/CompoundTag",
        "package net.minecraft.nbt; public class CompoundTag implements Tag { \
           public CompoundTag() {} \
           public boolean isEmpty() { return false; } \
           public void putByte(String k, byte v) {} \
           public void putShort(String k, short v) {} \
           public void putInt(String k, int v) {} \
           public void putLong(String k, long v) {} \
           public void putFloat(String k, float v) {} \
           public void putDouble(String k, double v) {} \
           public void putString(String k, String v) {} \
           public void put(String k, Tag v) {} \
           public boolean contains(String k) { return false; } \
           public int size() { return 0; } }",
    ),
    (
        "net/minecraft/resources/Identifier",
        "package net.minecraft.resources; public final class Identifier { \
           public static Identifier fromNamespaceAndPath(String namespace, String path) { return null; } \
           public static Identifier parse(String s) { return null; } \
           public String getNamespace() { return null; } \
           public String getPath() { return null; } }",
    ),
    (
        "net/minecraft/server/MinecraftServer",
        "package net.minecraft.server; public class MinecraftServer { \
           public java.nio.file.Path getServerDirectory() { return null; } }",
    ),
    (
        "net/minecraft/server/level/ServerLevel",
        "package net.minecraft.server.level; public class ServerLevel { \
           public net.minecraft.world.level.gamerules.GameRules getGameRules() { return null; } }",
    ),
    (
        "net/minecraft/util/ARGB",
        "package net.minecraft.util; public final class ARGB { \
           public static int color(int a, int r, int g, int b) { return 0; } \
           public static float alphaFloat(int argb) { return 0f; } \
           public static int as8BitChannel(float f) { return 0; } }",
    ),
    (
        "net/minecraft/util/Mth",
        "package net.minecraft.util; public final class Mth { \
           public static int clamp(int v, int min, int max) { return 0; } \
           public static long clamp(long v, long min, long max) { return 0L; } \
           public static int floor(float v) { return 0; } \
           public static int floor(double v) { return 0; } \
           public static long lfloor(double v) { return 0L; } \
           public static float abs(float v) { return 0f; } }",
    ),
    (
        "net/minecraft/world/level/gamerules/GameRule",
        "package net.minecraft.world.level.gamerules; public final class GameRule<T> {}",
    ),
    (
        "net/minecraft/world/level/gamerules/GameRules",
        "package net.minecraft.world.level.gamerules; public class GameRules { \
           public static final GameRule<Boolean> KEEP_INVENTORY = null; \
           public static final GameRule<Integer> RANDOM_TICK_SPEED = null; \
           public <T> T get(GameRule<T> rule) { return null; } }",
    ),
];

fn build_tick_parity_jar(work: &Path) -> std::path::PathBuf {
    let stub_classes = work.join("api-classes");
    javac("", &sources(&work.join("api"), PARITY_API), &stub_classes);
    let classes = work.join("classes");
    javac(
        stub_classes.to_str().unwrap(),
        &sources(&work.join("src"), &[("tp/TickParityMod", TICK_PARITY_MOD)]),
        &classes,
    );
    let jar = work.join("tick-parity.jar");
    fs::write(
        &jar,
        mod_jar(
            json!({
                "schemaVersion": 1,
                "id": "tick-parity",
                "version": "1.0.0",
                "entrypoints": {"main": ["tp.TickParityMod"]}
            }),
            &classes,
            "tp",
        ),
    )
    .unwrap();
    jar
}

fn extract_transcript(report: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(console) = report["console"].as_array() {
        for entry in console {
            if let Some(line) = entry.as_str()
                && let Some((_, body)) = line.strip_prefix("TR[").and_then(|s| s.split_once("]:"))
            {
                lines.extend(body.split(" || ").map(str::to_owned));
            }
        }
    }
    lines
}

#[test]
fn two_thousand_ticks_preserve_all_model_and_worker_observations() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let jar = build_tick_parity_jar(work.path());
    let report = ticks(
        &inputs,
        &[jar],
        2000,
        &[
            "--player",
            "--fabric-session-config",
            "opt_verify_tick.cfg=seed=0",
        ],
    );
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(report["failures"], json!({}), "{report}");
    assert_eq!(
        report["ticks"]["by_event"],
        json!({
            "level_tick_end": {"dispatched": 6000, "ok": 6000, "failed": 0},
            "level_tick_start": {"dispatched": 6000, "ok": 6000, "failed": 0},
            "server_tick_end": {"dispatched": 2000, "ok": 2000, "failed": 0},
            "server_tick_start": {"dispatched": 4000, "ok": 4000, "failed": 0},
        }),
        "{report}"
    );

    let transcript = extract_transcript(&report);
    assert_eq!(transcript.len(), 2005, "expected 2005 transcript lines");
    assert!(
        transcript[0].contains("loadedSelf=true")
            && transcript[0].contains("java/lang/ref/Cleaner#create()"),
        "{}",
        transcript[0]
    );
    assert!(
        transcript[1].starts_with("INIT_WORKER true/false/1.0.0/"),
        "{}",
        transcript[1]
    );
    for tick in 1..=2000usize {
        let line = &transcript[2 + tick];
        assert!(line.starts_with(&format!("T{tick} ")), "{line}");
        assert!(line.contains(" prim=true "), "{line}");
        assert!(line.contains(" idOk=true "), "{line}");
        assert!(line.contains(" srvOk=true "), "{line}");
        if tick == 1 || tick % 5 == 0 {
            assert!(line.contains(" cfg=ok "), "{line}");
        }
    }
    let summary = &transcript[2003];
    assert!(
        summary.contains("SUMMARY start=2000 end=2000 phase=2000 lvlStart=6000 lvlEnd=6000 srvIdOk=true srvHashOk=true"),
        "{summary}"
    );
}
