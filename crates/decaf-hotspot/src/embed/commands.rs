//! A Fabric pack's commands on HotSpot (H10 in-game round 4).
//!
//! # Registration
//!
//! Vanilla builds one `Commands` per server: a Brigadier `CommandDispatcher` that the
//! constructor fills with vanilla's commands, before Fabric fires `CommandRegistrationCallback`
//! with that dispatcher. On HotSpot the pack's listeners get the session's one real
//! `CommandDispatcher` ([`dispatcher`]): Brigadier is the game's library on the JVM's class path,
//! not a shim. `Commands.literal`/`argument` answer Brigadier's own builders
//! (`bridge::BrigadierBuild`), so every `then`, `executes`, `requires`, `redirect` and
//! `register` a mod chains is Brigadier's own code, and two mods registering the same literal
//! merge exactly as Brigadier merges them (`CommandNode.addChild`).
//!
//! The one difference from vanilla: the dispatcher starts empty, without vanilla's commands
//! (Decaf's game classes are shims; vanilla's `Commands` constructor never runs). Every answer a
//! mod could read that depends on those missing nodes is counted, never answered silently:
//!
//! - **Reads of the tree.** The sandbox gates a mod's Brigadier calls (`decaf.rt.sandbox.
//!   GameCommands`): `getRoot`, `parse`, `execute`, `getAllUsages`, `getSmartUsage`, `getPath`,
//!   `findNode` and `getCompletionSuggestions` on the session dispatcher, and `getChild`,
//!   `getChildren`, `getRelevantNodes`, `findAmbiguities`, `equals` and `hashCode` on its root,
//!   are counted and answer the counted call's neutral answer, never the empty tree's
//!   ([`dispatcher`] names both objects to it). A node has no placeholder (it keeps state), so
//!   `getRoot` and `getChild` refuse at return and the listener stops there, counted: the root
//!   never reaches a mod, so no dispatcher, collection or `equals` of the mod's can carry the
//!   empty tree past the gates (r5 re-review B2). The same calls on a mod's own dispatcher or
//!   nodes run as written: no vanilla node can change their answer.
//! - **A vanilla command's name.** A root literal whose name is a vanilla 26.3 root command of
//!   the server's side ([`super::vanilla_commands`], generated from the game jar: a dedicated
//!   server's `CommandSelection.DEDICATED`, a single player world's `INTEGRATED`) would merge
//!   into vanilla's node in the game, and makes a fresh one here. The walk counts it and leaves
//!   its subtree out of the tree, so it never reaches Sunrise (where it would also meet
//!   Sunrise's own command of that name).
//!
//! # `Commands#getDispatcher`
//!
//! A mod can also ask the running server for its dispatcher (`server.getCommands()
//! .getDispatcher()`, CreativeCore's `SERVER_STARTING` listener). In the game that is the object
//! the callbacks were handed, so the bridge answers it with [`dispatcher`]'s ([`server_dispatcher`]):
//! one object, under the same sandbox gates. Only until the tree is read: a node registered after
//! that reaches no usage of Sunrise's, so the ask is refused then, and counted.
//!
//! # The order of registration
//!
//! In the game every callback runs before the server starts, so before any `SERVER_STARTING`
//! listener can ask for the dispatcher. The order decides the tree: for a path registered twice
//! `CommandNode.addChild` keeps the first node's requirement and argument type and takes the last
//! one's command. So an embedder runs the callbacks first ([`callback_dispatcher`]), then the
//! server's listeners, then the walk. A callback handed the dispatcher after a mod already asked
//! the server for it would leave the wrong requirement on a shared path: the walk refuses that
//! whole tree, and nothing of it is published.
//!
//! # The walk
//!
//! [`walk`] reads the dispatcher's tree into the [`CommandTree`] the interpreter's model builds
//! (`StdHost::command_tree`), so the mod reads both engines' trees one way:
//!
//! - nodes in Brigadier's own order: the root, then breadth first over each node's children
//!   (`getChildren`, insertion order) and redirect, as `StdHost::command_tree` numbers them;
//! - an argument's type: Brigadier's own (`IntegerArgumentType` and the others, read from the
//!   object), a vanilla factory's (`EntityArgument.player()`, a host value the bridge handed
//!   out, read as the host reads it: `StdHost::command_argument_kind`), or
//!   [`ArgumentKind::Unmodelled`] by its class;
//! - a node's class: exactly Brigadier's `LiteralCommandNode` or `ArgumentCommandNode`. A child
//!   of any other class (a mod's subclass, which can override `canUse`; a `CommandNode` of its
//!   own; another root) is counted and left out with its subtree; one met only as a redirect's
//!   target is counted and held as a node no usage reaches;
//! - a requirement: none for Brigadier's own `s -> true` (its two lambda classes, by identity),
//!   a level for a permission check the host answered (`brigadier::requirement_of`), and
//!   otherwise a predicate the walk counts: Decaf can't evaluate a mod's own predicate without
//!   a `CommandSourceStack` to hand it. `requires(null)` is counted as one too: `canUse` throws
//!   for every source in the game;
//! - a redirect, its modifier and fork as Brigadier holds them;
//! - a custom `SuggestionProvider`, kept and counted: Sunrise's usages carry no provider.
//!
//! A command's `Command` object is kept ([`JvmCommands::commands`]); the tree names it by its
//! index (`Value::Int`). Those references are the owner thread's to drop
//! ([`JvmCommands::into_read`]).
//!
//! # The run
//!
//! [`JvmCommands::run`] runs one command of the tree, once, with a real Brigadier
//! `CommandContext`. The caller names it by that index, chosen by the dispatcher that parsed and
//! permitted the line, and hands over the source object, the line and what the dispatcher read
//! from it. The rest is checked here, before any of the mod's code runs:
//!
//! - the tree is the current session's, and the node still holds the `Command` the walk read;
//! - one path leads from the root to it, of literals and Brigadier string arguments
//!   ([`permitted_path`]). A redirect, a fork, a modifier, a predicate, a level nobody has, any
//!   other argument type and a node two paths reach are refused;
//! - the line parses along that path as `CommandDispatcher.parseNodes` parses it, by Brigadier's
//!   own `getRelevantNodes` and `CommandNode.parse`, to its last character. Both node classes
//!   and `StringArgumentType` are exactly Brigadier's, so no code of a mod's runs, and no other
//!   node is parsed. `CommandNode.canUse` is never called: the caller has settled permission;
//! - the parsed literals, argument names and strings are the dispatcher's.
//!
//! **The line is never rebuilt.** `getInput` and every `StringRange` answer from it. The SDK's
//! `CommandInvocation` holds no raw line: quotes, escapes and what an `execute .. run` put before
//! the command are gone, and nothing in it says so. A caller without the line can't call this.
//!
//! A refusal the mod caught still fails the run: Kiwi's `/kiwi eval` catches `Throwable` and would
//! report Decaf's refusal as the expression's error.

mod kiwi;
pub use kiwi::EvalRequest;

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use horizon_native_java::Value;
use horizon_native_java::brigadier::{
    ArgumentKind, CommandTree, NOBODY, NodeKind, Requirement, TreeNode, requirement_of,
};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JObject, JObjectArray, JValue};

use super::vanilla_commands;
use crate::bridge;

const DISPATCHER: &str = "com/mojang/brigadier/CommandDispatcher";
/// The node classes the walk reads, by `Class.getName()`: exactly Brigadier's own. A subclass
/// (both are non-final, and `canUse`, `parse` and the rest can be overridden) answers what its
/// overrides answer, which the walk can't read: it is counted and left out (H10 in-game r4
/// review B3/M4), never read as the class it extends.
const ROOT_NODE: &str = "com.mojang.brigadier.tree.RootCommandNode";
const LITERAL_NODE: &str = "com.mojang.brigadier.tree.LiteralCommandNode";
const ARGUMENT_NODE: &str = "com.mojang.brigadier.tree.ArgumentCommandNode";

const CONTEXT_BUILDER: &str = "com/mojang/brigadier/context/CommandContextBuilder";
const STRING_READER: &str = "com/mojang/brigadier/StringReader";
const SYNTAX_EXCEPTION: &str = "com/mojang/brigadier/exceptions/CommandSyntaxException";
const SOURCE_STACK: &str = "net/minecraft/commands/CommandSourceStack";
/// Brigadier's plain-text `Message`, by `Class.getName()`.
const LITERAL_MESSAGE: &str = "com.mojang.brigadier.LiteralMessage";

/// The session's one dispatcher, made by the first [`dispatcher`] call and dropped by
/// [`forget`] (`Session::close`).
static SESSION_DISPATCHER: Mutex<Option<GlobalRef>> = Mutex::new(None);

/// The session's `CommandDispatcher`, the one every `CommandRegistrationCallback` listener of
/// the pack is handed, as vanilla hands its one `Commands`' dispatcher to all of them.
pub fn dispatcher(env: &mut JNIEnv<'_>) -> Result<GlobalRef, String> {
    let mut slot = SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(dispatcher) = slot.as_ref() {
        return Ok(dispatcher.clone());
    }
    let made = env
        .new_object(DISPATCHER, "()V", &[])
        .map_err(|_| java_failure(env, "new CommandDispatcher()"))?;
    let global = env.new_global_ref(&made).map_err(|e| e.to_string())?;
    let _ = env.delete_local_ref(made);
    // The sandbox counts a mod's reads of this dispatcher's tree (see the module docs): it
    // knows the dispatcher and its root by identity, so a mod's own dispatcher runs as written.
    let root = call_object(
        env,
        global.as_obj(),
        "getRoot",
        "()Lcom/mojang/brigadier/tree/RootCommandNode;",
    )?;
    name_to_sandbox(env, global.as_obj(), &root)?;
    let _ = env.delete_local_ref(root);
    *slot = Some(global.clone());
    Ok(global)
}

/// Whether the dispatcher was made for a mod that asked the server for it, before any callback
/// was handed it. A pack without callbacks may do that; one with callbacks may not.
static ASKED_FIRST: AtomicBool = AtomicBool::new(false);

/// Whether a callback was handed the dispatcher after [`ASKED_FIRST`]: the tree was built in an
/// order the game never has, and [`walk`] refuses it.
static OUT_OF_ORDER: AtomicBool = AtomicBool::new(false);

/// [`dispatcher`], for a `CommandRegistrationCallback` listener (see the module docs, "The order
/// of registration").
pub(super) fn callback_dispatcher(env: &mut JNIEnv<'_>) -> Result<GlobalRef, String> {
    if ASKED_FIRST.load(Ordering::SeqCst) {
        OUT_OF_ORDER.store(true, Ordering::SeqCst);
    }
    dispatcher(env)
}

/// Whether a [`walk`] read the session's tree. It stays set for the whole session, past an
/// integrated server's end ([`forget`]): the mod registers a pack's commands once per process
/// (`LoadedJar::commands_registered`), so a later world's tree is read by nobody.
static SESSION_TREE_READ: AtomicBool = AtomicBool::new(false);

/// The answer to a mod's `Commands#getDispatcher` on the running server: [`dispatcher`]'s object.
/// Refused once the tree was read: what the mod registered then would silently reach no player.
pub(crate) fn server_dispatcher(env: &mut JNIEnv<'_>) -> Result<GlobalRef, String> {
    if SESSION_TREE_READ.load(Ordering::SeqCst) {
        return Err(
            "the server's CommandDispatcher was asked for after the command tree was read: a \
             command registered now would reach no player"
                .into(),
        );
    }
    let first = SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_none();
    let handed = dispatcher(env)?;
    if first {
        ASKED_FIRST.store(true, Ordering::SeqCst);
    }
    Ok(handed)
}

/// Whether no [`walk`] read the session's tree yet, so [`server_dispatcher`] still answers. A
/// pack that registered nothing needs the walk too: it is what refuses a later ask.
pub fn unread() -> bool {
    !SESSION_TREE_READ.load(Ordering::SeqCst)
}

/// The session is over: the next one's tree is unread.
pub(super) fn session_over() {
    SESSION_TREE_READ.store(false, Ordering::SeqCst);
}

/// The sandbox's gate on the game dispatcher's tree (`decaf.rt.sandbox.GameCommands`).
const GAME_COMMANDS: &str = "decaf/rt/sandbox/GameCommands";

/// Name the session's dispatcher and root to the sandbox, or forget them (both null).
fn name_to_sandbox(
    env: &mut JNIEnv<'_>,
    dispatcher: &JObject<'_>,
    root: &JObject<'_>,
) -> Result<(), String> {
    env.call_static_method(
        GAME_COMMANDS,
        "game",
        "(Ljava/lang/Object;Ljava/lang/Object;)V",
        &[JValue::Object(dispatcher), JValue::Object(root)],
    )
    .map(drop)
    .map_err(|_| java_failure(env, "GameCommands.game"))
}

/// The `CommandBuildContext` the session's registration listeners are handed: the first one
/// that crossed, made by the bridge from the host's value, then that same object for every
/// listener after it. Vanilla hands each `CommandRegistrationCallback` listener its one
/// `Commands`' context; the host's model makes a new handle for each listener
/// (`host_brigadier::build_context`, never canonical: a reload makes another), which the bridge
/// can't tell is the object it already handed out.
static SESSION_BUILD_CONTEXT: Mutex<Option<GlobalRef>> = Mutex::new(None);

/// The session's `CommandBuildContext` (see [`SESSION_BUILD_CONTEXT`]): `value` crossed as `ty`
/// the first time, the same object after.
pub fn build_context(env: &mut JNIEnv<'_>, value: Value, ty: &str) -> Result<GlobalRef, String> {
    let mut slot = SESSION_BUILD_CONTEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(context) = slot.as_ref() {
        return Ok(context.clone());
    }
    let crossed = bridge::java_for_or_why(env, value, ty)?;
    *slot = Some(crossed.clone());
    Ok(crossed)
}

/// Drop the session's dispatcher and context: its tree and every object a mod's commands hold.
/// The sandbox forgets them too; a failure there is cleared, as `Session::close` clears its own.
pub fn forget(env: &mut JNIEnv<'_>) {
    let made = SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if made.is_some() && name_to_sandbox(env, &JObject::null(), &JObject::null()).is_err() {
        let _ = env.exception_clear();
    }
    drop(made);
    drop_references();
}

/// [`forget`] without a `JNIEnv`, for a session dropped unclosed (`Drop for Session`, H10
/// in-game r4 review m1): the dispatcher and context are dropped, so a later session makes its
/// own. The sandbox still names the old dispatcher and root (`GameCommands`, a Java static)
/// until the next session's [`dispatcher`] names its own: they are no later session's objects,
/// so a call on them runs as written there, as on any dispatcher of a mod's own.
pub fn drop_references() {
    SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    SESSION_BUILD_CONTEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    ASKED_FIRST.store(false, Ordering::SeqCst);
    OUT_OF_ORDER.store(false, Ordering::SeqCst);
}

/// The pack's commands, read from the dispatcher (see the module docs).
#[derive(Default)]
pub struct JvmCommands {
    /// The tree, node 0 the root, in Brigadier's order. A node's `command` is
    /// `Value::Int(index)` into [`Self::commands`]; a counted predicate is
    /// `Requirement::Predicate(Value::Ref(Some(class)))`.
    pub tree: CommandTree,
    /// Each node's `Command` object, by the index its node names.
    pub commands: Vec<GlobalRef>,
    /// Each node's `CommandNode` object, by its id in [`Self::tree`].
    nodes: Vec<GlobalRef>,
    /// The dispatcher the tree was read from. `None` for an empty tree nobody registered in.
    dispatcher: Option<GlobalRef>,
    /// What the tree holds that Decaf can't carry to Sunrise as vanilla would, by kind: a
    /// predicate it can't evaluate, a custom suggestion provider, a mod's own `CommandNode`
    /// subclass, an argument type it doesn't model.
    pub gaps: BTreeMap<String, usize>,
}

/// What [`JvmCommands`] read, without a Java reference: the tree and its gaps. A node's
/// `command` index names an object [`JvmCommands::into_read`] dropped; the usages need only
/// whether there is one.
#[derive(Default)]
pub struct CommandsRead {
    pub tree: CommandTree,
    pub gaps: BTreeMap<String, usize>,
}

impl JvmCommands {
    /// The tree and gaps ([`CommandsRead`]), the `Command` objects dropped here. Call it on the
    /// attached thread that walked: a `GlobalRef` dropped on a thread HotSpot doesn't know
    /// attaches that thread for each one (H10 in-game r4 review M1: 154 attaches on the game
    /// thread for greedy-188). What leaves the owner thread is a type with no reference in it.
    pub fn into_read(self) -> CommandsRead {
        let Self {
            tree,
            commands,
            nodes,
            dispatcher,
            gaps,
        } = self;
        drop((commands, nodes, dispatcher));
        CommandsRead { tree, gaps }
    }

    fn gap(&mut self, what: String) {
        *self.gaps.entry(what).or_default() += 1;
    }
}

/// Read the session dispatcher's tree (see the module docs). The bridge must be active on this
/// thread: an argument type or requirement the bridge handed out is read as its host value.
/// Empty when no listener asked for the dispatcher. `dedicated`: the server is a dedicated one,
/// whose vanilla commands differ from a single player world's ([`vanilla_commands::is_vanilla`]).
/// Refused when the callbacks ran after a mod already registered through the server (see the
/// module docs, "The order of registration").
pub fn walk(env: &mut JNIEnv<'_>, dedicated: bool) -> Result<JvmCommands, String> {
    // Before anything can fail, and with no dispatcher too: nothing reads the tree again.
    SESSION_TREE_READ.store(true, Ordering::SeqCst);
    // A registration on a retained dispatcher cannot reach Sunrise once this snapshot begins.
    env.call_static_method(GAME_COMMANDS, "close", "()V", &[])
        .map_err(|_| java_failure(env, "GameCommands.close"))?;
    if OUT_OF_ORDER.load(Ordering::SeqCst) {
        return Err(
            "a CommandRegistrationCallback ran after a mod took the server's CommandDispatcher: \
             a path both registered would hold the wrong requirement"
                .into(),
        );
    }
    let Some(dispatcher) = SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    else {
        return Ok(JvmCommands::default());
    };
    let root = call_object(
        env,
        dispatcher.as_obj(),
        "getRoot",
        "()Lcom/mojang/brigadier/tree/RootCommandNode;",
    )?;
    let mut walk = Walk {
        trivial: trivial_requirements(env, &root)?,
        dedicated,
        ..Walk::default()
    };
    walk.id_of(env, &root)?;
    let mut at = 0;
    while at < walk.order.len() {
        let node = walk.order[at].clone();
        // One frame per node: a large tree makes many local references. `with_local_frame`
        // pops it even when the read unwinds (H10 in-game r4 review m6).
        let read = env
            .with_local_frame(64, |env| {
                Ok::<_, jni::errors::Error>(walk.node(env, node.as_obj()))
            })
            .map_err(|e| e.to_string())?;
        walk.out.tree.nodes.push(read?);
        at += 1;
    }
    let Walk { order, mut out, .. } = walk;
    out.nodes = order;
    out.dispatcher = Some(dispatcher);
    Ok(out)
}

/// The command [`JvmCommands::run`] runs, as the dispatcher that parsed the line settled it.
#[derive(Clone, Copy, Debug)]
pub struct CommandCall<'a> {
    /// The command's index in [`JvmCommands::commands`], as its node names it. The caller has
    /// checked that the source may use every node of the path.
    pub command: usize,
    /// The original line, without its slash, exactly as the dispatcher read it (see the module
    /// docs, "The run"). Never one put together from the parsed values.
    pub input: &'a str,
    /// The literals the dispatcher read, in order.
    pub literals: &'a [String],
    /// The arguments the dispatcher read, in order: each name, and its string decoded.
    pub arguments: &'a [(String, String)],
}

/// How a run ended.
#[derive(Clone, Debug)]
pub enum CommandEnd {
    /// Refused before the command started: none of the mod's code ran.
    NotRun(String),
    /// `Command.run` returned this result.
    Returned(i32),
    /// It threw a `CommandSyntaxException`, whose `getRawMessage` vanilla shows in red.
    Syntax {
        /// The message object, for `bridge::linked_value` when it is a `Component`. The owner
        /// thread's to drop.
        message: GlobalRef,
        /// Its text, when it is Brigadier's own `LiteralMessage`.
        literal: Option<String>,
    },
    /// It threw anything else, or reached a refusal, caught or not. What it did before that
    /// stands; its result does not.
    Failed(String),
}

/// One run of a command.
#[derive(Clone, Debug)]
pub struct CommandRan {
    pub end: CommandEnd,
    /// Host calls the session counted while it ran. A counted call answered nothing exact, so a
    /// result with any is not known to be the game's.
    pub counted: usize,
}

impl JvmCommands {
    /// Run `call`'s command once for `source` (see the module docs, "The run"). On the attached
    /// thread that walked, with the bridge active and the host set up for the source, as for
    /// [`super::run_listeners`]. `source` is the exact `CommandSourceStack` of this execution.
    /// Nothing is retried, and nothing is counted for a [`CommandEnd::NotRun`]: that is the
    /// caller's.
    pub fn run(
        &self,
        env: &mut JNIEnv<'_>,
        source: &JObject<'_>,
        call: &CommandCall<'_>,
    ) -> CommandRan {
        let not_run = |why: String| CommandRan {
            end: CommandEnd::NotRun(why),
            counted: 0,
        };
        let path = match permitted_path(&self.tree, call) {
            Ok(path) => path,
            Err(why) => return not_run(why),
        };
        let frame = i32::try_from(path.len() * 16 + 32).unwrap_or(i32::MAX);
        env.with_local_frame(frame, |env| {
            let context = match self.context(env, source, call, &path) {
                Ok(context) => context,
                Err(why) => return Ok(not_run(why)),
            };
            let before = match run_marks() {
                Ok(before) => before,
                Err(why) => return Ok(not_run(why)),
            };
            let returned = bridge::mod_call(|| {
                env.call_method(
                    self.commands[call.command].as_obj(),
                    "run",
                    "(Lcom/mojang/brigadier/context/CommandContext;)I",
                    &[JValue::Object(&context)],
                )
            })
            .and_then(|v| v.i());
            let end = match returned {
                Ok(result) => CommandEnd::Returned(result),
                Err(error) => thrown(env, &error, before),
            };
            Ok::<_, jni::errors::Error>(settled(end, before))
        })
        .unwrap_or_else(|error| {
            // Only the frame's own push or pop fails here. The command may have run.
            let why = format!("{error}: {}", crate::java_error(env));
            CommandRan {
                end: CommandEnd::Failed(why),
                counted: 0,
            }
        })
    }

    /// The `CommandContext` Brigadier builds for `call.input` along `path`.
    fn context<'l>(
        &self,
        env: &mut JNIEnv<'l>,
        source: &JObject<'_>,
        call: &CommandCall<'_>,
        path: &[usize],
    ) -> Result<JObject<'l>, String> {
        let jni = |e: jni::errors::Error| e.to_string();
        let current = SESSION_DISPATCHER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let dispatcher = match (&self.dispatcher, &current) {
            (Some(read), Some(current))
                if env
                    .is_same_object(read.as_obj(), current.as_obj())
                    .map_err(jni)? =>
            {
                read.as_obj()
            }
            _ => return Err("the command tree is not the current server's".into()),
        };
        if self.nodes.len() != self.tree.nodes.len() {
            return Err("the command tree and its node objects differ".into());
        }
        if source.is_null() {
            return Err("no CommandSourceStack to hand the command".into());
        }
        if !env
            .is_instance_of(source, SOURCE_STACK)
            .map_err(|_| java_failure(env, SOURCE_STACK))?
        {
            return Err("the command's source is not a CommandSourceStack".into());
        }
        let input = env.new_string(call.input).map_err(jni)?;
        let reader = env
            .new_object(
                STRING_READER,
                "(Ljava/lang/String;)V",
                &[JValue::Object(&input)],
            )
            .map_err(|_| java_failure(env, "new StringReader"))?;
        let builder = env
            .new_object(
                CONTEXT_BUILDER,
                "(Lcom/mojang/brigadier/CommandDispatcher;Ljava/lang/Object;\
                 Lcom/mojang/brigadier/tree/CommandNode;I)V",
                &[
                    JValue::Object(dispatcher),
                    JValue::Object(source),
                    JValue::Object(self.nodes[0].as_obj()),
                    JValue::Int(0),
                ],
            )
            .map_err(|_| java_failure(env, "new CommandContextBuilder"))?;
        let mut parent = 0;
        let mut arguments = call.arguments.iter();
        for &id in path {
            let node = self.nodes[id].as_obj();
            let kind = &self.tree.nodes[id].kind;
            // `parseNodes` between two nodes: one space, and something after it.
            if parent != 0 {
                if !can_read(env, &reader, 2)? {
                    return Err(format!("the line ends before `{}`", kind.name()));
                }
                let next = env
                    .call_method(&reader, "peek", "()C", &[])
                    .and_then(|v| v.c())
                    .map_err(|_| java_failure(env, "StringReader.peek"))?;
                if next != u16::from(b' ') {
                    return Err(format!("no space in the line before `{}`", kind.name()));
                }
                env.call_method(&reader, "skip", "()V", &[])
                    .map_err(|_| java_failure(env, "StringReader.skip"))?;
            }
            if !relevant(env, self.nodes[parent].as_obj(), &reader, node)? {
                return Err(format!(
                    "the line does not select `{}` at its place",
                    kind.name()
                ));
            }
            env.call_method(
                node,
                "parse",
                "(Lcom/mojang/brigadier/StringReader;\
                 Lcom/mojang/brigadier/context/CommandContextBuilder;)V",
                &[JValue::Object(&reader), JValue::Object(&builder)],
            )
            .map_err(|_| java_failure(env, "CommandNode.parse"))?;
            if let NodeKind::Argument { name, .. } = kind {
                let (_, expected) = arguments
                    .next()
                    .ok_or_else(|| format!("argument `{name}` is missing"))?;
                if parsed_string(env, &builder, name)? != *expected {
                    return Err(format!(
                        "argument `{name}` in the line is not the value the dispatcher read"
                    ));
                }
            }
            parent = id;
        }
        if can_read(env, &reader, 1)? {
            return Err("the line goes on after the command".into());
        }
        // `addChild` on a node a mod kept replaces its command, which the walk can't see.
        let command = self
            .commands
            .get(call.command)
            .ok_or("no such command object")?;
        let live = call_object(
            env,
            self.nodes[parent].as_obj(),
            "getCommand",
            "()Lcom/mojang/brigadier/Command;",
        )?;
        if !env.is_same_object(&live, command.as_obj()).map_err(jni)? {
            return Err("the node's command changed after the tree was read".into());
        }
        call_with(
            env,
            &builder,
            "withCommand",
            "(Lcom/mojang/brigadier/Command;)Lcom/mojang/brigadier/context/CommandContextBuilder;",
            &[JValue::Object(&live)],
        )?;
        call_with(
            env,
            &builder,
            "build",
            "(Ljava/lang/String;)Lcom/mojang/brigadier/context/CommandContext;",
            &[JValue::Object(&input)],
        )
    }
}

/// The nodes from below the root to the one that names `call.command`, when that is the only path
/// to it, the run can carry every node of it, and it spells the call's literals and argument
/// names. Reads the walked tree only.
fn permitted_path(tree: &CommandTree, call: &CommandCall<'_>) -> Result<Vec<usize>, String> {
    fn ids(tree: &CommandTree, holds: impl Fn(&TreeNode) -> bool) -> Vec<usize> {
        let nodes = tree.nodes.iter().enumerate();
        nodes
            .filter(|(_, node)| holds(node))
            .map(|(id, _)| id)
            .collect()
    }
    let named = i32::try_from(call.command)
        .map(Value::Int)
        .map_err(|e| e.to_string())?;
    let [mut id] = ids(tree, |node| node.command.as_ref() == Some(&named))[..] else {
        return Err(format!("no one node holds command {}", call.command));
    };
    let mut path = Vec::new();
    while id != 0 {
        if path.contains(&id) {
            return Err("a cycle on the command's path".into());
        }
        carried(&tree.nodes[id])?;
        path.push(id);
        let [parent] = ids(tree, |node| node.children.contains(&id))[..] else {
            return Err(format!(
                "`{}` is not reached by exactly one path",
                tree.nodes[id].kind.name()
            ));
        };
        id = parent;
    }
    if path.is_empty() {
        return Err("the root's own command".into());
    }
    path.reverse();
    let (mut literals, mut arguments) = (Vec::new(), Vec::new());
    for &id in &path {
        match &tree.nodes[id].kind {
            NodeKind::Argument { name, .. } => arguments.push(name),
            kind => literals.push(kind.name()),
        }
    }
    if !literals.iter().eq(call.literals.iter()) {
        return Err("the literals are not the command's".into());
    }
    if !arguments
        .into_iter()
        .eq(call.arguments.iter().map(|(name, _)| name))
    {
        return Err("the arguments are not the command's".into());
    }
    Ok(path)
}

/// Whether a run can go through `node`, and why not.
fn carried(node: &TreeNode) -> Result<(), String> {
    let name = node.kind.name();
    if node.redirect.is_some() || node.modifier || node.fork {
        return Err(format!("`{name}` has a redirect or fork"));
    }
    match &node.requirement {
        None => {}
        Some(Requirement::Level(level)) if *level < NOBODY => {}
        Some(Requirement::Level(_)) => {
            return Err(format!("`{name}` needs a level no source has"));
        }
        Some(Requirement::Predicate(_)) => {
            return Err(format!(
                "`{name}` has a requires predicate Decaf can't evaluate"
            ));
        }
    }
    match &node.kind {
        NodeKind::Literal(_)
        | NodeKind::Argument {
            kind: ArgumentKind::Word | ArgumentKind::Quoted | ArgumentKind::Greedy,
            ..
        } => Ok(()),
        NodeKind::Argument { kind, .. } => Err(format!(
            "argument `{name}` is not a Brigadier string ({kind:?})"
        )),
        NodeKind::Root => Err("a root below the root".into()),
    }
}

/// `reader.canRead(length)`.
fn can_read(env: &mut JNIEnv<'_>, reader: &JObject<'_>, length: i32) -> Result<bool, String> {
    env.call_method(reader, "canRead", "(I)Z", &[JValue::Int(length)])
        .and_then(|v| v.z())
        .map_err(|_| java_failure(env, "StringReader.canRead"))
}

/// Whether Brigadier would try `node` for what `reader` is at: `parent.getRelevantNodes(reader)`,
/// a literal with exactly the next word before any argument. A lookup in the node's maps, which
/// leaves the reader where it was.
fn relevant(
    env: &mut JNIEnv<'_>,
    parent: &JObject<'_>,
    reader: &JObject<'_>,
    node: &JObject<'_>,
) -> Result<bool, String> {
    let nodes = call_with(
        env,
        parent,
        "getRelevantNodes",
        "(Lcom/mojang/brigadier/StringReader;)Ljava/util/Collection;",
        &[JValue::Object(reader)],
    )?;
    let nodes: JObjectArray<'_> =
        call_object(env, &nodes, "toArray", "()[Ljava/lang/Object;")?.into();
    for index in 0..env.get_array_length(&nodes).map_err(|e| e.to_string())? {
        let found = env
            .get_object_array_element(&nodes, index)
            .map_err(|e| e.to_string())?;
        let same = env
            .is_same_object(&found, node)
            .map_err(|e| e.to_string())?;
        let _ = env.delete_local_ref(found);
        if same {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The string `builder` holds for the argument just parsed as `name`.
fn parsed_string(
    env: &mut JNIEnv<'_>,
    builder: &JObject<'_>,
    name: &str,
) -> Result<String, String> {
    let arguments = call_object(env, builder, "getArguments", "()Ljava/util/Map;")?;
    let key = env.new_string(name).map_err(|e| e.to_string())?;
    let parsed = call_with(
        env,
        &arguments,
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
        &[JValue::Object(&key)],
    )?;
    if parsed.is_null() {
        return Err(format!("Brigadier kept no argument `{name}`"));
    }
    let result = call_object(env, &parsed, "getResult", "()Ljava/lang/Object;")?;
    if class_name(env, &result)? != "java.lang.String" {
        return Err(format!("argument `{name}` did not parse to a String"));
    }
    call_string(env, &result, "toString")
}

/// What this thread's code has been refused and the session has counted, before a run. A
/// poisoned or closed session runs nothing.
fn run_marks() -> Result<(usize, usize), String> {
    bridge::try_with_model(|state| {
        (
            state.context_refusal_count(bridge::current_exec_context()),
            state.backend.host().unknown_host_call_count(),
        )
    })
    .map_err(|fail| format!("bridge session: {fail:?}"))
}

/// The end of a run whose Java call failed with `error`. The exception is cleared.
fn thrown(env: &mut JNIEnv<'_>, error: &jni::errors::Error, before: (usize, usize)) -> CommandEnd {
    if !env.exception_check().unwrap_or(false) {
        return CommandEnd::Failed(format!("Command.run: {error}"));
    }
    let exception = env.exception_occurred();
    let _ = env.exception_clear();
    let exception = match exception {
        Ok(exception) => exception,
        Err(error) => return CommandEnd::Failed(format!("Command.run: {error}")),
    };
    if class_name(env, &exception).as_deref() == Ok("decaf.rt.KiwiEval$NotRun") {
        let why = call_nullable_string(env, &exception, "getMessage")
            .ok()
            .flatten()
            .unwrap_or_else(|| "the callback could not be verified".into());
        return CommandEnd::NotRun(why);
    }
    match env.is_instance_of(&exception, SYNTAX_EXCEPTION) {
        Ok(true) => syntax(env, &exception).unwrap_or_else(CommandEnd::Failed),
        Ok(false) => {
            let text = call_nullable_string(env, &exception, "toString")
                .ok()
                .flatten()
                .unwrap_or_else(|| "unprintable Java exception".into());
            let cause = super::failure_cause(&text, before);
            CommandEnd::Failed(format!("{text} ({})", cause.key()))
        }
        Err(_) => CommandEnd::Failed(java_failure(env, SYNTAX_EXCEPTION)),
    }
}

/// A `CommandSyntaxException`'s raw message: what `CommandSourceStack.handleError` shows.
fn syntax(env: &mut JNIEnv<'_>, exception: &JObject<'_>) -> Result<CommandEnd, String> {
    let message = call_object(
        env,
        exception,
        "getRawMessage",
        "()Lcom/mojang/brigadier/Message;",
    )?;
    if message.is_null() {
        return Err("a CommandSyntaxException without a message".into());
    }
    let literal = if class_name(env, &message)? == LITERAL_MESSAGE {
        Some(call_string(env, &message, "getString")?)
    } else {
        None
    };
    Ok(CommandEnd::Syntax {
        message: env.new_global_ref(&message).map_err(|e| e.to_string())?,
        literal,
    })
}

/// `end`, or the failure a refusal raised since `before` makes of it.
fn settled(end: CommandEnd, before: (usize, usize)) -> CommandRan {
    let read = bridge::try_with(|state| {
        (
            state.context_refusal_at(bridge::current_exec_context(), before.0),
            state.backend.host().unknown_host_call_count(),
        )
    });
    let (refused, counted) = match read {
        Ok((refused, after)) => (refused, after.saturating_sub(before.1)),
        Err(fail) => (Some(format!("bridge session: {fail:?}")), 0),
    };
    let end = match (end, refused) {
        (CommandEnd::Returned(_) | CommandEnd::Syntax { .. }, Some(why)) => {
            CommandEnd::Failed(format!("the command caught a refusal: {why}"))
        }
        (end, _) => end,
    };
    CommandRan { end, counted }
}

/// The classes of Brigadier's own `s -> true` requirements: `ArgumentBuilder`'s default (every
/// builder's until `requires`) and `RootCommandNode`'s. Read from the objects themselves, not
/// matched by name: a mod class named into `com.mojang.brigadier` is no requirement of
/// Brigadier's (H10 in-game r4 review m5).
fn trivial_requirements(
    env: &mut JNIEnv<'_>,
    root: &JObject<'_>,
) -> Result<Vec<GlobalRef>, String> {
    let name = env.new_string("decaf").map_err(|e| e.to_string())?;
    let builder = env
        .call_static_method(
            "com/mojang/brigadier/builder/LiteralArgumentBuilder",
            "literal",
            "(Ljava/lang/String;)Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;",
            &[JValue::Object(&name)],
        )
        .and_then(|v| v.l())
        .map_err(|_| java_failure(env, "LiteralArgumentBuilder.literal"))?;
    let mut classes = Vec::new();
    for owner in [&builder, root] {
        let predicate = call_object(
            env,
            owner,
            "getRequirement",
            "()Ljava/util/function/Predicate;",
        )?;
        if predicate.is_null() {
            return Err("Brigadier's own requirement is null".into());
        }
        let class = call_object(env, &predicate, "getClass", "()Ljava/lang/Class;")?;
        classes.push(env.new_global_ref(&class).map_err(|e| e.to_string())?);
    }
    Ok(classes)
}

#[derive(Default)]
struct Walk {
    /// [`trivial_requirements`].
    trivial: Vec<GlobalRef>,
    /// Every node met, in the order they are numbered.
    order: Vec<GlobalRef>,
    /// `System.identityHashCode` → the node ids with that hash, to find a node met before.
    by_hash: HashMap<i32, Vec<usize>>,
    /// The server is a dedicated one: which vanilla names a root literal may not take.
    dedicated: bool,
    out: JvmCommands,
}

impl Walk {
    /// The id of `node`, numbering it when it is new.
    fn id_of(&mut self, env: &mut JNIEnv<'_>, node: &JObject<'_>) -> Result<usize, String> {
        let hash = env
            .call_static_method(
                "java/lang/System",
                "identityHashCode",
                "(Ljava/lang/Object;)I",
                &[JValue::Object(node)],
            )
            .and_then(|v| v.i())
            .map_err(|_| java_failure(env, "System.identityHashCode"))?;
        for &id in self
            .by_hash
            .get(&hash)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if env
                .is_same_object(self.order[id].as_obj(), node)
                .map_err(|e| e.to_string())?
            {
                return Ok(id);
            }
        }
        let id = self.order.len();
        self.order
            .push(env.new_global_ref(node).map_err(|e| e.to_string())?);
        self.by_hash.entry(hash).or_default().push(id);
        Ok(id)
    }

    /// A literal or argument node whose name is Java's `null` (r5 re-review m4). Brigadier
    /// takes one (`new ArgumentCommandNode<>(null, ..)`, a `HashMap`'s null key), but the game
    /// sends no node without a name to the client, and Decaf has no word to write for it.
    /// Counted, and held as an empty literal without children or a command: the usages refuse
    /// it (the mod's `engine_hotspot::grammar`: a literal Sunrise can't spell), so nothing under
    /// it reaches Sunrise.
    fn null_named(&mut self, class: &str) -> TreeNode {
        self.out.gap(format!(
            "a command node with a null name ({class}), left out"
        ));
        TreeNode {
            kind: NodeKind::Literal(String::new()),
            children: Vec::new(),
            command: None,
            requirement: None,
            redirect: None,
            modifier: false,
            fork: false,
            suggests: None,
        }
    }

    /// One node as the tree holds it, numbering its children and redirect.
    fn node(&mut self, env: &mut JNIEnv<'_>, node: &JObject<'_>) -> Result<TreeNode, String> {
        let class = class_name(env, node)?;
        let kind = if class == ROOT_NODE {
            NodeKind::Root
        } else if class == LITERAL_NODE {
            match call_nullable_string(env, node, "getLiteral")? {
                Some(literal) => NodeKind::Literal(literal),
                None => return Ok(self.null_named(&class)),
            }
        } else if class == ARGUMENT_NODE {
            let Some(name) = call_nullable_string(env, node, "getName")? else {
                return Ok(self.null_named(&class));
            };
            let ty = call_object(
                env,
                node,
                "getType",
                "()Lcom/mojang/brigadier/arguments/ArgumentType;",
            )?;
            let kind = self.argument_kind(env, &ty)?;
            NodeKind::Argument { name, kind }
        } else {
            // A node of another class, met only as a redirect's target (the children loop
            // below leaves every such child out, counted): counted, and held as a node no
            // usage reaches, a literal of its name that requires what Decaf can't evaluate,
            // without children or a command (H10 in-game r4 review M4). Usages refuse every
            // redirect anyway.
            self.out.gap(other_class(&class));
            let name = call_nullable_string(env, node, "getName")?.unwrap_or_default();
            return Ok(TreeNode {
                kind: NodeKind::Literal(name),
                children: Vec::new(),
                command: None,
                requirement: Some(Requirement::Predicate(Value::Ref(Some(class)))),
                redirect: None,
                modifier: false,
                fork: false,
                suggests: None,
            });
        };
        let mut children = Vec::new();
        let collection = call_object(env, node, "getChildren", "()Ljava/util/Collection;")?;
        let array: JObjectArray<'_> =
            call_object(env, &collection, "toArray", "()[Ljava/lang/Object;")?.into();
        let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
        for index in 0..length {
            let child = env
                .get_object_array_element(&array, index)
                .map_err(|e| e.to_string())?;
            // A child of a class other than Brigadier's literal or argument node (a mod's
            // subclass, a `CommandNode` of its own, another root): left out, counted (H10
            // in-game r4 review B3/M4). Its subtree is the mod's to answer.
            let class = class_name(env, &child)?;
            if class != LITERAL_NODE && class != ARGUMENT_NODE {
                self.out.gap(other_class(&class));
                let _ = env.delete_local_ref(child);
                continue;
            }
            // A root command with a vanilla command's name: vanilla merges it into its own node,
            // which this dispatcher doesn't hold (see the module docs). Left out, counted. The
            // names are this side's: a single player world has `publish` and no `op` (r5
            // re-review B4).
            if matches!(kind, NodeKind::Root) {
                // A null name is no vanilla name: the node is counted when it is read.
                let name = call_nullable_string(env, &child, "getName")?.unwrap_or_default();
                if vanilla_commands::is_vanilla(&name, self.dedicated) {
                    self.out.gap(format!(
                        "a root command with a vanilla command's name (/{name}), which vanilla \
                         merges into its own"
                    ));
                    let _ = env.delete_local_ref(child);
                    continue;
                }
            }
            children.push(self.id_of(env, &child)?);
            let _ = env.delete_local_ref(child);
        }
        let command = call_object(env, node, "getCommand", "()Lcom/mojang/brigadier/Command;")?;
        let command = if command.is_null() {
            None
        } else {
            let index = self.out.commands.len();
            self.out
                .commands
                .push(env.new_global_ref(&command).map_err(|e| e.to_string())?);
            Some(Value::Int(i32::try_from(index).map_err(|e| e.to_string())?))
        };
        let requirement = self.requirement(env, node)?;
        let target = call_object(
            env,
            node,
            "getRedirect",
            "()Lcom/mojang/brigadier/tree/CommandNode;",
        )?;
        let redirect = if target.is_null() {
            None
        } else {
            Some(self.id_of(env, &target)?)
        };
        // The root's modifier is Brigadier's own (`RootCommandNode`: the source unchanged); a
        // redirect of the mod's has one only through `fork`/`forward`.
        let modifier = !matches!(kind, NodeKind::Root)
            && !call_object(
                env,
                node,
                "getRedirectModifier",
                "()Lcom/mojang/brigadier/RedirectModifier;",
            )?
            .is_null();
        let fork = env
            .call_method(node, "isFork", "()Z", &[])
            .and_then(|v| v.z())
            .map_err(|_| java_failure(env, "CommandNode.isFork"))?;
        let suggests = if matches!(kind, NodeKind::Argument { .. }) {
            let provider = call_object(
                env,
                node,
                "getCustomSuggestions",
                "()Lcom/mojang/brigadier/suggestion/SuggestionProvider;",
            )?;
            if provider.is_null() {
                None
            } else {
                // Sunrise's usages carry no provider: the argument completes as its kind does.
                let class = class_name(env, &provider)?;
                self.out.gap(format!(
                    "a custom SuggestionProvider ({})",
                    lambda_owner(&class)
                ));
                Some(Value::Ref(Some(class)))
            }
        } else {
            None
        };
        Ok(TreeNode {
            kind,
            children,
            command,
            requirement,
            redirect,
            modifier,
            fork,
            suggests,
        })
    }

    /// A node's `requires` predicate (see the module docs).
    fn requirement(
        &mut self,
        env: &mut JNIEnv<'_>,
        node: &JObject<'_>,
    ) -> Result<Option<Requirement>, String> {
        let predicate = call_object(
            env,
            node,
            "getRequirement",
            "()Ljava/util/function/Predicate;",
        )?;
        // `requires(null)`: Brigadier takes it, and `canUse` throws for every source, so no
        // source can use the node in the game. Counted, and held as a requirement Decaf can't
        // evaluate, which leaves its usages out (H10 in-game r4 review B3).
        if predicate.is_null() {
            self.out
                .gap("a node that requires(null), which no source can use".into());
            return Ok(Some(Requirement::Predicate(Value::Ref(None))));
        }
        // Brigadier's own `s -> true` (`ArgumentBuilder`'s default, `RootCommandNode`'s), by
        // its class object ([`trivial_requirements`]).
        let class_object = call_object(env, &predicate, "getClass", "()Ljava/lang/Class;")?;
        for trivial in &self.trivial {
            if env
                .is_same_object(&class_object, trivial.as_obj())
                .map_err(|e| e.to_string())?
            {
                return Ok(None);
            }
        }
        let class = call_string(env, &class_object, "getName")?;
        if let Some(value) = bridge::linked_value(env, &predicate)?
            && let Some(level) = match &value {
                Value::Host(h) if h.kind() == horizon_native_java::HostKind::CommandRequirement => {
                    bridge::try_with_model(|s| s.backend.host().registration_level(h))
                        .map_err(|fail| format!("{fail:?}"))?
                }
                _ => match requirement_of(&value) {
                    Requirement::Level(level) => Some(level),
                    Requirement::Predicate(_) => None,
                },
            }
        {
            return Ok(Some(Requirement::Level(level)));
        }
        self.out.gap(format!(
            "a requires predicate Decaf can't evaluate ({})",
            lambda_owner(&class)
        ));
        Ok(Some(Requirement::Predicate(Value::Ref(Some(class)))))
    }

    /// An argument node's type (see the module docs).
    fn argument_kind(
        &mut self,
        env: &mut JNIEnv<'_>,
        ty: &JObject<'_>,
    ) -> Result<ArgumentKind, String> {
        if ty.is_null() {
            self.out.gap("an argument node with no type".into());
            return Ok(ArgumentKind::Unmodelled("null".into()));
        }
        let class = class_name(env, ty)?;
        let int = |env: &mut JNIEnv<'_>, name: &str| {
            env.call_method(ty, name, "()I", &[])
                .and_then(|v| v.i())
                .map_err(|_| java_failure(env, name))
        };
        let kind = match class.as_str() {
            "com.mojang.brigadier.arguments.BoolArgumentType" => ArgumentKind::Bool,
            "com.mojang.brigadier.arguments.IntegerArgumentType" => ArgumentKind::Integer {
                min: int(env, "getMinimum")?,
                max: int(env, "getMaximum")?,
            },
            "com.mojang.brigadier.arguments.LongArgumentType" => {
                let mut long = |name: &str| {
                    env.call_method(ty, name, "()J", &[])
                        .and_then(|v| v.j())
                        .map_err(|_| name.to_owned())
                };
                let (min, max) = (long("getMinimum"), long("getMaximum"));
                ArgumentKind::Long {
                    min: min.map_err(|name| java_failure(env, &name))?,
                    max: max.map_err(|name| java_failure(env, &name))?,
                }
            }
            "com.mojang.brigadier.arguments.FloatArgumentType" => {
                let mut float = |name: &str| {
                    env.call_method(ty, name, "()F", &[])
                        .and_then(|v| v.f())
                        .map_err(|_| name.to_owned())
                };
                let (min, max) = (float("getMinimum"), float("getMaximum"));
                ArgumentKind::Float {
                    min: min.map_err(|name| java_failure(env, &name))?,
                    max: max.map_err(|name| java_failure(env, &name))?,
                }
            }
            "com.mojang.brigadier.arguments.DoubleArgumentType" => {
                let mut double = |name: &str| {
                    env.call_method(ty, name, "()D", &[])
                        .and_then(|v| v.d())
                        .map_err(|_| name.to_owned())
                };
                let (min, max) = (double("getMinimum"), double("getMaximum"));
                ArgumentKind::Double {
                    min: min.map_err(|name| java_failure(env, &name))?,
                    max: max.map_err(|name| java_failure(env, &name))?,
                }
            }
            "com.mojang.brigadier.arguments.StringArgumentType" => {
                let string_type = call_object(
                    env,
                    ty,
                    "getType",
                    "()Lcom/mojang/brigadier/arguments/StringArgumentType$StringType;",
                )?;
                match call_string(env, &string_type, "name")?.as_str() {
                    "SINGLE_WORD" => ArgumentKind::Word,
                    "QUOTABLE_PHRASE" => ArgumentKind::Quoted,
                    "GREEDY_PHRASE" => ArgumentKind::Greedy,
                    other => ArgumentKind::Unmodelled(format!("StringArgumentType {other}")),
                }
            }
            _ => match bridge::linked_value(env, ty)? {
                Some(value) => {
                    bridge::try_with(|state| state.backend.host().command_argument_kind(&value))
                        .map_err(|fail| format!("{fail:?}"))?
                }
                None => ArgumentKind::Unmodelled(class.replace('.', "/")),
            },
        };
        if let ArgumentKind::Unmodelled(what) = &kind {
            self.out
                .gap(format!("an argument type Decaf doesn't model ({what})"));
        }
        Ok(kind)
    }
}

/// The gap a node of `class` is counted under: not Brigadier's literal or argument node.
fn other_class(class: &str) -> String {
    format!("a command node of a class Decaf can't read ({class}), left out")
}

/// `object.name()`, a `String` that is never null (a class's or an enum constant's name): a
/// null fails the walk, never reads as a value.
fn call_string(env: &mut JNIEnv<'_>, object: &JObject<'_>, name: &str) -> Result<String, String> {
    call_nullable_string(env, object, name)?.ok_or_else(|| format!("{name}() answered null"))
}

/// `object.name()`, a `String`, `None` for Java's `null` (r5 re-review m4: a null node name is
/// counted where it is read, never read as `""`).
fn call_nullable_string(
    env: &mut JNIEnv<'_>,
    object: &JObject<'_>,
    name: &str,
) -> Result<Option<String>, String> {
    let text = call_object(env, object, name, "()Ljava/lang/String;")?;
    if text.is_null() {
        return Ok(None);
    }
    let read: String = env
        .get_string((&text).into())
        .map_err(|e| e.to_string())?
        .into();
    let _ = env.delete_local_ref(text);
    Ok(Some(read))
}

/// `object.name()`, an object.
fn call_object<'l>(
    env: &mut JNIEnv<'l>,
    object: &JObject<'_>,
    name: &str,
    descriptor: &str,
) -> Result<JObject<'l>, String> {
    call_with(env, object, name, descriptor, &[])
}

/// `object.name(arguments)`, an object.
fn call_with<'l>(
    env: &mut JNIEnv<'l>,
    object: &JObject<'_>,
    name: &str,
    descriptor: &str,
    arguments: &[JValue<'_, '_>],
) -> Result<JObject<'l>, String> {
    env.call_method(object, name, descriptor, arguments)
        .and_then(|v| v.l())
        .map_err(|_| java_failure(env, name))
}

/// `object.getClass().getName()`.
fn class_name(env: &mut JNIEnv<'_>, object: &JObject<'_>) -> Result<String, String> {
    let class = call_object(env, object, "getClass", "()Ljava/lang/Class;")?;
    call_string(env, &class, "getName")
}

/// A lambda's class up to `$$Lambda` (its address changes from run to run), or the whole name.
fn lambda_owner(class: &str) -> &str {
    match class.find("$$Lambda") {
        Some(at) => &class[..at + "$$Lambda".len()],
        None => class,
    }
}

/// The Java exception a call left pending, cleared, as the walk's failure.
fn java_failure(env: &mut JNIEnv<'_>, what: &str) -> String {
    format!("{what}: {}", crate::java_error(env))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lambda_is_named_by_its_owner() {
        assert_eq!(
            lambda_owner("a.B$$Lambda/0x00007f3c1c4a2b10"),
            "a.B$$Lambda"
        );
        assert_eq!(lambda_owner("a.B$Provider"), "a.B$Provider");
    }

    fn node(kind: NodeKind, children: &[usize], command: Option<i32>) -> TreeNode {
        TreeNode {
            kind,
            children: children.to_vec(),
            command: command.map(Value::Int),
            requirement: None,
            redirect: None,
            modifier: false,
            fork: false,
            suggests: None,
        }
    }

    /// `/kiwi eval <expression>`, as Kiwi registers it.
    fn kiwi() -> CommandTree {
        let literal = |name: &str| NodeKind::Literal(name.into());
        let expression = NodeKind::Argument {
            name: "expression".into(),
            kind: ArgumentKind::Greedy,
        };
        let mut nodes = vec![
            node(NodeKind::Root, &[1], None),
            node(literal("kiwi"), &[2], None),
            node(literal("eval"), &[3], Some(0)),
            node(expression, &[], Some(1)),
        ];
        nodes[2].requirement = Some(Requirement::Level(2));
        CommandTree { nodes }
    }

    fn path(tree: &CommandTree, command: usize) -> Result<Vec<usize>, String> {
        let literals = ["kiwi".to_owned(), "eval".to_owned()];
        let arguments = [("expression".to_owned(), "1".to_owned())];
        let call = CommandCall {
            command,
            input: "kiwi eval 1",
            literals: &literals,
            arguments: if command == 0 { &[] } else { &arguments },
        };
        permitted_path(tree, &call)
    }

    #[test]
    fn a_command_is_reached_by_its_one_path() {
        assert_eq!(path(&kiwi(), 1), Ok(vec![1, 2, 3]));
        assert_eq!(path(&kiwi(), 0), Ok(vec![1, 2]));
        assert!(path(&kiwi(), 2).is_err());
        assert!(path(&kiwi(), usize::MAX).is_err());
        assert!(path(&CommandTree::default(), 0).is_err());
    }

    #[test]
    fn what_a_run_cannot_carry_is_refused_anywhere_on_the_path() {
        type Change = fn(&mut CommandTree);
        let changes: [(&str, Change); 11] = [
            ("redirect or fork", |t| t.nodes[1].redirect = Some(0)),
            ("redirect or fork", |t| t.nodes[2].modifier = true),
            ("redirect or fork", |t| t.nodes[3].fork = true),
            ("predicate", |t| {
                t.nodes[1].requirement = Some(Requirement::Predicate(Value::Ref(None)));
            }),
            ("no source has", |t| {
                t.nodes[2].requirement = Some(Requirement::Level(NOBODY));
            }),
            ("not a Brigadier string", |t| {
                t.nodes[3].kind = NodeKind::Argument {
                    name: "expression".into(),
                    kind: ArgumentKind::Bool,
                };
            }),
            ("exactly one path", |t| t.nodes[1].children.push(3)),
            // Reached from nowhere: only a redirect's target.
            ("exactly one path", |t| t.nodes[0].children.clear()),
            ("no one node", |t| t.nodes[1].command = Some(Value::Int(1))),
            ("literals", |t| {
                t.nodes[2].kind = NodeKind::Literal("calc".into());
            }),
            ("arguments", |t| {
                t.nodes[3].kind = NodeKind::Argument {
                    name: "other".into(),
                    kind: ArgumentKind::Greedy,
                };
            }),
        ];
        for (why, change) in changes {
            let mut tree = kiwi();
            change(&mut tree);
            let refused = path(&tree, 1).unwrap_err();
            assert!(refused.contains(why), "{why}: {refused}");
        }
        // A cycle that never meets the root.
        let mut tree = kiwi();
        tree.nodes[0].children.clear();
        tree.nodes[3].children.push(1);
        assert!(path(&tree, 1).unwrap_err().contains("cycle"));
    }
}
