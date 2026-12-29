//! `ServerPlayerEvents.LEAVE` run by a compiled mod in a real Fabric launch: the production shims,
//! bridge, loader and `embed::run_listeners`. Only the firings are made here; what Sunrise's hooks
//! put in them is tested in `mod/src/engine_hotspot/tests/lifecycle.rs`.
//!
//! Ignored, never skipped: run it with `--ignored`, and a missing input fails it.
use super::with;
use crate::embed::{self, ServerBoundary};
use crate::vm::{Vm, VmConfig};
use horizon_native_java::ServerFacts;
use horizon_native_java::events::{
    EventContext, EventFacade, EventFiring, FacadeLevel, FacadePlayer, GameEvent, GameListener,
    ServerLevels,
};
use jni::JNIEnv;
use jni::objects::{JClass, JString, JValue};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

const CHILD: &str = "DECAF_LEAVE_CHILD";
const NETHER: &str = "minecraft:the_nether";
const PLAYER: u128 = 0x0000_0000_0000_4000_8000_0000_0000_002a;

/// Every check is made in Java, by `==`, against what the tick listeners were handed. The other
/// login and logout fields are registered too, and must never run.
const DRIVER: &str = r#"package decaf_leave;

import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.entity.event.v1.ServerPlayerEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.fabricmc.fabric.api.networking.v1.ServerPlayConnectionEvents;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.server.network.ServerGamePacketListenerImpl;

public final class Main implements ModInitializer {
    static final StringBuilder LOG = new StringBuilder();
    static final Map<UUID, ServerPlayer> OPEN = new HashMap<>();
    static int objects;
    static MinecraftServer server;
    static ServerLevel level;
    static ServerPlayer player, oldPlayer;
    static ServerGamePacketListenerImpl handler;

    @Override
    public void onInitialize() {
        ServerTickEvents.END_LEVEL_TICK.register(ticked -> level = ticked);
        ServerTickEvents.END_SERVER_TICK.register(ticked -> {
            server = ticked;
            for (ServerPlayer online : ticked.getPlayerList().getPlayers()) {
                if (online != player) {
                    objects++;
                }
                player = online;
                handler = online.connection;
                OPEN.put(online.getUUID(), online);
            }
            LOG.append("tick open=").append(OPEN.size());
            LOG.append(" objects=").append(objects).append("\n");
        });
        ServerPlayerEvents.LEAVE.register(left -> {
            boolean listed = false;
            for (ServerPlayer online : server.getPlayerList().getPlayers()) {
                listed |= online == left;
            }
            LOG.append("leave")
                    .append(" player=").append(left == player)
                    .append(" handler=").append(left.connection == handler)
                    .append(" listed=").append(listed)
                    .append(" uuid=").append(left.getUUID())
                    .append(" level=").append(left.level() == level)
                    .append(" client=").append(left.level().isClientSide())
                    .append(" fresh=").append(left != oldPlayer)
                    .append("\n");
            OPEN.remove(left.getUUID());
            oldPlayer = left;
        });
        ServerPlayConnectionEvents.DISCONNECT.register((left, on) -> LOG.append("DISCONNECT\n"));
        ServerPlayConnectionEvents.JOIN.register((joined, sender, on) -> LOG.append("JOIN\n"));
        ServerPlayerEvents.JOIN.register(joined -> LOG.append("player JOIN\n"));
        ServerLifecycleEvents.SERVER_STOPPING.register(stopping -> LOG.append("stopping\n"));
        ServerLifecycleEvents.SERVER_STOPPED.register(stopped -> LOG.append("stopped\n"));
    }

    public static String take() {
        String text = LOG.toString();
        LOG.setLength(0);
        return text;
    }
}
"#;

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("input: {name} is not set"))
}

fn driver(work: &Path, cp: &str) -> PathBuf {
    let source = work.join("Main.java");
    let classes = work.join("classes");
    std::fs::write(&source, DRIVER).unwrap();
    std::fs::create_dir(&classes).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "25", "-proc:none", "-implicit:none"])
        .args(["-cp", cp, "-d"])
        .arg(&classes)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let path = work.join("decaf-leave.jar");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(
        br#"{"schemaVersion":1,"id":"decaf_leave","version":"1","entrypoints":{"main":["decaf_leave.Main"]}}"#,
    )
    .unwrap();
    for class in std::fs::read_dir(classes.join("decaf_leave")).unwrap() {
        let class = class.unwrap();
        let name = class.file_name().into_string().unwrap();
        zip.start_file(format!("decaf_leave/{name}"), options)
            .unwrap();
        zip.write_all(&std::fs::read(class.path()).unwrap())
            .unwrap();
    }
    zip.finish().unwrap();
    path
}

/// What the driver logged since the last call.
fn take(env: &mut JNIEnv) -> String {
    let loader = env
        .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
        .unwrap()
        .l()
        .unwrap();
    let name = env.new_string("decaf_leave.Main").unwrap();
    let class: JClass = env
        .call_method(
            loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )
        .unwrap()
        .l()
        .unwrap()
        .into();
    let text = env
        .call_static_method(class, "take", "()Ljava/lang/String;", &[])
        .unwrap()
        .l()
        .unwrap();
    env.get_string(&JString::from(text)).unwrap().into()
}

/// One firing with the player online in this login and life, or nobody online for login 0.
fn firing(
    event: GameEvent,
    (session, life): (u32, u32),
    leaver: Option<Result<(u32, i32), &'static str>>,
) -> EventFiring {
    let online: Vec<FacadePlayer> = (session != 0)
        .then(|| FacadePlayer {
            uuid: PLAYER,
            name: "Alex".into(),
            level: Some(NETHER.into()),
            entity_id: Some(entity(session)),
            session,
            life,
        })
        .into_iter()
        .collect();
    let leaving = event == GameEvent::PlayerLeave;
    let facade = EventFacade {
        server: Arc::new(ServerFacts::fresh_dedicated_server()),
        dedicated: true,
        // At `PlayerList.remove` entry the leaver is still listed.
        departed: if leaving { online.clone() } else { Vec::new() },
        players: online,
        players_in_order: true,
        levels: vec![FacadeLevel {
            id: NETHER.into(),
            ..FacadeLevel::default()
        }],
        ..EventFacade::default()
    };
    let context = EventContext {
        level: (event == GameEvent::LevelTickEnd).then(|| NETHER.into()),
        player: leaving.then_some(PLAYER),
        leaver,
        has_time: Some(true),
        server_ticks: Some(true),
        ..EventContext::default()
    };
    EventFiring::new(event, Arc::new(facade), context)
}

/// A login's entity id, kept through its lives.
fn entity(session: u32) -> i32 {
    100 + i32::try_from(session).unwrap()
}

/// The logout of `login`'s one login.
fn proven(login: (u32, u32)) -> EventFiring {
    let ended = Some(Ok((login.0, entity(login.0))));
    firing(GameEvent::PlayerLeave, login, ended)
}

/// Run the listeners of the firing's event that the engine takes. Fabric API may have a lifecycle
/// one of its own; `LEAVE` has the driver's alone.
fn fire(env: &mut JNIEnv, all: &[GameListener], mut firing: EventFiring) -> Result<(), String> {
    let of: Vec<&GameListener> = all
        .iter()
        .filter(|listener| listener.event == firing.event && embed::dispatched(listener))
        .collect();
    assert!(!of.is_empty(), "{:?}", firing.event);
    if firing.event == GameEvent::PlayerLeave {
        assert_eq!(of.len(), 1);
    }
    for outcome in embed::run_listeners(env, of, &mut firing) {
        assert!(outcome?.ran);
    }
    Ok(())
}

fn counted(key: &str) -> usize {
    with(|s| s.unknown_calls())
        .into_iter()
        .filter(|(call, _)| call.contains(key))
        .map(|(_, n)| n)
        .sum()
}

fn tick(env: &mut JNIEnv, all: &[GameListener], login: (u32, u32)) {
    for event in [GameEvent::LevelTickEnd, GameEvent::ServerTickEnd] {
        assert_eq!(fire(env, all, firing(event, login, None)), Ok(()));
    }
}

fn levels(epoch: u64) -> Arc<ServerLevels> {
    Arc::new(ServerLevels {
        epoch,
        ordered: vec![(NETHER.into(), 0)],
    })
}

fn start(env: &mut JNIEnv, epoch: u64) {
    embed::server_boundary(env, ServerBoundary::Start { dedicated: true }).unwrap();
    embed::server_boundary(env, ServerBoundary::Levels(Some(levels(epoch)))).unwrap();
}

/// The line a right delivery writes.
const RIGHT: &str = "leave player=true handler=true listed=true \
    uuid=00000000-0000-4000-8000-00000000002a level=true client=false fresh=true\n";

#[test]
#[ignore = "requires the release shims, Fabric API and the resolver"]
fn a_leave_listener_gets_its_logins_own_player() {
    if std::env::var_os(CHILD).is_none() {
        let name = format!(
            "{}::a_leave_listener_gets_its_logins_own_player",
            module_path!().split_once("::").unwrap().1
        );
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--ignored", "--nocapture"])
            .env(CHILD, "1")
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
    // The release's shims in the place of the build's.
    let shims = variable("DECAF_MODMETA_SHIMS");
    let release = format!("{shims}/shims.jar");
    let cp = variable("DECAF_FABRIC_CP")
        .split(':')
        .filter(|path| !path.is_empty())
        .map(|path| {
            if path.ends_with("shims-fabric.jar") {
                release.clone()
            } else {
                path.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(":");
    let work = tempfile::tempdir().unwrap();
    let jars = [
        variable("DECAF_FABRIC_API_JAR"),
        driver(work.path(), &cp).to_string_lossy().into_owned(),
    ];
    let facts = format!("{shims}/facts.txt");
    let resolver = variable("DECAF_FABRIC_RESOLVER_CP");
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: &facts,
        resolver: &resolver,
        game_version: Some("26.3"),
    };
    let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: the environment is this attached thread's, used only while it stays attached.
    let mut env = unsafe { attachment.raw_env() };
    let (started, mut session) = embed::start_fabric(&mut env, &launch).unwrap();
    assert!(started.failures.is_empty(), "{:?}", started.failures);
    let all = session
        .with_host(|host| host.game_listeners_in_jvm(&started.jar, true))
        .unwrap()
        .listeners;
    check(&mut env, &all);
    session.close(&mut env);
    attachment.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    unsafe { vm.destroy() }.unwrap();
}

fn check(env: &mut JNIEnv, all: &[GameListener]) {
    let leave = GameEvent::PlayerLeave;
    for (source, runs) in [
        ("ServerPlayerEvents.LEAVE", true),
        ("ServerPlayConnectionEvents.DISCONNECT", false),
        ("ServerPlayConnectionEvents.JOIN", false),
        ("ServerPlayerEvents.JOIN", false),
    ] {
        let of: Vec<bool> = all
            .iter()
            .filter(|listener| listener.source == source)
            .map(embed::dispatched)
            .collect();
        // Fabric API's own registrations may be among them.
        assert!(
            !of.is_empty() && of.iter().all(|&taken| taken == runs),
            "{source}: {of:?}"
        );
    }

    // A login, a death, and the logout of the new life. Nothing the listener reads is a guess.
    start(env, 1);
    tick(env, all, (1, 0));
    assert_eq!(take(env), "tick open=1 objects=1\n");
    let cloned = ServerBoundary::PlayerCloned {
        uuid: PLAYER,
        from: (1, 0),
        to: (1, 1),
        death: true,
    };
    embed::server_boundary(env, cloned).unwrap();
    tick(env, all, (1, 1));
    assert_eq!(take(env), "tick open=1 objects=2\n");
    // The game's members only: a firing may count something of its own.
    let guesses = || {
        let calls = with(|s| s.unknown_calls()).into_iter();
        calls
            .filter(|(call, _)| call.contains("net/minecraft/"))
            .collect::<Vec<_>>()
    };
    let before = guesses();
    assert_eq!(fire(env, all, proven((1, 1))), Ok(()));
    assert_eq!(take(env), RIGHT);
    assert_eq!(guesses(), before, "the listener's reads were counted");
    embed::server_boundary(env, ServerBoundary::PlayerLeft(PLAYER)).unwrap();
    // Its cleanup is there on the next tick, with nobody online.
    tick(env, all, (0, 0));
    assert_eq!(take(env), "tick open=0 objects=2\n");

    // The same player again. A logout that is not proven theirs reaches no Java, and is counted.
    tick(env, all, (2, 0));
    assert_eq!(take(env), "tick open=1 objects=3\n");
    let withheld = "ServerPlayerEvents.LEAVE not dispatched";
    assert_eq!(counted(withheld), 0);
    let late = Some(Ok((1, entity(1))));
    for (n, leaver) in [None, Some(Err("overlapping logins")), late]
        .into_iter()
        .enumerate()
    {
        assert!(fire(env, all, firing(leave, (2, 0), leaver)).is_err());
        assert_eq!(take(env), "", "{leaver:?}");
        assert_eq!(counted(withheld), n + 1, "{leaver:?}");
    }

    // The server stops with them online: stopping, their logout (`fresh`: not login 1's object),
    // stopped.
    let stopping = firing(GameEvent::ServerStopping, (2, 0), None);
    assert_eq!(fire(env, all, stopping), Ok(()));
    assert_eq!(fire(env, all, proven((2, 0))), Ok(()));
    embed::server_boundary(env, ServerBoundary::PlayerLeft(PLAYER)).unwrap();
    let edge = ServerBoundary::BeforeStopped {
        dedicated: true,
        levels: Some(levels(1)),
    };
    embed::server_boundary(env, edge).unwrap();
    let stopped = firing(GameEvent::ServerStopped, (0, 0), None);
    assert_eq!(fire(env, all, stopped), Ok(()));
    assert_eq!(take(env), format!("stopping\n{RIGHT}stopped\n"));

    // The next server in this process, with its own server, level and player.
    start(env, 2);
    tick(env, all, (3, 0));
    assert_eq!(take(env), "tick open=1 objects=4\n");
    assert_eq!(fire(env, all, proven((3, 0))), Ok(()));
    assert_eq!(take(env), RIGHT);
}
