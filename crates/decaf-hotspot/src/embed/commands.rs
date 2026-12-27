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

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use horizon_native_java::Value;
use horizon_native_java::brigadier::{
    ArgumentKind, CommandTree, NodeKind, Requirement, TreeNode, requirement_of,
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
            gaps,
        } = self;
        drop(commands);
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
    Ok(walk.out)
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
    env.call_method(object, name, descriptor, &[])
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
}
