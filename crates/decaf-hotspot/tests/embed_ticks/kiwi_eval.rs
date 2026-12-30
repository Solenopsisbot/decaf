//! `/kiwi eval <expression>` through the wired path: Kiwi's own `KiwiCommand`, registered by its
//! own `register` into the session's Brigadier tree, walked, and run by `JvmCommands::run_eval`
//! with the source of a `CommandScope`.
//!
//! `DECAF_KIWI_JAR` names Kiwi-mc26.3-Fabric-26.3.2.jar. Every Kiwi class here is that jar's own,
//! unchanged (`KEval`, `Platform` and EvalEx too). What stands in is its launch: a fixture mod's
//! `fabric.mod.json` and initializer, which only calls `KiwiCommand.register`, so Kiwi's own
//! initializers and Mixins don't run. The live tree is edited through JNI, as a mod that kept a
//! node could.
//!
//! Skipped without the jar, failed with `DECAF_REQUIRE_KIWI=1`; the other inputs are the parent's.
use super::command_order::at;
use super::lifecycle::mod_class;
use super::{COMMANDS_LATE, Work, command_fixture, inputs};
use decaf_hotspot::embed::command_source::{CommandReply, CommandScope};
use decaf_hotspot::embed::commands::{CommandEnd, CommandRan, EvalRequest, JvmCommands};
use decaf_hotspot::embed::{self, ServerBoundary, Session};
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::Value;
use horizon_native_java::brigadier::{CommandSource, MessageKind};
use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
use jni::JNIEnv;
use jni::objects::{JClass, JObject, JValue};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const KIWI_COMMAND: &str = "snownee/kiwi/command/KiwiCommand.class";
/// The bytes `decaf.rt.KiwiEval` is pinned to.
const KIWI_COMMAND_SHA256: &str =
    "2b998c61cdbbdf9881e9b10dc80b219bbe9aae990a71c0bf15edba6e22b0679b";

/// Compile-only: the jar gets Kiwi's own class.
const KIWI_STUB: &str = "package snownee.kiwi.command; public class KiwiCommand { \
    public static void register(com.mojang.brigadier.CommandDispatcher<net.minecraft.commands.CommandSourceStack> d) {} }";

const MOD: &str = r#"package kwx;
import com.mojang.brigadier.Command;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.CommandSourceStack;
import snownee.kiwi.command.KiwiCommand;
public class X implements ModInitializer {
    static int runs;
    /** Another mod's handler for Kiwi's node. */
    static final Command<CommandSourceStack> FOREIGN = c -> { runs++; return 99; };
    /** Another mod's `sendSuccess` supplier. */
    static final java.util.function.Supplier<Object> SUPPLIER = () -> { runs++; return null; };
    @Override public void onInitialize() {
        CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> KiwiCommand.register(dispatcher));
    }
}
"#;

/// Leads with a blank and goes on after the name, so the positions in Kiwi's error show that the
/// string arrived whole.
const UNKNOWN: &str = " nosuchvar + 1";
const UNKNOWN_ERROR: &str = "BaseException(startPosition=2, endPosition=11, tokenString=nosuchvar, \
     message=Variable or constant value for 'nosuchvar' not found) - \
     Variable or constant value for 'nosuchvar' not found";

fn kiwi_jar() -> Option<PathBuf> {
    let jar = std::env::var_os("DECAF_KIWI_JAR").map(PathBuf::from);
    if jar.is_none() {
        decaf_hotspot::test_skip::skip_missing(
            "kiwi_jar",
            "needs DECAF_KIWI_JAR (pinned pack mod jar)",
            &["DECAF_REQUIRE_KIWI"],
        );
    }
    jar
}

/// `out`: the fixture's entries and every class of Kiwi's own, byte for byte.
fn with_kiwi(fixture: &Path, kiwi: &Path, out: &Path) {
    let mut jar = ZipWriter::new(fs::File::create(out).unwrap());
    let mut pinned = false;
    for (path, all) in [(fixture, true), (kiwi, false)] {
        let mut archive = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            if !all && !(name.starts_with("snownee/kiwi/") && name.ends_with(".class")) {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == KIWI_COMMAND {
                let digest = format!("{:x}", Sha256::digest(&bytes));
                assert_eq!(digest, KIWI_COMMAND_SHA256, "{}", path.display());
                pinned = true;
            }
            jar.start_file(name, SimpleFileOptions::default()).unwrap();
            jar.write_all(&bytes).unwrap();
        }
    }
    jar.finish().unwrap();
    assert!(pinned, "no {KIWI_COMMAND} in {}", kiwi.display());
}

/// An object answer of a Java call.
fn call<'l>(
    env: &mut JNIEnv<'l>,
    receiver: &JObject<'_>,
    name: &str,
    descriptor: &str,
    arguments: &[JValue<'_, '_>],
) -> JObject<'l> {
    env.call_method(receiver, name, descriptor, arguments)
        .unwrap()
        .l()
        .unwrap()
}

fn child<'l>(env: &mut JNIEnv<'l>, node: &JObject<'_>, name: &str) -> JObject<'l> {
    let name = env.new_string(name).unwrap();
    let child = call(
        env,
        node,
        "getChild",
        "(Ljava/lang/String;)Lcom/mojang/brigadier/tree/CommandNode;",
        &[JValue::Object(&name)],
    );
    assert!(!child.is_null());
    child
}

/// `parent.addChild(argument("expression", greedyString()).executes(command).build())`: a node
/// already there stays, with `command`; otherwise the new one is added.
fn add_expression(env: &mut JNIEnv<'_>, parent: &JObject<'_>, command: &JObject<'_>) {
    let name = env.new_string("expression").unwrap();
    let greedy = env
        .call_static_method(
            "com/mojang/brigadier/arguments/StringArgumentType",
            "greedyString",
            "()Lcom/mojang/brigadier/arguments/StringArgumentType;",
            &[],
        )
        .unwrap()
        .l()
        .unwrap();
    let builder = env
        .call_static_method(
            "com/mojang/brigadier/builder/RequiredArgumentBuilder",
            "argument",
            "(Ljava/lang/String;Lcom/mojang/brigadier/arguments/ArgumentType;)\
             Lcom/mojang/brigadier/builder/RequiredArgumentBuilder;",
            &[JValue::Object(&name), JValue::Object(&greedy)],
        )
        .unwrap()
        .l()
        .unwrap();
    call(
        env,
        &builder,
        "executes",
        "(Lcom/mojang/brigadier/Command;)Lcom/mojang/brigadier/builder/ArgumentBuilder;",
        &[JValue::Object(command)],
    );
    let node = call(
        env,
        &builder,
        "build",
        "()Lcom/mojang/brigadier/tree/CommandNode;",
        &[],
    );
    env.call_method(
        parent,
        "addChild",
        "(Lcom/mojang/brigadier/tree/CommandNode;)V",
        &[JValue::Object(&node)],
    )
    .unwrap();
}

/// The `Command` the walk read at `path`.
fn command<'r>(read: &'r JvmCommands, path: &str) -> &'r JObject<'static> {
    let node = at(&read.tree, path).unwrap_or_else(|| panic!("no /{path}"));
    let Some(Value::Int(index)) = node.command else {
        panic!("/{path} has no command");
    };
    read.commands[usize::try_from(index).unwrap()].as_obj()
}

/// Kiwi's node and handler, from the live tree, in one VM.
struct Kiwi<'a, 'l> {
    env: &'a mut JNIEnv<'l>,
    session: &'a Session,
    class: &'a JClass<'l>,
}

impl<'a> Kiwi<'a, '_> {
    /// `/kiwi eval nosuchvar + 1` (two blanks after `eval`) for an operator of level 2.
    fn eval(&mut self, read: &JvmCommands) -> (CommandRan, CommandReply) {
        self.eval_of(read, UNKNOWN)
    }

    fn eval_of(&mut self, read: &JvmCommands, expression: &str) -> (CommandRan, CommandReply) {
        let literals = ["kiwi".to_owned(), "eval".to_owned()];
        let usage = "kiwi eval <expression:text>";
        let request = EvalRequest::checked(usage, &literals, Some(expression), 2).unwrap();
        let scope = self.scope();
        let ran = read.run_eval(self.env, scope.source(), &request);
        assert!(!self.env.exception_check().unwrap(), "{ran:?}");
        (ran, scope.exit().unwrap())
    }

    fn scope(&mut self) -> CommandScope<'a> {
        let source = CommandSource {
            name: "Server".into(),
            level: 2,
            player: None,
            dimension: Some("minecraft:overworld".into()),
        };
        let facade = EventFacade {
            dedicated: true,
            ..Default::default()
        };
        CommandScope::enter(self.session, self.env, source, Arc::new(facade)).unwrap()
    }

    /// Kiwi's own `(source, text) -> source.sendSuccess(() -> text, false)` on a new command, with
    /// `Component.<factory>("42")`. Whether it returned, and what the command sent.
    fn sends(&mut self, factory: &str) -> (bool, CommandReply) {
        let scope = self.scope();
        let kiwi = mod_class(self.env, "snownee.kiwi.command.KiwiCommand");
        let component = self
            .env
            .find_class("net/minecraft/network/chat/Component")
            .unwrap();
        let text = self.env.new_string("42").unwrap();
        let text = self
            .env
            .call_static_method(
                component,
                factory,
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
                &[JValue::Object(&text)],
            )
            .unwrap()
            .l()
            .unwrap();
        let sent = self.env.call_static_method(
            kiwi,
            "lambda$register$5",
            "(Lnet/minecraft/commands/CommandSourceStack;Lnet/minecraft/network/chat/Component;)V",
            &[JValue::Object(scope.source()), JValue::Object(&text)],
        );
        let returned = self.returned(sent.is_ok());
        (returned, scope.exit().unwrap())
    }

    /// `ok`, or `false` with the call's exception cleared.
    fn returned(&mut self, ok: bool) -> bool {
        if self.env.exception_check().unwrap() {
            self.env.exception_clear().unwrap();
            return false;
        }
        ok
    }

    /// Check Kiwi's plain and styled success replies, then refuse unrelated suppliers.
    fn successes(&mut self, read: &JvmCommands) {
        let (returned, reply) = self.sends("literal");
        assert!(returned && reply.clean, "{reply:?}");
        assert_eq!(reply.messages.len(), 1, "{reply:?}");
        assert_eq!(
            reply.messages[0].kind,
            MessageKind::Success { broadcast: false }
        );
        assert_eq!(reply.messages[0].text.text, "42");
        assert_eq!(reply.messages[0].text.component, None);

        let (returned, reply) = self.sends("translatable");
        assert!(!returned && !reply.clean, "{reply:?}");
        assert!(reply.messages.is_empty(), "{reply:?}");

        // Another mod's supplier is refused before it runs.
        let scope = self.scope();
        let supplier = self
            .env
            .get_static_field(self.class, "SUPPLIER", "Ljava/util/function/Supplier;")
            .unwrap()
            .l()
            .unwrap();
        let sent = self.env.call_method(
            scope.source(),
            "sendSuccess",
            "(Ljava/util/function/Supplier;Z)V",
            &[JValue::Object(&supplier), JValue::Bool(0)],
        );
        assert!(!self.returned(sent.is_ok()));
        let reply = scope.exit().unwrap();
        assert!(!reply.clean && reply.messages.is_empty(), "{reply:?}");
        assert_eq!(self.foreign_runs(), 0);

        // Changing the expression must change the result and every copy of
        // the value. Check the complete component, including the hover text.
        for (expression, expected) in [("6*7", 42), ("6*8", 48)] {
            let (ran, reply) = self.eval_of(read, expression);
            assert!(
                matches!(ran.end, CommandEnd::Returned(v) if v == expected),
                "{ran:?} {reply:?}"
            );
            assert_eq!(ran.counted, 0, "{ran:?} {reply:?}");
            assert!(reply.clean, "{reply:?}");
            assert_eq!(reply.messages.len(), 1, "{reply:?}");
            let message = &reply.messages[0];
            assert_eq!(message.kind, MessageKind::Success { broadcast: false });
            let result = expected.to_string();
            assert_eq!(message.text.text, result);
            let component: serde_json::Value = serde_json::from_str(
                message
                    .text
                    .component
                    .as_deref()
                    .expect("the style must survive"),
            )
            .unwrap();
            assert_eq!(
                component,
                serde_json::json!({
                    "text": result,
                    "click_event":{"action":"copy_to_clipboard","value":result},
                    "hover_event":{"action":"show_text","value":{"translate":"chat.copy.click"}},
                    "insertion":result
                })
            );
        }
    }

    /// Kiwi's handler ran: its error for the unknown name, sent to the source, and its 0.
    fn runs(&mut self, read: &JvmCommands) {
        let (ran, reply) = self.eval(read);
        assert!(
            matches!(ran.end, CommandEnd::Returned(0)),
            "{ran:?} {reply:?}"
        );
        assert_eq!(ran.counted, 0, "{ran:?} {reply:?}");
        assert!(reply.clean, "{reply:?}");
        assert_eq!(reply.messages.len(), 1, "{reply:?}");
        assert_eq!(reply.messages[0].kind, MessageKind::Failure);
        assert_eq!(reply.messages[0].text.text, UNKNOWN_ERROR);
    }

    /// Refused for `why` before any handler: Kiwi's always sends a message, the fixture's counts.
    fn refused(&mut self, read: &JvmCommands, why: &str) {
        let (ran, reply) = self.eval(read);
        assert!(
            matches!(&ran.end, CommandEnd::NotRun(said) if said.contains(why)),
            "{why}: {ran:?} {reply:?}"
        );
        assert_eq!(ran.counted, 0, "{why}: {ran:?}");
        assert!(reply.clean && reply.messages.is_empty(), "{why}: {reply:?}");
        assert_eq!(self.foreign_runs(), 0, "{why}");
    }

    fn foreign_runs(&mut self) -> i32 {
        self.env
            .get_static_field(self.class, "runs", "I")
            .unwrap()
            .i()
            .unwrap()
    }
}

/// Every global reference it makes is dropped when it returns, before the session closes.
fn cases(env: &mut JNIEnv<'_>, session: &Session) {
    const PATH: &str = "kiwi eval expression";
    let class = mod_class(env, "kwx.X");
    let foreign = env
        .get_static_field(&class, "FOREIGN", "Lcom/mojang/brigadier/Command;")
        .unwrap()
        .l()
        .unwrap();
    let read = embed::commands::walk(env, true).unwrap();
    let dispatcher = embed::commands::dispatcher(env).unwrap();
    let root = call(
        env,
        dispatcher.as_obj(),
        "getRoot",
        "()Lcom/mojang/brigadier/tree/RootCommandNode;",
        &[],
    );
    let kiwi_node = child(env, &root, "kiwi");
    let eval_node = child(env, &kiwi_node, "eval");
    let mut kiwi = Kiwi {
        env,
        session,
        class: &class,
    };

    kiwi.runs(&read);
    kiwi.successes(&read);
    // Nothing of those stays: the next command is clean again.
    kiwi.runs(&read);

    // The node's command was replaced after the walk.
    add_expression(kiwi.env, &eval_node, &foreign);
    kiwi.refused(&read, "changed command handler");
    // A walk that finds the other mod's handler there: the tree agrees, the callback isn't Kiwi's.
    let other = embed::commands::walk(kiwi.env, true).unwrap();
    kiwi.refused(&other, "not a lambda of snownee.kiwi.command.KiwiCommand");
    // Kiwi's own `/kiwi eval` callback under `expression` is the wrong one too.
    add_expression(kiwi.env, &eval_node, command(&read, "kiwi eval"));
    let other = embed::commands::walk(kiwi.env, true).unwrap();
    kiwi.refused(
        &other,
        "does not call snownee.kiwi.command.KiwiCommand.lambda$register$4",
    );
    // With its command back, the first walk is good again: only the command was refused.
    add_expression(kiwi.env, &eval_node, command(&read, PATH));
    kiwi.runs(&read);

    // Another node in its place is refused though it has Kiwi's own handler, until it is walked.
    let old = child(kiwi.env, &eval_node, "expression");
    let children = call(
        kiwi.env,
        &eval_node,
        "getChildren",
        "()Ljava/util/Collection;",
        &[],
    );
    let removed = kiwi
        .env
        .call_method(
            &children,
            "remove",
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(&old)],
        )
        .unwrap()
        .z()
        .unwrap();
    assert!(removed);
    add_expression(kiwi.env, &eval_node, command(&read, PATH));
    let new = child(kiwi.env, &eval_node, "expression");
    assert!(!kiwi.env.is_same_object(&old, &new).unwrap());
    kiwi.refused(&read, "changed command path");
    let read = embed::commands::walk(kiwi.env, true).unwrap();
    kiwi.runs(&read);

    // An ended server's tree, before and after the next one has a dispatcher.
    embed::commands::forget(kiwi.env);
    kiwi.refused(&read, "no server dispatcher");
    let next = embed::commands::dispatcher(kiwi.env).unwrap();
    assert!(
        !kiwi
            .env
            .is_same_object(next.as_obj(), dispatcher.as_obj())
            .unwrap()
    );
    kiwi.refused(&read, "stale command tree");

    // The fixture's handler does count, so its zero above means it never ran.
    let result = kiwi
        .env
        .call_method(
            &foreign,
            "run",
            "(Lcom/mojang/brigadier/context/CommandContext;)I",
            &[JValue::Object(&JObject::null())],
        )
        .unwrap()
        .i()
        .unwrap();
    assert_eq!((result, kiwi.foreign_runs()), (99, 1));
}

/// HotSpot permits one VM per process, so the case runs in a child of its own.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_KIWI_JAR)"]
fn kiwis_own_eval_runs_from_the_live_tree_only() {
    const TEST: &str = "kiwi_eval::kiwis_own_eval_runs_from_the_live_tree_only";
    const CHILD: &str = "DECAF_TEST_KIWI_EVAL";
    let Some(inputs) = inputs() else { return };
    let Some(kiwi) = kiwi_jar() else { return };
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
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-kwx-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let brigadier = inputs
        .cp
        .split(':')
        .find(|entry| entry.contains("brigadier"))
        .expect("Brigadier on the class path");
    // Only package `kwx` goes into the fixture's jar.
    let files = [
        COMMANDS_LATE[0],
        ("snownee/kiwi/command/KiwiCommand", KIWI_STUB),
        ("kwx/X", MOD),
    ];
    let fixture = command_fixture(&work.0, brigadier, &files, "kwx", "X");
    let jar = work.0.join("kwx-with-kiwi.jar");
    with_kiwi(&fixture, &kiwi, &jar);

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

    cases(&mut env, &session);

    session.close(&mut env);
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    let _ = unsafe { vm.destroy() };
}
