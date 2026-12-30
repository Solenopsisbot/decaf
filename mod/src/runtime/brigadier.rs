//! Commands a jar registers through Brigadier, recorded as a typed tree and
//! run later with a bounded `CommandContext`.
//!
//! A Fabric mod registers its commands in a `CommandRegistrationCallback`
//! (`dispatcher.register(Commands.literal("x").then(...).executes(...))`), a
//! NeoForge/Forge mod in a `RegisterCommandsEvent` listener. Both are game
//! listeners (`events.rs`, [`crate::runtime::events::GameEvent::RegisterCommands`]): the
//! game fires them when its server builds the command tree and hands the
//! callback the bounded dispatcher marker this module answers.
//!
//! # The tree
//!
//! Brigadier's own semantics, on an arena of node ids instead of Java objects,
//! so the sharing and merging of a real dispatcher are kept exactly:
//!
//! - `then(builder)` builds the child *at that call* into the builder's
//!   argument container, merging a same-named child (`CommandNode.addChild`:
//!   the newer command wins, grandchildren merge recursively);
//! - `build()` makes a fresh node whose children are the container's (shared,
//!   not copied), and `register` adds it under the root the same way and
//!   returns the built node, not the merged one;
//! - `executes`/`requires`/`redirect`/`fork`/`suggests` keep their argument as
//!   a callback marker. Nothing runs at registration.
//!
//! [`StdHost::command_tree`] snapshots what the root reaches as a
//! [`CommandTree`] the game merges into its own.
//!
//! # Running a command
//!
//! [`NativeJar::run_command`] runs a node's `Command.run(CommandContext)` with
//! a `CommandContext` marker whose `getArgument`/`StringArgumentType.getString`
//! /`EntityArgument.getPlayer`... answer the values the game parsed, and whose
//! `getSource()` is a `CommandSourceStack` stand-in: `sendSuccess`,
//! `sendFailure`, `sendSystemMessage` and a player's `sendSystemMessage` are
//! collected as [`CommandMessage`]s for the game to deliver, `permissions()`
//! answers the source's operator level, `getPlayer`/`getServer`/`getLevel`
//! answer the event façade's markers (`events.rs`), so a player marker answers
//! its name and UUID there. The run is strict: any call outside the modelled
//! surface refuses the run ([`CommandOutcome::Refused`]) instead of carrying on
//! with an invented value.
//!
//! # Permissions (26.3)
//!
//! 26.3 replaced `hasPermission(int)` with permission sets. The façade models
//! the level-based subset vanilla's own commands use: `Commands.LEVEL_*` and
//! `Commands.hasPermission(check)` (a level predicate), `Permissions.COMMANDS_*`
//! and `new Permission.HasCommandLevel(PermissionLevel.X)`, `source
//! .permissions().hasPermission(permission)`, `LevelBasedPermissionSet` and
//! `PermissionLevel`; plus fabric-permissions-api's `Permissions.check`/
//! `require`, answered as the library does without a permissions provider (the
//! fallback level or default). A `requires` lambda keeps its marker:
//! [`NativeJar::requirement_level`] classifies it for the tree the clients get,
//! and the game evaluates it again with the real source before running.

use std::{collections::BTreeMap, sync::Arc};

use crate::runtime::{
    ExecutionBudget, MethodRef, NativeError, NativeJar, StdHost, Value, arg_count, boolean_value,
    component_value,
    events::{EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent},
    expect_ref, expect_string,
    host_brigadier::{self as handles, PERMISSION_SET, REQUIRES},
    host_ref::HostKind,
    identifier_value, return_desc, stable_hash, uuid_value,
};

/// Concrete result of the pinned vanilla registration factory.
pub const PROVIDER_CHECK: &str = "net/minecraft/server/permissions/PermissionProviderCheck";
const COMMAND_SELECTION: &str = "net/minecraft/commands/Commands$CommandSelection";
const SYNTAX_EXCEPTION: &str = "com/mojang/brigadier/exceptions/CommandSyntaxException";
const PERMISSION_LEVEL: &str = "net/minecraft/server/permissions/PermissionLevel";
const PERMISSION_LEVELS: [&str; 5] = ["ALL", "MODERATORS", "GAMEMASTERS", "ADMINS", "OWNERS"];
/// `net.minecraft.ChatFormatting`'s constants (26.3), in declaration order.
const CHAT_FORMATTING: [&str; 22] = [
    "BLACK",
    "DARK_BLUE",
    "DARK_GREEN",
    "DARK_AQUA",
    "DARK_RED",
    "DARK_PURPLE",
    "GOLD",
    "GRAY",
    "DARK_GRAY",
    "BLUE",
    "GREEN",
    "AQUA",
    "RED",
    "LIGHT_PURPLE",
    "YELLOW",
    "WHITE",
    "OBFUSCATED",
    "BOLD",
    "STRIKETHROUGH",
    "UNDERLINE",
    "ITALIC",
    "RESET",
];
/// A requirement no source meets (fabric-permissions-api's `require(perm,
/// false)` without a provider). One past the owners' level.
pub const NOBODY: u8 = 5;

/// Nodes, builders and argument types one host may hold. A real mod builds a
/// few hundred nodes; past this the registration refuses rather than growing
/// host state without bound.
const MAX_NODES: usize = 8192;
const MAX_BUILDERS: usize = 8192;
const MAX_ARGUMENT_TYPES: usize = 2048;
/// Messages one command run may queue, and exception types one host may name.
const MAX_MESSAGES: usize = 256;
const MAX_EXCEPTION_TYPES: usize = 1024;
/// How deep a `CommandNode.addChild` merge may recurse.
const MAX_MERGE_DEPTH: usize = 64;
/// How many finished runs a kept context or source still answers for; an
/// older one is counted.
const MAX_KEPT_RUNS: usize = 32;

/// What an argument node parses, as the jar asked for it.
#[derive(Clone, Debug, PartialEq)]
pub enum ArgumentKind {
    Bool,
    Integer {
        min: i32,
        max: i32,
    },
    Long {
        min: i64,
        max: i64,
    },
    Float {
        min: f32,
        max: f32,
    },
    Double {
        min: f64,
        max: f64,
    },
    /// `StringArgumentType.word()`.
    Word,
    /// `StringArgumentType.string()`: a word or a quoted phrase.
    Quoted,
    /// `StringArgumentType.greedyString()`.
    Greedy,
    Entity {
        single: bool,
        players: bool,
    },
    GameProfile,
    BlockPos,
    ColumnPos,
    Vec3 {
        center: bool,
    },
    Vec2,
    Identifier,
    Uuid,
    Dimension,
    Item,
    BlockState,
    Component,
    Message,
    GameMode,
    Time {
        min: i32,
    },
    /// `ResourceArgument.resource(context, key)` (`tag: false`) or
    /// `ResourceOrTagArgument.resourceOrTag` over the registry `registry`
    /// (`minecraft:worldgen/biome`).
    Resource {
        registry: String,
        tag: bool,
    },
    HexColor,
    /// A type the façade does not model (a mod's own `ArgumentType` class or
    /// an unlisted vanilla one), by the class or factory that made it.
    Unmodelled(String),
}

/// The requirement a `requires(predicate)` argument stands for, as [`StdHost::command_tree`]
/// reads it: [`Requirement::Level`] for a permission check the host answered
/// (`Commands.hasPermission(Commands.LEVEL_GAMEMASTERS)`), else a predicate. An engine whose
/// Brigadier tree is the real one (HotSpot: H10 in-game round 4) reads its nodes' requirements
/// through it.
pub fn requirement_of(value: &Value) -> Requirement {
    BrigadierState::requirement(value)
}

/// One node's kind.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    Root,
    Literal(String),
    Argument { name: String, kind: ArgumentKind },
}

impl NodeKind {
    /// `CommandNode.getName`.
    pub fn name(&self) -> &str {
        match self {
            NodeKind::Root => "",
            NodeKind::Literal(name) | NodeKind::Argument { name, .. } => name,
        }
    }
}

/// A node's `requires` predicate.
#[derive(Clone, Debug, PartialEq)]
pub enum Requirement {
    /// An operator level (`Commands.hasPermission(Commands.LEVEL_GAMEMASTERS)`):
    /// a source of that level or higher may use it. [`NOBODY`] for none.
    Level(u8),
    /// A jar predicate (`source -> source.permissions().hasPermission(...)`).
    Predicate(Value),
}

/// One node of a recorded tree.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeNode {
    pub kind: NodeKind,
    /// Child node ids, in registration order.
    pub children: Vec<usize>,
    /// The `Command` callback marker run when parsing ends here.
    pub command: Option<Value>,
    pub requirement: Option<Requirement>,
    /// The node this one redirects to (`redirect`, `fork`).
    pub redirect: Option<usize>,
    /// A `fork` or a redirect with a modifier: the source changes on the way,
    /// which the game does not model.
    pub modifier: bool,
    /// `CommandNode.isFork`: a `fork`, or a `forward` with `fork` true (a
    /// `redirect` with a modifier is `forward(target, modifier, false)`).
    pub fork: bool,
    /// A custom `SuggestionProvider` (`suggests`).
    pub suggests: Option<Value>,
}

impl TreeNode {
    fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            children: Vec::new(),
            command: None,
            requirement: None,
            redirect: None,
            modifier: false,
            fork: false,
            suggests: None,
        }
    }
}

/// What a dispatcher's root reaches: node 0 is the root, ids index `nodes`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandTree {
    pub nodes: Vec<TreeNode>,
}

impl CommandTree {
    /// The root's children: one per command the jar registered.
    pub fn roots(&self) -> impl Iterator<Item = (usize, &TreeNode)> {
        self.nodes
            .first()
            .into_iter()
            .flat_map(|root| root.children.iter())
            .map(|&id| (id, &self.nodes[id]))
    }
}

/// An `ArgumentBuilder` the jar is still chaining.
#[derive(Clone, Debug)]
struct Builder {
    /// The node `build()` makes.
    template: TreeNode,
    /// Brigadier's builder keeps its arguments in a `RootCommandNode`, so
    /// `then` merges same-named children; this is that container's id.
    arguments: usize,
}

/// The Brigadier state of one host: the arena every built node lives in, the
/// builders being chained, the argument types, and the running command.
#[derive(Clone, Debug, Default)]
pub struct BrigadierState {
    nodes: Vec<TreeNode>,
    /// The server dispatcher's root, once something touched it: the tree
    /// [`StdHost::command_tree`] reads.
    root: Option<usize>,
    /// The client dispatcher's root (a client command API's, `host_brigadier::client_dispatcher`),
    /// once something touched it. Its own tree, as in the game: Fabric's `ClientCommandManager`
    /// dispatcher is not the server's `Commands` dispatcher, so neither sees the other's nodes.
    client_root: Option<usize>,
    builders: BTreeMap<usize, Builder>,
    next_builder: usize,
    arguments: Vec<ArgumentKind>,
    /// Levels of `new Permission.HasCommandLevel(level)` and `new
    /// PermissionCheck.Require(permission)` objects, by object marker.
    permission_objects: BTreeMap<String, u8>,
    /// One origin per resolved declaration in this host. The game classes live
    /// across server restarts. A new host starts with no cached constants.
    permission_constants: Vec<(MethodRef, Value)>,
    /// Messages of `new SimpleCommandExceptionType(message)`, by marker.
    /// A `SimpleCommandExceptionType`'s message object, read when an
    /// exception is made (Java keeps the `Message` and reads it then).
    exception_types: BTreeMap<String, Value>,
    /// The text each `CommandSyntaxException` this host raised or created
    /// carries, by its message, so the outcome keeps a translation key.
    exception_texts: BTreeMap<String, CommandText>,
    next_exception: usize,
    /// The serial the next command run (or requirement check) takes: its
    /// context's and sources' handles hold it, so an object kept from an
    /// earlier run is never the running one's.
    next_run: usize,
    exec: Option<Box<Execution>>,
    /// What the last [`MAX_KEPT_RUNS`] runs named (their invocation and
    /// sources), so a context or source a jar kept answers for its own run,
    /// as the Java object does.
    kept: std::collections::VecDeque<KeptRun>,
}

/// What one finished run named.
#[derive(Clone, Debug)]
struct KeptRun {
    run: usize,
    invocation: Option<CommandInvocation>,
    sources: Vec<CommandSource>,
}

/// One command dispatch: the requirement checks and the run of one command
/// for one source. Brigadier checks `requires` while parsing with the very
/// `CommandSourceStack` it then runs the command with, so every check and the
/// run of one dispatch see one source object
/// ([`NativeJar::check_requirement_in`], [`NativeJar::run_command_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandDispatch(usize);

/// Public static final declarations verified in Fabric 26.3 shim facts
/// (fdcd7c055). A shared operator level is no evidence of an alias.
/// `Permissions.<clinit>` stores a `new HasCommandLevel` of its own in each of
/// its two fields here.
pub(crate) fn permission_constant_descriptor(r: &MethodRef) -> Option<&'static str> {
    match (r.owner.as_str(), r.name.as_str()) {
        (
            "net/minecraft/commands/Commands",
            "LEVEL_GAMEMASTERS" | "LEVEL_ADMINS" | "LEVEL_OWNERS",
        ) => Some("Lnet/minecraft/server/permissions/PermissionCheck;"),
        (
            "net/minecraft/server/permissions/Permissions",
            "COMMANDS_GAMEMASTER" | "COMMANDS_OWNER",
        ) => Some("Lnet/minecraft/server/permissions/Permission;"),
        _ => None,
    }
}

impl BrigadierState {
    pub(crate) fn holds_permission(&self, handle: &crate::runtime::HostRef) -> bool {
        self.permission_constants.iter().any(|(_, value)| {
            matches!(value, Value::Host(held) if held.same_object(handle) == Some(true))
        })
    }

    /// The server stopped (`StdHost::end_server`): the next server's `Commands` builds a new
    /// dispatcher, so its tree starts at a new root, and no run of the stopped server is
    /// running or kept (their contexts and sources were the server's,
    /// `host_brigadier::is_servers`). The arena, the builders, the argument types, the
    /// permission and exception objects and the serials stay: a node's id is never reused, so
    /// a node a mod kept from the stopped server's tree is still that node, never one of the
    /// next tree's, and the next run's serial is never an old run's.
    ///
    /// The client dispatcher's tree is the client connection's, not the server's: it stays.
    pub(crate) fn end_server(&mut self) {
        self.root = None;
        self.retire_runs();
    }

    // Finished contexts and sources can still ask for their server. Keep
    // run serials unique, but never resolve an old run in another attempt.
    pub(crate) fn retire_runs(&mut self) {
        self.exec = None;
        self.kept.clear();
    }

    /// A new client connection: Fabric's `ClientPacketListenerMixin` builds a new
    /// `CommandDispatcher` on each login before `ClientCommandRegistrationCallback` fires, so the
    /// next client registration starts a new tree. The old connection's nodes stay in the arena
    /// for whoever still holds them (re-review MA4).
    pub(crate) fn new_client_connection(&mut self) {
        self.client_root = None;
    }
}

impl StdHost {
    /// A new command dispatch on this host.
    pub fn command_dispatch(&mut self) -> CommandDispatch {
        CommandDispatch(self.brigadier.new_run())
    }
}

/// The source a command runs as (`CommandSourceStack`).
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSource {
    /// `getTextName`: the player's name, `Server` for the console.
    pub name: String,
    /// Operator level 0..=4.
    pub level: u8,
    /// The player, when a player runs it.
    pub player: Option<u128>,
    /// Dimension id `getLevel` answers, or `None` when the source's level is unknown: a player
    /// whose dimension the host cannot read. `getLevel` then goes through the unknown-host-call
    /// path instead of answering a wrong level.
    pub dimension: Option<String>,
}

/// One parsed argument value, as the game resolved it.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandArgument {
    Bool(bool),
    Int(i32),
    Long(i64),
    /// A `float` (already rounded to `f32`) or a `double`.
    Float(f64),
    Double(f64),
    Str(String),
    /// A players-only selector (`EntityArgument.player()`/`players()`), as the game resolved
    /// it, in selection order.
    Players(Vec<u128>),
    /// An any-entity selector (`EntityArgument.entity()`/`entities()`), as the game resolved
    /// it, in selection order; the players among them are [`SelectedEntity::Player`].
    Entities(Vec<SelectedEntity>),
    BlockPos([i32; 3]),
    Identifier(String),
    Uuid(u128),
    /// A dimension id.
    Dimension(String),
}

/// One entity an any-entity selector picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectedEntity {
    /// An online player, by UUID: the `game/player/<uuid>` the façade answers.
    Player(u128),
    /// Any other entity, by its network id (`Entity.getId`).
    Entity(i32),
}

/// One run of one command.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandInvocation {
    /// The whole command line, without its slash (`CommandContext.getInput`).
    pub input: String,
    pub source: CommandSource,
    /// The arguments of the context that runs, by name.
    pub arguments: Vec<(String, CommandArgument)>,
}

/// Text a command produced: a literal, or a translation key, or a whole
/// component with style and translation arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandText {
    /// The literal, the key, or for a [`Self::component`] its plain text.
    pub text: String,
    pub translate: bool,
    /// Vanilla's component JSON when the command built more than a bare text
    /// or key (`facade_text.rs`): colours, decorations, `with` arguments,
    /// siblings. The game shows this one when it is set.
    pub component: Option<String>,
}

impl CommandText {
    fn key(key: &str) -> Self {
        Self {
            text: key.to_owned(),
            translate: true,
            component: None,
        }
    }

    /// The text of a component as it is now (`host_component.rs`: its
    /// state in `states`, read when the message is sent), or a string's own
    /// text. `None` for a component no read can resolve (past the bound or
    /// a cycle): the caller counts it rather than sending other text.
    pub(crate) fn of(value: &Value, states: &crate::runtime::host_component::States) -> Option<Self> {
        let json = crate::runtime::facade_text::json_now(value, Some(states));
        if json.is_none() && crate::runtime::host_component::is_component(value) {
            return None;
        }
        Some(Self::resolved(value, json))
    }

    fn resolved(value: &Value, json: Option<serde_json::Value>) -> Self {
        if let Some(key) = json.as_ref().and_then(crate::runtime::host_component::bare_key) {
            return Self::key(&key);
        }
        if let Some(text) = json.as_ref().and_then(crate::runtime::host_component::bare_literal) {
            return Self {
                text,
                translate: false,
                component: None,
            };
        }
        if let Some(json) = json {
            return Self {
                text: crate::runtime::facade_text::plain(&json),
                translate: false,
                component: Some(json.to_string()),
            };
        }
        Self {
            text: expect_string(value).to_owned(),
            translate: false,
            component: None,
        }
    }
}

/// Where a message goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    /// `sendSuccess(supplier, broadcastToAdmins)`.
    Success { broadcast: bool },
    /// `sendFailure`.
    Failure,
    /// `source.sendSystemMessage`.
    System,
    /// `player.sendSystemMessage`, to that player.
    Player(u128),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandMessage {
    pub kind: MessageKind,
    pub text: CommandText,
}

/// How a command run ended.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandOutcome {
    /// `Command.run` returned this result.
    Returned(i32),
    /// It threw a `CommandSyntaxException`: vanilla shows its message.
    Syntax(CommandText),
    /// The façade does not model what it reached, or the interpreter refused
    /// it (the reason, for the log); the player sees vanilla's
    /// `command.failed`.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandRun {
    pub outcome: CommandOutcome,
    /// What the command said, in order, up to its end.
    pub messages: Vec<CommandMessage>,
}

/// A message as the command queued it, its text read when it was sent (a
/// `sendSuccess` supplier runs inside the call, `Runtime::invoke_send_success`).
#[derive(Clone, Debug)]
enum Pending {
    Text(CommandMessage),
}

#[derive(Clone, Debug)]
struct Execution {
    /// The run's serial ([`BrigadierState::new_run`]).
    run: usize,
    invocation: Option<CommandInvocation>,
    /// The sources this execution named: 0 is the one the command runs as.
    sources: Vec<CommandSource>,
    pending: Vec<Pending>,
}

/// What an embedder's command run ([`StdHost::open_command_source`]) puts back when it ends.
/// Dropping it closes nothing: hand it to [`StdHost::close_command_source`].
#[must_use = "the command stays open until close_command_source"]
#[derive(Debug)]
pub struct OpenCommand {
    run: usize,
    marks: crate::runtime::heap::CallLogMark,
    outer: Option<Box<EventFiring>>,
}

const SOURCE_STACK: &str = "net/minecraft/commands/CommandSourceStack";
/// `CommandSourceStack.sendSuccess`'s descriptor.
pub const SEND_SUCCESS: &str = "(Ljava/util/function/Supplier;Z)V";

/// A run whose Java code the embedder executes itself (Decaf's HotSpot engine). The
/// interpreter's own runs are [`NativeJar::run_command`]'s.
impl StdHost {
    /// Open a run for `source` and answer its `CommandSourceStack` handle, a new object for
    /// every run. The host answers in the command's firing until the run is closed.
    ///
    /// Only one run is open at a time: a command that runs another one is not modelled.
    pub fn open_command_source(
        &mut self,
        source: CommandSource,
        facade: Arc<EventFacade>,
    ) -> Result<(OpenCommand, Value), NativeError> {
        if self.brigadier.exec.is_some() {
            return Err(NativeError::Metadata(
                "brigadier: a command is already running".into(),
            ));
        }
        let run = self.brigadier.new_run();
        let value = handles::source(run, 0);
        // The handle's index is clamped, so past the bound two runs would share an object.
        if handles::source_of(&value) != Some((run, 0)) {
            return Err(NativeError::Metadata("brigadier: too many runs".into()));
        }
        let context = EventContext {
            level: source.dimension.clone(),
            player: source.player,
            ..EventContext::default()
        };
        let marks = self.call_log_mark();
        let outer = self.game_event.replace(Box::new(EventFiring::new(
            GameEvent::RegisterCommands,
            facade,
            context,
        )));
        self.brigadier.exec = Some(Box::new(Execution {
            run,
            invocation: None,
            sources: vec![source],
            pending: Vec::new(),
        }));
        self.refresh_player_views();
        Ok((OpenCommand { run, marks, outer }, value))
    }

    /// End the run and answer what it sent, in order. Its source names nothing afterwards:
    /// unlike the interpreter's runs it is not kept, so a source a mod held on to is unknown.
    ///
    /// Refused when the run is no longer open (its server ended or restarted meanwhile). The
    /// host's firing is then the new server's and stays as it is, and the messages are gone.
    pub fn close_command_source(
        &mut self,
        open: OpenCommand,
    ) -> Result<Vec<CommandMessage>, NativeError> {
        if self
            .brigadier
            .exec()
            .is_none_or(|exec| exec.run != open.run)
        {
            return Err(NativeError::Metadata(
                "brigadier: the command's server ended before it did".into(),
            ));
        }
        let exec = self.brigadier.exec.take();
        self.game_event = open.outer;
        self.refresh_player_views();
        self.rewind_call_log(open.marks);
        Ok(exec
            .map(|exec| exec.pending)
            .unwrap_or_default()
            .into_iter()
            .map(|Pending::Text(message)| message)
            .collect())
    }

    /// Whether `handle` is the source of the run that is open now.
    pub fn owns_command_source(&self, handle: &crate::runtime::HostRef) -> bool {
        let value = Value::Host(handle.clone());
        self.brigadier.is_running_source(&value) && self.brigadier.source(&value).is_some()
    }

    /// Queue `source.sendFailure(message)`, or answer `false` having changed nothing: the caller
    /// must then count and refuse the call.
    ///
    /// Accepted only for the open run's own source and an unstyled literal without siblings.
    /// 26.3's method (javap) sends `Component.empty().append(message).withStyle(RED)` unless
    /// `silent` is set or the source rejects failures. The game applies all three when the
    /// embedder delivers the [`MessageKind::Failure`]; a source made for a dispatch is never
    /// silent, and only the `with*` methods, which stay counted, make another one.
    pub fn send_command_failure(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> bool {
        if r.owner != SOURCE_STACK
            || r.name != "sendFailure"
            || r.descriptor != "(Lnet/minecraft/network/chat/Component;)V"
        {
            return false;
        }
        let [message] = args else {
            return false;
        };
        self.running_source_sends(r, receiver)
            && self.queue_command_literal(message, MessageKind::Failure)
    }

    /// Whether `source.sendSuccess(supplier, broadcast)` is a call [`Self::send_command_success`]
    /// may finish. Asked before the supplier runs; changes nothing.
    ///
    /// Only without the broadcast. `broadcastToAdmins` reads the display name, two game rules and
    /// the player list, and a Mixin may change any of them.
    pub fn admits_command_success(&self, r: &MethodRef, receiver: &Value, broadcast: bool) -> bool {
        r.owner == SOURCE_STACK
            && r.name == "sendSuccess"
            && r.descriptor == SEND_SUCCESS
            && !broadcast
            && self.running_source_sends(r, receiver)
    }

    /// Queue the text a `sendSuccess(supplier, false)` got from its supplier, or answer `false`
    /// having changed nothing: the caller must then count and refuse the call.
    ///
    /// Accept a literal only if its full style is represented by the outgoing component.
    /// The game asks the source whether it is silent and accepts
    /// successes when the embedder delivers the [`MessageKind::Success`]. The supplier has run by
    /// then, so the caller owes that running it can't be noticed.
    pub fn send_command_success(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        message: &Value,
    ) -> bool {
        self.admits_command_success(r, receiver, false)
            && self.queue_command_literal(message, MessageKind::Success { broadcast: false })
    }

    /// Whether `receiver` is the open run's own source and `r`, one of its `send*` methods, runs
    /// as in 26.3: a selected Mixin that runs in it, or may store what it reads, changes it.
    fn running_source_sends(&self, r: &MethodRef, receiver: &Value) -> bool {
        matches!(receiver, Value::Host(handle) if self.owns_command_source(handle))
            && self.game_method_unselected(SOURCE_STACK, &r.name, &r.descriptor)
            && self.source_silent_kept()
            && self.game_final_field_kept(
                SOURCE_STACK,
                "source",
                "Lnet/minecraft/commands/CommandSource;",
            )
    }

    /// Queue a literal without siblings. Only success replies can include a style.
    fn queue_command_literal(&mut self, message: &Value, kind: MessageKind) -> bool {
        let text = match kind {
            MessageKind::Success { broadcast: false } => self.styled_literal(message),
            MessageKind::Failure => {
                // Error delivery only supports an unstyled literal. Its colour is
                // applied by the command source.
                if crate::runtime::host_component::state_of(message, Some(&self.component_states))
                    .is_none_or(|state| state.style.is_some())
                {
                    return false;
                }
                CommandText::of(message, &self.component_states)
                    .filter(|t| !t.translate && t.component.is_none())
            }
            _ => None,
        };
        let Some(text) = text else { return false };
        self.brigadier
            .queue(Pending::Text(CommandMessage { kind, text }))
            .is_ok()
    }
}

fn marker(text: String) -> Value {
    Value::Ref(Some(text))
}

fn level_name(level: u8) -> &'static str {
    PERMISSION_LEVELS[usize::from(level.min(4))]
}

fn permission_level_marker(level: u8) -> Value {
    marker(format!("enum/{PERMISSION_LEVEL}/{}", level_name(level)))
}

fn uuid_text(uuid: u128) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (uuid >> 96) as u32,
        (uuid >> 80) as u16,
        (uuid >> 64) as u16,
        (uuid >> 48) as u16,
        uuid & 0xffff_ffff_ffff
    )
}

/// The operator level a permission value (a handle, or a `PermissionLevel`
/// constant) stands for.
fn level_of(value: &Value) -> Option<u8> {
    if let Some((_, level)) = handles::permission_of(value) {
        return Some(level);
    }
    let name = expect_ref(value)?
        .strip_prefix("enum/")?
        .strip_prefix(PERMISSION_LEVEL)?
        .strip_prefix('/')?;
    PERMISSION_LEVELS
        .iter()
        .position(|n| *n == name)
        .map(|at| at as u8)
}

/// A host-raised `CommandSyntaxException` the jar can catch.
fn syntax_error(message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: SYNTAX_EXCEPTION.into(),
        message: Some(message.to_owned()),
        frame: None,
    }
}

fn int_arg(args: &[Value], at: usize) -> Option<i32> {
    match args.get(at)? {
        Value::Int(v) => Some(*v),
        _ => None,
    }
}

fn float_arg(args: &[Value], at: usize) -> Option<f64> {
    match args.get(at)? {
        Value::Float(v) => Some(*v),
        Value::Int(v) => Some(f64::from(*v)),
        _ => None,
    }
}

fn long_arg(args: &[Value], at: usize) -> Option<i64> {
    match args.get(at)? {
        Value::Long(v) => Some(*v),
        Value::Int(v) => Some(i64::from(*v)),
        _ => None,
    }
}

/// The argument type a vanilla or Brigadier static factory makes, if the
/// façade models it.
fn argument_factory(r: &MethodRef, args: &[Value]) -> Option<ArgumentKind> {
    let owner = r.owner.as_str();
    let class = owner.rsplit('/').next()?;
    let brigadier = owner.starts_with("com/mojang/brigadier/arguments/");
    let vanilla = owner.starts_with("net/minecraft/commands/arguments/");
    if !brigadier && !vanilla {
        return None;
    }
    Some(match (class, r.name.as_str()) {
        ("BoolArgumentType", "bool") => ArgumentKind::Bool,
        ("IntegerArgumentType", "integer") => ArgumentKind::Integer {
            min: int_arg(args, 0).unwrap_or(i32::MIN),
            max: int_arg(args, 1).unwrap_or(i32::MAX),
        },
        ("LongArgumentType", "longArg") => ArgumentKind::Long {
            min: long_arg(args, 0).unwrap_or(i64::MIN),
            max: long_arg(args, 1).unwrap_or(i64::MAX),
        },
        ("FloatArgumentType", "floatArg") => ArgumentKind::Float {
            min: float_arg(args, 0).map_or(f32::MIN, |v| v as f32),
            max: float_arg(args, 1).map_or(f32::MAX, |v| v as f32),
        },
        ("DoubleArgumentType", "doubleArg") => ArgumentKind::Double {
            min: float_arg(args, 0).unwrap_or(f64::MIN),
            max: float_arg(args, 1).unwrap_or(f64::MAX),
        },
        ("StringArgumentType", "word") => ArgumentKind::Word,
        ("StringArgumentType", "string") => ArgumentKind::Quoted,
        ("StringArgumentType", "greedyString") => ArgumentKind::Greedy,
        ("EntityArgument", "entity") => ArgumentKind::Entity {
            single: true,
            players: false,
        },
        ("EntityArgument", "entities") => ArgumentKind::Entity {
            single: false,
            players: false,
        },
        ("EntityArgument", "player") => ArgumentKind::Entity {
            single: true,
            players: true,
        },
        ("EntityArgument", "players") => ArgumentKind::Entity {
            single: false,
            players: true,
        },
        ("GameProfileArgument", "gameProfile") => ArgumentKind::GameProfile,
        ("BlockPosArgument", "blockPos") => ArgumentKind::BlockPos,
        ("ColumnPosArgument", "columnPos") => ArgumentKind::ColumnPos,
        ("Vec3Argument", "vec3") => ArgumentKind::Vec3 {
            center: int_arg(args, 0).is_none_or(|v| v != 0),
        },
        ("Vec2Argument", "vec2") => ArgumentKind::Vec2,
        ("IdentifierArgument", "id") => ArgumentKind::Identifier,
        ("UuidArgument", "uuid") => ArgumentKind::Uuid,
        ("DimensionArgument", "dimension") => ArgumentKind::Dimension,
        ("ItemArgument", "item") => ArgumentKind::Item,
        ("BlockStateArgument", "block") => ArgumentKind::BlockState,
        ("ComponentArgument", "textComponent") => ArgumentKind::Component,
        ("MessageArgument", "message") => ArgumentKind::Message,
        ("GameModeArgument", "gameMode") => ArgumentKind::GameMode,
        ("TimeArgument", "time") => ArgumentKind::Time {
            min: int_arg(args, 0).unwrap_or(0),
        },
        ("HexColorArgument", "hexColor") => ArgumentKind::HexColor,
        ("ResourceArgument" | "ResourceOrTagArgument", "resource" | "resourceOrTag") => {
            // The key is `Registries.X`, `ResourceKey[minecraft:root / <id>]`.
            let registry = crate::runtime::host_ids::named_id(args.get(1)?).filter(|_| {
                crate::runtime::host_ids::is_resource_key(args.get(1).unwrap_or(&Value::Ref(None)))
            })?;
            ArgumentKind::Resource {
                registry,
                tag: r.name == "resourceOrTag",
            }
        }
        _ => return None,
    })
}

impl BrigadierState {
    fn push_node(&mut self, node: TreeNode) -> Result<usize, NativeError> {
        if self.nodes.len() >= MAX_NODES {
            return Err(NativeError::Metadata(format!(
                "brigadier: more than {MAX_NODES} command nodes"
            )));
        }
        self.nodes.push(node);
        Ok(self.nodes.len() - 1)
    }

    /// The handle on node `id` (its kind and name in the key).
    fn node_value(&self, id: usize) -> Value {
        let (kind, name) = match &self.nodes[id].kind {
            NodeKind::Root => (handles::ROOT, ""),
            NodeKind::Literal(name) => (handles::LITERAL, name.as_str()),
            NodeKind::Argument { name, .. } => (handles::ARGUMENT, name.as_str()),
        };
        handles::node(id, kind, name)
    }

    /// The server dispatcher's root.
    fn root(&mut self) -> Result<usize, NativeError> {
        match self.root {
            Some(root) => Ok(root),
            None => {
                let root = self.push_node(TreeNode::new(NodeKind::Root))?;
                self.root = Some(root);
                Ok(root)
            }
        }
    }

    /// The root of `dispatcher`'s own tree: the client's for the client dispatcher, the
    /// server's for any other.
    fn dispatcher_root(&mut self, dispatcher: &Value) -> Result<usize, NativeError> {
        if !handles::is_client_dispatcher(dispatcher) {
            return self.root();
        }
        match self.client_root {
            Some(root) => Ok(root),
            None => {
                let root = self.push_node(TreeNode::new(NodeKind::Root))?;
                self.client_root = Some(root);
                Ok(root)
            }
        }
    }

    fn new_builder(&mut self, kind: NodeKind) -> Result<Value, NativeError> {
        if self.builders.len() >= MAX_BUILDERS {
            return Err(NativeError::Metadata(format!(
                "brigadier: more than {MAX_BUILDERS} argument builders"
            )));
        }
        let arguments = self.push_node(TreeNode::new(NodeKind::Root))?;
        let tag = match kind {
            NodeKind::Literal(_) => handles::LITERAL,
            _ => handles::ARGUMENT,
        };
        let id = self.next_builder;
        self.next_builder += 1;
        self.builders.insert(
            id,
            Builder {
                template: TreeNode::new(kind),
                arguments,
            },
        );
        Ok(handles::builder(id, tag))
    }

    /// A new argument type of `kind`, which a factory declared to return
    /// `class`.
    fn new_argument_type(&mut self, kind: ArgumentKind, class: &str) -> Result<Value, NativeError> {
        if self.arguments.len() >= MAX_ARGUMENT_TYPES {
            return Err(NativeError::Metadata(format!(
                "brigadier: more than {MAX_ARGUMENT_TYPES} argument types"
            )));
        }
        self.arguments.push(kind);
        Ok(handles::argument_type(self.arguments.len() - 1, class))
    }

    /// The argument type an `argument(name, type)` call passed.
    fn argument_kind(&self, value: &Value) -> ArgumentKind {
        if let Some(id) = handles::argument_type_id(value)
            && let Some(kind) = self.arguments.get(id)
        {
            return kind.clone();
        }
        if let Some(class) = crate::runtime::jar_object::object_class(value) {
            return ArgumentKind::Unmodelled(class.to_owned());
        }
        let text = expect_string(value);
        ArgumentKind::Unmodelled(match text.split_once('#') {
            Some((class, _)) => class.to_owned(),
            None if text.is_empty() => "null".to_owned(),
            None => text.to_owned(),
        })
    }

    /// `ArgumentBuilder.build()`.
    fn build(&mut self, builder: usize) -> Result<usize, NativeError> {
        let Builder {
            template,
            arguments,
        } = self
            .builders
            .get(&builder)
            .cloned()
            .ok_or_else(|| NativeError::Metadata("brigadier: unknown builder".into()))?;
        let children = self.nodes[arguments].children.clone();
        let mut node = template;
        node.children = children;
        self.push_node(node)
    }

    /// `CommandNode.addChild`: a same-named child takes the newer command and
    /// merges the grandchildren; otherwise the node is added as is.
    fn add_child(&mut self, parent: usize, child: usize, depth: usize) -> Result<(), NativeError> {
        if depth > MAX_MERGE_DEPTH {
            return Err(NativeError::Metadata(
                "brigadier: command tree merge nested too deep".into(),
            ));
        }
        if matches!(self.nodes[child].kind, NodeKind::Root) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/UnsupportedOperationException".into(),
                message: Some(
                    "Cannot add a RootCommandNode as a child to any other CommandNode".into(),
                ),
                frame: None,
            });
        }
        let name = self.nodes[child].kind.name().to_owned();
        let existing = self.nodes[parent]
            .children
            .iter()
            .copied()
            .find(|&c| self.nodes[c].kind.name() == name);
        match existing {
            Some(existing) if existing != child => {
                if let Some(command) = self.nodes[child].command.clone() {
                    self.nodes[existing].command = Some(command);
                }
                for grandchild in self.nodes[child].children.clone() {
                    self.add_child(existing, grandchild, depth + 1)?;
                }
            }
            Some(_) => {}
            None => self.nodes[parent].children.push(child),
        }
        Ok(())
    }

    /// The node a `then`/`redirect`/`addChild` argument names: a built node,
    /// or a builder (built at that call, as `then(ArgumentBuilder)` does).
    ///
    /// Anything else (a string spelled like an old marker, a jar's own
    /// `CommandNode` subclass) is not modelled: the call `r` is refused as an
    /// unmodelled one, which `brigadier_call` counts.
    fn node_of(&mut self, value: &Value, r: &MethodRef) -> Result<usize, NativeError> {
        if let Some(id) = handles::node_id(value).filter(|&id| id < self.nodes.len()) {
            return Ok(id);
        }
        if let Some(id) = handles::builder_id(value) {
            return self.build(id);
        }
        if handles::is(value, HostKind::BrigadierDispatcher) {
            return self.dispatcher_root(value);
        }
        Err(NativeError::UnknownHostCall(r.clone()))
    }

    /// The requirement a `requires(predicate)` argument stands for.
    fn requirement(value: &Value) -> Requirement {
        match handles::permission_of(value) {
            Some((what, level)) if what == REQUIRES => Requirement::Level(level),
            _ => Requirement::Predicate(value.clone()),
        }
    }

    /// The tree the dispatcher's root reaches (children and redirects),
    /// renumbered from 0.
    fn tree(&self) -> CommandTree {
        self.tree_from(self.root)
    }

    /// The tree a root reaches (the server's, [`Self::tree`], or the client's).
    fn tree_from(&self, root: Option<usize>) -> CommandTree {
        let Some(root) = root else {
            return CommandTree::default();
        };
        let mut ids = BTreeMap::new();
        let mut order = vec![root];
        ids.insert(root, 0usize);
        let mut at = 0;
        while at < order.len() {
            let node = &self.nodes[order[at]];
            for next in node.children.iter().chain(node.redirect.iter()) {
                if !ids.contains_key(next) {
                    ids.insert(*next, order.len());
                    order.push(*next);
                }
            }
            at += 1;
        }
        let nodes = order
            .iter()
            .map(|&id| {
                let mut node = self.nodes[id].clone();
                node.children = node.children.iter().map(|c| ids[c]).collect();
                node.redirect = node.redirect.map(|r| ids[&r]);
                node
            })
            .collect();
        CommandTree { nodes }
    }

    fn exec(&self) -> Option<&Execution> {
        self.exec.as_deref()
    }

    /// A serial for a new command run.
    fn new_run(&mut self) -> usize {
        let run = self.next_run;
        self.next_run += 1;
        run
    }

    /// What run `run` named: the running one, or a kept one.
    fn run_record(&self, run: usize) -> Option<(Option<&CommandInvocation>, &[CommandSource])> {
        if let Some(exec) = self.exec().filter(|exec| exec.run == run) {
            return Some((exec.invocation.as_ref(), &exec.sources));
        }
        self.kept
            .iter()
            .rev()
            .find(|kept| kept.run == run)
            .map(|kept| (kept.invocation.as_ref(), kept.sources.as_slice()))
    }

    /// Keep what a finished execution named (one record per run: a dispatch's
    /// requirement checks, its run and its suppliers share it).
    fn keep(&mut self, exec: &Execution) {
        if let Some(kept) = self.kept.iter_mut().find(|kept| kept.run == exec.run) {
            if exec.invocation.is_some() {
                kept.invocation.clone_from(&exec.invocation);
            }
            return;
        }
        if self.kept.len() >= MAX_KEPT_RUNS {
            self.kept.pop_front();
        }
        self.kept.push_back(KeptRun {
            run: exec.run,
            invocation: exec.invocation.clone(),
            sources: exec.sources.clone(),
        });
    }

    /// The source a handle names, of the running command or a kept run;
    /// `None` for an older one.
    fn source(&self, value: &Value) -> Option<&CommandSource> {
        let (run, at) = handles::source_of(value)?;
        self.run_record(run)?.1.get(at)
    }

    /// Whether a source handle is the running command's (the only one whose
    /// messages reach a player now).
    fn is_running_source(&self, value: &Value) -> bool {
        handles::source_of(value)
            .is_some_and(|(run, _)| self.exec().is_some_and(|exec| exec.run == run))
    }

    /// A context handle's run and that run's invocation, while it is kept.
    fn context_record(&self, value: &Value) -> Option<(usize, Option<&CommandInvocation>)> {
        let run = handles::context_run(value)?;
        Some((run, self.run_record(run)?.0))
    }

    fn queue(&mut self, pending: Pending) -> Result<(), NativeError> {
        let exec = self
            .exec
            .as_deref_mut()
            .ok_or_else(|| NativeError::Metadata("brigadier: no command is running".into()))?;
        if exec.pending.len() >= MAX_MESSAGES {
            return Err(NativeError::Metadata(format!(
                "brigadier: a command sent more than {MAX_MESSAGES} messages"
            )));
        }
        exec.pending.push(pending);
        Ok(())
    }

    /// A new `CommandSyntaxException` marker carrying `text`.
    fn new_exception(
        &mut self,
        text: CommandText,
        host_messages: &mut BTreeMap<String, Option<String>>,
    ) -> Value {
        let marker_text = format!("{SYNTAX_EXCEPTION}#brigadier{}", self.next_exception);
        self.next_exception += 1;
        if self.exception_texts.len() < MAX_EXCEPTION_TYPES {
            self.exception_texts.insert(text.text.clone(), text.clone());
        }
        host_messages.insert(marker_text.clone(), Some(text.text));
        marker(marker_text)
    }
}

impl StdHost {
    /// The command tree the jar's registration callbacks built, from the
    /// dispatcher's root. Empty when it registered none.
    pub fn command_tree(&self) -> CommandTree {
        self.brigadier.tree()
    }

    /// The command tree the jar's client registration callbacks built, from the client
    /// dispatcher's own root (`ClientCommandRegistrationCallback`). Empty when it registered
    /// none. The client census reads this one (r22 second read M1).
    pub fn client_command_tree(&self) -> CommandTree {
        self.brigadier.tree_from(self.brigadier.client_root)
    }

    /// The argument type a value the host answered for a vanilla argument factory
    /// (`EntityArgument.player()`...) stands for, as [`Self::command_tree`] reads it. An engine
    /// whose Brigadier tree is the real one (HotSpot: H10 in-game round 4) reads its argument
    /// nodes' types through it.
    pub fn command_argument_kind(&self, value: &Value) -> ArgumentKind {
        self.brigadier.argument_kind(value)
    }

    /// Every text the Brigadier state holds that may name a jar object (a
    /// callback's captures, a requirement lambda), for the heap's roots.
    pub(crate) fn brigadier_root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        for node in &self.brigadier.nodes {
            for value in
                node.command
                    .iter()
                    .chain(node.suggests.iter())
                    .chain(match &node.requirement {
                        Some(Requirement::Predicate(value)) => Some(value),
                        _ => None,
                    })
            {
                if let Value::Ref(Some(text)) = value {
                    out.push(text);
                }
            }
        }
        for builder in self.brigadier.builders.values() {
            let template = &builder.template;
            for value in template.command.iter().chain(template.suggests.iter()) {
                if let Value::Ref(Some(text)) = value {
                    out.push(text);
                }
            }
            if let Some(Requirement::Predicate(Value::Ref(Some(text)))) = &template.requirement {
                out.push(text);
            }
        }
        out.extend(self.brigadier.permission_objects.keys().map(String::as_str));
        out.extend(self.brigadier.exception_types.keys().map(String::as_str));
        out.extend(
            self.brigadier
                .exception_types
                .values()
                .filter_map(|message| match message {
                    Value::Host(handle) => Some(handle.key()),
                    Value::Ref(Some(text)) => Some(text.as_str()),
                    _ => None,
                }),
        );
    }

    /// `CommandSourceStack.sendSuccess(supplier, broadcast)` (26.3 bytecode): vanilla calls
    /// `supplier.get()` inside the call, and only when `acceptsSuccess() && !silent` (send to
    /// the source) or `broadcast && shouldInformAdmins() && !silent`. The console accepts
    /// success; a player does when the `sendCommandFeedback` rule is on. A player's message
    /// only broadcast to operators (the rule off, `broadcast` set) is not modelled: counted.
    pub(crate) fn brigadier_feedback_calls_supplier(
        &self,
        source: &Value,
        broadcast: bool,
    ) -> Option<Option<bool>> {
        if !self.brigadier.is_running_source(source) {
            return None;
        }
        let source = self.brigadier.source(source)?;
        if source.player.is_none() {
            return Some(Some(true));
        }
        let rule = self.game_event.as_ref().and_then(|firing| {
            firing
                .facade
                .server
                .game_rules
                .get("send_command_feedback")
                .cloned()
        });
        Some(match rule {
            Some(crate::runtime::game_rules::GameRuleValue::Bool(true)) => Some(true),
            Some(crate::runtime::game_rules::GameRuleValue::Bool(false)) if !broadcast => Some(false),
            _ => None,
        })
    }

    /// The component a `sendSuccess` supplier gave, sent now as it is.
    pub(crate) fn brigadier_send_feedback(
        &mut self,
        r: &MethodRef,
        component: &Value,
        broadcast: bool,
    ) -> Result<Value, NativeError> {
        let Some(text) = CommandText::of(component, &self.component_states) else {
            return self.unknown_host_call(r);
        };
        self.brigadier.queue(Pending::Text(CommandMessage {
            kind: MessageKind::Success { broadcast },
            text,
        }))?;
        Ok(Value::Void)
    }

    /// Registration on a real dispatcher. The interpreter keeps its existing
    /// permission model, including the separate Lucko fallback predicates.
    pub fn registration_predicate(&self, r: &MethodRef, args: &[Value]) -> Option<Value> {
        let [check] = args else { return None };
        if r.owner != "net/minecraft/commands/Commands"
            || r.name != "hasPermission"
            || r.descriptor
                != "(Lnet/minecraft/server/permissions/PermissionCheck;)Lnet/minecraft/server/permissions/PermissionProviderCheck;"
        {
            return None;
        }
        self.registration_threshold(check)?;
        // The whole 26.3 body is `new PermissionProviderCheck<>(check)`, so
        // each call answers another object, even for the same check.
        let mut made = crate::runtime::HostRef::of_values(HostKind::CommandRequirement, args);
        made.mark_factory_allocation();
        Some(Value::Host(made))
    }

    fn registration_threshold(&self, check: &Value) -> Option<u8> {
        let Value::Host(input) = check else {
            return None;
        };
        self.brigadier
            .permission_constants
            .iter()
            .find_map(|(field, held)| {
                let Value::Host(held) = held else { return None };
                if field.owner != "net/minecraft/commands/Commands"
                    || permission_constant_descriptor(field) != Some(field.descriptor.as_str())
                    || held.same_object(input) != Some(true)
                {
                    return None;
                }
                match field.name.as_str() {
                    "LEVEL_GAMEMASTERS" => Some(2),
                    "LEVEL_ADMINS" => Some(3),
                    "LEVEL_OWNERS" => Some(4),
                    _ => None,
                }
            })
    }

    /// Revalidate the retained object against this host. A textual key,
    /// even one identical to a live handle's, carries no such evidence.
    pub fn registration_level(&self, handle: &crate::runtime::HostRef) -> Option<u8> {
        match (handle.kind(), handle.held()) {
            (HostKind::CommandRequirement, [check]) => self.registration_threshold(check),
            _ => None,
        }
    }

    /// Statics of the command surface: permission levels, checks and sets,
    /// `Commands.CommandSelection` and its `includeDedicated` flags (an
    /// instance field of a host object reaches the host as a static read).
    pub(crate) fn brigadier_static(&mut self, r: &MethodRef) -> Option<Value> {
        let Some(desc) = permission_constant_descriptor(r) else {
            return self.brigadier_static_value(r);
        };
        if r.descriptor != desc {
            return None;
        }
        // At most four entries. Keep the exact declaration, even if another
        // value shares the semantic key. Only clones carry the same origin.
        for (field, value) in &self.brigadier.permission_constants {
            if field == r {
                return Some(value.clone());
            }
        }
        let value = self.brigadier_static_value(r)?;
        self.brigadier
            .permission_constants
            .push((r.clone(), value.clone()));
        Some(value)
    }

    fn brigadier_static_value(&self, r: &MethodRef) -> Option<Value> {
        let level = |l: u8| {
            Some(handles::permission(
                match r.descriptor.as_str() {
                    "Lnet/minecraft/server/permissions/Permission;" => handles::PERMISSION,
                    "Lnet/minecraft/server/permissions/PermissionCheck;" => {
                        handles::PERMISSION_CHECK
                    }
                    _ => PERMISSION_SET,
                },
                l,
            ))
        };
        match (r.owner.as_str(), r.name.as_str()) {
            ("net/minecraft/commands/Commands", name) if name.starts_with("LEVEL_") => {
                let at = PERMISSION_LEVELS
                    .iter()
                    .position(|n| *n == &name["LEVEL_".len()..])?;
                level(at as u8)
            }
            ("net/minecraft/server/permissions/Permissions", name) => match name {
                "COMMANDS_MODERATOR" => level(1),
                "COMMANDS_GAMEMASTER" | "COMMANDS_ENTITY_SELECTORS" => level(2),
                "COMMANDS_ADMIN" => level(3),
                "COMMANDS_OWNER" => level(4),
                // Every player may chat; only levels are modelled.
                "CHAT_SEND_MESSAGES"
                | "CHAT_SEND_COMMANDS"
                | "CHAT_RECEIVE_PLAYER_MESSAGES"
                | "CHAT_RECEIVE_SYSTEM_MESSAGES" => level(0),
                _ => None,
            },
            ("net/minecraft/server/permissions/PermissionSet", "ALL_PERMISSIONS") => level(4),
            ("net/minecraft/server/permissions/PermissionSet", "NO_PERMISSIONS") => level(0),
            ("net/minecraft/server/permissions/LevelBasedPermissionSet", name) => {
                let at = ["ALL", "MODERATOR", "GAMEMASTER", "ADMIN", "OWNER"]
                    .iter()
                    .position(|n| *n == name)?;
                level(at as u8)
            }
            (PERMISSION_LEVEL, name) => PERMISSION_LEVELS
                .contains(&name)
                .then(|| marker(format!("enum/{PERMISSION_LEVEL}/{name}"))),
            // The formatting a command styles its feedback with: a constant
            // to pass to `withStyle`, which keeps the text.
            ("net/minecraft/ChatFormatting", name) if CHAT_FORMATTING.contains(&name) => {
                Some(marker(format!("enum/net/minecraft/ChatFormatting/{name}")))
            }
            (COMMAND_SELECTION, "ALL" | "DEDICATED" | "INTEGRATED") => {
                Some(marker(format!("enum/{COMMAND_SELECTION}/{}", r.name)))
            }
            (COMMAND_SELECTION, "includeDedicated" | "includeIntegrated") => {
                let dedicated = self.game_event.as_ref().is_some_and(|f| f.facade.dedicated);
                let wanted = r.name == "includeDedicated";
                Some(Value::Int(i32::from(dedicated == wanted)))
            }
            _ => None,
        }
    }

    /// Static calls of the command surface: builder and argument-type
    /// factories, `Commands.hasPermission`, the argument getters of a running
    /// command, and fabric-permissions-api.
    pub(crate) fn brigadier_invoke(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let owner = r.owner.as_str();
        let name = r.name.as_str();
        match (owner, name) {
            (
                "net/minecraft/commands/Commands"
                | "com/mojang/brigadier/builder/LiteralArgumentBuilder",
                "literal",
            ) => {
                let literal = expect_string(args.first()?).to_owned();
                return Some(self.brigadier.new_builder(NodeKind::Literal(literal)));
            }
            (
                "net/minecraft/commands/Commands"
                | "com/mojang/brigadier/builder/RequiredArgumentBuilder",
                "argument",
            ) => {
                let name = expect_string(args.first()?).to_owned();
                let kind = self.brigadier.argument_kind(args.get(1)?);
                return Some(
                    self.brigadier
                        .new_builder(NodeKind::Argument { name, kind }),
                );
            }
            ("net/minecraft/commands/Commands", "hasPermission") => {
                let level = level_of(args.first()?)?;
                return Some(Ok(handles::permission(REQUIRES, level)));
            }
            ("net/minecraft/server/permissions/LevelBasedPermissionSet", "forLevel") => {
                let level = level_of(args.first()?)?;
                return Some(Ok(handles::permission(PERMISSION_SET, level)));
            }
            // `Component.empty()`: an empty literal (command feedback appends
            // to one).
            ("net/minecraft/network/chat/Component", "empty") => {
                return Some(Ok(component_value("literal", "")));
            }
            (PERMISSION_LEVEL, "byId") => {
                let id = int_arg(args, 0)?;
                return Some(Ok(permission_level_marker(id.clamp(0, 4) as u8)));
            }
            ("me/lucko/fabric/api/permissions/v0/Permissions", _) => {
                return self.lucko_permissions(r, args);
            }
            _ => {}
        }
        if r.descriptor
            .starts_with("(Lcom/mojang/brigadier/context/CommandContext;")
            && (owner.starts_with("com/mojang/brigadier/arguments/")
                || owner.starts_with("net/minecraft/commands/arguments/"))
            && let Some(answer) = self.argument_getter(r, args)
        {
            return Some(answer);
        }
        let kind = argument_factory(r, args)?;
        // A getter (`getInteger`) of a type is not a factory; those take the
        // context and were answered above or refuse below.
        let declared = return_desc(&r.descriptor);
        let class = declared
            .strip_prefix('L')
            .and_then(|class| class.strip_suffix(';'))
            .unwrap_or(owner);
        Some(self.brigadier.new_argument_type(kind, class))
    }

    /// fabric-permissions-api without a permissions provider: `check` answers
    /// its fallback (a level against the source's, or the default boolean),
    /// `require` the predicate of that fallback.
    fn lucko_permissions(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let last = crate::runtime::descriptor_arguments(&r.descriptor).pop()?;
        match (r.name.as_str(), last.as_str()) {
            ("require", "I") => {
                let level = int_arg(args, 1)?.clamp(0, 4) as u8;
                Some(Ok(handles::permission(REQUIRES, level)))
            }
            ("require", "Z") => {
                let level = if int_arg(args, 1)? != 0 { 0 } else { NOBODY };
                Some(Ok(handles::permission(REQUIRES, level)))
            }
            ("require", _) => Some(Ok(handles::permission(REQUIRES, NOBODY))),
            ("check", "Z") => Some(Ok(Value::Int(int_arg(args, 2)?))),
            ("check", "I") => {
                let wanted = int_arg(args, 2)?;
                let level = self.subject_level(args.first()?)?;
                Some(Ok(Value::Int(i32::from(i32::from(level) >= wanted))))
            }
            // No provider: `Tristate.DEFAULT`, which `check` reads as false.
            ("check", _) => Some(Ok(Value::Int(0))),
            _ => None,
        }
    }

    /// The operator level of a source or entity a permission check names:
    /// the source's, or the running source's when the entity is its player.
    fn subject_level(&self, value: &Value) -> Option<u8> {
        if let Some(source) = self.brigadier.source(value) {
            return Some(source.level);
        }
        let exec = self.brigadier.exec()?;
        let uuid = crate::runtime::game_object::player_uuid(crate::runtime::game_object::text(value)?)?;
        let source = exec.sources.first()?;
        Some(if source.player == Some(uuid) {
            source.level
        } else {
            0
        })
    }

    /// Argument `name` of the run `context` (a context handle) belongs to.
    /// `None` when the context is not one the host can read (an older run's,
    /// a requirement check's): the caller counts the call.
    fn command_argument(
        &self,
        context: &Value,
        name: &str,
    ) -> Option<Result<CommandArgument, NativeError>> {
        let (_, invocation) = self.brigadier.context_record(context)?;
        Some(
            invocation?
                .arguments
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, value)| value.clone())
                .ok_or_else(|| NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("No such argument '{name}' exists on this command")),
                    frame: None,
                }),
        )
    }

    /// Whether `value`, handed where a `CommandContext` (or a source) is
    /// declared, is a plain string: Java's cast throws for it.
    fn forged(value: &Value) -> bool {
        matches!(value, Value::Ref(Some(text)) if crate::runtime::value_class::is_plain_string(text))
    }

    /// Argument `name` of the context a getter or `getArgument` was handed
    /// (`args[0]` for a static getter): its own run's, never the running
    /// one's. `Err` with the answer to give when it cannot be read: a
    /// `ClassCastException` for a String (Java's cast), a counted call
    /// otherwise.
    fn context_value(
        &mut self,
        r: &MethodRef,
        context: &Value,
        name: &str,
    ) -> Result<CommandArgument, Result<Value, NativeError>> {
        if !handles::is(context, HostKind::CommandContext) && Self::forged(context) {
            return Err(Err(crate::runtime::checkcast::class_cast_exception(
                "java/lang/String",
                "com/mojang/brigadier/context/CommandContext",
            )));
        }
        match self.command_argument(context, name) {
            Some(Ok(value)) => Ok(value),
            Some(Err(error)) => Err(Err(error)),
            None => Err(self.unknown_host_call(r)),
        }
    }

    /// `IntegerArgumentType.getInteger(context, name)` and its siblings.
    fn argument_getter(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let class = r.owner.rsplit('/').next()?;
        let name_at = crate::runtime::descriptor_arguments(&r.descriptor)
            .len()
            .checked_sub(1)?;
        let name = args
            .get(name_at)
            .map(expect_string)
            .unwrap_or_default()
            .to_owned();
        let value = match self.context_value(r, args.first()?, &name) {
            Ok(value) => value,
            Err(answer) => return Some(answer),
        };
        let mismatch = || {
            Some(Err(NativeError::UncaughtException {
                class: "java/lang/IllegalArgumentException".into(),
                message: Some(format!(
                    "Argument '{}' is not the type {}#{} reads",
                    args.get(name_at).map(expect_string).unwrap_or_default(),
                    class,
                    r.name
                )),
                frame: None,
            }))
        };
        Some(Ok(match (class, r.name.as_str(), value) {
            ("IntegerArgumentType", "getInteger", CommandArgument::Int(v)) => Value::Int(v),
            ("LongArgumentType", "getLong", CommandArgument::Long(v)) => Value::Long(v),
            ("FloatArgumentType", "getFloat", CommandArgument::Float(v))
            | ("DoubleArgumentType", "getDouble", CommandArgument::Double(v)) => Value::Float(v),
            ("BoolArgumentType", "getBool", CommandArgument::Bool(v)) => Value::Int(i32::from(v)),
            ("StringArgumentType", "getString", CommandArgument::Str(v)) => marker(v),
            (
                "EntityArgument",
                getter,
                selection @ (CommandArgument::Players(_) | CommandArgument::Entities(_)),
            ) => return self.entity_argument(getter, selection),
            (
                "BlockPosArgument",
                "getBlockPos" | "getLoadedBlockPos" | "getSpawnablePos",
                CommandArgument::BlockPos([x, y, z]),
            ) => crate::runtime::game_object::server_value(format!("block-pos/{x},{y},{z}")),
            ("IdentifierArgument", "getId", CommandArgument::Identifier(id)) => {
                let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", &id));
                identifier_value(namespace, path)
            }
            ("UuidArgument", "getUuid", CommandArgument::Uuid(uuid)) => {
                return Some(uuid_value(&uuid_text(uuid)));
            }
            ("DimensionArgument", "getDimension", CommandArgument::Dimension(id)) => {
                self.view_level(&id)
            }
            _ => return mismatch(),
        }))
    }

    /// `EntityArgument.getEntity`/`getEntities`/`getOptionalEntities`/`getPlayer`/`getPlayers`/
    /// `getOptionalPlayers` over the selection the game resolved, with `EntitySelector`'s checks:
    /// `findSingleEntity` throws `argument.entity.notfound.entity` for none and
    /// `argument.entity.toomany` for several, `findSinglePlayer` throws
    /// `argument.entity.notfound.player` unless exactly one, and `getEntities`/`getPlayers` throw
    /// their `notfound` for an empty list where the `getOptional` forms return it.
    ///
    /// A player getter on an any-entity selector is not answered (`None`, a counted unknown
    /// call): `findPlayers` applies the selector's limit and sort among players only, a set the
    /// game's entity resolution does not give. An entity getter on a players-only selector is
    /// exact, since `findEntities` is `findPlayers` there.
    fn entity_argument(
        &mut self,
        getter: &str,
        selection: CommandArgument,
    ) -> Option<Result<Value, NativeError>> {
        let selected: Vec<SelectedEntity> = match selection {
            CommandArgument::Players(players) => {
                players.into_iter().map(SelectedEntity::Player).collect()
            }
            CommandArgument::Entities(entities) => {
                if matches!(getter, "getPlayer" | "getPlayers" | "getOptionalPlayers") {
                    return None;
                }
                entities
            }
            _ => return None,
        };
        // The players and entities a selector found, as the firing's façade
        // knows them (`game_object::player_value`).
        let facade = self.firing_facade();
        let refuse = |this: &mut Self, key: &str| {
            this.brigadier
                .exception_texts
                .insert(key.into(), CommandText::key(key));
            Some(Err(syntax_error(key)))
        };
        let one = |entity: &SelectedEntity| match entity {
            SelectedEntity::Player(uuid) => crate::runtime::game_object::player_value(&facade, *uuid),
            SelectedEntity::Entity(id) => crate::runtime::game_object::entity_value(&facade, *id),
        };
        match (getter, selected.as_slice()) {
            ("getEntity", []) | ("getEntities", []) => {
                refuse(self, "argument.entity.notfound.entity")
            }
            ("getEntity", [_, _, ..]) => refuse(self, "argument.entity.toomany"),
            ("getPlayer", [] | [_, _, ..]) | ("getPlayers", []) => {
                refuse(self, "argument.entity.notfound.player")
            }
            ("getEntity" | "getPlayer", [entity]) => Some(Ok(one(entity))),
            ("getEntities" | "getOptionalEntities" | "getPlayers" | "getOptionalPlayers", _) => {
                let values = selected.iter().map(one).collect();
                let list = format!(
                    "java/util/ArrayList#brigadier-{}",
                    stable_hash(&format!("{selected:?}"))
                );
                self.mutable_collections.insert(list.clone(), values);
                Some(Ok(marker(list)))
            }
            _ => None,
        }
    }

    /// `context.getArgument(name, clazz)` on `context`'s own run: the boxed
    /// value when it is a `clazz` (a primitive class reads as its wrapper),
    /// else brigadier's `IllegalArgumentException` (`CommandContext`,
    /// 1.3.11): `Argument 'n' is defined as Integer, not class
    /// java.lang.String`. A class whose kind the runtime cannot tell (a jar's
    /// or the game's, for a JDK value) is counted.
    fn context_argument(
        &mut self,
        r: &MethodRef,
        context: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let name = args
            .first()
            .map(expect_string)
            .unwrap_or_default()
            .to_owned();
        let argument = match self.context_value(r, context, &name) {
            Ok(argument) => argument,
            Err(answer) => return answer,
        };
        let class = match &argument {
            CommandArgument::Bool(_) => "java/lang/Boolean",
            CommandArgument::Int(_) => "java/lang/Integer",
            CommandArgument::Long(_) => "java/lang/Long",
            CommandArgument::Float(_) => "java/lang/Float",
            CommandArgument::Double(_) => "java/lang/Double",
            CommandArgument::Str(_) => "java/lang/String",
            CommandArgument::Uuid(_) => "java/util/UUID",
            CommandArgument::Identifier(_) => "net/minecraft/resources/Identifier",
            // An `EntitySelector`, `Coordinates` or `ResourceKey` is resolved
            // by the type's own getter; the raw object is not modelled.
            _ => return self.unknown_host_call(r),
        };
        let Some(wanted) = args.get(1).and_then(crate::runtime::host_class::class_name) else {
            return self.unknown_host_call(r);
        };
        let wrapper = match wanted {
            "boolean" => "java/lang/Boolean",
            "int" => "java/lang/Integer",
            "long" => "java/lang/Long",
            "float" => "java/lang/Float",
            "double" => "java/lang/Double",
            other => other,
        };
        let fits = wrapper == class
            || wrapper == "java/lang/Object"
            || crate::runtime::jdk_closure::class(class)
                .is_some_and(|row| row.supertypes.contains(&wrapper));
        if !fits {
            // The JDK's value classes are final with known supertypes; the
            // message prints `clazz.toString()`, which needs its kind.
            let shown = match wanted {
                "boolean" | "byte" | "char" | "short" | "int" | "long" | "float" | "double" => {
                    wanted.to_owned()
                }
                _ => match crate::runtime::jdk_closure::class(wanted) {
                    Some(row) if crate::runtime::jdk_closure::class(class).is_some() => format!(
                        "{} {}",
                        if row.is_interface {
                            "interface"
                        } else {
                            "class"
                        },
                        wanted.replace('/', ".")
                    ),
                    _ => return self.unknown_host_call(r),
                },
            };
            let simple = class.rsplit('/').next().unwrap_or(class);
            return Err(NativeError::UncaughtException {
                class: "java/lang/IllegalArgumentException".into(),
                message: Some(format!(
                    "Argument '{name}' is defined as {simple}, not {shown}"
                )),
                frame: None,
            });
        }
        Ok(match argument {
            CommandArgument::Bool(v) => boolean_value(v),
            CommandArgument::Int(v) => Value::Int(v),
            CommandArgument::Long(v) => Value::Long(v),
            CommandArgument::Float(v) | CommandArgument::Double(v) => Value::Float(v),
            CommandArgument::Str(v) => marker(v),
            CommandArgument::Identifier(id) => {
                let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", &id));
                identifier_value(namespace, path)
            }
            CommandArgument::Uuid(uuid) => uuid_value(&uuid_text(uuid))?,
            _ => return self.unknown_host_call(r),
        })
    }

    /// Instance calls on the command surface's markers. `None` leaves the call
    /// to the rest of the host.
    pub(crate) fn brigadier_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let name = r.name.as_str();
        if crate::runtime::host_game_event::fired_event(receiver) == Some(GameEvent::RegisterCommands) {
            return match name {
                "getDispatcher" => Some(Ok(handles::dispatcher())),
                "getBuildContext" => Some(Ok(handles::build_context())),
                "getCommandSelection" => {
                    let dedicated = self.game_event.as_ref().is_some_and(|f| f.facade.dedicated);
                    let selection = if dedicated { "DEDICATED" } else { "INTEGRATED" };
                    Some(Ok(marker(format!("enum/{COMMAND_SELECTION}/{selection}"))))
                }
                _ => None,
            };
        }
        // Shared component style operations, including on server hosts.
        // ChatFormatting and integer overloads run in facade_text.rs.
        if let Some(result) = self.typed_component_style(r, receiver, args) {
            return Some(result);
        }
        if matches!(
            r.owner.as_str(),
            "net/minecraft/network/chat/MutableComponent" | "net/minecraft/network/chat/Component"
        ) && crate::runtime::host_component::is_component(receiver)
            && matches!(name, "withStyle" | "withColor" | "setStyle")
        {
            // Keep unsupported styles and UnaryOperator<Style> counted.
            // Returning the receiver unstyled would send the wrong text.
            return Some(self.unknown_host_call(r));
        }
        if let Value::Host(_) = receiver {
            // What a model does not answer is an unmodelled call: counted
            // (and refused by a strict host, as a running command's is),
            // once: a model that went through `unknown_host_call` already did.
            let counted = self.unknown_host_call_count();
            return match self.brigadier_handle_call(r, receiver, args) {
                Some(Err(NativeError::UnknownHostCall(_)))
                    if self.unknown_host_call_count() == counted =>
                {
                    Some(self.unknown_host_call(r))
                }
                answer => answer,
            };
        }
        let text = crate::runtime::game_object::text(receiver)?;
        // The objects `new` made of permission and exception classes.
        if name == "<init>" {
            return self.brigadier_init(r, text, args);
        }
        if let Some(answer) = self.permission_call(r, receiver, args) {
            return Some(answer);
        }
        if text.starts_with("com/mojang/brigadier/exceptions/SimpleCommandExceptionType#")
            && matches!(name, "create" | "createWithContext")
        {
            let message = match self.brigadier.exception_types.get(text) {
                Some(message) => match CommandText::of(message, &self.component_states) {
                    Some(message) => message,
                    None => return Some(self.unknown_host_call(r)),
                },
                None => CommandText::key("command.failed"),
            };
            let mut messages = std::mem::take(&mut self.throwable_messages);
            let value = self.brigadier.new_exception(message, &mut messages);
            self.throwable_messages = messages;
            return Some(Ok(value));
        }
        // `player.sendSystemMessage(component)` while a command runs: to them.
        if self.brigadier.exec.is_some()
            && let Some(uuid) = crate::runtime::game_object::player_uuid(text)
            && name == "sendSystemMessage"
            && r.descriptor == "(Lnet/minecraft/network/chat/Component;)V"
        {
            let Some(text) = CommandText::of(args.first()?, &self.component_states) else {
                return Some(self.unknown_host_call(r));
            };
            return Some(
                self.brigadier
                    .queue(Pending::Text(CommandMessage {
                        kind: MessageKind::Player(uuid),
                        text,
                    }))
                    .map(|()| Value::Void),
            );
        }
        // `block-pos/x,y,z`: the coordinates a command's position argument gave.
        if let Some(coords) = text.strip_prefix("block-pos/")
            && let ("getX" | "getY" | "getZ", "()I") = (name, r.descriptor.as_str())
        {
            let at = match name {
                "getX" => 0,
                "getY" => 1,
                _ => 2,
            };
            let value = coords.split(',').nth(at)?.parse().ok()?;
            return Some(Ok(Value::Int(value)));
        }
        None
    }

    /// Calls on the command surface's handles (`host_brigadier.rs`).
    fn brigadier_handle_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if handles::is(receiver, HostKind::CommandPermission) {
            return self.permission_call(r, receiver, args);
        }
        if handles::is(receiver, HostKind::BrigadierDispatcher) {
            return Some(self.dispatcher_call(r, receiver, args));
        }
        if let Some(id) = handles::builder_id(receiver) {
            return Some(self.builder_call(r, id, receiver, args));
        }
        if let Some(id) = handles::node_id(receiver) {
            return Some(self.node_call(r, id, args));
        }
        if handles::is(receiver, HostKind::CommandContext) {
            // The context's own run (a kept one too), never the running one's.
            let Some((run, invocation)) = self.brigadier.context_record(receiver) else {
                return Some(Err(NativeError::UnknownHostCall(r.clone())));
            };
            let input = invocation.map(|i| i.input.clone());
            return Some(match r.name.as_str() {
                "getSource" => Ok(handles::source(run, 0)),
                "getArgument" => self.context_argument(r, receiver, args),
                "getInput" => match input {
                    Some(input) => Ok(marker(input)),
                    None => Err(NativeError::UnknownHostCall(r.clone())),
                },
                _ => Err(NativeError::UnknownHostCall(r.clone())),
            });
        }
        if handles::is(receiver, HostKind::CommandSource) {
            return Some(self.source_call(r, receiver, args));
        }
        None
    }

    /// `new Permission.HasCommandLevel(level)`, `new PermissionCheck.Require
    /// (permission)`, `new SimpleCommandExceptionType(message)`.
    fn brigadier_init(
        &mut self,
        r: &MethodRef,
        receiver: &str,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        match r.owner.as_str() {
            "net/minecraft/server/permissions/Permission$HasCommandLevel"
            | "net/minecraft/server/permissions/PermissionCheck$Require" => {
                let level = level_of(args.first()?).or_else(|| {
                    self.brigadier
                        .permission_objects
                        .get(expect_string(args.first()?))
                        .copied()
                })?;
                if self.brigadier.permission_objects.len() < MAX_EXCEPTION_TYPES {
                    self.brigadier
                        .permission_objects
                        .insert(receiver.to_owned(), level);
                }
                Some(Ok(Value::Void))
            }
            "com/mojang/brigadier/exceptions/SimpleCommandExceptionType" => {
                let message = args.first()?.clone();
                if self.brigadier.exception_types.len() < MAX_EXCEPTION_TYPES {
                    self.brigadier
                        .exception_types
                        .insert(receiver.to_owned(), message);
                }
                Some(Ok(Value::Void))
            }
            _ => None,
        }
    }

    /// Permission sets, permissions, checks, levels and level predicates.
    fn permission_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        // What a permission handle is; `None` for a `PermissionLevel`
        // constant or a permission object `new` made.
        let what = handles::permission_of(receiver).map(|(what, _)| what);
        let text = expect_string(receiver);
        let own =
            level_of(receiver).or_else(|| self.brigadier.permission_objects.get(text).copied())?;
        let other = |host: &Self, value: &Value| {
            level_of(value).or_else(|| {
                host.brigadier
                    .permission_objects
                    .get(expect_string(value))
                    .copied()
            })
        };
        let flag = |b: bool| Some(Ok(Value::Int(i32::from(b))));
        let name = r.name.as_str();
        if what.as_deref() == Some(PERMISSION_SET) {
            return match name {
                "hasPermission" => flag(own >= other(self, args.first()?)?),
                "level" => Some(Ok(permission_level_marker(own))),
                _ => Some(Err(NativeError::UnknownHostCall(r.clone()))),
            };
        }
        if what.as_deref() == Some(handles::PERMISSION_CHECK)
            || (r.owner.ends_with("PermissionCheck$Require") && name == "check")
        {
            return match name {
                "check" => flag(other(self, args.first()?)? >= own),
                _ => Some(Err(NativeError::UnknownHostCall(r.clone()))),
            };
        }
        if what.as_deref() == Some(REQUIRES) {
            return match name {
                // `PermissionProviderCheck.test(T)` casts its argument to a
                // `PermissionSetSupplier`: a String throws, an object the host
                // cannot read is counted.
                "test" => {
                    let subject = args.first()?;
                    match self.subject_level(subject) {
                        Some(level) => flag(level >= own),
                        None if Self::forged(subject) => {
                            Some(Err(crate::runtime::checkcast::class_cast_exception(
                                "java/lang/String",
                                "net/minecraft/server/permissions/PermissionSetSupplier",
                            )))
                        }
                        None => Some(Err(NativeError::UnknownHostCall(r.clone()))),
                    }
                }
                _ => Some(Err(NativeError::UnknownHostCall(r.clone()))),
            };
        }
        if what.is_none() && text.starts_with(&format!("enum/{PERMISSION_LEVEL}/")) {
            return match name {
                "id" | "ordinal" => Some(Ok(Value::Int(i32::from(own)))),
                "isEqualOrHigherThan" => flag(own >= other(self, args.first()?)?),
                "getSerializedName" => Some(Ok(marker(level_name(own).to_ascii_lowercase()))),
                _ => None,
            };
        }
        // A `Permission` (a `HasCommandLevel`).
        match name {
            "level" => Some(Ok(permission_level_marker(own))),
            _ => None,
        }
    }

    /// `CommandDispatcher` members, on `dispatcher`'s own tree.
    fn dispatcher_call(
        &mut self,
        r: &MethodRef,
        dispatcher: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        match r.name.as_str() {
            "register" => {
                let built = self.brigadier.node_of(
                    args.first()
                        .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))?,
                    r,
                )?;
                let root = self.brigadier.dispatcher_root(dispatcher)?;
                self.brigadier.add_child(root, built, 0)?;
                Ok(self.brigadier.node_value(built))
            }
            "getRoot" => {
                let root = self.brigadier.dispatcher_root(dispatcher)?;
                Ok(self.brigadier.node_value(root))
            }
            _ => Err(NativeError::UnknownHostCall(r.clone())),
        }
    }

    /// `ArgumentBuilder` (literal and required) members.
    fn builder_call(
        &mut self,
        r: &MethodRef,
        id: usize,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let unknown = || NativeError::UnknownHostCall(r.clone());
        let builder = self
            .brigadier
            .builders
            .get(&id)
            .cloned()
            .ok_or_else(unknown)?;
        let first = args.first();
        match r.name.as_str() {
            "then" => {
                if builder.template.redirect.is_some() {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalStateException".into(),
                        message: Some("Cannot add children to a redirected node".into()),
                        frame: None,
                    });
                }
                let child = self.brigadier.node_of(first.ok_or_else(unknown)?, r)?;
                self.brigadier.add_child(builder.arguments, child, 0)?;
                Ok(receiver.clone())
            }
            "executes" | "requires" | "suggests" | "redirect" | "fork" | "forward" => {
                let value = first.cloned().unwrap_or(Value::Ref(None));
                // A plain string is no `Command`, `Predicate` or provider:
                // not modelled (a string spelled `brigadier/requires/0` is
                // no level check), refused and counted.
                if let Value::Ref(Some(text)) = &value
                    && crate::runtime::value_class::is_plain_string(text)
                {
                    return Err(unknown());
                }
                let target = match r.name.as_str() {
                    "redirect" | "fork" | "forward" => {
                        if !self.brigadier.nodes[builder.arguments].children.is_empty() {
                            return Err(NativeError::UncaughtException {
                                class: "java/lang/IllegalStateException".into(),
                                message: Some("Cannot forward a node with children".into()),
                                frame: None,
                            });
                        }
                        Some(self.brigadier.node_of(&value, r)?)
                    }
                    _ => None,
                };
                let fork = r.name == "fork"
                    || (r.name == "forward" && args.get(2) == Some(&Value::Int(1)));
                let modifier = match r.name.as_str() {
                    "fork" => true,
                    "redirect" | "forward" => {
                        args.get(1).is_some_and(|m| m != &Value::Ref(None))
                            || (r.name == "forward" && args.get(2) == Some(&Value::Int(1)))
                    }
                    _ => false,
                };
                let entry = self.brigadier.builders.get_mut(&id).ok_or_else(unknown)?;
                let template = &mut entry.template;
                match r.name.as_str() {
                    "executes" => template.command = (value != Value::Ref(None)).then_some(value),
                    "requires" => template.requirement = Some(BrigadierState::requirement(&value)),
                    "suggests" => template.suggests = (value != Value::Ref(None)).then_some(value),
                    _ => {
                        template.redirect = target;
                        template.modifier = modifier;
                        template.fork = fork;
                    }
                }
                Ok(receiver.clone())
            }
            "build" => {
                let built = self.brigadier.build(id)?;
                Ok(self.brigadier.node_value(built))
            }
            "getLiteral" | "getName" => Ok(marker(builder.template.kind.name().to_owned())),
            "getCommand" => Ok(builder.template.command.clone().unwrap_or(Value::Ref(None))),
            "getRedirect" => Ok(builder
                .template
                .redirect
                .map_or(Value::Ref(None), |id| self.brigadier.node_value(id))),
            "getArguments" => {
                let children = self.brigadier.nodes[builder.arguments].children.clone();
                Ok(self.node_list(&children))
            }
            _ => Err(unknown()),
        }
    }

    fn node_list(&mut self, ids: &[usize]) -> Value {
        let list = format!(
            "java/util/ArrayList#brigadier-nodes-{}",
            stable_hash(&format!("{ids:?}"))
        );
        let nodes = ids
            .iter()
            .map(|&id| self.brigadier.node_value(id))
            .collect();
        self.mutable_collections.insert(list.clone(), nodes);
        marker(list)
    }

    /// `CommandNode` members.
    fn node_call(
        &mut self,
        r: &MethodRef,
        id: usize,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let unknown = || NativeError::UnknownHostCall(r.clone());
        let node = self.brigadier.nodes.get(id).cloned().ok_or_else(unknown)?;
        match r.name.as_str() {
            "getName" | "getLiteral" => Ok(marker(node.kind.name().to_owned())),
            "getUsageText" => Ok(marker(match &node.kind {
                NodeKind::Argument { name, .. } => format!("<{name}>"),
                kind => kind.name().to_owned(),
            })),
            "getChild" => {
                let wanted = args.first().map(expect_string).unwrap_or_default();
                Ok(node
                    .children
                    .iter()
                    .copied()
                    .find(|&c| self.brigadier.nodes[c].kind.name() == wanted)
                    .map_or(Value::Ref(None), |id| self.brigadier.node_value(id)))
            }
            "getChildren" => Ok(self.node_list(&node.children)),
            "getCommand" => Ok(node.command.unwrap_or(Value::Ref(None))),
            "getRedirect" => Ok(node
                .redirect
                .map_or(Value::Ref(None), |id| self.brigadier.node_value(id))),
            "isFork" => Ok(Value::Int(i32::from(node.fork))),
            "addChild" => {
                let child = self
                    .brigadier
                    .node_of(args.first().ok_or_else(unknown)?, r)?;
                self.brigadier.add_child(id, child, 0)?;
                Ok(Value::Void)
            }
            _ => Err(unknown()),
        }
    }

    /// `CommandSourceStack` members of a running command's source.
    fn source_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let unknown = || NativeError::UnknownHostCall(r.clone());
        let source = self
            .brigadier
            .source(receiver)
            .cloned()
            .ok_or_else(unknown)?;
        let facade = self.firing_facade();
        let player = || {
            source
                .player
                .map(|uuid| crate::runtime::game_object::player_value(&facade, uuid))
        };
        let first = args.first();
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("permissions", _) => Ok(handles::permission(PERMISSION_SET, source.level)),
            // The pre-26 API, which some multi-version jars still call.
            ("hasPermission", "(I)Z") => {
                let wanted = int_arg(args, 0).ok_or_else(unknown)?;
                Ok(Value::Int(i32::from(i32::from(source.level) >= wanted)))
            }
            ("getServer", _) => {
                Ok(self.scope_server_level(crate::runtime::game_object::server_value("game/server".into())))
            }
            // A source whose level is unknown (a player: no mod API dimension read) refuses the
            // same way any unmodelled host call does, and the call is counted.
            ("getLevel", _) => match source.dimension.as_deref() {
                Some(dimension) => Ok(self.view_level(dimension)),
                None => self.unknown_host_call(r),
            },
            ("isPlayer", "()Z") => Ok(Value::Int(i32::from(source.player.is_some()))),
            ("isSilent", "()Z") => Ok(Value::Int(0)),
            ("getPlayer" | "getEntity", _) => Ok(player().unwrap_or(Value::Ref(None))),
            ("getPlayerOrException" | "getEntityOrException", _) => match player() {
                Some(player) => Ok(player),
                None => {
                    let key = if r.name == "getPlayerOrException" {
                        "permissions.requires.player"
                    } else {
                        "permissions.requires.entity"
                    };
                    self.brigadier
                        .exception_texts
                        .insert(key.into(), CommandText::key(key));
                    Err(syntax_error(key))
                }
            },
            // The server's registries, as `MinecraftServer.registryAccess()`
            // answers them (`facade_server.rs`).
            ("registryAccess", _) => {
                let facts = self
                    .game_event
                    .as_ref()
                    .map(|firing| Arc::clone(&firing.facade.server))
                    .ok_or_else(unknown)?;
                crate::runtime::facade_server::server_member(&facts, r, args)
                    .unwrap_or_else(|| Err(unknown()))
            }
            ("getTextName", _) => Ok(marker(source.name.clone())),
            ("getDisplayName", _) => Ok(component_value("literal", &source.name)),
            ("getOnlinePlayerNames", _) => {
                let names = self
                    .game_event
                    .as_ref()
                    .map(|f| {
                        f.facade
                            .players
                            .iter()
                            .map(|p| marker(p.name.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let list = "java/util/ArrayList#brigadier-online-players".to_owned();
                self.mutable_collections.insert(list.clone(), names);
                Ok(marker(list))
            }
            // Messages reach a player only from the running command's source.
            ("sendSuccess" | "sendFailure" | "sendSystemMessage", _)
                if !self.brigadier.is_running_source(receiver) =>
            {
                Err(unknown())
            }
            // The supplier runs inside the call: the interpreter answers it
            // (`Runtime::invoke_send_success`); a host alone cannot run it.
            ("sendSuccess", _) => Err(unknown()),
            ("sendFailure" | "sendSystemMessage", "(Lnet/minecraft/network/chat/Component;)V") => {
                let kind = if r.name == "sendFailure" {
                    MessageKind::Failure
                } else {
                    MessageKind::System
                };
                let Some(text) =
                    CommandText::of(first.ok_or_else(unknown)?, &self.component_states)
                else {
                    return self.unknown_host_call(r);
                };
                self.brigadier
                    .queue(Pending::Text(CommandMessage { kind, text }))?;
                Ok(Value::Void)
            }
            _ => Err(unknown()),
        }
    }
}

impl<H: crate::runtime::Host> crate::runtime::Runtime<'_, H> {
    /// Whether calling `r` on `receiver` is calling a lambda's one abstract
    /// method through an interface neither the jar nor the JDK model
    /// declares (log4j's `TriConsumer`, which a command's feedback goes
    /// through). The marker records its creating site, not the interface
    /// method, so this asks for what a JVM call would need: a lambda of a jar
    /// method, a call with exactly the arguments that method takes after its
    /// captures, the same void-ness, and not an `Object` member.
    pub(crate) fn foreign_functional_call(
        &self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> bool {
        if matches!(r.name.as_str(), "equals" | "hashCode" | "toString") {
            return false;
        }
        let Some(callback) = crate::runtime::callback_marker::lambda_of(receiver) else {
            return false;
        };
        let Some(method) = self
            .class(&callback.target.owner)
            .and_then(|class| class.method(&callback.target.name, &callback.target.descriptor))
        else {
            return false;
        };
        let takes = arg_count(&callback.target.descriptor) + usize::from(!method.is_static());
        // An erased generic interface returns `Object` where the lambda's
        // method returns its own type: only void-ness has to agree.
        takes == callback.captures.len() + args.len()
            && (return_desc(&r.descriptor) == "V")
                == (return_desc(&callback.target.descriptor) == "V")
    }
}

/// The level-probe source a requirement is classified with: a player, so a
/// predicate that asks `isPlayer()` first still answers.
const PROBE_PLAYER: u128 = u128::MAX;

impl NativeJar {
    /// Follow a lambda that only forwards to another captured lambda
    /// (`handler::accept`) to the jar method it names, as `events.rs` does.
    fn command_callback_target(
        &self,
        mut target: MethodRef,
        mut captures: Vec<Value>,
    ) -> (MethodRef, Vec<Value>) {
        for _ in 0..8 {
            if self.classes.contains_key(&target.owner) {
                break;
            }
            let Some(inner) = captures.first().and_then(crate::runtime::callback_marker::lambda_of) else {
                break;
            };
            let mut next = inner.captures;
            next.extend(captures.drain(1..));
            (target, captures) = (inner.target, next);
        }
        (target, captures)
    }

    /// Call a functional-interface value the jar handed over (`Command`,
    /// `Predicate`, `Supplier`): a lambda or method reference to a jar method,
    /// or an object of a jar class implementing `method`+`descriptor`.
    fn invoke_functional(
        &self,
        callback: &Value,
        method: &str,
        descriptor: &str,
        args: Vec<Value>,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<Value, NativeError> {
        if *callback == Value::Ref(None) {
            return Err(NativeError::Metadata(format!(
                "a null {method} callback was called"
            )));
        }
        if let Some(parsed) = crate::runtime::callback_marker::lambda_of(callback) {
            let (target, mut captures) =
                self.command_callback_target(parsed.target, parsed.captures);
            let found = self
                .classes
                .get(&target.owner)
                .and_then(|class| class.method(&target.name, &target.descriptor))
                .ok_or_else(|| {
                    NativeError::Metadata(format!(
                        "{method} callback {}#{} is not a method of this jar",
                        target.owner, target.name
                    ))
                })?;
            let receiver = if found.is_static() {
                None
            } else if captures.is_empty() {
                return Err(NativeError::Metadata(
                    "instance callback has no captured receiver".into(),
                ));
            } else {
                Some(captures.remove(0))
            };
            captures.extend(args);
            if captures.len() != arg_count(&target.descriptor) {
                return Err(NativeError::Metadata(format!(
                    "{method} callback {}#{}{} takes {} arguments, got {}",
                    target.owner,
                    target.name,
                    target.descriptor,
                    arg_count(&target.descriptor),
                    captures.len()
                )));
            }
            return self.invoke_persistent(&target, receiver, &captures, host, budget);
        }
        if let Some(class) = crate::runtime::jar_object::object_class(callback)
            && self.classes.contains_key(class)
        {
            let mut current = class.to_owned();
            for _ in 0..32 {
                let Some(file) = self.classes.get(&current) else {
                    break;
                };
                if file.method(method, descriptor).is_some() {
                    let target = MethodRef {
                        owner: current,
                        name: method.into(),
                        descriptor: descriptor.into(),
                    };
                    return self.invoke_persistent(
                        &target,
                        Some(callback.clone()),
                        &args,
                        host,
                        budget,
                    );
                }
                if file.super_name.is_empty() {
                    break;
                }
                current = file.super_name.clone();
            }
        }
        Err(NativeError::Metadata(format!(
            "{method} callback {} is not a lambda or object of this jar",
            crate::runtime::describe_value(callback)
        )))
    }

    /// Run `f` with a command execution open on `host`: the façade answers
    /// for `sources`, strictly, and the call log is rolled back afterwards.
    fn with_command_execution<T>(
        &self,
        host: &mut StdHost,
        facade: Arc<EventFacade>,
        run: usize,
        invocation: Option<CommandInvocation>,
        sources: Vec<CommandSource>,
        f: impl FnOnce(&Self, &mut StdHost) -> T,
    ) -> (T, Vec<Pending>) {
        let marks = host.call_log_mark();
        let strict = std::mem::replace(&mut host.strict_unknown_host_calls, true);
        let context = EventContext {
            level: sources.first().and_then(|s| s.dimension.clone()),
            player: sources.first().and_then(|s| s.player),
            ..EventContext::default()
        };
        let outer_event = host.game_event.replace(Box::new(EventFiring::new(
            GameEvent::RegisterCommands,
            facade,
            context,
        )));
        host.refresh_player_views();
        let outer = host.brigadier.exec.replace(Box::new(Execution {
            run,
            invocation,
            sources,
            pending: Vec::new(),
        }));
        let out = f(self, host);
        let exec = std::mem::replace(&mut host.brigadier.exec, outer);
        if let Some(exec) = &exec {
            host.brigadier.keep(exec);
        }
        host.game_event = outer_event;
        host.refresh_player_views();
        host.strict_unknown_host_calls = strict;
        host.rewind_call_log(marks);
        (out, exec.map(|e| e.pending).unwrap_or_default())
    }

    /// Whether `requirement` lets `source` use a node, as a dispatch of its
    /// own ([`Self::check_requirement_in`]).
    pub fn check_requirement(
        &self,
        requirement: &Requirement,
        source: &CommandSource,
        facade: Arc<EventFacade>,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<bool, NativeError> {
        let dispatch = host.command_dispatch();
        self.check_requirement_in(dispatch, requirement, source, facade, host, budget)
    }

    /// Whether `requirement` lets `source` use a node in `dispatch`. A level
    /// compares; a jar predicate runs (`Predicate.test(source)`), strictly,
    /// with the dispatch's source object: the one every other check and the
    /// run of `dispatch` see.
    pub fn check_requirement_in(
        &self,
        CommandDispatch(run): CommandDispatch,
        requirement: &Requirement,
        source: &CommandSource,
        facade: Arc<EventFacade>,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<bool, NativeError> {
        let predicate = match requirement {
            Requirement::Level(level) => return Ok(source.level >= *level),
            Requirement::Predicate(predicate) => predicate.clone(),
        };
        let sources = vec![source.clone()];
        let (result, _) =
            self.with_command_execution(host, facade, run, None, sources, |jar, host| {
                jar.invoke_functional(
                    &predicate,
                    "test",
                    "(Ljava/lang/Object;)Z",
                    vec![handles::source(run, 0)],
                    host,
                    budget,
                )
            });
        Ok(result? == Value::Int(1))
    }

    /// The operator level the tree clients get shows a node with
    /// `requirement` at: the lowest level whose probe player passes it, on a
    /// server that is `dedicated` or not.
    ///
    /// The tree is built once, but vanilla asks a `requires` predicate per
    /// source and per use, so a probe cannot settle every predicate: one that
    /// lets no probe player through (a console-only check, one that reads a
    /// config) is owners-only in the tree, never hidden from everyone, and the
    /// game runs it again with the real source before the command runs. A
    /// predicate that refuses (reaches past the façade) is an error, which
    /// the caller treats the same way.
    pub fn requirement_level(
        &self,
        requirement: &Requirement,
        dedicated: bool,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<u8, NativeError> {
        let facade = Arc::new(EventFacade {
            dedicated,
            players: vec![FacadePlayer {
                uuid: PROBE_PLAYER,
                name: "Player".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: None,
                session: 0,
                life: 0,
            }],
            ..EventFacade::default()
        });
        for level in 0..=4 {
            let source = CommandSource {
                name: "Player".into(),
                level,
                player: Some(PROBE_PLAYER),
                dimension: Some("minecraft:overworld".into()),
            };
            if self.check_requirement(requirement, &source, Arc::clone(&facade), host, budget)? {
                return Ok(level);
            }
        }
        Ok(4)
    }

    /// Run one node's `Command.run(context)` for `invocation`, then the
    /// suppliers of its `sendSuccess` calls, through `host` (the host its
    /// registration ran on, so its statics are the mod's). `facade` is the
    /// server snapshot player and server markers answer from.
    pub fn run_command(
        &self,
        command: &Value,
        invocation: &CommandInvocation,
        facade: Arc<EventFacade>,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> CommandRun {
        let dispatch = host.command_dispatch();
        self.run_command_in(dispatch, command, invocation, facade, host, budget)
    }

    /// [`Self::run_command`] in `dispatch`: the command's source is the
    /// object the dispatch's requirement checks saw.
    pub fn run_command_in(
        &self,
        CommandDispatch(run): CommandDispatch,
        command: &Value,
        invocation: &CommandInvocation,
        facade: Arc<EventFacade>,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> CommandRun {
        let sources = vec![invocation.source.clone()];
        // The suppliers run as part of the same run: a lambda that kept the
        // context or the source still names them.
        let (result, pending) = self.with_command_execution(
            host,
            Arc::clone(&facade),
            run,
            Some(invocation.clone()),
            sources.clone(),
            |jar, host| {
                jar.invoke_functional(
                    command,
                    "run",
                    "(Lcom/mojang/brigadier/context/CommandContext;)I",
                    vec![handles::context(run)],
                    host,
                    budget,
                )
            },
        );
        let mut messages = Vec::new();
        // Nothing queued runs after the command now; kept for the outcome's shape.
        let refused: Option<String> = None;
        for item in pending {
            match item {
                Pending::Text(message) => messages.push(message),
            }
        }
        let outcome = match (result, refused) {
            (Err(NativeError::UncaughtException { class, message, .. }), _)
                if class == SYNTAX_EXCEPTION =>
            {
                let text = message.as_deref().map_or_else(
                    || CommandText::key("command.failed"),
                    |m| {
                        host.brigadier
                            .exception_texts
                            .get(m)
                            .cloned()
                            .unwrap_or(CommandText {
                                text: m.to_owned(),
                                translate: false,
                                component: None,
                            })
                    },
                );
                CommandOutcome::Syntax(text)
            }
            (Err(error), _) => CommandOutcome::Refused(error.to_string()),
            (Ok(_), Some(reason)) => CommandOutcome::Refused(reason),
            (Ok(Value::Int(result)), None) => CommandOutcome::Returned(result),
            (Ok(other), None) => {
                CommandOutcome::Refused(format!("Command.run returned {other:?}, not an int"))
            }
        };
        CommandRun { outcome, messages }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> StdHost {
        StdHost::new()
    }

    fn call(
        host: &mut StdHost,
        owner: &str,
        name: &str,
        desc: &str,
        receiver: &Value,
        args: &[Value],
    ) -> Value {
        let r = MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
        };
        host.brigadier_call(&r, receiver, args)
            .expect("modelled")
            .expect("answered")
    }

    fn invoke(host: &mut StdHost, owner: &str, name: &str, desc: &str, args: &[Value]) -> Value {
        let r = MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
        };
        host.brigadier_invoke(&r, args)
            .expect("modelled")
            .expect("answered")
    }

    const LITERAL: &str =
        "(Ljava/lang/String;)Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;";
    const THEN: &str = "(Lcom/mojang/brigadier/builder/ArgumentBuilder;)Lcom/mojang/brigadier/builder/ArgumentBuilder;";
    const EXECUTES: &str =
        "(Lcom/mojang/brigadier/Command;)Lcom/mojang/brigadier/builder/ArgumentBuilder;";
    const REGISTER: &str = "(Lcom/mojang/brigadier/builder/LiteralArgumentBuilder;)Lcom/mojang/brigadier/tree/LiteralCommandNode;";
    const BUILDER: &str = "com/mojang/brigadier/builder/LiteralArgumentBuilder";

    fn literal(host: &mut StdHost, name: &str) -> Value {
        invoke(
            host,
            "net/minecraft/commands/Commands",
            "literal",
            LITERAL,
            &[marker(name.into())],
        )
    }

    fn register(host: &mut StdHost, builder: &Value) -> Value {
        call(
            host,
            "com/mojang/brigadier/CommandDispatcher",
            "register",
            REGISTER,
            &handles::dispatcher(),
            std::slice::from_ref(builder),
        )
    }

    /// `getLevel` answers the source's own dimension when the host knows it, and refuses through
    /// the unknown-host-call path when it does not: a player whose dimension no mod API read gives.
    fn get_level(
        host: &mut StdHost,
        jar: &NativeJar,
        dimension: Option<&str>,
    ) -> (Result<Value, NativeError>, usize) {
        let source = CommandSource {
            name: "Ana".into(),
            level: 0,
            player: Some(7),
            dimension: dimension.map(str::to_owned),
        };
        let before = host.unknown_host_call_count();
        let call = MethodRef {
            owner: "net/minecraft/commands/CommandSourceStack".into(),
            name: "getLevel".into(),
            descriptor: "()Lnet/minecraft/server/level/ServerLevel;".into(),
        };
        let run = host.brigadier.new_run();
        let (result, _) = jar.with_command_execution(
            host,
            Arc::new(EventFacade::default()),
            run,
            None,
            vec![source],
            |_jar, host| {
                host.brigadier_call(&call, &handles::source(run, 0), &[])
                    .expect("modelled")
            },
        );
        (result, host.unknown_host_call_count() - before)
    }

    #[test]
    fn ma3_command_source_server_is_current_only_for_its_attempt() {
        use crate::runtime::Host;
        let jar = NativeJar::from_classes(std::iter::empty());
        let mut host = StdHost::new();
        host.start_server_views();
        host.set_server_levels(Some(&crate::runtime::ServerLevels {
            epoch: 51,
            ordered: vec![("demo:moon".into(), 1)],
        }));
        let source = CommandSource {
            name: "Ana".into(),
            level: 0,
            player: Some(7),
            dimension: Some("demo:moon".into()),
        };
        let run = host.brigadier.new_run();
        let get = MethodRef {
            owner: "net/minecraft/commands/CommandSourceStack".into(),
            name: "getServer".into(),
            descriptor: "()Lnet/minecraft/server/MinecraftServer;".into(),
        };
        let levels = MethodRef {
            owner: "net/minecraft/server/MinecraftServer".into(),
            name: "getAllLevels".into(),
            descriptor: "()Ljava/lang/Iterable;".into(),
        };
        let tick = MethodRef {
            owner: levels.owner.clone(),
            name: "getTickCount".into(),
            descriptor: "()I".into(),
        };
        let (alias, _) = jar.with_command_execution(
            &mut host,
            Arc::new(EventFacade {
                tick_count: 68,
                ..Default::default()
            }),
            run,
            None,
            vec![source],
            |_, host| {
                let alias = host
                    .invoke_instance(&get, &handles::source(run, 0), &[])
                    .unwrap();
                let fresh =
                    host.scope_server_level(crate::runtime::game_object::server_value("game/server".into()));
                let got = host.invoke_instance(&levels, &alias, &[]);
                assert!(got.is_ok(), "command alias map: {got:?}");
                assert_eq!(
                    got.unwrap(),
                    host.invoke_instance(&levels, &fresh, &[]).unwrap()
                );
                assert_eq!(
                    host.invoke_instance(&tick, &alias, &[]).unwrap(),
                    Value::Int(68)
                );
                let (Value::Host(x), Value::Host(y)) = (&alias, &fresh) else {
                    panic!()
                };
                assert_eq!(x.same_object(y), Some(true));
                alias
            },
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        host.start_server_views();
        host.set_server_levels(Some(&crate::runtime::ServerLevels {
            epoch: 52,
            ordered: vec![],
        }));
        let _ = host.invoke_instance(&levels, &alias, &[]);
        assert_eq!(host.counted_unknown_method_calls(&levels), 1);
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    #[test]
    fn ma3_completed_commands_belong_to_one_server_attempt() {
        use crate::runtime::Host;
        let jar = NativeJar::from_classes(std::iter::empty());
        let get = MethodRef {
            owner: "net/minecraft/commands/CommandSourceStack".into(),
            name: "getServer".into(),
            descriptor: "()Lnet/minecraft/server/MinecraftServer;".into(),
        };
        let levels = MethodRef {
            owner: "net/minecraft/server/MinecraftServer".into(),
            name: "getAllLevels".into(),
            descriptor: "()Ljava/lang/Iterable;".into(),
        };
        let source = MethodRef {
            owner: "com/mojang/brigadier/context/CommandContext".into(),
            name: "getSource".into(),
            descriptor: "()Ljava/lang/Object;".into(),
        };
        let command = |host: &mut StdHost| {
            let run = host.brigadier.new_run();
            let record = CommandSource {
                name: "Ana".into(),
                level: 0,
                player: Some(7),
                dimension: Some("demo:moon".into()),
            };
            let ((context, stack), _) = jar.with_command_execution(
                host,
                Arc::new(EventFacade::default()),
                run,
                None,
                vec![record],
                |_, h| {
                    let context = handles::context(run);
                    let stack = h.invoke_instance(&source, &context, &[]).unwrap();
                    (context, stack)
                },
            );
            let stack_again = host.invoke_instance(&source, &context, &[]).unwrap();
            assert_eq!(stack_again, stack);
            for receiver in [&stack, &stack_again] {
                let alias = host.invoke_instance(&get, receiver, &[]).unwrap();
                let fresh =
                    host.scope_server_level(crate::runtime::game_object::server_value("game/server".into()));
                let map = host.invoke_instance(&levels, &alias, &[]).unwrap();
                assert_eq!(map, host.invoke_instance(&levels, &fresh, &[]).unwrap());
            }
            (context, stack)
        };
        for empty in [true, false] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            let start = |host: &mut StdHost, epoch, zero| {
                host.start_server_views();
                let ordered = if zero {
                    vec![]
                } else {
                    vec![("demo:moon".into(), 1)]
                };
                host.set_server_levels(Some(&crate::runtime::ServerLevels { epoch, ordered }));
            };
            start(&mut host, 51, false);
            let (context, stack) = command(&mut host);
            assert_eq!(host.unknown_host_call_count(), 0);
            start(&mut host, 52, empty);
            for (receiver, r) in [(&stack, &get), (&context, &source)] {
                let before = host.unknown_host_call_count();
                let answer = host.invoke_instance(r, receiver, &[]);
                assert!(
                    matches!(&answer,Err(NativeError::UnknownHostCall(call)) if call==r),
                    "stale command {} empty={empty}: {answer:?}",
                    r.name
                );
                assert_eq!(host.counted_unknown_method_calls(r), 1);
                assert_eq!(host.unknown_host_call_count(), before + 1);
            }
            let _fresh = command(&mut host);
            assert_eq!(host.unknown_host_call_count(), 2);
        }
    }

    #[test]
    fn a_known_source_level_answers_and_an_unknown_one_refuses() {
        let jar = NativeJar::from_classes(std::iter::empty());
        let mut host = StdHost::new();
        let (console, calls) = get_level(&mut host, &jar, Some("minecraft:overworld"));
        assert_eq!(
            console.unwrap(),
            crate::runtime::game_object::server_value("game/level/minecraft:overworld".into())
        );
        assert_eq!(calls, 0);

        let (player, calls) = get_level(&mut host, &jar, None);
        assert!(matches!(player, Err(NativeError::UnknownHostCall(_))));
        assert_eq!(calls, 1);
    }

    #[test]
    fn then_builds_the_child_at_that_call() {
        // Brigadier's `then` stores `argument.build()` immediately: a command
        // set on the child builder afterwards is not in the tree.
        let mut h = host();
        let root = literal(&mut h, "home");
        let child = literal(&mut h, "set");
        call(
            &mut h,
            BUILDER,
            "then",
            THEN,
            &root,
            std::slice::from_ref(&child),
        );
        call(
            &mut h,
            BUILDER,
            "executes",
            EXECUTES,
            &child,
            &[crate::runtime::callback_marker::test_token("late")],
        );
        register(&mut h, &root);
        let tree = h.command_tree();
        let (_, home) = tree.roots().next().unwrap();
        let set = &tree.nodes[home.children[0]];
        assert_eq!(set.kind, NodeKind::Literal("set".into()));
        assert_eq!(set.command, None);
    }

    /// A stopped server's dispatcher is not the next one's (`StdHost::end_server`): the next
    /// server's tree starts at a new root, which holds only what the next registration adds,
    /// while a node kept from the stopped tree is still that node.
    #[test]
    fn the_next_servers_dispatcher_starts_a_new_tree() {
        const DISPATCHER: &str = "com/mojang/brigadier/CommandDispatcher";
        const GET_ROOT: &str = "()Lcom/mojang/brigadier/tree/RootCommandNode;";
        let mut h = host();
        let home = literal(&mut h, "home");
        let kept = register(&mut h, &home);
        let dispatcher = handles::dispatcher();
        let first_root = call(&mut h, DISPATCHER, "getRoot", GET_ROOT, &dispatcher, &[]);
        assert!(handles::node_id(&first_root).is_some());
        h.end_server();
        assert!(
            h.command_tree().roots().next().is_none(),
            "the old tree stayed"
        );
        let spawn = literal(&mut h, "spawn");
        register(&mut h, &spawn);
        let second_root = call(&mut h, DISPATCHER, "getRoot", GET_ROOT, &dispatcher, &[]);
        assert_ne!(first_root, second_root, "the next server got the old root");
        let tree = h.command_tree();
        let names: Vec<_> = tree.roots().map(|(_, node)| node.kind.clone()).collect();
        assert_eq!(names, [NodeKind::Literal("spawn".into())]);
        // The kept node is still `home`, never a node of the next tree.
        let kept_id = handles::node_id(&kept).expect("register answers the node");
        assert_eq!(
            h.brigadier.nodes[kept_id].kind,
            NodeKind::Literal("home".into())
        );
        assert_ne!(Some(kept_id), handles::node_id(&second_root));
    }

    /// The client dispatcher is not the server's: Fabric's `ClientCommandManager` builds its
    /// own `CommandDispatcher`, apart from the server `Commands`'. Each has its own root, a
    /// walk of one never meets the other's commands, the server tree the host reports holds
    /// only the server's, and a server stop leaves the client's tree.
    #[test]
    fn the_client_dispatcher_has_its_own_tree() {
        const DISPATCHER: &str = "com/mojang/brigadier/CommandDispatcher";
        const GET_ROOT: &str = "()Lcom/mojang/brigadier/tree/RootCommandNode;";
        const GET_CHILDREN: &str = "()Ljava/util/Collection;";
        const NODE: &str = "com/mojang/brigadier/tree/CommandNode";
        let mut h = host();
        h.note_client_join();
        let server = handles::dispatcher();
        let client = handles::client_dispatcher();
        let home = literal(&mut h, "home");
        register(&mut h, &home);
        let ping = literal(&mut h, "ping");
        call(
            &mut h,
            DISPATCHER,
            "register",
            REGISTER,
            &client,
            std::slice::from_ref(&ping),
        );
        let server_root = call(&mut h, DISPATCHER, "getRoot", GET_ROOT, &server, &[]);
        let client_root = call(&mut h, DISPATCHER, "getRoot", GET_ROOT, &client, &[]);
        assert_ne!(server_root, client_root, "the two dispatchers share a root");
        let names = |h: &mut StdHost, root: &Value| {
            let id = handles::node_id(root).expect("a root node");
            h.brigadier.nodes[id]
                .children
                .iter()
                .map(|&child| h.brigadier.nodes[child].kind.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&mut h, &server_root),
            [NodeKind::Literal("home".into())]
        );
        assert_eq!(
            names(&mut h, &client_root),
            [NodeKind::Literal("ping".into())]
        );
        // `getChildren` answers each root's own children.
        let before = h.unknown_host_call_count();
        let children = call(&mut h, NODE, "getChildren", GET_CHILDREN, &server_root, &[]);
        assert_ne!(children, Value::Ref(None));
        assert_eq!(h.unknown_host_call_count(), before);
        let tree = h.command_tree();
        let reported: Vec<_> = tree.roots().map(|(_, node)| node.kind.clone()).collect();
        assert_eq!(reported, [NodeKind::Literal("home".into())]);
        // The client census reads the client's own tree (second read M1).
        let tree = h.client_command_tree();
        let reported: Vec<_> = tree.roots().map(|(_, node)| node.kind.clone()).collect();
        assert_eq!(reported, [NodeKind::Literal("ping".into())]);
        // The server stops: the client's tree is its connection's, so it is untouched by the
        // server's reset, and the old root still holds `ping` for whoever kept it.
        h.end_server();
        let client_again = call(&mut h, DISPATCHER, "getRoot", GET_ROOT, &client, &[]);
        assert_eq!(client_again, client_root);
        assert_eq!(
            names(&mut h, &client_again),
            [NodeKind::Literal("ping".into())]
        );
        // The next join builds a new dispatcher (Fabric's `ClientPacketListenerMixin`, re-review
        // MA4): its root is new and empty, so `getChild("ping")` finds nothing, and the join is
        // counted once (second read B8: the dispatcher's handle is still the first join's).
        let before = h.unknown_host_call_count();
        h.note_client_join();
        assert_eq!(h.unknown_host_call_count(), before + 1, "the second join");
        let next_root = call(&mut h, DISPATCHER, "getRoot", GET_ROOT, &client, &[]);
        assert_ne!(
            next_root, client_root,
            "the second join kept the first's tree"
        );
        assert!(names(&mut h, &next_root).is_empty());
        assert!(h.client_command_tree().roots().next().is_none());
    }

    #[test]
    fn registering_a_name_twice_merges_like_add_child() {
        // `/home a` then `/home b` with a new command on `home`: one root
        // with both children, and the newer command.
        let mut h = host();
        for (child, command) in [
            ("a", crate::runtime::callback_marker::test_token("first")),
            ("b", crate::runtime::callback_marker::test_token("second")),
        ] {
            let root = literal(&mut h, "home");
            let leaf = literal(&mut h, child);
            call(&mut h, BUILDER, "then", THEN, &root, &[leaf]);
            call(&mut h, BUILDER, "executes", EXECUTES, &root, &[command]);
            register(&mut h, &root);
        }
        let tree = h.command_tree();
        let roots: Vec<_> = tree.roots().collect();
        assert_eq!(roots.len(), 1);
        let home = roots[0].1;
        assert_eq!(
            home.command,
            Some(crate::runtime::callback_marker::test_token("second"))
        );
        let names: Vec<_> = home
            .children
            .iter()
            .map(|&c| tree.nodes[c].kind.name().to_owned())
            .collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[test]
    fn command_permission_constants_keep_only_their_own_identity() {
        use crate::runtime::{Host, HostRef};
        let mut h = host();
        let mut other = host();
        let commands = "net/minecraft/commands/Commands";
        let permissions = "net/minecraft/server/permissions/Permissions";
        let permission = "Lnet/minecraft/server/permissions/Permission;";
        let check = "Lnet/minecraft/server/permissions/PermissionCheck;";
        let read = |h: &mut StdHost, owner: &str, name: &str, descriptor: &str| {
            let field = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            let Value::Host(value) = h.get_static(&field).unwrap() else {
                panic!("missing {field:?}");
            };
            value
        };
        let mut held = Vec::new();
        for (owner, name, desc, level) in [
            (permissions, "COMMANDS_OWNER", permission, 4),
            (commands, "LEVEL_OWNERS", check, 4),
            (commands, "LEVEL_GAMEMASTERS", check, 2),
            (commands, "LEVEL_ADMINS", check, 3),
            (permissions, "COMMANDS_GAMEMASTER", permission, 2),
        ] {
            let first = read(&mut h, owner, name, desc);
            assert_eq!(level_of(&Value::Host(first.clone())), Some(level));
            assert!(!first.canonical());
            let again = read(&mut h, owner, name, desc);
            assert_eq!(first.same_object(&again), Some(true), "{name}");
            assert!(h.is_strongly_reachable_handle(&first));
            assert_ne!(first.origin(), read(&mut other, owner, name, desc).origin());
            let fresh = HostRef::new(first.kind(), first.key());
            assert_eq!(first.same_object(&fresh), None);
            assert!(!h.is_strongly_reachable_handle(&fresh));
            held.push(first);
        }
        assert_eq!(held[0].same_object(&held[1]), Some(false));
        assert_eq!(held[1].same_object(&held[2]), Some(false));
        assert_eq!(held[2].same_object(&held[4]), Some(false));
        // Equal levels cannot settle whether these two declarations alias.
        let gm = read(&mut h, permissions, "COMMANDS_GAMEMASTER", permission);
        let selectors = read(&mut h, permissions, "COMMANDS_ENTITY_SELECTORS", permission);
        assert_eq!(gm.same_object(&selectors), None);
        assert_ne!(gm.origin(), selectors.origin());
        assert_eq!(gm.origin(), held[4].origin());
        assert!(!h.is_strongly_reachable_handle(&selectors));
        let factory = |h: &mut StdHost| {
            let Value::Host(predicate) = invoke(
                h,
                commands,
                "hasPermission",
                "(Lnet/minecraft/server/permissions/PermissionCheck;)Lnet/minecraft/server/permissions/PermissionProviderCheck;",
                &[Value::Host(held[2].clone())],
            ) else {
                panic!("missing predicate");
            };
            predicate
        };
        let a = factory(&mut h);
        let b = factory(&mut h);
        assert_ne!(a.origin(), b.origin());
        assert_eq!(a.same_object(&b), None);
        assert!(!h.is_strongly_reachable_handle(&a));
        assert_eq!(h.unknown_host_call_count(), 0);
        let mut field = MethodRef {
            owner: commands.into(),
            name: "LEVEL_OWNERS".into(),
            descriptor: permission.into(),
        };
        assert!(h.brigadier_static(&field).is_none());
        field.descriptor = check.into();
        let _ = h.get_field(&Value::Host(held[0].clone()), &field);
        assert_eq!(h.unknown_host_call_count(), 1);
        field.owner = "example/Commands".into();
        assert!(h.brigadier_static(&field).is_none());
    }

    #[test]
    fn registration_threshold_needs_this_hosts_resolved_constant() {
        use crate::runtime::{Host, HostRef, host_ref::JdkHierarchy};
        let mut h = host();
        let mut other = host();
        let mut factory = MethodRef {
            owner: "net/minecraft/commands/Commands".into(),
            name: "hasPermission".into(),
            descriptor: "(Lnet/minecraft/server/permissions/PermissionCheck;)Lnet/minecraft/server/permissions/PermissionProviderCheck;".into(),
        };
        let field = |name: &str| MethodRef {
            owner: "net/minecraft/commands/Commands".into(),
            name: name.into(),
            descriptor: "Lnet/minecraft/server/permissions/PermissionCheck;".into(),
        };
        for (name, level) in [
            ("LEVEL_GAMEMASTERS", 2),
            ("LEVEL_ADMINS", 3),
            ("LEVEL_OWNERS", 4),
        ] {
            let args = [h.get_static(&field(name)).unwrap()];
            let make = || {
                let Value::Host(result) = h.registration_predicate(&factory, &args).unwrap() else {
                    panic!("missing registration predicate")
                };
                result
            };
            let a = make();
            let b = make();
            assert_eq!(a.class(), Some(PROVIDER_CHECK));
            for class in [
                PROVIDER_CHECK,
                "java/lang/Object",
                "java/lang/Record",
                "java/util/function/Predicate",
            ] {
                assert_eq!(a.instance_of(class, &JdkHierarchy), Some(true));
            }
            assert_eq!(a.same_object(&a.clone()), Some(true));
            // One check, two calls: equal keys, two objects, one level.
            assert_eq!(a, b);
            assert_ne!(a.origin(), b.origin());
            assert_eq!(a.same_object(&b), Some(false));
            assert!(!h.is_strongly_reachable_handle(&a));
            assert_eq!(h.registration_level(&a.clone()), Some(level));
            assert_eq!(h.registration_level(&b), Some(level));
            // Neither the key as text nor equal values prove the factory made it.
            let text = HostRef::new(a.kind(), a.key());
            assert_eq!(a.same_object(&text), None);
            assert_eq!(h.registration_level(&text), None);
            let unproven = HostRef::of_values(HostKind::CommandRequirement, &args);
            assert_eq!(a.same_object(&unproven), None);
            let _ = other.get_static(&field(name)).unwrap();
            assert!(other.registration_predicate(&factory, &args).is_none());
            assert_eq!(other.registration_level(&a), None);
        }
        for bad in [
            Value::Ref(None),
            permission_level_marker(2),
            h.get_static(&field("LEVEL_ALL")).unwrap(),
            h.get_static(&field("LEVEL_MODERATORS")).unwrap(),
            // This host's own level 2 constant, but a `Permission`, not a check.
            h.get_static(&MethodRef {
                owner: "net/minecraft/server/permissions/Permissions".into(),
                name: "COMMANDS_GAMEMASTER".into(),
                descriptor: "Lnet/minecraft/server/permissions/Permission;".into(),
            })
            .unwrap(),
            handles::permission(handles::PERMISSION_CHECK, 2),
            handles::permission(handles::PERMISSION, 2),
            handles::permission(PERMISSION_SET, 2),
            handles::permission(REQUIRES, 2),
            Value::Host(HostRef::new(HostKind::UnknownValue, "missing")),
        ] {
            assert!(h.registration_predicate(&factory, &[bad]).is_none());
        }
        let args = [h.get_static(&field("LEVEL_ADMINS")).unwrap()];
        assert!(h.registration_predicate(&factory, &[]).is_none());
        assert!(
            h.registration_predicate(&factory, &[args[0].clone(), args[0].clone()])
                .is_none()
        );
        factory.descriptor = "(Ljava/lang/Object;)Ljava/util/function/Predicate;".into();
        assert!(h.registration_predicate(&factory, &args).is_none());
    }

    #[test]
    fn permission_levels_compare_like_the_level_based_set() {
        let mut h = host();
        let gamemaster = h
            .brigadier_static(&MethodRef {
                owner: "net/minecraft/server/permissions/Permissions".into(),
                name: "COMMANDS_GAMEMASTER".into(),
                descriptor: "Lnet/minecraft/server/permissions/Permission;".into(),
            })
            .unwrap();
        let has = "(Lnet/minecraft/server/permissions/Permission;)Z";
        let set = |level: u8| handles::permission(PERMISSION_SET, level);
        let owner = "net/minecraft/server/permissions/PermissionSet";
        assert_eq!(
            call(
                &mut h,
                owner,
                "hasPermission",
                has,
                &set(1),
                std::slice::from_ref(&gamemaster)
            ),
            Value::Int(0)
        );
        assert_eq!(
            call(
                &mut h,
                owner,
                "hasPermission",
                has,
                &set(2),
                std::slice::from_ref(&gamemaster)
            ),
            Value::Int(1)
        );
        // `new Permission.HasCommandLevel(PermissionLevel.ADMINS)`.
        let admins = h
            .brigadier_static(&MethodRef {
                owner: PERMISSION_LEVEL.into(),
                name: "ADMINS".into(),
                descriptor: format!("L{PERMISSION_LEVEL};"),
            })
            .unwrap();
        let object = marker("net/minecraft/server/permissions/Permission$HasCommandLevel#7".into());
        call(
            &mut h,
            "net/minecraft/server/permissions/Permission$HasCommandLevel",
            "<init>",
            "(Lnet/minecraft/server/permissions/PermissionLevel;)V",
            &object,
            &[admins],
        );
        assert_eq!(
            call(
                &mut h,
                owner,
                "hasPermission",
                has,
                &set(2),
                std::slice::from_ref(&object)
            ),
            Value::Int(0)
        );
        assert_eq!(
            call(&mut h, owner, "hasPermission", has, &set(3), &[object]),
            Value::Int(1)
        );
    }

    #[test]
    fn requires_with_a_level_check_records_the_level() {
        let mut h = host();
        let check = h
            .brigadier_static(&MethodRef {
                owner: "net/minecraft/commands/Commands".into(),
                name: "LEVEL_GAMEMASTERS".into(),
                descriptor: "Lnet/minecraft/server/permissions/PermissionCheck;".into(),
            })
            .unwrap();
        let predicate = invoke(
            &mut h,
            "net/minecraft/commands/Commands",
            "hasPermission",
            "(Lnet/minecraft/server/permissions/PermissionCheck;)Lnet/minecraft/server/permissions/PermissionProviderCheck;",
            &[check],
        );
        let root = literal(&mut h, "op_only");
        call(
            &mut h,
            BUILDER,
            "requires",
            "(Ljava/util/function/Predicate;)Lcom/mojang/brigadier/builder/ArgumentBuilder;",
            &root,
            &[predicate],
        );
        register(&mut h, &root);
        let tree = h.command_tree();
        assert_eq!(
            tree.roots().next().unwrap().1.requirement,
            Some(Requirement::Level(2))
        );
    }

    #[test]
    fn an_unknown_argument_type_is_kept_as_unmodelled() {
        let mut h = host();
        let custom = marker("example/ColourArgument#3".into());
        let node = invoke(
            &mut h,
            "net/minecraft/commands/Commands",
            "argument",
            "(Ljava/lang/String;Lcom/mojang/brigadier/arguments/ArgumentType;)Lcom/mojang/brigadier/builder/RequiredArgumentBuilder;",
            &[marker("colour".into()), custom],
        );
        let root = literal(&mut h, "paint");
        call(&mut h, BUILDER, "then", THEN, &root, &[node]);
        register(&mut h, &root);
        let tree = h.command_tree();
        let paint = tree.roots().next().unwrap().1;
        assert_eq!(
            tree.nodes[paint.children[0]].kind,
            NodeKind::Argument {
                name: "colour".into(),
                kind: ArgumentKind::Unmodelled("example/ColourArgument".into())
            }
        );
    }

    #[test]
    fn redirect_refuses_a_node_with_children_like_brigadier() {
        let mut h = host();
        let target = literal(&mut h, "teleport");
        let target_node = register(&mut h, &target);
        let alias = literal(&mut h, "tp2");
        let child = literal(&mut h, "x");
        call(&mut h, BUILDER, "then", THEN, &alias, &[child]);
        let r = MethodRef {
            owner: BUILDER.into(),
            name: "redirect".into(),
            descriptor: "(Lcom/mojang/brigadier/tree/CommandNode;)Lcom/mojang/brigadier/builder/ArgumentBuilder;".into(),
        };
        let result = h.brigadier_call(&r, &alias, &[target_node]).unwrap();
        assert!(
            matches!(result, Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/IllegalStateException")
        );
    }

    #[test]
    fn source_send_failure_and_system_message_count_unresolvable_component() {
        let mut h = host();
        let component = crate::runtime::host_component::translatable("k");
        let bad_arg = crate::runtime::jar_object::handle("java/lang/Object#0".into());
        crate::runtime::host_component::change(
            &mut h.component_states,
            &component,
            &crate::runtime::facade_text::argument,
            |state| state.args = Some(vec![bad_arg]),
        )
        .unwrap();
        h.brigadier.exec = Some(Box::new(Execution {
            run: 0,
            invocation: None,
            sources: vec![CommandSource {
                name: "Server".into(),
                level: 4,
                player: None,
                dimension: None,
            }],
            pending: Vec::new(),
        }));
        let source = handles::source(0, 0);
        for name in ["sendFailure", "sendSystemMessage"] {
            let r = MethodRef {
                owner: "net/minecraft/commands/CommandSourceStack".into(),
                name: name.into(),
                descriptor: "(Lnet/minecraft/network/chat/Component;)V".into(),
            };
            let result = h
                .brigadier_call(&r, &source, std::slice::from_ref(&component))
                .unwrap();
            assert_eq!(result.unwrap(), Value::Void, "{name}");
        }
        assert!(h.brigadier.exec.as_ref().unwrap().pending.is_empty());
        assert_eq!(h.unknown_host_call_count(), 2);
    }

    fn console() -> CommandSource {
        CommandSource {
            name: "Server".into(),
            level: 4,
            player: None,
            dimension: Some("minecraft:overworld".into()),
        }
    }

    fn send_failure() -> MethodRef {
        MethodRef {
            owner: SOURCE_STACK.into(),
            name: "sendFailure".into(),
            descriptor: "(Lnet/minecraft/network/chat/Component;)V".into(),
        }
    }

    fn open(h: &mut StdHost) -> (OpenCommand, Value) {
        h.open_command_source(console(), Arc::default()).unwrap()
    }

    fn failure(text: &str) -> CommandMessage {
        CommandMessage {
            kind: MessageKind::Failure,
            text: CommandText {
                text: text.into(),
                translate: false,
                component: None,
            },
        }
    }

    #[test]
    fn an_embedders_command_collects_literal_failures_in_order() {
        let mut h = host();
        let (run, source) = open(&mut h);
        assert!(h.game_event.is_some());
        // `literal("")` is a literal too; percent signs and quotes are text, not a format.
        let texts = ["Error - a \"b\" %s \u{e9}", ""];
        for text in texts {
            let message = crate::runtime::host_component::literal(text);
            assert!(h.send_command_failure(&send_failure(), &source, &[message]));
        }
        assert_eq!(
            h.close_command_source(run).unwrap(),
            texts.map(failure).to_vec()
        );
        assert!(h.game_event.is_none() && h.brigadier.exec.is_none());
        assert_eq!(h.unknown_host_call_count(), 0);
    }

    #[test]
    fn an_embedders_command_accepts_nothing_but_a_bare_literal_failure() {
        let mut h = host();
        let (run, source) = open(&mut h);
        let literal = crate::runtime::host_component::literal("no");
        let styled = crate::runtime::host_component::literal("no");
        crate::runtime::host_component::change(
            &mut h.component_states,
            &styled,
            &crate::runtime::facade_text::argument,
            |state| state.siblings.push(crate::runtime::host_component::literal("more")),
        )
        .unwrap();
        for message in [
            styled,
            crate::runtime::host_component::translatable("commands.help.failed"),
            Value::Ref(None),
            marker("no".into()),
            source.clone(),
        ] {
            assert!(!h.send_command_failure(&send_failure(), &source, &[message]));
        }
        assert!(!h.send_command_failure(&send_failure(), &source, &[]));
        for (owner, name, descriptor) in [
            (
                SOURCE_STACK,
                "sendSystemMessage",
                "(Lnet/minecraft/network/chat/Component;)V",
            ),
            (
                SOURCE_STACK,
                "sendFailure",
                "(Lnet/minecraft/network/chat/Component;Z)V",
            ),
            (
                "example/Source",
                "sendFailure",
                "(Lnet/minecraft/network/chat/Component;)V",
            ),
        ] {
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert!(!h.send_command_failure(&r, &source, std::slice::from_ref(&literal)));
        }
        assert!(!h.send_command_failure(
            &send_failure(),
            &Value::Ref(None),
            std::slice::from_ref(&literal)
        ));
        assert!(h.close_command_source(run).unwrap().is_empty());
    }

    fn send_success() -> MethodRef {
        MethodRef {
            owner: SOURCE_STACK.into(),
            name: "sendSuccess".into(),
            descriptor: SEND_SUCCESS.into(),
        }
    }

    #[test]
    fn an_embedders_command_accepts_a_bare_literal_success_without_the_broadcast() {
        let mut h = host();
        let (run, source) = open(&mut h);
        let r = send_success();
        assert!(h.admits_command_success(&r, &source, false));
        // To the operators too: other methods, which nothing here vouches for.
        assert!(!h.admits_command_success(&r, &source, true));
        assert!(!h.admits_command_success(&send_failure(), &source, false));
        assert!(!h.admits_command_success(&r, &Value::Ref(None), false));

        // What Kiwi's `KUtil.clickToCopy` makes of its result, whole and field by field.
        let fields = [
            (
                "click_event",
                serde_json::json!({"action": "copy_to_clipboard", "value": "42"}),
            ),
            (
                "hover_event",
                serde_json::json!({"action": "show_text", "value": {"translate": "chat.copy.click"}}),
            ),
            ("insertion", serde_json::json!("42")),
            ("color", serde_json::json!("green")),
        ];
        let mut lossy = vec![
            crate::runtime::host_component::translatable("chat.copy.click"),
            Value::Ref(None),
            marker("42".into()),
        ];
        for chosen in (0..fields.len())
            .map(|at| at..at + 1)
            .chain(std::iter::once(0..3))
        {
            let styled = crate::runtime::host_component::literal("42");
            crate::runtime::host_component::change(
                &mut h.component_states,
                &styled,
                &crate::runtime::facade_text::argument,
                |state| {
                    for (key, value) in &fields[chosen] {
                        state.base.insert((*key).to_owned(), value.clone());
                    }
                },
            )
            .unwrap();
            lossy.push(styled);
        }
        for message in &lossy {
            assert!(!h.send_command_success(&r, &source, message), "{message:?}");
        }

        let literal = crate::runtime::host_component::literal("42");
        assert!(h.send_command_success(&r, &source, &literal));
        h.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!h.admits_command_success(&r, &source, false));
        assert!(!h.send_command_success(&r, &source, &literal));
        h.install_game_mixins(crate::runtime::GameMixins::Selected(
            crate::runtime::Selection::default().with_empty_field_stores().into(),
        ));
        assert!(h.admits_command_success(&r, &source, false));
        assert_eq!(
            h.close_command_source(run).unwrap(),
            [CommandMessage {
                kind: MessageKind::Success { broadcast: false },
                ..failure("42")
            }]
        );
        assert!(!h.admits_command_success(&r, &source, false));
        assert!(!h.send_command_success(&r, &source, &literal));
    }

    #[test]
    fn an_embedders_source_ends_with_its_command() {
        let mut h = host();
        let literal = [crate::runtime::host_component::literal("no")];
        let (first, old) = open(&mut h);
        assert!(h.open_command_source(console(), Arc::default()).is_err());
        // The refused second command left the first one open.
        assert!(h.send_command_failure(&send_failure(), &old, &literal));
        assert_eq!(h.close_command_source(first).unwrap(), [failure("no")]);
        assert!(!h.send_command_failure(&send_failure(), &old, &literal));
        assert!(h.brigadier.source(&old).is_none());

        let (second, new) = open(&mut h);
        assert_ne!(old, new);
        assert!(!h.send_command_failure(&send_failure(), &old, &literal));
        assert!(h.send_command_failure(&send_failure(), &new, &literal));
        // A new server drops the run, and the old run cannot take the new firing away.
        h.start_server_views();
        assert!(!h.send_command_failure(&send_failure(), &new, &literal));
        let (third, _) = open(&mut h);
        assert!(h.close_command_source(second).is_err());
        assert!(h.brigadier.exec.is_some() && h.game_event.is_some());
        assert!(h.close_command_source(third).unwrap().is_empty());
    }

    #[test]
    fn an_embedders_failure_waits_for_the_launchs_mixins() {
        let mut h = host();
        let (run, source) = open(&mut h);
        let literal = [crate::runtime::host_component::literal("no")];
        h.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!h.send_command_failure(&send_failure(), &source, &literal));
        h.install_game_mixins(crate::runtime::GameMixins::Selected(
            crate::runtime::Selection::default().with_empty_field_stores().into(),
        ));
        assert!(h.send_command_failure(&send_failure(), &source, &literal));
        assert_eq!(h.close_command_source(run).unwrap().len(), 1);
    }
}
