//! H10's in-game round 1, headless (docs/hotspot/mod-integration.md, "Headless ticks"): a
//! two-jar Fabric pack started through `embed` exactly as the Sunrise mod starts one, then its
//! server lifecycle and tick listeners run for synthetic ticks (`decaf-hotspot ticks`).
//!
//! `tick-a` registers a `START_LEVEL_TICK` lambda that counts in its statics and crosses a new
//! `Identifier` each time (which Java then drops), a `START_SERVER_TICK` lambda, an
//! `END_SERVER_TICK` object and a `SERVER_STOPPED` lambda. The three server listeners keep only
//! the identity hash of the server they are handed, never the object. `tick-b` (which depends
//! on `tick-a`) registers an `END_LEVEL_TICK` object of its own class, which reads `tick-a`'s
//! statics and catches the refusal of a `System.in` read (the sandbox refuses it, and the bridge
//! counts the refusal on its own side, `State::refusals`), and a `START_SERVER_TICK` lambda in
//! a named phase.
//!
//! What it pins:
//! * the level listeners run on their own Java objects every tick, in order, with the pack's
//!   statics carried from one window to the next and across the two jars (`tick-b` prints what
//!   it saw to the host's console, which the report carries);
//! * `tick-b`'s object listener is found though its class is not in the pack's first jar
//!   (`game_listeners_in_jvm`);
//! * the server listeners are handed the server as its exact class (`DedicatedServer` here: the
//!   ticks run a dedicated server's order), and as one object for the whole session though no
//!   mod holds it and Java collects between ticks (`--gc-between`): the bridge pins it
//!   (`State::set_server_class`, H10 in-game round 2);
//! * a listener registered in a named phase (`register(phase, listener)`) is pinned like one
//!   registered without, and runs every tick (round 2);
//! * what the bridge counted on its own side during a firing reaches the host at the next
//!   hand-over (`Session::hand_over`'s drain), every tick;
//! * the host handed out and back around every firing loses nothing: the `Identifier`s the
//!   level ticks crossed and Java collected while the host was out (`--gc-between`) are
//!   released into the host once it is back, so its retained values do not grow with the ticks;
//! * the same holds with a collection point after every firing (`--collect-per-firing`).
//!
//! Inputs as `fabric_modmeta` (skipped without them, failed with `DECAF_REQUIRE_MODMETA=1`):
//! `DECAF_MODMETA_SHIMS` (the production shim release: Fabric API's event classes are shims
//! there), `DECAF_FABRIC_CP`, and `DECAF_FABRIC_RESOLVER_CP` (`scripts/fetch_loader.sh`) for the
//! real Fabric Loader's selection.
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

#[path = "embed_ticks/client_tasks.rs"]
mod client_tasks;
#[path = "embed_ticks/command_order.rs"]
mod command_order;
#[path = "embed_ticks/command_run.rs"]
mod command_run;
#[path = "embed_ticks/falling_tree.rs"]
mod falling_tree;
#[path = "embed_ticks/kiwi_attack.rs"]
mod kiwi_attack;
#[path = "embed_ticks/kiwi_eval.rs"]
mod kiwi_eval;
#[path = "embed_ticks/lifecycle.rs"]
mod lifecycle;

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Inputs {
    facts: PathBuf,
    cp: String,
}

fn inputs() -> Option<Inputs> {
    let shims = std::env::var_os("DECAF_MODMETA_SHIMS");
    let cp = std::env::var("DECAF_FABRIC_CP").ok();
    let resolver = std::env::var_os("DECAF_FABRIC_RESOLVER_CP");
    let (Some(shims), Some(cp), Some(_)) = (shims, cp, resolver) else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MODMETA").is_none(),
            "DECAF_REQUIRE_MODMETA is set but DECAF_MODMETA_SHIMS, DECAF_FABRIC_CP or \
             DECAF_FABRIC_RESOLVER_CP is not"
        );
        eprintln!(
            "skipped: needs DECAF_MODMETA_SHIMS, DECAF_FABRIC_CP and DECAF_FABRIC_RESOLVER_CP"
        );
        return None;
    };
    let shims = PathBuf::from(shims);
    // The build's own shim jar swapped for the release's in its place (realpack-r20): Decaf's
    // runtime classes stay ahead of every shim, since the release has a stub of the Mixin
    // service's name (`MixinServiceKnot`) and Decaf's own must be the one found.
    let release_jar = shims.join("shims.jar").to_str().unwrap().to_owned();
    let cp = cp
        .split(':')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            if entry.ends_with("shims-fabric.jar") {
                release_jar.clone()
            } else {
                entry.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(":");
    assert!(
        cp.split(':').any(|entry| entry == release_jar),
        "the build's class path has no shims-fabric.jar to swap: {cp}"
    );
    Some(Inputs {
        facts: shims.join("facts.txt"),
        cp,
    })
}

/// Compile-only stand-ins for the loader's, Fabric API's and the game's declarations: at run
/// time the shims answer them.
const API: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/fabricmc/api/DedicatedServerModInitializer",
        "package net.fabricmc.api; public interface DedicatedServerModInitializer { void onInitializeServer(); }",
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
           public static final Event<ServerStopped> SERVER_STOPPED = null; \
           public interface ServerStopped { void onServerStopped(MinecraftServer server); } }",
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
        "net/minecraft/world/level/gamerules/GameRule",
        "package net.minecraft.world.level.gamerules; public final class GameRule<T> {}",
    ),
    (
        "net/minecraft/world/level/gamerules/GameRules",
        "package net.minecraft.world.level.gamerules; public class GameRules { \
         public static final GameRule<Boolean> NATURAL_HEALTH_REGENERATION = null; \
         public static final GameRule<Boolean> KEEP_INVENTORY = null; \
         public static final GameRule<Integer> RANDOM_TICK_SPEED = null; \
         public <T> T get(GameRule<T> rule) { return null; } }",
    ),
    // `UseBlockCallback` and what it is handed and answers (H10 in-game round 3). The answer's
    // constants are typed as their records, as in the game (the shims' fields are).
    (
        "net/fabricmc/fabric/api/event/player/UseBlockCallback",
        "package net.fabricmc.fabric.api.event.player; \
         import net.fabricmc.fabric.api.event.Event; \
         public interface UseBlockCallback { \
           Event<UseBlockCallback> EVENT = null; \
           net.minecraft.world.InteractionResult interact( \
             net.minecraft.world.entity.player.Player player, \
             net.minecraft.world.level.Level world, net.minecraft.world.InteractionHand hand, \
             net.minecraft.world.phys.BlockHitResult hitResult); }",
    ),
    (
        "net/minecraft/world/InteractionResult",
        "package net.minecraft.world; public interface InteractionResult { \
         InteractionResult.Success SUCCESS = null; InteractionResult.Fail FAIL = null; \
         InteractionResult.Pass PASS = null; \
         final class Success implements InteractionResult {} \
         final class Fail implements InteractionResult {} \
         final class Pass implements InteractionResult {} }",
    ),
    (
        "net/minecraft/world/InteractionHand",
        "package net.minecraft.world; public enum InteractionHand { MAIN_HAND, OFF_HAND }",
    ),
    (
        "net/minecraft/world/entity/player/Player",
        "package net.minecraft.world.entity.player; public class Player {}",
    ),
    (
        "net/minecraft/world/level/Level",
        "package net.minecraft.world.level; public class Level {}",
    ),
    (
        "net/minecraft/world/phys/BlockHitResult",
        "package net.minecraft.world.phys; public class BlockHitResult { \
         public net.minecraft.core.BlockPos getBlockPos() { return null; } \
         public net.minecraft.core.Direction getDirection() { return null; } }",
    ),
    (
        "net/minecraft/core/BlockPos",
        "package net.minecraft.core; public class BlockPos extends Vec3i {}",
    ),
    (
        "net/minecraft/core/Vec3i",
        "package net.minecraft.core; public class Vec3i { \
         public int getX() { return 0; } public int getY() { return 0; } \
         public int getZ() { return 0; } }",
    ),
    (
        "net/minecraft/core/Direction",
        "package net.minecraft.core; public enum Direction { DOWN, UP, NORTH, SOUTH, WEST, EAST }",
    ),
    (
        "net/minecraft/resources/Identifier",
        "package net.minecraft.resources; public final class Identifier { \
         public static Identifier fromNamespaceAndPath(String namespace, String path) { return null; } \
         public static void decafNotInTheGame() {} }",
    ),
];

const TICK_A: &str = r#"package a;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
public class A implements ModInitializer {
    public static int ticks;
    public static int ends;
    public static int levelTicks;
    // The first server's identity hash, never the server itself: nothing of the pack keeps the
    // object alive, so it is one object across the ticks only if the bridge keeps it.
    static int server;
    static boolean oneServer = true;
    static void handed(MinecraftServer handed) {
        int id = System.identityHashCode(handed);
        if (server == 0) server = id;
        else if (server != id) oneServer = false;
    }
    @Override public void onInitialize() {
        ServerTickEvents.START_SERVER_TICK.register(server -> { ticks++; handed(server); });
        ServerTickEvents.START_LEVEL_TICK.register(level -> {
            levelTicks++;
            if (Identifier.fromNamespaceAndPath("tick_a", "t" + levelTicks) == null) {
                throw new IllegalStateException("no Identifier");
            }
        });
        ServerTickEvents.END_SERVER_TICK.register(new End());
        ServerLifecycleEvents.SERVER_STOPPED.register(server -> {
            handed(server);
            System.out.println("tick-a stopped: " + ticks + " starts, " + ends + " ends, server "
                + server.getClass().getName() + ", one object " + oneServer);
        });
    }
    static final class End implements ServerTickEvents.EndTick {
        @Override public void onEndTick(MinecraftServer server) {
            if (++ends != ticks) throw new IllegalStateException("end before start");
            handed(server);
        }
    }
}
"#;

const TICK_B: &str = r#"package b;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.level.ServerLevel;
public class B implements ModInitializer {
    public static int seen;
    public static int refused;
    public static int phased;
    public static String caught = "nothing";
    @Override public void onInitialize() {
        ServerTickEvents.END_LEVEL_TICK.register(new Seen());
        ServerTickEvents.START_SERVER_TICK.register(
            Identifier.fromNamespaceAndPath("tick_b", "late"), server -> phased++);
    }
    static final class Seen implements ServerTickEvents.EndLevelTick {
        @Override public void onEndTick(ServerLevel level) {
            // Each level's end follows its start: tick-a's count is one ahead of ours.
            if (++seen != a.A.levelTicks) throw new IllegalStateException("end before start");
            try {
                // The sandbox refuses `System.in`: a refusal the bridge counts on its side.
                if (System.in == null) seen += 1000;
            } catch (Throwable refusal) {
                refused++;
                caught = refusal.getClass().getName();
            }
            if (seen % 60 == 0) {
                System.out.println("tick-b: " + seen + " level ends after " + a.A.levelTicks
                    + " level starts, " + refused + " refused (" + caught + "), server ticks "
                    + a.A.ticks + ", phased " + phased);
            }
        }
    }
}
"#;

/// `tick-c`, the start failures of H10 in-game round 2, one per entrypoint in this order: a class
/// initializer the sandbox refuses (`System.in`), the same class again (the JVM's `Could not
/// initialize class`, whose cause keeps the refusal), and a method the game's `Identifier` lacks
/// (compiled against the stub's `decafNotInTheGame`, run against the shim: a shim gap).
const TICK_C: &[(&str, &str)] = &[
    (
        "c/Refused",
        "package c; public final class Refused { \
         static final Object IN = System.in; public static void touch() {} }",
    ),
    (
        "c/First",
        "package c; public final class First implements net.fabricmc.api.ModInitializer { \
         @Override public void onInitialize() { Refused.touch(); } }",
    ),
    (
        "c/Again",
        "package c; public final class Again implements net.fabricmc.api.ModInitializer { \
         @Override public void onInitialize() { Refused.touch(); } }",
    ),
    (
        "c/Gap",
        "package c; public final class Gap implements net.fabricmc.api.ModInitializer { \
         @Override public void onInitialize() { \
         net.minecraft.resources.Identifier.decafNotInTheGame(); } }",
    ),
];

/// `tick-d` (H10 in-game round 3): two listeners of `START_SERVER_TICK` in the phases
/// `tick_d:a` and `tick_d:b`, which sort `a` first by name, and `addPhaseOrdering(b, a)`, so
/// Fabric runs `b`'s first. Its `END_SERVER_TICK` listener prints the order so far and throws.
const TICK_D: &[(&str, &str)] = &[(
    "d/D",
    r#"package d;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
public class D implements ModInitializer {
    public static final StringBuilder order = new StringBuilder();
    @Override public void onInitialize() {
        Identifier a = Identifier.fromNamespaceAndPath("tick_d", "a");
        Identifier b = Identifier.fromNamespaceAndPath("tick_d", "b");
        ServerTickEvents.START_SERVER_TICK.register(a, server -> order.append('a'));
        ServerTickEvents.START_SERVER_TICK.register(b, server -> order.append('b'));
        ServerTickEvents.START_SERVER_TICK.addPhaseOrdering(b, a);
        ServerTickEvents.END_SERVER_TICK.register(new Thrower());
    }
    static final class Thrower implements ServerTickEvents.EndTick {
        @Override public void onEndTick(MinecraftServer server) {
            System.out.println("tick-d order " + order);
            throw new IllegalStateException("tick-d threw");
        }
    }
}
"#,
)];

fn javac(classpath: &str, sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-cp", classpath, "-d"])
        .arg(out)
        .args(sources)
        .output()
        .expect("javac");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

/// A jar of `metadata` and every class under `classes/<package>`.
fn mod_jar(metadata: Value, classes: &Path, package: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(metadata.to_string().as_bytes()).unwrap();
    let mut names: Vec<_> = fs::read_dir(classes.join(package))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    names.sort();
    for name in names {
        zip.start_file(format!("{package}/{name}"), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&fs::read(classes.join(package).join(&name)).unwrap())
            .unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Writes each `(internal name, source)` under `dir` as a `.java` file: their paths.
fn sources(dir: &Path, files: &[(&str, &str)]) -> Vec<PathBuf> {
    files
        .iter()
        .map(|(name, text)| {
            let path = dir.join(format!("{name}.java"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        })
        .collect()
}

/// The compile-only stand-ins ([`API`]), compiled under `work`: their class directory.
fn stubs(work: &Path) -> PathBuf {
    let stub_classes = work.join("api-classes");
    javac("", &sources(&work.join("api"), API), &stub_classes);
    stub_classes
}

/// The two jars, built in `work`.
fn pack(work: &Path) -> [PathBuf; 2] {
    let stub_classes = stubs(work);
    let src = work.join("src");
    fs::create_dir_all(src.join("a")).unwrap();
    fs::create_dir_all(src.join("b")).unwrap();
    fs::write(src.join("a/A.java"), TICK_A).unwrap();
    fs::write(src.join("b/B.java"), TICK_B).unwrap();
    let classes = work.join("classes");
    javac(
        stub_classes.to_str().unwrap(),
        &[src.join("a/A.java")],
        &classes,
    );
    javac(
        &format!("{}:{}", stub_classes.display(), classes.display()),
        &[src.join("b/B.java")],
        &classes,
    );
    let a = work.join("tick-a.jar");
    let b = work.join("tick-b.jar");
    fs::write(
        &a,
        mod_jar(
            json!({"schemaVersion": 1, "id": "tick-a", "version": "1.0.0",
                   "entrypoints": {"main": ["a.A"]}}),
            &classes,
            "a",
        ),
    )
    .unwrap();
    fs::write(
        &b,
        mod_jar(
            json!({"schemaVersion": 1, "id": "tick-b", "version": "1.0.0",
                   "entrypoints": {"main": ["b.B"]}, "depends": {"tick-a": "*"}}),
            &classes,
            "b",
        ),
    )
    .unwrap();
    [a, b]
}

/// One `decaf-hotspot ticks` over the pack: its report.
fn ticks(inputs: &Inputs, jars: &[PathBuf], n: usize, extra: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .args(["ticks", "--kind", "fabric", "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .args(["--n", &n.to_string()])
        .args(extra)
        .args(jars)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let report = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<Value>(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "no JSON report (exit {}): {stdout}\n{}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            )
        });
    assert!(out.status.success(), "{report}");
    report
}

#[test]
fn a_two_jar_pack_runs_its_tick_listeners_on_hotspot() {
    let Some(inputs) = inputs() else { return };
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-ticks-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let jars = pack(&work.0);
    const N: usize = 20;
    for extra in [
        &["--gc-between"][..],
        &["--gc-between", "--collect-per-firing"],
    ] {
        let report = ticks(&inputs, &jars, N, extra);
        eprintln!("{extra:?}: {report}");
        assert_eq!(report["status"], "ok", "{report}");
        assert_eq!(report["start"]["ran"], 2, "{report}");
        assert_eq!(report["start"]["failures"], 0, "{report}");
        // Every listener the pack registered is one the engine runs, `tick-b`'s object
        // included (its class is not in the pack's first jar).
        assert_eq!(
            report["listeners"]["dispatched"],
            json!({"server_tick_start": 2, "server_tick_end": 1, "level_tick_start": 1,
                   "level_tick_end": 1, "server_stopped": 1}),
            "{report}"
        );
        assert_eq!(report["listeners"]["withheld"], json!({}), "{report}");
        let by_event = &report["ticks"]["by_event"];
        let gaps = &report["gaps"];
        // The level listeners run every tick on every level, in order, and `tick-b` reads
        // `tick-a`'s statics: 60 is 3 levels times 20 ticks.
        assert_eq!(N, 20);
        assert_eq!(
            by_event["level_tick_start"],
            json!({"dispatched": 3 * N, "ok": 3 * N, "failed": 0}),
            "{report}"
        );
        assert_eq!(
            by_event["level_tick_end"],
            json!({"dispatched": 3 * N, "ok": 3 * N, "failed": 0}),
            "{report}"
        );
        // Every server listener ran: 20 server ticks by the time the last level ended, and the
        // phase-registered lambda each tick. The pack's `System.out` is the host's console (the
        // sandbox's), which the report carries.
        let console: Vec<&str> = report["console"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        assert!(
            console.contains(
                &"tick-b: 60 level ends after 60 level starts, 60 refused (decaf.rt.Refused), server ticks 20, phased 20"
            ),
            "{console:?}"
        );
        // One exact `DedicatedServer` from the first tick to the stop, though Java collected
        // between the ticks and no mod held it.
        assert!(
            console.contains(
                &"tick-a stopped: 20 starts, 20 ends, server net.minecraft.server.dedicated.DedicatedServer, one object true"
            ),
            "{console:?}"
        );
        // Neither round 1 gap is left: no listener lacks its server or its pin.
        let round_one: Vec<_> = gaps
            .as_object()
            .unwrap()
            .keys()
            .filter(|key| key.contains("MinecraftServer; to hand it") || key.contains("not pinned"))
            .collect();
        assert!(round_one.is_empty(), "{report}");
        assert_eq!(
            by_event["server_tick_start"],
            json!({"dispatched": 2 * N, "ok": 2 * N, "failed": 0}),
            "{report}"
        );
        assert_eq!(
            by_event["server_tick_end"],
            json!({"dispatched": N, "ok": N, "failed": 0}),
            "{report}"
        );
        assert_eq!(
            report["lifecycle"]["server_stopped"],
            json!({"dispatched": 1, "ok": 1, "failed": 0}),
            "{report}"
        );
        // The refused `System.in` `tick-b` caught is the bridge's own count: each tick's three
        // reach the host at that tick's hand-overs, so every tick counts those 3 and nothing
        // else.
        let refused: Vec<_> = gaps
            .as_object()
            .unwrap()
            .iter()
            .filter(|(key, _)| {
                key.starts_with("bridge: hotspot: ") && key.contains("java/lang/System#in")
            })
            .collect();
        assert_eq!(refused.len(), 1, "{report}");
        assert_eq!(*refused[0].1, 3 * N, "{report}");
        assert_eq!(report["bridge_counts_drained"], 3 * N, "{report}");
        assert_eq!(report["ticks"]["last"]["counted"], 3, "{report}");
        // The level ticks crossed 3N Identifiers, which Java dropped while the host was out:
        // their releases reached the host, so its retained values did not grow with them.
        let retained = &report["retained"];
        let (start, end) = (
            retained["after_start"].as_u64().unwrap(),
            retained["after_gc"].as_u64().unwrap(),
        );
        assert!(end < start + (N as u64), "{retained}");
    }
}

/// H10 in-game round 2: every start failure is classified, and a shim gap is counted. In game the
/// 188-mod pack showed each shape: a library's class initializer refused in one entrypoint and
/// failing every later one with `Could not initialize class` (Puzzles Lib's `ProxyImpl`), and
/// `LinkageError`s naming shim members.
#[test]
fn start_failures_trace_to_a_refusal_or_a_counted_shim_gap() {
    let Some(inputs) = inputs() else { return };
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-causes-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let stub_classes = stubs(&work.0);
    let classes = work.0.join("classes");
    javac(
        stub_classes.to_str().unwrap(),
        &sources(&work.0.join("src"), TICK_C),
        &classes,
    );
    let c = work.0.join("tick-c.jar");
    fs::write(
        &c,
        mod_jar(
            json!({"schemaVersion": 1, "id": "tick-c", "version": "1.0.0",
                   "entrypoints": {"main": ["c.First", "c.Again", "c.Gap"]}}),
            &classes,
            "c",
        ),
    )
    .unwrap();
    let report = ticks(&inputs, &[c], 1, &[]);
    eprintln!("{report}");
    let start = &report["start"];
    assert_eq!(start["ran"], 0, "{report}");
    let causes: Vec<&str> = start["failures_by_cause"]
        .as_array()
        .unwrap()
        .iter()
        .map(|failure| failure["cause"].as_str().unwrap())
        .collect();
    assert_eq!(
        causes,
        ["refused", "refused_earlier", "shim_gap"],
        "{report}"
    );
    // The gap is counted once, under the error's own text, which names the member.
    assert_eq!(
        report["start_shim_gaps"],
        json!({"bridge: hotspot: shim gap: java.lang.NoSuchMethodError: \
                'void net.minecraft.resources.Identifier.decafNotInTheGame()'": 1}),
        "{report}"
    );
}

/// H10 in-game round 3: `ticks` runs each event's listeners in Fabric's phase order, as the mod
/// does (review m1), and a listener's failure names its callback's class.
/// `tick-e`: three `UseBlockCallback` listeners. The first answers `PASS`, the second
/// `SUCCESS`, and the third (`FAIL`) must never run: Fabric's invoker stops at the first answer
/// that isn't `PASS`.
const TICK_E: &[(&str, &str)] = &[(
    "e/E",
    r#"package e;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.UseBlockCallback;
import net.minecraft.world.InteractionResult;
public class E implements ModInitializer {
    @Override public void onInitialize() {
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            System.out.println("use-e pass");
            return InteractionResult.PASS;
        });
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            System.out.println("use-e success");
            return InteractionResult.SUCCESS;
        });
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            System.out.println("use-e never");
            return InteractionResult.FAIL;
        });
    }
}
"#,
)];

/// `tick-h`: two `UseBlockCallback` listeners that read their click. Both keep the first
/// listener's hit and position of every click, so each later click on that same face meets the
/// live objects of the ones before it.
const TICK_H: &[(&str, &str)] = &[(
    "h/H",
    r#"package h;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.UseBlockCallback;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.phys.BlockHitResult;
public class H implements ModInitializer {
    static final List<BlockHitResult> hits = new ArrayList<>();
    static final List<BlockPos> positions = new ArrayList<>();
    @Override public void onInitialize() {
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            BlockPos pos = hit.getBlockPos();
            for (BlockHitResult old : hits) {
                if (old == hit) throw new AssertionError("two clicks shared a hit");
            }
            for (BlockPos old : positions) {
                if (old == pos) throw new AssertionError("two clicks shared a position");
            }
            hits.add(hit);
            positions.add(pos);
            return InteractionResult.PASS;
        });
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            BlockPos pos = hit.getBlockPos();
            if (hit != hits.get(hits.size() - 1)) throw new AssertionError("another hit");
            if (pos != positions.get(positions.size() - 1)) throw new AssertionError("another pos");
            if (pos != hit.getBlockPos()) throw new AssertionError("a position per read");
            if (hit.getDirection() != Direction.UP) throw new AssertionError("face");
            if (hand != InteractionHand.MAIN_HAND) throw new AssertionError("hand");
            System.out.println("use-h " + hits.size() + " at " + pos.getX() + "," + pos.getY()
                    + "," + pos.getZ());
            return InteractionResult.PASS;
        });
    }
}
"#,
)];

/// `tick-w`: three `UseBlockCallback` listeners that read the clicked block. The first and the
/// last ask the live world for its state and whether its block is a `Marked`, as a mod asks for
/// its own kind of block. The second asks again after a write it has no answer for. `w:lamp` is
/// the pack's own `Marked` block.
const TICK_W: &[(&str, &str)] = &[
    ("w/Marked", "package w; public interface Marked {}"),
    (
        "w/Lamp",
        r#"package w;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Lamp extends Block implements Marked {
    Lamp(BlockBehaviour.Properties properties) { super(properties); }
}
"#,
    ),
    (
        "w/W",
        r#"package w;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.player.UseBlockCallback;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class W implements ModInitializer {
    static Lamp lamp;
    static boolean marked(Level world, BlockPos pos) {
        BlockState state = world.getBlockState(pos);
        if (state != world.getBlockState(pos)) throw new AssertionError("a state per read");
        Block block = state.getBlock();
        boolean marked = block instanceof Marked;
        if (marked && block != lamp) throw new AssertionError("another lamp");
        return marked;
    }
    @Override public void onInitialize() {
        var key = ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("w", "lamp"));
        lamp = new Lamp(BlockBehaviour.Properties.of().setId(key));
        Registry.register(BuiltInRegistries.BLOCK, key, lamp);
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            System.out.println("use-w first " + marked(world, hit.getBlockPos()));
            return InteractionResult.PASS;
        });
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            BlockPos pos = hit.getBlockPos();
            try {
                world.removeBlock(pos, false);
                System.out.println("use-w removed");
            } catch (Throwable unanswered) {
                // What a mod that swallows everything does.
            }
            String read = "refused";
            try {
                if (world.getBlockState(pos).getBlock() != null) read = "answered";
            } catch (Throwable unanswered) {
                // Read below.
            }
            System.out.println("use-w after a write " + read);
            return InteractionResult.PASS;
        });
        UseBlockCallback.EVENT.register((player, world, hand, hit) -> {
            boolean marked = marked(world, hit.getBlockPos());
            System.out.println("use-w last " + marked);
            return marked ? InteractionResult.SUCCESS : InteractionResult.PASS;
        });
    }
}
"#,
    ),
];

/// One fixture of `files` (package `package`, entrypoint `<package>.<Main>`) as a mod jar in
/// `work`.
fn fixture(work: &Path, files: &[(&str, &str)], package: &str, main: &str) -> PathBuf {
    fixture_against(work, "", files, package, main)
}

/// [`fixture`], compiled against `cp` first: the shims' own declarations, where the stand-ins
/// ([`API`]) lack a class.
fn fixture_against(
    work: &Path,
    cp: &str,
    files: &[(&str, &str)],
    package: &str,
    main: &str,
) -> PathBuf {
    let stub_classes = stubs(work);
    let classes = work.join("classes");
    javac(
        &[cp, stub_classes.to_str().unwrap()]
            .into_iter()
            .filter(|entry| !entry.is_empty())
            .collect::<Vec<_>>()
            .join(":"),
        &sources(&work.join("src"), files),
        &classes,
    );
    let jar = work.join(format!("tick-{package}.jar"));
    fs::write(
        &jar,
        mod_jar(
            json!({"schemaVersion": 1, "id": format!("tick-{package}"), "version": "1.0.0",
                   "entrypoints": {"main": [format!("{package}.{main}")]}}),
            &classes,
            package,
        ),
    )
    .unwrap();
    jar
}

/// The pack's last console lines that start with `prefix`.
fn console_lines<'r>(report: &'r Value, prefix: &str) -> Vec<&'r str> {
    report["console"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|line| line.starts_with(prefix))
        .collect()
}

/// The virtual dedicated world lives directly under the loader's game folder.
#[test]
fn headless_server_ticks_read_the_virtual_directory() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let source = r#"package directory;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
public final class ReadDirectory implements ModInitializer {
    public void onInitialize() {
        ServerTickEvents.START_SERVER_TICK.register(server -> {
            if (!"/horizon/game".equals(server.getServerDirectory().toString()))
                throw new AssertionError("unexpected dedicated server directory");
        });
    }
}
"#;
    let jar = fixture(
        work.path(),
        &[("directory/ReadDirectory", source)],
        "directory",
        "ReadDirectory",
    );
    let report = ticks(&inputs, &[jar], 2, &[]);
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(
        report["ticks"]["by_event"]["server_tick_start"],
        json!({"dispatched": 2, "ok": 2, "failed": 0}),
        "{report}"
    );
    assert_eq!(report["ticks"]["counted_total"], 0, "{report}");
}

/// A dedicated server writes `server.properties` after its entrypoints
/// (docs/hotspot/sandbox.md, "What the launch makes itself"): an initializer is told it is
/// absent, and the session it starts no longer holds it to be.
#[test]
fn a_started_server_session_does_not_hold_server_properties_absent() {
    use decaf_hotspot::embed;
    use decaf_hotspot::vm::{Vm, VmConfig};

    const NAME: &str = "a_started_server_session_does_not_hold_server_properties_absent";
    let Some(inputs) = inputs() else { return };
    // Its JVM runs in a process of its own: one test of this file creates one in-process.
    if std::env::var_os("DECAF_MADE_CHILD").is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env("DECAF_MADE_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let source = r#"package made;
import java.nio.file.Files;
import java.nio.file.Path;
import net.fabricmc.api.DedicatedServerModInitializer;
public final class ReadProperties implements DedicatedServerModInitializer {
    public void onInitializeServer() {
        if (Files.exists(Path.of("server.properties")))
            throw new AssertionError("server.properties before the server wrote it");
    }
}
"#;
    let classes = work.path().join("classes");
    javac(
        stubs(work.path()).to_str().unwrap(),
        &sources(&work.path().join("src"), &[("made/ReadProperties", source)]),
        &classes,
    );
    let jar = work.path().join("made.jar");
    fs::write(
        &jar,
        mod_jar(
            json!({"schemaVersion": 1, "id": "made", "version": "1.0.0",
                   "entrypoints": {"server": ["made.ReadProperties"]}}),
            &classes,
            "made",
        ),
    )
    .unwrap();

    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    let mut env = unsafe { att.raw_env() };
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let jars = vec![jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "server",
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
    assert!(start.failures.is_empty(), "{:?}", start.failures);
    // The model session stores its file state into the host here.
    session.collection_point().unwrap();
    let mut unknown = |name: &str| {
        let path = format!("/horizon/game/{name}");
        session
            .with_host(|host| host.io_file_unknown(&path))
            .unwrap()
    };
    assert!(unknown("server.properties"));
    assert!(unknown("world/level.dat"));
    assert!(!unknown("made-by-nobody.txt"));
    assert_eq!(session.close(&mut env), None);
}

/// Read a true, a false and an integer rule through the real level listener path.
/// The native runtime separately checks all 58 defaults against a fresh world's rules.
#[test]
fn headless_level_ticks_read_fresh_dedicated_rules() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let source = r#"package rules;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.world.level.gamerules.GameRules;
public final class ReadRules implements ModInitializer {
    public void onInitialize() {
        ServerTickEvents.END_LEVEL_TICK.register(level -> {
            GameRules rules = level.getGameRules();
            if (!rules.get(GameRules.NATURAL_HEALTH_REGENERATION)
                    || rules.get(GameRules.KEEP_INVENTORY)
                    || rules.get(GameRules.RANDOM_TICK_SPEED) != 3)
                throw new AssertionError("unexpected dedicated server rules");
        });
    }
}
"#;
    let jar = fixture(
        work.path(),
        &[("rules/ReadRules", source)],
        "rules",
        "ReadRules",
    );
    let report = ticks(&inputs, &[jar], 2, &[]);
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(
        report["ticks"]["by_event"]["level_tick_end"],
        json!({"dispatched": 6, "ok": 6, "failed": 0}),
        "{report}"
    );
    assert_eq!(report["ticks"]["counted_total"], 0, "{report}");
}

/// A click by a player who crosses (`--player`) runs its listeners, and their answers decide it:
/// the `PASS` listener, then the `SUCCESS` one, whose answer stops the firing before the `FAIL`
/// one. The clicks are all on one block face.
#[test]
fn use_block_listeners_decide_a_click_by_an_online_player() {
    let Some(inputs) = inputs() else { return };
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-use-live-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();

    let e = fixture(&work.0.join("e"), TICK_E, "e", "E");
    let report = ticks(&inputs, &[e], 2, &["--use-block", "--player"]);
    eprintln!("{report}");
    assert_eq!(report["start"]["ran"], 1, "{report}");
    assert_eq!(report["failures"], json!({}), "{report}");
    // The listener a decision skips is dispatched and does not run.
    assert_eq!(
        report["ticks"]["by_event"]["use_block"],
        json!({"dispatched": 6, "ok": 6, "failed": 0}),
        "{report}"
    );
    assert_eq!(
        report["use_block"],
        json!({"SUCCESS after 2 ran": 2}),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "use-e"),
        ["use-e pass", "use-e success", "use-e pass", "use-e success"],
        "{report}"
    );
}

/// Fabric hands every listener of one click the same `BlockHitResult`, whose `getBlockPos()` is
/// one object, and the next click on that face makes others, though the pack still holds the
/// first ones. Both listeners answer `PASS`, so the click stays the game's.
#[test]
fn a_click_is_one_hit_for_every_listener_and_the_next_click_another() {
    let Some(inputs) = inputs() else { return };
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-use-hit-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();

    let h = fixture(&work.0.join("h"), TICK_H, "h", "H");
    let report = ticks(
        &inputs,
        &[h],
        3,
        &["--use-block", "--player", "--gc-between"],
    );
    eprintln!("{report}");
    assert_eq!(report["start"]["ran"], 1, "{report}");
    assert_eq!(report["failures"], json!({}), "{report}");
    assert_eq!(
        report["use_block"],
        json!({"PASS after 2 ran": 3}),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "use-h"),
        [
            "use-h 1 at 1,64,2",
            "use-h 2 at 1,64,2",
            "use-h 3 at 1,64,2"
        ],
        "{report}"
    );
}

/// A click's listeners read the clicked block's state from the live world: a mod's own block is
/// the very object it registered, `instanceof` its interface, and decides the click; a vanilla
/// block is named and is not. After a write without an answer that listener reads nothing more,
/// and the next one reads the live block again. Without a state every read fails.
#[test]
fn use_block_listeners_read_the_clicked_blocks_live_state() {
    let Some(inputs) = inputs() else { return };
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-use-state-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let w = fixture_against(&work.0.join("w"), &inputs.cp, TICK_W, "w", "W");

    for (clicked, marked, decided) in [
        ("w:lamp", true, "SUCCESS after 3 ran"),
        ("minecraft:stone", false, "PASS after 3 ran"),
        ("minecraft:oak_log[axis=y]", false, "PASS after 3 ran"),
    ] {
        let report = ticks(
            &inputs,
            std::slice::from_ref(&w),
            2,
            &[
                "--use-block",
                "--player",
                "--gc-between",
                "--clicked",
                clicked,
            ],
        );
        eprintln!("{clicked}: {report}");
        assert_eq!(report["start"]["ran"], 1, "{report}");
        assert_eq!(report["failures"], json!({}), "{report}");
        assert_eq!(report["use_block"], json!({decided: 2}), "{report}");
        let click = [
            format!("use-w first {marked}"),
            "use-w after a write refused".to_owned(),
            format!("use-w last {marked}"),
        ];
        assert_eq!(
            console_lines(&report, "use-w"),
            [&click[..], &click[..]].concat(),
            "{report}"
        );
    }

    // The block's chunk isn't loaded, or the host can't name the state.
    let report = ticks(
        &inputs,
        std::slice::from_ref(&w),
        2,
        &["--use-block", "--player"],
    );
    assert_eq!(
        report["ticks"]["by_event"]["use_block"],
        json!({"dispatched": 6, "ok": 2, "failed": 4}),
        "{report}"
    );
    assert_eq!(
        report["use_block"],
        json!({"PASS after 1 ran": 2}),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "use-w"),
        ["use-w after a write refused"; 2],
        "{report}"
    );
}

/// H10 in-game round 3: `UseBlockCallback` listeners are dispatched on HotSpot, and none of
/// them is answered for while an argument can't cross. Here that is the player: no façade names
/// player 1, so the bridge has no exact `ServerPlayer` for them. Each listener fails, counted
/// under `no …Player; to hand it` with the bridge's reason in its failure, none runs, and the
/// firing decides nothing. `use_block_listeners_decide_a_click_by_an_online_player` is the same
/// pack with a player who crosses. This test fails if a listener's call is ever skipped
/// silently or answered for.
#[test]
fn use_block_listeners_are_dispatched_and_fail_counted_on_the_player() {
    let Some(inputs) = inputs() else { return };
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-use-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();

    let e = fixture(&work.0.join("e"), TICK_E, "e", "E");
    let report = ticks(&inputs, &[e], 2, &["--use-block"]);
    eprintln!("{report}");
    assert_eq!(report["start"]["ran"], 1, "{report}");
    assert_eq!(
        report["listeners"]["dispatched"]["use_block"], 3,
        "{report}"
    );
    assert_eq!(
        report["ticks"]["by_event"]["use_block"],
        json!({"dispatched": 6, "ok": 0, "failed": 6}),
        "{report}"
    );
    let player = "bridge: hotspot: listener for UseBlockCallback.EVENT: no \
                  Lnet/minecraft/world/entity/player/Player; to hand it";
    assert_eq!(report["gaps"][player], 6, "{report}");
    assert_eq!(
        report["use_block"],
        json!({"PASS after 0 ran": 2}),
        "{report}"
    );
    assert!(console_lines(&report, "use-e").is_empty(), "{report}");
}

#[test]
fn listeners_run_in_phase_order_and_a_failure_names_its_class() {
    let Some(inputs) = inputs() else { return };
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-phases-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let stub_classes = stubs(&work.0);
    let classes = work.0.join("classes");
    javac(
        stub_classes.to_str().unwrap(),
        &sources(&work.0.join("src"), TICK_D),
        &classes,
    );
    let d = work.0.join("tick-d.jar");
    fs::write(
        &d,
        mod_jar(
            json!({"schemaVersion": 1, "id": "tick-d", "version": "1.0.0",
                   "entrypoints": {"main": ["d.D"]}}),
            &classes,
            "d",
        ),
    )
    .unwrap();
    let report = ticks(&inputs, &[d], 2, &[]);
    eprintln!("{report}");
    assert_eq!(report["start"]["ran"], 1, "{report}");
    let console: Vec<&str> = report["console"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|line| line.starts_with("tick-d order"))
        .collect();
    assert_eq!(
        console,
        ["tick-d order ba", "tick-d order baba"],
        "{report}"
    );
    assert_eq!(
        report["failures"],
        json!({"d.D$Thrower: java.lang.IllegalStateException: tick-d threw": 2}),
        "{report}"
    );
}

/// H10 in-game r4 B5: a dual-loader jar (`fabric.mod.json` beside `META-INF/neoforge.mods.toml`)
/// with a Mixin config of each loader's. Fabric's `dual.fabric.mixins.json` (package
/// `<package>.fmixin`) makes `Target.tag()` answer `FABRIC_MIXIN`; NeoForge's
/// `dual.neoforge.mixins.json` (package `package`) makes `Target.side()` answer
/// `NEOFORGE_MIXIN_RAN_ON_FABRIC`. Fabric never reads the second.
const DUAL: &[(&str, &str)] = &[
    (
        "dual/Target",
        r#"package dual;
public class Target {
    public static String side() { return "fabric"; }
    public static String tag() { return "plain"; }
}
"#,
    ),
    (
        "dual/FabricMain",
        r#"package dual;
import net.fabricmc.api.ModInitializer;
public class FabricMain implements ModInitializer {
    @Override public void onInitialize() {
        System.out.println("DUAL_SIDE=" + Target.side() + " DUAL_TAG=" + Target.tag());
    }
}
"#,
    ),
    (
        "dual/fmixin/FabricMixin",
        r#"package dual.fmixin;
import dual.Target;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = Target.class, remap = false)
public class FabricMixin {
    @Inject(method = "tag", at = @At("HEAD"), cancellable = true, remap = false)
    private static void tag(CallbackInfoReturnable<String> cir) {
        cir.setReturnValue("FABRIC_MIXIN");
    }
}
"#,
    ),
];

/// [`DUAL`]'s NeoForge-only Mixin, in `package`.
fn neoforge_mixin(package: &str) -> String {
    format!(
        r#"package {package};
import dual.Target;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = Target.class, remap = false)
public class NeoForgeOnlyMixin {{
    @Inject(method = "side", at = @At("HEAD"), cancellable = true, remap = false)
    private static void hijack(CallbackInfoReturnable<String> cir) {{
        cir.setReturnValue("NEOFORGE_MIXIN_RAN_ON_FABRIC");
    }}
}}
"#
    )
}

/// [`DUAL`] as one jar under `work`, its NeoForge-only Mixin in `package`, declared by
/// `META-INF/neoforge.mods.toml` (`[[mixins]]`) and, as Serilum's jars do, by the manifest's
/// `MixinConfigs`.
fn dual_jar(work: &Path, inputs: &Inputs, package: &str) -> PathBuf {
    let stub_classes = stubs(work);
    let classes = work.join("classes");
    let neoforge = format!("{}/NeoForgeOnlyMixin", package.replace('.', "/"));
    let mixin = neoforge_mixin(package);
    let mut files = DUAL.to_vec();
    files.push((neoforge.as_str(), mixin.as_str()));
    // Sponge Mixin's annotations are on the inputs' class path.
    javac(
        &format!("{}:{}", stub_classes.display(), inputs.cp),
        &sources(&work.join("src"), &files),
        &classes,
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    };
    put(
        "META-INF/MANIFEST.MF",
        b"Manifest-Version: 1.0\r\nMixinConfigs: dual.neoforge.mixins.json\r\n\r\n",
    );
    put(
        "fabric.mod.json",
        json!({"schemaVersion": 1, "id": "dual_mod", "version": "1.0.0",
               "entrypoints": {"main": ["dual.FabricMain"]},
               "mixins": ["dual.fabric.mixins.json"]})
        .to_string()
        .as_bytes(),
    );
    put(
        "META-INF/neoforge.mods.toml",
        b"modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\n\
          modId=\"dual_mod\"\n[[mixins]]\nconfig=\"dual.neoforge.mixins.json\"\n",
    );
    for (config, package, mixin) in [
        ("dual.fabric.mixins.json", "dual.fmixin", "FabricMixin"),
        ("dual.neoforge.mixins.json", package, "NeoForgeOnlyMixin"),
    ] {
        put(
            config,
            json!({"required": true, "package": package, "compatibilityLevel": "JAVA_21",
                   "mixins": [mixin]})
            .to_string()
            .as_bytes(),
        );
    }
    for class in [
        "dual/Target",
        "dual/FabricMain",
        "dual/fmixin/FabricMixin",
        neoforge.as_str(),
    ] {
        put(
            &format!("{class}.class"),
            &fs::read(classes.join(format!("{class}.class"))).unwrap(),
        );
    }
    let jar = work.join("dual-mod.jar");
    fs::write(&jar, zip.finish().unwrap().into_inner()).unwrap();
    jar
}

/// H10 in-game r4 B5: on a Fabric launch a dual-loader jar's Mixin configs are the ones its
/// `fabric.mod.json` names, never those of its `neoforge.mods.toml` or manifest (real Fabric
/// Loader reads only `fabric.mod.json`). Before the fix (the reviewer's `ri2`/`ri4` probes):
/// - with the NeoForge Mixin in its own package, the start wove it on HotSpot
///   (`DUAL_SIDE=NEOFORGE_MIXIN_RAN_ON_FABRIC`) and counted a load of `dual/Target`;
/// - with it in the entrypoint's package (`dual`), the entrypoint failed to load
///   (`IllegalClassLoadError: entrypoint dual.FabricMain is in a Mixin config's package`).
///
/// Fabric's own config still applies (`DUAL_TAG=FABRIC_MIXIN`), and nothing is counted for the
/// NeoForge one.
#[test]
fn a_dual_loader_jar_on_fabric_weaves_only_its_fabric_mixins() {
    let Some(inputs) = inputs() else { return };
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-dual-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    for package in ["dual.nfmixin", "dual"] {
        let jar = dual_jar(&work.0.join(package), &inputs, package);
        let report = ticks(&inputs, &[jar], 1, &[]);
        eprintln!("{package}: {report}");
        assert_eq!(report["start"]["ran"], 1, "{package}: {report}");
        assert_eq!(report["start"]["failures"], 0, "{package}: {report}");
        assert_eq!(
            console_lines(&report, "DUAL_SIDE="),
            ["DUAL_SIDE=fabric DUAL_TAG=FABRIC_MIXIN"],
            "{package}: {report}"
        );
        let counted: Vec<&String> = report["start_counted"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|key| key.contains("dual"))
            .collect();
        assert!(counted.is_empty(), "{package}: {counted:?} {report}");
    }
}

/// H10 in-game r4 M2: in a client process each single player world is a new `IntegratedServer`,
/// and the JVM (and the bridge session) outlives the world. World 2's `SERVER_STOPPED` listener
/// must be handed a new server object, not world 1's, which the session pinned for its whole life
/// before the fix (the reviewer's `ri4/probe_two_worlds_same_server.sh`: `sameObj=true`).
///
/// r5 re-review B3 (`ri5/probe_m2_two_worlds_commands.sh`): the same for the command surface.
/// Each world's `Commands` is new in the game, so world 2's `CommandRegistrationCallback` gets a
/// new dispatcher, holding none of world 1's commands, and a new `CommandBuildContext`. On r5
/// world 2 got world 1's dispatcher and context (`sameDisp=true sameCtx=true`) and walked
/// `["world1_only", "world2_only"]`, nothing counted.
///
/// r5b re-review B1′ and B2′ (gamemodels r22's release of what ends with the server): world 2's
/// `START_LEVEL_TICK` gets a new `ServerLevel`, and its `registryAccess()` a new
/// `minecraft:enchantment` registry (a dynamic, datapack-loaded registry the game rebuilds per
/// world), where on r5 both were world 1's objects (`sameLevel=true`, `sameReg=true`), nothing
/// counted. A built-in registry (`minecraft:item`, `BuiltInRegistries.ITEM`) is one object for the
/// JVM's life in the game, so every world gets the same one.
///
/// The JVM runs in this test's process (`run_listeners` directly, as the mod's owner thread
/// does): no other test of this file creates one in-process, so every two-worlds check is here.
#[test]
fn a_second_single_player_world_gets_a_new_server_object() {
    use decaf_hotspot::embed;
    use decaf_hotspot::vm::{Vm, VmConfig};
    use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
    use std::sync::Arc;

    let Some(inputs) = inputs() else { return };
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path")
        .to_owned();
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-worlds-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let jar = command_fixture(
        &work.0,
        &brigadier,
        &[
            // Compile-only: the game's registry access as a mod's call names it (26.3:
            // `RegistryAccess$Frozen registryAccess()`, the default
            // `<E> Registry<E> lookupOrThrow(ResourceKey)` of `RegistryAccess`). Only package `w`
            // goes into the jar; at run time the shims answer these.
            (
                "net/minecraft/server/MinecraftServer",
                "package net.minecraft.server; public class MinecraftServer { \
                 public net.minecraft.core.RegistryAccess.Frozen registryAccess() { return null; } }",
            ),
            (
                "net/minecraft/core/RegistryAccess",
                "package net.minecraft.core; public interface RegistryAccess { \
                 default <E> Registry<E> lookupOrThrow( \
                   net.minecraft.resources.ResourceKey<? extends Registry<? extends E>> key) \
                 { return null; } \
                 interface Frozen extends RegistryAccess {} }",
            ),
            (
                "net/minecraft/core/Registry",
                "package net.minecraft.core; public interface Registry<T> {}",
            ),
            (
                "net/minecraft/resources/ResourceKey",
                "package net.minecraft.resources; public class ResourceKey<T> {}",
            ),
            (
                "net/minecraft/core/registries/Registries",
                "package net.minecraft.core.registries; \
                 import net.minecraft.core.Registry; \
                 import net.minecraft.resources.ResourceKey; \
                 public final class Registries { \
                   public static final ResourceKey<Registry<Object>> ENCHANTMENT = null; \
                   public static final ResourceKey<Registry<Object>> ITEM = null; }",
            ),
            (
                "w/TwoWorlds",
                r#"package w;
import com.mojang.brigadier.CommandDispatcher;
import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.commands.CommandBuildContext;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
public class TwoWorlds implements ModInitializer {
    static WeakReference<MinecraftServer> world1;
    static CommandDispatcher<CommandSourceStack> dispatcher1;
    static CommandBuildContext context1;
    // r5b B1'/B2': world 1's level and registries, held as a mod holds them (a static).
    static ServerLevel level1;
    static Registry<?> enchantment1, item1;
    static int stops, registrations, levelTicks, serverTicks;
    // This world's dispatcher, kept past the walk.
    static CommandDispatcher<CommandSourceStack> kept;
    static String register(CommandDispatcher<CommandSourceStack> on, String name) {
        try {
            return on.register(Commands.literal(name)).getName();
        } catch (Error refused) {
            return "refused";
        }
    }
    @Override public void onInitialize() {
        ServerTickEvents.START_LEVEL_TICK.register(level -> {
            levelTicks++;
            if (levelTicks == 1) {
                level1 = level;
                System.out.println("LVL1 level=" + (level != null));
            } else {
                System.out.println("LVL" + levelTicks + " sameLevel=" + (level == level1));
            }
        });
        ServerTickEvents.START_SERVER_TICK.register(server -> {
            serverTicks++;
            System.out.println("LATE" + serverTicks + " kept=" + register(kept, "late" + serverTicks)
                + " world1=" + register(dispatcher1, "stale" + serverTicks));
            Registry<?> enchantment = server.registryAccess().lookupOrThrow(Registries.ENCHANTMENT);
            Registry<?> item = server.registryAccess().lookupOrThrow(Registries.ITEM);
            if (serverTicks == 1) {
                enchantment1 = enchantment;
                item1 = item;
                System.out.println("RGY1 enchantment=" + (enchantment != null)
                    + " item=" + (item != null));
            } else {
                System.out.println("RGY" + serverTicks + " sameEnchantment="
                    + (enchantment == enchantment1) + " sameItem=" + (item == item1));
            }
        });
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            registrations++;
            kept = dispatcher;
            dispatcher.register(Commands.literal("world" + registrations + "_only").executes(c -> 1));
            // r5 re-review B4: a single player world's server has vanilla's `publish`, and no
            // `op` (a dedicated server's own).
            dispatcher.register(Commands.literal("publish").executes(c -> 2));
            dispatcher.register(Commands.literal("op").executes(c -> 3));
            if (registrations == 1) {
                dispatcher1 = dispatcher;
                context1 = context;
                System.out.println("REG1 context=" + (context != null));
            } else {
                System.out.println("REG" + registrations + " sameDisp=" + (dispatcher == dispatcher1)
                    + " sameCtx=" + (context == context1));
            }
        });
        ServerLifecycleEvents.SERVER_STOPPED.register(server -> {
            stops++;
            if (stops == 1) {
                world1 = new WeakReference<>(server);
                System.out.println("WORLD1 class=" + server.getClass().getName());
            } else {
                System.out.println("WORLD" + stops + " class=" + server.getClass().getName()
                    + " sameObj=" + (world1.get() == server));
            }
        });
    }
}
"#,
            ),
        ],
        "w",
        "TwoWorlds",
    );

    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    let mut env = unsafe { att.raw_env() };
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let jars = vec![jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &resolver,
        game_version: Some("26.3"),
    };
    let selection = embed::select_fabric(&mut env, &launch).unwrap();
    att.detach().unwrap();
    let progress = Arc::new(embed::StartProgress::default());
    let prepared = embed::prepare_fabric(&launch, selection)
        .unwrap()
        .with_start_progress(progress.clone());
    assert_eq!(progress.point().total, None);
    let mut att = vm.attach().unwrap();
    let mut env = unsafe { att.raw_env() };
    let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);
    assert_eq!(
        progress.point(),
        embed::StartPoint {
            stage: "finishing",
            completed: 1,
            total: Some(1),
        }
    );
    let listeners = session
        .with_host(|host| host.game_listeners_in_jvm(&start.jar, true))
        .unwrap()
        .listeners;
    let of = |event| {
        listeners
            .iter()
            .filter(|listener| listener.event == event)
            .collect::<Vec<_>>()
    };
    let (registered, stopped) = (
        of(GameEvent::RegisterCommands),
        of(GameEvent::ServerStopped),
    );
    let (level_ticks, server_ticks) = (
        of(GameEvent::LevelTickStart),
        of(GameEvent::ServerTickStart),
    );
    assert_eq!((registered.len(), stopped.len()), (1, 1));
    assert_eq!((level_ticks.len(), server_ticks.len()), (1, 1));
    // Every world's server: an overworld, and the two registries the listener looks up.
    let overworld = "minecraft:overworld";
    let server = Arc::new(horizon_native_java::ServerFacts {
        registries: [
            ("minecraft:enchantment", "minecraft:sharpness"),
            ("minecraft:item", "minecraft:stone"),
        ]
        .into_iter()
        .map(|(registry, entry)| {
            (
                registry.to_owned(),
                Arc::new(std::collections::BTreeSet::from([entry.to_owned()])),
            )
        })
        .collect(),
        ..Default::default()
    });
    // Three worlds, one after another: each registers its commands, ticks its overworld and its
    // server once, then stops its integrated server. Each world's tree is read as the mod reads
    // it, after the registration window.
    let (mut roots, mut gaps) = (Vec::new(), Vec::new());
    use embed::ServerBoundary;
    for world in 0..3 {
        embed::server_boundary(&mut env, ServerBoundary::Start { dedicated: false }).unwrap();
        let levels = Arc::new(horizon_native_java::events::ServerLevels {
            epoch: world as u64 + 1,
            ordered: vec![(overworld.to_owned(), 0)],
        });
        embed::server_boundary(&mut env, ServerBoundary::Levels(Some(levels.clone()))).unwrap();
        lifecycle::assert_starts(&mut session, world);
        for (event, listeners) in [
            (GameEvent::RegisterCommands, &registered),
            (GameEvent::LevelTickStart, &level_ticks),
            (GameEvent::ServerTickStart, &server_ticks),
            (GameEvent::ServerStopped, &stopped),
        ] {
            let facade = EventFacade {
                dedicated: false,
                levels: vec![horizon_native_java::events::FacadeLevel {
                    id: overworld.to_owned(),
                    ..Default::default()
                }],
                server: server.clone(),
                ..Default::default()
            };
            let context = EventContext {
                level: (event == GameEvent::LevelTickStart).then(|| overworld.to_owned()),
                ..Default::default()
            };
            let mut firing = EventFiring::new(event, Arc::new(facade), context);
            if event == GameEvent::ServerStopped {
                embed::server_boundary(
                    &mut env,
                    ServerBoundary::BeforeStopped {
                        dedicated: false,
                        levels: Some(levels.clone()),
                    },
                )
                .unwrap();
            }
            let outcomes = embed::run_listeners(&mut env, listeners.iter().copied(), &mut firing);
            assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
            if event == GameEvent::RegisterCommands {
                let read = embed::commands::walk(&mut env, false).unwrap().into_read();
                let tree = &read.tree;
                roots.push(
                    tree.nodes[0]
                        .children
                        .iter()
                        .map(|&child| tree.nodes[child].kind.name().to_owned())
                        .collect::<Vec<_>>(),
                );
                gaps.push(read.gaps);
            }
        }
        embed::server_boundary(&mut env, ServerBoundary::EndIntegrated).unwrap();
        lifecycle::assert_starts(&mut session, world);
    }
    let (lines, counted) = session
        .with_host(|host| {
            let lines: Vec<String> = host.take_stdout().lines().map(str::to_owned).collect();
            (lines, host.unknown_host_calls())
        })
        .unwrap();
    session.close(&mut env);
    att.detach().unwrap();
    let _ = unsafe { vm.destroy() };

    let integrated = "class=net.minecraft.client.server.IntegratedServer";
    let lines_of = |prefix: &str| {
        lines
            .iter()
            .filter(|line| line.starts_with(prefix))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lines_of("WORLD"),
        [
            format!("WORLD1 {integrated}"),
            format!("WORLD2 {integrated} sameObj=false"),
            format!("WORLD3 {integrated} sameObj=false"),
        ],
        "{lines:?}"
    );
    assert_eq!(
        lines_of("REG"),
        [
            "REG1 context=true",
            "REG2 sameDisp=false sameCtx=false",
            "REG3 sameDisp=false sameCtx=false",
        ],
        "each world's registration gets that world's own dispatcher and context: {lines:?}"
    );
    assert_eq!(
        roots,
        [
            ["world1_only", "op"],
            ["world2_only", "op"],
            ["world3_only", "op"]
        ],
        "no world's tree holds an earlier world's commands, and `op` is the mod's own here"
    );
    // `publish` is the integrated server's own: left out, counted, in every world.
    let publish = std::collections::BTreeMap::from([(
        "a root command with a vanilla command's name (/publish), which vanilla merges into its \
         own"
        .to_owned(),
        1,
    )]);
    assert_eq!(gaps, [publish.clone(), publish.clone(), publish]);
    // Three late registrations on the current dispatcher, plus the first world's
    // second attempt through its alias. The two stale dispatchers below stay private.
    assert_eq!(
        counted,
        [
            (format!("bridge: hotspot: {LATE_REGISTRATION}"), 4),
            (
                format!("bridge: hotspot: {}", horizon_native_java::SECOND_SERVER),
                2
            )
        ]
    );
    // After its walk each world's own dispatcher refuses. World 1's, kept into a later world, is
    // no world's any more: it runs as written, and no later tree holds it (`roots` above).
    assert_eq!(
        lines_of("LATE"),
        [
            "LATE1 kept=refused world1=refused",
            "LATE2 kept=refused world1=stale2",
            "LATE3 kept=refused world1=stale3",
        ],
        "{lines:?}"
    );
    // r5b B1′: each world's level is that world's own.
    assert_eq!(
        lines_of("LVL"),
        [
            "LVL1 level=true",
            "LVL2 sameLevel=false",
            "LVL3 sameLevel=false"
        ],
        "{lines:?}"
    );
    // r5b B2′: each world's dynamic registry is that world's own; a built-in one is the JVM's.
    assert_eq!(
        lines_of("RGY"),
        [
            "RGY1 enchantment=true item=true",
            "RGY2 sameEnchantment=false sameItem=true",
            "RGY3 sameEnchantment=false sameItem=true",
        ],
        "{lines:?}"
    );
}

const LATE_REGISTRATION: &str = "com/mojang/brigadier/CommandDispatcher#register after the command tree was read: \
                a command registered now would reach no player";

/// Compile-only stand-ins for the command API (H10 in-game round 4), compiled against the real
/// Brigadier jar of the class path: vanilla's `Commands` and what its factories take and answer,
/// and Fabric's `CommandRegistrationCallback`. The descriptors are the game's (26.3 facts).
const COMMAND_API: &[(&str, &str)] = &[
    (
        "net/fabricmc/fabric/api/command/v2/CommandRegistrationCallback",
        "package net.fabricmc.fabric.api.command.v2; \
         import net.fabricmc.fabric.api.event.Event; \
         public interface CommandRegistrationCallback { \
           Event<CommandRegistrationCallback> EVENT = null; \
           void register(com.mojang.brigadier.CommandDispatcher<net.minecraft.commands.CommandSourceStack> d, \
             net.minecraft.commands.CommandBuildContext context, \
             net.minecraft.commands.Commands.CommandSelection selection); }",
    ),
    (
        "net/minecraft/commands/Commands",
        "package net.minecraft.commands; \
         import com.mojang.brigadier.arguments.ArgumentType; \
         import com.mojang.brigadier.builder.LiteralArgumentBuilder; \
         import com.mojang.brigadier.builder.RequiredArgumentBuilder; \
         import net.minecraft.server.permissions.PermissionCheck; \
         import net.minecraft.server.permissions.PermissionProviderCheck; \
         public class Commands { \
           public static final PermissionCheck LEVEL_GAMEMASTERS = null; \
           public com.mojang.brigadier.CommandDispatcher<CommandSourceStack> getDispatcher() { return null; } \
           public static LiteralArgumentBuilder<CommandSourceStack> literal(String name) { return null; } \
           public static <T> RequiredArgumentBuilder<CommandSourceStack, T> argument(String name, ArgumentType<T> type) { return null; } \
           public static <T extends net.minecraft.server.permissions.PermissionSetSupplier> PermissionProviderCheck<T> hasPermission(PermissionCheck check) { return null; } \
           public enum CommandSelection { ALL, DEDICATED, INTEGRATED } }",
    ),
    (
        "net/minecraft/commands/CommandSourceStack",
        "package net.minecraft.commands; public class CommandSourceStack implements net.minecraft.server.permissions.PermissionSetSupplier { \
         public net.minecraft.world.entity.Entity getEntity() { return null; } }",
    ),
    (
        "net/minecraft/commands/CommandBuildContext",
        "package net.minecraft.commands; public interface CommandBuildContext {}",
    ),
    (
        "net/minecraft/commands/arguments/EntityArgument",
        "package net.minecraft.commands.arguments; \
         public class EntityArgument implements com.mojang.brigadier.arguments.ArgumentType<Object> { \
           public static EntityArgument player() { return null; } \
           public Object parse(com.mojang.brigadier.StringReader reader) { return null; } }",
    ),
    (
        "net/minecraft/server/permissions/PermissionCheck",
        "package net.minecraft.server.permissions; public interface PermissionCheck {}",
    ),
    (
        "net/minecraft/server/permissions/PermissionSetSupplier",
        "package net.minecraft.server.permissions; public interface PermissionSetSupplier {}",
    ),
    (
        "net/minecraft/server/permissions/PermissionProviderCheck",
        "package net.minecraft.server.permissions; \
         public record PermissionProviderCheck<T extends PermissionSetSupplier>(PermissionCheck test) implements java.util.function.Predicate<T> { \
           public boolean test(T t) { return false; } }",
    ),
    (
        "net/minecraft/world/entity/Entity",
        "package net.minecraft.world.entity; public class Entity {}",
    ),
];

/// `cma`: one command of every shape the walk reads, a redirect to it, and its part of `shared`.
/// `Commands.hasPermission` is in a listener of its own, so whether it crosses can't hide the
/// rest.
const COMMANDS_A: &[(&str, &str)] = &[(
    "cma/A",
    r#"package cma;
import com.mojang.brigadier.arguments.IntegerArgumentType;
import com.mojang.brigadier.arguments.StringArgumentType;
import com.mojang.brigadier.tree.LiteralCommandNode;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.commands.arguments.EntityArgument;
public class A implements ModInitializer {
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            LiteralCommandNode<CommandSourceStack> node = dispatcher.register(Commands.literal("decafa")
                .then(Commands.argument("n", IntegerArgumentType.integer(0, 9)).executes(c -> 1))
                .then(Commands.literal("own").requires(s -> s.getEntity() != null).executes(c -> 2))
                .then(Commands.argument("who", EntityArgument.player()).executes(c -> 3))
                .then(Commands.argument("word", StringArgumentType.word())
                    .suggests((c, b) -> b.buildFuture()).executes(c -> 4)));
            dispatcher.register(Commands.literal("da").redirect(node));
            dispatcher.register(Commands.literal("shared").then(Commands.literal("a").executes(c -> 5)));
            System.out.println("cmd-a registered " + selection);
        });
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            dispatcher.register(Commands.literal("decafop")
                .requires(Commands.hasPermission(Commands.LEVEL_GAMEMASTERS)).executes(c -> 6));
            System.out.println("cmd-a op registered");
        });
    }
}
"#,
)];

/// `cmb`: the same `shared` literal as `cma`, with a child of its own and a command at the root.
const COMMANDS_B: &[(&str, &str)] = &[(
    "cmb/B",
    r#"package cmb;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.Commands;
public class B implements ModInitializer {
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            dispatcher.register(Commands.literal("shared").executes(c -> 7)
                .then(Commands.literal("b").executes(c -> 8)));
            System.out.println("cmd-b registered");
        });
    }
}
"#,
)];

/// `cmc`: the dispatcher a mod is handed starts without vanilla's commands (H10 in-game round 4,
/// "The dispatcher starts without vanilla's commands"). Its first listener reads a dispatcher of
/// its own, which runs as written, and registers `tp` (a vanilla command's name) and `decafc`; its
/// second branches on the game tree's `teleport`, as a mod that registers its own when vanilla's
/// is absent does.
const COMMANDS_C: &[(&str, &str)] = &[
    (
        "cmc/C",
        r#"package cmc;
import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.Commands;
public class C implements ModInitializer {
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            CommandDispatcher<Object> own = new CommandDispatcher<>();
            own.register(LiteralArgumentBuilder.<Object>literal("x"));
            System.out.println("cmd-c own child " + (own.getRoot().getChild("x") != null)
                + " " + own.getRoot().getChildren().size());
            dispatcher.register(Commands.literal("tp").then(Commands.literal("decaf").executes(c -> 9)));
            dispatcher.register(Commands.literal("decafc").executes(c -> 10));
            System.out.println("cmd-c registered");
        });
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            if (dispatcher.getRoot().getChild("teleport") == null) {
                dispatcher.register(Commands.literal("teleport").executes(c -> 11));
                System.out.println("cmd-c registered its own teleport");
            } else {
                System.out.println("cmd-c found teleport");
            }
        });
        // r4 review B1: a subcommand of vanilla's /time, and a command on /time itself (vanilla
        // keeps its op-2 node; here it would be op 0): one root, left out, counted once.
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            dispatcher.register(Commands.literal("time").then(Commands.literal("freeze").executes(c -> 12)));
            dispatcher.register(Commands.literal("time").executes(c -> 13));
            // r5 re-review B4: a dedicated server has `op` and no `publish` (a single player
            // world's own).
            dispatcher.register(Commands.literal("op").executes(c -> 18));
            dispatcher.register(Commands.literal("publish").executes(c -> 19));
            System.out.println("cmd-c time");
        });
        // r4 review B1: the reads that would see vanilla's commands, one listener each.
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) ->
            System.out.println("cmd-c children " + dispatcher.getRoot().getChildren().size()));
        // r5 re-review B2: `getRoot` is counted, so the usage read takes a node of the mod's own,
        // which still asks the game's dispatcher.
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) ->
            System.out.println("cmd-c usage " + dispatcher.getAllUsage(Commands.literal("x").build(), null, false).length));
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) ->
            System.out.println("cmd-c find " + (dispatcher.findNode(java.util.List.of("time")) == null)));
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) ->
            System.out.println("cmd-c parse " + dispatcher.parse("time set day", null).getReader().getCursor()));
        // r4 review B3/M4: nodes whose answers the walk can't read, each counted and left out.
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            // r5 re-review B2: under a literal, not `getRoot().addChild`, which stops at `getRoot`.
            dispatcher.register(Commands.literal("decafsub").executes(c -> 14).then(new Sub("secret")).then(new Own()));
            dispatcher.register(Commands.literal("decafto").redirect(new Sub("hidden")));
            dispatcher.register(Commands.literal("decafnull").requires(null).executes(c -> 15));
            // r5 re-review m4: an argument named null, which Brigadier takes.
            dispatcher.register(Commands.literal("decafnullname").then(
                com.mojang.brigadier.builder.RequiredArgumentBuilder.<net.minecraft.commands.CommandSourceStack, Integer>argument(
                    null, com.mojang.brigadier.arguments.IntegerArgumentType.integer()).executes(c -> 20)));
            System.out.println("cmd-c nodes");
        });
    }
}
"#,
    ),
    (
        "cmc/Sub",
        r#"package cmc;
import com.mojang.brigadier.tree.LiteralCommandNode;
import net.minecraft.commands.CommandSourceStack;
/** A literal only some may use: its own `canUse`, inheriting Brigadier's `s -> true`. */
public class Sub extends LiteralCommandNode<CommandSourceStack> {
    public Sub(String name) { super(name, c -> 16, s -> true, null, null, false); }
    @Override public boolean canUse(CommandSourceStack source) { return false; }
}
"#,
    ),
    (
        "cmc/Own",
        r#"package cmc;
import com.mojang.brigadier.StringReader;
import com.mojang.brigadier.builder.ArgumentBuilder;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import com.mojang.brigadier.context.CommandContext;
import com.mojang.brigadier.context.CommandContextBuilder;
import com.mojang.brigadier.suggestion.Suggestions;
import com.mojang.brigadier.suggestion.SuggestionsBuilder;
import com.mojang.brigadier.tree.CommandNode;
import java.util.Collection;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import net.minecraft.commands.CommandSourceStack;
/** A `CommandNode` of the mod's own, neither a literal nor an argument. */
public class Own extends CommandNode<CommandSourceStack> {
    public Own() { super(c -> 17, s -> true, null, null, false); }
    @Override protected boolean isValidInput(String input) { return true; }
    @Override public String getName() { return "decafown"; }
    @Override public String getUsageText() { return "decafown"; }
    @Override public void parse(StringReader reader, CommandContextBuilder<CommandSourceStack> builder) {}
    @Override public CompletableFuture<Suggestions> listSuggestions(CommandContext<CommandSourceStack> context, SuggestionsBuilder builder) { return Suggestions.empty(); }
    @Override public ArgumentBuilder<CommandSourceStack, ?> createBuilder() { return LiteralArgumentBuilder.literal("decafown"); }
    @Override protected String getSortedKey() { return "decafown"; }
    @Override public Collection<String> getExamples() { return List.of(); }
}
"#,
    ),
];

/// `cml`: commands registered through the running server, `server.getCommands().getDispatcher()`,
/// as CreativeCore 2.14.25 registers `/cmdconfig` from `SERVER_STARTING`. The first two files are
/// compile-only (only package `cml` goes into the jar).
const COMMANDS_LATE: &[(&str, &str)] = &[
    (
        "net/minecraft/server/MinecraftServer",
        "package net.minecraft.server; public class MinecraftServer { \
         public net.minecraft.commands.Commands getCommands() { return null; } }",
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerLifecycleEvents",
        "package net.fabricmc.fabric.api.event.lifecycle.v1; \
         import net.fabricmc.fabric.api.event.Event; \
         import net.minecraft.server.MinecraftServer; \
         public final class ServerLifecycleEvents { \
           public static final Event<ServerStarting> SERVER_STARTING = null; \
           public static final Event<ServerStarted> SERVER_STARTED = null; \
           public interface ServerStarting { void onServerStarting(MinecraftServer server); } \
           public interface ServerStarted { void onServerStarted(MinecraftServer server); } }",
    ),
    (
        "cml/L",
        r#"package cml;
import com.mojang.brigadier.CommandDispatcher;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
public class L implements ModInitializer {
    static CommandDispatcher<CommandSourceStack> handed;
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            handed = dispatcher;
            dispatcher.register(Commands.literal("decafcallback").executes(c -> 1));
        });
        ServerLifecycleEvents.SERVER_STARTING.register(server -> {
            server.getCommands().getDispatcher().register(Commands.literal("decafstarting").executes(c -> 0));
            System.out.println("cmd-l starting same=" + (server.getCommands().getDispatcher() == handed));
        });
        ServerLifecycleEvents.SERVER_STARTING.register(server ->
            System.out.println("cmd-l root " + server.getCommands().getDispatcher().getRoot().getChildren().size()));
        ServerLifecycleEvents.SERVER_STARTED.register(server -> {
            server.getCommands().getDispatcher().register(Commands.literal("decafstarted").executes(c -> 2));
            System.out.println("cmd-l started");
        });
    }
}
"#,
    ),
];

/// `Commands#getDispatcher` on the running server (CreativeCore's `SERVER_STARTING` listener,
/// which failed with "no shim class"):
///
/// - it answers the dispatcher the callbacks were handed, and what the listener registers is in
///   the tree the walk reads;
/// - its root is gated as the callbacks' is: `getRoot` is counted and the listener stops there;
/// - after the walk it is refused and counted, never answered: the command would be in no tree
///   the game reads.
#[test]
fn a_server_starting_listener_registers_through_the_servers_dispatcher() {
    let Some(inputs) = inputs() else { return };
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path")
        .to_owned();
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdl-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let jar = command_fixture(&work.0.join("l"), &brigadier, COMMANDS_LATE, "cml", "L");
    let report = ticks(&inputs, &[jar], 1, &[]);
    eprintln!("{report}");
    let lifecycle = &report["lifecycle"];
    for (event, tally) in [
        (
            "register_commands",
            json!({"dispatched": 1, "ok": 1, "failed": 0}),
        ),
        (
            "server_starting",
            json!({"dispatched": 2, "ok": 1, "failed": 1}),
        ),
        (
            "server_started",
            json!({"dispatched": 1, "ok": 0, "failed": 1}),
        ),
    ] {
        assert_eq!(lifecycle[event], tally, "{event}: {report}");
    }
    assert_eq!(
        console_lines(&report, "cmd-l"),
        ["cmd-l starting same=true"],
        "{report}"
    );
    let one = json!({"nodes": 1, "commands": 1, "redirects": 0});
    assert_eq!(
        report["commands"]["roots"],
        json!({"decafcallback": one, "decafstarting": one}),
        "{report}"
    );
    assert_eq!(report["commands"]["gaps"], json!({}), "{report}");
    let failures = report["failures"].as_object().unwrap();
    let gaps = report["gaps"].as_object().unwrap();
    for why in [
        "CommandDispatcher#getRoot",
        "after the command tree was read",
    ] {
        assert!(
            failures.keys().any(|key| key.contains(why)),
            "{why}: {report}"
        );
        assert!(gaps.keys().any(|key| key.contains(why)), "{why}: {report}");
    }
}

/// `cmk`: a dispatcher kept from before the walk, registered on before and after it. Each
/// `SERVER_STARTED` listener is one way to call `register` late, or one that must keep working.
const COMMANDS_KEPT: (&str, &str) = (
    "cmk/K",
    r#"package cmk;
import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import com.mojang.brigadier.tree.LiteralCommandNode;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Method;
import java.util.List;
import java.util.function.Function;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
public class K implements ModInitializer {
    interface Body { void run() throws Throwable; }
    /** A mod's own dispatcher class: its `register` calls Brigadier's through super. */
    static class Sub extends CommandDispatcher<CommandSourceStack> {
        int calls;
        @Override public LiteralCommandNode<CommandSourceStack> register(LiteralArgumentBuilder<CommandSourceStack> b) {
            calls++;
            return super.register(b);
        }
    }
    static CommandDispatcher<CommandSourceStack> kept;
    static Function<LiteralArgumentBuilder<CommandSourceStack>, LiteralCommandNode<CommandSourceStack>> reference;
    static Method method;
    static MethodHandle handle;
    static LiteralArgumentBuilder<CommandSourceStack> command(String name) {
        return Commands.literal(name).executes(c -> 1);
    }
    /** A refusal (an `Error`) reaches the listener's caller as thrown. */
    static void run(Body body) {
        try {
            body.run();
        } catch (Error | RuntimeException e) {
            throw e;
        } catch (Throwable e) {
            throw new IllegalStateException(e);
        }
    }
    static void late(String way, Body body) {
        ServerLifecycleEvents.SERVER_STARTED.register(server -> {
            run(body);
            System.out.println("cmd-k late " + way);
        });
    }
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) ->
            dispatcher.register(command("cmkcallback")));
        ServerLifecycleEvents.SERVER_STARTING.register(server -> run(() -> {
            kept = server.getCommands().getDispatcher();
            reference = kept::register;
            method = CommandDispatcher.class.getMethod("register", LiteralArgumentBuilder.class);
            handle = MethodHandles.lookup().findVirtual(CommandDispatcher.class, "register",
                    MethodType.methodType(LiteralCommandNode.class, LiteralArgumentBuilder.class));
            kept.register(command("cmkdirect"));
            reference.apply(command("cmkreference"));
            method.invoke(kept, command("cmkmethod"));
            Object node = handle.invoke(kept, command("cmkhandle"));
            System.out.println("cmd-k open " + (node instanceof LiteralCommandNode));
        }));
        late("direct", () -> kept.register(command("cmklate1")));
        late("reference", () -> reference.apply(command("cmklate2")));
        late("method", () -> method.invoke(kept, command("cmklate3")));
        late("handle", () -> { Object node = handle.invoke(kept, command("cmklate4")); });
        // The mod swallows the refusal: its listener is clean, and the call is still counted.
        ServerLifecycleEvents.SERVER_STARTED.register(server -> {
            try {
                kept.register(command("cmklate5"));
                System.out.println("cmd-k late caught");
            } catch (Error refused) {
                System.out.println("cmd-k swallowed");
            }
        });
        // Dispatchers of the mod's own, every way, after the game's was closed.
        ServerLifecycleEvents.SERVER_STARTED.register(server -> run(() -> {
            CommandDispatcher<CommandSourceStack> own = new CommandDispatcher<>();
            own.register(command("a"));
            method.invoke(own, command("b"));
            Object node = handle.invoke(own, command("c"));
            Sub sub = new Sub();
            sub.register(command("d"));
            CommandDispatcher<CommandSourceStack> base = sub;
            base.register(command("e"));
            method.invoke(sub, command("f"));
            System.out.println("cmd-k own " + own.getRoot().getChildren().size()
                + " " + (own.findNode(List.of("c")) == node)
                + " sub " + sub.getRoot().getChildren().size() + " calls " + sub.calls);
        }));
    }
}
"#,
);

/// A mod that kept the server's dispatcher (`Commands#getDispatcher`) can call `register` on it
/// after the walk, past `getDispatcher`'s own refusal. The node would be in no tree the game
/// reads, and nothing counted it:
///
/// - before the walk, `register` on the kept dispatcher works directly, through a method
///   reference, reflection and a handle, and the walk reads all of it;
/// - after it each of the four is refused, and counted once per call, also when the mod swallows
///   the refusal, and when the reference or handle was made before the walk;
/// - a dispatcher of the mod's own still registers, a subclass calling super included.
#[test]
fn a_kept_dispatcher_refuses_a_registration_after_the_walk() {
    let Some(inputs) = inputs() else { return };
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path")
        .to_owned();
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdk-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    // `COMMANDS_LATE`'s compile-only server and lifecycle events, with this mod.
    let files = [COMMANDS_LATE[0], COMMANDS_LATE[1], COMMANDS_KEPT];
    let jar = command_fixture(&work.0.join("k"), &brigadier, &files, "cmk", "K");
    let report = ticks(&inputs, &[jar], 1, &[]);
    eprintln!("{report}");
    let lifecycle = &report["lifecycle"];
    for (event, tally) in [
        (
            "register_commands",
            json!({"dispatched": 1, "ok": 1, "failed": 0}),
        ),
        (
            "server_starting",
            json!({"dispatched": 1, "ok": 1, "failed": 0}),
        ),
        (
            "server_started",
            json!({"dispatched": 6, "ok": 2, "failed": 4}),
        ),
    ] {
        assert_eq!(lifecycle[event], tally, "{event}: {report}");
    }
    assert_eq!(
        console_lines(&report, "cmd-k"),
        [
            "cmd-k open true",
            "cmd-k swallowed",
            "cmd-k own 3 true sub 3 calls 3",
        ],
        "{report}"
    );
    let one = json!({"nodes": 1, "commands": 1, "redirects": 0});
    assert_eq!(
        report["commands"]["roots"],
        json!({"cmkcallback": one, "cmkdirect": one, "cmkreference": one, "cmkmethod": one,
               "cmkhandle": one}),
        "{report}"
    );
    assert_eq!(report["commands"]["gaps"], json!({}), "{report}");
    // One count per late call and no other `register` count: five calls, one of them swallowed.
    let late = LATE_REGISTRATION;
    let registers: Vec<_> = report["gaps"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.contains("CommandDispatcher#register"))
        .map(|(key, count)| (key.clone(), count.clone()))
        .collect();
    assert_eq!(
        registers,
        [(format!("bridge: hotspot: {late}"), json!(5))],
        "{report}"
    );
    assert!(
        report["failures"]
            .as_object()
            .unwrap()
            .keys()
            .any(|key| key.contains(late)),
        "{report}"
    );
}

/// One command fixture: [`COMMAND_API`] and [`API`] on the compile class path, with Brigadier.
fn command_fixture(
    work: &Path,
    brigadier: &str,
    files: &[(&str, &str)],
    package: &str,
    main: &str,
) -> PathBuf {
    let api = stubs(work);
    let command_api = work.join("command-api-classes");
    javac(
        &format!("{}:{brigadier}", api.display()),
        &sources(&work.join("command-api"), COMMAND_API),
        &command_api,
    );
    let classes = work.join("classes");
    javac(
        &format!("{}:{}:{brigadier}", api.display(), command_api.display()),
        &sources(&work.join("src"), files),
        &classes,
    );
    let jar = work.join(format!("cmd-{package}.jar"));
    fs::write(
        &jar,
        mod_jar(
            json!({"schemaVersion": 1, "id": format!("cmd-{package}"), "version": "1.0.0",
                   "entrypoints": {"main": [format!("{package}.{main}")]}}),
            &classes,
            package,
        ),
    )
    .unwrap();
    jar
}

/// H10 in-game round 4: a pack's `CommandRegistrationCallback` listeners run on HotSpot with the
/// session's real Brigadier dispatcher, and the walk reads the tree Brigadier built:
///
/// - two jars' `shared` merge into one node with both children, and the later command at its
///   root, as Brigadier's `CommandNode.addChild` merges them;
/// - nodes in Brigadier's order, a redirect to the node it names;
/// - argument types: Brigadier's own read from the object, a vanilla factory's as the host
///   answered it;
/// - a mod's own `requires` lambda and `suggests` provider kept and counted.
#[test]
fn command_listeners_build_the_real_brigadier_tree() {
    let Some(inputs) = inputs() else { return };
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path")
        .to_owned();
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmd-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let a = command_fixture(&work.0.join("a"), &brigadier, COMMANDS_A, "cma", "A");
    let b = command_fixture(&work.0.join("b"), &brigadier, COMMANDS_B, "cmb", "B");
    let report = ticks(&inputs, &[a, b], 1, &[]);
    eprintln!("{report}");
    let commands = &report["commands"];
    eprintln!(
        "{}",
        serde_json::to_string_pretty(&commands["detail"]).unwrap()
    );
    assert_eq!(
        report["listeners"]["dispatched"]["register_commands"], 3,
        "{report}"
    );
    assert!(
        console_lines(&report, "cmd-a registered").contains(&"cmd-a registered DEDICATED"),
        "{report}"
    );
    assert!(
        !console_lines(&report, "cmd-b registered").is_empty(),
        "{report}"
    );
    assert_eq!(
        report["lifecycle"]["register_commands"],
        json!({"dispatched": 3, "ok": 3, "failed": 0}),
        "{report}"
    );
    assert_eq!(console_lines(&report, "cmd-a op registered").len(), 1);
    assert_eq!(commands["roots"]["decafop"]["commands"], 1);
    let roots = commands["roots"].as_object().unwrap();
    assert_eq!(
        roots["shared"],
        json!({"nodes": 3, "commands": 3, "redirects": 0}),
        "{report}"
    );
    assert_eq!(roots["da"]["redirects"], 1, "{report}");
    assert_eq!(roots["decafa"]["commands"], 4, "{report}");
    let detail: Vec<&str> = commands["detail"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let has = |needle: &str| detail.iter().any(|line| line.contains(needle));
    // The root carries Brigadier's own modifier (`RootCommandNode`), which is no fork of a mod's.
    let line = |prefix: &str| {
        detail
            .iter()
            .find(|line| line.contains(prefix))
            .copied()
            .unwrap_or_else(|| panic!("no node {prefix}: {detail:#?}"))
    };
    assert!(
        line(" Root ").contains("modifier=false fork=false"),
        "{detail:#?}"
    );
    assert!(
        line("Literal(\"decafop\")").contains("requirement=Some(Level(2))"),
        "{detail:#?}"
    );
    // Two jars' `shared`: one node holding both children, with `cmb`'s command at its root.
    let shared = line("Literal(\"shared\")");
    assert!(shared.contains("command=true"), "{shared}");
    let children = shared
        .split("children=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next());
    assert_eq!(children.map(|c| c.split(", ").count()), Some(2), "{shared}");
    assert!(
        has("Argument { name: \"n\", kind: Integer { min: 0, max: 9 } }"),
        "{detail:#?}"
    );
    assert!(
        has("Argument { name: \"who\", kind: Entity { single: true, players: true } }"),
        "{detail:#?}"
    );
    assert!(
        has("Argument { name: \"word\", kind: Word }"),
        "{detail:#?}"
    );
    assert!(has("suggests=true"), "{detail:#?}");
    assert!(has("requirement=Some(Predicate("), "{detail:#?}");
    assert_eq!(
        commands["gaps"],
        json!({
            "a custom SuggestionProvider (cma.A$$Lambda)": 1,
            "a requires predicate Decaf can't evaluate (cma.A$$Lambda)": 1,
        }),
        "{report}"
    );
}

/// H10 in-game round 4 (a2): the dispatcher a pack's listeners get holds none of vanilla's
/// commands, so every answer a vanilla node would change is counted, never answered from the
/// empty tree:
///
/// - `getRoot().getChild("teleport")` on the game's dispatcher is counted at `getRoot` (r5
///   re-review B2: the root never reaches a mod). A node has no placeholder, so the call refuses
///   at return: the listener that branched on it is a counted failure and takes neither branch
///   (it never registers a `teleport` of its own);
/// - the same reads on a dispatcher the mod made itself run as written;
/// - a root literal with a vanilla command's name (`tp`) is counted and its subtree left out of
///   the tree, so it never reaches Sunrise; the mod's other command (`decafc`) is kept;
/// - (r4 review B1) `time`, extended with a subcommand and given a command of its own in two
///   registrations, is one root left out, counted once; `getRoot().getChildren()` (at
///   `getRoot`), `getAllUsage`, `findNode` and `parse` on the game's dispatcher are each counted;
/// - (r4 review B3/M4) a `LiteralCommandNode` subclass overriding `canUse`, a `CommandNode` of
///   the mod's own and `requires(null)` are each counted and left out: a subclass as a child
///   with its subtree, one as a redirect's target as a node no usage reaches.
#[test]
fn the_empty_dispatcher_counts_what_vanilla_would_answer() {
    let Some(inputs) = inputs() else { return };
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path")
        .to_owned();
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdc-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let c = command_fixture(&work.0.join("c"), &brigadier, COMMANDS_C, "cmc", "C");
    let report = ticks(&inputs, &[c], 1, &[]);
    eprintln!("{report}");
    assert_eq!(
        report["lifecycle"]["register_commands"],
        json!({"dispatched": 8, "ok": 3, "failed": 5}),
        "{report}"
    );
    assert!(!console_lines(&report, "cmd-c time").is_empty(), "{report}");
    assert!(
        !console_lines(&report, "cmd-c nodes").is_empty(),
        "{report}"
    );
    // A dispatcher of the mod's own: the calls ran as written.
    assert!(
        console_lines(&report, "cmd-c own").contains(&"cmd-c own child true 1"),
        "{report}"
    );
    assert!(
        !console_lines(&report, "cmd-c registered").is_empty(),
        "{report}"
    );
    // The game's: counted, and the listener stopped at the answer it couldn't have.
    assert!(
        console_lines(&report, "cmd-c registered its own").is_empty(),
        "{report}"
    );
    assert!(console_lines(&report, "cmd-c found").is_empty(), "{report}");
    let failures = report["failures"].as_object().unwrap();
    assert!(
        failures
            .keys()
            .any(|key| key.starts_with("cmc.C$$Lambda: ")
                && key.contains("CommandDispatcher#getRoot")),
        "{report}"
    );
    // `getRoot` is counted once per listener that called it (the `getChild` one and the
    // `getChildren` one), and so is its answer's refusal at return: a node can have no
    // placeholder. Neither listener got as far as the node's own read.
    let get_root = "com/mojang/brigadier/CommandDispatcher#getRoot()\
                    Lcom/mojang/brigadier/tree/RootCommandNode;";
    let gaps = report["gaps"].as_object().unwrap();
    assert_eq!(gaps.get(get_root), Some(&json!(2)), "{report}");
    assert_eq!(
        gaps.get(&format!(
            "bridge: hotspot: {get_root}: unknown value from counted host call {get_root} was used"
        )),
        Some(&json!(2)),
        "{report}"
    );
    for read in [
        "com/mojang/brigadier/tree/CommandNode#getChild(Ljava/lang/String;)\
         Lcom/mojang/brigadier/tree/CommandNode;",
        "com/mojang/brigadier/tree/CommandNode#getChildren()Ljava/util/Collection;",
    ] {
        assert_eq!(gaps.get(read), None, "{read}: {report}");
    }
    // r4 review B1: each read that would see vanilla's commands is counted.
    for read in [
        "com/mojang/brigadier/CommandDispatcher#getAllUsage(Lcom/mojang/brigadier/tree/\
         CommandNode;Ljava/lang/Object;Z)[Ljava/lang/String;",
        "com/mojang/brigadier/CommandDispatcher#findNode(Ljava/util/Collection;)\
         Lcom/mojang/brigadier/tree/CommandNode;",
        "com/mojang/brigadier/CommandDispatcher#parse(Ljava/lang/String;Ljava/lang/Object;)\
         Lcom/mojang/brigadier/ParseResults;",
    ] {
        assert_eq!(gaps.get(read), Some(&json!(1)), "{read}: {report}");
    }
    for line in ["cmd-c children", "cmd-c usage", "cmd-c find", "cmd-c parse"] {
        assert!(console_lines(&report, line).is_empty(), "{line}: {report}");
    }
    // `tp` is vanilla's name: counted, and its subtree is not in the tree.
    let commands = &report["commands"];
    assert_eq!(
        commands["gaps"],
        json!({
            "a root command with a vanilla command's name (/tp), which vanilla merges into its own": 1,
            "a root command with a vanilla command's name (/time), which vanilla merges into its own": 1,
            "a root command with a vanilla command's name (/op), which vanilla merges into its own": 1,
            "a command node with a null name (com.mojang.brigadier.tree.ArgumentCommandNode), left out": 1,
            "a command node of a class Decaf can't read (cmc.Sub), left out": 2,
            "a command node of a class Decaf can't read (cmc.Own), left out": 1,
            "a node that requires(null), which no source can use": 1,
        }),
        "{report}"
    );
    let roots = commands["roots"].as_object().unwrap();
    assert!(roots.get("tp").is_none(), "{report}");
    assert!(roots.get("teleport").is_none(), "{report}");
    assert!(roots.get("time").is_none(), "{report}");
    assert!(roots.get("op").is_none(), "{report}");
    assert_eq!(
        roots["publish"],
        json!({"nodes": 1, "commands": 1, "redirects": 0}),
        "{report}"
    );
    assert!(roots.get("decafown").is_none(), "{report}");
    // The subclass child is left out: `decafsub` is its own command alone.
    assert_eq!(
        roots["decafsub"],
        json!({"nodes": 1, "commands": 1, "redirects": 0}),
        "{report}"
    );
    // `requires(null)` is a requirement Decaf can't evaluate, never none.
    assert!(
        commands["detail"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().contains(
                "Literal(\"decafnull\") children=[] command=true requirement=Some(Predicate(Ref(None)))"
            )),
        "{report}"
    );
    assert_eq!(
        roots["decafc"],
        json!({"nodes": 1, "commands": 1, "redirects": 0}),
        "{report}"
    );
}

/// `cmr`: every way the r5 re-review (B2, `ri5/probe_a2_dispatcher_bypasses.sh`) reached the
/// game's root, and every other way there is to it, one listener each. Each prints a `root …`
/// line only if it got the root (or the tree through it).
const COMMANDS_R: &[(&str, &str)] = &[(
    "cmr/R",
    r#"package cmr;
import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.tree.CommandNode;
import com.mojang.brigadier.tree.RootCommandNode;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Field;
import java.util.List;
import java.util.Objects;
import java.util.Set;
import java.util.function.Function;
import java.util.function.Supplier;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.CommandSourceStack;
public class R implements ModInitializer {
    // Only reflection's own checked exceptions are caught: a refusal must reach the listener's
    // caller as thrown.
    interface Body { void run(CommandDispatcher<CommandSourceStack> d) throws ReflectiveOperationException; }
    static void on(Body body) {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            try { body.run(dispatcher); } catch (ReflectiveOperationException e) { throw new IllegalStateException(e); }
        });
    }
    static void say(String line) { System.out.println("root " + line); }
    @Override public void onInitialize() {
        // The review's bypasses: the root wrapped in a dispatcher of the mod's own, handed to
        // another dispatcher's usage reads, and compared with an empty root.
        on(d -> say("wrap-find " + new CommandDispatcher<>(d.getRoot()).findNode(List.of("teleport"))));
        on(d -> say("wrap-parse " + new CommandDispatcher<>(d.getRoot()).parse("teleport", null).getContext().getNodes().size()));
        on(d -> say("other-usage " + new CommandDispatcher<CommandSourceStack>().getAllUsage(d.getRoot(), null, false).length));
        on(d -> say("other-smart " + new CommandDispatcher<CommandSourceStack>().getSmartUsage(d.getRoot(), null).size()));
        on(d -> say("rev-eq " + new RootCommandNode<CommandSourceStack>().equals(d.getRoot())));
        on(d -> say("objects-eq " + Objects.equals(d.getRoot(), new RootCommandNode<CommandSourceStack>())));
        on(d -> { Object root = d.getRoot(); say("object-eq " + root.equals(new RootCommandNode<CommandSourceStack>())); });
        on(d -> say("set-contains " + Set.of(d.getRoot()).contains(new RootCommandNode<CommandSourceStack>())));
        // The other ways: Brigadier's own answer that is the root, reflection, handles, method
        // references, the private field, Unsafe.
        on(d -> say("find-empty " + (d.findNode(List.of()) == null)));
        on(d -> say("reflect " + CommandDispatcher.class.getMethod("getRoot").invoke(d)));
        // A handle to the root is the root: printing one means the lookup passed.
        on(d -> say("handle " + MethodHandles.lookup().findVirtual(CommandDispatcher.class, "getRoot",
                MethodType.methodType(RootCommandNode.class))));
        on(d -> { Supplier<RootCommandNode<CommandSourceStack>> root = d::getRoot; say("bound " + root.get().getChildren().size()); });
        on(d -> {
            Function<CommandDispatcher<CommandSourceStack>, RootCommandNode<CommandSourceStack>> root = CommandDispatcher::getRoot;
            say("unbound " + root.apply(d).getChildren().size());
        });
        on(d -> {
            Field root = CommandDispatcher.class.getDeclaredField("root");
            root.setAccessible(true);
            say("field " + ((CommandNode<?>) root.get(d)).getChildren().size());
        });
        on(d -> say("private-lookup " + MethodHandles.privateLookupIn(CommandDispatcher.class, MethodHandles.lookup())
                .findGetter(CommandDispatcher.class, "root", RootCommandNode.class)));
        on(d -> {
            Field theUnsafe = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            theUnsafe.setAccessible(true);
            sun.misc.Unsafe unsafe = (sun.misc.Unsafe) theUnsafe.get(null);
            long offset = unsafe.objectFieldOffset(CommandDispatcher.class.getDeclaredField("root"));
            say("unsafe " + unsafe.getObject(d, offset));
        });
    }
}
"#,
)];

/// r5b re-review B3': a mod's Gson, every way it can be handed the game's dispatcher. Each route
/// is a listener that prints one line: `root <route> ..` if it got the live root or wrote the
/// dispatcher as JSON, else `refused <route> <why>` (and fails as it would have). `observe` is
/// what a mod sees of its own `Gson`s, which must be the game's answers.
const COMMANDS_G: &[(&str, &str)] = &[(
    "cmg/G",
    r#"package cmg;
import com.google.gson.FieldNamingPolicy;
import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonNull;
import com.google.gson.JsonSerializer;
import com.google.gson.ReflectionAccessFilter;
import com.google.gson.ToNumberPolicy;
import com.google.gson.TypeAdapter;
import com.google.gson.TypeAdapterFactory;
import com.google.gson.reflect.TypeToken;
import com.google.gson.internal.ConstructorConstructor;
import com.google.gson.internal.Excluder;
import com.google.gson.internal.bind.ArrayTypeAdapter;
import com.google.gson.internal.bind.JsonAdapterAnnotationTypeAdapterFactory;
import com.google.gson.internal.bind.ObjectTypeAdapter;
import com.google.gson.internal.bind.ReflectiveTypeAdapterFactory;
import com.google.gson.internal.bind.TreeTypeAdapter;
import com.google.gson.internal.reflect.ReflectionHelper;
import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.ResultConsumer;
import com.mojang.brigadier.tree.RootCommandNode;
import java.lang.reflect.Field;
import java.util.List;
import java.util.Map;
import java.util.function.Predicate;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.api.ModInitializer;
import net.minecraft.commands.CommandSourceStack;
public class G implements ModInitializer {
    interface Body { void run(CommandDispatcher<CommandSourceStack> d) throws Exception; }
    static final Object[] STOLEN = new Object[1];
    static void say(String line) { System.out.println("root " + line); }
    static void on(String route, Body body) {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            try {
                body.run(dispatcher);
            } catch (Error | RuntimeException e) {
                System.out.println("refused " + route + " " + e.getMessage());
                throw e;
            } catch (Exception e) {
                System.out.println("refused " + route + " " + e);
                throw new IllegalStateException(e);
            } finally {
                if (STOLEN[0] != null) say(route + " stole " + STOLEN[0].getClass().getName());
                STOLEN[0] = null;
            }
        });
    }
    static final JsonSerializer<Object> NOTHING = (src, t, ctx) -> JsonNull.INSTANCE;
    // The review's thief: a serializer for the root, handed whatever Gson's reflection reads. The
    // dispatcher's other fields (a Brigadier lambda each) are written without reflection, so the
    // gate under test is all that stands between a route and the root.
    static Gson thief(GsonBuilder builder) {
        return builder
                .registerTypeAdapter(RootCommandNode.class, (JsonSerializer<RootCommandNode<?>>) (src, t, ctx) -> {
                    STOLEN[0] = src;
                    return JsonNull.INSTANCE;
                })
                .registerTypeHierarchyAdapter(Predicate.class, NOTHING)
                .registerTypeHierarchyAdapter(ResultConsumer.class, NOTHING)
                .create();
    }
    static Gson thief() { return thief(new GsonBuilder()); }
    static ReflectionAccessFilter allowAll() { return c -> ReflectionAccessFilter.FilterResult.ALLOW; }
    static final class Holder { final Object held; Holder(Object held) { this.held = held; } }
    static final class Probe { int n = 1; }
    @Override public void onInitialize() {
        on("serializer", d -> thief().toJson(d));
        on("plain", d -> say("plain " + new Gson().toJson(d)));
        on("tree", d -> say("tree " + new Gson().toJsonTree(d)));
        on("adapter", d -> say("adapter " + new Gson().getAdapter(CommandDispatcher.class)));
        on("nested", d -> say("nested " + new Gson().toJson(new Holder(d))));
        on("object-factory", d ->
                ObjectTypeAdapter.getFactory(ToNumberPolicy.DOUBLE).create(thief(), TypeToken.get(Object.class)).toJsonTree(d));
        // A filter of the mod's that allows everything, on a new builder and on a copy of a
        // `Gson` (`newBuilder`): the sandbox's still decides first.
        on("allow-filter", d -> thief(new GsonBuilder().addReflectionAccessFilter(allowAll())).toJson(d));
        on("copy", d -> thief(new Gson().newBuilder().addReflectionAccessFilter(allowAll())).toJson(d));
        on("helper", d -> {
            Field root = CommandDispatcher.class.getDeclaredField("root");
            ReflectionHelper.makeAccessible(root);
            say("helper " + root.get(d));
        });
        on("reflective-factory", d -> {
            ConstructorConstructor constructors = new ConstructorConstructor(Map.of(), true, List.of());
            new ReflectiveTypeAdapterFactory(constructors, FieldNamingPolicy.IDENTITY, Excluder.DEFAULT,
                    new JsonAdapterAnnotationTypeAdapterFactory(constructors), List.of())
                    .create(thief(), TypeToken.get(CommandDispatcher.class)).toJsonTree(d);
        });
        on("tree-adapter", d ->
                new TreeTypeAdapter<String>((src, t, ctx) -> ctx.serialize(d), null, thief(), TypeToken.get(String.class), null)
                        .toJsonTree("x"));
        on("array-adapter", d -> {
            TypeAdapter<Object> any = new TypeAdapter<Object>() {
                @Override public void write(com.google.gson.stream.JsonWriter out, Object value) throws java.io.IOException { out.nullValue(); }
                @Override public Object read(com.google.gson.stream.JsonReader in) { return null; }
            };
            new ArrayTypeAdapter<Object>(thief(), any, Object.class).toJsonTree(new Object[] {d});
        });
        // A `Gson` the sandbox didn't make: Gson's reflection constructs one, unfiltered.
        on("foreign", d -> {
            Gson foreign = new ConstructorConstructor(Map.of(), true, List.of()).get(TypeToken.get(Gson.class)).construct();
            say("foreign " + foreign.toJson(d));
        });
        on("observe", d -> {
            Object[] seen = new Object[1];
            TypeAdapterFactory factory = new TypeAdapterFactory() {
                @Override public <T> TypeAdapter<T> create(Gson gson, TypeToken<T> type) {
                    if (type.getRawType() != Probe.class) return null;
                    seen[0] = gson;
                    return gson.getDelegateAdapter(this, type);
                }
            };
            Gson mine = new GsonBuilder().registerTypeAdapterFactory(factory).create();
            String json = mine.toJson(new Probe());
            Gson a = new Gson(), b = new Gson();
            System.out.println("observe sameGson=" + (seen[0] == mine) + " json=" + json
                    + " defaults=" + a.toString().equals(b.toString())
                    + " clean=" + !(a.toString() + mine.toString()).contains("decaf")
                    + " excluder=" + (a.excluder() == Excluder.DEFAULT)
                    + " naming=" + (mine.fieldNamingStrategy() == FieldNamingPolicy.IDENTITY)
                    + " copy=" + mine.newBuilder().create().toJson(new Probe()));
        });
    }
}
"#,
)];

/// r5b re-review B3': Gson never reaches Brigadier for a mod. On af1e9d2ba Gson's reflection
/// (LibraryGen's `setAccessible` allowance) wrote the game's dispatcher as JSON, uncounted, and
/// handed a mod's `JsonSerializer<RootCommandNode>` the live root. Now (`GameGson`) every `Gson`
/// a mod makes is filtered from birth, so it refuses Brigadier, counted; a `Gson` the sandbox
/// didn't make refuses; and the members that build Gson's reflection without a `Gson` refuse.
/// Each route is pinned to how it's refused, so reverting any one gate fails its route's own
/// assertion. `observe` pins what a mod sees of its own `Gson`s: the same object handed to its
/// factory, Gson's shared defaults, and no sign of the filter.
#[test]
fn gson_reaches_no_game_command_class() {
    let Some(inputs) = inputs() else { return };
    let entry = |name: &str| {
        inputs
            .cp
            .split(':')
            .find(|entry| entry.contains(name))
            .unwrap_or_else(|| panic!("{name} on the class path"))
            .to_owned()
    };
    let libraries = format!("{}:{}", entry("brigadier"), entry("gson"));
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdg-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let g = command_fixture(&work.0.join("g"), &libraries, COMMANDS_G, "cmg", "G");
    let report = ticks(&inputs, &[g], 1, &[]);
    eprintln!("{report}");
    // What each route is refused by.
    let filter =
        "com/google/gson/Gson: reflection into com/mojang/brigadier/CommandDispatcher (r5b B3')";
    let foreign = "com/google/gson/Gson: a Gson the sandbox did not make (r5b B3')";
    let routes = [
        ("serializer", filter),
        ("plain", filter),
        ("tree", filter),
        ("adapter", filter),
        ("nested", filter),
        ("object-factory", filter),
        ("allow-filter", filter),
        ("copy", filter),
        (
            "helper",
            "com/google/gson/internal/reflect/ReflectionHelper#makeAccessible",
        ),
        (
            "reflective-factory",
            "com/google/gson/internal/bind/ReflectiveTypeAdapterFactory#<init>",
        ),
        (
            "tree-adapter",
            "com/google/gson/internal/bind/TreeTypeAdapter#<init>",
        ),
        (
            "array-adapter",
            "com/google/gson/internal/bind/ArrayTypeAdapter#<init>",
        ),
        ("foreign", foreign),
    ];
    let refused = console_lines(&report, "refused ");
    for (route, why) in routes {
        let prefix = format!("refused {route} ");
        let line = refused.iter().find(|line| line.starts_with(&prefix));
        assert!(
            line.is_some_and(|line| line.contains(why)),
            "{route}: {line:?}, want {why:?}: {report}"
        );
    }
    assert_eq!(refused.len(), routes.len(), "{report}");
    assert_eq!(
        console_lines(&report, "root "),
        Vec::<&str>::new(),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "observe "),
        [
            r#"observe sameGson=true json={"n":1} defaults=true clean=true excluder=true naming=true copy={"n":1}"#
        ],
        "{report}"
    );
    assert_eq!(
        report["lifecycle"]["register_commands"],
        json!({"dispatched": 14, "ok": 1, "failed": 13}),
        "{report}"
    );
    // Every refusal is counted, once per route, and these are all of Gson's.
    let gson: std::collections::BTreeMap<&str, u64> = report["gaps"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.contains("com/google/gson"))
        .map(|(key, n)| (key.as_str(), n.as_u64().unwrap()))
        .collect();
    let bridge = |what: &str| format!("bridge: hotspot: {what}");
    let expected = [
        (bridge(filter), 8),
        (bridge(foreign), 1),
        (
            bridge(
                "com/google/gson/internal/bind/ArrayTypeAdapter#<init>(Lcom/google/gson/Gson;\
                 Lcom/google/gson/TypeAdapter;Ljava/lang/Class;)V",
            ),
            1,
        ),
        (
            bridge(
                "com/google/gson/internal/bind/ReflectiveTypeAdapterFactory#<init>(\
                 Lcom/google/gson/internal/ConstructorConstructor;\
                 Lcom/google/gson/FieldNamingStrategy;Lcom/google/gson/internal/Excluder;\
                 Lcom/google/gson/internal/bind/JsonAdapterAnnotationTypeAdapterFactory;\
                 Ljava/util/List;)V",
            ),
            1,
        ),
        (
            bridge(
                "com/google/gson/internal/bind/TreeTypeAdapter#<init>(Lcom/google/gson/JsonSerializer;\
                 Lcom/google/gson/JsonDeserializer;Lcom/google/gson/Gson;\
                 Lcom/google/gson/reflect/TypeToken;Lcom/google/gson/TypeAdapterFactory;)V",
            ),
            1,
        ),
        (
            bridge(
                "com/google/gson/internal/reflect/ReflectionHelper#makeAccessible(\
                 Ljava/lang/reflect/AccessibleObject;)V",
            ),
            1,
        ),
    ];
    assert_eq!(
        gson,
        expected
            .iter()
            .map(|(key, n)| (key.as_str(), *n))
            .collect::<std::collections::BTreeMap<_, _>>(),
        "{report}"
    );
    assert_eq!(report["commands"]["roots"], json!({}), "{report}");
}

/// H10 in-game r5 re-review B2: the game's root never reaches a mod. On r5 `getRoot` passed, and
/// the root carried the empty tree past every per-receiver gate with nothing counted: a mod's
/// `new CommandDispatcher<>(root)` answered `findNode`/`parse` from it, another dispatcher's
/// `getAllUsage(root, ..)`/`getSmartUsage(root, ..)` read it, and four `equals` forms called it
/// equal to an empty root. Now `getRoot` on the game's dispatcher is counted and refuses at
/// return (a node can have no placeholder), and every other way to the root is counted or
/// refused (`GameCommands`' class docs): each listener here is a counted failure that never
/// prints, and the walk finds an empty tree.
#[test]
fn the_game_root_reaches_no_mod() {
    let Some(inputs) = inputs() else { return };
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path")
        .to_owned();
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdr-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let r = command_fixture(&work.0.join("r"), &brigadier, COMMANDS_R, "cmr", "R");
    let report = ticks(&inputs, &[r], 1, &[]);
    eprintln!("{report}");
    assert_eq!(
        console_lines(&report, "root "),
        Vec::<&str>::new(),
        "{report}"
    );
    assert_eq!(
        report["lifecycle"]["register_commands"],
        json!({"dispatched": 16, "ok": 0, "failed": 16}),
        "{report}"
    );
    // The review's eight bypasses and the bound and unbound method references call `getRoot`
    // directly: ten calls counted on the game's dispatcher, each refused at return, since a
    // `RootCommandNode` has no placeholder. `Method.invoke` counts a member whose plan isn't
    // `PASS` (once, under the bridge's key) and refuses; `findVirtual` refuses a handle to it.
    // With `getRoot` ungated, both reflective routes reach the root (the r5 re-review's revert
    // B2), so the gate is what closes them. The rest (the field,
    // `privateLookupIn`, `Unsafe`, the empty `findNode`) are refused or counted on their own
    // paths. Pinned from the r5 re-review's agentbox run.
    let get_root = "com/mojang/brigadier/CommandDispatcher#getRoot()\
                    Lcom/mojang/brigadier/tree/RootCommandNode;";
    let gaps = report["gaps"].as_object().unwrap();
    let gap = |key: &str| gaps.get(key).and_then(Value::as_u64);
    assert_eq!(gap(get_root), Some(10), "{report}");
    assert_eq!(
        gap(&format!(
            "bridge: hotspot: {get_root}: unknown value from counted host call {get_root} was used"
        )),
        Some(10),
        "{report}"
    );
    assert_eq!(
        gap(&format!("bridge: hotspot: {get_root}")),
        Some(1),
        "{report}"
    );
    assert_eq!(report["commands"]["roots"], json!({}), "{report}");
}

/// Wave 1220 P11: the data-attachment probe (`att.Att`). Registration checks run in
/// `onInitialize`; every per-tick check throws if it doesn't hold, which fails that tick's
/// `END_SERVER_TICK` listener. The expected answers are fabric-data-attachment-api-v1 2.2.37's
/// (`AttachmentTargetsMixin`, `AttachmentRegistry`, `AttachmentRegistryImpl.BuilderImpl`,
/// `AttachmentTargetImpl.transfer`), read with javap from the pinned
/// `fabric-api-0.168.0+26.3.jar`.
const ATTACHMENTS: &str = r##"package att;

import com.mojang.serialization.Codec;
import java.util.function.Supplier;
import java.util.function.UnaryOperator;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.attachment.v1.AttachmentRegistry;
import net.fabricmc.fabric.api.attachment.v1.AttachmentType;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerPlayer;

/**
 * Fabric data attachments on a player, as fabric-data-attachment-api-v1 2.2.37 answers them
 * (wave 1220 P11). Run by `decaf-hotspot ticks --player --n 6 --respawn alive@3
 * --respawn death@5`: every check that does not hold throws, which fails that tick's listener.
 */
public class Att implements ModInitializer {
    static AttachmentType<StringBuilder> DEFAULTED;
    static AttachmentType<String> PLAIN;
    static AttachmentType<Integer> PERSIST;
    static AttachmentType<String> SYNCED;
    static AttachmentType<String> DEFAULTED2;
    static int made;
    static int ticks;
    static StringBuilder kept;
    static ServerPlayer first;

    static Identifier id(String path) {
        return Identifier.fromNamespaceAndPath("att", path);
    }

    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    /** `body` throws `type` with exactly `message`. */
    static void throwsExactly(Class<?> type, String message, Runnable body) {
        try {
            body.run();
        } catch (Throwable thrown) {
            if (thrown.getClass() == type && message.equals(thrown.getMessage())) return;
            throw new AssertionError("expected " + type.getName() + ": " + message + ", got " + thrown, thrown);
        }
        throw new AssertionError("expected " + type.getName() + ": " + message + ", nothing thrown");
    }

    @Override
    @SuppressWarnings({"unchecked", "rawtypes"})
    public void onInitialize() {
        DEFAULTED = AttachmentRegistry.create(id("defaulted"),
                b -> b.initializer(() -> new StringBuilder("made" + (++made))).copyOnDeath());
        PLAIN = AttachmentRegistry.create(id("plain"));
        PERSIST = AttachmentRegistry.createPersistent(id("persist"), Codec.INT);
        StreamCodec utf8 = (StreamCodec) ByteBufCodecs.STRING_UTF8;
        SYNCED = AttachmentRegistry.create(id("synced"), b -> b.syncWith(utf8, (target, player) -> true));
        DEFAULTED2 = AttachmentRegistry.createDefaulted(id("defaulted2"), () -> "d2");
        check(made == 0, "an initializer ran at registration");
        check(DEFAULTED.identifier().toString().equals("att:defaulted"), "identifier");
        throwsExactly(NullPointerException.class,
                "Cannot invoke \"java.util.function.Consumer.accept(Object)\" because \"consumer\" is null",
                () -> AttachmentRegistry.create(id("no_consumer"), null));
        throwsExactly(NullPointerException.class, "stream codec cannot be null",
                () -> AttachmentRegistry.<String>create(id("no_codec"), b -> b.syncWith(null, (t, p) -> true)));
        throwsExactly(NullPointerException.class, "sync predicate cannot be null",
                () -> AttachmentRegistry.<String>create(id("no_predicate"), b -> b.syncWith(utf8, null)));
        String longPath = "a".repeat(260);
        throwsExactly(IllegalArgumentException.class,
                "Identifier length is too long for a synced attachment type (was 264, maximum is 256)",
                () -> AttachmentRegistry.<String>create(id(longPath), b -> b.syncWith(utf8, (t, p) -> true)));
        // The same identifier is fine without syncWith.
        AttachmentRegistry.create(id(longPath));
        ServerTickEvents.END_SERVER_TICK.register(new End());
        System.out.println("att: registered");
    }

    static final class End implements ServerTickEvents.EndTick {
        @Override
        public void onEndTick(MinecraftServer server) {
            ticks++;
            int players = 0;
            for (ServerPlayer p : server.getPlayerList().getPlayers()) {
                players++;
                onPlayer(p);
            }
            if (ticks == 2) notThePlayersStore(server);
            check(players == 1, "players " + players);
            System.out.println("att: tick " + ticks + " ok");
        }
    }

    /**
     * Receivers and types the bridge must not answer from a player's store (wave 1220 P11 review,
     * P2-1): the overworld (a Level is an AttachmentTarget too) and a type this mod implements
     * itself, which no registration verified. Each must stay the counted call it was (or be
     * refused); never answered from a store. Prints what happened, for the Rust side to pin.
     */
    static void notThePlayersStore(MinecraftServer server) {
        try {
            Object answer = server.overworld().getAttached(DEFAULTED);
            System.out.println("att: level answered " + (answer == null ? "null" : "a value"));
        } catch (Throwable refused) {
            System.out.println("att: level refused " + refused.getClass().getName());
        }
        try {
            AttachmentType<String> own = new AttachmentType<>() {
                public Identifier identifier() { return id("own"); }
                public Codec<String> persistenceCodec() { return null; }
                public Supplier<String> initializer() { return null; }
                public boolean isSynced() { return false; }
                public boolean copyOnDeath() { return false; }
            };
            Object answer = first.getAttached(own);
            System.out.println("att: own type answered " + (answer == null ? "null" : "a value"));
        } catch (Throwable refused) {
            System.out.println("att: own type refused " + refused.getClass().getName());
        }
    }

    static void onPlayer(ServerPlayer p) {
        switch (ticks) {
            case 1 -> firstLife(p);
            case 2 -> {
                // The same objects back on every read, and no second initializer call.
                check(p == first, "one object for the life");
                check(p.getAttached(DEFAULTED) == kept && made == 1, "kept across ticks");
                check(p.getAttached(PERSIST) == 8 && "b".equals(p.getAttached(SYNCED)), "values kept");
                check(!p.hasAttached(PLAIN), "plain removed");
            }
            case 3 -> {
                // The End exit (alive): AttachmentTargetImpl.transfer moves every value by reference.
                check(p != first, "a respawn makes a new object");
                check(p.getAttached(DEFAULTED) == kept, "copyOnDeath value moved");
                check(p.getAttached(PERSIST) == 8, "persistent value moved");
                check("b".equals(p.getAttached(SYNCED)), "synced value moved");
                check("d2".equals(p.getAttached(DEFAULTED2)), "defaulted value moved");
                // The old object still has its own map, as a Java object keeps its fields.
                check(first.getAttached(DEFAULTED) == kept && first.getAttached(PERSIST) == 8, "old life kept");
                check(made == 1, "no initializer call at the transfer");
            }
            case 4 -> {
                // onAttachedSet stays the counted call it was; later sets of that type count too.
                try {
                    p.onAttachedSet(PLAIN);
                } catch (Throwable counted) {
                    // A refusal, counted by the route.
                }
                check(p.setAttached(PLAIN, "x") == null, "set after onAttachedSet");
            }
            case 5 -> {
                // A death: only copyOnDeath types move.
                check(p.getAttached(DEFAULTED) == kept, "copyOnDeath value kept through death");
                check(p.getAttached(PERSIST) == null, "persistent value dropped at death");
                check(p.getAttached(SYNCED) == null, "synced value dropped at death");
                check(p.getAttached(PLAIN) == null, "plain value dropped at death");
                check("d2".equals(p.getAttachedOrCreate(DEFAULTED2)), "fresh default after death");
            }
            case 6 -> check(p.setAttached(PERSIST, 1) == null, "persistent set before the stop");
            default -> throw new AssertionError("tick " + ticks);
        }
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static void firstLife(ServerPlayer p) {
        first = p;
        check(p.getAttached(DEFAULTED) == null && !p.hasAttached(DEFAULTED), "empty at first");
        StringBuilder v = p.getAttachedOrCreate(DEFAULTED);
        check(made == 1 && "made1".contentEquals(v), "initializer ran once: " + made + " " + v);
        check(p.getAttachedOrCreate(DEFAULTED) == v && made == 1, "the same object back");
        check(p.getAttached(DEFAULTED) == v && p.hasAttached(DEFAULTED), "attached");
        kept = v;

        throwsExactly(IllegalArgumentException.class,
                "Single-argument getAttachedOrCreate is reserved for attachment types with default initializers",
                () -> p.getAttachedOrCreate(PLAIN));
        check("s".equals(p.getAttachedOrCreate(PLAIN, () -> "s")), "two-argument create");
        check("s".equals(p.setAttached(PLAIN, "t")), "set answers the previous value");
        check("t".equals(p.removeAttached(PLAIN)), "remove answers the previous value");
        check(!p.hasAttached(PLAIN) && p.removeAttached(PLAIN) == null, "removed");
        throwsExactly(NullPointerException.class, "No value was attached", () -> p.getAttachedOrThrow(PLAIN));
        throwsExactly(NullPointerException.class, "default value cannot be null",
                () -> p.getAttachedOrSet(PLAIN, null));
        check("u".equals(p.getAttachedOrSet(PLAIN, "u")) && "u".equals(p.getAttached(PLAIN)), "getAttachedOrSet");
        check("u".equals(p.getAttachedOrElse(PLAIN, "e")), "getAttachedOrElse, attached");
        p.removeAttached(PLAIN);
        check("e".equals(p.getAttachedOrElse(PLAIN, "e")) && !p.hasAttached(PLAIN), "getAttachedOrElse, empty");
        throwsExactly(NullPointerException.class, "default value supplier cannot be null",
                () -> p.getAttachedOrGet(PLAIN, null));
        check("g".equals(p.getAttachedOrGet(PLAIN, () -> "g")) && !p.hasAttached(PLAIN), "getAttachedOrGet never sets");
        throwsExactly(NullPointerException.class,
                "Cannot invoke \"java.util.function.Supplier.get()\" because \"initializer\" is null",
                () -> p.getAttachedOrCreate(PLAIN, (Supplier<String>) null));
        throwsExactly(NullPointerException.class, "initializer result cannot be null",
                () -> p.getAttachedOrCreate(PLAIN, () -> null));
        check(!p.hasAttached(PLAIN), "a failed create sets nothing");

        check(p.setAttached(PERSIST, 7) == null, "first set");
        check(p.modifyAttached(PERSIST, x -> x + 1) == 7, "modifyAttached answers the previous value");
        check(p.getAttached(PERSIST) == 8, "modified");
        throwsExactly(NullPointerException.class,
                "Cannot invoke \"java.util.function.UnaryOperator.apply(Object)\" because \"modifier\" is null",
                () -> p.modifyAttached(PERSIST, (UnaryOperator<Integer>) null));

        // Two changes of a synced value; an equal value is no change (Objects.equals).
        p.setAttached(SYNCED, "a");
        check("a".equals(p.setAttached(SYNCED, new String("a"))), "equal set");
        p.setAttached(SYNCED, "b");
        check("d2".equals(p.getAttachedOrCreate(DEFAULTED2)), "createDefaulted");
    }
}
"##;

/// Wave 1220 P11: one persistent value set while the player is online, then a logout.
const ATTACHMENTS_LEAVE: &str = r#"package attleave;
import com.mojang.serialization.Codec;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.attachment.v1.AttachmentRegistry;
import net.fabricmc.fabric.api.attachment.v1.AttachmentType;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.level.ServerPlayer;
public final class Leave implements ModInitializer {
    static AttachmentType<Integer> PERSIST;
    static int ticks;
    public void onInitialize() {
        PERSIST = AttachmentRegistry.createPersistent(
                Identifier.fromNamespaceAndPath("attleave", "persist"), Codec.INT);
        ServerTickEvents.END_SERVER_TICK.register(server -> {
            ticks++;
            int players = 0;
            for (ServerPlayer p : server.getPlayerList().getPlayers()) {
                players++;
                System.out.println("attleave: tick " + ticks + " read " + p.getAttached(PERSIST));
                p.setAttached(PERSIST, ticks);
            }
            System.out.println("attleave: tick " + ticks + " players " + players);
        });
    }
}
"#;

/// One mod jar (`id`, entrypoint `<package>.<main>`) of `source`, compiled against the run's own
/// class path (the release shims, Decaf's runtime and the libraries), with no stand-ins.
fn shim_compiled(work: &Path, inputs: &Inputs, file: &str, source: &str, id: &str) -> PathBuf {
    let (package, main) = file.split_once('/').unwrap();
    let classes = work.join("classes");
    javac(
        &inputs.cp,
        &sources(&work.join("src"), &[(file, source)]),
        &classes,
    );
    let jar = work.join(format!("{id}.jar"));
    fs::write(
        &jar,
        mod_jar(
            json!({"schemaVersion": 1, "id": id, "version": "1.0.0",
                   "entrypoints": {"main": [format!("{package}.{main}")]}}),
            &classes,
            package,
        ),
    )
    .unwrap();
    jar
}

/// The count under `bridge: <tag>` in the firings' gaps (0 when absent).
fn bridge_gap(report: &Value, tag: &str) -> u64 {
    report["gaps"][format!("bridge: {tag}")]
        .as_u64()
        .unwrap_or(0)
}

/// Wave 1220 P11: a player's Fabric data attachments answer from one per-life store, exactly as
/// Fabric's `AttachmentTargetsMixin` does: the same object back on every read, the initializer
/// run once, `setAttached`/`removeAttached`/`modifyAttached` answering the previous value, and
/// every refusal with Fabric's exact exception and message. A respawn hands the old life's
/// values to the new one as `AttachmentTargetImpl.transfer` does: by reference, every type when
/// alive (the End exit), only `copyOnDeath` types at a death. What HotSpot can't do is counted
/// at the point it would matter: three synced changes not sent (two on the first life, one from
/// the transfer), one set of a type with `onAttachedSet` listeners that never ran, and one
/// persistent value whose codec didn't run when the server stopped.
#[test]
fn a_player_s_fabric_attachments_answer_as_fabric_does() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let jar = shim_compiled(work.path(), &inputs, "att/Att", ATTACHMENTS, "att");
    let report = ticks(
        &inputs,
        &[jar],
        6,
        &["--player", "--respawn", "alive@3", "--respawn", "death@5"],
    );
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(
        console_lines(&report, "att: registered").len(),
        1,
        "{report}"
    );
    assert_eq!(
        report["ticks"]["by_event"]["server_tick_end"],
        json!({"dispatched": 6, "ok": 6, "failed": 0}),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "att: tick "),
        (1..=6)
            .map(|t| format!("att: tick {t} ok"))
            .collect::<Vec<_>>(),
        "{report}"
    );
    assert_eq!(report["player"]["online_at_end"], true, "{report}");
    assert_eq!(
        bridge_gap(&report, "fabric attachment sync (not sent)"),
        3,
        "{report}"
    );
    assert_eq!(
        bridge_gap(
            &report,
            "fabric attachment onAttachedSet listeners (not run)"
        ),
        1,
        "{report}"
    );
    assert_eq!(
        bridge_gap(&report, "fabric attachment save (codec not run)"),
        1,
        "{report}"
    );
    assert_eq!(
        bridge_gap(&report, "fabric attachment transfer threw"),
        0,
        "{report}"
    );
    // Review P1-2: a persistent type's first value on a life owes a save HotSpot can't hear
    // (autosave, /save-all): tick 1's set on life 0, tick 3's transfer onto life 1, tick 6's set
    // on life 2 (the death at tick 5 dropped it). The later sets of the same life count nothing.
    assert_eq!(
        bridge_gap(&report, "fabric attachment save (no save boundary)"),
        3,
        "{report}"
    );
    // Review P1-1: the login life's first persistent access (tick 1) counts the load Fabric would
    // have read from the player's data; the respawned lives load nothing, as in Fabric.
    assert_eq!(
        bridge_gap(&report, "fabric attachment load (codec not run)"),
        1,
        "{report}"
    );
    assert_answered_only_counted(&report);
}

/// Review P2-1: the probe's `notThePlayersStore` reads on the overworld and with a type the mod
/// implements itself. Each is refused, or answered as a counted call (its key in the gaps), never
/// from a store: a store's answer would print "answered" with no count behind it.
fn assert_answered_only_counted(report: &Value) {
    let lines = console_lines(report, "att: level ")
        .into_iter()
        .chain(console_lines(report, "att: own type "))
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2, "{report}");
    let answered = lines.iter().filter(|l| l.contains(" answered ")).count() as u64;
    let counted: u64 = report["gaps"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| {
            !key.starts_with("bridge: ")
                && key.ends_with(
                    "#getAttached(Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;)\
                     Ljava/lang/Object;",
                )
        })
        .map(|(_, n)| n.as_u64().unwrap())
        .sum();
    assert_eq!(counted, answered, "{lines:?} {report}");
}

/// Wave 1220 P11: a logout is a save point. The online life's one persistent value is counted
/// there (its codec never ran): in the window of the tick the logout comes before (`last`, tick
/// 3, whose listener finds no player and calls nothing counted), not at the stop. The stop counts
/// nothing more for it.
#[test]
fn a_logout_counts_the_attachment_save_it_could_not_make() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let jar = shim_compiled(
        work.path(),
        &inputs,
        "attleave/Leave",
        ATTACHMENTS_LEAVE,
        "attleave",
    );
    let report = ticks(&inputs, &[jar], 3, &["--player", "--leave", "3"]);
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(
        report["ticks"]["by_event"]["server_tick_end"],
        json!({"dispatched": 3, "ok": 3, "failed": 0}),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "attleave: tick "),
        [
            "attleave: tick 1 read null",
            "attleave: tick 1 players 1",
            "attleave: tick 2 read 1",
            "attleave: tick 2 players 1",
            "attleave: tick 3 players 0",
        ],
        "{report}"
    );
    assert_eq!(report["player"]["online_at_end"], false, "{report}");
    assert_eq!(report["ticks"]["last"]["counted"], 1, "{report}");
    assert_eq!(
        bridge_gap(&report, "fabric attachment save (codec not run)"),
        1,
        "{report}"
    );
    // One login life, one persistent type: one load and one owed save (review P1-1, P1-2).
    assert_eq!(
        bridge_gap(&report, "fabric attachment load (codec not run)"),
        1,
        "{report}"
    );
    assert_eq!(
        bridge_gap(&report, "fabric attachment save (no save boundary)"),
        1,
        "{report}"
    );
}

/// Review P2-1: a rejoin is a new session, so a new `ServerPlayer` with its own store. The new
/// login reads nothing of the last session's value (Fabric would have loaded it from the saved
/// data, which is the load counted again), and each session's life counts its own owed save; the
/// logout and the stop each count the save of the life they drop.
#[test]
fn a_rejoin_starts_its_own_store_and_counts_its_load() {
    let Some(inputs) = inputs() else { return };
    let work = tempfile::tempdir().unwrap();
    let jar = shim_compiled(
        work.path(),
        &inputs,
        "attleave/Leave",
        ATTACHMENTS_LEAVE,
        "attleave",
    );
    let report = ticks(
        &inputs,
        &[jar],
        5,
        &["--player", "--leave", "3", "--join", "4"],
    );
    assert_eq!(report["start"]["failures"], 0, "{report}");
    assert_eq!(
        report["ticks"]["by_event"]["server_tick_end"],
        json!({"dispatched": 5, "ok": 5, "failed": 0}),
        "{report}"
    );
    assert_eq!(
        console_lines(&report, "attleave: tick "),
        [
            "attleave: tick 1 read null",
            "attleave: tick 1 players 1",
            "attleave: tick 2 read 1",
            "attleave: tick 2 players 1",
            "attleave: tick 3 players 0",
            "attleave: tick 4 read null",
            "attleave: tick 4 players 1",
            "attleave: tick 5 read 4",
            "attleave: tick 5 players 1",
        ],
        "{report}"
    );
    assert_eq!(report["player"]["online_at_end"], true, "{report}");
    for (tag, n) in [
        ("fabric attachment load (codec not run)", 2),
        ("fabric attachment save (no save boundary)", 2),
        ("fabric attachment save (codec not run)", 2),
    ] {
        assert_eq!(bridge_gap(&report, tag), n, "{tag}: {report}");
    }
}
