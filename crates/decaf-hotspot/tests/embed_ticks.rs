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
    // The build's own shim jar out, the release's in (`fabric_modmeta`'s rule).
    let cp = std::iter::once(shims.join("shims.jar").to_str().unwrap().to_owned())
        .chain(
            cp.split(':')
                .filter(|entry| !entry.is_empty() && !entry.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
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
        "package net.minecraft.server; public class MinecraftServer {}",
    ),
    (
        "net/minecraft/server/level/ServerLevel",
        "package net.minecraft.server.level; public class ServerLevel {}",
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
        "package net.minecraft.world.phys; public class BlockHitResult {}",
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

/// One fixture of `files` (package `package`, entrypoint `<package>.<Main>`) as a mod jar in
/// `work`.
fn fixture(work: &Path, files: &[(&str, &str)], package: &str, main: &str) -> PathBuf {
    let stub_classes = stubs(work);
    let classes = work.join("classes");
    javac(
        stub_classes.to_str().unwrap(),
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

/// H10 in-game round 3: `UseBlockCallback` listeners are dispatched on HotSpot, and none of
/// them is answered for while its arguments can't cross. The player is the one that can't yet:
/// the bridge has no shim object for a player (`GameEntity`), nor for the counted marker of an
/// unnamed one (routed to game models). So each listener fails, counted under `no …Player; to
/// hand it` with the bridge's reason in its failure, none runs, and the firing decides nothing.
///
/// What `TICK_E` pins once a player crosses: `{"SUCCESS after 2 ran": 2}` (the `PASS` listener,
/// then the `SUCCESS` one, whose answer stops the firing before the `FAIL` one), and the console
/// `use-e pass`, `use-e success` each tick. Until then this test fails if a listener's call is
/// ever skipped silently or answered for.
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
