//! `MinecraftServer.getAllLevels()` answers the levels the firings announced.
//!
//! The game's hook payloads carry no server level map, so a jar that only
//! listens for `server_started` and walks `getAllLevels()` (Chunky's
//! `Server#getWorlds`) would see an empty iterable and throw on its next
//! `get(0)`. The runtime records the level every firing names — the
//! level-load/unload events say when one appears and goes away — and
//! `getAllLevels` answers that set. The expected value here is what a vanilla
//! server would hand a listener at `server_started`: the levels it loaded, so
//! one overworld is `1`, and after `LevelUnload` it is `0`.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{
    ExecutionBudget, HostKind, HostRef, NativeJar, StdHost, Value,
    events::{EventContext, EventFacade, EventFiring, GameEvent, ServerLevels},
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use zip::write::SimpleFileOptions;

const ENTRY: &str = r##"package demo;

import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;

public class Entry implements net.fabricmc.api.ModInitializer {
    public static java.util.Iterator<?> cursor(net.minecraft.server.MinecraftServer server) {
        return server.getAllLevels().iterator();
    } // cursor
    public static Object step(java.util.Iterator<?> it) { return it.next(); }
    public static boolean has(java.util.Iterator<?> it) { return it.hasNext(); }
    public static long clock(net.minecraft.server.level.ServerLevel level) { return level.getGameTime(); }
    static net.minecraft.server.level.ServerLevel previous;
    public static int checks;
    static net.minecraft.server.level.ServerLevel mapped;
    static long liveClock, missingClock;
    public static java.util.List<?> range(java.util.List<?> list, int from, int to) { return list.subList(from, to); }
    public static java.util.List<?> sync(java.util.List<?> list) { return java.util.Collections.synchronizedList(list); }
    public static Class<?> typeOf(Object value) { return value.getClass(); }
    public static int keyLength(String key) { return key.length(); }
    public static boolean keyPrefix(String key, String prefix) { return key.startsWith(prefix); }
    public static void reverseRange(java.util.List<String> root, boolean sync, int from, int to) {
        java.util.List<String> parent = sync ? java.util.Collections.synchronizedList(root) : root;
        java.util.Collections.reverse(parent.subList(from,to));
    } // reverseRange
    public static void flip(java.util.List<String> list) { java.util.Collections.reverse(list); }
    public static void compare(java.util.List<String> list) {
        java.util.Collections.sort(list, (a,b) -> { throw new IllegalStateException("compared"); });
    } // compare
    public static void natural(java.util.List<String> list) { java.util.Collections.sort(list); }
    public static void replace(java.util.List<String> list) {
        list.replaceAll(x -> { throw new IllegalStateException("replaced"); });
    } // replace
    public static void removeIf(java.util.List<String> list) {
        list.removeIf(x -> { throw new IllegalStateException("predicate"); });
    } // removeIf
    public static void write(java.util.List<String> list) { list.set(0, "modified"); }
    public static java.util.List<String> mutable(boolean sync) {
        java.util.List<String> list = new java.util.ArrayList<>();
        list.add("a");
        list.add("b");
        if (sync) list = java.util.Collections.synchronizedList(list);
        java.util.Collections.reverse(list);
        return list;
    } // mutable
    public static boolean badIndex(java.util.List<Object> dst, java.util.Collection<?> p) { return dst.addAll(-1,p); }
    public static int countPlayers(net.minecraft.server.MinecraftServer server) {
        return server.getPlayerList().getPlayerCount();
    } // countPlayers
    public static boolean ListaddAll(java.util.List<Object> dst, java.util.Collection<?> p) { return dst.addAll(p); }
    public static boolean ListaddAt(java.util.List<Object> dst, java.util.Collection<?> p) { return dst.addAll(0, p); }
    public static boolean ListremoveAll(java.util.List<Object> dst, java.util.Collection<?> p) { return dst.removeAll(p); }
    public static boolean ListretainAll(java.util.List<Object> dst, java.util.Collection<?> p) { return dst.retainAll(p); }
    public static boolean SetaddAll(java.util.Set<Object> dst, java.util.Collection<?> p) { return dst.addAll(p); }
    public static boolean SetremoveAll(java.util.Set<Object> dst, java.util.Collection<?> p) { return dst.removeAll(p); }
    public static boolean SetretainAll(java.util.Set<Object> dst, java.util.Collection<?> p) { return dst.retainAll(p); }
    static class Probe {
        int calls;
        boolean present;
        public boolean equals(Object ignored) {
            if (++calls == 3) throw new IllegalStateException("third");
            return present;
        } // equals
    } // Probe
    public static int callback(java.util.List<?> p) {
        Probe probe = new Probe();
        try { java.util.Collections.nCopies(4097, probe).removeAll(p); }
        catch (IllegalStateException expected) { return probe.calls; }
        return -1;
    } // callback
    public static int retainCallback(java.util.List<?> p) {
        Probe probe = new Probe();
        probe.present = true;
        try { java.util.Collections.nCopies(4097, probe).retainAll(p); }
        catch (IllegalStateException expected) { return probe.calls; }
        return -1;
    } // retainCallback
    public static int sliced(java.util.List<?> p) {
        Probe probe = new Probe();
        var one = java.util.Collections.nCopies(4097, probe).subList(2,3);
        one.removeAll(p);
        return probe.calls;
    } // sliced
    public static int queue(java.util.List<?> players) {
        return new java.util.concurrent.ArrayBlockingQueue<>(10, false, players).size();
    } // queue
    public static int singletonRemove(java.util.List<?> p) { return java.util.Collections.singletonList("x").removeAll(p) ? 1 : 0; }
    public static int singletonRetain(java.util.List<?> p) {
        try { java.util.Collections.singletonList("x").retainAll(p); return 0; }
        catch (UnsupportedOperationException ok) { return 1; }
    } // singletonRetain
    public static int copiesRemove(java.util.List<?> p) { return java.util.Collections.nCopies(2, "x").removeAll(p) ? 1 : 0; }
    public static int copiesRetain(java.util.List<?> p) {
        try { java.util.Collections.nCopies(2, "x").retainAll(p); return 0; }
        catch (UnsupportedOperationException ok) { return 1; }
    } // copiesRetain
    public static int emptyCopies(java.util.List<?> p) {
        var empty = java.util.Collections.nCopies(0,"x");
        return !empty.removeAll(p) && !empty.retainAll(p) ? 1 : 0;
    } // emptyCopies
    public static int matching(java.util.List<?> p) {
        var target = new java.util.ArrayList<Object>();
        Object player = p.get(0);
        target.add("x");
        target.add(player);
        target.add(player);
        if (!target.containsAll(p) || !target.removeAll(p) || target.size()!=1 || !"x".equals(target.get(0))) return 0;
        target.add(player);
        return target.retainAll(p) && target.size()==1 && target.get(0)==player ? 1 : 0;
    } // matching
    public static int ordinary(java.util.List<?> players) { return new java.util.ArrayList<>().equals(players) ? 1 : 0; }
    public static int reverse(java.util.List<?> players) { return players.equals(new java.util.ArrayList<>()) ? 1 : 0; }
    public static int copyOf(java.util.List<?> players) { return java.util.List.copyOf(players).size(); }
    public static int contains(java.util.List<?> players) { return new java.util.ArrayList<>().containsAll(players) ? 1 : 0; }
    public static int remove(java.util.List<?> players) {
        var target = new java.util.ArrayList<String>();
        target.add("absent");
        return target.removeAll(players) ? 1 : 0;
    } // remove
    public static int retain(java.util.List<?> players) {
        var target = new java.util.ArrayList<String>();
        target.add("absent");
        return target.retainAll(players) ? 1 : 0;
    } // retain
    public static int unused(java.util.List<?> players) {
        var target = new java.util.ArrayList<Object>();
        return !target.removeAll(players) && !target.retainAll(players) ? 1 : 0;
    } // unused
    public static int store(java.util.List<?> players) {
        java.util.List<Object> list = new java.util.ArrayList<>();
        list.add(players);
        return list.get(0) == players && java.util.List.of(players).get(0) == players
            && !new Object().equals(players) ? 1 : 0;
    } // store
    public static int wrapperIdentity(java.util.List<?> players) {
        var w = java.util.Collections.unmodifiableList(players);
        return w != players && java.util.Collections.unmodifiableList(w) == w ? 1 : 0;
    } // wrapperIdentity
    static java.util.List<?> heldPlayers;
    static java.util.Iterator<?> oldPlayers;
    static Object x;
    public static int observed;
    public static int copy(java.util.List<?> players) {
        return new java.util.ArrayList<>(players).size();
    } // copy
    public static int append(java.util.List<?> players) {
        var target = new java.util.ArrayList<Object>();
        return target.addAll(players) ? 1 : 0;
    } // append
    public static java.util.List<?> wrap(java.util.List<?> players) {
        return java.util.Collections.unmodifiableList(players);
    } // wrap
    public static int indirect(java.util.List<?> wrapped) { return wrapped.size(); }
    @Override
    public void onInitialize() {
        net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents.START_LEVEL_TICK.register(level -> {
            for (net.minecraft.server.level.ServerLevel fromMap : level.getServer().getAllLevels()) {
                if (fromMap == level) checks++;
                if (previous != null && previous != level && previous != fromMap) checks += 10;
            } // typed loop
            if (mapped != null && mapped != level) throw new AssertionError("B tick changed identity");
            liveClock = level.getGameTime();
            previous = level;
        });
        net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents.END_LEVEL_TICK.register(level -> {
            if (heldPlayers == null) {
                heldPlayers = level.players();
                oldPlayers = heldPlayers.iterator();
                x = heldPlayers.get(0);
                observed = ((net.minecraft.server.level.ServerPlayer)x).getId();
            } else if (observed == 101) {
                Object y = heldPlayers.get(0);
                if (heldPlayers.size() == 1 && y != x)
                    observed = ((net.minecraft.server.level.ServerPlayer)y).getId();
            } else {
                oldPlayers.next();
                observed = -1;
            }
        });
        ServerLifecycleEvents.SERVER_STARTED.register(server -> {
            if (previous != null) {
                mapped = server.getAllLevels().iterator().next();
                if (previous == mapped) throw new AssertionError("B map reused A");
                missingClock = mapped.getGameTime();
                return;
            }
            int levels = 0;
            for (Object ignored : server.getAllLevels()) {
                levels++;
            }
            System.out.println("levels=" + levels);
        });
    }
}
"##;

/// The Fabric API and game classes the fixture compiles against, left out of
/// the jar so the host answers their statics.
const STUBS: &[(&str, &str)] = &[
    (
        "net/minecraft/server/level/ServerLevel.java",
        r#"package net.minecraft.server.level;
    public abstract class ServerLevel {
        public abstract net.minecraft.server.MinecraftServer getServer();
        public abstract long getGameTime();
        public abstract java.util.List<?> players();
    } // ServerLevel
    "#,
    ),
    (
        "net/minecraft/server/level/ServerPlayer.java",
        "package net.minecraft.server.level; public abstract class ServerPlayer { public abstract int getId(); }",
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents.java",
        r#"package net.fabricmc.fabric.api.event.lifecycle.v1;
    public final class ServerTickEvents {
        public static final net.fabricmc.fabric.api.event.Event<StartLevelTick> START_LEVEL_TICK = null;
        public static final net.fabricmc.fabric.api.event.Event<EndLevelTick> END_LEVEL_TICK = null;
        public interface EndLevelTick { void onEndTick(net.minecraft.server.level.ServerLevel level); }
        public interface StartLevelTick { void onStartTick(net.minecraft.server.level.ServerLevel level); }
    } // ServerTickEvents
    "#,
    ),
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api;\npublic interface ModInitializer { void onInitialize(); }\n",
    ),
    (
        "net/fabricmc/fabric/api/event/Event.java",
        r#"package net.fabricmc.fabric.api.event;

public interface Event<T> {
    void register(T listener);
}
"#,
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerLifecycleEvents.java",
        r#"package net.fabricmc.fabric.api.event.lifecycle.v1;

import net.fabricmc.fabric.api.event.Event;

public final class ServerLifecycleEvents {
    private ServerLifecycleEvents() {}

    public static final Event<ServerStarted> SERVER_STARTED = null;

    public interface ServerStarted {
        void onServerStarted(net.minecraft.server.MinecraftServer server);
    }
}
"#,
    ),
    (
        "net/minecraft/server/players/PlayerList.java",
        "package net.minecraft.server.players; public abstract class PlayerList { public abstract int getPlayerCount(); }\n",
    ),
    (
        "net/minecraft/server/MinecraftServer.java",
        r#"package net.minecraft.server;

public abstract class MinecraftServer {
    public abstract net.minecraft.server.players.PlayerList getPlayerList();
    public abstract Iterable<net.minecraft.server.level.ServerLevel> getAllLevels();
}
"#,
    ),
];

fn javac() -> PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

struct Fixture {
    root: PathBuf,
    jar: NativeJar,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn build(test: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = scratch::unique_path(&format!(
            "horizon-native-java-levels-{test}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut fixture = Self {
            root,
            jar: NativeJar::default(),
        };
        let classes = fixture.root.join("classes");
        let mut javac = Command::new(javac());
        javac.args(["--release", "21", "-d"]).arg(&classes);
        let mut sources = vec![("demo/Entry.java", ENTRY)];
        sources.extend(STUBS.iter().copied());
        for (path, source) in sources {
            let file = fixture.root.join("src").join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, source).unwrap();
            javac.arg(file);
        }
        let status = javac.status().unwrap();
        assert!(status.success(), "javac failed for fixture {test}");

        let jar_path = fixture.root.join("levels.jar");
        let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            br#"{"schemaVersion":1,"id":"levels-fixture","version":"1.0","entrypoints":{"main":"demo.Entry"}}"#,
        )
        .unwrap();
        for class in files_under(&classes.join("demo")) {
            let entry = class
                .strip_prefix(&classes)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            zip.start_file(entry, SimpleFileOptions::default()).unwrap();
            zip.write_all(&fs::read(class).unwrap()).unwrap();
        }
        zip.finish().unwrap();

        fixture.jar = NativeJar::from_path(&jar_path).unwrap();
        fixture
    }

    /// Run the entrypoint, fire `event` (after any earlier firings the test
    /// gives), and return what the listener printed.
    fn fire(&self, before: &[(GameEvent, Option<&str>)], event: GameEvent) -> String {
        let jar = &self.jar;
        let mut host = jar.seed_host(StdHost::new().with_environment_type("SERVER"));
        let entries = jar.discover_entrypoints_on("main", "SERVER");
        for entry in &entries {
            jar.execute_with_budget(
                &entry.class,
                entry.method.as_deref(),
                "main",
                &mut host,
                &ExecutionBudget::within(std::time::Duration::from_secs(30)),
            )
            .unwrap_or_else(|error| panic!("entrypoint failed: {error}"));
        }
        let listeners = host.game_listeners(jar, true);
        let facade = std::sync::Arc::new(EventFacade {
            // The game's hook payload carries no level list; only the event
            // itself names its level.
            dedicated: true,
            ..EventFacade::default()
        });
        for (earlier, level) in before {
            let mut firing = EventFiring::new(
                *earlier,
                facade.clone(),
                EventContext {
                    level: level.map(str::to_owned),
                    ..EventContext::default()
                },
            );
            // What the game bridge does for every jar on every firing, with or
            // without a listener for the event.
            host.note_firing_levels(&firing);
            for listener in listeners
                .listeners
                .iter()
                .filter(|listener| listener.event == *earlier)
            {
                jar.run_game_listener(
                    listener,
                    &mut firing,
                    &mut host,
                    &ExecutionBudget::within(std::time::Duration::from_secs(30)),
                )
                .unwrap();
            }
        }
        let mut firing = EventFiring::new(event, facade, EventContext::default());
        for listener in listeners
            .listeners
            .iter()
            .filter(|listener| listener.event == event)
        {
            jar.run_game_listener(
                listener,
                &mut firing,
                &mut host,
                &ExecutionBudget::within(std::time::Duration::from_secs(30)),
            )
            .unwrap_or_else(|error| panic!("listener failed: {error}"));
        }
        host.take_stdout()
    }
}

#[test]
fn a_level_announced_before_server_started_is_listed() {
    let fixture = Fixture::build("loaded");
    let out = fixture.fire(
        &[(GameEvent::LevelLoad, Some("minecraft:overworld"))],
        GameEvent::ServerStarted,
    );
    assert_eq!(out.trim(), "levels=1");
}

#[test]
fn an_unloaded_level_is_no_longer_listed() {
    let fixture = Fixture::build("unloaded");
    let out = fixture.fire(
        &[
            (GameEvent::LevelLoad, Some("minecraft:overworld")),
            (GameEvent::LevelUnload, Some("minecraft:overworld")),
        ],
        GameEvent::ServerStarted,
    );
    assert_eq!(out.trim(), "levels=0");
}

#[test]
fn ma3_interpreter_executes_the_held_cursor_across_stop() {
    let fixture = Fixture::build("ma3");
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_environment_type("SERVER"));
    host.start_server_views();
    let levels = ServerLevels {
        epoch: 45,
        ordered: vec![
            ("minecraft:the_end".into(), 0),
            ("minecraft:overworld".into(), 0),
        ],
    };
    host.set_server_levels(Some(&levels));
    host.set_game_event_firing(Some(EventFiring::new(
        GameEvent::ServerStopping,
        EventFacade::default().into(),
        EventContext::default(),
    )));
    let invoke = |host: &mut StdHost, name: &str, desc: &str, value: Value| {
        let value = host.scope_server_level(value);
        fixture
            .jar
            .invoke_method_with_args("demo.Entry", name, desc, None, &[value], host)
    };
    let cursor = invoke(
        &mut host,
        "cursor",
        "(Lnet/minecraft/server/MinecraftServer;)Ljava/util/Iterator;",
        Value::Host(HostRef::new(HostKind::GameSingleton, "game/server")),
    )
    .unwrap();
    let step = |h: &mut StdHost| {
        invoke(
            h,
            "step",
            "(Ljava/util/Iterator;)Ljava/lang/Object;",
            cursor.clone(),
        )
        .unwrap()
    };
    let level = |id: &str| {
        Value::Host(HostRef::new(
            HostKind::GameLevel,
            format!("game/level/minecraft:{id}"),
        ))
    };
    assert_eq!(step(&mut host), level("the_end"));
    host.begin_server_stopped(Some(&levels));
    host.end_server();
    host.set_game_event_firing(None);
    assert_eq!(step(&mut host), level("overworld"));
    assert_eq!(host.unknown_host_call_count(), 0);
    host.start_server_views();
    let _ = invoke(&mut host, "has", "(Ljava/util/Iterator;)Z", cursor);
    assert_eq!(host.unknown_host_call_count(), 1);
}

#[test]
fn ma3_an_indirect_player_list_read_cannot_bypass_retirement() {
    use horizon_native_java::{Host, MethodRef};
    let fixture = Fixture::build("ma3-indirect");
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_environment_type("SERVER"));
    host.start_server_views();
    host.set_game_event_firing(Some(EventFiring::new(
        GameEvent::ServerStopping,
        EventFacade::default().into(),
        EventContext::default(),
    )));
    for local in [false, true] {
        host.start_server_views();
        let id = "demo:moon";
        let level = host.scope_server_level(StdHost::server_level_handle(id));
        let mut facade = EventFacade::default();
        facade
            .players
            .push(horizon_native_java::events::FacadePlayer {
                uuid: 15,
                level: Some(id.into()),
                ..Default::default()
            });
        host.set_game_event_firing(Some(EventFiring::new(
            GameEvent::ServerStopping,
            facade.into(),
            EventContext::default(),
        )));
        let (owner, name, receiver) = if local {
            ("net/minecraft/server/level/ServerLevel", "players", level)
        } else {
            (
                "net/minecraft/server/players/PlayerList",
                "getPlayers",
                host.scope_server_level(Value::Host(HostRef::new(
                    HostKind::GameSingleton,
                    "game/player-list",
                ))),
            )
        };
        let view = host
            .invoke_instance(
                &MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: "()Ljava/util/List;".into(),
                },
                &receiver,
                &[],
            )
            .unwrap();
        let before = host.unknown_host_call_count();
        let wrapped = fixture
            .jar
            .invoke_method_with_args(
                "demo.Entry",
                "wrap",
                "(Ljava/util/List;)Ljava/util/List;",
                None,
                std::slice::from_ref(&view),
                &mut host,
            )
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), before);
        for phase in 0..3 {
            if phase == 1 {
                host.begin_server_stopped(None);
            }
            if phase == 2 {
                host.end_server();
            }
            for op in ["copy", "append", "indirect"] {
                let (owner, name, desc) = match op {
                    "copy" => ("java/util/ArrayList", "<init>", "(Ljava/util/Collection;)V"),
                    "append" => ("java/util/ArrayList", "addAll", "(Ljava/util/Collection;)Z"),
                    _ => ("java/util/List", "size", "()I"),
                };
                let method = MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: desc.into(),
                };
                let prior = host.counted_unknown_method_calls(&method);
                let before = host.unknown_host_call_count();
                let result = fixture.jar.invoke_method_with_args(
                    "demo.Entry",
                    op,
                    "(Ljava/util/List;)I",
                    None,
                    std::slice::from_ref(if op == "indirect" { &wrapped } else { &view }),
                    &mut host,
                );
                assert_eq!(
                    host.unknown_host_call_count() - before,
                    usize::from(phase != 0),
                    "{op} local={local} phase={phase}: {result:?}"
                );
                assert_eq!(
                    host.counted_unknown_method_calls(&method) - prior,
                    usize::from(phase != 0),
                    "{op} {result:?}"
                );
                assert!(
                    !matches!(result, Err(horizon_native_java::NativeError::Metadata(_))),
                    "{op} {result:?}"
                );
                if phase != 0 && op == "copy" {
                    assert!(
                        matches!(&result,Err(horizon_native_java::NativeError::UnknownValueUsed{call}) if call==&method),
                        "{op} {result:?}"
                    );
                }
                if phase == 0 {
                    assert_eq!(result.unwrap(), Value::Int(1), "{op}");
                }
            }
        }
    }
}

#[test]
fn ma3_fabric_tick_and_view_agree_within_each_world_only() {
    use horizon_native_java::{Host, events::FacadeLevel};
    let fixture = Fixture::build("ma3-ticks");
    let jar = &fixture.jar;
    let mut host = StdHost::new();
    let entry = jar.discover_entrypoint("main").unwrap();
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let listeners = host.game_listeners(jar, true);
    let tick = listeners
        .listeners
        .iter()
        .find(|l| l.event == GameEvent::LevelTickStart)
        .unwrap();
    let mut previous = None;
    for epoch in [41, 42] {
        host.start_server_views();
        let id = "minecraft:overworld";
        host.set_server_levels(Some(&ServerLevels {
            epoch,
            ordered: vec![(id.into(), 0)],
        }));
        let mut facade = EventFacade::default();
        facade.levels.push(FacadeLevel {
            id: id.into(),
            game_time: epoch as i64,
            ..Default::default()
        });
        let mut event = EventFiring::new(
            GameEvent::LevelTickStart,
            facade.into(),
            EventContext {
                level: Some(id.into()),
                ..Default::default()
            },
        );
        jar.run_game_listener(tick, &mut event, &mut host, &ExecutionBudget::UNBOUNDED)
            .unwrap();
        let fields = host.persistent_class_state().0;
        assert_eq!(
            fields.get("demo/Entry#checksI"),
            Some(&Value::Int(if epoch == 41 { 1 } else { 12 }))
        );
        let current = fields["demo/Entry#previousLnet/minecraft/server/level/ServerLevel;"].clone();
        host.set_game_event_firing(Some(event));
        let clock = |level: &Value, host: &mut StdHost| {
            jar.invoke_method_with_args(
                "demo.Entry",
                "clock",
                "(Lnet/minecraft/server/level/ServerLevel;)J",
                None,
                std::slice::from_ref(level),
                host,
            )
        };
        assert_eq!(
            clock(&current, &mut host).unwrap(),
            Value::Long(epoch as i64)
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        if let Some(old) = previous {
            let _ = clock(&old, &mut host);
            assert_eq!(host.unknown_host_call_count(), 1);
        }
        previous = Some(current);
    }
}

fn operand_cases(ops: &[&str]) {
    use horizon_native_java::{Host, MethodRef, events::FacadePlayer};
    let fixture = Fixture::build(ops[0]);
    for local in [false, true] {
        for len in 0..=1 {
            let mut host = fixture
                .jar
                .seed_host(StdHost::new().with_environment_type("SERVER"));
            host.start_server_views();
            let mut f = EventFacade::default();
            let id = "demo:moon";
            if len == 1 {
                f.players.push(FacadePlayer {
                    uuid: 54,
                    level: Some(id.into()),
                    ..Default::default()
                });
            }
            host.set_game_event_firing(Some(EventFiring::new(
                GameEvent::ServerStopping,
                f.into(),
                EventContext::default(),
            )));
            let (owner, name, receiver) = if local {
                (
                    "net/minecraft/server/level/ServerLevel",
                    "players",
                    host.scope_server_level(StdHost::server_level_handle(id)),
                )
            } else {
                (
                    "net/minecraft/server/players/PlayerList",
                    "getPlayers",
                    host.scope_server_level(Value::Host(HostRef::new(
                        HostKind::GameSingleton,
                        "game/player-list",
                    ))),
                )
            };
            let r = |o: &str, n: &str, d: &str| MethodRef {
                owner: o.into(),
                name: n.into(),
                descriptor: d.into(),
            };
            let root = host
                .invoke_instance(&r(owner, name, "()Ljava/util/List;"), &receiver, &[])
                .unwrap();
            let sub = host
                .invoke_instance(
                    &r("java/util/List", "subList", "(II)Ljava/util/List;"),
                    &root,
                    &[Value::Int(0), Value::Int(len)],
                )
                .unwrap();
            assert_eq!(host.unknown_host_call_count(), 0);
            let wrapper = fixture
                .jar
                .invoke_method_with_args(
                    "demo.Entry",
                    "wrap",
                    "(Ljava/util/List;)Ljava/util/List;",
                    None,
                    std::slice::from_ref(&root),
                    &mut host,
                )
                .unwrap();
            for phase in 0..3 {
                if phase == 1 {
                    host.begin_server_stopped(None);
                }
                if phase == 2 {
                    host.end_server();
                }
                for list in [&root, &sub, &wrapper] {
                    for &op in ops {
                        if matches!(op, "directBulk" | "javaBulk") {
                            bulk_destinations(
                                &fixture.jar,
                                &mut host,
                                list,
                                len,
                                phase,
                                op == "javaBulk",
                            );
                            continue;
                        }
                        if op == "matching" && (len == 0 || phase != 0) {
                            continue;
                        }
                        if op == "wrapperIdentity" && list == &wrapper {
                            continue;
                        }
                        let key = match op {
                            "queue" => {
                                "java/util/concurrent/ArrayBlockingQueue#<init>(IZLjava/util/Collection;)V"
                            }
                            "singletonRemove" | "copiesRemove" => {
                                "java/util/List#removeAll(Ljava/util/Collection;)Z"
                            }
                            "singletonRetain" | "copiesRetain" => {
                                "java/util/List#retainAll(Ljava/util/Collection;)Z"
                            }
                            "copyOf" => {
                                "java/util/List#copyOf(Ljava/util/Collection;)Ljava/util/List;"
                            }
                            "contains" => {
                                "java/util/ArrayList#containsAll(Ljava/util/Collection;)Z"
                            }
                            "remove" => "java/util/ArrayList#removeAll(Ljava/util/Collection;)Z",
                            "retain" => "java/util/ArrayList#retainAll(Ljava/util/Collection;)Z",
                            "ordinary" => "java/util/ArrayList#equals(Ljava/lang/Object;)Z",
                            "reverse" => "java/util/List#equals(Ljava/lang/Object;)Z",
                            _ => "",
                        };
                        let named = |host: &StdHost| {
                            host.unknown_host_calls()
                                .into_iter()
                                .find(|(k, _)| k == key)
                                .map_or(0, |(_, n)| n)
                        };
                        let prior = named(&host);
                        let before = host.unknown_host_call_count();
                        let result = fixture.jar.invoke_method_with_args(
                            "demo.Entry",
                            op,
                            "(Ljava/util/List;)I",
                            None,
                            std::slice::from_ref(list),
                            &mut host,
                        );
                        let delta = host.unknown_host_call_count() - before;
                        let observed =
                            format!("{op} local={local} len={len} phase={phase} result={result:?}");
                        if matches!(
                            op,
                            "store" | "wrapperIdentity" | "unused" | "emptyCopies" | "matching"
                        ) {
                            assert_eq!(delta, 0, "{observed}");
                            assert_eq!(result.unwrap(), Value::Int(1), "{observed}");
                        } else if phase != 0 || matches!(op, "ordinary" | "reverse" | "queue") {
                            assert_eq!(delta, 1, "{observed}");
                            if op == "queue" {
                                assert!(
                                    matches!(&result,Err(horizon_native_java::NativeError::UnknownValueUsed{call}) if format!("{}#{}{}",call.owner,call.name,call.descriptor)==key),
                                    "{observed}"
                                );
                            }
                            assert!(
                                !matches!(
                                    result,
                                    Err(horizon_native_java::NativeError::Metadata(_))
                                ),
                                "{observed}"
                            );
                            assert_eq!(
                                named(&host),
                                prior + 1,
                                "{observed} expected {key}, got {:?}",
                                host.unknown_host_calls()
                            );
                        } else {
                            assert_eq!(delta, 0, "{observed}");
                            let expected = match op {
                                "copyOf" => len,
                                "contains" => 1 - len,
                                "retain" | "singletonRetain" | "copiesRetain" => 1,
                                _ => 0,
                            };
                            assert_eq!(result.unwrap(), Value::Int(expected), "{observed}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn ma3_list_equality_in_both_orders_counts() {
    operand_cases(&["ordinary", "reverse"]);
}
#[test]
fn ma3_static_copy_counts_retired_sources() {
    operand_cases(&["copyOf"]);
}
#[test]
fn ma3_bulk_operations_count_retired_sources() {
    operand_cases(&["contains", "remove", "retain"]);
}
#[test]
fn ma3_storing_a_view_preserves_identity() {
    operand_cases(&["store", "unused"]);
}
#[test]
fn ma3_unmodifiable_list_has_its_own_identity() {
    operand_cases(&["wrapperIdentity"]);
}

#[test]
fn ma3_queue_constructor_cannot_drop_a_player_source() {
    operand_cases(&["queue"]);
}
#[test]
fn ma3_singleton_batch_checks_nonempty_sources() {
    operand_cases(&["singletonRemove", "singletonRetain"]);
}
#[test]
fn ma3_copies_batch_checks_only_nonempty_destinations() {
    operand_cases(&["emptyCopies", "copiesRemove", "copiesRetain"]);
}
#[test]
fn ma3_live_matching_bulk_calls_leave_the_right_contents() {
    operand_cases(&["matching"]);
}

#[test]
fn ma3_failed_open_list_presence_is_unknown_at_the_producer() {
    use horizon_native_java::{Host, MethodRef, NativeError};
    let fixture = Fixture::build("failed-alias");
    let mut host = StdHost::new();
    let getter = MethodRef {
        owner: "net/minecraft/server/MinecraftServer".into(),
        name: "getPlayerList".into(),
        descriptor: "()Lnet/minecraft/server/players/PlayerList;".into(),
    };
    for failed in [false, true] {
        if failed {
            host.begin_failed_server_stopped();
        } else {
            host.start_server_views();
        }
        host.set_game_event_firing(Some(EventFiring::new(
            if failed {
                GameEvent::ServerStopped
            } else {
                GameEvent::ServerStopping
            },
            EventFacade::default().into(),
            EventContext::default(),
        )));
        let server = host.scope_server_level(Value::Host(HostRef::new(
            HostKind::GameSingleton,
            "game/server",
        )));
        let result = fixture.jar.invoke_method_with_args(
            "demo.Entry",
            "countPlayers",
            "(Lnet/minecraft/server/MinecraftServer;)I",
            None,
            &[server],
            &mut host,
        );
        if failed {
            assert!(
                matches!(&result,Err(NativeError::UnknownValueUsed{call}) if call==&getter),
                "unknown player-list use: {result:?}"
            );
        } else {
            assert_eq!(result.unwrap(), Value::Int(0));
        }
        assert_eq!(host.unknown_host_call_count(), usize::from(failed));
        assert_eq!(
            host.counted_unknown_method_calls(&getter),
            usize::from(failed)
        );
        host.end_server();
    }
}

#[test]
fn ma3_direct_inherited_collection_operations_consult_only_required_sources() {
    operand_cases(&["directBulk"]);
}
#[test]
fn ma3_interpreted_inherited_collection_operations_consult_only_required_sources() {
    operand_cases(&["javaBulk"]);
}

fn bulk_destinations(
    jar: &NativeJar,
    h: &mut StdHost,
    p: &Value,
    len: i32,
    phase: i32,
    java: bool,
) {
    use horizon_native_java::{Host, MethodRef, NativeError};
    let make = |h: &mut StdHost, owner: &str, name: &str, d: &str, args: &[Value]| {
        h.invoke(
            &MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: d.into(),
            },
            args,
        )
        .unwrap()
    };
    let collections = "java/util/Collections";
    let x = Value::Ref(Some("x".into()));
    let empty = make(h, collections, "emptyList", "()Ljava/util/List;", &[]);
    let wrapper = make(
        h,
        collections,
        "unmodifiableList",
        "(Ljava/util/List;)Ljava/util/List;",
        std::slice::from_ref(&empty),
    );
    let copies = |h: &mut StdHost, n| {
        make(
            h,
            collections,
            "nCopies",
            "(ILjava/lang/Object;)Ljava/util/List;",
            &[Value::Int(n), x.clone()],
        )
    };
    let sub = |h: &mut StdHost, list: &Value| {
        h.invoke_instance(
            &MethodRef {
                owner: "java/util/List".into(),
                name: "subList".into(),
                descriptor: "(II)Ljava/util/List;".into(),
            },
            list,
            &[Value::Int(0), Value::Int(0)],
        )
        .unwrap()
    };
    let singleton = make(
        h,
        collections,
        "singletonList",
        "(Ljava/lang/Object;)Ljava/util/List;",
        std::slice::from_ref(&x),
    );
    let guava = "com/google/common/collect/ImmutableList";
    let guava_empty = make(
        h,
        guava,
        "of",
        "()Lcom/google/common/collect/ImmutableList;",
        &[],
    );
    let guava_one = make(
        h,
        guava,
        "of",
        "(Ljava/lang/Object;)Lcom/google/common/collect/ImmutableList;",
        std::slice::from_ref(&x),
    );
    let guava_range = sub(h, &guava_one);
    assert_eq!(
        guava_range, guava_empty,
        "empty Guava range lost its factory identity"
    );
    let lists = Guava { jar, java };
    let full = lists.range(h, &guava_one, 0, 1);
    let nested = lists.range(h, &full, 0, 0);
    let root = Guava::of(h, &["a", "b", "c", "d"]);
    let part = lists.range(h, &root, 1, 3);
    let part_empty = lists.range(h, &part, 1, 1);
    let sync = lists.sync(h, &root);
    let wrapped = lists.range(h, &sync, 1, 3);
    let wrapped_empty = lists.range(h, &wrapped, 1, 1);
    let mut destinations = vec![
        ("guavaNested", nested),
        ("guavaPart", part),
        ("guavaPartEmpty", part_empty),
        ("guavaSync", sync),
        ("guavaWrapped", wrapped),
        ("guavaWrappedEmpty", wrapped_empty),
        ("emptyRange", sub(h, &empty)),
        ("singletonRange", sub(h, &singleton)),
        ("guava", guava_empty),
        ("guavaOne", guava_one),
        ("guavaRange", guava_range),
        ("emptyList", empty),
        (
            "singletonList",
            make(
                h,
                collections,
                "singletonList",
                "(Ljava/lang/Object;)Ljava/util/List;",
                std::slice::from_ref(&x),
            ),
        ),
        ("zero", copies(h, 0)),
        ("large", copies(h, 1_000_001)),
        (
            "emptySet",
            make(h, collections, "emptySet", "()Ljava/util/Set;", &[]),
        ),
        (
            "singletonSet",
            make(
                h,
                collections,
                "singleton",
                "(Ljava/lang/Object;)Ljava/util/Set;",
                std::slice::from_ref(&x),
            ),
        ),
        (
            "of",
            make(h, "java/util/List", "of", "()Ljava/util/List;", &[]),
        ),
        ("wrapper", wrapper),
    ];
    if phase == 0 && len == 1 {
        let player = h
            .invoke_instance(
                &MethodRef {
                    owner: "java/util/List".into(),
                    name: "get".into(),
                    descriptor: "(I)Ljava/lang/Object;".into(),
                },
                p,
                &[Value::Int(0)],
            )
            .unwrap();
        destinations.push((
            "matchingList",
            make(
                h,
                collections,
                "singletonList",
                "(Ljava/lang/Object;)Ljava/util/List;",
                std::slice::from_ref(&player),
            ),
        ));
        destinations.push((
            "matchingSet",
            make(
                h,
                collections,
                "singleton",
                "(Ljava/lang/Object;)Ljava/util/Set;",
                &[player],
            ),
        ));
    }
    for (kind, dst) in destinations {
        let set = kind.ends_with("Set");
        let ty = if set { "Set" } else { "List" };
        let always_throws = matches!(kind, "of" | "wrapper") || kind.starts_with("guava");
        for op in ["addAll", "addAt", "removeAll", "retainAll"] {
            if set && op == "addAt" {
                continue;
            }
            let adding = op.starts_with("add");
            let empty = matches!(
                kind,
                "emptyList" | "zero" | "emptySet" | "emptyRange" | "singletonRange"
            );
            let reads =
                !always_throws && (adding || !empty || (kind == "emptySet" && op == "removeAll"));
            let throws = always_throws
                || (adding && len != 0)
                || (!adding && !empty && (op == "removeAll") == kind.starts_with("matching"));
            let r = MethodRef {
                owner: format!("java/util/{ty}"),
                name: if adding { "addAll" } else { op }.into(),
                descriptor: if op == "addAt" {
                    "(ILjava/util/Collection;)Z"
                } else {
                    "(Ljava/util/Collection;)Z"
                }
                .into(),
            };
            let before = (
                h.unknown_host_call_count(),
                h.counted_unknown_method_calls(&r),
            );
            let result = if java {
                jar.invoke_method_with_args(
                    "demo.Entry",
                    &format!("{ty}{op}"),
                    &format!("(Ljava/util/{ty};Ljava/util/Collection;)Z"),
                    None,
                    &[dst.clone(), p.clone()],
                    h,
                )
            } else if op == "addAt" {
                h.invoke_instance(&r, &dst, &[Value::Int(0), p.clone()])
            } else {
                h.invoke_instance(&r, &dst, std::slice::from_ref(p))
            };
            let delta = (
                h.unknown_host_call_count() - before.0,
                h.counted_unknown_method_calls(&r) - before.1,
            );
            let expected = usize::from(phase != 0 && reads);
            let label = format!("{kind}.{op} java={java} phase={phase} len={len}: {result:?}");
            assert_eq!(delta, (expected, expected), "{label}");
            if expected != 0 {
                assert!(matches!(result, Ok(Value::Int(0))), "{label}");
            } else if throws {
                assert!(
                    matches!(result,Err(NativeError::UncaughtException{class,..}) if class=="java/lang/UnsupportedOperationException"),
                    "{label}"
                );
            } else {
                assert!(matches!(result, Ok(Value::Int(0))), "{label}");
            }
        }
        if !set {
            let before = h.unknown_host_call_count();
            let bad = if java {
                jar.invoke_method_with_args(
                    "demo.Entry",
                    "badIndex",
                    "(Ljava/util/List;Ljava/util/Collection;)Z",
                    None,
                    &[dst.clone(), p.clone()],
                    h,
                )
            } else {
                h.invoke_instance(
                    &MethodRef {
                        owner: "java/util/List".into(),
                        name: "addAll".into(),
                        descriptor: "(ILjava/util/Collection;)Z".into(),
                    },
                    &dst,
                    &[Value::Int(-1), p.clone()],
                )
            };
            let expected = if always_throws {
                "java/lang/UnsupportedOperationException"
            } else {
                "java/lang/IndexOutOfBoundsException"
            };
            assert!(
                matches!(&bad, Err(NativeError::UncaughtException{class,..}) if class==expected),
                "invalid index {kind} java={java}: {bad:?}"
            );
            assert_eq!(h.unknown_host_call_count(), before);
        }
    }
}

fn respawn_fixture() -> (StdHost, Value, Value, Value) {
    use horizon_native_java::{Host, MethodRef, events::FacadePlayer};
    let mut host = StdHost::new();
    host.start_server_views();
    let mut player = |session, life, id| {
        let f = EventFacade {
            players: vec![FacadePlayer {
                uuid: 54,
                session,
                life,
                entity_id: Some(id),
                ..Default::default()
            }],
            ..Default::default()
        };
        host.set_game_event_firing(Some(EventFiring::new(
            GameEvent::LevelTickStart,
            f.into(),
            EventContext::default(),
        )));
        let list = host.scope_server_level(Value::Host(HostRef::new(
            HostKind::GameSingleton,
            "game/player-list",
        )));
        let p = host
            .invoke_instance(
                &MethodRef {
                    owner: "net/minecraft/server/players/PlayerList".into(),
                    name: "getPlayers".into(),
                    descriptor: "()Ljava/util/List;".into(),
                },
                &list,
                &[],
            )
            .unwrap();
        let current = host
            .invoke_instance(
                &MethodRef {
                    owner: "java/util/List".into(),
                    name: "get".into(),
                    descriptor: "(I)Ljava/lang/Object;".into(),
                },
                &p,
                &[Value::Int(0)],
            )
            .unwrap();
        (p, current)
    };
    let (_, other) = player(1, 0, 17);
    let (_, old) = player(2, 0, 21);
    let (players, new) = player(2, 1, 21);
    let (Value::Host(a), Value::Host(b)) = (&old, &new) else {
        panic!()
    };
    assert_eq!(a.same_object(b), Some(false));
    assert_eq!(host.unknown_host_call_count(), 0);
    (host, players, old, other)
}

#[test]
fn ma3_respawn_membership_uses_entity_equality_not_object_identity() {
    use horizon_native_java::{Host, MethodRef, NativeError};
    let fixture = Fixture::build("respawn-equals");
    let (mut host, players, old, other) = respawn_fixture();
    for (item, member) in [(old, true), (other, false)] {
        for n in [4097, 4096, 1_000_001, 1, 0] {
            let (factory, desc, args) = match n {
                0 => (
                    "singleton",
                    "(Ljava/lang/Object;)Ljava/util/Set;",
                    vec![item.clone()],
                ),
                1 => (
                    "singletonList",
                    "(Ljava/lang/Object;)Ljava/util/List;",
                    vec![item.clone()],
                ),
                _ => (
                    "nCopies",
                    "(ILjava/lang/Object;)Ljava/util/List;",
                    vec![Value::Int(n), item.clone()],
                ),
            };
            let dst = host
                .invoke(
                    &MethodRef {
                        owner: "java/util/Collections".into(),
                        name: factory.into(),
                        descriptor: desc.into(),
                    },
                    &args,
                )
                .unwrap();
            let ty = if n == 0 { "Set" } else { "List" };
            for java in [true, false] {
                for op in ["removeAll", "retainAll"] {
                    let answer = if java {
                        fixture.jar.invoke_method_with_args(
                            "demo.Entry",
                            &format!("{ty}{op}"),
                            &format!("(Ljava/util/{ty};Ljava/util/Collection;)Z"),
                            None,
                            &[dst.clone(), players.clone()],
                            &mut host,
                        )
                    } else {
                        host.invoke_instance(
                            &MethodRef {
                                owner: format!("java/util/{ty}"),
                                name: op.into(),
                                descriptor: "(Ljava/util/Collection;)Z".into(),
                            },
                            &dst,
                            std::slice::from_ref(&players),
                        )
                    };
                    let label = format!("respawn {n} {op} member={member} java={java}: {answer:?}");
                    if member == (op == "removeAll") {
                        assert!(
                            matches!(&answer,Err(NativeError::UncaughtException{class,..}) if class=="java/lang/UnsupportedOperationException"),
                            "{label}"
                        );
                    } else {
                        assert!(matches!(answer, Ok(Value::Int(0))), "{label}");
                    }
                    assert_eq!(host.unknown_host_call_count(), 0, "{label}");
                }
            }
        }
    }
}

#[test]
fn ma3_compressed_copies_run_jar_equals_in_order() {
    let fixture = Fixture::build("compressed-callback");
    let (mut host, p, _, _) = respawn_fixture();
    for (op, calls) in [("callback", 3), ("retainCallback", 3), ("sliced", 1)] {
        let answer = fixture.jar.invoke_method_with_args(
            "demo.Entry",
            op,
            "(Ljava/util/List;)I",
            None,
            std::slice::from_ref(&p),
            &mut host,
        );
        assert!(
            matches!(answer,Ok(Value::Int(n)) if n==calls),
            "compressed {op}: {answer:?}"
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }
}

#[test]
fn ma3_unverified_player_session_counts_at_the_bulk_call() {
    use horizon_native_java::{Host, MethodRef};
    let (mut host, players, _, _) = respawn_fixture();
    let unlisted = Value::Host(HostRef::new(
        HostKind::GameEntity,
        format!("game/player/{:032x}", 54),
    ));
    let dst = host
        .invoke(
            &MethodRef {
                owner: "java/util/Collections".into(),
                name: "nCopies".into(),
                descriptor: "(ILjava/lang/Object;)Ljava/util/List;".into(),
            },
            &[Value::Int(4097), unlisted],
        )
        .unwrap();
    for op in ["removeAll", "retainAll"] {
        let r = MethodRef {
            owner: "java/util/List".into(),
            name: op.into(),
            descriptor: "(Ljava/util/Collection;)Z".into(),
        };
        let before = host.unknown_host_call_count();
        let answer = host
            .invoke_instance(&r, &dst, std::slice::from_ref(&players))
            .unwrap();
        assert_eq!(answer, Value::Int(0));
        assert_eq!(
            host.counted_unknown_method_calls(&r),
            1,
            "unverified session {op}"
        );
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }
}

struct Guava<'a> {
    jar: &'a NativeJar,
    java: bool,
}

impl Guava<'_> {
    fn of(h: &mut StdHost, strings: &[&str]) -> Value {
        use horizon_native_java::{Host, MethodRef};
        let args = strings
            .iter()
            .map(|x| Value::Ref(Some((*x).into())))
            .collect::<Vec<_>>();
        h.invoke(
            &MethodRef {
                owner: "com/google/common/collect/ImmutableList".into(),
                name: "of".into(),
                descriptor: format!(
                    "({})Lcom/google/common/collect/ImmutableList;",
                    "Ljava/lang/Object;".repeat(args.len())
                ),
            },
            &args,
        )
        .unwrap()
    }

    fn range(&self, h: &mut StdHost, list: &Value, from: i32, to: i32) -> Value {
        self.try_range(h, list, from, to).unwrap()
    }

    fn try_range(
        &self,
        h: &mut StdHost,
        list: &Value,
        from: i32,
        to: i32,
    ) -> Result<Value, horizon_native_java::NativeError> {
        use horizon_native_java::{Host, MethodRef};
        let args = [Value::Int(from), Value::Int(to)];
        if self.java {
            self.jar.invoke_method_with_args(
                "demo.Entry",
                "range",
                "(Ljava/util/List;II)Ljava/util/List;",
                None,
                &[list.clone(), args[0].clone(), args[1].clone()],
                h,
            )
        } else {
            h.invoke_instance(
                &MethodRef {
                    owner: "java/util/List".into(),
                    name: "subList".into(),
                    descriptor: "(II)Ljava/util/List;".into(),
                },
                list,
                &args,
            )
        }
    }

    fn sync(&self, h: &mut StdHost, list: &Value) -> Value {
        use horizon_native_java::{Host, MethodRef};
        let descriptor = "(Ljava/util/List;)Ljava/util/List;";
        let args = std::slice::from_ref(list);
        if self.java {
            self.jar
                .invoke_method_with_args("demo.Entry", "sync", descriptor, None, args, h)
                .unwrap()
        } else {
            h.invoke(
                &MethodRef {
                    owner: "java/util/Collections".into(),
                    name: "synchronizedList".into(),
                    descriptor: descriptor.into(),
                },
                args,
            )
            .unwrap()
        }
    }

    fn class(&self, h: &mut StdHost, value: &Value) -> String {
        use horizon_native_java::{Host, MethodRef};
        let class = if self.java {
            self.jar
                .invoke_method_with_args(
                    "demo.Entry",
                    "typeOf",
                    "(Ljava/lang/Object;)Ljava/lang/Class;",
                    None,
                    std::slice::from_ref(value),
                    h,
                )
                .unwrap()
        } else {
            h.invoke_instance(
                &MethodRef {
                    owner: "java/lang/Object".into(),
                    name: "getClass".into(),
                    descriptor: "()Ljava/lang/Class;".into(),
                },
                value,
                &[],
            )
            .unwrap()
        };
        let Value::Host(c) = class else {
            panic!("missing class {class:?}")
        };
        assert_eq!(c.kind(), HostKind::Class);
        c.key().to_owned()
    }
}

fn same_list(left: &Value, right: &Value) -> bool {
    let (Value::Host(a), Value::Host(b)) = (left, right) else {
        panic!("expected two list handles")
    };
    a.same_object(b).expect("list identity")
}

fn check_guava_views(java: bool) {
    use horizon_native_java::{Host, MethodRef, NativeError};
    let fixture = Fixture::build(if java { "guava-java" } else { "guava-direct" });
    let g = Guava {
        jar: &fixture.jar,
        java,
    };
    let mut h = StdHost::new();
    let empty = Guava::of(&mut h, &[]);
    let one = Guava::of(&mut h, &["x"]);
    let regular = "com/google/common/collect/RegularImmutableList";
    let singleton = "com/google/common/collect/SingletonImmutableList";
    let slice = "com/google/common/collect/ImmutableList$SubList";
    let wrapper = "java/util/Collections$SynchronizedRandomAccessList";
    assert_eq!(g.class(&mut h, &empty), regular);
    let sync = g.sync(&mut h, &one);
    let part = g.range(&mut h, &sync, 0, 0);
    let aliased = same_list(&part, &empty);
    let after = g.class(&mut h, &empty);
    assert_eq!(
        (aliased, after.as_str()),
        (false, regular),
        "synchronized empty java={java}"
    );
    assert_eq!(g.class(&mut h, &part), wrapper);
    let second = g.range(&mut h, &part, 0, 0);
    assert!(!same_list(&second, &part) && !same_list(&second, &empty));
    assert_eq!(g.class(&mut h, &second), wrapper);
    let full = g.range(&mut h, &sync, 0, 1);
    assert!(!same_list(&full, &sync) && !same_list(&full, &one));
    assert_eq!(g.class(&mut h, &full), wrapper);
    assert_eq!(g.class(&mut h, &one), singleton);
    assert!(
        same_list(&one, &g.range(&mut h, &one, 0, 1)),
        "full singleton"
    );
    let root = Guava::of(&mut h, &["a", "b", "c", "d"]);
    assert!(
        same_list(&root, &g.range(&mut h, &root, 0, 4)),
        "full regular"
    );
    let middle = g.range(&mut h, &root, 1, 3);
    let again = g.range(&mut h, &middle, 0, 2);
    assert!(
        !same_list(&middle, &again),
        "full partial slice re-delegates to root"
    );
    let actual = h
        .invoke_instance(
            &MethodRef {
                owner: "java/lang/Object".into(),
                name: "getClass".into(),
                descriptor: "()Ljava/lang/Class;".into(),
            },
            &middle,
            &[],
        )
        .unwrap();
    for (name, expected) in [
        ("getSimpleName", "SubList"),
        (
            "getCanonicalName",
            "com.google.common.collect.ImmutableList.SubList",
        ),
    ] {
        let answer = h
            .invoke_instance(
                &MethodRef {
                    owner: "java/lang/Class".into(),
                    name: name.into(),
                    descriptor: "()Ljava/lang/String;".into(),
                },
                &actual,
                &[],
            )
            .unwrap();
        assert_eq!(
            answer,
            Value::Ref(Some(expected.into())),
            "Guava member {name}"
        );
    }
    let one_b = g.range(&mut h, &again, 0, 1);
    assert_eq!(g.class(&mut h, &one_b), singleton);
    for v in [&middle, &again] {
        assert_eq!(g.class(&mut h, v), slice);
        let at = MethodRef {
            owner: "java/util/List".into(),
            name: "get".into(),
            descriptor: "(I)Ljava/lang/Object;".into(),
        };
        assert_eq!(
            h.invoke_instance(&at, v, &[Value::Int(1)]).unwrap(),
            Value::Ref(Some("c".into()))
        );
        assert!(
            same_list(&empty, &g.range(&mut h, v, 1, 1)),
            "shared partial empty"
        );
    }
    let nested = g.range(&mut h, &one_b, 1, 1);
    assert!(same_list(&empty, &nested));
    assert!(same_list(&empty, &Guava::of(&mut h, &[])));
    assert_eq!(g.class(&mut h, &empty), regular);
    let Value::Host(original) = &empty else {
        panic!()
    };
    let text = Value::Ref(Some(original.key().to_owned()));
    assert_eq!(g.class(&mut h, &text), "java/lang/String");
    for (from, to, message) in [
        (-1, 1, "start index (-1) must not be negative"),
        (0, 3, "end index (3) must not be greater than size (2)"),
        (3, 1, "start index (3) must not be greater than size (2)"),
        (0, -1, "end index (-1) must not be negative"),
        (2, 1, "end index (1) must not be less than start index (2)"),
    ] {
        let result = g.try_range(&mut h, &middle, from, to);
        assert!(
            matches!(&result,Err(NativeError::UncaughtException{class,message:Some(m),..}) if class=="java/lang/IndexOutOfBoundsException" && m==message),
            "Guava range {from}..{to}: {result:?}"
        );
    }
    // Ordinary (non-player) operands, including an invalid insertion index.
    for dst in [&nested, &part, &middle, &full] {
        let result = if java {
            fixture.jar.invoke_method_with_args(
                "demo.Entry",
                "badIndex",
                "(Ljava/util/List;Ljava/util/Collection;)Z",
                None,
                &[dst.clone(), one.clone()],
                &mut h,
            )
        } else {
            h.invoke_instance(
                &MethodRef {
                    owner: "java/util/List".into(),
                    name: "addAll".into(),
                    descriptor: "(ILjava/util/Collection;)Z".into(),
                },
                dst,
                &[Value::Int(-1), one.clone()],
            )
        };
        assert!(
            matches!(&result,Err(NativeError::UncaughtException{class,..}) if class=="java/lang/UnsupportedOperationException"),
            "ordinary index precedence {result:?}"
        );
    }
    assert_eq!(h.unknown_host_call_count(), 0);
}

#[test]
fn ma3_guava_direct_ranges_preserve_the_shared_list() {
    check_guava_views(false);
}

#[test]
fn ma3_guava_interpreted_ranges_preserve_the_shared_list() {
    check_guava_views(true);
}

fn assert_unsupported(answer: &Result<Value, horizon_native_java::NativeError>, what: &str) {
    assert!(
        matches!(answer, Err(horizon_native_java::NativeError::UncaughtException{class,..}) if class=="java/lang/UnsupportedOperationException"),
        "{what}: {answer:?}"
    );
}

#[test]
fn ma3_reverse_preserves_guava_roots_and_slices() {
    use horizon_native_java::Host;
    let f = Fixture::build("reverse-guava");
    let g = Guava {
        jar: &f.jar,
        java: true,
    };
    let mut failures = vec![];
    for sync in [false, true] {
        for (input, from, to) in [
            (&["a", "b"][..], 0, 2),
            (&["before", "a", "b", "after"][..], 1, 3),
            (&["a"][..], 0, 1),
            (&[][..], 0, 0),
        ] {
            let mut h = StdHost::new();
            let root = Guava::of(&mut h, input);
            let before = h.mutable_collection_values(&root).unwrap();
            let answer = f.jar.invoke_method_with_args(
                "demo.Entry",
                "reverseRange",
                "(Ljava/util/List;ZII)V",
                None,
                &[
                    root.clone(),
                    Value::Int(sync as i32),
                    Value::Int(from),
                    Value::Int(to),
                ],
                &mut h,
            );
            let after = h.mutable_collection_values(&root).unwrap();
            let expected = if to - from < 2 {
                matches!(answer, Ok(Value::Void))
            } else {
                matches!(&answer,Err(horizon_native_java::NativeError::UncaughtException{class,..}) if class=="java/lang/UnsupportedOperationException")
            };
            if !expected || before != after || h.unknown_host_call_count() != 0 {
                failures.push(format!(
                    "sync={sync} {input:?} {answer:?} root={after:?} counts={}",
                    h.unknown_host_call_count()
                ));
            }
            if input.len() == 4 {
                let parent = if sync {
                    g.sync(&mut h, &root)
                } else {
                    root.clone()
                };
                let part = g.range(&mut h, &parent, from, to);
                let orig = h.mutable_collection_values(&part).unwrap();
                let flipped = f.jar.invoke_method_with_args(
                    "demo.Entry",
                    "flip",
                    "(Ljava/util/List;)V",
                    None,
                    std::slice::from_ref(&part),
                    &mut h,
                );
                let now = h.mutable_collection_values(&part).unwrap();
                if orig != now {
                    failures.push(format!("slice changed sync={sync} {now:?}"));
                } else {
                    assert_unsupported(&flipped, "held reverse");
                }
                assert_eq!(h.mutable_collection_values(&root).unwrap(), before);
                assert_eq!(h.unknown_host_call_count(), 0);
            }
        }
    }
    assert!(failures.is_empty(), "reverse Guava: {failures:?}");
}

#[test]
fn ma3_guava_sort_refuses_before_comparison() {
    use horizon_native_java::Host;
    let f = Fixture::build("guava-sort");
    let g = Guava {
        jar: &f.jar,
        java: true,
    };
    for sync in [false, true] {
        for input in [&["b", "a"][..], &["x"][..], &[][..]] {
            let mut h = StdHost::new();
            let root = Guava::of(&mut h, input);
            let parent = if sync {
                g.sync(&mut h, &root)
            } else {
                root.clone()
            };
            let full = g.range(&mut h, &parent, 0, input.len() as i32);
            let before = h.mutable_collection_values(&root).unwrap();
            for op in ["compare", "natural"] {
                let result = f.jar.invoke_method_with_args(
                    "demo.Entry",
                    op,
                    "(Ljava/util/List;)V",
                    None,
                    std::slice::from_ref(&full),
                    &mut h,
                );
                assert_eq!(
                    h.mutable_collection_values(&root).unwrap(),
                    before,
                    "sort root sync={sync}"
                );
                assert_unsupported(&result, &format!("sort {op} sync={sync}"));
                assert_eq!(h.unknown_host_call_count(), 0);
            }
        }
    }
}

#[test]
fn ma3_guava_write_and_mutable_controls() {
    use horizon_native_java::{Host, MethodRef, NativeError};
    let f = Fixture::build("guava-writes");
    let g = Guava {
        jar: &f.jar,
        java: true,
    };
    for sync in [false, true] {
        let mut h = StdHost::new();
        let root = Guava::of(&mut h, &["a", "b"]);
        let parent = if sync {
            g.sync(&mut h, &root)
        } else {
            root.clone()
        };
        let full = g.range(&mut h, &parent, 0, 2);
        let before = h.mutable_collection_values(&root).unwrap();
        let result = h.invoke_instance(
            &MethodRef {
                owner: "java/util/List".into(),
                name: "set".into(),
                descriptor: "(ILjava/lang/Object;)Ljava/lang/Object;".into(),
            },
            &full,
            &[Value::Int(0), Value::Ref(Some("modified".into()))],
        );
        assert_unsupported(&result, "direct set");
        assert_eq!(h.mutable_collection_values(&root).unwrap(), before);
        for op in ["write", "replace", "removeIf"] {
            let result = f.jar.invoke_method_with_args(
                "demo.Entry",
                op,
                "(Ljava/util/List;)V",
                None,
                std::slice::from_ref(&full),
                &mut h,
            );
            assert_eq!(
                h.mutable_collection_values(&root).unwrap(),
                before,
                "{op} root sync={sync}"
            );
            assert_unsupported(&result, op);
        }
        let mutable = f
            .jar
            .invoke_method_with_args(
                "demo.Entry",
                "mutable",
                "(Z)Ljava/util/List;",
                None,
                &[Value::Int(sync as i32)],
                &mut h,
            )
            .unwrap();
        let sorted = f.jar.invoke_method_with_args(
            "demo.Entry",
            "compare",
            "(Ljava/util/List;)V",
            None,
            std::slice::from_ref(&mutable),
            &mut h,
        );
        assert!(
            matches!(&sorted,Err(NativeError::UncaughtException{class,..}) if class=="java/lang/IllegalStateException"),
            "mutable comparator {sorted:?}"
        );
        assert_eq!(
            h.mutable_collection_values(&mutable).unwrap(),
            [Value::Ref(Some("b".into())), Value::Ref(Some("a".into()))]
        );
        assert_eq!(h.unknown_host_call_count(), 0);
        // The static utility lives in the interpreter. A direct host
        // invocation must at least count and leave the root alone.
        let reverse = MethodRef {
            owner: "java/util/Collections".into(),
            name: "reverse".into(),
            descriptor: "(Ljava/util/List;)V".into(),
        };
        let answer = h.invoke(&reverse, std::slice::from_ref(&full));
        assert_eq!(answer.unwrap(), Value::Void);
        assert_eq!(h.counted_unknown_method_calls(&reverse), 1);
        assert_eq!(h.unknown_host_call_count(), 1);
        assert_eq!(h.mutable_collection_values(&root).unwrap(), before);
    }
}

fn key_calls(java: bool) {
    use horizon_native_java::{Host, MethodRef};
    let f = Fixture::build(if java { "key-java" } else { "key-host" });
    let g = Guava { jar: &f.jar, java };
    let mut h = StdHost::new();
    let root = Guava::of(&mut h, &["a", "b"]);
    let view = g.sync(&mut h, &root);
    let part = g.range(&mut h, &view, 0, 2);
    let check_wrapper = |h: &StdHost, wrapper: &Value, source: &Value, kind: &str| {
        let Value::Host(obj) = wrapper else {
            panic!("expected typed {kind} wrapper")
        };
        let (Some(Value::Host(actual)), Value::Host(original)) =
            (h.synchronized_wrapped(wrapper), source)
        else {
            panic!("typed {kind} forwarding missing")
        };
        assert_eq!(
            actual.same_object(original),
            Some(true),
            "typed {kind} forwarding"
        );
        let text = Value::Ref(Some(obj.key().to_owned()));
        assert_eq!(h.synchronized_wrapped(&text), None, "{kind} key text");
    };
    check_wrapper(&h, &view, &root, "List");
    check_wrapper(&h, &part, &root, "List range");
    let mut checks = vec![(part, "List", 2), (view, "List", 2), (root, "List", 2)];
    for (kind, name, arity) in [("Map", "singletonMap", 2), ("Set", "singleton", 1)] {
        let v = h
            .invoke(
                &MethodRef {
                    owner: "java/util/Collections".into(),
                    name: name.into(),
                    descriptor: format!(
                        "({})Ljava/util/{kind};",
                        "Ljava/lang/Object;".repeat(arity)
                    ),
                },
                &vec![Value::Ref(Some("x".into())); arity],
            )
            .unwrap();
        let sync = h
            .invoke(
                &MethodRef {
                    owner: "java/util/Collections".into(),
                    name: format!("synchronized{kind}"),
                    descriptor: format!("(Ljava/util/{kind};)Ljava/util/{kind};"),
                },
                std::slice::from_ref(&v),
            )
            .unwrap();
        check_wrapper(&h, &sync, &v, kind);
        checks.push((sync, kind, 1));
    }
    let mut failures = vec![];
    for (handle, kind, size) in checks {
        let Value::Host(obj) = &handle else {
            panic!("expected typed view")
        };
        let key = obj.key();
        let text = Value::Ref(Some(key.into()));
        let prefix = Value::Ref(Some(key.split_once('#').unwrap().0.into()));
        for (name, method, sig, tail, want) in [
            (
                "length",
                "keyLength",
                "",
                vec![],
                key.encode_utf16().count() as i32,
            ),
            (
                "startsWith",
                "keyPrefix",
                "Ljava/lang/String;",
                vec![prefix],
                1,
            ),
        ] {
            let result = if java {
                let mut args = vec![text.clone()];
                args.extend(tail);
                f.jar.invoke_method_with_args(
                    "demo.Entry",
                    method,
                    &format!(
                        "(Ljava/lang/String;{sig}){}",
                        if name == "length" { "I" } else { "Z" }
                    ),
                    None,
                    &args,
                    &mut h,
                )
            } else {
                h.invoke_instance(
                    &MethodRef {
                        owner: "java/lang/String".into(),
                        name: name.into(),
                        descriptor: format!("({sig}){}", if name == "length" { "I" } else { "Z" }),
                    },
                    &text,
                    &tail,
                )
            };
            if !matches!(&result,Ok(Value::Int(n)) if *n==want) {
                failures.push(format!("{key} {name} expected {want}, got {result:?}"));
            }
        }
        let actual = h
            .invoke_instance(
                &MethodRef {
                    owner: format!("java/util/{kind}"),
                    name: "size".into(),
                    descriptor: "()I".into(),
                },
                &handle,
                &[],
            )
            .unwrap();
        assert_eq!(actual, Value::Int(size), "typed {kind}");
    }
    assert!(failures.is_empty(), "key text java={java}: {failures:?}");
    assert_eq!(h.unknown_host_call_count(), 0);
}
#[test]
fn ma3_synchronized_key_direct_string() {
    key_calls(false);
}
#[test]
fn ma3_synchronized_key_interpreted_string() {
    key_calls(true);
}

#[test]
fn shared_entry_replaces_one_player_without_reusing_the_cursor() {
    use horizon_native_java::Host as _;
    use horizon_native_java::events::{FacadeLevel, FacadePlayer};
    let fixture = Fixture::build("player-swap");
    let jar = &fixture.jar;
    let mut host = StdHost::new();
    let entry = jar.discover_entrypoint("main").unwrap();
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let listeners = host.game_listeners(jar, true);
    let event = GameEvent::LevelTickEnd;
    let listener = listeners
        .listeners
        .iter()
        .find(|l| l.event == event)
        .unwrap();
    let id = "minecraft:overworld";
    host.start_server_views();
    host.set_server_levels(Some(&ServerLevels {
        epoch: 7,
        ordered: vec![(id.into(), 0)],
    }));
    host.set_strict_unknown_host_calls(true);
    for (index, uuid) in [1u128, 2, 2].into_iter().enumerate() {
        let facade = EventFacade {
            levels: vec![FacadeLevel {
                id: id.into(),
                ..Default::default()
            }],
            players: vec![FacadePlayer {
                uuid,
                session: 1,
                life: 1,
                entity_id: Some(100 + uuid as i32),
                level: Some(id.into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut firing = EventFiring::new(
            event,
            facade.into(),
            EventContext {
                level: Some(id.into()),
                ..Default::default()
            },
        );
        let result = jar.run_game_listener(
            listener,
            &mut firing,
            &mut host,
            &ExecutionBudget::UNBOUNDED,
        );
        if index < 2 {
            assert!(result.unwrap().ran);
            assert_eq!(
                host.persistent_class_state().0["demo/Entry#observedI"],
                Value::Int(100 + uuid as i32)
            );
            assert_eq!(host.unknown_host_call_count(), 0);
        } else {
            assert!(result.is_err(), "{result:?}");
            let calls = host.unknown_host_calls();
            assert_eq!(host.unknown_host_call_count(), 1, "{calls:?}");
            assert!(
                calls[0].0.contains("Iterator") && calls[0].0.contains("next"),
                "{calls:?}"
            );
        }
    }
}

#[test]
fn missed_stop_counts_only_the_missing_clock_and_the_old_handle() {
    use GameEvent::{LevelTickStart, ServerStarted};
    use horizon_native_java::{Host, events::FacadeLevel};
    let fixture = Fixture::build("missed-stop-clock");
    let jar = &fixture.jar;
    let mut host = StdHost::new();
    let entry = jar.discover_entrypoint("main").unwrap();
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let listeners = host.game_listeners(jar, true);
    let id = "minecraft:the_end";
    let start = |host: &mut StdHost, epoch| {
        host.start_server_views();
        host.set_server_levels(Some(&ServerLevels {
            epoch,
            ordered: vec![(id.into(), 0)],
        }));
    };
    let fire = |host: &mut StdHost, event, clock: Option<i64>| {
        let mut facade = EventFacade::default();
        if let Some(game_time) = clock {
            facade.levels.push(FacadeLevel {
                id: id.into(),
                game_time,
                ..Default::default()
            });
        }
        let mut firing = EventFiring::new(
            event,
            facade.into(),
            EventContext {
                level: (event == LevelTickStart).then(|| id.to_owned()),
                ..Default::default()
            },
        );
        let listener = listeners
            .listeners
            .iter()
            .find(|l| l.event == event)
            .unwrap();
        let run = jar
            .run_game_listener(listener, &mut firing, host, &ExecutionBudget::UNBOUNDED)
            .unwrap();
        assert!(run.ran);
        firing
    };
    start(&mut host, 17);
    fire(&mut host, LevelTickStart, Some(101));
    let fields = host.persistent_class_state().0;
    assert_eq!(fields["demo/Entry#liveClockJ"], Value::Long(101));
    let old = fields["demo/Entry#previousLnet/minecraft/server/level/ServerLevel;"].clone();
    assert_eq!(host.unknown_host_call_count(), 0);
    // No retirement between starts. Only the ordered map crosses before B's tick.
    start(&mut host, 18);
    fire(&mut host, ServerStarted, None);
    assert_ne!(
        host.persistent_class_state()
            .0
            .get("demo/Entry#missingClockJ"),
        Some(&Value::Long(101))
    );
    assert_eq!(host.unknown_host_call_count(), 1);
    assert!(host.unknown_host_calls()[0].0.contains("getGameTime"));
    let current = fire(&mut host, LevelTickStart, Some(902));
    assert_eq!(
        host.persistent_class_state().0["demo/Entry#liveClockJ"],
        Value::Long(902)
    );
    assert_eq!(host.unknown_host_call_count(), 1);
    host.set_game_event_firing(Some(current));
    host.set_strict_unknown_host_calls(true);
    let stale = jar.invoke_method_with_args(
        "demo.Entry",
        "clock",
        "(Lnet/minecraft/server/level/ServerLevel;)J",
        None,
        &[old],
        &mut host,
    );
    assert!(stale.is_err(), "{stale:?}");
    assert_eq!(host.unknown_host_call_count(), 2);
}
