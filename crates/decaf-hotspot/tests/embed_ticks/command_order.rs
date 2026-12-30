//! The order a pack's commands are registered in (`embed::commands`, "The order of
//! registration"). Brigadier keeps the first requirement of a path registered twice and takes
//! the last command, so the callbacks must run before a `SERVER_STARTING` listener registers
//! through `server.getCommands().getDispatcher()`. Each case owns one JVM in a child process.
use super::lifecycle::mod_class;
use super::{COMMANDS_LATE, Work, command_fixture, inputs};
use decaf_hotspot::embed::{self, ServerBoundary};
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::brigadier::{CommandTree, Requirement, TreeNode};
use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
use jni::JNIEnv;
use std::{path::Path, process::Command, sync::Arc};

const CASE: &str = "DECAF_TEST_COMMAND_ORDER";
const JAR: &str = "DECAF_TEST_COMMAND_ORDER_JAR";

/// `cmo`: both listeners register `decaforder sub` and `decaforder open`, each restricting the
/// one the other leaves open, and each has names of its own, nested and at the root.
const MOD: &str = r#"package cmo;
import com.mojang.brigadier.Command;
import com.mojang.brigadier.CommandDispatcher;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
public class O implements ModInitializer {
    static final Command<CommandSourceStack> CALLBACK = c -> 1;
    static final Command<CommandSourceStack> STARTING = c -> 2;
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            dispatcher.register(Commands.literal("decaforder")
                .then(Commands.literal("sub")
                    .requires(Commands.hasPermission(Commands.LEVEL_GAMEMASTERS)).executes(CALLBACK))
                .then(Commands.literal("open").executes(CALLBACK))
                .then(Commands.literal("early").executes(CALLBACK)));
            dispatcher.register(Commands.literal("decafcallback").executes(CALLBACK));
        });
        ServerLifecycleEvents.SERVER_STARTING.register(server -> {
            CommandDispatcher<CommandSourceStack> dispatcher = server.getCommands().getDispatcher();
            dispatcher.register(Commands.literal("decaforder")
                .then(Commands.literal("sub").executes(STARTING))
                .then(Commands.literal("open")
                    .requires(Commands.hasPermission(Commands.LEVEL_GAMEMASTERS)).executes(STARTING))
                .then(Commands.literal("late").executes(STARTING)));
            dispatcher.register(Commands.literal("decafstarting").executes(STARTING));
        });
    }
}
"#;

/// - `game-order`: callbacks, then `SERVER_STARTING`. The callback's requirements stay, on both
///   shared paths, with the later command; every distinct name is there.
/// - `reverse-order`: the walk refuses the whole tree, and the dispatcher is closed after it.
/// - `starting-only`: a pack (or a world) without a callback may ask first (`/cmdconfig`).
/// - `missed-stop`: what a server that never stopped registered is no part of the next one's
///   tree, and doesn't count as asking first there.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_shared_path_keeps_the_callbacks_requirement_or_nothing_is_published() {
    let Some(inputs) = inputs() else { return };
    if let Some(case) = std::env::var_os(CASE) {
        let jar = std::env::var_os(JAR).unwrap();
        run(&inputs, Path::new(&jar), case.to_str().unwrap());
        return;
    }
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdo-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&work.0);
    std::fs::create_dir_all(&work.0).unwrap();
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path");
    // `COMMANDS_LATE`'s first two files are the compile-only server and its lifecycle events.
    let files = [COMMANDS_LATE[0], COMMANDS_LATE[1], ("cmo/O", MOD)];
    let jar = command_fixture(&work.0, brigadier, &files, "cmo", "O");
    let mut failures = Vec::new();
    for case in [
        "game-order",
        "reverse-order",
        "starting-only",
        "missed-stop",
    ] {
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "command_order::a_shared_path_keeps_the_callbacks_requirement_or_nothing_is_published",
                "--nocapture", "--include-ignored"
            ])
            .env(CASE, case)
            .env(JAR, &jar)
            .output()
            .unwrap();
        // An obsolete --exact name exits successfully having run zero tests.
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        if !child.status.success() || !stdout.contains("1 passed") {
            failures.push(format!("{case}: {stdout} {stderr}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The node at `path` below the root, by its words.
pub(super) fn at<'t>(tree: &'t CommandTree, path: &str) -> Option<&'t TreeNode> {
    path.split(' ').try_fold(&tree.nodes[0], |node, word| {
        node.children
            .iter()
            .map(|&child| &tree.nodes[child])
            .find(|child| child.kind.name() == word)
    })
}

fn run(inputs: &super::Inputs, jar: &Path, case: &str) {
    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    // SAFETY: the environment and all local references stay on this attachment.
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
    let (start, mut session) = embed::start_fabric(&mut env, &launch).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);
    let listeners = session
        .with_host(|host| host.game_listeners_in_jvm(&start.jar, true))
        .unwrap()
        .listeners;
    let fire = |env: &mut JNIEnv<'_>, event: GameEvent| {
        let facade = EventFacade {
            dedicated: true,
            ..Default::default()
        };
        let mut firing = EventFiring::new(event, Arc::new(facade), EventContext::default());
        let batch: Vec<_> = listeners.iter().filter(|l| l.event == event).collect();
        assert_eq!(batch.len(), 1, "{event:?}");
        embed::run_listeners(env, batch, &mut firing).remove(0)
    };
    let open = |env: &mut JNIEnv<'_>| {
        embed::server_boundary(env, ServerBoundary::Start { dedicated: true }).unwrap();
        let levels = Arc::new(horizon_native_java::events::ServerLevels {
            epoch: 0,
            ordered: Vec::new(),
        });
        embed::server_boundary(env, ServerBoundary::Levels(Some(levels))).unwrap();
    };
    use GameEvent::{RegisterCommands, ServerStarting};
    open(&mut env);
    if case == "missed-stop" {
        fire(&mut env, ServerStarting).unwrap();
        open(&mut env);
    }
    let order: &[GameEvent] = match case {
        "game-order" | "missed-stop" => &[RegisterCommands, ServerStarting],
        "reverse-order" => &[ServerStarting, RegisterCommands],
        "starting-only" => &[ServerStarting],
        other => panic!("no case {other}"),
    };
    for &event in order {
        // Both listeners run in either order: only the tree tells them apart.
        fire(&mut env, event).unwrap();
    }
    assert!(embed::commands::unread());
    let read = embed::commands::walk(&mut env, true);
    assert!(!embed::commands::unread());
    if case == "reverse-order" {
        let why = read.err().expect("a tree built out of order is refused");
        assert!(why.contains("wrong requirement"), "{why}");
        let late = fire(&mut env, ServerStarting).unwrap_err();
        assert!(late.contains("after the command tree was read"), "{late}");
    } else {
        let read = read.unwrap();
        assert!(read.gaps.is_empty(), "{:?}", read.gaps);
        let gamemasters = Some(Requirement::Level(2));
        let callbacks = case != "starting-only";
        let (sub, open) = if callbacks {
            (gamemasters, None)
        } else {
            (None, gamemasters)
        };
        let node = |path: &str| at(&read.tree, path).unwrap_or_else(|| panic!("no /{path}"));
        assert_eq!(node("decaforder sub").requirement, sub);
        assert_eq!(node("decaforder open").requirement, open);
        for (path, there) in [
            ("decaforder early", callbacks),
            ("decafcallback", callbacks),
            ("decaforder late", true),
            ("decafstarting", true),
        ] {
            assert_eq!(at(&read.tree, path).is_some(), there, "/{path}");
        }
        // The last registration's command: `SERVER_STARTING`'s, on both shared paths.
        let class = mod_class(&mut env, "cmo.O");
        let starting = env
            .get_static_field(&class, "STARTING", "Lcom/mojang/brigadier/Command;")
            .unwrap()
            .l()
            .unwrap();
        for path in ["decaforder sub", "decaforder open"] {
            let Some(horizon_native_java::Value::Int(index)) = node(path).command else {
                panic!("/{path} has no command");
            };
            let command = &read.commands[usize::try_from(index).unwrap()];
            assert!(
                env.is_same_object(command.as_obj(), &starting).unwrap(),
                "/{path}"
            );
        }
    }
    session.close(&mut env);
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    let _ = unsafe { vm.destroy() };
}
