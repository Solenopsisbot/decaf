//! Game events a jar subscribes to, named at registration and run later.
//!
//! A Fabric, NeoForge or Forge mod hooks the server by registering a listener
//! during its entrypoint: `ServerTickEvents.END_SERVER_TICK.register(...)`,
//! `NeoForge.EVENT_BUS.addListener(this::onTick)`, an `@EventBusSubscriber`
//! class, or Forge's per-event `ServerTickEvent.Post.BUS.addListener(...)`.
//! The interpreter records those calls as host invocations; this module turns
//! them into [`GameListener`]s with a stable identity ([`GameEvent`], the
//! loader, and the Fabric field or event class it came from) and runs one
//! listener when the game fires its event ([`NativeJar::run_game_listener`]).
//!
//! # The façade a listener sees
//!
//! A callback receives bounded markers, never live game objects: the server is
//! `game/server`, a level `game/level/<dimension>`, a player
//! `game/player/<uuid>`; a NeoForge/Forge event object is a host handle of its class
//! (`host_game_event.rs`).
//! The game hands a snapshot ([`EventFacade`]) and the firing's context
//! ([`EventContext`]) to each firing, and the markers answer the few methods
//! callbacks call first (`getTickCount`, `getPlayerList().getPlayers()`,
//! `level.dimension()`, `player.getUUID()`, `event.getServer()`,
//! `setCanceled`...). Any other instance call on a façade marker fails the
//! listener with [`NativeError::UnknownHostCall`] naming that call: the caller
//! disables the listener and logs the reason once. A neutral `null`/`0` would
//! let the callback carry on with made-up state, which is worse than not
//! running it.
//!
//! # Results and cancellation
//!
//! [`EventFiring`] carries the firing's outcome across listeners (and across
//! jars, since each jar has its own host):
//!
//! - Fabric `boolean` callbacks (`ALLOW_DEATH`, `PlayerBlockBreakEvents.BEFORE`)
//!   stop at the first `false` and cancel, as Fabric's array-backed invoker does.
//! - Fabric `InteractionResult` callbacks (`UseBlockCallback`...) stop at the
//!   first result that is not `PASS`, which then replaces vanilla's handling.
//! - NeoForge/Forge listeners cancel with `setCanceled(true)` (or a Forge
//!   `Predicate` listener returning `true`); a later listener that did not ask
//!   for cancelled events (`receiveCanceled`) is skipped.
//!
//! # Order
//!
//! Listeners run in the loaders' own order ([`order`]): Fabric phases
//! (`register(phase, listener)`, `addPhaseOrdering`), NeoForge/Forge
//! `EventPriority`, then registration order, across every jar as one event.

pub mod order;

use std::{collections::BTreeMap, sync::Arc};

pub use order::{ListenerOrder, PhaseOrdering, dispatch_order};

use crate::runtime::{
    ExecutionBudget, HostInvocation, HostRef, MethodRef, NativeError, NativeJar, StdHost, Value,
    arg_count, component_value, expect_ref, facade_server, return_desc,
    server_values::{BLOCK_STATE, DEFAULT_BLOCK_STATE},
    stable_hash, uuid_value,
};

pub use crate::runtime::facade_server::{GameRuleValue, ServerFacts};

/// A complete ordered pre-unload visit, independent of clocks. Each member is
/// (dimension ID, open generation). An empty visit carries no epoch evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerLevels {
    pub epoch: u64,
    pub ordered: Vec<(String, u32)>,
}
pub use crate::runtime::facade_break_hand::{BreakHand, Durability};
pub use crate::runtime::facade_world::{FacadeStack, HeldItems};

/// One game event the game can fire, whatever loader named it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GameEvent {
    /// Before the levels load (Fabric `SERVER_STARTING`, NeoForge/Forge
    /// `ServerAboutToStartEvent`).
    ServerStarting,
    /// After the levels load and the server is ready (Fabric `SERVER_STARTED`;
    /// NeoForge/Forge `ServerStartingEvent` then `ServerStartedEvent`).
    ServerStarted,
    /// The stop begins, everyone still connected.
    ServerStopping,
    /// After the final save.
    ServerStopped,
    /// Each server tick, before any level ticks.
    ServerTickStart,
    /// Each server tick, after every level ticked.
    ServerTickEnd,
    /// One level's tick starts.
    LevelTickStart,
    /// One level's tick ends.
    LevelTickEnd,
    /// A level loaded.
    LevelLoad,
    /// A level unloaded.
    LevelUnload,
    /// A player finished joining.
    PlayerJoin,
    /// A player left.
    PlayerLeave,
    /// An entity was added to a level.
    EntityLoad,
    /// A living entity is about to die; cancellable.
    LivingAllowDeath,
    /// A living entity died.
    LivingAfterDeath,
    /// A player uses (right-clicks) a block; result-returning.
    UseBlock,
    /// A player uses the held item; result-returning.
    UseItem,
    /// A player attacks an entity; result-returning.
    AttackEntity,
    /// A player is about to break a block; cancellable.
    BlockBreakBefore,
    /// A player broke a block.
    BlockBreakAfter,
    /// A player starts digging (left-clicks) a block; result-returning
    /// (Fabric `AttackBlockCallback`, NeoForge `PlayerInteractEvent.LeftClickBlock`).
    AttackBlock,
    /// A player uses (right-clicks) an entity; result-returning (Fabric
    /// `UseEntityCallback`, NeoForge `PlayerInteractEvent.EntityInteract`).
    UseEntity,
    /// A [`GameEvent::BlockBreakBefore`] listener cancelled the break
    /// (Fabric `PlayerBlockBreakEvents.CANCELED`).
    BlockBreakCanceled,
    /// An entity left a level (Fabric `ENTITY_UNLOAD`, NeoForge
    /// `EntityLeaveLevelEvent`).
    EntityUnload,
    /// A living entity is about to be hurt; cancellable (Fabric
    /// `ALLOW_DAMAGE`, NeoForge `LivingIncomingDamageEvent`).
    LivingAllowDamage,
    /// A living entity was hurt (Fabric `AFTER_DAMAGE`, NeoForge
    /// `LivingDamageEvent.Post`).
    LivingAfterDamage,
    /// A player respawned or came back from the End (Fabric `AFTER_RESPAWN`,
    /// NeoForge `PlayerRespawnEvent`).
    PlayerRespawn,
    /// The respawned player copies what it keeps from the old one (Fabric
    /// `COPY_FROM`, NeoForge `PlayerEvent.Clone`).
    PlayerCopy,
    /// A player moved to another dimension (Fabric
    /// `AFTER_PLAYER_CHANGE_LEVEL`, NeoForge `PlayerChangedDimensionEvent`).
    PlayerChangeLevel,
    /// The server builds its command tree (Fabric `CommandRegistrationCallback`,
    /// NeoForge/Forge `RegisterCommandsEvent`): the listener registers on the
    /// Brigadier façade (`brigadier.rs`).
    RegisterCommands,
    /// The client builds its Brigadier command tree (Fabric ClientCommandRegistrationCallback).
    ClientRegisterCommands,
    // Client events: the window's own points fire them, never a server
    // (`client_surface` holds the façade they see).
    /// The client finished starting, before its first tick (Fabric
    /// `CLIENT_STARTED`).
    ClientStarted,
    /// The client is about to stop (Fabric `CLIENT_STOPPING`).
    ClientStopping,
    /// Each client tick's start (Fabric `START_CLIENT_TICK`, NeoForge
    /// `ClientTickEvent.Pre`), in a world or not.
    ClientTickStart,
    /// Each client tick's end (Fabric `END_CLIENT_TICK`, NeoForge
    /// `ClientTickEvent.Post`).
    ClientTickEnd,
    /// The client level's tick starts (Fabric `ClientTickEvents.START_LEVEL_TICK`).
    ClientLevelTickStart,
    /// The client level's tick ends.
    ClientLevelTickEnd,
    /// The client joined a world and play is ready (Fabric
    /// `ClientPlayConnectionEvents.JOIN`, NeoForge `ClientPlayerNetworkEvent.LoggingIn`).
    ClientJoin,
    /// The client left its world (Fabric `ClientPlayConnectionEvents.DISCONNECT`,
    /// NeoForge `ClientPlayerNetworkEvent.LoggingOut`).
    ClientDisconnect,
    /// NeoForge's mod-bus `RegisterKeyMappingsEvent`, fired once after the
    /// client entrypoints ran.
    ClientRegisterKeyMappings,
    /// NeoForge's mod-bus `RegisterGuiLayersEvent`, fired once after the
    /// client entrypoints ran.
    ClientRegisterGuiLayers,
    /// An item's tooltip is being built (Fabric `ItemTooltipCallback.EVENT`,
    /// NeoForge `ItemTooltipEvent`): the listener edits its lines.
    ClientItemTooltip,
    /// NeoForge's client mod-bus reload-listener registration event.
    ClientReloadListeners,
}

impl GameEvent {
    /// Every event, in declaration order (the bit order of [`Self::bit`]).
    pub const ALL: [GameEvent; 43] = [
        GameEvent::ServerStarting,
        GameEvent::ServerStarted,
        GameEvent::ServerStopping,
        GameEvent::ServerStopped,
        GameEvent::ServerTickStart,
        GameEvent::ServerTickEnd,
        GameEvent::LevelTickStart,
        GameEvent::LevelTickEnd,
        GameEvent::LevelLoad,
        GameEvent::LevelUnload,
        GameEvent::PlayerJoin,
        GameEvent::PlayerLeave,
        GameEvent::EntityLoad,
        GameEvent::LivingAllowDeath,
        GameEvent::LivingAfterDeath,
        GameEvent::UseBlock,
        GameEvent::UseItem,
        GameEvent::AttackEntity,
        GameEvent::BlockBreakBefore,
        GameEvent::BlockBreakAfter,
        GameEvent::AttackBlock,
        GameEvent::UseEntity,
        GameEvent::BlockBreakCanceled,
        GameEvent::EntityUnload,
        GameEvent::LivingAllowDamage,
        GameEvent::LivingAfterDamage,
        GameEvent::PlayerRespawn,
        GameEvent::PlayerCopy,
        GameEvent::PlayerChangeLevel,
        GameEvent::RegisterCommands,
        GameEvent::ClientRegisterCommands,
        GameEvent::ClientStarted,
        GameEvent::ClientStopping,
        GameEvent::ClientTickStart,
        GameEvent::ClientTickEnd,
        GameEvent::ClientLevelTickStart,
        GameEvent::ClientLevelTickEnd,
        GameEvent::ClientJoin,
        GameEvent::ClientDisconnect,
        GameEvent::ClientRegisterKeyMappings,
        GameEvent::ClientRegisterGuiLayers,
        GameEvent::ClientItemTooltip,
        GameEvent::ClientReloadListeners,
    ];

    /// The stable name logs and reports use.
    pub fn name(self) -> &'static str {
        match self {
            GameEvent::ServerStarting => "server_starting",
            GameEvent::ServerStarted => "server_started",
            GameEvent::ServerStopping => "server_stopping",
            GameEvent::ServerStopped => "server_stopped",
            GameEvent::ServerTickStart => "server_tick_start",
            GameEvent::ServerTickEnd => "server_tick_end",
            GameEvent::LevelTickStart => "level_tick_start",
            GameEvent::LevelTickEnd => "level_tick_end",
            GameEvent::LevelLoad => "level_load",
            GameEvent::LevelUnload => "level_unload",
            GameEvent::PlayerJoin => "player_join",
            GameEvent::PlayerLeave => "player_leave",
            GameEvent::EntityLoad => "entity_load",
            GameEvent::LivingAllowDeath => "living_allow_death",
            GameEvent::LivingAfterDeath => "living_after_death",
            GameEvent::UseBlock => "use_block",
            GameEvent::UseItem => "use_item",
            GameEvent::AttackEntity => "attack_entity",
            GameEvent::BlockBreakBefore => "block_break_before",
            GameEvent::BlockBreakAfter => "block_break_after",
            GameEvent::AttackBlock => "attack_block",
            GameEvent::UseEntity => "use_entity",
            GameEvent::BlockBreakCanceled => "block_break_canceled",
            GameEvent::EntityUnload => "entity_unload",
            GameEvent::LivingAllowDamage => "living_allow_damage",
            GameEvent::LivingAfterDamage => "living_after_damage",
            GameEvent::PlayerRespawn => "player_respawn",
            GameEvent::PlayerCopy => "player_copy",
            GameEvent::PlayerChangeLevel => "player_change_level",
            GameEvent::RegisterCommands => "register_commands",
            GameEvent::ClientRegisterCommands => "client_register_commands",
            GameEvent::ClientStarted => "client_started",
            GameEvent::ClientStopping => "client_stopping",
            GameEvent::ClientTickStart => "client_tick_start",
            GameEvent::ClientTickEnd => "client_tick_end",
            GameEvent::ClientLevelTickStart => "client_level_tick_start",
            GameEvent::ClientLevelTickEnd => "client_level_tick_end",
            GameEvent::ClientJoin => "client_join",
            GameEvent::ClientDisconnect => "client_disconnect",
            GameEvent::ClientRegisterKeyMappings => "client_register_key_mappings",
            GameEvent::ClientRegisterGuiLayers => "client_register_gui_layers",
            GameEvent::ClientItemTooltip => "client_item_tooltip",
            GameEvent::ClientReloadListeners => "client_reload_listeners",
        }
    }

    /// One bit per event, for a caller's "does anything listen" mask (the
    /// top bits stay free for a caller's own flags).
    pub fn bit(self) -> u64 {
        1 << (self as u64)
    }

    /// Whether a NeoForge/Forge listener's `setCanceled(true)` means anything.
    pub fn cancellable(self) -> bool {
        matches!(
            self,
            GameEvent::LivingAllowDeath
                | GameEvent::UseBlock
                | GameEvent::UseItem
                | GameEvent::AttackEntity
                | GameEvent::BlockBreakBefore
                | GameEvent::AttackBlock
                | GameEvent::UseEntity
                | GameEvent::LivingAllowDamage
                // NeoForge's `EntityJoinLevelEvent` keeps the entity out.
                | GameEvent::EntityLoad
        )
    }

    /// Whether only a client (the window) fires it; a server keeps none of
    /// these listeners.
    pub fn is_client(self) -> bool {
        matches!(
            self,
            GameEvent::ClientRegisterCommands
                | GameEvent::ClientStarted
                | GameEvent::ClientStopping
                | GameEvent::ClientTickStart
                | GameEvent::ClientTickEnd
                | GameEvent::ClientLevelTickStart
                | GameEvent::ClientLevelTickEnd
                | GameEvent::ClientJoin
                | GameEvent::ClientDisconnect
                | GameEvent::ClientRegisterKeyMappings
                | GameEvent::ClientRegisterGuiLayers
                | GameEvent::ClientItemTooltip
                | GameEvent::ClientReloadListeners
        )
    }
}

/// Which loader API a listener was registered through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventLoader {
    Fabric,
    NeoForge,
    Forge,
}

/// The argument list a Fabric callback interface declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// `(MinecraftServer)`
    Server,
    /// `(ServerLevel)`
    Level,
    /// `(MinecraftServer, ServerLevel)`
    ServerLevel,
    /// `(ServerGamePacketListenerImpl, PacketSender, MinecraftServer)`
    Join,
    /// `(ServerGamePacketListenerImpl, MinecraftServer)`
    Disconnect,
    /// `(ServerPlayer)`
    Player,
    /// `(Entity, ServerLevel)`
    EntityLevel,
    /// `(LivingEntity, DamageSource, float)`
    EntityDamageAmount,
    /// `(LivingEntity, DamageSource)`
    EntityDamage,
    /// `(Level, Player, BlockPos, BlockState, BlockEntity)`
    BlockBreak,
    /// `(Player, Level, InteractionHand, BlockHitResult)`
    UseBlock,
    /// `(Player, Level, InteractionHand)`
    UseItem,
    /// `(Player, Level, InteractionHand, Entity, EntityHitResult)`: attacking
    /// or using an entity.
    AttackEntity,
    /// `(Player, Level, InteractionHand, BlockPos, Direction)`
    AttackBlock,
    /// `(LivingEntity, DamageSource, float baseTaken, float taken, boolean blocked)`
    AfterDamage,
    /// `(ServerPlayer oldPlayer, ServerPlayer newPlayer, boolean alive)`
    PlayerPair,
    /// `(ServerPlayer, ServerLevel origin, ServerLevel destination)`
    ChangeLevel,
    /// `(CommandDispatcher, CommandBuildContext, Commands.CommandSelection)`
    Commands,
    /// (CommandDispatcher, CommandBuildContext)
    ClientCommands,
    /// `(Minecraft)`
    Minecraft,
    /// `(ClientLevel)`
    ClientLevel,
    /// `(ClientPacketListener, PacketSender, Minecraft)`
    ClientJoin,
    /// `(ClientPacketListener, Minecraft)`
    ClientDisconnect,
    /// `(ItemStack, Item.TooltipContext, TooltipFlag, List<Component>)`
    ClientTooltip,
}

/// How a Fabric callback's return value combines across listeners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combine {
    Void,
    /// `boolean`: the first `false` stops and cancels.
    Allow,
    /// `InteractionResult`: the first non-`PASS` stops and becomes the result.
    Interaction,
}

/// One Fabric API `Event` field the game dispatches, with its callback
/// interface method (the one an object listener implements).
struct FabricField {
    owner: &'static str,
    field: &'static str,
    method: &'static str,
    descriptor: &'static str,
    event: GameEvent,
    shape: Shape,
}

/// A class of Fabric API's lifecycle-events module, where most fields live.
macro_rules! lifecycle {
    ($class:literal) => {
        concat!("net/fabricmc/fabric/api/event/lifecycle/v1/", $class)
    };
}

/// A class of Fabric API's client lifecycle-events package.
macro_rules! client_lifecycle {
    ($class:literal) => {
        concat!("net/fabricmc/fabric/api/client/event/lifecycle/v1/", $class)
    };
}

/// The Fabric API 26.3 (`fabric-api-0.165.0+26.3`) fields, read from its
/// class files with `javap`. Ordered by how many corpus jars use them.
const FABRIC_FIELDS: &[FabricField] = &[
    fabric(
        lifecycle!("ServerLifecycleEvents"),
        "SERVER_STARTED",
        "onServerStarted",
        "(Lnet/minecraft/server/MinecraftServer;)V",
        GameEvent::ServerStarted,
        Shape::Server,
    ),
    fabric(
        lifecycle!("ServerLifecycleEvents"),
        "SERVER_STARTING",
        "onServerStarting",
        "(Lnet/minecraft/server/MinecraftServer;)V",
        GameEvent::ServerStarting,
        Shape::Server,
    ),
    fabric(
        lifecycle!("ServerLifecycleEvents"),
        "SERVER_STOPPED",
        "onServerStopped",
        "(Lnet/minecraft/server/MinecraftServer;)V",
        GameEvent::ServerStopped,
        Shape::Server,
    ),
    fabric(
        lifecycle!("ServerLifecycleEvents"),
        "SERVER_STOPPING",
        "onServerStopping",
        "(Lnet/minecraft/server/MinecraftServer;)V",
        GameEvent::ServerStopping,
        Shape::Server,
    ),
    FabricField {
        owner: "net/fabricmc/fabric/api/networking/v1/ServerPlayConnectionEvents",
        field: "JOIN",
        method: "onPlayReady",
        descriptor: "(Lnet/minecraft/server/network/ServerGamePacketListenerImpl;Lnet/fabricmc/fabric/api/networking/v1/PacketSender;Lnet/minecraft/server/MinecraftServer;)V",
        event: GameEvent::PlayerJoin,
        shape: Shape::Join,
    },
    fabric(
        lifecycle!("ServerTickEvents"),
        "END_SERVER_TICK",
        "onEndTick",
        "(Lnet/minecraft/server/MinecraftServer;)V",
        GameEvent::ServerTickEnd,
        Shape::Server,
    ),
    fabric(
        lifecycle!("ServerLevelEvents"),
        "LOAD",
        "onLevelLoad",
        "(Lnet/minecraft/server/MinecraftServer;Lnet/minecraft/server/level/ServerLevel;)V",
        GameEvent::LevelLoad,
        Shape::ServerLevel,
    ),
    fabric(
        lifecycle!("ServerTickEvents"),
        "START_LEVEL_TICK",
        "onStartTick",
        "(Lnet/minecraft/server/level/ServerLevel;)V",
        GameEvent::LevelTickStart,
        Shape::Level,
    ),
    FabricField {
        owner: "net/fabricmc/fabric/api/networking/v1/ServerPlayConnectionEvents",
        field: "DISCONNECT",
        method: "onPlayDisconnect",
        descriptor: "(Lnet/minecraft/server/network/ServerGamePacketListenerImpl;Lnet/minecraft/server/MinecraftServer;)V",
        event: GameEvent::PlayerLeave,
        shape: Shape::Disconnect,
    },
    fabric(
        lifecycle!("ServerTickEvents"),
        "START_SERVER_TICK",
        "onStartTick",
        "(Lnet/minecraft/server/MinecraftServer;)V",
        GameEvent::ServerTickStart,
        Shape::Server,
    ),
    fabric(
        lifecycle!("ServerTickEvents"),
        "END_LEVEL_TICK",
        "onEndTick",
        "(Lnet/minecraft/server/level/ServerLevel;)V",
        GameEvent::LevelTickEnd,
        Shape::Level,
    ),
    fabric(
        lifecycle!("ServerLevelEvents"),
        "UNLOAD",
        "onLevelUnload",
        "(Lnet/minecraft/server/MinecraftServer;Lnet/minecraft/server/level/ServerLevel;)V",
        GameEvent::LevelUnload,
        Shape::ServerLevel,
    ),
    fabric(
        lifecycle!("ServerEntityEvents"),
        "ENTITY_LOAD",
        "onLoad",
        "(Lnet/minecraft/world/entity/Entity;Lnet/minecraft/server/level/ServerLevel;)V",
        GameEvent::EntityLoad,
        Shape::EntityLevel,
    ),
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerPlayerEvents",
        field: "JOIN",
        method: "onJoin",
        descriptor: "(Lnet/minecraft/server/level/ServerPlayer;)V",
        event: GameEvent::PlayerJoin,
        shape: Shape::Player,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerPlayerEvents",
        field: "LEAVE",
        method: "onLeave",
        descriptor: "(Lnet/minecraft/server/level/ServerPlayer;)V",
        event: GameEvent::PlayerLeave,
        shape: Shape::Player,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerLivingEntityEvents",
        field: "ALLOW_DEATH",
        method: "allowDeath",
        descriptor: "(Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/damagesource/DamageSource;F)Z",
        event: GameEvent::LivingAllowDeath,
        shape: Shape::EntityDamageAmount,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerLivingEntityEvents",
        field: "AFTER_DEATH",
        method: "afterDeath",
        descriptor: "(Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/damagesource/DamageSource;)V",
        event: GameEvent::LivingAfterDeath,
        shape: Shape::EntityDamage,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/UseBlockCallback",
        field: "EVENT",
        method: "interact",
        descriptor: "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/phys/BlockHitResult;)Lnet/minecraft/world/InteractionResult;",
        event: GameEvent::UseBlock,
        shape: Shape::UseBlock,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/UseItemCallback",
        field: "EVENT",
        method: "interact",
        descriptor: "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/InteractionHand;)Lnet/minecraft/world/InteractionResult;",
        event: GameEvent::UseItem,
        shape: Shape::UseItem,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/AttackEntityCallback",
        field: "EVENT",
        method: "interact",
        descriptor: "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/entity/Entity;Lnet/minecraft/world/phys/EntityHitResult;)Lnet/minecraft/world/InteractionResult;",
        event: GameEvent::AttackEntity,
        shape: Shape::AttackEntity,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/PlayerBlockBreakEvents",
        field: "BEFORE",
        method: "beforeBlockBreak",
        descriptor: "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/BlockEntity;)Z",
        event: GameEvent::BlockBreakBefore,
        shape: Shape::BlockBreak,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/PlayerBlockBreakEvents",
        field: "AFTER",
        method: "afterBlockBreak",
        descriptor: "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/BlockEntity;)V",
        event: GameEvent::BlockBreakAfter,
        shape: Shape::BlockBreak,
    },
    // The rest of the server's player and entity events (Fabric API 26.3's
    // `fabric-events-interaction-v0`, `fabric-entity-events-v1`,
    // `fabric-lifecycle-events-v1`), read with `javap`.
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/AttackBlockCallback",
        field: "EVENT",
        method: "interact",
        descriptor: "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/core/BlockPos;Lnet/minecraft/core/Direction;)Lnet/minecraft/world/InteractionResult;",
        event: GameEvent::AttackBlock,
        shape: Shape::AttackBlock,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/UseEntityCallback",
        field: "EVENT",
        method: "interact",
        descriptor: "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/entity/Entity;Lnet/minecraft/world/phys/EntityHitResult;)Lnet/minecraft/world/InteractionResult;",
        event: GameEvent::UseEntity,
        shape: Shape::AttackEntity,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/event/player/PlayerBlockBreakEvents",
        field: "CANCELED",
        method: "onBlockBreakCanceled",
        descriptor: "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/BlockEntity;)V",
        event: GameEvent::BlockBreakCanceled,
        shape: Shape::BlockBreak,
    },
    fabric(
        lifecycle!("ServerEntityEvents"),
        "ENTITY_UNLOAD",
        "onUnload",
        "(Lnet/minecraft/world/entity/Entity;Lnet/minecraft/server/level/ServerLevel;)V",
        GameEvent::EntityUnload,
        Shape::EntityLevel,
    ),
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerLivingEntityEvents",
        field: "ALLOW_DAMAGE",
        method: "allowDamage",
        descriptor: "(Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/damagesource/DamageSource;F)Z",
        event: GameEvent::LivingAllowDamage,
        shape: Shape::EntityDamageAmount,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerLivingEntityEvents",
        field: "AFTER_DAMAGE",
        method: "afterDamage",
        descriptor: "(Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/damagesource/DamageSource;FFZ)V",
        event: GameEvent::LivingAfterDamage,
        shape: Shape::AfterDamage,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerPlayerEvents",
        field: "AFTER_RESPAWN",
        method: "afterRespawn",
        descriptor: "(Lnet/minecraft/server/level/ServerPlayer;Lnet/minecraft/server/level/ServerPlayer;Z)V",
        event: GameEvent::PlayerRespawn,
        shape: Shape::PlayerPair,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerPlayerEvents",
        field: "COPY_FROM",
        method: "copyFromPlayer",
        descriptor: "(Lnet/minecraft/server/level/ServerPlayer;Lnet/minecraft/server/level/ServerPlayer;Z)V",
        event: GameEvent::PlayerCopy,
        shape: Shape::PlayerPair,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/entity/event/v1/ServerEntityLevelChangeEvents",
        field: "AFTER_PLAYER_CHANGE_LEVEL",
        method: "afterChangeLevel",
        descriptor: "(Lnet/minecraft/server/level/ServerPlayer;Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/server/level/ServerLevel;)V",
        event: GameEvent::PlayerChangeLevel,
        shape: Shape::ChangeLevel,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/command/v2/CommandRegistrationCallback",
        field: "EVENT",
        method: "register",
        descriptor: "(Lcom/mojang/brigadier/CommandDispatcher;Lnet/minecraft/commands/CommandBuildContext;Lnet/minecraft/commands/Commands$CommandSelection;)V",
        event: GameEvent::RegisterCommands,
        shape: Shape::Commands,
    },
    // Client events (`fabric-lifecycle-events-v1`, `fabric-networking-api-v1`
    // of the same Fabric API), fired by the window only.
    // Client command callbacks build the same Brigadier tree as the server
    // command callback; the client census records the tree but never executes
    // a command or a renderer.
    FabricField {
        owner: "net/fabricmc/fabric/api/client/command/v2/ClientCommandRegistrationCallback",
        field: "EVENT",
        method: "register",
        descriptor: "(Lcom/mojang/brigadier/CommandDispatcher;Lnet/minecraft/commands/CommandBuildContext;)V",
        event: GameEvent::ClientRegisterCommands,
        shape: Shape::ClientCommands,
    },
    fabric(
        client_lifecycle!("ClientTickEvents"),
        "END_CLIENT_TICK",
        "onEndTick",
        "(Lnet/minecraft/client/Minecraft;)V",
        GameEvent::ClientTickEnd,
        Shape::Minecraft,
    ),
    fabric(
        client_lifecycle!("ClientTickEvents"),
        "START_CLIENT_TICK",
        "onStartTick",
        "(Lnet/minecraft/client/Minecraft;)V",
        GameEvent::ClientTickStart,
        Shape::Minecraft,
    ),
    fabric(
        client_lifecycle!("ClientTickEvents"),
        "END_LEVEL_TICK",
        "onEndTick",
        "(Lnet/minecraft/client/multiplayer/ClientLevel;)V",
        GameEvent::ClientLevelTickEnd,
        Shape::ClientLevel,
    ),
    fabric(
        client_lifecycle!("ClientTickEvents"),
        "START_LEVEL_TICK",
        "onStartTick",
        "(Lnet/minecraft/client/multiplayer/ClientLevel;)V",
        GameEvent::ClientLevelTickStart,
        Shape::ClientLevel,
    ),
    fabric(
        client_lifecycle!("ClientLifecycleEvents"),
        "CLIENT_STARTED",
        "onClientStarted",
        "(Lnet/minecraft/client/Minecraft;)V",
        GameEvent::ClientStarted,
        Shape::Minecraft,
    ),
    fabric(
        client_lifecycle!("ClientLifecycleEvents"),
        "CLIENT_STOPPING",
        "onClientStopping",
        "(Lnet/minecraft/client/Minecraft;)V",
        GameEvent::ClientStopping,
        Shape::Minecraft,
    ),
    FabricField {
        owner: "net/fabricmc/fabric/api/client/networking/v1/ClientPlayConnectionEvents",
        field: "JOIN",
        method: "onPlayReady",
        descriptor: "(Lnet/minecraft/client/multiplayer/ClientPacketListener;Lnet/fabricmc/fabric/api/networking/v1/PacketSender;Lnet/minecraft/client/Minecraft;)V",
        event: GameEvent::ClientJoin,
        shape: Shape::ClientJoin,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/client/networking/v1/ClientPlayConnectionEvents",
        field: "DISCONNECT",
        method: "onPlayDisconnect",
        descriptor: "(Lnet/minecraft/client/multiplayer/ClientPacketListener;Lnet/minecraft/client/Minecraft;)V",
        event: GameEvent::ClientDisconnect,
        shape: Shape::ClientDisconnect,
    },
    FabricField {
        owner: "net/fabricmc/fabric/api/client/item/v1/ItemTooltipCallback",
        field: "EVENT",
        method: "getTooltip",
        descriptor: "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/item/Item$TooltipContext;Lnet/minecraft/world/item/TooltipFlag;Ljava/util/List;)V",
        event: GameEvent::ClientItemTooltip,
        shape: Shape::ClientTooltip,
    },
];

/// One table row, positionally.
const fn fabric(
    owner: &'static str,
    field: &'static str,
    method: &'static str,
    descriptor: &'static str,
    event: GameEvent,
    shape: Shape,
) -> FabricField {
    FabricField {
        owner,
        field,
        method,
        descriptor,
        event,
        shape,
    }
}

/// NeoForge (`net/neoforged/neoforge/event/`) and Forge
/// (`net/minecraftforge/event/`) event classes, by the path under that root.
/// The two loaders share most names; Forge keeps its tick events nested in
/// `TickEvent`.
const BUS_EVENTS: &[(&str, GameEvent)] = &[
    ("server/ServerAboutToStartEvent", GameEvent::ServerStarting),
    ("server/ServerStartingEvent", GameEvent::ServerStarted),
    ("server/ServerStartedEvent", GameEvent::ServerStarted),
    ("server/ServerStoppingEvent", GameEvent::ServerStopping),
    ("server/ServerStoppedEvent", GameEvent::ServerStopped),
    ("tick/ServerTickEvent$Pre", GameEvent::ServerTickStart),
    ("tick/ServerTickEvent$Post", GameEvent::ServerTickEnd),
    ("tick/LevelTickEvent$Pre", GameEvent::LevelTickStart),
    ("tick/LevelTickEvent$Post", GameEvent::LevelTickEnd),
    ("TickEvent$ServerTickEvent$Pre", GameEvent::ServerTickStart),
    ("TickEvent$ServerTickEvent$Post", GameEvent::ServerTickEnd),
    ("TickEvent$LevelTickEvent$Pre", GameEvent::LevelTickStart),
    ("TickEvent$LevelTickEvent$Post", GameEvent::LevelTickEnd),
    ("level/LevelEvent$Load", GameEvent::LevelLoad),
    ("level/LevelEvent$Unload", GameEvent::LevelUnload),
    (
        "entity/player/PlayerEvent$PlayerLoggedInEvent",
        GameEvent::PlayerJoin,
    ),
    (
        "entity/player/PlayerEvent$PlayerLoggedOutEvent",
        GameEvent::PlayerLeave,
    ),
    ("entity/EntityJoinLevelEvent", GameEvent::EntityLoad),
    (
        "entity/living/LivingDeathEvent",
        GameEvent::LivingAllowDeath,
    ),
    (
        "entity/player/PlayerInteractEvent$RightClickBlock",
        GameEvent::UseBlock,
    ),
    (
        "entity/player/PlayerInteractEvent$RightClickItem",
        GameEvent::UseItem,
    ),
    ("entity/player/AttackEntityEvent", GameEvent::AttackEntity),
    ("level/BlockEvent$BreakEvent", GameEvent::BlockBreakBefore),
    ("level/block/BreakBlockEvent", GameEvent::BlockBreakBefore),
    (
        "entity/player/PlayerInteractEvent$LeftClickBlock",
        GameEvent::AttackBlock,
    ),
    (
        "entity/player/PlayerInteractEvent$EntityInteract",
        GameEvent::UseEntity,
    ),
    ("entity/EntityLeaveLevelEvent", GameEvent::EntityUnload),
    (
        "entity/living/LivingIncomingDamageEvent",
        GameEvent::LivingAllowDamage,
    ),
    (
        "entity/living/LivingDamageEvent$Post",
        GameEvent::LivingAfterDamage,
    ),
    (
        "entity/player/PlayerEvent$PlayerRespawnEvent",
        GameEvent::PlayerRespawn,
    ),
    ("entity/player/PlayerEvent$Clone", GameEvent::PlayerCopy),
    (
        "entity/player/PlayerEvent$PlayerChangedDimensionEvent",
        GameEvent::PlayerChangeLevel,
    ),
    ("RegisterCommandsEvent", GameEvent::RegisterCommands),
    // Fired on the game bus, by the client only.
    (
        "entity/player/ItemTooltipEvent",
        GameEvent::ClientItemTooltip,
    ),
    ("TickEvent$ClientTickEvent$Pre", GameEvent::ClientTickStart),
    ("TickEvent$ClientTickEvent$Post", GameEvent::ClientTickEnd),
];

/// NeoForge (`net/neoforged/neoforge/client/event/`) and Forge
/// (`net/minecraftforge/client/event/`) client event classes, by the path
/// under that root (NeoForge 26.3.0.101's names). Forge's client tick lives in
/// `TickEvent` under the common root, in [`BUS_EVENTS`].
const CLIENT_BUS_EVENTS: &[(&str, GameEvent)] = &[
    ("ClientTickEvent$Pre", GameEvent::ClientTickStart),
    ("ClientTickEvent$Post", GameEvent::ClientTickEnd),
    ("ClientPlayerNetworkEvent$LoggingIn", GameEvent::ClientJoin),
    (
        "ClientPlayerNetworkEvent$LoggingOut",
        GameEvent::ClientDisconnect,
    ),
    (
        "RegisterKeyMappingsEvent",
        GameEvent::ClientRegisterKeyMappings,
    ),
    ("RegisterGuiLayersEvent", GameEvent::ClientRegisterGuiLayers),
    (
        "AddClientReloadListenersEvent",
        GameEvent::ClientReloadListeners,
    ),
];
const NEOFORGE_CLIENT_EVENT_ROOT: &str = "net/neoforged/neoforge/client/event/";
const FORGE_CLIENT_EVENT_ROOT: &str = "net/minecraftforge/client/event/";

const NEOFORGE_EVENT_ROOT: &str = "net/neoforged/neoforge/event/";
const FORGE_EVENT_ROOT: &str = "net/minecraftforge/event/";
const FABRIC_EVENT: &str = "net/fabricmc/fabric/api/event/Event";
/// Forge EventBus 7's per-event bus types (`ServerTickEvent.Post.BUS`).
const FORGE_BUSES: &[&str] = &[
    "net/minecraftforge/eventbus/api/bus/EventBus",
    "net/minecraftforge/eventbus/api/bus/CancellableEventBus",
];
const SUBSCRIBE_EVENT: &[&str] = &[
    "Lnet/neoforged/bus/api/SubscribeEvent;",
    "Lnet/minecraftforge/eventbus/api/SubscribeEvent;",
];

/// Every class [`bus_event`] names, both loaders.
pub(crate) fn bus_event_classes() -> Vec<String> {
    let mut classes = Vec::new();
    for (roots, table) in [
        ([NEOFORGE_EVENT_ROOT, FORGE_EVENT_ROOT], BUS_EVENTS),
        (
            [NEOFORGE_CLIENT_EVENT_ROOT, FORGE_CLIENT_EVENT_ROOT],
            CLIENT_BUS_EVENTS,
        ),
    ] {
        for root in roots {
            classes.extend(table.iter().map(|(rest, _)| format!("{root}{rest}")));
        }
    }
    classes
}

/// The game event and loader an event class names, if the game fires it.
pub(crate) fn bus_event(class: &str) -> Option<(GameEvent, EventLoader)> {
    let client = class
        .strip_prefix(NEOFORGE_CLIENT_EVENT_ROOT)
        .map(|rest| (rest, EventLoader::NeoForge))
        .or_else(|| {
            class
                .strip_prefix(FORGE_CLIENT_EVENT_ROOT)
                .map(|rest| (rest, EventLoader::Forge))
        });
    if let Some((rest, loader)) = client {
        return CLIENT_BUS_EVENTS
            .iter()
            .find(|(path, _)| *path == rest)
            .map(|(_, event)| (*event, loader));
    }
    let (rest, loader) = match class.strip_prefix(NEOFORGE_EVENT_ROOT) {
        Some(rest) => (rest, EventLoader::NeoForge),
        None => (class.strip_prefix(FORGE_EVENT_ROOT)?, EventLoader::Forge),
    };
    BUS_EVENTS
        .iter()
        .find(|(path, _)| *path == rest)
        .map(|(_, event)| (*event, loader))
}

/// Fabric client registrations whose moments are outside the bounded frame phase.
/// Keep them in the census's unfired table: accepting a registration does not
/// mean that a synthetic tick may fire it at the wrong time.
fn unfired_client_fabric_field(owner: &str, field: &str) -> bool {
    matches!(
        owner,
        "net/fabricmc/fabric/api/client/event/lifecycle/v1/ClientChunkEvents"
            | "net/fabricmc/fabric/api/client/event/lifecycle/v1/ClientEntityEvents"
            | "net/fabricmc/fabric/api/client/screen/v1/ScreenEvents"
    ) && !field.is_empty()
}

/// The API field a Fabric event handle (`host_events.rs`) names.
fn fabric_field(event: &Value) -> Option<&'static FabricField> {
    let (owner, field) = crate::runtime::host_events::fabric_field_of(event)?;
    FABRIC_FIELDS
        .iter()
        .find(|row| row.owner == owner && row.field == field)
}

/// How a listener's callback is reached when its event fires.
#[derive(Clone, Debug, PartialEq)]
pub enum ListenerCallback {
    /// A lambda or method reference: the jar method it names, with the values
    /// it captured (the bound receiver first, for an instance target).
    Indy {
        target: MethodRef,
        captures: Vec<Value>,
    },
    /// An object of a jar class that implements the callback interface (or
    /// carries a `@SubscribeEvent` instance method).
    Object { receiver: Value, method: MethodRef },
    /// A static `@SubscribeEvent` method.
    Static { method: MethodRef },
}

/// One registered listener with its event identity.
#[derive(Clone, Debug, PartialEq)]
pub struct GameListener {
    pub event: GameEvent,
    pub loader: EventLoader,
    /// The Fabric field (`ServerTickEvents.END_SERVER_TICK`) or event class
    /// (`net/neoforged/neoforge/event/tick/ServerTickEvent$Post`) it was
    /// registered on, for diagnostics.
    pub source: String,
    pub callback: ListenerCallback,
    /// NeoForge/Forge `receiveCanceled`: it still runs after a cancellation.
    pub receives_cancelled: bool,
    /// Its Fabric phase or NeoForge/Forge priority ([`dispatch_order`]).
    pub order: ListenerOrder,
    shape: Option<Shape>,
    combine: Combine,
    /// The value a Fabric `register` call was given: the lambda or object as it crossed into
    /// the host. An engine whose listeners are objects outside the interpreter (HotSpot's pinned
    /// Java object, `pinned_object_for`) finds the object by it. `None` for every other loader.
    registered: Option<Value>,
    /// The Fabric field's callback interface method, `(name, descriptor)`: what an engine that
    /// calls the listener's own object (HotSpot) invokes on it. `None` for every other loader.
    interface: Option<(&'static str, &'static str)>,
}

impl GameListener {
    /// The value its Fabric `register` call was given (see the field).
    pub fn registered(&self) -> Option<&Value> {
        self.registered.as_ref()
    }

    /// The Fabric callback interface method, `(name, descriptor)` (see the field).
    pub fn fabric_interface_method(&self) -> Option<(&'static str, &'static str)> {
        self.interface
    }

    /// A Fabric listener that returns nothing and is handed only the server or one level: the
    /// server lifecycle and tick events. Nothing a later listener sees depends on what it
    /// answers, and its arguments are the two game objects every engine can hand over.
    pub fn fabric_void_server_or_level(&self) -> bool {
        self.loader == EventLoader::Fabric
            && self.combine == Combine::Void
            && matches!(self.shape, Some(Shape::Server | Shape::Level))
    }

    /// The listener [`StdHost::game_listeners_in_jvm`] reads from a default-phase Fabric
    /// `register(listener)` call on the first Fabric field of `event`, `registered` being the
    /// listener as it crossed. For an engine's tests that have no recorded call to read one
    /// from; `None` when no Fabric field fires `event`.
    #[doc(hidden)]
    pub fn fabric_in_jvm(event: GameEvent, registered: Value) -> Option<Self> {
        let row = FABRIC_FIELDS.iter().find(|row| row.event == event)?;
        Some(Self::of_fabric_row(row, registered))
    }

    /// [`Self::fabric_in_jvm`] for the field `source` names (`ServerPlayerEvents.LEAVE`), where
    /// several fields share one event.
    #[doc(hidden)]
    pub fn fabric_source_in_jvm(source: &str, registered: Value) -> Option<Self> {
        let row = (FABRIC_FIELDS.iter()).find(|row| fabric_source(row) == source)?;
        Some(Self::of_fabric_row(row, registered))
    }

    fn of_fabric_row(row: &FabricField, registered: Value) -> Self {
        let combine = match return_desc(row.descriptor) {
            "Z" => Combine::Allow,
            "V" => Combine::Void,
            _ => Combine::Interaction,
        };
        Self {
            event: row.event,
            loader: EventLoader::Fabric,
            source: fabric_source(row),
            callback: ListenerCallback::Object {
                receiver: registered.clone(),
                method: MethodRef {
                    owner: "java/lang/Object".to_owned(),
                    name: row.method.to_owned(),
                    descriptor: row.descriptor.to_owned(),
                },
            },
            receives_cancelled: false,
            order: ListenerOrder::default_phase(),
            shape: Some(row.shape),
            combine,
            registered: Some(registered),
            interface: Some((row.method, row.descriptor)),
        }
    }

    /// The first half of running this listener for `firing` on `host`, whichever engine runs
    /// its code ([`NativeJar::run_game_listener`] is the interpreter's): the event's arguments,
    /// with `host` told about the firing (its levels, and the firing itself, which the façade
    /// answers from). `None` when the listener does not run (a cancellation it does not
    /// receive). Every `Some` must be ended with [`Self::leave`], whether the call succeeded.
    pub fn enter(
        &self,
        firing: &mut EventFiring,
        host: &mut StdHost,
    ) -> Result<Option<ListenerCall>, NativeError> {
        if firing.cancelled && self.loader != EventLoader::Fabric && !self.receives_cancelled {
            return Ok(None);
        }
        firing.notify_client_join(host);
        if self.shape == Some(Shape::UseBlock) {
            firing.allocate_block_hit();
        }
        if matches!(self.shape, Some(Shape::AttackBlock | Shape::BlockBreak)) {
            // Fabric passes one position to all listeners of this firing. A separate
            // event at equal coordinates need not have received the same Java object.
            if firing.dig_pos.as_ref().map(|(pos, _)| *pos) != firing.context.pos {
                firing.break_state = None;
                let attack = self.shape == Some(Shape::AttackBlock);
                firing.dig_pos = firing
                    .context
                    .pos
                    .map(|pos| (pos, firing.dig_position(attack, pos)));
            }
        }
        if self.shape == Some(Shape::BlockBreak) {
            firing.prepare_break_state(host);
        }
        let arguments = match self.shape {
            Some(shape) => fabric_arguments(shape, firing)?
                .into_iter()
                .map(|arg| host.scope_server_level(arg))
                .collect(),
            None => vec![firing.event_object(&self.source)],
        };
        let marks = host.call_log_mark();
        host.note_firing_levels(firing);
        host.game_event = Some(Box::new(firing.clone()));
        host.refresh_player_views();
        Ok(Some(ListenerCall { arguments, marks }))
    }

    /// The second half: what the callback did to the firing (a cancellation, its sounds) goes
    /// back into `firing`, and the host's call log is rolled back to [`Self::enter`]'s mark.
    pub fn leave(&self, call: ListenerCall, firing: &mut EventFiring, host: &mut StdHost) {
        host.count_block_position_reads();
        if let Some(after) = host.game_event.take() {
            firing.cancelled = after.cancelled;
            firing.sounds = after.sounds;
            // The next listener reads what this one wrote.
            firing.frame_write = after.frame_write;
            if let (Some(frame), Some(after)) = (&mut firing.context.frame, &after.context.frame) {
                frame.invisible = after.invisible;
            }
        }
        host.rewind_call_log(call.marks);
    }

    /// What the callback's answer `result` decides, `target` being the method that ran: a
    /// Fabric `boolean` or `InteractionResult` invoker's stop, a Forge predicate's
    /// cancellation. A `void` listener decides nothing.
    pub fn decide(
        &self,
        target: &MethodRef,
        result: &Value,
        firing: &mut EventFiring,
        host: &mut StdHost,
    ) -> ListenerRun {
        let mut run = ListenerRun {
            ran: true,
            stop: false,
        };
        match (self.loader, self.combine) {
            (EventLoader::Fabric, Combine::Allow) => {
                if *result == Value::Int(0) {
                    firing.cancelled = true;
                    run.stop = true;
                }
            }
            (EventLoader::Fabric, Combine::Interaction) => {
                let name = crate::runtime::block_use::events_interaction_name(host, result)
                    .unwrap_or_else(|| "PASS".to_owned());
                if name != "PASS" {
                    firing.interaction = Some(name);
                    firing.cancelled = true;
                    run.stop = true;
                }
            }
            // A Forge `Predicate` listener answers whether it cancels.
            (EventLoader::Forge, _)
                if firing.event.cancellable()
                    && return_desc(&target.descriptor) == "Z"
                    && *result == Value::Int(1) =>
            {
                firing.cancelled = true;
            }
            _ => {}
        }
        run
    }

    /// The jar method this listener runs, for diagnostics.
    pub fn target(&self) -> &MethodRef {
        match &self.callback {
            ListenerCallback::Indy { target, .. } => target,
            ListenerCallback::Object { method, .. } | ListenerCallback::Static { method } => method,
        }
    }
}

/// What one jar's host registered: the listeners the game dispatches, and the
/// events (by field or class) it registered on that the game does not fire.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameListeners {
    pub listeners: Vec<GameListener>,
    /// Source → listener count, for registrations the game never fires
    /// (`CommandRegistrationCallback.EVENT`, a client tick...).
    pub unsupported: BTreeMap<String, usize>,
    /// The `addPhaseOrdering` calls made on the Fabric fields the game fires.
    pub phase_orderings: Vec<PhaseOrdering>,
}

/// A Fabric creative-tab modify-output callback, retained separately from
/// game events because the game supplies a tab-specific output collector when
/// that tab is built.
#[derive(Clone, Debug, PartialEq)]
pub struct CreativeTabListener {
    pub invocation_index: usize,
    pub tab: String,
    pub phase: String,
    pub callback: ListenerCallback,
}

/// The `ItemStack` values collected when building one creative tab
/// (`FabricCreativeModeTabOutput`: `displayStacks` and `searchTabStacks`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreativeTabContents {
    pub display_stacks: Vec<Value>,
    pub search_tab_stacks: Vec<Value>,
}

/// Build parameters for [`NativeJar::creative_tab_contents_with`], matching
/// vanilla's `CreativeModeTab.ItemDisplayParameters` and `CreativeModeTabMixin.getStacks`
/// (`fabric-creative-tab-api-v1` 5.0.21 offsets 0..205).
#[derive(Clone, Debug, PartialEq)]
pub struct CreativeTabBuildContext {
    /// Enabled feature-flag bitmask (default: `FeatureFlags.VANILLA_SET`).
    pub enabled_features: u64,
    /// `ItemDisplayParameters.hasPermissions()` (default: `false`).
    pub has_permissions: bool,
    /// Override for `CreativeModeTab.isAlignedRight()` (`None` infers from a
    /// registered tab builder or vanilla 26.3's 14 tabs).
    pub aligned_right: Option<bool>,
    /// Explicit `CreativeModeTab` instance passed to `MODIFY_OUTPUT_ALL`
    /// (`None` resolves the tab registered under `tab_key`, or a canonical handle).
    pub tab: Option<Value>,
    /// Existing `displayItems` already in the tab before Fabric listeners run
    /// (`CreativeModeTabMixin.getStacks` offsets 64..75).
    pub initial_display_stacks: Vec<Value>,
    /// Existing `displayItemsSearchTab` already in the tab before Fabric listeners run
    /// (`CreativeModeTabMixin.getStacks` offsets 77..88).
    pub initial_search_tab_stacks: Vec<Value>,
}

/// Convert Sunrise's enabled feature identifiers to the exact Minecraft 26.3 feature mask this
/// runtime models. An unknown identifier is refused rather than being treated as enabled.
pub fn creative_feature_mask(features: &[String]) -> Option<u64> {
    let mut mask = 0;
    for feature in features {
        mask |= match feature.as_str() {
            "minecraft:vanilla" => crate::runtime::host_creative_tab::FEATURE_VANILLA,
            "minecraft:trade_rebalance" => crate::runtime::host_creative_tab::FEATURE_TRADE_REBALANCE,
            "minecraft:redstone_experiments" => {
                crate::runtime::host_creative_tab::FEATURE_REDSTONE_EXPERIMENTS
            }
            "minecraft:minecart_improvements" => {
                crate::runtime::host_creative_tab::FEATURE_MINECART_IMPROVEMENTS
            }
            _ => return None,
        };
    }
    Some(mask)
}

impl Default for CreativeTabBuildContext {
    fn default() -> Self {
        Self {
            enabled_features: crate::runtime::host_creative_tab::FEATURE_VANILLA_SET,
            has_permissions: false,
            aligned_right: None,
            tab: None,
            initial_display_stacks: Vec::new(),
            initial_search_tab_stacks: Vec::new(),
        }
    }
}

impl GameListeners {
    /// Bitmask of the events with at least one listener ([`GameEvent::bit`]).
    pub fn mask(&self) -> u64 {
        self.listeners
            .iter()
            .fold(0, |mask, listener| mask | listener.event.bit())
    }
}

const CREATIVE_TAB_EVENTS_OWNER: &str =
    "net/fabricmc/fabric/api/creativetab/v1/CreativeModeTabEvents";
const CREATIVE_TAB_MODIFY_ALL_FIELD: &str = "MODIFY_OUTPUT_ALL";

#[derive(Clone, Debug, PartialEq, Eq)]
enum CreativeTabEventTarget {
    Tab(String),
    All,
}

fn creative_tab_event_target(event: &Value) -> Option<CreativeTabEventTarget> {
    if let Some(tab) = crate::runtime::host_events::fabric_tab_of(event) {
        return Some(CreativeTabEventTarget::Tab(tab));
    }
    if let Some((owner, field)) = crate::runtime::host_events::fabric_field_of(event)
        && owner == CREATIVE_TAB_EVENTS_OWNER
        && field == CREATIVE_TAB_MODIFY_ALL_FIELD
    {
        return Some(CreativeTabEventTarget::All);
    }
    None
}

/// Normalize a tab key (`"minecraft:combat"`, `"combat"`, or
/// `"minecraft:creative_mode_tab:minecraft:combat"`) to `(tab_id, event_key)`.
fn normalize_creative_tab_key(tab_key: &str) -> (String, String) {
    let raw = tab_key
        .strip_prefix("minecraft:creative_mode_tab:")
        .unwrap_or(tab_key);
    let tab_id = if raw.contains(':') {
        raw.to_owned()
    } else {
        format!("minecraft:{raw}")
    };
    let event_key = format!("minecraft:creative_mode_tab:{tab_id}");
    (tab_id, event_key)
}

/// Validate and extract `(phase, listener_arg)` from a Fabric `Event.register` invocation.
/// Returns `None` for calls that threw in `fabric_api_slice2::event_call` (null listener,
/// null phase, or non-Identifier phase).
fn fabric_register_parts(invocation: &HostInvocation) -> Option<(String, &Value)> {
    let two_arg = invocation
        .method
        .descriptor
        .starts_with("(Lnet/minecraft/resources/Identifier;")
        || invocation.args.len() >= 2;
    if two_arg {
        let phase_arg = invocation.args.first()?;
        let phase = crate::runtime::host_ids::identifier_key(phase_arg)?.to_owned();
        let listener = invocation.args.last()?;
        if matches!(listener, Value::Ref(None)) {
            return None;
        }
        Some((phase, listener))
    } else {
        let listener = invocation.args.first()?;
        if matches!(listener, Value::Ref(None)) {
            return None;
        }
        Some((order::DEFAULT_PHASE.to_owned(), listener))
    }
}

/// Extract a valid `(first, second)` phase ordering from an `Event.addPhaseOrdering` call.
/// Returns `None` for calls that threw (null phase, self-ordering, or non-Identifier phase).
fn fabric_phase_ordering_parts(invocation: &HostInvocation) -> Option<(String, String)> {
    let [first, second] = invocation.args.as_slice() else {
        return None;
    };
    let first = crate::runtime::host_ids::identifier_key(first)?;
    let second = crate::runtime::host_ids::identifier_key(second)?;
    (first != second).then(|| (first.to_owned(), second.to_owned()))
}

fn resolve_creative_tab_callback(
    listener: &Value,
    jar: &NativeJar,
    descriptor: &str,
) -> Option<ListenerCallback> {
    if let Some(indy) = crate::runtime::callback_marker::read_lambda(listener) {
        let marker = indy.ok()?;
        return Some(ListenerCallback::Indy {
            target: marker.target,
            captures: marker.captures,
        });
    }
    let (class, value) = jar_object(jar, listener)?;
    let method = resolve_method(jar, class, "modifyOutput", descriptor)?;
    Some(ListenerCallback::Object {
        receiver: value.clone(),
        method,
    })
}

/// Return creative-tab listeners registered through `modifyOutputEvent(key)`.
pub fn creative_tab_listeners(
    invocations: &[HostInvocation],
    jar: &NativeJar,
) -> Vec<CreativeTabListener> {
    let mut out = Vec::new();
    for (invocation_index, invocation) in invocations.iter().enumerate() {
        if invocation.method.owner != FABRIC_EVENT || invocation.method.name != "register" {
            continue;
        }
        let Some(receiver) = invocation.receiver.as_ref() else {
            continue;
        };
        let Some(CreativeTabEventTarget::Tab(tab)) = creative_tab_event_target(receiver) else {
            continue;
        };
        let Some((phase, listener_arg)) = fabric_register_parts(invocation) else {
            continue;
        };
        let Some(callback) = resolve_creative_tab_callback(
            listener_arg,
            jar,
            "(Lnet/fabricmc/fabric/api/creativetab/v1/FabricCreativeModeTabOutput;)V",
        ) else {
            continue;
        };
        out.push(CreativeTabListener {
            invocation_index,
            tab,
            phase,
            callback,
        });
    }
    out
}

/// Collect and phase-sort creative-tab listeners for `target`, following Fabric's
/// `ArrayBackedEvent.update()` / `NodeSorting.sort` (`fabric-api-base` 2.0.6 offsets 0..662).
fn sorted_creative_tab_listeners<'a>(
    invocations: impl Iterator<Item = (usize, &'a HostInvocation)>,
    jar: &NativeJar,
    target: &CreativeTabEventTarget,
) -> Vec<(usize, ListenerCallback)> {
    let descriptor = match target {
        CreativeTabEventTarget::Tab(_) => {
            "(Lnet/fabricmc/fabric/api/creativetab/v1/FabricCreativeModeTabOutput;)V"
        }
        CreativeTabEventTarget::All => {
            "(Lnet/minecraft/world/item/CreativeModeTab;Lnet/fabricmc/fabric/api/creativetab/v1/FabricCreativeModeTabOutput;)V"
        }
    };
    let mut entries: Vec<(usize, String, ListenerCallback)> = Vec::new();
    let mut orderings: Vec<(String, String)> = Vec::new();
    for (invocation_index, invocation) in invocations {
        if invocation.method.owner != FABRIC_EVENT {
            continue;
        }
        let Some(receiver) = invocation.receiver.as_ref() else {
            continue;
        };
        if creative_tab_event_target(receiver).as_ref() != Some(target) {
            continue;
        }
        match invocation.method.name.as_str() {
            "addPhaseOrdering" => {
                if let Some(pair) = fabric_phase_ordering_parts(invocation) {
                    orderings.push(pair);
                }
            }
            "register" => {
                let Some((phase, listener_arg)) = fabric_register_parts(invocation) else {
                    continue;
                };
                let Some(callback) = resolve_creative_tab_callback(listener_arg, jar, descriptor)
                else {
                    continue;
                };
                entries.push((invocation_index, phase, callback));
            }
            _ => {}
        }
    }
    if entries.len() <= 1 {
        return entries
            .into_iter()
            .map(|(index, _, callback)| (index, callback))
            .collect();
    }
    let link_refs: Vec<(&str, &str)> = orderings
        .iter()
        .map(|(first, second)| (first.as_str(), second.as_str()))
        .collect();
    let sorted_phases = order::sort_phases(
        entries.iter().map(|(_, phase, _)| phase.as_str()),
        &link_refs,
    );
    let ranks: BTreeMap<&str, usize> = sorted_phases
        .iter()
        .enumerate()
        .map(|(rank, phase)| (phase.as_str(), rank))
        .collect();
    // Stable sort preserves registration order within each phase (matching `ArrayBackedEvent`).
    entries.sort_by_key(|(_, phase, _)| ranks.get(phase.as_str()).copied().unwrap_or(usize::MAX));
    entries
        .into_iter()
        .map(|(index, _, callback)| (index, callback))
        .collect()
}

impl NativeJar {
    /// Fire Fabric creative-tab modify-output callbacks for one built tab (`tab_key`)
    /// using vanilla's default feature flags (`FeatureFlags.VANILLA_SET`) and non-OP
    /// permissions.
    ///
    /// Matches `CreativeModeTabMixin.getStacks` (`fabric-creative-tab-api-v1` 5.0.21
    /// offsets 0..205):
    /// * skips right-aligned tabs other than `minecraft:op_blocks` (offsets 28..43);
    /// * skips `minecraft:op_blocks` when `!has_permissions` (offsets 104..118);
    /// * creates ONE shared `FabricCreativeModeTabOutput` collector (offsets 90..102);
    /// * runs per-tab `modifyOutputEvent(key)` listeners first (offsets 119..145) and
    ///   `MODIFY_OUTPUT_ALL` listeners second (offsets 146..162), each in Fabric
    ///   `ArrayBackedEvent` / `NodeSorting` phase order over the listeners registered
    ///   before this firing starts. Listeners registered during a callback are seen
    ///   by later firings.
    pub fn creative_tab_contents(
        &self,
        host: &mut StdHost,
        tab_key: &str,
    ) -> Result<CreativeTabContents, NativeError> {
        self.creative_tab_contents_with(host, tab_key, CreativeTabBuildContext::default())
    }

    /// [`Self::creative_tab_contents`] with explicit build context (enabled feature flags,
    /// OP permissions, alignment, or `CreativeModeTab` handle).
    pub fn creative_tab_contents_with(
        &self,
        host: &mut StdHost,
        tab_key: &str,
        context: CreativeTabBuildContext,
    ) -> Result<CreativeTabContents, NativeError> {
        let (tab_id, event_key) = normalize_creative_tab_key(tab_key);
        let tab_handle = context.tab.unwrap_or_else(|| {
            host.observed_registry_entry("minecraft:creative_mode_tab", &tab_id)
                .map(|entry| entry.value.clone())
                .unwrap_or_else(|| crate::runtime::host_creative_tab::vanilla_tab_handle(&tab_id))
        });
        let aligned_right = context
            .aligned_right
            .or_else(|| {
                crate::runtime::host_creative_tab::tab_aligned_right(&host.creative_tab, &tab_handle)
            })
            .or_else(|| crate::runtime::host_creative_tab::vanilla_tab_aligned_right(&tab_id))
            .unwrap_or(false);
        // `CreativeModeTabMixin.getStacks` offsets 28..43:
        // `if (self.isAlignedRight() && resourceKey != CreativeModeTabs.OP_BLOCKS) return;`
        if aligned_right && tab_id != "minecraft:op_blocks" {
            return Ok(CreativeTabContents {
                display_stacks: context.initial_display_stacks,
                search_tab_stacks: context.initial_search_tab_stacks,
            });
        }
        // `CreativeModeTabMixin.getStacks` offsets 104..118:
        // `if (resourceKey != CreativeModeTabs.OP_BLOCKS || context.hasPermissions())`
        if tab_id == "minecraft:op_blocks" && !context.has_permissions {
            return Ok(CreativeTabContents {
                display_stacks: context.initial_display_stacks,
                search_tab_stacks: context.initial_search_tab_stacks,
            });
        }
        // Snapshot the per-tab event's phase-sorted listeners BEFORE running any per-tab
        // callback (`CreativeModeTabMixin.getStacks` offsets 119..145; `ArrayBackedEvent.invoker()`
        // captures its `handlers[]` array before invocation).
        let per_tab = sorted_creative_tab_listeners(
            host.invocations.indexed(),
            self,
            &CreativeTabEventTarget::Tab(event_key.clone()),
        );
        // One shared collector across every listener of this tab firing (offsets 90..102).
        let output = host.begin_creative_tab_output_with_initial(
            &event_key,
            context.enabled_features,
            context.has_permissions,
            context.initial_display_stacks,
            context.initial_search_tab_stacks,
        );
        for (invocation_index, callback) in per_tab {
            host.mark_creative_tab_registration_fired(invocation_index);
            if let Err(error) = self.invoke_listener_callback(
                &callback,
                vec![output.clone()],
                host,
                &ExecutionBudget::UNBOUNDED,
            ) {
                let _ = host.take_creative_tab_output_lists(&output);
                return Err(error);
            }
        }
        // Snapshot `MODIFY_OUTPUT_ALL` AFTER the per-tab loop: `CreativeModeTabMixin.getStacks`
        // reads `MODIFY_OUTPUT_ALL.invoker()` at offsets 146..162, so an all-tabs listener
        // registered by a per-tab callback runs in this same firing.
        let all_tabs = sorted_creative_tab_listeners(
            host.invocations.indexed(),
            self,
            &CreativeTabEventTarget::All,
        );
        for (invocation_index, callback) in all_tabs {
            host.mark_creative_tab_registration_fired(invocation_index);
            if let Err(error) = self.invoke_listener_callback(
                &callback,
                vec![tab_handle.clone(), output.clone()],
                host,
                &ExecutionBudget::UNBOUNDED,
            ) {
                let _ = host.take_creative_tab_output_lists(&output);
                return Err(error);
            }
        }
        let (display_stacks, search_tab_stacks) = host
            .take_creative_tab_output_lists(&output)
            .unwrap_or_default();
        Ok(CreativeTabContents {
            display_stacks,
            search_tab_stacks,
        })
    }
}

/// A player as the façade shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacadePlayer {
    pub uuid: u128,
    pub name: String,
    /// Dimension id (`minecraft:overworld`); `None` when the host hook gives
    /// no level for the player, so `level()` refuses instead of guessing one.
    pub level: Option<String>,
    /// `Entity.getId`; `None` when the host hook does not know it.
    pub entity_id: Option<i32>,
    /// How many times the player logged in, and was rebuilt since (a respawn
    /// or a return from the End: the clone moment), as the game's bridge
    /// counts them. Vanilla makes a new `ServerPlayer` at each, so one
    /// (`uuid`, `session`, `life`) is one object (`game_object::player_value`);
    /// a respawn keeps the entity id (`PlayerList.respawn`: `setId`), a relog
    /// takes a new one. A dimension change keeps the object.
    pub session: u32,
    pub life: u32,
}

/// A player's `Abilities` as the game read them for one firing (`facade_abilities.rs`): the
/// five public flags and the two private speeds of 26.3's `net.minecraft.world.entity.player.Abilities`,
/// by their Java names. The speeds are Java `float`s, as Sunrise's `PlayerAbilities` keeps them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FacadeAbilities {
    pub invulnerable: bool,
    pub flying: bool,
    pub mayfly: bool,
    pub instabuild: bool,
    pub may_build: bool,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

/// The item frame, plain or glow, a player attacks, as the game read it when the attack started
/// (`facade_frame.rs`). An outer `None` is a read the game did not settle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacadeFrame {
    /// `ItemFrame.getItem()`; `Some(None)` is an empty frame.
    pub item: Option<Option<FacadeStack>>,
    /// `Entity.isNoGravity()`.
    pub no_gravity: Option<bool>,
    /// `Entity.isInvisible()`.
    pub invisible: Option<bool>,
    /// `Entity.isInvulnerable()`.
    pub invulnerable: Option<bool>,
    /// The embedder delivers [`EventFiring::frame_write`] to this very entity. `false` makes
    /// `setInvisible` refuse.
    pub writable: bool,
}

/// What a listener did to the visibility of the item frame its firing attacks
/// (`facade_frame.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameWrite {
    /// Nothing.
    #[default]
    None,
    /// `setInvisible(on)` was accepted, and this is the last value. The game has not seen it yet.
    Invisible(bool),
    /// A `setInvisible` got no answer. It replaces an accepted one, and none is accepted after it.
    Refused,
}

/// What decides whether a server player is invisible to another, as the game read it for one
/// firing (`facade_visibility.rs`). `None` is a read the game did not settle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FacadeVisibility {
    /// `Player.isSpectator()`.
    pub spectator: Option<bool>,
    /// `Entity.isInvisible()`, the flag alone.
    pub invisible: Option<bool>,
    /// `Entity.getTeam()`. The game reads it only when some listed player is invisible.
    pub team: FacadeTeam,
}

/// A player's scoreboard team.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FacadeTeam {
    /// The game did not read it, or its reads do not settle it.
    #[default]
    Unsettled,
    /// On no team.
    NoTeam,
    On {
        /// `Team.getName()`, unique on the server's one scoreboard.
        name: String,
        /// `Team.canSeeFriendlyInvisibles()`.
        sees_friendly_invisibles: bool,
    },
}

/// A level as the façade shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacadeLevel {
    /// Dimension id (`minecraft:overworld`).
    pub id: String,
    pub game_time: i64,
    pub day_time: i64,
    /// The level's world border as `[min_x, min_z, max_x, max_z]`, vanilla's
    /// `getMinX()`... (`facade_world.rs`); `None` when the game gave none, so
    /// `getWorldBorder()` refuses.
    pub world_border: Option<[f64; 4]>,
}

/// A non-player entity as the façade shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacadeEntity {
    pub id: i32,
    /// Entity type id (`minecraft:zombie`).
    pub kind: String,
    /// Dimension id (`minecraft:overworld`); `None` when the host hook does
    /// not name the entity's level.
    pub level: Option<String>,
}

/// A clone's old player (`PlayerEvent.Clone#getOriginal`, Fabric `COPY_FROM`'s `oldPlayer`), as
/// the game reads it during the clone hook. A fact the game does not give is `None`, and that
/// read refuses (counted).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacadeOriginal {
    pub uuid: u128,
    /// The player's name: the old and the new player share one game profile.
    pub name: Option<String>,
    /// The dimension id the old player was in (where they died, or the End).
    pub level: Option<String>,
    pub position: Option<[f64; 3]>,
    pub health: Option<f32>,
}

/// One attribute of a server player as the game read it for one firing
/// (`facade_attributes.rs`): `getAttributeValue`, with every modifier, and `getAttributeBaseValue`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacadeRange {
    pub value: f64,
    pub base: f64,
}

/// Verified resource ids and bytes in `Identifier` order (path, then namespace).
pub type WeaponFiles = Arc<[(String, Vec<u8>)]>;

/// A refusal outside the dispatch context can bypass the method model entirely.
/// Copies of this listener's firing share one observation, never its successor's.
#[derive(Clone, Debug)]
struct WeaponObservation(Arc<std::sync::atomic::AtomicBool>);

impl PartialEq for WeaponObservation {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The server state every firing exposes, snapshotted by the game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventFacade {
    /// `MinecraftServer.getTickCount()`.
    pub tick_count: i32,
    pub dedicated: bool,
    /// `MinecraftServer.getMaxPlayers()`, when the host knows the server's configured limit.
    /// `None` (the default) makes a read refuse and count instead of answering a made-up 0.
    pub max_players: Option<i32>,
    pub players: Vec<FacadePlayer>,
    /// Whether `players` stands in the order of vanilla's `PlayerList.players`, seen from its
    /// first member on: a login appends, a respawn moves its player to the end. `false` (the
    /// default) makes `getPlayers().toArray()` refuse and count for two or more players.
    pub players_in_order: bool,
    /// Players leaving in this firing (`PlayerLeave`): off `players`, as
    /// `getPlayers()` reads it, but still the objects earlier firings handed
    /// out, so their key keeps their session, life and id.
    pub departed: Vec<FacadePlayer>,
    pub levels: Vec<FacadeLevel>,
    /// Server-wide facts (world folder, game rules, registries, the channels
    /// each client takes), shared between firings: the game rebuilds it only
    /// when one of them changes.
    pub server: Arc<ServerFacts>,
    /// Live non-player entity id → monotonic incarnation counter so a later
    /// entity reusing the same numeric id receives a fresh `game/entity/<id>/<inc>`
    /// key and never inherits a despawned entity's Mixin fields.
    pub entity_incarnations: BTreeMap<i32, u64>,
    /// Per player UUID, that player's `Abilities` as the game read them for this firing
    /// (`facade_abilities.rs`). Filled only where the firing has a server host to read them
    /// from; a player with no entry refuses `getAbilities()` and every read of their
    /// `Abilities` (counted), never a default that looks like survival mode.
    pub player_abilities: BTreeMap<u128, FacadeAbilities>,
    /// Per player UUID, `PlayerList.isOp` for that player as the game read it for this firing
    /// (`facade_identity.rs`). A player whose state the game's reads do not settle has no entry,
    /// and `isOp` refuses for them (counted).
    pub player_operators: BTreeMap<u128, bool>,
    /// Per player UUID, `Entity.isShiftKeyDown()` of that player's body as the game read it for
    /// this firing (`facade_stance.rs`). A player with no entry refuses the read (counted), never
    /// a default that looks like standing up.
    pub player_shift_keys: BTreeMap<u128, bool>,
    /// Per player UUID, `Entity.blockPosition()` of that player's body as the game read it for
    /// this firing (`facade_block_position.rs`). A player with no entry refuses the read
    /// (counted), never a default block.
    pub player_block_positions: BTreeMap<u128, [i32; 3]>,
    /// Per player UUID, what `Entity.isInvisibleTo(Player)` asks of that player, the answer to
    /// their `isSpectator()` included, as the game read it for this firing (`facade_visibility.rs`). A missing entry or fact refuses the reads that
    /// rest on it (counted), never a default that looks visible.
    pub player_visibility: BTreeMap<u128, FacadeVisibility>,
    /// The reviewed `weapon_attributes` files as the live server data held them when this
    /// server started. A reload can make these bytes stale, so only the `ServerStarting`
    /// firing carries them. An incomplete or unverified set gives `None`.
    /// Read them through [`StdHost::starting_weapon_files`].
    pub weapon_files: Option<WeaponFiles>,
}

/// The state of a clicked block, as the live server world held it when the click fired: the
/// block's registry id and every property of the state with its value, by serialized name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClickedState {
    pub block: String,
    pub properties: BTreeMap<String, String>,
}

impl ClickedState {
    /// Read the text `BlockStateParser.serialize` writes, which is how a host names a state it
    /// holds: `minecraft:oak_log[axis=y]`, or the block alone for one without properties.
    /// `None` for any other text: a state read in part would be another state.
    pub fn parse(text: &str) -> Option<Self> {
        let word = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-./".contains(&b))
        };
        let (block, listed) = match text.split_once('[') {
            Some((block, rest)) => (block, Some(rest.strip_suffix(']')?)),
            None => (text, None),
        };
        let (namespace, path) = block.split_once(':')?;
        if !word(namespace) || !word(path) {
            return None;
        }
        let mut properties = BTreeMap::new();
        for pair in listed.into_iter().flat_map(|listed| listed.split(',')) {
            let (name, value) = pair.split_once('=')?;
            if !word(name)
                || !word(value)
                || properties
                    .insert(name.to_owned(), value.to_owned())
                    .is_some()
            {
                return None;
            }
        }
        Some(Self {
            block: block.to_owned(),
            properties,
        })
    }
}

/// What this one firing is about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventContext {
    /// The level the event happens in (a level tick, an entity's level).
    pub level: Option<String>,
    /// The player the event is about.
    pub player: Option<u128>,
    /// The non-player entity the event is about (`player` covers players).
    pub entity: Option<FacadeEntity>,
    /// The damage type id of a death (`minecraft:player_attack`).
    pub damage: Option<String>,
    /// The damage amount of an `ALLOW_DEATH`, `ALLOW_DAMAGE` or `AFTER_DAMAGE`; for
    /// `AFTER_DAMAGE` it is the amount the hit dealt (`hurtServer`'s `damage` at its return,
    /// Fabric's `damageTaken`).
    pub amount: f32,
    /// `AFTER_DAMAGE`'s `baseDamageTaken`, the damage before the hit's reductions
    /// (`hurtServer`'s `originalDamage`). `None` when the host hook does not name it: the
    /// argument then reaches the listener as a `game/unknown/...` marker whose reads are
    /// counted, never as a copy of `amount`.
    pub base_amount: Option<f32>,
    /// The block a use, attack or break is about.
    pub pos: Option<[i32; 3]>,
    /// The block id at `pos` (`minecraft:stone`), for a Fabric block-break
    /// callback's `BlockState`. `None` when the host hook does not name it.
    pub block: Option<String>,
    /// Complete serialization of the break hook's supplied state. Absence of a
    /// property list in the separate `block` id conveys no such information.
    pub break_snapshot: Option<ClickedState>,
    /// A `UseBlock`'s state at `pos` in `level`, read from the live world as the click fired
    /// ([`StdHost::clicked_block_state`]). `None` (a chunk that isn't loaded, a host that can't
    /// name the state) refuses the read.
    pub clicked: Option<ClickedState>,
    /// The face clicked (`[0, 1, 0]` is the top).
    pub face: Option<[i32; 3]>,
    /// The hand that acted: `Some(false)` the main hand, `Some(true)` the off hand.
    /// `None` when the hook does not name it or the two hands cannot be told
    /// apart: the Java argument is then a marker whose reads are counted
    /// unknowns (the listener still runs).
    pub off_hand: Option<bool>,
    /// `AFTER_RESPAWN`/`COPY_FROM`'s `alive` (back from the End, not a
    /// death); `AFTER_DAMAGE`'s `blocked`.
    pub flag: bool,
    /// The level a player left (`AFTER_PLAYER_CHANGE_LEVEL`'s origin);
    /// `level` is the destination.
    pub origin: Option<String>,
    /// What `player` holds and their game mode, read by the hook for this
    /// firing (`facade_world.rs`; a `UseBlock`'s two hands and an `AttackEntity`'s main hand,
    /// `facade_held.rs`). `None` makes
    /// those reads refuse.
    pub held: Option<HeldItems>,
    /// A clone's old player, for `PlayerEvent.Clone#getOriginal` and `COPY_FROM`'s `oldPlayer`.
    /// `None` refuses `getOriginal` (counted).
    pub original: Option<FacadeOriginal>,
    /// Whether a block entity stood at `pos`, for Fabric `PlayerBlockBreakEvents.AFTER`'s
    /// `BlockEntity` (the `level.getBlockEntity(pos)` `destroyBlock` read before the removal).
    /// `Some(false)` passes `null`, as vanilla does for a block without one; `Some(true)` passes
    /// a marker whose reads are counted, because the host hands over the entity's saved data, not
    /// a live object. `None` (a hook that does not say) passes `null`, as before.
    pub block_entity: Option<bool>,
    /// NeoForge `ServerTickEvent`/`LevelTickEvent#hasTime`: the host's
    /// `MinecraftServer.haveTime()`, read once when the tick hook fires (NeoForge
    /// evaluates its `BooleanSupplier` at each call). `None` refuses the read.
    pub has_time: Option<bool>,
    /// Optional per-entity/player sound facts (`position`, `silent`,
    /// `sound_source`, `level`, `entity_id`), keyed by the entity/player marker
    /// (`game/player/...`, `game/entity/<id>`). Absent entries leave those
    /// reads counted as unknown.
    pub entity_sound_facts: BTreeMap<String, crate::runtime::level_sound::EntitySoundFacts>,
    /// For a server or level tick on the server: whether vanilla runs the body of
    /// `MinecraftServer.tickServer` this tick, inside which Fabric fires `START_SERVER_TICK`
    /// (at the `tickChildren` call), `END_SERVER_TICK` (its tail) and the level ticks
    /// (`tickChildren`). `IntegratedServer.tickServer` skips it while the game is paused or
    /// nobody is on the player list. `None` for every other firing, and where the hook did not
    /// say. Only the HotSpot engine reads it (docs/hotspot/mod-integration.md, "Ticks").
    pub server_ticks: Option<bool>,
    /// The acting player's `minecraft:block_interaction_range`, read by the game as the firing
    /// starts. `None` refuses `getAttributeValue` and `getAttributeBaseValue` of it (counted).
    pub block_range: Option<FacadeRange>,
    /// The same for `minecraft:entity_interaction_range`.
    pub entity_range: Option<FacadeRange>,
    /// `Player.isCreative()` of the `player` breaking a block, read by the game as a
    /// `BlockBreakBefore` starts (`facade_break_mode.rs`). It carries nothing about their hands,
    /// which `held` would. `None` refuses the read (counted).
    pub break_creative: Option<bool>,
    /// Pose of the current body. A player can hold Shift without crouching.
    pub break_crouching: Option<bool>,
    /// `Entity.entityTags()` of the current body (`facade_tags.rs`). An empty set was read;
    /// `None` refuses the read (counted).
    pub break_tags: Option<std::collections::BTreeSet<String>>,
    /// Every block tag the live server binds as a `BlockBreakBefore` starts, and whether it holds
    /// `block` (`facade_block_tags.rs`). `None`, and a tag that is not listed, refuse the read
    /// (counted): neither says that the block is outside the tag.
    pub break_block_tags: Option<Arc<BTreeMap<String, bool>>>,
    /// What the breaking player's main hand holds (`facade_break_hand.rs`), apart from `held`:
    /// only a listener the embedder admits reads it ([`StdHost::admit_break_hand`]). `None`
    /// refuses the read (counted), whether the slot was empty or not read.
    pub break_hand: Option<BreakHand>,
    /// The `BlockPos` `destroyBlock` was given, when the hook knows the break ends a dig begun by
    /// an earlier packet ([`HostRef::dig_stop_pos`]). `BEFORE` and `CANCELED` of that break
    /// share it. `None` leaves the position's identity unknown.
    pub dig_stop: Option<HostRef>,
    /// An `AttackEntity`'s `entity`, when it is a `minecraft:item_frame` or a
    /// `minecraft:glow_item_frame`. `None` refuses the reads of it (counted).
    pub frame: Option<FacadeFrame>,
    /// A `PlayerLeave`'s login, as `(session, entity id)` of the `ServerPlayer` it placed, or why
    /// this logout can't be matched to one. `None`: the embedder did not say. Only the HotSpot
    /// engine reads it ([`EventFiring::unproven_leaver`]).
    pub leaver: Option<Result<(u32, i32), &'static str>>,
}

/// One firing of one event, carried across every listener of every jar.
#[derive(Clone, Debug, PartialEq)]
pub struct EventFiring {
    pub event: GameEvent,
    pub facade: Arc<EventFacade>,
    pub context: EventContext,
    /// A listener cancelled the vanilla work (Fabric `false`/non-`PASS`,
    /// NeoForge/Forge `setCanceled(true)`).
    pub cancelled: bool,
    /// The first non-`PASS` `InteractionResult` a Fabric listener returned
    /// (`SUCCESS`, `FAIL`...).
    pub interaction: Option<String>,
    /// Level/entity sounds recorded during this firing, and server seed draws
    /// deferred to the live host that played nothing, in call order.
    pub sounds: Vec<crate::runtime::level_sound::SoundRecord>,
    /// The event objects this firing handed its NeoForge/Forge listeners, one
    /// per event class: every listener of one firing gets the same object.
    objects: Vec<(String, Value)>,
    /// The `BlockHitResult` of this click, made for its first `UseBlockCallback` listener:
    /// Fabric's invoker hands every later one the same object.
    block_hit: Option<Value>,
    /// Fabric's BlockPos while an attack or break is being delivered.
    dig_pos: Option<([i32; 3], Value)>,
    /// The single BlockState argument of this BEFORE, AFTER or CANCELED event, with the whole
    /// state it names (`None` for a marker of the block id alone).
    break_state: Option<(String, Option<ClickedState>, Value)>,
    /// The running listener made a call that could have changed the clicked block and had no
    /// answer ([`StdHost::note_unanswered_world_call`]). The host's copy of the firing carries
    /// this, and [`GameListener::leave`] drops it: the call changed nothing in the live world,
    /// so the next listener's read is right again.
    world_call_unanswered: bool,
    weapon_observation: Option<WeaponObservation>,
    /// The same for a call that could have moved or changed a player or their team, whose
    /// position, shift key and visibility the game read as the firing started
    /// (`facade_distance.rs`, `facade_stance.rs`, `facade_visibility.rs`).
    player_call_unanswered: bool,
    /// The same for a call that could have changed what a block click's or an attack's player holds
    /// (`facade_held.rs`).
    pub(crate) hand_call_unanswered: bool,
    /// Which block click, attack or break this is, in its stacks' keys (`facade_held.rs`,
    /// `facade_break_hand.rs`); 0 for one that is none, or carries no hands.
    pub(crate) click: u64,
    /// The running listener may read `context.break_hand` ([`StdHost::admit_break_hand`]). Only
    /// ever set on the host's copy of the firing, which [`GameListener::leave`] drops.
    pub(crate) break_hand_admitted: bool,
    /// What `getItem()` of the attacked item frame answers every listener (`facade_frame.rs`).
    pub(crate) frame_stack: Option<Value>,
    /// The visibility write the listeners left for the game. An embedder that says
    /// [`FacadeFrame::writable`] runs one listener, takes this and delivers it before the
    /// listener's answer may cancel anything.
    pub frame_write: FrameWrite,
    /// One token per play login, shared by clones and all listeners. Each host independently
    /// remembers whether it has seen this JOIN. Command registration carries no login signal.
    client_join: Option<Arc<()>>,
}

impl EventFiring {
    /// Why the `ServerPlayer` this logout would hand over is not known to be the leaver's own, or
    /// `None` when it is the one its login placed (in whatever life and level it is now). An
    /// engine asks before it runs a listener that is given that player.
    pub fn unproven_leaver(&self) -> Option<&'static str> {
        let uuid = match self.context.player {
            Some(uuid) if self.event == GameEvent::PlayerLeave => uuid,
            _ => return Some("no leaving player"),
        };
        let (session, entity) = match self.context.leaver {
            Some(Ok(login)) => login,
            Some(Err(why)) => return Some(why),
            None => return Some("the login it ends is not known"),
        };
        // The row `player_value` keys the argument by.
        let handed = crate::runtime::game_object::facade_player(&self.facade, uuid)
            .map(|player| (player.session, player.entity_id));
        (session == 0 || handed != Some((session, Some(entity))))
            .then_some("the leaver is not its login's ServerPlayer")
    }

    /// Whether this is an attack on a `minecraft:item_frame` or `minecraft:glow_item_frame`.
    pub fn attacks_frame(&self) -> bool {
        self.event == GameEvent::AttackEntity
            && self
                .context
                .entity
                .as_ref()
                .is_some_and(|entity| crate::runtime::facade_frame::is_frame(&entity.kind))
    }

    /// The position this attack or break hands its listeners, with what is known of its packet.
    fn dig_position(&self, attack: bool, pos: [i32; 3]) -> Value {
        if attack {
            return Value::Host(HostRef::dig_start_pos(pos));
        }
        let [x, y, z] = pos;
        let unknown = marker(format!("block-pos/{x},{y},{z}"));
        match &self.context.dig_stop {
            // Not for a position the firing was moved to since.
            Some(stop) if unknown == Value::Host(stop.clone()) => Value::Host(stop.clone()),
            _ => unknown,
        }
    }

    /// Fabric passes the same state to every listener. A vanilla state whose
    /// every property is known is one object of its block's definition, so it
    /// can also be recognized on the next break. Keep the per-event marker if
    /// the host only supplied the id, if the state is not proved whole
    /// (`vanilla_blocks::is_whole_state`), or if the hook reports the removed
    /// state (AFTER).
    fn prepare_break_state(&mut self, host: &mut StdHost) {
        let Some(block) = self.context.block.as_deref() else {
            self.break_state = None;
            return;
        };
        let whole = self.context.break_snapshot.as_ref().filter(|state| {
            matches!(
                self.event,
                GameEvent::BlockBreakBefore | GameEvent::BlockBreakCanceled
            ) && state.block == block
                && crate::runtime::vanilla_blocks::is_whole_state(block, &state.properties)
        });
        if self
            .break_state
            .as_ref()
            .is_some_and(|(id, known, _)| id == block && known.as_ref() == whole)
        {
            return;
        }
        let value = whole
            .and_then(|state| host.live_block_state(block, &state.properties))
            .unwrap_or_else(|| block_state_marker(block));
        self.break_state = Some((block.to_owned(), whole.cloned(), value));
    }

    /// Whether `state` is the `BlockState` this firing hands its listeners, for the block
    /// `context` is about, and the running listener made no call without an answer that could have
    /// changed the world.
    pub(crate) fn hands_out_state(&self, state: &Value) -> bool {
        !self.world_call_unanswered
            && self.break_state.as_ref().is_some_and(|(block, _, given)| {
                given == state && self.context.block.as_ref() == Some(block)
            })
    }

    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        for object in self
            .objects
            .iter()
            .map(|(_, o)| o)
            .chain(&self.block_hit)
            .chain(self.dig_pos.iter().map(|(_, value)| value))
            .chain(self.break_state.iter().map(|(_, _, value)| value))
            .chain(&self.frame_stack)
        {
            crate::runtime::heap::visit_value_texts(object, |t| out.push(t));
        }
    }

    pub fn new(event: GameEvent, facade: Arc<EventFacade>, context: EventContext) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CLICKS: AtomicU64 = AtomicU64::new(1);
        let click = if crate::runtime::facade_held::owns(event) && context.held.is_some()
            || event == GameEvent::BlockBreakBefore && context.break_hand.is_some()
        {
            CLICKS.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        };
        let frame_stack = (event == GameEvent::AttackEntity)
            .then(|| {
                crate::runtime::facade_frame::attacked_stack(
                    &facade,
                    context.entity.as_ref(),
                    context.frame.as_ref(),
                    || CLICKS.fetch_add(1, Ordering::Relaxed),
                )
            })
            .flatten();
        Self {
            event,
            facade,
            context,
            cancelled: false,
            interaction: None,
            sounds: Vec::new(),
            objects: Vec::new(),
            block_hit: None,
            dig_pos: None,
            break_state: None,
            world_call_unanswered: false,
            weapon_observation: None,
            player_call_unanswered: false,
            hand_call_unanswered: false,
            click,
            break_hand_admitted: false,
            frame_stack,
            frame_write: FrameWrite::None,
            client_join: (event == GameEvent::ClientJoin).then(|| Arc::new(())),
        }
    }

    /// A connection owner dispatching JOIN calls this once per host, even those with no
    /// listeners, before any command callbacks. Reusing this firing for JOIN is idempotent.
    pub fn notify_client_join(&self, host: &mut StdHost) {
        if let Some(token) = &self.client_join {
            host.note_client_connection(token);
        }
    }

    /// Make this click's `BlockHitResult` ([`HostRef::event_block_hit`]) unless a listener
    /// before this one already has it. A firing that names no block makes none.
    fn allocate_block_hit(&mut self) {
        if self.block_hit.is_none()
            && let Some([x, y, z]) = self.context.pos
        {
            let face = face_name(self.context.face);
            self.block_hit = Some(Value::Host(HostRef::event_block_hit(
                format!("game/block-hit/{x},{y},{z}/{face}"),
                format!("block-pos/{x},{y},{z}"),
            )));
        }
    }

    /// This firing's event object of `class` (`host_game_event.rs`), made by
    /// its first listener on that class and handed to every later one.
    pub(crate) fn event_object(&mut self, class: &str) -> Value {
        if let Some((_, object)) = self.objects.iter().find(|(known, _)| known == class) {
            return object.clone();
        }
        let object = crate::runtime::host_game_event::game_event(class);
        self.objects.push((class.to_owned(), object.clone()));
        object
    }
}

/// A listener [`GameListener::enter`] started: the event's arguments for its callback, and the
/// host's call-log mark [`GameListener::leave`] rolls back to.
#[derive(Debug)]
pub struct ListenerCall {
    pub arguments: Vec<Value>,
    marks: crate::runtime::CallLogMark,
}

/// What running one listener did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListenerRun {
    /// The callback ran (it is skipped after a cancellation it does not receive).
    pub ran: bool,
    /// Later listeners must not run: a Fabric `boolean`/`InteractionResult`
    /// invoker stops at the first deciding answer.
    pub stop: bool,
}

const SERVER: &str = "game/server";
const PLAYER_LIST: &str = "game/player-list";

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

/// A façade value: a game object's handle for a `game/…` marker
/// (`game_object.rs`, #156 P16b), any other family's text as it was.
fn marker(text: String) -> Value {
    crate::runtime::game_object::server_value(text)
}

fn level_marker(id: &str) -> Value {
    marker(format!("game/level/{id}"))
}

/// A `BlockState` value for a firing's block: its block id (`minecraft:stone`).
fn block_state_marker(block: &str) -> Value {
    marker(format!("{BLOCK_STATE}{block}"))
}

/// A `Block` value: a block id (`minecraft:stone`).
fn block_marker(block: &str) -> Value {
    marker(format!("game/block/{block}"))
}

fn player_marker(facade: &EventFacade, uuid: u128) -> Value {
    crate::runtime::game_object::player_value(facade, uuid)
}

/// A clone's old player: its own holder (`neoforge_original.rs`) and façade, never the new
/// player's `game/player/` marker.
/// A clone's old player: the player's previous life when the façade counts
/// the respawn (one key for the one object, #228's review), else the
/// original-player marker.
fn clone_original(facade: &EventFacade, original: &FacadeOriginal) -> Value {
    crate::runtime::game_object::previous_player_value(facade, original.uuid)
        .unwrap_or_else(|| original_marker(original.uuid))
}

/// Whether `text` is the firing's clone original as [`clone_original`] keys
/// it: its facts and attachments are the original's.
pub(crate) fn is_clone_original(firing: &EventFiring, text: &str) -> bool {
    firing.context.original.as_ref().is_some_and(|original| {
        crate::runtime::game_object::previous_player_value(&firing.facade, original.uuid).is_some_and(
            |previous| crate::runtime::game_object::text(&previous).map(String::as_str) == Some(text),
        )
    })
}

fn original_marker(uuid: u128) -> Value {
    marker(format!(
        "{}{uuid:032x}",
        crate::runtime::neoforge_attachments::ORIGINAL_PREFIX
    ))
}

/// `Level.OVERWORLD`…: `ResourceKey[minecraft:dimension / <id>]`.
fn dimension_key(id: &str) -> Value {
    crate::runtime::host_ids::resource_key_named("minecraft:dimension", id)
}

/// The façade object one marker stands for.
enum Facade<'a> {
    Server,
    PlayerList,
    Level(&'a str),
    Player(u128),
    /// A clone's old player (`game/original-player/<uuid>`).
    OriginalPlayer(u128),
    Connection(u128),
    Entity(i32),
    Event,
    /// Markers that only exist to be passed along (damage source, packet
    /// sender, hand, hit result, block position): every call on them refuses.
    Opaque,
}

/// The classes whose methods can change a block (or run what does), for
/// [`StdHost::note_unanswered_world_call`].
const WORLD_OWNERS: [&str; 13] = [
    "net/minecraft/server/MinecraftServer",
    "net/minecraft/server/level/ServerLevel",
    "net/minecraft/server/level/ServerPlayerGameMode",
    "net/minecraft/server/level/WorldGenRegion",
    "net/minecraft/world/level/Level",
    "net/minecraft/world/level/LevelAccessor",
    "net/minecraft/world/level/LevelWriter",
    "net/minecraft/world/level/ServerLevelAccessor",
    "net/minecraft/world/level/WorldGenLevel",
    "net/minecraft/world/level/chunk/ChunkAccess",
    "net/minecraft/world/level/chunk/LevelChunk",
    "net/minecraft/world/level/chunk/LevelChunkSection",
    "net/minecraft/world/level/chunk/ProtoChunk",
];

/// The values that name a block's place: a method taking one can change the block, a method on
/// one can't. (`ItemStack.useOn` and `BlockItem.place` take only a context.)
const PLACES: [&str; 4] = [
    "net/minecraft/core/BlockPos",
    "net/minecraft/world/item/context/BlockPlaceContext",
    "net/minecraft/world/item/context/UseOnContext",
    "net/minecraft/world/phys/BlockHitResult",
];

fn facade(marker: &str) -> Option<Facade<'_>> {
    if marker == SERVER {
        return Some(Facade::Server);
    }
    if marker == PLAYER_LIST {
        return Some(Facade::PlayerList);
    }
    let rest = marker.strip_prefix("game/")?;
    let (kind, id) = rest.split_once('/')?;
    let hex = || u128::from_str_radix(id, 16).ok();
    Some(match kind {
        "level" => Facade::Level(id),
        "player" => Facade::Player(crate::runtime::game_object::player_uuid(marker)?),
        "original-player" => Facade::OriginalPlayer(hex()?),
        "connection" => Facade::Connection(hex()?),
        "entity" => Facade::Entity(id.split('/').next()?.parse().ok()?),
        _ => Facade::Opaque,
    })
}

/// Whether the firing carries the position the game read for a player.
fn holds_position(firing: &EventFiring) -> bool {
    let facts = &firing.context.entity_sound_facts;
    facts
        .values()
        .any(|facts| facts.is_player && facts.position.is_some())
}

/// Whether `class` is an entity's, or belongs to one (its inventory, its attributes).
fn entity_class(class: &str) -> bool {
    class == "net/minecraft/server/level/ServerPlayer"
        || class.starts_with("net/minecraft/world/entity/")
}

/// The scoreboard, its teams and their kin.
fn scoreboard_class(class: &str) -> bool {
    class == "net/minecraft/server/ServerScoreboard"
        || class.starts_with("net/minecraft/world/scores/")
}

/// Whether a method's name says that it only reads: `getHealth`, `isAlive`, `hasPose`, and the
/// distances. No method of 26.3's `Entity` to `ServerPlayer` named so moves the entity.
fn only_reads(name: &str) -> bool {
    name.starts_with("distanceTo")
        || ["get", "is", "has"].iter().any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
        })
}

/// Whether a parameter of `descriptor` is of a class `wanted` accepts, or an array of one. A
/// field's descriptor has no parameters.
fn takes_class(descriptor: &str, wanted: impl Fn(&str) -> bool) -> bool {
    let parameters = descriptor
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map_or("", |(parameters, _)| parameters);
    parameters.split(';').any(|parameter| {
        parameter
            .trim_start_matches(|c: char| c != 'L')
            .strip_prefix('L')
            .is_some_and(&wanted)
    })
}

impl StdHost {
    /// Record the level one firing names into the server's level ledger.
    ///
    /// `MinecraftServer.getAllLevels()` is every level in the server's level
    /// map. The game's hook payloads do not carry that map, but every
    /// level-scoped firing names its level and `LevelLoad`/`LevelUnload` say
    /// when one appears and goes away. The ledger is the set announced and not
    /// yet unloaded, so a listener at `server_started` (before any level tick)
    /// still sees the levels the server opened.
    pub fn note_firing_levels(&mut self, firing: &EventFiring) {
        if self.failed_server_attempt() {
            return;
        }
        for level in &firing.facade.levels {
            self.note_level(level.clone());
        }
        if !self.manages_level_views()
            && let Some(id) = firing.context.level.as_deref()
            && !self.levels.iter().any(|level| level.id == id)
        {
            self.note_level(FacadeLevel {
                id: id.to_owned(),
                ..FacadeLevel::default()
            });
        }
        if firing.event == GameEvent::LevelUnload
            && let Some(id) = firing.context.level.as_deref()
        {
            self.levels.retain(|level| level.id != id);
        }
    }

    /// Whether `value` is a `ServerLevel` that is one Java object for the whole run of
    /// the process, so an embedder that keeps one Java object for it (HotSpot's bridge,
    /// pinned for its session) may answer its identity `hashCode` with that object's own
    /// identity hash (`System.identityHashCode`), which has every property Java promises
    /// for vanilla's: stable for the object's life, equal for one object.
    ///
    /// True only for vanilla's three dimensions (`game/level/minecraft:overworld`,
    /// `the_nether`, `the_end`) while the active firing is a dedicated server's. A
    /// dedicated server runs one `MinecraftServer` per process, and `createLevels` makes
    /// those three `ServerLevel`s once and never removes them. Anything else stays
    /// counted:
    /// * a client's integrated server makes new `ServerLevel`s for every world it opens,
    ///   under the same key;
    /// * another dimension (a mod's or a datapack's) can be created and removed while
    ///   the server runs, and a new one is a new object under the same key;
    /// * outside a firing, no facade says which server this is.
    pub fn level_lives_for_the_run(&self, value: &Value) -> bool {
        const VANILLA_LEVELS: [&str; 3] = [
            "game/level/minecraft:overworld",
            "game/level/minecraft:the_nether",
            "game/level/minecraft:the_end",
        ];
        matches!(value, Value::Host(handle)
            if handle.kind() == crate::runtime::HostKind::GameLevel
                && VANILLA_LEVELS.contains(&handle.key()))
            && self
                .game_event
                .as_deref()
                .is_some_and(|firing| firing.facade.dedicated)
    }

    /// Install or clear the active [`EventFiring`] snapshot for direct `invoke_method`
    /// calls against server façade handles.
    pub fn set_game_event_firing(&mut self, firing: Option<EventFiring>) {
        self.count_block_position_reads();
        if let Some(ref firing) = firing {
            firing.notify_client_join(self);
            self.note_firing_levels(firing);
        }
        self.game_event = firing.map(Box::new);
        self.refresh_player_views();
    }

    /// Add one level to the ledger, replacing the facts an earlier firing gave
    /// for it.
    fn note_level(&mut self, level: FacadeLevel) {
        match self.levels.iter_mut().find(|known| known.id == level.id) {
            Some(known) => *known = level,
            None => self.levels.push(level),
        }
    }

    /// The statics a listener's registration and body read through the host:
    /// a Fabric `Event` field is the event handle naming its owner and field,
    /// a Forge event's `BUS` the bus handle naming its event (`host_events.rs`), and the façade answers
    /// `InteractionResult` and dimension constants plus the field read of a
    /// join handler's `player`.
    pub(crate) fn game_event_static(&self, r: &MethodRef) -> Option<Value> {
        // `LevelResource` and `GameRules` constants: values, the same with or
        // without a firing.
        if let Some(value) = facade_server::static_field(r) {
            return Some(value);
        }
        if r.descriptor == "Lnet/fabricmc/fabric/api/event/Event;"
            && r.owner.starts_with("net/fabricmc/fabric/api/")
        {
            return Some(crate::runtime::host_events::fabric_field_event(&r.owner, &r.name));
        }
        // `Event.DEFAULT_PHASE` and the `EventPriority` constants: what a
        // listener's order is registered with (`order.rs`).
        if r.owner == FABRIC_EVENT && r.name == "DEFAULT_PHASE" {
            return Some(crate::runtime::host_ids::static_identifier(order::DEFAULT_PHASE));
        }
        if order::PRIORITY_CLASSES.contains(&r.owner.as_str())
            && order::PRIORITIES.contains(&r.name.as_str())
        {
            return Some(marker(format!("enum/{}/{}", r.owner, r.name)));
        }
        // Forge EventBus 7's per-event bus, typed exactly (a `BusGroup` is no
        // `EventBus`).
        if r.name == "BUS"
            && r.owner.starts_with(FORGE_EVENT_ROOT)
            && matches!(
                r.descriptor.as_str(),
                "Lnet/minecraftforge/eventbus/api/bus/EventBus;"
                    | "Lnet/minecraftforge/eventbus/api/bus/CancellableEventBus;"
            )
        {
            return Some(crate::runtime::host_events::forge_bus(&r.owner));
        }
        match (r.owner.as_str(), r.name.as_str()) {
            ("net/minecraft/world/InteractionResult", name)
                if r.descriptor
                    .starts_with("Lnet/minecraft/world/InteractionResult") =>
            {
                Some(marker(format!("interaction-result/{name}")))
            }
            ("net/minecraft/world/level/Level", name) => {
                crate::runtime::vanilla_registry_keys::LEVEL_DIMENSION_FIELDS
                    .iter()
                    .find_map(|&(field, id)| (field == name).then(|| dimension_key(id)))
            }
            // `Blocks.STONE` and the other block constants answer in a firing,
            // with the id 26.3 registers for the constant (`vanilla_blocks.rs`:
            // `POTTED_AZALEA` is `potted_azalea_bush`). A constant 26.3 lacks is
            // no block (#239's review B2).
            ("net/minecraft/world/level/block/Blocks", name) if self.game_event.is_some() => {
                crate::runtime::vanilla_blocks::field_id(name).map(|id| block_marker(&id))
            }
            // `handler.player`: an instance field of a host object reaches the
            // host as a static read without its receiver, and only the join
            // and disconnect firings hand a handler out.
            ("net/minecraft/server/network/ServerGamePacketListenerImpl", "player") => {
                self.game_event.as_ref().and_then(|firing| {
                    let uuid = firing.context.player?;
                    Some(player_marker(&firing.facade, uuid))
                })
            }
            _ => None,
        }
    }

    /// Attach the bridge's refusal flag to the current listener. Only the first
    /// flag counts, so opening a nested window cannot restore an invalidated read.
    pub fn watch_weapon_context(&mut self, valid: Arc<std::sync::atomic::AtomicBool>) {
        if let Some(firing) = self.game_event.as_deref_mut() {
            firing
                .weapon_observation
                .get_or_insert(WeaponObservation(valid));
        }
    }

    /// Read [`EventFacade::weapon_files`] during a server starting listener. Callers must
    /// refuse the request if the snapshot is unavailable, including outside that firing.
    ///
    /// The files outlive the firing for as long as the caller holds them. Ask again at each
    /// call from Java instead of keeping them.
    pub fn starting_weapon_files(&self) -> Option<WeaponFiles> {
        let firing = self.game_event.as_deref()?;
        // Invalidate a retained manager and any previously listed Resource at the same
        // time as the getter. A listener can catch a refused reload and keep calling us.
        if !crate::runtime::facade_resource_manager::holds_first(firing) || !self.world_calls_settled() {
            return None;
        }
        if firing
            .weapon_observation
            .as_ref()
            .is_some_and(|watch| !watch.0.load(std::sync::atomic::Ordering::Acquire))
        {
            return None;
        }
        firing.facade.weapon_files.clone()
    }

    /// Answer a static call the façade models during a firing, or `None`:
    /// `ServerPlayNetworking.canSend(player, type)`, from the channels the
    /// game says that player's client takes. Outside a firing, or for a
    /// player argument that is not a façade player, it is not answered here.
    /// The firing's façade (the players and levels it names), or an empty
    /// one outside a firing.
    pub(crate) fn firing_facade(&self) -> Arc<EventFacade> {
        self.game_event
            .as_ref()
            .map_or_else(Arc::default, |firing| Arc::clone(&firing.facade))
    }

    pub(crate) fn game_event_invoke(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let firing = self.game_event.as_deref()?;
        let player = args
            .first()
            .and_then(crate::runtime::game_object::text)
            .and_then(|text| match facade(text) {
                Some(Facade::Player(uuid) | Facade::Connection(uuid)) => Some(uuid),
                // A live play listener can use only its own login's
                // advertised channels. No advertisement snapshot is unknown.
                _ if !self.stale_server(&args[0]) => {
                    crate::runtime::game_object::connected_player(&firing.facade, text)
                        .filter(|id| firing.facade.server.client_channels.contains_key(id))
                }
                _ => None,
            });
        let channel = args.get(1).and_then(|value| {
            facade_server::channel_of(value, |marker| self.packet_types.get(marker).cloned())
        });
        let answer = facade_server::can_send(&firing.facade.server, r, player, channel.as_deref())?;
        if self.failed_server_attempt() {
            return Some(self.unknown_host_call(r));
        }
        // The connected client did not announce a channel this pack's own client half receives
        // on. The answer is that connection's, and real Fabric's client would have announced it,
        // so the difference is on record.
        if matches!(answer, Ok(Value::Int(0)))
            && let Some(channel) = channel.filter(|channel| self.has_client_receiver(channel))
        {
            self.note_unknown_game_hook(&format!(
                "ServerPlayNetworking.canSend({channel}) is false: the connected client did not \
                 announce it, though this pack's client half receives on it"
            ));
        }
        Some(answer)
    }

    /// What a state of `block` answers from its block id alone, or `None`
    /// when that does not decide it. An embedder that runs selected game
    /// Mixins asks `HostContext::block_state_answer_hooked` first.
    ///
    /// javap 26.3:
    /// * `BlockStateBase.getBlock` returns the state's `owner`: the registered
    ///   `Block` object. For a mod's block that is the object the mod
    ///   registered, not a second handle for its id: undecided when this host
    ///   saw no such registration. A vanilla id is vanilla's own block, even if
    ///   a mod registered over it: `MappedRegistry.register` throws on the
    ///   second registration.
    /// * `isAir` returns the flag `BlockStateBase.<init>` copied from the
    ///   block's `Properties.isAir`, which only `Properties.air()` sets.
    ///   `Blocks.<clinit>` calls it for exactly `AIR`, `VOID_AIR` and
    ///   `CAVE_AIR`, so every other of its 1,286 registered blocks, the
    ///   colour and copper collections included, answers false. `air()` is
    ///   public, so a mod's block may be air too.
    fn block_state_answer(&self, block: &str, r: &MethodRef, args: &[Value]) -> Option<Value> {
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("getBlock", "()Lnet/minecraft/world/level/block/Block;") => {
                if crate::runtime::vanilla_blocks::is_vanilla_id(block) {
                    Some(block_marker(block))
                } else {
                    self.registered_block(block)
                }
            }
            ("is", "(Lnet/minecraft/world/level/block/Block;)Z") => match args.first()? {
                Value::Ref(None) => Some(Value::Int(0)),
                arg => {
                    if let Some(other) = crate::runtime::game_object::text(arg)
                        .and_then(|value| value.strip_prefix("game/block/"))
                    {
                        Some(Value::Int(i32::from(other == block)))
                    } else {
                        (matches!(arg, Value::Ref(Some(handle)) if handle.starts_with("obj/"))
                            && block.starts_with("minecraft:"))
                        .then_some(Value::Int(0))
                    }
                }
            },
            ("isAir", "()Z") => match block {
                "minecraft:air" | "minecraft:void_air" | "minecraft:cave_air" => {
                    Some(Value::Int(1))
                }
                _ => crate::runtime::vanilla_blocks::is_vanilla_id(block).then_some(Value::Int(0)),
            },
            _ => None,
        }
    }

    /// `Level.getBlockState(BlockPos)` of the level and position the running `UseBlock` is
    /// about, from the state the game read as the click fired. The server thread waits for the
    /// listeners and nothing a listener calls writes a block, so that is still the live state.
    ///
    /// `None` (refused) for another level or position, a firing that carries no state, a state
    /// [`Self::live_block_state`] cannot name, and after
    /// [`Self::note_unanswered_world_call`]. javap 26.3: `BlockGetter` declares the method, and
    /// `Level` and `ServerLevel` override it with the same descriptor.
    fn clicked_block_state(&mut self, level: &str, r: &MethodRef, args: &[Value]) -> Option<Value> {
        if r.descriptor
            != "(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/state/BlockState;"
        {
            return None;
        }
        let firing = self.game_event.as_deref()?;
        let [pos] = args else {
            return None;
        };
        let pos = crate::runtime::server_values::block_pos(crate::runtime::game_object::text(pos)?)?;
        if firing.event != GameEvent::UseBlock
            || firing.world_call_unanswered
            || firing.context.level.as_deref() != Some(level)
            || firing.context.pos != Some(pos)
        {
            return None;
        }
        let clicked = firing.context.clicked.clone()?;
        self.live_block_state(&clicked.block, &clicked.properties)
    }

    /// Whether the running firing carries a clicked block's state, a player's position, a block
    /// click's hands, a breaking player's game mode, pose, tags or main hand, a broken block's
    /// tags, an attacked item frame, or the players' shift keys, blocks or visibility, or is a
    /// starting server's with its first resource manager, so that
    /// [`Self::note_unanswered_world_call`] has something to guard.
    pub fn holds_clicked_state(&self) -> bool {
        self.game_event.as_deref().is_some_and(|firing| {
            firing.context.clicked.is_some()
                || holds_position(firing)
                || crate::runtime::facade_held::holds_hands(firing)
                || crate::runtime::facade_break_hand::holds_hand(firing)
                || firing.context.break_creative.is_some()
                || firing.context.break_crouching.is_some()
                || firing.context.break_tags.is_some()
                || firing.context.break_block_tags.is_some()
                || firing.attacks_frame()
                || !firing.facade.player_shift_keys.is_empty()
                || !firing.facade.player_block_positions.is_empty()
                || !firing.facade.player_visibility.is_empty()
                || crate::runtime::facade_resource_manager::holds_first(firing)
        })
    }

    /// Whether the running listener made no call without an answer that could have changed the
    /// world or its data.
    pub(crate) fn world_calls_settled(&self) -> bool {
        self.game_event
            .as_deref()
            .is_some_and(|firing| !firing.world_call_unanswered)
    }

    /// Whether the players are still as the game read them for the running firing: the listener
    /// asked for nothing without an answer that could have changed one.
    pub(crate) fn players_settled(&self) -> bool {
        self.game_event
            .as_deref()
            .is_some_and(|firing| !firing.player_call_unanswered)
    }

    /// Whether the player's position the running firing carries is still where the listener
    /// expects them: nothing it asked for without an answer could have moved them.
    pub(crate) fn position_settled(&self) -> bool {
        self.game_event
            .as_deref()
            .is_some_and(|firing| holds_position(firing) && !firing.player_call_unanswered)
    }

    /// The running listener called `r` and got no real answer: it was refused, or counted. If
    /// the real call could have changed the clicked block, the listener now expects a world the
    /// live one is not, so its later reads of that block are refused.
    ///
    /// The player's position ends the same way at any of those calls, and at a call on an entity
    /// or one that takes an entity, unless its name says that it only reads ([`only_reads`]).
    /// So does such a call on the scoreboard or a team, which decides who sees whom.
    /// A block click's hands end at all of those, and at such a call on an item, a stack or a
    /// container, or one that takes one ([`crate::runtime::facade_held::item_class`]).
    ///
    /// That is a call on a level, a chunk, the game mode or the server, one that takes one of
    /// those or a place in the world ([`WORLD_OWNERS`], [`PLACES`]), or a command. The declared
    /// types count as much as the values: a `BlockPos` the mod made itself is no marker here.
    /// `BlockGetter`'s own three reads change no block (javap 26.3 lists them), nor does a call
    /// on a position or a hit.
    ///
    /// While a server starts, a call on any of the server's code or its commands may also have
    /// been a reload (`facade_resource_manager.rs`).
    pub fn note_unanswered_world_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) {
        if !self.holds_clicked_state() {
            return;
        }
        if self
            .game_event
            .as_deref()
            .is_some_and(crate::runtime::facade_resource_manager::holds_first)
            && crate::runtime::facade_resource_manager::may_reload(r)
        {
            self.note_refused_call();
        }
        if crate::runtime::facade_frame::is_write(r)
            && receiver.is_some_and(|receiver| self.is_attacked_frame(receiver))
            && let Some(firing) = self.game_event.as_deref_mut()
        {
            firing.frame_write = FrameWrite::Refused;
        }
        // An entity, or its own set of tags, which a call may write.
        let entity = |value: &Value| {
            crate::runtime::server_views::entity_tags(value)
                || crate::runtime::game_object::text(value)
                    .and_then(|text| facade(text))
                    .is_some_and(|kind| {
                        matches!(
                            kind,
                            Facade::Player(_) | Facade::OriginalPlayer(_) | Facade::Entity(_)
                        )
                    })
        };
        let stack = |value: &Value| {
            crate::runtime::game_object::text(value)
                .is_some_and(|text| text.starts_with(crate::runtime::facade_world::STACK))
        };
        if !only_reads(&r.name)
            && let Some(firing) = self.game_event.as_deref_mut()
        {
            let on =
                |wanted: fn(&str) -> bool| wanted(&r.owner) || takes_class(&r.descriptor, wanted);
            if on(entity_class) || receiver.into_iter().chain(args).any(entity) {
                firing.player_call_unanswered = true;
                firing.hand_call_unanswered = true;
            } else if on(crate::runtime::facade_held::item_class)
                || receiver.into_iter().chain(args).any(stack)
            {
                firing.hand_call_unanswered = true;
            }
            if firing.context.break_crouching.is_some()
                && on(|owner| owner.starts_with("net/minecraft/network/syncher/"))
            {
                firing.player_call_unanswered = true;
            }
            if on(scoreboard_class) {
                firing.player_call_unanswered = true;
            }
        }
        if PLACES.contains(&r.owner.as_str())
            || matches!(
                r.name.as_str(),
                "getBlockState" | "getBlockEntity" | "getFluidState"
            )
        {
            return;
        }
        let world = |value: &Value| {
            crate::runtime::game_object::text(value)
                .and_then(|text| facade(text))
                .is_some_and(|kind| matches!(kind, Facade::Level(_) | Facade::Server))
        };
        let place = |value: &Value| {
            crate::runtime::game_object::text(value).is_some_and(|text| {
                text.starts_with(crate::runtime::server_values::BLOCK_POS)
                    || text.starts_with("game/block-hit/")
            })
        };
        let takes = takes_class(&r.descriptor, |class| {
            WORLD_OWNERS.contains(&class) || PLACES.contains(&class)
        });
        if takes
            || (WORLD_OWNERS.contains(&r.owner.as_str()) && r.descriptor.starts_with('('))
            || receiver.is_some_and(world)
            || args.iter().any(|value| world(value) || place(value))
            || r.owner == "net/minecraft/commands/Commands"
            || (r.owner == "com/mojang/brigadier/CommandDispatcher" && r.name == "execute")
        {
            self.note_refused_call();
        }
    }

    /// A call of the running listener ended in a refusal, perhaps before the host could tell
    /// which: an argument that can't cross, say. Fabric refuses nothing, so a listener that
    /// catches it and goes on has left what the live world can answer.
    pub fn note_refused_call(&mut self) {
        if self.holds_clicked_state()
            && let Some(firing) = self.game_event.as_deref_mut()
        {
            firing.world_call_unanswered = true;
            firing.player_call_unanswered = true;
            firing.hand_call_unanswered = true;
        }
    }

    /// Answer one instance call whose receiver is a façade marker, or `None`
    /// when the receiver is not one (the host's usual surface answers it).
    /// A façade call the surface does not model is an error, so the caller
    /// can refuse the listener instead of running it on invented state.
    pub(crate) fn game_event_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let counted = self.unknown_host_call_count();
        let answer = self.game_event_answer(r, receiver, args);
        if matches!(answer, Some(Err(_))) || self.unknown_host_call_count() != counted {
            self.note_unanswered_world_call(r, Some(receiver), args);
        }
        answer
    }

    fn game_event_answer(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if self.closed_level(receiver) {
            return Some(self.unknown_host_call(r));
        }
        // The event object a NeoForge/Forge listener received answers from the firing.
        if crate::runtime::host_game_event::fired_event(receiver).is_some() {
            let answer = self.facade_answer(&Facade::Event, "", r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        let text = crate::runtime::game_object::text(receiver)?;
        // `new LevelResource("data/x.json")`: keep its id for a later
        // `getWorldPath`.
        if let Some(id) = facade_server::level_resource_init(r, args) {
            self.level_resources.insert(text.clone(), id);
            return Some(Ok(Value::Void));
        }
        if let Some(name) = text.strip_prefix("interaction-result/") {
            // `consumesAction` is the one query mods make of a result.
            return match (r.name.as_str(), r.descriptor.as_str()) {
                ("consumesAction", "()Z") => Some(Ok(Value::Int(i32::from(matches!(
                    name,
                    "SUCCESS" | "SUCCESS_SERVER" | "CONSUME"
                ))))),
                _ => None,
            };
        }
        // The server-wide markers (rules, registries, a rule, a level
        // resource) answer from the firing's server facts. Outside a firing
        // there are none, so only what a marker holds by itself answers (a rule's id and default, a resource's id).
        if facade_server::owns(text) {
            // A registry's `keySet()`: a set of its own (#156 P14d2).
            let ids = match self.game_event.as_deref() {
                Some(firing) => facade_server::key_set(&firing.facade.server, text, r),
                None => facade_server::key_set(&ServerFacts::default(), text, r),
            };
            if let Some(ids) = ids {
                return Some(ids.map(|ids| {
                    self.factory_unmodifiable(
                        "java/util/Collections",
                        "unmodifiableSet",
                        "set",
                        ids,
                    )
                }));
            }
            return Some(match self.game_event.as_deref() {
                Some(firing) => facade_server::answer(&firing.facade.server, text, r, args),
                None => facade_server::answer(&ServerFacts::default(), text, r, args),
            });
        }
        if let Some(answer) = self.world_facade_call(text, r, args) {
            return Some(answer);
        }
        if let Some(hit) = text.strip_prefix("game/block-hit/") {
            return Some(
                block_hit_answer(receiver, hit, r)
                    .ok_or_else(|| NativeError::UnknownHostCall(r.clone())),
            );
        }
        // A `BlockPos` value: its coordinates, as the host's command sources
        // answer one.
        if let Some(coords) = text.strip_prefix("block-pos/") {
            let [x, y, z] = parse_coords(coords)?;
            return Some(match (r.name.as_str(), r.descriptor.as_str()) {
                ("getX", "()I") => Ok(Value::Int(x)),
                ("getY", "()I") => Ok(Value::Int(y)),
                ("getZ", "()I") => Ok(Value::Int(z)),
                ("asLong", "()J") => Ok(Value::Long(block_pos_long(x, y, z))),
                // `equals`, `hashCode`, `toString`, `compareTo`: the handle's
                // kind (`server_values.rs`), answered before here.
                _ => Err(NativeError::UnknownHostCall(r.clone())),
            });
        }
        // Whether the block being broken is in a tag (`facade_block_tags.rs`). Any other state,
        // and a tag the game did not give, go on to the refusal below.
        if crate::runtime::facade_block_tags::is_read(r)
            && let Some(answer) = self.broken_block_in_tag(receiver, r, args)
        {
            return Some(Ok(answer));
        }
        // A `BlockState` value known by its block id: a firing's block (its
        // properties unknown), a clicked block's state (its properties in
        // `[...]`), or a block's canonical default state
        // (`Blocks.X.defaultBlockState()`). All answer alike what the block
        // alone decides. A model gap in a firing's state counts, so one
        // missing value does not fail the rest of the listener.
        if let Some(state) = text.strip_prefix(BLOCK_STATE) {
            let block = state.split_once('[').map_or(state, |(block, _)| block);
            return Some(match self.block_state_answer(block, r, args) {
                Some(answer) => Ok(answer),
                None if matches!(
                    (r.name.as_str(), r.descriptor.as_str()),
                    ("getBlock", "()Lnet/minecraft/world/level/block/Block;")
                        | ("is", "(Lnet/minecraft/world/level/block/Block;)Z")
                        | ("isAir", "()Z")
                ) =>
                {
                    self.unknown_host_call(r)
                }
                None => Err(NativeError::UnknownHostCall(r.clone())),
            });
        }
        if let Some(block) = text.strip_prefix(DEFAULT_BLOCK_STATE) {
            return Some(
                self.block_state_answer(block, r, args)
                    .ok_or_else(|| NativeError::UnknownHostCall(r.clone())),
            );
        }
        // A `Block` value: `defaultBlockState()` yields its canonical vanilla
        // default state handle; `toString`, `equals` and `hashCode` are the
        // kind's (`server_values.rs`); no other member is modelled. An
        // embedder that runs selected game Mixins asks
        // `HostContext::block_state_answer_hooked` first here too.
        if let Some(block_id) = text.strip_prefix("game/block/") {
            if r.name == "defaultBlockState"
                && r.descriptor == "()Lnet/minecraft/world/level/block/state/BlockState;"
                && r.owner.starts_with("net/minecraft/world/level/block/")
            {
                return Some(Ok(marker(format!("{DEFAULT_BLOCK_STATE}{block_id}"))));
            }
            return Some(Err(NativeError::UnknownHostCall(r.clone())));
        }
        // Entity.getId reads this object's field, even after a relog.
        // The live UUID row may describe another player object entirely.
        if r.name == "getId"
            && r.descriptor == "()I"
            && matches!(facade(text), Some(Facade::Player(_)))
        {
            return Some(match crate::runtime::game_object::entity_id_of(text) {
                Some(0) => Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalStateException".into(),
                    message: Some("Tried to access entity ID before ID assignment".into()),
                    frame: None,
                }),
                Some(id) => Ok(Value::Int(id)),
                None => self.unknown_host_call(r),
            });
        }
        // A player life's `Abilities` (`facade_abilities.rs`).
        if text.starts_with(crate::runtime::facade_abilities::PREFIX) {
            return Some(self.abilities_call(receiver, text, r, args));
        }
        if text.starts_with("game/server-owned/play/") {
            let answer = self.game_event.as_deref().and_then(|firing| {
                if self.stale_server(receiver)
                    || !args.is_empty()
                    || r.name != "getPlayer"
                    || r.owner != "net/minecraft/server/network/ServerGamePacketListenerImpl"
                    || r.descriptor != "()Lnet/minecraft/server/level/ServerPlayer;"
                {
                    return None;
                }
                let uuid = crate::runtime::game_object::connected_player(&firing.facade, text)?;
                Some(player_marker(&firing.facade, uuid))
            });
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // A block's centre (`facade_distance.rs`): answered or refused, never neutral.
        if crate::runtime::facade_distance::is_made_center(receiver) {
            let answer = self.center_axis(receiver, r);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // The clone's old player, keyed as its previous life: the original's facts.
        let kind = match facade(text)? {
            Facade::Player(uuid)
                if self
                    .game_event
                    .as_deref()
                    .is_some_and(|firing| is_clone_original(firing, text)) =>
            {
                Facade::OriginalPlayer(uuid)
            }
            kind => kind,
        };
        // A starting server's resource manager (`facade_resource_manager.rs`).
        if matches!(kind, Facade::Server) && crate::runtime::facade_resource_manager::is_getter(r) {
            let answer = self.starting_resource_manager(receiver, args);
            if answer.is_some() {
                self.resource_manager_reads += 1;
            }
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // The firing player's two interaction ranges (`facade_attributes.rs`).
        if let Facade::Player(uuid) = &kind
            && crate::runtime::facade_attributes::is_read(r)
        {
            let answer = self.player_range(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // How far the firing player stands from a block's centre (`facade_distance.rs`).
        if let Facade::Player(uuid) = &kind
            && crate::runtime::facade_distance::is_distance(r)
        {
            let answer = self.player_distance(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // Whether a listed player holds sneak (`facade_stance.rs`).
        if let Facade::Player(uuid) = &kind
            && crate::runtime::facade_stance::is_read(r)
        {
            let answer = self.player_shift_key(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // The block a listed player is in (`facade_block_position.rs`).
        if let Facade::Player(uuid) = &kind
            && crate::runtime::facade_block_position::is_read(r)
        {
            let answer = self.player_block_position(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // Mode and pose of the breaking player.
        if let Facade::Player(uuid) = &kind
            && crate::runtime::facade_break_mode::is_read(r)
            && self
                .game_event
                .as_deref()
                .is_some_and(|firing| firing.event == GameEvent::BlockBreakBefore)
        {
            let answer = self.breaking_player_fact(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // The breaking player's scoreboard tags (`facade_tags.rs`).
        if matches!(kind, Facade::Player(_))
            && crate::runtime::facade_tags::is_read(r)
            && self
                .game_event
                .as_deref()
                .is_some_and(|firing| firing.event == GameEvent::BlockBreakBefore)
        {
            let answer = self.breaking_player_tags(receiver, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // The breaking player's main hand, for a listener that may read it
        // (`facade_break_hand.rs`).
        if let Facade::Player(uuid) = &kind
            && self.reads_break_hand(r)
        {
            let answer = self.breaking_hand_item(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // Whether a listed player is invisible to another (`facade_visibility.rs`).
        if matches!(kind, Facade::Player(_)) && crate::runtime::facade_visibility::is_read(r) {
            let answer = self.player_invisible_to(receiver, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // Whether a listed player spectates (`facade_visibility.rs`).
        if matches!(kind, Facade::Player(_)) && crate::runtime::facade_visibility::is_spectator_read(r) {
            let answer = self.player_spectates(receiver, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // The item frame an attack is about (`facade_frame.rs`).
        if matches!(kind, Facade::Entity(_))
            && crate::runtime::facade_frame::is_read(r)
            && self.is_attacked_frame(receiver)
        {
            let answer = self.attacked_frame_read(receiver, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        if matches!(kind, Facade::Entity(_))
            && crate::runtime::facade_frame::is_write(r)
            && self.is_attacked_frame(receiver)
        {
            let answer = self.attacked_frame_write(receiver, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // What a block click's or an attack's player holds (`facade_held.rs`).
        if let Facade::Player(uuid) = &kind
            && self
                .game_event
                .as_deref()
                .is_some_and(|firing| crate::runtime::facade_held::reads(firing.event, r))
        {
            let answer = self.clicked_hand_item(receiver, *uuid, r, args);
            return Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())));
        }
        // ServerLevel.recipeAccess() and MinecraftServer.{getRecipeManager,recipeAccess}() return
        // the server's recipe manager singleton, whether called inside an event firing or directly
        // on a server/level handle.
        if matches!(kind, Facade::Level(_))
            && r.name == "recipeAccess"
            && matches!(
                r.descriptor.as_str(),
                "()Lnet/minecraft/world/item/crafting/RecipeManager;"
                    | "()Lnet/minecraft/world/item/crafting/RecipeAccess;"
            )
        {
            return Some(Ok(marker(crate::runtime::recipe_models::RECIPE_MANAGER_KEY.into())));
        }
        if matches!(kind, Facade::Server)
            && matches!(r.name.as_str(), "getRecipeManager" | "recipeAccess")
            && matches!(
                r.descriptor.as_str(),
                "()Lnet/minecraft/world/item/crafting/RecipeManager;"
                    | "()Lnet/minecraft/world/item/crafting/RecipeAccess;"
            )
        {
            return Some(Ok(marker(crate::runtime::recipe_models::RECIPE_MANAGER_KEY.into())));
        }
        // The server's saved data. A level's is another storage, over that dimension's own
        // files (`facade_saved_data.rs`): counted, and refused rather than given the server's.
        if facade_server::is_data_storage(r) {
            match kind {
                Facade::Server if self.game_event.is_some() => {
                    return Some(Ok(facade_server::server_data_storage()));
                }
                Facade::Level(_) => {
                    let _ = self.unknown_host_call(r);
                    return Some(Err(NativeError::UnknownHostCall(r.clone())));
                }
                _ => {}
            }
        }
        if matches!(
            kind,
            Facade::Server | Facade::Level(_) | Facade::Player(_) | Facade::Entity(_)
        ) && let Some(firing) = self.game_event.as_deref()
            && let Some(answer) = facade_server::server_member(
                &firing.facade.server,
                r,
                &facade_server::with_level_resources(args, |m| {
                    self.level_resources.get(m).cloned()
                }),
            )
        {
            return Some(answer);
        }
        if r.owner == "java/lang/Object" || r.owner == "java/lang/Record" {
            return match (r.name.as_str(), r.descriptor.as_str()) {
                ("toString", "()Ljava/lang/String;") => Some(Ok(marker(text.clone()))),
                ("hashCode", "()I") => Some(Ok(Value::Int(stable_hash(text)))),
                ("equals", "(Ljava/lang/Object;)Z") => {
                    Some(Ok(Value::Int(i32::from(args.first() == Some(receiver)))))
                }
                _ => None,
            };
        }
        // An argument the hook does not give reaches the listener as `game/unknown/<what>`:
        // a read is counted in the jar's unknown-host calls and answered neutrally, so the
        // callback keeps running instead of losing the rest of its work to one missing value.
        if text.starts_with("game/unknown/") {
            return Some(self.unknown_host_call(r));
        }
        if !matches!(kind, Facade::OriginalPlayer(_))
            && let Some(answer) = crate::runtime::level_sound::server_facade_sound_call(self, text, r, args)
        {
            return Some(answer);
        }
        // Standalone `game/level/<dim>`, `game/player/...`, and `game/entity/...`
        // handles outside an event firing still answer their intrinsic dimension /
        // server-side identity and any explicitly seeded sound facts (`getX/Y/Z`,
        // `level`).
        if self.game_event.is_none() {
            match &kind {
                Facade::Level(id) => match (r.name.as_str(), return_desc(&r.descriptor)) {
                    ("isClientSide", "Z") => return Some(Ok(Value::Int(0))),
                    ("dimension", _) => return Some(Ok(dimension_key(id))),
                    _ => {}
                },
                Facade::Player(_) | Facade::Entity(_) => {
                    if let Some(facts) = self.level_sound.entity_facts.get(text) {
                        match (r.name.as_str(), r.descriptor.as_str()) {
                            ("getX", "()D") => {
                                if let Some(pos) = facts.position {
                                    return Some(Ok(Value::Float(pos[0])));
                                }
                            }
                            ("getY", "()D") => {
                                if let Some(pos) = facts.position {
                                    return Some(Ok(Value::Float(pos[1])));
                                }
                            }
                            ("getZ", "()D") => {
                                if let Some(pos) = facts.position {
                                    return Some(Ok(Value::Float(pos[2])));
                                }
                            }
                            ("level" | "serverLevel", _) => {
                                if let Some(level) = facts.level.as_deref() {
                                    return Some(Ok(self.view_level(level)));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let answer = self.facade_answer(&kind, text, r, args);
        if answer.is_none()
            && matches!(kind, Facade::Level(_))
            && self.manages_level_views()
            && matches!(r.name.as_str(), "getGameTime" | "getDayTime")
            && r.descriptor == "()J"
        {
            return Some(self.unknown_host_call(r));
        }
        Some(answer.ok_or_else(|| NativeError::UnknownHostCall(r.clone())))
    }

    fn facade_answer(
        &mut self,
        kind: &Facade<'_>,
        receiver_marker: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let firing = self.game_event.as_deref()?;
        let facade = Arc::clone(&firing.facade);
        let context = firing.context.clone();
        let (event, cancelled) = (firing.event, firing.cancelled);
        let returns = return_desc(&r.descriptor);
        let name = r.name.as_str();
        let int = |value: i32| Some(Value::Int(value));
        let flag = |value: bool| Some(Value::Int(i32::from(value)));
        let player = |uuid: u128| crate::runtime::game_object::facade_player(&facade, uuid);
        match kind {
            Facade::Server => match (name, returns) {
                ("getTickCount", "I") => int(facade.tick_count),
                ("isDedicatedServer", "Z") => flag(facade.dedicated),
                ("isSingleplayer", "Z") => flag(!facade.dedicated),
                // Inside the stop firings `running` depends on how the server stopped, which the
                // firing does not say: `halt` clears it before `stopServer` runs the listeners,
                // a crash leaves it set (`MinecraftServer#runServer`). Counted there (r22 second
                // read B7); every other firing runs on a running server.
                ("isRunning", "Z")
                    if matches!(event, GameEvent::ServerStopping | GameEvent::ServerStopped) =>
                {
                    None
                }
                ("isRunning" | "isSameThread", "Z") => flag(true),
                ("getPlayerCount", "I") => int(facade.players.len() as i32),
                // A server whose limit the host does not know refuses this read, so the
                // listener counts it instead of hearing a default that looks configured.
                ("getMaxPlayers", "I") => facade.max_players.map(Value::Int),
                ("getServerVersion", "Ljava/lang/String;") => Some(marker("26.3".into())),
                ("getPlayerList", _) => Some(self.scope_server_level(marker(PLAYER_LIST.into()))),
                ("overworld", _) => Some(self.view_level("minecraft:overworld")),
                ("getAllLevels", _) => self.levels_view(),
                _ => None,
            },
            Facade::PlayerList => match (name, returns) {
                ("getPlayers", _) => Some(self.players_view(None)),
                ("getPlayerCount", "I") => int(facade.players.len() as i32),
                // A server whose limit the host does not know refuses this read, so the
                // listener counts it instead of hearing a default that looks configured.
                ("getMaxPlayers", "I") => facade.max_players.map(Value::Int),
                ("getServer", _) => Some(self.scope_server_level(marker(SERVER.into()))),
                ("getPlayer", _) if r.descriptor.starts_with("(Ljava/util/UUID;)") => {
                    let wanted = crate::runtime::host_jdk_value::uuid_text(args.first()?)?;
                    Some(
                        facade
                            .players
                            .iter()
                            .find(|p| uuid_text(p.uuid) == wanted)
                            .map_or(Value::Ref(None), |p| player_marker(&facade, p.uuid)),
                    )
                }
                ("getPlayerByName", _) => {
                    let wanted = args.first().and_then(expect_ref)?;
                    Some(
                        facade
                            .players
                            .iter()
                            .find(|p| p.name.eq_ignore_ascii_case(wanted))
                            .map_or(Value::Ref(None), |p| player_marker(&facade, p.uuid)),
                    )
                }
                _ => None,
            },
            Facade::Level(id) => {
                let level = facade
                    .levels
                    .iter()
                    .find(|l| l.id == *id)
                    .or_else(|| self.levels.iter().find(|l| l.id == *id));
                match (name, returns) {
                    ("getServer", _) => Some(self.scope_server_level(marker(SERVER.into()))),
                    ("getGameTime", "J") => Some(Value::Long(level?.game_time)),
                    ("getDayTime", "J") => Some(Value::Long(level?.day_time)),
                    ("getWorldBorder", "Lnet/minecraft/world/level/border/WorldBorder;") => level?
                        .world_border
                        .map(|_| crate::runtime::facade_world::border_marker(id)),
                    ("isClientSide", "Z") => flag(false),
                    ("dimension", _) => Some(dimension_key(id)),
                    ("players", _) => Some(self.players_view(Some(id))),
                    ("getBlockState", _) => self.clicked_block_state(id, r, args),
                    _ => None,
                }
            }
            Facade::Player(uuid) => {
                // Identity comes from the firing's `PlayerRef`, which carries
                // the UUID even after the player left the listed players: a
                // `player_logged_out` listener hears about a player the server
                // has already removed (`Hooks::player_logged_out`). Reading a
                // name still needs the listed record, and a dimension is not
                // part of `PlayerRef` at the pinned mod API (`sunrise-org/sunrise#2747`).
                // A Mixin that may change the identity refuses it (`facade_uuid.rs`).
                match (name, returns) {
                    ("getUUID" | "getStringUUID", _) if !self.player_uuid_kept() => return None,
                    ("getUUID", _) => return uuid_value(&uuid_text(*uuid)).ok(),
                    ("getStringUUID", _) => return Some(marker(uuid_text(*uuid))),
                    _ => {}
                }
                // `Player.getAbilities()`: this life's one object (`facade_abilities.rs`).
                if crate::runtime::facade_abilities::is_getter(r) {
                    return crate::runtime::facade_abilities::abilities_value(
                        &facade,
                        receiver_marker,
                        *uuid,
                    )
                    .map(|value| self.scope_server_level(value));
                }
                if let Some(answer) = crate::runtime::facade_world::player_member(
                    context.player,
                    // A block click's and an attack's hands were read above; nothing else
                    // answers from them.
                    context
                        .held
                        .as_ref()
                        .filter(|_| !crate::runtime::facade_held::owns(event)),
                    *uuid,
                    r,
                    args,
                ) {
                    return answer;
                }
                let p = player(*uuid)?;
                let sound_pos = context
                    .entity_sound_facts
                    .get(receiver_marker)
                    .or_else(|| self.level_sound.entity_facts.get(receiver_marker))
                    .and_then(|facts| facts.position);
                match (name, returns) {
                    ("getScoreboardName" | "getPlainTextName", _) => Some(marker(p.name.clone())),
                    ("getName" | "getDisplayName", _) => Some(component_value("literal", &p.name)),
                    ("isAlive", "Z") => flag(true),
                    ("level" | "serverLevel", _) => {
                        p.level.as_deref().map(|id| self.view_level(id))
                    }
                    ("getX", "D") => sound_pos.map(|pos| Value::Float(pos[0])),
                    ("getY", "D") => sound_pos.map(|pos| Value::Float(pos[1])),
                    ("getZ", "D") => sound_pos.map(|pos| Value::Float(pos[2])),
                    ("getServer", _) => Some(self.scope_server_level(marker(SERVER.into()))),
                    _ => None,
                }
            }
            // The old player's facts as the game read them for this clone; anything else (its
            // inventory, entity id, held items) refuses.
            Facade::OriginalPlayer(uuid) => {
                let original = context.original.as_ref().filter(|o| o.uuid == *uuid)?;
                let axis = |i: usize| original.position.map(|p| Value::Float(p[i]));
                match (name, returns) {
                    ("getUUID" | "getStringUUID", _) if !self.player_uuid_kept() => None,
                    ("getUUID", _) => uuid_value(&uuid_text(*uuid)).ok(),
                    ("getStringUUID", _) => Some(marker(uuid_text(*uuid))),
                    ("getScoreboardName" | "getPlainTextName", _) => {
                        original.name.clone().map(marker)
                    }
                    ("getName", _) => original
                        .name
                        .as_deref()
                        .map(|name| component_value("literal", name)),
                    ("level" | "serverLevel", _) => {
                        original.level.as_deref().map(|id| self.view_level(id))
                    }
                    ("getX", "D") => axis(0),
                    ("getY", "D") => axis(1),
                    ("getZ", "D") => axis(2),
                    ("getHealth", "F") => original.health.map(|h| Value::Float(f64::from(h))),
                    ("getServer", _) => Some(self.scope_server_level(marker(SERVER.into()))),
                    _ => None,
                }
            }
            Facade::Connection(uuid) => match (name, returns) {
                ("getPlayer", _) => Some(player_marker(&facade, *uuid)),
                _ => None,
            },
            Facade::Entity(id) => {
                let entity = context.entity.as_ref().filter(|e| e.id == *id)?;
                let sound_pos = context
                    .entity_sound_facts
                    .get(receiver_marker)
                    .or_else(|| self.level_sound.entity_facts.get(receiver_marker))
                    .and_then(|facts| facts.position);
                match (name, returns) {
                    ("getId", "I") => int(entity.id),
                    ("isAlive", "Z") => flag(true),
                    ("level", _) => entity.level.as_deref().map(|id| self.view_level(id)),
                    ("getX", "D") => sound_pos.map(|pos| Value::Float(pos[0])),
                    ("getY", "D") => sound_pos.map(|pos| Value::Float(pos[1])),
                    ("getZ", "D") => sound_pos.map(|pos| Value::Float(pos[2])),
                    _ => None,
                }
            }
            Facade::Event => match (name, returns) {
                ("getServer" | "server", _) => Some(self.scope_server_level(marker(SERVER.into()))),
                ("getLevel" | "level", _) => context.level.as_deref().map(|id| self.view_level(id)),
                ("getPos" | "getClickedPos", _) => context
                    .pos
                    .as_ref()
                    .map(|[x, y, z]| marker(format!("block-pos/{x},{y},{z}"))),
                ("getHand", _) => Some(hand_marker(context.off_hand)),
                // `PlayerInteractEvent.EntityInteract#getTarget`: the clicked entity.
                ("getTarget", _) if event == GameEvent::UseEntity => context
                    .entity
                    .as_ref()
                    .map(|entity| crate::runtime::game_object::entity_value(&facade, entity.id)),
                ("getState", _) => context.block.as_deref().map(block_state_marker),
                ("getEntity" | "getPlayer" | "player" | "entity", _) => {
                    context_subject(&facade, &context)
                }
                ("getSource" | "source", _) => context
                    .damage
                    .as_ref()
                    .map(|damage| marker(format!("game/damage/{damage}"))),
                ("hasTime", "Z") => context.has_time.and_then(flag),
                // NeoForge `PlayerEvent.Clone#isWasDeath`: `ServerPlayer.restoreFrom(old,
                // keepEverything)` posts `new Clone(this, old, !keepEverything)` (@371-382 of the
                // 26.3 patched server). The firing's flag is Fabric `COPY_FROM`'s `alive`, which
                // is that same `keepEverything`, so the answer is its negation.
                ("isWasDeath", "Z") if event == GameEvent::PlayerCopy => flag(!context.flag),
                // `getOriginal()`: the old player the game lends for the clone hook (#3040).
                ("getOriginal", _) if event == GameEvent::PlayerCopy => context
                    .original
                    .as_ref()
                    .map(|original| clone_original(&facade, original)),
                ("isCanceled", "Z") => flag(cancelled),
                ("setCanceled", "V") => {
                    let cancel = matches!(args.first(), Some(Value::Int(v)) if *v != 0);
                    if !event.cancellable() {
                        // NeoForge throws for a non-cancellable event; refuse.
                        return None;
                    }
                    if let Some(firing) = self.game_event.as_deref_mut() {
                        firing.cancelled = cancel;
                    }
                    Some(Value::Void)
                }
                _ => None,
            },
            Facade::Opaque => None,
        }
    }

    /// A call on a world-border, held-stack or item marker
    /// (`facade_world.rs`), or `None` for any other receiver. Outside a firing
    /// they refuse: their facts belong to the firing that handed them out.
    fn world_facade_call(
        &self,
        text: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        use crate::runtime::facade_world::{ITEM, STACK, WORLD_BORDER};
        let firing = self.game_event.as_deref();
        if let Some(dimension) = text.strip_prefix(WORLD_BORDER) {
            let bounds = firing.and_then(|firing| {
                firing
                    .facade
                    .levels
                    .iter()
                    .chain(&self.levels)
                    .find(|level| level.id == dimension)
                    .and_then(|level| level.world_border)
            });
            return Some(crate::runtime::facade_world::border_answer(text, bounds, r, args));
        }
        if let Some(answer) = self.frame_stack_call(text, r, args) {
            return Some(answer);
        }
        if let Some(answer) = self.breaking_stack_call(text, r, args) {
            return Some(answer);
        }
        if let Some(answer) = self.clicked_stack_call(text, r, args) {
            return Some(answer);
        }
        if let Some(rest) = text.strip_prefix(STACK) {
            // UseBlock and AttackEntity stacks have a click number and were handled above. A
            // retained stack from another event must never read this firing's inventory.
            let context = firing
                .filter(|firing| !crate::runtime::facade_held::owns(firing.event))
                .map(|firing| &firing.context);
            return Some(crate::runtime::facade_world::stack_answer(
                text,
                rest,
                context.and_then(|context| context.player),
                context.and_then(|context| context.held.as_ref()),
                r,
                args,
            ));
        }
        let id = text.strip_prefix(ITEM)?;
        Some(crate::runtime::facade_world::item_answer(text, id, r, args))
    }

    /// Every listener this host recorded, with its event identity. The static
    /// `@EventBusSubscriber` methods are among the NeoForge bus listeners once
    /// [`NativeJar::inject_event_subscribers`] ran, validated as FML injects
    /// them (`neoforge_inject.rs`).
    pub fn game_listeners(&self, jar: &NativeJar, server: bool) -> GameListeners {
        self.game_listeners_of(jar, server, false)
    }

    /// [`Self::game_listeners`] for a host whose jars' code runs in a JVM (Decaf-on-HotSpot):
    /// a Fabric object listener is any jar object, whichever of the pack's jars declares its
    /// class, and it is called through the field's interface method on the object itself
    /// ([`GameListener::fabric_interface_method`]). `jar`'s classes (the pack's first root
    /// only) decide nothing about it. Every other registration is read as there.
    pub fn game_listeners_in_jvm(&self, jar: &NativeJar, server: bool) -> GameListeners {
        self.game_listeners_of(jar, server, true)
    }

    fn game_listeners_of(&self, jar: &NativeJar, server: bool, jvm: bool) -> GameListeners {
        let mut out = GameListeners::default();
        for (index, invocation) in self.invocations.indexed() {
            listeners_from(
                index,
                invocation,
                jar,
                jvm,
                &self.fired_creative_tab_registrations,
                &mut out,
            );
        }
        // NeoForge bus-8 `addListener`s, each already checked to name a fired class.
        for listener in &self.neoforge_bus.listeners {
            push_neoforge_listener(listener, &mut out);
        }
        if server {
            // A server never fires a client event: a common entrypoint's
            // client registrations count as events it does not fire.
            let (client, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut out.listeners)
                .into_iter()
                .partition(|listener| listener.event.is_client());
            out.listeners = kept;
            for listener in client {
                count_unsupported(&mut out, listener.source);
            }
        }
        out
    }
}

/// A `UseBlockCallback`'s `BlockHitResult` (`game/block-hit/x,y,z/FACE`, as
/// [`EventFiring::allocate_block_hit`] builds it): the clicked block and face, and its type.
/// `getBlockPos` reads a final field, so a firing's hit answers the one position it holds.
/// Anything else refuses the listener (`getLocation`: the firing has no click point).
fn block_hit_answer(receiver: &Value, hit: &str, r: &MethodRef) -> Option<Value> {
    let held = match receiver {
        Value::Host(handle) => handle.event_hit_pos(),
        _ => None,
    };
    let (pos, face) = hit.split_once('/')?;
    let [x, y, z] = {
        let mut parts = pos.split(',').map(|v| v.parse::<i32>().ok());
        [parts.next()??, parts.next()??, parts.next()??]
    };
    match (r.name.as_str(), return_desc(&r.descriptor)) {
        ("getBlockPos", _) => Some(match held {
            Some(pos) => Value::Host(pos.clone()),
            None => marker(format!("block-pos/{x},{y},{z}")),
        }),
        ("getDirection", _) => Some(marker(format!("enum/net/minecraft/core/Direction/{face}"))),
        ("getType", _) => Some(marker(
            "enum/net/minecraft/world/phys/HitResult$Type/BLOCK".into(),
        )),
        ("isInside" | "isWorldBorderHit", "Z") => Some(Value::Int(0)),
        _ => None,
    }
}

/// `x,y,z` as a block position's coordinates.
fn parse_coords(text: &str) -> Option<[i32; 3]> {
    let mut parts = text.split(',').map(|value| value.parse::<i32>().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// `BlockPos.asLong`: `((x & 0x3FFFFFF) << 38) | ((z & 0x3FFFFFF) << 12) | (y & 0xFFF)`.
fn block_pos_long(x: i32, y: i32, z: i32) -> i64 {
    let x = i64::from(x) & 0x3FF_FFFF;
    let y = i64::from(y) & 0xFFF;
    let z = i64::from(z) & 0x3FF_FFFF;
    (x << 38) | (z << 12) | y
}

/// The player or entity marker a firing is about.
fn context_subject(facade: &EventFacade, context: &EventContext) -> Option<Value> {
    if let Some(uuid) = context.player {
        return Some(player_marker(facade, uuid));
    }
    context
        .entity
        .as_ref()
        .map(|entity| crate::runtime::game_object::entity_value(facade, entity.id))
}

/// The last lambda argument of a registration call: its listener (an error
/// when the lambda could not be read back).
pub(crate) fn indy_argument(
    args: &[Value],
) -> Option<Result<crate::runtime::callback_marker::Callback, NativeError>> {
    args.iter()
        .rev()
        .find_map(crate::runtime::callback_marker::read_lambda)
}

/// An object argument whose class the jar declares: `cls#N`.
pub(crate) fn jar_object<'a>(jar: &NativeJar, value: &'a Value) -> Option<(&'a str, &'a Value)> {
    let class = crate::runtime::jar_object::object_class(value)?;
    jar.classes.contains_key(class).then_some((class, value))
}

/// A method `name`+`descriptor` declared by `class` or a jar superclass.
pub(crate) fn resolve_method(
    jar: &NativeJar,
    class: &str,
    name: &str,
    descriptor: &str,
) -> Option<MethodRef> {
    let mut current = class.to_owned();
    for _ in 0..32 {
        let file = jar.classes.get(&current)?;
        if file.method(name, descriptor).is_some() {
            return Some(MethodRef {
                owner: current,
                name: name.into(),
                descriptor: descriptor.into(),
            });
        }
        if file.super_name.is_empty() {
            return None;
        }
        current = file.super_name.clone();
    }
    None
}

/// The single event-class parameter of a listener method descriptor, after
/// `skip` captured values.
fn event_parameter(descriptor: &str, skip: usize) -> Option<String> {
    let arguments = crate::runtime::descriptor_arguments(descriptor);
    let rest = arguments.get(skip..)?;
    match rest {
        [only] => only
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .map(str::to_owned),
        _ => None,
    }
}

/// A Fabric field as listeners name it (`UseBlockCallback.EVENT`).
fn fabric_source(row: &FabricField) -> String {
    format!(
        "{}.{}",
        row.owner.rsplit('/').next().unwrap_or(row.owner),
        row.field
    )
}

/// The phase id an `Identifier` argument names (`mymod:late`). Any other
/// reference keeps its text, so two registrations with the same unmodelled
/// value still share a phase.
fn phase_id(value: &Value) -> String {
    match (crate::runtime::host_ids::identifier_key(value), expect_ref(value)) {
        (Some(id), _) => id.to_owned(),
        (None, Some(text)) => text.clone(),
        (None, None) => order::DEFAULT_PHASE.to_owned(),
    }
}

/// The `EventPriority` a bus registration passes, `NORMAL` without one.
fn bus_priority(args: &[Value]) -> u8 {
    args.iter()
        .find_map(|value| expect_ref(value).and_then(|text| order::priority_of(text)))
        .unwrap_or(2)
}

fn count_unsupported(out: &mut GameListeners, source: String) {
    // Bounded: a jar naming thousands of distinct events keeps the first 64.
    if out.unsupported.len() < 64 || out.unsupported.contains_key(&source) {
        *out.unsupported.entry(source).or_default() += 1;
    }
}

/// Turn one recorded host invocation into listeners, if it registered any.
/// Whether a logged host call is one the log is *read back* for: an event
/// registration that [`listeners_from`], `StdHost::listener_registrations`
/// or a bus's `unregister` reads again after the call returned.
///
/// - Fabric `Event.register`/`addPhaseOrdering`;
/// - Forge 7 `<Event>.BUS.addListener`;
/// - an event bus's `addListener`/`register`.
///
/// Only these logged calls are roots of the heap collection (`heap.rs`):
/// every other call's values are history, and what the host keeps from them
/// lives in its own tables. A new reader of the log must be named here, or
/// the objects it reads back may be collected; `listeners_from` asserts it.
pub(crate) fn read_back_call(method: &MethodRef) -> bool {
    let (owner, name) = (method.owner.as_str(), method.name.as_str());
    (owner == FABRIC_EVENT && matches!(name, "register" | "addPhaseOrdering"))
        || (FORGE_BUSES.contains(&owner) && name == "addListener")
        || (crate::runtime::is_event_bus_owner(owner) && matches!(name, "addListener" | "register"))
}

fn listeners_from(
    invocation_index: usize,
    invocation: &HostInvocation,
    jar: &NativeJar,
    jvm: bool,
    fired_creative_tab: &std::collections::BTreeSet<usize>,
    out: &mut GameListeners,
) {
    // Every call read here keeps its values alive through the heap's roots.
    if !read_back_call(&invocation.method) {
        return;
    }
    let owner = invocation.method.owner.as_str();
    let name = invocation.method.name.as_str();
    let receiver = invocation.receiver.as_ref();
    // Fabric: `<Field>.addPhaseOrdering(first, second)`, kept for the order.
    if owner == FABRIC_EVENT && name == "addPhaseOrdering" {
        if let Some(row) = receiver.and_then(fabric_field)
            && let [first, second] = invocation.args.as_slice()
        {
            out.phase_orderings.push(PhaseOrdering {
                source: fabric_source(row),
                first: phase_id(first),
                second: phase_id(second),
            });
        }
        return;
    }
    // Fabric: `<Field>.register([phase,] listener)` on a named Event field.
    if owner == FABRIC_EVENT && name == "register" {
        let Some(event) = receiver else {
            return;
        };
        let Some(source) = crate::runtime::host_events::fabric_event_name(event) else {
            return;
        };
        // Creative-tab modify-output listeners stay counted in `unsupported` until
        // the game actually builds that tab (`NativeJar::creative_tab_contents`).
        if creative_tab_event_target(event).is_some() {
            // A throwing registration (`register(null)`, `register(null, l)`) registered nothing.
            let threw_null = invocation.args.is_empty()
                || matches!(invocation.args.last(), Some(Value::Ref(None)))
                || (invocation.args.len() >= 2
                    && matches!(invocation.args.first(), Some(Value::Ref(None))));
            if !threw_null && !fired_creative_tab.contains(&invocation_index) {
                count_unsupported(out, source);
            }
            return;
        }
        if let Some((owner, field)) = crate::runtime::host_events::fabric_field_of(event)
            && unfired_client_fabric_field(&owner, &field)
        {
            count_unsupported(out, source);
            return;
        }
        let Some(row) = fabric_field(event) else {
            count_unsupported(out, source);
            return;
        };
        let source = fabric_source(row);
        // `register(Identifier phase, listener)`: the phase is the first
        // argument; plain `register(listener)` is the default phase.
        let order = if invocation
            .method
            .descriptor
            .starts_with("(Lnet/minecraft/resources/Identifier;")
            && let Some(phase) = invocation.args.first()
        {
            ListenerOrder::Phase(phase_id(phase))
        } else {
            ListenerOrder::default_phase()
        };
        let callback = if let Some(indy) = indy_argument(&invocation.args) {
            match indy {
                Ok(marker) => ListenerCallback::Indy {
                    target: marker.target,
                    captures: marker.captures,
                },
                Err(_) => return count_unsupported(out, source),
            }
        } else if jvm
            && let Some(value) = invocation.args.last()
            && let Value::Host(handle) = value
            && handle.kind() == crate::runtime::HostKind::JarObject
            && let Some(class) = crate::runtime::jar_object::object_class(value)
        {
            // In a JVM the object is the mod's own: the interface method runs on it there.
            ListenerCallback::Object {
                receiver: value.clone(),
                method: MethodRef {
                    owner: class.to_owned(),
                    name: row.method.to_owned(),
                    descriptor: row.descriptor.to_owned(),
                },
            }
        } else if let Some((class, value)) = invocation.args.last().and_then(|v| jar_object(jar, v))
        {
            match resolve_method(jar, class, row.method, row.descriptor) {
                Some(method) => ListenerCallback::Object {
                    receiver: value.clone(),
                    method,
                },
                None => return count_unsupported(out, source),
            }
        } else {
            return count_unsupported(out, source);
        };
        let combine = match return_desc(row.descriptor) {
            "Z" => Combine::Allow,
            "V" => Combine::Void,
            _ => Combine::Interaction,
        };
        out.listeners.push(GameListener {
            event: row.event,
            loader: EventLoader::Fabric,
            source,
            callback,
            receives_cancelled: false,
            order,
            shape: Some(row.shape),
            combine,
            registered: invocation.args.last().cloned(),
            interface: Some((row.method, row.descriptor)),
        });
        return;
    }
    // Forge EventBus 7: `<Event>.BUS.addListener([priority,] [alwaysCancelling,] listener)`.
    if FORGE_BUSES.contains(&owner) && name == "addListener" {
        let Some(class) = receiver.and_then(crate::runtime::host_events::forge_bus_event) else {
            return;
        };
        push_bus_listener(
            &class,
            invocation,
            jar,
            out,
            false,
            bus_priority(&invocation.args),
        );
        return;
    }
    if !crate::runtime::is_event_bus_owner(owner) {
        return;
    }
    match name {
        // `addListener([priority, receiveCanceled,] [EventClass,] Consumer)`.
        "addListener" => {
            let class = invocation.args.iter().find_map(|value| {
                expect_ref(value)
                    .filter(|text| bus_event(text).is_some())
                    .cloned()
            });
            // The `boolean receiveCanceled` parameter, where the overload has one.
            let receives = crate::runtime::descriptor_arguments(&invocation.method.descriptor)
                .iter()
                .position(|argument| argument == "Z")
                .and_then(|at| invocation.args.get(at))
                == Some(&Value::Int(1));
            // Without a class argument the event is the `Consumer`'s one
            // parameter: the target's last (a bound receiver or captured
            // values come before it).
            let class = class.or_else(|| {
                let marker = indy_argument(&invocation.args)?.ok()?;
                let arguments = crate::runtime::descriptor_arguments(&marker.target.descriptor);
                let last = arguments.last()?;
                Some(last.strip_prefix('L')?.strip_suffix(';')?.to_owned())
            });
            match class {
                Some(class) => push_bus_listener(
                    &class,
                    invocation,
                    jar,
                    out,
                    receives,
                    bus_priority(&invocation.args),
                ),
                None => count_unsupported(out, "IEventBus.addListener".into()),
            }
        }
        // `register(Object)`: a class literal's static, or an object's
        // instance, `@SubscribeEvent` methods.
        "register" => {
            let Some(value) = invocation.args.first() else {
                return;
            };
            if let Some((class, object)) = jar_object(jar, value) {
                subscribe_methods(jar, class, Some(object), out);
            } else if let Some(class) = expect_ref(value).filter(|c| jar.classes.contains_key(c)) {
                subscribe_methods(jar, class, None, out);
            }
        }
        _ => {}
    }
}

/// A NeoForge/Forge listener on `class` whose callback is the registration's
/// lambda or method reference.
fn push_bus_listener(
    class: &str,
    invocation: &HostInvocation,
    jar: &NativeJar,
    out: &mut GameListeners,
    receives_cancelled: bool,
    priority: u8,
) {
    let Some((event, loader)) = bus_event(class) else {
        count_unsupported(out, class.to_owned());
        return;
    };
    let callback = match indy_argument(&invocation.args) {
        Some(Ok(marker)) => ListenerCallback::Indy {
            target: marker.target,
            captures: marker.captures,
        },
        _ => match invocation.args.last().and_then(|v| jar_object(jar, v)) {
            // A `Consumer` object of a jar class.
            Some((owner, value)) => {
                match resolve_method(jar, owner, "accept", "(Ljava/lang/Object;)V") {
                    Some(method) => ListenerCallback::Object {
                        receiver: value.clone(),
                        method,
                    },
                    None => return count_unsupported(out, class.to_owned()),
                }
            }
            None => return count_unsupported(out, class.to_owned()),
        },
    };
    out.listeners.push(GameListener {
        event,
        loader,
        source: class.to_owned(),
        callback,
        receives_cancelled,
        order: ListenerOrder::Priority(priority),
        shape: None,
        combine: Combine::Void,
        registered: None,
        interface: None,
    });
}

/// A NeoForge bus-8 listener (`neoforge_bus.rs`) as the listener the game fires.
fn push_neoforge_listener(listener: &crate::runtime::neoforge_bus::BusListener, out: &mut GameListeners) {
    let Some((event, loader)) = bus_event(&listener.class) else {
        return;
    };
    out.listeners.push(GameListener {
        event,
        loader,
        source: listener.class.clone(),
        callback: listener.callback.clone(),
        receives_cancelled: listener.receive_canceled,
        order: ListenerOrder::Priority(listener.priority),
        shape: None,
        combine: Combine::Void,
        registered: None,
        interface: None,
    });
}

/// The `@SubscribeEvent` methods of `class`: static ones without a receiver,
/// instance ones on `object`.
fn subscribe_methods(
    jar: &NativeJar,
    class: &str,
    object: Option<&Value>,
    out: &mut GameListeners,
) {
    let Some(file) = jar.classes.get(class) else {
        return;
    };
    for method in &file.methods {
        let Some(annotation) = method
            .annotations
            .iter()
            .find(|a| SUBSCRIBE_EVENT.contains(&a.descriptor.as_str()))
        else {
            continue;
        };
        // `register(Class)` takes the static methods, `register(object)` the
        // instance ones, as NeoForge's bus does.
        if method.is_static() == object.is_some() {
            continue;
        }
        let Some(event_class) = event_parameter(&method.descriptor, 0) else {
            continue;
        };
        let Some((event, loader)) = bus_event(&event_class) else {
            count_unsupported(out, event_class);
            continue;
        };
        let receives_cancelled = matches!(
            annotation.values.get("receiveCanceled"),
            Some(crate::runtime::AnnotationValue::Bool(true))
        );
        // `@SubscribeEvent(priority = EventPriority.HIGH)`.
        let priority = match annotation.values.get("priority") {
            Some(crate::runtime::AnnotationValue::String(text)) => order::priority_of(text).unwrap_or(2),
            _ => 2,
        };
        let target = MethodRef {
            owner: class.to_owned(),
            name: method.name.to_string(),
            descriptor: method.descriptor.to_string(),
        };
        out.listeners.push(GameListener {
            event,
            loader,
            source: event_class,
            callback: match object {
                Some(receiver) => ListenerCallback::Object {
                    receiver: receiver.clone(),
                    method: target,
                },
                None => ListenerCallback::Static { method: target },
            },
            receives_cancelled,
            order: ListenerOrder::Priority(priority),
            shape: None,
            combine: Combine::Void,
            registered: None,
            interface: None,
        });
    }
}

/// The `InteractionHand` argument a firing names, or a marker whose every read
/// is counted as an unknown host call when the hook does not say which hand acted.
fn hand_marker(off_hand: Option<bool>) -> Value {
    match off_hand {
        Some(off) => marker(format!(
            "enum/net/minecraft/world/InteractionHand/{}",
            if off { "OFF_HAND" } else { "MAIN_HAND" }
        )),
        None => marker("game/unknown/hand".into()),
    }
}

/// The `Direction` constant of a clicked face's normal, `UP` when the host gives none.
fn face_name(face: Option<[i32; 3]>) -> &'static str {
    match face {
        Some([0, -1, 0]) => "DOWN",
        Some([0, 0, -1]) => "NORTH",
        Some([0, 0, 1]) => "SOUTH",
        Some([-1, 0, 0]) => "WEST",
        Some([1, 0, 0]) => "EAST",
        _ => "UP",
    }
}

/// The Fabric argument list of `shape` for this firing.
fn fabric_arguments(shape: Shape, firing: &EventFiring) -> Result<Vec<Value>, NativeError> {
    let context = &firing.context;
    // An argument the host hook does not give still reaches the callback as a
    // marker whose every member refuses: the callback runs, and each call that
    // needs the argument is counted as an unknown host call instead of failing
    // the whole listener or inventing a value.
    let missing = |what: &str| marker(format!("game/unknown/{what}"));
    let server = || marker(SERVER.into());
    let level = || {
        context
            .level
            .as_deref()
            .map(level_marker)
            .unwrap_or_else(|| missing("level"))
    };
    let player = || {
        context.player.map_or_else(
            || missing("player"),
            |uuid| player_marker(&firing.facade, uuid),
        )
    };
    let subject = || context_subject(&firing.facade, context).unwrap_or_else(|| missing("entity"));
    // The entity a click or an attack is aimed at: `subject()` is the player when the firing
    // names one, which is the acting player, not the target.
    let target = || {
        context
            .entity
            .as_ref()
            .map(|entity| crate::runtime::game_object::entity_value(&firing.facade, entity.id))
            .unwrap_or_else(|| missing("entity"))
    };
    let damage = || {
        marker(format!(
            "game/damage/{}",
            context.damage.as_deref().unwrap_or("minecraft:generic")
        ))
    };
    let hand = || hand_marker(context.off_hand);
    let opaque = |what: &str| marker(format!("game/{what}/0"));
    // `block-pos/x,y,z`, the host's block position value (`getX`...).
    let pos = || {
        firing
            .dig_pos
            .as_ref()
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| missing("block position"))
    };
    let block_state = || {
        firing
            .break_state
            .as_ref()
            .map(|(_, _, state)| state.clone())
            .unwrap_or_else(|| missing("block state"))
    };
    let face = face_name(context.face);
    let direction = || marker(format!("enum/net/minecraft/core/Direction/{face}"));
    Ok(match shape {
        Shape::Server => vec![server()],
        Shape::Level => vec![level()],
        Shape::ServerLevel => vec![server(), level()],
        Shape::Join => {
            let connection = context.player.map_or_else(
                || missing("connection"),
                |uuid| crate::runtime::game_object::play_connection(&firing.facade, uuid),
            );
            let sender = context.player.map_or_else(
                || missing("packet sender"),
                |uuid| marker(format!("game/packet-sender/{uuid:032x}")),
            );
            vec![connection, sender, server()]
        }
        Shape::Disconnect => vec![
            context.player.map_or_else(
                || missing("connection"),
                |uuid| crate::runtime::game_object::play_connection(&firing.facade, uuid),
            ),
            server(),
        ],
        Shape::Player => vec![player()],
        Shape::EntityLevel => vec![subject(), level()],
        Shape::EntityDamageAmount => {
            vec![subject(), damage(), Value::Float(f64::from(context.amount))]
        }
        Shape::EntityDamage => vec![subject(), damage()],
        Shape::BlockBreak => {
            let block_entity = match context.block_entity {
                Some(true) => missing("block-entity"),
                Some(false) | None => Value::Ref(None),
            };
            vec![level(), player(), pos(), block_state(), block_entity]
        }
        Shape::UseBlock => {
            // The click's one hit, which [`GameListener::enter`] made for its first listener.
            let hit = firing
                .block_hit
                .clone()
                .unwrap_or_else(|| missing("block hit"));
            vec![player(), level(), hand(), hit]
        }
        // ServerPlayerGameModeMixin in fabric-events-interaction-v0 5.3.12 passes
        // InteractionHand.MAIN_HAND directly on START_DESTROY_BLOCK. This dig
        // action has no packet hand. UseBlock still takes the actual click hand.
        Shape::AttackBlock => vec![
            player(),
            level(),
            hand_marker(Some(false)),
            pos(),
            direction(),
        ],
        Shape::AfterDamage => vec![
            subject(),
            damage(),
            // Fabric's `(LivingEntity, DamageSource, float baseDamageTaken, float damageTaken,
            // boolean blocked)`: two distinct amounts, or a counted marker for the base one.
            context.base_amount.map_or_else(
                || missing("base damage"),
                |amount| Value::Float(f64::from(amount)),
            ),
            Value::Float(f64::from(context.amount)),
            Value::Int(i32::from(context.flag)),
        ],
        // `COPY_FROM(oldPlayer, newPlayer, alive)`: the old player is the clone's original. Without
        // one (`AFTER_RESPAWN`, whose hook names no old player) it is the player's previous life,
        // the object the respawn replaced (#156 P16b), when the façade counts the respawn; else
        // the one value both have always been.
        Shape::PlayerPair => {
            let player = player();
            let previous = context
                .player
                .and_then(|uuid| crate::runtime::game_object::previous_player_value(&firing.facade, uuid));
            let old = match (&context.original, previous) {
                (Some(original), _) => clone_original(&firing.facade, original),
                (None, Some(previous)) => previous,
                (None, None) => player.clone(),
            };
            vec![old, player, Value::Int(i32::from(context.flag))]
        }
        Shape::ChangeLevel => vec![
            player(),
            context
                .origin
                .as_deref()
                .map(level_marker)
                .unwrap_or_else(|| missing("origin level")),
            level(),
        ],
        Shape::UseItem => vec![player(), level(), hand()],
        // PlayerMixin in fabric-events-interaction-v0 5.3.12 runs at Player.attack's head for a
        // ServerPlayer and passes InteractionHand.MAIN_HAND and a null hit (offsets 26-36).
        // UseEntity shares this shape and keeps its packet's hand.
        Shape::AttackEntity if firing.event == GameEvent::AttackEntity => vec![
            player(),
            level(),
            hand_marker(Some(false)),
            target(),
            Value::Ref(None),
        ],
        Shape::AttackEntity => vec![player(), level(), hand(), target(), opaque("entity-hit")],
        Shape::Commands => {
            let selection = if firing.facade.dedicated {
                "DEDICATED"
            } else {
                "INTEGRATED"
            };
            vec![
                crate::runtime::host_brigadier::dispatcher(),
                crate::runtime::host_brigadier::build_context(),
                marker(format!(
                    "enum/net/minecraft/commands/Commands$CommandSelection/{selection}"
                )),
            ]
        }
        Shape::ClientCommands => vec![
            crate::runtime::host_brigadier::client_dispatcher(),
            crate::runtime::host_brigadier::client_build_context(),
        ],
        Shape::Minecraft => vec![crate::runtime::game_object::client_value(
            crate::runtime::client_surface::MINECRAFT.into(),
        )],
        Shape::ClientLevel => vec![crate::runtime::game_object::client_value(
            crate::runtime::client_surface::LEVEL.into(),
        )],
        Shape::ClientJoin => vec![
            crate::runtime::game_object::client_value(crate::runtime::client_surface::CONNECTION.into()),
            crate::runtime::game_object::client_value(crate::runtime::client_surface::PACKET_SENDER.into()),
            crate::runtime::game_object::client_value(crate::runtime::client_surface::MINECRAFT.into()),
        ],
        Shape::ClientDisconnect => vec![
            crate::runtime::game_object::client_value(crate::runtime::client_surface::CONNECTION.into()),
            crate::runtime::game_object::client_value(crate::runtime::client_surface::MINECRAFT.into()),
        ],
        Shape::ClientTooltip => crate::runtime::client_surface::tooltip_arguments(),
    })
}

impl NativeJar {
    /// Follow a method reference to a functional interface's own method on a
    /// captured lambda (`handler::accept`, the shape Architectury-style event
    /// wrappers register) to the jar method that lambda names. Bounded: eight
    /// links, and only while the target is not a class of this jar.
    fn unwrap_indy(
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

    /// Run one listener this jar registered for `firing`, through `host` (the
    /// host its entrypoints ran on, so its statics are the jar's).
    ///
    /// `firing` carries the cancellation and result from earlier listeners and
    /// receives this one's. The host's call log is rolled back afterwards. An
    /// error (a façade call the surface does not model, the budget running
    /// out, a bytecode the interpreter refuses) is returned for the caller to
    /// disable the listener; what the callback wrote to its statics before
    /// failing is kept, as a JVM would keep it.
    pub fn run_game_listener(
        &self,
        listener: &GameListener,
        firing: &mut EventFiring,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<ListenerRun, NativeError> {
        let Some(mut call) = listener.enter(firing, host)? else {
            return Ok(ListenerRun::default());
        };
        let arguments = std::mem::take(&mut call.arguments);
        let result = self.invoke_listener_callback(&listener.callback, arguments, host, budget);
        listener.leave(call, firing, host);
        let (target, result) = result?;
        Ok(listener.decide(&target, &result, firing, host))
    }
    /// Run one listener callback with the event's arguments: a lambda's
    /// captures (its bound receiver first) go before them, an object's
    /// method gets its receiver. Returns the jar method that ran and its
    /// value. The caller owns the host's firing state and call-log rollback.
    pub(crate) fn invoke_listener_callback(
        &self,
        callback: &ListenerCallback,
        event_args: Vec<Value>,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<(MethodRef, Value), NativeError> {
        let (target, receiver, args) = match callback {
            ListenerCallback::Indy { target, captures } => {
                let (target, captures) = self.unwrap_indy(target.clone(), captures.clone());
                let is_static = self
                    .classes
                    .get(&target.owner)
                    .and_then(|class| class.method(&target.name, &target.descriptor))
                    .map(|method| method.is_static())
                    .ok_or_else(|| {
                        NativeError::MissingMethod(format!(
                            "{}#{}{}",
                            target.owner, target.name, target.descriptor
                        ))
                    })?;
                let mut captures = captures;
                let receiver = if is_static {
                    None
                } else if captures.is_empty() {
                    return Err(NativeError::Metadata(
                        "instance listener has no captured receiver".into(),
                    ));
                } else {
                    Some(captures.remove(0))
                };
                captures.extend(event_args);
                (target, receiver, captures)
            }
            ListenerCallback::Object { receiver, method } => {
                (method.clone(), Some(receiver.clone()), event_args)
            }
            ListenerCallback::Static { method } => (method.clone(), None, event_args),
        };
        let target = &target;
        let expected = arg_count(&target.descriptor);
        if args.len() != expected {
            return Err(NativeError::Metadata(format!(
                "listener {}#{}{} takes {expected} arguments, the event passes {}",
                target.owner,
                target.name,
                target.descriptor,
                args.len()
            )));
        }
        let value = self.invoke_persistent(target, receiver, &args, host, budget)?;
        Ok((target.clone(), value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A listener's server, level and player markers answer the server-wide
    /// members from the firing's facts, and refuse them outside a firing.
    #[test]
    fn listener_markers_answer_server_wide_members_from_the_facts() {
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let alex = 0x0123_4567_89ab_cdef_0011_2233_4455_6677_u128;
        let facade = EventFacade {
            players: vec![FacadePlayer {
                uuid: alex,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session: 0,
                life: 0,
            }],
            server: Arc::new(ServerFacts {
                world_dir: Some("/horizon/game/world".into()),
                game_rules: [("keep_inventory".to_owned(), GameRuleValue::Bool(false))].into(),
                client_channels: [(alex, ["demo:sync".to_owned()].into())].into(),
                ..ServerFacts::default()
            }),
            ..EventFacade::default()
        };
        let mut host = StdHost::new();
        let root = host
            .game_event_static(&call(
                "net/minecraft/world/level/storage/LevelResource",
                "ROOT",
                "Lnet/minecraft/world/level/storage/LevelResource;",
            ))
            .unwrap();
        let world_path = call(
            "net/minecraft/server/MinecraftServer",
            "getWorldPath",
            "(Lnet/minecraft/world/level/storage/LevelResource;)Ljava/nio/file/Path;",
        );
        let server = marker(SERVER.into());
        // No firing: no facts to answer from.
        assert!(matches!(
            host.game_event_call(&world_path, &server, std::slice::from_ref(&root)),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::ServerStarted,
            Arc::new(facade),
            EventContext::default(),
        )));
        assert_eq!(
            host.game_event_call(&world_path, &server, std::slice::from_ref(&root))
                .unwrap()
                .unwrap(),
            crate::runtime::path_value("/horizon/game/world/.")
        );
        let rules = host
            .game_event_call(
                &call(
                    "net/minecraft/server/level/ServerLevel",
                    "getGameRules",
                    "()Lnet/minecraft/world/level/gamerules/GameRules;",
                ),
                &level_marker("minecraft:overworld"),
                &[],
            )
            .unwrap()
            .unwrap();
        let keep = host
            .game_event_static(&call(
                "net/minecraft/world/level/gamerules/GameRules",
                "KEEP_INVENTORY",
                "Lnet/minecraft/world/level/gamerules/GameRule;",
            ))
            .unwrap();
        let get = call(
            "net/minecraft/world/level/gamerules/GameRules",
            "get",
            "(Lnet/minecraft/world/level/gamerules/GameRule;)Ljava/lang/Object;",
        );
        assert_eq!(
            host.game_event_call(&get, &rules, &[keep])
                .unwrap()
                .unwrap(),
            Value::Boxed(crate::runtime::Boxed::Boolean(false))
        );
        // `registryAccess` with no registries listed refuses by name.
        assert!(matches!(
            host.game_event_call(
                &call(
                    "net/minecraft/server/level/ServerPlayer",
                    "registryAccess",
                    "()Lnet/minecraft/core/RegistryAccess;",
                ),
                &player_marker(&EventFacade::default(), alex),
                &[],
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        let can_send = call(
            "net/fabricmc/fabric/api/networking/v1/ServerPlayNetworking",
            "canSend",
            "(Lnet/minecraft/server/level/ServerPlayer;Lnet/minecraft/resources/Identifier;)Z",
        );
        let ask = |host: &mut StdHost, channel: &str| {
            host.game_event_invoke(
                &can_send,
                &[
                    player_marker(&EventFacade::default(), alex),
                    crate::runtime::host_ids::identifier_of_text(channel),
                ],
            )
            .unwrap()
            .unwrap()
        };
        assert_eq!(ask(&mut host, "demo:sync"), Value::Int(1));
        assert_eq!(ask(&mut host, "demo:other"), Value::Int(0));
    }

    /// One click is one `BlockHitResult` for every `UseBlockCallback` listener, whose
    /// `getBlockPos()` is one `BlockPos` however often it is read. The next click on the same
    /// face makes another of each, equal in value and never the same object.
    #[test]
    fn a_click_hands_every_listener_one_hit_and_the_next_click_another() {
        let fired = |context: EventContext| {
            EventFiring::new(
                GameEvent::UseBlock,
                Arc::new(EventFacade::default()),
                context,
            )
        };
        let click = || {
            fired(EventContext {
                player: Some(7),
                level: Some("minecraft:overworld".into()),
                pos: Some([200, 68, 522]),
                face: Some([-1, 0, 0]),
                off_hand: Some(false),
                ..EventContext::default()
            })
        };
        let hit_of = |firing: &mut EventFiring| {
            firing.allocate_block_hit();
            let args = fabric_arguments(Shape::UseBlock, firing).unwrap();
            let Value::Host(hit) = args[3].clone() else {
                panic!("{args:?}");
            };
            hit
        };
        let mut host = StdHost::new();
        let mut read = |hit: &HostRef, name: &str, returns: &str| {
            host.game_event_call(
                &MethodRef {
                    owner: "net/minecraft/world/phys/BlockHitResult".into(),
                    name: name.into(),
                    descriptor: format!("(){returns}"),
                },
                &Value::Host(hit.clone()),
                &[],
            )
            .unwrap()
        };
        let mut pos_of = |hit: &HostRef| {
            let Value::Host(pos) =
                read(hit, "getBlockPos", "Lnet/minecraft/core/BlockPos;").unwrap()
            else {
                panic!("no position");
            };
            pos
        };

        let mut first = click();
        let (one, two) = (hit_of(&mut first), hit_of(&mut first));
        assert_eq!(one.key(), "game/block-hit/200,68,522/WEST");
        assert_eq!(one.same_object(&two), Some(true));
        let pos = pos_of(&one);
        assert_eq!(pos.key(), "block-pos/200,68,522");
        assert_eq!(pos.same_object(&pos_of(&two)), Some(true));

        let next = hit_of(&mut click());
        assert_eq!(one, next);
        assert_eq!(one.same_object(&next), Some(false));
        assert_eq!(pos, pos_of(&next));
        assert_eq!(pos.same_object(&pos_of(&next)), Some(false));

        // An equal value of another producer proves nothing, and a hit decoded from text
        // answers its position without the click's identity.
        let plain = HostRef::new(crate::runtime::HostKind::GameTransient, one.key());
        assert_eq!(one.same_object(&plain), None);
        assert_eq!(pos, pos_of(&plain));
        assert_eq!(pos.same_object(&pos_of(&plain)), None);

        // The firing has no click point: refused, never a face's centre.
        assert!(matches!(
            host.game_event_call(
                &MethodRef {
                    owner: "net/minecraft/world/phys/HitResult".into(),
                    name: "getLocation".into(),
                    descriptor: "()Lnet/minecraft/world/phys/Vec3;".into(),
                },
                &Value::Host(one),
                &[],
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        // A firing that names no block still hands the counted marker.
        let mut unnamed = fired(EventContext::default());
        unnamed.allocate_block_hit();
        assert_eq!(
            fabric_arguments(Shape::UseBlock, &unnamed).unwrap()[3],
            marker("game/unknown/block hit".into())
        );
    }

    #[test]
    fn a_dig_or_break_hands_every_listener_one_position() {
        for (event, at) in [
            (GameEvent::AttackBlock, 3),
            (GameEvent::BlockBreakBefore, 2),
            (GameEvent::BlockBreakAfter, 2),
            (GameEvent::BlockBreakCanceled, 2),
        ] {
            let listener = GameListener::fabric_in_jvm(event, Value::Int(0)).unwrap();
            let context = EventContext {
                player: Some(7),
                level: Some("minecraft:overworld".into()),
                pos: Some([154, 200, 172]),
                ..EventContext::default()
            };
            let fired = |context: EventContext| EventFiring::new(event, Arc::default(), context);
            let read = |firing: &mut EventFiring, host: &mut StdHost| {
                let call = listener.enter(firing, host).unwrap().unwrap();
                let pos = call.arguments[at].clone();
                listener.leave(call, firing, host);
                match pos {
                    Value::Host(pos) => pos,
                    other => panic!("{event:?}: {other:?}"),
                }
            };
            let (mut one, mut two) = (StdHost::new(), StdHost::new());
            let mut firing = fired(context.clone());
            let first = read(&mut firing, &mut one);
            assert_eq!(first.key(), "block-pos/154,200,172");
            for host in [&mut one, &mut two] {
                let next = read(&mut firing, host);
                assert_eq!(first.same_object(&next), Some(true), "{event:?}");
            }

            // The hook made no claim: neither the same object nor another one.
            let later = read(&mut fired(context.clone()), &mut one);
            assert_eq!(first, later);
            assert_eq!(first.same_object(&later), None, "{event:?}");
            assert_eq!(later.same_object(&first), None, "{event:?}");

            // The host changed the firing's position between calls.
            firing.context.pos = Some([155, 200, 172]);
            assert_eq!(read(&mut firing, &mut one).key(), "block-pos/155,200,172");
            firing.context.pos = None;
            assert_eq!(
                Value::Host(read(&mut firing, &mut one)),
                marker("game/unknown/block position".into())
            );
        }
    }

    /// A break that ends an earlier dig has its own position, which its `BEFORE` and `CANCELED`
    /// share. A break the hook could not place stays unknown against every one of them.
    #[test]
    fn a_finished_digs_position_is_not_its_attacks() {
        let at = [154, 200, 172];
        let read = |event, index: usize, dig_stop: Option<HostRef>, pos| {
            let listener = GameListener::fabric_in_jvm(event, Value::Int(0)).unwrap();
            let context = EventContext {
                pos: Some(pos),
                dig_stop,
                ..EventContext::default()
            };
            let mut firing = EventFiring::new(event, Arc::default(), context);
            let mut host = StdHost::new();
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            let arg = call.arguments[index].clone();
            listener.leave(call, &mut firing, &mut host);
            let Value::Host(arg) = arg else {
                panic!("{arg:?}")
            };
            arg
        };
        let before = GameEvent::BlockBreakBefore;
        let attack = read(GameEvent::AttackBlock, 3, None, at);
        let stop = HostRef::dig_stop_pos(at);
        let first = read(before, 2, Some(stop.clone()), at);
        let canceled = read(GameEvent::BlockBreakCanceled, 2, Some(stop.clone()), at);
        let second = read(before, 2, Some(HostRef::dig_stop_pos(at)), at);
        let unplaced = read(before, 2, None, at);
        let plain = HostRef::new(crate::runtime::HostKind::GameValue, attack.key());
        for equal in [&first, &second, &unplaced, &plain] {
            assert_eq!(*equal, attack);
        }
        let both = |a: &HostRef, b: &HostRef| {
            assert_eq!(a.same_object(b), b.same_object(a));
            a.same_object(b)
        };
        assert_eq!(both(&first, &canceled), Some(true));
        assert_eq!(both(&first, &attack), Some(false));
        assert_eq!(both(&first, &second), Some(false));
        for unknown in [&unplaced, &plain] {
            assert_eq!(both(unknown, &attack), None);
            assert_eq!(both(unknown, &first), None);
        }
        // Two attacks are no part of this proof.
        let again = read(GameEvent::AttackBlock, 3, None, at);
        assert_eq!(both(&attack, &again), None);
        // An attack never takes a break's position, nor does a break at another block.
        assert!(!read(GameEvent::AttackBlock, 3, Some(stop.clone()), at).is_dig_stop());
        let moved = read(before, 2, Some(stop), [155, 200, 172]);
        assert_eq!(moved.key(), "block-pos/155,200,172");
        assert!(!moved.is_dig_stop());
    }

    #[test]
    fn only_a_whole_state_break_is_recognized_again() {
        let read = |firing: &mut EventFiring| {
            let listener = GameListener::fabric_in_jvm(firing.event, Value::Int(0)).unwrap();
            let mut host = StdHost::new();
            let call = listener.enter(firing, &mut host).unwrap().unwrap();
            let arg = call.arguments[3].clone();
            listener.leave(call, firing, &mut host);
            let Value::Host(state) = arg else {
                panic!("{arg:?}")
            };
            state
        };
        let make = |event, id: &str, text: &str| {
            EventFiring::new(
                event,
                Default::default(),
                EventContext {
                    pos: Some([155, 200, 172]),
                    block: Some(id.to_owned()),
                    break_snapshot: ClickedState::parse(text),
                    ..Default::default()
                },
            )
        };
        let iron = "minecraft:iron_block";
        let before = GameEvent::BlockBreakBefore;
        let mut firing = make(before, iron, iron);
        let a = read(&mut firing);
        assert_eq!(a.key(), "game/default-block-state/minecraft:iron_block");
        let mut later = make(GameEvent::BlockBreakCanceled, iron, iron);
        later.context.pos = Some([150, 200, 164]);
        assert_eq!(a.same_object(&read(&mut later)), Some(true));
        firing.context.break_snapshot = None;
        let missing = read(&mut firing);
        assert_eq!(missing.same_object(&a), None);
        assert_eq!(missing.same_object(&read(&mut firing)), Some(true));
        firing.context.break_snapshot = ClickedState::parse(iron);
        assert_eq!(a.same_object(&read(&mut firing)), Some(true));
        for (event, id, state) in [
            (before, iron, "minecraft:iron_block[bad]"),
            (before, iron, "minecraft:gold_block"),
            // A log has an axis, so without one this is no whole state, and not the default.
            (before, "minecraft:oak_log", "minecraft:oak_log"),
            (before, "minecraft:oak_log", "minecraft:oak_log[axis=w]"),
            (before, "minecraft:oak_log", "minecraft:oak_log[facing=up]"),
            (
                before,
                "minecraft:oak_log",
                "minecraft:oak_log[axis=y,lit=true]",
            ),
            (before, "minecraft:oak_log", "minecraft:birch_log[axis=y]"),
            // The table has no proof of which properties stairs have.
            (
                before,
                "minecraft:oak_stairs",
                "minecraft:oak_stairs[facing=north,half=top,shape=straight,waterlogged=false]",
            ),
            (before, "example:log", "example:log[axis=y]"),
            (
                GameEvent::BlockBreakAfter,
                "minecraft:oak_log",
                "minecraft:oak_log[axis=y]",
            ),
            (before, "example:rock", "example:rock"),
            (GameEvent::BlockBreakAfter, iron, iron),
        ] {
            let mut event1 = make(event, id, state);
            let first = read(&mut event1);
            assert_eq!(first.key(), format!("game/block-state/{id}"));
            assert_eq!(first.same_object(&read(&mut event1)), Some(true));
            assert_eq!(first.same_object(&read(&mut make(event, id, state))), None);
        }
    }

    /// Every log of a tree is broken in one state, and a listener may still hold the last one.
    #[test]
    fn a_whole_vanilla_state_is_one_object_across_breaks() {
        let make = |event, text: &str| {
            let state = ClickedState::parse(text).unwrap();
            EventFiring::new(
                event,
                Default::default(),
                EventContext {
                    pos: Some([156, 71, 155]),
                    block: Some(state.block.clone()),
                    break_snapshot: Some(state),
                    ..Default::default()
                },
            )
        };
        let read = |firing: &mut EventFiring| {
            let listener = GameListener::fabric_in_jvm(firing.event, Value::Int(0)).unwrap();
            let mut host = StdHost::new();
            let call = listener.enter(firing, &mut host).unwrap().unwrap();
            let arg = call.arguments[3].clone();
            listener.leave(call, firing, &mut host);
            let Value::Host(state) = arg else {
                panic!("{arg:?}")
            };
            state
        };
        let before = GameEvent::BlockBreakBefore;
        for text in [
            "minecraft:birch_log[axis=y]",
            "minecraft:grass_block[snowy=false]",
            "minecraft:snow[layers=8]",
        ] {
            let first = read(&mut make(before, text));
            assert_eq!(first.key(), format!("game/block-state/{text}"));
            for event in [before, GameEvent::BlockBreakCanceled] {
                let next = read(&mut make(event, text));
                assert_eq!(first.same_object(&next), Some(true), "{text}");
            }
        }
        let mut firing = make(before, "minecraft:birch_log[axis=y]");
        let upright = read(&mut firing);
        // The listeners of one firing follow its state, not only its block.
        firing.context.break_snapshot = ClickedState::parse("minecraft:birch_log[axis=x]");
        let lying = read(&mut firing);
        assert_eq!(lying.key(), "game/block-state/minecraft:birch_log[axis=x]");
        assert_eq!(upright.same_object(&lying), Some(false));
        // Which state the id alone or the default names stays unknown.
        firing.context.break_snapshot = None;
        let bare = read(&mut firing);
        assert_eq!(bare.key(), "game/block-state/minecraft:birch_log");
        assert_eq!(upright.same_object(&bare), None);
        let Value::Host(default) = marker("game/default-block-state/minecraft:birch_log".into())
        else {
            unreachable!()
        };
        assert_eq!(upright.same_object(&default), None);
    }

    #[test]
    fn a_break_keeps_its_own_block_state_argument() {
        for event in [
            GameEvent::BlockBreakBefore,
            GameEvent::BlockBreakAfter,
            GameEvent::BlockBreakCanceled,
        ] {
            let context = EventContext {
                block: Some("minecraft:iron_block".into()),
                pos: Some([153, 200, 172]),
                ..Default::default()
            };
            let mut firing = EventFiring::new(event, Default::default(), context.clone());
            let read = |firing: &mut EventFiring, host: &mut StdHost| {
                let listener = GameListener::fabric_in_jvm(event, Value::Int(0)).unwrap();
                let call = listener.enter(firing, host).unwrap().unwrap();
                let val = call.arguments[3].clone();
                listener.leave(call, firing, host);
                let Value::Host(state) = val else {
                    panic!("{val:?}")
                };
                state
            };
            let mut host = StdHost::new();
            let first = read(&mut firing, &mut host);
            assert_eq!(first.key(), "game/block-state/minecraft:iron_block");
            let second = read(&mut firing, &mut StdHost::new());
            assert_eq!(first.same_object(&second), Some(true));
            let next = read(
                &mut EventFiring::new(event, Default::default(), context),
                &mut host,
            );
            assert_eq!(first.same_object(&next), None);
            firing.context.pos = Some([151, 200, 168]);
            assert_eq!(first.same_object(&read(&mut firing, &mut host)), None);
            firing.context.block = Some("minecraft:stone".into());
            assert_eq!(
                read(&mut firing, &mut host).key(),
                "game/block-state/minecraft:stone"
            );
            firing.context.block = None;
            assert_eq!(
                Value::Host(read(&mut firing, &mut host)),
                marker("game/unknown/block state".into())
            );
            firing.context.block = Some("minecraft:iron_block".into());
            assert_eq!(first.same_object(&read(&mut firing, &mut host)), None);
        }
    }

    const GET_STATE: &str =
        "(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/state/BlockState;";

    fn level_call(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: "net/minecraft/world/level/Level".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A main-hand click on 1,64,2 of the overworld, whose block the game read as `clicked`.
    fn click_on(clicked: Option<&str>) -> EventFiring {
        EventFiring::new(
            GameEvent::UseBlock,
            Arc::new(EventFacade::default()),
            EventContext {
                player: Some(7),
                level: Some("minecraft:overworld".into()),
                pos: Some([1, 64, 2]),
                clicked: clicked.map(|text| ClickedState::parse(text).unwrap()),
                ..EventContext::default()
            },
        )
    }

    /// `level.getBlockState(pos)` in the running firing: the state's key, or `None` when refused.
    fn state_at(host: &mut StdHost, level: &str, pos: &str) -> Option<String> {
        let answer = host
            .game_event_call(
                &level_call("getBlockState", GET_STATE),
                &level_marker(level),
                &[marker(pos.into())],
            )
            .unwrap();
        match answer {
            Ok(state) => Some(crate::runtime::game_object::text(&state).unwrap().clone()),
            Err(NativeError::UnknownHostCall(_)) => None,
            Err(error) => panic!("{error:?}"),
        }
    }

    #[test]
    fn a_clicked_state_is_read_whole_or_not_at_all() {
        let log = ClickedState::parse("minecraft:oak_log[axis=y]").unwrap();
        assert_eq!(log.block, "minecraft:oak_log");
        assert_eq!(log.properties, [("axis".into(), "y".into())].into());
        let stone = ClickedState::parse("minecraft:stone").unwrap();
        assert!(stone.properties.is_empty());
        for text in [
            "",
            "stone",
            "minecraft:",
            "minecraft:oak_log[axis=y",
            "minecraft:oak_log[]",
            "minecraft:oak_log[axis]",
            "minecraft:oak_log[axis=]",
            "minecraft:oak_log[axis=y,axis=x]",
            "minecraft:oak_log[axis=y]]",
            "minecraft:chest[facing=north]{Items:[]}",
        ] {
            assert_eq!(ClickedState::parse(text), None, "{text}");
        }
    }

    /// The clicked block's live state, and its block, answer in the clicked level at the clicked
    /// position. Any other read of a block stays refused.
    #[test]
    fn a_click_answers_the_clicked_blocks_state_and_no_other() {
        let (here, at) = ("minecraft:overworld", "block-pos/1,64,2");
        let get_block = MethodRef {
            owner: "net/minecraft/world/level/block/state/BlockState".into(),
            name: "getBlock".into(),
            descriptor: "()Lnet/minecraft/world/level/block/Block;".into(),
        };
        for (clicked, key, block) in [
            // One state: the block's default, the very object `defaultBlockState()` answers.
            (
                "minecraft:stone",
                "game/default-block-state/minecraft:stone",
                "minecraft:stone",
            ),
            (
                "minecraft:snow[layers=3]",
                "game/block-state/minecraft:snow[layers=3]",
                "minecraft:snow",
            ),
        ] {
            let mut host = StdHost::with_counted_history();
            host.game_event = Some(Box::new(click_on(Some(clicked))));
            assert_eq!(state_at(&mut host, here, at).as_deref(), Some(key));
            let state = marker(key.into());
            // Two reads of one state are one object.
            let (Value::Host(one), Value::Host(two)) = (&state, marker(key.into())) else {
                panic!("{state:?}")
            };
            assert_eq!(one.same_object(&two), Some(true));
            let answer = host.game_event_call(&get_block, &state, &[]);
            assert_eq!(answer.unwrap().unwrap(), block_marker(block));
            assert_eq!(host.unknown_host_call_count(), 0);

            assert_eq!(state_at(&mut host, here, "block-pos/1,63,2"), None);
            assert_eq!(state_at(&mut host, "minecraft:the_nether", at), None);
            // Neither refusal, both reads, spoils the clicked block's own.
            assert_eq!(state_at(&mut host, here, at).as_deref(), Some(key));
        }
        let mut host = StdHost::new();
        // No firing, a click whose block the game could not read, and another event.
        assert_eq!(state_at(&mut host, here, at), None);
        host.game_event = Some(Box::new(click_on(None)));
        assert_eq!(state_at(&mut host, here, at), None);
        let mut other = click_on(Some("minecraft:stone"));
        other.event = GameEvent::AttackBlock;
        host.game_event = Some(Box::new(other));
        assert_eq!(state_at(&mut host, here, at), None);
        // A block no jar of this pack registered.
        host.game_event = Some(Box::new(click_on(Some("demo:unseen"))));
        assert_eq!(state_at(&mut host, here, at), None);
    }

    /// A write the host has no answer for leaves the live block as it was, so the listener that
    /// made it reads no state after it. The next listener of the click does.
    #[test]
    fn an_unanswered_world_write_ends_that_listeners_reads() {
        let (here, at) = ("minecraft:overworld", "block-pos/1,64,2");
        let stone = "game/default-block-state/minecraft:stone";
        let listener = GameListener::fabric_in_jvm(GameEvent::UseBlock, marker(SERVER.into()));
        let listener = listener.unwrap();
        let mut firing = click_on(Some("minecraft:stone"));
        let mut host = StdHost::with_counted_history();

        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        // Unanswered, but nothing a world write could hide behind.
        let name = MethodRef {
            owner: "net/minecraft/world/entity/player/Player".into(),
            name: "isSecondaryUseActive".into(),
            descriptor: "()Z".into(),
        };
        host.note_unanswered_world_call(
            &name,
            Some(&player_marker(&EventFacade::default(), 7)),
            &[],
        );
        assert_eq!(state_at(&mut host, here, at).as_deref(), Some(stone));
        let write = host.game_event_call(
            &level_call(
                "setBlockAndUpdate",
                "(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;)Z",
            ),
            &level_marker(here),
            &[
                marker(at.into()),
                marker("game/default-block-state/minecraft:air".into()),
            ],
        );
        assert!(matches!(write, Some(Err(NativeError::UnknownHostCall(_)))));
        assert_eq!(state_at(&mut host, here, at), None);
        listener.leave(call, &mut firing, &mut host);

        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        assert_eq!(state_at(&mut host, here, at).as_deref(), Some(stone));
        // A static helper the bridge counted, handed the level.
        let helper = MethodRef {
            owner: "net/minecraft/world/level/block/Block".into(),
            name: "updateOrDestroy".into(),
            descriptor: "()V".into(),
        };
        host.note_unanswered_world_call(&helper, None, &[level_marker(here)]);
        assert_eq!(state_at(&mut host, here, at), None);
        listener.leave(call, &mut firing, &mut host);

        // By the declared types alone: the values are the mod's own objects.
        let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        for (r, ends) in [
            (
                member(
                    "net/minecraft/world/item/ItemStack",
                    "useOn",
                    "(Lnet/minecraft/world/item/context/UseOnContext;)Lnet/minecraft/world/InteractionResult;",
                ),
                true,
            ),
            (
                member("demo/Helper", "clear", "(I[Lnet/minecraft/core/BlockPos;)V"),
                true,
            ),
            (
                member(
                    "net/minecraft/world/level/chunk/LevelChunkSection",
                    "setBlockState",
                    "(IIILnet/minecraft/world/level/block/state/BlockState;)Lnet/minecraft/world/level/block/state/BlockState;",
                ),
                true,
            ),
            (
                member(
                    "net/minecraft/world/phys/BlockHitResult",
                    "getLocation",
                    "()Lnet/minecraft/world/phys/Vec3;",
                ),
                false,
            ),
            (
                member(
                    "net/minecraft/world/entity/LivingEntity",
                    "getAttributeValue",
                    "(Lnet/minecraft/core/Holder;)D",
                ),
                false,
            ),
        ] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            host.note_unanswered_world_call(&r, None, &[]);
            assert_eq!(state_at(&mut host, here, at).is_none(), ends, "{r:?}");
            listener.leave(call, &mut firing, &mut host);
        }
        let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
        host.note_refused_call();
        assert_eq!(state_at(&mut host, here, at), None);
        listener.leave(call, &mut firing, &mut host);
        assert!(!host.holds_clicked_state());
    }

    #[test]
    fn after_damage_arguments_are_the_base_amount_the_taken_amount_and_blocking() {
        // Fabric's afterDamage(LivingEntity, DamageSource, float baseDamageTaken,
        // float damageTaken, boolean blocked): javap of LivingEntityMixin passes the
        // `originalDamage` local, then `hurtServer`'s `amount`, then `blocked`. Two
        // distinct amounts; the base one must never be a copy of the taken one.
        let firing = EventFiring::new(
            GameEvent::LivingAfterDamage,
            Arc::new(EventFacade::default()),
            EventContext {
                amount: 3.5,
                base_amount: Some(10.0),
                flag: true,
                ..EventContext::default()
            },
        );
        let args = fabric_arguments(Shape::AfterDamage, &firing).unwrap();
        assert_eq!(args[2], Value::Float(10.0));
        assert_eq!(args[3], Value::Float(3.5));
        assert_eq!(args[4], Value::Int(1));
        // A host that does not name the base amount hands the listener a marker whose
        // reads are counted, not the taken amount again.
        let firing = EventFiring::new(
            GameEvent::LivingAfterDamage,
            Arc::new(EventFacade::default()),
            EventContext {
                amount: 3.5,
                ..EventContext::default()
            },
        );
        let args = fabric_arguments(Shape::AfterDamage, &firing).unwrap();
        assert_eq!(args[2], marker("game/unknown/base damage".into()));
        assert_eq!(args[3], Value::Float(3.5));
    }

    #[test]
    fn a_server_player_limit_the_facade_does_not_know_refuses() {
        let call = MethodRef {
            owner: "net/minecraft/server/MinecraftServer".into(),
            name: "getMaxPlayers".into(),
            descriptor: "()I".into(),
        };
        let server = marker(SERVER.into());
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::ServerStarted,
            Arc::new(EventFacade {
                max_players: Some(20),
                ..EventFacade::default()
            }),
            EventContext::default(),
        )));
        assert_eq!(
            host.game_event_call(&call, &server, &[]).unwrap().unwrap(),
            Value::Int(20)
        );
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::ServerStarted,
            Arc::new(EventFacade::default()),
            EventContext::default(),
        )));
        assert!(matches!(
            host.game_event_call(&call, &server, &[]),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
    }

    #[test]
    fn uuid_text_is_the_canonical_java_form() {
        // java.util.UUID(0x0123456789abcdef, 0xfedcba9876543210).toString()
        assert_eq!(
            uuid_text(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210),
            "01234567-89ab-cdef-fedc-ba9876543210"
        );
    }

    #[test]
    fn bus_events_name_both_loaders() {
        assert_eq!(
            bus_event("net/neoforged/neoforge/event/tick/ServerTickEvent$Post"),
            Some((GameEvent::ServerTickEnd, EventLoader::NeoForge))
        );
        assert_eq!(
            bus_event("net/minecraftforge/event/TickEvent$ServerTickEvent$Pre"),
            Some((GameEvent::ServerTickStart, EventLoader::Forge))
        );
        // Both loaders' command registration is the command-tree build.
        assert_eq!(
            bus_event("net/neoforged/neoforge/event/RegisterCommandsEvent"),
            Some((GameEvent::RegisterCommands, EventLoader::NeoForge))
        );
        assert_eq!(
            bus_event("net/minecraftforge/event/RegisterCommandsEvent"),
            Some((GameEvent::RegisterCommands, EventLoader::Forge))
        );
    }

    #[test]
    fn shared_enter_scopes_level_arguments_and_refreshes_held_player_lists() {
        use crate::runtime::Host as _;
        let mut host = StdHost::new();
        host.start_server_views();
        let id = "minecraft:overworld";
        host.set_server_levels(Some(&ServerLevels {
            epoch: 17,
            ordered: vec![(id.into(), 0)],
        }));
        let size = MethodRef {
            owner: "java/util/Collection".into(),
            name: "size".into(),
            descriptor: "()I".into(),
        };
        let tick = GameEvent::LevelTickStart;
        let listener = GameListener::fabric_in_jvm(tick, Value::Int(0)).unwrap();
        let global = host.players_view(None);
        let local = host.players_view(Some(id));
        for level in [Some(id), Some("minecraft:the_end"), None] {
            let facade = EventFacade {
                players: level
                    .into_iter()
                    .map(|dim| FacadePlayer {
                        uuid: 7,
                        session: 1,
                        life: 1,
                        level: Some(dim.into()),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let mut firing = EventFiring::new(
                tick,
                facade.into(),
                EventContext {
                    level: Some(id.into()),
                    ..Default::default()
                },
            );
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            assert_eq!(call.arguments, [host.view_level(id)]);
            // HostRef equality compares the kind and key. The scope is a separate
            // payload, so also require a level that the live host actually admits.
            assert!(!host.closed_level(&call.arguments[0]));
            for (list, present) in [(&global, level.is_some()), (&local, level == Some(id))] {
                assert_eq!(
                    host.invoke_instance(&size, list, &[]).unwrap(),
                    Value::Int(i32::from(present))
                );
            }
            listener.leave(call, &mut firing, &mut host);
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn shared_enter_counts_join_tokens_per_host_even_without_an_installed_snapshot() {
        let mut hosts = [StdHost::new(), StdHost::new()];
        for login in 0usize..3 {
            for event in [GameEvent::ClientRegisterCommands, GameEvent::ClientJoin] {
                let firing = EventFiring::new(
                    event,
                    Arc::new(EventFacade::default()),
                    EventContext::default(),
                );
                let listener = GameListener::fabric_in_jvm(event, Value::Int(0)).unwrap();
                for (index, host) in hosts.iter_mut().enumerate() {
                    if index == 0 {
                        firing.notify_client_join(host);
                    }
                    for _ in 0..2 {
                        let mut clone = firing.clone();
                        let call = listener.enter(&mut clone, host).unwrap().unwrap();
                        listener.leave(call, &mut clone, host);
                        let expected = if event == GameEvent::ClientJoin {
                            login
                        } else {
                            login.saturating_sub(1)
                        };
                        assert_eq!(host.unknown_host_call_count(), expected);
                        if expected > 0 {
                            assert_eq!(
                                host.unknown_host_calls(),
                                vec![(format!("bridge: {}", crate::runtime::SECOND_CLIENT_JOIN), expected)]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn weapon_files_are_read_only_inside_the_starting_firing_that_carries_them() {
        let files: WeaponFiles = vec![
            ("demo:weapon_attributes/axe.json".to_owned(), b"{}".to_vec()),
            ("demo:weapon_attributes/bow.json".to_owned(), vec![0, 0xff]),
        ]
        .into();
        let firing = |event, weapon_files| {
            let facade = EventFacade {
                weapon_files,
                ..EventFacade::default()
            };
            EventFiring::new(event, facade.into(), EventContext::default())
        };
        let read = |host: &mut StdHost, firing: &mut EventFiring| {
            let listener = GameListener::fabric_in_jvm(firing.event, Value::Int(0)).unwrap();
            let call = listener.enter(firing, host).unwrap().unwrap();
            let read = host.starting_weapon_files();
            listener.leave(call, firing, host);
            assert_eq!(host.starting_weapon_files(), None, "after the listener");
            read
        };
        let mut host = StdHost::new();
        assert_eq!(host.starting_weapon_files(), None);
        let mut starting = firing(GameEvent::ServerStarting, Some(Arc::clone(&files)));
        for _ in 0..2 {
            let carried = read(&mut host, &mut starting).expect("each listener reads them");
            assert!(Arc::ptr_eq(&carried, &files));
        }
        drop(starting);
        assert_eq!(Arc::strong_count(&files), 1, "the host keeps no copy");
        // The next server verified none, and gets none of the last one's.
        let mut next = firing(GameEvent::ServerStarting, None);
        assert_eq!(read(&mut host, &mut next), None);
        // Another event answers none, even if its façade carried some.
        let mut started = firing(GameEvent::ServerStarted, Some(files));
        assert_eq!(read(&mut host, &mut started), None);
    }

    #[test]
    fn installed_join_snapshots_count_once_per_connection_and_host() {
        let mut hosts = [StdHost::new(), StdHost::new()];
        for expected in 0..3 {
            let join = EventFiring::new(
                GameEvent::ClientJoin,
                Arc::new(EventFacade::default()),
                EventContext::default(),
            );
            for host in &mut hosts {
                for _ in 0..2 {
                    host.set_game_event_firing(Some(join.clone()));
                    host.set_game_event_firing(None);
                    assert_eq!(host.unknown_host_call_count(), expected);
                }
            }
        }
    }

    #[test]
    fn client_events_name_their_fabric_fields_and_bus_classes() {
        let field =
            |owner, name| fabric_field(&crate::runtime::host_events::fabric_field_event(owner, name));
        let row = field(
            "net/fabricmc/fabric/api/client/event/lifecycle/v1/ClientTickEvents",
            "END_CLIENT_TICK",
        )
        .unwrap();
        assert_eq!(
            (row.event, row.method, row.shape),
            (GameEvent::ClientTickEnd, "onEndTick", Shape::Minecraft)
        );
        let join = field(
            "net/fabricmc/fabric/api/client/networking/v1/ClientPlayConnectionEvents",
            "JOIN",
        )
        .unwrap();
        assert_eq!(join.event, GameEvent::ClientJoin);
        // The server's own `JOIN` stays the server's.
        let server_join = field(
            "net/fabricmc/fabric/api/networking/v1/ServerPlayConnectionEvents",
            "JOIN",
        )
        .unwrap();
        assert_eq!(server_join.event, GameEvent::PlayerJoin);
        assert_eq!(
            bus_event("net/neoforged/neoforge/client/event/ClientTickEvent$Post"),
            Some((GameEvent::ClientTickEnd, EventLoader::NeoForge))
        );
        assert_eq!(
            bus_event("net/neoforged/neoforge/client/event/RegisterKeyMappingsEvent"),
            Some((GameEvent::ClientRegisterKeyMappings, EventLoader::NeoForge))
        );
        assert_eq!(
            bus_event("net/minecraftforge/event/TickEvent$ClientTickEvent$Pre"),
            Some((GameEvent::ClientTickStart, EventLoader::Forge))
        );
        // A client class the game does not fire stays unnamed.
        assert_eq!(
            bus_event("net/neoforged/neoforge/client/event/ScreenEvent$Init$Post"),
            None
        );
        assert!(GameEvent::ClientTickEnd.is_client());
        assert!(!GameEvent::ServerTickEnd.is_client());
    }

    #[test]
    fn event_bits_are_distinct() {
        let mask = GameEvent::ALL.iter().fold(0u64, |mask, event| {
            assert_eq!(mask & event.bit(), 0, "{event:?}");
            mask | event.bit()
        });
        assert_eq!(mask.count_ones() as usize, GameEvent::ALL.len());
    }

    #[test]
    fn retained_player_id_survives_relogin() {
        let login = |session, entity_id| EventFacade {
            players: vec![FacadePlayer {
                uuid: 7,
                session,
                entity_id: Some(entity_id),
                ..Default::default()
            }],
            ..Default::default()
        };
        let old = player_marker(&login(1, 42), 7);
        let current = login(2, 57);
        let new = player_marker(&current, 7);
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::LevelTickStart,
            current.into(),
            EventContext::default(),
        )));
        let get_id = MethodRef {
            owner: "net/minecraft/world/entity/Entity".into(),
            name: "getId".into(),
            descriptor: "()I".into(),
        };
        for (player, expected) in [(new, 57), (old, 42)] {
            assert_eq!(
                host.game_event_call(&get_id, &player, &[])
                    .unwrap()
                    .unwrap(),
                Value::Int(expected)
            );
        }
        let zero = player_marker(&login(3, 0), 7);
        assert!(matches!(
            host.game_event_call(&get_id, &zero, &[]),
            Some(Err(NativeError::UncaughtException { class, message: Some(message), .. }))
                if class == "java/lang/IllegalStateException"
                    && message == "Tried to access entity ID before ID assignment"
        ));
        let missing = player_marker(&EventFacade::default(), 7);
        let before = host.unknown_host_call_count();
        let _ = host.game_event_call(&get_id, &missing, &[]);
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    /// `PlayerRef` carries a player's UUID even when the server has already
    /// removed them from its player list, which is the moment
    /// `player_logged_out` fires (baguettelib reads `getUUID` there). A name
    /// read has no `PlayerRef` source and still refuses; the dimension read
    /// (`sunrise-org/sunrise#2747`) is deliberately not answered.
    #[test]
    fn a_leaving_player_answers_its_uuid_and_refuses_its_name() {
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let alex = 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210_u128;
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::PlayerLeave,
            Arc::new(EventFacade::default()),
            EventContext {
                player: Some(alex),
                ..EventContext::default()
            },
        )));
        let player = player_marker(&EventFacade::default(), alex);
        let uuid = host
            .game_event_call(
                &call(
                    "net/minecraft/server/level/ServerPlayer",
                    "getUUID",
                    "()Ljava/util/UUID;",
                ),
                &player,
                &[],
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            uuid,
            crate::runtime::host_jdk_value::uuid("01234567-89ab-cdef-fedc-ba9876543210")
        );
        let name = host.game_event_call(
            &call(
                "net/minecraft/server/level/ServerPlayer",
                "getName",
                "()Lnet/minecraft/network/chat/Component;",
            ),
            &player,
            &[],
        );
        assert!(matches!(name, Some(Err(NativeError::UnknownHostCall(_)))));
    }

    /// A logout is proven only when the row its argument is keyed by is its login's `ServerPlayer`.
    /// A respawn and a dimension change keep the login, the id and so the proof.
    #[test]
    fn a_logout_is_proven_by_its_logins_player_alone() {
        let row = FacadePlayer {
            uuid: 42,
            level: Some("minecraft:the_nether".into()),
            entity_id: Some(7),
            session: 2,
            life: 1,
            ..FacadePlayer::default()
        };
        let why = |online: Option<&FacadePlayer>, departed: Option<&FacadePlayer>, leaver| {
            let facade = EventFacade {
                players: online.into_iter().cloned().collect(),
                departed: departed.into_iter().cloned().collect(),
                ..EventFacade::default()
            };
            let context = EventContext {
                player: Some(42),
                leaver,
                ..EventContext::default()
            };
            EventFiring::new(GameEvent::PlayerLeave, Arc::new(facade), context).unproven_leaver()
        };
        let login = Some(Ok((2, 7)));
        assert_eq!(why(Some(&row), Some(&row), login), None);
        assert_eq!(why(None, Some(&row), login), None);
        let elsewhere = FacadePlayer {
            level: None,
            life: 5,
            ..row.clone()
        };
        assert_eq!(why(Some(&elsewhere), Some(&row), login), None);
        assert_eq!(why(Some(&row), Some(&row), Some(Err("why"))), Some("why"));
        assert!(why(Some(&row), Some(&row), None).is_some(), "not said");
        assert!(why(None, None, login).is_some(), "not listed");
        for other in [
            FacadePlayer {
                session: 3,
                ..row.clone()
            },
            FacadePlayer {
                entity_id: Some(8),
                ..row.clone()
            },
            FacadePlayer {
                entity_id: None,
                ..row.clone()
            },
        ] {
            // The online row is read first: another login's is never handed out.
            assert!(why(Some(&other), Some(&row), login).is_some(), "{other:?}");
        }
        let never = FacadePlayer {
            session: 0,
            ..row.clone()
        };
        assert!(
            why(Some(&never), None, Some(Ok((0, 7)))).is_some(),
            "no session"
        );
    }

    /// Fabric `PlayerBlockBreakEvents.AFTER` gets `destroyBlock`'s `this.level`, the player, the
    /// position, the state and the `BlockEntity` it read before the removal: `null` when no block
    /// entity stood there, otherwise an object this host cannot rebuild from saved data, so a
    /// counted marker rather than a `null` that would say "none".
    #[test]
    fn an_after_break_passes_the_level_and_a_null_or_counted_block_entity() {
        let firing = |block_entity| {
            EventFiring::new(
                GameEvent::BlockBreakAfter,
                Arc::new(EventFacade::default()),
                EventContext {
                    level: Some("minecraft:the_nether".into()),
                    player: Some(7),
                    pos: Some([1, 2, 3]),
                    block: Some("minecraft:chest".into()),
                    block_entity,
                    ..EventContext::default()
                },
            )
        };
        let arguments = |mut firing: EventFiring| {
            let mut host = StdHost::new();
            let listener = GameListener::fabric_in_jvm(firing.event, Value::Int(0)).unwrap();
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            let args = call.arguments.clone();
            listener.leave(call, &mut firing, &mut host);
            args
        };
        let without = arguments(firing(Some(false)));
        assert_eq!(without[0], level_marker("minecraft:the_nether"));
        assert_eq!(without[1], player_marker(&EventFacade::default(), 7));
        assert_eq!(without[3], block_state_marker("minecraft:chest"));
        assert_eq!(without[4], Value::Ref(None));

        let with = arguments(firing(Some(true)));
        assert_eq!(with[4], marker("game/unknown/block-entity".into()));
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(firing(Some(true))));
        let before = host.unknown_host_call_count();
        let read = host
            .game_event_call(
                &MethodRef {
                    owner: "net/minecraft/world/level/block/entity/BlockEntity".into(),
                    name: "getBlockPos".into(),
                    descriptor: "()Lnet/minecraft/core/BlockPos;".into(),
                },
                &with[4],
                &[],
            )
            .unwrap();
        assert!(read.is_ok(), "{read:?}");
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    /// w1220 P3 follow-up: both block-state handles answer the 26.3 flag and
    /// owner (javap, see `block_state_answer`): all three air blocks are air,
    /// a mod's block may be (counted or refused), and `getBlock` on a mod's
    /// block is the object it registered.
    #[test]
    fn review_p3_block_state_handles_answer_what_the_block_decides() {
        let call = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/world/level/block/state/BlockState".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let air = call("isAir", "()Z");
        let get = call("getBlock", "()Lnet/minecraft/world/level/block/Block;");
        let is = call("is", "(Lnet/minecraft/world/level/block/Block;)Z");
        let ours = Value::Host(crate::runtime::HostRef::new(
            crate::runtime::HostKind::JarObject,
            "demo/ModBlock#0",
        ));
        for prefix in [BLOCK_STATE, DEFAULT_BLOCK_STATE] {
            let mut host = StdHost::with_counted_history();
            host.record_observed_registry("minecraft:block", "demo:gas".into(), ours.clone());
            let state = |id: &str| marker(format!("{prefix}{id}"));
            for (id, expected) in [
                ("minecraft:air", 1),
                ("minecraft:void_air", 1),
                ("minecraft:cave_air", 1),
                ("minecraft:stone", 0),
                ("minecraft:structure_void", 0),
                // Blocks no static field of `Blocks` holds.
                ("minecraft:white_wool", 0),
                ("minecraft:red_bed", 0),
                ("minecraft:copper_block", 0),
                ("minecraft:waxed_copper_chest", 0),
            ] {
                let answer = host.game_event_call(&air, &state(id), &[]);
                assert_eq!(
                    answer.unwrap().unwrap(),
                    Value::Int(expected),
                    "{prefix}{id}"
                );
            }
            let block = host.game_event_call(&get, &state("minecraft:stone"), &[]);
            assert_eq!(block.unwrap().unwrap(), block_marker("minecraft:stone"));
            let block = host.game_event_call(&get, &state("demo:gas"), &[]);
            assert_eq!(block.unwrap().unwrap(), ours, "{prefix}");
            // `MappedRegistry.register` throws on a second registration of an
            // id, so vanilla's block stays the one behind it.
            host.record_observed_registry("minecraft:block", "minecraft:dirt".into(), ours.clone());
            let block = host.game_event_call(&get, &state("minecraft:dirt"), &[]);
            assert_eq!(block.unwrap().unwrap(), block_marker("minecraft:dirt"));
            assert_eq!(host.unknown_host_call_count(), 0);
            // 26.3's own `is` overload is still not modelled.
            let erased = call("is", "(Ljava/lang/Object;)Z");
            let answer = host.game_event_call(
                &erased,
                &state("minecraft:stone"),
                &[block_marker("minecraft:stone")],
            );
            assert!(matches!(answer, Some(Err(NativeError::UnknownHostCall(_)))));
            // Not decided by the id: a mod block's flag, and a mod block
            // compared with an object that may be that very block.
            // And the object behind an id nothing here registered.
            for (member, id, args) in [
                (&get, "demo:unseen", vec![]),
                (&air, "demo:gas", vec![]),
                (&air, "minecraft:not_a_block", vec![]),
                (&is, "demo:gas", vec![ours.clone()]),
            ] {
                let before = host.unknown_host_call_count();
                let answer = host.game_event_call(member, &state(id), &args).unwrap();
                assert!(
                    matches!(answer, Err(NativeError::UnknownHostCall(_)))
                        || host.unknown_host_call_count() == before + 1,
                    "{prefix}{id} {}: {answer:?}",
                    member.name
                );
            }
        }
    }

    /// A firing that names the block and the position lets a block-break
    /// callback read both: `Blocks.STONE` is the state's block, and the
    /// position's coordinates come back. An argument the firing does not give
    /// is a marker whose members refuse, counted as unknown calls.
    #[test]
    fn a_block_break_firing_answers_the_block_and_the_position() {
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::BlockBreakBefore,
            Arc::new(EventFacade::default()),
            EventContext {
                pos: Some([1, 2, 3]),
                block: Some("minecraft:stone".into()),
                ..EventContext::default()
            },
        )));
        let stone = host
            .game_event_static(&call(
                "net/minecraft/world/level/block/Blocks",
                "STONE",
                "Lnet/minecraft/world/level/block/Block;",
            ))
            .unwrap();
        assert_eq!(stone, block_marker("minecraft:stone"));
        let state = block_state_marker("minecraft:stone");
        let is = host
            .game_event_call(
                &call(
                    "net/minecraft/world/level/block/state/BlockState",
                    "is",
                    "(Lnet/minecraft/world/level/block/Block;)Z",
                ),
                &state,
                &[stone],
            )
            .unwrap()
            .unwrap();
        assert_eq!(is, Value::Int(1));
        let dirt = block_marker("minecraft:dirt");
        let is_dirt = host
            .game_event_call(
                &call(
                    "net/minecraft/world/level/block/state/BlockState",
                    "is",
                    "(Lnet/minecraft/world/level/block/Block;)Z",
                ),
                &state,
                &[dirt],
            )
            .unwrap()
            .unwrap();
        assert_eq!(is_dirt, Value::Int(0));
        let pos = marker("block-pos/1,2,3".into());
        for (name, expected) in [("getX", 1), ("getY", 2), ("getZ", 3)] {
            let answer = host
                .game_event_call(&call("net/minecraft/core/BlockPos", name, "()I"), &pos, &[])
                .unwrap()
                .unwrap();
            assert_eq!(answer, Value::Int(expected), "{name}");
        }
        // An argument the hook does not give answers neutrally and is counted, so one missing
        // value does not fail the rest of the listener.
        let missing = marker("game/unknown/level".into());
        let before = host.unknown_host_call_count();
        let answered = host
            .game_event_call(
                &call(
                    "net/minecraft/server/level/ServerLevel",
                    "getGameTime",
                    "()J",
                ),
                &missing,
                &[],
            )
            .unwrap()
            .unwrap();
        assert_eq!(answered, Value::Long(0));
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    /// `MinecraftServer.isRunning()` inside the stop firings depends on how the server stopped
    /// (`halt` clears `running` first, a crash leaves it), which the firing does not say: it is
    /// counted there, and answers `true` in every other firing. `isSameThread` stays exact
    /// throughout (r22 second read B7).
    #[test]
    fn a_stopping_servers_running_flag_is_counted() {
        let call = |name: &str| MethodRef {
            owner: "net/minecraft/server/MinecraftServer".into(),
            name: name.into(),
            descriptor: "()Z".into(),
        };
        let server = marker(SERVER.into());
        for event in [
            GameEvent::ServerStarting,
            GameEvent::ServerStopping,
            GameEvent::ServerStopped,
        ] {
            let mut host = StdHost::new();
            host.game_event = Some(Box::new(EventFiring::new(
                event,
                Arc::new(EventFacade::default()),
                EventContext::default(),
            )));
            let running = host.game_event_call(&call("isRunning"), &server, &[]);
            if matches!(event, GameEvent::ServerStopping | GameEvent::ServerStopped) {
                assert!(
                    matches!(running, Some(Err(NativeError::UnknownHostCall(_)))),
                    "{event:?}: {running:?}"
                );
            } else {
                assert!(
                    matches!(running, Some(Ok(Value::Int(1)))),
                    "{event:?}: {running:?}"
                );
            }
            let same = host.game_event_call(&call("isSameThread"), &server, &[]);
            assert!(
                matches!(same, Some(Ok(Value::Int(1)))),
                "{event:?}: {same:?}"
            );
        }
    }

    /// Fabric `COPY_FROM(oldPlayer, newPlayer, alive)`: with the clone's original the two players
    /// are different markers, the old one the original's own; without one they stay the one
    /// player Horizon keeps across a respawn.
    #[test]
    fn copy_from_passes_the_original_as_the_old_player() {
        let alex = 0x0123_4567_89ab_cdef_0011_2233_4455_6677_u128;
        let firing = |original| {
            EventFiring::new(
                GameEvent::PlayerCopy,
                Arc::new(EventFacade::default()),
                EventContext {
                    player: Some(alex),
                    flag: true,
                    original,
                    ..EventContext::default()
                },
            )
        };
        let lent = FacadeOriginal {
            uuid: alex,
            ..FacadeOriginal::default()
        };
        let args = fabric_arguments(Shape::PlayerPair, &firing(Some(lent))).unwrap();
        assert_eq!(
            args[0],
            marker("game/original-player/0123456789abcdef0011223344556677".into())
        );
        assert_eq!(args[1], player_marker(&EventFacade::default(), alex));
        assert_eq!(args[2], Value::Int(1));
        let args = fabric_arguments(Shape::PlayerPair, &firing(None)).unwrap();
        assert_eq!(args[0], player_marker(&EventFacade::default(), alex));
    }

    /// A click's or an attack's entity argument is the target, not the acting player: vanilla's
    /// `Entity` parameter is what the callback calls `getId`/`level` on.
    #[test]
    fn attack_entity_arguments_name_the_target_entity() {
        let alex = 0x0123_4567_89ab_cdef_0011_2233_4455_6677_u128;
        let firing = EventFiring::new(
            GameEvent::UseEntity,
            Arc::new(EventFacade::default()),
            EventContext {
                player: Some(alex),
                entity: Some(FacadeEntity {
                    id: 42,
                    kind: "minecraft:cow".into(),
                    level: None,
                }),
                off_hand: Some(true),
                ..EventContext::default()
            },
        );
        let args = fabric_arguments(Shape::AttackEntity, &firing).unwrap();
        assert_eq!(args[0], player_marker(&EventFacade::default(), alex));
        assert_eq!(
            args[2],
            marker("enum/net/minecraft/world/InteractionHand/OFF_HAND".into())
        );
        assert_eq!(args[3], marker("game/entity/42".into()));
    }

    /// Fabric's own call at an attack: the main hand and no hit, whatever the hook left out.
    #[test]
    fn a_server_attack_passes_the_main_hand_and_a_null_hit() {
        let firing = EventFiring::new(
            GameEvent::AttackEntity,
            Arc::new(EventFacade::default()),
            EventContext {
                player: Some(7),
                level: Some("minecraft:overworld".into()),
                entity: Some(FacadeEntity {
                    id: 42,
                    kind: "minecraft:item_frame".into(),
                    level: None,
                }),
                ..EventContext::default()
            },
        );
        assert_eq!(
            fabric_arguments(Shape::AttackEntity, &firing).unwrap(),
            [
                player_marker(&EventFacade::default(), 7),
                level_marker("minecraft:overworld"),
                marker("enum/net/minecraft/world/InteractionHand/MAIN_HAND".into()),
                marker("game/entity/42".into()),
                Value::Ref(None),
            ]
        );
    }

    /// NeoForge's `EntityInteract#getTarget()` is the clicked entity and `getLevel()` the
    /// player's level: the same entity and level a Fabric `UseEntityCallback` is handed.
    #[test]
    fn an_entity_interaction_answers_its_target_and_level() {
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(EventFiring::new(
            GameEvent::UseEntity,
            Arc::new(EventFacade::default()),
            EventContext {
                player: Some(7),
                level: Some("minecraft:the_nether".into()),
                entity: Some(FacadeEntity {
                    id: 42,
                    kind: "minecraft:cow".into(),
                    level: Some("minecraft:the_nether".into()),
                }),
                off_hand: Some(false),
                ..EventContext::default()
            },
        )));
        let event = crate::runtime::host_game_event::game_event(
            "net/neoforged/neoforge/event/entity/player/PlayerInteractEvent$EntityInteract",
        );
        let call = |host: &mut StdHost, name: &str, returns: &str| {
            host.game_event_call(
                &MethodRef {
                    owner: "net/neoforged/neoforge/event/entity/player/PlayerInteractEvent$EntityInteract"
                        .into(),
                    name: name.into(),
                    descriptor: format!("(){returns}"),
                },
                &event,
                &[],
            )
            .unwrap()
            .unwrap()
        };
        assert_eq!(
            call(
                &mut host,
                "getTarget",
                "Lnet/minecraft/world/entity/Entity;"
            ),
            marker("game/entity/42".into())
        );
        assert_eq!(
            call(&mut host, "getLevel", "Lnet/minecraft/world/level/Level;"),
            level_marker("minecraft:the_nether")
        );
    }

    /// A firing that does not know which hand acted passes a hand marker no read answers:
    /// the read is counted as an unknown host call and the listener keeps running.
    #[test]
    fn an_unknown_hand_is_passed_through_and_its_reads_are_counted() {
        let firing = EventFiring::new(
            GameEvent::UseEntity,
            Arc::new(EventFacade::default()),
            EventContext {
                player: Some(7),
                entity: Some(FacadeEntity {
                    id: 42,
                    kind: "minecraft:cow".into(),
                    level: None,
                }),
                off_hand: None,
                ..EventContext::default()
            },
        );
        let args = fabric_arguments(Shape::AttackEntity, &firing).unwrap();
        assert_eq!(args[2], marker("game/unknown/hand".into()));
        let mut host = StdHost::new();
        host.game_event = Some(Box::new(firing));
        let before = host.unknown_host_call_count();
        let read = host
            .game_event_call(
                &MethodRef {
                    owner: "net/minecraft/world/InteractionHand".into(),
                    name: "name".into(),
                    descriptor: "()Ljava/lang/String;".into(),
                },
                &args[2],
                &[],
            )
            .unwrap();
        assert!(read.is_ok(), "{read:?}");
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    /// Only vanilla's three levels on a dedicated server are one object for the whole
    /// run (the bridge answers their identity hash from a pinned Java object): a mod's
    /// dimension, a client's integrated server, a client level and a call outside any
    /// firing are not, and stay counted.
    #[test]
    fn only_vanilla_levels_of_a_dedicated_server_live_for_the_run() {
        let firing = |dedicated: bool| {
            EventFiring::new(
                GameEvent::LevelTickStart,
                Arc::new(EventFacade {
                    dedicated,
                    ..EventFacade::default()
                }),
                EventContext::default(),
            )
        };
        let vanilla = [
            "minecraft:overworld",
            "minecraft:the_nether",
            "minecraft:the_end",
        ];
        let mut host = StdHost::new();
        for dimension in vanilla {
            assert!(!host.level_lives_for_the_run(&StdHost::server_level_handle(dimension)));
        }
        host.set_game_event_firing(Some(firing(true)));
        for dimension in vanilla {
            assert!(
                host.level_lives_for_the_run(&StdHost::server_level_handle(dimension)),
                "{dimension}"
            );
        }
        for other in [
            StdHost::server_level_handle("demo:mining"),
            StdHost::server_level_handle("minecraft:overworld_caves"),
            StdHost::client_level_handle(),
            Value::Ref(Some("game/level/minecraft:overworld".into())),
        ] {
            assert!(!host.level_lives_for_the_run(&other), "{other:?}");
        }
        host.set_game_event_firing(Some(firing(false)));
        for dimension in vanilla {
            assert!(!host.level_lives_for_the_run(&StdHost::server_level_handle(dimension)));
        }
    }
}
