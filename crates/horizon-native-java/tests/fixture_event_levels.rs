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
    static net.minecraft.server.level.ServerLevel previous;
    public static int checks;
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
            Object fromMap = level.getServer().getAllLevels().iterator().next();
            if (fromMap == level) checks++;
            if (previous != null && previous != level && previous != fromMap) checks += 10;
            previous = level;
        });
        ServerLifecycleEvents.SERVER_STARTED.register(server -> {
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
    } // ServerLevel
    "#,
    ),
    (
        "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents.java",
        r#"package net.fabricmc.fabric.api.event.lifecycle.v1;
    public final class ServerTickEvents {
        public static final net.fabricmc.fabric.api.event.Event<StartLevelTick> START_LEVEL_TICK = null;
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
        "net/minecraft/server/MinecraftServer.java",
        r#"package net.minecraft.server;

public abstract class MinecraftServer {
    public abstract Iterable<Object> getAllLevels();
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
                Value::Host(HostRef::new(HostKind::GameSingleton, "game/player-list")),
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
                if phase == 0 {
                    assert_eq!(result.unwrap(), Value::Int(1), "{op}");
                }
            }
        }
    }
}

#[test]
fn ma3_fabric_tick_and_view_agree_within_each_world_only() {
    use horizon_native_java::{Host, MethodRef, events::FacadeLevel};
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
        let time = MethodRef {
            owner: "net/minecraft/server/level/ServerLevel".into(),
            name: "getGameTime".into(),
            descriptor: "()J".into(),
        };
        assert_eq!(
            host.invoke_instance(&time, &current, &[]).unwrap(),
            Value::Long(epoch as i64)
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        if let Some(old) = previous {
            let _ = host.invoke_instance(&time, &old, &[]);
            assert_eq!(host.unknown_host_call_count(), 1);
        }
        previous = Some(current);
    }
}
