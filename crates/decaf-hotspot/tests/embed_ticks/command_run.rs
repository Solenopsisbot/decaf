//! One command of a pack's tree run on HotSpot (`embed::commands`, "The run"): the real
//! `CommandContext` its `Command` is handed, and everything that is refused before it.
//!
//! The source here is a bare `CommandSourceStack` no bridge value stands for: the run only has to
//! hand it over as it is. Kiwi's own `/kiwi eval` is mirrored (`KiwiCommand.lambda$register$4` and
//! `eval`: the argument read, `catch (Throwable)`, `"%s - %s"`, 0), not run.
use super::command_order::at;
use super::lifecycle::mod_class;
use super::{COMMANDS_LATE, Work, command_fixture, inputs};
use decaf_hotspot::embed::commands::{CommandCall, CommandEnd, CommandRan, JvmCommands};
use decaf_hotspot::embed::{self, ServerBoundary};
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::Value;
use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
use jni::JNIEnv;
use jni::objects::{JClass, JObject, JString, JValue};
use std::sync::Arc;

const MOD: &str = r#"package cmx;
import com.mojang.brigadier.Command;
import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.LiteralMessage;
import com.mojang.brigadier.arguments.IntegerArgumentType;
import com.mojang.brigadier.arguments.StringArgumentType;
import com.mojang.brigadier.context.CommandContext;
import com.mojang.brigadier.context.CommandContextBuilder;
import com.mojang.brigadier.exceptions.SimpleCommandExceptionType;
import com.mojang.brigadier.tree.RootCommandNode;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
public class X implements ModInitializer {
    static Object source;
    static int runs;
    static int tests;
    static String seen = "";
    public static void source(Object given) { source = given; }
    /** What ran since the last call. */
    public static String take() {
        String out = runs + "/" + tests + " " + seen;
        runs = 0;
        tests = 0;
        seen = "";
        return out;
    }
    static void saw(CommandContext<CommandSourceStack> c, Command<CommandSourceStack> self, String more) {
        runs++;
        seen = "[" + c.getInput() + "] " + c.getRange().getStart() + "-" + c.getRange().getEnd()
            + " nodes " + c.getNodes().size() + " last " + c.getNodes().get(c.getNodes().size() - 1).getNode().getName()
            + " source " + (c.getSource() == source) + " command " + (c.getCommand() == self)
            + " child " + (c.getChild() != null) + " fork " + c.isForked() + " " + more;
    }
    static Command<CommandSourceStack> help, eval, words, other;
    @Override public void onInitialize() {
        help = c -> { saw(c, help, "help"); return 3; };
        // KiwiCommand.eval on an expression that fails.
        eval = c -> {
            String expression = StringArgumentType.getString(c, "expression");
            try {
                throw new IllegalArgumentException("Variable or constant value for '" + expression + "' not found");
            } catch (Throwable t) {
                saw(c, eval, "%s - %s".formatted(t, t.getLocalizedMessage()));
                return 0;
            }
        };
        words = c -> {
            saw(c, words, "<" + StringArgumentType.getString(c, "w") + "><" + StringArgumentType.getString(c, "q") + ">");
            return 7;
        };
        other = c -> { runs++; seen = "other"; return -1; };
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
            dispatcher.register(Commands.literal("decafrun")
                .then(Commands.literal("eval")
                    .requires(Commands.hasPermission(Commands.LEVEL_GAMEMASTERS)).executes(help)
                    .then(Commands.argument("expression", StringArgumentType.greedyString()).executes(eval)))
                .then(Commands.argument("w", StringArgumentType.word()).executes(other)
                    .then(Commands.argument("q", StringArgumentType.string()).executes(words)))
                .then(Commands.literal("number")
                    .then(Commands.argument("n", IntegerArgumentType.integer()).executes(other)))
                .then(Commands.literal("closed")
                    .requires(s -> { tests++; return true; }).executes(other))
                .then(Commands.literal("syntax").executes(c -> {
                    runs++;
                    throw new SimpleCommandExceptionType(new LiteralMessage("no such thing")).create();
                }))
                .then(Commands.literal("throws").executes(c -> {
                    runs++;
                    throw new IllegalStateException("broken");
                }))
                .then(Commands.literal("root").executes(c -> {
                    runs++;
                    seen = "root " + c.getRootNode();
                    return 1;
                }))
                .then(Commands.literal("caught").executes(c -> {
                    runs++;
                    try {
                        seen = "root " + new CommandDispatcher<>((RootCommandNode<CommandSourceStack>) c.copyFor(null).getRootNode());
                    } catch (Throwable t) {
                        seen = "caught";
                    }
                    return 1;
                }))
                .then(Commands.literal("own").executes(c -> {
                    runs++;
                    RootCommandNode<CommandSourceStack> root = new RootCommandNode<>();
                    seen = "own " + (new CommandContextBuilder<>(new CommandDispatcher<CommandSourceStack>(), c.getSource(), root, 0)
                        .build("").getRootNode() == root);
                    return 1;
                })));
        });
    }
}
"#;

struct Runs<'a, 'l> {
    env: &'a mut JNIEnv<'l>,
    read: &'a JvmCommands,
    source: &'a JObject<'l>,
    class: &'a JClass<'l>,
}

impl Runs<'_, '_> {
    /// The index the node at `path` names its command by, as the usages' translation reads it.
    fn index(&self, path: &str) -> usize {
        let node = at(&self.read.tree, path).unwrap_or_else(|| panic!("no /{path}"));
        let Some(Value::Int(index)) = node.command else {
            panic!("/{path} has no command");
        };
        usize::try_from(index).unwrap()
    }

    fn take(&mut self) -> String {
        let took = self
            .env
            .call_static_method(self.class, "take", "()Ljava/lang/String;", &[])
            .unwrap()
            .l()
            .unwrap();
        self.env.get_string(&JString::from(took)).unwrap().into()
    }

    /// Run the command at `path` for `input`, and what the mod saw of it.
    fn run(&mut self, path: &str, input: &str, arguments: &[(&str, &str)]) -> (CommandRan, String) {
        let names: Vec<&str> = arguments.iter().map(|(name, _)| *name).collect();
        let literals: Vec<String> = path
            .split(' ')
            .filter(|word| !names.contains(word))
            .map(str::to_owned)
            .collect();
        let arguments: Vec<(String, String)> = arguments
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let call = CommandCall {
            command: self.index(path),
            input,
            literals: &literals,
            arguments: &arguments,
        };
        let ran = self.read.run(self.env, self.source, &call);
        assert!(!self.env.exception_check().unwrap(), "{input}: {ran:?}");
        (ran, self.take())
    }

    fn returned(&mut self, path: &str, input: &str, arguments: &[(&str, &str)]) -> (i32, String) {
        let (ran, seen) = self.run(path, input, arguments);
        assert_eq!(ran.counted, 0, "{input}: {ran:?}");
        match ran.end {
            CommandEnd::Returned(result) => (result, seen),
            end => panic!("{input}: {end:?} {seen}"),
        }
    }

    /// The run is refused for `why`, with none of the mod's code run: no command, no predicate.
    fn not_run(&mut self, path: &str, input: &str, arguments: &[(&str, &str)], why: &str) {
        let (ran, seen) = self.run(path, input, arguments);
        match ran.end {
            CommandEnd::NotRun(said) => assert!(said.contains(why), "{input}: {said}"),
            end => panic!("{input}: {end:?}"),
        }
        assert_eq!(seen, "0/0 ", "{input}");
    }
}

/// HotSpot permits one VM per process, so the case runs in a child of its own.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_command_runs_once_with_the_context_brigadier_builds() {
    const TEST: &str = "command_run::a_command_runs_once_with_the_context_brigadier_builds";
    const CHILD: &str = "DECAF_TEST_COMMAND_RUN";
    let Some(inputs) = inputs() else { return };
    if std::env::var_os(CHILD).is_none() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--include-ignored"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        // An obsolete --exact name exits successfully having run zero tests.
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout} {stderr}"
        );
        return;
    }
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-cmdx-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&work.0);
    std::fs::create_dir_all(&work.0).unwrap();
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path");
    // `COMMANDS_LATE`'s first two files are the compile-only server and its lifecycle events.
    let files = [COMMANDS_LATE[0], COMMANDS_LATE[1], ("cmx/X", MOD)];
    let jar = command_fixture(&work.0, brigadier, &files, "cmx", "X");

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
    embed::server_boundary(&mut env, ServerBoundary::Start { dedicated: true }).unwrap();
    let levels = Arc::new(horizon_native_java::events::ServerLevels {
        epoch: 0,
        ordered: Vec::new(),
    });
    embed::server_boundary(&mut env, ServerBoundary::Levels(Some(levels))).unwrap();
    let facade = EventFacade {
        dedicated: true,
        ..Default::default()
    };
    let event = GameEvent::RegisterCommands;
    let mut firing = EventFiring::new(event, Arc::new(facade), EventContext::default());
    let batch = listeners.iter().filter(|l| l.event == event);
    let ran = embed::run_listeners(&mut env, batch, &mut firing);
    assert!(ran.len() == 1 && ran[0].is_ok(), "{ran:?}");
    let read = embed::commands::walk(&mut env, true).unwrap();

    let class = mod_class(&mut env, "cmx.X");
    let source = env
        .alloc_object("net/minecraft/commands/CommandSourceStack")
        .unwrap();
    env.call_static_method(
        &class,
        "source",
        "(Ljava/lang/Object;)V",
        &[JValue::Object(&source)],
    )
    .unwrap();
    let mut runs = Runs {
        env: &mut env,
        read: &read,
        source: &source,
        class: &class,
    };

    // A literal's command, and Kiwi's error path: the line whole, spaces and quotes as typed.
    assert_eq!(
        runs.returned("decafrun eval", "decafrun eval", &[]),
        (
            3,
            "1/0 [decafrun eval] 0-13 nodes 2 last eval source true command true child false \
             fork false help"
                .to_owned()
        )
    );
    assert_eq!(
        runs.returned(
            "decafrun eval expression",
            "decafrun eval  nosuchvar + \"1\" ",
            &[("expression", " nosuchvar + \"1\" ")],
        ),
        (
            0,
            "1/0 [decafrun eval  nosuchvar + \"1\" ] 0-31 nodes 3 last expression source true \
             command true child false fork false java.lang.IllegalArgumentException: Variable or \
             constant value for ' nosuchvar + \"1\" ' not found - Variable or constant value for \
             ' nosuchvar + \"1\" ' not found"
                .to_owned()
        )
    );
    // A quoted string keeps its quotes in the line and loses them in the value. Java's ranges
    // count UTF-16 units: the emoji is two.
    let (result, seen) = runs.returned(
        "decafrun w q",
        "decafrun one \"a \\\"b\\\" \u{1f600}\"",
        &[("w", "one"), ("q", "a \"b\" \u{1f600}")],
    );
    assert_eq!(result, 7);
    assert!(
        seen.starts_with("1/0 [decafrun one \"a \\\"b\\\" \u{1f600}\"] 0-25 nodes 3 last q "),
        "{seen}"
    );
    assert!(seen.ends_with("<one><a \"b\" \u{1f600}>"), "{seen}");

    // The line and what the dispatcher read must be the same command.
    let eval = "decafrun eval expression";
    let one = [("expression", "1")];
    runs.not_run(eval, "decafrun eval 2", &one, "not the value");
    runs.not_run(eval, "decafrun eval", &one, "ends before");
    runs.not_run(eval, "decafrun eval ", &one, "ends before");
    runs.not_run(eval, "/decafrun eval 1", &one, "does not select");
    runs.not_run(eval, "return run decafrun eval 1", &one, "does not select");
    runs.not_run(eval, "decafrun  eval 1", &one, "does not select");
    runs.not_run("decafrun eval", "decafrun eval 1", &[], "goes on");
    runs.not_run("decafrun eval", "decafrun eval ", &[], "goes on");
    // A literal beats an argument at the same place, as in `getRelevantNodes`.
    runs.not_run("decafrun w", "decafrun eval", &[("w", "eval")], "`w`");
    runs.not_run(
        "decafrun w q",
        "decafrun one \"open",
        &[("w", "one"), ("q", "open")],
        "CommandNode.parse",
    );
    // What the path can't carry. The predicate is never asked.
    runs.not_run("decafrun closed", "decafrun closed", &[], "predicate");
    runs.not_run(
        "decafrun number n",
        "decafrun number 4",
        &[("n", "4")],
        "not a Brigadier string",
    );

    // The ends other than a result.
    let (ran, seen) = runs.run("decafrun syntax", "decafrun syntax", &[]);
    let CommandEnd::Syntax { literal, .. } = ran.end else {
        panic!("{ran:?}");
    };
    assert_eq!(literal.as_deref(), Some("no such thing"));
    assert_eq!(seen, "1/0 ");
    let (ran, seen) = runs.run("decafrun throws", "decafrun throws", &[]);
    let CommandEnd::Failed(why) = ran.end else {
        panic!("{ran:?}");
    };
    assert!(
        why.contains("IllegalStateException: broken") && why.contains("untraced"),
        "{why}"
    );
    assert_eq!(seen, "1/0 ");

    // The game's root stays out of a mod's reach through the context too, and a refusal the
    // command catches is no result. A context of the mod's own answers as written.
    let (ran, seen) = runs.run("decafrun root", "decafrun root", &[]);
    assert!(matches!(ran.end, CommandEnd::Failed(_)), "{ran:?}");
    assert_eq!((ran.counted > 0, seen.as_str()), (true, "1/0 "));
    let (ran, seen) = runs.run("decafrun caught", "decafrun caught", &[]);
    let CommandEnd::Failed(why) = ran.end else {
        panic!("{ran:?}");
    };
    assert!(
        why.contains("caught a refusal") && why.contains("getRootNode"),
        "{why}"
    );
    assert_eq!(seen, "1/0 caught");
    assert_eq!(
        runs.returned("decafrun own", "decafrun own", &[]),
        (1, "1/0 own true".to_owned())
    );

    // Only a `CommandSourceStack` is a source, and only the current server's tree runs.
    let literals = ["decafrun".to_owned(), "eval".to_owned()];
    let call = CommandCall {
        command: runs.index("decafrun eval"),
        input: "decafrun eval",
        literals: &literals,
        arguments: &[],
    };
    let other = env.new_string("not a source").unwrap();
    for (given, why) in [
        (&JObject::null(), "no CommandSourceStack"),
        (&*other, "not a CommandSourceStack"),
    ] {
        let ran = read.run(&mut env, given, &call);
        assert!(
            matches!(&ran.end, CommandEnd::NotRun(said) if said.contains(why)),
            "{ran:?}"
        );
    }
    embed::commands::forget(&mut env);
    let ran = read.run(&mut env, &source, &call);
    assert!(
        matches!(&ran.end, CommandEnd::NotRun(said) if said.contains("current server")),
        "{ran:?}"
    );

    drop(read.into_read());
    session.close(&mut env);
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    let _ = unsafe { vm.destroy() };
}
