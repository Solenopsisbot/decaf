//! The natives behind `decaf.rt.Bridge`: every shim call lands here and goes to Decaf's own
//! `StdHost`, through the same three doors the interpreter uses (`Runtime::invoke_host_static`,
//! `invoke_host_instance`, `host_static_field` in `horizon-native-java/src/lib.rs`): the
//! allocating model first, then the plain one.
//!
//! Values cross by translation, never by guess:
//!
//! * Java → host: primitives by the descriptor; `String` → `Value::Ref(Some(text))`; boxes →
//!   the interpreter's box values; any other object → the value it already stands for, or, the
//!   first time, the value Decaf would have made for it: a `Class` handle, a lambda's callback
//!   key, a shim enum constant read through the host's own static-field model, or a jar object
//!   `class#n`.
//! * host → Java: by the declared type. The same value always comes back as the same Java
//!   object. A value with no Java form the bridge can build exactly (a host value declared as a
//!   JDK class, an enum value matching none of the enum's constants) is a counted refusal.

mod attachment_targets;
mod attribute_builders;
mod beacon_effects;
pub(crate) mod bench;
mod block_entities;
mod block_enums;
mod block_item_put;
mod block_item_state;
mod block_items;
mod block_records;
mod block_states;
pub(crate) mod bootstrap_hold;
mod chat_events;
mod chat_values;
mod colors;
pub(crate) mod command_source;
mod component_fields;
mod consumables;
mod default_drops;
mod dispenser;
mod effect_proofs;
mod empty_stack;
mod entity_data;
mod entity_freeze;
pub(crate) mod entity_refusals;
mod entity_type_matchers;
mod equipment;
mod fabric_attachment;
mod file_to_id;
mod handles;
mod holder_references;
mod item_templates;
mod item_values;
mod lanes;
pub mod launch_notes;
mod live_translations;
pub(crate) mod mining_speed;
mod mob_categories;
mod own_tag_ints;
pub mod owner_shutdown;
mod particles;
mod place_settings;
pub(crate) mod placement;
mod player_identity;
mod poi_types;
mod registration_effects;
mod registration_lookup;
pub(crate) mod registration_order;
mod registry_keys;
mod registry_views;
mod reload_listeners;
mod root_stream;
mod routes;
mod saved_data_flags;
mod saved_data_types;
mod schema_flag;
mod server_objects;
mod server_views;
pub(crate) mod stack_window;
mod state_predicates;
mod stream_captures;
mod transfer;
mod valid_blocks;
mod vanilla_statics;
pub(crate) mod vec3_trace;
mod vec3_values;
mod villager_gifts;
mod voxel_shapes;
pub(crate) mod weapon_files;
mod wood_builders;
mod worker_answers;
mod worker_files;
pub use attachment_targets::player_cloned;
#[cfg(test)]
pub(crate) use live_translations::running_mod_call;
pub(crate) use live_translations::{mod_call, native_body};
use server_objects::{ABILITIES, LEVEL_RESOURCE, OPS, PLAY_LISTENER, RESOURCE_MANAGER, SCOREBOARD};
#[allow(unused_imports, reason = "in-game owner API")]
pub use server_views::{begin_failed_server_stopped, begin_server_stopped, set_server_levels};
use stream_captures::StreamCaptures;
pub(crate) use worker_files::{FileEffect, FileUse};

use crate::facts::Facts;
use crate::game_init_trace::{self, Crossing};
use block_items::BLOCK_ITEM_ID;
use chat_values::{STYLE, TEXT_COLOR, is_chat_handle};
use command_source::COMMAND_SOURCE;
use file_to_id::FILE_TO_ID;
use item_values::TOOL_MATERIAL;

const BEES_COMPONENT: &str = "net/minecraft/world/item/component/Bees";

fn is_empty_bees(handle: &HostRef) -> bool {
    handle.kind() == HostKind::GameTransient
        && handle.key() == "game/bees/EMPTY"
        && handle.static_root() == Some("Bees.EMPTY")
}

const DATA_PATCH: &str = "net/minecraft/core/component/DataComponentPatch";
use handles::Handles;
use horizon_native_java::brigadier::PROVIDER_CHECK;
use horizon_native_java::hotspot_api::{self, Failure, HostSession, Routes as ModelRoutes};
use horizon_native_java::{
    Boxed, FabricExactModList, Host, HostKind, HostRef, MethodRef, NativeError, NativeJar, StdHost,
    Value, optional_present, optional_wrap,
};
use jni::JNIEnv;
use jni::objects::{
    GlobalRef, JBooleanArray, JByteArray, JCharArray, JClass, JDoubleArray, JFieldID, JFloatArray,
    JIntArray, JLongArray, JObject, JObjectArray, JShortArray, JStaticMethodID, JString,
    JThrowable, JValue,
};
use jni::sys::{jboolean, jint, jlong, jobject};
use routes::{DfuCodecCall, Keeps, Route, Routes};
pub use routes::{RouteKind, RouteSpec};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

/// Why a call could not be answered.
#[derive(Debug)]
pub enum Fail {
    Refuse(String),
    /// The host already counted a reference result which must remain opaque.
    Counted,
    /// A counted call's placeholder (#705, `HostKind::UnknownValue`) reached
    /// the boundary. It holds the producing call as `owner#name descriptor`;
    /// that call is already counted.
    Placeholder(String),
    Reentrant,
    WrongThread,
    /// Stage 1 (B8(c)): a `Bridge` shim/loader call made from a supervised worker thread or
    /// from inside a `TaskWindow` (even inline on the dispatch thread). Counted and attributed
    /// to the `ExecContext`'s `(session_id, mod_ids)`.
    OffThreadBridge,
    Inactive,
    /// Control flow, never shown to Java: the body's next JNI call would run a
    /// class initializer, so it gives the state back first (see [`retrying`]).
    Initialize(String),
    /// ResourceKey.create's implicit getfield failure, rendered by the running JVM.
    NullRegistry,
    /// ResourceKey.isFor (also called by cast) invokes registry.identifier().
    NullRegistryTest,
    Throw {
        class: String,
        message: Option<String>,
    },
    Jni,
    /// The session is poisoned ([`State::poison`]): a panic unwound out of the model, or did
    /// earlier. Holds the refusal's text; the call is already counted
    /// (`State::poison_counts`), so the exception does not count it again.
    Poisoned(String),
}

/// The counted-call key of the bridge call during which a disk-backed jar read was refused
/// (lazyjars: the jar changed on disk after resolve, `horizon_native_java::jar_bytes`).
pub const POISONED_BY_JAR: &str =
    "decaf: jar file changed on disk after resolve; bridge session poisoned";
/// The counted-call key recorded when the mapped `facts.bin` cache changed on disk during
/// a launch (detected by end-of-launch `fstat` + XXH64 re-verification).
pub const POISONED_BY_FACTS: &str =
    "decaf: facts.bin changed on disk during launch; bridge session poisoned";
/// The counted-call key recorded when a consulted on-disk rewrite cache (`.jarcache`) entry
/// changed or disappeared on disk during a launch.
pub const POISONED_BY_REWRITE_CACHE: &str =
    "decaf: rewrite cache changed on disk during launch; bridge session poisoned";
/// The counted-call key of a bridge call that panicked for any other reason.
pub const POISONED_BY_PANIC: &str = "decaf: panic in a bridge call; bridge session poisoned";
/// The counted-call key of every call refused because an earlier one poisoned the session.
pub const POISONED_LATER: &str = "decaf: call refused, bridge session poisoned by an earlier panic";

impl From<jni::errors::Error> for Fail {
    fn from(_: jni::errors::Error) -> Self {
        Fail::Jni
    }
}

pub struct State {
    pub backend: Backend,
    /// `--fabric-epoch-ladder`: why each entity type factory was refused. `None` otherwise.
    pub(crate) entity_refusals: Option<entity_refusals::Refusals>,
    file_order: worker_files::FileOrder,
    facts: Arc<Facts>,
    routes: Routes,
    handles: Handles,
    next_java_array: usize,
    enum_values: HashMap<(String, String), Value>,
    /// Static stream fields and the counted JVM placeholders for this session.
    stream_leaves: HashMap<i64, (Value, GlobalRef)>,
    /// The potion's `craftingRemainingItem`, for the verified BCLib accessor only.
    potion_remainder: item_templates::Remainder,
    /// What BEEHIVE's `validBlocks` holds, once a mod read or stored it (`valid_blocks.rs`).
    beehive_valid_blocks: Option<GlobalRef>,
    /// What the beacon's two effect tables hold, once a mod read or stored one (`beacon_effects.rs`).
    beacon_effects: beacon_effects::Tables,
    /// What `GiveGiftToHero.GIFTS` holds, once a mod read or stored it (`villager_gifts.rs`).
    villager_gifts: Option<GlobalRef>,
    /// How many lambdas have crossed into the host.
    lambdas_crossed: usize,
    /// The key of each crossed lambda whose handle is still live, by handle.
    /// A released handle leaves the table, so it stays as large as the live
    /// lambdas. A lambda a model keeps is also pinned in `model_pins`.
    live_lambdas: HashMap<i64, String>,
    /// The handler each `AttachmentType$Builder` keeps, by builder handle and
    /// kind, so that a call which stores another one releases the previous.
    attachment_handlers: HashMap<(i64, &'static str), i64>,
    /// Fabric's attachment map owns the first Identifier and latest registered type.
    /// Only retain a map key observed through the verified factory path.
    fabric_attachments: HashMap<String, (Option<GlobalRef>, GlobalRef)>,
    /// Each server player life's Fabric attachments (`attachment_targets`), until the server
    /// goes.
    attachment_lives: attachment_targets::Lives,
    /// Java objects a host model holds: a strong root and a host retain, until
    /// [`State::release_for_model`].
    model_pins: BTreeMap<i64, ModelPin>,
    /// Whether the facts hold an exact shim for every loader class HotSpot hands out
    /// (`loader/exact.rs`): the same gate the launcher used to turn the exact surface on.
    loader_exact: bool,
    /// Set only by the full CLI server plan after resolving both argument views.
    pub(crate) empty_server_arguments: bool,
    /// None without pinned registry sync. Some(true) only while inside
    /// a server-side Fabric main initializer.
    registry_initialization: Option<bool>,
    /// The registrations made in a loop whose order Java does not fix (`registration_order.rs`).
    registration_order: registration_order::Open,
    /// The pinned registry sync archive delays the registry freeze on this launch. Unlike
    /// `registry_initialization`, this also covers a client.
    delayed_freeze: bool,
    /// Inside a Fabric main initializer that runs before that freeze.
    before_freeze: bool,
    /// The entity types built before that freeze, on either side (`entity_freeze.rs`).
    entity_types: entity_freeze::Window,
    /// The loader reviewed this whole client selection for `registerSimple`
    /// ([`State::admit_client_simple_registries`]). `registry_initialization` stays unset there.
    client_simple_registries: bool,
    root_walk: root_stream::Walk,
    /// `SharedConstants.CHECK_DATA_FIXER_SCHEMA`, the one game field a mod may store.
    schema_flag: schema_flag::SchemaFlag,
    /// The exact class of the running server's object (`game/server`), once an embedder has
    /// said which server runs ([`State::set_server_class`]): `IntegratedServer` in a single
    /// player game, `DedicatedServer` on a dedicated server. Until then the server has no
    /// Java object (it refuses, as before: `MinecraftServer` is abstract).
    server_class: Option<&'static str>,
    /// Strong JVM roots for handles whose real-game counterparts are strongly reachable
    /// for the session (static `final` fields, registered registry contents, loader singletons,
    /// and Fabric's exact per-run container/metadata/origin objects), keyed by bridge handle ID.
    /// Released automatically when `State` drops at session end.
    session_pins: BTreeMap<i64, GlobalRef>,
    /// Dispatch made the loader's object before any mod code ran (`worker_answers.rs`).
    worker_loader_ready: bool,
    /// The mods whose objects dispatch made then, by `WorkerAnswers`' row.
    worker_mods: Vec<horizon_native_java::FabricModRow>,
    /// Registered items whose own `registerBlocks` runs once the state is released
    /// (`block_item_put.rs`).
    row_writers: Vec<GlobalRef>,
    /// The record made for each `ArmorMaterials` constant read so far, by its pinned handle
    /// (`equipment.rs`).
    vanilla_materials: [Option<i64>; 9],
    /// JVM-owned item values (`item_values.rs`): the pinned-surface check and the one
    /// `ItemAttributeModifiers.Display.Default` instance of the session.
    item_values: item_values::Session,
    /// The translations with arguments whose text is known here (`live_translations.rs`).
    translations: live_translations::Translations,
    /// The numbers of the `Vec3`s a mod built, by handle (`vec3_values.rs`).
    vec3: vec3_values::Coordinates,
    /// Whether a mod's `putInt` may still be kept (`own_tag_ints.rs`).
    own_tag_ints: own_tag_ints::Numbers,
    /// Whether `ItemStack.EMPTY` has its Java object (`empty_stack.rs`).
    empty_stack: empty_stack::EmptyStack,
    /// The mod block's placement that runs now (`placement.rs`).
    placement: Option<placement::Open>,
    /// A counted public static final Holder, or `MANIPULATORS`, has one root per verified
    /// field offset, released at session end. This grants no model or DFU access.
    counted_holder_fields: BTreeMap<i32, GlobalRef>,
    /// The running server's player list's exact class, once an embedder said which server runs
    /// ([`State::set_player_list_class`]): `None` until then, and the list crosses as before.
    player_list_class: Option<&'static str>,
    /// The Java object of each online player's current `ServerPlayer`, by UUID: the game holds
    /// that object in `PlayerList.players` for as long as the life lasts, so the bridge holds it
    /// too ([`State::pin_current_player`]). The next life's object, or the player leaving
    /// ([`State::player_left`]), releases it, as vanilla drops the old object.
    player_pins: BTreeMap<u128, PlayerPin>,
    /// Between [`State::end_server`] and the next [`State::start_server`]: no server runs, so
    /// nothing of a server's crosses (`encode_value` refuses it, counted), no player is held,
    /// the list has no class, and naming one is refused. A new `State` counts as running.
    server_stopped: bool,
    /// The event stacks made for the running listener, while one that keeps none runs
    /// (`stack_window`).
    stack_window: Option<stack_window::Made>,
    /// The listener call that may read its firing's weapon files (`weapon_files.rs`).
    weapon_window: Option<weapon_files::Window>,
    level_view_owner: Option<jni::objects::WeakRef>,
    /// How many times [`State::start_server`] started a server in this session. Every start
    /// after the first, and a start after a stop, is a second server (re-review MA1: an
    /// embedder that misses a `SERVER_STOPPED` still reaches the count).
    servers_started: u32,
    /// Strong JVM roots for `HostKind::DeferredWork` `CompletableFuture`s and their JDK
    /// `AsyncRun`/`AsyncSupply` runners queued by `ParallelDispatchEvent#enqueueWork`, keyed by
    /// monotonic task serial, held until `loader::neoforge::run_work` drains them (matching
    /// NeoForge's `DeferredWorkQueue.tasks` deque so `.thenRun` chains survive GC without ever
    /// removing entries from `self.handles`).
    deferred_pins: BTreeMap<usize, DeferredPin>,
    /// The chat events whose Java object is being made again ([`chat_events`]).
    chat_events_in_progress: Vec<u64>,
    /// Per-session pinned JVM-side DFU static `final` `Codec`/`MapCodec` constants
    /// materialized by `decaf.rt.DfuCodecs.build(owner, name)` so repeated reads keep exact
    /// reference identity (`==`) under GC and are released when `State` drops.
    dfu_static_codecs: HashMap<(String, String), GlobalRef>,
    block_record_roots: HashMap<(&'static str, &'static str), i64>,
    /// Shim classes whose initializer has already run on the owning thread,
    /// outside any state borrow.
    initialized: HashSet<String>,
    /// The JVM class that carries each shim class's values, found once. A
    /// reference answer allocates from it on every call.
    carriers: HashMap<String, Carrier>,
    /// Parent-loader `JClass` global refs cached once per declared internal name for
    /// `is_instance_of`, avoiding repeated ~900 ns JNI `FindClass` calls on every return.
    jclasses: HashMap<String, GlobalRef>,
    /// Reusable empty `String[]` for `Path.of(String, String...)`.
    empty_string_array: Option<GlobalRef>,
    /// Cached `JFieldID`s for `decaf/rt/H`, found once per session.
    handle_fields: Option<HandleFields>,
    /// Cached `JMethodID`s for JDK primitive box unboxing, found once per session.
    unbox_methods: Option<UnboxMethods>,
    /// Classes and method IDs of the hot upcalls, found once per session.
    upcalls: Vec<Option<Cached>>,
    /// The refusals the verdict counts: one per refusal the host did not already count.
    pub refusals: Vec<String>,
    /// Every refusal raised to Java, in order, including the ones the host already counted
    /// (a placeholder's use, a counted opaque result). `Boundary.refusalCount`/`refusalAt`
    /// read this, so a stage guard sees a refusal the mod caught, while the verdict counts
    /// it once (`refusals` or the host's count). H2 (docs/hotspot/bridge.md, "Placeholders").
    pub raised: Vec<String>,
    /// How many of [`Self::raised`] mod threads raised.
    thread_raised: usize,
    /// The last call a mod thread counted or had refused, and which thread.
    pub(crate) thread_event: String,
    /// The mod command whose source is live now (`command_source.rs`).
    command: Option<command_source::Open>,
    constructor_counts: BTreeMap<String, usize>,
    /// O(1) running sum of `constructor_counts` so `unknown_count` never walks the map (S0-m1).
    constructor_counts_total: usize,
    /// Why the session's model state can no longer be trusted, once a panic unwound out of a
    /// call into it ([`State::poison`]). A panic in the model skips the interpreter's own
    /// bookkeeping on the way out (a failed class initialiser's rollback, the call depth,
    /// the stack walk), so every later native that would reach it refuses instead
    /// ([`retrying`]), and the launch's verdict cannot be clean.
    poisoned: Option<String>,
    /// The calls counted because of a poisoning, by key ([`POISONED_BY_JAR`],
    /// [`POISONED_BY_PANIC`], [`POISONED_LATER`]): in [`Self::unknown_calls`] and so in every
    /// verdict, the parity report's `counted_calls` and the embedder's host.
    poison_counts: BTreeMap<String, usize>,
    /// O(1) running sum of `poison_counts` so `unknown_count`/`poison_count` never walk the map (S0-m1).
    poison_counts_total: usize,
    /// Why a report's own read of the resolved jar was refused ([`State::read_jar`]): the
    /// facts it was reading are not reported, and the launch's verdict is `refused`.
    report_refused: Option<String>,
    /// The Java `String` each stored-field route last answered, by receiver handle (0 for a
    /// static field) and route: `(route, text, string)`. A read that answers the same text
    /// hands back the same object, as the field read does on the JVM. A receiver's entries
    /// leave with its handle (`handle_released`), so the table stays as large as the live
    /// receivers that were read.
    stored_strings: HashMap<i64, Vec<(i32, String, GlobalRef)>>,
    /// The Java `Double` each stored-double route last answered (`CustomValueImpl#getAsNumber()`),
    /// by receiver handle and route: `(route, bits, double)`.
    stored_doubles: HashMap<i64, Vec<(i32, u64, GlobalRef)>>,
    /// GameProfile components shared by the lives of each login on this server.
    player_profiles: HashMap<(u128, u32), player_identity::Profile>,
    block_items: block_items::References,
    /// H6 review round 2 (docs/hotspot/sandbox.md, "File streams"): the streams one of whose
    /// calls was counted, by marker, with the file each may write. What such a stream holds
    /// (its position, its buffer, whether it is open) is unknown, so every later call on it
    /// is counted too. A stream leaves when Java collects it; the set ends with the session.
    pub counted_streams: HashMap<String, Option<String>>,
    /// Realpack-r20: the audited Fabric API entrypoints' conditions for this session
    /// (`fabric_api_audit.rs`).
    pub(crate) fabric_api_audit: crate::fabric_api_audit::Session,
    /// M1: the counted calls [`State::changed_counts`] last answered from.
    named_counts: BTreeMap<String, usize>,
    /// This session's number among the sessions of the process. `FileStreams` keeps a
    /// stream's marker with it (`<session>|<marker>`), so a stand-in that outlives its
    /// session never reaches the next session's stream of the same number (review round 2:
    /// the phantom queue and the allocation numbers are per JVM, the tables per session).
    pub stream_session: u64,
    /// Stage 0 (`docs/hotspot/threads.md`): monotonic session ID and durable per-session ledger.
    report_sealed: bool,
    pub session_id: u64,
    pub ledger: Arc<std::sync::Mutex<SessionLedger>>,
}

/// Unified execution context key (Stage 1 of `docs/hotspot/threads.md`, B8, m21):
/// the innermost active `TaskWindow` (`Task(task_id)`) if any, else the Java thread
/// (`Thread(thread_key)`, where `0` is the dispatch thread).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExecContextId {
    Thread(u64),
    Task(u64),
}

/// An attributed off-thread refusal, bridge refusal, late post-close event, or teardown
/// diagnostic recorded in [`SessionLedger`] (Stage 1, B1''', B2, B3, M13', m6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttributedEvent {
    pub mod_ids: Vec<String>,
    pub stage: String,
    pub thread_name: String,
    pub reason: String,
    pub post_close: bool,
    /// A protocol count can return normally without ever raising a refusal.
    pub counted: bool,
}

/// Durable per-session ledger (Stage 0 + Stage 1 of `docs/hotspot/threads.md`).
///
/// Outlives `close_with_host` and `Installation::drop` via [`SESSIONS`], so late refusals or
/// counts from surviving threads route exclusively to their creating session (never dropped
/// and never bleeding into Session N+1).
#[derive(Debug)]
pub struct SessionLedger {
    pub session_id: u64,
    pub closed: bool,
    bound: bool,
    finished: bool,
    start_deadline: Option<std::time::Instant>,
    retired: bool,
    installation_cleanup_started: bool,
    supervision_error: Option<String>,
    /// What an embedded session's shutdown counted as outliving it, or why it failed
    /// (`owner_shutdown`). `None` until then, and after a clean shutdown.
    shutdown_note: Option<String>,
    pub teardown_in_progress: bool,
    // None covers the entire multi-session interval. CLI targets only workers
    // of the quiescent pools it is shutting down, even inside a task window.
    teardown_targets: Option<HashSet<u64>>,
    /// Per-execution-context refusal windows read by `Boundary.refusalCount()` / `refusalAt(int)` (B8).
    pub context_refusals: HashMap<ExecContextId, Vec<String>>,
    // Unlike the per-task windows, a registry observation must survive
    // destructive reads, task completion and off-thread refusals.
    registry_window: Option<Arc<AtomicBool>>,
    // A rejected task can be running inline on the dispatch thread. We have no
    // route or receiver at context_refusal, so it could have attempted a reload.
    weapon_context: Option<Arc<AtomicBool>>,
    /// Some call was refused, on any thread. Never cleared (`registry_views.rs`).
    refused: bool,
    /// Per-execution-context counted-call totals read by `Counted.total()` (B8).
    pub context_counted: HashMap<ExecContextId, u64>,
    /// Attributed off-thread refusals raised during the active session.
    pub off_thread_refusals: Vec<AttributedEvent>,
    /// Attributed off-thread counted calls: `(sorted_mod_ids, key) -> count`.
    pub off_thread_counts: BTreeMap<(Vec<String>, String), usize>,
    /// Attributed off-thread `Bridge` refusals (`Fail::OffThreadBridge` / bound-worker `WrongThread`).
    pub off_thread_bridge_refusals: Vec<AttributedEvent>,
    /// Post-close late events arriving after `close_with_host` / `Installation::drop` (B1''', B2).
    pub late_events: Vec<AttributedEvent>,
    /// Events raised specifically during cooperative teardown (`teardown_in_progress == true`, m6).
    pub teardown_diagnostics: Vec<AttributedEvent>,
    /// Outside-context refusals (`Fail::WrongThread` / `Fail::Inactive` / `Fail::OffThreadBridge`).
    pub outside_context_refusals: usize,
    /// Reentrant bridge refusals (`Fail::Reentrant`) for this session.
    pub reentrant_refusals: usize,
    /// What the report says beside the counts (`launch_notes.rs`).
    notes: launch_notes::Notes,
}

impl SessionLedger {
    fn registry_window(&mut self) -> Arc<AtomicBool> {
        Arc::clone(
            self.registry_window
                .get_or_insert_with(|| Arc::new(AtomicBool::new(true))),
        )
    }

    fn close_weapon_context(&mut self) {
        if let Some(valid) = self.weapon_context.take() {
            valid.store(false, Ordering::Release);
        }
    }

    fn close_registry_window(&mut self) {
        if !std::mem::replace(&mut self.refused, true) {
            registry_views::changed();
        }
        if let Some(valid) = self.registry_window.take() {
            valid.store(false, Ordering::Release);
        }
    }

    fn teardown_diagnostic(&self) -> bool {
        self.teardown_in_progress
            && self.teardown_targets.as_ref().is_none_or(|targets| {
                WORKER_BINDING.with(|slot| {
                    slot.borrow().as_ref().is_some_and(|b| {
                        b.session_id == self.session_id && targets.contains(&b.thread_key)
                    })
                })
            })
    }

    fn new(session_id: u64) -> Self {
        Self {
            session_id,
            closed: false,
            bound: false,
            finished: false,
            start_deadline: None,
            retired: false,
            installation_cleanup_started: false,
            supervision_error: None,
            shutdown_note: None,
            teardown_in_progress: false,
            teardown_targets: None,
            context_refusals: HashMap::new(),
            registry_window: None,
            weapon_context: None,
            refused: false,
            context_counted: HashMap::new(),
            off_thread_refusals: Vec::new(),
            off_thread_counts: BTreeMap::new(),
            off_thread_bridge_refusals: Vec::new(),
            late_events: Vec::new(),
            teardown_diagnostics: Vec::new(),
            outside_context_refusals: 0,
            reentrant_refusals: 0,
            notes: Default::default(),
        }
    }
}

/// Process-wide durable ledger registry keyed by `session_id` (Stage 1, B1''', B2).
/// Closed ledgers remain reachable so surviving threads always route late events to their
/// creating session rather than dropping them or polluting Session N+1.
static SESSIONS: LazyLock<std::sync::Mutex<HashMap<u64, Arc<std::sync::Mutex<SessionLedger>>>>> =
    LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Grace-free JVM poison gate for Session N+1 (Stage 1, B1''', B2, M5): set when a closing
/// session had any unjoined non-quiescent supervised thread. Once set, [`try_install`] refuses
/// to open any further session in this JVM process.
static JVM_POISONED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Look up a session's durable ledger by `session_id` (even after close).
pub fn ledger_for_session(session_id: u64) -> Option<Arc<std::sync::Mutex<SessionLedger>>> {
    SESSIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&session_id)
        .cloned()
}

/// Record that the JVM is poisoned against opening Session N+1 (grace-free, B1''', M5).
pub fn mark_jvm_poisoned(reason: String) {
    let mut slot = JVM_POISONED.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = Some(reason);
    }
}

/// Why the JVM is poisoned against opening Session N+1, if it is.
pub fn jvm_poisoned() -> Option<String> {
    JVM_POISONED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// The next [`State::stream_session`].
static STREAM_SESSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A queued NeoForge deferred-work entry: its `CompletableFuture` and the JDK `AsyncRun`/
/// `AsyncSupply` `Runnable` captured by `Lifecycle.createDeferredWork`.
pub struct DeferredPin {
    pub future: GlobalRef,
    pub runner: GlobalRef,
}

struct ModelPin {
    value: Value,
    object: GlobalRef,
}

/// The `ServerPlayer` object a player's current life crossed as ([`State::player_pins`]).
#[allow(
    dead_code,
    reason = "hand-off API (bridge.md, r22): the in-game embedder calls it; tests drive it here"
)]
struct PlayerPin {
    /// The life's handle key, `game/player/<uuid>/<session>.<life>[/<id>]`.
    key: String,
    /// The key's (session, life): the newest this player had, which a pin never goes back from.
    life: (u32, u32),
    /// The object, until the player leaves ([`State::player_left`]).
    object: Option<GlobalRef>,
}

/// A shim class and the JVM's handle for the class that carries its values.
struct Carrier {
    class: String,
    jclass: GlobalRef,
    /// Set only after checking the pinned MutableComponent.style field.
    style_field: bool,
}

pub struct Backend {
    pub host_calls: u64,
    next_object: usize,
    /// H4's model session: the interpreter's heap, class state and clocks, kept
    /// across native calls. It owns the host.
    session: Option<HostSession>,
    /// How many routes the table held when the session opened. A route linked
    /// since then closes and reopens the session at the next model call, as a
    /// table that bound every route eagerly did (`State::ensure_models_bound`).
    bound: usize,
    pub neoforge_jar: Option<Arc<NativeJar>>,
    host_only: bool,
    pub(crate) game_effects: crate::game_file_effects::Active,
    /// What the bootstrap pass did to the files, while it waits (`bootstrap_hold.rs`).
    hold: bootstrap_hold::Hold,
    /// Java-created builder identities admitted at the constructor's own linkage.
    /// No Java references are retained here. Releasing a handle removes its key.
    raw_component_builders: HashSet<String>,
    /// `PoiTypes`' map may hold states `poi_types.rs` has no entry for. Never cleared.
    poi_map_exposed: bool,
    /// The boxed call being answered is one `poi_types.rs` may answer whole, so whether it
    /// exposes the map is decided when it was not (`State::boxed_answer`).
    poi_register_open: bool,
    /// The boxed call being answered is a block constructor under a `registerDefaultState`
    /// handler, and whether its default writes count is not known yet (`State::boxed_answer`).
    default_writes_open: Option<(Value, MethodRef, hotspot_api::blocks::BlockHooks)>,
    /// A mod stored `PoiTypes.TYPE_BY_STATE` itself, so a `put` may do anything. Never cleared.
    poi_map_replaced: bool,
    /// Something may have taken an id out of a registry (`registry_keys.rs`). Never cleared.
    registry_keys_exposed: bool,
    /// What the session may have written to the block registry unseen (`registry_views.rs`).
    registry_writes: registry_views::Writes,
    /// Something may have replaced the brush's dispenser behavior (`dispenser.rs`). Never cleared.
    brush_behavior_exposed: bool,
    /// The boxed call being answered registers a dispenser behavior, and its item is not known yet
    /// (`State::boxed_answer`).
    brush_register_open: bool,
    /// Something may have changed BEEHIVE's `validBlocks` unseen (`valid_blocks.rs`). Never cleared.
    valid_blocks_unseen: bool,
    /// Something may have changed the beacon's effect tables unseen (`beacon_effects.rs`). Never
    /// cleared.
    beacon_effects_unseen: bool,
    /// Something may have changed the villagers' gifts unseen (`villager_gifts.rs`). Never cleared.
    villager_gifts_unseen: bool,
    /// The boxed call being answered is an `addValidBlock`, and its receiver is not known to be
    /// another type (`State::boxed_answer`).
    valid_block_add_open: bool,
    /// Something called `BlockFamilies.familyBuilder`, so its map may hold families
    /// `block_enums.rs` does not know. Never cleared.
    block_family_added: bool,
    /// The shim classes, to tell an object the JVM allocated from one.
    facts: Arc<Facts>,
}

static STATE: Locked<State> = Locked::new(None);
/// Active session facts mirror protected by a short-held `std::sync::Mutex` (separate from
/// `STATE`, so `Carriers.isShimClass` and `Carriers.shimDeclaresMethod` can inspect `Facts`
/// while `STATE` is locked without deadlocking).
static ACTIVE_FACTS: std::sync::Mutex<Option<Arc<Facts>>> = std::sync::Mutex::new(None);
/// Monotonic epoch bumped on every `install`, `Installation::drop`, and `scope` exit so
/// `Carriers.CACHE` and `Carriers.NAME_OWNERS` clear whenever a new session installs different
/// `Facts` on the same JVM.
static FACTS_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Handle to the active JVM recorded by [`register_on`], used by [`install`] to clear
/// `Bridge.IDS`/`OBJECTS`/`NAMED` even when a caller installs a new session without [`scope`].
static BRIDGE_VM: std::sync::Mutex<Option<jni::JavaVM>> = std::sync::Mutex::new(None);

fn reset_java_handles() {
    let vm = BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
    let Some(vm) = vm.as_ref() else {
        return;
    };
    if let Ok(mut env) = vm.get_env() {
        // m1: the caller's pending exception survives (a JNI call with one pending is illegal,
        // and the clear below used to swallow it before `sync_dispatch_thread` could see it).
        set_aside_pending(&mut env, |env| {
            if let Ok(bridge_cls) = env.find_class("decaf/rt/Bridge") {
                let _ = env.call_static_method(&bridge_cls, "resetHandles", "()V", &[]);
                let _ = env.delete_local_ref(bridge_cls);
            }
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
        });
    }
}

/// Run `f` with no Java exception pending, then throw again the one the caller had left
/// pending, if any (the same object). `f` must leave none of its own pending.
pub(crate) fn set_aside_pending<T>(env: &mut JNIEnv, f: impl FnOnce(&mut JNIEnv) -> T) -> T {
    let pending = match env.exception_occurred() {
        Ok(thrown) if !thrown.is_null() => {
            let _ = env.exception_clear();
            Some(thrown)
        }
        _ => None,
    };
    let result = f(env);
    if let Some(thrown) = pending {
        let _ = env.throw(&thrown);
        let _ = env.delete_local_ref(thrown);
    }
    result
}

/// Tell Java the session's dispatch thread (`Bridge.bindDispatchThread`, which also names it,
/// M23, then `ModThreads.onSessionOpen`, Stage 1 supervision) for `Some(session_id)`, or that
/// the session closed (`Bridge.clearDispatchThread`, which restores the name) for `None`.
///
/// A Java exception the caller left pending is the caller's: it is taken, the calls run, and
/// it is thrown again, so neither the bind nor the restore is skipped (m1/m4 of the Stage 0
/// follow-up review; S0-m3 had skipped both, which opened a session with the thread still
/// named `"Thread-N"` and `Bridge.dispatchThread` null). `Err` when a Java call itself
/// failed: [`install`] then poisons the session rather than run it half-bound. No VM bridge
/// registered (unit tests that never start Java) is `Ok`.
fn sync_dispatch_thread(session_id: Option<u64>) -> Result<(), String> {
    let vm = BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
    let Some(vm) = vm.as_ref() else {
        return Ok(());
    };
    let method = if session_id.is_some() {
        "Bridge.bindDispatchThread"
    } else {
        "Bridge.clearDispatchThread"
    };
    let mut env = vm
        .get_env()
        .map_err(|e| format!("{method}: thread not attached: {e}"))?;
    set_aside_pending(&mut env, |env| dispatch_thread_calls(env, session_id))?;
    if let Some(ledger) = session_id.and_then(ledger_for_session) {
        ledger.lock().unwrap_or_else(|e| e.into_inner()).bound = true;
    }
    Ok(())
}

/// The Java half of [`sync_dispatch_thread`], run with no exception pending. Any exception a
/// call throws is cleared here and reported as `Err`; on bind, `ModThreads.onSessionOpen` runs
/// only after `Bridge.bindDispatchThread` succeeded.
fn dispatch_thread_calls(env: &mut JNIEnv, session_id: Option<u64>) -> Result<(), String> {
    fn call(
        env: &mut JNIEnv,
        class: &str,
        method: &str,
        sig: &str,
        args: &[JValue],
    ) -> Result<(), String> {
        let called = match env.find_class(class) {
            Ok(cls) => {
                let called = env.call_static_method(&cls, method, sig, args);
                let _ = env.delete_local_ref(cls);
                called.map(|_| ())
            }
            Err(e) => Err(e),
        };
        let threw = env.exception_check().unwrap_or(true);
        if threw {
            let _ = env.exception_clear();
        }
        match called {
            Ok(()) if !threw => Ok(()),
            Ok(()) => Err(format!("{class}.{method} threw")),
            Err(e) => Err(format!("{class}.{method}: {e}")),
        }
    }
    match session_id {
        Some(sid) => {
            call(env, "decaf/rt/Bridge", "bindDispatchThread", "()V", &[])?;
            call(
                env,
                "decaf/rt/sandbox/ModThreads",
                "onSessionOpen",
                "(J)V",
                &[JValue::Long(sid as i64)],
            )
        }
        None => call(env, "decaf/rt/Bridge", "clearDispatchThread", "()V", &[]),
    }
}

/// [`sync_dispatch_thread`]`(None)` at close. A failure there can only leave the thread's
/// Java name unrestored (the session is already closing), so it is reported, not raised.
fn clear_dispatch_thread() {
    if let Err(why) = sync_dispatch_thread(None) {
        mark_jvm_poisoned(why.clone());
        eprintln!("decaf: {why}");
    }
}

/// Missing backend after a failed reopen or collection point.
const MODEL_SESSION_LOST: &str =
    "decaf: model session lost (failed reopen or collection point); bridge session poisoned";

/// The session lock.
///
/// The owner thread holds it for the whole of each native call, which can be a model call of
/// many microseconds, while Java's handle reaper waits on it to release a handle. A waiter spins
/// for about a microsecond, which catches the gap between two short calls of an owner calling in
/// a loop, and then parks until the holder releases it (H9, docs/hotspot/scale.md item 9: the
/// spin-then-yield wait this replaces burned up to a core for as long as a call ran).
///
/// The uncontended path is what it was: taking the lock is one atomic exchange and releasing it
/// a plain store, plus one relaxed load to see whether anyone is parked (`bench::lock_ns`).
/// Because that load is not ordered after the store, a release can miss a waiter that was
/// parking at that instant; a parked waiter therefore also wakes after [`PARK_LIMIT`] and looks
/// again, so a missed wakeup delays it by at most that, and never loses the lock.
struct Locked<T> {
    held: AtomicBool,
    /// Waiters that registered to park. Read on every release.
    parked: AtomicUsize,
    /// The parked waiters, for the release to wake. Taken only on the slow paths.
    waiters: std::sync::Mutex<Vec<std::thread::Thread>>,
    value: std::cell::UnsafeCell<Option<T>>,
}

/// Spins before a waiter parks. A `spin_loop` hint is tens of cycles, so this is about a
/// microsecond.
const SPINS_BEFORE_PARK: u32 = 128;
/// The longest a parked waiter sleeps before it looks at the lock again (see [`Locked`]).
const PARK_LIMIT: std::time::Duration = std::time::Duration::from_millis(1);

// SAFETY: the value is reached only by the thread that holds `held`.
unsafe impl<T: Send> Sync for Locked<T> {}

impl<T> Locked<T> {
    const fn new(value: Option<T>) -> Self {
        Self {
            held: AtomicBool::new(false),
            parked: AtomicUsize::new(0),
            waiters: std::sync::Mutex::new(Vec::new()),
            value: std::cell::UnsafeCell::new(value),
        }
    }

    fn try_take(&self) -> bool {
        !self.held.swap(true, Ordering::Acquire)
    }

    fn try_lock(&self) -> Option<Guard<'_, T>> {
        // Dropping a guard unlocks the cell, so only the successful caller may create one.
        self.try_take().then(|| Guard(self))
    }

    fn lock(&self) -> Guard<'_, T> {
        if self.try_take() {
            return Guard(self);
        }
        self.lock_contended();
        Guard(self)
    }

    #[cold]
    #[inline(never)]
    fn lock_contended(&self) {
        let mut spins = 0u32;
        loop {
            // Read before exchanging, so a spinning waiter does not keep taking
            // the cache line from the holder.
            if !self.held.load(Ordering::Relaxed) && self.try_take() {
                return;
            }
            if spins < SPINS_BEFORE_PARK {
                spins += 1;
                std::hint::spin_loop();
                continue;
            }
            let me = std::thread::current();
            self.waiters_list().push(me.clone());
            self.parked.fetch_add(1, Ordering::SeqCst);
            // Registered first, then looked again. A release usually sees `parked` and
            // unparks this thread, and an unpark that comes before the park makes the
            // park return at once. The release's relaxed load can miss the count, so
            // the park is bounded by `PARK_LIMIT`, which caps a missed wake.
            let taken = self.try_take();
            if !taken {
                std::thread::park_timeout(PARK_LIMIT);
            }
            self.parked.fetch_sub(1, Ordering::SeqCst);
            let mut waiters = self.waiters_list();
            if let Some(at) = waiters.iter().position(|t| t.id() == me.id()) {
                waiters.swap_remove(at);
            }
            drop(waiters);
            if taken {
                return;
            }
            // Spin a little again: a woken waiter often finds the lock just
            // taken by an owner that calls in a loop.
            spins = SPINS_BEFORE_PARK / 2;
        }
    }

    fn waiters_list(&self) -> std::sync::MutexGuard<'_, Vec<std::thread::Thread>> {
        self.waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn unlock(&self) {
        self.held.store(false, Ordering::Release);
        if self.parked.load(Ordering::Relaxed) != 0 {
            self.wake();
        }
    }

    #[cold]
    #[inline(never)]
    fn wake(&self) {
        for waiter in self.waiters_list().iter() {
            waiter.unpark();
        }
    }
}

struct Guard<'a, T>(&'a Locked<T>);

impl<T> Guard<'_, T> {
    fn as_ref(&self) -> &Option<T> {
        // SAFETY: the guard holds the lock.
        unsafe { &*self.0.value.get() }
    }

    fn as_mut(&mut self) -> &mut Option<T> {
        // SAFETY: the guard holds the lock.
        unsafe { &mut *self.0.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.0.unlock();
    }
}

const QUIESCED: u8 = 0;
const STARTING_OR_CLOSING: u8 = 1;
const ACTIVE: u8 = 2;
static LIFECYCLE: AtomicU8 = AtomicU8::new(QUIESCED);
static NEXT_SESSION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Active (or most recently closed) session's durable ledger (Stage 0, dispatch-only routing).
static CURRENT_LEDGER: std::sync::Mutex<Option<Arc<std::sync::Mutex<SessionLedger>>>> =
    std::sync::Mutex::new(None);

/// Whether the installed session is poisoned ([`State::poisoned`]), for the `call` native's
/// fast paths, which borrow no state. Set from the session's own poisoning, when a session is
/// installed.
static SESSION_POISONED: AtomicBool = AtomicBool::new(false);
const COMPRESSED_CODEC: &str = "net/minecraft/util/ExtraCodecs$2";
const UTIL: &str = "net/minecraft/util/Util";
const INDEX_LOOKUP_DESCRIPTOR: &str = "(Ljava/util/List;)Ljava/util/function/ToIntFunction;";
const STRUCTURE_SET_ELEMENT: &str = "net/minecraft/world/level/levelgen/structure/StructureSet#DIRECT_CODECLcom/mojang/serialization/Codec;";
const INDEX_LOOKUP_MEMBER: &str =
    "net/minecraft/util/Util#createIndexLookup(Ljava/util/List;)Ljava/util/function/ToIntFunction;";
const MAKE_SUPPLIER: &str = "(Ljava/util/function/Supplier;)Ljava/lang/Object;";
const MAKE_CONSUMER: &str = "(Ljava/lang/Object;Ljava/util/function/Consumer;)Ljava/lang/Object;";

/// A route the `call` native answers in Java, with no bridge state borrowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fast {
    /// 26.3's `Util.make(Supplier)` (`consumer: false`) or `Util.make(T, Consumer)`, run as
    /// its Java trampoline ([`util_make`]).
    UtilMake { consumer: bool },
    /// A live Java Function, with the original argument and fallback.
    MapOrDefault,
    /// `MutableComponent.withStyle(UnaryOperator)`, or a member of a click or hover event a mod
    /// made ([`chat_events`]).
    Chat(chat_events::FastChat),
    /// A `ListTag` member run on the shim's own Java list ([`list_tag`]).
    ListTag(ListOp),
    /// A `CompoundTag` member run on the shim's own Java map, by its [`COMPOUND_TAG_OPS`]
    /// number ([`compound_tag`]).
    CompoundTag(jint),
    /// A `GsonHelper` read run on the caller's own Gson tree, by its [`GSON_READ_OPS`] number
    /// ([`gson_read`]).
    GsonRead(jint),
    /// A Fabric attachment holder member or `AttachmentRegistry.create*`, which run a mod's
    /// lambdas (`attachment_targets`).
    Attachment(attachment_targets::FastAttachment),
    /// Fabric's registration of a mod's identified reload listener ([`reload_listeners`]).
    Reload(reload_listeners::FastReload),
    /// The list of weapon files a server starting listener reads, or one of the files
    /// ([`weapon_files`]).
    Weapon(weapon_files::FastWeapon),
    /// `CommandSourceStack.sendSuccess`, whose supplier is Java ([`command_source::send_success`]).
    SendSuccess,
}

/// The routes the `call` native answers in Java ([`Fast`]): the declared rows [`install`]
/// finds, and each alias [`alias`] links to one of them (a mod's subclass of the non-final
/// `Util` calling `make` through its own name, r21 review F6.4, as `ListTag`'s
/// `CollectionTag` aliases). Empty when no session is installed.
static FAST_ROUTES: RwLock<Vec<(i32, Fast)>> = RwLock::new(Vec::new());

/// 4096-bit lock-free bloom filter guarding [`FAST_ROUTES`]: rejects >99.8% of non-fast
/// boxed calls with a single `AtomicU64::load(Acquire)` and no `RwLock` or linear scan.
static FAST_ROUTES_BLOOM: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];

#[inline]
fn fast_bloom_slot(id: i32) -> (usize, u64) {
    let h = (id as u32).wrapping_mul(0x9E37_79B9);
    let word = (h >> 26) as usize;
    let mask = (1u64 << ((h >> 20) & 63)) | (1u64 << ((h >> 14) & 63));
    (word, mask)
}

fn fast_routes_set(routes: Vec<(i32, Fast)>) {
    let mut guard = FAST_ROUTES.write().unwrap_or_else(|e| e.into_inner());
    let mut bits = [0u64; 64];
    for &(id, _) in &routes {
        let (word, mask) = fast_bloom_slot(id);
        bits[word] |= mask;
    }
    *guard = routes;
    for (slot, value) in FAST_ROUTES_BLOOM.iter().zip(bits) {
        slot.store(value, Ordering::Release);
    }
}

fn fast_routes_clear() {
    let mut guard = FAST_ROUTES.write().unwrap_or_else(|e| e.into_inner());
    for slot in &FAST_ROUTES_BLOOM {
        slot.store(0, Ordering::Release);
    }
    guard.clear();
}

fn fast_routes_push(id: i32, fast: Fast) {
    let mut guard = FAST_ROUTES.write().unwrap_or_else(|e| e.into_inner());
    if !guard.iter().any(|&(route, _)| route == id) {
        guard.push((id, fast));
        let (word, mask) = fast_bloom_slot(id);
        FAST_ROUTES_BLOOM[word].fetch_or(mask, Ordering::Release);
    }
}

/// The calls that make a `ResourceKey` which a later `EntityType$Builder.build` may need.
const KEY_CALLS: [(&str, &str, &str); 2] = [
    (
        block_items::RESOURCE_KEY,
        "create",
        hotspot_api::RESOURCE_KEY_CREATE,
    ),
    (
        "net/minecraft/world/entity/EntityType$Builder",
        "build",
        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
    ),
];
/// No route has this id.
const NO_ROUTE: i32 = i32::MIN;
/// The installed session's routes for [`KEY_CALLS`].
static KEY_ROUTES: [AtomicI32; 2] = [AtomicI32::new(NO_ROUTE), AtomicI32::new(NO_ROUTE)];
/// One of them was refused before it had the state, so the host knows nothing of it: a call from
/// a worker, or one inside another call.
static KEY_CALL_MISSED: AtomicBool = AtomicBool::new(false);

fn key_call_missed() -> bool {
    KEY_CALL_MISSED.load(Ordering::Acquire)
}

fn note_missed_call(id: i32) {
    if KEY_ROUTES
        .iter()
        .any(|route| route.load(Ordering::Acquire) == id)
    {
        KEY_CALL_MISSED.store(true, Ordering::Release);
    }
}

/// Whether the game made a key in a `ResourceKey.create` that failed with `fail` here. It makes
/// none when it throws for a null registry, and an unfinished call runs again.
fn refused_key_create(r: &MethodRef, fail: &Fail) -> bool {
    hotspot_api::resource_key_create(r)
        && !matches!(fail, Fail::NullRegistry | Fail::Initialize(_))
        && !matches!(fail, Fail::Throw { class, .. } if class == "java/lang/NullPointerException")
}
const LIST_TAG: &str = "net/minecraft/nbt/ListTag";
const COMPOUND_TAG: &str = "net/minecraft/nbt/CompoundTag";
const COMPOUND_TAGS_RUNTIME: &str = "decaf/rt/CompoundTags";

/// The `CompoundTag` members `decaf.rt.CompoundTags` runs, with its number for each.
const COMPOUND_TAG_OPS: &[(&str, &str, jint)] = &[
    ("<init>", "()V", 0),
    ("<init>", "(Ljava/util/Map;)V", 1),
    ("copy", "()Lnet/minecraft/nbt/CompoundTag;", 2),
    ("copy", "()Lnet/minecraft/nbt/Tag;", 2),
    ("contains", "(Ljava/lang/String;)Z", 3),
    ("get", "(Ljava/lang/String;)Lnet/minecraft/nbt/Tag;", 4),
    (
        "put",
        "(Ljava/lang/String;Lnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;",
        5,
    ),
    ("remove", "(Ljava/lang/String;)Lnet/minecraft/nbt/Tag;", 6),
    ("size", "()I", 7),
    ("isEmpty", "()Z", 8),
    ("getBooleanOr", "(Ljava/lang/String;Z)Z", 9),
    ("getIntOr", "(Ljava/lang/String;I)I", 9),
    (
        "getStringOr",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        9,
    ),
    ("putInt", "(Ljava/lang/String;I)V", own_tag_ints::PUT_INT),
];

const GSON_HELPER: &str = "net/minecraft/util/GsonHelper";
const GSON_READS_RUNTIME: &str = "decaf/rt/GsonReads";

/// The static `GsonHelper` members `decaf.rt.GsonReads` runs, with its number for each. Their
/// 26.3 bodies call only Gson, Commons Lang and each other.
const GSON_READ_OPS: &[(&str, &str, jint)] = &[
    (
        "getAsString",
        "(Lcom/google/gson/JsonObject;Ljava/lang/String;)Ljava/lang/String;",
        0,
    ),
    (
        "getAsJsonObject",
        "(Lcom/google/gson/JsonObject;Ljava/lang/String;)Lcom/google/gson/JsonObject;",
        1,
    ),
    (
        "getAsJsonArray",
        "(Lcom/google/gson/JsonObject;Ljava/lang/String;)Lcom/google/gson/JsonArray;",
        2,
    ),
    (
        "convertToJsonObject",
        "(Lcom/google/gson/JsonElement;Ljava/lang/String;)Lcom/google/gson/JsonObject;",
        3,
    ),
];

/// One `ListTag` member whose 26.3 body is a single call on its `private final List list`
/// field (`javap -c -p net.minecraft.nbt.ListTag`, server jar), so running that call on the
/// shim's own list is the game's code. [`list_tag`] has each body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListOp {
    /// `ListTag(List)`: `super(); this.list = list;`. The shim's prologue already ran
    /// `AbstractList()` (`ListTag()` is `this(new ArrayList())`).
    Init,
    Size,
    IsEmpty,
    /// `get(int)`, and its bridge `get(int)Object`: `(Tag) list.get(i)`.
    Get,
    /// `set(int, Tag)`: `(Tag) list.set(i, t)`. `checked`: the bridge `set(int, Object)`,
    /// which casts its argument to `Tag` first.
    Set {
        checked: bool,
    },
    /// `add(int, Tag)`: `list.add(i, t)`. `checked`: the bridge `add(int, Object)`, which
    /// `AbstractList.add(E)` calls.
    Add {
        checked: bool,
    },
    /// `addTag(int, Tag)`: `list.add(i, t); return true;`.
    AddTag,
    /// `setTag(int, Tag)`: `list.set(i, t); return true;` (no cast on the old element).
    SetTag,
    /// `remove(int)`, and its bridge: `(Tag) list.remove(i)`.
    Remove,
    Clear,
    /// `hashCode()`: `list.hashCode()`.
    HashCode,
    /// `equals(Object)`: `this == o || o instanceof ListTag t && Objects.equals(list, t.list)`.
    Equals,
    /// `toString()`: `StringTagVisitor.visitList(this)`, which for a list of `size() == 0`
    /// builds `"[]"`. A non-empty list's text needs each element's own visitor, so it goes
    /// to the host as before.
    ToString,
}

const LIST_TAG_OPS: &[(&str, &str, ListOp)] = &[
    ("<init>", "(Ljava/util/List;)V", ListOp::Init),
    ("size", "()I", ListOp::Size),
    ("isEmpty", "()Z", ListOp::IsEmpty),
    ("get", "(I)Lnet/minecraft/nbt/Tag;", ListOp::Get),
    ("get", "(I)Ljava/lang/Object;", ListOp::Get),
    (
        "set",
        "(ILnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;",
        ListOp::Set { checked: false },
    ),
    (
        "set",
        "(ILjava/lang/Object;)Ljava/lang/Object;",
        ListOp::Set { checked: true },
    ),
    (
        "add",
        "(ILnet/minecraft/nbt/Tag;)V",
        ListOp::Add { checked: false },
    ),
    (
        "add",
        "(ILjava/lang/Object;)V",
        ListOp::Add { checked: true },
    ),
    ("addTag", "(ILnet/minecraft/nbt/Tag;)Z", ListOp::AddTag),
    ("setTag", "(ILnet/minecraft/nbt/Tag;)Z", ListOp::SetTag),
    ("remove", "(I)Lnet/minecraft/nbt/Tag;", ListOp::Remove),
    ("remove", "(I)Ljava/lang/Object;", ListOp::Remove),
    ("clear", "()V", ListOp::Clear),
    ("hashCode", "()I", ListOp::HashCode),
    ("equals", "(Ljava/lang/Object;)Z", ListOp::Equals),
    ("toString", "()Ljava/lang/String;", ListOp::ToString),
];

/// The declared rows of 26.3's callback helpers and of [`LIST_TAG_OPS`] in `routes`, and of
/// [`GSON_READ_OPS`] and `sendSuccess` on the pinned Fabric surface (`pinned`).
fn fast_routes(routes: &Routes, pinned: bool) -> Vec<(i32, Fast)> {
    let make = [(MAKE_SUPPLIER, false), (MAKE_CONSUMER, true)]
        .into_iter()
        .filter_map(|(descriptor, consumer)| {
            routes
                .declared(UTIL, "make", descriptor)
                .filter(|&id| routes.get(id).is_some_and(|r| r.kind == RouteKind::Static))
                .map(|id| (id, Fast::UtilMake { consumer }))
        });
    let list_tag = LIST_TAG_OPS.iter().filter_map(|&(name, descriptor, op)| {
        routes
            .declared(LIST_TAG, name, descriptor)
            .map(|id| (id, Fast::ListTag(op)))
    });
    let compound_tag = COMPOUND_TAG_OPS
        .iter()
        .filter_map(|&(name, descriptor, op)| {
            routes
                .declared(COMPOUND_TAG, name, descriptor)
                .map(|id| (id, Fast::CompoundTag(op)))
        });
    let gson_read =
        GSON_READ_OPS
            .iter()
            .filter(move |_| pinned)
            .filter_map(|&(name, descriptor, op)| {
                routes
                    .declared(GSON_HELPER, name, descriptor)
                    .filter(|&id| routes.get(id).is_some_and(|r| r.kind == RouteKind::Static))
                    .map(|id| (id, Fast::GsonRead(op)))
            });
    // The chat rows are for the pinned surface only too.
    let chat = chat_events::fast_rows(routes)
        .into_iter()
        .filter(|_| pinned)
        .map(|(id, op)| (id, Fast::Chat(op)));
    let gson_read = gson_read.chain(chat);
    let map_or_default = routes
        .declared(
            "net/minecraft/Optionull",
            "mapOrDefault",
            "(Ljava/lang/Object;Ljava/util/function/Function;Ljava/lang/Object;)Ljava/lang/Object;",
        )
        .filter(|&id| routes.get(id).is_some_and(|r| r.kind == RouteKind::Static))
        .map(|id| (id, Fast::MapOrDefault));
    let attachments = attachment_targets::fast_rows(routes)
        .into_iter()
        .map(|(id, op)| (id, Fast::Attachment(op)));
    let reloads = reload_listeners::fast_rows(routes)
        .into_iter()
        .filter(|_| pinned)
        .map(|(id, op)| (id, Fast::Reload(op)));
    let weapons = weapon_files::fast_rows(routes)
        .into_iter()
        .filter(|_| pinned)
        .map(|(id, op)| (id, Fast::Weapon(op)));
    let send_success = routes
        .declared(
            command_source::COMMAND_SOURCE,
            "sendSuccess",
            horizon_native_java::brigadier::SEND_SUCCESS,
        )
        .filter(|&id| pinned && routes.get(id).is_some_and(|r| r.kind == RouteKind::Virtual))
        .map(|id| (id, Fast::SendSuccess));
    make.chain(list_tag)
        .chain(compound_tag)
        .chain(gson_read)
        .chain(map_or_default)
        .chain(attachments)
        .chain(reloads)
        .chain(weapons)
        .chain(send_success)
        .collect()
}

#[inline]
fn fast_route(id: i32) -> Option<Fast> {
    let (word, mask) = fast_bloom_slot(id);
    if FAST_ROUTES_BLOOM[word].load(Ordering::Acquire) & mask != mask {
        return None;
    }
    FAST_ROUTES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|&&(route, _)| route == id)
        .map(|&(_, fast)| fast)
}

fn fast_route_count() -> usize {
    FAST_ROUTES.read().unwrap_or_else(|e| e.into_inner()).len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThreadContext {
    Outside,
    Ready,
    InCall,
}

/// Stage 1 (m1, m21): immutable per-worker binding recorded on first supervised native call.
#[derive(Clone, Debug)]
struct WorkerBinding {
    session_id: u64,
    thread_key: u64,
    mod_ids: Vec<String>,
    stage: String,
    thread_name: String,
}

/// Stage 1 (B8, M15): one pushed `TaskWindow` frame on the calling thread's stack.
#[derive(Clone, Debug)]
struct TaskFrame {
    session_id: u64,
    task_id: u64,
    mod_ids: Vec<String>,
    stage: String,
    thread_name: String,
}

thread_local! {
    static THREAD_CONTEXT: Cell<ThreadContext> = const { Cell::new(ThreadContext::Outside) };
    /// Set while a `Refused` that reports a call the host already counted is
    /// constructed, so its constructor does not log a second count.
    static ALREADY_COUNTED: Cell<bool> = const { Cell::new(false) };
    // Only while this thread owns STATE. Keep the pre-borrow admission context
    // so an unbound JVM callback cannot be mistaken for dispatch.
    static STATE_CALL: Cell<Option<(u64, ThreadContext)>> = const { Cell::new(None) };
    static DEFERRED_REFUSALS: Cell<Vec<Refusal>> = const { Cell::new(Vec::new()) };
    /// Fast-path dispatch-thread counted-call total `(session_id, count)` when outside any
    /// `TaskWindow` (Stage 0 + Stage 1 B8).
    static THREAD_COUNTED_CALLS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// Stage 1 (m1, m21): immutable worker binding `(session_id, thread_key, mod_ids, stage)`.
    static WORKER_BINDING: RefCell<Option<WorkerBinding>> = const { RefCell::new(None) };
    /// Stage 1 (B8, M15): innermost active `TaskWindow` stack on the current OS thread.
    static TASK_WINDOW_STACK: RefCell<Vec<TaskFrame>> = const { RefCell::new(Vec::new()) };
}

/// Current unified execution context (`Task(top)` if inside a `TaskWindow`, else `Thread(key)`).
pub fn current_exec_context() -> ExecContextId {
    TASK_WINDOW_STACK.with(|stack| {
        if let Some(frame) = stack.borrow().last() {
            ExecContextId::Task(frame.task_id)
        } else {
            WORKER_BINDING.with(|w| {
                let key = w.borrow().as_ref().map_or(0, |b| b.thread_key);
                ExecContextId::Thread(key)
            })
        }
    })
}

/// Observation keys must never alias dispatch on an unbound thread. A
/// bound survivor can still account for joins in its original ledger after
/// close, so this checks identity without admitting a model operation.
pub(crate) fn observation_context() -> Result<ExecContextId, Fail> {
    match THREAD_CONTEXT.get() {
        ThreadContext::Outside if WORKER_BINDING.with(|slot| slot.borrow().is_none()) => {
            Err(Fail::WrongThread)
        }
        ThreadContext::InCall => Err(Fail::Reentrant),
        _ => Ok(current_exec_context()),
    }
}

fn in_task_window() -> bool {
    TASK_WINDOW_STACK.with(|s| !s.borrow().is_empty())
}

/// Current `(session_id, mod_ids, stage, thread_name)` if executing inside a `TaskWindow` or
/// on a bound supervised `ModWorker`, or `None` for the dispatch thread outside any task window.
fn off_dispatch_origin() -> Option<(u64, Vec<String>, String, String)> {
    TASK_WINDOW_STACK.with(|stack| {
        if let Some(frame) = stack.borrow().last() {
            return Some((
                frame.session_id,
                frame.mod_ids.clone(),
                frame.stage.clone(),
                frame.thread_name.clone(),
            ));
        }
        WORKER_BINDING.with(|w| {
            w.borrow().as_ref().map(|b| {
                (
                    b.session_id,
                    b.mod_ids.clone(),
                    b.stage.clone(),
                    b.thread_name.clone(),
                )
            })
        })
    })
}

fn record_context_counted(ledger: &std::sync::Mutex<SessionLedger>, session_id: u64, delta: u64) {
    let exec_ctx = current_exec_context();
    if exec_ctx == ExecContextId::Thread(0) {
        THREAD_COUNTED_CALLS.with(|cell| {
            let (sid, count) = cell.get();
            let next = if sid == session_id {
                count.saturating_add(delta)
            } else {
                delta
            };
            cell.set((session_id, next));
        });
    }
    let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
    debug_assert_eq!(l.session_id, session_id);
    *l.context_counted.entry(exec_ctx).or_insert(0) += delta;
}

/// Bind the current OS thread permanently to `(session_id, thread_key)` as a supervised
/// `ModWorker` (Stage 1, m1, m21). A runner may reach its first instruction
/// after close. Its immutable binding still routes diagnostics to the old
/// ledger. Model access separately requires ACTIVE, matching unsealed state.
pub fn bind_worker(
    session_id: u64,
    thread_key: u64,
    mod_ids: Vec<String>,
    stage: String,
    thread_name: String,
) -> bool {
    if session_id == 0 || !context_matches(session_id) || ledger_for_session(session_id).is_none() {
        return false;
    }
    WORKER_BINDING.with(|slot| {
        let mut guard = slot.borrow_mut();
        if let Some(binding) = guard.as_ref() {
            return binding.session_id == session_id && binding.thread_key == thread_key;
        }
        *guard = Some(WorkerBinding {
            session_id,
            thread_key,
            mod_ids,
            stage,
            thread_name,
        });
        true
    })
}

/// Push a `TaskWindow` onto the current thread's `ExecContext` stack (Stage 1, B8, M15).
pub fn enter_task_window(
    session_id: u64,
    task_id: u64,
    mod_ids: Vec<String>,
    stage: String,
    thread_name: String,
) -> bool {
    if session_id == 0
        || active_session_id() != session_id
        || !context_matches(session_id)
        || check_context_admitted().is_err()
    {
        return false;
    }
    // Embedded dispatch stays ACTIVE after its worker report is sealed.
    // Serialize admission and the frame push with that session's seal.
    let Some(ledger) = ledger_for_session(session_id) else {
        return false;
    };
    let window = ledger.lock().unwrap_or_else(|e| e.into_inner());
    if window.closed || !is_lifecycle_active() {
        return false;
    }
    TASK_WINDOW_STACK.with(|stack| {
        stack.borrow_mut().push(TaskFrame {
            session_id,
            task_id,
            mod_ids,
            stage,
            thread_name,
        });
    });
    true
}

/// Pop the innermost `TaskWindow` and return its accumulated `(counted_calls, refusals)` snapshot
/// from the session's durable ledger (Stage 1, B8, M8, M15).
pub fn exit_task_window(session_id: u64, task_id: u64) -> Option<(u64, Vec<String>)> {
    // The task's body is over, and its answer is not yet with whoever waits for it.
    live_translations::note_return();
    TASK_WINDOW_STACK.with(|stack| {
        let mut s = stack.borrow_mut();
        let frame = s.last()?;
        if (frame.session_id, frame.task_id) != (session_id, task_id) {
            return None;
        }
        s.pop()
    })?;
    let ledger = ledger_for_session(session_id)?;
    let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
    let key = ExecContextId::Task(task_id);
    let counted = l.context_counted.remove(&key).unwrap_or(0);
    let refusals = l.context_refusals.remove(&key).unwrap_or_default();
    Some((counted, refusals))
}

/// Read a raw supervised thread's accumulated `(counted_calls, refusals)` after untimed
/// `Thread#join()` returns (Stage 1, M8, m21).
pub fn read_thread_outcome(session_id: u64, thread_key: u64) -> Option<(u64, Vec<String>)> {
    let ledger = ledger_for_session(session_id)?;
    let l = ledger.lock().unwrap_or_else(|e| e.into_inner());
    let key = ExecContextId::Thread(thread_key);
    let counted = l.context_counted.get(&key).copied().unwrap_or(0);
    let refusals = l.context_refusals.get(&key).cloned().unwrap_or_default();
    Some((counted, refusals))
}

/// Merge a completed task/thread's `TaskOutcome` into the calling `ExecContext` at an untimed
/// blocking edge (Stage 1, B1''', B8, M3, M18).
/// Return the insertion index so Java can retain source identities even for equal messages.
pub fn merge_context_outcome(session_id: u64, counted_delta: u64, refusals: Vec<String>) -> i32 {
    let Some(ledger) = ledger_for_session(session_id) else {
        return -1;
    };
    let Ok(exec_ctx) = observation_context() else {
        return -1;
    };
    if !context_matches(session_id) {
        return -1;
    }
    if counted_delta > 0 && exec_ctx == ExecContextId::Thread(0) {
        THREAD_COUNTED_CALLS.with(|cell| {
            let (sid, count) = cell.get();
            let next = if sid == session_id {
                count.saturating_add(counted_delta)
            } else {
                counted_delta
            };
            cell.set((session_id, next));
        });
    }
    let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
    if counted_delta > 0 {
        *l.context_counted.entry(exec_ctx).or_insert(0) += counted_delta;
    }
    if refusals.is_empty() {
        return 0;
    }
    l.close_registry_window();
    let window = l.context_refusals.entry(exec_ctx).or_default();
    let start = window.len();
    window.extend(refusals);
    start as i32
}

/// Mirror an already charged Boundary.count in its execution context's ledger.
/// The host and the context delta are updated by the enclosing native.
pub fn attribute_member(state: &State, call: &MethodRef) {
    if let Some((_, mods, _, _)) = off_dispatch_origin() {
        let key = format!("{}#{}{}", call.owner, call.name, call.descriptor);
        let mut ledger = state.ledger.lock().unwrap_or_else(|e| e.into_inner());
        *ledger.off_thread_counts.entry((mods, key)).or_default() += 1;
    }
}

/// Record an attributed count into `session_id`'s durable ledger (and into `StdHost` if the
/// session is still active), respecting `file_inert` (Stage 1, M19).
pub fn record_attributed_count(
    session_id: u64,
    mod_ids: Vec<String>,
    owner: String,
    name: String,
    descriptor: String,
    file_inert: bool,
) {
    let key = format!("{owner}#{name}{descriptor}");
    if is_lifecycle_active() && context_matches(session_id) {
        let recorded = with_active_state(|state| {
            if state.session_id != session_id {
                return Err(Fail::Inactive);
            }
            state.refuse_if_poisoned()?;
            let call = MethodRef {
                owner,
                name,
                descriptor,
            };
            let _ = state.backend.host().unknown_operand_call(&call);
            if !file_inert {
                state
                    .backend
                    .model_context()
                    .note_counted_call(&call, horizon_native_java::OperandTier::Other);
            }
            let mut l = state.ledger.lock().unwrap_or_else(|e| e.into_inner());
            *l.off_thread_counts
                .entry((mod_ids.clone(), key.clone()))
                .or_insert(0) += 1;
            Ok(())
        });
        if !matches!(recorded, Err(Fail::Inactive)) {
            return;
        }
    }
    record_late_count(session_id, mod_ids, key);
}

/// The activity probe in Java is only advisory. If sealing wins admission
/// while a tagged count is in flight, preserve the member and original owner.
pub(crate) fn record_late_member(call: &MethodRef) -> bool {
    let Some((sid, mods, _, _)) = off_dispatch_origin() else {
        return false;
    };
    record_late_count(
        sid,
        mods,
        format!("{}#{}{}", call.owner, call.name, call.descriptor),
    )
}

fn record_late_count(session_id: u64, mod_ids: Vec<String>, key: String) -> bool {
    if let Some(ledger) = ledger_for_session(session_id) {
        let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
        *l.off_thread_counts
            .entry((mod_ids.clone(), key.clone()))
            .or_insert(0) += 1;
        let event = AttributedEvent {
            mod_ids,
            stage: "post-close".into(),
            thread_name: String::new(),
            reason: format!("count: {key}"),
            counted: true,
            post_close: true,
        };
        if l.teardown_diagnostic() {
            l.teardown_diagnostics.push(event);
        } else {
            l.late_events.push(event);
        }
        return true;
    }
    false
}

/// Mark cooperative teardown in progress on `session_id`'s durable ledger (m6).
pub fn set_teardown_in_progress(session_id: u64, in_progress: bool, targets: Option<HashSet<u64>>) {
    if let Some(ledger) = ledger_for_session(session_id) {
        let mut ledger = ledger.lock().unwrap_or_else(|e| e.into_inner());
        ledger.teardown_targets = targets;
        ledger.teardown_in_progress = in_progress;
    }
}

/// Whether a bridge session is currently `ACTIVE` (used by Stage 1 dispatch-thread `getName` m18).
pub fn is_lifecycle_active() -> bool {
    LIFECYCLE.load(Ordering::Acquire) == ACTIVE
}

/// Report sealing closes the worker's window before the CLI drops its
/// installation. Keep the original member key on protocol counts in that gap.
pub fn thread_window_active() -> bool {
    if !is_lifecycle_active() {
        return false;
    }
    let worker =
        WORKER_BINDING.with(|slot| slot.borrow().as_ref().map(|binding| binding.session_id));
    worker.is_none_or(|sid| {
        ledger_for_session(sid)
            .is_some_and(|ledger| !ledger.lock().unwrap_or_else(|e| e.into_inner()).closed)
    })
}

/// Whether no live Mixin extension changes how `mixins` apply (`block_entities::extensions_spare`).
pub(crate) fn mixin_extensions_spare(env: &mut JNIEnv, mixins: &[String]) -> bool {
    block_entities::extensions_spare(env, active_session_id(), mixins)
}

/// Load what an audit of the live Mixin extensions reads. Call it with no state borrowed, before
/// an audit that has it borrowed (`block_entities::load_extension_registrars`).
pub(crate) fn load_mixin_extension_registrars(env: &mut JNIEnv) {
    block_entities::load_extension_registrars(env, active_session_id());
}

/// Active session ID, or `0` if none is currently active.
pub fn active_session_id() -> u64 {
    if LIFECYCLE.load(Ordering::Acquire) != ACTIVE {
        return 0;
    }
    CURRENT_LEDGER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(0, |l| {
            l.lock().unwrap_or_else(|e| e.into_inner()).session_id
        })
}

fn active_or_bootstrap_ledger() -> Arc<std::sync::Mutex<SessionLedger>> {
    let mut slot = CURRENT_LEDGER.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(slot.get_or_insert_with(|| Arc::new(std::sync::Mutex::new(SessionLedger::new(0)))))
}

struct RestoreContext(ThreadContext);

impl Drop for RestoreContext {
    fn drop(&mut self) {
        THREAD_CONTEXT.set(self.0);
    }
}

fn with_thread<R>(f: impl FnOnce() -> R) -> R {
    let _context = RestoreContext(THREAD_CONTEXT.replace(ThreadContext::Ready));
    f()
}

/// Held by a unit test that opens a session with [`install`] and no JVM: the session is the
/// process's one, so two such tests running at once would share it.
#[cfg(test)]
pub(crate) fn installing() -> std::sync::MutexGuard<'static, ()> {
    static INSTALLING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    INSTALLING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`with_thread`] for a unit test that opens a session with [`install`] and no JVM: `f` runs
/// with the calling thread admitted, as a session's thread is inside [`scope`].
#[cfg(test)]
pub(crate) fn admitted<R>(f: impl FnOnce() -> R) -> R {
    with_thread(f)
}

fn check_thread() -> Result<(), Fail> {
    // Stage 1 (B8(c)): code running inside a `TaskWindow` is admitted as `ModWorker`, never
    // `Dispatch`, even when executed inline on the dispatch thread (non-async dependent,
    // CallerRunsPolicy, or ForkJoinPool helping).
    if in_task_window() {
        return Err(Fail::OffThreadBridge);
    }
    match THREAD_CONTEXT.get() {
        ThreadContext::Ready => Ok(()),
        ThreadContext::InCall => Err(Fail::Reentrant),
        ThreadContext::Outside if LIFECYCLE.load(Ordering::Acquire) == ACTIVE => {
            if WORKER_BINDING.with(|w| w.borrow().is_some()) {
                Err(Fail::OffThreadBridge)
            } else {
                Err(Fail::WrongThread)
            }
        }
        ThreadContext::Outside => Err(Fail::Inactive),
    }
}

// Recheck both epochs under STATE, including for dispatch-inline windows. A
// Ready caller can carry a task frame, and a worker can carry both bindings.
fn context_matches(sid: u64) -> bool {
    WORKER_BINDING.with(|w| w.borrow().as_ref().is_none_or(|b| b.session_id == sid))
        && TASK_WINDOW_STACK.with(|s| s.borrow().iter().all(|frame| frame.session_id == sid))
}

/// Keep the usual native admission ticket across lazy binding and the call.
/// Only an unbound outside thread needs the trusted Java identity lookup.
/// The lookup runs before borrowing STATE. A missing tag grants no access.
pub(crate) fn worker_boundary<'l, T: Copy>(
    env: &mut JNIEnv<'l>,
    fallback: T,
    body: impl FnOnce(&mut JNIEnv<'l>) -> T,
) -> T {
    decaf_hotspot::native::boundary(env, fallback, |env| {
        if THREAD_CONTEXT.get() == ThreadContext::Outside
            && WORKER_BINDING.with(|slot| slot.borrow().is_none())
            && env
                .call_static_method(
                    "decaf/rt/sandbox/ModThreads",
                    "bindTaggedWorker",
                    "()V",
                    &[],
                )
                .is_err()
        {
            return fallback;
        }
        let out = body(env);
        registration_order::observe(env);
        out
    })
}

fn check_context_admitted() -> Result<(), Fail> {
    match THREAD_CONTEXT.get() {
        ThreadContext::Ready => Ok(()),
        ThreadContext::InCall => Err(Fail::Reentrant),
        ThreadContext::Outside => {
            check_active()?;
            if WORKER_BINDING.with(|w| w.borrow().is_some()) {
                Ok(())
            } else {
                Err(Fail::WrongThread)
            }
        }
    }
}

fn check_active() -> Result<(), Fail> {
    if LIFECYCLE.load(Ordering::Acquire) == ACTIVE {
        Ok(())
    } else {
        Err(Fail::Inactive)
    }
}

/// A session opened from Rust with [`install`]. Dropping it closes the session and
/// releases its state on the thread that drops it, which must be attached to HotSpot.
/// A session opened through [`scope`] is closed there instead.
pub struct Installation {
    session_id: u64,
    single_launch: bool,
    /// An embedded installation (`open_embedded`) is its process's only session: its workers
    /// are stopped with `owner_shutdown`'s JVM rule when it closes, not certified for reuse.
    embedded: bool,
    /// Only a bare installation owns admission. A scope or embedded guard
    /// retains its reservation until Java has joined the handle reaper.
    owns_admission: bool,
    /// The state is released on the thread that opened the session.
    _owner: std::marker::PhantomData<*const ()>,
}

pub fn try_install(state: State) -> Result<Installation, String> {
    // Stage 1 (B1''', B2, M5): grace-free JVM poison gate for Session N+1.
    if let Some(why) = jvm_poisoned() {
        // Worded as `ModThreads.checkJvmReusable` refuses on the Java side.
        return Err(format!(
            "JVM poisoned by unjoined/surviving mod thread(s): {why}"
        ));
    }
    // close_with_host closes native admission before the installation has retired.
    // Its guard still owns STATE and must drop before a new session can bind.
    if is_lifecycle_active() || STATE.lock().as_ref().is_some() {
        return Err("bridge already has an active installation".into());
    }
    reset_java_handles();
    *ACTIVE_FACTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&state.facts));
    FACTS_EPOCH.fetch_add(1, Ordering::AcqRel);
    fast_routes_set(fast_routes(&state.routes, state.pinned_fabric_surface()));
    for (route, (owner, name, descriptor)) in KEY_ROUTES.iter().zip(KEY_CALLS) {
        let id = state.routes.declared(owner, name, descriptor);
        route.store(id.unwrap_or(NO_ROUTE), Ordering::Release);
    }
    KEY_CALL_MISSED.store(false, Ordering::Release);
    worker_answers::install(&state);
    registration_effects::FAST_ROUTE_NOTES_DUE.store(true, Ordering::Release);
    SESSION_POISONED.store(state.poisoned.is_some(), Ordering::Release);
    let session_id = state.session_id;
    let ledger = Arc::clone(&state.ledger);
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
        // Reporting still owns the most recent closed ledger until the next install.
        // A survivor poisons admission above, so its ledger can never be evicted here.
        sessions.retain(|_, l| !l.lock().unwrap_or_else(|e| e.into_inner()).retired);
        sessions.insert(session_id, Arc::clone(&ledger));
    }
    *CURRENT_LEDGER.lock().unwrap_or_else(|e| e.into_inner()) = Some(ledger);
    THREAD_COUNTED_CALLS.set((session_id, 0));
    *STATE.lock().as_mut() = Some(state);
    let owns_admission = LIFECYCLE.swap(ACTIVE, Ordering::AcqRel) == QUIESCED;
    let installation = Installation {
        session_id,
        owns_admission,
        single_launch: false,
        embedded: false,
        _owner: std::marker::PhantomData,
    };
    if let Err(why) = sync_dispatch_thread(Some(session_id)) {
        mark_jvm_poisoned(why.clone());
        drop(installation);
        return Err(why);
    }
    Ok(installation)
}

impl Installation {
    pub fn set_start_deadline(&self, deadline: std::time::Instant) {
        if let Some(ledger) = ledger_for_session(self.session_id) {
            ledger
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .start_deadline = Some(deadline);
        }
    }

    pub fn single_launch(mut self) -> Self {
        self.single_launch = true;
        self
    }
}

pub fn install(state: State) -> Installation {
    try_install(state).expect("bridge::install refused: JVM poisoned by prior session")
}

impl Drop for Installation {
    fn drop(&mut self) {
        let Some(ledger) = ledger_for_session(self.session_id) else {
            return;
        };
        // A scope can drop a synthetic guard before returning the original
        // guard to its caller. Claim cleanup once, independently of worker
        // retirement, which can precede the end of an embedded session.
        {
            let mut ledger = ledger.lock().unwrap_or_else(|e| e.into_inner());
            if ledger.installation_cleanup_started {
                return;
            }
            ledger.installation_cleanup_started = true;
        }
        // Also covers early Err, unwinding, NeoForge, and bare installations.
        if is_lifecycle_active() {
            let _ = finish_installed_window();
        }
        // Natives still registered refuse from here on. Clear Java's handle table
        // here as well as on `install` so sessions opened without `scope` never leak
        // stale `Bridge.IDS` entries into the next session; `scope` joins the reaper.
        LIFECYCLE.store(STARTING_OR_CLOSING, Ordering::Release);
        clear_dispatch_thread();
        fast_routes_clear();
        *ACTIVE_FACTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
        FACTS_EPOCH.fetch_add(1, Ordering::AcqRel);
        if let Some(mut state) = STATE.lock().as_mut().take() {
            state
                .ledger
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .closed = true;
            state.backend.finish();
        }
        let already_poisoned = jvm_poisoned().is_some();
        if let Err(why) = with_installed_env(|env| {
            if self.embedded {
                owner_shutdown::shutdown_threads(env, self.session_id)
            } else {
                teardown_threads(env, self.session_id, self.single_launch)
            }
        }) {
            // A timeout after a known survivor already has a counted reason.
            // An otherwise clean report must never hide a failed teardown.
            if !already_poisoned {
                ledger
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .supervision_error = Some(why.clone());
            }
            mark_jvm_poisoned(why);
        }
        ledger.lock().unwrap_or_else(|e| e.into_inner()).retired = true;
        reset_java_handles();
        if self.owns_admission {
            LIFECYCLE.store(QUIESCED, Ordering::Release);
        }
    }
}

/// Register the natives of `decaf.rt.Bridge` and admit the calling thread, for an
/// embedder that opens a session with [`install`] instead of [`scope`]. The thread
/// stays admitted: a native it calls from Java is answered.
pub fn register(env: &mut JNIEnv) -> Result<(), String> {
    let class = env
        .find_class("decaf/rt/Bridge")
        .map_err(|e| e.to_string())?;
    register_on(env, &class)?;
    if THREAD_CONTEXT.get() == ThreadContext::Outside {
        THREAD_CONTEXT.set(ThreadContext::Ready);
    }
    if let Some(ledger) = ledger_for_session(active_session_id()) {
        let needs_bind = !ledger.lock().unwrap_or_else(|e| e.into_inner()).bound;
        if needs_bind && let Err(why) = sync_dispatch_thread(Some(active_session_id())) {
            mark_jvm_poisoned(why.clone());
            return Err(why);
        }
    }
    Ok(())
}

/// A tick boundary for the model session: it stores its state, the interpreter
/// runs its ordinary collection check, and the next tick adopts what survives.
/// Call it between ticks, when no native is running.
///
/// A store that fails (the resident heap past `MAX_RESIDENT_BYTES`, `_FIELDS` or
/// `_ARRAYS`, say) is counted in the session's host under [`COLLECTION_POINT_FAILED`]
/// before the error goes back (H10 in-game review B1): the error alone reached only a
/// log line, and a pack with no other count read clean.
pub fn collection_point() -> Result<(), String> {
    with_active_state(|state| {
        if let Err(fail) = state.backend.collection_point() {
            state
                .backend
                .host()
                .note_unknown_game_hook(COLLECTION_POINT_FAILED);
            return Err(fail);
        }
        Ok(())
    })
    .map_err(|fail| format!("collection point: {fail:?}"))
}

/// The count of a failed collection point, one per failure ([`collection_point`]). One key
/// whatever the reason, so a pack that fails every tick keeps one row; the reason is in the
/// error the caller logs.
pub const COLLECTION_POINT_FAILED: &str =
    "hotspot: collection point failed: the model session's store was refused";

/// Record a refusal that Java constructed: `decaf.rt.Refused` logs itself when it is
/// created, so a refusal thrown by rewritten mod code is counted like one from a
/// native. Routes strictly by the calling thread/task's `session_id` tag into its durable
/// [`SessionLedger`] (Stage 1, B1''', B2, B3, B8), never dropping post-close refusals and
/// never leaking into another session.
pub fn log_refusal(text: String) {
    let recorded = ALREADY_COUNTED.replace(false);
    log_diagnostic(text, recorded, !recorded);
}

struct Refusal {
    text: String,
    counted: bool,
}

/// The route of the field a `Bridge.putStatic` or `putField` refusal stores: its text has only
/// the number.
fn refused_store(text: &str) -> Option<jint> {
    text.strip_prefix("putstatic member ")
        .or_else(|| text.strip_prefix("putfield member "))?
        .parse()
        .ok()
}

impl Refusal {
    fn record(self, state: &mut State) {
        let stored = refused_store(&self.text)
            .and_then(|id| state.routes.get(id))
            .map(|route| route.member.clone());
        if valid_blocks::refusal_hides(&self.text)
            || stored.as_ref().is_some_and(valid_blocks::changes)
        {
            state.backend.valid_blocks_unseen = true;
        }
        if beacon_effects::refusal_hides(&self.text)
            || stored.as_ref().is_some_and(beacon_effects::stores)
        {
            state.backend.beacon_effects_unseen = true;
        }
        if villager_gifts::refusal_hides(&self.text)
            || stored.as_ref().is_some_and(villager_gifts::changes)
        {
            state.backend.villager_gifts_unseen = true;
        }
        // A mod that reached for an interface only a woven Mixin gives has asked for a change
        // the host must know of (`StdHost::note_unwoven_interface`). It counts nothing.
        if let Some(session) = state.backend.session.as_mut()
            && session.host().is_some()
        {
            session.host_mut().note_unwoven_interface(&self.text);
            session.host_mut().note_refused_access(&self.text);
            if let Some(field) = &stored {
                session.host_mut().note_refused_store(field);
            }
        }
        if let Some(thread) = launch_notes::mod_thread() {
            state.thread_raised += 1;
            state.thread_event = format!("{thread}: {}", self.text);
        }
        state.raised.push(self.text.clone());
        if !self.counted {
            state.refusals.push(self.text);
        }
    }
}

// A placeholder use was counted at creation, but its refusal still has to
// fail the worker's stage. Native context rejections already published theirs.
fn log_diagnostic(text: String, counted: bool, attribute: bool) {
    let call = STATE_CALL.get();
    let origin = off_dispatch_origin();
    let tag = origin.as_ref().map(|o| o.0);
    let context = call.map_or_else(|| THREAD_CONTEXT.get(), |(_, prior)| prior);
    let exec_ctx = if tag.is_none() && context == ThreadContext::Outside {
        // Keep unbound JVM threads out of the dispatch window.
        ExecContextId::Thread(u64::MAX)
    } else {
        current_exec_context()
    };
    let record_ledger = |l: &mut SessionLedger, active: bool| {
        l.close_registry_window();
        l.context_refusals
            .entry(exec_ctx)
            .or_default()
            .push(text.clone());
        if attribute
            && (active || !counted)
            && let Some((_, mod_ids, stage, thread_name)) = &origin
        {
            let event = AttributedEvent {
                mod_ids: mod_ids.clone(),
                stage: stage.clone(),
                thread_name: thread_name.clone(),
                reason: text.clone(),
                counted: false,
                post_close: l.closed,
            };
            if l.teardown_diagnostic() {
                l.teardown_diagnostics.push(event);
            } else if active {
                l.off_thread_refusals.push(event);
            } else {
                l.late_events.push(event);
            }
        }
    };

    if let Some((sid, _)) = call {
        // A JNI callback already owns STATE. Publish to the original window now,
        // before a task can pop or a subsequent rejection can overtake this event.
        // Only the two State vectors must wait for the mutable borrow to end.
        if let Some(ledger) = ledger_for_session(tag.unwrap_or(sid)) {
            let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
            let active = tag.is_none() || (context_matches(sid) && !l.closed);
            record_ledger(&mut l, active);
            if active {
                let mut pending = DEFERRED_REFUSALS.take();
                pending.push(Refusal { text, counted });
                DEFERRED_REFUSALS.set(pending);
            }
        }
        return;
    }

    // Other threads still serialize with report sealing and session close.
    let result = with_active_state_uncounted(|state| {
        let mut l = state.ledger.lock().unwrap_or_else(|e| e.into_inner());
        record_ledger(&mut l, true);
        drop(l);
        Refusal {
            text: text.clone(),
            counted,
        }
        .record(state);
        Ok(())
    });
    if result.is_err()
        && let Some(sid) = tag
        && let Some(ledger) = ledger_for_session(sid)
    {
        record_ledger(&mut ledger.lock().unwrap_or_else(|e| e.into_inner()), false);
    }
}

/// Release the caller's borrow before appending nested refusals. Drain on error
/// and unwind too, without touching JNI or clearing a pending Java exception.
struct StateCall<'a> {
    state: &'a mut State,
    _context: RestoreContext,
}

impl<'a> StateCall<'a> {
    fn new(state: &'a mut State) -> Self {
        let prior = THREAD_CONTEXT.replace(ThreadContext::InCall);
        STATE_CALL.set(Some((state.session_id, prior)));
        Self {
            state,
            _context: RestoreContext(prior),
        }
    }
}

impl Drop for StateCall<'_> {
    fn drop(&mut self) {
        STATE_CALL.set(None);
        for refusal in DEFERRED_REFUSALS.take() {
            refusal.record(self.state);
        }
    }
}

/// Record a refusal Java raised for a use the host already counted (a placeholder's
/// use, `decaf.rt.Refused.alreadyCounted`): stage guards see it, the verdict does not
/// count it twice. H2 + Stage 1 B8.
pub fn log_raised(text: String) {
    log_diagnostic(text, true, true);
}

pub fn is_quiesced() -> bool {
    LIFECYCLE.load(Ordering::Acquire) == QUIESCED
}

pub fn reentrant_refusals() -> usize {
    CURRENT_LEDGER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(0, |l| {
            l.lock()
                .unwrap_or_else(|e| e.into_inner())
                .reentrant_refusals
        })
}

pub fn outside_context_refusals() -> usize {
    CURRENT_LEDGER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(0, |l| {
            l.lock()
                .unwrap_or_else(|e| e.into_inner())
                .outside_context_refusals
        })
}

/// Non-panicking per-`ExecContext` counted-call total for `decaf.rt.mixin.Counted#total()`
/// (Stage 0 + Stage 1 B8).
///
/// Admits the dispatch thread (inside or outside a `TaskWindow`) AND any supervised `ModWorker`
/// bound to the active session, returning the current `ExecContext`'s own counted-call total.
pub(crate) fn try_with_thread_counted() -> Result<u64, Fail> {
    access_context(|state| {
        let exec_ctx = current_exec_context();
        if exec_ctx == ExecContextId::Thread(0) {
            let session_id = state.session_id;
            let total = THREAD_COUNTED_CALLS.with(|cell| {
                let (sid, count) = cell.get();
                if sid == session_id { count } else { 0 }
            });
            return Ok(total);
        }
        let total = state
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .context_counted
            .get(&exec_ctx)
            .copied()
            .unwrap_or(0);
        Ok(total)
    })
}

fn access<R>(f: impl FnOnce(&mut State) -> Result<R, Fail>) -> Result<R, Fail> {
    check_thread()?;
    with_active_state(f)
}

/// Like [`access`], but admits the dispatch thread (even inside a `TaskWindow`) AND any
/// supervised `ModWorker` bound to the active session (with `IN_FLIGHT_WORKER_NATIVES` tracking).
/// Used for `ExecContext`-scoped natives (`Counted.total()`, `refusalCount`/`refusalAt`,
/// `Boundary.count` — Stage 1 B8).
fn access_context<R>(f: impl FnOnce(&mut State) -> Result<R, Fail>) -> Result<R, Fail> {
    check_context_admitted()?;
    with_active_state(f)
}

/// [`try_with`] for `ExecContext`-admitted natives (`refusalCount`, `refusalAt`).
pub fn try_with_context<R>(f: impl FnOnce(&mut State) -> R) -> Result<R, Fail> {
    access_context(|s| Ok(f(s)))
}

/// [`try_with_model`] for `ExecContext`-admitted model/count natives (`Boundary.count`).
pub fn try_with_context_model<R>(f: impl FnOnce(&mut State) -> R) -> Result<R, Fail> {
    access_context(|s| {
        s.refuse_if_poisoned()?;
        Ok(f(s))
    })
}

/// Run `f` with the active state borrowed without consulting `unknown_count()`, for
/// refusal-logging natives (`log_refusal`, `log_raised`) that never mutate host counts
/// and must still record refusals when the model session has been lost (S0-M1).
fn with_active_state_uncounted<R>(
    f: impl FnOnce(&mut State) -> Result<R, Fail>,
) -> Result<R, Fail> {
    check_active()?;
    let mut state = STATE.lock();
    check_active()?;
    match state.as_mut() {
        Some(state)
            if !context_matches(state.session_id)
                || (state.report_sealed && off_dispatch_origin().is_some()) =>
        {
            Err(Fail::Inactive)
        }
        Some(state) => {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut *state))) {
                Ok(answer) => answer,
                Err(payload) => {
                    // m6: the poison count is a counted call, so this thread's window
                    // (`Counted.total()`) and its ExecContext see it, as with_active_state's panic path does.
                    let session_id = state.session_id;
                    let fail = state.poison(payload);
                    record_context_counted(&state.ledger, session_id, 1);
                    Err(fail)
                }
            }
        }
        None => Err(Fail::Inactive),
    }
}

/// Run `f` with the state borrowed, if the session is active.
///
/// A panic out of `f` (or out of `unknown_count()` if a prior `ensure_models_bound` /
/// `collection_point` failure left the model session absent, S0-M1) stops here: it would
/// otherwise unwind past the interpreter's own bookkeeping and reach `native::boundary`,
/// which throws an uncounted `InternalError` that a mod can catch and carry on from, with
/// a launch that still reads clean. Instead the session is poisoned ([`State::poison`]):
/// the call is counted under its own key and refused, and every later native that would
/// reach the model ([`retrying`]) refuses and is counted. (A disk-backed jar read that is
/// refused, lazyjars, panics this way.)
fn with_active_state<R>(f: impl FnOnce(&mut State) -> Result<R, Fail>) -> Result<R, Fail> {
    borrow_active_state::<true, _>(f)
}

/// Handing the host to the embedder and back moves existing report counts.
/// No successful transfer is itself an observed call on the dispatch thread.
/// Keep all admission, lost-model and panic checks used by native operations.
pub(crate) fn transfer_host<R>(f: impl FnOnce(&mut State) -> R) -> Result<R, Fail> {
    check_thread()?;
    borrow_active_state::<false, _>(|state| Ok(f(state)))
}

fn borrow_active_state<const CHARGE: bool, R>(
    f: impl FnOnce(&mut State) -> Result<R, Fail>,
) -> Result<R, Fail> {
    check_active()?;
    let mut state = STATE.lock();
    // Check after locking, so a waiter that was queued before shutdown cannot enter.
    check_active()?;
    match state.as_mut() {
        Some(state)
            if !context_matches(state.session_id)
                || (state.report_sealed && off_dispatch_origin().is_some()) =>
        {
            Err(Fail::Inactive)
        }
        Some(state) => {
            let call = StateCall::new(state);
            let state = &mut *call.state;
            let session_id = state.session_id;
            // m5 (Stage 0 follow-up review): with the model session gone (a failed reopen or
            // collection point), refuse up front under the poisoned-later key instead of
            // panicking inside the guard on every call (which counted each one as a fresh
            // panic and printed a panic message per native).
            if state.backend.session.is_none() {
                state.mark_poisoned(MODEL_SESSION_LOST);
                let fail = match state.refuse_if_poisoned() {
                    Err(fail) => fail,
                    Ok(()) => Fail::Poisoned(MODEL_SESSION_LOST.to_owned()),
                };
                record_context_counted(&state.ledger, session_id, 1);
                return Err(fail);
            }
            let mut before = None;
            let (result, delta) =
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let b = state.unknown_count();
                    before = Some(b);
                    let thread = WORKER_BINDING.with(|slot| slot.borrow().is_some());
                    state.backend.host().count_for_mod_thread(thread);
                    let events = (state.backend.host().thread_total(), state.thread_raised);
                    let rows = state.backend.host().registrations().len();
                    let answer = f(&mut *state);
                    if state.backend.session.is_some() {
                        registration_order::added(rows, state.backend.host().registrations().len());
                    }
                    if thread {
                        state.note_thread_event(events);
                    }
                    let delta = if CHARGE {
                        state.unknown_count().saturating_sub(b) as u64
                    } else {
                        0
                    };
                    (answer, delta)
                })) {
                    Ok((answer, delta)) => (answer, delta),
                    Err(payload) => {
                        let fail = state.poison(payload);
                        let delta = before
                            .and_then(|b| {
                                state
                                    .try_unknown_count()
                                    .map(|a| a.saturating_sub(b) as u64)
                            })
                            .unwrap_or(1)
                            .max(1);
                        (Err(fail), delta)
                    }
                };
            if delta > 0 {
                record_context_counted(&state.ledger, session_id, delta);
            }
            result
        }
        None => Err(Fail::Inactive),
    }
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    match try_with(f) {
        Ok(value) => value,
        Err(fail) => panic!("bridge state is unavailable: {fail:?}"),
    }
}

/// [`with`], saying why the state could not be borrowed. A native that a
/// thread the bridge did not admit calls, such as a sandbox native reached
/// from a JDK thread running mod code, reports that as a counted refusal
/// ([`reject`]) instead of failing: a panic would be an uncounted error.
///
/// It still borrows a poisoned session ([`State::poison`]): the reports, and the sandbox's
/// natives that only read the record or write the console (a stage guard reading `raised`),
/// never reach the model. A native that answers from it takes [`retrying`] or
/// [`try_with_model`], which refuse.
pub fn try_with<R>(f: impl FnOnce(&mut State) -> R) -> Result<R, Fail> {
    access(|s| Ok(f(s)))
}

/// [`try_with`] for a native that answers from the session's host or model (the sandbox's
/// `Boundary.model` and `Boundary.count`): a poisoned session ([`State::poison`]) refuses,
/// counted, instead of answering from what a panic left.
pub fn try_with_model<R>(f: impl FnOnce(&mut State) -> R) -> Result<R, Fail> {
    access(|s| {
        s.refuse_if_poisoned()?;
        Ok(f(s))
    })
}

/// Re-verify every consulted on-disk `.jarcache` rewrite cache file on the JVM's current
/// mod loader (`Driver.verifyRewriteCache`). If any consulted cache entry changed or vanished
/// mid-launch, poisons the active bridge session under [`POISONED_BY_REWRITE_CACHE`] so the
/// launch verdict is `refused` and never clean.
pub fn verify_rewrite_cache(env: &mut JNIEnv) -> Result<(), String> {
    let result = env
        .call_static_method(
            "decaf/rt/Driver",
            "verifyRewriteCache",
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    if !result.is_null() {
        let why: String = env
            .get_string((&result).into())
            .map_err(|e| e.to_string())?
            .into();
        with(|state| state.poison_rewrite_cache(&why));
    }
    Ok(())
}

// Pure Rust fixtures have no registered JVM. Once registered, failure to attach,
// resolve, or run either half of supervision cannot certify the JVM for reuse.
fn with_installed_env(f: impl FnOnce(&mut JNIEnv) -> Result<(), String>) -> Result<(), String> {
    let vm = BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
    let Some(vm) = vm.as_ref() else {
        return Ok(());
    };
    let mut env = vm.get_env().map_err(|e| format!("supervision: {e}"))?;
    set_aside_pending(&mut env, f)
}

fn finish_installed_window() -> Result<(), String> {
    with_installed_env(|env| finish_window(env).map(|_| ()))
        .inspect_err(|why| mark_jvm_poisoned(why.clone()))
}

pub fn finish_window(env: &mut JNIEnv) -> Result<Option<String>, String> {
    let ledger = ledger_for_session(active_session_id()).ok_or("no active supervision window")?;
    let deadline = {
        let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
        if l.finished {
            return Ok(jvm_poisoned());
        }
        l.finished = true;
        l.start_deadline
    };
    let remaining = deadline.map_or(-1, |deadline| {
        deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_nanos()
            .min(i64::MAX as u128) as i64
    });
    let result = env.with_local_frame(8, |env| -> Result<_, jni::errors::Error> {
        let value = env
            .call_static_method(
                "decaf/rt/sandbox/ModThreads",
                "finishWindow",
                "(J)Ljava/lang/String;",
                &[JValue::Long(remaining)],
            )?
            .l()?;
        if value.is_null() {
            Ok(None)
        } else {
            Ok(Some(String::from(env.get_string((&value).into())?)))
        }
    });
    result.map_err(|e| {
        let why = format!("finish supervision: {e}: {}", crate::java_error(env));
        ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .supervision_error = Some(why.clone());
        mark_jvm_poisoned(why.clone());
        why
    })
}

pub fn teardown_threads(
    env: &mut JNIEnv,
    session_id: u64,
    single_launch: bool,
) -> Result<(), String> {
    let ledger = ledger_for_session(session_id).ok_or("missing teardown ledger")?;
    {
        let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
        if l.retired {
            return Ok(());
        }
        if !l.closed {
            return Err("teardown before session close".into());
        }
        l.retired = true;
    }
    env.call_static_method(
        "decaf/rt/sandbox/ModThreads",
        "teardown",
        "(JZ)V",
        &[
            JValue::Long(session_id as i64),
            JValue::Bool(u8::from(single_launch)),
        ],
    )
    .map(|_| ())
    .map_err(|e| {
        let why = format!("teardown supervision: {e}: {}", crate::java_error(env));
        mark_jvm_poisoned(why.clone());
        why
    })
}

/// Sample worker diagnostics at the same cutoff as the host report. STATE is
/// held by the caller. Subsequent tagged events go to the durable late ledger.
pub fn seal_report(state: &mut State, failures: &mut Vec<String>) {
    state.report_sealed = true;
    let mut ledger = state.ledger.lock().unwrap_or_else(|e| e.into_inner());
    ledger.closed = true;
    for event in ledger
        .off_thread_refusals
        .iter()
        .chain(&ledger.off_thread_bridge_refusals)
    {
        append_failures(failures, event);
    }
}

pub fn append_failures(failures: &mut Vec<String>, event: &AttributedEvent) {
    let late = if event.post_close { " late" } else { "" };
    if event.mod_ids.is_empty() {
        failures.push(format!(
            "mod-thread{late} ({}): {}",
            event.stage, event.reason
        ));
    }
    for owner in &event.mod_ids {
        failures.push(format!(
            "mod-thread {owner}{late} ({}): {}",
            event.stage, event.reason
        ));
    }
}

/// Snapshot this session alone, after cooperative teardown (Stage 1, B1').
pub fn session_late_events(session_id: u64) -> Vec<AttributedEvent> {
    let Some(ledger) = ledger_for_session(session_id) else {
        return Vec::new();
    };
    ledger
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .late_events
        .clone()
}

/// The host key a late event lands under (the CLI's `fold_late_events` and the embedded
/// `Session::drain_counts`): its owners are in the key, so the game's host, which keeps only
/// keys, still attributes it per mod (review P2-2). An event with no owners keeps the bare form.
pub fn late_event_hook(event: &AttributedEvent) -> String {
    if event.mod_ids.is_empty() {
        format!("hotspot: late mod-thread event: {}", event.reason)
    } else {
        format!(
            "hotspot: late mod-thread event ({}): {}",
            event.mod_ids.join(", "),
            event.reason
        )
    }
}

/// End the session's model side and hand its host to an embedder that keeps it
/// after the session (`embed::start_fabric`). `read` sees the state first, under
/// the same lock. The session is marked closing before the lock is released, so
/// from here until the enclosing [`scope`] returns every native refuses as
/// inactive instead of finding no model session.
pub fn close_with_host<R>(read: impl FnOnce(&mut State) -> R) -> Result<(R, StdHost), String> {
    check_thread().map_err(|fail| format!("bridge session: {fail:?}"))?;
    finish_installed_window()?;
    let mut guard = STATE.lock();
    check_active().map_err(|fail| format!("bridge session: {fail:?}"))?;
    let state = guard.as_mut().as_mut().ok_or("no bridge session")?;
    let _ = state.verify_facts();
    if state.backend.session.is_none() {
        state.mark_poisoned(MODEL_SESSION_LOST);
    }
    let answer = state.poisoned.is_none().then(|| {
        let call = StateCall::new(state);
        let answer = read(&mut *call.state);
        // The order of worker writes ends with this session (`worker_files.rs`).
        call.state.settle_file_order();
        answer
    });
    state
        .ledger
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .closed = true;
    LIFECYCLE.store(STARTING_OR_CLOSING, Ordering::Release);
    // Clear Java's cached dispatch-thread reference once STATE is released below.
    // A poisoned model's state is whatever a panic or mutated facts.bin left: it is not
    // handed on to be run again, and the launch is not usable (the embedder's `Err`).
    if let Some(why) = &state.poisoned {
        let why = why.clone();
        drop(guard);
        clear_dispatch_thread();
        return Err(format!("bridge session poisoned: {why}"));
    }
    let session = state.backend.session.take().ok_or("no model session")?;
    drop(guard);
    clear_dispatch_thread();
    let host = session
        .finish()
        .map_err(|e| format!("model session did not store its last state: {e}"))?;
    Ok((answer.ok_or("model session unavailable")?, host))
}

/// The host and its counters are reached as the state's own: `s.host` is the
/// session's host for the loader, the sandbox and the parity report.
impl std::ops::Deref for State {
    type Target = Backend;

    fn deref(&self) -> &Backend {
        &self.backend
    }
}

impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut Backend {
        &mut self.backend
    }
}

impl State {
    /// A session over a route table that is known to be well formed. A driver that
    /// reads a table from a file takes [`Self::try_new`].
    #[allow(
        dead_code,
        reason = "the embedder entry the sandbox fixture opens a session with"
    )]
    pub fn new(host: StdHost, facts: Facts) -> Self {
        Self::try_new(host, facts).expect("a well-formed route table")
    }

    /// A release header alone does not prove the bytes or the route table.
    pub(crate) fn pinned_fabric_surface(&self) -> bool {
        self.facts.pinned_fabric_surface() && self.routes.uses_facts(&self.facts)
    }

    /// Integration 1220a: drop the built-in `minecraft` names root (`loader/builtin_roots.rs`) from
    /// the session's host, for a launch where the full proof of the pinned 26.3 server game fails
    /// (`Plan::open`). Every root member on `minecraft` is then counted, never answered from the
    /// 26.3 index.
    pub(crate) fn withdraw_unpinned_game_names(&mut self) {
        self.backend.host().withdraw_client_default_language();
        self.backend.host().withdraw_server_mod_language();
        self.backend
            .host()
            .withdraw_fabric_builtin_root("minecraft");
    }

    /// A session and its route table, or why a row of the table is not a member.
    ///
    /// Every row is checked here; the route a row builds, and its model route,
    /// wait for the row's first call (`routes.rs`).
    pub fn try_new(host: StdHost, facts: Facts) -> Result<Self, String> {
        let facts = Arc::new(facts);
        let routes = Routes::from_facts(Arc::clone(&facts))?;
        let mut backend = Backend {
            game_effects: Default::default(),
            hold: Default::default(),
            host_calls: 0,
            next_object: 1,
            session: None,
            bound: 0,
            neoforge_jar: None,
            host_only: std::env::var_os("DECAF_HOST_ONLY").is_some(),
            raw_component_builders: HashSet::new(),
            poi_map_exposed: false,
            poi_register_open: false,
            default_writes_open: None,
            poi_map_replaced: false,
            registry_keys_exposed: false,
            registry_writes: registry_views::Writes::default(),
            brush_behavior_exposed: false,
            brush_register_open: false,
            valid_blocks_unseen: false,
            beacon_effects_unseen: false,
            villager_gifts_unseen: false,
            valid_block_add_open: false,
            block_family_added: false,
            facts: Arc::clone(&facts),
        };
        // w1220 P5: this bridge marks the file root for a registration's own Fabric effects
        // (`registration_effects.rs`), so the host may leave declaration omissions to it.
        let mut host = host;
        host.enforce_registration_effects();
        // Until a loader proves the delayed freeze and starts an entrypoint (`entity_freeze.rs`).
        host.set_root_registry_open(false);
        host.use_jvm_resource_keys(facts.pinned_fabric_surface() && routes.uses_facts(&facts));
        backend.open_session(host, Arc::default(), routes.len());
        let loader_exact = crate::loader::exact::loader_exact_shims_present(&facts);
        let session_id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        Ok(Self {
            backend,
            entity_refusals: None,
            facts,
            routes,
            handles: Handles::default(),
            file_order: Default::default(),
            // Array keys do not name jar objects or raise the object allocation floor.
            next_java_array: (usize::MAX / 2) + 1,
            enum_values: HashMap::new(),
            stream_leaves: HashMap::new(),
            potion_remainder: item_templates::Remainder::Initial,
            beehive_valid_blocks: None,
            beacon_effects: Default::default(),
            villager_gifts: None,
            lambdas_crossed: 0,
            live_lambdas: HashMap::new(),
            attachment_handlers: HashMap::new(),
            fabric_attachments: HashMap::new(),
            attachment_lives: attachment_targets::Lives::default(),
            model_pins: BTreeMap::new(),
            loader_exact,
            empty_server_arguments: false,
            registry_initialization: None,
            registration_order: Default::default(),
            delayed_freeze: false,
            before_freeze: false,
            entity_types: entity_freeze::Window::default(),
            client_simple_registries: false,
            root_walk: root_stream::Walk::Unknown,
            schema_flag: Default::default(),
            server_class: None,
            session_pins: BTreeMap::new(),
            worker_loader_ready: false,
            worker_mods: vec![],
            row_writers: Vec::new(),
            vanilla_materials: [None; 9],
            item_values: item_values::Session::default(),
            translations: live_translations::Translations::default(),
            vec3: vec3_values::Coordinates::default(),
            own_tag_ints: own_tag_ints::Numbers::default(),
            empty_stack: empty_stack::EmptyStack::default(),
            placement: None,
            counted_holder_fields: BTreeMap::new(),
            player_list_class: None,
            player_pins: BTreeMap::new(),
            server_stopped: false,
            stack_window: None,
            weapon_window: None,
            level_view_owner: None,
            servers_started: 0,
            deferred_pins: BTreeMap::new(),
            chat_events_in_progress: Vec::new(),
            dfu_static_codecs: HashMap::new(),
            block_record_roots: HashMap::new(),
            initialized: HashSet::new(),
            carriers: HashMap::new(),
            jclasses: HashMap::new(),
            empty_string_array: None,
            handle_fields: None,
            unbox_methods: None,
            upcalls: Vec::new(),
            refusals: Vec::new(),
            raised: Vec::new(),
            thread_raised: 0,
            thread_event: String::new(),
            command: None,
            constructor_counts: BTreeMap::new(),
            constructor_counts_total: 0,
            poisoned: None,
            poison_counts: BTreeMap::new(),
            poison_counts_total: 0,
            report_refused: None,
            stored_strings: HashMap::new(),
            player_profiles: HashMap::new(),
            stored_doubles: HashMap::new(),
            block_items: block_items::References::default(),
            counted_streams: HashMap::new(),
            fabric_api_audit: Default::default(),
            named_counts: BTreeMap::new(),
            stream_session: STREAM_SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            report_sealed: false,
            session_id,
            ledger: Arc::new(std::sync::Mutex::new(SessionLedger::new(session_id))),
        })
    }

    /// Number of refusals raised in `exec_ctx` in this session (per-`ExecContext` window for
    /// `Boundary.refusalCount()`, Stage 0 + Stage 1 B8).
    pub fn context_refusal_count(&self, exec_ctx: ExecContextId) -> usize {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .context_refusals
            .get(&exec_ctx)
            .map_or(0, Vec::len)
    }

    /// Refusal at `index` raised in `exec_ctx` in this session (per-`ExecContext` window for
    /// `Boundary.refusalAt(int)`, Stage 0 + Stage 1 B8).
    pub fn context_refusal_at(&self, exec_ctx: ExecContextId, index: usize) -> Option<String> {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .context_refusals
            .get(&exec_ctx)
            .and_then(|v| v.get(index).cloned())
    }

    /// Realpack-r20: the session's shim facts digest (`# decaf-shims 1 <digest>`), if any.
    pub(crate) fn facts_digest(&self) -> Option<&str> {
        self.facts.full_surface_digest()
    }

    /// Replace the table before installing a bridge for a different shim generator.
    pub fn with_routes(
        mut self,
        table: impl IntoIterator<Item = RouteSpec>,
    ) -> Result<Self, String> {
        self.routes = Routes::from_table(table)?;
        self.backend.raw_component_builders.clear();
        Ok(self)
    }

    /// Call a game or loader model from Rust through the session, by a route of
    /// the installed table. Models keep their state until a collection point.
    #[allow(dead_code, reason = "an embedder's entry; the fixture exercises it")]
    pub fn model_call(&mut self, route: i32, args: &[Value]) -> Result<Value, Fail> {
        self.ensure_models_bound()?;
        let route = Arc::clone(self.route(route)?);
        let model = self.backend.models(&route)?.model.ok_or_else(|| {
            let r = &route.member;
            Fail::Refuse(format!(
                "{}#{}{} has no model route",
                r.owner, r.name, r.descriptor
            ))
        })?;
        let id = self
            .backend
            .session()
            .routes()
            .get(model)
            .ok_or_else(|| Fail::Refuse("model route is not in the session's table".into()))?;
        self.backend
            .session()
            .enter()
            .call(id, None, args)
            .map_err(native_fail)
    }

    /// A route linked since the session was built: close the session and open
    /// it again over the same model table. Closing a session stores its state into
    /// the host and opening one adopts it back, so nothing is lost.
    ///
    /// Routes now bind into the model table at their first call, so the table
    /// itself needs no rebuild here. The session still closes and reopens at the
    /// same points it did when this rebuilt the table, because a session's store
    /// is also where the interpreter runs its collection check: moving it would
    /// move a collection.
    fn ensure_models_bound(&mut self) -> Result<(), Fail> {
        if self.backend.bound == self.routes.len() {
            return Ok(());
        }
        let session = self
            .backend
            .session
            .take()
            .ok_or_else(|| Fail::Refuse("the model session is closed".into()))?;
        let table = Arc::clone(session.routes());
        // H6: the open file streams belong to Java objects that outlive this session, so
        // their tables move to the next one (review round 2: they were dropped here).
        let (host, streams) = session
            .finish_keeping_streams()
            .map_err(|e| Fail::Refuse(format!("model session: {e}")))?;
        self.backend.open_session(host, table, self.routes.len());
        self.backend.session().adopt_streams(streams);
        Ok(())
    }

    /// A constructor answered with the handle it initialized: from now on the
    /// shim's handle stands for that value, as the interpreter's object would.
    fn install_constructor(
        &mut self,
        route: &Route,
        receiver: i64,
        answer: &Value,
    ) -> Result<(), Fail> {
        if route.member.name != "<init>"
            || receiver == 0
            || matches!(answer, Value::Void | Value::Ref(None))
        {
            return Ok(());
        }
        // A modelled constructor that answered a stopped server's object (none does today) is
        // refused like a crossing between two servers (`encode_value`), so nothing of a server's
        // is installed while none runs (re-review mi3).
        if self.server_stopped
            && let Value::Host(handle) = answer
            && ends_with_the_server(handle)
        {
            return Err(Fail::Refuse(format!(
                "{handle:?} was constructed after its server stopped; no server runs until the \
                 next start_server"
            )));
        }
        self.backend.host().retain(answer);
        self.live_lambdas.remove(&receiver);
        if let Some(previous) = self.handles.insert(receiver, answer.clone(), false) {
            self.release_handle_value(receiver, &previous);
        }
        Ok(())
    }

    fn route(&self, id: i32) -> Result<&Arc<Route>, Fail> {
        self.routes
            .get(id)
            .ok_or_else(|| Fail::Refuse(format!("invalid route {id}")))
    }

    pub fn unknown_count(&mut self) -> usize {
        self.backend.host().unknown_host_call_count()
            + self.constructor_counts_total
            + self.poison_counts_total
    }

    /// The counted calls and raised refusals of mod threads.
    pub(crate) fn thread_skips(&mut self) -> usize {
        self.backend.host().thread_counts() + self.thread_raised
    }

    /// Name what a mod thread counted since `before` (its counts and refusals), unless a refusal
    /// did already.
    fn note_thread_event(&mut self, before: (usize, usize)) {
        if self.backend.session.is_none() {
            return;
        }
        let host = self.backend.host();
        if host.thread_total() == before.0 || self.thread_raised != before.1 {
            return;
        }
        let call = host.last_thread_count().to_owned();
        if let Some(thread) = launch_notes::mod_thread() {
            self.thread_event = format!("{thread}: counted {call}");
        }
    }

    /// Non-panicking [`Self::unknown_count`], returning `None` if the model session (or its
    /// inner runtime) is absent after a failed reopen or collection point.
    fn try_unknown_count(&mut self) -> Option<usize> {
        let session = self.backend.session.as_mut()?;
        let host_count = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.host_mut().unknown_host_call_count()
        }))
        .ok()?;
        Some(host_count + self.constructor_counts_total + self.poison_counts_total)
    }

    /// The calls counted because the session was poisoned ([`Self::poison`]). The CLI's
    /// verdict, which does not add the constructor counts, adds these.
    pub fn poison_count(&self) -> usize {
        self.poison_counts_total
    }

    fn record_poison_count(&mut self, key: &str) {
        *self.poison_counts.entry(key.to_owned()).or_default() += 1;
        self.poison_counts_total += 1;
    }

    fn record_poison_once(&mut self, key: &str) {
        if let std::collections::btree_map::Entry::Vacant(entry) =
            self.poison_counts.entry(key.to_owned())
        {
            entry.insert(1);
            self.poison_counts_total += 1;
        }
    }

    /// Why the session was poisoned, if it was ([`Self::poison`]).
    pub fn poisoned(&self) -> Option<&str> {
        self.poisoned.as_deref()
    }

    /// Poison the session with `text`, unless it already is: the first reason stays. The
    /// `call` native's Java fast paths see it through [`SESSION_POISONED`], without the lock.
    fn mark_poisoned(&mut self, text: &str) {
        self.poisoned.get_or_insert_with(|| text.to_owned());
        SESSION_POISONED.store(true, Ordering::Release);
    }

    /// Mark the session poisoned by a panic that unwound out of a call into it (its payload),
    /// count the call, and give the refusal Java sees in its place. The model's state is
    /// whatever the unwind left: see the `poisoned` field.
    fn poison(&mut self, payload: Box<dyn std::any::Any + Send>) -> Fail {
        let key = if horizon_native_java::is_jar_source_refusal(&*payload) {
            POISONED_BY_JAR
        } else {
            POISONED_BY_PANIC
        };
        let why = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "a panic without a message".to_owned());
        // Even dropping a panic payload may unwind.
        decaf_hotspot::native::catch(|| drop(payload));
        self.record_poison_count(key);
        let text = format!("{key}: {why}");
        self.mark_poisoned(&text);
        Fail::Poisoned(text)
    }

    /// lazyparse: run a report's `read` of the resolved jar (its listeners, its event facts)
    /// after the entrypoints ran.
    ///
    /// The root jar's classes are dropped after resolve and parsed again from the jar on
    /// disk when a read needs all of one. A jar that changed on disk refuses that re-parse
    /// with a panic (`horizon_native_java::jar_bytes`). Here it is caught, and:
    ///
    /// - the session is poisoned, if it was not already;
    /// - it is counted under [`POISONED_BY_JAR`], unless that key already counted a refusal
    ///   (one changed jar, one count);
    /// - `Err` gives the refusal's text, so the report shows those facts as refused instead
    ///   of leaving them out or guessing them;
    /// - [`Self::report_refused`] is set, and the report's verdict is `refused`.
    ///
    /// Any other panic goes on unwinding.
    pub fn read_jar<R>(&mut self, read: impl FnOnce(&mut Self) -> R) -> Result<R, String> {
        let payload = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(self))) {
            Ok(answer) => return Ok(answer),
            Err(payload) if horizon_native_java::is_jar_source_refusal(&*payload) => payload,
            Err(payload) => std::panic::resume_unwind(payload),
        };
        let why = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "a panic without a message".to_owned());
        // Even dropping a panic payload may unwind.
        decaf_hotspot::native::catch(|| drop(payload));
        self.record_poison_once(POISONED_BY_JAR);
        let text = format!("{POISONED_BY_JAR}: {why}");
        self.mark_poisoned(&text);
        self.report_refused.get_or_insert_with(|| text.clone());
        Err(text)
    }

    /// Re-verify the mapped `facts.bin` cache's file identity (`fstat` on the retained open fd)
    /// and XXH64 checksum at end-of-launch/report time.
    ///
    /// On any mismatch, poisons the session under [`POISONED_BY_FACTS`] (counted once), sets
    /// [`Self::report_refused`], and returns `Err` so the launch report's verdict is `refused`
    /// and never clean.
    pub fn verify_facts(&mut self) -> Result<(), String> {
        if let Err(why) = self.facts.verify_integrity() {
            self.record_poison_once(POISONED_BY_FACTS);
            let text = format!("{POISONED_BY_FACTS}: {why}");
            self.mark_poisoned(&text);
            self.report_refused.get_or_insert_with(|| text.clone());
            return Err(text);
        }
        Ok(())
    }

    /// Record a mid-launch mutation of a consulted `.jarcache` rewrite cache file.
    ///
    /// Poisons the session under [`POISONED_BY_REWRITE_CACHE`] (counted once) and sets
    /// [`Self::report_refused`] so the launch report's verdict is `refused` and never clean.
    pub fn poison_rewrite_cache(&mut self, why: &str) {
        self.record_poison_once(POISONED_BY_REWRITE_CACHE);
        let text = format!("{POISONED_BY_REWRITE_CACHE}: {why}");
        self.mark_poisoned(&text);
        self.report_refused.get_or_insert(text);
    }

    /// Why a report's read of the resolved jar, facts cache or rewrite cache was refused
    /// ([`Self::read_jar`], [`Self::verify_facts`], [`Self::poison_rewrite_cache`]), if one was.
    pub fn report_refused(&self) -> Option<&str> {
        self.report_refused.as_deref()
    }

    /// Refuse, and count, a call into a poisoned session.
    fn refuse_if_poisoned(&mut self) -> Result<(), Fail> {
        let Some(why) = &self.poisoned else {
            return Ok(());
        };
        let text = format!("{POISONED_LATER} ({why})");
        self.record_poison_count(POISONED_LATER);
        Err(Fail::Poisoned(text))
    }

    /// What the bridge counted on its own side, per key: the constructors it counted and the
    /// calls a poisoning refused. That's [`Self::unknown_calls`] less the host's own counts,
    /// without copying the host's keys (an embedder drains it around every dispatch window).
    pub fn bridge_counts(&self) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for (site, count) in self.constructor_counts.iter().chain(&self.poison_counts) {
            *counts.entry(site.as_str()).or_default() += count;
        }
        counts
    }

    pub fn unknown_calls(&mut self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<_, _> = self
            .backend
            .host()
            .unknown_host_calls()
            .into_iter()
            .collect();
        for (site, count) in self.constructor_counts.iter().chain(&self.poison_counts) {
            *counts.entry(site.clone()).or_default() += count;
        }
        counts.into_iter().collect()
    }

    /// M1: the counted members whose totals grew since the last call, for the weaver to name the
    /// counts a Mixin config plugin's window made (`Counted.changed`). A count the host model or
    /// the bridge made has no name on the Java side.
    pub(crate) fn changed_counts(&mut self) -> Vec<String> {
        let now: BTreeMap<_, _> = self.unknown_calls().into_iter().collect();
        let changed = now
            .iter()
            .filter(|(key, count)| self.named_counts.get(*key).is_none_or(|was| was < count))
            .map(|(key, _)| key.clone())
            .collect();
        self.named_counts = now;
        changed
    }

    /// Keep the Java object of handle `id` alive for as long as a host model holds
    /// its value. The pin is a strong root plus one `StdHost::retain` hold, which
    /// [`Self::release_for_model`] releases: the embedder half of H4's
    /// `HostContext::retain`/`release` pair. Pinning a pinned handle changes nothing.
    pub fn retain_for_model(&mut self, env: &mut JNIEnv, id: i64) -> Result<(), Fail> {
        if self.model_pins.contains_key(&id) {
            return Ok(());
        }
        let value = self
            .handles
            .get(id)
            .cloned()
            .ok_or_else(|| Fail::Refuse(format!("cannot pin unlinked handle {id}")))?;
        let local = self.object_for(env, id)?;
        if local.is_null() {
            return Err(Fail::Refuse("collected handle".into()));
        }
        let object = env.new_global_ref(&local)?;
        // The lookup's local reference would outlive the pin on a long attachment.
        env.delete_local_ref(local)?;
        self.backend.host().retain(&value);
        self.model_pins.insert(id, ModelPin { value, object });
        Ok(())
    }

    /// Drop the pin [`Self::retain_for_model`] put on handle `id`, and say whether
    /// there was one. The object then lives as an ordinary handle for as long as
    /// Java reaches it.
    pub fn release_for_model(&mut self, id: i64) -> bool {
        let Some(pin) = self.model_pins.remove(&id) else {
            return false;
        };
        self.backend.host().release(&pin.value);
        true
    }

    pub(crate) fn install_registry_sync(&mut self, selected: bool) {
        self.registry_initialization = selected.then_some(false);
        self.install_delayed_freeze(selected);
    }

    /// The code Fabric runs before the game's bootstrap is over. `Plan::open` judged the registry
    /// sync and the root registry's contents from the selection of that time. A config added since
    /// can still apply to classes the bootstrap loads, so nothing read from the old selection holds.
    pub(crate) fn keep_registry_sync_after_pre_launch(&mut self) {
        let settled = self
            .model_context()
            .launch_mixin_selection()
            .is_some_and(|selection| !selection.all_uncertain);
        if !settled {
            self.install_registry_sync(false);
            self.install_root_walk(None);
        }
    }

    /// Only that built-in registries still accept intrusive holders during main. The other
    /// registry models need `install_registry_sync`.
    pub(crate) fn install_delayed_freeze(&mut self, selected: bool) {
        self.delayed_freeze = selected;
        self.before_freeze = false;
        self.client_simple_registries = false;
        self.sync_root_registry();
    }

    /// Admit `registerSimple`, and nothing else that needs `install_registry_sync`, on a client
    /// whose exact selection was reviewed (`loader::fabric::client_simple_registry_plan`). Call
    /// after `install_delayed_freeze`, which withdraws it.
    pub(crate) fn admit_client_simple_registries(&mut self) {
        self.client_simple_registries = self.delayed_freeze;
    }

    /// Inside a main initializer that may install a new simple registry: a server with the
    /// pinned registry sync, or a reviewed client before its delayed freeze.
    fn simple_registry_phase(&self) -> bool {
        self.registry_initialization == Some(true)
            || (self.client_simple_registries && self.before_freeze)
    }

    pub(crate) fn set_registry_initialization(&mut self, active: bool) {
        if let Some(open) = &mut self.registry_initialization {
            *open = active;
        }
        self.before_freeze = active && self.delayed_freeze;
    }

    /// The real registerSimple installs a non-defaulted MappedRegistry
    /// and keeps its loader for createContents. Only admit an actual
    /// RegistryBootstrap from the typed JVM route. Invalid operands go
    /// back through normal counted dispatch, including placeholder checks.
    fn register_simple(&mut self, env: &mut JNIEnv, args: &[Value]) -> Result<Option<Value>, Fail> {
        let declined = |reason: &str| {
            if horizon_native_java::epoch_ladder::on() {
                eprintln!("simple registry refused {reason}");
            }
            Ok(None)
        };
        if horizon_native_java::epoch_ladder::on() {
            eprintln!(
                "simple registry server={:?} reviewed_client={} before_freeze={}",
                self.registry_initialization, self.client_simple_registries, self.before_freeze
            );
        }
        const SAM: &str = "net/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap";
        if !self.simple_registry_phase()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return declined("phase or surface");
        }
        let [key @ Value::Host(k), loader @ Value::Host(l)] = args else {
            return declined("arguments");
        };
        if k.kind() != HostKind::ResourceKey || l.kind() != HostKind::Callback {
            return declined("operand kind");
        }
        let (Some(key_id), Some(loader_id)) = (self.handles.id(key), self.handles.id(loader))
        else {
            return declined("identity");
        };
        if !self.handles.java_origin(loader_id) {
            return declined("bootstrap origin");
        }
        let key_obj = self.object_for(env, key_id)?;
        let loader_obj = self.object_for(env, loader_id)?;
        if key_obj.is_null()
            || loader_obj.is_null()
            || !self.is_instance_of(env, &key_obj, "net/minecraft/resources/ResourceKey")?
            || !self.is_instance_of(env, &loader_obj, SAM)?
        {
            return declined("operand class");
        }
        let key_root = env.new_global_ref(&key_obj)?;
        let loader_root = env.new_global_ref(&loader_obj)?;
        let window = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .registry_window();
        let Some(registry) = self
            .backend
            .host()
            .install_simple_registry(key, loader, window)
        else {
            return declined("host");
        };
        self.backend.host_calls += 1;
        self.pin_global_for_session(key_id, key_root);
        self.pin_global_for_session(loader_id, loader_root);
        Ok(Some(registry))
    }

    /// A returned holder is a shim, so it does not physically hold its
    /// registered Java value. Pin the exact object and any interned entry
    /// key for the life of this registry, only after a successful write.
    fn pin_simple_entry(
        &mut self,
        env: &mut JNIEnv,
        ids: &[i64],
        answer: &Value,
    ) -> Result<(), Fail> {
        let &[registry, key, value] = ids else {
            return Ok(());
        };
        if !matches!(answer, Value::Host(h)
                    if matches!(h.kind(), HostKind::JarObject | HostKind::RegistryHolder))
            || !self
                .handles
                .get(registry)
                .is_some_and(|v| self.backend.host().is_simple_registry(v))
        {
            return Ok(());
        }
        for id in [key, value] {
            let Some(Value::Host(h)) = self.handles.get(id) else {
                continue;
            };
            if !matches!(h.kind(), HostKind::JarObject | HostKind::ResourceKey)
                || !self.backend.host().is_strongly_reachable_handle(h)
                || self.session_pins.contains_key(&id)
            {
                continue;
            }
            let obj = self.object_for(env, id)?;
            if obj.is_null() {
                return Err(Fail::Refuse("collected registered object".into()));
            }
            self.pin_for_session(env, id, &obj)?;
            env.delete_local_ref(obj)?;
        }
        Ok(())
    }

    /// The Java object pinned for handle `id`, if a model holds it.
    pub fn pinned_object(&self, id: i64) -> Option<GlobalRef> {
        self.model_pins.get(&id).map(|pin| pin.object.clone())
    }

    /// The Java object pinned for `value`: the JVM object of a callback a host
    /// model kept when it was registered, which a loader runs later.
    pub fn pinned_object_for(&self, value: &Value) -> Option<GlobalRef> {
        self.handles.id(value).and_then(|id| self.pinned_object(id))
    }

    /// Say which server runs, so the server's handle (`game/server`) crosses as the exact
    /// object vanilla 26.3 hands a mod: an `IntegratedServer` in a single player game, a
    /// `DedicatedServer` on a dedicated server (H10 in-game round 2). Neither overrides
    /// `toString`, `equals` or `hashCode`, so the object has `Object`'s identity semantics, and
    /// it is pinned ([`Self::should_session_pin`]): the game holds its server for the server's
    /// whole life. In a client a session outlives several servers: an integrated server's pin
    /// goes when it stops ([`Self::end_server`]).
    ///
    /// The class is fixed once said: one session never sees both kinds of server, and a
    /// server object of one class must not change class. Saying the other one is refused
    /// with the reason, and the class said first stays.
    pub fn set_server_class(&mut self, dedicated: bool) -> Result<(), String> {
        let class = if dedicated {
            DEDICATED_SERVER
        } else {
            INTEGRATED_SERVER
        };
        match self.server_class {
            None => {
                self.server_class = Some(class);
                Ok(())
            }
            Some(said) if said == class => Ok(()),
            Some(said) => Err(format!(
                "the session's server is a {said}; a firing named a {class}"
            )),
        }
    }

    /// Say which server runs, so the server's player list (`game/player-list`, the object
    /// `MinecraftServer#getPlayerList` answers) crosses as the exact class vanilla 26.3 makes:
    /// `IntegratedPlayerList` in a single player game, `DedicatedPlayerList` on a dedicated
    /// server. The server holds one in `MinecraftServer.playerList` for its whole run: the field
    /// is not final, but `setPlayerList` assigns it once, while the server starts
    /// (`DedicatedServer#initServer`, the `IntegratedServer` constructor), and nothing assigns
    /// it again. So the object is pinned for the server's run. Neither class, nor
    /// `PlayerList`, overrides `toString`, `equals` or `hashCode` (javap, 26.3 server and
    /// client jars), so the list has `Object`'s identity semantics. On NeoForge `PlayerList`
    /// also implements `IPlayerListExtension`, whose defaults override none of the three.
    ///
    /// **Hand-off (gamemodels r22).** The in-game embedder names the server through
    /// [`Self::start_server`] at each server's start. Until a server is named, the list crosses
    /// as it did before r22: a carrier of `PlayerList`, whose `getClass()` is counted. Naming
    /// the same kind again while the server runs is a no-op, so an embedder may say it at each
    /// firing.
    ///
    /// Refused (the reason comes back, and is already counted, so the embedder must not count
    /// it again):
    /// - the other kind: an object must not change class, so the kind said first stays;
    /// - any kind while the list has already crossed as a carrier of this server (review M3):
    ///   that object stays the list, so it stays a carrier, never pinned as the exact class;
    /// - any kind after [`Self::end_server`] (review M2): only [`Self::start_server`] starts
    ///   the next server, so a late firing or a client-side caller naming a server never
    ///   re-opens the stopped one.
    #[allow(
        dead_code,
        reason = "hand-off API (bridge.md, r22): the in-game embedder calls it; tests drive it here"
    )]
    pub fn set_player_list_class(&mut self, dedicated: bool) -> Result<(), String> {
        let class = if dedicated {
            DEDICATED_PLAYER_LIST
        } else {
            INTEGRATED_PLAYER_LIST
        };
        if self.server_stopped {
            return Err(self.counted_refusal(format!(
                "the server was named as a {class} after its server stopped; only start_server \
                 starts the next server"
            )));
        }
        match self.player_list_class {
            None if self.player_list_crossed() => Err(self.counted_refusal(format!(
                "the server's player list already crossed as a carrier of PlayerList; it stays \
                 that object, so it was not named a {class}"
            ))),
            None => {
                self.player_list_class = Some(class);
                Ok(())
            }
            Some(said) if said == class => Ok(()),
            Some(said) => Err(self.counted_refusal(format!(
                "the session's player list is a {said}; the server was named as a {class}"
            ))),
        }
    }

    /// **Hand-off (gamemodels r22, review M2).** A server starts: the in-game embedder calls
    /// this at each server's start, before the server's first firing (its command registration
    /// included), with the fact that names it (`EventFacade::dedicated`). It is the one way to
    /// start the server after [`Self::end_server`]: it clears the stop, lets go of anything of
    /// the stopped server's still known (nothing crosses between two servers, so this is a
    /// guard), and names the server's player list ([`Self::set_player_list_class`], whose
    /// refusals it returns). Call this on the first start too. Naming the list alone cannot
    /// record the first start if the embedder later misses the stop.
    #[allow(
        dead_code,
        reason = "hand-off API (bridge.md, r22): the in-game embedder calls it; tests drive it here"
    )]
    ///
    /// A server started after another stopped in this session is counted once, under
    /// [`horizon_native_java::SECOND_SERVER`] (r22 second read): what the first server made can
    /// still reach the second through ways the release does not follow (a value inside another
    /// host object, a collection under fixed text, the host's caches), so the second server's
    /// run is never clean until each is closed with a test. The count stops nothing: the server
    /// starts, and every call answers as it would.
    ///
    /// The count keys on the starts, not on the stop (re-review MA1): a second `start_server`
    /// with no `end_server` between (an embedder that missed a `SERVER_STOPPED`, a server that
    /// failed in `initServer`) retires the old levels and is counted the same.
    pub fn start_server(&mut self, dedicated: bool) -> Result<(), String> {
        let second = self.servers_started > 0 || self.server_stopped;
        self.servers_started = self.servers_started.saturating_add(1);
        let sealed = self.backend.host().server_views_stopped();
        self.backend.host().start_server_views();
        let detached = self.detach_level_views();
        if self.server_stopped || sealed {
            self.release_server_models();
            self.server_stopped = false;
        } else if second {
            self.release_scoped_server_handles();
        } else {
            // The first start can follow a bootstrap crossing. A player list
            // already exposed as an unnamed carrier must stay that same object.
            for key in ["game/server", PLAYER_LIST_KEY] {
                let probe = Value::Host(HostRef::new(HostKind::GameSingleton, key));
                if let Some(id) = self.handles.id(&probe) {
                    let prior = self.handles.get(id).expect("live reverse entry").clone();
                    let scoped = self.backend.host().scope_server_level(prior);
                    self.handles
                        .insert(id, scoped, self.handles.java_origin(id));
                }
            }
        }
        if second {
            self.ledger
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .close_registry_window();
            self.refusals
                .push(horizon_native_java::SECOND_SERVER.to_owned());
        }
        detached?;
        self.set_player_list_class(dedicated)
    }

    /// Count a refusal the bridge itself makes for an embedder's call, and give its reason
    /// back.
    fn counted_refusal(&mut self, reason: String) -> String {
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .close_registry_window();
        self.refusals.push(reason.clone());
        reason
    }

    /// Whether the server's player list has a live handle: one that crossed while no class was
    /// said, so a carrier. One lookup by kind and key, as a crossing finds it.
    fn player_list_crossed(&self) -> bool {
        let list = Value::Host(HostRef::new(HostKind::GameSingleton, PLAYER_LIST_KEY));
        self.handles.id(&list).is_some()
    }

    /// The exact class a game-model handle crosses as, when the handle says which object it is
    /// and the facts hold the class as a concrete shim:
    /// - the running server's player list, once [`Self::set_player_list_class`] said which;
    /// - a server player of a known session and life (`game/player/<uuid>/<session>.<life>`,
    ///   `HostRef::canonical`): a `ServerPlayer`. The façade lists only players the server's
    ///   list holds, which vanilla builds as `ServerPlayer` itself (`PlayerList#placeNewPlayer`,
    ///   `#respawn`). A player whose session is unknown (`game/player/<uuid>`) may be any of
    ///   their objects, so it stays a carrier, its identity counted;
    /// - the item frame the running event is about and the stack an attacked one holds
    ///   (`StdHost::attacked_frame_class`), and a nonempty stack the acting player holds
    ///   (`StdHost::held_stack_in_firing`).
    ///
    /// Between two servers ([`Self::end_server`]) neither: no server holds them, and
    /// `encode_value` refuses them before asking.
    fn exact_game_class(&self, handle: &HostRef) -> Option<&'static str> {
        // LevelResource.ROOT is a JVM static, independent of any world.
        if server_objects::is_root(handle) {
            return self.pinned_fabric_surface().then_some(LEVEL_RESOURCE);
        }
        // So is ItemStack.EMPTY.
        if self.reads_empty_stack(handle) {
            return self
                .facts
                .class(ITEM_STACK)
                .is_some_and(|shim| !shim.needs_adapter)
                .then_some(ITEM_STACK);
        }
        if self.server_stopped {
            return None;
        }
        let class = match handle.kind() {
            HostKind::GameSingleton if handle.key() == PLAYER_LIST_KEY => self.player_list_class?,
            HostKind::GameSingleton
                if self.player_list_class.is_some() && self.pinned_fabric_surface() =>
            {
                server_objects::owned_class(handle.key())?
            }
            HostKind::GameEntity
                if handle.key().starts_with(PLAYER_PREFIX) && handle.canonical() =>
            {
                SERVER_PLAYER
            }
            HostKind::GameTransient if self.backend.host_ref()?.held_stack_in_firing(handle) => {
                ITEM_STACK
            }
            // `GameValue` is `ItemStack.EMPTY`, what an empty frame holds.
            HostKind::GameEntity | HostKind::GameTransient | HostKind::GameValue => {
                self.backend.host_ref()?.attacked_frame_class(handle)?
            }
            _ => return None,
        };
        self.facts
            .class(class)
            .is_some_and(|shim| !shim.needs_adapter)
            .then_some(class)
    }

    /// Hold the Java object of a player's current life for as long as the game would
    /// ([`Self::player_pins`]): a `ServerPlayer` that crossed with a known life is in the
    /// server's player list until its next life or its logout.
    ///
    /// Only a life newer than any this player had is pinned. A newer key for the same UUID (a
    /// respawn's or End exit's new life, a relog's new session) replaces the pin, and the old
    /// object is left to whoever still holds it, as Java leaves the old `ServerPlayer`. An older
    /// life crossing again (the clone's `oldPlayer`, `game_object::previous_player_value`) is
    /// not pinned: the game does not hold it. A dimension change keeps the key, so it keeps the
    /// pin and the object. A player who left keeps their last life as the mark, so a late
    /// crossing of it pins nothing. Any other value is left alone.
    fn pin_current_player(
        &mut self,
        env: &mut JNIEnv,
        value: &Value,
        obj: &JObject,
    ) -> Result<(), Fail> {
        let Value::Host(handle) = value else {
            return Ok(());
        };
        // A player crossing after their server stopped is no running server's: never held, so
        // nothing of the stopped world is pinned for the next one.
        if handle.kind() != HostKind::GameEntity || !handle.canonical() || self.server_stopped {
            return Ok(());
        }
        let Some((uuid, life)) = player_key_life(handle.key()) else {
            return Ok(());
        };
        if self
            .player_pins
            .get(&uuid)
            .is_some_and(|pin| pin.life >= life)
        {
            return Ok(());
        }
        let object = env.new_global_ref(obj)?;
        // Dropping the replaced pin releases its global reference.
        self.player_pins.insert(
            uuid,
            PlayerPin {
                key: handle.key().to_owned(),
                life,
                object: Some(object),
            },
        );
        Ok(())
    }

    /// **Hand-off (gamemodels r22).** The player `uuid` left the server (`PlayerList#remove`):
    /// the game no longer holds their `ServerPlayer`, so the bridge lets go of it too. A mod
    /// that kept it keeps it, as in Java. Says whether an object was held. The in-game embedder
    /// calls this from its logout firing, after the listeners ran (they may still be handed the
    /// leaving player, the same object).
    #[allow(
        dead_code,
        reason = "hand-off API (bridge.md, r22): the in-game embedder calls it; tests drive it here"
    )]
    pub fn player_left(&mut self, uuid: u128) -> bool {
        // Release the server's root. A mod retaining the old Java listener
        // keeps its handle, never a reference into the next login.
        let prefix = format!("game/server-owned/play/{uuid:032x}/");
        // Each of the player's lives' `Abilities` (one per `ServerPlayer`) goes with them too.
        let abilities = format!("game/server-owned/abilities/{uuid:032x}/");
        for id in self.handles.ids_where(|value| {
            matches!(value, Value::Host(h)
                if h.kind() == HostKind::GameSingleton
                    && (h.key().starts_with(&prefix) || h.key().starts_with(&abilities)))
        }) {
            self.session_pins.remove(&id);
        }
        self.attachments_player_left(uuid);
        self.player_pins
            .get_mut(&uuid)
            .and_then(|pin| pin.object.take())
            .is_some()
    }

    /// **Hand-off (gamemodels r22, ingame-r5 review M1).** The running server stopped. In a
    /// client each single player world is a new `IntegratedServer` (`Minecraft.doWorldLoad`
    /// builds one per world) with its own `PlayerList` and its own `ServerPlayer`s, but the
    /// host keys every world's alike (`game/player-list`, `game/player/<uuid>/<session>.<life>`),
    /// so without this world 2 would be handed world 1's objects. Every handle that ends with
    /// the server ([`ends_with_the_server`]: its list, players, entities, levels, registry
    /// access, transients, command dispatcher, ...) goes, with its session pin; every held
    /// player life goes; the list's class is unsaid; and the host forgets the server's state
    /// (`StdHost::end_server`: its saved data, levels, command tree, players' menus and
    /// attachments, levels' streams). A mod that kept a stopped world's object still has it;
    /// handed back, the bridge no longer knows it and refuses, where vanilla would answer from a
    /// dead server. Answers how many handles went.
    ///
    /// Until the next [`Self::start_server`] nothing of a server's crosses: a late firing that
    /// hands out a player, the list, a level or any other object of the server is refused at
    /// the crossing, and counted when the refusal is thrown, and naming a server
    /// ([`Self::set_player_list_class`]) is refused and counted. So nothing re-pins the stopped
    /// world.
    ///
    /// One hook for both lanes: the in-game embedder calls it once per integrated
    /// `SERVER_STOPPED`, after the listeners ran (after `java_server_stopped`), on the owner
    /// thread (`embed::run_listeners`). Calling it again before the next start releases nothing
    /// (docs/hotspot/bridge.md, "Hand-off: the player list and server players").
    #[allow(
        dead_code,
        reason = "hand-off API (bridge.md, r22): the in-game embedder calls it; tests drive it here"
    )]
    pub fn end_server(&mut self) -> usize {
        let released = self.release_server_models();
        self.backend.host().end_server();
        self.player_list_class = None;
        self.server_stopped = true;
        released
    }

    /// Let go of every handle that ends with the server, with its session pin, and of every
    /// held player life. How many handles went.
    fn release_server_models(&mut self) -> usize {
        let ids = self.handles.ids_where(
            |value| matches!(value, Value::Host(handle) if ends_with_the_server(handle)),
        );
        self.release_server_handles(&ids);
        self.player_pins.clear();
        self.player_profiles.clear();
        self.drop_attachment_lives();
        ids.len()
    }

    // Canonical keys are shared across servers. A missed stop must still
    // retire the objects that carry the old attempt's scope.
    fn release_scoped_server_handles(&mut self) {
        let ids = self.handles.ids_where(|value| {
            let Value::Host(handle) = value else {
                return false;
            };
            match handle.kind() {
                HostKind::GameLevel => handle.key().starts_with("game/level/"),
                HostKind::GameSingleton => {
                    matches!(handle.key(), "game/server" | "game/player-list")
                        || handle.key().starts_with("game/server-owned/")
                }
                _ => false,
            }
        });
        self.release_server_handles(&ids);
        self.player_profiles.clear();
        self.drop_attachment_lives();
    }

    fn release_server_handles(&mut self, ids: &[i64]) {
        for &id in ids {
            // Dropping the `GlobalRef` deletes the JVM's strong root; the caller's thread is
            // attached (the owner thread, in `embed::run_listeners`).
            self.session_pins.remove(&id);
            if matches!(self.handles.get(id),Some(Value::Host(h)) if h.kind()==HostKind::GameLevel)
            {
                self.release_for_model(id);
            }
            if let Some(value) = self.handles.remove(id) {
                self.release_handle_value(id, &value);
                self.handle_released(id);
            }
        }
    }

    /// The key of the life whose object the bridge holds for player `uuid`, if it holds one.
    #[allow(
        dead_code,
        reason = "hand-off API (bridge.md, r22): the in-game embedder calls it; tests drive it here"
    )]
    pub fn pinned_player_life(&self, uuid: u128) -> Option<&str> {
        self.player_pins
            .get(&uuid)
            .filter(|pin| pin.object.is_some())
            .map(|pin| pin.key.as_str())
    }

    /// The exact class `handle` crosses as when it is the running server's
    /// ([`Self::set_server_class`]).
    fn exact_server_class(&self, handle: &HostRef) -> Option<&'static str> {
        (!self.server_stopped
            && handle.kind() == HostKind::GameSingleton
            && handle.key() == SERVER_KEY)
            .then_some(self.server_class)
            .flatten()
    }

    /// Strongly pin the canonical Java object for `id` in [`Self::session_pins`] for the
    /// lifetime of this session so GC cannot collect and re-mint it with a new identity.
    pub(crate) fn pin_for_session(
        &mut self,
        env: &mut JNIEnv,
        id: i64,
        obj: &JObject,
    ) -> Result<(), Fail> {
        if let std::collections::btree_map::Entry::Vacant(slot) = self.session_pins.entry(id) {
            slot.insert(env.new_global_ref(obj)?);
        }
        Ok(())
    }

    /// `Object#hashCode` on a carrier that keeps `Object.hashCode` (26.3) and lives for the whole
    /// run: either a dedicated server's vanilla `ServerLevel` (`StdHost::level_lives_for_the_run`)
    /// or a canonical vanilla `GameRegistryObject` (`is_identity_hashed_registry_object`, e.g.
    /// `Block`, `Item`, `EntityType`, `BlockEntityType`), or a captured `SoundType` constant no
    /// Mixin targets (`keeps_sound_type_hash`). Returns the identity hash of the one
    /// Java object standing for that carrier, pinned for the session first, so the JVM keeps that
    /// object, and its hash, for as long as the session lives. It is also what
    /// `System.identityHashCode` gives on that object, which the sandbox lets through.
    /// `None` for every other call and receiver, which the host model answers (an identity hash it
    /// cannot give is counted there).
    fn carrier_identity_hash(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
    ) -> Result<Option<i32>, Fail> {
        let member = &route.member;
        if member.name != "hashCode"
            || member.descriptor != "()I"
            || member.owner != "java/lang/Object"
        {
            return Ok(None);
        }
        let Some(value) = receiver else {
            return Ok(None);
        };
        let lives_for_run = self.backend.host().level_lives_for_the_run(value)
            || matches!(value, Value::Host(h) if is_identity_hashed_registry_object(h))
            || self.keeps_sound_type_hash(value);
        if !lives_for_run {
            return Ok(None);
        }
        // Not pinned, the object could be collected and made again with another hash
        // while the carrier lives on: no exact answer without the pin.
        let Some(id) = self.handles.id(value) else {
            return Ok(None);
        };
        self.pin_for_session(env, id, recv)?;
        let hash = env
            .call_static_method(
                "java/lang/System",
                "identityHashCode",
                "(Ljava/lang/Object;)I",
                &[JValue::Object(recv)],
            )?
            .i()?;
        Ok(Some(hash))
    }

    /// Whether `value` is a captured `SoundType` constant whose `hashCode` is `Object`'s in this
    /// launch. 26.3 `SoundType` extends `Object`, implements nothing and declares neither
    /// `hashCode` nor `equals` (javap). Every captured key is one distinct `static final` object
    /// of exactly that class (`bootstrap_constants.rs`), pinned when it crosses.
    ///
    /// A Mixin on the class could add a `hashCode`, `@Unique` or not, or replace a constant in
    /// `<clinit>`. `StdHost::game_class_exact` lets a `@Unique` method pass because it replaces
    /// none of the target's own, but this one would override `Object`'s. So no Mixin may target
    /// the class at all, by both the read selection (`entity_mixins`, the untouched-owner rule)
    /// and the launch's list, and a pending, incomplete or since changed one proves nothing.
    fn keeps_sound_type_hash(&mut self, value: &Value) -> bool {
        const SOUND_TYPE: &str = "net/minecraft/world/level/block/SoundType";
        if !matches!(value, Value::Host(h) if h.kind() == HostKind::SoundType && h.canonical())
            || !self.pinned_fabric_surface()
        {
            return false;
        }
        let listed = self.backend.model_context().mixin_selection(SOUND_TYPE);
        listed.is_none_or(|l| l.complete && l.mixins.is_empty())
            && self
                .backend
                .host()
                .entity_mixins(SOUND_TYPE)
                .is_some_and(<[_]>::is_empty)
    }

    /// Pin an already-allocated `GlobalRef` in [`Self::session_pins`] (used when a
    /// lifecycle registration binds a mod-created object such as `AttachmentType` into a
    /// strongly reachable registry).
    pub(crate) fn pin_global_for_session(&mut self, id: i64, global: GlobalRef) {
        self.session_pins.entry(id).or_insert(global);
    }

    /// Whether `value` has a strongly reachable real-game counterpart (static `final`,
    /// registered registry entry, or loader singleton) whose Java object must stay pinned
    /// for this session.
    fn should_session_pin(&mut self, value: &Value) -> bool {
        let Value::Host(handle) = value else {
            return false;
        };
        if handle.is_parsed_fabric_version() {
            return false;
        }
        if matches!(
            handle.class(),
            Some(GAME_RULE_CATEGORY | FABRIC_BOOLEAN_BUILDER)
        ) {
            return handle.kind() == HostKind::GameRuleCategory
                && self.exact_shim_class(handle).is_some();
        }
        if is_entity_type_handle(handle) {
            return self.verified_entity_type(handle);
        }
        // Only the object of EMPTY. A record `with` made lives as long as Java holds it.
        if handle.class() == Some(block_item_state::BLOCK_ITEM_STATE) {
            return handle.is_empty_block_item_state() && self.exact_shim_class(handle).is_some();
        }
        // Fresh factory calls are kept by their actual JVM references.
        // The per-class static pin policy applies to captured fields only.
        if handle.kind() == HostKind::JvmProperty {
            return false;
        }
        if is_chat_handle(handle) {
            return self.exact_shim_class(handle).is_some()
                && self.backend.host().is_strongly_reachable_handle(handle);
        }
        // Only the six constants live in static fields. A mod's own
        // `new InteractionResult.Pass()` is held by whoever keeps it.
        if handle.class().is_some_and(is_interaction_result) {
            return self.exact_shim_class(handle).is_some();
        }
        // Neither a fresh set nor a jar object naming a property class
        // may acquire a static pin.
        if handle.kind() == HostKind::FeatureFlagSet {
            return matches!(handle.key(), "vanilla:1" | "empty:0")
                && self.exact_shim_class(handle).is_some();
        }
        if matches!(
            handle.class(),
            Some(
                ENUM_PROPERTY
                    | BOOLEAN_PROPERTY
                    | INTEGER_PROPERTY
                    | COLOR_COLLECTION
                    | BRUSHABLE_BLOCK
                    | TOOL_MATERIAL
                    | poi_types::OWNER
            )
        ) {
            return self.exact_shim_class(handle).is_some();
        }
        if self.supports_transfer_api() && transfer::static_root(handle) {
            return true;
        }
        if session_pinned_kind(self.loader_exact, handle.kind())
            || is_identity_hashed_registry_object(handle)
        {
            return true;
        }
        // A static field owns the sole EMPTY record across server restarts. No
        // other item-part transient gets that lifetime from this exception.
        if is_empty_bees(handle) && self.exact_shim_class(handle) == Some(BEES_COMPONENT) {
            return true;
        }
        // The server's player list: `EXACT_SHIM_IDENTITY_OBJECT`'s `PinPolicy::Always` for its
        // class, which the handle itself does not name (`HostRef::class` is `None`). A player's
        // object is held per life instead (`pin_current_player`), never for the session.
        if self.exact_server_class(handle).is_some()
            || (server_objects::is_root(handle) && self.exact_game_class(handle).is_some())
            || self.reads_empty_stack(handle)
            || (handle.kind() == HostKind::GameSingleton && self.exact_game_class(handle).is_some())
        {
            return true;
        }
        if let Some(exact) = handle.class()
            && let Some(entry) = exact_shim_entry(exact)
        {
            return match entry.pin {
                PinPolicy::Always(_) => true,
                PinPolicy::WhenHostStronglyReachable(_) => {
                    self.backend.host().is_strongly_reachable_handle(handle)
                }
                PinPolicy::ValueObject(_) | PinPolicy::OwnerGraph(_) => false,
            };
        }
        // A dedicated server's vanilla level lives for the run: its one Java object is pinned
        // the moment it crosses, not at its first `hashCode()` (r21 review F6.3). A mod that
        // took `System.identityHashCode(level)` first and then dropped the object would
        // otherwise see another object, with another hash, for the same level after a GC.
        if self.backend.host().level_lives_for_the_run(value) {
            return true;
        }
        self.backend.host().is_strongly_reachable_handle(handle)
    }

    /// Drain the strong pin (future + JDK `AsyncRun`/`AsyncSupply` runner) for a queued
    /// `DeferredWork` (`serial` is the monotonic per-host task serial from `DeferredTask.serial`)
    /// so `loader::neoforge::run_work` can execute it. Never removes the handle from
    /// `self.handles`, so a future saved in a mod field stays linked in `Bridge.IDS` after
    /// `run_work`.
    pub fn take_deferred_work(&mut self, serial: usize) -> Option<DeferredPin> {
        self.deferred_pins.remove(&serial)
    }

    /// A Fabric `main` or `client` entrypoint is about to run. `Minecraft.submit` keeps its task
    /// only on the pinned release surface, whose methods the queue was read from.
    pub(crate) fn begin_client_entrypoints(&mut self) {
        let pinned = self.pinned_fabric_surface();
        let host = self.backend.host();
        host.begin_client_entrypoints();
        if pinned {
            host.accept_client_tasks();
        }
    }

    /// The next submitted client task and its pinned runner. The inner `None` is a task whose
    /// future never reached Java.
    pub(crate) fn take_client_task(&mut self) -> Option<Option<DeferredPin>> {
        let serial = self.backend.host().take_client_task()?;
        Some(self.take_deferred_work(serial))
    }

    /// The value a Java object adopted through `Bridge.adopt` stands for.
    pub fn adopted_value(&self, id: i64) -> Result<Value, String> {
        self.handles
            .get(id)
            .cloned()
            .ok_or_else(|| format!("JVM object {id} has no bound host value"))
    }

    /// A NeoForge run: listener registration goes through the jar's own
    /// validator, and an object the JVM allocated from a shim class is
    /// answered by the model session.
    pub fn set_neoforge_jar(&mut self, jar: Arc<NativeJar>) {
        self.backend.neoforge_jar = Some(jar);
    }

    /// The pinned Java object of the first live crossed lambda whose key contains `part`.
    pub fn model_object(&self, part: &str) -> Option<GlobalRef> {
        let id = self
            .live_lambdas
            .iter()
            .find(|(_, key)| key.contains(part))?
            .0;
        self.pinned_object(*id)
    }

    /// How many lambdas have crossed into the host so far.
    pub fn lambdas_crossed(&self) -> usize {
        self.lambdas_crossed
    }

    /// How many of them still have a live handle.
    pub fn live_lambdas(&self) -> usize {
        self.live_lambdas.len()
    }

    fn lambda_crossed(&mut self, key: &str, id: i64) {
        self.lambdas_crossed += 1;
        self.live_lambdas.insert(id, key.to_owned());
    }

    /// The keys of the live crossed lambdas, for a diagnostic.
    pub fn live_lambda_keys(&self) -> impl Iterator<Item = &str> {
        self.live_lambdas.values().map(String::as_str)
    }

    /// A handle's value is gone: nothing crossed through it is live any more.
    fn handle_released(&mut self, id: i64) {
        self.live_lambdas.remove(&id);
        self.stored_strings.remove(&id);
        self.stored_doubles.remove(&id);
        self.vec3.released(id);
        self.translations.released(id);
        self.block_items.release(id);
        self.attachment_handlers
            .retain(|(builder, _), _| *builder != id);
    }

    /// The Java `String` for a stored-field route's answer (`Route::stored_string`) on
    /// `receiver` (a handle ID, or 0 for a static field): the object this route answered last
    /// time on this receiver when the text is unchanged, otherwise a new one, kept for the next
    /// read. On the JVM, reading one field twice gives one object.
    fn stored_string<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        text: &str,
        receiver: i64,
        route: i32,
    ) -> Result<JObject<'l>, Fail> {
        let entries = self.stored_strings.entry(receiver).or_default();
        if let Some((_, kept, object)) = entries.iter().find(|(r, _, _)| *r == route)
            && kept == text
        {
            return Ok(env.new_local_ref(object.as_obj())?);
        }
        let object: JObject<'l> = env.new_string(text)?.into();
        let global = env.new_global_ref(&object)?;
        entries.retain(|(r, _, _)| *r != route);
        entries.push((route, text.to_owned(), global));
        Ok(object)
    }

    /// The Java `Double` for a stored-double route's answer (`Route::stored_double`) on `receiver`.
    fn stored_double<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: f64,
        receiver: i64,
        route: i32,
    ) -> Result<JObject<'l>, Fail> {
        let bits = value.to_bits();
        if let Some(entries) = self.stored_doubles.get(&receiver)
            && let Some((_, kept, object)) = entries.iter().find(|(r, _, _)| *r == route)
            && *kept == bits
        {
            return Ok(env.new_local_ref(object.as_obj())?);
        }
        let object = self.boxed(env, Upcall::DoubleValueOf, JValue::Double(value).as_jni())?;
        let global = env.new_global_ref(&object)?;
        let entries = self.stored_doubles.entry(receiver).or_default();
        entries.retain(|(r, _, _)| *r != route);
        entries.push((route, bits, global));
        Ok(object)
    }

    /// How many receivers have a stored-field `String` kept (`stored_string`).
    #[cfg(test)]
    pub fn stored_string_receivers(&self) -> usize {
        self.stored_strings.len()
    }

    /// How many Java objects host models hold.
    pub fn model_pin_count(&self) -> usize {
        self.model_pins.len()
    }

    /// Pin, or give back, what the route's model kept of its Java-origin
    /// arguments. Run once the model has answered: a call it did not accept
    /// kept nothing.
    fn keep_model_arguments(
        &mut self,
        env: &mut JNIEnv,
        route: &routes::Route,
        receiver: i64,
        args: &[i64],
        answer: &Value,
    ) -> Result<(), Fail> {
        let keeps = match (route.keeps, answer) {
            (Keeps::Accepted(_), Value::Int(0)) => Keeps::None,
            (keeps, _) => keeps,
        };
        match keeps {
            Keeps::None => {}
            Keeps::Argument(i) | Keeps::Accepted(i) => {
                if let Some(&id) = args.get(i) {
                    self.pin_java_object(env, id)?;
                }
            }
            Keeps::BuilderCodec => {
                // A successful setter returns the builder and normal encoding
                // updates its references. A counted answer encodes a different
                // object, so release the obsolete root here on both transports.
                if matches!(answer, Value::Host(h) if h.kind() == HostKind::UnknownValue)
                    && let Some(value @ Value::Host(h)) = self.handles.get(receiver)
                    && h.kind() == HostKind::JarObject
                    && h.class() == Some(route.member.owner.as_str())
                {
                    let value = value.clone();
                    let object = self.object_for(env, receiver)?;
                    if object.is_null() {
                        return Err(Fail::Refuse("collected codec builder".into()));
                    }
                    self.root_component_inputs(env, &value, &object)?;
                    env.delete_local_ref(object)?;
                }
            }
            Keeps::RegisteredProduct(i) => {
                // A bare Holder$Reference carries a host key. Pin the product
                // just as encoding Registry.register's result does, so the JVM
                // traces its stored fields for this session only.
                if let Some(&id) = args.get(i)
                    && let Some(value @ Value::Host(h)) = self.handles.get(id)
                    && h.kind() == HostKind::JarObject
                    && matches!(h.class(), Some(COMPONENT_TYPE | entity_data::ENTITY_TYPE))
                    && !self.handles.java_origin(id)
                    && !java_allocated(value)
                    && self.backend.host().is_strongly_reachable_handle(h)
                {
                    let object = self.object_for(env, id)?;
                    if object.is_null() {
                        return Err(Fail::Refuse("collected registered product".into()));
                    }
                    self.pin_for_session(env, id, &object)?;
                    env.delete_local_ref(object)?;
                }
            }
            Keeps::Release(i) => {
                if let Some(&id) = args.get(i) {
                    self.release_for_model(id);
                }
            }
            Keeps::Replace { argument, role } => {
                // The builder keeps one handler of this kind. The one it kept
                // is given back now, and the new one is kept in its place.
                let current = args.get(argument).copied().unwrap_or(0);
                let previous = self
                    .attachment_handlers
                    .insert((receiver, role), current)
                    .unwrap_or(0);
                if previous != current && previous != 0 {
                    self.release_for_model(previous);
                }
                self.pin_java_object(env, current)?;
            }
        }
        Ok(())
    }

    /// Keep a Java-origin argument's object for a model that stored it.
    fn pin_java_object(&mut self, env: &mut JNIEnv, id: i64) -> Result<(), Fail> {
        if id != 0 && self.handles.java_origin(id) {
            self.retain_for_model(env, id)?;
        }
        Ok(())
    }

    fn audited_raw_builder(env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
        let class = env.get_object_class(object)?;
        let audited = env
            .call_static_method(
                "decaf/rt/Carriers",
                "isDataBuilderShim",
                "(Ljava/lang/Class;)Z",
                &[JValue::Object(&class)],
            )?
            .z()?;
        env.delete_local_ref(class)?;
        Ok(audited)
    }

    // On an ordinary setter the builder is a reused handle. On build the result is a new
    // carrier. In both cases track the model's exact current inputs, releasing overwritten
    // ones. An opaque game constant that has never crossed needs no JVM root.
    fn root_component_inputs(
        &mut self,
        env: &mut JNIEnv,
        value: &Value,
        object: &JObject,
    ) -> Result<(), Fail> {
        if !matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject
                && matches!(h.class(), Some(COMPONENT_BUILDER | COMPONENT_TYPE)))
        {
            return Ok(());
        }
        let Some(inputs) = self.backend.host().data_component_inputs(value) else {
            return Ok(());
        };
        let ids = inputs.map(|input| input.and_then(|v| self.handles.id(v)));
        let raw_builder = java_allocated(value);
        let fields = if raw_builder {
            // A mod directly constructing the exact builder shim gets none of the
            // generated carrier fields. Use only its two verified, declared fields.
            if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
                return Ok(());
            }
            if !Self::audited_raw_builder(env, object)? {
                return Err(Fail::Refuse("unaudited data component builder".into()));
            }
            [
                ("codec", "Lcom/mojang/serialization/Codec;"),
                ("streamCodec", "Lnet/minecraft/network/codec/StreamCodec;"),
            ]
        } else {
            [
                ("decaf$persistentCodec", "Ljava/lang/Object;"),
                ("decaf$networkCodec", "Ljava/lang/Object;"),
            ]
        };
        for ((name, descriptor), id) in fields.into_iter().zip(ids) {
            let codec = if let Some(id) = id {
                let codec = self.object_for(env, id)?;
                if codec.is_null() {
                    return Err(Fail::Refuse("collected data component codec".into()));
                }
                codec
            } else {
                JObject::null()
            };
            if raw_builder
                && !codec.is_null()
                && !self.is_instance_of(env, &codec, &descriptor[1..descriptor.len() - 1])?
            {
                return Err(Fail::Refuse("wrong data component codec type".into()));
            }
            env.set_field(object, name, descriptor, JValue::Object(&codec))?;
            env.delete_local_ref(codec)?;
        }
        Ok(())
    }

    /// A box's `valueOf`, through the cache.
    fn boxed<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        which: Upcall,
        argument: jni::sys::jvalue,
    ) -> Result<JObject<'l>, Fail> {
        match self.upcall(env, which, &[argument])? {
            Answer::Object(object) => Ok(object),
            Answer::Long(_) => Err(Fail::Jni),
        }
    }

    /// Call one of the hot upcalls through its cached class and method ID. Looking
    /// both up by name costs about 950 ns per call on HotSpot; an ID found once
    /// costs about 110 ns. The caller passes the method's exact argument types.
    fn upcall<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        which: Upcall,
        args: &[jni::sys::jvalue],
    ) -> Result<Answer<'l>, Fail> {
        let index = which as usize;
        if self.upcalls.len() <= index {
            self.upcalls.resize_with(index + 1, || None);
        }
        if self.upcalls[index].is_none() {
            let (owner, name, descriptor) = which.member();
            let class = env.find_class(owner)?;
            let method = env.get_static_method_id(&class, name, descriptor)?;
            self.upcalls[index] = Some(Cached {
                class: env.new_global_ref(&class)?,
                method: MethodId(method.into_raw()),
            });
        }
        let Some(cached) = self.upcalls[index].as_ref() else {
            unreachable!("the upcall was just cached")
        };
        let class = <&JClass>::from(cached.class.as_obj());
        let long = jni::signature::ReturnType::Primitive(jni::signature::Primitive::Long);
        let object = jni::signature::ReturnType::Object;
        // SAFETY: the ID is this method on this class, called with its exact
        // argument types, and the class is a global reference.
        let value = unsafe {
            env.call_static_method_unchecked(
                class,
                JStaticMethodID::from_raw(cached.method.0),
                if which.answers_long() { long } else { object },
                args,
            )
        }?;
        Ok(if which.answers_long() {
            Answer::Long(value.j()?)
        } else {
            Answer::Object(value.l()?)
        })
    }

    /// The Java object behind handle `id`, or null once it is collected.
    fn object_for<'l>(&mut self, env: &mut JNIEnv<'l>, id: i64) -> Result<JObject<'l>, Fail> {
        match self.upcall(env, Upcall::Object, &[JValue::Long(id).as_jni()])? {
            Answer::Object(object) => Ok(object),
            Answer::Long(_) => Err(Fail::Jni),
        }
    }

    /// Hand the state back so `class` can be initialized without a borrow.
    fn require_initialized(&mut self, class: &str) -> Result<(), Fail> {
        if self.initialized.contains(class) {
            return Ok(());
        }
        self.initialized.insert(class.to_owned());
        Err(Fail::Initialize(class.to_owned()))
    }

    /// Find, once, the JVM class that carries `carrier`'s values, and see that
    /// its initializer has run on this thread. A class not yet initialized
    /// gives the state back ([`Fail::Initialize`]) so the caller lets it run.
    fn require_carrier<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        carrier: &str,
        value: &Value,
        ty: &str,
    ) -> Result<(), Fail> {
        if !self.carriers.contains_key(carrier) {
            let class = match self.facts.class(carrier) {
                Some(s) if !s.needs_adapter => carrier.to_owned(),
                _ => {
                    return Err(Fail::Refuse(format!(
                        "{value:?} declared {ty}: no shim class"
                    )));
                }
            };
            let jclass = match env.find_class(&class) {
                Ok(jclass) => jclass,
                Err(_) => {
                    env.exception_clear()?;
                    return Err(Fail::Refuse(format!(
                        "{value:?} declared {ty}: no shim class"
                    )));
                }
            };
            // Cache only the audited parent-loaded class, for this session.
            if matches!(carrier, STYLE | TEXT_COLOR)
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isChatValueShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(&jclass)],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse(format!("unaudited chat shim {carrier}")));
            }
            let global = env.new_global_ref(&jclass)?;
            env.delete_local_ref(jclass)?;
            self.carriers.insert(
                carrier.to_owned(),
                Carrier {
                    class,
                    jclass: global,
                    style_field: false,
                },
            );
        }
        let class = self
            .carriers
            .get(carrier)
            .map_or(carrier, |carrier| carrier.class.as_str());
        if self.initialized.contains(class) {
            return Ok(());
        }
        self.initialized.insert(class.to_owned());
        Err(Fail::Initialize(class.to_owned()))
    }

    /// The Java arrays among a call's arguments, read into runtime-owned arrays. A
    /// varargs array a mod built crosses as an opaque handle; a model that reads its
    /// elements needs them inside its own heap. `ids` gives each argument's handle.
    fn import_arrays(
        &mut self,
        env: &mut JNIEnv,
        route: &routes::Route,
        ids: impl ExactSizeIterator<Item = Option<i64>>,
    ) -> Result<Vec<(usize, String, Vec<Value>)>, Fail> {
        let mut arrays = Vec::new();
        if !route.has_array_param {
            return Ok(arrays);
        }
        for (index, (param, id)) in route.params.iter().zip(ids).enumerate() {
            let Some(id) = id else { continue };
            if !param.starts_with('[') {
                continue;
            }
            let is_java_array = self
                .handles
                .get(id)
                .is_some_and(|v| matches!(v, Value::Host(h) if h.kind() == HostKind::Array));
            if is_java_array {
                arrays.push((index, param.clone(), self.array_elements(env, id, param)?));
            }
        }
        Ok(arrays)
    }

    /// A lane call's Java array arguments. Lane registers carry handle IDs directly.
    fn lane_arrays<const N: usize>(
        &mut self,
        env: &mut JNIEnv,
        route: &routes::Route,
        args: [jlong; N],
    ) -> Result<Vec<(usize, String, Vec<Value>)>, Fail> {
        self.import_arrays(
            env,
            route,
            args.into_iter().map(|id| (id != 0).then_some(id)),
        )
    }

    /// A boxed call's Java array arguments, by the decoded values' handles.
    fn boxed_arrays(
        &mut self,
        env: &mut JNIEnv,
        route: &routes::Route,
        args: &[Value],
    ) -> Result<Vec<(usize, String, Vec<Value>)>, Fail> {
        let ids: Vec<Option<i64>> = args.iter().map(|v| self.handles.id(v)).collect();
        self.import_arrays(env, route, ids.into_iter())
    }

    /// Elements of the Java array behind handle `id`, by the argument's descriptor.
    fn array_elements(
        &mut self,
        env: &mut JNIEnv,
        id: i64,
        descriptor: &str,
    ) -> Result<Vec<Value>, Fail> {
        let array = self.object_for(env, id)?;
        if array.is_null() {
            return Err(Fail::Refuse("stale array handle".into()));
        }
        // One local reference, borrowed as the array type each read needs.
        let raw = array.as_raw();
        let length = unsafe { env.get_array_length(&JObjectArray::from_raw(raw)) }? as usize;
        let element = &descriptor[1..];
        let mut out = Vec::with_capacity(length);
        if element.starts_with('L') || element.starts_with('[') {
            let objects = unsafe { JObjectArray::from_raw(raw) };
            for index in 0..length {
                let item = env.get_object_array_element(&objects, index as i32)?;
                let value = self.decode_value(env, &item, element)?;
                // H4's `array` accepts whatever it is given. An element whose Java
                // object is gone would reach the model as a dangling handle.
                if let Some(id) = self.handles.id(&value)
                    && self.handles.java_origin(id)
                    && self.object_for(env, id)?.is_null()
                {
                    return Err(Fail::Refuse("collected array element".into()));
                }
                out.push(value);
                env.delete_local_ref(item)?;
            }
        } else {
            // A primitive array, read in one region and converted element by element.
            macro_rules! region {
                ($array:ident, $ty:ty, $read:ident, $map:expr) => {{
                    let mut buf = vec![0 as $ty; length];
                    env.$read(&unsafe { $array::from_raw(raw) }, 0, &mut buf)?;
                    buf.into_iter().map($map).collect::<Vec<Value>>()
                }};
            }
            let values: Vec<Value> = match element {
                "Z" => region!(JBooleanArray, u8, get_boolean_array_region, |v: u8| {
                    Value::Int(i32::from(v))
                }),
                "B" => region!(JByteArray, i8, get_byte_array_region, |v: i8| {
                    Value::Int(i32::from(v))
                }),
                "C" => region!(JCharArray, u16, get_char_array_region, |v: u16| {
                    Value::Int(i32::from(v))
                }),
                "S" => region!(JShortArray, i16, get_short_array_region, |v: i16| {
                    Value::Int(i32::from(v))
                }),
                "I" => region!(JIntArray, i32, get_int_array_region, Value::Int),
                "J" => region!(JLongArray, i64, get_long_array_region, Value::Long),
                "F" => region!(JFloatArray, f32, get_float_array_region, |v: f32| {
                    Value::Float(f64::from(v))
                }),
                "D" => region!(JDoubleArray, f64, get_double_array_region, Value::Float),
                other => {
                    env.delete_local_ref(array)?;
                    return Err(Fail::Refuse(format!("array of {other} is not a value")));
                }
            };
            out.extend(values);
        }
        env.delete_local_ref(array)?;
        Ok(out)
    }

    // ---- Java → Value ----------------------------------------------------------------------

    fn decode_value(&mut self, env: &mut JNIEnv, obj: &JObject, ty: &str) -> Result<Value, Fail> {
        if obj.is_null() {
            return Ok(Value::Ref(None));
        }
        // One upcall says what the object is. A linked handle's value is in the
        // slab; a box is named by its class; anything else still needs a value.
        let code = match self.upcall(env, Upcall::Describe, &[JValue::Object(obj).as_jni()])? {
            Answer::Long(code) => code,
            Answer::Object(_) => return Err(Fail::Jni),
        };
        if code >= 0 {
            return match self.handles.get(code) {
                Some(value) if self.backend.host().closed_level(value) => {
                    Err(Fail::Refuse("closed server level".into()))
                }
                Some(value) => {
                    // A placeholder returned by getStatic already has a handle.
                    // Its second trip through the bridge never goes through mint.
                    self.backend.brush_behavior_exposed |= dispenser::is_registry(value);
                    Ok(value.clone())
                }
                None => Err(Fail::Refuse(format!("stale or unlinked handle {code}"))),
            };
        }
        if code == MINT_REQUEST {
            return self.decode_new(env, obj, false);
        }
        let methods = self.unbox_methods(env)?;
        let is_number = matches!(code, -1 | -2 | -3 | -4 | -6 | -7);
        use jni::objects::JMethodID;
        use jni::signature::{Primitive, ReturnType};
        match ty.as_bytes()[0] {
            b'Z' | b'B' | b'C' | b'S' | b'I' => {
                // SAFETY: each cached `jmethodID` belongs to the exact JDK box class
                // (or `java/lang/Number` for numeric boxes) confirmed by `Bridge.describe`.
                let i = if code == -5 {
                    i32::from(
                        unsafe {
                            env.call_method_unchecked(
                                obj,
                                JMethodID::from_raw(methods.boolean_value.0),
                                ReturnType::Primitive(Primitive::Boolean),
                                &[],
                            )
                        }?
                        .z()?,
                    )
                } else if code == -8 {
                    i32::from(
                        unsafe {
                            env.call_method_unchecked(
                                obj,
                                JMethodID::from_raw(methods.char_value.0),
                                ReturnType::Primitive(Primitive::Char),
                                &[],
                            )
                        }?
                        .c()?,
                    )
                } else if is_number {
                    unsafe {
                        env.call_method_unchecked(
                            obj,
                            JMethodID::from_raw(methods.int_value.0),
                            ReturnType::Primitive(Primitive::Int),
                            &[],
                        )
                    }?
                    .i()?
                } else {
                    env.call_method(obj, "intValue", "()I", &[])?.i()?
                };
                return Ok(Value::Int(i));
            }
            b'J' => {
                let l = if is_number {
                    // SAFETY: `code` confirmed a `java/lang/Number` box class.
                    unsafe {
                        env.call_method_unchecked(
                            obj,
                            JMethodID::from_raw(methods.long_value.0),
                            ReturnType::Primitive(Primitive::Long),
                            &[],
                        )
                    }?
                    .j()?
                } else {
                    env.call_method(obj, "longValue", "()J", &[])?.j()?
                };
                return Ok(Value::Long(l));
            }
            b'F' => {
                let f = if is_number {
                    // SAFETY: `code` confirmed a `java/lang/Number` box class.
                    unsafe {
                        env.call_method_unchecked(
                            obj,
                            JMethodID::from_raw(methods.float_value.0),
                            ReturnType::Primitive(Primitive::Float),
                            &[],
                        )
                    }?
                    .f()?
                } else {
                    env.call_method(obj, "floatValue", "()F", &[])?.f()?
                };
                return Ok(Value::Float(f64::from(f)));
            }
            b'D' => {
                let d = if is_number {
                    // SAFETY: `code` confirmed a `java/lang/Number` box class.
                    unsafe {
                        env.call_method_unchecked(
                            obj,
                            JMethodID::from_raw(methods.double_value.0),
                            ReturnType::Primitive(Primitive::Double),
                            &[],
                        )
                    }?
                    .d()?
                } else {
                    env.call_method(obj, "doubleValue", "()D", &[])?.d()?
                };
                return Ok(Value::Float(d));
            }
            _ => {}
        }
        // SAFETY: `code` in `-1..-8` names the exact JDK box class in `Bridge.BOXES`.
        Ok(match code {
            -1 => Value::Boxed(Boxed::Integer(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.int_value.0),
                        ReturnType::Primitive(Primitive::Int),
                        &[],
                    )
                }?
                .i()?,
            )),
            -2 => Value::Long(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.long_value.0),
                        ReturnType::Primitive(Primitive::Long),
                        &[],
                    )
                }?
                .j()?,
            ),
            -3 => Value::Float(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.double_value.0),
                        ReturnType::Primitive(Primitive::Double),
                        &[],
                    )
                }?
                .d()?,
            ),
            -4 => Value::Boxed(Boxed::Float(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.float_value.0),
                        ReturnType::Primitive(Primitive::Float),
                        &[],
                    )
                }?
                .f()?
                .to_bits(),
            )),
            -5 => Value::Boxed(Boxed::Boolean(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.boolean_value.0),
                        ReturnType::Primitive(Primitive::Boolean),
                        &[],
                    )
                }?
                .z()?,
            )),
            -6 => Value::Boxed(Boxed::Short(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.short_value.0),
                        ReturnType::Primitive(Primitive::Short),
                        &[],
                    )
                }?
                .s()?,
            )),
            -7 => Value::Boxed(Boxed::Byte(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.byte_value.0),
                        ReturnType::Primitive(Primitive::Byte),
                        &[],
                    )
                }?
                .b()?,
            )),
            -8 => Value::Boxed(Boxed::Character(
                unsafe {
                    env.call_method_unchecked(
                        obj,
                        JMethodID::from_raw(methods.char_value.0),
                        ReturnType::Primitive(Primitive::Char),
                        &[],
                    )
                }?
                .c()?,
            )),
            _ => return Err(Fail::Refuse(format!("unexpected box code {code}"))),
        })
    }

    fn unbox_methods(&mut self, env: &mut JNIEnv) -> Result<UnboxMethods, Fail> {
        if let Some(methods) = self.unbox_methods {
            return Ok(methods);
        }
        let number = env.find_class("java/lang/Number")?;
        let int_value = MethodId(env.get_method_id(&number, "intValue", "()I")?.into_raw());
        let long_value = MethodId(env.get_method_id(&number, "longValue", "()J")?.into_raw());
        let float_value = MethodId(env.get_method_id(&number, "floatValue", "()F")?.into_raw());
        let double_value = MethodId(env.get_method_id(&number, "doubleValue", "()D")?.into_raw());
        env.delete_local_ref(number)?;
        let short_cls = env.find_class("java/lang/Short")?;
        let short_value = MethodId(
            env.get_method_id(&short_cls, "shortValue", "()S")?
                .into_raw(),
        );
        env.delete_local_ref(short_cls)?;
        let byte_cls = env.find_class("java/lang/Byte")?;
        let byte_value = MethodId(env.get_method_id(&byte_cls, "byteValue", "()B")?.into_raw());
        env.delete_local_ref(byte_cls)?;
        let bool_cls = env.find_class("java/lang/Boolean")?;
        let boolean_value = MethodId(
            env.get_method_id(&bool_cls, "booleanValue", "()Z")?
                .into_raw(),
        );
        env.delete_local_ref(bool_cls)?;
        let char_cls = env.find_class("java/lang/Character")?;
        let char_value = MethodId(env.get_method_id(&char_cls, "charValue", "()C")?.into_raw());
        env.delete_local_ref(char_cls)?;
        let methods = UnboxMethods {
            int_value,
            long_value,
            float_value,
            double_value,
            short_value,
            byte_value,
            boolean_value,
            char_value,
        };
        self.unbox_methods = Some(methods);
        Ok(methods)
    }

    /// Cached `is_instance_of` using a session-wide `GlobalRef` `JClass` cache for parent-loader
    /// classes, avoiding a ~900 ns JNI `FindClass` on every returned reference.
    fn is_instance_of(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
        class: &str,
    ) -> Result<bool, Fail> {
        if class == "java/lang/Object" {
            return Ok(!obj.is_null());
        }
        if !self.jclasses.contains_key(class) {
            let found = env.find_class(class)?;
            let global = env.new_global_ref(&found)?;
            env.delete_local_ref(found)?;
            self.jclasses.insert(class.to_owned(), global);
        }
        let target = <&JClass>::from(self.jclasses[class].as_obj());
        Ok(env.is_instance_of(obj, target)?)
    }

    /// Cached empty `String[]` for `Path.of(String, String...)`.
    fn empty_string_array(&mut self, env: &mut JNIEnv) -> Result<&GlobalRef, Fail> {
        if self.empty_string_array.is_none() {
            let arr = env.new_object_array(0, "java/lang/String", JObject::null())?;
            let global = env.new_global_ref(&arr)?;
            env.delete_local_ref(arr)?;
            self.empty_string_array = Some(global);
        }
        Ok(self.empty_string_array.as_ref().expect("empty String[]"))
    }

    fn handle_fields(&mut self, env: &mut JNIEnv) -> Result<&HandleFields, Fail> {
        if self.handle_fields.is_none() {
            let class = env.find_class("decaf/rt/H")?;
            let fields = HandleFields {
                id: FieldId(env.get_field_id(&class, "id", "J")?.into_raw()),
                cls: FieldId(
                    env.get_field_id(&class, "cls", "Ljava/lang/String;")?
                        .into_raw(),
                ),
                enum_name: FieldId(
                    env.get_field_id(&class, "enumName", "Ljava/lang/String;")?
                        .into_raw(),
                ),
                lambda: FieldId(
                    env.get_field_id(&class, "lambda", "Ljava/lang/String;")?
                        .into_raw(),
                ),
                class_lit: FieldId(
                    env.get_field_id(&class, "classLit", "Ljava/lang/String;")?
                        .into_raw(),
                ),
            };
            env.delete_local_ref(class)?;
            self.handle_fields = Some(fields);
        }
        Ok(self.handle_fields.as_ref().expect("cached H field IDs"))
    }

    fn handle_id(&mut self, env: &mut JNIEnv, h: &JObject) -> Result<i64, Fail> {
        let fid = self.handle_fields(env)?.id.0;
        // SAFETY: `fid` is `decaf/rt/H.id:J` and `h` is a `decaf/rt/H`.
        Ok(unsafe {
            env.get_field_unchecked(
                h,
                JFieldID::from_raw(fid),
                jni::signature::ReturnType::Primitive(jni::signature::Primitive::Long),
            )?
            .j()?
        })
    }

    fn handle_string_field(
        &mut self,
        env: &mut JNIEnv,
        h: &JObject,
        pick: fn(&HandleFields) -> jni::sys::jfieldID,
    ) -> Result<Option<String>, Fail> {
        let fid = pick(self.handle_fields(env)?);
        // SAFETY: `fid` is a `Ljava/lang/String;` field of `decaf/rt/H` and `h` is a `decaf/rt/H`.
        let obj = unsafe {
            env.get_field_unchecked(
                h,
                JFieldID::from_raw(fid),
                jni::signature::ReturnType::Object,
            )?
            .l()?
        };
        if obj.is_null() {
            return Ok(None);
        }
        let text: String = env.get_string(<&JString>::from(&obj))?.into();
        env.delete_local_ref(obj)?;
        Ok(Some(text))
    }

    /// Decode a constructor's `this` receiver (`route.is_constructor == true`), permitting an
    /// unlinked exact-shim object freshly allocated by `new` (while still refusing synthetic
    /// `decaf/impl/carrier/*` classes).
    fn decode_constructor_receiver(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
    ) -> Result<Value, Fail> {
        if obj.is_null() {
            return Ok(Value::Ref(None));
        }
        let code = match self.upcall(env, Upcall::Describe, &[JValue::Object(obj).as_jni()])? {
            Answer::Long(code) => code,
            Answer::Object(_) => return Err(Fail::Jni),
        };
        if code >= 0 {
            return match self.handles.get(code) {
                Some(value) if self.backend.host().closed_level(value) => {
                    Err(Fail::Refuse("closed server level".into()))
                }
                Some(value) => {
                    // A placeholder returned by getStatic already has a handle.
                    // Its second trip through the bridge never goes through mint.
                    self.backend.brush_behavior_exposed |= dispenser::is_registry(value);
                    Ok(value.clone())
                }
                None => Err(Fail::Refuse(format!("stale or unlinked handle {code}"))),
            };
        }
        if code == MINT_REQUEST {
            return self.decode_new(env, obj, true);
        }
        self.decode_value(env, obj, "Ljava/lang/Object;")
    }

    /// An object seen for the first time: read what its Java handle stands for.
    fn decode_new(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
        allow_unlinked_exact_shim: bool,
    ) -> Result<Value, Fail> {
        let h = match self.upcall(env, Upcall::Metadata, &[JValue::Object(obj).as_jni()])? {
            Answer::Object(h) => h,
            Answer::Long(_) => return Err(Fail::Jni),
        };
        let id = self.handle_id(env, &h)?;
        if let Some(value) = self.handles.get(id).cloned() {
            env.delete_local_ref(h)?;
            let _ = self.upcall(env, Upcall::MarkLinked, &[JValue::Long(id).as_jni()])?;
            return Ok(value);
        }
        let cls = self
            .handle_string_field(env, &h, |f| f.cls.0)?
            .unwrap_or_default();
        let minted = self.mint(env, &h, id, cls, Some(obj), allow_unlinked_exact_shim);
        env.delete_local_ref(h)?;
        minted?;
        // Mark the Java identity entry linked so subsequent boxed calls hit Bridge.describe's
        // fast path instead of re-entering Metadata + field lookup on every call.
        let _ = self.upcall(env, Upcall::MarkLinked, &[JValue::Long(id).as_jni()])?;
        Ok(self.handles.get(id).expect("linked handle").clone())
    }

    fn link_handle(&mut self, env: &mut JNIEnv, h: &JObject) -> Result<i64, Fail> {
        let id = self.handle_id(env, h)?;
        if self.handles.get(id).is_some() {
            return Ok(id);
        }
        let cls = self
            .handle_string_field(env, h, |f| f.cls.0)?
            .unwrap_or_default();
        self.mint(env, h, id, cls, None, false)
    }

    /// Link a `<init>` receiver on the lane ABI (`Bridge.linkReceiver(this)`), matching the
    /// boxed path's [`Self::decode_constructor_receiver`]: admits a freshly constructed
    /// exact-shim instance while still refusing unlinked dynamic carriers (`decaf/impl/carrier/*`).
    fn link_receiver(&mut self, env: &mut JNIEnv, h: &JObject) -> Result<i64, Fail> {
        let id = self.handle_id(env, h)?;
        if self.handles.get(id).is_some() {
            return Ok(id);
        }
        let cls = self
            .handle_string_field(env, h, |f| f.cls.0)?
            .unwrap_or_default();
        self.mint(env, h, id, cls, None, true)
    }

    /// The value for a handle seen for the first time: what its Java object stands for.
    fn mint(
        &mut self,
        env: &mut JNIEnv,
        h: &JObject,
        id: i64,
        cls: String,
        known_obj: Option<&JObject>,
        allow_unlinked_exact_shim: bool,
    ) -> Result<i64, Fail> {
        // Stale cross-session handles (R7 B4b): an unlinked synthetic carrier
        // (`decaf/impl/carrier/*`) or an unlinked exact-shim object outside `<init>` can only
        // come from an earlier session whose `Bridge.IDS` was cleared; never mint it as
        // `HostKind::JarObject` (which would short-circuit carrier guards and leak carrier names).
        if cls.starts_with("decaf/impl/carrier/") {
            return Err(Fail::Refuse(format!(
                "stale cross-session host carrier {cls}"
            )));
        }
        // `construct_converter` binds the receiver of an audited constructor
        // before this point. No other receiver can be linked as a JarObject.
        if cls == FILE_TO_ID && allow_unlinked_exact_shim {
            return Err(Fail::Refuse("direct FileToIdConverter construction".into()));
        }
        if cls == BEES_COMPONENT && allow_unlinked_exact_shim && self.pinned_fabric_surface() {
            return Err(Fail::Refuse("direct Bees construction".into()));
        }
        if cls == DATA_PATCH && allow_unlinked_exact_shim {
            return Err(Fail::Refuse(
                "direct DataComponentPatch construction".into(),
            ));
        }
        if cls == BLOCK_ITEM_ID && allow_unlinked_exact_shim {
            return Err(Fail::Refuse("direct BlockItemId construction".into()));
        }
        if matches!(cls.as_str(), STYLE | TEXT_COLOR) && allow_unlinked_exact_shim {
            return Err(Fail::Refuse(format!(
                "direct chat value construction {cls}"
            )));
        }
        if cls == PROVIDER_CHECK && allow_unlinked_exact_shim {
            return Err(Fail::Refuse(
                "direct PermissionProviderCheck construction".into(),
            ));
        }
        if cls == CONSUMABLE_BUILDER && allow_unlinked_exact_shim {
            return Err(Fail::Refuse(
                "direct Consumable.Builder construction".into(),
            ));
        }
        // The constructor is private. Only the factories' answers are modelled.
        if cls == REGISTRY_BUILDER && allow_unlinked_exact_shim {
            return Err(Fail::Refuse(
                "direct FabricRegistryBuilder construction".into(),
            ));
        }
        // `decaf.rt.WeaponFiles` makes these. Only its own `open()` answers for one, so a route
        // that is handed one refuses it. A mod's own is linked by its constructor.
        if cls == weapon_files::RESOURCE && !allow_unlinked_exact_shim {
            return Err(Fail::Refuse(format!("unlinked {cls}")));
        }
        if !allow_unlinked_exact_shim && is_verified_exact_shim(&cls) {
            return Err(Fail::Refuse(format!(
                "stale cross-session exact shim {cls}"
            )));
        }
        let fetched = match known_obj {
            Some(_) => None,
            None => {
                let obj = self.object_for(env, id)?;
                if obj.is_null() {
                    return Err(Fail::Refuse("collected handle".into()));
                }
                Some(obj)
            }
        };
        let obj = known_obj.unwrap_or_else(|| fetched.as_ref().expect("fetched handle object"));
        // The first time a tag crosses, by any path. The host may change it unseen from now on,
        // so its own Java map stops answering for it ([`compound_tag`]).
        if matches!(cls.as_str(), COMPOUND_TAG | LIST_TAG) {
            env.call_static_method(
                COMPOUND_TAGS_RUNTIME,
                "forget",
                "(Ljava/lang/Object;)V",
                &[JValue::Object(obj)],
            )?;
        }
        // A final weighted list has no generated class name. Refuse a stale,
        // unlinked marked list before it can be assigned an ordinary Java value.
        if cls == WEIGHTED_LIST {
            self.refuse_if_placeholder_jobject(env, obj)?;
        }
        let value = if cls == "java/lang/String" {
            Value::Ref(Some(string_value(env, <&JString>::from(obj))?))
        } else if cls.starts_with(PLACEHOLDER_PACKAGE) {
            // A placeholder Java made itself (H6's `Boundary.counted`): it stands for the
            // counted call it carries, as one Rust made does.
            let key = match self.upcall(
                env,
                Upcall::PlaceholdersKey,
                &[JValue::Object(obj).as_jni()],
            )? {
                Answer::Object(o) => o,
                Answer::Long(_) => return Err(Fail::Jni),
            };
            if key.is_null() {
                if let Some(o) = fetched {
                    env.delete_local_ref(o)?;
                }
                return Err(Fail::Refuse("placeholder without its counted call".into()));
            }
            let text = string_value(env, <&JString>::from(&key))?;
            env.delete_local_ref(key)?;
            if text == poi_types::MAP_KEY {
                // The game's own code gets the map, and may write it.
                self.backend.poi_map_exposed = true;
            }
            if text == dispenser::MAP_KEY {
                self.backend.brush_behavior_exposed = true;
            }
            Value::Host(HostRef::new(HostKind::UnknownValue, text))
        } else if cls == "sun/nio/fs/UnixPath" {
            let text_obj = env
                .call_method(obj, "toString", "()Ljava/lang/String;", &[])?
                .l()?;
            let text = string_value(env, <&JString>::from(&text_obj))?;
            env.delete_local_ref(text_obj)?;
            Value::Host(HostRef::new(HostKind::Path, text))
        } else if cls == "java/util/Optional" {
            let held = env
                .call_method(
                    obj,
                    "orElse",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(&JObject::null())],
                )?
                .l()?;
            let wrapped = optional_wrap(self.decode_value(env, &held, "Ljava/lang/Object;")?);
            env.delete_local_ref(held)?;
            wrapped
        } else if matches!(
            cls.as_str(),
            "java/lang/Integer"
                | "java/lang/Long"
                | "java/lang/Double"
                | "java/lang/Float"
                | "java/lang/Boolean"
                | "java/lang/Short"
                | "java/lang/Byte"
                | "java/lang/Character"
        ) {
            self.decode_value(env, obj, "Ljava/lang/Object;")?
        } else if let Some(name) = self.handle_string_field(env, h, |f| f.class_lit.0)? {
            Value::Host(HostRef::new(HostKind::Class, name))
        } else if let Some(lambda) = self.handle_string_field(env, h, |f| f.lambda.0)? {
            self.lambda_crossed(&lambda, id);
            horizon_native_java::callback_test_token(&lambda)
        } else if let (Some(name), true) = (
            self.handle_string_field(env, h, |f| f.enum_name.0)?,
            self.facts.class(&cls).is_some_and(|c| c.is_enum),
        ) {
            if self.live_constructor_constant(env, obj, &cls, &name)? {
                // The JVM already supplies the actual value. Keep this handle
                // Java-origin, including its usual type, GC and stale-ID checks.
                self.backend.java_object(&cls)?
            } else {
                self.enum_constant(&cls, &name)?
            }
        } else if cls.starts_with('[') {
            let n = self.next_java_array;
            self.next_java_array = n
                .checked_add(1)
                .ok_or_else(|| Fail::Refuse("Java handle serial exhausted".into()))?;
            Value::Host(HostRef::new(HostKind::Array, format!("{cls}#{n}")))
        } else {
            self.backend.java_object(&cls)?
        };
        // Both boxed decode_constructor_receiver and scalar link_receiver reach
        // this point before calling the constructor. A stale or unlinked object,
        // a subclass or a replacement route table cannot earn this admission.
        if allow_unlinked_exact_shim
            && cls == COMPONENT_BUILDER
            && !self.backend.host_only
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && let Value::Host(handle) = &value
            && handle.kind() == HostKind::JarObject
            && handle.class() == Some(COMPONENT_BUILDER)
            && java_allocated(&value)
            && Self::audited_raw_builder(env, obj)?
        {
            self.backend
                .raw_component_builders
                .insert(handle.key().to_owned());
        }
        if let Some(o) = fetched {
            env.delete_local_ref(o)?;
        }
        // The value was minted here for a Java object that nothing else holds.
        self.remember(id, value, true);
        Ok(id)
    }

    fn adopt(&mut self, env: &mut JNIEnv, obj: &JObject, value: Value) -> Result<i64, Fail> {
        let id = match self.upcall(env, Upcall::Adopt, &[JValue::Object(obj).as_jni()])? {
            Answer::Long(id) => id,
            Answer::Object(_) => return Err(Fail::Jni),
        };
        self.remember(id, value, false);
        Ok(id)
    }

    fn remember(&mut self, id: i64, value: Value, java_origin: bool) {
        // A handle that stood for another value stands for this one now, so
        // whatever crossed through it before is no longer live.
        if self.handles.get(id).is_some() {
            self.live_lambdas.remove(&id);
        }
        self.note_window_stack(id, &value, java_origin);
        self.backend.host().retain(&value);
        if let Some(previous) = self.handles.insert(id, value, java_origin) {
            self.release_handle_value(id, &previous);
        }
    }

    fn release_handle_value(&mut self, id: i64, value: &Value) {
        // A constructor may reinstall the same identity on the same handle.
        if !self.backend.raw_component_builders.is_empty()
            && let Value::Host(h) = value
            && h.kind() == HostKind::JarObject
            && self.handles.get(id) != Some(value)
        {
            self.backend.raw_component_builders.remove(h.key());
        }
        if !self.player_profiles.is_empty()
            && let Value::Host(h) = value
            && h.kind() == HostKind::GameEntity
            && let Some((uuid, (session, _))) = player_key_life(h.key())
            && self.player_profiles.contains_key(&(uuid, session))
            && !self.player_pins.get(&uuid).is_some_and(|p| p.life.0 == session && p.object.is_some())
            && self.handles.ids_where(|v| matches!(v, Value::Host(p)
                if p.kind() == HostKind::GameEntity &&
                matches!(player_key_life(p.key()), Some((id, (login, _))) if id == uuid && login == session))).is_empty()
        {
            self.player_profiles.remove(&(uuid, session));
        }
        self.backend.host().release(value);
    }

    /// Preserve JVM identity for tab and block constructors and verified
    /// state properties. dispatch_checked restricts other live dye uses.
    /// The interpreter has no verified enum universe for these classes. Keep only
    /// the incoming Java identity, with no invented ordinal, text or reverse lookup.
    fn live_constructor_constant(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
        owner: &str,
        name: &str,
    ) -> Result<bool, Fail> {
        if !self.constructor_constant_declared(owner, name) {
            return Ok(false);
        }
        // Release the state before any possible initializer. A matching name
        // in another loader does not establish identity with the parent field.
        self.require_initialized(owner)?;
        let held = env
            .get_static_field(owner, name, format!("L{owner};"))?
            .l()?;
        let same = !held.is_null() && env.is_same_object(obj, &held)?;
        env.delete_local_ref(held)?;
        if !same {
            return Err(Fail::Refuse(format!(
                "wrong constructor enum identity {owner}.{name}"
            )));
        }
        Ok(true)
    }

    fn constructor_constant_declared(&self, owner: &str, name: &str) -> bool {
        matches!(
            (owner, name),
            ("net/minecraft/world/item/CreativeModeTab$Row", "TOP")
                | ("net/minecraft/world/item/CreativeModeTab$Type", "CATEGORY")
                | ("net/minecraft/world/item/DyeColor", _)
        ) && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && self.facts.class(owner).is_some_and(|class| {
                class.is_enum && class.constants().any(|constant| constant == name)
            })
            && self
                .routes
                .fact_static_field(owner, name, &format!("L{owner};"))
    }

    /// A shim enum's constant as the host models it (its `getstatic`).
    fn enum_constant(&mut self, owner: &str, name: &str) -> Result<Value, Fail> {
        if let Some(v) = self.enum_values.get(&(owner.to_owned(), name.to_owned())) {
            return Ok(v.clone());
        }
        let r = MethodRef {
            owner: owner.to_owned(),
            name: name.to_owned(),
            descriptor: format!("L{owner};"),
        };
        let route = RouteSpec {
            kind: RouteKind::StaticField,
            member: r,
        };
        let id = self.routes.link(route).map_err(Fail::Refuse)?;
        let route = Arc::clone(self.route(id)?);
        let v = self.backend.dispatch(&route, None, &[], &[])?;
        self.enum_values
            .insert((owner.to_owned(), name.to_owned()), v.clone());
        Ok(v)
    }

    // ---- Value → Java ----------------------------------------------------------------------

    // A registry lookup and a static read produce the same canonical
    // entity type. Neither a marker nor a replacement table proves it.
    // An entity constant is the static read's object alone.
    fn verified_entity_type(&self, handle: &HostRef) -> bool {
        (handle.is_vanilla_entity_type() || handle.is_entity_constant())
            && self.pinned_fabric_surface()
    }

    /// Returns the exact concrete shim class for `handle` if it is known, in the explicit
    /// verified-exact-shim allow-list (B2), and present in `facts` as a non-adapter shim.
    fn exact_shim_class<'a>(&mut self, handle: &'a HostRef) -> Option<&'a str> {
        if handle.kind() == HostKind::CommandSource {
            return self.command_source_class(handle);
        }
        let brushable = self.backend.host().brushable_block_class(handle);
        let exact = handle
            .copper_chest_class()
            .or_else(|| is_empty_bees(handle).then_some(BEES_COMPONENT))
            .or(brushable)
            .or_else(|| handle.class())?;
        // Never a jar's own BrushableBlock, whose handle names the class too.
        if exact == BRUSHABLE_BLOCK && (brushable.is_none() || !self.pinned_fabric_surface()) {
            return None;
        }
        if matches!(exact, COPPER_CHEST | WEATHERING_CHEST)
            && (handle.copper_chest_class() != Some(exact)
                || !self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts))
        {
            return None;
        }
        if matches!(
            exact,
            hotspot_api::blocks::STATE | hotspot_api::blocks::DEFINITION
        ) && (!block_states::state_handle(handle)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || self.backend.host().jvm_block_owner(handle).is_none())
        {
            return None;
        }
        // Only exact_game_class may authorize these producer-specific
        // identities. A class name on a different host handle never does.
        if matches!(
            exact,
            OPS | SCOREBOARD
                | RESOURCE_MANAGER
                | PLAY_LISTENER
                | LEVEL_RESOURCE
                | ABILITIES
                | ITEM_FRAME
                | GLOW_ITEM_FRAME
        ) {
            return None;
        }
        // The objects of InteractionResult's static fields. A result made anew
        // is another object, and stays without a carrier.
        if is_interaction_result(exact)
            && (handle.interaction_constant().is_none() || !self.pinned_fabric_surface())
        {
            return None;
        }
        if matches!(exact, STYLE | TEXT_COLOR)
            && (handle.kind() != HostKind::GameValue
                || handle.chat_value_class() != Some(exact)
                || !self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts))
        {
            return None;
        }
        if matches!(exact, GAME_RULE_CATEGORY | FABRIC_BOOLEAN_BUILDER)
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || !matches!(
                    handle.kind(),
                    HostKind::GameRuleCategory | HostKind::FabricBooleanRuleBuilder
                )
                || !self.backend.host().verified_rule_handle(handle))
        {
            return None;
        }
        if exact == COLOR_COLLECTION
            && (!self.supports_transfer_api()
                || handle.kind() != HostKind::ColorCollection
                || !colors::static_root_key(handle.key()))
        {
            return None;
        }
        if matches!(exact, ENUM_PROPERTY | BOOLEAN_PROPERTY | INTEGER_PROPERTY)
            && (!(handle.property_created_in(self.session_id)
                || (handle.kind() == HostKind::BlockStateProperty && handle.canonical()))
                || !self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts))
        {
            return None;
        }
        // Only the objects of ToolMaterial's static finals. A mod's own record is a Java
        // object already, and its handle names the class too.
        if exact == TOOL_MATERIAL
            && (!self.pinned_fabric_surface()
                || !self.backend.host().is_tool_material_constant(handle))
        {
            return None;
        }
        // Only what `block_item_state.rs` answered. A mod's own record is a Java object already.
        if exact == block_item_state::BLOCK_ITEM_STATE
            && (!self.pinned_fabric_surface() || handle.block_item_states().is_none())
        {
            return None;
        }
        // Only the types the game registered itself. A mod's own `new PoiType` is a Java object
        // already, and its handle names the class too.
        if exact == poi_types::OWNER
            && (!self.pinned_fabric_surface() || !handle.is_vanilla_poi_type())
        {
            return None;
        }
        // Only the two statics have audited roots. Never use this pin policy
        // for a newly constructed set, even if its bit mask is the same.
        if exact == FEATURE_FLAG_SET
            && (handle.kind() != HostKind::FeatureFlagSet
                || (!matches!(handle.key(), "vanilla:1" | "empty:0")
                    && !self.backend.host().owns_entity_feature_set(handle))
                || !self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts))
        {
            return None;
        }
        // The pinned 26.3 initializer constructs this exact record from List.of().
        // The GameTransient kind alone does not establish a class or a lifetime.
        if exact == BEES_COMPONENT
            && (!is_empty_bees(handle)
                || !self.pinned_fabric_surface()
                || [
                    BEES_COMPONENT,
                    "net/minecraft/world/item/component/TooltipProvider",
                ]
                .into_iter()
                .any(|owner| {
                    !self
                        .backend
                        .host()
                        .entity_mixins(owner)
                        .is_some_and(<[_]>::is_empty)
                }))
        {
            return None;
        }
        // DataComponentPatch.<clinit> bci 0..10 constructs the EMPTY singleton
        // around Reference2ObjectMaps.emptyMap(). Only that key can be pinned.
        if exact == DATA_PATCH
            && (handle.kind() != HostKind::DataComponentPatch
                || handle.key() != "empty"
                || !self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts))
        {
            return None;
        }
        // Only what `own_tag_ints.rs` made. `EMPTY` is one object, and no other producer's
        // answer was checked against the launch's Mixins.
        if exact == own_tag_ints::CUSTOM_DATA && !hotspot_api::own_custom_data(handle) {
            return None;
        }
        if exact == FILE_TO_ID
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || !file_to_id::record_parts(handle))
        {
            return None;
        }
        if exact == BLOCK_ITEM_ID
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || hotspot_api::block_item_components(handle).is_none())
        {
            return None;
        }
        if exact == PROVIDER_CHECK
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || self.backend.host().registration_level(handle).is_none())
        {
            return None;
        }
        if exact == CONSUMABLE_BUILDER
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || !self.backend.host().owns_consumable_builder(handle))
        {
            return None;
        }
        // Only what the host made for `Type.create`. A mod's own `new Type(...)` is a Java
        // object already.
        if exact == SELECT_PROPERTY_TYPE
            && (!self.pinned_fabric_surface()
                || !self.backend.host().owns_select_property_type(handle))
        {
            return None;
        }
        if exact == REGISTRY_BUILDER
            && (handle.kind() != HostKind::RegistryBuilder || !self.pinned_fabric_surface())
        {
            return None;
        }
        // Only what `FabricParticleTypes.simple` made. No mod can construct one.
        if exact == hotspot_api::FABRIC_SIMPLE_PARTICLE
            && (!self.pinned_fabric_surface() || !hotspot_api::fabric_simple_particle(handle))
        {
            return None;
        }
        if !is_verified_exact_shim(exact) {
            return None;
        }
        self.facts
            .class(exact)
            .filter(|s| !s.needs_adapter)
            .map(|_| exact)
    }

    /// The three operations remain unknown. A builder receives no entries:
    /// add, addAll, and every other operation still refuse. The only codec
    /// sources eligible here are the actual pinned SpawnerData map codec and,
    /// for the `Codec` overload, the live counted `BlockState.CODEC` placeholder.
    /// `Climate.ParameterList.codec` takes the same way for a field of `Biome.CODEC`.
    /// So does `InclusiveRange.codec` for three of DFU's own primitive codecs.
    /// So does `ExtraCodecs.compactListCodec` for the live `StructureProcessorType.SINGLE_CODEC`
    /// placeholder. A codec that is no placeholder takes the exact DFU factory instead.
    /// So does `ExtraCodecs.nonEmptyHolderSet` for the live `PlacedFeature.LIST_CODEC` placeholder.
    /// The one-key `RegistryCodecs.holder` only stores its key, including null.
    /// So does `ConditionalEffect.codec` for the live `EnchantmentValueEffect.CODEC` placeholder,
    /// and `SingleItemRecipe.simpleMapCodec` for any factory of a mod.
    /// Any other operand takes the ordinary counted call.
    fn counted_weighted<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        id: i32,
        route: &Route,
        recv: &JObject,
        argument: Option<JObject<'l>>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.facts.try_member(id as usize).is_some_and(|m| {
                !m.field
                    && m.owner == r.owner
                    && m.name == r.name
                    && m.desc == r.descriptor
                    && m.is_static == (route.kind == RouteKind::Static)
            })
            || !env
                .get_static_field("decaf/rt/sandbox/Rewrite", "GUARDED", "Z")?
                .z()?
        {
            return Ok(None);
        }
        let epoch = FACTS_EPOCH.load(Ordering::Acquire);
        let source = match (route.kind, r.name.as_str(), argument) {
            (RouteKind::Static, "builder", None) if recv.is_null() => JObject::null(),
            (RouteKind::Static, "codec", Some(arg)) if r.owner == CLIMATE_LIST => {
                // The game names the element codec inside this call. Only DFU's
                // own field over the live Biome.CODEC placeholder is known to
                // run no mod code there.
                if !recv.is_null()
                    || !self.backend.host().climate_list_codec_exact()
                    || !env
                        .call_static_method(
                            "decaf/rt/Placeholders",
                            "biomeField",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&arg)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "codec", Some(arg)) if r.owner == INCLUSIVE_RANGE => {
                // The game names the element codec inside this call. Only DFU's
                // own INT, DOUBLE and FLOAT, by identity, are known here.
                if !recv.is_null()
                    || !self.backend.host().inclusive_range_codec_exact()
                    || !env
                        .call_static_method(
                            "decaf/rt/DfuCodecs",
                            "rangeElement",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&arg)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "compactListCodec", Some(arg)) => {
                // The game asks the element codec for its list codec and its
                // name inside this call. Vanilla's own codec runs no mod code.
                if !recv.is_null()
                    || !self.backend.host().compact_list_codec_exact()
                    || !env
                        .call_static_method(
                            "decaf/rt/Placeholders",
                            "compactElement",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&arg)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "codec", Some(arg)) if r.owner == CONDITIONAL_EFFECT => {
                // The game asks the effect codec for a field inside this call.
                // Vanilla's own codec runs no mod code.
                if !recv.is_null()
                    || !self.backend.host().conditional_effect_codec_exact()
                    || !env
                        .call_static_method(
                            "decaf/rt/Placeholders",
                            "effectElement",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&arg)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "simpleMapCodec", Some(arg)) => {
                // The game only captures the factory (a null one throws there)
                // and names no codec. No mod code runs before data is read.
                if !recv.is_null()
                    || arg.is_null()
                    || !self.backend.host().simple_recipe_codec_exact()
                {
                    return Ok(None);
                }
                self.refuse_if_placeholder_jobject(env, &arg)?;
                arg
            }
            (RouteKind::Static, "holder", Some(arg)) => {
                if !recv.is_null() || !self.backend.host().fixed_holder_codec_exact() {
                    return Ok(None);
                }
                if !arg.is_null() {
                    self.refuse_if_placeholder_jobject(env, &arg)?;
                    if !self.is_instance_of(env, &arg, "net/minecraft/resources/ResourceKey")? {
                        return Ok(None);
                    }
                }
                arg
            }
            (RouteKind::Static, "nonEmptyHolderSet", Some(arg)) => {
                // Codec.validate reads the argument's name inside this call.
                // Vanilla's own HolderSetCodec inherits Object's and runs no
                // mod code there.
                if !recv.is_null()
                    || !self.backend.host().nonempty_holder_set_codec_exact()
                    || !env
                        .call_static_method(
                            "decaf/rt/Placeholders",
                            "placedSetElement",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&arg)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "codec", Some(arg))
                if recv.is_null() && r.descriptor == WEIGHTED_ELEMENTS_DESC =>
            {
                // DFU's name for the list codec reads the element codec's, so
                // an arbitrary codec could run mod code here. A field's
                // placeholder is known by identity, session and facts epoch.
                if !self.backend.host().weighted_list_codec_exact()
                    || !env
                        .call_static_method(
                            "decaf/rt/DfuCodecs",
                            "admittedBlockStateCodec",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&arg)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "nonEmptyCodec", Some(arg)) if recv.is_null() => {
                // Java remembers the map codec only when it is DFU's own.
                if arg.is_null() || !self.backend.host().weighted_nonempty_codec_exact() {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Static, "codec", Some(arg)) if recv.is_null() => {
                let Some(map) = self.dfu_static_codecs.get(&(
                    "net/minecraft/world/level/biome/MobSpawnSettings$SpawnerData".into(),
                    "CODEC".into(),
                )) else {
                    return Ok(None);
                };
                if !env.is_same_object(&arg, map.as_obj())? {
                    return Ok(None);
                }
                arg
            }
            (RouteKind::Virtual, "build", None) if !recv.is_null() => {
                let Answer::Long(handle) =
                    self.upcall(env, Upcall::Describe, &[JValue::Object(recv).as_jni()])?
                else {
                    return Err(Fail::Jni);
                };
                if handle <= 0
                    || self.handles.java_origin(handle)
                    || self
                        .handles
                        .get(handle)
                        .and_then(placeholder_call)
                        .as_deref()
                        != Some(WEIGHTED_BUILDER_CALL)
                    || !env
                        .call_static_method(
                            "decaf/rt/Placeholders",
                            "weightedBuilder",
                            "(Ljava/lang/Object;J)Z",
                            &[JValue::Object(recv), JValue::Long(epoch as i64)],
                        )?
                        .z()?
                {
                    return Ok(None);
                }
                JObject::null()
            }
            _ => return Err(Fail::Refuse("invalid weighted list operands".into())),
        };
        self.backend.host_calls += 1;
        self.backend
            .session()
            .enter()
            .record_unknown_host_call(r)
            .map_err(native_fail)?;
        Ok(Some(Produced::CountedWeighted(
            placeholder_value(r),
            source,
            epoch,
        )))
    }

    /// Whether `decaf.rt.DfuCodecs.isAvailable(owner, name)` reports the exact DFU/shim codec
    /// can be materialized in this JVM/session without initializing any shim class.
    fn is_dfu_codec_available(
        &mut self,
        env: &mut JNIEnv,
        owner: &str,
        name: &str,
    ) -> Result<bool, Fail> {
        const FLUID_VARIANT: &str = "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant";
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        const MODEL_RECORDS: [&str; 3] = [
            "net/minecraft/client/renderer/block/dispatch/Variant",
            "net/minecraft/client/renderer/block/dispatch/Variant$SimpleModelState",
            "net/minecraft/client/renderer/item/CuboidItemModelWrapper$Unbaked",
        ];
        const TINT_SOURCES: &str = "net/minecraft/client/color/item/ItemTintSources";
        let argb = owner == "net/minecraft/util/ExtraCodecs" && name == "ARGB_COLOR_CODEC";
        // Fabric fdcd7c055 declares Direction.CODEC and DyeColor.CODEC as EnumCodec
        // and has no subclass of EnumCodec. Keep other surfaces counted.
        if (owner == "net/minecraft/core/Direction"
            || owner == "net/minecraft/core/GlobalPos"
            || owner == FLUID_VARIANT
            || MODEL_RECORDS.contains(&owner)
            || owner == TINT_SOURCES
            || argb
            || owner == "net/minecraft/world/item/DyeColor"
            || (owner == "net/minecraft/util/ExtraCodecs" && name == "JSON"))
            && (!self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts))
        {
            return Ok(false);
        }
        // FluidVariant.<clinit> copies VariantCodecs.FLUID_CODEC, which holds
        // DataComponentPatch.CODEC. A Mixin that may change any of the three
        // leaves the read an ordinary counted placeholder.
        if owner == FLUID_VARIANT {
            let host = self.backend.host();
            let unchanged = [
                (FLUID_VARIANT, "CODEC"),
                (
                    "net/fabricmc/fabric/impl/transfer/VariantCodecs",
                    "FLUID_CODEC",
                ),
                ("net/minecraft/core/component/DataComponentPatch", "CODEC"),
            ]
            .iter()
            .all(|(class, field)| host.game_static_exact(class, field, CODEC));
            if !unchanged {
                return Ok(false);
            }
        }
        // A Mixin that may change the field, or the factory that names the record's keys,
        // leaves the read an ordinary counted placeholder.
        if MODEL_RECORDS.contains(&owner) && !self.backend.host().model_map_codec_exact(owner) {
            return Ok(false);
        }
        // The same for the two codecs of an item tint source.
        if (owner == TINT_SOURCES && !self.backend.host().item_tint_codec_exact())
            || (argb && !self.backend.host().argb_color_codec_exact())
        {
            return Ok(false);
        }
        let j_owner = env.new_string(owner)?;
        let j_name = env.new_string(name)?;
        let available = env
            .call_static_method(
                "decaf/rt/DfuCodecs",
                "isAvailable",
                "(Ljava/lang/String;Ljava/lang/String;)Z",
                &[JValue::Object(&j_owner), JValue::Object(&j_name)],
            )?
            .z()?;
        env.delete_local_ref(j_owner)?;
        env.delete_local_ref(j_name)?;
        Ok(available)
    }

    /// Registry.byNameCodec is a default method on the pinned Registry.
    /// The pinned mapped implementations inherit it unchanged. Never
    /// substitute it for an override on a mod-supplied implementation.
    fn dfu_receiver_matches(&mut self, call: DfuCodecCall, receiver: Option<&Value>) -> bool {
        let DfuCodecCall::RegistryByNameCodec { defaulted, .. } = call else {
            return true;
        };
        let Some(Value::Host(handle)) = receiver else {
            return false;
        };
        // A mod may own a MappedRegistry outside the built-in root. The
        // inherited defaults capture this object without reading any entries
        // or its lifecycle. Check the actual parent class in supports_inputs.
        // Its constructor stays counted and no host registry is installed.
        if !defaulted
            && handle.kind() == HostKind::JarObject
            && handle.class() == Some("net/minecraft/core/MappedRegistry")
        {
            return receiver.is_some_and(java_allocated);
        }
        if handle.kind() != HostKind::Registry
            || !handle.canonical()
            || !self.backend.host().is_strongly_reachable_handle(handle)
        {
            return false;
        }
        match self.exact_shim_class(handle) {
            Some("net/minecraft/core/DefaultedMappedRegistry") => true,
            Some("net/minecraft/core/MappedRegistry") => !defaulted,
            _ => false,
        }
    }

    /// Whether `decaf.rt.DfuCodecs.isFactoryAvailable(kind)` reports the named JVM-side DFU
    /// factory can run in this JVM/session without initializing any shim class.
    fn is_dfu_factory_available(&mut self, env: &mut JNIEnv, kind: &str) -> Result<bool, Fail> {
        if matches!(
            kind,
            "tagKeyCodec"
                | "hashedTagKeyCodec"
                | "registryByNameCodec"
                | "byIdMapContinuous"
                | "resourceKeyStreamCodec"
                | "tagKeyStreamCodec"
        ) && (!self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts))
        {
            return Ok(false);
        }
        if kind == "tagKeyStreamCodec" && !self.backend.host().tag_key_stream_factory_exact() {
            return Ok(false);
        }
        if kind == "compactListCodec"
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || !self.backend.host().compact_list_codec_exact())
        {
            return Ok(false);
        }
        if matches!(kind, "orCompressed" | "fromValues")
            && (!self.facts.pinned_fabric_surface()
                || !self.routes.uses_facts(&self.facts)
                || self
                    .facts
                    .class(COMPRESSED_CODEC)
                    .is_none_or(|shim| shim.needs_adapter))
        {
            return Ok(false);
        }
        let j_kind = env.new_string(kind)?;
        let available = env
            .call_static_method(
                "decaf/rt/DfuCodecs",
                "isFactoryAvailable",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&j_kind)],
            )?
            .z()?;
        env.delete_local_ref(j_kind)?;
        Ok(available)
    }

    /// Refuses if `obj` is a #705 counted-call placeholder.
    fn refuse_if_placeholder_jobject(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
    ) -> Result<(), Fail> {
        if obj.is_null() {
            return Ok(());
        }
        let key_obj = match self.upcall(
            env,
            Upcall::PlaceholdersKey,
            &[JValue::Object(obj).as_jni()],
        )? {
            Answer::Object(o) => o,
            Answer::Long(_) => return Err(Fail::Jni),
        };
        if key_obj.is_null() {
            return Ok(());
        }
        let key: String = env.get_string(&JString::from(key_obj))?.into();
        Err(Fail::Placeholder(placeholder_member(&key)))
    }

    /// The normal dispatch already charged this call. Only the actual DFU
    /// instance can produce the fresh group or builder. Keep a JNI local until
    /// construction finishes outside the state borrow, never a pin on the
    /// unknown result.
    fn counted_record_fields<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        input: i64,
        answer: &Value,
    ) -> Result<Option<Produced<'l>>, Fail> {
        const LOOT: &str = "net/minecraft/world/level/storage/loot/entries/UniformContainerBase";
        const CONDITIONAL: &str =
            "net/minecraft/world/level/storage/loot/functions/LootItemConditionalFunction";
        const CONDITION: &str =
            "net/minecraft/world/level/storage/loot/predicates/LootItemCondition";
        const LOOT_ALIAS: &str =
            "net/minecraft/world/level/storage/loot/entries/SingleEntryContainerBase";
        const TRUNK: &str = "net/minecraft/world/level/levelgen/feature/trunkplacers/TrunkPlacer";
        const STRUCTURE: &str = "net/minecraft/world/level/levelgen/structure/Structure";
        const INSTANCE: &str = "com/mojang/serialization/codecs/RecordCodecBuilder$Instance";
        let member = &route.member;
        let (declaring, descriptor, factory) = match (member.owner.as_str(), member.name.as_str()) {
            // 26.3 groups exactly one optional condition. A changed helper or
            // codec initializer need not build that product at all.
            (CONDITIONAL, "commonFields")
                if [CONDITIONAL, CONDITION].iter().all(|owner| {
                    self.backend
                        .host()
                        .entity_mixins(owner)
                        .is_some_and(|rows| rows.is_empty())
                }) =>
            {
                (
                    CONDITIONAL,
                    "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P1;",
                    "makeCommonFields",
                )
            }
            (LOOT | LOOT_ALIAS, "uniformFields") => (
                LOOT,
                "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P4;",
                "makeUniformFields",
            ),
            // 26.3 groups three intRange fields. No alias or changed helper
            // can borrow the product shape from the vanilla declaration.
            (TRUNK, "trunkPlacerParts")
                if [
                    TRUNK,
                    "com/mojang/serialization/Codec",
                    "com/mojang/serialization/MapCodec",
                    "com/mojang/serialization/codecs/RecordCodecBuilder",
                    INSTANCE,
                    "com/mojang/datafixers/kinds/App",
                    "com/mojang/datafixers/kinds/Applicative",
                    "com/mojang/datafixers/Products$P3",
                    "com/mojang/datafixers/kinds/Kind1",
                ]
                .iter()
                .all(|owner| {
                    self.backend
                        .host()
                        .entity_mixins(owner)
                        .is_some_and(|rows| rows.is_empty())
                }) =>
            {
                (
                    TRUNK,
                    "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P3;",
                    "makeTrunkFields",
                )
            }
            (STRUCTURE, "settingsCodec") => (
                STRUCTURE,
                "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
                "makeSettingsBuilder",
            ),
            _ => return Ok(None),
        };
        if route.kind != RouteKind::Static
            || member.descriptor != descriptor
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self
                .routes
                .declared(declaring, &member.name, descriptor)
                .and_then(|id| self.facts.try_member(id as usize))
                .is_some_and(|declaration| {
                    declaration.is_static
                        && !declaration.field
                        && declaration.owner == declaring
                        && declaration.name == member.name
                        && declaration.desc == descriptor
                })
            || !self.handles.java_origin(input)
            || !matches!(self.handles.get(input), Some(Value::Host(h))
                if h.kind() == HostKind::JarObject && h.class() == Some(INSTANCE))
            || !matches!(answer, Value::Host(h) if h.kind() == HostKind::UnknownValue
                && h.key() == placeholder_key(&route.member))
        {
            return Ok(None);
        }
        let instance = object_for_id(env, input)?;
        if instance.is_null() {
            return Ok(None);
        }
        self.refuse_if_placeholder_jobject(env, &instance)?;
        let Value::Host(unknown) = self.checked_output(answer.clone())? else {
            return Ok(None);
        };
        Ok(Some(Produced::CountedRecordFields(
            factory,
            instance,
            unknown.key().to_owned(),
            self.session_id,
        )))
    }

    /// The regular host call already counted. A known enum list lets the integer
    /// resolver retain this *unknown* for later use. No lookup is evaluated here.
    fn deferred_lookup_source(
        &mut self,
        env: &mut JNIEnv,
        id: i32,
        route: &Route,
        answer: &Value,
        list: i64,
    ) -> Result<bool, Fail> {
        if route.kind != RouteKind::Static
            || route.member.owner != UTIL
            || route.member.descriptor != INDEX_LOOKUP_DESCRIPTOR
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.facts.try_member(id as usize).is_some_and(|producer| {
                !producer.field
                    && producer.is_static
                    && producer.owner == UTIL
                    && producer.name == "createIndexLookup"
                    && producer.desc == INDEX_LOOKUP_DESCRIPTOR
            })
            || placeholder_call(answer).as_deref() != Some(INDEX_LOOKUP_MEMBER)
            || !self.handles.java_origin(list)
            || !matches!(self.handles.get(list), Some(Value::Host(h)) if h.kind() == HostKind::JarObject)
        {
            return Ok(false);
        }
        let object = object_for_id(env, list)?;
        if object.is_null() {
            return Ok(false);
        }
        let admitted = env
            .call_static_method(
                "decaf/rt/Carriers",
                "deferEnumLookup",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(&object)],
            )?
            .z()?;
        env.delete_local_ref(object)?;
        Ok(admitted)
    }

    /// This exception belongs only to the first argument of the integer resolver,
    /// whose existing DFU implementation captures it without invoking it. A future
    /// applyAsInt still throws the producing call's original refusal.
    fn dfu_argument(
        &mut self,
        env: &mut JNIEnv,
        call: DfuCodecCall,
        index: usize,
        obj: &JObject,
    ) -> Result<(), Fail> {
        let checked = self.refuse_if_placeholder_jobject(env, obj);
        // `supports_inputs` leaves such a call to the ordinary counted answer.
        if call == DfuCodecCall::CompactList && matches!(&checked, Err(Fail::Placeholder(_))) {
            return Ok(());
        }
        if matches!(
            call,
            DfuCodecCall::HolderSet {
                mode: routes::HolderSetMode::RegistryWithCodec
            }
        ) && index == 1
            && matches!(&checked, Err(Fail::Placeholder(name)) if name == STRUCTURE_SET_ELEMENT)
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && env
                .call_static_method(
                    "decaf/rt/Placeholders",
                    "structureSetElement",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(obj)],
                )?
                .z()?
        {
            return Ok(());
        }
        if call == DfuCodecCall::IdResolverCodecInt
            && index == 0
            && matches!(&checked, Err(Fail::Placeholder(name)) if name == INDEX_LOOKUP_MEMBER)
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && let Answer::Long(id) =
                self.upcall(env, Upcall::Describe, &[JValue::Object(obj).as_jni()])?
            && id > 0
            && self.handles.can_defer_lookup(id)
            && let Some(value) = self.handles.get(id)
            && placeholder_call(value).as_deref() == Some(INDEX_LOOKUP_MEMBER)
        {
            return Ok(());
        }
        checked
    }

    /// Validates lane-ABI arguments for a JVM-side DFU/StreamCodec factory call and returns the
    /// deferred operation to execute after releasing `STATE`.
    fn prepare_dfu_call_lane<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        call: DfuCodecCall,
        route: &Route,
        recv: i64,
        args: &[i64],
    ) -> Result<DfuCodecCallOp<'l>, Fail> {
        if args.len() != route.param_codes.len() {
            return Err(Fail::Refuse("wrong argument count for DFU factory".into()));
        }
        let mut objs = Vec::new();
        let mut ints = Vec::new();
        let mut bools = Vec::new();
        if route.kind == RouteKind::Virtual {
            if recv == 0 {
                return Err(null_receiver());
            }
            if let Some(member) = self.handles.get(recv).and_then(placeholder_call) {
                return Err(Fail::Placeholder(member));
            }
            let r = object_for_id(env, recv)?;
            if r.is_null() {
                return Err(Fail::Refuse("stale DFU factory receiver handle".into()));
            }
            self.refuse_if_placeholder_jobject(env, &r)?;
            objs.push(r);
        }
        for (index, (&code, &raw)) in route.param_codes.iter().zip(args.iter()).enumerate() {
            match code {
                b'L' | b'[' => {
                    if let Some(member) = self.handles.get(raw).and_then(placeholder_call)
                        && !(matches!(
                            call,
                            DfuCodecCall::HolderSet {
                                mode: routes::HolderSetMode::RegistryWithCodec
                            }
                        ) && index == 1
                            && member == STRUCTURE_SET_ELEMENT)
                        && !(call == DfuCodecCall::IdResolverCodecInt
                            && index == 0
                            && self.handles.can_defer_lookup(raw))
                        && call != DfuCodecCall::CompactList
                    {
                        return Err(Fail::Placeholder(member));
                    }
                    let obj = if raw == 0 {
                        JObject::null()
                    } else {
                        let o = object_for_id(env, raw)?;
                        if o.is_null() {
                            return Err(Fail::Refuse("stale DFU factory argument handle".into()));
                        }
                        self.dfu_argument(env, call, index, &o)?;
                        o
                    };
                    objs.push(obj);
                }
                b'I' => ints.push(raw as i32),
                b'Z' => bools.push(raw != 0),
                _ => {
                    return Err(Fail::Refuse(format!(
                        "unsupported DFU factory param code {}",
                        code as char
                    )));
                }
            }
        }
        Ok(DfuCodecCallOp::from_parts(call, objs, ints, bools))
    }

    /// Validates boxed-ABI arguments for a JVM-side DFU/StreamCodec factory call and returns the
    /// deferred operation to execute after releasing `STATE`.
    fn prepare_dfu_call_boxed<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        call: DfuCodecCall,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject<'_>,
        args: Option<&JObjectArray>,
    ) -> Result<DfuCodecCallOp<'l>, Fail> {
        if matches!(
            call,
            DfuCodecCall::IdResolverCodecInt
                | DfuCodecCall::FromValues
                | DfuCodecCall::ByIdMapContinuous
                | DfuCodecCall::ResourceKeyStreamCodec
                | DfuCodecCall::TagKeyStreamCodec
        ) && !recv.is_null()
        {
            return Err(Fail::Refuse("static route has a receiver".into()));
        }
        let count = match args {
            Some(arr) => usize::try_from(env.get_array_length(arr)?)
                .map_err(|_| Fail::Refuse("negative DFU factory argument array".into()))?,
            None => 0,
        };
        if count != route.params.len() {
            return Err(Fail::Refuse("wrong argument count for DFU factory".into()));
        }
        let mut objs = Vec::new();
        let mut ints = Vec::new();
        let mut bools = Vec::new();
        if route.kind == RouteKind::Virtual {
            if let Some(member) = receiver.and_then(placeholder_call) {
                return Err(Fail::Placeholder(member));
            }
            self.refuse_if_placeholder_jobject(env, recv)?;
            objs.push(env.new_local_ref(recv)?);
        }
        for (index, param) in route.params.iter().enumerate() {
            let elem = env.get_object_array_element(
                args.ok_or_else(|| Fail::Refuse("missing DFU factory arguments".into()))?,
                index as i32,
            )?;
            match param.as_str() {
                "I" => {
                    if elem.is_null() {
                        return Err(Fail::Refuse("null boxed int for DFU factory".into()));
                    }
                    let v = env.call_method(&elem, "intValue", "()I", &[])?.i()?;
                    env.delete_local_ref(elem)?;
                    ints.push(v);
                }
                "Z" => {
                    if elem.is_null() {
                        return Err(Fail::Refuse("null boxed boolean for DFU factory".into()));
                    }
                    let v = env.call_method(&elem, "booleanValue", "()Z", &[])?.z()?;
                    env.delete_local_ref(elem)?;
                    bools.push(v);
                }
                _ if param.starts_with(['L', '[']) => {
                    self.dfu_argument(env, call, index, &elem)?;
                    objs.push(elem);
                }
                _ => {
                    env.delete_local_ref(elem)?;
                    return Err(Fail::Refuse(format!(
                        "unsupported DFU factory param {param}"
                    )));
                }
            }
        }
        Ok(DfuCodecCallOp::from_parts(call, objs, ints, bools))
    }

    /// Whether `handle` is an exact parent-loader DFU static `final` `Codec` constant that
    /// `decaf.rt.DfuCodecs.build` can materialize identically to MC 26.3 / DFU in this session.
    fn is_exact_dfu_codec(&mut self, env: &mut JNIEnv, handle: &HostRef) -> Result<bool, Fail> {
        let Some((owner, name)) = hotspot_api::dfu_codec_static_constant(handle) else {
            return Ok(false);
        };
        let allowed = matches!(
            (owner.as_str(), name.as_str()),
            ("net/minecraft/resources/Identifier", "CODEC")
                | ("net/minecraft/core/BlockPos", "CODEC")
                | (
                    "net/minecraft/world/item/crafting/Recipe$CommonInfo",
                    "MAP_CODEC"
                )
                | ("net/minecraft/world/item/crafting/Ingredient", "CODEC")
                | ("net/minecraft/world/item/ItemStackTemplate", "CODEC")
                | (
                    "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate",
                    "CODEC"
                )
                | (
                    "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement",
                    "TEMPLATE_CODEC"
                )
                | (
                    "net/minecraft/world/level/levelgen/structure/pools/StructureTemplatePool$Projection",
                    "CODEC"
                )
                | (
                    "net/minecraft/world/level/levelgen/structure/templatesystem/LiquidSettings",
                    "CODEC"
                )
                | (
                    "net/minecraft/util/ExtraCodecs",
                    "NON_NEGATIVE_INT" | "POSITIVE_INT"
                )
                | (
                    "com/mojang/serialization/Codec",
                    "BOOL"
                        | "BYTE"
                        | "SHORT"
                        | "INT"
                        | "LONG"
                        | "FLOAT"
                        | "DOUBLE"
                        | "STRING"
                        | "BYTE_BUFFER"
                        | "INT_STREAM"
                        | "LONG_STREAM"
                        | "PASSTHROUGH"
                        | "EMPTY"
                )
        );
        if !allowed {
            return Ok(false);
        }
        self.is_dfu_codec_available(env, &owner, &name)
    }

    /// Whether `Minecraft.getInstance()` answered the client whose constructor is running the
    /// entrypoints, or has. The guarded carrier then has its identity; its class, fields and
    /// methods stay the host's questions. No other producer of a `Minecraft` is admitted.
    fn constructed_client(&mut self, route: &Route, handle: &HostRef) -> bool {
        const CLIENT: &str = "net/minecraft/client/Minecraft";
        route.kind == RouteKind::Static
            && route.member.owner == CLIENT
            && route.member.name == "getInstance"
            && route.member.descriptor == "()Lnet/minecraft/client/Minecraft;"
            && handle.kind() == HostKind::GameSingleton
            && handle.key() == "client/minecraft"
            && self.backend.host().client_instance_exact()
    }

    /// Exact-class-or-placeholder downgrade shared by both `boxed_answer` and `lanes.rs`:
    /// any handle in a touched game-model family whose exact runtime class is unknown,
    /// missing from `facts`, or not in `is_verified_exact_shim` (and not an exact parent-loader
    /// DFU codec constant) is counted at the producing member and becomes a #705 placeholder
    /// rather than an `UnknownClassCarrier`.
    fn downgrade_unshimmed_answer(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        answer: Value,
    ) -> Result<Value, Fail> {
        // Vanilla's constructors and initializers establish the client singleton,
        // Category.SORT_ORDER and Key.NAME_MAP. The client host's markers carry
        // none of this state. Refuse at the producer: the normal final-shim
        // placeholder path would allocate an uninitialized Key or Category.
        // The client itself is admitted once its constructor has stored it.
        if matches!(
            route.result.as_ref(),
            "Lnet/minecraft/client/KeyMapping$Category;"
                | "Lcom/mojang/blaze3d/platform/InputConstants$Key;"
                | "Lnet/minecraft/client/Minecraft;"
        ) && self.pinned_fabric_surface()
            && let Value::Host(handle) = &answer
            && matches!(handle.kind(), HostKind::GameValue | HostKind::GameSingleton)
            && !self.constructed_client(route, handle)
        {
            let member = &route.member;
            self.backend
                .session()
                .enter()
                .record_unknown_host_call(member)
                .map_err(native_fail)?;
            return Err(Fail::Placeholder(format!(
                "{}#{}{}",
                member.owner, member.name, member.descriptor
            )));
        }
        if let Value::Host(handle) = &answer
            && ((is_entity_type_handle(handle) && !self.verified_entity_type(handle))
                || ((requires_exact_shim(handle.kind()) || is_chat_handle(handle))
                    && !self.is_bound_color_record(&answer)
                    && self.exact_shim_class(handle).is_none())
                || (host_select_type(&answer) && self.exact_shim_class(handle).is_none()))
            && !(matches!(handle.kind(), HostKind::DfuCodec | HostKind::OpaqueCodec)
                && self.is_exact_dfu_codec(env, handle)?)
        {
            self.backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(native_fail)?;
            return Ok(placeholder_value(&route.member));
        }
        // Holder-returning registrations return a shim with no Java value
        // field initialized. The built-in registry still owns the original
        // Java allocation. Retain it on both transports before the arguments
        // leave scope, only after the exact holder passed the carrier checks.
        if let Value::Host(holder) = &answer
            && holder.kind() == HostKind::RegistryHolder
            && matches!(route.keeps, Keeps::RegisteredProduct(_))
            && let Some(value @ Value::Host(object)) =
                self.backend.host().current_holder_registration(holder)
            && java_allocated(value)
            && let Some(id) = self.handles.id(value)
            && self.handles.java_origin(id)
            && matches!(self.handles.get(id), Some(Value::Host(current)) if current.origin() == object.origin())
            && !self.session_pins.contains_key(&id)
        {
            let local = self.object_for(env, id)?;
            if local.is_null() {
                return Err(Fail::Refuse("collected registered object".into()));
            }
            self.pin_for_session(env, id, &local)?;
            env.delete_local_ref(local)?;
        }
        Ok(answer)
    }

    fn encode_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let value = self.checked_output(value)?;
        if let Value::Host(handle) = &value
            && handle.kind() == HostKind::Component
        {
            let component = handle.clone();
            let object = self.encode_admitted_value(env, value, ty)?;
            self.sync_component_style(env, &component, &object)?;
            return Ok(object);
        }
        self.encode_admitted_value(env, value, ty)
    }

    fn checked_output(&mut self, value: Value) -> Result<Value, Fail> {
        let value = self.backend.host().scope_server_level(value);
        if self.backend.host().stale_server(&value) {
            return Err(Fail::Refuse("stale server crossing".into()));
        }
        if !self.server_stopped && self.backend.host().closed_level(&value) {
            return Err(Fail::Refuse("closed server level crossing".into()));
        }
        Ok(value)
    }

    fn encode_admitted_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        self.encode_single(env, value, ty, false, None)
    }

    fn encode_single<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: Value,
        ty: &str,
        in_block_graph: bool,
        converter_prefix: Option<&JObject>,
    ) -> Result<JObject<'l>, Fail> {
        // #705: a counted call's placeholder crosses as a Java object that refuses
        // every use (docs/hotspot/bridge.md, "Placeholders"), or is refused here, at
        // its return, when its declared type cannot have one. This is the one choke
        // point for host values going out.
        self.stack_crosses(&value);
        if placeholder_call(&value).is_some() {
            return self.encode_placeholder(env, value, ty, false);
        }
        // The built-in `java`'s name: the `String` object `System.getProperty("java.vm.name")`
        // answers. No handle is kept, so a mod passing it back passes ordinary text.
        if let Value::Host(handle) = &value
            && handle.kind() == HostKind::FabricExactJavaName
        {
            if ty != "Ljava/lang/String;" {
                return Err(Fail::Refuse(format!("{handle:?} as {ty}")));
            }
            return match self.upcall(env, Upcall::JavaVmName, &[])? {
                Answer::Object(name) if !name.is_null() => Ok(name),
                Answer::Object(_) => Err(Fail::Refuse("this JVM has no java.vm.name".into())),
                Answer::Long(_) => Err(Fail::Jni),
            };
        }
        let value = match value {
            Value::Boxed(b) if ty.len() == 1 => match b {
                Boxed::Boolean(z) => Value::Int(i32::from(z)),
                Boxed::Byte(x) => Value::Int(i32::from(x)),
                Boxed::Short(x) => Value::Int(i32::from(x)),
                Boxed::Character(x) => Value::Int(i32::from(x)),
                Boxed::Integer(x) => Value::Int(x),
                Boxed::Float(bits) => Value::Float(f64::from(f32::from_bits(bits))),
            },
            other => other,
        };
        match (ty, &value) {
            ("V", _) => return Ok(JObject::null()),
            (_, Value::Ref(None)) => return Ok(JObject::null()),
            (
                "Z" | "B" | "C" | "S" | "I" | "Ljava/lang/Object;" | "Ljava/lang/Integer;",
                Value::Int(i),
            ) => return self.boxed(env, Upcall::IntegerValueOf, JValue::Int(*i).as_jni()),
            ("J" | "Ljava/lang/Object;" | "Ljava/lang/Long;", Value::Long(l)) => {
                return self.boxed(env, Upcall::LongValueOf, JValue::Long(*l).as_jni());
            }
            (
                "F" | "D" | "Ljava/lang/Object;" | "Ljava/lang/Double;" | "Ljava/lang/Number;",
                Value::Float(f),
            ) => {
                return self.boxed(env, Upcall::DoubleValueOf, JValue::Double(*f).as_jni());
            }
            (t, v) if t.len() == 1 => return Err(Fail::Refuse(format!("{v:?} as {t}"))),
            ("Ljava/lang/String;" | "Ljava/lang/CharSequence;", Value::Ref(Some(s))) => {
                return Ok(env.new_string(s)?.into());
            }
            (_, Value::Boxed(b)) => {
                let (which, argument) = match *b {
                    Boxed::Boolean(x) => (Upcall::BooleanValueOf, JValue::Bool(x.into())),
                    Boxed::Byte(x) => (Upcall::ByteValueOf, JValue::Byte(x)),
                    Boxed::Short(x) => (Upcall::ShortValueOf, JValue::Short(x)),
                    Boxed::Character(x) => (Upcall::CharacterValueOf, JValue::Char(x)),
                    Boxed::Integer(x) => (Upcall::IntegerValueOf, JValue::Int(x)),
                    Boxed::Float(x) => (Upcall::FloatValueOf, JValue::Float(f32::from_bits(x))),
                };
                return self.boxed(env, which, argument.as_jni());
            }
            _ => {}
        }
        // Between two servers (`end_server` .. `start_server`) nothing of a server's crosses:
        // a late firing's player, list, level or connection would be a stopped server's
        // object, and crossing it would mint or pin it for no running server (review M2). The
        // thrown refusal is counted.
        if self.server_stopped
            && let Value::Host(handle) = &value
            && ends_with_the_server(handle)
        {
            return Err(Fail::Refuse(format!(
                "{handle:?} crossed after its server stopped; no server runs until the next \
                 start_server"
            )));
        }
        // `Commands#getDispatcher`: Brigadier is the game's library on the class path, not a
        // shim, so no carrier can stand for its dispatcher. The answer is the session's real
        // one, the object the pack's registration callbacks are handed, whose tree reads the
        // sandbox counts (`embed::commands`). The client's dispatcher has none: refused below.
        if ty == "Lcom/mojang/brigadier/CommandDispatcher;"
            && value == horizon_native_java::server_dispatcher()
            && self
                .facts
                .class("com/mojang/brigadier/CommandDispatcher")
                .is_none()
        {
            let dispatcher =
                crate::embed::commands::server_dispatcher(env).map_err(Fail::Refuse)?;
            return Ok(env.new_local_ref(dispatcher.as_obj())?);
        }
        // Before reuse: the field's object may be live.
        if self.other_empty_stack(&value) {
            return Err(Fail::Refuse(
                "an empty stack that may not be ItemStack.EMPTY".into(),
            ));
        }
        // Check before reuse as well as allocation, including direct host
        // crossings outside a producing route.
        if let Value::Host(handle) = &value
            && block_states::state_handle(handle)
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified block state or definition".into()));
        }
        if let Value::Host(handle) = &value
            && handle.class() == Some(CONSUMABLE_BUILDER)
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified consumable builder".into()));
        }
        if let Value::Host(handle) = &value
            && host_select_type(&value)
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified select property type".into()));
        }
        if let Value::Host(handle) = &value
            && matches!(handle.kind(), HostKind::MapColor | HostKind::SoundType)
            && !handle.canonical()
        {
            return Err(Fail::Refuse("unverified block setting".into()));
        }
        if let Value::Host(handle) = &value
            && matches!(
                handle.kind(),
                HostKind::GameRuleCategory | HostKind::FabricBooleanRuleBuilder
            )
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified game rule carrier".into()));
        }
        if let Value::Host(handle) = &value
            && handle.kind() == HostKind::GameRegistryObject
            && handle.key().starts_with("game-rule/")
            && !self.backend.host().known_rule_object(handle)
        {
            return Err(Fail::Refuse("unregistered game rule".into()));
        }
        if let Value::Host(handle) = &value
            && matches!(
                handle.kind(),
                HostKind::BlockStateProperty | HostKind::JvmProperty | HostKind::ColorCollection
            )
            && !self.is_bound_color_record(&value)
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse(
                "unverified block property or color collection".into(),
            ));
        }
        // A finished command's source is never handed out again, live Java object or not.
        if let Value::Host(handle) = &value
            && handle.kind() == HostKind::CommandSource
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified command source".into()));
        }
        if let Value::Host(handle) = &value
            && handle.kind() == HostKind::CommandRequirement
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified command requirement".into()));
        }
        if let Value::Host(handle) = &value
            && handle.class() == Some(BLOCK_ITEM_ID)
            && self.exact_shim_class(handle).is_none()
        {
            return Err(Fail::Refuse("unverified BlockItemId".into()));
        }
        let entity_type = matches!(&value, Value::Host(h) if is_entity_type_handle(h));
        // A modeled builder result may cross after erasure to Object.
        // Verify its origin before looking up the key of a live object.
        if (ty == "Lnet/minecraft/world/entity/EntityType;"
            || matches!(&value, Value::Host(h) if h.kind() == HostKind::JarObject
                && h.class() == Some("net/minecraft/world/entity/EntityType")))
            && !entity_type
            && !java_allocated(&value)
            && !matches!(&value, Value::Host(h) if self.backend.host().is_built_entity_type(h))
        {
            return Err(Fail::Refuse("entity type without a producer".into()));
        }
        if entity_type
            && (!matches!(&value, Value::Host(h) if self.verified_entity_type(h))
                || !matches!(
                    ty,
                    "Lnet/minecraft/world/entity/EntityType;"
                        | "Lnet/minecraft/world/level/entity/EntityTypeTest;"
                        | "Lnet/minecraft/world/flag/FeatureElement;"
                        | "Ljava/lang/Object;"
                ))
        {
            return Err(Fail::Refuse("unverified entity type".into()));
        }
        if (ty == file_to_id::DESC
            || matches!(&value, Value::Host(h) if h.class() == Some(FILE_TO_ID)))
            && !matches!(&value, Value::Host(h) if self.exact_shim_class(h) == Some(FILE_TO_ID))
        {
            return Err(Fail::Refuse("unverified file converter".into()));
        }
        if chat_events::is_chat_event(&value) {
            return self.encode_chat_event(env, &value, ty);
        }
        let chat = self.require_chat_value(env, &value, ty)?;
        if matches!(&value, Value::Host(h) if matches!(h.kind(), HostKind::ResourceKey | HostKind::TagKey))
        {
            self.promote_static_keys(env)?;
        }
        if let Some(id) = self.handles.id(&value) {
            let obj = self.object_for(env, id)?;
            if !obj.is_null() {
                if entity_type
                    && !matches!(self.handles.get(id), Some(Value::Host(old))
                        if old.is_vanilla_entity_type() || old.is_entity_constant())
                {
                    return Err(Fail::Refuse("unverified existing entity type".into()));
                }
                if let Some(class) = chat
                    && (!matches!(self.handles.get(id), Some(Value::Host(old))
                        if old.chat_value_class() == Some(class))
                        || !env.is_instance_of(
                            &obj,
                            <&JClass>::from(self.carriers[class].jclass.as_obj()),
                        )?)
                {
                    return Err(Fail::Refuse("invalid existing chat carrier".into()));
                }
                if let (Value::Host(new), Some(Value::Host(old))) = (&value, self.handles.get(id))
                    && new.same_object(old) != Some(true)
                {
                    return Err(Fail::Refuse(format!(
                        "unresolved host identity for {new:?}"
                    )));
                }
                let class = ty
                    .strip_prefix('L')
                    .and_then(|t| t.strip_suffix(';'))
                    .unwrap_or(ty);
                if !self.is_instance_of(env, &obj, class)? {
                    return Err(Fail::Refuse(format!(
                        "existing handle does not implement {ty}"
                    )));
                }
                self.root_component_inputs(env, &value, &obj)?;
                self.pin_current_player(env, &value, &obj)?;
                if self.should_session_pin(&value) {
                    self.pin_for_session(env, id, &obj)?;
                }
                return Ok(obj);
            }
        }
        for id in self.handles.unproven_equals(&value) {
            if !self.object_for(env, id)?.is_null() {
                return Err(Fail::Refuse(format!(
                    "unresolved host identity for {value:?}"
                )));
            }
        }
        if java_allocated(&value) {
            return Err(Fail::Refuse("Java-origin object is no longer live".into()));
        }
        if ty.starts_with('[') {
            return self.host_array(env, &value, ty);
        }
        let declared = ty
            .strip_prefix('L')
            .and_then(|t| t.strip_suffix(';'))
            .unwrap_or(ty);
        if declared == "java/lang/Object"
            && let Value::Ref(Some(s)) = &value
        {
            return Ok(env.new_string(s)?.into());
        }
        let mut exact_concrete_shim: Option<&str> = None;
        let mut needs_dynamic_carrier = false;
        let mut unknown_class = false;
        let mut exact_extra: [&str; 1] = [""];
        let mut extra_types: &[&str] = &[];
        if let Value::Host(handle) = &value {
            if handle.kind() == HostKind::DeferredWork {
                let (future, runner) = self.create_deferred_work(env, handle)?;
                if !self.is_instance_of(env, &future, declared)? {
                    return Err(Fail::Refuse(format!("{handle:?} does not implement {ty}")));
                }
                let deferred_serial = handle.key().parse::<usize>().ok();
                self.adopt(env, &future, value)?;
                if let (Some(serial), Some(runner)) = (deferred_serial, runner) {
                    // Pin queued DeferredWork CompletableFutures and their JDK AsyncRun/AsyncSupply
                    // runners strongly until `run_work` drains them, so `.thenRun` chains survive
                    // GC without removing the future's handle from `self.handles` / `Bridge.IDS`.
                    self.deferred_pins.insert(
                        serial,
                        DeferredPin {
                            future: env.new_global_ref(&future)?,
                            runner,
                        },
                    );
                }
                return Ok(future);
            }
            if let Some(obj) = self.encode_jdk_value(env, handle, &value, declared)? {
                if !self.is_instance_of(env, &obj, declared)? {
                    return Err(Fail::Refuse(format!("{handle:?} does not implement {ty}")));
                }
                // A mutable list is wholly Java-owned once handed out: never bind it to the
                // host's first contents. `OriginPaths` keeps its identity.
                if handle.kind() == HostKind::FabricExactOriginPaths {
                    return Ok(obj);
                }
                let pin = self.should_session_pin(&value);
                let id = self.adopt(env, &obj, value)?;
                if pin {
                    self.pin_for_session(env, id, &obj)?;
                }
                return Ok(obj);
            }
            if crate::loader::exact::is_loader_singleton_kind(handle.kind())
                && (self.loader_exact
                    || !matches!(
                        handle.kind(),
                        HostKind::FabricModContainer | HostKind::FabricLoaderInstance
                    ))
            {
                let exact = self
                    .loader_exact
                    .then(|| {
                        crate::loader::exact::loader_exact_class(
                            &self.facts,
                            handle.kind(),
                            handle.class(),
                        )
                    })
                    .flatten();
                match exact {
                    Some(class) => exact_concrete_shim = Some(class),
                    None => {
                        return Err(Fail::Refuse(format!(
                            "{handle:?} declared {ty}: no exact loader shim"
                        )));
                    }
                }
            } else if let Some(server) = self.exact_server_class(handle) {
                // The running server, once an embedder said which (`set_server_class`): the
                // exact shim, never a carrier of the abstract `MinecraftServer`.
                exact_concrete_shim = Some(server);
            } else if let Some(exact) = self.exact_game_class(handle) {
                // The server's player list and a server player of a known life (r22): the exact
                // shim, never a carrier of the abstract `PlayerList` or of `ServerPlayer`.
                exact_concrete_shim = Some(exact);
            } else if let Some(exact) = handle.class()
                && self.facts.class(exact).is_some_and(|s| s.is_enum)
            {
                // Shim enum constants resolve to their real static field below (never `alloc_object`).
                exact_concrete_shim = Some(exact);
            } else if let Some(exact) = self.exact_shim_class(handle)
                && (exact != BRUSHABLE_BLOCK || brushable_block_surface(env)?)
            {
                // ONE gate for every bare allocation: exact runtime class is known, on
                // `EXACT_SHIM_ALLOWLIST`, and present as a concrete non-adapter shim in `facts`.
                exact_concrete_shim = Some(exact);
            } else if requires_exact_shim(handle.kind()) {
                return Err(Fail::Refuse(format!(
                    "{handle:?} declared {ty}: no exact shim class"
                )));
            } else {
                // Non-allowlisted handles (both `ClassRule::Unknown` and un-allowlisted exact
                // classes outside `requires_exact_shim`) MUST go through a guarded dynamic
                // `UnknownClassCarrier` — never bare `alloc_object`.
                needs_dynamic_carrier = true;
                unknown_class = true;
                if let Some(exact) = handle.class() {
                    // Pass `exact` as an extra candidate so `Carriers.make` subclasses `exact`
                    // when `exact` is carrierable (e.g. `Holder$Reference`, `FMLCommonSetupEvent`),
                    // and falls back to `declared` when `exact` is package-private (e.g.
                    // `ArrayBackedEvent` declared `Event`).
                    exact_extra[0] = exact;
                    extra_types = &exact_extra;
                } else {
                    extra_types = handle.declared_types();
                }
            }
        } else if !self.facts.class(declared).is_some_and(|s| s.is_enum) {
            // Non-`Value::Host` legacy markers NEVER reach bare `alloc_object`:
            // live exact-shim objects are minted only from typed `Value::Host` handles.
            needs_dynamic_carrier = true;
            unknown_class = true;
        }
        let carrier = exact_concrete_shim.unwrap_or(declared);
        // A shim enum: the constant whose host value this is.
        if let Some(mut constants) = self
            .facts
            .class(carrier)
            .filter(|c| c.is_enum)
            .map(|c| c.constants().map(str::to_owned).collect::<Vec<_>>())
        {
            if carrier == horizon_native_java::entity_builder::MOB_CATEGORY {
                // The constants a Mixin adds (`mixin::game::extend_categories`), after the facts'.
                constants.extend(self.backend.host().added_categories().map(str::to_owned));
            }
            for name in &constants {
                let constant = self.enum_constant(carrier, name)?;
                if !same_constant(&value, &constant) {
                    continue;
                }
                // Reading the constant runs the enum's initializer.
                self.require_initialized(carrier)?;
                let obj = env
                    .get_static_field(carrier, name, format!("L{carrier};"))?
                    .l()?;
                if carrier != declared && !self.is_instance_of(env, &obj, declared)? {
                    return Err(Fail::Refuse(format!(
                        "{carrier}.{name} does not implement {ty}"
                    )));
                }
                self.adopt(env, &obj, value)?;
                return Ok(obj);
            }
            return Err(Fail::Refuse(format!(
                "{value:?} is none of {declared}'s constants"
            )));
        }
        if needs_dynamic_carrier {
            // Initialize any non-interface shim classes Carriers may subclass before taking
            // Unsafe.allocateInstance inside Carriers.make, so <clinit> runs with the lock free.
            if self.facts.class(declared).is_some_and(|s| !s.is_interface) {
                self.require_initialized(declared)?;
            }
            for &extra in extra_types {
                if self.facts.class(extra).is_some_and(|s| !s.needs_adapter) {
                    self.require_initialized(extra)?;
                }
            }
            // The capture identifies registry objects, not their exact classes.
            // Keep every class observation on the guarded carrier path.
            if entity_type
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isVanillaEntityTypeSurface",
                        "()Z",
                        &[],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited entity type surface".into()));
            }
            let obj = self.make_dynamic_carrier(env, declared, extra_types, unknown_class)?;
            if obj.is_null() {
                // Never bypass `UnknownClassCarrier` or the explicit `EXACT_SHIM_ALLOWLIST`
                // with a bare `alloc_object` fallback: any final/un-carrierable shim not on
                // `EXACT_SHIM_ALLOWLIST` (including `FMLLoader` and unverified `Record`s)
                // refuses cleanly.
                return Err(Fail::Refuse(format!(
                    "{value:?} declared {ty}: no shim class"
                )));
            }
            if !self.is_instance_of(env, &obj, declared)? {
                return Err(Fail::Refuse(format!(
                    "carrier for {value:?} does not implement {ty}"
                )));
            }
            self.replace_attachment_root(env, &value, &obj)?;
            self.root_component_inputs(env, &value, &obj)?;
            if self.backend.host().is_server_level_view(&value) {
                self.attach_level_view(env, &obj)?;
            }
            let pin = self.should_session_pin(&value);
            let id = self.adopt(env, &obj, value)?;
            if pin {
                self.pin_for_session(env, id, &obj)?;
            }
            return Ok(obj);
        }
        // Explicit defense-in-depth invariant: every bare `alloc_object` MUST come from a typed
        // `Value::Host` handle (never a raw legacy `Value::Ref` marker) on the verified
        // exact-shim allow-list (never a `$$Impl` or un-allowlisted class).
        // An event stack's ItemStack shim is audited below. The
        // class stays off the list: any other stack's handle does not prove it is one.
        let event_stack = carrier == ITEM_STACK
            && matches!(&value, Value::Host(h) if self.exact_game_class(h) == Some(ITEM_STACK));
        if !matches!(value, Value::Host(_)) || !(is_verified_exact_shim(carrier) || event_stack) {
            return Err(Fail::Refuse(format!(
                "{value:?} declared {ty}: unverified bare-alloc class {carrier}"
            )));
        }
        // No Java strings can be recovered from a host key or dead record.
        if carrier == FILE_TO_ID && converter_prefix.is_none() {
            return Err(Fail::Refuse("missing file converter origin".into()));
        }
        // A ColorCollection is a JVM record with genuine private components.
        // Only its audited constructor can create one, including the two Items roots.
        if carrier == COLOR_COLLECTION {
            return Err(Fail::Refuse("unmaterialized ColorCollection".into()));
        }
        if !in_block_graph
            && matches!(
                carrier,
                hotspot_api::blocks::STATE | hotspot_api::blocks::DEFINITION
            )
        {
            return self.encode_block_graph(env, &value, ty);
        }
        // Allocating from the class may run its initializer.
        self.require_carrier(env, carrier, &value, declared)?;
        let key_fields = if matches!(carrier, block_items::RESOURCE_KEY | block_items::TAG_KEY) {
            self.key_references(env, &value)?
        } else {
            None
        };
        let keys = if carrier == BLOCK_ITEM_ID {
            Some(self.block_item_keys(env, &value)?)
        } else {
            None
        };
        // Preserve the style -> colour and style -> event edges in the JVM heap
        // too. A weak handle alone would let GC collect an RGB object while its
        // style was still live. Resolve them before allocating a style on a retry.
        let style_links = if carrier == STYLE
            && let Value::Host(handle) = &value
        {
            self.style_links(env, handle)?
        } else {
            Vec::new()
        };
        // A hover text whose own style is this one has made it meanwhile.
        if !style_links.is_empty()
            && let Some(made) = self.live_chat_object(env, &value)?
        {
            if !self.is_instance_of(env, &made, declared)? {
                return Err(Fail::Refuse(format!("{carrier} does not implement {ty}")));
            }
            return Ok(made);
        }
        let (obj, same_class) = {
            let class = &self.carriers[carrier];
            debug_assert!(
                is_verified_exact_shim(&class.class) || event_stack,
                "bare alloc_object on unverified class {}",
                class.class
            );
            if matches!(
                carrier,
                LEVEL_RESOURCE
                    | OPS
                    | SCOREBOARD
                    | RESOURCE_MANAGER
                    | PLAY_LISTENER
                    | ABILITIES
                    | COMMAND_SOURCE
            ) && !env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "isServerObjectShim",
                    "(Ljava/lang/Class;)Z",
                    &[JValue::Object(class.jclass.as_obj())],
                )?
                .z()?
            {
                return Err(Fail::Refuse(format!(
                    "unaudited server object shim {carrier}"
                )));
            }
            if is_interaction_result(carrier)
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isInteractionResultShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited InteractionResult shim".into()));
            }
            if carrier == TOOL_MATERIAL
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isToolMaterialShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited ToolMaterial shim".into()));
            }
            if carrier == poi_types::OWNER
                && !env
                    .call_static_method("decaf/rt/Carriers", "isPoiTypeSurface", "()Z", &[])?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited PoiType shim".into()));
            }
            if carrier == block_item_state::BLOCK_ITEM_STATE
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isBlockItemStatePropertiesShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse(
                    "unaudited BlockItemStateProperties shim".into(),
                ));
            }
            if event_stack
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isItemStackShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited ItemStack shim".into()));
            }
            if carrier == BEES_COMPONENT
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isEmptyBeesShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited Bees shim".into()));
            }
            if carrier == DATA_PATCH
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isEmptyPatchShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited component patch shim".into()));
            }
            if carrier == own_tag_ints::CUSTOM_DATA
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isCustomDataShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited CustomData shim".into()));
            }
            if carrier == FILE_TO_ID
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isJsonConverterShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited file converter shim".into()));
            }
            if matches!(carrier, COPPER_CHEST | WEATHERING_CHEST)
                && (!matches!(&value,Value::Host(h) if h.copper_chest_class()==Some(carrier))
                    || !env
                        .call_static_method(
                            "decaf/rt/Carriers",
                            "isCopperChest",
                            "(Ljava/lang/Class;)Z",
                            &[JValue::Object(class.jclass.as_obj())],
                        )?
                        .z()?)
            {
                return Err(Fail::Refuse("unverified copper chest".into()));
            }
            if matches!(carrier, GAME_RULE_CATEGORY | FABRIC_BOOLEAN_BUILDER)
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isGameRuleShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited game rule shim".into()));
            }
            if matches!(carrier, ENUM_PROPERTY | BOOLEAN_PROPERTY | INTEGER_PROPERTY)
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isBlockStatePropertyShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited BlockStateProperties shim".into()));
            }
            if carrier == FEATURE_FLAG_SET
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isFeatureFlagSetShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited FeatureFlagSet shim".into()));
            }
            if carrier == PROVIDER_CHECK
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isRegistrationShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited command requirement shim".into()));
            }
            if carrier == CONSUMABLE_BUILDER
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isConsumableBuilderShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited consumable builder shim".into()));
            }
            if carrier == SELECT_PROPERTY_TYPE
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isSelectPropertyTypeShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited select property type shim".into()));
            }
            if carrier == REGISTRY_BUILDER
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isRegistryBuilderShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited registry builder shim".into()));
            }
            if carrier == hotspot_api::FABRIC_SIMPLE_PARTICLE
                && !env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "isFabricSimpleParticleShim",
                        "(Ljava/lang/Class;)Z",
                        &[JValue::Object(class.jclass.as_obj())],
                    )?
                    .z()?
            {
                return Err(Fail::Refuse("unaudited Fabric particle type shim".into()));
            }
            let obj = env.alloc_object(<&JClass>::from(class.jclass.as_obj()))?;
            (obj, class.class == declared)
        };
        if carrier == FILE_TO_ID {
            let prefix = converter_prefix
                .ok_or_else(|| Fail::Refuse("missing file converter prefix".into()))?;
            file_to_id::initialize(env, &obj, &value, prefix)?;
        }
        for (field, descriptor, held) in style_links {
            env.set_field(&obj, field, descriptor, JValue::Object(&held))?;
            env.delete_local_ref(held)?;
        }
        if !same_class && !self.is_instance_of(env, &obj, declared)? {
            let class_name = &self.carriers[carrier].class;
            return Err(Fail::Refuse(format!(
                "{class_name} does not implement {ty}"
            )));
        }
        let pin = self.should_session_pin(&value);
        self.pin_current_player(env, &value, &obj)?;
        // No live object had this name, so this is a new one.
        let new_key = (carrier == block_items::RESOURCE_KEY).then(|| value.clone());
        let id = self.adopt(env, &obj, value)?;
        if let Some(key) = new_key {
            self.backend.host().note_new_resource_key(&key);
        }
        if let Some(keys) = keys {
            self.block_items.hold(id, keys);
        }
        if let Some(fields) = key_fields {
            self.block_items.hold_fields(id, fields);
        }
        if pin {
            self.pin_for_session(env, id, &obj)?;
        }
        Ok(obj)
    }

    /// A call that answered an exact loader metadata or origin handle the session cannot hand
    /// out exactly (no exact shim, or the gate off) is counted at that call, and its answer
    /// becomes the call's placeholder: never a `$$Impl` carrier (`loader/exact.rs`).
    fn count_unshimmed_loader(&mut self, route: &Route, answer: Value) -> Result<Value, Fail> {
        if let Value::Host(handle) = &answer
            && matches!(
                handle.kind(),
                HostKind::FabricExactMetadata
                    | HostKind::FabricExactOrigin
                    | HostKind::FabricExactCustomValue
                    | HostKind::FabricExactPerson
            )
            && !(self.loader_exact
                && crate::loader::exact::loader_exact_class(
                    &self.facts,
                    handle.kind(),
                    handle.class(),
                )
                .is_some())
        {
            self.backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(native_fail)?;
            return Ok(placeholder_value(&route.member));
        }
        Ok(answer)
    }

    fn make_dynamic_carrier<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        declared: &str,
        extra_types: &[&str],
        unknown_class: bool,
    ) -> Result<JObject<'l>, Fail> {
        let declared_name = env.new_string(declared)?;
        let declared_is_shim = self.facts.contains_class(declared);
        let extra_names = env.new_object_array(
            extra_types.len() as i32,
            "java/lang/String",
            JObject::null(),
        )?;
        let extra_flags = env.new_boolean_array(extra_types.len() as i32)?;
        let mut flags = Vec::with_capacity(extra_types.len());
        for (i, &extra) in extra_types.iter().enumerate() {
            let s = env.new_string(extra)?;
            env.set_object_array_element(&extra_names, i as i32, &s)?;
            env.delete_local_ref(s)?;
            flags.push(u8::from(self.facts.contains_class(extra)));
        }
        if !flags.is_empty() {
            env.set_boolean_array_region(&extra_flags, 0, &flags)?;
        }
        let made = self.upcall(
            env,
            Upcall::MakeCarrier,
            &[
                JValue::Object(&declared_name).as_jni(),
                JValue::Bool(declared_is_shim.into()).as_jni(),
                JValue::Object(&extra_names).as_jni(),
                JValue::Object(&extra_flags).as_jni(),
                JValue::Bool(unknown_class.into()).as_jni(),
            ],
        );
        env.delete_local_ref(declared_name)?;
        env.delete_local_ref(extra_names)?;
        env.delete_local_ref(extra_flags)?;
        match made? {
            Answer::Object(obj) => Ok(obj),
            Answer::Long(_) => Err(Fail::Jni),
        }
    }

    // Require the original fact route on either transport. A Java-created
    // codec, a named call or an unrelated result cannot confer permission.
    fn enum_factory(&self, id: i32, route: &Route) -> bool {
        route.kind == RouteKind::Static
            && route.member.name == "fromEnum"
            && route.member.owner == STRING_REPRESENTABLE
            && route.member.descriptor == FROM_ENUM
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && self.facts.try_member(id as usize).is_some_and(|m| {
                !m.field
                    && m.is_static
                    && m.owner == STRING_REPRESENTABLE
                    && m.name == "fromEnum"
                    && m.desc == FROM_ENUM
            })
    }

    // Allocate only on the path which returns Produced::FromEnum and
    // runs the original Java supplier after releasing the bridge.
    fn enum_carrier(&mut self) -> Result<Value, Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .allocate(FRESH_ENUM_CODEC)
            .map_err(|e| Fail::Refuse(format!("enum codec allocation: {e}")))
    }

    /// Only a real read of a pinned field can retain its counted placeholder
    /// or admit a specific deferred DFU operation. Check the original route
    /// after encoding, with the Java identity in this session.
    fn admit_counted_static_field(
        &mut self,
        env: &mut JNIEnv,
        route: i32,
        value: &Value,
        obj: &JObject,
    ) -> Result<(), Fail> {
        if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            return Ok(());
        }
        let Some(field) = self.facts.try_member(route as usize) else {
            return Ok(());
        };
        if !field.field || !field.is_static {
            return Ok(());
        }
        // 26.3 DataComponentMap.<clinit> constructs EMPTY at bci 0..7.
        // MapDecorationTypes.TARGET_X is a registered static final holder.
        // Only their original, counted getstatic results can be captured.
        let map_default = (field.owner, field.name, field.desc)
            == (
                "net/minecraft/core/component/DataComponentMap",
                "EMPTY",
                "Lnet/minecraft/core/component/DataComponentMap;",
            );
        let target_default = (field.owner, field.name, field.desc)
            == (
                "net/minecraft/world/level/saveddata/maps/MapDecorationTypes",
                "TARGET_X",
                "Lnet/minecraft/core/Holder;",
            );
        // SlotDisplay$AnyFuel.<clinit> 0..7 constructs INSTANCE. JEI's JeiSmeltingRecipe
        // passes it as the default of an optional field on SlotDisplay.CODEC. The
        // gate covers that codec too, since only the pair is ever admitted.
        let fuel_default = (field.owner, field.name, field.desc) == ANY_FUEL_INSTANCE
            && self.backend.host().fuel_slot_default_kept();
        // DfuCodecs.DEFAULT_*.
        let default_kind = if map_default {
            Some(1)
        } else if target_default {
            Some(0)
        } else if fuel_default {
            Some(2)
        } else {
            None
        };
        if let Some(kind) = default_kind
            && self
                .handles
                .id(value)
                .is_some_and(|id| !self.handles.java_origin(id))
        {
            env.call_static_method(
                "decaf/rt/DfuCodecs",
                "admitOptionalDefault",
                "(Ljava/lang/Object;JI)V",
                &[
                    JValue::Object(obj),
                    JValue::Long(FACTS_EPOCH.load(Ordering::Acquire) as i64),
                    JValue::Int(kind),
                ],
            )?;
        }
        // ContainerComponentManipulators.<clinit> stores this public static final
        // HashMap once, at bci 94. One object for the session lets a mod lock it.
        let manipulators = (field.owner, field.name, field.desc) == MANIPULATORS;
        // MemberRef omits ACC_FINAL. In the pinned facts every static Holder
        // on these six owners is 0x19 (222 public static final fields). No
        // method, private field or field of another type can acquire a root.
        if manipulators
            || field.desc == "Lnet/minecraft/core/Holder;"
                && matches!(
                    field.owner,
                    "net/minecraft/sounds/SoundEvents"
                        | "net/minecraft/world/effect/MobEffects"
                        | "net/minecraft/world/entity/ai/attributes/Attributes"
                        | "net/minecraft/world/item/alchemy/Potions"
                        | "net/minecraft/world/level/saveddata/maps/MapDecorationTypes"
                        | "net/minecraft/world/level/storage/loot/functions/ExplorationMapFunction"
                )
        {
            let Value::Host(unknown) = value else {
                return Err(Fail::Jni);
            };
            let refuse = || Fail::Placeholder(placeholder_member(unknown.key()));
            let id = self.handles.id(value).ok_or_else(refuse)?;
            if self.handles.java_origin(id) || obj.is_null() {
                return Err(refuse());
            }
            let bound = self.object_for(env, id)?;
            let same = env.is_same_object(&bound, obj)?;
            env.delete_local_ref(bound)?;
            if !same {
                return Err(refuse());
            }
            // Key by the declaration, never by the number of handle generations.
            // A second identity for one field must fail without another count.
            if let Some(root) = self.counted_holder_fields.get(&route) {
                if !env.is_same_object(root.as_obj(), obj)? {
                    return Err(refuse());
                }
            } else {
                self.counted_holder_fields
                    .insert(route, env.new_global_ref(obj)?);
            }
            // Without the guards a mod could compare or test the placeholder
            // unseen, so its lock and its writes stay refused there.
            if manipulators
                && env
                    .get_static_field("decaf/rt/sandbox/Rewrite", "GUARDED", "Z")?
                    .z()?
            {
                env.call_static_method(
                    "decaf/rt/Placeholders",
                    "admitManipulators",
                    "(Ljava/lang/Object;J)V",
                    &[
                        JValue::Object(obj),
                        JValue::Long(FACTS_EPOCH.load(Ordering::Acquire) as i64),
                    ],
                )?;
            }
            return Ok(());
        }
        if field.desc != "Lcom/mojang/serialization/Codec;" {
            return Ok(());
        }
        // 26.3 OracleCodecs/OracleExact (game_codecs.rs) show these four
        // fields are non-null, distinct Codec$2 instances with no overrides.
        let oracle = matches!(
            (field.owner, field.name),
            ("net/minecraft/world/level/block/state/BlockState", "CODEC")
                | (
                    "net/minecraft/core/UUIDUtil",
                    "CODEC" | "AUTHLIB_CODEC" | "STRING_CODEC"
                )
        );
        // The full Fabric surface and DFU 10.0.21 declare no applicable
        // overrides of the three defaults on any Codec implementation.
        // The loot field is dereferenced by vanilla commonFields (dfu_codec.rs).
        // The ItemStackTemplate oracle captures the components codec and its
        // DataComponentPatch value function. This field stays counted, too.
        // VanillaValueProviderOracle and VanillaPlacementOracle both parse
        // through the corresponding fields on the pinned 26.3 server.
        // ItemStack.<clinit> stores the Codec.xmap result at bci 139.
        // The pinned Fabric server completed the five sound field
        // registrations in WoverCodecs$SoundTypeData (bridge.md).
        let registration = matches!(
            (field.owner, field.name),
            ("net/minecraft/core/component/DataComponentPatch", "CODEC")
                // DataComponentMap.makeCodecFromMap and holderByNameCodec
                // both inherit the pinned DFU registration defaults.
                | ("net/minecraft/core/component/DataComponentMap", "CODEC")
                | ("net/minecraft/world/level/saveddata/maps/MapDecorationType", "CODEC")
                // ExtraCodecs.<clinit> bci 289..315 stores a DFU Codec$2.
                | ("net/minecraft/util/ExtraCodecs", "STRING_RGB_COLOR" | "VECTOR3F")
                | ("net/minecraft/world/level/levelgen/structure/StructureSet", "DIRECT_CODEC")
                // LootTable.<clinit> 6..12 uses ResourceKey.codec(LOOT_TABLE).
                | ("net/minecraft/world/level/storage/loot/LootTable", "KEY_CODEC")
                | ("net/minecraft/sounds/SoundEvent", "DIRECT_CODEC")
                | ("net/minecraft/util/valueproviders/FloatProviders", "CODEC")
                | ("net/minecraft/world/item/ItemStack", "OPTIONAL_CODEC")
                | (
                    "net/minecraft/world/level/levelgen/placement/PlacementModifier",
                    "CODEC"
                )
                | (
                    // <clinit> stores Registry.byNameCodec().dispatch(...)
                    // in DIRECT_CODEC at bci 23, before CODEC at bci 35.
                    "net/minecraft/world/level/storage/loot/predicates/LootItemCondition",
                    "CODEC" | "DIRECT_CODEC"
                )
        );
        // This public static final field is also dereferenced at registration.
        // Its non-null initialization is inferred from those call sites.
        let template_pool = field.owner
            == "net/minecraft/world/level/levelgen/structure/pools/StructureTemplatePool"
            && field.name == "CODEC";
        // Public static final Codec fields directly dereferenced by record
        // registration sites, after server bootstrap. The 26.3 server
        // bootstrap class list covers these owners except Criterion, whose
        // straight-line <clinit> stores MAP_CODEC.codec() at bci 29.
        // This surface does not model reads from a mod-injected vanilla
        // <clinit> cycle.
        // No applicable listOf(), fieldOf(String) or optionalFieldOf(String)
        // overrides occur in the pinned game or parent DFU hierarchies.
        let generation = matches!(
            (field.owner, field.name),
            ("net/minecraft/advancements/triggers/Criterion", "CODEC")
                | ("net/minecraft/world/item/Item", "CODEC")
                | ("net/minecraft/core/particles/ParticleTypes", "CODEC")
                | ("net/minecraft/sounds/SoundEvent", "CODEC")
                // 26.3 material <clinit> maps the holder codec via xmap.
                | ("net/minecraft/world/level/levelgen/material/rule/MaterialRule", "CODEC")
                | ("net/minecraft/world/level/levelgen/material/condition/MaterialCondition", "CODEC")
                // 26.3: fromEnum (two placements), RecordCodecBuilder.create
                // (exclusion zone) and the processor holder codec at bci 85.
                | ("net/minecraft/world/level/levelgen/structure/placement/AbstractSpreadingStructurePlacement$FrequencyReductionMethod", "CODEC")
                | ("net/minecraft/world/level/levelgen/structure/placement/AbstractSpreadingStructurePlacement$ExclusionZone", "CODEC")
                | ("net/minecraft/world/level/levelgen/structure/placement/RandomSpreadType", "CODEC")
                | ("net/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessorType", "LIST_CODEC")
                | (
                    "net/minecraft/world/level/levelgen/Heightmap$Types",
                    "CODEC"
                )
                | (
                    "net/minecraft/world/level/levelgen/feature/treedecorators/TreeDecorator",
                    "CODEC"
                )
                | ("net/minecraft/world/level/biome/BiomeSource", "CODEC")
                | (
                    "net/minecraft/world/level/levelgen/NoiseGeneratorSettings",
                    "CODEC"
                )
                | (
                    "net/minecraft/world/level/biome/Climate$ParameterPoint",
                    "CODEC"
                )
                | ("net/minecraft/world/level/block/Rotation", "CODEC")
                | (
                    "net/minecraft/world/level/levelgen/feature/stateproviders/BlockStateProvider",
                    "CODEC" | "DIRECT_CODEC"
                )
                | (
                    "net/minecraft/world/level/levelgen/placement/PlacedFeature",
                    "CODEC"
                )
                | (
                    "net/minecraft/world/level/levelgen/structure/BoundingBox",
                    "CODEC"
                )
                | ("net/minecraft/world/phys/Vec3", "CODEC")
                | ("net/minecraft/world/level/Level", "RESOURCE_KEY_CODEC")
        );
        // attachment_codec.rs identifies the non-null CompoundTag.CODEC.
        // Static records also dereference EntityType.CODEC for xmap.
        // The eager name makes the mapping a second counted operation.
        // Material's mappings (validate included) count in the same way.
        // ItemStack.<clinit> 118..139 stores optionalEmptyMap(CODEC).xmap(..), a
        // Codec$2 which overrides neither mapping. A Mixin that could change the
        // store leaves the field its registration defaults alone.
        let optional_stack = (field.owner, field.name)
            == ("net/minecraft/world/item/ItemStack", "OPTIONAL_CODEC")
            && self
                .backend
                .host()
                .game_static_exact(field.owner, field.name, field.desc);
        // ContextIntProviders and ContextFloatProviders 0..8 store
        // Codec.lazyInitialized in DIRECT_CODEC. RecursiveCodec declares decode,
        // encode and toString alone, so both mappings are the interface's own and
        // leave the supplier unread. The declaration gate below refuses the field
        // while a Mixin could change it.
        let number_providers =
            matches!(field.owner, CONTEXT_INT_PROVIDERS | CONTEXT_FLOAT_PROVIDERS);
        let mapping_source = optional_stack
            || number_providers && field.name == "DIRECT_CODEC"
            || field.name == "CODEC"
                && matches!(
                    field.owner,
                    "net/minecraft/nbt/CompoundTag"
                        | "net/minecraft/world/entity/EntityType"
                        | "net/minecraft/client/resources/model/sprite/Material"
                );
        // 26.3 public static final fields, stored once by a straight-line
        // <clinit> (javap): Material 32..56 Codec.either(..).xmap (Codec$2),
        // Vec2 102..125 FLOAT.listOf().comapFlatMap (Codec$2), Style$Serializer
        // 11..17 MAP_CODEC.codec() (MapCodecCodec), ExtraCodecs 501..513
        // FLOAT.validate and 763..776 STRING.validate (Codec$2). None
        // overrides a registration default. DensityFunction 9..33 stores
        // RegistryCodecs.holder(..).xmap (Codec$2) and VerticalAnchor 0..36
        // Codec.xor(..).xmap (Codec$2). NormalNoise 21..30, DimensionType
        // 135..144 and Biome.CODEC 22..31 store RegistryCodecs.holder: a
        // RegistryFileCodec. Biome.LIST_CODEC 34..43 is
        // RegistryCodecs.holderSet: a HolderSetCodec. Neither class overrides
        // a registration default.
        // StatePropertiesPredicate 25..43 stores Codec.xmap over another
        // xmap of UnboundedMapCodec, which inherits it (Codec$2).
        // InclusiveRange.INT 0..6 stores codec(Codec.INT), a Codec$2 from
        // Codec.comapFlatMap at ExtraCodecs.intervalCodec bci 89.
        // PlacedFeature 23..32 stores LIST_CODEC, RegistryCodecs.holderSet (a
        // HolderSetCodec). StructureProcessorType 0..25 stores SINGLE_CODEC,
        // byNameCodec().dispatch (MapCodecCodec), and 28..51
        // LIST_OBJECT_CODEC, SINGLE_CODEC.listOf().xmap (Codec$2).
        // StructureSelectionEntry 0..8 stores RecordCodecBuilder.create.
        // Structure 26..35 and MaterialRule 24..33 (HOLDER_CODEC) store
        // RegistryCodecs.holder(key, DIRECT_CODEC), a RegistryFileCodec.
        // Timeline 0..6 stores holder(key), a RegistryFixedCodec. Biome's
        // TemperatureModifier 36..44 and GrassColorModifier 51..59 store
        // StringRepresentable.fromEnum's EnumCodec. EnvironmentAttributeMap
        // 13..21 stores Codec.lazyInitialized (RecursiveCodec). None of the
        // four classes or their superclasses declares a registration default.
        // StructurePoolElement 0..25 stores byNameCodec().dispatch, a
        // MapCodecCodec. C2ME may put its SynchronizedCodec around that. Neither
        // class declares a registration default.
        // ConsumeEffect 0..23 stores byNameCodec().dispatch and FoodProperties
        // and Consumable 0..8 RecordCodecBuilder.create, all MapCodecCodecs.
        // ItemUseAnimation 230..238 stores fromEnum's EnumCodec, ArmorType
        // 106..114 and Rarity 82..90 fromValues' StringRepresentableCodec, the
        // class it extends. BlockSetType and WoodType 10..31 store
        // Codec.stringResolver, a Codec$2 from STRING.flatXmap.
        // EnchantmentValueEffect 0..21 stores byNameCodec().dispatch, a
        // MapCodecCodec.
        // SlotDisplay 0..23 stores byNameCodec().dispatch on the slot display registry.
        // Its list, optional and field declarations need no slot data.
        // A selected Mixin that could change the stored codec leaves the
        // read an ordinary counted placeholder.
        let biome = field.owner == "net/minecraft/world/level/biome/Biome"
            && matches!(field.name, "CODEC" | "LIST_CODEC");
        let pool_element = field.owner
            == "net/minecraft/world/level/levelgen/structure/pools/StructurePoolElement"
            && field.name == "CODEC";
        // CraftingBookCategory 70..78 stores fromEnum's EnumCodec. JEI's
        // JeiShapedRecipe wraps it as a field and defaults that field itself.
        let crafting_category = field.owner
            == "net/minecraft/world/item/crafting/CraftingBookCategory"
            && field.name == "CODEC";
        // The other two are RegistryCodecs.holder and holderSet over DIRECT_CODEC
        // (11..32): a RegistryFileCodec and a HolderSetCodec, as in Biome.
        let declaration = biome
            || pool_element
            || crafting_category
            || number_providers && matches!(field.name, "DIRECT_CODEC" | "CODEC" | "LIST_CODEC")
            || matches!(
                (field.owner, field.name),
                (
                    "net/minecraft/client/resources/model/sprite/Material",
                    "CODEC"
                ) | ("net/minecraft/world/phys/Vec2", "CODEC")
                    | (
                        "net/minecraft/advancements/predicates/StatePropertiesPredicate",
                        "CODEC"
                    )
                    | ("net/minecraft/network/chat/Style$Serializer", "CODEC")
                    | (
                        "net/minecraft/util/ExtraCodecs",
                        "POSITIVE_FLOAT" | "NON_EMPTY_STRING"
                    )
                    | (
                        "net/minecraft/world/level/levelgen/densityfunction/DensityFunction",
                        "CODEC"
                    )
                    | (
                        "net/minecraft/world/level/levelgen/synth/NormalNoise",
                        "CODEC"
                    )
                    | ("net/minecraft/world/level/levelgen/VerticalAnchor", "CODEC")
                    | ("net/minecraft/world/level/dimension/DimensionType", "CODEC")
                    | (
                        "net/minecraft/world/level/levelgen/placement/PlacedFeature",
                        "LIST_CODEC"
                    )
                    | (
                        "net/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessorType",
                        "SINGLE_CODEC" | "LIST_OBJECT_CODEC"
                    )
                    | (
                        "net/minecraft/world/level/levelgen/structure/StructureSet$StructureSelectionEntry",
                        "CODEC"
                    )
                    | (
                        "net/minecraft/world/level/levelgen/structure/Structure",
                        "CODEC"
                    )
                    | (
                        "net/minecraft/world/level/biome/Biome$TemperatureModifier",
                        "CODEC"
                    )
                    | (
                        "net/minecraft/world/level/biome/BiomeSpecialEffects$GrassColorModifier",
                        "CODEC"
                    )
                    | ("net/minecraft/world/timeline/Timeline", "CODEC")
                    | (
                        "net/minecraft/world/item/consume_effects/ConsumeEffect"
                            | "net/minecraft/world/item/component/Consumable"
                            | "net/minecraft/world/item/ItemUseAnimation"
                            | "net/minecraft/world/item/Rarity"
                            | "net/minecraft/world/item/crafting/display/SlotDisplay"
                            | "net/minecraft/world/item/enchantment/effects/EnchantmentValueEffect"
                            | "net/minecraft/world/item/equipment/ArmorType"
                            | "net/minecraft/world/level/block/state/properties/BlockSetType"
                            | "net/minecraft/world/level/block/state/properties/WoodType",
                        "CODEC"
                    )
                    | ("net/minecraft/world/food/FoodProperties", "DIRECT_CODEC")
                    | (
                        "net/minecraft/world/attribute/EnvironmentAttributeMap",
                        "CODEC"
                    )
                    | (
                        "net/minecraft/world/level/levelgen/material/rule/MaterialRule",
                        "HOLDER_CODEC"
                    )
                    | (INCLUSIVE_RANGE, "INT")
            );
        let compound = field.owner == "net/minecraft/nbt/CompoundTag" && field.name == "CODEC";
        // Unit.<clinit> 19..25 stores MapCodec.unitCodec(INSTANCE). It gets
        // none of the registration defaults, only Codec.orElse(value).
        let unit = field.owner == "net/minecraft/util/Unit" && field.name == "CODEC";
        let unchanged = if biome {
            // Lithostitched's own Mixin wraps the codec inside both of these.
            // The defaults hold all the same. Their names and data are refused.
            self.backend.host().game_biome_codec_kept(field.name)
        } else if pool_element {
            // The same holds with C2ME's lock around the codec and without it.
            self.backend.host().game_pool_element_codec_kept()
        } else if crafting_category {
            // The field, the factory and the codec's classes, for a Mixin on
            // any of them could bring another codec or an override.
            self.backend.host().crafting_category_codec_kept()
        } else {
            (declaration || compound || unit)
                && self
                    .backend
                    .host()
                    .game_static_exact(field.owner, field.name, field.desc)
                // Its admission also reveals its name, which the factory builds.
                && (field.owner != INCLUSIVE_RANGE
                    || self.backend.host().inclusive_range_codec_exact())
        };
        if (declaration || unit) && !unchanged {
            return Ok(());
        }
        // Material's name also holds the name of the codec Identifier.<clinit>
        // stores. A Mixin elsewhere in Identifier cannot change that name.
        let exact_name = unchanged
            && (compound
                || (field.owner == "net/minecraft/client/resources/model/sprite/Material"
                    && self.backend.host().game_method_exact(
                        "net/minecraft/resources/Identifier",
                        "<clinit>",
                        "()V",
                    )));
        let tag_entry = field.owner == "net/minecraft/tags/TagEntry" && field.name == "CODEC";
        if !oracle
            && !registration
            && !template_pool
            && !mapping_source
            && !generation
            && !declaration
            && !unit
            && !tag_entry
        {
            return Ok(());
        }
        let Some(id) = self.handles.id(value) else {
            return Ok(());
        };
        if self.handles.java_origin(id) {
            return Ok(());
        }
        // TagEntry's field can only be passed through a counted Either mapping
        // and Unit's can only take a default value. Do not grant any other
        // defaults or registration rights to either leaf.
        if tag_entry || unit {
            env.call_static_method(
                "decaf/rt/DfuCodecs",
                if unit {
                    "admitUnitCodec"
                } else {
                    "admitTagCodec"
                },
                "(Ljava/lang/Object;J)V",
                &[
                    JValue::Object(obj),
                    JValue::Long(FACTS_EPOCH.load(Ordering::Acquire) as i64),
                ],
            )?;
            return Ok(());
        }
        let authlib = field.owner == "net/minecraft/core/UUIDUtil" && field.name == "AUTHLIB_CODEC";
        let placement = field.name == "CODEC"
            && matches!(
                field.owner,
                "net/minecraft/world/level/levelgen/placement/PlacementModifier"
                    | "net/minecraft/world/level/levelgen/placement/PlacedFeature"
            );
        // Heightmap$Types.<clinit> 142..150 stores StringRepresentable.fromEnum's
        // EnumCodec, which inherits DFU's optionalFieldOf(String, Object). A
        // Mixin that could change that leaves the default-valued field refused.
        let enum_default = field.owner == "net/minecraft/world/level/levelgen/Heightmap$Types"
            && field.name == "CODEC"
            && self.backend.host().heightmap_codec_kept();
        // The JVM table retains this exact placeholder until DfuCodecs.resetSession.
        // The epoch also revokes it on bridge teardown without a loader change.
        env.call_static_method(
            "decaf/rt/DfuCodecs",
            "admitCodecField",
            "(Ljava/lang/Object;JZZZZZZ)V",
            &[
                JValue::Object(obj),
                JValue::Long(FACTS_EPOCH.load(Ordering::Acquire) as i64),
                JValue::Bool(mapping_source.into()),
                JValue::Bool(authlib.into()),
                JValue::Bool(
                    (field.owner == "net/minecraft/world/level/block/state/BlockState"
                        && field.name == "CODEC")
                        .into(),
                ),
                JValue::Bool(placement.into()),
                // CompoundTag's mapping admission above predates the Mixin
                // gate. Only the exact name depends on it.
                JValue::Bool(exact_name.into()),
                JValue::Bool(enum_default.into()),
            ],
        )?;
        Ok(())
    }

    /// A counted call's placeholder (`HostKind::UnknownValue`) as a Java object of the
    /// declared type `ty` that refuses every use, made by `decaf.rt.Placeholders` and bound
    /// to the placeholder's value, so every native refuses it as a receiver or argument.
    /// A type that cannot have one (a primitive, an array, `String`, a box, an enum, a
    /// final, sealed or concrete JDK class, a stateful JDK class) refuses at return,
    /// naming the producing call: that call is already counted, so nothing more is.
    fn encode_placeholder<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: Value,
        ty: &str,
        deferred_lookup: bool,
    ) -> Result<JObject<'l>, Fail> {
        let Value::Host(handle) = &value else {
            unreachable!("encode_value checked the placeholder");
        };
        let key = handle.key().to_owned();
        let call = placeholder_member(&key);
        let Some(declared) = ty.strip_prefix('L').and_then(|t| t.strip_suffix(';')) else {
            return Err(Fail::Placeholder(call));
        };
        // A weighted registration's permission belongs to one placeholder
        // only. Never return it as the result of another invocation.
        if !matches!(
            call.as_str(),
            WEIGHTED_CODEC_CALL
                | WEIGHTED_ELEMENTS_CALL
                | WEIGHTED_NONEMPTY_CALL
                | WEIGHTED_BUILD_CALL
                | WEIGHTED_BUILDER_CALL
                | CLIMATE_LIST_CALL
                | INCLUSIVE_RANGE_CALL
                | COMPACT_LIST_CALL
                | CONDITIONAL_EFFECT_CALL
                | SIMPLE_RECIPE_CALL
                | FIXED_HOLDER_CALL
                | NONEMPTY_HOLDER_SET_CALL
        ) && let Some(id) = self.handles.id(&value)
        {
            let obj = self.object_for(env, id)?;
            if !obj.is_null() && self.is_instance_of(env, &obj, declared)? {
                // Pooled #705 identities may only lose eligibility on reuse.
                if call == INDEX_LOOKUP_MEMBER {
                    self.handles.lookup_provenance(id, false, deferred_lookup);
                }
                return Ok(obj);
            }
        }
        let shim = match self.facts.class(declared) {
            Some(class) if class.is_enum => return Err(Fail::Placeholder(call)),
            Some(_) => true,
            None => false,
        };
        // Allocating it initializes the shim class (a subclass's superclass), whose
        // initializer may call a native: let it run with the state free first.
        if shim {
            self.require_initialized(declared)?;
        }
        // A sealed interface cannot itself be implemented by a generated
        // placeholder. On the pinned Fabric surface its permitted Reference
        // shim can be subclassed. Use only that subclass as storage: this is
        // still an UnknownValue, never a RegistryHolder or a bare allocation.
        let base = if declared == "net/minecraft/core/Holder"
            && shim
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
        {
            if !env
                .get_static_field("decaf/rt/sandbox/Rewrite", "GUARDED", "Z")?
                .z()?
                || !env
                    .call_static_method("decaf/rt/Carriers", "isHolderPlaceholderBase", "()Z", &[])?
                    .z()?
            {
                return Err(Fail::Placeholder(call));
            }
            let reference = "net/minecraft/core/Holder$Reference";
            self.require_initialized(reference)?;
            reference
        } else {
            declared
        };
        let type_name = env.new_string(base)?;
        let key_text = env.new_string(&key)?;
        let call_text = env.new_string(&call)?;
        let made = self.upcall(
            env,
            Upcall::Placeholder,
            &[
                JValue::Object(&type_name).as_jni(),
                JValue::Object(&key_text).as_jni(),
                JValue::Object(&call_text).as_jni(),
                JValue::Bool(shim.into()).as_jni(),
            ],
        )?;
        env.delete_local_ref(type_name)?;
        env.delete_local_ref(key_text)?;
        env.delete_local_ref(call_text)?;
        let Answer::Object(obj) = made else {
            return Err(Fail::Jni);
        };
        if obj.is_null() {
            return Err(Fail::Placeholder(call));
        }
        let id = self.adopt(env, &obj, value)?;
        if deferred_lookup {
            self.handles.lookup_provenance(id, true, true);
        }
        Ok(obj)
    }

    /// Construct a `DeferredWork` `CompletableFuture` (and, when backed by a queued
    /// `ParallelDispatchEvent#enqueueWork` task, its JDK `AsyncRun`/`AsyncSupply` runner via
    /// `Lifecycle.createDeferredWork`, matching NeoForge 26.3.0.101 `DeferredWorkQueue`). A
    /// `Runnable` waiting in `Minecraft.submit`'s queue gets the same pair.
    fn create_deferred_work<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        handle: &HostRef,
    ) -> Result<(JObject<'l>, Option<GlobalRef>), Fail> {
        let task = handle.key().parse::<usize>().ok().and_then(|serial| {
            let host = self.backend.host();
            host.neoforge_deferred_task(serial)
                .or_else(|| Some((host.client_task(serial)?, false)))
        });
        if let Some((work_val, supplier)) = task {
            let work_global = self.pinned_object_for(&work_val);
            let work_local = if work_global.is_none() {
                let id = self
                    .handles
                    .id(&work_val)
                    .ok_or_else(|| Fail::Refuse("unlinked deferred work callback".into()))?;
                let obj = self.object_for(env, id)?;
                if obj.is_null() {
                    return Err(Fail::Refuse("collected deferred work callback".into()));
                }
                Some(obj)
            } else {
                None
            };
            let work_ref: &JObject = work_global
                .as_ref()
                .map(GlobalRef::as_obj)
                .or(work_local.as_ref())
                .expect("work object resolved above");
            let pair = env
                .call_static_method(
                    "decaf/rt/neoforge/Lifecycle",
                    "createDeferredWork",
                    "(Ljava/lang/Object;Z)[Ljava/lang/Object;",
                    &[JValue::Object(work_ref), JValue::Bool(supplier.into())],
                )?
                .l()?;
            if let Some(local) = work_local {
                env.delete_local_ref(local)?;
            }
            let pair_arr = JObjectArray::from(pair);
            let future = env.get_object_array_element(&pair_arr, 0)?;
            let runner_local = env.get_object_array_element(&pair_arr, 1)?;
            let runner = env.new_global_ref(&runner_local)?;
            env.delete_local_ref(runner_local)?;
            env.delete_local_ref(pair_arr)?;
            return Ok((future, Some(runner)));
        }
        // Standalone DeferredWork handle without an enqueued task (unit test path).
        let future = env.new_object("java/util/concurrent/CompletableFuture", "()V", &[])?;
        Ok((future, None))
    }

    /// FabricLoaderImpl.getAllMods and ModContainerImpl.getContainedMods return JDK lists.
    /// Materialize the already resolved containers via the normal exact, session-pinned
    /// shim path. No mod callback runs under the state lock: all iteration, stream creation
    /// and evaluation happen later, in Java, under the existing sandbox rewrites.
    fn encode_fabric_mod_list<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        answer: &Value,
        list: &FabricExactModList,
    ) -> Result<JObject<'l>, Fail> {
        let entries = match list {
            FabricExactModList::All(entries) => entries,
            FabricExactModList::Contained { capacity: 0, .. } => {
                return match self.upcall(env, Upcall::EmptyList, &[])? {
                    Answer::Object(o) => Ok(o),
                    Answer::Long(_) => Err(Fail::Jni),
                };
            }
            FabricExactModList::Contained { entries, .. } => entries,
        };
        let len = i32::try_from(entries.len())
            .map_err(|_| Fail::Refuse("loader mod list too large".into()))?;
        let array = env.new_object_array(len, "java/lang/Object", JObject::null())?;
        for (index, entry) in (0..len).zip(entries) {
            let item =
                self.encode_value(env, entry.clone(), "Lnet/fabricmc/loader/api/ModContainer;")?;
            env.set_object_array_element(&array, index, &item)?;
            env.delete_local_ref(item)?;
        }
        let array_arg = JValue::Object(&array).as_jni();
        let result = match list {
            FabricExactModList::All(_) => self.upcall(env, Upcall::AllMods, &[array_arg]),
            FabricExactModList::Contained { capacity, .. } => {
                let capacity = i32::try_from(*capacity)
                    .map_err(|_| Fail::Refuse("loader child list too large".into()))?;
                self.upcall(
                    env,
                    Upcall::ContainedMods,
                    &[array_arg, JValue::Int(capacity).as_jni()],
                )
            }
        };
        env.delete_local_ref(array)?;
        let Answer::Object(object) = result? else {
            return Err(Fail::Jni);
        };
        // The unmodifiable view may cross back as its host value. A fresh mutable
        // child list is now wholly Java-owned. Never reuse its initial Rust snapshot
        // after Java code has been able to mutate it.
        if matches!(list, FabricExactModList::All(_)) {
            self.adopt(env, &object, answer.clone())?;
        }
        Ok(object)
    }

    /// `OriginPaths`' answer about mod `id`'s origin list over the presented jar path `path`.
    fn origin_paths<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        which: Upcall,
        id: &str,
        path: &str,
    ) -> Result<JObject<'l>, Fail> {
        let id = env.new_string(id)?;
        let path = env.new_string(path)?;
        let res = self.upcall(
            env,
            which,
            &[JValue::Object(&id).as_jni(), JValue::Object(&path).as_jni()],
        );
        env.delete_local_ref(id)?;
        env.delete_local_ref(path)?;
        match res? {
            Answer::Object(o) => Ok(o),
            Answer::Long(_) => Err(Fail::Jni),
        }
    }

    fn encode_jdk_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        handle: &HostRef,
        value: &Value,
        declared: &str,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let object = match handle.kind() {
            HostKind::Class => {
                let name = env.new_string(handle.key())?;
                let res = self.upcall(
                    env,
                    Upcall::DriverClassFor,
                    &[JValue::Object(&name).as_jni()],
                );
                env.delete_local_ref(name)?;
                match res? {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                }
            }
            HostKind::Path => {
                // Same lexical Path/File carrier as the VFS adapter. Neither constructor opens disk.
                let text = env.new_string(handle.key())?;
                if declared == "java/io/File" {
                    let obj = env.new_object(
                        "java/io/File",
                        "(Ljava/lang/String;)V",
                        &[JValue::Object(&text)],
                    );
                    env.delete_local_ref(text)?;
                    obj?
                } else {
                    let rest = self.empty_string_array(env)?.as_raw();
                    let res = self.upcall(
                        env,
                        Upcall::PathOf,
                        &[JValue::Object(&text).as_jni(), jni::sys::jvalue { l: rest }],
                    );
                    env.delete_local_ref(text)?;
                    match res? {
                        Answer::Object(o) => o,
                        Answer::Long(_) => return Err(Fail::Jni),
                    }
                }
            }
            // `V1ModMetadata.getCustomValues()` is `Collections.unmodifiableMap(HashMap)` in
            // document insertion order, holding the exact session-pinned `CustomValueImpl$*`
            // shim objects; `BuiltinModMetadata.getCustomValues()` is `Collections.emptyMap()`.
            HostKind::FabricExactCustomValues => {
                let answer = match self
                    .backend
                    .host()
                    .fabric_exact_custom_values_entries(handle)
                {
                    Some(None) => self.upcall(env, Upcall::EmptyMap, &[])?,
                    Some(Some(entries)) => {
                        let len = i32::try_from(entries.len()).map_err(|_| {
                            Fail::Refuse("getCustomValues(): too many entries".into())
                        })?;
                        let keys =
                            env.new_object_array(len, "java/lang/String", JObject::null())?;
                        let values =
                            env.new_object_array(len, "java/lang/Object", JObject::null())?;
                        for (i, (k, v)) in (0..len).zip(entries) {
                            let jk = env.new_string(&k)?;
                            let jv = self.encode_value(
                                env,
                                v,
                                "Lnet/fabricmc/loader/api/metadata/CustomValue;",
                            )?;
                            env.set_object_array_element(&keys, i, &jk)?;
                            env.set_object_array_element(&values, i, &jv)?;
                            env.delete_local_ref(jk)?;
                            env.delete_local_ref(jv)?;
                        }
                        let res = self.upcall(
                            env,
                            Upcall::CustomValuesMap,
                            &[
                                JValue::Object(&keys).as_jni(),
                                JValue::Object(&values).as_jni(),
                            ],
                        );
                        env.delete_local_ref(keys)?;
                        env.delete_local_ref(values)?;
                        res?
                    }
                    None => {
                        return Err(Fail::Refuse(format!(
                            "{handle:?}: not a getCustomValues() handle"
                        )));
                    }
                };
                match answer {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                }
            }
            // `CustomValueImpl$ArrayImpl.iterator()` and `ObjectImpl.iterator()` return the real
            // JDK unmodifiable list / LinkedHashMap entrySet iterator over the session-pinned
            // `CustomValueImpl$*` shim objects.
            HostKind::FabricExactCustomIter => {
                let answer = match self.backend.host().fabric_exact_custom_iter_entries(handle) {
                    Some(horizon_native_java::FabricExactCustomIterEntries::Array(items)) => {
                        let len = i32::try_from(items.len()).map_err(|_| {
                            Fail::Refuse("CvArray.iterator(): too many elements".into())
                        })?;
                        let arr = env.new_object_array(len, "java/lang/Object", JObject::null())?;
                        for (i, v) in (0..len).zip(items) {
                            let jv = self.encode_value(
                                env,
                                v,
                                "Lnet/fabricmc/loader/api/metadata/CustomValue;",
                            )?;
                            env.set_object_array_element(&arr, i, &jv)?;
                            env.delete_local_ref(jv)?;
                        }
                        let res = self.upcall(
                            env,
                            Upcall::CustomArrayIter,
                            &[JValue::Object(&arr).as_jni()],
                        );
                        env.delete_local_ref(arr)?;
                        res?
                    }
                    Some(horizon_native_java::FabricExactCustomIterEntries::Object(entries)) => {
                        let len = i32::try_from(entries.len()).map_err(|_| {
                            Fail::Refuse("CvObject.iterator(): too many entries".into())
                        })?;
                        let keys =
                            env.new_object_array(len, "java/lang/String", JObject::null())?;
                        let values =
                            env.new_object_array(len, "java/lang/Object", JObject::null())?;
                        for (i, (k, v)) in (0..len).zip(entries) {
                            let jk = env.new_string(&k)?;
                            let jv = self.encode_value(
                                env,
                                v,
                                "Lnet/fabricmc/loader/api/metadata/CustomValue;",
                            )?;
                            env.set_object_array_element(&keys, i, &jk)?;
                            env.set_object_array_element(&values, i, &jv)?;
                            env.delete_local_ref(jk)?;
                            env.delete_local_ref(jv)?;
                        }
                        let res = self.upcall(
                            env,
                            Upcall::CustomObjectIter,
                            &[
                                JValue::Object(&keys).as_jni(),
                                JValue::Object(&values).as_jni(),
                            ],
                        );
                        env.delete_local_ref(keys)?;
                        env.delete_local_ref(values)?;
                        res?
                    }
                    None => {
                        return Err(Fail::Refuse(format!(
                            "{handle:?}: not a CustomValue iterator handle"
                        )));
                    }
                };
                match answer {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                }
            }
            // `V1ModMetadata.getAuthors()`: the JDK's `Collections.unmodifiableCollection` of an
            // `ArrayList` of the session-pinned person shims, built once per metadata.
            HostKind::FabricExactAuthors => {
                let Some(people) = self.backend.host().fabric_exact_authors(handle) else {
                    return Err(Fail::Refuse(format!(
                        "{handle:?}: not a getAuthors() handle"
                    )));
                };
                let len = i32::try_from(people.len())
                    .map_err(|_| Fail::Refuse("getAuthors(): too many entries".into()))?;
                let array = env.new_object_array(len, "java/lang/Object", JObject::null())?;
                for (i, person) in (0..len).zip(people) {
                    let item = self.encode_value(
                        env,
                        person,
                        "Lnet/fabricmc/loader/api/metadata/Person;",
                    )?;
                    env.set_object_array_element(&array, i, &item)?;
                    env.delete_local_ref(item)?;
                }
                let res = self.upcall(env, Upcall::Authors, &[JValue::Object(&array).as_jni()]);
                env.delete_local_ref(array)?;
                match res? {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                }
            }
            // realpack-r6: `V1ModMetadata.getProvides()` is the JDK's
            // `Collections.unmodifiableCollection` of an `ArrayList` (built once per metadata:
            // the kind is session-pinned), and `BuiltinModMetadata`'s the JDK's own
            // `Collections.emptyList()`, so `getClass()`, `==` and every method are the JDK's.
            // `V1ModMetadata.getLicense()` is the same two JDK objects over the `license` strings.
            HostKind::FabricExactProvides | HostKind::FabricExactLicense => {
                let answer = match horizon_native_java::fabric_exact_provides(handle) {
                    Some(None) => self.upcall(env, Upcall::EmptyList, &[])?,
                    Some(Some(items)) => {
                        let len = i32::try_from(items.len())
                            .map_err(|_| Fail::Refuse("metadata: too many strings".into()))?;
                        let array =
                            env.new_object_array(len, "java/lang/String", JObject::null())?;
                        for (i, item) in (0..len).zip(&items) {
                            let text = env.new_string(item)?;
                            env.set_object_array_element(&array, i, &text)?;
                            env.delete_local_ref(text)?;
                        }
                        let res =
                            self.upcall(env, Upcall::Provides, &[JValue::Object(&array).as_jni()]);
                        env.delete_local_ref(array)?;
                        res?
                    }
                    None => {
                        return Err(Fail::Refuse(format!(
                            "{handle:?}: not a getProvides() or getLicense() handle"
                        )));
                    }
                };
                match answer {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                }
            }
            // realpack-r7/r8: a jar mod's root, or a lookup on it (`fabric_exact.rs`,
            // `FabricExactRoot`): real JDK zip file system paths over the jar Fabric opens,
            // opened read-only inside this JVM by `decaf/rt/sandbox/JarRoots.java`, which keeps
            // one list per mod as `ModContainerImpl.roots` does. The zip file sits on a
            // `JarFiles` path that prints where the presented install keeps the jar.
            HostKind::FabricExactOriginPaths => {
                let Some((id, path)) = horizon_native_java::fabric_exact_origin_paths(handle)
                else {
                    return Err(Fail::Refuse(format!("{handle:?}: not an origin path list")));
                };
                self.origin_paths(env, Upcall::OriginPaths, &id, &path)?
            }
            HostKind::FabricExactRoot => {
                let Some(root) = horizon_native_java::fabric_exact_root(handle) else {
                    return Err(Fail::Refuse(format!("{handle:?}: not a root handle")));
                };
                let mut texts = Vec::new();
                for text in [
                    Some(root.member.as_str()),
                    Some(root.id.as_str()),
                    Some(root.jar.file.as_str()),
                    Some(root.jar.shown.as_str()),
                    root.name.as_deref(),
                    // wave-1220 P2: a built-in container's root kind (`FabricJarKind`).
                    Some(root.jar.kind.as_str()),
                ] {
                    texts.push(match text {
                        Some(text) => JObject::from(env.new_string(text)?),
                        None => JObject::null(),
                    });
                }
                let args: Vec<_> = texts.iter().map(|t| JValue::Object(t).as_jni()).collect();
                let res = self.upcall(env, Upcall::JarRoots, &args);
                for text in texts {
                    env.delete_local_ref(text)?;
                }
                match res? {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                }
            }
            HostKind::Optional => {
                if handle.key().is_empty() {
                    match self.upcall(env, Upcall::OptionalEmpty, &[])? {
                        Answer::Object(o) => o,
                        Answer::Long(_) => return Err(Fail::Jni),
                    }
                } else {
                    let held = optional_present(value)
                        .ok_or_else(|| Fail::Refuse("invalid host Optional payload".into()))?;
                    let item = self.encode_value(env, held, "Ljava/lang/Object;")?;
                    let res =
                        self.upcall(env, Upcall::OptionalOf, &[JValue::Object(&item).as_jni()]);
                    env.delete_local_ref(item)?;
                    match res? {
                        Answer::Object(o) => o,
                        Answer::Long(_) => return Err(Fail::Jni),
                    }
                }
            }
            HostKind::DfuCodec | HostKind::OpaqueCodec => {
                let Some((owner, name)) = hotspot_api::dfu_codec_static_constant(handle) else {
                    return Ok(None);
                };
                if let Some(cached) = self.dfu_static_codecs.get(&(owner.clone(), name.clone())) {
                    return Ok(Some(env.new_local_ref(cached.as_obj())?));
                }
                if owner == "net/minecraft/world/item/crafting/Ingredient" && name == "CODEC" {
                    self.require_initialized("net/minecraft/core/registries/codec/HolderSetCodec")?;
                }
                let j_owner = env.new_string(&owner)?;
                let j_name = env.new_string(&name)?;
                let res = self.upcall(
                    env,
                    Upcall::BuildDfuCodec,
                    &[
                        JValue::Object(&j_owner).as_jni(),
                        JValue::Object(&j_name).as_jni(),
                    ],
                );
                env.delete_local_ref(j_owner)?;
                env.delete_local_ref(j_name)?;
                let obj = match res? {
                    Answer::Object(o) => o,
                    Answer::Long(_) => return Err(Fail::Jni),
                };
                if !obj.is_null() {
                    let global = env.new_global_ref(&obj)?;
                    self.dfu_static_codecs.insert((owner, name), global);
                }
                obj
            }
            HostKind::JarObject
                if handle
                    .key()
                    .starts_with("org/apache/commons/lang3/tuple/ImmutablePair#") =>
            {
                let Some((left, right)) = self.backend.commons_immutable_pair_parts(handle.key())
                else {
                    return Ok(None);
                };
                let pair_cls = match env.find_class("org/apache/commons/lang3/tuple/ImmutablePair")
                {
                    Ok(cls) => cls,
                    Err(_) => {
                        let _ = env.exception_clear();
                        return Ok(None);
                    }
                };
                if handle.key() == "org/apache/commons/lang3/tuple/ImmutablePair#nullPair" {
                    let obj = env
                        .call_static_method(
                            &pair_cls,
                            "nullPair",
                            "()Lorg/apache/commons/lang3/tuple/ImmutablePair;",
                            &[],
                        )?
                        .l()?;
                    env.delete_local_ref(pair_cls)?;
                    obj
                } else {
                    let left_obj = self.encode_value(env, left, "Ljava/lang/Object;")?;
                    let right_obj = self.encode_value(env, right, "Ljava/lang/Object;")?;
                    let obj = env.new_object(
                        &pair_cls,
                        "(Ljava/lang/Object;Ljava/lang/Object;)V",
                        &[JValue::Object(&left_obj), JValue::Object(&right_obj)],
                    )?;
                    env.delete_local_ref(left_obj)?;
                    env.delete_local_ref(right_obj)?;
                    env.delete_local_ref(pair_cls)?;
                    obj
                }
            }
            _ => return Ok(None),
        };
        Ok((!object.is_null()).then_some(object))
    }

    /// A host-owned array (`Host::host_array_values`) as a new Java array of the declared
    /// type, element by element. Anything else declared as an array is a refusal.
    fn host_array<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let Some((_, elements)) = self.backend.host().host_array_values(value) else {
            return Err(Fail::Refuse(format!(
                "{value:?} as {ty}: not an array the host holds"
            )));
        };
        let element = &ty[1..];
        if !element.starts_with('L') && !element.starts_with('[') {
            return Err(Fail::Refuse(format!("host array as {ty}")));
        }
        let class = element
            .strip_prefix('L')
            .and_then(|e| e.strip_suffix(';'))
            .unwrap_or(element);
        let arr = env.new_object_array(elements.len() as i32, class, JObject::null())?;
        for (i, v) in elements.into_iter().enumerate() {
            let o = self.encode_value(env, v, element)?;
            env.set_object_array_element(&arr, i as i32, &o)?;
            env.delete_local_ref(o)?;
        }
        Ok(arr.into())
    }

    fn args(
        &mut self,
        env: &mut JNIEnv,
        args: &JObjectArray,
        params: &[String],
        captures: Option<&StreamCaptures<'_>>,
    ) -> Result<Vec<Value>, Fail> {
        let mut out = Vec::with_capacity(params.len());
        for (i, ty) in params.iter().enumerate() {
            let o = env.get_object_array_element(args, i as i32)?;
            out.push(self.decode_value(env, &o, ty)?);
            if let Some(captures) = captures {
                captures.argument(env, i, &o)?;
            }
            env.delete_local_ref(o)?;
        }
        Ok(out)
    }

    // Registry.register retains the precise Identifier passed to the builder.
    // Its first crossing may have been before any static root existed.
    fn retain_rule_id(&mut self, env: &mut JNIEnv, id: i64, answer: &Value) -> Result<(), Fail> {
        if id != 0
            && matches!(answer, Value::Host(h) if self.backend.host().verified_rule_handle(h))
            && let Some(Value::Host(identifier)) = self.handles.get(id)
            && matches!(
                identifier.kind(),
                HostKind::Identifier | HostKind::FabricStaticIdentifier
            )
            && self.backend.host().is_strongly_reachable_handle(identifier)
        {
            let object = self.object_for(env, id)?;
            if !object.is_null() {
                self.pin_for_session(env, id, &object)?;
                env.delete_local_ref(object)?;
            }
        }
        Ok(())
    }

    /// A boxed shim call up to its answer, with the declared result type.
    /// The caller encodes the answer; see [`native_object`].
    fn boxed_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        id: i32,
        kind: Option<RouteKind>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Produced<'l>, Fail> {
        let answer = self.boxed_route_answer(env, id, kind, recv, args);
        // A failed call keeps its own failure: the count is made either way.
        let answer = match self.settle_default_writes() {
            Err(fail) if answer.is_ok() => Err(fail),
            _ => answer,
        };
        if std::mem::take(&mut self.backend.brush_register_open) {
            // Its item may be the brush.
            self.backend.brush_behavior_exposed = true;
        }
        if std::mem::take(&mut self.backend.valid_block_add_open) {
            // Its receiver may be BEEHIVE, and no addition to that one is kept.
            self.backend.valid_blocks_unseen = true;
        }
        if std::mem::take(&mut self.backend.poi_register_open)
            && !matches!(answer, Ok(Produced::PoiType(_)))
        {
            // Counted or refused, where the game writes its map.
            self.backend.poi_map_exposed = true;
        }
        if let Err(fail) = &answer
            && let Some(route) = self.routes.get(id).cloned()
            && refused_key_create(&route.member, fail)
        {
            // An operand may have been refused before the dispatch, which notes its own.
            let args = args.filter(|args| !args.is_null());
            let decoded = if let Some(args) = args
                && !env.exception_check().unwrap_or(true)
            {
                let decoded = self.args(env, args, &route.params, None).ok();
                block_entities::clear_pending_exception(env);
                decoded
            } else {
                None
            };
            self.backend
                .host()
                .note_refused_key_create(&route.member, decoded.as_deref());
        }
        answer
    }

    fn boxed_route_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        id: i32,
        kind: Option<RouteKind>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Produced<'l>, Fail> {
        // Binds models, checks the route's kind and notes it (w1220 P5 re-check, R-P1-2).
        let route = self.enter_boxed_route(id, kind)?;
        if self.backend.brush_register_open && self.registers_other_item(env, args)? {
            self.backend.brush_register_open = false;
        }
        if route.member.owner == STRING_REPRESENTABLE
            && route.member.name == "fromEnum"
            && (!recv.is_null()
                || args
                    .filter(|array| !array.is_null())
                    .map_or(Ok(0), |array| env.get_array_length(array))?
                    != 1)
        {
            return Err(Fail::Refuse("invalid enum factory invocation".into()));
        }
        if route.member.owner == FILE_TO_ID {
            self.check_converter_route(id)?;
            let n = args
                .filter(|a| !a.is_null())
                .map_or(Ok(0), |a| env.get_array_length(a))?;
            if n as usize != route.params.len()
                || (route.kind == RouteKind::Static && !recv.is_null())
            {
                return Err(Fail::Refuse("invalid file converter invocation".into()));
            }
            if file_to_id::constructor(route.kind, &route.member) {
                return self.construct_converter(env, &route, recv, args);
            }
        }
        if route.member.owner == BLOCK_ITEM_ID {
            let n = args
                .filter(|a| !a.is_null())
                .map_or(Ok(0), |a| env.get_array_length(a))?;
            if n as usize != route.params.len()
                || (route.kind == RouteKind::Static && !recv.is_null())
            {
                return Err(Fail::Refuse("invalid BlockItemId invocation".into()));
            }
        }
        if block_entities::constructor(&route)
            && self.registry_initialization == Some(true)
            && self.supports_transfer_api()
        {
            // Resolve before charging the constructor or allocating its holder.
            self.require_initialized("net/minecraft/core/Holder$Reference")?;
        }
        if chat_values::is_chat_route(&route, &self.facts) {
            self.check_boxed_chat(env, id, &route, recv, args)?;
        }
        // Match scalar validation before dropping a static receiver or decoding
        // only a prefix of the boxed arguments.
        if route.simple_registry_insertion() {
            let arity = args
                .filter(|a| !a.is_null())
                .map_or(Ok(0), |a| env.get_array_length(a))?;
            if !recv.is_null() || arity as usize != route.params.len() {
                return Err(Fail::Refuse("invalid static registry insertion".into()));
            }
        }
        if route.simple_registry_factory()
            && (!recv.is_null() || args.is_none_or(|array| array.is_null()))
        {
            return Err(Fail::Refuse(
                "invalid simple registry factory operands".into(),
            ));
        }
        if route.simple_registry_factory()
            && let Some(array) = args
            && env.get_array_length(array)? != 2
        {
            return Err(Fail::Refuse(
                "simple registry factory expects two arguments".into(),
            ));
        }
        if route.kind == RouteKind::Static && route.command_permission_factory() {
            if !recv.is_null() {
                return Err(Fail::Refuse("static route has a receiver".into()));
            }
            let message = "command permission factory expects one argument";
            let args = args
                .filter(|a| !a.is_null())
                .ok_or_else(|| Fail::Refuse(message.into()))?;
            if env.get_array_length(args)? != 1 {
                return Err(Fail::Refuse(message.into()));
            }
        }
        if let Some(call) = self.attachment_call(id, &route)
            && let Some(answer) = call.boxed(self, env, &route, recv, args)?
        {
            return Ok(answer);
        }
        if route.food_declaration {
            let arity = match args {
                Some(a) if !a.is_null() => env.get_array_length(a)? as usize,
                _ => 0,
            };
            if arity != route.params.len() || (route.kind == RouteKind::Static && !recv.is_null()) {
                return Err(Fail::Refuse("invalid food declaration operands".into()));
            }
        }
        if let Some(answer) = self.block_enum_answer(env, &route, recv, args)? {
            return Ok(Produced::GlobalObject(answer));
        }
        let receiver = match route.kind {
            RouteKind::Virtual | RouteKind::InstanceField => {
                if recv.is_null() {
                    return Err(null_receiver());
                }
                Some(if route.is_constructor {
                    self.decode_constructor_receiver(env, recv)?
                } else {
                    self.decode_value(env, recv, "Ljava/lang/Object;")?
                })
            }
            _ => None,
        };
        if let Some(answer) = self.live_translation(env, &route, receiver.as_ref())? {
            return Ok(answer);
        }
        if self.root_walk == root_stream::Walk::Issued
            && root_stream::delegating(&route)
            && let Some(answer) = self.root_forward(env, &route, recv, args)?
        {
            return Ok(answer);
        }
        if self.root_walk == root_stream::Walk::Issued && root_stream::provider(&route) {
            let args = args.filter(|a| !a.is_null());
            let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
            if arity != route.params.len() {
                return Err(Fail::Refuse("wrong registry provider arity".into()));
            }
            let arg = if let Some(a) = args.filter(|_| arity > 0) {
                env.get_object_array_element(a, 0)?
            } else {
                JObject::null()
            };
            if let Some(answer) = self.root_lookup(env, &route, recv, arg)? {
                return Ok(answer);
            }
        }
        if self.root_walk != root_stream::Walk::Unknown && root_stream::candidate(&route) {
            let arity = args
                .filter(|a| !a.is_null())
                .map_or(Ok(0), |a| env.get_array_length(a))? as usize;
            let first = if route.simple_registry_insertion() && arity > 0 {
                let arg = env.get_object_array_element(args.unwrap(), 0)?;
                Some(self.decode_value(env, &arg, "Ljava/lang/Object;")?)
            } else {
                None
            };
            if let Some(stream) =
                self.root_route(env, &route, receiver.as_ref().or(first.as_ref()), arity)?
            {
                return Ok(stream);
            }
        }
        if let Some(answer) = self.equipment_answer(env, &route, receiver.as_ref(), recv, args)? {
            return Ok(answer);
        }
        if let Some(answer) =
            self.holder_reference_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.registration_lookup_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if registry_views::candidate(&route) {
            let arity = args
                .filter(|a| !a.is_null())
                .map_or(Ok(0), |a| env.get_array_length(a))? as usize;
            let argument = match (arity, route.params.as_slice()) {
                (1, [ty]) => {
                    let argument = env.get_object_array_element(args.unwrap(), 0)?;
                    Some(self.decode_value(env, &argument, ty)?)
                }
                _ => None,
            };
            if arity == route.params.len()
                && let Some(answer) =
                    self.registry_view(env, &route, receiver.as_ref(), argument.as_ref())?
            {
                return Ok(answer);
            }
        }
        if empty_stack::candidate(&route)
            && let Some(answer) = self.empty_stack_field(env, &route)?
        {
            return Ok(answer);
        }
        if particles::candidate(&route) {
            let args = args.filter(|a| !a.is_null());
            let arity = args.map_or(Ok(0), |a| env.get_array_length(a))?;
            let mut values = Vec::with_capacity(route.params.len());
            for (index, ty) in (0..arity).zip(&route.params) {
                let argument = env.get_object_array_element(args.unwrap(), index)?;
                values.push(self.decode_value(env, &argument, ty)?);
                env.delete_local_ref(argument)?;
            }
            if arity as usize == route.params.len()
                && let Some(answer) = self.fabric_particle(&route, &values)
            {
                return Ok(answer);
            }
        }
        if let Some(answer) = self.poi_type_answer(env, &route, receiver.as_ref(), recv, args)? {
            return Ok(answer);
        }
        if let Some(answer) = self.saved_data_answer(env, &route, receiver.as_ref(), recv, args)? {
            return Ok(answer);
        }
        if let Some(answer) =
            self.saved_data_type_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.player_identity_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) = self.item_value_answer(env, &route, receiver.as_ref(), recv, args)? {
            return Ok(answer);
        }
        if let Some(answer) =
            self.attribute_builder_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.state_predicate_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.entity_type_test_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) = self.entity_data_answer(env, &route, receiver.as_ref(), recv, args)? {
            return Ok(answer);
        }
        if let Some(answer) = self.voxel_shape_answer(env, &route, receiver.as_ref(), args)? {
            return Ok(answer);
        }
        if let Some(answer) = self.placement_answer(env, &route, receiver.as_ref(), args)? {
            return Ok(answer);
        }
        if let Some(answer) = self.vec3_answer(env, &route, receiver.as_ref(), args)? {
            return Ok(answer);
        }
        if let Some(answer) = self.own_custom_data_answer(env, &route, recv, args)? {
            return Ok(answer);
        }
        if let Some(answer) =
            self.block_item_state_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.wood_builder_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.block_record_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.vanilla_static_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) = self.schema_flag_answer(&route) {
            return Ok(answer);
        }
        if route.member.owner == COLOR_COLLECTION
            && self.supports_transfer_api()
            && let Some(answer) = self.color_answer(env, &route, receiver.as_ref(), recv, args)?
        {
            return Ok(answer);
        }
        if let Some(answer) = self.transfer_answer(env, &route, receiver.as_ref(), recv, args)? {
            return Ok(answer);
        }
        if weighted_method(&route) {
            let args = args.filter(|a| !a.is_null());
            let n = match args {
                Some(args) => env.get_array_length(args)? as usize,
                None => 0,
            };
            if n != route.params.len() {
                return Err(Fail::Refuse("invalid weighted list arity".into()));
            }
            let arg = match args {
                Some(args) if n == 1 => Some(env.get_object_array_element(args, 0)?),
                _ => None,
            };
            if let Some(result) = self.counted_weighted(env, id, &route, recv, arg)? {
                return Ok(result);
            }
        }
        if route.dfu_static_codec {
            let key = (route.member.owner.clone(), route.member.name.clone());
            if let Some(cached) = self.dfu_static_codecs.get(&key) {
                return Ok(Produced::GlobalObject(env.new_local_ref(cached.as_obj())?));
            }
            if self.is_dfu_codec_available(env, &key.0, &key.1)? {
                return Ok(Produced::DfuStaticCodec {
                    owner: key.0,
                    name: key.1,
                });
            }
        }
        if let Some(dfu_call) = route.dfu_codec_call
            && self.dfu_receiver_matches(dfu_call, receiver.as_ref())
            && self.is_dfu_factory_available(env, dfu_call.factory_name())?
        {
            let mut op =
                self.prepare_dfu_call_boxed(env, dfu_call, &route, receiver.as_ref(), recv, args)?;
            if op.compressed_inputs(self, env, !recv.is_null(), &route)?
                && op.supports_inputs(env)?
            {
                return Ok(Produced::DfuCodecCall(op));
            }
        }
        if route.configure_spec {
            if let Some(call) = receiver.as_ref().and_then(placeholder_call) {
                return Err(Fail::Placeholder(call));
            }
            let args = args.ok_or_else(|| Fail::Refuse("missing configure consumer".into()))?;
            if env.get_array_length(args)? != 1 {
                return Err(Fail::Refuse("configure expects one consumer".into()));
            }
            let consumer = env.get_object_array_element(args, 0)?;
            let builder = env.new_local_ref(recv)?;
            return Ok(Produced::ConfigureSpec(ConfigureSpec::new(
                builder, consumer,
            )));
        }
        if let Some(builder) = route.brigadier_builder {
            // Vanilla's `Commands.literal`/`argument` are one call to Brigadier's own factory;
            // the mod's objects go to it as they are (`Bridge.arg` is the identity).
            let args = args.ok_or_else(|| Fail::Refuse("missing Brigadier operands".into()))?;
            if env.get_array_length(args)? != builder.arity() {
                return Err(Fail::Refuse(format!(
                    "{builder:?} expects {} arguments",
                    builder.arity()
                )));
            }
            let mut operands = Vec::with_capacity(builder.arity() as usize);
            for index in 0..builder.arity() {
                operands.push(env.get_object_array_element(args, index)?);
            }
            return Ok(Produced::Brigadier(BrigadierBuild { builder, operands }));
        }
        if route.shape_union {
            let args = args.ok_or_else(|| Fail::Refuse("missing shape operands".into()))?;
            if env.get_array_length(args)? != 2 {
                return Err(Fail::Refuse("shape union expects two arguments".into()));
            }
            let first = env.get_object_array_element(args, 0)?;
            let first = self.decode_value(env, &first, &route.params[0])?;
            let rest = env.get_object_array_element(args, 1)?;
            let answer = self.shape_union(env, &route, &first, rest)?;
            return Ok(Produced::Value(answer, Arc::clone(&route.result)));
        }
        let raw_arguments = args;
        // The trusted loader proved adjacent literals in the original bytecode.
        // No proof travels through a named call, forged route, scalar ABI or
        // another Object[] whose boxed primitive values merely compare equal.
        let literal_rule = if route.kind == RouteKind::Static
            && recv.is_null()
            && matches!(
                (route.member.owner.as_str(), route.member.name.as_str()),
                (FABRIC_RULE_BUILDER, "forBoolean")
                    | (
                        "net/minecraft/world/level/gamerules/GameRules",
                        "registerInteger"
                    )
            )
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && let Some(a) = args.filter(|a| !a.is_null())
            && env.get_array_length(a)? as usize == route.params.len()
        {
            env.call_static_method(
                "decaf/rt/Carriers",
                "literalRuleOperands",
                "([Ljava/lang/Object;)Z",
                &[JValue::Object(a)],
            )?
            .z()?
        } else {
            false
        };
        let captures = self.stream_captures(env, id, &route)?;
        if let Some(captures) = &captures {
            captures.receiver(env, recv)?;
        }
        let boxed = args;
        let mut args = match args {
            Some(args) => self.args(env, args, &route.params, captures.as_ref())?,
            None => Vec::new(),
        };
        if recv.is_null()
            && let Some(captures) = &captures
        {
            captures.components(self, env, &mut args)?;
        }
        if route.imc_read
            && let Some(read) = self.imc_read(env, &route, &args)?
        {
            return Ok(Produced::Imc(read));
        }
        if route.member.owner == BLOCK_ITEM_ID
            && args.is_empty()
            && let Some(value) = &receiver
            && let Some(id) = self.handles.id(value)
            && let Some(hash) = self.block_items.hash(env, &route, id)?
        {
            self.backend.host_calls += 1;
            return Ok(Produced::Value(Value::Int(hash), Arc::clone(&route.result)));
        }
        if let Some(hash) = self.carrier_identity_hash(env, &route, receiver.as_ref(), recv)? {
            return Ok(Produced::Value(Value::Int(hash), Arc::clone(&route.result)));
        }
        if let Some(hash) = self.state_identity_hash(env, &route, receiver.as_ref(), recv, &args)? {
            return Ok(Produced::Value(Value::Int(hash), Arc::clone(&route.result)));
        }
        if let Some(same) =
            self.state_identity_equals(env, &route, receiver.as_ref(), recv, boxed, &args)?
        {
            return Ok(Produced::Value(
                Value::Int(same.into()),
                Arc::clone(&route.result),
            ));
        }
        if route.member.owner == FILE_TO_ID && route.member.name == "json" {
            match args.as_slice() {
                [Value::Ref(Some(_))] => {}
                [Value::Ref(None)] => {
                    return Err(Fail::Refuse("missing file converter prefix".into()));
                }
                [arg] => {
                    if let Some(call) = placeholder_call(arg) {
                        return Err(Fail::Placeholder(call));
                    }
                    return Err(Fail::Refuse("wrong file converter prefix".into()));
                }
                _ => {
                    return Err(Fail::Refuse("wrong file converter prefix".into()));
                }
            }
        }
        if self.enum_factory(id, &route)
            && recv.is_null()
            && matches!(args.as_slice(), [Value::Host(h)] if h.kind() == HostKind::Callback)
        {
            let operands = boxed.ok_or_else(|| Fail::Refuse("missing enum supplier".into()))?;
            let supplier = env.get_object_array_element(operands, 0)?;
            return Ok(Produced::FromEnum(
                self.enum_carrier()?,
                Arc::clone(&route.result),
                supplier,
            ));
        }
        if let (Some(builder), [input]) = (receiver.as_ref(), args.as_mut_slice())
            && let Some(codec) = self.captured_component_codec(env, &route, builder, input)?
        {
            *input = codec;
        }
        if let Some(read) = self.enum_property(env, &route, recv, raw_arguments, &args)? {
            return Ok(Produced::EnumProperty(read));
        }
        if let Some(answer) = self.created_property(env, &route, recv, raw_arguments, &args)? {
            return Ok(Produced::Value(answer, Arc::clone(&route.result)));
        }
        if let Some(states) =
            self.possible_states_call(env, &route, receiver.as_ref(), recv, &args)?
        {
            return Ok(states);
        }
        if recv.is_null()
            && let Some(states) = self.poi_block_states(&route, &args)
        {
            return Ok(states);
        }
        if recv.is_null()
            && let Some(answer) = self.poi_register(env, &route, raw_arguments, &args)?
        {
            return Ok(answer);
        }
        if recv.is_null()
            && let Some(answer) = self.poi_state_read(env, &route, raw_arguments, &args)?
        {
            return Ok(answer);
        }
        if let Some(answer) =
            self.block_answer(env, &route, receiver.as_ref(), raw_arguments, &args)?
        {
            let (answer, ty) = answer;
            return Ok(Produced::Value(answer, ty));
        }
        let constructor = if route.is_constructor
            && hotspot_api::blocks::declaration_constructor(&route.member, &args)
            && let Some(value) = receiver.as_ref().filter(|v| java_allocated(v))
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && self.is_instance_of(env, recv, "net/minecraft/world/level/block/Block")?
        {
            Door::Host.refuse_placeholder_arguments(&args)?;
            let hooks = self.constructor_hooks(env, recv, value, &route.member)?;
            if hooks.graph {
                // Counted above. A plain Block's settings do not need the graph.
                self.backend.model_context().retain_plain_block(
                    &hooks,
                    &route.member,
                    value,
                    &args,
                );
                return Ok(Produced::Value(Value::Void, Arc::clone(&route.result)));
            }
            Some((value, hooks))
        } else {
            None
        };
        if let Some(array) = boxed
            && registration_effects::registration_route(&route)
        {
            self.refuse_string_value(env, &route, receiver.as_ref(), &args, |env, index| {
                Ok(env.get_object_array_element(array, index as i32)?)
            })?;
        }
        let arrays = self.boxed_arrays(env, &route, &args)?;
        // w1220 P5: which arguments the JVM proves are no `BlockItem`, for this call only.
        self.prove_registered_items(env, &route, raw_arguments, &args)?;
        // Last before the dispatch, so nothing can leave with the proof still set.
        self.prove_block_numbers(env, &route, receiver.as_ref(), raw_arguments)?;
        if let Err(error) = self.offer_tool_material(env, &route, receiver.as_ref(), raw_arguments)
        {
            self.backend.host().clear_block_number_proof();
            return Err(error);
        }
        if let Err(error) =
            self.offer_item_attributes(env, &route, receiver.as_ref(), raw_arguments, &args)
        {
            self.backend.host().clear_non_block_items();
            self.backend.host().clear_block_number_proof();
            self.backend.host().clear_tool_material();
            self.backend.host().clear_item_attributes();
            return Err(error);
        }
        // Either answer, `Err` included, reaches the clear below before `?` leaves.
        let answer: Result<Value, Fail> = 'answer: {
            if route.simple_registry_factory() {
                match self.register_simple(env, &args) {
                    Ok(Some(value)) => break 'answer Ok(value),
                    Ok(None) => {}
                    Err(error) => break 'answer Err(error),
                }
            }
            if arrays.is_empty() && self.command_source_call(&route, receiver.as_ref(), &args) {
                break 'answer Ok(Value::Void);
            }
            if arrays.is_empty() {
                match self.block_item_put(env, &route, receiver.as_ref(), recv, &args) {
                    Ok(true) => break 'answer Ok(Value::Void),
                    Ok(false) => {}
                    Err(error) => break 'answer Err(error),
                }
            }
            self.backend
                .dispatch_checked(&route, receiver.as_ref(), &args, &arrays, literal_rule)
        };
        self.backend.host().clear_non_block_items();
        self.backend.host().clear_block_number_proof();
        self.backend.host().clear_tool_material();
        self.backend.host().clear_item_attributes();
        self.backend.account_registration_effects(&route);
        let answer = answer?;
        self.translation_made(env, &route, raw_arguments, &answer)?;
        // Counted above, and still counted: only what the call returns is known.
        if self.place_settings_returns_receiver(&route, receiver.as_ref(), &args, &answer) {
            return Ok(Produced::GlobalObject(env.new_local_ref(recv)?));
        }
        if block_entities::constructor(&route)
            && let Some(product) = &receiver
            && let Some(array) = boxed
            && env.get_array_length(array)? == 2
        {
            let factory = env.get_object_array_element(array, 0)?;
            let blocks = env.get_object_array_element(array, 1)?;
            self.block_entity_fields(env, product, recv, &factory, &blocks)?;
        }
        if route.simple_registry_insertion()
            && let [registry, key, object] = args.as_slice()
            && self.backend.host().is_simple_registry(registry)
        {
            let ids = [registry, key, object].map(|v| self.handles.id(v).unwrap_or(0));
            self.pin_simple_entry(env, &ids, &answer)?;
        }
        if registration_effects::registration_route(&route)
            && let Some(registration) =
                self.retain_registration(env, &route, receiver.as_ref(), &args, None, &answer)?
        {
            return Ok(Produced::Registration(registration, answer));
        }
        if route.member.name == "buildAndRegister"
            && let [arg] = args.as_slice()
        {
            self.retain_rule_id(env, self.handles.id(arg).unwrap_or(0), &answer)?;
        }
        if let Some((value, hooks)) = constructor {
            self.capture_block_definition(env, (&route, hooks), value, recv, &args, raw_arguments)?;
        }
        if route.member.name == "next"
            && route.member.descriptor == "()Ljava/lang/Object;"
            && self.backend.host().closed_level(&answer)
            && let Some(index) = receiver
                .as_ref()
                .and_then(|cursor| self.backend.host().returned_level_index(cursor, &answer))
        {
            return Ok(Produced::GlobalObject(
                self.retained_level(env, recv, index)?,
            ));
        }
        let answer = self.count_unshimmed_loader(&route, answer)?;
        let leaf = self.stream_leaf(id, &answer);
        let answer = self.downgrade_unshimmed_answer(env, &route, answer)?;
        if let Some(leaf) = leaf
            && placeholder_call(&answer).is_some()
        {
            return Ok(Produced::StreamLeaf(
                answer,
                Arc::clone(&route.result),
                leaf,
                id,
            ));
        }
        if let Some(keys) =
            self.counted_registry_keys(env, &route, receiver.as_ref(), recv, &answer)?
        {
            return Ok(Produced::GlobalObject(keys));
        }
        // Only a constructor and a route whose model keeps an argument need the
        // operands' handle IDs. Finding them is a reverse-index lookup per
        // operand, which every other call would pay for nothing.
        let constructor = route.is_constructor;
        if constructor || route.keeps != Keeps::None {
            let receiver = receiver
                .as_ref()
                .and_then(|v| self.handles.id(v))
                .unwrap_or(0);
            self.install_constructor(&route, receiver, &answer)?;
            if route.keeps != Keeps::None {
                let ids: Vec<i64> = args
                    .iter()
                    .map(|v| self.handles.id(v).unwrap_or(0))
                    .collect();
                self.keep_model_arguments(env, &route, receiver, &ids, &answer)?;
            }
        }
        // Stored fields keep identity per receiver. Exact loader list results additionally
        // check receiver provenance. Only those routes need the reverse-index lookup.
        let stored = match (
            &receiver,
            route.stored_string
                || matches!(&answer, Value::Host(h) if h.kind() == HostKind::Uuid)
                || route.stored_double
                || matches!(
                    route.member.name.as_str(),
                    "getAllMods" | "getContainedMods"
                ),
        ) {
            (_, false) => None,
            (None, true) => Some(0),
            (Some(value), true) => self.handles.id(value),
        };
        if let Some(captures) = captures
            && captures.accepts(&answer)
        {
            return Ok(Produced::StreamCodec(
                answer,
                Arc::clone(&route.result),
                captures,
            ));
        }
        if matches!(
            route.member.name.as_str(),
            "uniformFields" | "commonFields" | "settingsCodec" | "trunkPlacerParts"
        ) && recv.is_null()
            && let Some(original) = boxed.filter(|args| !args.is_null())
            && env.get_array_length(original)? == 1
            && let [instance] = args.as_slice()
            && let Some(input) = self.handles.id(instance)
            && let Some(result) = self.counted_record_fields(env, &route, input, &answer)?
        {
            return Ok(result);
        }
        if route.member.name == "createIndexLookup"
            && recv.is_null()
            && let [list] = args.as_slice()
            && let Some(source) = self.handles.id(list)
            && self.deferred_lookup_source(env, id, &route, &answer, source)?
        {
            return Ok(Produced::CountedEnumLookup(answer, self.session_id));
        }
        // 26.3 LevelResource.<clinit> passes ldc "." to the constructor.
        // Only ROOT's id is this literal, never intern a user-created id.
        if route.member.owner == LEVEL_RESOURCE
            && route.member.name == "id"
            && route.member.descriptor == "()Ljava/lang/String;"
            && matches!(&receiver, Some(Value::Host(h)) if server_objects::is_root(h))
            && matches!(&answer, Value::Ref(Some(id)) if id == ".")
        {
            return Ok(Produced::Interned(".".into()));
        }
        if route.member.owner == FILE_TO_ID {
            if file_to_id::factory(&route, &answer) {
                let array =
                    boxed.ok_or_else(|| Fail::Refuse("missing file converter arguments".into()))?;
                let prefix = env.get_object_array_element(array, 0)?;
                return Ok(Produced::JsonConverter(answer, prefix, self.session_id));
            }
            if let Some(result) = self.converter_read(env, &route, receiver.as_ref(), &answer)? {
                return Ok(result);
            }
        }
        if let Some(listener) =
            self.mod_event_listener(env, &route, receiver.as_ref(), recv, boxed, &answer)?
        {
            return Ok(listener);
        }
        if let Some(original) = boxed
            && let [_, fallback] = args.as_slice()
            && empty_stack::answered_boxed_fallback(&route, receiver.as_ref(), fallback, &answer)
        {
            return Ok(Produced::GlobalObject(
                env.get_object_array_element(original, 1)?,
            ));
        }
        // Check the actual receiver even when it has no stored-field identity.
        if route.member.name == "toString"
            && let Some(Value::Host(origin)) = &receiver
            && let Some((id, path)) = horizon_native_java::fabric_exact_path_origin(origin)
        {
            return Ok(Produced::OriginText(
                answer,
                Arc::clone(&route.result),
                id,
                path,
            ));
        }
        Ok(produced(self, &route, id, stored, answer))
    }

    /// `InterModComms.getMessages(key[, predicate])`. The queue is the host's
    /// and the call counts as a host call. With a predicate the read is handed
    /// back unfinished: the predicate is the mod's own Java code and may call
    /// into the bridge, so it runs once the state is released.
    fn imc_read<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        args: &[Value],
    ) -> Result<Option<ImcRead<'l>>, Fail> {
        // #705: the queue is a modelled host owner, which refuses a placeholder argument
        // before it runs (`check_host`), as the interpreter does.
        if let Some(call) = args.iter().find_map(placeholder_call) {
            return Err(Fail::Placeholder(call));
        }
        let Some(Value::Ref(Some(receiver))) = args.first() else {
            return Ok(None);
        };
        if args.get(1) == Some(&Value::Ref(None)) {
            // Decaf counts the null predicate and leaves the queue in place.
            // The mod then gets an empty stream, not the counted `null`.
            let arrays = self.boxed_arrays(env, route, args)?;
            self.backend.dispatch(route, None, args, &arrays)?;
            let empty = env
                .call_static_method(
                    "java/util/stream/Stream",
                    "empty",
                    "()Ljava/util/stream/Stream;",
                    &[],
                )?
                .l()?;
            return Ok(Some(ImcRead::empty(empty)));
        }
        self.backend.host_calls += 1;
        let predicate = match args.get(1) {
            None | Some(Value::Ref(None)) => None,
            Some(value) => {
                let id = self
                    .handles
                    .id(value)
                    .ok_or_else(|| Fail::Refuse("IMC predicate has no JVM object".into()))?;
                let object = self.object_for(env, id)?;
                if object.is_null() {
                    return Err(Fail::Refuse("collected IMC predicate".into()));
                }
                Some(object)
            }
        };
        let (bus, _) = self
            .backend
            .host()
            .neoforge_imc()
            .ok_or_else(|| Fail::Refuse("the host has no IMC queue".into()))?;
        Ok(Some(ImcRead {
            bus: bus.clone(),
            receiver: receiver.clone(),
            predicate,
            empty: None,
        }))
    }

    fn shape_union(
        &mut self,
        env: &mut JNIEnv<'_>,
        route: &Route,
        first: &Value,
        array: JObject<'_>,
    ) -> Result<Value, Fail> {
        self.shape_union_gate(&route.member)?;
        if array.is_null() {
            return Err(null_receiver());
        }
        if !env.is_instance_of(&array, &route.params[1])? {
            return Err(Fail::Refuse(
                "shape union varargs have the wrong array type".into(),
            ));
        }
        let array = JObjectArray::from(array);
        let element = &route.params[1][1..];
        let length = env.get_array_length(&array)?;
        let mut rest = Vec::new();
        rest.try_reserve_exact(length as usize)
            .map_err(|_| Fail::Refuse("cannot import shape array".into()))?;
        for index in 0..length {
            let entry = env.get_object_array_element(&array, index)?;
            rest.push(self.decode_value(env, &entry, element)?);
            env.delete_local_ref(entry)?;
        }
        // #705: `Shapes` is a modelled owner, which refuses a placeholder operand before
        // it runs (`check_host`), as the interpreter does.
        if let Some(call) = std::iter::once(first)
            .chain(&rest)
            .find_map(placeholder_call)
        {
            return Err(Fail::Placeholder(call));
        }
        let before = self.backend.host().unknown_host_call_count();
        self.backend.host_calls += 1;
        let answer = self
            .backend
            .host()
            .voxel_shape_or_array(&route.member, first, &rest)
            .map_err(native_fail)?;
        if self.backend.host().unknown_host_call_count() != before {
            return Err(Fail::Counted);
        }
        self.shape_union_handout(&route.member, answer)
    }
}

/// Java's request, through `Bridge.describe`, to mint a value for an object.
const MINT_REQUEST: i64 = -16;

/// A static method the bridge calls from native code. Each belongs to the
/// runtime's own classes or the JDK's, which are never unloaded while a session
/// runs, so its class and method ID are found once.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Upcall {
    Describe,
    Metadata,
    Object,
    Adopt,
    MarkLinked,
    IntegerValueOf,
    LongValueOf,
    DoubleValueOf,
    BooleanValueOf,
    CharacterValueOf,
    ShortValueOf,
    ByteValueOf,
    FloatValueOf,
    Placeholder,
    PlaceholdersKey,
    DriverClassFor,
    PathOf,
    OptionalEmpty,
    OptionalOf,
    MakeCarrier,
    EmptyMap,
    EmptyList,
    Provides,
    Authors,
    JavaVmName,
    AllMods,
    ContainedMods,
    CustomValuesMap,
    CustomArrayIter,
    CustomObjectIter,
    BuildDfuCodec,
    JarRoots,
    OriginPaths,
    OriginPathsIntact,
}

impl Upcall {
    /// The class, the method and its descriptor.
    const fn member(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Describe => ("decaf/rt/Bridge", "describe", "(Ljava/lang/Object;)J"),
            Self::Metadata => (
                "decaf/rt/Bridge",
                "metadata",
                "(Ljava/lang/Object;)Ldecaf/rt/H;",
            ),
            Self::Object => ("decaf/rt/Bridge", "object", "(J)Ljava/lang/Object;"),
            Self::Adopt => ("decaf/rt/Bridge", "adopt", "(Ljava/lang/Object;)J"),
            Self::MarkLinked => ("decaf/rt/Bridge", "markLinked", "(J)J"),
            Self::IntegerValueOf => ("java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
            Self::LongValueOf => ("java/lang/Long", "valueOf", "(J)Ljava/lang/Long;"),
            Self::DoubleValueOf => ("java/lang/Double", "valueOf", "(D)Ljava/lang/Double;"),
            Self::BooleanValueOf => ("java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;"),
            Self::CharacterValueOf => {
                ("java/lang/Character", "valueOf", "(C)Ljava/lang/Character;")
            }
            Self::ShortValueOf => ("java/lang/Short", "valueOf", "(S)Ljava/lang/Short;"),
            Self::ByteValueOf => ("java/lang/Byte", "valueOf", "(B)Ljava/lang/Byte;"),
            Self::FloatValueOf => ("java/lang/Float", "valueOf", "(F)Ljava/lang/Float;"),
            Self::Placeholder => (
                "decaf/rt/Placeholders",
                "make",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Z)Ljava/lang/Object;",
            ),
            Self::PlaceholdersKey => (
                "decaf/rt/Placeholders",
                "key",
                "(Ljava/lang/Object;)Ljava/lang/String;",
            ),
            Self::DriverClassFor => (
                "decaf/rt/Driver",
                "classFor",
                "(Ljava/lang/String;)Ljava/lang/Class;",
            ),
            Self::PathOf => (
                "java/nio/file/Path",
                "of",
                "(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;",
            ),
            Self::OptionalEmpty => ("java/util/Optional", "empty", "()Ljava/util/Optional;"),
            Self::EmptyMap => ("java/util/Collections", "emptyMap", "()Ljava/util/Map;"),
            Self::EmptyList => ("java/util/Collections", "emptyList", "()Ljava/util/List;"),
            Self::AllMods => (
                "decaf/rt/fabric/ModLists",
                "all",
                "([Ljava/lang/Object;)Ljava/util/Collection;",
            ),
            Self::ContainedMods => (
                "decaf/rt/fabric/ModLists",
                "contained",
                "([Ljava/lang/Object;I)Ljava/util/Collection;",
            ),
            Self::Provides => (
                "decaf/rt/fabric/Provides",
                "of",
                "([Ljava/lang/String;)Ljava/util/Collection;",
            ),
            Self::Authors => (
                "decaf/rt/fabric/Provides",
                "people",
                "([Ljava/lang/Object;)Ljava/util/Collection;",
            ),
            Self::JavaVmName => (
                "decaf/rt/fabric/Entrypoints",
                "fabricJavaName",
                "()Ljava/lang/String;",
            ),
            Self::CustomValuesMap => (
                "decaf/rt/fabric/CustomValues",
                "map",
                "([Ljava/lang/String;[Ljava/lang/Object;)Ljava/util/Map;",
            ),
            Self::CustomArrayIter => (
                "decaf/rt/fabric/CustomValues",
                "arrayIterator",
                "([Ljava/lang/Object;)Ljava/util/Iterator;",
            ),
            Self::CustomObjectIter => (
                "decaf/rt/fabric/CustomValues",
                "objectIterator",
                "([Ljava/lang/String;[Ljava/lang/Object;)Ljava/util/Iterator;",
            ),
            Self::OriginPaths => (
                "decaf/rt/sandbox/OriginPaths",
                "of",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/util/List;",
            ),
            Self::OriginPathsIntact => (
                "decaf/rt/sandbox/OriginPaths",
                "intact",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            ),
            Self::JarRoots => (
                "decaf/rt/sandbox/JarRoots",
                "answer",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
            ),
            Self::OptionalOf => (
                "java/util/Optional",
                "of",
                "(Ljava/lang/Object;)Ljava/util/Optional;",
            ),
            Self::MakeCarrier => (
                "decaf/rt/Carriers",
                "make",
                "(Ljava/lang/String;Z[Ljava/lang/String;[ZZ)Ljava/lang/Object;",
            ),
            Self::BuildDfuCodec => (
                "decaf/rt/DfuCodecs",
                "build",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
            ),
        }
    }

    /// Whether the method answers a `long`.
    const fn answers_long(self) -> bool {
        matches!(self, Self::Describe | Self::Adopt | Self::MarkLinked)
    }
}

/// One upcall's class, as a global reference, and its method's ID.
struct Cached {
    class: GlobalRef,
    method: MethodId,
}

/// A method ID. It names a method of a loaded class and is the same on every
/// thread, so the raw pointer may be sent; it is only used through an attached
/// environment.
#[derive(Clone, Copy)]
struct MethodId(jni::sys::jmethodID);

// SAFETY: a method ID is a process-wide value, valid while its class is loaded.
unsafe impl Send for MethodId {}

#[derive(Clone, Copy)]
struct UnboxMethods {
    int_value: MethodId,
    long_value: MethodId,
    float_value: MethodId,
    double_value: MethodId,
    short_value: MethodId,
    byte_value: MethodId,
    boolean_value: MethodId,
    char_value: MethodId,
}

struct FieldId(jni::sys::jfieldID);

// SAFETY: a field ID is a process-wide value, valid while `decaf/rt/H` stays loaded.
unsafe impl Send for FieldId {}

struct HandleFields {
    id: FieldId,
    cls: FieldId,
    enum_name: FieldId,
    lambda: FieldId,
    class_lit: FieldId,
}

/// What an upcall answered.
enum Answer<'l> {
    Long(i64),
    Object(JObject<'l>),
}

/// The model writes canonical decimal numbers, including `#0`. An extra leading
/// zero tags a Java object even after its handle is gone or a model has stored
/// only its key. Keep the digits: the heap traces and frees objects by number.
fn java_allocated(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject
    && h.key().rsplit_once('#').is_some_and(|(_, n)| {
        n.len() > 1 && n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
    }))
}

/// A `SelectItemModelProperty.Type` a model answered, not one a mod constructed.
fn host_select_type(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject
        && h.class() == Some(SELECT_PROPERTY_TYPE))
        && !java_allocated(value)
}

/// Whether `value` is the enum constant whose host value is `constant`. The
/// interpreter identifies two reference texts by their text and two handles by
/// `same_object`; a constant arrives as either (`Dist.DEDICATED_SERVER` is a text).
fn same_constant(value: &Value, constant: &Value) -> bool {
    match (value, constant) {
        (Value::Ref(Some(a)), Value::Ref(Some(b))) => a == b,
        (Value::Host(a), Value::Host(b)) => a.same_object(b) == Some(true),
        _ => false,
    }
}

// Public no-argument primitive getters declared by EntityType in 26.3.
// Inherited Object methods such as hashCode still use ordinary dispatch.
fn entity_setting_getter(name: &str, descriptor: &str) -> bool {
    matches!(
        (name, descriptor),
        (
            "canSerialize"
                | "canSummon"
                | "fireImmune"
                | "canSpawnFarFromPlayer"
                | "hasUpdateInterval"
                | "trackDeltas"
                | "isAllowedInPeaceful"
                | "onlyOpCanSetNbt",
            "()Z"
        ) | ("clientTrackingRange" | "updateInterval", "()I")
            | ("getWidth" | "getHeight", "()F")
    )
}

impl Backend {
    /// Reserve a number just as an allocating upcall does. A separate high range
    /// cannot tell us where an object came from: a collection advances the model's
    /// floor past every numbered row, including a Java-created Item$Properties.
    fn java_object(&mut self, class: &str) -> Result<Value, Fail> {
        let host = self.host();
        let n = host.allocation_floor().0;
        let next = n
            .checked_add(1)
            .ok_or_else(|| Fail::Refuse("Java handle serial exhausted".into()))?;
        host.raise_allocation_floor(next, 0);
        Ok(Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{class}#0{n}"),
        )))
    }

    /// Open a session over the host and `table`, the model table routes bind into
    /// at their first call. `bound` is the size of H2's table at this point.
    fn open_session(&mut self, host: StdHost, table: Arc<ModelRoutes>, bound: usize) {
        self.session = Some(HostSession::new(NativeJar::default(), host, table));
        self.bound = bound;
    }

    /// `route`'s model routes, bound into the session's table at its first call.
    fn models(&mut self, route: &Route) -> Result<routes::Models, Fail> {
        let Self { session, facts, .. } = self;
        // The session is the table's only owner between calls: `ensure_models_bound`
        // drops its own handle before it opens the next session.
        let table = session
            .as_mut()
            .ok_or_else(|| Fail::Refuse("the model session is closed".into()))?
            .routes_mut()
            .ok_or_else(|| Fail::Refuse("the model route table is shared".into()))?;
        Ok(route.models(table, |owner| {
            facts.class(owner).is_some_and(|shim| shim.is_interface)
        }))
    }

    fn session(&mut self) -> &mut HostSession {
        self.session.as_mut().expect("open model session")
    }

    fn commons_immutable_pair_parts(&mut self, marker: &str) -> Option<(Value, Value)> {
        self.session
            .as_mut()?
            .enter()
            .commons_immutable_pair_parts(marker)
    }

    /// The host between model calls: the session's own reference, lent on.
    pub fn host(&mut self) -> &mut StdHost {
        self.session().host_mut()
    }

    /// The host, read only; `None` while no session is open.
    fn host_ref(&self) -> Option<&StdHost> {
        self.session.as_ref()?.host()
    }

    /// H6 (docs/hotspot/sandbox.md, "File streams"): the session's model context, for the
    /// sandbox's JDK file streams, whose state lives in the session's runtime.
    pub fn model_context(&mut self) -> hotspot_api::HostContext<'_, 'static> {
        // w1220 P5: a registration no dispatch accounted sets the epoch before the sandbox
        // can observe a file through this context (`registration_effects.rs`).
        self.settle_registration_effects();
        self.session().enter()
    }

    /// M1 (docs/hotspot/mixin.md, "Plugin decisions"): the runtime Mixin index follows the
    /// launch's real Mixin selection from now on.
    pub fn follow_launch_mixin_decisions(
        &mut self,
        decisions: horizon_native_java::LaunchMixinDecisions,
    ) {
        self.session().follow_launch_mixin_decisions(decisions);
    }

    /// M1: clear installed launch Mixin decisions, returning `mixin_selection` to `None`.
    pub fn clear_launch_mixin_decisions(&mut self) {
        self.session().clear_launch_mixin_decisions();
    }

    /// H6: the host with the session's virtual files published to it, for the sandbox's
    /// whole-file `Files`/`File` models, which run in a runtime of their own.
    pub fn with_host_io<R>(&mut self, f: impl FnOnce(&mut StdHost) -> R) -> Result<R, NativeError> {
        self.settle_registration_effects();
        self.session().with_host_io(f)
    }

    /// A tick boundary: the session stores its state and lets the interpreter collect.
    fn collection_point(&mut self) -> Result<(), Fail> {
        self.session()
            .collection_point()
            .map_err(|e| Fail::Refuse(format!("model collection point: {e}")))
    }

    /// Store the session's state for the last time and drop it with its host.
    fn finish(&mut self) {
        // After a poisoning (`State::poison`) storing the model's state may meet what the
        // panic left; it must not unwind out of the session's close either.
        let finished = decaf_hotspot::native::catch(|| self.session.take().map(|s| s.finish()));
        match finished {
            Some(Some(Err(error))) => {
                eprintln!("Decaf: model session did not store its last state: {error}")
            }
            None => eprintln!("Decaf: model session panicked storing its last state"),
            _ => {}
        }
    }

    fn dispatch(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        arrays: &[(usize, String, Vec<Value>)],
    ) -> Result<Value, Fail> {
        self.dispatch_checked(route, receiver, args, arrays, false)
    }

    /// [`Self::dispatch_answer`], telling the host of a call without a real answer that could
    /// have changed the block a running click is about (`StdHost::note_unanswered_world_call`).
    fn dispatch_checked(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        arrays: &[(usize, String, Vec<Value>)],
        literal_rule: bool,
    ) -> Result<Value, Fail> {
        // Scalar and object lanes can pass an adopted map by handle,
        // without asking the JVM to describe the object again.
        if !self.brush_behavior_exposed
            && (receiver.is_some_and(dispenser::is_registry)
                || args.iter().any(dispenser::is_registry)
                || arrays
                    .iter()
                    .any(|(_, _, elems)| elems.iter().any(dispenser::is_registry)))
        {
            self.brush_behavior_exposed = true;
        }
        if vec3_values::closes(&route.member, receiver) {
            return Err(Fail::Refuse("a Vec3 was written past the bridge".into()));
        }
        let clicked = self.host().holds_clicked_state();
        let counted = if clicked {
            self.host().unknown_host_call_count()
        } else {
            0
        };
        let answer = self.dispatch_answer(route, receiver, args, arrays, literal_rule);
        if let Err(fail) = &answer
            && refused_key_create(&route.member, fail)
        {
            self.host()
                .note_refused_key_create(&route.member, Some(args));
        }
        if !clicked {
            return answer;
        }
        if answer.is_err() || self.host().unknown_host_call_count() != counted {
            self.host()
                .note_unanswered_world_call(&route.member, receiver, args);
        }
        // Last: a count made earlier would take the position back (`facade_block_position.rs`).
        self.host().count_block_position_reads();
        self.host().count_resource_manager_reads();
        answer
    }

    fn dispatch_answer(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        arrays: &[(usize, String, Vec<Value>)],
        literal_rule: bool,
    ) -> Result<Value, Fail> {
        // w1220 P5: what an earlier path recorded is accounted before this call can observe.
        if !self.bootstrap_effects_wait_for(&route.member.owner) {
            self.settle_registration_effects();
        }
        // #705: a placeholder receiver is a use. Every instruction that uses a receiver
        // refuses it before it dispatches (`invoke_host_instance`, `HostContext::call`), so
        // nothing runs and nothing more is counted. The refusal names the producing call.
        if let Some(call) = receiver.and_then(placeholder_call) {
            let fail = Fail::Placeholder(call);
            self.note_refused_registry_call(route, receiver, args, &fail);
            return Err(fail);
        }
        if receiver
            .into_iter()
            .chain(args)
            .any(|v| self.host().closed_level(v))
        {
            return Err(Fail::Refuse("closed server level argument".into()));
        }
        let r = &route.member;
        if r.owner != FILE_TO_ID
            && matches!(r.name.as_str(), "prefix" | "extension")
            && matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::FileToIdConverter)
        {
            return Err(Fail::Refuse("unverified file converter accessor".into()));
        }
        if r.owner == FILE_TO_ID
            && matches!(route.kind, RouteKind::InstanceField | RouteKind::Virtual)
        {
            let Some(Value::Host(handle)) = receiver else {
                return Err(Fail::Refuse("invalid file converter receiver".into()));
            };
            let Some((prefix, extension)) = handle.file_converter_parts() else {
                return Err(Fail::Refuse("unverified file converter receiver".into()));
            };
            if route.is_constructor {
                return Err(Fail::Refuse("file converter reinitialization".into()));
            }
            if route.kind == RouteKind::InstanceField
                && r.descriptor == "Ljava/lang/String;"
                && matches!(r.name.as_str(), "prefix" | "extension")
            {
                self.host_calls += 1;
                return Ok(Value::Ref(Some(
                    if r.name == "prefix" {
                        prefix
                    } else {
                        extension
                    }
                    .to_owned(),
                )));
            }
        }
        // The verified property graph and ColorCollection consume
        // their JVM operands before generic model dispatch. Never let
        // another model treat a live dye as an arbitrary jar object.
        let live_dye = |v: &Value| {
            matches!(v, Value::Host(h) if java_allocated(v)
            && h.class()==Some("net/minecraft/world/item/DyeColor"))
        };
        if receiver.into_iter().chain(args).any(live_dye)
            && !(route.is_constructor
                && matches!(
                    r.owner.as_str(),
                    "net/minecraft/world/level/block/StainedGlassBlock"
                        | "net/minecraft/world/level/block/StainedGlassPaneBlock"
                        | "net/minecraft/world/level/block/ShulkerBoxBlock"
                        | "net/minecraft/world/level/block/BedBlock"
                )
                && r.descriptor
                    == "(Lnet/minecraft/world/item/DyeColor;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V"
                && matches!(args,[color,_] if live_dye(color)))
        {
            self.host_calls += 1;
            self.model_context()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        if let [(0, descriptor, elements)] = arrays
            && descriptor == "[F"
            && route.kind == RouteKind::Virtual
            && args.len() == 1
            && self.facts.pinned_fabric_surface()
            && let Some(recv) = receiver
            && let Some(value) = self.host().capture_passenger_offsets(r, recv, elements)
        {
            self.host_calls += 1;
            return Ok(value);
        }
        // Registration input capture is available only on the original pinned
        // declarations. A placeholder receiver has already failed above.
        if route.food_declaration && self.facts.pinned_fabric_surface() && arrays.is_empty() {
            if route.kind == RouteKind::Static
                && receiver.is_none()
                && args.is_empty()
                && let Some(builder) = self
                    .session()
                    .enter()
                    .capture_default_food(r)
                    .map_err(native_fail)?
            {
                self.host_calls += 1;
                return Ok(builder);
            }
            if route.kind == RouteKind::Virtual
                && let Some(recv) = receiver
                && (java_allocated(recv)
                    || matches!(recv, Value::Host(h) if self.host().owns_consumable_builder(h)))
            {
                let before = self.host().unknown_host_call_count();
                if let Some(answer) = self.host().capture_food_call(r, recv, args) {
                    self.host_calls += 1;
                    if self.host().unknown_host_call_count() != before {
                        self.session()
                            .enter()
                            .note_counted_call(r, horizon_native_java::OperandTier::Other);
                    }
                    return answer.map_err(native_fail);
                }
            }
        }
        // Only construction is audited. Never answer a guessed string or let a
        // neutral DataResult escape through DFU's inherited default methods.
        if r.owner == COMPRESSED_CODEC
            && route.kind == RouteKind::Virtual
            && self.facts.pinned_fabric_surface()
            && matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                (
                    "encode",
                    "(Ljava/lang/Object;Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;"
                ) | (
                    "decode",
                    "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;"
                ) | ("toString", "()Ljava/lang/String;")
            )
        {
            self.host_calls += 1;
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        // The boxed declaration path sees actual enum operands. No
        // fallback, including the scalar transport, can turn an unsupported
        // observation on a live state into a neutral primitive or void.
        if matches!(receiver,Some(Value::Host(handle)) if block_states::state_handle(handle)||handle.kind()==HostKind::JvmProperty)
            // A Java subclass can have an unverified declaration. Falling
            // through to an empty textual default invents a state and can
            // throw a spurious missing-property exception on the next call.
            || (r.name == "defaultBlockState"
                && r.descriptor == "()Lnet/minecraft/world/level/block/state/BlockState;"
                && r.owner.starts_with("net/minecraft/world/level/block/")
                && receiver.is_some_and(java_allocated))
            || (r.name == "registerDefaultState"
                && matches!(args,[Value::Host(h)] if block_states::state_handle(h)))
            || (matches!(
                r.name.as_str(),
                "defaultBlockState" | "registerDefaultState"
            ) && receiver.is_some_and(|v| self.host().owns_jvm_definition(v)))
        {
            self.host_calls += 1;
            // w1220 P5 stage 2: under the game file-effect proofs (`effect_proofs.rs`).
            self.record_counted_member(r)?;
            return Err(Fail::Counted);
        }
        // P3 follow-up: the host answers `getBlock` and `isAir` on a state it
        // knows by block id, and `defaultBlockState` on a block it knows by id,
        // without the handlers a selected Mixin weaves into them (or into what
        // they return). Count it, as on a live state above.
        if let Some(recv) = receiver
            && hotspot_api::blocks::block_state_answer(r, recv)
            && self.model_context().block_state_answer_hooked(r, recv)
        {
            self.host_calls += 1;
            self.record_counted_member(r)?;
            return Err(Fail::Counted);
        }
        // Only FluidStorage's real initializer may publish this field.
        // A parent shim getter cannot use the generic Fabric field-event
        // model: doing so would skip both lookups and the cauldron cycle.
        if route.kind == RouteKind::StaticField
            && r.owner == "net/fabricmc/fabric/api/transfer/v1/fluid/FluidStorage"
            && r.name == "GENERAL_COMBINED_PROVIDER"
            && r.descriptor == "Lnet/fabricmc/fabric/api/event/Event;"
        {
            self.host_calls += 1;
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Ok(placeholder_value(r));
        }
        if matches!(r.owner.as_str(), STYLE | TEXT_COLOR)
            && matches!(route.kind, RouteKind::Virtual | RouteKind::InstanceField)
            && !matches!(receiver, Some(Value::Host(h)) if h.chat_value_class() == Some(r.owner.as_str()))
        {
            return Err(Fail::Refuse("unverified chat value receiver".into()));
        }
        // `State::command_source_call` answered the one supported member before this. No other
        // member, and no call handed a source, may reach a model that would invent its state.
        if receiver
            .into_iter()
            .chain(args)
            .chain(arrays.iter().flat_map(|(_, _, elements)| elements))
            .any(command_source::is_source)
        {
            self.host_calls += 1;
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        // Shared by boxed and scalar transports. Never return a neutral
        // boolean that a Predicate default could invert, or bind a constructor.
        if r.owner == PROVIDER_CHECK
            || matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::CommandRequirement)
        {
            self.host_calls += 1;
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        // What a `BlockItemStateProperties` answered here holds is known only to `equals`. No
        // other member may hand on a neutral answer (`block_item_state.rs`), on both transports.
        if block_item_state::reads_own(r, receiver, args) {
            self.host_calls += 1;
            if let (Some(receiver), [other]) = (receiver, args)
                && r.name == "equals"
                && r.descriptor == "(Ljava/lang/Object;)Z"
                && let Some(equal) = self
                    .model_context()
                    .block_item_states_equal(receiver, other)
            {
                return Ok(Value::Int(i32::from(equal)));
            }
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        // A vanilla ToolMaterial is a record: its hash and text read tag keys the host cannot
        // hash or print here. Answer only an equality its identity settles, on both transports.
        if let Some(Value::Host(material)) = receiver
            && material.class() == Some(TOOL_MATERIAL)
            && matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                ("equals", "(Ljava/lang/Object;)Z")
                    | ("hashCode", "()I")
                    | ("toString", "()Ljava/lang/String;")
            )
            && self.host().is_tool_material_constant(material)
        {
            self.host_calls += 1;
            if let [other] = args
                && let Some(equal) = self.host().tool_material_constant_equals(material, other)
            {
                return Ok(Value::Int(i32::from(equal)));
            }
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        if route.command_permission_factory() {
            self.host_calls += 1;
            if route.kind == RouteKind::Static
                && receiver.is_none()
                && self.facts.pinned_fabric_surface()
                && let Some(value) = self.host().registration_predicate(r, args)
            {
                return Ok(value);
            }
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        let counted_before = self.host().unknown_host_call_count();
        let omissions_before = self.host().declaration_omission_count();
        // Loader's erased bridge casts to Version. The generated shim forwards directly.
        // If the host counted an unproven operand, refuse its neutral primitive result
        // on both transports. A counted raw call must never look like a false test.
        let predicate_test = matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::FabricAnyVersionPredicate)
            && r.name == "test"
            && matches!(
                r.descriptor.as_str(),
                "(Ljava/lang/Object;)Z" | "(Lnet/fabricmc/loader/api/Version;)Z"
            );
        // Never expose a counted primitive as a real property, component
        // or entity setting on either transport.
        let guarded_receiver = matches!(receiver, Some(Value::Host(h))
            if matches!(h.kind(), HostKind::BlockStateProperty | HostKind::MapColor | HostKind::SoundType
                | HostKind::CauldronLevels
                | HostKind::ColorCollection
                | HostKind::GameRuleCategory
                | HostKind::FileToIdConverter
                | HostKind::DataComponentPatch
                | HostKind::FabricBooleanRuleBuilder
                | HostKind::FabricSingleVersionPredicate
                | HostKind::Component)
                || h.class() == Some("net/fabricmc/fabric/api/attachment/v1/AttachmentType")
                || h.is_vanilla_entity_type()
                || h.is_entity_constant()
                || self.host().is_built_entity_type(h)
                || h.is_parsed_fabric_version()
                || transfer::static_root(h)
                || h.is_vanilla_sound_holder()
                || h.is_vanilla_poi_holder()
                || h.is_vanilla_poi_type()
                || self.host().verified_rule_handle(h)
                || self.host().is_tool_material_constant(h)
                || self.host().owns_select_property_type(h)
                || (h.kind() == HostKind::Registry && r.name == "containsKey"
                    && self.host().is_simple_registry(&Value::Host(h.clone())))
                || (h.kind() == HostKind::JarObject
                    && h.class() == Some(COMPONENT_TYPE)
                    && r.owner == COMPONENT_TYPE
                    && matches!(r.name.as_str(), "isTransient" | "ignoreSwapAnimation")
                    && r.descriptor == "()Z"));
        let before = (route.reference_result()
            || predicate_test
            || guarded_receiver
            // A fabricated coordinate silently collapses a nonempty box when a
            // mod rebuilds it in forAllBoxes. Only pass through answered reads.
            // `vec3_values.rs` has already answered every one it knows.
            || (route.kind == RouteKind::InstanceField
                && r.owner == "net/minecraft/world/phys/Vec3"
                && r.descriptor == "D"
                && matches!(r.name.as_str(), "x" | "y" | "z"))
            // The settings' setters are counted, so a neutral `false` here would deny them.
            || place_settings::flag(r)
            || matches!(r.owner.as_str(), STYLE | TEXT_COLOR))
        .then_some(counted_before);
        let proven = self.game_effects.permits(r);
        let own_before = proven.then(|| self.host().counted_unknown_method_calls(r));
        let (door, result) = match route.kind {
            RouteKind::Static if literal_rule && receiver.is_none() => {
                Door::Host.refuse_placeholder_arguments(args)?;
                self.host_calls += 1;
                (
                    Door::Host,
                    self.host()
                        .literal_game_rule_call(r, args)
                        .map_err(native_fail),
                )
            }
            RouteKind::StaticField => (Door::Host, self.static_field(r)),
            RouteKind::InstanceField => {
                self.host_calls += 1;
                let answer = self
                    .host()
                    .get_field(receiver.ok_or_else(null_receiver)?, r)
                    .map_err(native_fail);
                (Door::Host, answer)
            }
            _ => self.invoke(route, receiver, args, arrays),
        };
        // w1220 P5: Fabric's entry-added listeners for what this call registered.
        self.account_registration_effects(route);
        // w1220 P5 review: Mixin handlers the answer skipped.
        self.note_game_mixin_hooked_answer(route, receiver, args, &result, counted_before);
        // Review round 7 (F5, non-blocking 6): a call the host answered directly (not
        // through the model session, whose runtime notes its own counted calls) that counted
        // something sets the io epoch, as every counted call does unless it is file-inert.
        // HotSpot's operands, so the tier is `Other`.
        if matches!(door, Door::Host) && self.host().unknown_host_call_count() != counted_before {
            for value in receiver.into_iter().chain(args) {
                self.host().invalidate_food_operand(value);
            }
        }
        if matches!(door, Door::Host)
            && self.host().unknown_host_call_count() != counted_before
            && !own_before.is_some_and(|n| {
                self.host().unknown_host_call_count() == counted_before + 1
                    && self.host().counted_unknown_method_calls(r) == n + 1
            })
            && !self.omission_only_registration(
                route,
                args,
                &result,
                counted_before,
                omissions_before,
            )
        {
            self.session()
                .enter()
                .note_counted_call(r, horizon_native_java::OperandTier::Other);
        }
        // #705, step for step as the interpreter's `finish_host_call`. A value that is
        // already a placeholder keeps its own call. It crosses to Java as a placeholder
        // object that refuses every use (`State::encode_placeholder`).
        if let Ok(answer) = &result
            && let Some(call) = placeholder_call(answer)
        {
            if let [arg @ Value::Host(_)] = args
                && registers_block_type(r)
                && call == format!("{}#{}{}", r.owner, r.name, r.descriptor)
                && placeholder_call(arg).is_none()
                && self
                    .host()
                    .game_method_exact(&r.owner, &r.name, &r.descriptor)
            {
                return Ok(arg.clone());
            }
            return result;
        }
        // A call that did answer can count a different operation while doing
        // so. Registry.register returns its item even when exporting the
        // item's lore could not be completed.
        if let (Ok(answer), Some(before)) = (&result, before)
            && before != self.host().unknown_host_call_count()
            && !route.returns_registered_object(answer, args)
            // The model counted the codec it was given, and answered `return this`.
            && !(receiver == Some(answer)
                && horizon_native_java::ContentBuilderEvent::is_codec_setter(r))
            && !self.omission_only_registration(
                route,
                args,
                &result,
                counted_before,
                omissions_before,
            )
        {
            // When a reference-producing call was counted during this one, the interpreter
            // answers that call's placeholder, `null` included, and refuses it at its first
            // use. Its arguments are not checked: the answer is already unknown.
            if let Some(call) = self.host().counted_reference_call_since(before) {
                return Ok(placeholder_value(&call));
            }
            door.refuse_placeholder_arguments(args)?;
            // Only a primitive or `void` call was counted. Java `null` is observable exactly
            // as that `null`; a modelled value (a collection, a codec) has JVM-side identity
            // the interpreter answers through its models, so it stays opaque.
            if matches!(answer, Value::Ref(None)) {
                return result;
            }
            return Err(Fail::Counted);
        }
        // Only reproduce the implicit dereference after the model has actually
        // thrown, preserving counted or refused results from normal dispatch.
        if matches!(&result, Err(Fail::Throw { class, .. }) if class == "java/lang/NullPointerException")
            && r.owner == block_items::RESOURCE_KEY
        {
            if r.name == "create"
                && r.descriptor == hotspot_api::RESOURCE_KEY_CREATE
                && matches!(args, [Value::Ref(None), _])
            {
                return Err(Fail::NullRegistry);
            }
            if matches!(receiver, Some(Value::Host(h)) if h.kind() == HostKind::ResourceKey)
                && hotspot_api::resource_key_registry_test(r)
                && matches!(args, [Value::Ref(None)])
            {
                return Err(Fail::NullRegistryTest);
            }
        }
        // `new OptionInstance` in an entrypoint stores its two and observes neither, and so does
        // `new RecipeSerializer`.
        if result.is_ok()
            && !self.host().captures_option_arguments(r, receiver, args)
            && !self.host().stores_recipe_codecs(r, receiver)
        {
            door.refuse_placeholder_arguments(args)?;
        }
        result
    }

    fn static_field(&mut self, r: &MethodRef) -> Result<Value, Fail> {
        let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
        self.host_calls += 1;
        // The host and the allocation counter are both the backend's.
        let Self {
            session,
            next_object,
            ..
        } = self;
        let host = session.as_mut().expect("open model session").host_mut();
        // Realpack-r14: number from the host session's allocation floor and reserve what this
        // upcall handed out, so no model run, plugin run or other upcall reuses the number.
        *next_object = (*next_object).max(host.allocation_floor().0);
        let answer = host.allocating_static_field(r, next_object);
        host.raise_allocation_floor(*next_object, 0);
        let answer = match answer {
            Some(a) => a,
            None => host.get_static(r),
        };
        if let Some(t0) = t0 {
            crate::scale::bridge_prof::record_host_direct(t0.elapsed().as_nanos() as u64);
        }
        answer.map_err(native_fail)
    }

    /// One call through the door that answers it, and which door that was.
    fn invoke(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        arrays: &[(usize, String, Vec<Value>)],
    ) -> (Door, Result<Value, Fail>) {
        let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
        match self.invoke_through(route, receiver, args) {
            Ok(Some(answer)) => {
                if let Some(t0) = t0 {
                    crate::scale::bridge_prof::record_host_direct(t0.elapsed().as_nanos() as u64);
                }
                (Door::Host, answer)
            }
            Ok(None) => {
                let t1 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
                let out = self.model(route, receiver, args, arrays);
                if let Some(t1) = t1 {
                    crate::scale::bridge_prof::record_model(t1.elapsed().as_nanos() as u64);
                }
                (Door::Session, out)
            }
            Err(fail) => {
                if let Some(t0) = t0 {
                    crate::scale::bridge_prof::record_host_direct(t0.elapsed().as_nanos() as u64);
                }
                (Door::Host, Err(fail))
            }
        }
    }

    /// Ordinary JVM-created mod objects bypass the interpreter. Route only these
    /// exact members of a verified Java builder through the existing content model.
    /// Its constructor remains a counted host call.
    fn raw_component_call(&self, route: &Route, receiver: Option<&Value>) -> bool {
        let r = &route.member;
        if r.owner != COMPONENT_BUILDER
            || route.kind != RouteKind::Virtual
            || !matches!(receiver, Some(Value::Host(h))
                if h.kind() == HostKind::JarObject && self.raw_component_builders.contains(h.key()))
        {
            return false;
        }
        matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            (
                "build",
                "()Lnet/minecraft/core/component/DataComponentType;"
            ) | (
                "persistent",
                "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/core/component/DataComponentType$Builder;"
            ) | (
                "networkSynchronized",
                "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/core/component/DataComponentType$Builder;"
            ) | (
                "cacheEncoding" | "ignoreSwapAnimation",
                "()Lnet/minecraft/core/component/DataComponentType$Builder;"
            )
        )
    }

    /// A call the doors in front of the model session answer, or `None` for the session.
    fn invoke_through(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Result<Value, Fail>>, Fail> {
        self.host_calls += 1;
        if let Some(recv) = receiver
            && route.direct.accepts(recv, args)
        {
            return Ok(Some(
                self.host()
                    .invoke_linked_instance(&route.member, recv, args)
                    .map_err(native_fail),
            ));
        }
        let r = route.host_member(receiver);
        {
            let Self {
                session,
                next_object,
                ..
            } = self;
            let host = session.as_mut().expect("open model session").host_mut();
            // Realpack-r14: the session's allocation floor, as `static_field`.
            *next_object = (*next_object).max(host.allocation_floor().0);
            let answer = host.allocating_call(r, receiver, args, next_object);
            host.raise_allocation_floor(*next_object, 0);
            if let Some(answer) = answer {
                return Ok(Some(answer.map_err(native_fail)));
            }
        }
        if !self.host_only
            && route.neoforge_listener
            && let Some(jar) = self.neoforge_jar.clone()
            && let Some(recv) = receiver
        {
            // Listener classification uses the jar's subscriber annotations and
            // callback signatures. The registration itself stays in StdHost.
            // That runtime loads the host's stored state, so the session stores first.
            self.collection_point()?;
            return Ok(Some(
                jar.invoke_virtual_with_args(
                    &r.owner,
                    &r.name,
                    &r.descriptor,
                    recv.clone(),
                    args,
                    self.host(),
                )
                .map_err(native_fail),
            ));
        }
        // The interpreter's model layer: a `Runtime` over an empty jar, so it holds
        // no class body to interpret and every call lands on a game model, the runtime's own
        // (text components, stream codecs, content builders) or the host's. A receiver that
        // is a mod object stays on the host door: the runtime would look for its class.
        //
        // An object the JVM allocated from a shim class is the exception. It has
        // no interpreter body either, but its state lives in the model runtime,
        // which answers for it. A NeoForge run sends every such object there,
        // as long as the session has a route for the member; the interpreter's
        // NeoForge census answers these calls through its model. In any run the
        // config builders go there, as the interpreter's Fabric census does.
        // Only a NeoForge run reads the route's model binding here (binding it
        // first, as a call through the session would).
        let has_model = !route.config_model
            && self.neoforge_jar.is_some()
            && self.models(route)?.model.is_some();
        let shim_class = |v: &Value| {
            matches!(v, Value::Host(handle) if handle
                .key()
                .rsplit_once('#')
                .is_some_and(|(class, _)| self.facts.contains_class(class)))
        };
        let model_object = route.config_model
            || (has_model && receiver.is_some_and(shim_class))
            || self.raw_component_call(route, receiver);
        let jar_object = !model_object && receiver.is_some_and(java_allocated);
        // The host lends a fresh snapshot for this call. Let host_array copy it
        // straight into the JVM. Running through the interpreter would first
        // turn it into an array on a different heap, losing the host token.
        // StdHost still checks the firing, view lifetime and membership order.
        let player_array = r.name == "toArray"
            && r.descriptor == "()[Ljava/lang/Object;"
            && args.is_empty()
            && matches!(receiver, Some(Value::Host(h))
                if h.kind() == HostKind::ServerView && h.key().starts_with("players/"));
        Ok(match receiver {
            Some(recv) if self.host_only || jar_object || player_array => Some(
                self.host()
                    .invoke_instance(r, recv, args)
                    .map_err(native_fail),
            ),
            None if self.host_only => Some(self.host().invoke(r, args).map_err(native_fail)),
            // H4's session runs the interpreter's own model, with its heap alive
            // across calls.
            _ => None,
        })
    }

    /// One call on H4's model session. Java arrays are imported first, as arrays
    /// the model owns.
    fn model(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        arrays: &[(usize, String, Vec<Value>)],
    ) -> Result<Value, Fail> {
        // The entity registration model has already had first refusal in
        // allocating_call. For a captured id or an unregistered builder
        // result, the session has no primitive settings to read. Count the
        // getter here before generic virtual dispatch can lose its origin.
        let r = &route.member;
        if route.kind == RouteKind::Virtual
            && r.owner == "net/minecraft/world/entity/EntityType"
            && args.is_empty()
            && entity_setting_getter(&r.name, &r.descriptor)
            && matches!(receiver, Some(Value::Host(h)) if h.is_vanilla_entity_type()
                || h.is_entity_constant()
                || self.host().is_built_entity_type(h))
        {
            self.session()
                .enter()
                .record_unknown_host_call(r)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        // A receiver of a known kind is called through its interface member, as
        // the interpreter's own dispatch does: a Fabric event answers `Event#register`.
        let models = self.models(route)?;
        let model = match (&route.interface_member, receiver) {
            (Some((kind, _)), Some(Value::Host(handle))) if handle.kind() == *kind => {
                models.interface.or(models.model)
            }
            _ => models.model,
        };
        let model = model.ok_or_else(|| {
            let r = &route.member;
            Fail::Refuse(format!(
                "{}#{}{} has no model route",
                r.owner, r.name, r.descriptor
            ))
        })?;
        let id = self
            .session()
            .routes()
            .get(model)
            .ok_or_else(|| Fail::Refuse("model route is not in the session's table".into()))?;
        let proven = self.game_effects.permits(&route.member);
        let mut context = self.session().enter();
        // `Recipe$CommonInfo` is backed by a `HostKind::RecipeCommonInfo` handle allocated by
        // `recipe_models::random_new`; passing `None` lets `Access::Constructor` allocate that
        // handle, run `<init>(Z)V`, and return it for `State::install_constructor` to bind.
        let model_receiver = if route.is_constructor
            && route.member.owner == "net/minecraft/world/item/crafting/Recipe$CommonInfo"
        {
            None
        } else {
            receiver
        };
        if proven && arrays.is_empty() {
            return context
                .call_file_inert_game(id, &route.member, model_receiver, args)
                .map_err(native_fail);
        }
        if arrays.is_empty() {
            // The operands as they are: no copy of each value for a call that
            // imports no array.
            return context
                .call_keeping_placeholder(id, model_receiver, args)
                .map_err(native_fail);
        }
        let mut call = args.to_vec();
        for (index, descriptor, elements) in arrays {
            call[*index] = context
                .array(descriptor, elements.clone())
                .map_err(native_fail)?;
        }
        context
            .call_keeping_placeholder(id, receiver, &call)
            .map_err(native_fail)
    }
}
/// Which door answered a call. The model session runs the interpreter's own invoke
/// instruction, which checks its operands for placeholders as the interpreter does. The
/// doors in front of it (a direct `StdHost` shape, an allocating model, the host for a mod
/// object or a host-only run, a NeoForge listener) do not: for them the bridge finishes the
/// call as the interpreter's `finish_host_call` does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Door {
    Host,
    Session,
}

impl Door {
    /// `finish_host_call`'s last step: a host call that answered, with no placeholder
    /// answer, refuses a placeholder among its arguments. The call has run and is counted
    /// as the interpreter counts it; the refusal names the argument's producing call.
    fn refuse_placeholder_arguments(self, args: &[Value]) -> Result<(), Fail> {
        if self == Door::Host
            && let Some(call) = args.iter().find_map(placeholder_call)
        {
            return Err(Fail::Placeholder(call));
        }
        Ok(())
    }
}

fn null_receiver() -> Fail {
    Fail::Throw {
        class: "java/lang/NullPointerException".into(),
        message: None,
    }
}

fn string_value(env: &JNIEnv, string: &JString) -> Result<String, Fail> {
    let raw = env.get_raw();
    // SAFETY: this JString belongs to env's local frame. The buffer has room
    // for the entire UTF-16 region, including any unpaired surrogate.
    unsafe {
        let get_len = (**raw).GetStringLength.expect("JNI GetStringLength");
        let get_region = (**raw).GetStringRegion.expect("JNI GetStringRegion");
        let len = get_len(raw, string.as_raw()) as usize;
        if len <= 128 {
            let mut stack = [0u16; 128];
            get_region(raw, string.as_raw(), 0, len as jint, stack.as_mut_ptr());
            String::from_utf16(&stack[..len])
                .map_err(|_| Fail::Refuse("unpaired UTF-16 surrogate".into()))
        } else {
            let mut buf = vec![0u16; len];
            get_region(raw, string.as_raw(), 0, len as jint, buf.as_mut_ptr());
            String::from_utf16(&buf).map_err(|_| Fail::Refuse("unpaired UTF-16 surrogate".into()))
        }
    }
}

fn object_for_id<'l>(env: &mut JNIEnv<'l>, id: i64) -> Result<JObject<'l>, Fail> {
    Ok(env
        .call_static_method(
            "decaf/rt/Bridge",
            "object",
            "(J)Ljava/lang/Object;",
            &[JValue::Long(id)],
        )?
        .l()?)
}

/// The model's split of an error (`hotspot_api::classify`): only a Java
/// exception the model threw reaches the mod as one. Everything else, including
/// a use of a counted placeholder (#705), is a refusal.
fn native_fail(e: NativeError) -> Fail {
    match hotspot_api::classify(e) {
        Failure::Throw { class, message } => Fail::Throw { class, message },
        Failure::Refuse(other) => Fail::Refuse(format!("host: {other}")),
    }
}

/// Run `body` with the state borrowed. A body that must let a class initializer
/// run returns [`Fail::Initialize`] after recording the class, so a retry cannot
/// ask again. The initializer then runs here with the state free, and its own shim
/// calls borrow it like any other native on this thread.
///
/// Every native that reaches the model comes through here, so this is where a poisoned
/// session ([`State::poison`]) refuses, counted, before the model is entered again.
fn retrying<'l, T>(
    env: &mut JNIEnv<'l>,
    mut body: impl FnMut(&mut State, &mut JNIEnv<'l>) -> Result<T, Fail>,
) -> Result<T, Fail> {
    loop {
        let mut write = false;
        match access(|state| {
            state.refuse_if_poisoned()?;
            let open = state.backend.registry_writes.open();
            let answer = body(state, env);
            if matches!(answer, Err(Fail::Initialize(_))) {
                // The same call comes again, so it is no second write.
                write = state.backend.registry_writes.taken_back(open);
            }
            answer
        }) {
            Err(Fail::Initialize(class)) => {
                if let Err(fail) = initialize_class(env, &class) {
                    if write {
                        let _ = access(|state| {
                            state.backend.registry_writes.lost();
                            Ok(())
                        });
                    }
                    return Err(fail);
                }
            }
            other => return other,
        }
    }
}

/// Run a class's initializer on the owning thread, in the loader that defines it.
/// A failing initializer surfaces as the JVM's own error, left pending.
fn initialize_class(env: &mut JNIEnv, class: &str) -> Result<(), Fail> {
    let jclass = env.find_class(class)?;
    let loader = env
        .call_method(&jclass, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string(class.replace('/', "."))?;
    env.call_static_method(
        "java/lang/Class",
        "forName",
        "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
        &[
            JValue::Object(&name),
            JValue::Bool(true.into()),
            JValue::Object(&loader),
        ],
    )?;
    Ok(())
}

/// What a native that answers with a reference has produced: a value to
/// encode as its declared type, or a read of the IMC queue that must finish
/// with the state released.
pub(crate) enum Produced<'l> {
    RootLookup(root_stream::Lookup<'l>),
    RootForward(root_stream::Forward<'l>),
    /// The answer and its declared type, shared with the route.
    Value(Value, Arc<str>),
    /// The host already registered this object. Its interned key needs encoding.
    Registration(block_items::Registration, Value),
    /// The exact fresh codec owns these references for its Java lifetime.
    StreamCodec(Value, Arc<str>, StreamCaptures<'l>),
    /// Link a verified builder or immutable registration after normal encoding.
    Attachment(
        Value,
        Arc<str>,
        u64,
        fabric_attachment::AttachmentOutput<'l>,
    ),
    /// FabricLoaderImpl owns these two Path objects strongly for the whole session.
    LoaderDirectory(Value, Arc<str>),
    /// An exact loader collection and its JDK representation.
    FabricModList(Value, FabricExactModList),
    /// A `PATH` origin's `toString()`, with the mod id and path. Real Fabric prints the mutable
    /// list `getPaths()` hands out, so the answer holds only while no mod has changed it.
    OriginText(Value, Arc<str>, String, String),
    /// A fresh typed json(String) answer plus the original Java argument.
    JsonConverter(Value, JObject<'l>, u64),
    /// A counted static read. Encode the ordinary #705 placeholder before
    /// checking its route for a long-lived Holder or an admitted Codec.
    CountedStaticField(Value, Arc<str>, i32),
    /// A separately counted codec factory or its separately counted default.
    CountedFloatFactory(Value, Arc<str>, bool),
    /// A fresh EnumCodec. Verify the factory and linked object after encoding.
    FromEnum(Value, Arc<str>, JObject<'l>),
    /// One of the [`final_getter_field`] MapCodecs, which need a normally constructed placeholder.
    CountedSettingsField(Value, Arc<str>, i32),
    /// Three counted registrations need fresh, independently verified results.
    CountedWeighted(Value, JObject<'l>, u64),
    /// A `Placeholders` factory and its verified DFU instance. It makes a fresh
    /// parent product or record builder with already-counted field captures.
    CountedRecordFields(&'static str, JObject<'l>, String, u64),
    /// Still a #705 placeholder, eligible only as an unevaluated DFU capture.
    CountedEnumLookup(Value, u64),
    /// A stored field's `String` (`Route::stored_string`) read through route `route` on the
    /// handle `receiver` (0 for a static field): encoded by `State::stored_string`.
    Stored {
        text: String,
        receiver: i64,
        route: i32,
    },
    PlayerUuid {
        receiver: i64,
        bits: u128,
    },
    StoredDouble {
        value: f64,
        receiver: i64,
        route: i32,
    },
    Imc(ImcRead<'l>),
    /// Read a verified enum with the session released.
    EnumProperty(block_states::EnumProperty<'l>),
    /// `StateDefinition.getPossibleStates()`: a verified definition and its Java object.
    PossibleStates(Value, JObject<'l>),
    BlockRecord(block_records::Read),
    Equipment(equipment::Call<'l>),
    WoodBuilder(wood_builders::Call<'l>),
    /// JVM-owned item values (`item_values.rs`), run with the state released.
    ItemValue(item_values::Call<'l>),
    /// A mod's own `Holder$Reference` (`holder_references.rs`), run with the state released.
    HolderReference(holder_references::Call<'l>),
    /// The first read of `BeaconBlockEntity.BEACON_EFFECTS` (`beacon_effects.rs`), made from the
    /// `MobEffects` getters with the state released.
    BeaconEffects,
    /// A built-in registry's registration lookup (`registration_lookup.rs`), made through its own
    /// constructor route with the state released.
    RegistrationLookup(registration_lookup::Call<'l>),
    /// Calls a builder's own routes, and a mod's handler, with the state released.
    AttributeBuilder(attribute_builders::Call<'l>),
    /// A `StatePropertiesPredicate` builder or its product (`state_predicates.rs`), made through
    /// their own constructor routes with the state released.
    StatePredicate(state_predicates::Call),
    /// `EntityTypeTest.forClass` or its product's `tryCast` (`entity_type_matchers.rs`), run with
    /// the state released.
    EntityTypeTest(entity_type_matchers::Call<'l>),
    /// A mod's own `PoiType`, or a call of `PoiTypes` or `PoiHelper` (`poi_types.rs`), run with the
    /// state released.
    PoiType(poi_types::Call<'l>),
    /// `setDirty()` on a mod's own `SavedData` (`saved_data_flags.rs`), run released.
    SavedData(saved_data_flags::Call<'l>),
    /// A mod's own `SavedDataType` (`saved_data_types.rs`), run with the state released.
    SavedDataType(saved_data_types::Call<'l>),
    /// `SynchedEntityData.defineId` and its accessor (`entity_data.rs`), run released.
    EntityData(entity_data::Call<'l>),
    /// `VoxelShape.forAllBoxes`: the mod's consumer, run with the state released.
    VoxelShape(voxel_shapes::Call<'l>),
    /// `ModConfigSpec.Builder#configure(Function)`: runs the mod's Java `Function` on HotSpot
    /// with the state released, calls `builder.build()`, and returns `Pair.of(left, spec)`.
    ConfigureSpec(ConfigureSpec<'l>),
    /// A cached per-session Java object already materialized and pinned in `State`.
    GlobalObject(JObject<'l>),
    /// Counted static field alongside its original canonical host value, with its route.
    StreamLeaf(Value, Arc<str>, Value, i32),
    /// A lookup factory or dyed item consumer which must run without the state borrow.
    Transfer(transfer::Call<'l>),
    /// Static `final` DFU `Codec`/`MapCodec` field to materialize via `DfuCodecs.build` with the
    /// bridge lock released, then pin in `State::dfu_static_codecs`.
    DfuStaticCodec {
        owner: String,
        name: String,
    },
    /// JVM-side DFU codec factory call to run via `DfuCodecs` with the bridge lock released.
    DfuCodecCall(DfuCodecCallOp<'l>),
    /// An interned `String` constant's text (`Route::interned_string`): encoded by
    /// `String#intern`, so it is the JVM's one canonical object for that text.
    Interned(String),
    /// `Commands.literal`/`argument` (`Route::brigadier_builder`): Brigadier's own builder,
    /// made with the state released.
    Brigadier(BrigadierBuild<'l>),
}

/// A vanilla `Commands` builder call, answered as vanilla does: Brigadier's own static factory on
/// the mod's own operands (H10 in-game round 4). Brigadier is a library on the JVM's class path,
/// so its builder, and the tree a dispatcher builds from it, are the real ones.
pub(crate) struct BrigadierBuild<'l> {
    builder: routes::BrigadierBuilder,
    operands: Vec<JObject<'l>>,
}

impl<'l> BrigadierBuild<'l> {
    fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let (class, name, descriptor) = self.builder.factory();
        let args: Vec<JValue<'_, '_>> = self.operands.iter().map(JValue::Object).collect();
        Ok(env
            .call_static_method(class, name, descriptor, &args)?
            .l()?)
    }
}

/// The JVM's interned `String` for `text`: the object every `ldc` of that literal resolves to.
fn intern_string<'l>(env: &mut JNIEnv<'l>, text: &str) -> Result<JObject<'l>, Fail> {
    let fresh: JObject<'l> = env.new_string(text)?.into();
    let interned = env
        .call_method(&fresh, "intern", "()Ljava/lang/String;", &[])?
        .l()?;
    env.delete_local_ref(fresh)?;
    Ok(interned)
}

const STRING_REPRESENTABLE: &str = "net/minecraft/util/StringRepresentable";
const FRESH_ENUM_CODEC: &str = "net/minecraft/util/StringRepresentable$EnumCodec";
const FROM_ENUM: &str =
    "(Ljava/util/function/Supplier;)Lnet/minecraft/util/StringRepresentable$EnumCodec;";

/// A route's answer, ready to encode. `receiver` is the handle the call read (0 for a static
/// field) when a stored field or an exact loader list needs it.
fn produced<'l>(
    state: &mut State,
    route: &Route,
    id: i32,
    receiver: Option<i64>,
    answer: Value,
) -> Produced<'l> {
    if state.loader_exact
        && route.kind == RouteKind::Virtual
        && matches!(
            route.member.name.as_str(),
            "getAllMods" | "getContainedMods"
        )
        && let Some(value) = receiver.and_then(|h| state.handles.get(h))
        && let Some(entries) =
            state
                .backend
                .host()
                .fabric_exact_mod_list(&route.member, value, &answer)
    {
        return Produced::FabricModList(answer, entries);
    }
    // One immediately adjacent record registration may retain these two
    // unknown results. Keep the underlying producers separately counted.
    if route.kind == RouteKind::Static
        && matches!(
            route.member.owner.as_str(),
            "net/minecraft/util/valueproviders/FloatProviders"
                | "net/minecraft/util/valueproviders/ConstantFloat"
        )
        && matches!(&answer, Value::Host(h) if h.kind() == HostKind::UnknownValue
            && h.key() == placeholder_key(&route.member))
        && state.pinned_fabric_surface()
        && let Some(method) = state.facts.try_member(id as usize)
        && method.owner == route.member.owner
        && method.name == route.member.name
        && method.desc == route.member.descriptor
        && !method.field
        && method.is_static
        && matches!(
            (method.owner, method.name, method.desc),
            (
                "net/minecraft/util/valueproviders/FloatProviders",
                "codec",
                "(FF)Lcom/mojang/serialization/Codec;"
            ) | (
                "net/minecraft/util/valueproviders/ConstantFloat",
                "of",
                "(F)Lnet/minecraft/util/valueproviders/ConstantFloat;"
            )
        )
    {
        return Produced::CountedFloatFactory(
            answer,
            Arc::clone(&route.result),
            method.name == "codec",
        );
    }

    if route.kind == RouteKind::StaticField
        && (matches!(
            route.member.descriptor.as_str(),
            "Lcom/mojang/serialization/Codec;"
                | "Lnet/minecraft/core/Holder;"
                | "Lnet/minecraft/core/component/DataComponentMap;"
        ) || matches!(
            (
                route.member.owner.as_str(),
                route.member.name.as_str(),
                route.member.descriptor.as_str(),
            ),
            MANIPULATORS | ANY_FUEL_INSTANCE
        ))
        && matches!(&answer, Value::Host(h) if h.kind() == HostKind::UnknownValue
            && h.key() == placeholder_key(&route.member))
    {
        return Produced::CountedStaticField(answer, Arc::clone(&route.result), id);
    }
    if route.kind == RouteKind::StaticField
        && final_getter_field(
            &route.member.owner,
            &route.member.name,
            &route.member.descriptor,
        )
        && matches!(&answer, Value::Host(h) if h.kind() == HostKind::UnknownValue
            && h.key() == placeholder_key(&route.member))
    {
        return Produced::CountedSettingsField(answer, Arc::clone(&route.result), id);
    }
    // The same HostKind also represents arbitrary paths and fresh legacy Files.
    // Only the two loader getters and the client's final field establish this
    // lifetime, regardless of path text.
    if matches!(&answer, Value::Host(h) if h.kind() == HostKind::Path)
        && route.kind == RouteKind::InstanceField
        && route.member.owner == "net/minecraft/client/Minecraft"
        && route.member.name == "gameDirectory"
        && route.member.descriptor == "Ljava/io/File;"
    {
        return Produced::LoaderDirectory(answer, Arc::clone(&route.result));
    }
    if matches!(&answer, Value::Host(h) if h.kind() == HostKind::Path)
        && route.kind == RouteKind::Virtual
        && route.member.descriptor == "()Ljava/nio/file/Path;"
        && matches!(route.member.name.as_str(), "getGameDir" | "getConfigDir")
        && matches!(
            route.member.owner.as_str(),
            "net/fabricmc/loader/api/FabricLoader"
                | "net/fabricmc/loader/FabricLoader"
                | "net/fabricmc/loader/impl/FabricLoaderImpl"
        )
    {
        return Produced::LoaderDirectory(answer, Arc::clone(&route.result));
    }
    if let Value::Host(uuid) = &answer
        && uuid.kind() == HostKind::Uuid
        && route.kind == RouteKind::Virtual
        && route.member.name == "getUUID"
        && route.member.descriptor == "()Ljava/util/UUID;"
        && let Some(receiver) = receiver
        && let Some(Value::Host(player)) = state.handles.get(receiver)
        && player.kind() == HostKind::GameEntity
        && player.canonical()
        && let Some((bits, _)) = player_key_life(player.key())
        && player_identity::matches_uuid(bits, uuid.key())
    {
        return Produced::PlayerUuid { receiver, bits };
    }
    match (route.stored_string, route.stored_double, receiver, answer) {
        (_, _, _, Value::Ref(Some(text))) if route.interned_string => Produced::Interned(text),
        (true, _, Some(receiver), Value::Ref(Some(text))) => Produced::Stored {
            text,
            receiver,
            route: id,
        },
        (_, true, Some(receiver), Value::Float(value)) => Produced::StoredDouble {
            value,
            receiver,
            route: id,
        },
        (_, _, _, answer) => Produced::Value(answer, Arc::clone(&route.result)),
    }
}

/// A `ModConfigSpec.Builder#configure(Function)` call: matches NeoForge 26.3.0.101's bytecode
/// (`T o = consumer.apply(this); return Pair.of(o, this.build());`) on HotSpot so the mod's own
/// Java callback constructs its real config object on HotSpot rather than inside the interpreter.
pub(crate) struct ConfigureSpec<'l> {
    builder: JObject<'l>,
    consumer: JObject<'l>,
}

impl<'l> ConfigureSpec<'l> {
    pub(crate) fn new(builder: JObject<'l>, consumer: JObject<'l>) -> Self {
        Self { builder, consumer }
    }

    fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        if self.consumer.is_null() {
            return Err(null_receiver());
        }
        let pair_cls = match env.find_class("org/apache/commons/lang3/tuple/Pair") {
            Ok(cls) => cls,
            Err(_) => {
                let _ = env.exception_clear();
                return Err(Fail::Refuse(
                    "org/apache/commons/lang3/tuple/Pair unavailable".into(),
                ));
            }
        };
        let left = env
            .call_method(
                &self.consumer,
                "apply",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Object(&self.builder)],
            )?
            .l()?;
        let spec = env
            .call_method(
                &self.builder,
                "build",
                "()Lnet/neoforged/neoforge/common/ModConfigSpec;",
                &[],
            )?
            .l()?;
        let pair = env
            .call_static_method(
                &pair_cls,
                "of",
                "(Ljava/lang/Object;Ljava/lang/Object;)Lorg/apache/commons/lang3/tuple/Pair;",
                &[JValue::Object(&left), JValue::Object(&spec)],
            )?
            .l()?;
        env.delete_local_ref(left)?;
        env.delete_local_ref(spec)?;
        env.delete_local_ref(pair_cls)?;
        Ok(pair)
    }
}

/// A JVM-side DFU codec factory invocation executed on HotSpot with `STATE` released so real DFU
/// combinators and mod/shim arguments can re-enter the bridge cleanly.
pub(crate) struct DfuCodecCallOp<'l> {
    call: DfuCodecCall,
    objs: Vec<JObject<'l>>,
    ints: Vec<i32>,
    bools: Vec<bool>,
}

impl<'l> DfuCodecCallOp<'l> {
    fn from_parts(
        call: DfuCodecCall,
        objs: Vec<JObject<'l>>,
        ints: Vec<i32>,
        bools: Vec<bool>,
    ) -> Self {
        Self {
            call,
            objs,
            ints,
            bools,
        }
    }

    /// Only a direct enum ordinal getter over a dense permutation is supported.
    /// The preflight copies the array and never invokes the supplied callback.
    /// Other inputs keep the ordinary counted-call and placeholder path.
    fn supports_inputs(&mut self, env: &mut JNIEnv<'l>) -> Result<bool, Fail> {
        if let DfuCodecCall::RegistryByNameCodec { defaulted, .. } = self.call {
            let [registry] = self.objs.as_slice() else {
                return Ok(false);
            };
            return Ok(env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "exactMappedRegistry",
                    "(Ljava/lang/Object;Z)Z",
                    &[JValue::Object(registry), JValue::Bool(defaulted.into())],
                )?
                .z()?);
        }
        if self.call == DfuCodecCall::CompactList {
            // A counted codec has no name to read. Every other codec, a mod's
            // too, answers the game's calls itself.
            let [element] = self.objs.as_slice() else {
                return Ok(false);
            };
            return Ok(!env
                .call_static_method(
                    "decaf/rt/Placeholders",
                    "isPlaceholder",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(element)],
                )?
                .z()?);
        }
        if !matches!(self.call, DfuCodecCall::ByIdMapContinuous) {
            return Ok(true);
        }
        let [getter, values, strategy] = self.objs.as_mut_slice() else {
            return Err(Fail::Refuse(
                "ByIdMap.continuous expects 3 arguments".into(),
            ));
        };
        let copy = env
            .call_static_method(
                "decaf/rt/DfuCodecs",
                "ordinalSnapshot",
                "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                &[
                    JValue::Object(getter),
                    JValue::Object(values),
                    JValue::Object(strategy),
                ],
            )?
            .l()?;
        if copy.is_null() {
            return Ok(false);
        }
        env.delete_local_ref(std::mem::replace(values, copy))?;
        Ok(true)
    }

    // Keep malformed calls and unverified inputs out of the capture fields.
    fn compressed_inputs(
        &self,
        state: &mut State,
        env: &mut JNIEnv<'l>,
        has_receiver: bool,
        route: &Route,
    ) -> Result<bool, Fail> {
        if self.call != DfuCodecCall::OrCompressed {
            return Ok(true);
        }
        if has_receiver || self.objs.len() != 2 {
            return Err(Fail::Refuse(
                "expected two static orCompressed arguments".into(),
            ));
        }
        for (input, ty) in self.objs.iter().zip(&route.params) {
            if input.is_null() || !env.is_instance_of(input, "com/mojang/serialization/Codec")? {
                return Ok(false);
            }
            validate_map_reference(state, env, input, ty)?;
        }
        Ok(true)
    }

    fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        if !matches!(self.call, DfuCodecCall::HolderSet { .. }) && !self.bools.is_empty() {
            return Err(Fail::Refuse(format!(
                "unexpected boolean argument(s) for DFU factory {:?}",
                self.call
            )));
        }
        let obj = match self.call {
            DfuCodecCall::IdResolverCodec | DfuCodecCall::ByIdMapContinuous => {
                let [first, second, third] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(format!(
                        "{} expects 3 object args",
                        self.call.factory_name()
                    )));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    self.call.factory_name(),
                    "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[
                        JValue::Object(first),
                        JValue::Object(second),
                        JValue::Object(third),
                    ],
                )?
                .l()?
            }
            DfuCodecCall::FromValues => {
                let [source] = self.objs.as_slice() else {
                    return Err(Fail::Refuse("fromValues expects one supplier".into()));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "fromValues",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(source)],
                )?
                .l()?
            }
            DfuCodecCall::IdResolverCodecInt => {
                let [to_int, from_int] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "idResolverCodec(int) expects 2 object args".into(),
                    ));
                };
                let [unknown_id] = self.ints.as_slice() else {
                    return Err(Fail::Refuse(
                        "idResolverCodec(int) expects 1 int arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "idResolverCodecInt",
                    "(Ljava/lang/Object;Ljava/lang/Object;I)Ljava/lang/Object;",
                    &[
                        JValue::Object(to_int),
                        JValue::Object(from_int),
                        JValue::Int(*unknown_id),
                    ],
                )?
                .l()?
            }
            DfuCodecCall::OrCompressed => {
                let [normal, compressed] = self.objs.as_slice() else {
                    return Err(Fail::Refuse("orCompressed expects two codecs".into()));
                };
                allocate_dfu_codec(env, COMPRESSED_CODEC, Some((normal, compressed)))?
            }
            DfuCodecCall::IntRange => {
                let [min, max] = self.ints.as_slice() else {
                    return Err(Fail::Refuse("intRange expects 2 int args".into()));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "intRange",
                    "(II)Ljava/lang/Object;",
                    &[JValue::Int(*min), JValue::Int(*max)],
                )?
                .l()?
            }
            DfuCodecCall::IntProvidersCodec => {
                let [min, max] = self.ints.as_slice() else {
                    return Err(Fail::Refuse("IntProviders.codec expects 2 int args".into()));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "intProvidersCodec",
                    "(II)Ljava/lang/Object;",
                    &[JValue::Int(*min), JValue::Int(*max)],
                )?
                .l()?
            }
            DfuCodecCall::IntProvidersValidateCodec => {
                let [min, max] = self.ints.as_slice() else {
                    return Err(Fail::Refuse(
                        "IntProviders.validateCodec expects 2 int args".into(),
                    ));
                };
                let [codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "IntProviders.validateCodec expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "intProvidersValidateCodec",
                    "(IILjava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Int(*min), JValue::Int(*max), JValue::Object(codec)],
                )?
                .l()?
            }
            DfuCodecCall::Vec3iOffsetCodec => {
                let [max_offset] = self.ints.as_slice() else {
                    return Err(Fail::Refuse("Vec3i.offsetCodec expects 1 int arg".into()));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "vec3iOffsetCodec",
                    "(I)Ljava/lang/Object;",
                    &[JValue::Int(*max_offset)],
                )?
                .l()?
            }
            DfuCodecCall::NonEmptyList => {
                let [list_codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "ExtraCodecs.nonEmptyList expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "nonEmptyList",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(list_codec)],
                )?
                .l()?
            }
            DfuCodecCall::CompactList
            | DfuCodecCall::ResourceKeyCodec
            | DfuCodecCall::ResourceKeyStreamCodec
            | DfuCodecCall::TagKeyCodec
            | DfuCodecCall::TagKeyStreamCodec
            | DfuCodecCall::HashedTagKeyCodec => {
                let [operand] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(format!(
                        "{} expects 1 object arg",
                        self.call.factory_name()
                    )));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    self.call.factory_name(),
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(operand)],
                )?
                .l()?
            }
            DfuCodecCall::RegistryByNameCodec { defaulted, holder } => {
                let [registry] = self.objs.as_slice() else {
                    return Err(Fail::Refuse("byNameCodec expects a registry".into()));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    self.call.factory_name(),
                    "(Ljava/lang/Object;ZZ)Ljava/lang/Object;",
                    &[
                        JValue::Object(registry),
                        JValue::Bool(defaulted.into()),
                        JValue::Bool(holder.into()),
                    ],
                )?
                .l()?
            }
            DfuCodecCall::WeightedFromMapCodec => {
                let [map_codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "Weighted.codec(MapCodec) expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "weightedCodecFromMapCodec",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(map_codec)],
                )?
                .l()?
            }
            DfuCodecCall::WeightedFromCodec => {
                let [codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "Weighted.codec(Codec) expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "weightedCodecFromCodec",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(codec)],
                )?
                .l()?
            }
            DfuCodecCall::HolderSet { mode } => {
                if self.bools.len() > 1 {
                    return Err(Fail::Refuse(
                        "holderSetCodec expects at most 1 boolean arg".into(),
                    ));
                }
                let disallow_inline = self.bools.first().copied().unwrap_or(false);
                let null_obj = JObject::null();
                let elem = match mode {
                    routes::HolderSetMode::RegistryFixed => &null_obj,
                    routes::HolderSetMode::RegistryWithCodec | routes::HolderSetMode::Create => {
                        self.objs.get(1).ok_or_else(|| {
                            Fail::Refuse("holderSetCodec expects elementCodec arg".into())
                        })?
                    }
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "holderSetCodec",
                    "(ILjava/lang/Object;Z)Ljava/lang/Object;",
                    &[
                        JValue::Int(mode.code()),
                        JValue::Object(elem),
                        JValue::Bool(u8::from(disallow_inline)),
                    ],
                )?
                .l()?
            }
            DfuCodecCall::StreamCodecApply => {
                let [receiver, operation] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "StreamCodec.apply expects receiver and operation".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "streamCodecApply",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(receiver), JValue::Object(operation)],
                )?
                .l()?
            }
            DfuCodecCall::ByteBufList => env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "byteBufList",
                    "()Ljava/lang/Object;",
                    &[],
                )?
                .l()?,
            DfuCodecCall::ByteBufListBounded => {
                let [max_size] = self.ints.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.list(int) expects 1 int arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "byteBufListBounded",
                    "(I)Ljava/lang/Object;",
                    &[JValue::Int(*max_size)],
                )?
                .l()?
            }
            DfuCodecCall::ByteBufCollectionOp => {
                let [factory] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.collection(IntFunction) expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "byteBufCollectionOp",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(factory)],
                )?
                .l()?
            }
            DfuCodecCall::ByteBufCollectionBoundedOp => {
                let [factory] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.collection(IntFunction, int) expects 1 object arg".into(),
                    ));
                };
                let [max_size] = self.ints.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.collection(IntFunction, int) expects 1 int arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "byteBufCollectionBoundedOp",
                    "(Ljava/lang/Object;I)Ljava/lang/Object;",
                    &[JValue::Object(factory), JValue::Int(*max_size)],
                )?
                .l()?
            }
            DfuCodecCall::ByteBufFixedSizeList => {
                let [size] = self.ints.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.fixedSizeList(int) expects 1 int arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "byteBufFixedSizeList",
                    "(I)Ljava/lang/Object;",
                    &[JValue::Int(*size)],
                )?
                .l()?
            }
            DfuCodecCall::ByteBufFixedSizeCollectionOp => {
                let [factory] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.fixedSizeCollection(IntFunction, int) expects 1 object arg"
                            .into(),
                    ));
                };
                let [size] = self.ints.as_slice() else {
                    return Err(Fail::Refuse(
                        "ByteBufCodecs.fixedSizeCollection(IntFunction, int) expects 1 int arg"
                            .into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "byteBufFixedSizeCollectionOp",
                    "(Ljava/lang/Object;I)Ljava/lang/Object;",
                    &[JValue::Object(factory), JValue::Int(*size)],
                )?
                .l()?
            }
            DfuCodecCall::SinglePoolElementTemplateCodec => env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "singlePoolElementTemplateCodec",
                    "()Ljava/lang/Object;",
                    &[],
                )?
                .l()?,
            DfuCodecCall::SinglePoolElementProcessorsCodec => env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "singlePoolElementProcessorsCodec",
                    "()Ljava/lang/Object;",
                    &[],
                )?
                .l()?,
            DfuCodecCall::SinglePoolElementOverrideLiquidSettingsCodec => env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "singlePoolElementOverrideLiquidSettingsCodec",
                    "()Ljava/lang/Object;",
                    &[],
                )?
                .l()?,
            DfuCodecCall::StructurePoolElementProjectionCodec => env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "structurePoolElementProjectionCodec",
                    "()Ljava/lang/Object;",
                    &[],
                )?
                .l()?,
            DfuCodecCall::CollectionContentsPredicateCodec => {
                let [element_codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "CollectionContentsPredicate.codec expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "collectionContentsPredicateCodec",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(element_codec)],
                )?
                .l()?
            }
            DfuCodecCall::CollectionCountsEntryCodec => {
                let [element_codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "CollectionCountsPredicate$Entry.codec expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "collectionCountsEntryCodec",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(element_codec)],
                )?
                .l()?
            }
            DfuCodecCall::CollectionCountsPredicateCodec => {
                let [element_codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "CollectionCountsPredicate.codec expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "collectionCountsPredicateCodec",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(element_codec)],
                )?
                .l()?
            }
            DfuCodecCall::CollectionPredicateCodec => {
                let [element_codec] = self.objs.as_slice() else {
                    return Err(Fail::Refuse(
                        "CollectionPredicate.codec expects 1 object arg".into(),
                    ));
                };
                env.call_static_method(
                    "decaf/rt/DfuCodecs",
                    "collectionPredicateCodec",
                    "(Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Object(element_codec)],
                )?
                .l()?
            }
        };
        for o in self.objs {
            if !o.is_null() {
                let _ = env.delete_local_ref(o);
            }
        }
        if obj.is_null() && !matches!(self.call, DfuCodecCall::StreamCodecApply) {
            return Err(Fail::Refuse("DfuCodecs factory returned null".into()));
        }
        Ok(obj)
    }
}

/// An `InterModComms.getMessages` call. The queue is the host's; the
/// predicate and the stream handed back are the JVM's.
pub(crate) struct ImcRead<'l> {
    bus: horizon_native_java::neoforge_imc::ImcHandle,
    receiver: String,
    /// The mod's predicate, for the length of the native call.
    predicate: Option<JObject<'l>>,
    /// The stream of a call that has no work left.
    empty: Option<JObject<'l>>,
}

impl<'l> ImcRead<'l> {
    fn empty(stream: JObject<'l>) -> Self {
        Self {
            bus: Default::default(),
            receiver: String::new(),
            predicate: None,
            empty: Some(stream),
        }
    }

    /// Run the predicate on each pending message, take the messages it
    /// accepts and stream them as `IMCMessage` objects.
    fn stream(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        if let Some(stream) = self.empty {
            return Ok(stream);
        }
        let mut taken = Vec::new();
        for (id, method) in self.bus.pending(&self.receiver) {
            if let Some(predicate) = &self.predicate {
                let matches = env.with_local_frame(4, |env| {
                    let name = match &method {
                        Some(name) => JObject::from(env.new_string(name)?),
                        None => JObject::null(),
                    };
                    env.call_method(
                        predicate,
                        "test",
                        "(Ljava/lang/Object;)Z",
                        &[(&name).into()],
                    )?
                    .z()
                })?;
                if !matches {
                    continue;
                }
            }
            taken.push(id);
        }
        let messages = self.bus.take_messages(&self.receiver, &taken);
        let array = env.new_object_array(
            i32::try_from(messages.len())
                .map_err(|_| Fail::Refuse("too many IMC messages".into()))?,
            "java/lang/Object",
            JObject::null(),
        )?;
        for (index, value) in messages.into_iter().enumerate() {
            let object = retrying(env, |state, env| {
                state.encode_value(
                    env,
                    value.clone(),
                    "Lnet/neoforged/fml/InterModComms$IMCMessage;",
                )
            })
            .map_err(|fail| match fail {
                Fail::Refuse(text) => Fail::Refuse(format!("IMC message: {text}")),
                other => other,
            })?;
            env.set_object_array_element(&array, index as i32, &object)?;
            env.delete_local_ref(object)?;
        }
        Ok(env
            .call_static_method(
                "java/util/Arrays",
                "stream",
                "([Ljava/lang/Object;)Ljava/util/stream/Stream;",
                &[(&array).into()],
            )?
            .l()?)
    }
}

const WEIGHTED_LIST: &str = "net/minecraft/util/random/WeightedList";
const WEIGHTED_BUILDER: &str = "net/minecraft/util/random/WeightedList$Builder";
const WEIGHTED_BUILDER_CALL: &str = "net/minecraft/util/random/WeightedList#builder()Lnet/minecraft/util/random/WeightedList$Builder;";
const WEIGHTED_BUILD_CALL: &str = "net/minecraft/util/random/WeightedList$Builder#build()Lnet/minecraft/util/random/WeightedList;";
const WEIGHTED_CODEC_CALL: &str = "net/minecraft/util/random/WeightedList#codec(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
const WEIGHTED_ELEMENTS_CALL: &str = "net/minecraft/util/random/WeightedList#codec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
const WEIGHTED_NONEMPTY_CALL: &str = "net/minecraft/util/random/WeightedList#nonEmptyCodec(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
const CLIMATE_LIST: &str = "net/minecraft/world/level/biome/Climate$ParameterList";
const CLIMATE_LIST_CALL: &str = "net/minecraft/world/level/biome/Climate$ParameterList#codec(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
const CONTEXT_INT_PROVIDERS: &str =
    "net/minecraft/world/level/storage/loot/providers/number/ints/ContextIntProviders";
const CONTEXT_FLOAT_PROVIDERS: &str =
    "net/minecraft/world/level/storage/loot/providers/number/floats/ContextFloatProviders";
const INCLUSIVE_RANGE: &str = "net/minecraft/util/InclusiveRange";
const INCLUSIVE_RANGE_CALL: &str = "net/minecraft/util/InclusiveRange#codec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
const CONDITIONAL_EFFECT: &str = "net/minecraft/world/item/enchantment/ConditionalEffect";
const CONDITIONAL_EFFECT_CALL: &str = "net/minecraft/world/item/enchantment/ConditionalEffect#codec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
const SINGLE_ITEM_RECIPE: &str = "net/minecraft/world/item/crafting/SingleItemRecipe";
const SIMPLE_RECIPE_CALL: &str = "net/minecraft/world/item/crafting/SingleItemRecipe#simpleMapCodec(Lnet/minecraft/world/item/crafting/SingleItemRecipe$Factory;)Lcom/mojang/serialization/MapCodec;";
const COMPACT_LIST_CALL: &str = "net/minecraft/util/ExtraCodecs#compactListCodec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
const FIXED_HOLDER_CALL: &str = "net/minecraft/core/registries/codec/RegistryCodecs#holder(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;";
const NONEMPTY_HOLDER_SET_CALL: &str = "net/minecraft/util/ExtraCodecs#nonEmptyHolderSet(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
const WEIGHTED_ELEMENTS_DESC: &str =
    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";

/// Each counted result gets its own placeholder. Sharing the codec result
/// with an arbitrary codec argument could let that argument through.
fn weighted_method(route: &Route) -> bool {
    matches!(
        (
            route.member.owner.as_str(),
            route.member.name.as_str(),
            route.member.descriptor.as_str()
        ),
        (
            WEIGHTED_LIST,
            "codec",
            "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;"
                | WEIGHTED_ELEMENTS_DESC
        ) | (
            WEIGHTED_LIST,
            "nonEmptyCodec",
            "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;"
        ) | (
            CLIMATE_LIST,
            "codec",
            "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;"
        ) | (
            INCLUSIVE_RANGE | CONDITIONAL_EFFECT,
            "codec",
            WEIGHTED_ELEMENTS_DESC
        ) | (
            SINGLE_ITEM_RECIPE,
            "simpleMapCodec",
            "(Lnet/minecraft/world/item/crafting/SingleItemRecipe$Factory;)Lcom/mojang/serialization/MapCodec;"
        ) | (
            "net/minecraft/core/registries/codec/RegistryCodecs",
            "holder",
            "(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/util/ExtraCodecs",
            "compactListCodec" | "nonEmptyHolderSet",
            WEIGHTED_ELEMENTS_DESC
        ) | (
            WEIGHTED_LIST,
            "builder",
            "()Lnet/minecraft/util/random/WeightedList$Builder;"
        ) | (
            WEIGHTED_BUILDER,
            "build",
            "()Lnet/minecraft/util/random/WeightedList;"
        )
    )
}

/// Generate the ordinary #705 result outside the state borrow. A final
/// WeightedList is marked by identity and bound to its original UnknownValue.
fn weighted_placeholder<'l>(
    env: &mut JNIEnv<'l>,
    answer: Value,
    source: JObject<'l>,
    epoch: u64,
) -> Result<JObject<'l>, Fail> {
    let Value::Host(handle) = &answer else {
        return Err(Fail::Jni);
    };
    let call = placeholder_member(handle.key());
    let key = env.new_string(handle.key())?;
    let member = env.new_string(&call)?;
    let object = env
        .call_static_method(
            "decaf/rt/Placeholders",
            "makeWeighted",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;J)Ljava/lang/Object;",
            &[
                JValue::Object(&key),
                JValue::Object(&member),
                JValue::Object(&source),
                JValue::Long(epoch as i64),
            ],
        )?
        .l()?;
    if object.is_null() {
        return Err(Fail::Placeholder(call));
    }
    with_active_state(|state| {
        if FACTS_EPOCH.load(Ordering::Acquire) != epoch {
            return Err(Fail::Placeholder(call));
        }
        let answer = state.checked_output(answer)?;
        state.adopt(env, &object, answer)?;
        Ok(())
    })?;
    Ok(object)
}

const SETTINGS_OWNER: &str =
    "net/minecraft/world/level/levelgen/structure/Structure$StructureSettings";

/// The static MapCodec fields whose counted read may be captured by DFU's final `forGetter`.
/// 26.3 stores the two recipe fields once, in straight-line initializers (javap):
/// `CraftingBookInfo.<clinit>` 0..14 the `RecordCodecBuilder.mapCodec` result of
/// `Recipe$BookInfo.mapCodec`, and `ShapedRecipePattern.<clinit>` 0..16 a `MapCodec.flatXmap`
/// result. Both are non-null, and no `MapCodec` can override `forGetter`.
fn final_getter_field(owner: &str, name: &str, descriptor: &str) -> bool {
    descriptor == "Lcom/mojang/serialization/MapCodec;"
        && matches!(
            (owner, name),
            (SETTINGS_OWNER, "CODEC")
                | (
                    "net/minecraft/world/item/crafting/CraftingRecipe$CraftingBookInfo"
                        | "net/minecraft/world/item/crafting/ShapedRecipePattern",
                    "MAP_CODEC"
                )
        )
}

/// The ordinary #705 MapCodec plan rejects a mutable superclass and a final
/// method. Only these already-counted static routes may install a normally built
/// placeholder with the pinned final forGetter. No class loading or parent
/// constructor runs while borrowing bridge state.
fn prepare_settings_placeholder(env: &mut JNIEnv, route: i32, answer: &Value) -> Result<(), Fail> {
    let Value::Host(unknown) = answer else {
        return Err(Fail::Jni);
    };
    let key = unknown.key();
    let epoch = with_active_state(|state| {
        if !state.facts.pinned_fabric_surface()
            || !state.routes.uses_facts(&state.facts)
            || !state.facts.try_member(route as usize).is_some_and(|field| {
                field.field
                    && field.is_static
                    && final_getter_field(field.owner, field.name, field.desc)
                    // A Mixin that could change the store leaves the read refused.
                    // Settings predate this gate and keep their admission.
                    && (field.owner == SETTINGS_OWNER
                        || state
                            .backend
                            .host()
                            .game_static_exact(field.owner, field.name, field.desc))
            })
        {
            return Err(Fail::Placeholder(placeholder_member(key)));
        }
        if let Some(id) = state.handles.id(answer) {
            if state.handles.java_origin(id) || !state.session_pins.contains_key(&id) {
                return Err(Fail::Placeholder(placeholder_member(key)));
            }
            return Ok(None);
        }
        Ok(Some(FACTS_EPOCH.load(Ordering::Acquire)))
    })?;
    let Some(epoch) = epoch else {
        return Ok(());
    };
    let j_key = env.new_string(key)?;
    let j_call = env.new_string(placeholder_member(key))?;
    let object = env
        .call_static_method(
            "decaf/rt/Placeholders",
            "makeCountedMapCodec",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&j_key), JValue::Object(&j_call)],
        )?
        .l()?;
    if object.is_null() {
        return Err(Fail::Placeholder(placeholder_member(key)));
    }
    with_active_state(|state| {
        if FACTS_EPOCH.load(Ordering::Acquire) != epoch || state.handles.id(answer).is_some() {
            return Err(Fail::Placeholder(placeholder_member(key)));
        }
        let id = state.adopt(env, &object, answer.clone())?;
        state.pin_for_session(env, id, &object)
    })
}

/// A native that answers with a reference. The call runs exactly once, so
/// its side effects happen once. Encoding the answer may have to let a class
/// initializer run, and only that encoding is retried.
fn native_object<'l>(
    env: &mut JNIEnv<'l>,
    site: impl FnOnce(&State) -> String,
    call: impl Fn(&mut State, &mut JNIEnv<'l>) -> Result<Produced<'l>, Fail>,
) -> jobject {
    let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
    let out = worker_boundary(env, std::ptr::null_mut(), |env| {
        let mut stream = None;
        let mut attachment = None;
        let mut float_factory = None;
        let produced = retrying(env, call).and_then(|produced| {
            block_item_put::write_rows(env)?;
            Ok(produced)
        });
        let (answer, ty, pin, counted_static_field) = match produced {
            Ok(Produced::FromEnum(value, ty, supplier)) => {
                if !env
                    .get_static_field("decaf/rt/sandbox/Rewrite", "GUARDED", "Z")
                    .and_then(|v| v.z())
                    .unwrap_or(false)
                {
                    native_failure(env, Fail::Refuse("unguarded enum factory".into()), site);
                    return std::ptr::null_mut();
                }
                // Initializing a shim can retry encoding. Invoke the supplier only
                // once, outside both the retry loop and the session lock.
                let object = retrying(env, |state, env| {
                    let object = state.encode_value(env, value.clone(), &ty)?;
                    let Some(id) = state.handles.id(&value) else {
                        return Err(Fail::Refuse("unlinked enum codec".into()));
                    };
                    let bound = state.object_for(env, id)?;
                    if state.handles.java_origin(id) || !env.is_same_object(&bound, &object)? {
                        return Err(Fail::Refuse("invalid enum codec origin".into()));
                    }
                    Ok(object)
                });
                return match object.and_then(|object| {
                    env.call_static_method(
                        "decaf/rt/Carriers",
                        "initializeEnum",
                        "(Ljava/lang/Object;Ljava/lang/Object;)V",
                        &[JValue::Object(&object), JValue::Object(&supplier)],
                    )?;
                    Ok(object)
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::Value(answer, ty)) => (answer, ty, false, None),
            Ok(Produced::Registration(registration, answer)) => {
                match registration.finish(env, answer) {
                    Ok((answer, ty)) => (answer, ty, false, None),
                    Err(fail) => {
                        native_failure(env, fail, site);
                        return std::ptr::null_mut();
                    }
                }
            }
            Ok(Produced::LoaderDirectory(answer, ty)) => (answer, ty, true, None),
            Ok(Produced::OriginText(answer, ty, id, path)) => {
                let checked = retrying(env, |state, env| {
                    let text = state.origin_paths(env, Upcall::OriginPathsIntact, &id, &path)?;
                    Ok(env.delete_local_ref(text)?)
                });
                if let Err(fail) = checked {
                    native_failure(env, fail, encoding_site);
                    return std::ptr::null_mut();
                }
                (answer, ty, false, None)
            }
            Ok(Produced::FabricModList(answer, entries)) => {
                return match retrying(env, |state, env| {
                    state.encode_fabric_mod_list(env, &answer, &entries)
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::CountedStaticField(answer, ty, id)) => (answer, ty, false, Some(id)),
            Ok(Produced::CountedFloatFactory(answer, ty, codec)) => {
                float_factory = Some(codec);
                (answer, ty, false, None)
            }
            Ok(Produced::CountedWeighted(answer, source, epoch)) => {
                return match weighted_placeholder(env, answer, source, epoch) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::CountedSettingsField(answer, ty, id)) => {
                if let Err(fail) = prepare_settings_placeholder(env, id, &answer) {
                    native_failure(env, fail, encoding_site);
                    return std::ptr::null_mut();
                }
                // Normal encoding rechecks the declared type and reuses the
                // placeholder bound to the original counted value.
                (answer, ty, false, None)
            }
            Ok(Produced::Attachment(answer, ty, session, output)) => {
                attachment = Some((session, output));
                (answer, ty, false, None)
            }
            Ok(Produced::StreamCodec(answer, ty, captures)) => {
                stream = Some(captures);
                (answer, ty, false, None)
            }
            Ok(Produced::JsonConverter(answer, prefix, session)) => {
                return match retrying(env, |state, env| {
                    if session != state.session_id {
                        return Err(Fail::Refuse("stale file converter factory".into()));
                    }
                    let value = state.checked_output(answer.clone())?;
                    state.encode_single(env, value, file_to_id::DESC, false, Some(&prefix))
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::Stored {
                text,
                receiver,
                route,
            }) => {
                return match retrying(env, |state, env| {
                    state.stored_string(env, &text, receiver, route)
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::PlayerUuid { receiver, bits }) => {
                return match retrying(env, |state, env| state.player_uuid(env, receiver, bits)) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::StoredDouble {
                value,
                receiver,
                route,
            }) => {
                return match retrying(env, |state, env| {
                    state.stored_double(env, value, receiver, route)
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::Interned(text)) => {
                return match intern_string(env, &text) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::Equipment(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::WoodBuilder(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::EntityTypeTest(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::StatePredicate(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::AttributeBuilder(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::RegistrationLookup(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::BeaconEffects) => {
                return match beacon_effects::first_read(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::HolderReference(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::SavedData(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::SavedDataType(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::PoiType(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::ItemValue(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::EntityData(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::VoxelShape(call)) => {
                return match call.run(env) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::BlockRecord(read)) => {
                return match read.run(env) {
                    Ok(record) => record.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::EnumProperty(read)) => match read.run(env) {
                Ok((answer, ty)) => (answer, ty, false, None),
                Err(fail) => {
                    native_failure(env, fail, site);
                    return std::ptr::null_mut();
                }
            },
            // The predicate is mod code and may call into the bridge, so the
            // read finishes here with the state released.
            Ok(Produced::Imc(read)) => {
                return match read.stream(env) {
                    Ok(stream) => stream.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::RootForward(lookup)) => {
                return match lookup.run(env) {
                    Ok(pair) => pair.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::RootLookup(lookup)) => {
                return match lookup.run(env) {
                    Ok(pair) => pair.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::ConfigureSpec(cfg)) => {
                return match cfg.run(env) {
                    Ok(pair) => pair.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::CountedRecordFields(factory, instance, key, session)) => {
                let mut build = || -> Result<JObject<'l>, Fail> {
                    let j_key = env.new_string(&key)?;
                    let j_call = env.new_string(placeholder_member(&key))?;
                    let result = env.call_static_method(
                        "decaf/rt/Placeholders",
                        factory,
                        "(Ljava/lang/Object;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
                        &[JValue::Object(&instance), JValue::Object(&j_key), JValue::Object(&j_call)],
                    )?.l()?;
                    with_active_state(|state| {
                        if state.session_id != session || result.is_null() {
                            return Err(Fail::Placeholder(placeholder_member(&key)));
                        }
                        Ok(result)
                    })
                };
                return match build() {
                    Ok(product) => product.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::CountedEnumLookup(answer, session)) => {
                return match retrying(env, |state, env| {
                    if state.session_id != session
                        || !state.facts.pinned_fabric_surface()
                        || !state.routes.uses_facts(&state.facts)
                        || placeholder_call(&answer).as_deref() != Some(INDEX_LOOKUP_MEMBER)
                    {
                        return Err(Fail::Placeholder(INDEX_LOOKUP_MEMBER.into()));
                    }
                    let value = state.checked_output(answer.clone())?;
                    state.encode_placeholder(env, value, "Ljava/util/function/ToIntFunction;", true)
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::GlobalObject(obj)) => return obj.into_raw(),
            Ok(Produced::PossibleStates(definition, recv)) => {
                return match retrying(env, |state, env| {
                    state.possible_states(env, &definition, &recv)
                }) {
                    Ok(list) => list.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::StreamLeaf(answer, ty, leaf, route)) => {
                return match retrying(env, |state, env| {
                    let object = state.encode_value(env, answer.clone(), &ty)?;
                    // CompoundTag.CODEC is also a deferred DFU operand, as before.
                    state.admit_counted_static_field(env, route, &answer, &object)?;
                    state.retain_stream_leaf(env, &answer, &object, &leaf)?;
                    Ok(object)
                }) {
                    Ok(object) => object.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::Transfer(call)) => {
                return match call.run(env) {
                    Ok(obj) => obj.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::DfuStaticCodec { owner, name }) => {
                let built = (|| -> Result<JObject<'l>, Fail> {
                    let j_owner = env.new_string(&owner)?;
                    let j_name = env.new_string(&name)?;
                    let obj = env
                        .call_static_method(
                            "decaf/rt/DfuCodecs",
                            "build",
                            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
                            &[JValue::Object(&j_owner), JValue::Object(&j_name)],
                        )?
                        .l()?;
                    env.delete_local_ref(j_owner)?;
                    env.delete_local_ref(j_name)?;
                    if obj.is_null() {
                        return Err(Fail::Refuse(format!(
                            "DfuCodecs.build({owner}, {name}) returned null"
                        )));
                    }
                    let global = env.new_global_ref(&obj)?;
                    let canonical = with_active_state(|s| {
                        let entry = s.dfu_static_codecs.entry((owner, name)).or_insert(global);
                        Ok(env.new_local_ref(entry.as_obj())?)
                    })?;
                    env.delete_local_ref(obj)?;
                    Ok(canonical)
                })();
                return match built {
                    Ok(obj) => obj.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Ok(Produced::DfuCodecCall(op)) => {
                return match op.run(env) {
                    Ok(obj) => obj.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            // Brigadier's own factory: a Java exception it throws (a null name) goes to the mod.
            Ok(Produced::Brigadier(build)) => {
                return match build.run(env) {
                    Ok(builder) => builder.into_raw(),
                    Err(fail) => {
                        native_failure(env, fail, encoding_site);
                        std::ptr::null_mut()
                    }
                };
            }
            Err(fail) => {
                native_failure(env, fail, site);
                return std::ptr::null_mut();
            }
        };
        match retrying(env, |state, env| {
            if let Some((session, _)) = &attachment
                && *session != state.session_id
            {
                return Err(Fail::Refuse("stale Fabric attachment".into()));
            }
            let object = state.encode_value(env, answer.clone(), &ty)?;
            if let Some((_, output)) = &attachment {
                output.install(state, env, &object)?;
            }
            if let Some(codec) = float_factory
                && state.pinned_fabric_surface()
                && let Some(id) = state.handles.id(&answer)
                && !state.handles.java_origin(id)
                && !object.is_null()
            {
                let bound = state.object_for(env, id)?;
                let same = env.is_same_object(&bound, &object)?;
                env.delete_local_ref(bound)?;
                if same {
                    env.call_static_method(
                        "decaf/rt/DfuCodecs",
                        "observeFloatFactory",
                        "(Ljava/lang/Object;JZ)V",
                        &[
                            JValue::Object(&object),
                            JValue::Long(FACTS_EPOCH.load(Ordering::Acquire) as i64),
                            JValue::Bool(codec.into()),
                        ],
                    )?;
                }
            }

            if let Some(route) = counted_static_field {
                state.admit_counted_static_field(env, route, &answer, &object)?;
            }
            if let Some(captures) = &stream {
                captures.install(env, &object)?;
            }
            if pin {
                let id = state.handles.id(&answer).ok_or_else(|| {
                    Fail::Refuse("loader directory has no bridge identity".into())
                })?;
                state.pin_for_session(env, id, &object)?;
            }
            Ok(object)
        }) {
            Ok(object) => object.into_raw(),
            Err(fail) => {
                native_failure(env, fail, encoding_site);
                std::ptr::null_mut()
            }
        }
    });
    if let Some(t0) = t0 {
        crate::scale::bridge_prof::record_upcall(t0.elapsed().as_nanos() as u64);
    }
    out
}

/// Where a failure to encode an answer is reported.
fn encoding_site(_: &State) -> String {
    "encoding an answer".to_owned()
}

/// The state lock drains in-flight JNI work at shutdown. The successful
/// path releases it immediately after producing the answer.
fn native_call<'l, T: Copy>(
    env: &mut JNIEnv<'l>,
    fallback: T,
    site: impl FnOnce(&State) -> String,
    body: impl Fn(&mut State, &mut JNIEnv<'l>) -> Result<T, Fail>,
) -> T {
    let t0 = crate::scale::bridge_prof::enabled().then(std::time::Instant::now);
    let out = worker_boundary(env, fallback, |env| match retrying(env, body) {
        Ok(answer) => answer,
        Err(fail) => {
            native_failure(env, fail, site);
            fallback
        }
    });
    if let Some(t0) = t0 {
        crate::scale::bridge_prof::record_upcall(t0.elapsed().as_nanos() as u64);
    }
    out
}

/// The Java object for a host value, for Rust code that holds no bridge borrow:
/// the NeoForge constructor arguments and the tick bench's level.
pub fn java_for(env: &mut JNIEnv<'_>, value: Value, ty: &str) -> Option<GlobalRef> {
    java_for_or_why(env, value, ty).ok()
}

/// [`java_for`], with why the value can't cross when it can't (H10 in-game round 3: an
/// embedder's listener failure says which bridge rule refused its argument).
pub fn java_for_or_why(env: &mut JNIEnv<'_>, value: Value, ty: &str) -> Result<GlobalRef, String> {
    let obj = retrying(env, |s, env| s.encode_value(env, value.clone(), ty))
        .map_err(|fail| format!("{fail:?}"))?;
    env.new_global_ref(obj).map_err(|error| error.to_string())
}

/// The host value a JVM object stands for, when the bridge linked it to one: an object it
/// handed out for a host answer (a vanilla argument type, a permission check), or one a call
/// already handed it. `None` for an object the bridge never saw (a mod's own lambda,
/// Brigadier's own objects), and for null: no value is minted for it (H10 in-game round 4, the
/// command tree's walk).
pub fn linked_value(env: &mut JNIEnv<'_>, object: &JObject<'_>) -> Result<Option<Value>, String> {
    if object.is_null() {
        return Ok(None);
    }
    retrying(env, |state, env| {
        match state.upcall(env, Upcall::Describe, &[JValue::Object(object).as_jni()])? {
            Answer::Long(code) if code >= 0 => Ok(state.handles.get(code).cloned()),
            Answer::Long(_) => Ok(None),
            Answer::Object(_) => Err(Fail::Jni),
        }
    })
    .map_err(|fail| format!("{fail:?}"))
}

#[cold]
#[inline(never)]
fn native_failure(env: &mut JNIEnv, fail: Fail, site: impl FnOnce(&State) -> String) {
    match fail {
        Fail::NullRegistry | Fail::NullRegistryTest => {
            // The bridge borrow has ended. Leave the helper's exception pending.
            let helper = if matches!(fail, Fail::NullRegistryTest) {
                "throwNullRegistryTest"
            } else {
                "throwNullRegistry"
            };
            if !matches!(
                env.call_static_method("decaf/rt/DfuCodecs", helper, "()V", &[]),
                Err(jni::errors::Error::JavaException)
            ) {
                reject(env, Fail::Jni);
            }
        }
        // Counted where it was raised; a poisoned session is not entered again to say where.
        Fail::Poisoned(text) => Pending::Counted(text).throw(env),
        Fail::Counted | Fail::Placeholder(_) | Fail::Throw { .. } | Fail::Refuse(_) => {
            // The call may have failed just before shutdown drained the
            // session. Consult the route only while admitted, and build the
            // exception afterwards: `Refused` logs itself through a native,
            // which must find the state free.
            let pending = access(|state| {
                // A modelled Java exception is an answer. Anything else never reached the
                // world, and `dispatch_checked` may not have seen it.
                if !matches!(fail, Fail::Throw { .. })
                    && let Some(session) = state.backend.session.as_mut()
                {
                    session.host_mut().note_refused_call();
                }
                Ok(pending(state, &fail, site))
            });
            match pending {
                Ok(pending) => pending.throw(env),
                Err(closed) => reject(env, closed),
            }
        }
        fail => reject(env, fail),
    }
}

/// An exception to build once no state is borrowed.
enum Pending {
    /// The host counted the call; the exception reports it without a second count.
    Counted(String),
    Refused(String),
    Throw {
        class: String,
        message: String,
    },
}

/// The server's player list's handle key (`horizon_native_java::events`' `PLAYER_LIST`, a
/// `HostKind::GameSingleton`).
const PLAYER_LIST_KEY: &str = "game/player-list";
/// The player list's exact class in a single player game (26.3 client jar).
const INTEGRATED_PLAYER_LIST: &str = "net/minecraft/client/server/IntegratedPlayerList";
/// The player list's exact class on a dedicated server (26.3 server jar).
const DEDICATED_PLAYER_LIST: &str = "net/minecraft/server/dedicated/DedicatedPlayerList";
/// A server player's handle keys: `game/player/<uuid>[/<session>.<life>[/<id>]]`
/// (`horizon_native_java::game_object`).
const PLAYER_PREFIX: &str = "game/player/";
/// The class of every player the server's list holds.
const SERVER_PLAYER: &str = "net/minecraft/server/level/ServerPlayer";
/// The class of a `minecraft:item_frame`, and of what it holds (`State::exact_game_class`).
const ITEM_FRAME: &str = "net/minecraft/world/entity/decoration/ItemFrame";
/// The class of a `minecraft:glow_item_frame`.
const GLOW_ITEM_FRAME: &str = "net/minecraft/world/entity/decoration/GlowItemFrame";
const ITEM_STACK: &str = "net/minecraft/world/item/ItemStack";

/// Whether `handle` is one of the running server's own objects, which the next server makes
/// anew ([`State::end_server`]): the host's rule ([`horizon_native_java::ends_with_the_server`]:
/// the server and its player list, players, entities, levels, commands, rules, registry
/// access, saved data, world borders, recipe manager, data-pack registries, its transients
/// (connections, stacks, damage sources, block hits, ...), and its command dispatcher, build
/// context and command runs). The bridge has no per-server kind of its own. Statics, built-in
/// registries and their entries, values and the client's objects (the client's dispatcher
/// included) stay.
fn ends_with_the_server(handle: &HostRef) -> bool {
    horizon_native_java::ends_with_the_server(handle)
}

/// The UUID, session and life a server player's key names
/// (`game/player/<32 hex digits>/<session>.<life>[/<id>]`); `None` for any other key,
/// including a player whose session is unknown (`game/player/<uuid>`).
fn player_key_life(key: &str) -> Option<(u128, (u32, u32))> {
    let mut parts = key.strip_prefix(PLAYER_PREFIX)?.split('/');
    let hex = parts.next()?;
    let uuid = (hex.len() == 32)
        .then(|| u128::from_str_radix(hex, 16).ok())
        .flatten()?;
    let (session, life) = parts.next()?.split_once('.')?;
    Some((uuid, (session.parse().ok()?, life.parse().ok()?)))
}

/// The running server's handle key (`horizon_native_java::events`' `SERVER`, a
/// `HostKind::GameSingleton`).
const SERVER_KEY: &str = "game/server";

/// The running server's exact class in a single player game.
const INTEGRATED_SERVER: &str = "net/minecraft/client/server/IntegratedServer";
/// The running server's exact class on a dedicated server.
const DEDICATED_SERVER: &str = "net/minecraft/server/dedicated/DedicatedServer";

/// The package of the classes `decaf.rt.Placeholders` generates, as an internal name.
const PLACEHOLDER_PACKAGE: &str = "decaf/rt/placeholder/";

/// The counted call a placeholder names, as `owner#namedescriptor`, when `value` is one.
fn placeholder_call(value: &Value) -> Option<String> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::UnknownValue => {
            Some(placeholder_member(handle.key()))
        }
        _ => None,
    }
}

/// Every kind in the game-model families touched by `hotspot-gamemodels` (codecs, stream codecs,
/// stream codec operations, registries, registry keys, Fabric versions, DFU codecs/either):
/// HotSpot enforces the exact-class-or-placeholder allow-list so no value in these families can
/// reach a synthetic `UnknownClassCarrier`. Pre-existing loader `ClassRule::Unknown` kinds stay
/// on `Carriers` until migrated separately.
fn requires_exact_shim(kind: HostKind) -> bool {
    matches!(
        kind,
        HostKind::OpaqueCodec
            | HostKind::StreamCodec
            | HostKind::StreamCodecOperation
            | HostKind::Registry
            | HostKind::ResourceKey
            | HostKind::BlockItemId
            | HostKind::FabricVersion
            | HostKind::FileToIdConverter
            | HostKind::DataComponentPatch
            | HostKind::FabricAnyVersionPredicate
            | HostKind::FabricSingleVersionPredicate
            | HostKind::CommandRequirement
            | HostKind::CommandSource
            | HostKind::BlockStateProperty
            | HostKind::GameRuleCategory
            | HostKind::FabricBooleanRuleBuilder
            | HostKind::ColorCollection
            | HostKind::JvmBlockDefinition
            | HostKind::JvmBlockState
            | HostKind::JvmProperty
            | HostKind::VanillaPoiType
            | HostKind::DataFixReference
            | HostKind::BlockItemState
            | HostKind::ModelledCodec
            | HostKind::DfuCodec
            | HostKind::DfuEither
            | HostKind::NeoForgeModInfo
            | HostKind::RegistryHolder
            | HostKind::RegistryBuilder
            | HostKind::ArtifactVersion
    )
}

/// Whether a bare-allocated exact shim object's JVM identity must be strongly pinned in
/// [`State::session_pins`] for the session, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinPolicy {
    /// Always strongly reachable in the real game (static `final` singleton or loader
    /// `AtomicReference`), so every encoded instance is pinned for the session.
    Always(&'static str),
    /// Strongly reachable only when the host says this handle comes from a static `final`
    /// field or registered registry entry (`StdHost::is_strongly_reachable_handle`).
    WhenHostStronglyReachable(&'static str),
    /// Value-semantics `Object` whose `toString`/`equals`/`hashCode` are all overridden by
    /// shim bridge stubs; not pinned unless held by a static/registry.
    ValueObject(&'static str),
    /// The JVM retains the owner and all states through actual shim fields.
    OwnerGraph(&'static str),
}

/// One audited entry on the unified bare-allocation allow-list.
///
/// Mirrors `hotspot-modmeta`'s `ExactShim` design so loader exact shims (`ModContainerImpl`,
/// `V1ModMetadata`, `BuiltinMetadataWrapper`, `ModOriginImpl`) slot directly into the same
/// table and [`State::session_pins`] mechanism when the two branches meet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExactShimEntry {
    pub class: &'static str,
    pub pin: PinPolicy,
    #[allow(dead_code, reason = "audited justification asserted by unit tests")]
    pub why: &'static str,
}

/// Explicit allow-list of exact concrete shim classes permitted to be bare-allocated via
/// `env.alloc_object` (the ONE gate for every bare allocation in the bridge, spanning
/// [`EXACT_SHIM_OBJECT_OVERRIDDEN`], [`EXACT_SHIM_IDENTITY_OBJECT`], and
/// [`EXACT_SHIM_DFU_CODEC`]).
///
/// Every entry is verified against vanilla 26.3, NeoForge 26.3.0.101, Fabric Loader 0.20.1,
/// and the frozen shim packs (`70d9b323f` or the indicated revision, bytecode + JVM scan):
/// - all-shim superclass chain up to `Object` (or `Record` with shim-declared bridge stubs for
///   `toString`/`equals`/`hashCode`, never javac `ObjectMethods`);
/// - ZERO unguarded non-shim interface `default` methods on [`EXACT_SHIM_OBJECT_OVERRIDDEN`] and
///   [`EXACT_SHIM_IDENTITY_OBJECT`], except the ones the real class inherits too
///   ([`REAL_INHERITED_DEFAULTS`]): `MappedRegistry` and `DefaultedMappedRegistry` inherit
///   `Iterable#forEach` and `Iterable#spliterator` from the JDK in 26.3 exactly as their shims do,
///   as does Loader's AnyVersionPredicate for `Predicate#and`, `#negate`, `#or` (fdcd7c055).
///   PermissionProviderCheck has the same three defaults, separately verified at allocation;
/// - [`EXACT_SHIM_DFU_CODEC`] admits only audited DFU `Codec` shim classes whose non-shim
///   interface defaults come exclusively from parent-loaded DFU `Codec`/`Encoder`/`Decoder`,
///   bare-allocated exclusively through [`allocate_dfu_codec`]
///   after verifying real DFU is present on the parent loader;
/// - exact `Object` method semantics (`toString`/`equals`/`hashCode` either all shim bridge stubs,
///   or verified on `javap` to genuinely inherit `Object`'s identity semantics in the real game)
///   paired with an explicit [`PinPolicy`].
///
/// Any class not listed in these three tables (including unverified `Record` shims and every
/// `ClassRule::Unknown` kind) is NEVER bare-allocated. The registries are on
/// [`EXACT_SHIM_IDENTITY_OBJECT`].
pub(crate) const EXACT_SHIM_OBJECT_OVERRIDDEN: &[ExactShimEntry] = &[
    ExactShimEntry {
        class: LEVEL_RESOURCE,
        pin: PinPolicy::Always("only the static final LevelResource.ROOT"),
        why: "Fabric fdcd7c055 Record, no interfaces, routed Object methods, byte-pinned by Carriers.isServerObjectShim",
    },
    ExactShimEntry {
        class: INTERACTION_SUCCESS,
        pin: PinPolicy::Always("only InteractionResult.SUCCESS, SUCCESS_SERVER and CONSUME"),
        why: "Fabric fdcd7c055 final Record, only the InteractionResult shim interface, routed accessors and Object methods, byte-pinned by Carriers.isInteractionResultShim",
    },
    ExactShimEntry {
        class: INTERACTION_FAIL,
        pin: PinPolicy::Always("only InteractionResult.FAIL"),
        why: "Fabric fdcd7c055 final Record without components, only the InteractionResult shim interface, routed Object methods, byte-pinned by Carriers.isInteractionResultShim",
    },
    ExactShimEntry {
        class: INTERACTION_PASS,
        pin: PinPolicy::Always("only InteractionResult.PASS"),
        why: "Fabric fdcd7c055 final Record without components, only the InteractionResult shim interface, routed Object methods, byte-pinned by Carriers.isInteractionResultShim",
    },
    ExactShimEntry {
        class: INTERACTION_TRY_EMPTY_HAND,
        pin: PinPolicy::Always("only InteractionResult.TRY_WITH_EMPTY_HAND"),
        why: "Fabric fdcd7c055 final Record without components, only the InteractionResult shim interface, routed Object methods, byte-pinned by Carriers.isInteractionResultShim",
    },
    ExactShimEntry {
        class: TOOL_MATERIAL,
        pin: PinPolicy::Always(
            "the static finals WOOD, STONE, COPPER, IRON, DIAMOND, GOLD and NETHERITE only, never a mod's own material",
        ),
        why: "Fabric fdcd7c055 final Record, no interfaces, routed accessors and Object methods, byte-pinned by Carriers.isToolMaterialShim",
    },
    ExactShimEntry {
        class: poi_types::OWNER,
        pin: PinPolicy::Always(
            "the 21 types PoiTypes.bootstrap registers only, never a mod's own type",
        ),
        why: "Fabric fdcd7c055 final Record, no interfaces, routed accessors and Object methods, byte-pinned by Carriers.isPoiTypeSurface",
    },
    ExactShimEntry {
        class: GAME_RULE_CATEGORY,
        pin: PinPolicy::Always("static final fields of GameRuleCategory"),
        why: "Fabric fdcd7c055 only, Record, no interfaces, all Object overrides routed and byte-pinned by Carriers.isGameRuleShim",
    },
    ExactShimEntry {
        class: hotspot_api::blocks::STATE,
        pin: PinPolicy::OwnerGraph(
            "held by its Block via stateDefinition.states, with a reverse owner edge",
        ),
        why: "Fabric fdcd7c055 only, StateHolder routes Object methods and TypedInstance and FabricBlockState are audited shim interfaces",
    },
    ExactShimEntry {
        class: STYLE,
        pin: PinPolicy::WhenHostStronglyReachable("only Style.EMPTY is a static root"),
        why: "Fabric fdcd7c055 only, final with Object superclass and no interfaces, all three Object methods routed, verified by Carriers.isChatValueShim",
    },
    ExactShimEntry {
        class: TEXT_COLOR,
        pin: PinPolicy::WhenHostStronglyReachable(
            "only the sixteen named colours are static roots",
        ),
        why: "Fabric fdcd7c055 only, final with Object superclass and no interfaces, all three Object methods routed, verified by Carriers.isChatValueShim",
    },
    ExactShimEntry {
        class: ENUM_PROPERTY,
        pin: PinPolicy::Always("captured static final BlockStateProperties enum fields"),
        why: "Fabric fdcd7c055 only, final, no interfaces, Property and EnumProperty route Object methods, verified by Carriers.isBlockStatePropertyShim",
    },
    ExactShimEntry {
        class: INTEGER_PROPERTY,
        pin: PinPolicy::Always(
            "captured HATCH, EGGS, AGE_3, DUSTED, ROTATION_16, LEVEL_HONEY and LayeredCauldronBlock.LEVEL statics only",
        ),
        why: "Fabric fdcd7c055 only, final, no interfaces, Property routes Object methods, verified by Carriers.isBlockStatePropertyShim",
    },
    ExactShimEntry {
        class: COLOR_COLLECTION,
        pin: PinPolicy::WhenHostStronglyReachable(
            "only the 20 captured Items and 18 captured Blocks ColorCollection statics (colors::static_root_key), never an instance created by a constructor, create, map or prefixWithColor",
        ),
        why: "Fabric fdcd7c055 only, final Record, no interfaces, routed Object methods, verified by Carriers.isColorCollectionShim",
    },
    ExactShimEntry {
        class: BOOLEAN_PROPERTY,
        pin: PinPolicy::Always("captured static final BlockStateProperties boolean fields"),
        why: "Fabric fdcd7c055 only, final, no interfaces, Property routes Object methods, verified by Carriers.isBlockStatePropertyShim",
    },
    ExactShimEntry {
        class: PROVIDER_CHECK,
        pin: PinPolicy::ValueObject("held by Brigadier while registered, no proven static root"),
        why: "fdcd7c055 Fabric only, routed Record methods and exact Predicate defaults verified by Carriers.isRegistrationShim",
    },
    ExactShimEntry {
        class: "net/minecraft/resources/Identifier",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for FabricStaticIdentifier, static key fields and the original Identifiers retained by registrations",
        ),
        why: "final, super=Object, ifaces=[Comparable]; toString/equals/hashCode are shim bridge stubs in 70d9b323f",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/util/version/SemanticVersionImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.version / BuiltinModMetadata.version in FabricLoaderImpl for JVM lifetime (fresh Version.parse results are excluded by should_session_pin)",
        ),
        why: "super=util/version/SemanticVersionImpl, ifaces=[SemanticVersion]; toString/equals/hashCode are shim bridge stubs in 70d9b323f/fabric",
    },
    ExactShimEntry {
        class: SINGLE_VERSION_PREDICATE,
        pin: PinPolicy::ValueObject("a new object per VersionPredicate.parse, no static owner"),
        why: "Loader 0.20.1 and fdcd7c055 shim extend Object, implement VersionPredicate and PredicateTerm and inherit only Predicate.and/negate/or defaults. Shim toString/equals/hashCode and both test descriptors route to the host.",
    },
    ExactShimEntry {
        class: "net/minecraft/network/chat/MutableComponent",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned iff CommonComponents.EMPTY or Inventory.DEFAULT_NAME static final singleton; dynamic Component.literal/translatable/empty are unpinned",
        ),
        why: "final, super=Object, ifaces=[Component]; toString/equals/hashCode are shim bridge stubs in 70d9b323f",
    },
    ExactShimEntry {
        class: "net/minecraft/core/Holder$Direct",
        pin: PinPolicy::ValueObject(
            "not pinned: no modeled static final Holder$Direct fields; value-semantics record",
        ),
        why: "final record, ifaces=[Holder]; toString/equals/hashCode are shim bridge stubs in 70d9b323f (not ObjectMethods)",
    },
    ExactShimEntry {
        class: BEES_COMPONENT,
        pin: PinPolicy::Always("Bees.EMPTY only"),
        why: "Fabric fdcd7c055 final record. Carriers.isEmptyBeesShim verifies the routed Object methods, record and TooltipProvider bytes.",
    },
    ExactShimEntry {
        class: DATA_PATCH,
        pin: PinPolicy::Always("DataComponentPatch.EMPTY only"),
        why: "Fabric fdcd7c055 final Object subclass, no interfaces, routed Object methods verified by Carriers.isEmptyPatchShim",
    },
    ExactShimEntry {
        class: FILE_TO_ID,
        pin: PinPolicy::ValueObject(
            "fresh per json(String) call, with Java-owned String components",
        ),
        why: "Fabric fdcd7c055 only. Carriers.isJsonConverterShim verifies the final record, routed Object methods, fields and absence of interfaces.",
    },
    ExactShimEntry {
        class: own_tag_ints::CUSTOM_DATA,
        pin: PinPolicy::ValueObject("fresh per CustomData.of of a mod's own tag, never EMPTY"),
        why: "fdcd7c055 final Object subclass, no interfaces, routed Object methods verified by Carriers.isCustomDataShim",
    },
    ExactShimEntry {
        class: SELECT_PROPERTY_TYPE,
        pin: PinPolicy::ValueObject(
            "fresh per Type.create, held by the mod's static and by its registration",
        ),
        why: "Fabric fdcd7c055 only, final Record, no interfaces, routed Object methods verified by Carriers.isSelectPropertyTypeShim",
    },
    ExactShimEntry {
        class: block_item_state::BLOCK_ITEM_STATE,
        pin: PinPolicy::WhenHostStronglyReachable(
            "BlockItemStateProperties.EMPTY only, never a record that with made",
        ),
        why: "Fabric fdcd7c055 only, final Record, its one interface TooltipProvider has no default method, routed Object methods, both files verified by Carriers.isBlockItemStatePropertiesShim",
    },
    ExactShimEntry {
        class: BLOCK_ITEM_ID,
        pin: PinPolicy::ValueObject("fresh per create, holds its two interned keys while live"),
        why: "Fabric fdcd7c055 final Record, no interfaces, routed Object methods and ResourceKey identity verified by Carriers.isBlockItemIdShim",
    },
    ExactShimEntry {
        class: "net/minecraft/tags/TagKey",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned once the captured *Tags or BlockItemTags initializer owns the interned key; all other TagKeys are weak",
        ),
        why: "final record; toString/equals/hashCode are shim bridge stubs in 70d9b323f (not ObjectMethods)",
    },
    ExactShimEntry {
        class: "net/minecraft/world/item/crafting/Recipe$CommonInfo",
        pin: PinPolicy::ValueObject(
            "not pinned: value-semantics record (boolean showNotification)",
        ),
        why: "final record; toString/equals/hashCode are shim bridge stubs in 70d9b323f (not ObjectMethods)",
    },
    ExactShimEntry {
        class: "net/neoforged/fml/InterModComms$IMCMessage",
        pin: PinPolicy::ValueObject(
            "not pinned: allocated per InterModComms.sendTo call; value-semantics record",
        ),
        why: "final record; toString/equals/hashCode are shim bridge stubs in 70d9b323f/neoforge (not ObjectMethods)",
    },
    ExactShimEntry {
        class: "net/neoforged/neoforge/server/permission/nodes/PermissionType",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned iff NeoForge PermissionTypes.{BOOLEAN,INTEGER,STRING,COMPONENT} static final singletons on NeoForge",
        ),
        why: "final, super=Object, 0 interfaces; toString/equals/hashCode are shim bridge stubs in 70d9b323f/neoforge",
    },
    ExactShimEntry {
        class: "net/minecraft/world/phys/AABB",
        pin: PinPolicy::ValueObject(
            "not pinned: no modeled static final AABB fields; value-semantics AABB",
        ),
        why: "super=Object; toString/equals/hashCode are shim bridge stubs in 70d9b323f",
    },
    ExactShimEntry {
        class: "net/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec",
        pin: PinPolicy::ValueObject(
            "not pinned: allocated fresh per PayloadTypeRegistry.register call; value-semantics record",
        ),
        why: "final record, 0 interfaces; toString/equals/hashCode are shim bridge stubs in 70d9b323f (not ObjectMethods)",
    },
    ExactShimEntry {
        class: "net/minecraft/sounds/SoundEvent",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned iff SoundEvents.<NAME> static final singleton (#static key); dynamic createVariableRangeEvent/createFixedRangeEvent/new SoundEvent are unpinned",
        ),
        why: "final record, 0 interfaces; toString/equals/hashCode are shim bridge stubs in 70d9b323f/{fabric,neoforge} (not ObjectMethods)",
    },
    // A server player of a known life (`State::exact_game_class`), gamemodels r22.
    ExactShimEntry {
        class: SERVER_PLAYER,
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned per life, not for the session (State::player_pins): the game holds the current life's object in PlayerList.players until the next life (respawn, End exit) or the logout (State::player_left)",
        ),
        why: "javap 26.3 server jar: super=Player -> Avatar -> LivingEntity -> Entity -> Object, all shims; every interface in the closure is a game or Fabric-injected shim (ContainerUser, Attackable, WaypointTransmitter, Waypoint, Nameable, EntityAccess, UniquelyIdentifyable, ScoreHolder, SyncedDataHolder, DataComponentGetter, ItemOwner, SlotProvider, DebugValueSource, TypedInstance; AttachmentTarget, EntityLoadData, PermissionContextOwner, PacketContextProvider), 0 non-shim defaults; on NeoForge 26.3.0.101 Entity extends AttachmentHolder and the chain implements IEntityExtension, ILivingEntityExtension and IPlayerExtension, all NeoForge shims that override none of toString/equals/hashCode; toString/equals/hashCode are Entity's shim bridge stubs, which the host's entity model answers (equals and hashCode by entity id)",
    },
    // The item frame an event is about (`State::exact_game_class`).
    ExactShimEntry {
        class: ITEM_FRAME,
        pin: PinPolicy::WhenHostStronglyReachable(
            "not pinned: the level holds the frame until it is removed, which the bridge does not follow; a Java object nobody holds may be made again",
        ),
        why: "javap 26.3: super=HangingEntity -> BlockAttachedEntity -> Entity -> Object, all shims, none below Entity overriding equals/hashCode; Entity's interfaces are the ones listed for ServerPlayer; toString is routed and refuses without the entity's position",
    },
    // The same of a glow one.
    ExactShimEntry {
        class: GLOW_ITEM_FRAME,
        pin: PinPolicy::WhenHostStronglyReachable(
            "not pinned: held by the level as an ItemFrame is",
        ),
        why: "javap 26.3 game jar and Fabric shims.jar: super=ItemFrame, no interfaces of its own; it overrides five sound getters and getFrameItemStack only, all routed in the shim; the rest of the chain is ItemFrame's",
    },
];

/// Whether every handle of `kind` is kept for the session: the loader's own per-run objects,
/// which real Fabric keeps for the JVM's lifetime, so that a dropped Java object is never
/// re-minted with another identity.
/// * With the exact loader surface on: a container, a metadata, an origin
///   (`loader::exact::is_loader_singleton_kind`), and a metadata's `getCustomValues()` map,
///   which lives in a final field of the metadata (realpack-r5), and its `getProvides()`
///   and `getAuthors()` collections, two more final fields (realpack-r6).
/// * Always: `FabricLoader.getInstance()` (`FabricLoaderImpl.INSTANCE`, a static final), which
///   the legacy `net.fabricmc.loader.FabricLoader.INSTANCE` also answers (realpack-r5b),
///   and the mapping resolver cached on that instance.
fn session_pinned_kind(loader_exact: bool, kind: HostKind) -> bool {
    matches!(
        kind,
        HostKind::FabricLoaderInstance
            | HostKind::FabricMappingResolver
            // The one lambda object its call site keeps for the run.
            | HostKind::DefaultDrops
    ) || (loader_exact
        && (crate::loader::exact::is_loader_singleton_kind(kind)
            || kind == HostKind::FabricExactCustomValues
            || kind == HostKind::FabricExactProvides
            || kind == HostKind::FabricExactLicense
            || kind == HostKind::FabricExactAuthors
            // wave-1220 P2: `V1ModMetadata.version`, one final field per mod.
            || kind == HostKind::FabricStringVersion))
}

fn is_entity_type_handle(handle: &HostRef) -> bool {
    handle.kind() == HostKind::GameRegistryObject && handle.key().starts_with("game/entity_type/")
}

/// Verified Minecraft 26.3 `GameRegistryObject` families whose real classes (and every MC 26.3
/// subclass/superclass verified from `facts.txt`) inherit `java.lang.Object#hashCode()` and
/// `Object#equals(Object)` verbatim without overriding either:
/// - `Block` / `BlockBehaviour` (299 subclasses: 0 overrides)
/// - `Item` (68 subclasses: 0 overrides)
/// - `EntityType`, `BlockEntityType` (2 subclasses), `MobEffect` (15 subclasses),
///   `Attribute` (2 subclasses), `ParticleType` (6 subclasses), `MenuType` (2 subclasses),
///   `GameRule` (0 overrides each).
/// - `BlockFamily` (no subclass, 0 overrides), which the static map of `BlockFamilies` holds.
///
/// Explicitly excluded (stay counted): `game/block-state/` and `game/default-block-state/`
/// (`BlockState` inherits `StateHolder#hashCode()`/`equals()`), `game/registry/` (interface),
/// `game/data-component-type/` (interface), and `client/effect-holder/` (`Holder$Direct` overrides
/// `hashCode`/`equals`).
fn is_identity_hashed_registry_object(handle: &HostRef) -> bool {
    if handle.kind() != HostKind::GameRegistryObject || !handle.canonical() {
        return false;
    }
    if handle.is_vanilla_entity_type() || handle.is_entity_constant() {
        return true;
    }
    let key = handle.key();
    [
        "game/block/",
        "game/block-family/",
        "client/block/",
        "game/item/",
        "client/item/",
        "client/block-entity-type/",
        "client/mob-effect/",
        "client/attribute/",
        "client/particle-type/",
        "game/menu-type/",
        "game-rule/",
    ]
    .iter()
    .any(|prefix| key.starts_with(prefix))
}

const ANY_VERSION_PREDICATE: &str =
    "net/fabricmc/loader/impl/util/version/VersionPredicateParser$AnyVersionPredicate";

const SINGLE_VERSION_PREDICATE: &str =
    "net/fabricmc/loader/impl/util/version/VersionPredicateParser$SingleVersionPredicate";

const INTERACTION_SUCCESS: &str = "net/minecraft/world/InteractionResult$Success";
const INTERACTION_FAIL: &str = "net/minecraft/world/InteractionResult$Fail";
const INTERACTION_PASS: &str = "net/minecraft/world/InteractionResult$Pass";
const INTERACTION_TRY_EMPTY_HAND: &str =
    "net/minecraft/world/InteractionResult$TryEmptyHandInteraction";

/// The four records that implement `InteractionResult`.
fn is_interaction_result(class: &str) -> bool {
    matches!(
        class,
        INTERACTION_SUCCESS | INTERACTION_FAIL | INTERACTION_PASS | INTERACTION_TRY_EMPTY_HAND
    )
}

const GAME_RULE_CATEGORY: &str = "net/minecraft/world/level/gamerules/GameRuleCategory";
const FABRIC_RULE_BUILDER: &str = "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder";
const FABRIC_BOOLEAN_BUILDER: &str =
    "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder$BooleanRuleBuilder";
const ENUM_PROPERTY: &str = "net/minecraft/world/level/block/state/properties/EnumProperty";
const BOOLEAN_PROPERTY: &str = "net/minecraft/world/level/block/state/properties/BooleanProperty";
const INTEGER_PROPERTY: &str = "net/minecraft/world/level/block/state/properties/IntegerProperty";
const COPPER_CHEST: &str = "net/minecraft/world/level/block/CopperChestBlock";
const WEATHERING_CHEST: &str = "net/minecraft/world/level/block/WeatheringCopperChestBlock";
const BRUSHABLE_BLOCK: &str = "net/minecraft/world/level/block/BrushableBlock";
const COLOR_COLLECTION: &str = "net/minecraft/world/level/block/ColorCollection";
const CONSUMABLE_BUILDER: &str = "net/minecraft/world/item/component/Consumable$Builder";
const SELECT_PROPERTY_TYPE: &str =
    "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type";
const REGISTRY_BUILDER: &str = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";
const FEATURE_FLAG_SET: &str = "net/minecraft/world/flag/FeatureFlagSet";

/// Audited exact shims that inherit at least one Object method. Most inherit
/// identity equals and hashCode. FeatureFlagSet inherits only toString, which
/// in turn calls its routed hashCode. See [`REAL_INHERITED_DEFAULTS`] for JDK defaults.
///
/// Every entry carries an explicit [`PinPolicy`] stating where its real-game counterpart is
/// strongly reachable (or why it is weak/unpinned in the real game).
pub(crate) const EXACT_SHIM_IDENTITY_OBJECT: &[ExactShimEntry] = &[
    ExactShimEntry {
        class: "net/minecraft/util/datafix/fixes/References$1",
        pin: PinPolicy::Always("static finals of net.minecraft.util.datafix.fixes.References"),
        why: "26.3's one anonymous DSL.TypeReference -> Object, equals and hashCode inherited, typeName and toString routed, DFU's own TypeReference.in inherited by both",
    },
    ExactShimEntry {
        class: hotspot_api::FABRIC_SIMPLE_PARTICLE,
        pin: PinPolicy::Always(
            "one per FabricParticleTypes.simple call, which a registry row holds as the game's registry does",
        ),
        why: "Fabric fdcd7c055 only, super=SimpleParticleType -> ParticleType -> Object, ifaces=[ParticleOptions] (shim, no default method); inherits Object toString/equals/hashCode; all four files verified by Carriers.isFabricSimpleParticleShim",
    },
    ExactShimEntry {
        class: COPPER_CHEST,
        pin: PinPolicy::Always("four registered waxed copper chests owned by Blocks.COPPER_CHEST"),
        why: "Fabric fdcd7c055, registry capture only. Inherits Object identity and routed Block.toString. All ancestors and interfaces byte-pinned in Carriers.isCopperChest.",
    },
    ExactShimEntry {
        class: WEATHERING_CHEST,
        pin: PinPolicy::Always(
            "four registered weathering copper chests owned by Blocks.COPPER_CHEST",
        ),
        why: "Fabric fdcd7c055, registry capture only. Same inherited identity as CopperChestBlock. Both additional WeatheringCopper interfaces are pinned shims.",
    },
    ExactShimEntry {
        class: BRUSHABLE_BLOCK,
        pin: PinPolicy::Always(
            "the static finals Blocks.SUSPICIOUS_SAND and SUSPICIOUS_GRAVEL only, never a jar's own block",
        ),
        why: "Fabric fdcd7c055 only. Inherits Object identity and routed Block.toString. All ancestors and interfaces byte-pinned in Carriers.isBrushableBlockSurface, else the block keeps its guarded carrier.",
    },
    ExactShimEntry {
        class: OPS,
        pin: PinPolicy::Always("PlayerList.ops until server stop"),
        why: "26.3 ServerOpList -> StoredUserList -> Object, no interfaces or Object overrides, fdcd7c055 bytes checked",
    },
    ExactShimEntry {
        class: RESOURCE_MANAGER,
        pin: PinPolicy::Always("first manager of a starting server with verified weapon data"),
        why: "26.3 MultiPackResourceManager inherits Object identity. Carriers checks all four shims. Fabric's missing implementation interface is counted.",
    },
    ExactShimEntry {
        class: SCOREBOARD,
        pin: PinPolicy::Always("MinecraftServer.scoreboard until server stop"),
        why: "26.3 ServerScoreboard -> Scoreboard -> Object, no interfaces or Object overrides, fdcd7c055 bytes checked",
    },
    ExactShimEntry {
        class: PLAY_LISTENER,
        pin: PinPolicy::WhenHostStronglyReachable(
            "one per login, released on player_left or server stop",
        ),
        why: "26.3 ServerGamePacketListenerImpl -> ServerCommonPacketListenerImpl -> Object, all interfaces shims, no Object overrides, fdcd7c055 bytes checked",
    },
    ExactShimEntry {
        class: COMMAND_SOURCE,
        pin: PinPolicy::WhenHostStronglyReachable(
            "never: held by the running command's scope and its CommandContext only",
        ),
        why: "26.3 CommandSourceStack -> Object, all interfaces shims, no Object overrides, fdcd7c055 bytes checked by Carriers.isServerObjectShim",
    },
    ExactShimEntry {
        class: ABILITIES,
        pin: PinPolicy::WhenHostStronglyReachable(
            "one per player life (Player.abilities is private final), released on player_left or server stop",
        ),
        why: "26.3 Abilities -> Object, no interfaces, no Object overrides, fdcd7c055 bytes checked by Carriers.isServerObjectShim",
    },
    ExactShimEntry {
        class: FABRIC_BOOLEAN_BUILDER,
        pin: PinPolicy::WhenHostStronglyReachable("a builder has no static or registered root"),
        why: "Fabric fdcd7c055 only, final, extends GameRuleBuilder then Object, no interfaces, identity methods inherited unchanged, both shims byte-pinned by Carriers.isGameRuleShim",
    },
    ExactShimEntry {
        class: hotspot_api::blocks::DEFINITION,
        pin: PinPolicy::OwnerGraph(
            "held by its Block via final stateDefinition, with a reverse owner edge",
        ),
        why: "Fabric fdcd7c055 only, extends Object directly, no interfaces, routes toString and inherits equals and hashCode by identity",
    },
    ExactShimEntry {
        class: FEATURE_FLAG_SET,
        pin: PinPolicy::Always(
            "only the static VANILLA_SET (also DEFAULT_FLAGS) and EMPTY handles cross",
        ),
        why: "Fabric fdcd7c055 only, final with Object superclass and no interfaces. Pinned equals/hashCode bridge stubs and inherited Object.toString verified by Carriers.isFeatureFlagSetShim",
    },
    ExactShimEntry {
        class: CONSUMABLE_BUILDER,
        pin: PinPolicy::WhenHostStronglyReachable(
            "factory allocations, no static or registry owner",
        ),
        why: "Fabric fdcd7c055 only. Direct Object superclass, no interfaces, inherited identity methods and routed public methods checked by Carriers.isConsumableBuilderShim",
    },
    ExactShimEntry {
        class: REGISTRY_BUILDER,
        pin: PinPolicy::WhenHostStronglyReachable(
            "fresh per create or from call, no static or registry owner",
        ),
        why: "Fabric fdcd7c055 only. Final, direct Object superclass, no interfaces, inherited identity methods, both instance methods routed, byte-pinned by Carriers.isRegistryBuilderShim",
    },
    // The running server (`State::set_server_class`), H10 in-game round 2.
    ExactShimEntry {
        class: INTEGRATED_SERVER,
        pin: PinPolicy::Always(
            "pinned: the game holds its server for the server's life; an integrated server's pin goes when it stops (State::end_server)",
        ),
        why: "javap 26.3 client jar: super=MinecraftServer -> ReentrantBlockableEventLoop -> BlockableEventLoop -> Object, all shims; no toString/equals/hashCode on any; non-shim interfaces Executor and AutoCloseable (via TaskScheduler) declare no defaults",
    },
    ExactShimEntry {
        class: DEDICATED_SERVER,
        pin: PinPolicy::Always(
            "pinned: the game holds its server for the server's life; an integrated server's pin goes when it stops (State::end_server)",
        ),
        why: "javap 26.3 server jar: super=MinecraftServer -> ReentrantBlockableEventLoop -> BlockableEventLoop -> Object, all shims, plus ServerInterface (a shim); no toString/equals/hashCode on any; non-shim interfaces Executor and AutoCloseable declare no defaults",
    },
    ExactShimEntry {
        class: ANY_VERSION_PREDICATE,
        pin: PinPolicy::Always(
            "Fabric Loader 0.20.1 holds static final AnyVersionPredicate.INSTANCE",
        ),
        why: "Loader 0.20.1 and fdcd7c055 shim extend Object, inherit identity equals/hashCode and only Predicate.and/negate/or defaults. Shim toString and both test descriptors route to the host.",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/FabricLoaderImpl",
        pin: PinPolicy::Always("pinned: the static final FabricLoaderImpl.INSTANCE"),
        why: "final, Fabric Loader 0.20.1's one loader (loader/exact.rs); super=FabricLoader (legacy, abstract) -> Object, all shims; inherits Object toString/equals/hashCode, 0 defaults on api.FabricLoader",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/ModContainerImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from FabricLoaderImpl.mods / modMap for JVM lifetime",
        ),
        why: "Fabric Loader 0.20.1 container impl (loader/exact.rs); toString is host-answered, equals/hashCode are Object's, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/V1ModMetadata",
        pin: PinPolicy::Always(
            "pinned: reachable from ModContainerImpl.info in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 schema-1 metadata impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper",
        pin: PinPolicy::Always(
            "pinned: reachable from builtin ModContainerImpl.info in FabricLoaderImpl for JVM lifetime",
        ),
        why: "Fabric Loader 0.20.1 builtin metadata wrapper (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/ModOriginImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from ModContainerImpl.origin in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 mod origin impl (loader/exact.rs); toString is host-answered, equals/hashCode are Object's, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/CustomValueImpl$ObjectImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.customValues in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 CvObject impl (loader/exact.rs); inherits Object toString/equals/hashCode; Iterable#forEach/spliterator delegate strictly to exact iterator()",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/CustomValueImpl$ArrayImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.customValues in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 CvArray impl (loader/exact.rs); inherits Object toString/equals/hashCode; Iterable#forEach/spliterator delegate strictly to exact iterator()",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/CustomValueImpl$StringImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.customValues in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 String CustomValue impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/CustomValueImpl$NumberImpl",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.customValues in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 Number CustomValue impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/CustomValueImpl$BooleanImpl",
        pin: PinPolicy::Always(
            "pinned: static final CustomValueImpl.BOOLEAN_TRUE / BOOLEAN_FALSE singletons for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 Boolean CustomValue impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/CustomValueImpl$NullImpl",
        pin: PinPolicy::Always(
            "pinned: static final CustomValueImpl.NULL singleton for JVM lifetime",
        ),
        why: "final, Fabric Loader 0.20.1 Null CustomValue impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/SimplePerson",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.authors in FabricLoaderImpl for JVM lifetime",
        ),
        why: "package-private, super=Object, Fabric Loader 0.20.1 Person impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/fabricmc/loader/impl/metadata/ContactInfoBackedPerson",
        pin: PinPolicy::Always(
            "pinned: reachable from V1ModMetadata.authors in FabricLoaderImpl for JVM lifetime",
        ),
        why: "final, super=SimplePerson -> Object, Fabric Loader 0.20.1 Person impl (loader/exact.rs); inherits Object toString/equals/hashCode, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/neoforged/fml/loading/FMLLoader",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned on NeoForge only: reachable from static AtomicReference FMLLoader.current",
        ),
        why: "final, super=Object, ifaces=[AutoCloseable] (0 default methods); inherits Object toString/equals/hashCode in NeoForge 26.3.0.101",
    },
    ExactShimEntry {
        class: "net/neoforged/fml/loading/moddiscovery/ModInfo",
        pin: PinPolicy::Always(
            "pinned: reachable from ModContainer.modInfo / ModList.mods in FML 12.0.12 for JVM lifetime",
        ),
        why: "FML 12.0.12 concrete IModInfo impl; super=Object, ifaces=[IModInfo, IConfigurable] (both shims, 0 non-shim defaults); toString is shim bridge stub in 70d9b323f/neoforge, equals/hashCode are Object's",
    },
    ExactShimEntry {
        class: "net/neoforged/neoforge/common/ModConfigSpec",
        pin: PinPolicy::WhenHostStronglyReachable(
            "not pinned: freshly allocated per ModConfigSpec.Builder.build()/configure() call",
        ),
        why: "NeoForge 26.3.0.101 ModConfigSpec; super=Object, ifaces=[IConfigSpec] (shim, 0 non-shim defaults); inherits Object toString/equals/hashCode",
    },
    ExactShimEntry {
        class: "net/minecraft/core/Holder$Reference",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned iff game_owned (vanilla BuiltInRegistries / Attributes static finals) or bound (registered in BuiltInRegistries); standalone/intrusive unbound holders are unpinned",
        ),
        why: "super=Object, ifaces=[Holder] (+ IHolderExtension/IWithData on NeoForge, all shims, 0 non-shim defaults); toString is shim bridge stub in 70d9b323f/{fabric,neoforge}; Fabric inherits Object equals/hashCode matching vanilla 26.3, NeoForge overrides equals/hashCode as shim bridge stubs",
    },
    ExactShimEntry {
        class: "net/minecraft/resources/ResourceKey",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for exact static final ResourceKey fields (Registries.*, Enchantments.*, CreativeModeTabs.*, DamageTypes.*, Level.OVERWORLD/NETHER/END, the captured Biomes/LevelStem/Noises/WorldPresets/ContextFloatProviders/ContextIntProviders keys, and NeoForgeRegistries$Keys.* on NeoForge only), plus completed Fabric GAME_RULE registrations. Other dynamic keys remain weak in ResourceKey.VALUES",
        ),
        why: "super=Object; toString is a shim bridge stub; equals/hashCode are Object identity on 26.3 (interned singleton)",
    },
    // Vanilla fields and completed registrations both have session roots.
    ExactShimEntry {
        class: "net/minecraft/world/level/gamerules/GameRule",
        pin: PinPolicy::Always(
            "pinned by GameRules static fields or a completed GAME_RULE registration",
        ),
        why: "final, super=Object, ifaces=[FeatureElement] (a shim, so its isEnabled default routes); toString is a shim bridge stub (host-answered id); equals/hashCode are Object identity in the 26.3 server jar and NeoForge 26.3.0.101's patched one",
    },
    // `BuiltInRegistries.*` (and `NeoForgeRegistries.*` on NeoForge). Both registry classes
    // inherit `Iterable#forEach` and `#spliterator` from the JDK, as the real classes do
    // ([`REAL_INHERITED_DEFAULTS`]).
    ExactShimEntry {
        class: "net/minecraft/core/MappedRegistry",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned iff a BuiltInRegistries.* (or NeoForgeRegistries.* on NeoForge) static final registry; any other registry is unpinned",
        ),
        why: "super=Object (BaseMappedRegistry, a NeoForge shim, on NeoForge); toString is a shim bridge stub; equals/hashCode are Object identity in 26.3 and NeoForge 26.3.0.101; non-shim defaults only Iterable#forEach/#spliterator, which the real class inherits too",
    },
    ExactShimEntry {
        class: "net/minecraft/core/DefaultedMappedRegistry",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned iff a BuiltInRegistries.* (or NeoForgeRegistries.* on NeoForge) static final registry; any other registry is unpinned",
        ),
        why: "super=MappedRegistry; toString is MappedRegistry's shim bridge stub; equals/hashCode are Object identity in 26.3 and NeoForge 26.3.0.101; non-shim defaults only Iterable#forEach/#spliterator, which the real class inherits too",
    },
    ExactShimEntry {
        class: "net/neoforged/neoforge/attachment/AttachmentType",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned once registered: reachable from NeoForgeRegistries.ATTACHMENT_TYPES; not pinned while unregistered (Builder#build())",
        ),
        why: "final, super=Object, 0 interfaces, 0 non-static methods in NeoForge 26.3.0.101; canonical per Builder#build()",
    },
    ExactShimEntry {
        class: "net/minecraft/network/protocol/common/custom/CustomPacketPayload$1",
        pin: PinPolicy::WhenHostStronglyReachable(
            "not pinned: freshly allocated per CustomPacketPayload.codec() call in the real game",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f/{fabric,neoforge}/shims.jar; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/world/item/ItemStack$1",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned only for static final field on ItemStack (verified via is_strongly_reachable_handle)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f/{fabric,neoforge}/shims.jar; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/world/item/ItemStack$2",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned only for static final field on ItemStack (verified via is_strongly_reachable_handle)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f/{fabric,neoforge}/shims.jar; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/core/UUIDUtil$1",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned only for static final field UUIDUtil.STREAM_CODEC (verified via is_strongly_reachable_handle)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f/{fabric,neoforge}/shims.jar; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/core/BlockPos$1",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned only for static final field BlockPos.STREAM_CODEC (verified via is_strongly_reachable_handle)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f/{fabric,neoforge}/shims.jar; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/core/component/TypedDataComponent$1",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned only for static final field TypedDataComponent.STREAM_CODEC (verified via is_strongly_reachable_handle)",
        ),
        why: "anonymous StreamCodec in the Fabric shims.jar and the 26.3 client (javap); super=Object, no fields, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$1",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$2",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$3",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$4",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields (ByteBufCodecs.ROTATION_BYTE/OPTIONAL_VAR_INT/COMPOUND_TAG, Identifier.STREAM_CODEC); not pinned for dynamic StreamCodec#map",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$5",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$6",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$7",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$8",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$9",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields (ByteBufCodecs.GAME_PROFILE); not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$10",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$11",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$12",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$13",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$14",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$15",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$16",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$17",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$18",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$19",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/StreamCodec$20",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic StreamCodec.composite",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$1",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.BOOL"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$2",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.BYTE"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$3",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.SHORT"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$4",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.UNSIGNED_SHORT"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$5",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.INT"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$6",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.VAR_INT"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$7",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.LONG"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$8",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.VAR_LONG"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$9",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.FLOAT"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$10",
        pin: PinPolicy::Always("pinned: reachable from static final ByteBufCodecs.DOUBLE"),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$11",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.BYTE_ARRAY (NeoForge); not pinned for dynamic byteArray(int) (Fabric)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$12",
        pin: PinPolicy::Always(
            "pinned: reachable from static final ByteBufCodecs.BYTE_ARRAY (Fabric) / LONG_ARRAY (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$13",
        pin: PinPolicy::Always(
            "pinned: reachable from static final ByteBufCodecs.LONG_ARRAY (Fabric) / BIT_SET (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$14",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.STRING_UTF8/PLAYER_NAME (Fabric) / OPTIONAL_COMPOUND_TAG (NeoForge); not pinned for dynamic stringUtf8(int)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$15",
        pin: PinPolicy::Always(
            "pinned: reachable from static final ByteBufCodecs.BIT_SET (Fabric) / VECTOR3F (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$16",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.QUATERNIONF (NeoForge); not pinned for dynamic fixedBitSet(int) (Fabric)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$17",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.CONTAINER_ID (NeoForge); not pinned for dynamic factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$18",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.TAG/TRUSTED_TAG (Fabric) / GAME_PROFILE_PROPERTIES (NeoForge); not pinned for dynamic factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$19",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.RGB_COLOR (NeoForge); not pinned for dynamic factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$20",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic byteArray(int) (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$21",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.OPTIONAL_COMPOUND_TAG (Fabric) / STRING_UTF8/PLAYER_NAME (NeoForge); not pinned for dynamic stringUtf8(int)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$22",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.VECTOR3F (Fabric); not pinned for dynamic fixedBitSet(int) (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$23",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.QUATERNIONF (Fabric); not pinned for dynamic factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$24",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.CONTAINER_ID (Fabric) / TAG/TRUSTED_TAG (NeoForge); not pinned for dynamic factory calls",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$25",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic optional(StreamCodec)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$26",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic collection(...)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$27",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic fixedSizeCollection/optional",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$28",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic map/collection",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$29",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic either/fixedSizeCollection",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$30",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic map(...)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$31",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic idMapper/either",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$32",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic registry(...)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$33",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic holderRegistry/idMapper",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$34",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final OpaqueCodec fields; not pinned for dynamic holderSet/registry",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$35",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.GAME_PROFILE_PROPERTIES (Fabric); not pinned for dynamic holderRegistry (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$36",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned for static final ByteBufCodecs.RGB_COLOR (Fabric); not pinned for dynamic holderSet (NeoForge)",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    ExactShimEntry {
        class: "net/minecraft/network/codec/ByteBufCodecs$37",
        pin: PinPolicy::WhenHostStronglyReachable(
            "not pinned: freshly allocated per ByteBufCodecs.lenientJson(int) call",
        ),
        why: "anonymous StreamCodec verified via EnclosingMethod on 70d9b323f; super=Object, 0 non-shim defaults",
    },
    // The running server's player list (`State::set_player_list_class`), gamemodels r22.
    ExactShimEntry {
        class: INTEGRATED_PLAYER_LIST,
        pin: PinPolicy::Always(
            "pinned for the server's run: MinecraftServer.playerList is not final, but setPlayerList assigns it once while the server starts (DedicatedServer#initServer, the IntegratedServer constructor) and nothing assigns it again; State::end_server lets go of it when the server stops",
        ),
        why: "javap 26.3 client jar: super=PlayerList -> Object, both shims; no interfaces on vanilla/Fabric 26.3, while on NeoForge 26.3.0.101 PlayerList implements IPlayerListExtension, a NeoForge shim; no toString/equals/hashCode on either class, PlayerList or the extension",
    },
    ExactShimEntry {
        class: DEDICATED_PLAYER_LIST,
        pin: PinPolicy::Always(
            "pinned for the server's run: MinecraftServer.playerList is not final, but setPlayerList assigns it once while the server starts (DedicatedServer#initServer, the IntegratedServer constructor) and nothing assigns it again; State::end_server lets go of it when the server stops",
        ),
        why: "javap 26.3 server jar: super=PlayerList -> Object, both shims; no interfaces on vanilla/Fabric 26.3, while on NeoForge 26.3.0.101 PlayerList implements IPlayerListExtension, a NeoForge shim; no toString/equals/hashCode on either class, PlayerList or the extension",
    },
];

/// Audited DFU `Codec` shim classes whose non-shim interface `default` methods come exclusively
/// from parent-loaded DFU `Codec`/`Encoder`/`Decoder`, and whose own `decode`/`encode`/`byName`
/// methods are shim bridge stubs (so every use beyond DFU combinator construction counts and
/// refuses). Bare-allocated ONLY via [`allocate_dfu_codec`] once real DFU is verified on the
/// parent loader; never admitted to [`is_verified_exact_shim`] so non-DFU surfaces keep them as
/// counted `#705` placeholders.
pub(crate) const EXACT_SHIM_DFU_CODEC: &[ExactShimEntry] = &[
    ExactShimEntry {
        class: COMPRESSED_CODEC,
        pin: PinPolicy::WhenHostStronglyReachable(
            "fresh per ExtraCodecs.orCompressed(Codec, Codec) call, retains both codecs in its final fields",
        ),
        why: "fdcd7c055 ExtraCodecs$2, super Object, identity equals/hashCode, routed toString/encode/decode, pinned DFU defaults only",
    },
    ExactShimEntry {
        class: "net/minecraft/core/registries/codec/HolderSetCodec",
        pin: PinPolicy::WhenHostStronglyReachable(
            "pinned inside Ingredient.CODEC; freshly allocated per RegistryCodecs.holderSet / HolderSetCodec.create call",
        ),
        why: "implements DFU Codec with audited Codec/Encoder/Decoder defaults only; super=Object, Object equals/hashCode/toString, decode/encode are shim bridge stubs",
    },
    ExactShimEntry {
        class: "net/minecraft/util/StringRepresentable$EnumCodec",
        pin: PinPolicy::Always(
            "pinned for static final Direction.CODEC, DyeColor.CODEC, GenerationStep$Decoration.CODEC and StructureTemplatePool$Projection.CODEC",
        ),
        why: "implements DFU Codec with audited Codec/Encoder/Decoder defaults only; super chain StringRepresentableCodec -> Object, all shim; Object equals/hashCode/toString, decode/encode/byName are shim bridge stubs",
    },
    ExactShimEntry {
        class: "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
        pin: PinPolicy::Always("pinned for static final LiquidSettings.CODEC"),
        why: "implements DFU Codec with audited Codec/Encoder/Decoder defaults only; super=Object, Object equals/hashCode/toString, decode/encode are shim bridge stubs",
    },
];

/// Look up an exact-shim entry in [`EXACT_SHIM_DFU_CODEC`] by exact string equality.
pub(crate) fn exact_dfu_codec_shim_entry(class: &str) -> Option<&'static ExactShimEntry> {
    EXACT_SHIM_DFU_CODEC
        .iter()
        .find(|entry| entry.class == class)
}

/// Exact-string membership check for audited DFU-codec shims allocated via
/// [`allocate_dfu_codec`].
fn is_verified_dfu_codec_shim(class: &str) -> bool {
    exact_dfu_codec_shim_entry(class).is_some()
}

/// Non-shim interface defaults an allow-listed class may inherit, because the real class
/// inherits the very same default: the method resolves to the JDK interface's own body in the
/// real game too, so running it on the shim (where it calls the shim's routed methods, as it
/// calls the real class's) is what the game runs. Each row was checked by reflection over the
/// real 26.3 server jar and NeoForge 26.3.0.101's patched one for registries, or over
/// Fabric Loader 0.20.1 and the fdcd7c055 shim for AnyVersionPredicate and the two
/// CustomValue iterables (custom_value_tests). `B4B5Scanner.auditAllowlist` refuses every other
/// non-shim default. A row
/// names the method with its descriptor, so an overload of an exempt default is still refused
/// (r21 review F6.5).
// Only the audits read it (B4B5Scanner.auditAllowlist and the lock tests); nothing at run time.
#[cfg(test)]
pub(crate) const REAL_INHERITED_DEFAULTS: &[(&str, &[&str])] = &[
    (
        "net/minecraft/util/datafix/fixes/References$1",
        &[
            "com/mojang/datafixers/DSL$TypeReference#in(Lcom/mojang/datafixers/schemas/Schema;)Lcom/mojang/datafixers/types/templates/TypeTemplate;",
        ],
    ),
    (
        ANY_VERSION_PREDICATE,
        &[
            "java/util/function/Predicate#and(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
            "java/util/function/Predicate#negate()Ljava/util/function/Predicate;",
            "java/util/function/Predicate#or(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
        ],
    ),
    (
        SINGLE_VERSION_PREDICATE,
        &[
            "java/util/function/Predicate#and(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
            "java/util/function/Predicate#negate()Ljava/util/function/Predicate;",
            "java/util/function/Predicate#or(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
        ],
    ),
    (
        crate::loader::exact::CUSTOM_VALUE_OBJECT,
        &[
            "java/lang/Iterable#forEach(Ljava/util/function/Consumer;)V",
            "java/lang/Iterable#spliterator()Ljava/util/Spliterator;",
        ],
    ),
    (
        crate::loader::exact::CUSTOM_VALUE_ARRAY,
        &[
            "java/lang/Iterable#forEach(Ljava/util/function/Consumer;)V",
            "java/lang/Iterable#spliterator()Ljava/util/Spliterator;",
        ],
    ),
    (
        "net/minecraft/core/MappedRegistry",
        &[
            "java/lang/Iterable#forEach(Ljava/util/function/Consumer;)V",
            "java/lang/Iterable#spliterator()Ljava/util/Spliterator;",
        ],
    ),
    (
        "net/minecraft/core/DefaultedMappedRegistry",
        &[
            "java/lang/Iterable#forEach(Ljava/util/function/Consumer;)V",
            "java/lang/Iterable#spliterator()Ljava/util/Spliterator;",
        ],
    ),
];

/// Look up an exact-shim entry by exact string equality (rejects non-canonical spellings such as
/// `$+1` or `$01`).
pub(crate) fn exact_shim_entry(class: &str) -> Option<&'static ExactShimEntry> {
    EXACT_SHIM_OBJECT_OVERRIDDEN
        .iter()
        .chain(EXACT_SHIM_IDENTITY_OBJECT.iter())
        .find(|entry| entry.class == class)
}

/// Exact-string membership check over the ONE bare-allocation allow-list (rejects non-canonical
/// spellings such as `$+1` or `$01`).
fn is_verified_exact_shim(class: &str) -> bool {
    exact_shim_entry(class).is_some()
}

/// Whether the loaded `BrushableBlock` and everything it inherits are the audited shims.
fn brushable_block_surface(env: &mut JNIEnv) -> Result<bool, Fail> {
    Ok(env
        .call_static_method("decaf/rt/Carriers", "isBrushableBlockSurface", "()Z", &[])?
        .z()?)
}

/// The loot map whose counted placeholder a mod may lock and write to
/// (`decaf.rt.placeholder.ManipulatorWrites`).
const MANIPULATORS: (&str, &str, &str) = (
    "net/minecraft/world/level/storage/loot/ContainerComponentManipulators",
    "ALL_MANIPULATORS",
    "Ljava/util/Map;",
);

/// The counted default paired with SlotDisplay.CODEC. Route only this field
/// through the post-encoding identity check in admit_counted_static_field.
const ANY_FUEL_INSTANCE: (&str, &str, &str) = (
    "net/minecraft/world/item/crafting/display/SlotDisplay$AnyFuel",
    "INSTANCE",
    "Lnet/minecraft/world/item/crafting/display/SlotDisplay$AnyFuel;",
);

fn placeholder_key(call: &MethodRef) -> String {
    serde_json::to_string(&[&call.owner, &call.name, &call.descriptor])
        .expect("a placeholder key is three strings")
}

/// `WoodType.register` and `BlockSetType.register`: 26.3 (`javap`) runs `TYPES.put(type.name(),
/// type)` and returns `type`. The write to the map is counted, and the answer is the argument.
fn registers_block_type(r: &MethodRef) -> bool {
    r.name == "register"
        && matches!(
            r.owner.as_str(),
            "net/minecraft/world/level/block/state/properties/WoodType"
                | "net/minecraft/world/level/block/state/properties/BlockSetType"
        )
        && r.descriptor == format!("(L{0};)L{0};", r.owner)
}

fn placeholder_value(call: &MethodRef) -> Value {
    Value::Host(HostRef::new(HostKind::UnknownValue, placeholder_key(call)))
}

/// The counted call a placeholder's key names (`["owner","name","descriptor"]`,
/// as the interpreter writes it), printed as `owner#namedescriptor`.
fn placeholder_member(key: &str) -> String {
    match serde_json::from_str::<[String; 3]>(key) {
        Ok([owner, name, descriptor]) => format!("{owner}#{name}{descriptor}"),
        // Not a key the interpreter wrote: name it as it is.
        Err(_) => key.to_owned(),
    }
}

fn pending(state: &State, fail: &Fail, site: impl FnOnce(&State) -> String) -> Pending {
    match fail {
        Fail::Counted => Pending::Counted(format!("counted opaque result: {}", site(state))),
        // The interpreter's `UnknownValueUsed` text, after the call site that
        // received the value. The parity harness matches a stop by this member.
        Fail::Placeholder(call) => Pending::Counted(format!(
            "{}: unknown value from counted host call {call} was used",
            site(state)
        )),
        Fail::Throw { class, message } => Pending::Throw {
            class: class.clone(),
            message: message.clone().unwrap_or_default(),
        },
        Fail::Refuse(reason) => Pending::Refused(format!("{}: {reason}", site(state))),
        other => Pending::Refused(format!("{other:?}")),
    }
}

impl Pending {
    fn throw(self, env: &mut JNIEnv) {
        match self {
            Self::Counted(text) => {
                ALREADY_COUNTED.set(true);
                if let Ok(exception) = refused(env, &text) {
                    let _ = env.throw(JThrowable::from(exception));
                } else {
                    ALREADY_COUNTED.set(false);
                }
            }
            Self::Refused(text) => {
                if let Ok(exception) = refused(env, &text) {
                    let _ = env.throw(JThrowable::from(exception));
                }
            }
            Self::Throw { class, message } => {
                if env.throw_new(&class, &message).is_err() {
                    let _ = env.exception_clear();
                    let _ = refused(env, &format!("{class}: {message}"));
                }
            }
        }
    }
}

/// A `decaf.rt.Refused` for Java to throw or return. Its constructor logs the
/// refusal through a native, so the state must not be borrowed here.
fn refused<'l>(env: &mut JNIEnv<'l>, text: &str) -> Result<JObject<'l>, Fail> {
    let message = env.new_string(text)?;
    Ok(env.new_object(
        "decaf/rt/Refused",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&message)],
    )?)
}

impl State {
    pub(crate) fn member_text(&self, id: jint) -> String {
        self.routes.get(id).map_or_else(
            || format!("route {id}"),
            |r| {
                let r = &r.member;
                format!("{}#{}{}", r.owner, r.name, r.descriptor)
            },
        )
    }
}

fn context_refusal(fail: &Fail) -> Option<&'static str> {
    let (message, is_reentrant, is_off_thread_bridge) = match fail {
        Fail::Inactive => ("no active bridge context", false, false),
        Fail::WrongThread => ("no active bridge context on this thread", false, false),
        Fail::OffThreadBridge => ("bridge call from mod thread", false, true),
        Fail::Reentrant => ("reentrant bridge call", true, false),
        _ => return None,
    };
    if let Some((tag_sid, mod_ids, stage, thread_name)) = off_dispatch_origin() {
        // Stage 1 (B1''', B2, B3, B8): route strictly to the tagged session's durable ledger,
        // never to whatever session happens to be CURRENT_LEDGER.
        if let Some(ledger) = ledger_for_session(tag_sid) {
            let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
            l.close_registry_window();
            l.close_weapon_context();
            let event = AttributedEvent {
                mod_ids,
                stage,
                thread_name,
                reason: message.to_owned(),
                counted: false,
                post_close: l.closed,
            };
            if l.teardown_diagnostic() {
                l.teardown_diagnostics.push(event);
            } else {
                if l.closed {
                    l.late_events.push(event);
                    return Some(message);
                }
                if is_reentrant {
                    l.reentrant_refusals += 1;
                } else {
                    l.outside_context_refusals += 1;
                }
                if is_off_thread_bridge {
                    l.off_thread_bridge_refusals.push(event);
                } else {
                    l.off_thread_refusals.push(event);
                }
            }
        }
        return Some(message);
    }
    let ledger = active_or_bootstrap_ledger();
    let mut l = ledger.lock().unwrap_or_else(|e| e.into_inner());
    l.close_registry_window();
    l.close_weapon_context();
    if is_reentrant {
        l.reentrant_refusals += 1;
    } else {
        l.outside_context_refusals += 1;
    }
    Some(message)
}

#[cold]
#[inline(never)]
pub(crate) fn reject(env: &mut JNIEnv, fail: Fail) {
    if let Fail::Poisoned(text) = fail {
        // Counted in the state's poison counts where it was raised (`State::poison`).
        ALREADY_COUNTED.set(true);
        let _ = env.throw_new("decaf/rt/Refused", text);
        ALREADY_COUNTED.set(false);
    } else if let Some(message) = context_refusal(&fail) {
        // `context_refusal` counted this one under its own counter (outside the
        // context, or re-entrant), which the verdicts add. The `Refused` it throws
        // logs itself as it is built, and must not count it a second time.
        ALREADY_COUNTED.set(true);
        let _ = env.throw_new("decaf/rt/Refused", message);
        ALREADY_COUNTED.set(false);
    } else if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new(
            "java/lang/IllegalStateException",
            "bridge JNI operation failed",
        );
    }
}

extern "system" fn call<'l>(
    mut env: JNIEnv<'l>,
    bridge: JClass<'l>,
    id: jint,
    recv: JObject<'l>,
    args: JObjectArray<'l>,
) -> jobject {
    game_init_trace::crossing(Crossing::Call, id);
    // Run 26.3's pure callback helpers in Java, with no bridge state borrowed.
    // A method reference can need a live JVM receiver such as an annotation proxy.
    //
    // Only in an active, unpoisoned session (r21 review F6.4): a session that is closing, or
    // that a panic poisoned, refuses every call, counted, and these must not answer past it.
    // Falling through, the call meets the same refusal as any other native.
    if id >= 0
        && !in_task_window()
        && THREAD_CONTEXT.get() == ThreadContext::Ready
        && LIFECYCLE.load(Ordering::Acquire) == ACTIVE
        && !SESSION_POISONED.load(Ordering::Acquire)
    {
        if mining_speed::measuring()
            && let Some(answer) = mining_speed::answer(&mut env, id, &recv, &args)
        {
            live_translations::note_fast_call();
            return answer;
        }
        // w1220 P5 re-check (R-P1-2): a fast path is an answer path too. If the note cannot
        // borrow the state, the call takes its route and meets what any other native meets.
        let due = registration_effects::FAST_ROUTE_NOTES_DUE.load(Ordering::Acquire);
        let fast = fast_route(id).filter(|_| {
            !due || access(|s| {
                s.note_fast_route_entry(id);
                Ok(())
            })
            .is_ok()
        });
        if fast.is_some() {
            live_translations::note_fast_call();
            let kind = if due {
                Crossing::FastNoted
            } else {
                Crossing::FastUnnamed
            };
            game_init_trace::crossing(kind, id);
        }
        if fast.is_some() && !due {
            horizon_native_java::epoch_ladder::note_unnamed_fast_call();
        }
        match fast {
            Some(Fast::UtilMake { consumer }) => return util_make(&mut env, &args, consumer),
            Some(Fast::MapOrDefault) => {
                return decaf_hotspot::native::boundary(&mut env, std::ptr::null_mut(), |env| {
                    match map_or_default(env, &bridge, id, &recv, &args) {
                        Ok(value) => value.into_raw(),
                        Err(fail) => {
                            native_failure(env, fail, |s| s.member_text(id));
                            std::ptr::null_mut()
                        }
                    }
                });
            }
            Some(Fast::Chat(op)) => {
                if let Some(answer) = chat_events::fast(&mut env, id, op, &recv, &args) {
                    return answer;
                }
            }
            // A `ListTag` member whose body is one call on its list runs that call on the
            // shim's own list, unless it hands the call back to the route.
            Some(Fast::ListTag(op)) => {
                if let ListTagAnswer::Answered(answer) = list_tag(&mut env, op, &recv, &args) {
                    return answer;
                }
            }
            // A `CompoundTag` whose contents are the mod's own, likewise. `putInt` asks first
            // how its number may be kept, and gives the state back before Java runs.
            Some(Fast::CompoundTag(op)) => {
                let op = if op == own_tag_ints::PUT_INT {
                    access(State::own_tag_int_op).ok().flatten()
                } else {
                    Some(op)
                };
                if let Some(op) = op {
                    if let Some(answer) = compound_tag(&mut env, op, &recv, &args) {
                        return answer;
                    }
                    let _ = access(|s| s.own_tag_int_left(op));
                }
            }
            // A `GsonHelper` read of the mod's own Gson tree, likewise.
            Some(Fast::GsonRead(op)) => {
                if let Some(answer) = gson_read(&mut env, op, &args) {
                    return answer;
                }
            }
            Some(Fast::Attachment(op)) => {
                if let attachment_targets::FastAnswer::Answered(answer) =
                    attachment_targets::fast(&mut env, id, op, &recv, &args)
                {
                    return answer;
                }
            }
            Some(Fast::Reload(op)) => {
                if let Some(answer) = reload_listeners::fast(&mut env, id, op, &recv, &args) {
                    return answer;
                }
            }
            Some(Fast::Weapon(op)) => {
                if let Some(answer) = weapon_files::fast(&mut env, id, op, &recv, &args) {
                    return answer;
                }
            }
            // Otherwise the route counts and refuses it.
            Some(Fast::SendSuccess) if command_source::send_success(&mut env, id, &recv, &args) => {
                return std::ptr::null_mut();
            }
            Some(Fast::SendSuccess) | None => {}
        }
    }
    if let Some(answer) = worker_answers::answer(&mut env, id, &recv, &args) {
        return answer;
    }
    let entered = Cell::new(false);
    let answer = native_object(
        &mut env,
        |s| s.member_text(id),
        |s, env| {
            entered.set(true);
            s.boxed_answer(env, id, None, &recv, Some(&args))
        },
    );
    if !entered.get() {
        note_missed_call(id);
    }
    answer
}

/// Decode against the declared type for admission only. An unlinked carrier must
/// pass the same mint checks as a normal boxed operand. Keep the Java reference
/// itself so the callback receives and returns the original objects.
fn validate_map_reference(
    state: &mut State,
    env: &mut JNIEnv,
    object: &JObject,
    ty: &str,
) -> Result<(), Fail> {
    let value = state.decode_value(env, object, ty)?;
    if let Some(call) = placeholder_call(&value) {
        return Err(Fail::Placeholder(call));
    }
    let host = state.backend.host();
    if host.closed_level(&value) {
        return Err(Fail::Refuse("closed server level".into()));
    }
    if host.stale_server(&value) {
        return Err(Fail::Refuse("stale server crossing".into()));
    }
    Ok(())
}

fn map_or_default<'l>(
    env: &mut JNIEnv<'l>,
    bridge: &JClass<'l>,
    id: jint,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<JObject<'l>, Fail> {
    if !recv.is_null() || args.is_null() || env.get_array_length(args)? != 3 {
        return Err(Fail::Refuse(
            "expected three static mapOrDefault arguments".into(),
        ));
    }
    // Snapshot once: never consult the caller's argument array again after checking it.
    let operands = [
        env.get_object_array_element(args, 0)?,
        env.get_object_array_element(args, 1)?,
        env.get_object_array_element(args, 2)?,
    ];
    let (session, route) = retrying(env, |state, env| {
        state.ensure_models_bound()?;
        let route = Arc::clone(state.route(id)?);
        for (operand, ty) in operands.iter().zip(&route.params) {
            validate_map_reference(state, env, operand, ty)?;
        }
        Ok((state.session_id, route))
    })?;
    // Only validation may retry. A callback can itself enter the bridge and
    // return a retained closed level even when all three arguments were live.
    let result = env
        .call_static_method(
            bridge,
            "mapOrDefault",
            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            &operands.each_ref().map(JValue::Object),
        )?
        .l()?;
    retrying(env, |state, env| {
        if session != state.session_id {
            return Err(Fail::Refuse("mapOrDefault crossed sessions".into()));
        }
        validate_map_reference(state, env, &result, &route.result)
    })?;
    Ok(result)
}

/// `Util.make(Supplier)` and `Util.make(T, Consumer)` as 26.3 runs them:
///
/// ```text
/// static <T> T make(Supplier<T> factory) { return factory.get(); }
/// static <T> T make(T t, Consumer<? super T> consumer) { consumer.accept(t); return t; }
/// ```
///
/// The host models neither. Its model cannot run a Java lambda: there is no trampoline from
/// the model into Java (docs/hotspot/bridge.md, "Callbacks"). So the lambda went to the
/// interpreter's callback path, which ran the mod's own lambda body itself and answered
/// with an object of its own heap, one the JVM cannot hold. puzzleslib's
/// `ProxyImpl.<clinit>` (`Util.make(() -> ServiceProviderHelper.load(...))`) failed this
/// way for every puzzleslib mod.
///
/// The lambda runs here, on the calling thread, with no bridge state borrowed. Its own
/// shim calls re-enter the bridge as any Java code's do. An exception it throws propagates
/// unchanged. A null lambda throws the NullPointerException 26.3's own method throws: the
/// helpful message names the parameter, from the server jar's LocalVariableTable.
///
/// Only the boxed ABI's `Bridge.call` comes here. A lane-ABI release (`Bridge.objectN`)
/// would still take its `Util.make` calls to the host.
fn util_make<'l>(env: &mut JNIEnv<'l>, args: &JObjectArray<'l>, consumer: bool) -> jobject {
    decaf_hotspot::native::boundary(env, std::ptr::null_mut(), |env| {
        let made = (|| -> jni::errors::Result<Option<JObject<'l>>> {
            if consumer {
                let value = env.get_object_array_element(args, 0)?;
                let action = env.get_object_array_element(args, 1)?;
                if action.is_null() {
                    env.throw_new(
                        "java/lang/NullPointerException",
                        "Cannot invoke \"java.util.function.Consumer.accept(Object)\" because \"consumer\" is null",
                    )?;
                    return Ok(None);
                }
                mod_call(|| {
                    env.call_method(
                        &action,
                        "accept",
                        "(Ljava/lang/Object;)V",
                        &[JValue::Object(&value)],
                    )
                })?;
                env.delete_local_ref(action)?;
                Ok(Some(value))
            } else {
                let factory = env.get_object_array_element(args, 0)?;
                if factory.is_null() {
                    env.throw_new(
                        "java/lang/NullPointerException",
                        "Cannot invoke \"java.util.function.Supplier.get()\" because \"factory\" is null",
                    )?;
                    return Ok(None);
                }
                let made =
                    mod_call(|| env.call_method(&factory, "get", "()Ljava/lang/Object;", &[]))?
                        .l()?;
                env.delete_local_ref(factory)?;
                Ok(Some(made))
            }
        })();
        match made {
            Ok(Some(object)) => object.into_raw(),
            // The lambda's own exception (or the NullPointerException) is pending: Java
            // sees it when the native returns.
            Ok(None) | Err(jni::errors::Error::JavaException) => std::ptr::null_mut(),
            Err(_) => {
                if !env.exception_check().unwrap_or(true) {
                    let _ = env.throw_new(
                        "java/lang/IllegalStateException",
                        "bridge JNI operation failed",
                    );
                }
                std::ptr::null_mut()
            }
        }
    })
}

/// What [`list_tag`] did with a call.
#[derive(Clone, Copy)]
enum ListTagAnswer {
    /// The member ran here: its answer (null for `void`), or null with the body's own
    /// exception pending.
    Answered(jobject),
    /// Nothing changed and no exception is pending: the call takes its route, as before.
    Route,
}

/// A `ListTag` member ([`ListOp`]) run on the shim's own list, as 26.3 runs it.
///
/// The shim keeps the real class's `private final List list` field, but its constructor
/// used to hand the list to the host, which cannot read a Java list. So `new ListTag()`
/// counted, and every `size()`, `isEmpty()` or `toString()` after it counted again (30 mods
/// in the settled set construct one). Here the constructor does what the real one does after
/// `AbstractList()`, `this.list = list` (JNI writes a final field as the JVM's own
/// constructor does), and each other member makes the real body's one call on that list. The
/// list is the Java object the caller passed, with its identity: an element added is the
/// mod's own `Tag` object, and `get` hands that object back.
///
/// A member goes to its route instead, unchanged, when this cannot be the game's answer:
///
/// * the shim's list was never set (a `ListTag` the host made, or a constructor that
///   refused);
/// * an element is not a `Tag` where the real method casts it, so the real method would
///   throw a `ClassCastException` (`set` and `remove` look at the old element before changing
///   anything);
/// * `equals` meets a `ListTag` whose own list was never set;
/// * `toString` of a non-empty list, whose text needs each element's own visitor.
///
/// Before the list changes, a JNI failure also takes the route (with no exception left
/// pending). Once the real body's own call runs, its exception, an `IndexOutOfBoundsException`
/// say, propagates unchanged. `hashCode` and `equals` call each element's own method, so a
/// shim element's call re-enters the bridge: no bridge state is borrowed here.
///
/// Only the boxed ABI's `Bridge.call` comes here. A lane-ABI release (`Bridge.objectN`)
/// would still take these calls to the host.
fn list_tag<'l>(
    env: &mut JNIEnv<'l>,
    op: ListOp,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> ListTagAnswer {
    decaf_hotspot::native::boundary(env, ListTagAnswer::Answered(std::ptr::null_mut()), |env| {
        match list_tag_body(env, op, recv, args) {
            Ok(answer) => ListTagAnswer::Answered(answer),
            Err(answer) => answer,
        }
    })
}

fn list_tag_body<'l>(
    env: &mut JNIEnv<'l>,
    op: ListOp,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<jobject, ListTagAnswer> {
    const LIST: &str = "Ljava/util/List;";
    const GET: &str = "(I)Ljava/lang/Object;";
    // A step before the list changes: on failure the call takes its route.
    macro_rules! pre {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(_) => {
                    let _ = env.exception_clear();
                    return Err(ListTagAnswer::Route);
                }
            }
        };
    }
    // The real body's own call: its exception is the member's.
    macro_rules! act {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(e) => return Err(list_tag_thrown(env, e)),
            }
        };
    }
    // `set` and `remove`: the element at `i`, looked at before the list changes, since the
    // real body casts it to `Tag` after the change and a failed cast must change nothing (the
    // call takes its route then). `true` when there is one to look at.
    //
    // An index the list has no element at is the real body's own exception: `List.set` and
    // `List.remove` run first in 26.3's `ListTag` (`javap -c`), so an `ArrayList` throws
    // `IndexOutOfBoundsException: Index 0 out of bounds for length 0` and the mod sees it, as
    // `get`, `add` and `setTag` here already let it (r21 review F4: it was counted). So when the
    // look-ahead throws `IndexOutOfBoundsException`, the real call runs anyway and throws its
    // own; `false`.
    macro_rules! look_ahead {
        ($list:expr, $i:expr, $tag:expr) => {{
            match env
                .call_method($list, "get", GET, &[JValue::Int($i)])
                .and_then(|v| v.l())
            {
                Ok(old) => {
                    if !pre!(env.is_instance_of(&old, $tag)) {
                        return Err(ListTagAnswer::Route);
                    }
                    true
                }
                Err(jni::errors::Error::JavaException) if pre!(take_index_out_of_bounds(env)) => {
                    false
                }
                Err(_) => {
                    let _ = env.exception_clear();
                    return Err(ListTagAnswer::Route);
                }
            }
        }};
    }
    // After a real call whose index `get` refused: the list's `set`/`remove` did not throw
    // (a `List` whose `get` and `set` disagree), so the list changed. The real body's cast of
    // what it returned is a `checkcast` whose JVM message the bridge cannot spell, so a
    // non-`Tag` there is refused, never answered. The refusal is counted: `decaf.rt.Refused`'s
    // constructor logs itself into the session's refusals (`Boundary.logRefusal` →
    // `log_refusal`), so a mod that catches it still leaves the verdict counted
    // (`list_tag_tests`, `pathological`; r21 re-review FU4).
    macro_rules! cast_after {
        ($old:expr, $tag:expr, $member:literal) => {{
            if !act!(env.is_instance_of(&$old, $tag)) {
                let _ = env.throw_new(
                    "decaf/rt/Refused",
                    concat!(
                        "ListTag#",
                        $member,
                        ": the list changed at an index its get refused, and the element it \
                         returned is no Tag"
                    ),
                );
                return Err(ListTagAnswer::Answered(std::ptr::null_mut()));
            }
        }};
    }
    let route = Err(ListTagAnswer::Route);
    if op == ListOp::Init {
        let list = pre!(env.get_object_array_element(args, 0));
        pre!(env.set_field(recv, "list", LIST, JValue::Object(&list)));
        return Ok(std::ptr::null_mut());
    }
    let list = pre!(env.get_field(recv, "list", LIST).and_then(|v| v.l()));
    if list.is_null() {
        return route;
    }
    let answer = match op {
        ListOp::Init => unreachable!("handled above"),
        ListOp::Size => {
            let n = act!(
                env.call_method(&list, "size", "()I", &[])
                    .and_then(|v| v.i())
            );
            act!(boxed_int(env, n))
        }
        ListOp::IsEmpty => {
            let empty = act!(
                env.call_method(&list, "isEmpty", "()Z", &[])
                    .and_then(|v| v.z())
            );
            act!(boxed_bool(env, empty))
        }
        ListOp::Get => {
            let i = pre!(list_tag_index(env, args));
            let tag = pre!(nbt_tag_class(env, recv));
            let element = act!(
                env.call_method(&list, "get", GET, &[JValue::Int(i)])
                    .and_then(|v| v.l())
            );
            // `get` changed nothing: a cast the real method fails on is the route's.
            if !pre!(env.is_instance_of(&element, &tag)) {
                return route;
            }
            element
        }
        ListOp::Set { checked } => {
            let i = pre!(list_tag_index(env, args));
            let element = pre!(env.get_object_array_element(args, 1));
            let tag = pre!(nbt_tag_class(env, recv));
            if checked && !pre!(env.is_instance_of(&element, &tag)) {
                return route;
            }
            // The real method casts the old element after the set: look at it first, unless
            // there is none (below).
            let in_bounds = look_ahead!(&list, i, &tag);
            let old = act!(
                env.call_method(
                    &list,
                    "set",
                    "(ILjava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Int(i), JValue::Object(&element)],
                )
                .and_then(|v| v.l())
            );
            if !in_bounds {
                cast_after!(old, &tag, "set");
            }
            old
        }
        ListOp::Add { .. } | ListOp::AddTag => {
            let checked = op == ListOp::Add { checked: true };
            let i = pre!(list_tag_index(env, args));
            let element = pre!(env.get_object_array_element(args, 1));
            if checked {
                let tag = pre!(nbt_tag_class(env, recv));
                if !pre!(env.is_instance_of(&element, &tag)) {
                    return route;
                }
            }
            act!(env.call_method(
                &list,
                "add",
                "(ILjava/lang/Object;)V",
                &[JValue::Int(i), JValue::Object(&element)],
            ));
            if op == ListOp::AddTag {
                act!(boxed_bool(env, true))
            } else {
                JObject::null()
            }
        }
        ListOp::SetTag => {
            let i = pre!(list_tag_index(env, args));
            let element = pre!(env.get_object_array_element(args, 1));
            act!(env.call_method(
                &list,
                "set",
                "(ILjava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Int(i), JValue::Object(&element)],
            ));
            act!(boxed_bool(env, true))
        }
        ListOp::Remove => {
            let i = pre!(list_tag_index(env, args));
            let tag = pre!(nbt_tag_class(env, recv));
            // As `set`: the real method casts the removed element, so look at it first.
            let in_bounds = look_ahead!(&list, i, &tag);
            let old = act!(
                env.call_method(&list, "remove", GET, &[JValue::Int(i)])
                    .and_then(|v| v.l())
            );
            if !in_bounds {
                cast_after!(old, &tag, "remove");
            }
            old
        }
        ListOp::Clear => {
            act!(env.call_method(&list, "clear", "()V", &[]));
            JObject::null()
        }
        ListOp::HashCode => {
            let hash = act!(
                env.call_method(&list, "hashCode", "()I", &[])
                    .and_then(|v| v.i())
            );
            act!(boxed_int(env, hash))
        }
        ListOp::Equals => {
            let other = pre!(env.get_object_array_element(args, 0));
            if pre!(env.is_same_object(recv, &other)) {
                return Ok(act!(boxed_bool(env, true)).into_raw());
            }
            // `ListTag` is final: `instanceof ListTag` is this shim's own class.
            let class = pre!(env.get_object_class(recv));
            if other.is_null() || !pre!(env.is_instance_of(&other, &class)) {
                return Ok(act!(boxed_bool(env, false)).into_raw());
            }
            let theirs = pre!(env.get_field(&other, "list", LIST).and_then(|v| v.l()));
            if theirs.is_null() {
                return route;
            }
            // `Objects.equals(list, other.list)`, with `list` not null.
            let same = pre!(env.is_same_object(&list, &theirs))
                || act!(
                    env.call_method(
                        &list,
                        "equals",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&theirs)],
                    )
                    .and_then(|v| v.z())
                );
            act!(boxed_bool(env, same))
        }
        ListOp::ToString => {
            // `StringTagVisitor.visitList` appends `[`, each of `size()` elements, `]`.
            let n = pre!(
                env.call_method(&list, "size", "()I", &[])
                    .and_then(|v| v.i())
            );
            if n != 0 {
                return route;
            }
            act!(env.new_string("[]")).into()
        }
    };
    Ok(answer.into_raw())
}

/// A `CompoundTag` member run by `decaf.rt.CompoundTags` on the shim's own map, or `None` when
/// the call takes its route, with nothing changed and no exception pending. An answer of null
/// can leave the runtime's own exception pending, which the member then throws.
///
/// No bridge state is borrowed: `copy` builds the new shim through its own constructor, which
/// re-enters the bridge. A tag that ever crossed to the host is not answered here again
/// ([`State::mint`]).
fn compound_tag<'l>(
    env: &mut JNIEnv<'l>,
    op: jint,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Option<jobject> {
    if recv.is_null() || args.is_null() {
        return None;
    }
    decaf_hotspot::native::boundary(env, Some(std::ptr::null_mut()), |env| {
        let answer = env
            .call_static_method(
                COMPOUND_TAGS_RUNTIME,
                "call",
                "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Int(op), JValue::Object(recv), JValue::Object(args)],
            )
            .and_then(|value| value.l());
        match answer {
            // The runtime hands back the argument array itself for a call it does not answer.
            Ok(answer) => match env.is_same_object(&answer, args) {
                Ok(true) => None,
                Ok(false) => Some(answer.into_raw()),
                Err(e) => Some(compound_tag_thrown(env, &e)),
            },
            Err(e) => Some(compound_tag_thrown(env, &e)),
        }
    })
}

/// A `GsonHelper` read run by `decaf.rt.GsonReads`, or `None` when the call takes its route. An
/// answer of null leaves the read's own exception pending, as [`compound_tag`]'s can.
///
/// No bridge state is borrowed. The fast path's entry note covers the helpers these bodies call
/// (`convertToString`, `getType`): hooks are known per owner, and theirs is `GsonHelper` too.
fn gson_read<'l>(env: &mut JNIEnv<'l>, op: jint, args: &JObjectArray<'l>) -> Option<jobject> {
    if args.is_null() {
        return None;
    }
    decaf_hotspot::native::boundary(env, Some(std::ptr::null_mut()), |env| {
        let answer = env
            .call_static_method(
                GSON_READS_RUNTIME,
                "call",
                "(I[Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Int(op), JValue::Object(args)],
            )
            .and_then(|value| value.l());
        match answer {
            // The runtime hands back the argument array itself for a call it does not answer.
            Ok(answer) => match env.is_same_object(&answer, args) {
                Ok(true) => None,
                Ok(false) => Some(answer.into_raw()),
                Err(e) => Some(compound_tag_thrown(env, &e)),
            },
            Err(e) => Some(compound_tag_thrown(env, &e)),
        }
    })
}

/// A Java exception stays pending: the member throws it. Any other JNI failure throws the
/// bridge's usual `IllegalStateException`.
fn compound_tag_thrown(env: &mut JNIEnv, e: &jni::errors::Error) -> jobject {
    if !matches!(e, jni::errors::Error::JavaException) && !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new(
            "java/lang/IllegalStateException",
            "bridge JNI operation failed",
        );
    }
    std::ptr::null_mut()
}

/// The `int` index a `ListTag` stub boxes as its first argument.
fn list_tag_index<'l>(env: &mut JNIEnv<'l>, args: &JObjectArray<'l>) -> jni::errors::Result<i32> {
    let boxed = env.get_object_array_element(args, 0)?;
    env.call_method(&boxed, "intValue", "()I", &[])?.i()
}

/// `net.minecraft.nbt.Tag`, from the loader of the `ListTag` shim `recv`.
fn nbt_tag_class<'l>(env: &mut JNIEnv<'l>, recv: &JObject<'l>) -> jni::errors::Result<JClass<'l>> {
    let class = env.get_object_class(recv)?;
    let loader = env
        .call_method(&class, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string("net.minecraft.nbt.Tag")?;
    let tag = env
        .call_static_method(
            "java/lang/Class",
            "forName",
            "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
            &[
                JValue::Object(&name),
                JValue::Bool(0),
                JValue::Object(&loader),
            ],
        )?
        .l()?;
    Ok(JClass::from(tag))
}

fn boxed_int<'l>(env: &mut JNIEnv<'l>, n: i32) -> jni::errors::Result<JObject<'l>> {
    env.call_static_method(
        "java/lang/Integer",
        "valueOf",
        "(I)Ljava/lang/Integer;",
        &[JValue::Int(n)],
    )?
    .l()
}

fn boxed_bool<'l>(env: &mut JNIEnv<'l>, b: bool) -> jni::errors::Result<JObject<'l>> {
    env.call_static_method(
        "java/lang/Boolean",
        "valueOf",
        "(Z)Ljava/lang/Boolean;",
        &[JValue::Bool(u8::from(b))],
    )?
    .l()
}

/// The list's own exception is pending: the member throws it. Any other JNI failure throws
/// the bridge's usual `IllegalStateException`.
/// Whether the exception pending on `env` is an `IndexOutOfBoundsException`; cleared either way.
fn take_index_out_of_bounds(env: &mut JNIEnv) -> jni::errors::Result<bool> {
    let thrown = env.exception_occurred()?;
    env.exception_clear()?;
    if thrown.is_null() {
        return Ok(false);
    }
    let out_of_bounds = env.is_instance_of(&thrown, "java/lang/IndexOutOfBoundsException")?;
    env.delete_local_ref(thrown)?;
    Ok(out_of_bounds)
}

fn list_tag_thrown(env: &mut JNIEnv, e: jni::errors::Error) -> ListTagAnswer {
    if !matches!(e, jni::errors::Error::JavaException) && !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new(
            "java/lang/IllegalStateException",
            "bridge JNI operation failed",
        );
    }
    ListTagAnswer::Answered(std::ptr::null_mut())
}

extern "system" fn link_virtual<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
) -> jint {
    native_call(
        &mut env,
        -1,
        |_| "link virtual route".into(),
        |s, env| {
            let member = MethodRef {
                owner: env.get_string(&owner)?.into(),
                name: env.get_string(&name)?.into(),
                descriptor: env.get_string(&desc)?.into(),
            };
            s.routes
                .link(RouteSpec {
                    kind: RouteKind::Virtual,
                    member,
                })
                .map_err(Fail::Refuse)
        },
    )
}

/// The Java caller has proved both release shim classes and adjacency.
/// A rejected query falls back to the original instructions and their counts.
extern "system" fn exact_version_query<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    current: JObject<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "immediate game version".into(),
        |s, env| {
            if !s.pinned_fabric_surface() {
                return Ok(0);
            }
            s.ensure_models_bound()?;
            let current = if current.is_null() {
                None
            } else {
                Some(s.decode_value(env, &current, "Ljava/lang/Object;")?)
            };
            if !s.backend.host().exact_version_query(current.as_ref()) {
                return Ok(0);
            }
            s.backend.host_calls += 2;
            Ok(1)
        },
    )
}

/// Only the rewriter's adjacent accessor can consume this answer. A miss (-1) leaves
/// both original calls in place, including their usual unknown-value accounting.
extern "system" fn pack_component<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    version: JObject<'l>,
    pack: JObject<'l>,
    minor: jboolean,
) -> jint {
    native_call(
        &mut env,
        -1,
        |_| "net/minecraft/WorldVersion#packVersion".into(),
        |s, env| {
            if version.is_null()
                || pack.is_null()
                || !s.facts.pinned_fabric_surface()
                || !s.routes.uses_facts(&s.facts)
            {
                return Ok(-1);
            }
            s.ensure_models_bound()?;
            let version = s.decode_value(env, &version, "Ljava/lang/Object;")?;
            // Resolve the verified enum object through the same handle and static-field
            // route as a normal call, including the first crossing's host accounting.
            let pack = s.decode_value(env, &pack, "Lnet/minecraft/server/packs/PackType;")?;
            let Some((major, sub)) = s.backend.host().world_pack_format(&version, &pack) else {
                return Ok(-1);
            };
            // Both packVersion and its component accessor were modelled.
            s.backend.host_calls += 2;
            s.backend
                .note_hooked_members(registration_effects::PACK_COMPONENT_MEMBERS);
            Ok(if minor != 0 { sub } else { major })
        },
    )
}

/// `Carriers.enumDecode` reads a value of a verified `fromEnum` codec in Java, with no routed
/// call. The game members that read stands for are still answered without their handlers.
extern "system" fn note_enum_read<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>) {
    native_call(
        &mut env,
        (),
        |_| "net/minecraft/util/StringRepresentable$StringRepresentableCodec#decode".into(),
        |s, _| {
            s.ensure_models_bound()?;
            s.backend.host_calls += 1;
            s.backend
                .note_hooked_members(registration_effects::ENUM_READ_MEMBERS);
            Ok(())
        },
    )
}

extern "system" fn carrier_instance_of<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    operand: JObject<'l>,
    target: JString<'l>,
    injected: JString<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "carrier instanceof".into(),
        |s, env| {
            if operand.is_null() {
                return Ok(0);
            }
            let wanted: String = env.get_string(&target)?.into();
            let value = s.decode_value(env, &operand, "Ljava/lang/Object;")?;
            if !matches!(&value, Value::Host(h) if h.kind() != HostKind::JarObject) {
                return Ok(jboolean::from(s.is_instance_of(env, &operand, &wanted)?));
            }
            // The carrier is a plain `Block`, so `GameMixins.checkName` can't see that the block
            // it names has a class a selected Mixin adds the interface to.
            // Unknown when a selected Mixin on `Blocks` may have changed that class.
            if let Some((id, _)) = hotspot_api::blocks::named_vanilla_block(&value) {
                let known = s.backend.host().vanilla_block_class(id);
                let exact: JObject = match known {
                    Some(class) => env.new_string(class)?.into(),
                    None => JObject::null(),
                };
                let row = env
                    .call_static_method(
                        "decaf/rt/GameMixins",
                        "unwovenBlock",
                        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                        &[JValue::Object(&target), JValue::Object(&exact)],
                    )?
                    .l()?;
                if !row.is_null() {
                    let row: String = env.get_string(&JString::from(row))?.into();
                    return Err(Fail::Refuse(row));
                }
                if known.is_some() {
                    let injected: Option<String> = if injected.is_null() {
                        None
                    } else {
                        Some(env.get_string(&injected)?.into())
                    };
                    let in_game = s.pinned_fabric_surface()
                        && crate::loader::builtin_roots::server_class(&wanted)
                        // The client's jar lacks some of the dedicated server's classes.
                        && (s.backend.host().is_dedicated_server()
                            || !wanted.starts_with("net/minecraft/server/"));
                    let instance = s
                        .backend
                        .session()
                        .enter()
                        .carrier_block_instance(&value, &wanted, injected.as_deref(), in_game)
                        .map_err(native_fail)?;
                    if let Some(instance) = instance {
                        return Ok(jboolean::from(instance));
                    }
                }
            }
            let answer = s
                .backend
                .session()
                .enter()
                .carrier_instance_of(&value, &wanted)
                .map_err(native_fail)?;
            Ok(jboolean::from(answer))
        },
    )
}

extern "system" fn carrier_check_cast<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    operand: JObject<'l>,
    target: JString<'l>,
) {
    native_call(
        &mut env,
        (),
        |_| "carrier checkcast".into(),
        |s, env| {
            if operand.is_null() {
                return Ok(());
            }
            let wanted: String = env.get_string(&target)?.into();
            // A verified iterator result may be assigned to its declared type.
            // This proves only the cast. No server handle is read or restored.
            if matches!(
                wanted.as_str(),
                "net/minecraft/server/level/ServerLevel" | "net/minecraft/world/level/Level"
            ) && s.backend.host().server_views_stopped()
                && s.retained_level_identity(env, &operand)?
            {
                return Ok(());
            }
            let value = s.decode_value(env, &operand, "Ljava/lang/Object;")?;
            if !matches!(&value, Value::Host(h) if h.kind() != HostKind::JarObject) {
                return Ok(());
            }
            if let Some(call) = s
                .backend
                .session()
                .enter()
                .carrier_check_cast(&value, &wanted)
                .map_err(native_fail)?
            {
                return Err(Fail::Placeholder(call));
            }
            Ok(())
        },
    );
}

/// Class.forName returns before any static field has to cross the bridge.
/// Promote live siblings now, while their Java weak references are observable.
extern "system" fn initialize_key_owner<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    owner: JString<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "java/lang/Class#forName".into(),
        |s, env| {
            let owner: String = env.get_string(&owner)?.into();
            if !s.pinned_fabric_surface()
                || !s.backend.host().observe_key_class_initialization(&owner)
            {
                return Ok(0);
            }
            s.promote_static_keys(env)?;
            Ok(1)
        },
    )
}

/// `Bridge.keyCategoriesExact(fabricSort)`: whether the launch's selection leaves the local input
/// overlay's `KeyMapping.Category` exact (`StdHost::key_categories_exact`).
extern "system" fn key_categories_exact(
    mut env: JNIEnv,
    _c: JClass,
    fabric_sort: jboolean,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "KeyMapping.Category selection".into(),
        |s, _| {
            Ok(jboolean::from(
                s.pinned_fabric_surface()
                    && s.backend.host().key_categories_exact(fabric_sort != 0),
            ))
        },
    )
}

/// `Bridge.keyMixinsReviewed(owner)`: whether every Mixin the launch selected on a key input class
/// is one whose file was read (`StdHost::key_mixins_reviewed`).
extern "system" fn key_mixins_reviewed<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    owner: JString<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "KeyMapping selection".into(),
        |s, env| {
            let owner: String = env.get_string(&owner)?.into();
            Ok(jboolean::from(
                s.pinned_fabric_surface() && s.backend.host().key_mixins_reviewed(&owner),
            ))
        },
    )
}

/// A local parser can omit a missing library only in the same verified launch
/// that planned it. Even a cached rewrite must establish admission at run time.
extern "system" fn server_option_session(mut env: JNIEnv, _c: JClass) -> jlong {
    native_call(
        &mut env,
        0,
        |_| "server option source".into(),
        |s, _| {
            Ok(if s.empty_server_arguments && s.pinned_fabric_surface() {
                s.session_id as jlong
            } else {
                0
            })
        },
    )
}

/// Do not rely on Entrypoints.realLoader here. Even a warm receiver must be
/// admitted on this thread and match the current session's strong JNI root.
/// Looking up the host key directly avoids a synthetic FabricLoader.getInstance()
/// call and never mints a handle for a retained or foreign receiver.
extern "system" fn query_fabric_launch_arguments<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    receiver: JObject<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "net/fabricmc/loader/api/FabricLoader#getLaunchArguments(Z)[Ljava/lang/String;".into(),
        |s, env| {
            if !s.empty_server_arguments || !s.pinned_fabric_surface() {
                return Ok(0);
            }
            let loader = Value::Host(HostRef::new(HostKind::FabricLoaderInstance, ""));
            let Some(pin) = s.handles.id(&loader).and_then(|id| s.session_pins.get(&id)) else {
                return Ok(0);
            };
            if !env.is_same_object(pin.as_obj(), &receiver)? {
                return Ok(0);
            }
            s.backend.host_calls += 1;
            Ok(1)
        },
    )
}

/// `LoaderStorage.java` hands a mod the loader's `entryMap`.
extern "system" fn expose_entrypoint_storage(mut env: JNIEnv, _c: JClass) {
    native_call(
        &mut env,
        (),
        |_| "net/fabricmc/loader/impl/entrypoint/EntrypointStorage#entryMap".into(),
        |s, _| {
            s.backend.host().expose_fabric_entrypoint_storage();
            Ok(())
        },
    )
}

extern "system" fn carrier_get_class<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    receiver: JObject<'l>,
) {
    native_call(
        &mut env,
        (),
        |_| "java/lang/Object#getClass()Ljava/lang/Class;".into(),
        |s, env| {
            if receiver.is_null() {
                return Ok(());
            }
            let value = s.decode_value(env, &receiver, "Ljava/lang/Object;")?;
            if !matches!(&value, Value::Host(h) if h.kind() != HostKind::JarObject) {
                return Ok(());
            }
            let call = s
                .backend
                .session()
                .enter()
                .carrier_get_class(&value)
                .map_err(native_fail)?;
            Err(Fail::Placeholder(call))
        },
    );
}

extern "system" fn get_static<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, id: jint) -> jobject {
    game_init_trace::crossing(Crossing::StaticRead, id);
    native_object(
        &mut env,
        |s| s.member_text(id),
        |s, env| {
            s.boxed_answer(
                env,
                id,
                Some(RouteKind::StaticField),
                &JObject::null(),
                None,
            )
        },
    )
}

extern "system" fn get_field<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    id: jint,
    recv: JObject<'l>,
) -> jobject {
    game_init_trace::crossing(Crossing::FieldRead, id);
    native_object(
        &mut env,
        |s| s.member_text(id),
        |s, env| s.boxed_answer(env, id, Some(RouteKind::InstanceField), &recv, None),
    )
}

extern "system" fn link_handle<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, h: JObject<'l>) -> jlong {
    native_call(
        &mut env,
        0,
        |_| "link handle".into(),
        |s, env| s.link_handle(env, &h),
    )
}

extern "system" fn link_receiver<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, h: JObject<'l>) -> jlong {
    native_call(
        &mut env,
        0,
        |_| "link receiver".into(),
        |s, env| s.link_receiver(env, &h),
    )
}

extern "system" fn release(mut env: JNIEnv, class: JClass, id: jlong) {
    decaf_hotspot::native::boundary(&mut env, (), |env| {
        let result = (|| {
            check_active()?;
            // The Java-owned reaper has cleanup access only. Ordinary Java
            // threads cannot claim that access or enter the host dispatcher.
            if !env
                .call_static_method(&class, "isReaper", "()Z", &[])?
                .z()?
            {
                return Err(Fail::WrongThread);
            }
            with_active_state(|s| {
                if let Some(value) = s.handles.remove(id) {
                    s.release_handle_value(id, &value);
                    s.handle_released(id);
                }
                Ok(())
            })
        })();
        if let Err(fail) = result {
            reject(env, fail);
        }
    });
}

/// `Bridge.refuse(what)`: count, and hand back the exception for Java to throw.
/// `Bridge.refuse(what)`: the exception for a shim to throw. It logs itself.
extern "system" fn refuse<'l>(mut env: JNIEnv<'l>, _c: JClass<'l>, what: JString<'l>) -> jobject {
    decaf_hotspot::native::boundary(&mut env, std::ptr::null_mut(), |env| {
        let built = env
            .get_string(&what)
            .map(String::from)
            .map_err(Fail::from)
            .and_then(|text| refused(env, &text));
        match built {
            Ok(object) => object.into_raw(),
            Err(fail) => {
                native_failure(env, fail, |_| "refuse".into());
                std::ptr::null_mut()
            }
        }
    })
}

/// `Bridge.countAndRefuse(owner, name, desc, site)`: record a counted host call for
/// `owner#name desc` and hand back a `decaf.rt.Refused` with `#705` unknown-value wording.
extern "system" fn count_and_refuse<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    owner: JString<'l>,
    name: JString<'l>,
    desc: JString<'l>,
    site: JString<'l>,
) -> jobject {
    worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        let text = retrying(env, |s, env| {
            let owner: String = env.get_string(&owner)?.into();
            let name: String = env.get_string(&name)?.into();
            let desc: String = env.get_string(&desc)?.into();
            let site: String = env.get_string(&site)?.into();
            let member = MethodRef {
                owner: owner.clone(),
                name: name.clone(),
                descriptor: desc.clone(),
            };
            s.backend.note_poi_map_exposed(&member);
            s.backend.note_holder_rebinding(&member, true);
            s.backend.host().note_used_unknown_value(&member);
            s.backend
                .session()
                .enter()
                .record_unknown_host_call(&member)
                .map_err(native_fail)?;
            Ok(format!(
                "{site}: unknown value from counted host call {owner}#{name}{desc} was used"
            ))
        });
        let text = match text {
            Ok(text) => text,
            Err(fail) => {
                native_failure(env, fail, |_| "countAndRefuse".into());
                return std::ptr::null_mut();
            }
        };
        ALREADY_COUNTED.set(true);
        match refused(env, &text) {
            Ok(object) => object.into_raw(),
            Err(fail) => {
                ALREADY_COUNTED.set(false);
                native_failure(env, fail, |_| "countAndRefuse".into());
                std::ptr::null_mut()
            }
        }
    })
}

/// One gate for all audited DFU allocations. Only the checked factory call can supply
/// operands. The existing string-only JNI entry can never mint an uninitialized $2.
fn allocate_dfu_codec<'l>(
    env: &mut JNIEnv<'l>,
    name: &str,
    operands: Option<(&JObject<'l>, &JObject<'l>)>,
) -> Result<JObject<'l>, Fail> {
    if !is_verified_dfu_codec_shim(name) {
        return Err(Fail::Refuse(format!(
            "allocateExactDfuShim: {name} is not in EXACT_SHIM_DFU_CODEC"
        )));
    }
    if (name == COMPRESSED_CODEC) != operands.is_some() {
        return Err(Fail::Refuse(format!(
            "allocateExactDfuShim: invalid captures for {name}"
        )));
    }
    let jname = env.new_string(name)?;
    let cls_obj = env
        .call_static_method(
            "decaf/rt/Driver",
            "classFor",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&jname)],
        )?
        .l()?;
    let _ = env.delete_local_ref(jname);
    if cls_obj.is_null() {
        return Err(Fail::Refuse(format!(
            "allocateExactDfuShim: class {name} not loadable"
        )));
    }
    let cls = JClass::from(cls_obj);
    if operands.is_some()
        && !env
            .call_static_method(
                "decaf/rt/Carriers",
                "isCompressedCodecShim",
                "(Ljava/lang/Class;)Z",
                &[JValue::Object(&cls)],
            )?
            .z()?
    {
        return Err(Fail::Refuse("unaudited compressed codec shim".into()));
    }
    let allocated = env.alloc_object(&cls);
    let _ = env.delete_local_ref(cls);
    let object = allocated?;
    if let Some((normal, compressed)) = operands {
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        env.set_field(&object, "val$normal", CODEC, JValue::Object(normal))?;
        env.set_field(&object, "val$compressed", CODEC, JValue::Object(compressed))?;
    }
    Ok(object)
}

/// String-only JNI entry point for the remaining audited DFU codec classes.
extern "system" fn allocate_exact_dfu_shim<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    internal: JString<'l>,
) -> jobject {
    decaf_hotspot::native::boundary(&mut env, std::ptr::null_mut(), |env| {
        let result: Result<jobject, Fail> = (|| {
            let name: String = env.get_string(&internal)?.into();
            Ok(allocate_dfu_codec(env, &name, None)?.into_raw())
        })();
        match result {
            Ok(obj) => obj,
            Err(fail) => {
                native_failure(env, fail, |_| "allocateExactDfuShim".into());
                std::ptr::null_mut()
            }
        }
    })
}

extern "system" fn alias(
    mut env: JNIEnv,
    _class: JClass,
    declaration: jint,
    owner: JString,
) -> jint {
    native_call(
        &mut env,
        -1,
        |s| s.member_text(declaration),
        |s, env| {
            let owner: String = env.get_string(&owner)?.into();
            let route = s.route(declaration)?;
            if route.member.owner == owner {
                return Ok(declaration);
            }
            let spec = RouteSpec {
                kind: route.kind,
                member: MethodRef {
                    owner,
                    ..route.member.clone()
                },
            };
            let id = s.routes.link(spec).map_err(Fail::Refuse)?;
            // An alias of a fast route is answered as its declaration is.
            if let Some(fast) = fast_route(declaration) {
                fast_routes_push(id, fast);
            }
            Ok(id)
        },
    )
}

/// `Bridge.refuseConstructor(member, superclass)`: count the constructor's member
/// key, then hand back the exception for the shim to throw.
extern "system" fn refuse_constructor(
    mut env: JNIEnv,
    _class: JClass,
    id: jint,
    parent: JString,
) -> jobject {
    worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        // The count is taken under the borrow. The exception is built after it,
        // since its constructor logs the refusal through a native.
        let text = retrying(env, |s, env| {
            if s.route(id)?.member.name != "<init>" {
                return Err(Fail::Refuse(
                    "external superclass diagnostic requires a constructor route".into(),
                ));
            }
            let parent: String = env.get_string(&parent)?.into();
            let site = s.member_text(id);
            *s.constructor_counts.entry(site.clone()).or_default() += 1;
            s.constructor_counts_total += 1;
            Ok(Ok(format!(
                "{site}: external superclass constructor {parent}"
            )))
        });
        let text = match text {
            Ok(Ok(text)) => text,
            Ok(Err(fail)) | Err(fail) => {
                native_failure(env, fail, |s| s.member_text(id));
                return std::ptr::null_mut();
            }
        };
        match refused(env, &text) {
            Ok(object) => object.into_raw(),
            Err(fail) => {
                native_failure(env, fail, |_| "refuseConstructor".into());
                std::ptr::null_mut()
            }
        }
    })
}

const COMPONENT_BUILDER: &str = "net/minecraft/core/component/DataComponentType$Builder";
const COMPONENT_TYPE: &str = "net/minecraft/core/component/DataComponentType";

/// These fields are canonical constants in the game models. UUIDUtil.CODEC and
/// CustomData.CODEC, BlockState.CODEC and ItemContainerContents.CODEC have verified JVM classes. CompoundTag.CODEC is the attachment codec root.
/// Dispatch both real members. The intermediate Value stays in the interpreter, exactly as
/// it would between two interpreted instructions. An actual Codec result still goes through
/// the regular exact-shim gate, including when the mod reads it back from a built type.
extern "system" fn set_component_codec(
    mut env: JNIEnv,
    _class: JClass,
    object: JObject,
    source: jint,
) -> jboolean {
    // Carriers.componentCodecSource verifies the declaring class before selecting a tag.
    const UUID: jint = 0;
    const CUSTOM_DATA_STREAM: jint = 1;
    const COMPOUND_TAG: jint = 2;
    const CUSTOM_DATA: jint = 3;
    const BLOCK_STATE: jint = 4;
    const CONTAINER_CONTENTS: jint = 5;
    let (owner, name, descriptor, method, setter_desc) = match source {
        UUID | COMPOUND_TAG | CUSTOM_DATA | BLOCK_STATE | CONTAINER_CONTENTS => (
            match source {
                UUID => "net/minecraft/core/UUIDUtil",
                BLOCK_STATE => "net/minecraft/world/level/block/state/BlockState",
                CUSTOM_DATA => "net/minecraft/world/item/component/CustomData",
                CONTAINER_CONTENTS => vanilla_statics::CONTAINER_CONTENTS,
                _ => "net/minecraft/nbt/CompoundTag",
            },
            "CODEC",
            "Lcom/mojang/serialization/Codec;",
            "persistent",
            "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/core/component/DataComponentType$Builder;",
        ),
        CUSTOM_DATA_STREAM => (
            "net/minecraft/world/item/component/CustomData",
            "STREAM_CODEC",
            "Lnet/minecraft/network/codec/StreamCodec;",
            "networkSynchronized",
            "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/core/component/DataComponentType$Builder;",
        ),
        _ => return 0,
    };
    native_call(
        &mut env,
        0,
        |_| format!("{COMPONENT_BUILDER}#{method}{setter_desc}"),
        |s, env| {
            if object.is_null()
                || s.backend.host_only
                || !s.facts.pinned_fabric_surface()
                || !s.routes.uses_facts(&s.facts)
            {
                return Ok(0);
            }
            let Answer::Long(id) =
                s.upcall(env, Upcall::Describe, &[JValue::Object(&object).as_jni()])?
            else {
                return Err(Fail::Jni);
            };
            let Some(receiver @ Value::Host(h)) = s.handles.get(id) else {
                return Ok(0);
            };
            if s.handles.java_origin(id)
                || java_allocated(receiver)
                || h.kind() != HostKind::JarObject
                || h.class() != Some(COMPONENT_BUILDER)
            {
                return Ok(0);
            }
            let receiver = receiver.clone();
            let (Some(field), Some(setter)) = (
                s.routes.static_field(owner, name, descriptor),
                s.routes.declared(COMPONENT_BUILDER, method, setter_desc),
            ) else {
                return Ok(0);
            };
            let field = Arc::clone(s.route(field)?);
            let setter = Arc::clone(s.route(setter)?);
            if setter.kind != RouteKind::Virtual {
                return Ok(0);
            }
            s.ensure_models_bound()?;
            let codec = if source == CONTAINER_CONTENTS {
                // A Mixin that may change the field leaves the original pair, which counts it.
                if !s.selected_mixins_leave(owner, name, descriptor, &[]) {
                    return Ok(0);
                }
                let Some(codec) = StdHost::container_contents_codec(&field.member) else {
                    return Ok(0);
                };
                s.backend.host_calls += 1;
                codec
            } else {
                s.backend.dispatch(&field, None, &[], &[])?
            };
            if let Some(call) = placeholder_call(&codec) {
                return Err(Fail::Placeholder(call));
            }
            let verified = match &codec {
                Value::Host(h)
                    if h.canonical() && s.backend.host().is_strongly_reachable_handle(h) =>
                {
                    match source {
                        UUID | CUSTOM_DATA | BLOCK_STATE | CONTAINER_CONTENTS => {
                            h.kind() == HostKind::OpaqueCodec
                                && h.class() == Some("com/mojang/serialization/Codec$2")
                        }
                        CUSTOM_DATA_STREAM => {
                            h.kind() == HostKind::OpaqueCodec
                                && h.declared_types()
                                    .contains(&"net/minecraft/network/codec/StreamCodec")
                        }
                        COMPOUND_TAG => {
                            h.kind() == HostKind::ModelledCodec
                                && h.declared_types()
                                    .contains(&"com/mojang/serialization/Codec")
                        }
                        _ => false,
                    }
                }
                _ => false,
            };
            if !verified {
                return Err(Fail::Refuse("unverified component codec".into()));
            }
            let result =
                s.backend
                    .dispatch(&setter, Some(&receiver), std::slice::from_ref(&codec), &[])?;
            if let Some(call) = placeholder_call(&result) {
                return Err(Fail::Placeholder(call));
            }
            let stored = s
                .backend
                .host()
                .data_component_inputs(&receiver)
                .and_then(|inputs| inputs[usize::from(source == CUSTOM_DATA_STREAM)]);
            if result != receiver || stored != Some(&codec) {
                return Err(Fail::Refuse(
                    "unconfirmed data component builder update".into(),
                ));
            }
            s.root_component_inputs(env, &receiver, &object)?;
            Ok(1)
        },
    )
}

/// `Bridge.declaredRoute`: the route of a shim's declared method, for an inherited
/// call site that is being linked. The call site keeps the result.
extern "system" fn declared_route(
    mut env: JNIEnv,
    _class: JClass,
    owner: JString,
    name: JString,
    desc: JString,
) -> jint {
    native_call(
        &mut env,
        -1,
        |_| "declared route".into(),
        |s, env| {
            let (owner, name, descriptor): (String, String, String) = (
                env.get_string(&owner)?.into(),
                env.get_string(&name)?.into(),
                env.get_string(&desc)?.into(),
            );
            s.routes
                .declared(&owner, &name, &descriptor)
                .ok_or_else(|| {
                    Fail::Refuse(format!("no declared route for {owner}#{name}{descriptor}"))
                })
        },
    )
}

fn crossing<'l, T: Copy>(env: &mut JNIEnv<'l>, fallback: T, run: impl FnOnce() -> T) -> T {
    worker_boundary(env, fallback, |env| {
        if let Err(fail) = check_thread().and_then(|()| check_active()) {
            reject(env, fail);
            return fallback;
        }
        run()
    })
}

/// The crossing benchmarks' natives never retain JNI state.
extern "system" fn nop(mut env: JNIEnv, _c: JClass) {
    crossing(&mut env, (), || ());
}

extern "system" fn hot(mut env: JNIEnv, _c: JClass, x: jlong) -> jlong {
    crossing(&mut env, 0, || x.wrapping_mul(31).wrapping_add(7))
}

extern "system" fn check_admitted(mut env: JNIEnv, _class: JClass) {
    worker_boundary(&mut env, (), |env| {
        if let Err(fail) = check_thread().and_then(|()| check_active()) {
            reject(env, fail);
        }
    })
}

/// An embedder keeps the installation between dispatch windows. Reserve the
/// same lifecycle as scope before registration, including on a nested start.
pub(crate) struct Embedded {
    installation: Option<Installation>,
    _context: RestoreContext,
}

pub(crate) fn open_embedded(
    env: &mut JNIEnv,
    state: State,
    deadline: Option<std::time::Instant>,
) -> Result<Embedded, String> {
    LIFECYCLE
        .compare_exchange(
            QUIESCED,
            STARTING_OR_CLOSING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .map_err(|_| "bridge already has a session".to_owned())?;
    let mut guard = Embedded {
        installation: None,
        _context: RestoreContext(THREAD_CONTEXT.get()),
    };
    register(env)?;
    let mut installation = try_install(state)?;
    installation.embedded = true;
    if let Some(deadline) = deadline {
        installation.set_start_deadline(deadline);
    }
    guard.installation = Some(installation);
    Ok(guard)
}

impl Drop for Embedded {
    fn drop(&mut self) {
        // Release all global references before joining the reaper. Never join
        // under STATE, including on a failed installation or an unwind.
        drop(self.installation.take());
        let stopped = with_installed_env(|env| {
            if let Ok(carriers) = env.find_class("decaf/rt/Carriers") {
                let _ = env.call_static_method(&carriers, "reset", "()V", &[]);
                let _ = env.delete_local_ref(carriers);
            }
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            env.call_static_method("decaf/rt/Bridge", "shutdown", "()V", &[])
                .map(|_| ())
                .map_err(|e| format!("bridge shutdown: {e}: {}", crate::java_error(env)))
        });
        match stopped {
            Ok(()) => LIFECYCLE.store(QUIESCED, Ordering::Release),
            Err(why) => mark_jvm_poisoned(why),
        }
    }
}

/// Run one bridge session while its owner thread is attached to HotSpot.
pub fn scope<'l, T>(
    env: &mut JNIEnv<'l>,
    run: impl FnOnce(&mut JNIEnv<'l>) -> Result<T, String>,
) -> Result<T, String> {
    let class = env
        .find_class("decaf/rt/Bridge")
        .map_err(|e| format!("{e}: {}", crate::java_error(env)))?;
    LIFECYCLE
        .compare_exchange(
            QUIESCED,
            STARTING_OR_CLOSING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .map_err(|_| "bridge already has a session".to_owned())?;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        register(env)?;
        with_thread(|| run(env))
    }));

    if let Some(ledger) = ledger_for_session(active_session_id()) {
        // Even if a closure retained its installation, scope owns the shutdown boundary.
        let session_id = ledger.lock().unwrap_or_else(|e| e.into_inner()).session_id;
        drop(Installation {
            session_id,
            single_launch: false,
            embedded: false,
            owns_admission: false,
            _owner: std::marker::PhantomData,
        });
    }
    LIFECYCLE.store(STARTING_OR_CLOSING, Ordering::Release);
    *ACTIVE_FACTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    FACTS_EPOCH.fetch_add(1, Ordering::AcqRel);
    let mut state = STATE.lock().as_mut().take();
    if let Some(state) = state.as_mut() {
        state
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .closed = true;
        state.backend.finish();
    }
    // Drop the slab and its global JNI roots on this attachment before
    // joining the Java reaper. Joining while holding STATE would deadlock
    // if the reaper were queued in its last release native.
    drop(state);
    let pending = env
        .exception_check()
        .unwrap_or(false)
        .then(|| crate::java_error(env));
    // S0-m3: clear Java's dispatch-thread cache only after capturing any pending exception.
    clear_dispatch_thread();
    if let Ok(carriers) = env.find_class("decaf/rt/Carriers") {
        let _ = env.call_static_method(&carriers, "reset", "()V", &[]);
        let _ = env.delete_local_ref(carriers);
    } else {
        let _ = env.exception_clear();
    }
    let stopped = env
        .call_static_method(&class, "shutdown", "()V", &[])
        .map_err(|e| format!("bridge shutdown: {e}: {}", crate::java_error(env)));
    if stopped.is_ok() {
        LIFECYCLE.store(QUIESCED, Ordering::Release);
    }
    let result = match result {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    stopped?;
    if result.is_ok()
        && let Some(error) = active_or_bootstrap_ledger()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .supervision_error
            .take()
    {
        return Err(error);
    }
    if let Some(error) = pending
        && result.is_ok()
    {
        return Err(error);
    }
    result
}

/// `Bridge.isShim`: check whether `internal_name` is a shim class of surface `digest`
/// directly from Rust's mmap'd `Facts` table, returning `1` (shim), `0` (not a shim),
/// or `-1` when no bridge session with matching `digest` is installed or the session
/// lock cannot be taken without re-entering.
extern "system" fn is_shim(
    mut env: JNIEnv,
    _class: JClass,
    digest: JString,
    internal_name: JString,
) -> jint {
    decaf_hotspot::native::boundary(&mut env, -1, |env| {
        if !is_lifecycle_active()
            || THREAD_CONTEXT.get() == ThreadContext::InCall
            || digest.is_null()
            || internal_name.is_null()
        {
            return -1;
        }
        let Ok(digest): Result<String, _> = env.get_string(&digest).map(Into::into) else {
            let _ = env.exception_clear();
            return -1;
        };
        let Ok(name): Result<String, _> = env.get_string(&internal_name).map(Into::into) else {
            let _ = env.exception_clear();
            return -1;
        };
        let Some(guard) = STATE.try_lock() else {
            return -1;
        };
        let Some(state) = guard.as_ref() else {
            return -1;
        };
        if !is_lifecycle_active()
            || !context_matches(state.session_id)
            || state.facts.full_surface_digest() != Some(digest.as_str())
        {
            return -1;
        }
        i32::from(state.facts.contains_class(&name))
    })
}

/// Whether `internal` (`net/minecraft/Foo`) is a shim class of the active session's facts, as
/// `Carriers.isShimClass` answers Java: an embedder's question that holds no state borrow.
pub fn is_shim_class(internal: &str) -> bool {
    ACTIVE_FACTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|facts| facts.contains_class(internal))
}

/// The active session's facts, for a diagnostic that asks about many classes.
pub(crate) fn active_facts() -> Option<Arc<Facts>> {
    ACTIVE_FACTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// `Carriers.isShimClass`: check whether `internal_name` is a shim class in the active
/// session's `Facts` mirror (short-held `ACTIVE_FACTS` mutex, separate from `STATE`).
extern "system" fn carrier_is_shim_class(
    mut env: JNIEnv,
    _class: JClass,
    internal_name: JString,
) -> jni::sys::jboolean {
    decaf_hotspot::native::boundary(&mut env, 0, |env| {
        if internal_name.is_null() {
            return 0;
        }
        let Ok(name): Result<String, _> = env.get_string(&internal_name).map(Into::into) else {
            let _ = env.exception_clear();
            return 0;
        };
        let facts = ACTIVE_FACTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        u8::from(facts.is_some_and(|f| f.contains_class(&name)))
    })
}

/// `Carriers.factsEpoch`: monotonic counter bumped on every `install`, `Installation::drop`,
/// and `scope` exit so `Carriers.CACHE` never serves a carrier from an earlier session's `Facts`.
extern "system" fn carrier_facts_epoch(_env: JNIEnv, _class: JClass) -> jni::sys::jlong {
    FACTS_EPOCH.load(Ordering::Acquire) as jni::sys::jlong
}

/// `Carriers.shimDeclaresMethod`: check whether the active session's `Facts` declares an instance
/// method `(name, desc)` on shim class `owner` (proving `ShimGen` generated a `Bridge.call` stub
/// for it, rather than inheriting `Object` or javac `ObjectMethods`).
extern "system" fn carrier_shim_declares_method(
    mut env: JNIEnv,
    _class: JClass,
    owner: JString,
    name: JString,
    desc: JString,
) -> jni::sys::jboolean {
    decaf_hotspot::native::boundary(&mut env, 0, |env| {
        if owner.is_null() || name.is_null() || desc.is_null() {
            return 0;
        }
        let (Ok(owner), Ok(name), Ok(desc)): (
            Result<String, _>,
            Result<String, _>,
            Result<String, _>,
        ) = (
            env.get_string(&owner).map(Into::into),
            env.get_string(&name).map(Into::into),
            env.get_string(&desc).map(Into::into),
        ) else {
            let _ = env.exception_clear();
            return 0;
        };
        let facts = ACTIVE_FACTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let declared = facts.is_some_and(|f| {
            if f.lookup_member(false, false, &owner, &name, &desc)
                .is_some()
            {
                return true;
            }
            if !f.has_member_hash() {
                return (0..f.member_count())
                    .filter_map(|i| f.try_member(i))
                    .any(|m| {
                        !m.field
                            && !m.is_static
                            && m.owner == owner
                            && m.name == name
                            && m.desc == desc
                    });
            }
            false
        });
        u8::from(declared)
    })
}

fn native(name: &str, sig: &str, fn_ptr: *mut std::ffi::c_void) -> jni::NativeMethod {
    jni::NativeMethod {
        name: name.into(),
        sig: sig.into(),
        fn_ptr,
    }
}

fn register_on(env: &mut JNIEnv, class: &JClass) -> Result<(), String> {
    // Capture the active JVM before any bridge install or reset can run (R7 NB1).
    if let Ok(vm) = env.get_java_vm() {
        *BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner()) = Some(vm);
    }
    let mut methods = vec![
        native(
            "call",
            "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
            call as *mut std::ffi::c_void,
        ),
        native(
            "linkVirtual",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
            link_virtual as *mut std::ffi::c_void,
        ),
        native(
            "carrierInstanceOf",
            "(Ljava/lang/Object;Ljava/lang/String;Ljava/lang/String;)Z",
            carrier_instance_of as *mut std::ffi::c_void,
        ),
        native(
            "carrierCheckCast",
            "(Ljava/lang/Object;Ljava/lang/String;)V",
            carrier_check_cast as *mut std::ffi::c_void,
        ),
        native(
            "gameFileReselected",
            "()V",
            crate::game_file_effects::reselected as *mut std::ffi::c_void,
        ),
        native(
            "initializeKeyOwner",
            "(Ljava/lang/String;)Z",
            initialize_key_owner as *mut std::ffi::c_void,
        ),
        native(
            "keyCategoriesExact",
            "(Z)Z",
            key_categories_exact as *mut std::ffi::c_void,
        ),
        native(
            "keyMixinsReviewed",
            "(Ljava/lang/String;)Z",
            key_mixins_reviewed as *mut std::ffi::c_void,
        ),
        native(
            "serverOptionSession",
            "()J",
            server_option_session as *mut std::ffi::c_void,
        ),
        native(
            "exposeEntrypointStorage",
            "()V",
            expose_entrypoint_storage as *mut std::ffi::c_void,
        ),
        native(
            "queryFabricLaunchArguments",
            "(Ljava/lang/Object;)Z",
            query_fabric_launch_arguments as *mut std::ffi::c_void,
        ),
        native(
            "carrierGetClass",
            "(Ljava/lang/Object;)V",
            carrier_get_class as *mut std::ffi::c_void,
        ),
        native(
            "vanillaItemKey",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            root_stream::vanilla_item_key as *mut std::ffi::c_void,
        ),
        native(
            "vanillaItem",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            root_stream::vanilla_item as *mut std::ffi::c_void,
        ),
        native(
            "ingredientKeys",
            "(Ljava/lang/Object;)[Ljava/lang/Object;",
            root_stream::ingredient_keys as *mut std::ffi::c_void,
        ),
        native(
            "ingredientOfKeys",
            "([Ljava/lang/Object;)Ljava/lang/Object;",
            root_stream::ingredient_of_keys as *mut std::ffi::c_void,
        ),
        native(
            "setComponentCodec",
            "(Ljava/lang/Object;I)Z",
            set_component_codec as *mut std::ffi::c_void,
        ),
        native(
            "getStatic",
            "(I)Ljava/lang/Object;",
            get_static as *mut std::ffi::c_void,
        ),
        native(
            "storeSchemaFlag",
            "(IZLjava/lang/String;)Z",
            schema_flag::store as *mut std::ffi::c_void,
        ),
        native(
            "vec3Written",
            "()V",
            vec3_values::written as *mut std::ffi::c_void,
        ),
        native(
            "getField",
            "(ILjava/lang/Object;)Ljava/lang/Object;",
            get_field as *mut std::ffi::c_void,
        ),
        native(
            "refuse",
            "(Ljava/lang/String;)Ldecaf/rt/Refused;",
            refuse as *mut std::ffi::c_void,
        ),
        native(
            "countAndRefuse",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ldecaf/rt/Refused;",
            count_and_refuse as *mut std::ffi::c_void,
        ),
        native(
            "blockDrops",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            default_drops::block_drops as *mut std::ffi::c_void,
        ),
        native(
            "validBlocks",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            valid_blocks::read as *mut std::ffi::c_void,
        ),
        native(
            "putValidBlocks",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            valid_blocks::put as *mut std::ffi::c_void,
        ),
        native(
            "readValidBeaconEffects",
            "()Ljava/lang/Object;",
            beacon_effects::read_valid as *mut std::ffi::c_void,
        ),
        native(
            "keepBeaconEffects",
            "(Ljava/lang/Object;Z)Z",
            beacon_effects::keep as *mut std::ffi::c_void,
        ),
        native(
            "readVillagerGifts",
            "()Ljava/lang/Object;",
            villager_gifts::read as *mut std::ffi::c_void,
        ),
        native(
            "keepVillagerGifts",
            "(Ljava/lang/Object;)Z",
            villager_gifts::keep as *mut std::ffi::c_void,
        ),
        native(
            "putBlockItemRow",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            block_item_put::put_row as *mut std::ffi::c_void,
        ),
        native(
            "recordPoiStates",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            poi_types::record_states as *mut std::ffi::c_void,
        ),
        native(
            "poiMapSession",
            "()J",
            poi_types::map_session as *mut std::ffi::c_void,
        ),
        native(
            "poiMapReceiver",
            "()J",
            poi_types::map_receiver as *mut std::ffi::c_void,
        ),
        native(
            "recordPoiPut",
            "(JLjava/lang/Object;Ljava/lang/Object;[Ljava/lang/Object;)I",
            poi_types::record_put as *mut std::ffi::c_void,
        ),
        native(
            "exposePoiMap",
            "(Z)V",
            poi_types::expose_map as *mut std::ffi::c_void,
        ),
        native(
            "poiExtended",
            "(Ljava/lang/Object;)Z",
            poi_types::extended as *mut std::ffi::c_void,
        ),
        native(
            "craftingRemainder",
            "(Ljava/lang/Object;[Ljava/lang/Object;)Z",
            item_templates::get as *mut std::ffi::c_void,
        ),
        native(
            "recordCraftingRemainder",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            item_templates::set as *mut std::ffi::c_void,
        ),
        native(
            "recordPoiTag",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            poi_types::record_tag as *mut std::ffi::c_void,
        ),
        native(
            "consumableBuilt",
            "(Ljava/lang/Object;)Z",
            consumables::built as *mut std::ffi::c_void,
        ),
        native(
            "categoryExtended",
            "(Ljava/lang/Object;)Z",
            mob_categories::extended as *mut std::ffi::c_void,
        ),
        native(
            "categoryCapacity",
            "(Ljava/lang/Object;)J",
            mob_categories::capacity as *mut std::ffi::c_void,
        ),
        native(
            "recordCategoryWrite",
            "(Ljava/lang/Object;ID)Z",
            mob_categories::record_write as *mut std::ffi::c_void,
        ),
        native(
            "registryKeyPresent",
            "(JLjava/lang/Object;Ljava/lang/Object;)Z",
            registry_keys::key_present as *mut std::ffi::c_void,
        ),
        native(
            "registryWrites",
            "()J",
            registry_views::writes as *mut std::ffi::c_void,
        ),
        native(
            "registryViewCurrent",
            "(JI)Z",
            registry_views::view_current as *mut std::ffi::c_void,
        ),
        native(
            "registryWalkUnordered",
            "(J)Z",
            registry_views::walk_unordered as *mut std::ffi::c_void,
        ),
        native(
            "exposeRegistryKeys",
            "()V",
            registry_keys::expose_keys as *mut std::ffi::c_void,
        ),
        native(
            "dispenserBrushBehavior",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            dispenser::brush_behavior as *mut std::ffi::c_void,
        ),
        native(
            "exposeDispenserBrush",
            "()V",
            dispenser::expose_brush as *mut std::ffi::c_void,
        ),
        native(
            "allocateExactDfuShim",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            allocate_exact_dfu_shim as *mut std::ffi::c_void,
        ),
        native(
            "alias",
            "(ILjava/lang/String;)I",
            alias as *mut std::ffi::c_void,
        ),
        native(
            "refuseConstructor",
            "(ILjava/lang/String;)Ldecaf/rt/Refused;",
            refuse_constructor as *mut std::ffi::c_void,
        ),
        native(
            "declaredRoute",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
            declared_route as *mut std::ffi::c_void,
        ),
        native(
            "isShim",
            "(Ljava/lang/String;Ljava/lang/String;)I",
            is_shim as *mut std::ffi::c_void,
        ),
        native(
            "bindHandle",
            "(Ldecaf/rt/H;)J",
            link_handle as *mut std::ffi::c_void,
        ),
        native(
            "bindReceiver",
            "(Ldecaf/rt/H;)J",
            link_receiver as *mut std::ffi::c_void,
        ),
        native("release", "(J)V", release as *mut std::ffi::c_void),
        native(
            "checkApiOperand",
            "(Ljava/lang/Object;)V",
            transfer::check_operand as *mut std::ffi::c_void,
        ),
        native(
            "checkAdmitted",
            "()V",
            check_admitted as *mut std::ffi::c_void,
        ),
        native("nop", "()V", nop as *mut std::ffi::c_void),
        native("hot", "(J)J", hot as *mut std::ffi::c_void),
    ];
    methods.extend(lanes::natives());
    env.register_native_methods(class, &methods)
        .map_err(|e| format!("RegisterNatives: {e}"))?;
    if let Ok(answers) = env.find_class("decaf/rt/WorkerAnswers") {
        let answer_methods = [
            native(
                "readyLoader",
                "()V",
                worker_answers::ready_loader as *mut std::ffi::c_void,
            ),
            native(
                "modLoaded",
                "(Ljava/lang/Object;Ljava/lang/String;)I",
                worker_answers::mod_loaded as *mut std::ffi::c_void,
            ),
            native(
                "modContainer",
                "(Ljava/lang/Object;Ljava/lang/String;)I",
                worker_answers::mod_container as *mut std::ffi::c_void,
            ),
            native(
                "pinnedVersion",
                "()Z",
                worker_answers::pinned_version as *mut std::ffi::c_void,
            ),
        ];
        env.register_native_methods(&answers, &answer_methods)
            .map_err(|e| format!("RegisterNatives WorkerAnswers: {e}"))?;
    } else {
        let _ = env.exception_clear();
    }
    if let Ok(carriers) = env.find_class("decaf/rt/Carriers") {
        let carrier_methods = [
            native(
                "exactVersionQuery",
                "(Ljava/lang/Object;)Z",
                exact_version_query as *mut std::ffi::c_void,
            ),
            native(
                "packComponent",
                "(Ljava/lang/Object;Ljava/lang/Object;Z)I",
                pack_component as *mut std::ffi::c_void,
            ),
            native(
                "noteEnumRead",
                "()V",
                note_enum_read as *mut std::ffi::c_void,
            ),
            native(
                "isShimClass",
                "(Ljava/lang/String;)Z",
                carrier_is_shim_class as *mut std::ffi::c_void,
            ),
            native(
                "factsEpoch",
                "()J",
                carrier_facts_epoch as *mut std::ffi::c_void,
            ),
            native(
                "shimDeclaresMethod",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
                carrier_shim_declares_method as *mut std::ffi::c_void,
            ),
        ];
        env.register_native_methods(&carriers, &carrier_methods)
            .map_err(|e| format!("RegisterNatives(Carriers): {e}"))?;
        let _ = env.delete_local_ref(carriers);
    } else {
        let _ = env.exception_clear();
    }
    env.call_static_method(class, "nativesRegistered", "()V", &[])
        .map_err(|e| format!("Bridge.nativesRegistered: {e}: {}", crate::java_error(env)))?;
    Ok(())
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    /// A use of the unknown `BY_BLOCK` value, already counted, reaches the host by both ways a
    /// refusal is recorded, and ends a mod block's "no item" row. It counts nothing there.
    #[test]
    fn a_refused_use_of_the_block_item_map_reaches_the_host() {
        let refusal = || Refusal {
            text: "java/util/Map#clear()V: unknown value from counted host call \
                   net/minecraft/world/item/Item#BY_BLOCKLjava/util/Map; was used"
                .to_owned(),
            counted: true,
        };
        let block = Value::Host(HostRef::new(HostKind::JarObject, "demo/Block#1".to_owned()));
        for deferred in [false, true] {
            let mut state = State::try_new(StdHost::new(), Facts::default()).unwrap();
            assert!(state.host().block_has_no_item(&block));
            if deferred {
                let call = StateCall::new(&mut state);
                DEFERRED_REFUSALS.set(vec![refusal()]);
                drop(call);
            } else {
                refusal().record(&mut state);
            }
            assert!(!state.host().block_has_no_item(&block), "{deferred}");
            assert_eq!(state.host().unknown_host_call_count(), 0);
        }
    }

    #[test]
    fn a_refused_store_is_read_from_its_route_number() {
        assert_eq!(refused_store("putstatic member 7"), Some(7));
        assert_eq!(refused_store("putfield member 12"), Some(12));
        assert_eq!(refused_store("putfield member x"), None);
        assert_eq!(refused_store("demo/A#putfield member 1"), None);
    }

    /// A mod's reach for a pose interface gets to the host by both ways a refusal is recorded:
    /// at once, and when the state call it was raised in ends. It counts nothing there.
    #[test]
    fn a_refused_pose_interface_reaches_the_host() {
        let refusal = |interface: &str| Refusal {
            text: format!("unwoven game interface: mod=m mixin=x target=t observation={interface}"),
            counted: false,
        };
        let forced = "net/blay09/mods/balm/world/entity/BalmForcedPoseHolder";
        for deferred in [false, true] {
            let mut state = State::try_new(StdHost::new(), Facts::default()).unwrap();
            refusal("demo/Other").record(&mut state);
            assert!(!state.host().pose_input_asked());
            if deferred {
                let call = StateCall::new(&mut state);
                DEFERRED_REFUSALS.set(vec![refusal(forced)]);
                drop(call);
            } else {
                refusal(forced).record(&mut state);
            }
            assert!(state.host().pose_input_asked(), "{deferred}");
            assert_eq!(state.host().unknown_host_call_count(), 0);
            assert_eq!(state.refusals.len(), 2);
        }
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    #[test]
    fn embedded_reservation_outlives_inner_installation() {
        let _serial = installing();
        LIFECYCLE
            .compare_exchange(
                QUIESCED,
                STARTING_OR_CLOSING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .unwrap();
        let mut guard = Embedded {
            installation: None,
            _context: RestoreContext(THREAD_CONTEXT.get()),
        };
        for _ in 0..2 {
            guard.installation = Some(
                try_install(State::try_new(StdHost::new(), Facts::default()).unwrap()).unwrap(),
            );
            drop(guard.installation.take());
            // No second outer open can slip between native retirement and Java shutdown.
            assert_eq!(
                LIFECYCLE.compare_exchange(
                    QUIESCED,
                    STARTING_OR_CLOSING,
                    Ordering::AcqRel,
                    Ordering::Acquire
                ),
                Err(STARTING_OR_CLOSING)
            );
        }
        drop(guard);
        assert!(is_quiesced());
        let bare = try_install(State::try_new(StdHost::new(), Facts::default()).unwrap()).unwrap();
        drop(bare);
        assert!(is_quiesced());
    }
}

#[cfg(test)]
mod lock_tests {
    use super::Locked;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// This thread's CPU time, from the scheduler's own accounting.
    #[cfg(target_os = "linux")]
    fn thread_cpu() -> Duration {
        let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
        let ns: u64 = text.split_whitespace().next().unwrap().parse().unwrap();
        Duration::from_nanos(ns)
    }

    #[test]
    fn try_lock_fails_while_held_and_succeeds_after_release() {
        static LOCK: Locked<u64> = Locked::new(Some(42));
        {
            let guard = LOCK.lock();
            assert!(LOCK.try_lock().is_none());
            assert!(
                LOCK.try_lock().is_none(),
                "a failed try_lock released the original guard's lock"
            );
            std::thread::spawn(|| {
                for _ in 0..2 {
                    assert!(
                        LOCK.try_lock().is_none(),
                        "another thread entered while held"
                    );
                }
            })
            .join()
            .unwrap();
            assert_eq!(*guard.as_ref(), Some(42));
        }
        let guard = LOCK.try_lock().expect("lock released");
        assert_eq!(*guard.as_ref(), Some(42));
    }

    #[test]
    fn the_lock_excludes_under_contention() {
        static LOCK: Locked<u64> = Locked::new(Some(0));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for i in 0..50_000u32 {
                        let mut guard = LOCK.lock();
                        let value = guard.as_mut().as_mut().unwrap();
                        let seen = *value;
                        if i % 1024 == 0 {
                            // Hold it long enough that the others park.
                            std::thread::sleep(Duration::from_micros(50));
                        }
                        *value = seen + 1;
                    }
                });
            }
        });
        assert_eq!(*LOCK.lock().as_mut(), Some(200_000));
        assert_eq!(LOCK.parked.load(Ordering::SeqCst), 0);
        assert!(LOCK.waiters_list().is_empty());
    }

    /// H9's item 9: a waiter (the reaper) parks while the owner holds the lock for
    /// a long call, instead of burning a core.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_waiter_parks_while_a_long_call_holds_the_lock() {
        static LOCK: Locked<u64> = Locked::new(Some(0));
        let held = AtomicBool::new(false);
        let hold = Duration::from_millis(300);
        let (waited, cpu) = std::thread::scope(|scope| {
            scope.spawn(|| {
                let _guard = LOCK.lock();
                held.store(true, Ordering::SeqCst);
                std::thread::sleep(hold);
            });
            scope
                .spawn(|| {
                    while !held.load(Ordering::SeqCst) {
                        std::hint::spin_loop();
                    }
                    let (start, cpu) = (Instant::now(), thread_cpu());
                    *LOCK.lock().as_mut().as_mut().unwrap() += 1;
                    (start.elapsed(), thread_cpu() - cpu)
                })
                .join()
                .unwrap()
        });
        assert!(waited >= hold / 2, "it waited for the holder ({waited:?})");
        // Spinning or yielding would take most of the 300 ms. Parked, it wakes at most
        // once per `PARK_LIMIT` to look again.
        assert!(
            cpu < Duration::from_millis(30),
            "the waiter used {cpu:?} of CPU"
        );
        assert_eq!(*LOCK.lock().as_mut(), Some(1));
    }

    /// The lock this replaced, for the comparison below only.
    struct Spin {
        held: AtomicBool,
    }

    impl Spin {
        fn lock(&self) {
            let mut spins = 0u32;
            while self.held.swap(true, Ordering::Acquire) {
                spins = spins.wrapping_add(1);
                if spins & 0x3f == 0 {
                    std::thread::yield_now();
                } else {
                    std::hint::spin_loop();
                }
            }
        }

        fn unlock(&self) {
            self.held.store(false, Ordering::Release);
        }
    }

    /// Uncontended lock and unlock, next to the spin lock it replaced. Printed, not
    /// asserted: run with `--release -- --nocapture` for the figure bridge.md quotes.
    #[test]
    fn uncontended_lock_and_unlock_cost() {
        const N: u32 = 20_000_000;
        let lock: Locked<u64> = Locked::new(Some(0));
        let spin = Spin {
            held: AtomicBool::new(false),
        };
        let mut best = (f64::MAX, f64::MAX);
        for _ in 0..5 {
            let start = Instant::now();
            for _ in 0..N {
                let mut guard = std::hint::black_box(&lock).lock();
                *std::hint::black_box(guard.as_mut()).as_mut().unwrap() += 1;
            }
            best.0 = best.0.min(start.elapsed().as_nanos() as f64 / f64::from(N));
            let mut count = 0u64;
            let start = Instant::now();
            for _ in 0..N {
                std::hint::black_box(&spin).lock();
                count = std::hint::black_box(count + 1);
                spin.unlock();
            }
            best.1 = best.1.min(start.elapsed().as_nanos() as f64 / f64::from(N));
        }
        println!(
            "uncontended lock+unlock: parking lock {:.2} ns, spin lock it replaced {:.2} ns",
            best.0, best.1
        );
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn verify_facts_poisons_session_on_in_place_mutation() {
        use std::io::{Seek, SeekFrom, Write};

        let _env_guard = crate::facts::ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let facts_txt = dir.path().join("facts.txt");
        std::fs::write(
            &facts_txt,
            "C 0x0001 net/minecraft/world/Item java/lang/Object\n\
             M 0x0001 net/minecraft/world/Item use ()V\n",
        )
        .unwrap();

        let prev_cache = std::env::var_os("DECAF_CACHE_DIR");
        let prev_off = std::env::var_os("DECAF_FACTS_CACHE");
        unsafe {
            std::env::remove_var("DECAF_FACTS_CACHE");
            std::env::set_var("DECAF_CACHE_DIR", &cache);
        }
        let facts = crate::facts::Facts::read(facts_txt.to_str().unwrap()).unwrap();
        unsafe {
            match prev_cache {
                Some(v) => std::env::set_var("DECAF_CACHE_DIR", v),
                None => std::env::remove_var("DECAF_CACHE_DIR"),
            }
            if let Some(v) = prev_off {
                std::env::set_var("DECAF_FACTS_CACHE", v);
            }
        }
        assert!(facts.has_member_hash());
        let bin_file = std::fs::read_dir(cache.join("facts"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
            .expect("cached factsbin");

        let mut state = super::State::try_new(horizon_native_java::StdHost::default(), facts)
            .expect("bridge state");
        assert!(state.verify_facts().is_ok());
        assert!(state.poisoned().is_none());
        assert!(state.report_refused().is_none());

        // Mutate the mapped facts.bin file in place (same size).
        let mut raw = std::fs::read(&bin_file).unwrap();
        let off_strings = u32::from_le_bytes(raw[60..64].try_into().unwrap()) as usize;
        raw[off_strings] ^= 0x01;
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .open(&bin_file)
                .unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(&raw).unwrap();
        }

        let err = state.verify_facts().unwrap_err();
        assert!(err.starts_with(super::POISONED_BY_FACTS), "{err}");
        assert!(
            state
                .poisoned()
                .is_some_and(|why| why.starts_with(super::POISONED_BY_FACTS))
        );
        assert!(
            state
                .report_refused()
                .is_some_and(|why| why.starts_with(super::POISONED_BY_FACTS))
        );
        assert_eq!(state.poison_count(), 1);
        assert!(
            state
                .unknown_calls()
                .contains(&(super::POISONED_BY_FACTS.to_owned(), 1))
        );
        // Repeated verification keeps a single count.
        assert!(state.verify_facts().is_err());
        assert_eq!(state.poison_count(), 1);
    }

    #[test]
    fn b2_exact_shim_allowlist_covers_stream_codec_op_and_rejects_unverified() {
        use horizon_native_java::HostKind;
        // B2: StreamCodecOperation, ResourceKey, NeoForgeModInfo, and RegistryHolder require
        // exact shims just like OpaqueCodec/StreamCodec/Registry/FabricVersion.
        for kind in [
            HostKind::OpaqueCodec,
            HostKind::StreamCodec,
            HostKind::StreamCodecOperation,
            HostKind::Registry,
            HostKind::ResourceKey,
            HostKind::FabricVersion,
            HostKind::FabricAnyVersionPredicate,
            HostKind::FabricSingleVersionPredicate,
            HostKind::NeoForgeModInfo,
            HostKind::RegistryHolder,
            HostKind::RegistryBuilder,
            HostKind::ArtifactVersion,
            HostKind::VanillaPoiType,
            HostKind::DataFixReference,
        ] {
            assert!(
                super::requires_exact_shim(kind),
                "{kind:?} must require an exact shim"
            );
        }
        assert!(matches!(
            super::exact_shim_entry(super::ANY_VERSION_PREDICATE).map(|entry| entry.pin),
            Some(super::PinPolicy::Always(_))
        ));
        assert!(matches!(
            super::exact_shim_entry(super::SINGLE_VERSION_PREDICATE).map(|entry| entry.pin),
            Some(super::PinPolicy::ValueObject(_))
        ));
        assert!(!super::is_verified_exact_shim(
            "net/fabricmc/loader/impl/util/version/VersionPredicateParser$MultiVersionPredicate"
        ));
        // Explicit verified exact-shim allow-list admits only audited classes.
        for verified in [
            "net/neoforged/fml/loading/FMLLoader",
            "net/neoforged/fml/loading/moddiscovery/ModInfo",
            "net/neoforged/neoforge/common/ModConfigSpec",
            "net/minecraft/sounds/SoundEvent",
            "net/minecraft/core/Holder$Reference",
            "net/fabricmc/loader/impl/util/version/SemanticVersionImpl",
            "net/minecraft/network/codec/ByteBufCodecs$11",
            "net/minecraft/network/codec/ByteBufCodecs$20",
            "net/minecraft/network/codec/ByteBufCodecs$37",
            "net/minecraft/network/codec/StreamCodec$4",
            "net/minecraft/world/item/ItemStack$1",
            "net/minecraft/world/item/ItemStack$2",
            "net/minecraft/core/UUIDUtil$1",
            "net/minecraft/core/BlockPos$1",
            "net/minecraft/core/component/TypedDataComponent$1",
            "net/minecraft/network/protocol/common/custom/CustomPacketPayload$1",
            "net/minecraft/resources/ResourceKey",
            "net/neoforged/neoforge/attachment/AttachmentType",
            super::REGISTRY_BUILDER,
        ] {
            assert!(
                super::is_verified_exact_shim(verified),
                "{verified} should be in verified exact-shim allow-list"
            );
        }
        // Every loader exact shim from loader/exact.rs is folded into the unified allow-list.
        for shim in crate::loader::exact::LOADER_EXACT_SHIMS {
            assert!(
                super::is_verified_exact_shim(shim.class),
                "LOADER_EXACT_SHIMS entry {} must be in unified exact-shim allow-list",
                shim.class
            );
        }
        // Every allow-list entry across all three tables carries a non-empty justification and pin annotation.
        for entry in super::EXACT_SHIM_OBJECT_OVERRIDDEN
            .iter()
            .chain(super::EXACT_SHIM_IDENTITY_OBJECT.iter())
            .chain(super::EXACT_SHIM_DFU_CODEC.iter())
        {
            assert!(!entry.why.is_empty(), "{}", entry.class);
            let pin_why = match entry.pin {
                super::PinPolicy::Always(s)
                | super::PinPolicy::WhenHostStronglyReachable(s)
                | super::PinPolicy::ValueObject(s)
                | super::PinPolicy::OwnerGraph(s) => s,
            };
            assert!(!pin_why.is_empty(), "{}", entry.class);
        }
        // EXACT_SHIM_DFU_CODEC admits only audited DFU codec shims (never on the zero-default table).
        for dfu_shim in [
            super::COMPRESSED_CODEC,
            "net/minecraft/core/registries/codec/HolderSetCodec",
            "net/minecraft/util/StringRepresentable$EnumCodec",
            "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
        ] {
            assert!(
                super::is_verified_dfu_codec_shim(dfu_shim),
                "{dfu_shim} should be in EXACT_SHIM_DFU_CODEC"
            );
            assert!(
                !super::is_verified_exact_shim(dfu_shim),
                "{dfu_shim} must stay off the zero-default table (requires parent DFU)"
            );
        }
        assert!(!super::is_verified_dfu_codec_shim(
            "net/minecraft/util/ExtraCodecs$3"
        ));
        assert!(!super::is_verified_dfu_codec_shim(
            "net/minecraft/core/MappedRegistry"
        ));
        assert!(!super::is_verified_dfu_codec_shim(
            "net/minecraft/world/level/storage/LevelResource"
        ));
        // The registries are verified (r21): the only non-shim defaults they inherit are the
        // ones the real classes inherit too, and each is listed. The list is exactly what
        // reflection over the real 26.3 classes resolves to Iterable's own defaults; anything
        // else would let a shim default leak (the bench scan proves it on the shipped jar).
        // The same exact pair is inherited by both Fabric custom-value containers.
        for class in [
            crate::loader::exact::CUSTOM_VALUE_OBJECT,
            crate::loader::exact::CUSTOM_VALUE_ARRAY,
            "net/minecraft/core/MappedRegistry",
            "net/minecraft/core/DefaultedMappedRegistry",
        ] {
            assert!(super::is_verified_exact_shim(class), "{class}");
            let listed = super::REAL_INHERITED_DEFAULTS
                .iter()
                .find(|(owner, _)| *owner == class)
                .map(|(_, defaults)| *defaults);
            assert_eq!(
                listed,
                Some(
                    &[
                        "java/lang/Iterable#forEach(Ljava/util/function/Consumer;)V",
                        "java/lang/Iterable#spliterator()Ljava/util/Spliterator;"
                    ][..]
                ),
                "{class}: its inherited defaults"
            );
        }
        // Every exemption names an allow-listed class.
        for (class, _) in super::REAL_INHERITED_DEFAULTS {
            assert!(super::is_verified_exact_shim(class), "{class}");
        }
        // Unverified, non-canonical ($+1 / $01), or unguarded-default classes must be rejected.
        for rejected in [
            "net/minecraft/util/StringRepresentable$EnumCodec",
            "com/mojang/serialization/MapCodec$MapCodecCodec",
            "com/mojang/serialization/Codec$RecursiveCodec",
            "net/minecraft/network/codec/StreamCodec$CodecOperation",
            "net/minecraft/network/codec/ByteBufCodecs$+1",
            "net/minecraft/network/codec/ByteBufCodecs$01",
            "net/minecraft/network/codec/ByteBufCodecs$0",
            "net/minecraft/network/codec/ByteBufCodecs$38",
            "net/minecraft/network/codec/StreamCodec$+1",
            "net/minecraft/network/codec/StreamCodec$01",
            "net/minecraft/network/codec/StreamCodec$0",
            "net/minecraft/network/codec/StreamCodec$21",
            "net/minecraft/world/level/storage/SomeUnverifiedRecord",
            "net/minecraft/core/SomeUnverifiedRegistry",
        ] {
            assert!(
                !super::is_verified_exact_shim(rejected),
                "{rejected} must NOT be in verified exact-shim allow-list"
            );
        }
    }
}

#[cfg(test)]
mod select_type_tests {
    use super::*;

    /// The host's own type needs the pinned surface as well; neither its key nor a mod's own
    /// record is one.
    #[test]
    fn only_a_type_the_host_made_can_name_the_shim() {
        assert!(is_verified_exact_shim(SELECT_PROPERTY_TYPE));
        assert!(matches!(
            exact_shim_entry(SELECT_PROPERTY_TYPE).unwrap().pin,
            PinPolicy::ValueObject(_)
        ));
        let object = |key: &str| Value::Host(HostRef::new(HostKind::JarObject, key));
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let create = MethodRef {
            owner: SELECT_PROPERTY_TYPE.into(),
            name: "create".into(),
            descriptor: format!(
                "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/Codec;)L{SELECT_PROPERTY_TYPE};"
            ),
        };
        let args = [
            object("com/mojang/serialization/MapCodec$10#01"),
            object("com/mojang/serialization/Codec$12#02"),
        ];
        let made = host
            .allocating_call(&create, None, &args, &mut 7)
            .unwrap()
            .unwrap();
        let Value::Host(handle) = &made else {
            panic!("{made:?}")
        };
        let forged = object(handle.key());
        let own = object(&format!("{SELECT_PROPERTY_TYPE}#07"));
        assert!(host.owns_select_property_type(handle));
        for other in [&forged, &own] {
            assert!(matches!(other, Value::Host(h) if !host.owns_select_property_type(h)));
        }
        assert!(host_select_type(&made) && host_select_type(&forged));
        assert!(!host_select_type(&own));
        // No pinned surface: counted at the producer.
        let mut state = State::new(host, Facts::default());
        assert!(state.exact_shim_class(handle).is_none());
        assert!(!state.should_session_pin(&made));
    }
}

#[cfg(test)]
mod server_class_tests {
    //! H10 in-game round 2: the running server's handle crosses as the exact server class an
    //! embedder said, pinned for the session; no JVM (the allocation is `embed_ticks.rs`'s).
    use super::*;

    fn server() -> HostRef {
        HostRef::new(HostKind::GameSingleton, SERVER_KEY)
    }

    #[test]
    fn the_server_is_the_class_said_first_and_pinned() {
        let mut state = State::new(StdHost::new(), Facts::default());
        // Until an embedder says, the server has no exact class.
        assert_eq!(state.exact_server_class(&server()), None);
        state.set_server_class(false).unwrap();
        assert_eq!(state.exact_server_class(&server()), Some(INTEGRATED_SERVER));
        assert!(state.should_session_pin(&Value::Host(server())));
        // Said again: unchanged. The other kind: refused, the first stays.
        state.set_server_class(false).unwrap();
        let refused = state.set_server_class(true).unwrap_err();
        assert!(refused.contains(DEDICATED_SERVER), "{refused}");
        assert_eq!(state.exact_server_class(&server()), Some(INTEGRATED_SERVER));
        // Only the server's handle: another singleton keeps no server class.
        let other = HostRef::new(HostKind::GameSingleton, "game/player-list");
        assert_eq!(state.exact_server_class(&other), None);
        let mut dedicated = State::new(StdHost::new(), Facts::default());
        dedicated.set_server_class(true).unwrap();
        assert_eq!(
            dedicated.exact_server_class(&server()),
            Some(DEDICATED_SERVER)
        );
    }

    /// H10 in-game r4 M2: a stopped integrated server's handle goes, so the next world's server
    /// is minted as a new Java object, and the class said stays. r5 re-review M1: so does every
    /// other handle of that server's life (registry access, `Commands`, the build context, the
    /// dispatcher, an entity, a connection, and the player list and a player, which r22's half
    /// names too), and nothing that outlives it (a registry entry, a built-in registry, the
    /// client's objects, a plain value). Levels are r22's half, tested there.
    #[test]
    fn a_stopped_server_leaves_no_handle_for_the_next_world() {
        let mut state = State::new(StdHost::new(), Facts::default());
        state.set_server_class(false).unwrap();
        let host = |kind, key: &str| Value::Host(HostRef::new(kind, key));
        let per_server = [
            Value::Host(server()),
            host(HostKind::GameSingleton, "game/player-list"),
            host(HostKind::GameSingleton, "game/registries/main"),
            host(HostKind::GameSingleton, "game/commands"),
            host(
                HostKind::GameEntity,
                "game/entity/0000000000000000000000000000002b",
            ),
            host(
                HostKind::GameEntity,
                "game/player/0000000000000000000000000000002a",
            ),
            host(
                HostKind::GameTransient,
                "game/connection/0000000000000000000000000000002a",
            ),
            horizon_native_java::server_build_context(),
            horizon_native_java::server_dispatcher(),
        ];
        let lasting = [
            host(HostKind::GameRegistryObject, "game/item/minecraft:stone"),
            host(HostKind::GameRegistryObject, "game/registry/minecraft:item"),
            host(HostKind::Registry, "minecraft:item"),
            host(HostKind::GameSingleton, "client/minecraft"),
            host(HostKind::GameLevel, "client/level"),
            host(HostKind::Identifier, "minecraft:stone"),
        ];
        for (id, value) in (7..).zip(per_server.iter().chain(&lasting)) {
            state.remember(id, value.clone(), false);
        }
        assert_eq!(state.end_server(), per_server.len());
        for value in &per_server {
            assert_eq!(state.handles.id(value), None, "{value:?}");
        }
        for value in &lasting {
            assert!(state.handles.id(value).is_some(), "{value:?}");
        }
        assert!(state.handles.get(7).is_none());
        assert_eq!(state.exact_server_class(&server()), None);
        assert_eq!(state.server_class, Some(INTEGRATED_SERVER));
        // A duplicate release is idempotent.
        assert_eq!(state.end_server(), 0);
    }

    #[test]
    fn both_server_classes_are_on_the_identity_allow_list_and_always_pinned() {
        for class in [INTEGRATED_SERVER, DEDICATED_SERVER] {
            let entry = exact_shim_entry(class).expect("allow-listed");
            assert!(matches!(entry.pin, PinPolicy::Always(_)), "{class}");
            assert!(
                EXACT_SHIM_IDENTITY_OBJECT.iter().any(|e| e.class == class),
                "{class}"
            );
        }
    }
}

#[cfg(test)]
mod interaction_result_tests {
    //! Which `InteractionResult` handles may cross, without a JVM. The allocation itself is
    //! `bench.rs`'s `interaction_results_and_clicks_keep_identity`.
    use super::*;

    fn result(key: &str) -> HostRef {
        HostRef::new(HostKind::InteractionResult, key)
    }

    #[test]
    fn only_the_static_constants_are_named() {
        for name in [
            "SUCCESS",
            "SUCCESS_SERVER",
            "CONSUME",
            "FAIL",
            "PASS",
            "TRY_WITH_EMPTY_HAND",
        ] {
            let handle = result(&format!("static/{name}"));
            assert_eq!(handle.interaction_constant(), Some(name));
            let entry = exact_shim_entry(handle.class().unwrap()).expect("allow-listed");
            assert!(matches!(entry.pin, PinPolicy::Always(_)), "{name}");
        }
        for key in ["new/Pass#ir1", "new/Success#ir2", "static/OTHER", "PASS"] {
            assert_eq!(result(key).interaction_constant(), None, "{key}");
        }
        // The key alone is not enough: another kind's handle is no result.
        let other = HostRef::new(HostKind::InteractionItemContext, "static/PASS");
        assert_eq!(other.interaction_constant(), None);
    }

    /// Facts that are not the pinned Fabric release prove nothing about the shims, and a
    /// result made anew never takes the constants' pin.
    #[test]
    fn unpinned_facts_and_new_results_get_no_shim_and_no_pin() {
        let mut state = State::new(StdHost::new(), Facts::default());
        for key in ["static/PASS", "static/SUCCESS", "new/Pass#ir1"] {
            let handle = result(key);
            assert_eq!(state.exact_shim_class(&handle), None, "{key}");
            assert!(!state.should_session_pin(&Value::Host(handle)), "{key}");
        }
    }
}

#[cfg(test)]
mod block_state_answer_tests;
#[cfg(test)]
mod creative_tab_enum_tests;
#[cfg(test)]
mod reload_listener_tests;

#[cfg(test)]
mod upcall_allocation_floor_tests {
    //! r14 review M2: the bridge's own upcall counter (`Backend::next_object`, for host models
    //! that number jar objects on an upcall: `Vec2.ZERO`) numbers from the model session's
    //! allocation floor and reserves what it hands out.
    use super::*;

    /// A shim constructor leaves a row in the resident heap. Collecting it must not
    /// make the next model allocation look like a collected Java object (WorldWeaver).
    #[test]
    fn fresh_builder_after_collecting_java_objects() {
        after_collection("fresh_builder_after_collecting_java_objects", false);
    }

    #[test]
    fn same_class_allocations_after_collection_do_not_alias() {
        after_collection("same_class_allocations_after_collection_do_not_alias", true);
    }

    fn after_collection(test: &str, check_alias: bool) {
        use crate::vm::{Vm, VmConfig};
        use std::process::Command;

        let (Ok(shims), Ok(cp)) = (
            std::env::var("DECAF_MODMETA_SHIMS"),
            std::env::var("DECAF_FABRIC_CP"),
        ) else {
            assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
            eprintln!("skipped: needs the production Fabric shims and runtime");
            return;
        };
        // One HotSpot VM per process.
        if std::env::var_os("DECAF_BUILDER_CHILD").is_none() {
            let name = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture"])
                .env("DECAF_BUILDER_CHILD", "1")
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
        let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
        let cp = std::iter::once(format!("{shims}/shims.jar"))
            .chain(
                cp.split(':')
                    .filter(|s| !s.is_empty() && !s.ends_with("shims-fabric.jar"))
                    .map(str::to_owned),
            )
            .collect::<Vec<_>>()
            .join(":");
        let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references are scoped to this attachment.
        let mut env = unsafe { attachment.raw_env() };
        let result = scope(&mut env, |env| {
            crate::sandbox::register(env)?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            let properties = env
                .find_class("net/minecraft/world/item/Item$Properties")
                .unwrap();
            let held = env.new_object(&properties, "()V", &[]).unwrap();
            // Cross COLLECT_SLACK. The trigger is the model heap's, independent of JVM GC.
            for _ in 0..1024 {
                let item = env.new_object(&properties, "()V", &[]).unwrap();
                env.delete_local_ref(item).unwrap();
            }
            collection_point()?;
            assert!(with(|s| s.backend.host().collection_count()) > 0);
            if check_alias {
                // The collection used to put the heap exactly at the next JVM serial.
                // The next constructor and model allocation can even share a class.
                let item = env.new_object(&properties, "()V", &[]).unwrap();
                with(|s| {
                    let java = s.decode_value(env, &item, "Ljava/lang/Object;").unwrap();
                    let model = s
                        .model_context()
                        .allocate("net/minecraft/world/item/Item$Properties")
                        .unwrap();
                    assert!(s.handles.id(&java).is_some());
                    assert_eq!(s.unknown_count(), 0);
                    assert_eq!(
                        s.handles.id(&model),
                        None,
                        "model {model:?} resolves to live JVM object {java:?}"
                    );
                    assert_ne!(number(&java), number(&model));
                    // Simulate the reaper dropping the handle. A model can retain just
                    // its key, but encoding that key must never mint a replacement.
                    let id = s.handles.id(&java).unwrap();
                    let released = s.handles.remove(id).unwrap();
                    s.backend.host().release(&released);
                    s.handle_released(id);
                    let Value::Host(handle) = released else {
                        unreachable!()
                    };
                    let rebuilt = Value::Host(HostRef::new(HostKind::JarObject, handle.key()));
                    assert!(matches!(
                        s.encode_value(env, rebuilt, "Lnet/minecraft/world/item/Item$Properties;"),
                        Err(Fail::Refuse(reason)) if reason == "Java-origin object is no longer live"
                    ));
                    assert!(s.handles.id(&java).is_none());
                    let next = s
                        .java_object("net/minecraft/world/item/Item$Properties")
                        .unwrap();
                    assert!(number(&next) > number(&model));
                });
                return Ok(());
            }
            let category = env
                .get_static_field(
                    "net/minecraft/world/entity/MobCategory",
                    "MISC",
                    "Lnet/minecraft/world/entity/MobCategory;",
                )
                .unwrap()
                .l()
                .unwrap();
            let mut make = || {
                let answer = env
                    .call_static_method(
                        "net/minecraft/world/entity/EntityType$Builder",
                        "createNothing",
                        concat!(
                            "(Lnet/minecraft/world/entity/MobCategory;)",
                            "Lnet/minecraft/world/entity/EntityType$Builder;"
                        ),
                        &[JValue::Object(&category)],
                    )
                    .and_then(|v| v.l());
                assert!(
                    answer.is_ok(),
                    "new builder refused: {}",
                    crate::java_error(env)
                );
                answer.unwrap()
            };
            let first = make();
            let second = make();
            assert!(!first.is_null(), "first builder was null");
            assert!(!second.is_null(), "second builder was null");
            assert!(!env.is_same_object(&first, &second).unwrap());
            let same = env
                .call_method(
                    &held,
                    "stacksTo",
                    "(I)Lnet/minecraft/world/item/Item$Properties;",
                    &[JValue::Int(16)],
                )
                .unwrap()
                .l()
                .unwrap();
            assert!(env.is_same_object(&held, same).unwrap());
            assert_eq!(with(|s| s.unknown_count()), 0);
            Ok(())
        });
        attachment.detach().unwrap();
        // SAFETY: the only attachment has detached.
        unsafe { vm.destroy() }.unwrap();
        result.unwrap();
    }

    #[test]
    fn java_serials_share_the_floor_and_keep_their_origin() {
        let mut state = State::new(StdHost::new(), Facts::default());
        let class = "demo/A#B";
        for serial in [0, 12, (usize::MAX / 2) + 1] {
            state.host().raise_allocation_floor(serial, 0);
            let java = state.java_object(class).unwrap();
            let model = state.model_context().allocate(class).unwrap();
            assert_eq!(number(&java), serial);
            assert_eq!(number(&model), serial + 1);
            assert!(java_allocated(&java));
            assert!(!java_allocated(&model));
            let Value::Host(ref handle) = java else {
                unreachable!()
            };
            assert_eq!(handle.key(), format!("{class}#0{serial}"));
            let rebuilt = Value::Host(HostRef::new(HostKind::JarObject, handle.key()));
            let stripped = Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("{class}#{serial}"),
            ));
            state.handles.insert(1, java, true);
            assert_eq!(state.handles.id(&rebuilt), Some(1));
            assert_eq!(state.handles.id(&stripped), None);
            assert!(!java_allocated(&stripped));
            state.handles.remove(1);
            assert!(java_allocated(&rebuilt));
        }
    }

    #[test]
    fn the_last_java_serial_exhausts_both_allocators() {
        let mut state = State::new(StdHost::new(), Facts::default());
        state.host().raise_allocation_floor(usize::MAX - 1, 0);
        let last = state.java_object("java/lang/Object").unwrap();
        assert_eq!(number(&last), usize::MAX - 1);
        assert!(
            matches!(state.java_object("java/lang/Object"), Err(Fail::Refuse(reason)) if reason == "Java handle serial exhausted")
        );
        assert!(state.model_context().allocate("java/lang/Object").is_err());
        assert_eq!(state.host().allocation_floor().0, usize::MAX);
        assert_eq!(state.unknown_count(), 1);
    }

    /// The number of a jar object's handle (`class#n`).
    fn number(value: &Value) -> usize {
        let Value::Host(handle) = value else {
            panic!("a jar object: {value:?}");
        };
        let (_, n) = handle.key().rsplit_once('#').expect("a numbered key");
        n.parse().expect("a number")
    }

    #[test]
    fn an_upcall_numbers_past_the_sessions_objects_and_the_session_past_it() {
        let zero = MethodRef {
            owner: "net/minecraft/world/phys/Vec2".into(),
            name: "ZERO".into(),
            descriptor: "Lnet/minecraft/world/phys/Vec2;".into(),
        };
        let mut state = State::new(StdHost::new(), Facts::default())
            .with_routes([RouteSpec {
                kind: RouteKind::StaticField,
                member: zero.clone(),
            }])
            .unwrap();
        // The session numbers a few objects first, past the upcall counter's start (1).
        let last = {
            let mut ctx = state.backend.model_context();
            let mut last = 0;
            for _ in 0..4 {
                let object = ctx.allocate("java/lang/Object").unwrap();
                ctx.retain(&object);
                last = number(&object);
            }
            last
        };
        let vec2 = state.backend.static_field(&zero).unwrap();
        assert!(
            number(&vec2) > last,
            "the upcall's Vec2 #{} numbers past the session's #{last}",
            number(&vec2)
        );
        let mut ctx = state.backend.model_context();
        let after = ctx.allocate("java/lang/Object").unwrap();
        assert!(
            number(&after) > number(&vec2),
            "the session's next object #{} numbers past the upcall's #{}",
            number(&after),
            number(&vec2)
        );
    }
}

#[cfg(test)]
mod door_host_epoch_tests {
    //! Review round 8 (non-blocking 6): the `Door::Host` epoch in [`Backend::dispatch`] has a
    //! test of its own, so a refactor of the bridge cannot drop it unseen. No JVM: a
    //! static-field route is answered by the host directly, which is all the door needs.
    //! `Items.NO_SUCH_ITEM` is no 26.3 item, so the host counts it (an absent `Items` field is
    //! a real `NoSuchFieldError` path).
    use super::*;
    use horizon_native_java::hotspot_api::Access;

    const OUTPUT: &str = "java/io/FileOutputStream";
    const INPUT: &str = "java/io/FileInputStream";
    const FILE: &str = "config/door-host.bin";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A bridge over one static-field route (a game field no model holds, so the host
    /// counts it), with `config/door-host.bin` written through the model.
    fn state() -> State {
        let route = RouteSpec {
            kind: RouteKind::StaticField,
            member: member(
                "net/minecraft/world/item/Items",
                "NO_SUCH_ITEM",
                "Lnet/minecraft/world/item/Item;",
            ),
        };
        let mut state = State::new(StdHost::new(), Facts::default())
            .with_routes([route])
            .unwrap();
        state
            .backend
            .with_host_io(|host| {
                let (paths, files, bytes, mut dirs) = host.persistent_io_state();
                dirs.insert("/horizon/game/config".to_owned());
                host.store_persistent_io_state(paths, files, bytes, dirs)
            })
            .unwrap()
            .unwrap();
        let mut ctx = state.backend.model_context();
        let out = ctx.allocate(OUTPUT).unwrap();
        ctx.retain(&out);
        for (name, descriptor, args) in [
            (
                "<init>",
                "(Ljava/lang/String;)V",
                vec![Value::Ref(Some(FILE.into()))],
            ),
            ("write", "(I)V", vec![Value::Int(7)]),
            ("close", "()V", vec![]),
        ] {
            let access = if name == "<init>" {
                Access::Constructor
            } else {
                Access::Virtual
            };
            ctx.call_member(access, member(OUTPUT, name, descriptor), Some(&out), &args)
                .unwrap();
        }
        ctx.forget_stream(&out);
        assert_eq!(state.backend.host().unknown_host_call_count(), 0);
        state
    }

    /// How many counts opening the file adds.
    fn open_counts(state: &mut State) -> usize {
        let before = state.backend.host().unknown_host_call_count();
        let mut ctx = state.backend.model_context();
        let stream = ctx.allocate(INPUT).unwrap();
        ctx.retain(&stream);
        let _ = ctx.call_member(
            Access::Constructor,
            member(INPUT, "<init>", "(Ljava/lang/String;)V"),
            Some(&stream),
            &[Value::Ref(Some(FILE.into()))],
        );
        state.backend.host().unknown_host_call_count() - before
    }

    #[test]
    fn a_file_the_model_wrote_opens_uncounted() {
        let mut state = state();
        assert_eq!(open_counts(&mut state), 0);
    }

    #[test]
    fn a_counted_host_door_call_sets_the_io_epoch() {
        let mut state = state();
        let route = Arc::clone(state.route(0).unwrap());
        let before = state.backend.host().unknown_host_call_count();
        let _ = state.backend.dispatch(&route, None, &[], &[]);
        assert_eq!(
            state.backend.host().unknown_host_call_count(),
            before + 1,
            "the host counted the static field"
        );
        assert_eq!(open_counts(&mut state), 1, "the epoch counts the open");
    }
}

#[cfg(test)]
mod chat_event_tests;
#[cfg(test)]
mod compound_tag_tests;
#[cfg(test)]
mod custom_value_tests;
#[cfg(test)]
mod game_file_tests;
#[cfg(test)]
mod game_rule_tests;
#[cfg(test)]
mod gson_read_tests;
#[cfg(test)]
mod level_hash_tests;
#[cfg(test)]
mod list_tag_tests;
#[cfg(test)]
mod option_tests;
#[cfg(test)]
mod player_tests;
#[cfg(test)]
mod predicate_tests;
#[cfg(test)]
mod registry_pin_tests;
#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod threads_stage0_tests;
#[cfg(test)]
mod threads_stage1_tests;
#[cfg(test)]
mod util_make_tests;
#[cfg(test)]
mod worker_answers_tests;

#[cfg(test)]
mod session_pin_tests {
    use super::*;

    /// realpack-r5b: the loader object is pinned whatever the exact surface's gate, so its
    /// identity (`getInstance()`, the legacy `FabricLoader.INSTANCE`) never changes in a
    /// session; the exact surface's kinds are pinned only with the gate on.
    #[test]
    fn the_loader_instance_is_pinned_for_the_session() {
        for gate in [false, true] {
            assert!(session_pinned_kind(gate, HostKind::FabricLoaderInstance));
            assert!(session_pinned_kind(gate, HostKind::FabricMappingResolver));
        }
        for kind in [
            HostKind::FabricModContainer,
            HostKind::FabricExactMetadata,
            HostKind::FabricExactOrigin,
            HostKind::FabricExactCustomValues,
            HostKind::FabricExactProvides,
            HostKind::FabricExactLicense,
            HostKind::FabricExactAuthors,
            HostKind::FabricExactPerson,
        ] {
            assert!(session_pinned_kind(true, kind), "{kind:?}");
            assert!(!session_pinned_kind(false, kind), "{kind:?}");
        }
        assert!(!session_pinned_kind(
            true,
            HostKind::FabricEntrypointContainer
        ));
    }
}

#[cfg(test)]
mod collection_point_tests {
    //! H10 in-game review B1: a collection point whose store fails counts in the session's host.

    use super::*;

    #[test]
    fn a_failed_collection_point_is_counted_in_the_host() {
        let _installing = installing();
        let host = StdHost::default();
        let facts = crate::facts::Facts::read("facts/fabric.txt").unwrap();
        let mut state = State::try_new(host, facts).unwrap();
        // Past `MAX_RESIDENT_ARRAYS` (8,192) retained arrays: the store refuses.
        for _ in 0..9_000 {
            let array = state
                .backend
                .model_context()
                .array("[B", vec![Value::Int(1)])
                .unwrap();
            state.backend.host().retain(&array);
        }
        let _installation = install(state);
        let error = collection_point().expect_err("the store is over its bound");
        assert!(error.contains("arrays"), "{error}");
        let counted =
            with_active_state(|state| Ok(state.backend.host().unknown_host_calls())).unwrap();
        assert_eq!(
            counted,
            [(format!("bridge: {COLLECTION_POINT_FAILED}"), 1)],
            "{error}"
        );
    }
}

#[cfg(test)]
mod fast_routes_bloom_tests {
    use super::*;

    #[test]
    fn bloom_filter_matches_table_across_set_push_and_clear() {
        let _installing = installing();
        fast_routes_clear();
        assert_eq!(fast_route(0), None);
        assert_eq!(fast_route(42), None);
        fast_routes_set(vec![
            (7, Fast::MapOrDefault),
            (12345, Fast::UtilMake { consumer: true }),
            (169173, Fast::SendSuccess),
        ]);
        assert_eq!(fast_route(7), Some(Fast::MapOrDefault));
        assert_eq!(fast_route(12345), Some(Fast::UtilMake { consumer: true }));
        assert_eq!(fast_route(169173), Some(Fast::SendSuccess));
        for absent in [0, 1, 6, 8, 999, 50000, 169172, 169174] {
            assert_eq!(fast_route(absent), None, "unexpected hit for {absent}");
        }
        // Alias push updates both table and bloom filter idempotently.
        fast_routes_push(170001, Fast::UtilMake { consumer: false });
        fast_routes_push(170001, Fast::UtilMake { consumer: false });
        assert_eq!(fast_route(170001), Some(Fast::UtilMake { consumer: false }));
        assert_eq!(fast_route_count(), 4);
        // Clear zeroes both table and bloom filter.
        fast_routes_clear();
        assert_eq!(fast_route(7), None);
        assert_eq!(fast_route(170001), None);
        assert_eq!(fast_route_count(), 0);
    }
}
