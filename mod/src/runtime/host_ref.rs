//! Host objects as typed handles: `Value::Host(HostRef { kind, key })` (#156).
//!
//! The runtime used to name every host object with text (`optional/…`,
//! `identifier/…`, `list/…`), the same `Value::Ref` a Java `String` is, so a
//! jar string spelled like a marker was that object to every reader that
//! checked the prefix. A [`HostRef`] is a separate `Value` kind: nothing a
//! jar spells can be one.
//!
//! A handle is its family ([`HostKind`]) and the family's identity text
//! (`key`). Everything else about the object is a property of the kind's row
//! in the kind table ([`KINDS`]), read through the handle:
//!
//! * **class**: [`HostRef::class`], from the row's [`ClassRule`]: one fixed
//!   class (`java/util/Optional`), or, for a family (jar objects, collections,
//!   game objects), a function of the key; or not known at all (a lambda the
//!   model stands for), when only the types the object surely is are known
//!   ([`ClassRule::Unknown`]): then `getClass()` and every answer that needs
//!   the exact class are counted, never answered with a declared type;
//! * **identity**: [`HostRef::canonical`], the row's predicate on the key
//!   (below);
//! * **`toString`/`hashCode`/`equals`/`instanceof`**: the row's [`Methods`].
//!   They are the only place a kind's object methods live; the runtime
//!   (`object_methods.rs`, `jar_text.rs`) and the host (`StdHost`) both call
//!   them, each passing a [`Nested`] that answers for the values a handle
//!   holds: the runtime's runs a held jar object's own `hashCode`/`equals`/
//!   `toString` through the interpreter, the host's (which cannot run jar
//!   code) answers `None` for one, and the caller counts it;
//! * **casts**: `checkcast` and `instanceof` read [`HostRef::instance_of`],
//!   so `(String) Optional.empty()` throws Java's `ClassCastException`.
//!
//! # Keys
//!
//! A key is plain text, compared whole. It holds **one way**: two handles
//! with equal keys are equal objects (`equals` is `true`, `hashCode` agrees),
//! so a key is built from the canonical form of the kind's `equals` where the
//! kind can (an `OptionalDouble` keys `Double.doubleToLongBits`: every `NaN`
//! one key, `-0.0` not `0.0`). The converse does not hold: two equal objects
//! may have different keys when a held value is not canonical text (two
//! `List.of(1)` are two allocation markers; two jar objects equal by their
//! own `equals`). So a reader never treats different keys as "not equal":
//! `equals` is the row's method, which asks the held values. What does hold
//! both ways is identity: one object never gets two keys, so different keys
//! are different objects (`if_acmp`, [`HostRef::same_object`]).
//!
//! A key that holds values (an optional's value, a pair, a list's elements)
//! is built by [`HostRef::of_values`] and read by [`HostRef::values`], the one
//! encoder/decoder for nested values: each value's `value_marker`, joined
//! with `,`, separators escaped. A handle's own text form (in a collection, a
//! capture) is [`HostRef::encode`]/[`HostRef::decode`]; the list layer around
//! it (`value_marker`/`split_capture_markers`) escapes and unescapes it as it
//! does a string, so a key reads back byte for byte however deep it nests.
//!
//! # Identity
//!
//! A kind's canonical predicate says whether two handles with equal keys are
//! one object:
//!
//! * **canonical** (`true`): the JDK hands out one object per key (an enum
//!   constant, a `Class`, `Optional.empty()`): `==` is key equality, never
//!   counted;
//! * **not canonical** (`false`): equal keys are equal values but may be
//!   different objects (`Optional.of(5)` twice). Identity operations need
//!   evidence that one reference flowed to both sides or that both producers
//!   allocated independently. Without it the comparison is counted.
//!
//! # Adding a kind (P1–P17)
//!
//! Add a [`HostKind`] variant and its row: a unique tag, the class rule, the
//! canonical predicate, and a `Methods` (the kind's module, like
//! `host_optional.rs`). Nothing else matches on kinds for object methods.

use std::{
    cmp::Ordering,
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
};

use crate::runtime::{NativeError, Value};

/// A host object: its family and the family's identity text.
///
/// Equality, hashing and order are the `(kind, key)` pair's: two handles with
/// equal keys are equal values. `origin` is not part of the value: it names
/// the construction that made this handle, so a clone (the same Java
/// reference flowing on through locals, fields, arrays and the host's
/// collections) shares it, and two constructions never do. The same origin
/// therefore proves identity. Different origins require separate evidence
/// of fresh construction, see [`HostRef::same_object`].
#[derive(Clone)]
pub struct HostRef {
    kind: HostKind,
    /// A `String` (not `str`) so that a jar object's key reads back as the
    /// `&String` the text readers take (`expect_ref`, [`Self::key_text`]).
    key: Arc<String>,
    origin: u64,
    /// Optional level lifetime or a callback row with its target and the values
    /// it holds, exactly. Not part of the value either: the key names the
    /// object. Only the runtime makes rows; a handle decoded from text has
    /// none.
    payload: Option<Arc<Payload>>,
    /// The values [`Self::of_values`] was given, exactly: a callback among
    /// them keeps its row (#261 round-3 S1). Not part of the value: the key
    /// names them. A handle decoded from text has none, and its key is read
    /// back as untrusted text, so no callback comes out of it at any depth
    /// (#261 round-3 B1).
    held: Option<Arc<Vec<Value>>>,
}

// Extra identity evidence travels with a clone. Decoding a text key cannot forge it.
enum Payload {
    Callback(crate::runtime::callback_marker::Row),
    ServerScope(u64),
    /// Named, nonempty stack observed during an event. Only the producer may attach this.
    EventStack(String),
    KeyFields([Value; 2]),
    VanillaKeyLocation,
    FactoryAllocation,
    BlockItemKeys([Value; 2]),
    VanillaEntityType,
    /// The object an `EntityTypes` field holds when only its identity is proven. It is no
    /// evidence of a registry entry, key, holder or setting.
    EntityConstant,
    BlockOwner(String, u64),
    CreatedProperty(crate::runtime::hotspot_api::blocks::created::Created),
    FoodBuild(crate::runtime::food_builder::Snapshot),
    // A typed producer, never a parse of a key. A style holds the actual
    // TextColor and events it stores. None of those holds a style.
    TextColor,
    Style(StyleObjects),
    /// A `ClickEvent.CopyToClipboard`, whose text is in the key.
    CopyToClipboard,
    /// A `HoverEvent.ShowText`, whose component is the one held value.
    ShowText,
    /// The object a game `public static final` field holds, named `Owner.FIELD`
    /// (`BlockPos.ZERO`). Only the producer of that field's read attaches it, so two
    /// handles carrying the same root are that one object; a key decoded from text, or
    /// an equal value from any other producer (`new BlockPos(0, 0, 0)`), never has it.
    StaticRoot(&'static str),
    /// An object the game allocates once per click ([`HostRef::event_block_hit`]): a
    /// `BlockHitResult`, which holds its `blockPos` here, or that `BlockPos`, which holds
    /// nothing. Only a firing makes one; a key decoded from text never has it.
    EventAllocation(Option<HostRef>),
    /// The `BlockPos` of one `ServerboundPlayerActionPacket`. Only a firing makes one; a key
    /// decoded from text never has it.
    DigPosition(DigPacket),
    /// A record `BlockItemStateProperties.with` made ([`HostRef::honey_block_item_state`]).
    BlockItemState,
}

/// The objects a proven `Style` stores. Its insertion is in the key.
#[derive(Clone, Default)]
pub(crate) struct StyleObjects {
    pub(crate) colour: Option<HostRef>,
    pub(crate) click: Option<HostRef>,
    pub(crate) hover: Option<HostRef>,
}

/// Which action the packet of a [`Payload::DigPosition`] carried.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DigPacket {
    Start,
    Stop,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum KeyInterning {
    #[default]
    Native,
    Jvm,
    Unverified,
}

/// Native calls share the fields of a live ResourceKey or TagKey. Weak entries
/// do not keep either field alive. On HotSpot only the JVM can tell when the
/// weak key died (the handle reaper can lag behind GC).
#[derive(Debug, Clone, Default)]
pub(crate) struct ResourceKeys {
    live: std::collections::BTreeMap<(HostKind, String), std::sync::Weak<Payload>>,
    sweep_at: usize,
    pub(crate) mode: KeyInterning,
    pub(crate) root: Option<Value>,
    // An initialized static or completed native registration owns both
    // identifiers even when the next read reconstructs a structural key.
    pub(crate) promoted: std::collections::BTreeMap<String, [Value; 2]>,
    /// The `entities/` loot table keys this launch made, by location. `true` when the first
    /// object for that name is gone or was never seen here. Holds text only, so no key lives
    /// longer for it.
    pub(crate) loot_keys: std::collections::BTreeMap<String, bool>,
    /// How often a call answered here made one of those before the JVM had any object for it.
    /// The first object removes the entry. One that stays was never handed out.
    pub(crate) unplaced_loot_keys: std::collections::BTreeMap<String, usize>,
    /// Some key was made that may be one of those, but the host cannot name it.
    pub(crate) unnamed_loot_key: bool,
}

impl ResourceKeys {
    pub(crate) fn restore_live_fields(&self, key: &mut HostRef) {
        key.payload = self
            .live
            .get(&(key.kind, key.key().to_owned()))
            .and_then(std::sync::Weak::upgrade);
    }

    pub(crate) fn bind(&mut self, key: &mut HostRef, fields: [Value; 2]) {
        debug_assert!(matches!(key.kind, HostKind::ResourceKey | HostKind::TagKey));
        if self.mode == KeyInterning::Jvm {
            key.payload = Some(Arc::new(Payload::KeyFields(fields)));
            return;
        }
        if self.live.len() >= self.sweep_at {
            self.live.retain(|_, p| p.strong_count() != 0);
            self.sweep_at = (self.live.len() * 2).max(64);
        }
        let slot = self
            .live
            .entry((key.kind, key.key().to_owned()))
            .or_default();
        key.payload = Some(slot.upgrade().unwrap_or_else(|| {
            let payload = Arc::new(Payload::KeyFields(fields));
            *slot = Arc::downgrade(&payload);
            payload
        }));
    }

    pub(crate) fn estimated_bytes(&self) -> usize {
        self.live
            .keys()
            .map(|(_, s)| s.len() + std::mem::size_of::<Payload>())
            .chain(
                self.loot_keys
                    .keys()
                    .chain(self.unplaced_loot_keys.keys())
                    .map(|id| id.len() + 2 * std::mem::size_of::<(String, bool)>()),
            )
            .sum()
    }
}

/// A chain a jar builds in a loop (`p = p.negate()` 200,000 times,
/// `Optional.of(Optional.of(…))`) nests one handle per link: dropping it
/// recursively would overflow the native stack. Each handle hands the rows
/// and held values only it holds to one loop instead.
impl Drop for HostRef {
    fn drop(&mut self) {
        fn take(handle: &mut HostRef, pending: &mut Vec<Value>) {
            if let Some(row) = handle.payload.take()
                && let Ok(Payload::Callback(mut row)) = Arc::try_unwrap(row)
            {
                pending.extend(row.take_values());
            }
            if let Some(held) = handle.held.take()
                && let Ok(held) = Arc::try_unwrap(held)
            {
                pending.extend(held);
            }
        }
        let mut pending = Vec::new();
        take(self, &mut pending);
        while let Some(value) = pending.pop() {
            if let Value::Host(mut handle) = value {
                take(&mut handle, &mut pending);
            }
        }
    }
}

/// The next [`HostRef::origin`]: only ever compared for equality, never shown.
static NEXT_ORIGIN: AtomicU64 = AtomicU64::new(1);

impl PartialEq for HostRef {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.key == other.key
    }
}

impl Eq for HostRef {}

impl Hash for HostRef {
    fn hash<S: Hasher>(&self, state: &mut S) {
        self.kind.hash(state);
        self.key.hash(state);
    }
}

impl PartialOrd for HostRef {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HostRef {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.kind, &self.key).cmp(&(other.kind, &other.key))
    }
}

impl std::fmt::Debug for HostRef {
    /// The value only: an origin differs run to run and would make any text
    /// that prints a handle unstable.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRef")
            .field("kind", &self.kind)
            .field("key", &self.key)
            .finish()
    }
}

/// The families moved onto handles so far; the rest are still `Ref` text
/// (#156's inventory).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum HostKind {
    /// `java.util.Optional`: key `""` when empty, else [`HostRef::of_values`]
    /// of the held value.
    Optional,
    /// `java.util.OptionalInt`: key `""` when empty, else the `int`.
    OptionalInt,
    /// `java.util.OptionalLong`: key `""` when empty, else the `long`.
    OptionalLong,
    /// `java.util.OptionalDouble`: key `""` when empty, else the `double`'s
    /// `Double.doubleToLongBits` (every `NaN` one key, `-0.0` not `0.0`).
    OptionalDouble,
    /// `java.nio.file.Path`: key the path as `UnixPath` keeps it
    /// (`host_path.rs`).
    Path,
    /// A NeoForge `FMLPaths` constant: key its name.
    FmlPath,
    /// A `StandardWatchEventKinds` constant: key its name (`host_watch.rs`).
    WatchKind,
    /// A `WatchService`, `WatchKey` or `WatchEvent` of the file model: key
    /// the number the model minted for it.
    WatchService,
    WatchKey,
    WatchEvent,
    /// `java.lang.reflect.Field`: key the member's facts in the nested-key
    /// encoding, then `#<copy>` for a copy a lookup minted (`host_reflect.rs`).
    ReflectField,
    /// `java.lang.reflect.Method`: key the member's facts (`host_reflect.rs`).
    ReflectMethod,
    /// `java.lang.reflect.Constructor`: key the member's facts
    /// (`host_reflect.rs`).
    ReflectConstructor,
    /// A NeoForge `IEventBus`: key `game`, or `mod` with its id when known
    /// (`host_events.rs`; every key below holds its parts escaped).
    NeoForgeBus,
    /// A Forge EventBus 7 per-event `BUS`: key the event class.
    ForgeBus,
    /// A Fabric `Event`: key an API field's owner and name, a
    /// `createArrayBacked` serial, or a registry's text.
    FabricEvent,
    /// A Fabric event's `invoker()`: key the event's key.
    FabricInvoker,
    /// A NeoForge `InterModComms.IMCMessage`: key its index on the IMC bus.
    ImcMessage,
    /// The supplier of an IMC message another jar sent: key the message's index.
    ImcSupplier,
    /// The `CompletableFuture` `ParallelDispatchEvent.enqueueWork` answers: key the task's serial.
    DeferredWork,
    /// An event a host caller dispatches or posts: key its cancelled flag and
    /// name.
    PostedEvent,
    /// `net.minecraft.resources.Identifier`: key `namespace:path` (`host_ids.rs`).
    Identifier,
    /// `net.minecraft.resources.ResourceKey`: key `registry|location`, or
    /// `?…` when the host cannot name them (`host_ids.rs`).
    ResourceKey,
    /// `net.minecraft.tags.TagKey`: key `registry|location`, or `?…`.
    TagKey,
    /// Canonical vanilla `MobEffectCategory` enum constants.
    MobEffectCategory,
    /// A freshly constructed vanilla `RangedAttribute`.
    RangedAttribute,
    /// A modelled Minecraft 26.3 `VoxelShape` (`voxel_shape.rs`).
    VoxelShape,
    /// A modelled Minecraft 26.3 `AABB` (`voxel_shape.rs`).
    Aabb,
    /// A canonical Minecraft 26.3 `BooleanOp` constant (`voxel_shape.rs`).
    BooleanOp,
    /// The function a block's builder starts with for its loot table (`default_drops.rs`).
    DefaultDrops,
    /// A modelled Minecraft 26.3 `CollisionContext` (`CollisionContext.empty()`).
    CollisionContext,
    /// `net.minecraft.references.BlockItemId`: key the block and item ids'
    /// [`HostRef::of_values`].
    BlockItemId,
    /// `java.lang.invoke.MethodType`: key the method descriptor
    /// (`host_invoke.rs`).
    MethodType,
    /// `java.lang.invoke.MethodHandles$Lookup`: key `[mode, class]`
    /// (`host_invoke.rs`).
    MethodHandlesLookup,
    /// A `java.lang.invoke.MethodHandle`: key its combinator tree as JSON
    /// (`method_handles.rs`).
    MethodHandle,
    /// The `ConstantCallSite` `LambdaMetafactory.metafactory` returns: key its
    /// target handle's JSON (`method_handles.rs`).
    CallSite,
    /// A Java array: key `<array class>#<n>`, its elements in the runtime's
    /// `arrays` table (`host_array.rs`).
    Array,
    /// Vanilla's `ColorCollection` record, its sixteen values in the
    /// runtime's `arrays` table: key `color-collection#<n>`
    /// (`color_collection.rs`).
    ColorCollection,
    /// The empty array the runtime answers for an unmodelled call whose
    /// declared result is an array: key `<declared class>#empty`
    /// (`host_array.rs`). Its runtime class is unknown.
    UnknownArray,
    /// A `Registry` (`BuiltInRegistries.X`, a jar's built registry): key its
    /// id (`host_registry.rs`).
    Registry,
    /// A NeoForge `DeferredHolder` or Forge `RegistryObject`: key the loader,
    /// the registration's serial and the entry's key.
    Holder,
    /// A `Holder.Reference` returned by a jar-owned `Registry.registerForHolder`: key the registry key, id and value.
    RegistryHolder,
    /// A `Holder.Direct` returned by `Holder.direct`: key the held value and component map.
    DirectHolder,
    /// The value a holder's registration registered: key the serial.
    Registered,
    /// A Fabric `FabricRegistryBuilder`: key the [`HostRef::of_values`] of
    /// the registry its `buildAndRegister()` answers (`fabric_registry.rs`).
    RegistryBuilder,
    /// A NeoForge/Forge `DeferredRegister`: key its class, a serial per
    /// `create` call and its registration text (`host_deferred_register.rs`).
    DeferredRegister,
    /// The event a NeoForge/Forge game-event listener receives: key its class
    /// (`host_game_event.rs`).
    GameEvent,
    /// The event a NeoForge loading stage posts: key its class and container.
    LifecycleEvent,
    /// cloth-config's `AutoConfig` holder of a config class (`host_config.rs`).
    AutoConfigHolder,
    /// YetAnotherConfigLib's `ConfigClassHandler` of a config class.
    YaclHandler,
    /// YetAnotherConfigLib's `ConfigClassHandler.Builder` of a config class.
    YaclBuilder,
    /// SuperMartijn642's configlib `IConfigBuilder`.
    ConfiglibBuilder,
    /// A value a configlib builder defined: key its index.
    ConfiglibValue,
    /// Mixin's `CallbackInfo` of one injection point (`host_mixin.rs`).
    CallbackInfo,
    /// The `ClassNode` stand-in a Mixin config plugin's apply hooks receive.
    MixinClassNode,
    /// The `IMixinInfo` stand-in a Mixin config plugin's apply hooks receive.
    MixinInfo,
    /// Mixin's `MixinEnvironment`.
    MixinEnvironment,
    /// A `MixinEnvironment.Side` constant: key its name.
    MixinSide,
    /// An `ExecutorService`: key its allocation marker (`host_executors.rs`).
    Executor,
    /// A `Future` an executor answered: key its allocation marker.
    ExecutorFuture,
    /// `Executors.callable(task[, result])`: key the values it holds.
    ExecutorCallable,
    /// `Executors.defaultThreadFactory()`: key its allocation marker.
    ThreadFactory,
    /// A `java.util.Base64.Encoder` (`jdk_base64.rs`): key its configuration or allocation key.
    Base64Encoder,
    /// A `java.util.Base64.Decoder`: key its variant (`basic`, `url`, `mime`).
    Base64Decoder,
    /// A `ServiceLoader`: key its service and load serial (`host_services.rs`).
    ServiceLoader,
    /// A `ServiceLoader` iterator: key its serial.
    ServiceIterator,
    /// A `ServiceLoader.Provider`: key its service, class and loader serial.
    ServiceProvider,
    /// Guava `Splitter.on`: key its separator (`host_guava.rs`).
    GuavaSplitter,
    /// Guava `Joiner.on`: key its separator.
    GuavaJoiner,
    /// Guava `CacheBuilder`: key its allocation marker.
    GuavaCacheBuilder,
    /// Guava `CacheLoader.from(function)`: key the function.
    GuavaCacheLoader,

    /// A Guava multimap or one of its live views: key its concrete class and serial.
    GuavaMultimap,
    /// A HashBasedTable or one of its modeled live views (`guava_table.rs`).
    GuavaTable,
    /// A Table.Cell returned by the modeled `cellSet` (`guava_table.rs`).
    GuavaCell,
    /// The thread callbacks run on (`host_jdk.rs`): key `main`.
    Thread,
    /// A logger: key `of_values([api, name])`.
    Logger,
    /// One of Log4j 2's canonical standard levels: key its encoded name/int.
    Log4jLevel,
    /// A runtime-materialized `Level[]` returned by `Level.values()`.
    Log4jLevelArray,
    /// A `StackWalker`: key `""` for `getInstance()`'s, `options` otherwise.
    StackWalker,
    /// A `StackWalker.StackFrame` / `StackTraceElement` of a jar frame: key
    /// `of_values([class, method])`.
    StackFrame,
    StackTraceElement,
    /// A `java.lang.Module`: key `unnamed` or `java.base`.
    Module,
    /// A Fabric `ModContainer`: key its mod id and version
    /// (`host_fabric_loader.rs`).
    FabricModContainer,
    /// A Fabric `ModMetadata`: key its mod id.
    FabricModMetadata,
    /// A Fabric metadata dependency: key its mod id and dependency kind.
    FabricModDependency,
    /// A Fabric `ModOrigin`: key its kind and argument.
    FabricModOrigin,
    FabricModOriginKind,
    /// HotSpot's exact `V1ModMetadata` (`fabric_exact.rs`): key the mod id.
    FabricExactMetadata,
    /// HotSpot's exact `ModOriginImpl`: key the mod id, the kind and its two texts.
    FabricExactOrigin,
    /// HotSpot's exact `ModMetadata#getCustomValues()` map (`fabric_exact.rs`): key the mod id
    /// of an exact `V1ModMetadata`, or [`crate::runtime::fabric_exact::EMPTY_CUSTOM_VALUES`] for the
    /// shared `Collections.emptyMap()` a built-in's `BuiltinModMetadata` answers.
    FabricExactCustomValues,
    /// HotSpot's exact `ModMetadata#getProvides()` collection (`fabric_exact.rs`, realpack-r6):
    /// values the mod id of an exact `V1ModMetadata` and then its `provides` strings, or none for
    /// the shared `Collections.emptyList()` a built-in's `BuiltinModMetadata` answers.
    FabricExactProvides,
    /// HotSpot's exact `V1ModMetadata#getLicense()` collection (`fabric_exact.rs`): values the mod
    /// id and then its `license` strings.
    FabricExactLicense,
    /// HotSpot's exact `getName()` of the built-in `java` (`fabric_exact.rs`): no values. The
    /// bridge answers this JVM's own `java.vm.name` `String` and keeps no handle for it.
    FabricExactJavaName,
    /// HotSpot's exact answer to a jar mod's `getRootPaths`, `getRootPath`, `findPath` or `getPath`
    /// (`fabric_exact.rs`, realpack-r7): values the member, the mod id, the jar Fabric opens and,
    /// for the two lookups, the name asked and a serial. The bridge answers it with real JDK zip
    /// file system paths over that jar.
    FabricExactRoot,
    /// HotSpot's exact `ModOriginImpl#getPaths()` list of a placed root jar (`fabric_exact.rs`):
    /// values the mod id and the presented jar path. The bridge answers it with the one mutable
    /// JDK `ArrayList` the origin holds, which Java owns once it is handed out.
    FabricExactOriginPaths,
    /// HotSpot's exact `CustomValueImpl$*` (`fabric_exact.rs`): key is `["bool", "true"|"false"]`
    /// or `["null"]` for the three global singletons, or `["obj"|"arr"|"str"|"num", id, ptr]` for
    /// a mod's own JSON node. Crosses as the exact `CustomValueImpl$*` shim class, pinned for the
    /// session.
    FabricExactCustomValue,
    /// HotSpot's exact `CustomValue$CvObject#iterator()` / `CvArray#iterator()` handle
    /// (`fabric_exact.rs`): key is `["obj"|"arr", id, ptr, serial]`. The bridge materializes it as
    /// the real JDK unmodifiable iterator over the session-pinned `CustomValueImpl$*` elements.
    FabricExactCustomIter,
    /// HotSpot's exact `V1ModMetadata#getAuthors()` collection (`fabric_exact.rs`): value the mod
    /// id. The bridge materializes the JDK collection over the [`Self::FabricExactPerson`]s.
    FabricExactAuthors,
    /// One author of an exact `V1ModMetadata` (`fabric_exact.rs`): values `"simple"` or
    /// `"contact"` (which picks the class), the mod id and the index in `authors`.
    FabricExactPerson,
    /// A Fabric metadata `Person`: key the mod id and JSON pointer.
    FabricPerson,
    /// A Fabric `ContactInformation`: key the mod id and JSON pointer, or no
    /// values for the shared `ContactInformation.EMPTY`.
    FabricContact,
    /// A Fabric `CustomValue`: key the mod id and JSON pointer, or `1`/`0`/
    /// `null` alone for the shared `true`/`false`/`null` constants.
    FabricCustomValue,
    /// A NeoForge `AttachmentType`: key a serial minted per allocation
    /// (`host_attachment.rs`).
    AttachmentType,
    /// A NeoForge `AttachmentType$Builder`: key a serial minted per allocation.
    AttachmentBuilder,
    /// A NeoForge `ModContainer`: key its mod id and what its class is known
    /// to be (`host_neoforge_loader.rs`).
    NeoForgeModContainer,
    /// A NeoForge `IModInfo`: key its mod id.
    NeoForgeModInfo,
    /// A `ModFileInfo`: key its file's first mod id.
    NeoForgeModFileInfo,
    NeoForgePayloadRegistrar,
    /// A `ModConfig.Type` constant: key its name.
    NeoForgeConfigType,
    /// A detected `WorldVersion`: key its name.
    WorldVersion,
    /// The command surface (`host_brigadier.rs`): Brigadier's
    /// `CommandDispatcher` a registration callback receives (no key).
    BrigadierDispatcher,
    /// The `CommandBuildContext` a registration callback receives (no key).
    CommandBuildContext,
    /// A running command's `CommandContext`: key the run's serial.
    CommandContext,
    /// A running command's `CommandSourceStack`: key the run's serial and
    /// the source's index in it.
    CommandSource,
    /// A `CommandNode`: key its arena id, kind and name.
    CommandNode,
    /// A `LiteralArgumentBuilder`/`RequiredArgumentBuilder`: key its id and kind.
    ArgumentBuilder,
    /// An `ArgumentType` a factory made: key its arena id and the factory's
    /// declared class.
    ArgumentType,
    /// A `Permission`, `PermissionCheck`, `PermissionSet` or `requires`
    /// predicate: key what it is and its operator level.
    CommandPermission,
    /// A registration-only Commands.hasPermission product, keyed by its input.
    /// Each call allocates one, so its identity is its origin.
    CommandRequirement,
    /// `Stream.builder()`'s `Streams.StreamBuilderImpl`: key the runtime's
    /// builder number (`stream_pipeline.rs`).
    StreamBuilder,
    /// The `Sink` a stream push hands a jar spliterator as its `Consumer`:
    /// key `<push>:<stage>` (`stream_pipeline.rs`).
    StreamSink,
    /// `Collector.of(...)`'s `Collectors.CollectorImpl`: key the runtime's
    /// collector number (`stream_pipeline.rs`).
    Collector,
    /// A modelled JDK spliterator over jar code (`jdk_spliterators.rs`): key
    /// `iter:<n>` or `ra:<n>`, which names its class.
    Spliterator,
    /// Fabric Loader's `FabricLoaderImpl.INSTANCE` (`host_fabric_runtime.rs`).
    FabricLoaderInstance,
    /// The loader's one `MappingResolver`.
    FabricMappingResolver,
    /// An `EnvType` constant: key its name.
    FabricEnvType,
    /// An `EntrypointContainer`: key its kind, class, provider and the
    /// requested type.
    FabricEntrypointContainer,
    /// A `PayloadTypeRegistry`: key its direction.
    FabricPayloadTypes,
    /// A `CustomPacketPayload$TypeAndCodec` returned by `PayloadTypeRegistry.register`:
    /// unique serial per call (`new CustomPacketPayload.TypeAndCodec<>(type, codec)`).
    PayloadTypeAndCodec,
    /// A `ResourceLoader`: key its `PackType`.
    FabricResourceLoader,
    /// Fabric biome modification phase singleton.
    FabricModificationPhase,
    /// Fabric static Identifier initialized once by its owner.
    FabricStaticIdentifier,
    /// An object `new` (or a model) allocated: key `class#n`
    /// (`jar_object.rs`), one key per allocation.
    JarObject,
    /// A modelled `java.io.Writer` allocation. Its key is `class#n`, but the
    /// separate kind keeps Gson from accepting an arbitrary jar object as a
    /// writer sink.
    Writer,
    /// A `java.lang.Class`: key its runtime name in internal form, one object
    /// per name in a run (`host_class.rs`).
    Class,
    /// A runtime-owned annotation proxy; its key carries the held annotation
    /// interface descriptor but is never a String marker.
    AnnotationProxy,
    /// A chat component (`MutableComponent`): key a serial per allocation, then its vanilla
    /// JSON, keys sorted
    /// (`host_component.rs`).
    Component,
    /// DataFixerUpper's `Pair.of(..)`: key `[serial, first, second]`
    /// (`host_codec.rs`).
    DfuPair,
    /// DataFixerUpper Either values keyed by side and payload.
    DfuEither,
    /// An unmodelled codec call's answer: key its declared codec type
    /// (`host_codec.rs`).
    OpaqueCodec,
    /// A pure network StreamCodec factory result.
    StreamCodec,
    /// A synchronous java.lang.ThreadLocal holder.
    ThreadLocal,
    /// An explicitly seeded Minecraft RandomSource or positional factory.
    RandomSource,
    /// A codec the attachment model builds: key `compound-tag` or
    /// `codec:<n>`/`map:<n>` (`host_codec.rs`, `attachment_codec.rs`).
    ModelledCodec,
    /// A bounded DataFixerUpper construction node retaining nested codecs and callbacks.
    DfuCodec,
    /// A `java.lang.reflect.Type` that is no class (`ParameterizedType`,
    /// `TypeVariable`, `WildcardType`, `GenericArrayType`): key the node
    /// (`host_reflect_type.rs`).
    ReflectType,
    /// An `AnnotatedType`: key the type it annotates.
    AnnotatedType,
    /// Gson's `FormattingStyle`: key `[id, newline, indent, space]`, `id` a
    /// constant's name or a serial per allocation (`host_gson.rs`).
    FormattingStyle,
    /// A `GsonBuilder`'s or `Gson`'s option set, held in its synthetic field:
    /// key the runtime's encoding (`host_gson.rs`, `gson_model.rs`).
    GsonOptions,
    /// Guava `TypeToken.of(..)`'s `SimpleTypeToken`: key `[serial, type]`
    /// (`host_type_token.rs`).
    TypeToken,
    /// Gson's canonical `ParameterizedType`/`GenericArrayType`/`WildcardType`
    /// (`GsonTypes$…Impl`): key `[id, node]` (`host_gson_type.rs`).
    GsonType,
    /// Gson's `TypeToken` from a factory (`get`, `getArray`): key
    /// `[serial, canonical type]` (`host_gson_type.rs`).
    GsonTypeToken,
    /// A collection the host made (an unmodelled call's neutral answer,
    /// `subList`, `Collections.unmodifiableList`, `List.of`, a reversed
    /// view, ...): key `<JDK class>#neutral<n>`, `#immutable<n>` or
    /// `#reversed<n>`, the text it used to be (`jar_object.rs`), one key per
    /// allocation. An object like a
    /// jar's `new ArrayList()` (a [`HostKind::JarObject`]), whose row it
    /// shares.
    Collection,
    /// Kotlin's declaration-order enum entries view.
    KotlinEnumEntries,
    /// A Kotlin lazy holder.
    KotlinLazy,
    /// Kotlin's canonical empty list, set, or map singleton.
    KotlinEmptyCollection,
    /// A `TimeUnit` constant: key its name (`host_jdk_constant.rs`).
    TimeUnit,
    /// A RoundingMode constant keyed by name.
    RoundingMode,
    /// A `CodingErrorAction` constant: key its name.
    CodingErrorAction,
    /// A `StackWalker.Option` enum constant: key its name.
    StackWalkerOption,
    /// A `Character.UnicodeBlock` constant: key its name.
    UnicodeBlock,
    /// A `Locale` constant: key `<language>_<country>`.
    Locale,
    /// A compiled `Pattern`: key `[serial, text]`.
    RegexPattern,
    /// NeoForge's `ArtifactVersion`: key its text.
    ArtifactVersion,
    /// `java.util.UUID`: key its canonical text (`host_jdk_value.rs`).
    Uuid,
    /// Fabric Loader's `SemanticVersion`: provider id or fresh allocation number, then version text.
    FabricVersion,
    /// wave-1220 P2: Fabric Loader's `StringVersion`, a mod metadata's version where
    /// `SemanticVersionImpl` surely refuses the text: key `[mod id, text]` (`fabric_version.rs`).
    FabricStringVersion,
    /// `java.time.Duration`: key its nanoseconds (`host_jdk_value.rs`).
    Duration,
    /// `java.net.URI`: key its text (`host_jdk_value.rs`).
    Uri,
    /// A game entity (`ServerPlayer`, a mob, the client's `LocalPlayer`): key
    /// its marker (`game/player/<uuid>`, `game/entity/<id>`), one object per
    /// entity (`game_object.rs`, #156 P16).
    GameEntity,
    /// A level (`ServerLevel`, `ClientLevel`): key its marker, one per dimension.
    GameLevel,
    /// A server collection or derived cursor, resolved by the issuing host only.
    ServerView,
    /// A game service with one object per name (the server, its player list,
    /// game rules and registries, a level's world border, the client's
    /// `Minecraft`, `Gui`...): key its marker.
    GameSingleton,
    /// A registry entry (an `Item`, a `Block`, a `BlockState`, a `GameRule`,
    /// a registry): key its marker, one per entry.
    GameRegistryObject,
    /// A game value (`BlockPos`, `LevelResource`, `Style`...): key its marker,
    /// which spells its fields; `equals` by them, `==` per producer.
    GameValue,
    /// A game object that is its own object each time (a `DamageSource`, an
    /// `ItemStack`, a hit result, a placeholder for an object the hook did not
    /// give): key its marker, never canonical.
    GameTransient,
    /// A Fabric-created `ParticleType`: a fresh object carrying its limiter
    /// flag. Its key starts with `simple/` or `complex/` and a serial.
    ParticleType,
    /// Vanilla's immutable `DebugScreenEntries.PROFILES` maps.
    DebugProfilesMap,
    /// A collection's `iterator()`: key `iterator/<n>`, the host's table key, or
    /// `iterator/empty` for `Collections.emptyIterator()` (`host_iterator.rs`).
    Iterator,
    /// An `Enumeration` (`ClassLoader.getResources`, `Collections.enumeration`,
    /// `Vector.elements()`): key `enumeration/<n>` or `enumeration/empty`.
    Enumeration,
    /// A list's `listIterator()`: key `list-iterator/<n>`.
    ListIterator,
    /// A `Map.Entry` whose class the host knows (`HashMap$Node`, `TreeMap$Entry`,
    /// `KeyValueHolder`...): key `<class>#entry<n>` (one object per key) or
    /// `<class>#node<n>` (a map's node, identity by origin) (`host_map_entry.rs`).
    MapEntry,
    /// A `Map.Entry` of a map whose entry class the host does not model: key
    /// `java/util/Map$Entry#node<n>` (`host_map_entry.rs`).
    OpaqueMapEntry,
    /// `System.out`/`System.err`: key `system-out`/`system-err`
    /// (`host_service.rs`).
    StdStream,
    /// NeoForge's `ModList`, `FMLLoader` or `LoadingModList`: key the class
    /// (`host_service.rs`).
    LoaderSingleton,
    /// A lambda or method reference (`invokedynamic`, a reflective
    /// `metafactory`), a functional combinator's result (`p.and(q)`,
    /// `c.andThen(d)`) or `Function.identity()`: key its marker text
    /// (`callback_marker.rs`, #156 P15a). A handle, never a `String`: no
    /// String model reads it, so its text cannot be read out or forged.
    Callback,
    /// A Java 25 `HttpClient` built by its builder (`http_client.rs`).
    HttpClient,
    /// A Java 25 `HttpClient.Builder`; setters preserve this identity.
    HttpClientBuilder,
    /// A Java 25 immutable `HttpRequest` (`http_client.rs`).
    HttpRequest,
    /// A Java 25 `HttpRequest.Builder`; setters preserve this identity.
    HttpRequestBuilder,
    /// A typed `HttpClient.Version` enum constant.
    HttpClientVersion,
    /// A typed `HttpClient.Redirect` enum constant.
    HttpClientRedirect,
    /// Fabric resource-loader v0's helper, one per pack type.
    FabricResourceManagerHelper,
    /// Commons Lang's class-loader-local Consumers.nop singleton.
    CommonsNop,
    /// Vanilla's FileToIdConverter record.
    FileToIdConverter,
    /// Pure PoseStack/JOML render values.
    RenderObject,
    /// Pure client model-layer builder values and trees.
    CubeDeformation,
    PartPose,
    CubeListBuilder,
    MeshDefinition,
    PartDefinition,
    LayerDefinition,
    /// A `java.util.regex.Matcher` from `Pattern.matcher(input)`: a serial (one
    /// object per call), the pattern text, the input and whether the input is a
    /// `String` (`host_jdk_constant.rs`). Its search state is kept by serial in
    /// `regex_matcher.rs`.
    RegexMatcher,
    /// A `java.util.function.Predicate` from `Pattern.asPredicate()`: a serial
    /// (one object per call) and the pattern text (`host_jdk_constant.rs`).
    RegexPredicate,
    /// Vanilla's ItemStackTemplate (`host_item_stack_template.rs`).
    ItemStackTemplate,
    /// Vanilla's `DataComponentPatch` (`recipe_models.rs`).
    DataComponentPatch,
    /// Vanilla's `DataComponentPatch$Builder` (`recipe_models.rs`).
    DataComponentPatchBuilder,
    /// Vanilla's `Ingredient` (`recipe_models.rs`).
    Ingredient,
    /// Vanilla's `Recipe$CommonInfo` (`recipe_models.rs`).
    RecipeCommonInfo,
    /// Vanilla's `RecipeHolder` (`recipe_models.rs`).
    RecipeHolder,
    /// Vanilla's `CustomData` holding a copied `CompoundTag` (`recipe_models.rs`).
    CustomData,
    /// Vanilla's `net.minecraft.util.Unit.INSTANCE` singleton (`recipe_models.rs`).
    Unit,
    /// Fabric CreativeModeTab builder and built tab handles.
    CreativeModeTabBuilder,
    CreativeModeTab,
    /// Output collector passed to Fabric creative-tab modify callbacks.
    CreativeModeTabOutput,
    /// Fabric's `BlockApiLookup`, one per (id, API class, context class) (`fabric_block_api.rs`).
    FabricBlockApiLookup,
    /// wave-1220 P2: `Blocks.FIRE`'s `FlammableBlockRegistryImpl`, the one object
    /// `FlammableBlockRegistry.getDefaultInstance()` answers (`fabric_flammable.rs`).
    FabricFlammableRegistry,
    Url,
    /// A Fabric `ResourceConditionType` that `create` made (`fabric_resource_conditions.rs`).
    FabricResourceConditionType,
    /// A Fabric `BiomeModification` that `BiomeModifications.create` made
    /// (`fabric_biome_modifications.rs`).
    FabricBiomeModification,
    /// Vanilla 26.3's `RecipeSerializer` record (`recipe_serializer.rs`).
    RecipeSerializer,
    /// Opaque `Consumer<Component>` sink passed to `Item.appendHoverText`
    /// (`client_surface.rs`), matching vanilla's `lines::add` invokedynamic lambda.
    TooltipConsumer,
    /// `net.minecraft.world.item.Item$TooltipContext` passed to tooltip hooks
    /// (`client_surface.rs`).
    TooltipContext,
    /// `net.minecraft.world.item.component.TooltipDisplay` passed to
    /// `Item.appendHoverText` (`client_surface.rs`).
    TooltipDisplay,
    /// `net.minecraft.world.item.TooltipFlag` passed to tooltip hooks when the
    /// concrete runtime class is unknown (`client_surface.rs`).
    TooltipFlag,
    /// Concrete `net.minecraft.world.item.TooltipFlag$Default` record
    /// (`TooltipFlag.NORMAL`, `TooltipFlag.ADVANCED`, `asCreative()`,
    /// `client_surface.rs`).
    TooltipFlagDefault,
    /// A host-synthesized menu model object (`menu_models.rs`): key `<class>#menu<n>`,
    /// kept out of `jar_object::parse_key` / `freed_objects` numeric ranges while
    /// remaining a canonical non-`String` object handle.
    MenuObject,
    /// An `ItemStack` value constructed by the host (e.g. `CreativeModeTab$Output.accept(ItemLike)`).
    ItemStack,
    /// Vanilla `FeatureFlag` singletons (`FeatureFlags.*`).
    FeatureFlag,
    /// The `DSL.TypeReference` constants of `References` (`data_fix_references.rs`): key the field.
    DataFixReference,
    /// Vanilla `FeatureFlagSet` values (`FeatureFlags.VANILLA_SET`, `FeatureFlagSet.of(...)`).
    FeatureFlagSet,
    /// Opaque `BlockGetter` / `BlockPos` / `CollisionContext` probes passed into
    /// `Block.getShape` / `getCollisionShape` extraction so every observation
    /// (`equals`, `hashCode`, `toString`, `instanceof`, `checkcast`, `==`, `getClass`,
    /// or any method call) counts on the host and refuses static shape export.
    ShapeProbe,
    /// Apache Commons Lang `org.apache.commons.lang3.math.Fraction` (`commons_fraction.rs`).
    CommonsFraction,
    /// Vanilla `StreamCodec$CodecOperation` combinator returned by `ByteBufCodecs.list(...)`
    /// and friends (`stream_codec.rs`).
    StreamCodecOperation,
    /// Vanilla 26.3 `InteractionResult` sealed record (`Success`, `Fail`, `Pass`,
    /// `TryEmptyHandInteraction`, `block_use.rs`).
    InteractionResult,
    /// Vanilla 26.3 `InteractionResult$ItemContext` record (`block_use.rs`).
    InteractionItemContext,
    /// Opaque reference returned by a counted host call. Key encodes its MethodRef.
    UnknownValue,
    /// One of the modelled 26.3 `MapColor` constants.
    MapColor,
    /// A verified static 26.3 SoundType object, without sound-event values.
    SoundType,
    /// One of NeoForge's four public `PermissionType` constants.
    NeoForgePermissionType,
    /// Fabric Loader's single AnyVersionPredicate.INSTANCE, keyed by the empty string.
    FabricAnyVersionPredicate,
    /// Fabric Loader's `SingleVersionPredicate`: an allocation number and the term's text.
    FabricSingleVersionPredicate,
    /// A public static final category, keyed by field name.
    GameRuleCategory,
    /// A Fabric BooleanRuleBuilder allocation. The serial belongs to its host.
    FabricBooleanRuleBuilder,
    /// An audited static block property, keyed by field name.
    BlockStateProperty,
    /// The ordered levels returned by LayeredCauldronBlock.LEVEL.getPossibleValues.
    /// No assumption about the concrete List class.
    CauldronLevels,
    /// The StateDefinition constructed for one verified JVM block.
    JvmBlockDefinition,
    /// One canonical state of a verified JVM block.
    JvmBlockState,
    /// One validated BooleanProperty or IntegerProperty factory result,
    /// distinct even from a same-named static final property.
    JvmProperty,
    /// The one `PoiType` the game registered under a vanilla id, which is the key. It names the
    /// object, not what it holds (`vanilla_poi_types.rs`).
    VanillaPoiType,
    /// `BlockItemStateProperties.EMPTY`, or one record that `with` made from it. The key names
    /// the object. What it holds is known only with its producer's payload
    /// ([`HostRef::block_item_states`]).
    BlockItemState,
}

/// How a kind's Java class follows from its key.
#[derive(Clone, Copy)]
pub(crate) enum ClassRule {
    /// Every object of the kind is this class.
    Fixed(&'static str),
    /// A family whose objects are of many classes (jar objects, collections,
    /// game objects, arrays), or a class other values than handles may also be
    /// (`CompletableFuture`): the class is read from the key.
    FromKey(fn(&str) -> &str),
    /// Some keys have a proven exact runtime class (`Some(class)`), while
    /// others only have known declared supertypes (`None`, with `declared`
    /// answering the types the object surely is, as in [`Self::Unknown`]).
    MaybeFromKey {
        class_of: fn(&str) -> Option<&'static str>,
        declared: fn(&str) -> &'static [&'static str],
    },
    /// The object's runtime class is not known (a jar's lambda, a proxy, a
    /// loader class the runtime does not model). `declared` answers, for a
    /// key, the types the object surely is (the call site's declared type).
    /// [`HostRef::class`] is `None`, so `getClass()`, a
    /// `ClassCastException`'s message and anything else that needs the exact
    /// class are counted; `instanceof` and casts follow
    /// [`instance_of_class`]: `true` for a declared type's supertype, `false`
    /// only where [`proves_not_instance`] proves it, counted otherwise.
    Unknown {
        declared: fn(&str) -> &'static [&'static str],
    },
}

/// `class`'s generated Java 25 row (`jdk_closure.rs`): whether it is final, and every supertype
/// (the class itself left out).
fn jdk_closed(class: &str) -> Option<(bool, &'static [&'static str])> {
    crate::runtime::jdk_closure::class(class).map(|row| (row.is_final, row.supertypes.as_slice()))
}

/// Whether an object whose exact class is `class` is provably not a
/// `wanted`: `wanted` is a `final` JDK class (Java 25's table) other than `class`,
/// whose only instances are of that very class.
pub(crate) fn exact_class_rules_out(class: &str, wanted: &str) -> bool {
    class != wanted && jdk_closed(wanted).is_some_and(|(is_final, _)| is_final)
}

/// Whether no object can be both a `class` and a `declared`, proved: `class`
/// is `final` and its whole supertype set is known without `declared`.
/// Only the JDK classes of Java 25's table (`jdk_closure.rs`) qualify. A jar class never does:
/// another jar's Mixin (or a class this runtime does not hold) can add an
/// interface to it, which no single jar's runtime sees.
pub(crate) fn proves_not_instance(class: &str, declared: &str) -> bool {
    class != declared
        && jdk_closed(class)
            .is_some_and(|(is_final, supertypes)| is_final && !supertypes.contains(&declared))
}

/// Answers for the values a handle holds, for a kind's [`Methods`]. `None`
/// is "unknown here": the caller counts the call instead of guessing.
pub(crate) trait Nested {
    /// `Objects.hashCode(value)`.
    fn hash(&mut self, value: &Value) -> Result<Option<i32>, NativeError>;
    /// `Objects.equals(a, b)`.
    fn equals(&mut self, a: &Value, b: &Value) -> Result<Option<bool>, NativeError>;
    /// The held values of a Java collection, when the host keeps its entries.
    fn collection_entries(&mut self, value: &Value) -> Option<Vec<Value>> {
        let _ = value;
        None
    }
    /// `String.valueOf(value)`.
    fn text(&mut self, value: &Value) -> Result<Option<String>, NativeError>;
    /// Whether the text `handle`'s kind spells is the game's under the selected Mixins
    /// ([`crate::runtime::game_text`]). Every context says, so no route to a text forgets to ask.
    fn text_kept(&mut self, handle: &HostRef) -> bool;
    /// The vanilla JSON a chat component holds now (its host's state,
    /// `host_component.rs`); `None` where this context cannot read the
    /// host's table (the caller counts).
    fn component_json(&mut self, value: &Value) -> Option<serde_json::Value> {
        let _ = value;
        None
    }
    /// The MC 26.3 `VoxelShape.toString()` for a non-singleton shape key (`cube/<n>`, `array/<n>`).
    fn voxel_shape_to_string(&mut self, key: &str) -> Option<String> {
        let _ = key;
        None
    }
    /// Dynamic `InteractionResult$Success(swingSource, itemContext)` fields (`block_use.rs`).
    fn interaction_result_success(&mut self, key: &str) -> Option<(Value, Value)> {
        let _ = key;
        None
    }
    /// Dynamic `InteractionResult$ItemContext(wasItemInteraction, heldItemTransformedTo)` fields.
    fn interaction_item_context(&mut self, key: &str) -> Option<(bool, Value)> {
        let _ = key;
        None
    }
    /// The key and value a host `Map.Entry` holds now (`host_map_entry.rs`);
    /// `None` where this context cannot read the host's table or the entry's
    /// contents are unknown (the caller counts).
    fn map_entry_parts(&mut self, value: &Value) -> Option<(Value, Value)> {
        let _ = value;
        None
    }
    /// The handle key a jar's own `BlockPos`/`LevelResource` has
    /// (`jar_server_values.rs`): `None` for any other value or where this
    /// context cannot read jar objects' fields, `Some(None)` where its
    /// fields are not known (the caller counts).
    fn server_value_key(&mut self, value: &Value) -> Option<Option<String>> {
        let _ = value;
        None
    }
    /// The `(msb, lsb)` of a jar's `new UUID(msb, lsb)` object
    /// (`host_jdk_value.rs`); `None` where this context cannot read the
    /// host's table or the object is no constructed UUID (the caller counts).
    fn uuid_bits(&mut self, value: &Value) -> Option<(i64, i64)> {
        let _ = value;
        None
    }
    /// The canonical type a jar's `new com.google.gson.reflect.TypeToken<T>() {}` holds
    /// (`gson_type_token.rs`); `None` where this context cannot read jar objects' fields.
    fn gson_token_type(&mut self, value: &Value) -> Option<Value> {
        let _ = value;
        None
    }
    /// The type a jar's `new com.google.common.reflect.TypeToken<T>() {}` captured
    /// (`guava_model.rs`); `None` where this context cannot read jar objects' fields.
    fn guava_token_type(&mut self, value: &Value) -> Option<Value> {
        let _ = value;
        None
    }
}

/// `toString()` of a handle.
pub(crate) type ToStringFn = fn(&HostRef, &mut dyn Nested) -> Result<Option<String>, NativeError>;
/// `hashCode()` of a handle.
pub(crate) type HashCodeFn = fn(&HostRef, &mut dyn Nested) -> Result<Option<i32>, NativeError>;
/// `handle.equals(other)`.
pub(crate) type EqualsFn =
    fn(&HostRef, &Value, &mut dyn Nested) -> Result<Option<bool>, NativeError>;
/// `handle instanceof wanted` (`wanted` an internal class name), asking
/// `hierarchy` about classes; `None` when the hierarchy cannot tell (the
/// caller counts the check).
pub(crate) type InstanceOfFn = fn(&HostRef, &str, &dyn ClassHierarchy) -> Option<bool>;
/// Whether a handle means the same in another jar's runtime (NeoForge IMC):
/// `crosses` answers for a held value.
pub(crate) type CrossesFn = fn(&HostRef, &dyn Fn(&Value) -> bool) -> bool;
/// `handle.compareTo(other)` (`Comparable`); `None` when it is unknown here
/// (the caller counts it).
pub(crate) type CompareToFn =
    fn(&HostRef, &Value, &mut dyn Nested) -> Result<Option<i32>, NativeError>;

/// The class hierarchy a kind's `instance_of` reads: the JDK's supertypes,
/// and in the runtime the jar's own classes (a jar object's superclasses and
/// interfaces, a Mixin's added interface), which a family kind needs.
pub(crate) trait ClassHierarchy {
    /// Whether an object of class `class` is a `wanted` (internal names).
    /// `Some(false)` only when proved; `None` when unknown (a class whose
    /// chain leaves what is known).
    fn is_instance(&self, class: &str, wanted: &str) -> Option<bool>;

    /// Whether `class` is an interface; `None` when unknown.
    fn is_interface(&self, class: &str) -> Option<bool> {
        crate::runtime::jdk_closure::class(class).map(|row| row.is_interface)
    }

    /// The interfaces a held class or interface declares directly
    /// (`getInterfaces()`), `None` when the class is not held: a lambda's
    /// `instanceof` walks its functional interface's superinterfaces with it
    /// (`callback_marker.rs`).
    fn declared_interfaces(&self, _class: &str) -> Option<Vec<String>> {
        None
    }

    /// What the host's own description of the object keyed `key` says about `wanted` (a
    /// game-hook firing's objects, `game_hooks.rs`); `None` when it describes none.
    fn described_instance_of(&self, _key: &str, _wanted: &str) -> Option<bool> {
        None
    }

    /// Whether this launch's Mixins may give a `VoxelShape` another class than 26.3's
    /// (`voxel_shape_gate.rs`).
    fn shape_classes_replaced(&self) -> bool {
        false
    }
}

/// The JDK's own hierarchy, for a caller with no runtime: a JDK class never
/// extends or implements a jar type.
pub(crate) struct JdkHierarchy;

impl ClassHierarchy for JdkHierarchy {
    /// `true` from the JDK models' supertypes; `false` only when proved: a
    /// class of Java 25's table lacks `wanted`, `wanted` is a final JDK class
    /// other than `class`, or a JDK class against a type outside every system
    /// module's packages (the loaders that define JDK classes cannot see a
    /// jar's or a game's). Unknown otherwise.
    fn is_instance(&self, class: &str, wanted: &str) -> Option<bool> {
        if wanted == "java/lang/Object"
            || class == wanted
            || crate::runtime::jdk_model::class_instance_of(class, wanted)
        {
            return Some(true);
        }
        if let Some((_, supertypes)) = jdk_closed(class) {
            return Some(supertypes.contains(&wanted));
        }
        if exact_class_rules_out(class, wanted) {
            return Some(false);
        }
        let jdk = crate::runtime::jdk_closure::in_jdk_package;
        (jdk(class) && !jdk(wanted)).then_some(false)
    }
}

/// A kind's `Object` methods, as the JDK class implements them, and the other
/// per-kind behaviour a shared caller needs.
pub(crate) struct Methods {
    pub(crate) to_string: ToStringFn,
    pub(crate) hash_code: HashCodeFn,
    pub(crate) equals: EqualsFn,
    pub(crate) instance_of: InstanceOfFn,
    pub(crate) crosses_jars: CrossesFn,
    /// Natural order, for a kind whose class is `Comparable`: every caller of
    /// `compareTo` (a direct call, a sort, a `TreeMap`, `sorted()`) reaches
    /// it. `None` for a kind that is not `Comparable`, or not modelled: the
    /// caller counts the comparison.
    pub(crate) compare_to: Option<CompareToFn>,
}

/// Facts about a class *name* a family kind answers for (no handle, no key): the class a handle's
/// `getClass()` returns, an `ldc` of it, or a supertype in its family. A `FromKey` kind whose
/// class names the reflective `Class` surface can reach has one ([`CLASS_SIDES`]); a `Fixed` kind
/// is found by [`HostKind::of_class`], an `Unknown` one never (its declared types are not its
/// class).
///
/// Two rules every row keeps: **a class file the run holds wins** (a jar's own copy of an owned
/// class answers from that file: the runtime asks `Runtime::owned_class_side`, which defers to
/// it), and **one owner per name** (no two rows, nor a row and a fixed class, own one name: checked
/// over every row by a unit test, and by `owning_class` in debug builds).
pub(crate) struct ClassSide {
    /// Whether this kind answers for the class name `class` (its handles' classes and their
    /// family's supertypes). No two kinds own one class.
    pub(crate) owns: fn(&str) -> bool,
    /// `class instanceof wanted` (a subtype check: `Class.isAssignableFrom`, a class walk), the
    /// row's own rule; `None` = counted.
    pub(crate) instance_of: InstanceOfClassFn,
    /// The direct superclass, when known exactly; `None` = counted.
    pub(crate) superclass: fn(&str) -> Option<String>,
    /// Whether `class` is an interface, when known; `None` = counted.
    pub(crate) is_interface: fn(&str) -> Option<bool>,
    /// Every class name `owns` accepts (its family's table), so that "one owner per name" can be
    /// checked over every row (read by host_ref's unit test, not at run time).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) classes: fn() -> Vec<String>,
}

/// [`ClassSide::instance_of`].
pub(crate) type InstanceOfClassFn = fn(&str, &str, &dyn ClassHierarchy) -> Option<bool>;

/// The kinds with a [`ClassSide`], in `KINDS` order.
const CLASS_SIDES: &[(HostKind, &ClassSide)] = &[
    (
        HostKind::GsonType,
        &crate::runtime::host_gson_type::GSON_TYPE_CLASS_SIDE,
    ),
    (
        HostKind::GsonTypeToken,
        &crate::runtime::host_gson_type::TOKEN_CLASS_SIDE,
    ),
    (HostKind::DfuPair, &crate::runtime::host_codec::PAIR_CLASS_SIDE),
    (
        HostKind::PayloadTypeAndCodec,
        &crate::runtime::host_fabric_runtime::PAYLOAD_TYPE_AND_CODEC_CLASS_SIDE,
    ),
    (
        HostKind::GameEvent,
        &crate::runtime::host_game_event::EVENT_CLASS_SIDE,
    ),
    (HostKind::ParticleType, &PARTICLE_TYPE_CLASS_SIDE),
    (
        HostKind::LifecycleEvent,
        &crate::runtime::host_game_event::LIFECYCLE_CLASS_SIDE,
    ),
    (
        HostKind::AttachmentType,
        &crate::runtime::host_attachment::TYPE_CLASS_SIDE,
    ),
    (
        HostKind::AttachmentBuilder,
        &crate::runtime::host_attachment::BUILDER_CLASS_SIDE,
    ),
    (
        HostKind::FabricEnvType,
        &crate::runtime::host_fabric_runtime::ENV_TYPE_CLASS_SIDE,
    ),
    (
        HostKind::Component,
        &crate::runtime::host_component::COMPONENT_CLASS_SIDE,
    ),
    (
        HostKind::FormattingStyle,
        &crate::runtime::host_gson::STYLE_CLASS_SIDE,
    ),
    (
        HostKind::TypeToken,
        &crate::runtime::host_type_token::TOKEN_CLASS_SIDE,
    ),
    (
        HostKind::OpaqueCodec,
        &crate::runtime::host_codec::OPAQUE_CODEC_CLASS_SIDE,
    ),
    (
        HostKind::StreamCodec,
        &crate::runtime::stream_codec::STREAM_CODEC_CLASS_SIDE,
    ),
    (
        HostKind::Registry,
        &crate::runtime::host_registry::REGISTRY_CLASS_SIDE,
    ),
    (
        HostKind::LoaderSingleton,
        &crate::runtime::host_service::LOADER_SINGLETON_CLASS_SIDE,
    ),
    (HostKind::RandomSource, &crate::runtime::random_source::CLASS_SIDE),
    (
        HostKind::TooltipFlagDefault,
        &crate::runtime::client_surface::TOOLTIP_FLAG_DEFAULT_CLASS_SIDE,
    ),
    (
        HostKind::CommonsFraction,
        &crate::runtime::commons_fraction::CLASS_SIDE,
    ),
];

/// One row of the kind table.
struct KindInfo {
    kind: HostKind,
    /// The tag in a handle's text form (`h<tag>:<key>`); unique per kind.
    tag: &'static str,
    class: ClassRule,
    /// Whether two handles with this key are one object.
    canonical: fn(&str) -> bool,
    methods: &'static Methods,
}

/// The canonical predicate of a kind whose empty key is its singleton
/// (`Optional.empty()`) and whose other keys are values.
pub(crate) fn canonical_when_empty(key: &str) -> bool {
    key.is_empty()
}

/// The canonical predicate of a kind with one object per key.
pub(crate) fn always_canonical(_key: &str) -> bool {
    true
}

/// The canonical predicate of a kind whose every object is a fresh value.
pub(crate) fn never_canonical(_key: &str) -> bool {
    false
}

/// [`InstanceOfFn`] for a kind whose class is all it is: the class and its
/// supertypes, as `hierarchy` knows them. For a [`ClassRule::Unknown`] kind:
/// `true` for a supertype of a declared type; `false` only where
/// [`proves_not_instance`] proves a declared type rules `wanted` out; unknown
/// (counted) otherwise.
pub(crate) fn instance_of_class(
    handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    if handle.kind() == HostKind::GuavaMultimap {
        let class = handle.class()?;
        let list = class.ends_with("$WrappedList") || class.ends_with("$RandomAccessWrappedList");
        let set = class.ends_with("$WrappedSet")
            || class.ends_with("$KeySet")
            || class.ends_with("$SimpleEntrySet");
        let collection = list
            || set
            || class.ends_with("$Values")
            || class == "com/google/common/collect/AbstractMultimap$Values";
        let map = class.ends_with("$AsMap");
        let multimap = matches!(
            class,
            "com/google/common/collect/ArrayListMultimap"
                | "com/google/common/collect/HashMultimap"
                | "com/google/common/collect/LinkedHashMultimap"
                | "com/google/common/collect/Synchronized$SynchronizedMultimap"
                | "com/google/common/collect/Synchronized$SynchronizedListMultimap"
        );
        let list_multimap = matches!(
            class,
            "com/google/common/collect/ArrayListMultimap"
                | "com/google/common/collect/Synchronized$SynchronizedListMultimap"
        );
        let set_multimap = matches!(
            class,
            "com/google/common/collect/HashMultimap"
                | "com/google/common/collect/LinkedHashMultimap"
                | "com/google/common/collect/Synchronized$SynchronizedMultimap"
        );
        if wanted == "java/lang/Object" {
            return Some(true);
        }
        if wanted == "java/util/Collection" {
            return Some(collection);
        }
        if wanted == "java/util/List" {
            return Some(list);
        }
        if wanted == "java/util/Set" {
            return Some(set);
        }
        if wanted == "java/util/Map" {
            return Some(map);
        }
        if wanted == "com/google/common/collect/Multimap" {
            return Some(multimap);
        }
        if wanted == "com/google/common/collect/ListMultimap" {
            return Some(list_multimap);
        }
        if wanted == "com/google/common/collect/SetMultimap" {
            return Some(set_multimap);
        }
        if wanted == "java/util/RandomAccess" {
            return Some(class.ends_with("$RandomAccessWrappedList"));
        }
    }
    let declared = match handle.kind.info().class {
        ClassRule::Unknown { declared } => declared(handle.key()),
        ClassRule::MaybeFromKey { declared, .. } => {
            if let Some(exact) = handle.class()
                && hierarchy.is_instance(exact, wanted) == Some(true)
            {
                return Some(true);
            }
            declared(handle.key())
        }
        _ => return hierarchy.is_instance(handle.class()?, wanted),
    };
    if wanted == "java/lang/Object"
        || declared
            .iter()
            .any(|class| hierarchy.is_instance(class, wanted) == Some(true))
    {
        return Some(true);
    }
    // The host's description of this very object (a hook firing's `LivingEntity`, a
    // `DedicatedServer`, a Mixin-added interface): a `yes` it names. Only a game
    // object is described, and only by its kind and key together: another kind's key
    // can spell a game object's (a mod version `"game/server"`), and is no game
    // object (#246's re-check B4).
    if crate::runtime::game_object::is_game_kind(handle.kind)
        && hierarchy.described_instance_of(handle.key(), wanted) == Some(true)
    {
        return Some(true);
    }
    // The object is a `declared`; `wanted` is final and provably not one, so
    // the object cannot be a `wanted`.
    declared
        .iter()
        .any(|class| proves_not_instance(wanted, class))
        .then_some(false)
}

fn particle_identity_equals(
    handle: &HostRef,
    other: &Value,
    _nested: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) => handle.same_object(other),
        _ => Some(false),
    })
}

pub(crate) const PARTICLE_TYPE: &str = "net/minecraft/core/particles/ParticleType";
pub(crate) const SIMPLE_PARTICLE_TYPE: &str = "net/minecraft/core/particles/SimpleParticleType";
const PARTICLE_OPTIONS: &str = "net/minecraft/core/particles/ParticleOptions";
pub(crate) const FABRIC_SIMPLE_PARTICLE_TYPE: &str =
    "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes$1";
const FABRIC_COMPLEX_PARTICLE_TYPE: &str =
    "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes$2";
const FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE: &str =
    "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes$3";

fn particle_type_class(key: &str) -> &'static str {
    if key.starts_with("simple/") {
        FABRIC_SIMPLE_PARTICLE_TYPE
    } else if key.starts_with("complex-function/") {
        FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE
    } else {
        FABRIC_COMPLEX_PARTICLE_TYPE
    }
}

fn particle_type_instance_of(
    handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    particle_class_instance_of(particle_type_class(handle.key()), wanted, hierarchy)
}

fn particle_class_instance_of(
    class: &str,
    wanted: &str,
    _hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    if wanted == "java/lang/Object" {
        return Some(true);
    }
    Some(match class {
        FABRIC_SIMPLE_PARTICLE_TYPE => matches!(
            wanted,
            FABRIC_SIMPLE_PARTICLE_TYPE | SIMPLE_PARTICLE_TYPE | PARTICLE_TYPE | PARTICLE_OPTIONS
        ),
        FABRIC_COMPLEX_PARTICLE_TYPE | FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE => {
            matches!(wanted, PARTICLE_TYPE)
        }
        SIMPLE_PARTICLE_TYPE => matches!(
            wanted,
            SIMPLE_PARTICLE_TYPE | PARTICLE_TYPE | PARTICLE_OPTIONS
        ),
        PARTICLE_TYPE => wanted == PARTICLE_TYPE,
        _ => return None,
    })
}

pub(crate) const PARTICLE_TYPE_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: particle_identity_equals,
    instance_of: particle_type_instance_of,
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// The class-side answers for `ParticleType` and `SimpleParticleType`.
pub(crate) const PARTICLE_TYPE_CLASS_SIDE: ClassSide = ClassSide {
    owns: |class| {
        matches!(
            class,
            PARTICLE_TYPE
                | SIMPLE_PARTICLE_TYPE
                | FABRIC_SIMPLE_PARTICLE_TYPE
                | FABRIC_COMPLEX_PARTICLE_TYPE
                | FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE
        )
    },
    instance_of: particle_class_instance_of,
    superclass: |class| match class {
        FABRIC_SIMPLE_PARTICLE_TYPE => Some(SIMPLE_PARTICLE_TYPE.to_owned()),
        FABRIC_COMPLEX_PARTICLE_TYPE | FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE => {
            Some(PARTICLE_TYPE.to_owned())
        }
        SIMPLE_PARTICLE_TYPE => Some(PARTICLE_TYPE.to_owned()),
        PARTICLE_TYPE => Some("java/lang/Object".to_owned()),
        _ => None,
    },
    is_interface: |class| {
        matches!(
            class,
            PARTICLE_TYPE
                | SIMPLE_PARTICLE_TYPE
                | FABRIC_SIMPLE_PARTICLE_TYPE
                | FABRIC_COMPLEX_PARTICLE_TYPE
                | FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE
        )
        .then_some(false)
    },
    classes: || {
        vec![
            PARTICLE_TYPE.to_owned(),
            SIMPLE_PARTICLE_TYPE.to_owned(),
            FABRIC_SIMPLE_PARTICLE_TYPE.to_owned(),
            FABRIC_COMPLEX_PARTICLE_TYPE.to_owned(),
            FABRIC_COMPLEX_FUNCTION_PARTICLE_TYPE.to_owned(),
        ]
    },
};

fn debug_profiles_map_class(_key: &str) -> &'static str {
    "java/util/ImmutableCollections$MapN"
}

fn debug_profiles_equals(
    _handle: &HostRef,
    _other: &Value,
    _nested: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(None)
}

pub(crate) const DEBUG_PROFILES_MAP_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: debug_profiles_equals,
    instance_of: instance_of_class,
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// Every kind: its tag, its class, its identity, its methods.
const KINDS: &[KindInfo] = &[
    KindInfo {
        kind: HostKind::Optional,
        tag: "opt",
        class: ClassRule::Fixed("java/util/Optional"),
        canonical: canonical_when_empty,
        methods: &crate::runtime::host_optional::OPTIONAL,
    },
    KindInfo {
        kind: HostKind::OptionalInt,
        tag: "opti",
        class: ClassRule::Fixed("java/util/OptionalInt"),
        canonical: canonical_when_empty,
        methods: &crate::runtime::host_optional::OPTIONAL_INT,
    },
    KindInfo {
        kind: HostKind::OptionalLong,
        tag: "optl",
        class: ClassRule::Fixed("java/util/OptionalLong"),
        canonical: canonical_when_empty,
        methods: &crate::runtime::host_optional::OPTIONAL_LONG,
    },
    KindInfo {
        kind: HostKind::OptionalDouble,
        tag: "optd",
        class: ClassRule::Fixed("java/util/OptionalDouble"),
        canonical: canonical_when_empty,
        methods: &crate::runtime::host_optional::OPTIONAL_DOUBLE,
    },
    KindInfo {
        kind: HostKind::Path,
        tag: "path",
        class: ClassRule::Fixed("sun/nio/fs/UnixPath"),
        canonical: never_canonical,
        methods: &crate::runtime::host_path::PATH,
    },
    KindInfo {
        kind: HostKind::FmlPath,
        tag: "fmlp",
        class: ClassRule::Fixed(crate::runtime::host_path::FML_PATHS_CLASS),
        canonical: always_canonical,
        methods: &crate::runtime::host_path::FML_PATHS,
    },
    KindInfo {
        kind: HostKind::WatchKind,
        tag: "wkind",
        class: ClassRule::Fixed("java/nio/file/StandardWatchEventKinds$StdWatchEventKind"),
        canonical: always_canonical,
        methods: &crate::runtime::host_watch::WATCH_KIND,
    },
    KindInfo {
        kind: HostKind::WatchService,
        tag: "wsvc",
        class: ClassRule::Fixed("sun/nio/fs/LinuxWatchService"),
        canonical: always_canonical,
        methods: &crate::runtime::host_watch::WATCH_OBJECT,
    },
    KindInfo {
        kind: HostKind::WatchKey,
        tag: "wkey",
        class: ClassRule::Fixed("sun/nio/fs/LinuxWatchService$LinuxWatchKey"),
        canonical: always_canonical,
        methods: &crate::runtime::host_watch::WATCH_OBJECT,
    },
    KindInfo {
        kind: HostKind::WatchEvent,
        tag: "wevt",
        class: ClassRule::Fixed("sun/nio/fs/AbstractWatchKey$Event"),
        canonical: always_canonical,
        methods: &crate::runtime::host_watch::WATCH_OBJECT,
    },
    KindInfo {
        kind: HostKind::ReflectField,
        tag: "rfld",
        class: ClassRule::Fixed(crate::runtime::host_reflect::FIELD),
        canonical: crate::runtime::host_reflect::field_canonical,
        methods: &crate::runtime::host_reflect::MEMBER_METHODS,
    },
    KindInfo {
        kind: HostKind::ReflectMethod,
        tag: "rmth",
        class: ClassRule::Fixed(crate::runtime::host_reflect::METHOD),
        canonical: never_canonical,
        methods: &crate::runtime::host_reflect::MEMBER_METHODS,
    },
    KindInfo {
        kind: HostKind::ReflectConstructor,
        tag: "rctr",
        class: ClassRule::Fixed(crate::runtime::host_reflect::CONSTRUCTOR),
        canonical: never_canonical,
        methods: &crate::runtime::host_reflect::MEMBER_METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgeBus,
        tag: "nfbus",
        class: ClassRule::FromKey(crate::runtime::host_events::neoforge_bus_class),
        canonical: crate::runtime::host_events::bus_canonical,
        methods: &crate::runtime::host_events::NEOFORGE_BUS_METHODS,
    },
    KindInfo {
        kind: HostKind::ForgeBus,
        tag: "fgbus",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_events::forge_bus_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricEvent,
        tag: "fevt",
        class: ClassRule::FromKey(crate::runtime::host_events::fabric_event_class),
        canonical: always_canonical,
        methods: &crate::runtime::host_events::FABRIC_EVENT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricInvoker,
        tag: "finv",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_events::no_types,
        },
        // `register` builds a new invoker: two reads are not provably one.
        canonical: never_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::ImcMessage,
        tag: "imcm",
        class: ClassRule::FromKey(crate::runtime::host_events::imc_message_class),
        canonical: always_canonical,
        methods: &crate::runtime::host_events::IMC_MESSAGE_METHODS,
    },
    KindInfo {
        kind: HostKind::ImcSupplier,
        tag: "imcs",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_events::supplier_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::DeferredWork,
        tag: "nfdw",
        class: ClassRule::FromKey(crate::runtime::host_events::future_class),
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DEFERRED_WORK_METHODS,
    },
    KindInfo {
        kind: HostKind::PostedEvent,
        tag: "pev",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_events::posted_event_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::Identifier,
        tag: "id",
        class: ClassRule::Fixed(crate::runtime::host_ids::IDENTIFIER),
        // Not interned: two `Identifier.parse("a:x")` are two objects.
        canonical: never_canonical,
        methods: &crate::runtime::host_ids::IDENTIFIER_METHODS,
    },
    KindInfo {
        kind: HostKind::ResourceKey,
        tag: "rk",
        class: ClassRule::Fixed(crate::runtime::host_ids::RESOURCE_KEY),
        // Interned by `ResourceKey.create` (`host_ids.rs`).
        canonical: always_canonical,
        methods: &crate::runtime::host_ids::RESOURCE_KEY_METHODS,
    },
    KindInfo {
        kind: HostKind::TagKey,
        tag: "tk",
        class: ClassRule::Fixed(crate::runtime::host_ids::TAG_KEY),
        // Interned by `TagKey.create`.
        canonical: always_canonical,
        methods: &crate::runtime::host_ids::TAG_KEY_METHODS,
    },
    KindInfo {
        kind: HostKind::MobEffectCategory,
        tag: "mec",
        class: ClassRule::Fixed(crate::runtime::vanilla_values::MOB_EFFECT_CATEGORY),
        canonical: always_canonical,
        methods: &crate::runtime::vanilla_values::MOB_EFFECT_CATEGORY_METHODS,
    },
    KindInfo {
        kind: HostKind::RangedAttribute,
        tag: "rattr",
        class: ClassRule::Fixed(crate::runtime::vanilla_values::RANGED_ATTRIBUTE),
        canonical: never_canonical,
        methods: &crate::runtime::vanilla_values::RANGED_ATTRIBUTE_METHODS,
    },
    KindInfo {
        kind: HostKind::VoxelShape,
        tag: "vshp",
        class: ClassRule::FromKey(crate::runtime::voxel_shape::voxel_shape_class),
        canonical: always_canonical,
        methods: &crate::runtime::voxel_shape::VOXEL_SHAPE_METHODS,
    },
    KindInfo {
        kind: HostKind::Aabb,
        tag: "aabb",
        class: ClassRule::FromKey(|_| crate::runtime::voxel_shape::AABB),
        canonical: never_canonical,
        methods: &crate::runtime::voxel_shape::AABB_METHODS,
    },
    KindInfo {
        kind: HostKind::BooleanOp,
        tag: "bop",
        class: ClassRule::Unknown {
            declared: crate::runtime::voxel_shape::boolean_op_declared_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::voxel_shape::BOOLEAN_OP_METHODS,
    },
    KindInfo {
        kind: HostKind::DefaultDrops,
        tag: "ddrop",
        class: ClassRule::Unknown {
            declared: crate::runtime::default_drops::declared_types,
        },
        // One lambda that captures nothing: its call site makes one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::CollisionContext,
        tag: "cctx",
        class: ClassRule::FromKey(|_| crate::runtime::voxel_shape::EMPTY_COLLISION_CONTEXT),
        canonical: always_canonical,
        methods: &crate::runtime::voxel_shape::COLLISION_CONTEXT_METHODS,
    },
    KindInfo {
        kind: HostKind::BlockItemId,
        tag: "bii",
        class: ClassRule::Fixed(crate::runtime::host_ids::BLOCK_ITEM_ID),
        canonical: never_canonical,
        methods: &crate::runtime::host_ids::BLOCK_ITEM_ID_METHODS,
    },
    KindInfo {
        kind: HostKind::MethodType,
        tag: "mtype",
        class: ClassRule::Fixed(crate::runtime::host_invoke::METHOD_TYPE),
        // Java interns method types: one object per descriptor.
        canonical: always_canonical,
        methods: &crate::runtime::host_invoke::METHOD_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::MethodHandlesLookup,
        tag: "mhlk",
        class: ClassRule::Fixed(crate::runtime::host_invoke::LOOKUP),
        canonical: crate::runtime::host_invoke::lookup_canonical,
        methods: &crate::runtime::host_invoke::LOOKUP_METHODS,
    },
    KindInfo {
        kind: HostKind::MethodHandle,
        tag: "mh",
        // `DirectMethodHandle`, `BoundMethodHandle$Species_LL`, …: a
        // `MethodHandle` of a class the runtime does not know.
        class: ClassRule::Unknown {
            declared: crate::runtime::method_handles::handle_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::method_handles::HANDLE_METHODS,
    },
    KindInfo {
        kind: HostKind::CallSite,
        tag: "csite",
        // Java 25's metafactory returns a plain `ConstantCallSite`. `FromKey`
        // keeps that exact class off `HostKind::of_class`, since a jar may
        // extend `ConstantCallSite`.
        class: ClassRule::FromKey(crate::runtime::method_handles::call_site_class),
        canonical: never_canonical,
        methods: &crate::runtime::method_handles::CALL_SITE_METHODS,
    },
    KindInfo {
        kind: HostKind::Array,
        tag: "arr",
        class: ClassRule::FromKey(crate::runtime::host_array::class_of_key),
        canonical: crate::runtime::host_array::canonical,
        methods: &crate::runtime::host_array::ARRAY,
    },
    KindInfo {
        kind: HostKind::ColorCollection,
        tag: "colors",
        class: ClassRule::Fixed(crate::runtime::color_collection::OWNER),
        // One key per collection the runtime built.
        canonical: always_canonical,
        methods: &crate::runtime::color_collection::COLOR_COLLECTION,
    },
    KindInfo {
        kind: HostKind::UnknownArray,
        tag: "arru",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_array::surely,
        },
        // One key stands for every array such a call returned.
        canonical: never_canonical,
        methods: &crate::runtime::host_array::ARRAY,
    },
    KindInfo {
        kind: HostKind::Registry,
        tag: "reg",
        // Exact implementation class when proven (`MappedRegistry`,
        // `DefaultedMappedRegistry`), unknown (`None`) for `ONLY_REGISTRY`.
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::host_registry::registry_class,
            declared: crate::runtime::host_registry::registry_types,
        },
        // One registry per registry key.
        canonical: always_canonical,
        methods: &crate::runtime::host_registry::REGISTRY_METHODS,
    },
    KindInfo {
        kind: HostKind::Holder,
        tag: "hold",
        // `DeferredHolder` has subclasses (`DeferredItem`, `DeferredBlock`).
        class: ClassRule::Unknown {
            declared: crate::runtime::host_registry::holder_types,
        },
        // One holder per `register` call: the serial names one allocation.
        canonical: always_canonical,
        methods: &crate::runtime::host_registry::HOLDER_METHODS,
    },
    KindInfo {
        kind: HostKind::RegistryHolder,
        tag: "rhold",
        class: ClassRule::Fixed("net/minecraft/core/Holder$Reference"),
        canonical: always_canonical,
        methods: &crate::runtime::host_registry_holder::METHODS,
    },
    KindInfo {
        kind: HostKind::DirectHolder,
        tag: "dhold",
        class: ClassRule::Fixed("net/minecraft/core/Holder$Direct"),
        canonical: never_canonical,
        methods: &crate::runtime::host_registry_holder::DIRECT_METHODS,
    },
    KindInfo {
        kind: HostKind::Registered,
        tag: "rgd",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_registry::no_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_registry::REGISTERED_METHODS,
    },
    KindInfo {
        kind: HostKind::RegistryBuilder,
        tag: "frb",
        // A final class (fabric-registry-sync 8.0.4).
        class: ClassRule::Fixed(crate::runtime::fabric_registry::BUILDER),
        // `create(key)` twice is two builders for one registry.
        canonical: never_canonical,
        methods: &crate::runtime::host_registry::BUILDER_METHODS,
    },
    KindInfo {
        kind: HostKind::DeferredRegister,
        tag: "dreg",
        // `create` makes exactly its class (`new DeferredRegister(..)`, 26.3.0.101), but this
        // model has no `Class` surface for NeoForge's classes (simple name, superclass,
        // `isAssignableFrom`), so `getClass()` stays counted (#244 review B1); `instanceof`
        // answers from the class the key names.
        class: ClassRule::Unknown {
            declared: crate::runtime::host_deferred_register::declared_types,
        },
        // A serial per `create` call: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_deferred_register::REGISTER_METHODS,
    },
    KindInfo {
        kind: HostKind::GameEvent,
        tag: "gev",
        class: ClassRule::FromKey(crate::runtime::host_game_event::game_event_class),
        // A key holds a serial minted once per firing and class: one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_game_event::GAME_EVENT,
    },
    KindInfo {
        kind: HostKind::LifecycleEvent,
        tag: "lev",
        class: ClassRule::FromKey(crate::runtime::host_game_event::lifecycle_class),
        // A stage posts one event per container.
        canonical: always_canonical,
        methods: &crate::runtime::host_game_event::LIFECYCLE_EVENT,
    },
    KindInfo {
        kind: HostKind::AutoConfigHolder,
        tag: "acfg",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_config::auto_config_types,
        },
        // One holder per config class: `AutoConfig` keeps them in a map.
        canonical: always_canonical,
        methods: &crate::runtime::host_config::CONFIG_METHODS,
    },
    KindInfo {
        kind: HostKind::YaclHandler,
        tag: "yhnd",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_config::yacl_handler_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_config::CONFIG_METHODS,
    },
    KindInfo {
        kind: HostKind::YaclBuilder,
        tag: "ybld",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_config::yacl_builder_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_config::CONFIG_METHODS,
    },
    KindInfo {
        kind: HostKind::ConfiglibBuilder,
        tag: "clbld",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_config::configlib_builder_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_config::CONFIG_METHODS,
    },
    KindInfo {
        kind: HostKind::ConfiglibValue,
        tag: "clval",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_config::configlib_value_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_config::CONFIG_METHODS,
    },
    KindInfo {
        kind: HostKind::CallbackInfo,
        tag: "mci",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_mixin::callback_info_types,
        },
        // A new object per injector per call of the target; one key per
        // injector.
        canonical: never_canonical,
        methods: &crate::runtime::host_mixin::CALLBACK_INFO_METHODS,
    },
    KindInfo {
        kind: HostKind::MixinClassNode,
        tag: "mcn",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_mixin::class_node_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::host_mixin::MIXIN_METHODS,
    },
    KindInfo {
        kind: HostKind::MixinInfo,
        tag: "mmi",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_mixin::mixin_info_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::host_mixin::MIXIN_METHODS,
    },
    KindInfo {
        kind: HostKind::MixinEnvironment,
        tag: "menv",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_mixin::environment_types,
        },
        // One per phase: the current and the default may differ.
        canonical: never_canonical,
        methods: &crate::runtime::host_mixin::MIXIN_METHODS,
    },
    KindInfo {
        kind: HostKind::MixinSide,
        tag: "mside",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_mixin::side_types,
        },
        // An enum constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_mixin::SIDE_METHODS,
    },
    KindInfo {
        kind: HostKind::Executor,
        tag: "exe",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_executors::executor_types,
        },
        // One per `Executors.newX()` call.
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::ExecutorFuture,
        tag: "fut",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_executors::future_types,
        },
        // One per `submit`/`schedule`.
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::ExecutorCallable,
        tag: "xcall",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_executors::callable_types,
        },
        // A fresh `RunnableAdapter` per call: equal keys may be two objects.
        canonical: never_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::ThreadFactory,
        tag: "tfac",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_executors::thread_factory_types,
        },
        // One per `defaultThreadFactory()` call.
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::Base64Encoder,
        tag: "b64enc",
        class: ClassRule::Unknown {
            declared: crate::runtime::jdk_base64::encoder_types,
        },
        // One per key: the three shared encoders have their own keys, every other encoder
        // is allocated per call.
        canonical: always_canonical,
        methods: &crate::runtime::jdk_base64::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::Base64Decoder,
        tag: "b64dec",
        class: ClassRule::Unknown {
            declared: crate::runtime::jdk_base64::decoder_types,
        },
        // The three decoders are shared.
        canonical: always_canonical,
        methods: &crate::runtime::jdk_base64::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::ServiceLoader,
        tag: "svl",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_services::loader_types,
        },
        // One per `ServiceLoader.load`.
        canonical: always_canonical,
        methods: &crate::runtime::host_services::LOADER_METHODS,
    },
    KindInfo {
        kind: HostKind::ServiceIterator,
        tag: "svi",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_services::iterator_types,
        },
        // One per `iterator()`.
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::ServiceProvider,
        tag: "svp",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_services::provider_types,
        },
        // Equal keys are equal providers; `reload()` makes new objects.
        canonical: never_canonical,
        methods: &crate::runtime::host_services::PROVIDER_METHODS,
    },
    KindInfo {
        kind: HostKind::GuavaSplitter,
        tag: "gsplit",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_guava::splitter_types,
        },
        // A fresh `Splitter` per `on`.
        canonical: never_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::GuavaJoiner,
        tag: "gjoin",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_guava::joiner_types,
        },
        // A fresh `Joiner` per `on`.
        canonical: never_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::GuavaCacheBuilder,
        tag: "gcb",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_guava::cache_builder_types,
        },
        // One per `newBuilder()`; setters answer it.
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::GuavaCacheLoader,
        tag: "gcl",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_guava::cache_loader_types,
        },
        // A fresh loader per `from`.
        canonical: never_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::GuavaMultimap,
        tag: "gmm",
        class: ClassRule::FromKey(crate::runtime::jar_object::class_of_key),
        canonical: always_canonical,
        methods: &crate::runtime::jar_object::JAR_OBJECT,
    },
    KindInfo {
        kind: HostKind::GuavaTable,
        tag: "gtbl",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_guava::table_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::GuavaCell,
        tag: "gcell",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_guava::cell_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_executors::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::Thread,
        tag: "thr",
        class: ClassRule::FromKey(|_| "java/lang/Thread"),
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk::THREAD,
    },
    KindInfo {
        kind: HostKind::Logger,
        tag: "log",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_jdk::logger_declared,
        },
        canonical: crate::runtime::host_jdk::logger_canonical,
        methods: &crate::runtime::host_jdk::LOGGER,
    },
    KindInfo {
        kind: HostKind::Log4jLevel,
        tag: "l4lvl",
        class: ClassRule::Fixed("org/apache/logging/log4j/Level"),
        canonical: always_canonical,
        methods: &crate::runtime::host_log4j_level::METHODS,
    },
    KindInfo {
        kind: HostKind::Log4jLevelArray,
        tag: "l4arr",
        class: ClassRule::Fixed("[Lorg/apache/logging/log4j/Level;"),
        canonical: never_canonical,
        methods: &crate::runtime::host_array::ARRAY,
    },
    KindInfo {
        kind: HostKind::StackWalker,
        tag: "walker",
        class: ClassRule::Fixed("java/lang/StackWalker"),
        canonical: canonical_when_empty,
        methods: &crate::runtime::host_jdk::STACK_WALKER,
    },
    KindInfo {
        kind: HostKind::StackFrame,
        tag: "frame",
        class: ClassRule::Fixed("java/lang/StackFrameInfo"),
        canonical: never_canonical,
        methods: &crate::runtime::host_jdk::STACK_FRAME,
    },
    KindInfo {
        kind: HostKind::StackTraceElement,
        tag: "ste",
        class: ClassRule::FromKey(|_| "java/lang/StackTraceElement"),
        canonical: never_canonical,
        methods: &crate::runtime::host_jdk::STACK_TRACE_ELEMENT,
    },
    KindInfo {
        kind: HostKind::Module,
        tag: "module",
        class: ClassRule::Fixed("java/lang/Module"),
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk::MODULE,
    },
    KindInfo {
        kind: HostKind::FabricModContainer,
        tag: "fmc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::container_types,
        },
        // `modMap.get(id)`: one container per mod.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::CONTAINER_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricModMetadata,
        tag: "fmm",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::metadata_types,
        },
        // The container's own metadata.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricModDependency,
        tag: "fdep",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::dependency_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricModOrigin,
        tag: "fmo",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::origin_types,
        },
        // The container's own origin.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::ORIGIN_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricModOriginKind,
        tag: "fmok",
        class: ClassRule::Fixed(crate::runtime::mod_origin::ORIGIN_KIND),
        canonical: always_canonical,
        methods: &crate::runtime::mod_origin::KIND_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactMetadata,
        tag: "fxmd",
        // `FromKey`, so the class stays off `HostKind::of_class`: the shim surface owns it.
        class: ClassRule::FromKey(crate::runtime::fabric_exact::metadata_class),
        // `ModContainerImpl.info`: one per container.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::METADATA_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactOrigin,
        tag: "fxmo",
        class: ClassRule::FromKey(crate::runtime::fabric_exact::origin_class),
        // `ModContainerImpl.origin`: one per container.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::ORIGIN_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactCustomValues,
        tag: "fxcv",
        // A JDK class (`Collections$UnmodifiableMap`, or `Collections$EmptyMap` for a
        // built-in), never a shim: it crosses as a carrier of `Map`.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::custom_values_types,
        },
        // `V1ModMetadata.customValues`, a final field: one map per metadata. The built-ins share
        // `Collections.EMPTY_MAP`.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::CUSTOM_VALUES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactProvides,
        tag: "fxpv",
        // A JDK class (`Collections$UnmodifiableCollection`, or `Collections$EmptyList` for a
        // built-in), never a shim: HotSpot's bridge builds the JDK object itself.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::provides_types,
        },
        // `V1ModMetadata.provides`, a final field: one collection per metadata. The built-ins
        // share `Collections.EMPTY_LIST`.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactLicense,
        tag: "fxli",
        // `Collections$UnmodifiableCollection`: HotSpot's bridge builds the JDK object itself.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::provides_types,
        },
        // `V1ModMetadata.license`, a final field: one collection per metadata, never the
        // `provides` one.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactJavaName,
        tag: "fxjn",
        // A JDK `String`, never a shim: HotSpot's bridge answers the JVM's own object.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::java_name_types,
        },
        // `BuiltinModMetadata.name`, a final field of the one `java` built-in.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactRoot,
        tag: "fxrt",
        // JDK objects (`Collections$SingletonList`, `jdk.nio.zipfs.ZipPath`, `Optional`) that
        // HotSpot's bridge builds itself, never a shim.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::root_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactOriginPaths,
        tag: "fxop",
        // A JDK `ArrayList` that HotSpot's bridge keeps, never a shim.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::origin_paths_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactCustomValue,
        tag: "fxc1",
        // Exact `CustomValueImpl$*` shim class, picked from the key's kind tag.
        class: ClassRule::FromKey(crate::runtime::fabric_exact::custom_value_class),
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::METADATA_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactCustomIter,
        tag: "fxci",
        // Real JDK `Collections$UnmodifiableCollection$1` / `UnmodifiableEntrySet$1` built by
        // HotSpot's bridge per call (keyed with a fresh serial).
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::custom_iter_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactAuthors,
        tag: "fxau",
        // `Collections$UnmodifiableCollection`: HotSpot's bridge builds the JDK object itself.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_exact::provides_types,
        },
        // `V1ModMetadata.authors`, a final field: one collection per metadata.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::PROVIDES_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricExactPerson,
        tag: "fxpe",
        class: ClassRule::FromKey(crate::runtime::fabric_exact::person_class),
        // One object per `authors` entry, held by that collection.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_exact::METADATA_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricPerson,
        tag: "fper",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::person_types,
        },
        // The metadata's own `Person`.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricContact,
        tag: "fcon",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::contact_types,
        },
        // The metadata's (or author's) own contact, or the one `EMPTY`.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricCustomValue,
        tag: "fcv",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_loader::custom_value_types,
        },
        // The metadata's own value at the pointer, or one shared constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_loader::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::AttachmentType,
        tag: "natt",
        class: ClassRule::FromKey(crate::runtime::host_attachment::type_class),
        // One serial per allocation.
        canonical: always_canonical,
        methods: &crate::runtime::host_attachment::TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::AttachmentBuilder,
        tag: "nattb",
        class: ClassRule::FromKey(crate::runtime::host_attachment::builder_class),
        canonical: always_canonical,
        methods: &crate::runtime::host_attachment::BUILDER_METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgeModContainer,
        tag: "nfmc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_neoforge_loader::container_types,
        },
        // `indexedMods.get(id)`: one container per mod.
        canonical: always_canonical,
        methods: &crate::runtime::host_neoforge_loader::CONTAINER_METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgeModInfo,
        tag: "nfmi",
        // FML 12.0.12 (`loader-12.0.12.jar`): every `IModInfo` (user mods, `neoforge`, and
        // `minecraft` via `MinecraftModInfo.buildMinecraftModInfo`) is a concrete
        // `net/neoforged/fml/loading/moddiscovery/ModInfo`.
        class: ClassRule::Fixed("net/neoforged/fml/loading/moddiscovery/ModInfo"),
        // The container's final `modInfo` field.
        canonical: always_canonical,
        methods: &crate::runtime::host_neoforge_loader::MOD_INFO_METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgeModFileInfo,
        tag: "nfmf",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_neoforge_loader::mod_file_info_types,
        },
        // `fileById.get(id)`: one per file, keyed by the file.
        canonical: always_canonical,
        methods: &crate::runtime::host_neoforge_loader::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgePayloadRegistrar,
        tag: "nfpr",
        class: ClassRule::Fixed("net/neoforged/neoforge/network/registration/PayloadRegistrar"),
        canonical: never_canonical,
        methods: &crate::runtime::host_service::METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgeConfigType,
        tag: "nfct",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_neoforge_loader::config_type_types,
        },
        // An enum constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_neoforge_loader::CONFIG_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::WorldVersion,
        tag: "wver",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_neoforge_loader::world_version_types,
        },
        // Version records are stored singletons in SharedConstants.
        canonical: always_canonical,
        methods: &crate::runtime::host_neoforge_loader::WORLD_VERSION_METHODS,
    },
    // The command surface (`host_brigadier.rs`). An exact `getClass()` would
    // need a class side for brigadier's classes (#174's `ClassSide`): until
    // one is added, `getClass()` is counted.
    KindInfo {
        kind: HostKind::BrigadierDispatcher,
        tag: "brd",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::dispatcher_types,
        },
        // A reload makes another dispatcher.
        canonical: never_canonical,
        methods: &crate::runtime::host_brigadier::DISPATCHER_METHODS,
    },
    KindInfo {
        kind: HostKind::CommandBuildContext,
        tag: "brbc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::build_context_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::host_brigadier::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::CommandContext,
        tag: "brcc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::context_types,
        },
        // One per run of a command, whose serial the key holds.
        canonical: always_canonical,
        methods: &crate::runtime::host_brigadier::CONTEXT_METHODS,
    },
    KindInfo {
        kind: HostKind::CommandSource,
        tag: "brsrc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::source_types,
        },
        // One per run of a command, whose serial the key holds.
        canonical: always_canonical,
        methods: &crate::runtime::host_brigadier::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::CommandNode,
        tag: "brnode",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::node_types,
        },
        // The arena never reuses an id.
        canonical: always_canonical,
        methods: &crate::runtime::host_brigadier::NODE_METHODS,
    },
    KindInfo {
        kind: HostKind::ArgumentBuilder,
        tag: "brbld",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::builder_types,
        },
        // Builder ids only grow.
        canonical: always_canonical,
        methods: &crate::runtime::host_brigadier::BUILDER_METHODS,
    },
    KindInfo {
        kind: HostKind::ArgumentType,
        tag: "brarg",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::argument_type_types,
        },
        // The arena never reuses an id.
        canonical: always_canonical,
        methods: &crate::runtime::host_brigadier::ARGUMENT_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::CommandPermission,
        tag: "brperm",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_brigadier::permission_types,
        },
        // Several constants and objects share a level.
        canonical: never_canonical,
        methods: &crate::runtime::host_brigadier::STATE_METHODS,
    },
    KindInfo {
        kind: HostKind::CommandRequirement,
        tag: "brreq",
        class: ClassRule::Fixed(crate::runtime::brigadier::PROVIDER_CHECK),
        canonical: never_canonical,
        methods: &crate::runtime::host_brigadier::REQUIREMENT_METHODS,
    },
    KindInfo {
        kind: HostKind::StreamBuilder,
        tag: "sbld",
        class: ClassRule::Fixed("java/util/stream/Streams$StreamBuilderImpl"),
        // The key is a per-runtime number: a handle and its clones are one
        // builder, two equal keys from two runs prove nothing.
        canonical: never_canonical,
        methods: &crate::runtime::stream_pipeline::STREAM_BUILDER,
    },
    KindInfo {
        kind: HostKind::StreamSink,
        tag: "ssnk",
        // The JDK's sink is a stage's own class, which is not modelled: only
        // its declared types are known; `getClass()` and a cast's message are
        // counted.
        class: ClassRule::Unknown {
            declared: crate::runtime::stream_pipeline::sink_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::Collector,
        tag: "coll",
        class: ClassRule::Fixed("java/util/stream/Collectors$CollectorImpl"),
        // Guava's two shared collectors; every other one is its own object.
        canonical: crate::runtime::host_collector::canonical,
        methods: &crate::runtime::stream_pipeline::COLLECTOR_IMPL,
    },
    KindInfo {
        kind: HostKind::Spliterator,
        tag: "splt",
        class: ClassRule::FromKey(crate::runtime::jdk_spliterators::spliterator_class),
        canonical: never_canonical,
        methods: &crate::runtime::jdk_spliterators::JDK_SPLITERATOR,
    },
    KindInfo {
        kind: HostKind::FabricLoaderInstance,
        tag: "fli",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_runtime::loader_types,
        },
        // `FabricLoaderImpl.INSTANCE`.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::EXACT_OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricMappingResolver,
        tag: "fmr",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_runtime::mapping_resolver_types,
        },
        // Made once and kept.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::EXACT_OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricEnvType,
        tag: "fenv",
        // A final enum: its class is exact, with its class side.
        class: ClassRule::FromKey(crate::runtime::host_fabric_runtime::env_type_class),
        // An enum constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::ENV_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricEntrypointContainer,
        tag: "fepc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_runtime::entrypoint_container_types,
        },
        // A new container per entry on every call.
        canonical: never_canonical,
        methods: &crate::runtime::host_fabric_runtime::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricPayloadTypes,
        tag: "fpt",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_runtime::payload_types_types,
        },
        // One of four static constants.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::PayloadTypeAndCodec,
        tag: "ptac",
        class: ClassRule::FromKey(crate::runtime::host_fabric_runtime::payload_type_and_codec_class),
        // Every register/registerLarge call allocates a fresh serial: one serial, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::PAYLOAD_TYPE_AND_CODEC_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricResourceLoader,
        tag: "frl",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_fabric_runtime::resource_loader_types,
        },
        // One per `PackType` (`IMPL_MAP`).
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricModificationPhase,
        tag: "fmp",
        class: ClassRule::Fixed("net/fabricmc/fabric/api/biome/v1/ModificationPhase"),
        canonical: always_canonical,
        methods: &crate::runtime::host_fabric_runtime::OBJECT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricStaticIdentifier,
        tag: "fsi",
        class: ClassRule::FromKey(crate::runtime::host_ids::identifier_class),
        canonical: always_canonical,
        methods: &crate::runtime::host_ids::IDENTIFIER_METHODS,
    },
    KindInfo {
        kind: HostKind::JarObject,
        tag: "obj",
        class: ClassRule::FromKey(crate::runtime::jar_object::class_of_key),
        // `Runtime::new_object` numbers every allocation once.
        canonical: always_canonical,
        methods: &crate::runtime::jar_object::JAR_OBJECT,
    },
    KindInfo {
        kind: HostKind::Writer,
        tag: "wrtr",
        class: ClassRule::FromKey(crate::runtime::jar_object::class_of_key),
        canonical: always_canonical,
        methods: &crate::runtime::jar_object::JAR_OBJECT,
    },
    KindInfo {
        kind: HostKind::Class,
        tag: "cls",
        // `FromKey`, not `Fixed`, until #156 P13c: a fixed class's objects are
        // only its handles (`checkcast` throws for anything else), and until
        // then a `Class` may still be class-marker text.
        class: ClassRule::FromKey(crate::runtime::host_class::class_of_class),
        // One `Class` per name in a run (`class_precedence`, #124).
        canonical: always_canonical,
        methods: &crate::runtime::host_class::CLASS_METHODS,
    },
    KindInfo {
        kind: HostKind::AnnotationProxy,
        tag: "anpr",
        class: ClassRule::FromKey(crate::runtime::annotation_proxy::class_of_key),
        canonical: always_canonical,
        methods: &crate::runtime::annotation_proxy::METHODS,
    },
    KindInfo {
        kind: HostKind::Component,
        tag: "comp",
        class: ClassRule::FromKey(crate::runtime::host_component::component_class),
        // A serial per allocation: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_component::COMPONENT_METHODS,
    },
    KindInfo {
        kind: HostKind::DfuPair,
        tag: "dpair",
        class: ClassRule::FromKey(crate::runtime::host_codec::pair_class),
        // A serial per allocation: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_codec::PAIR_METHODS,
    },
    KindInfo {
        kind: HostKind::DfuEither,
        tag: "deither",
        class: ClassRule::Unknown {
            declared: crate::runtime::dfu_either::either_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::dfu_either::EITHER_METHODS,
    },
    KindInfo {
        kind: HostKind::OpaqueCodec,
        tag: "ocdc",
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::host_codec::opaque_codec_class,
            declared: crate::runtime::host_codec::opaque_codec_types,
        },
        // A static field's codec is one object; a method result's key is its
        // declared type alone, and two such handles prove nothing.
        canonical: crate::runtime::host_codec::opaque_canonical,
        methods: &crate::runtime::host_codec::OPAQUE_CODEC_METHODS,
    },
    KindInfo {
        kind: HostKind::StreamCodec,
        tag: "scdc",
        class: ClassRule::FromKey(crate::runtime::stream_codec::class_of_key),
        // Every factory call allocates a new implementation object.
        canonical: always_canonical,
        methods: &crate::runtime::stream_codec::STREAM_CODEC_METHODS,
    },
    KindInfo {
        kind: HostKind::ThreadLocal,
        tag: "thrl",
        class: ClassRule::FromKey(crate::runtime::thread_local::class_of_key),
        // A withInitial call allocates the JDK private SuppliedThreadLocal object.
        canonical: always_canonical,
        methods: &crate::runtime::thread_local::THREAD_LOCAL_METHODS,
    },
    KindInfo {
        kind: HostKind::RandomSource,
        tag: "rand",
        class: ClassRule::FromKey(crate::runtime::random_source::class_of_key),
        canonical: always_canonical,
        methods: &crate::runtime::random_source::METHODS,
    },
    KindInfo {
        kind: HostKind::ModelledCodec,
        tag: "mcdc",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_codec::modelled_codec_types,
        },
        // One node, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::DfuCodec,
        tag: "dfuc",
        class: ClassRule::Unknown {
            declared: crate::runtime::dfu_codec::dfu_codec_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::dfu_codec::DFU_CODEC_METHODS,
    },
    KindInfo {
        kind: HostKind::ReflectType,
        tag: "rtyp",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_reflect_type::type_types,
        },
        // Built afresh by every reflective call.
        canonical: never_canonical,
        methods: &crate::runtime::host_reflect_type::TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::AnnotatedType,
        tag: "rann",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_reflect_type::annotated_types,
        },
        // Built afresh by every reflective call.
        canonical: never_canonical,
        methods: &crate::runtime::host_reflect_type::ANNOTATED_METHODS,
    },
    KindInfo {
        kind: HostKind::FormattingStyle,
        tag: "gfmt",
        class: ClassRule::FromKey(crate::runtime::host_gson::style_class),
        // A constant's name or a serial per allocation: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_gson::STYLE_METHODS,
    },
    KindInfo {
        kind: HostKind::GsonOptions,
        tag: "gopt",
        // Not a Java object a jar holds: only `Object` is declared.
        class: ClassRule::Unknown {
            declared: crate::runtime::host_gson::options_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::TypeToken,
        tag: "ttok",
        class: ClassRule::FromKey(crate::runtime::host_type_token::token_class),
        // A serial per allocation: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_type_token::TOKEN_METHODS,
    },
    KindInfo {
        kind: HostKind::GsonType,
        tag: "gtyp",
        class: ClassRule::FromKey(crate::runtime::host_gson_type::gson_type_class),
        // One id per Gson object: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::host_gson_type::GSON_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::GsonTypeToken,
        tag: "gtok",
        class: ClassRule::FromKey(crate::runtime::host_gson_type::token_class),
        // A serial per allocation.
        canonical: always_canonical,
        methods: &crate::runtime::host_gson_type::TOKEN_METHODS,
    },
    KindInfo {
        kind: HostKind::Collection,
        tag: "hcoll",
        class: ClassRule::FromKey(crate::runtime::jar_object::collection_class),
        // The host numbers every collection it makes once.
        canonical: always_canonical,
        // An object: the runtime and the host's collection models answer
        // for it by its key, as for a jar's `new ArrayList()`.
        methods: &crate::runtime::jar_object::JAR_OBJECT,
    },
    KindInfo {
        kind: HostKind::KotlinEnumEntries,
        tag: "kentries",
        class: ClassRule::FromKey(crate::runtime::kotlin_stdlib::enum_entries_class),
        canonical: never_canonical,
        methods: &crate::runtime::kotlin_stdlib::ENUM_ENTRIES_METHODS,
    },
    KindInfo {
        kind: HostKind::KotlinLazy,
        tag: "klazy",
        class: ClassRule::FromKey(crate::runtime::kotlin_stdlib::lazy_class),
        canonical: never_canonical,
        methods: &crate::runtime::kotlin_stdlib::LAZY_METHODS,
    },
    KindInfo {
        kind: HostKind::KotlinEmptyCollection,
        tag: "kempty",
        class: ClassRule::FromKey(crate::runtime::kotlin_stdlib::empty_class),
        canonical: always_canonical,
        methods: &crate::runtime::kotlin_stdlib::EMPTY_COLLECTION_METHODS,
    },
    KindInfo {
        kind: HostKind::TimeUnit,
        tag: "tunit",
        class: ClassRule::Fixed("java/util/concurrent/TimeUnit"),
        // One object per constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::TIME_UNIT_METHODS,
    },
    KindInfo {
        kind: HostKind::RoundingMode,
        tag: "rmode",
        class: ClassRule::Fixed("java/math/RoundingMode"),
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::ROUNDING_MODE_METHODS,
    },
    KindInfo {
        kind: HostKind::CodingErrorAction,
        tag: "cea",
        class: ClassRule::Fixed("java/nio/charset/CodingErrorAction"),
        // One object per constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::CODING_ERROR_ACTION_METHODS,
    },
    KindInfo {
        kind: HostKind::StackWalkerOption,
        tag: "swopt",
        class: ClassRule::Fixed("java/lang/StackWalker$Option"),
        // One object per enum constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::STACK_WALKER_OPTION_METHODS,
    },
    KindInfo {
        kind: HostKind::UnicodeBlock,
        tag: "ublk",
        class: ClassRule::Fixed("java/lang/Character$UnicodeBlock"),
        // One object per constant.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::UNICODE_BLOCK_METHODS,
    },
    KindInfo {
        kind: HostKind::Locale,
        tag: "loc",
        class: ClassRule::Fixed("java/util/Locale"),
        // Java 25 caches locales: `Locale.US`, `Locale.of("en", "US")` and
        // `forLanguageTag("en-US")` are one object. The cache is soft, so
        // only the constants' keys are provably one object.
        canonical: crate::runtime::host_jdk_constant::locale_canonical,
        methods: &crate::runtime::host_jdk_constant::LOCALE_METHODS,
    },
    KindInfo {
        kind: HostKind::RegexPattern,
        tag: "rpat",
        class: ClassRule::Fixed("java/util/regex/Pattern"),
        // A serial per `compile`.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::PATTERN_METHODS,
    },
    KindInfo {
        kind: HostKind::ArtifactVersion,
        tag: "artv",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_jdk_constant::artifact_version_types,
        },
        // A mod's version object; another with the same text may be another object.
        canonical: never_canonical,
        methods: &crate::runtime::host_jdk_constant::ARTIFACT_VERSION_METHODS,
    },
    KindInfo {
        kind: HostKind::Uuid,
        tag: "uuid",
        class: ClassRule::Fixed("java/util/UUID"),
        // Each `fromString`/`randomUUID` is a new object.
        canonical: never_canonical,
        methods: &crate::runtime::host_jdk_value::UUID_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricVersion,
        tag: "fver",
        // Exact class in Fabric Loader 0.20.1 (`SemanticVersionImpl(text, false)`).
        class: ClassRule::Fixed(crate::runtime::fabric_version::SEMANTIC_VERSION_IMPL),
        // Keyed by `(mod_id, version_text)`: each mod's metadata keeps one stored final
        // Version field (`getVersion() == getVersion()`), while distinct mods with the
        // same version text have distinct keys and distinct objects. Fresh parser
        // results have an allocation number in place of the provider id.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_version::METHODS,
    },
    KindInfo {
        kind: HostKind::FabricStringVersion,
        tag: "fsver",
        // Exact class in Fabric Loader 0.20.1 where `new SemanticVersionImpl(text, false)` throws
        // (`VersionParser.parse` catches it and builds a `StringVersion`).
        class: ClassRule::Fixed(crate::runtime::fabric_version::STRING_VERSION),
        // Keyed by `(mod_id, version_text)`: one stored final `V1ModMetadata.version` per mod.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_version::STRING_VERSION_METHODS,
    },
    KindInfo {
        kind: HostKind::Duration,
        tag: "dur",
        class: ClassRule::Fixed("java/time/Duration"),
        // Every zero duration is `Duration.ZERO`.
        canonical: crate::runtime::host_jdk_value::duration_canonical,
        methods: &crate::runtime::host_jdk_value::DURATION_METHODS,
    },
    KindInfo {
        kind: HostKind::Uri,
        tag: "uri",
        class: ClassRule::Fixed("java/net/URI"),
        canonical: never_canonical,
        methods: &crate::runtime::host_jdk_value::URI_METHODS,
    },
    KindInfo {
        kind: HostKind::GameEntity,
        tag: "gent",
        // The exact class comes with the family's producer (#156 P16b–e).
        class: ClassRule::Unknown {
            declared: crate::runtime::game_object::declared_types,
        },
        // One key per entity object: a server player's carries their session
        // and life (`game_object::player_value`); an unlisted player's names no
        // session, and the client's player is made again on each join and
        // respawn (P16d), so neither is one object.
        canonical: crate::runtime::game_object::entity_canonical,
        methods: &crate::runtime::game_object::ENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::GameLevel,
        tag: "glvl",
        // The exact class comes with the family's producer (#156 P16b–e).
        class: ClassRule::Unknown {
            declared: crate::runtime::game_object::declared_types,
        },
        // One level per dimension; the client's is made again on each join.
        canonical: crate::runtime::game_object::world_canonical,
        methods: &crate::runtime::game_object::LEVEL_METHODS,
    },
    KindInfo {
        kind: HostKind::ServerView,
        tag: "svw",
        class: ClassRule::Unknown {
            declared: crate::runtime::server_views::declared_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::server_views::METHODS,
    },
    KindInfo {
        kind: HostKind::GameSingleton,
        tag: "gone",
        // The exact class comes with the family's producer (#156 P16b–e).
        class: ClassRule::Unknown {
            declared: crate::runtime::game_object::declared_types,
        },
        // One object per name.
        canonical: always_canonical,
        methods: &crate::runtime::game_object::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::GameRegistryObject,
        tag: "greg",
        // Exact where proven (a `game-rule/` marker is a `GameRule`, a final class),
        // otherwise the family's declared types until its producer gives the class
        // (#156 P16b–e).
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::game_object::exact_registry_class,
            declared: crate::runtime::game_object::declared_types,
        },
        // One object per registry entry; a block state whose key names no
        // properties may be any state of its block (P16c).
        canonical: crate::runtime::server_values::registry_canonical,
        methods: &crate::runtime::game_object::REGISTRY_METHODS,
    },
    KindInfo {
        kind: HostKind::GameValue,
        tag: "gval",
        // Exact class from the typed chat payload or a proven key (SoundEvent).
        // Other families keep their declared supertypes (#156 P16b–e).
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::game_object::exact_value_class,
            declared: crate::runtime::game_object::declared_types,
        },
        // Each `new BlockPos(..)` is its own object; equal by fields. The
        // client's constants (`Style.EMPTY`, named colours) are one each.
        canonical: crate::runtime::game_object::value_canonical,
        methods: &crate::runtime::game_object::VALUE_METHODS,
    },
    KindInfo {
        kind: HostKind::GameTransient,
        tag: "gtmp",
        // The exact class comes with the family's producer (#156 P16b–e).
        class: ClassRule::Unknown {
            declared: crate::runtime::game_object::declared_types,
        },
        // Its own object each time the game makes one.
        canonical: never_canonical,
        methods: &crate::runtime::game_object::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::ParticleType,
        tag: "ptype",
        class: ClassRule::FromKey(particle_type_class),
        canonical: never_canonical,
        methods: &PARTICLE_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::DebugProfilesMap,
        tag: "dpm",
        class: ClassRule::FromKey(debug_profiles_map_class),
        canonical: always_canonical,
        methods: &DEBUG_PROFILES_MAP_METHODS,
    },
    KindInfo {
        kind: HostKind::Iterator,
        tag: "itr",
        // The collection's own iterator class (`ArrayList$Itr`...), not named here.
        class: ClassRule::Unknown {
            declared: crate::runtime::host_iterator::iterator_types,
        },
        // A per-allocation key, or the one empty iterator.
        canonical: always_canonical,
        methods: &crate::runtime::host_iterator::ITERATOR_METHODS,
    },
    KindInfo {
        kind: HostKind::Enumeration,
        tag: "enm",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_iterator::enumeration_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_iterator::ITERATOR_METHODS,
    },
    KindInfo {
        kind: HostKind::ListIterator,
        tag: "litr",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_iterator::list_iterator_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_iterator::ITERATOR_METHODS,
    },
    KindInfo {
        kind: HostKind::MapEntry,
        tag: "ment",
        class: ClassRule::FromKey(crate::runtime::host_map_entry::entry_class),
        // A new `KeyValueHolder`/snapshot per key; a node's key is reused
        // for every reading of that node, its identity told by origin.
        canonical: crate::runtime::host_map_entry::entry_canonical,
        methods: &crate::runtime::host_map_entry::ENTRY_METHODS,
    },
    KindInfo {
        kind: HostKind::OpaqueMapEntry,
        tag: "omen",
        class: ClassRule::Unknown {
            declared: crate::runtime::host_map_entry::opaque_types,
        },
        // Fresh or reused per reading, by a map this model does not know.
        canonical: never_canonical,
        methods: &crate::runtime::host_map_entry::ENTRY_METHODS,
    },
    KindInfo {
        kind: HostKind::StdStream,
        tag: "stds",
        // A `PrintStream`; in the game vanilla's `LoggedPrintStream`
        // (`host_service.rs`), so the exact class is not known.
        class: ClassRule::Unknown {
            declared: crate::runtime::host_service::std_stream_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_service::METHODS,
    },
    KindInfo {
        kind: HostKind::LoaderSingleton,
        tag: "ldrs",
        // `FMLLoader` is `public final` (known exact class); the other loader
        // singletons (`ModList`, `ModLoadingContext`, etc.) stay unknown.
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::host_service::loader_singleton_class,
            declared: crate::runtime::host_service::loader_singleton_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_service::METHODS,
    },
    KindInfo {
        kind: HostKind::Callback,
        tag: "cb",
        // A hidden class the metafactory spins (or the JDK's lambda class
        // for a combinator): never known; `instance_of` answers from the
        // interfaces it implements (`callback_marker::METHODS`).
        class: ClassRule::Unknown {
            declared: crate::runtime::callback_marker::declared_types,
        },
        canonical: crate::runtime::callback_marker::canonical,
        methods: &crate::runtime::callback_marker::METHODS,
    },
    KindInfo {
        kind: HostKind::HttpClient,
        tag: "hc",
        class: ClassRule::Unknown {
            declared: crate::runtime::http_client::client_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::http_client::CLIENT_METHODS,
    },
    KindInfo {
        kind: HostKind::HttpClientBuilder,
        tag: "hcb",
        class: ClassRule::Unknown {
            declared: crate::runtime::http_client::client_builder_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::http_client::CLIENT_BUILDER_METHODS,
    },
    KindInfo {
        kind: HostKind::HttpRequest,
        tag: "hr",
        class: ClassRule::Unknown {
            declared: crate::runtime::http_client::request_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::http_client::REQUEST_METHODS,
    },
    KindInfo {
        kind: HostKind::HttpRequestBuilder,
        tag: "hrb",
        class: ClassRule::Unknown {
            declared: crate::runtime::http_client::request_builder_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::http_client::REQUEST_BUILDER_METHODS,
    },
    KindInfo {
        kind: HostKind::HttpClientVersion,
        tag: "hcv",
        class: ClassRule::Fixed("java/net/http/HttpClient$Version"),
        canonical: always_canonical,
        methods: &crate::runtime::http_client::ENUM_METHODS,
    },
    KindInfo {
        kind: HostKind::HttpClientRedirect,
        tag: "hcr",
        class: ClassRule::Fixed("java/net/http/HttpClient$Redirect"),
        canonical: always_canonical,
        methods: &crate::runtime::http_client::ENUM_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricResourceManagerHelper,
        tag: "rmh",
        class: ClassRule::Unknown {
            declared: crate::runtime::client_reload::helper_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::client_reload::HELPER_METHODS,
    },
    KindInfo {
        kind: HostKind::CommonsNop,
        tag: "cnop",
        class: ClassRule::Unknown {
            declared: crate::runtime::commons_lang::consumer_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::FileToIdConverter,
        tag: "ftid",
        class: ClassRule::FromKey(crate::runtime::client_reload::converter_class),
        canonical: never_canonical,
        methods: &crate::runtime::client_reload::CONVERTER_METHODS,
    },
    KindInfo {
        kind: HostKind::RenderObject,
        tag: "rmat",
        class: ClassRule::FromKey(crate::runtime::render_math::class_of_key),
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::CubeDeformation,
        tag: "cdef",
        class: ClassRule::Fixed(crate::runtime::model_layers::CUBE_DEFORMATION),
        canonical: never_canonical,
        methods: &crate::runtime::model_layers::CUBE_DEFORMATION_METHODS,
    },
    KindInfo {
        kind: HostKind::PartPose,
        tag: "ppose",
        class: ClassRule::Fixed(crate::runtime::model_layers::PART_POSE),
        canonical: never_canonical,
        methods: &crate::runtime::model_layers::PART_POSE_METHODS,
    },
    KindInfo {
        kind: HostKind::CubeListBuilder,
        tag: "mlbld",
        class: ClassRule::Fixed(crate::runtime::model_layers::CUBE_LIST_BUILDER),
        canonical: always_canonical,
        methods: &crate::runtime::model_layers::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::MeshDefinition,
        tag: "mesh",
        class: ClassRule::Fixed(crate::runtime::model_layers::MESH_DEFINITION),
        canonical: always_canonical,
        methods: &crate::runtime::model_layers::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::PartDefinition,
        tag: "part",
        class: ClassRule::Fixed(crate::runtime::model_layers::PART_DEFINITION),
        canonical: always_canonical,
        methods: &crate::runtime::model_layers::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::LayerDefinition,
        tag: "layer",
        class: ClassRule::Fixed(crate::runtime::model_layers::LAYER_DEFINITION),
        canonical: always_canonical,
        methods: &crate::runtime::model_layers::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::RegexMatcher,
        tag: "rxm",
        class: ClassRule::Fixed("java/util/regex/Matcher"),
        // A serial per `matcher` call.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::MATCHER_METHODS,
    },
    KindInfo {
        kind: HostKind::RegexPredicate,
        tag: "rxp",
        // The JDK's object is a hidden lambda class (`Pattern$$Lambda/0x...`),
        // not the interface: its class is not modelled, so `getClass()` and
        // what follows from it are counted; `instanceof` is exact
        // (`PREDICATE_METHODS`).
        class: ClassRule::Unknown {
            declared: crate::runtime::host_jdk_constant::predicate_types,
        },
        // A serial per `asPredicate` call.
        canonical: always_canonical,
        methods: &crate::runtime::host_jdk_constant::PREDICATE_METHODS,
    },
    KindInfo {
        kind: HostKind::ItemStackTemplate,
        tag: "ist",
        class: ClassRule::FromKey(|_| "net/minecraft/world/item/ItemStackTemplate"),
        canonical: always_canonical,
        methods: &crate::runtime::host_item_stack_template::METHODS,
    },
    KindInfo {
        kind: HostKind::DataComponentPatch,
        tag: "dcp",
        class: ClassRule::FromKey(|_| crate::runtime::recipe_models::DATA_COMPONENT_PATCH),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::PATCH_METHODS,
    },
    KindInfo {
        kind: HostKind::DataComponentPatchBuilder,
        tag: "dcpb",
        class: ClassRule::FromKey(|_| crate::runtime::recipe_models::DATA_COMPONENT_PATCH_BUILDER),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::PATCH_BUILDER_METHODS,
    },
    KindInfo {
        kind: HostKind::Ingredient,
        tag: "ingr",
        class: ClassRule::FromKey(|_| crate::runtime::recipe_models::INGREDIENT),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::INGREDIENT_METHODS,
    },
    KindInfo {
        kind: HostKind::RecipeCommonInfo,
        tag: "rci",
        class: ClassRule::FromKey(|_| crate::runtime::recipe_models::RECIPE_COMMON_INFO),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::COMMON_INFO_METHODS,
    },
    KindInfo {
        kind: HostKind::RecipeHolder,
        tag: "rhld",
        class: ClassRule::FromKey(|_| crate::runtime::recipe_models::RECIPE_HOLDER),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::HOLDER_METHODS,
    },
    KindInfo {
        kind: HostKind::CustomData,
        tag: "cdat",
        class: ClassRule::FromKey(|_| crate::runtime::recipe_models::CUSTOM_DATA),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::CUSTOM_DATA_METHODS,
    },
    KindInfo {
        kind: HostKind::Unit,
        tag: "unit",
        class: ClassRule::Fixed(crate::runtime::recipe_models::UNIT),
        canonical: always_canonical,
        methods: &crate::runtime::recipe_models::UNIT_METHODS,
    },
    KindInfo {
        kind: HostKind::CreativeModeTabBuilder,
        tag: "cmb",
        class: ClassRule::Fixed("net/minecraft/world/item/CreativeModeTab$Builder"),
        canonical: never_canonical,
        // No overrides: identity `equals`, counted `hashCode`/`toString`.
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::CreativeModeTab,
        tag: "cmt",
        class: ClassRule::Fixed("net/minecraft/world/item/CreativeModeTab"),
        // Each `Builder.build()` uses a fresh serial (`t#<n>`) and each vanilla tab a unique id
        // (`tab:<id>`), so equal keys are the same `CreativeModeTab` object.
        canonical: always_canonical,
        // No overrides: identity `equals`, counted `hashCode`/`toString`.
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::CreativeModeTabOutput,
        tag: "ctout",
        class: ClassRule::Fixed(
            "net/fabricmc/fabric/api/creativetab/v1/FabricCreativeModeTabOutput",
        ),
        canonical: always_canonical,
        methods: &crate::runtime::host_creative_tab::OUTPUT_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricBlockApiLookup,
        tag: "fbal",
        class: ClassRule::Fixed("net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup"),
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricFlammableRegistry,
        tag: "fflam",
        // `getInstance` answers the impl itself. It overrides nothing of `Object`: identity
        // `equals`, and `hashCode`/`toString` print the identity hash (counted).
        class: ClassRule::Fixed(crate::runtime::fabric_flammable::IMPL),
        canonical: always_canonical,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::Url,
        tag: "url",
        class: ClassRule::Fixed("java/net/URL"),
        canonical: never_canonical,
        methods: &crate::runtime::host_url::URL_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricResourceConditionType,
        tag: "frct",
        // The anonymous `ResourceConditionType$1`: surely a `ResourceConditionType`; its exact
        // class (`getClass`) is counted.
        class: ClassRule::Unknown {
            declared: crate::runtime::fabric_resource_conditions::declared_types,
        },
        canonical: never_canonical,
        // It overrides only `id()` and `codec()`: identity `equals`, `hashCode`/`toString`
        // counted (they print the identity hash).
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricBiomeModification,
        tag: "fbm",
        // `create` is `new BiomeModification(id)`, and its constructor is package-private.
        class: ClassRule::Fixed(crate::runtime::fabric_biome_modifications::MODIFICATION),
        canonical: never_canonical,
        // It overrides nothing of `Object`: identity `equals`, `hashCode`/`toString` counted.
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::RecipeSerializer,
        tag: "rser",
        class: ClassRule::Fixed(crate::runtime::recipe_serializer::OWNER),
        // A serial per `new RecipeSerializer` allocation: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::recipe_serializer::METHODS,
    },
    KindInfo {
        kind: HostKind::TooltipConsumer,
        tag: "tcs",
        // Hidden lambda class (`lines::add` in `ItemStack.getTooltipLines`): `getClass()` is
        // counted and `instanceof` is exact (`Consumer` and `Object` only).
        class: ClassRule::Unknown {
            declared: crate::runtime::client_surface::tooltip_consumer_types,
        },
        canonical: always_canonical,
        methods: &crate::runtime::client_surface::TOOLTIP_CONSUMER_METHODS,
    },
    KindInfo {
        kind: HostKind::TooltipContext,
        tag: "ttctx",
        class: ClassRule::Unknown {
            declared: crate::runtime::client_surface::tooltip_context_types,
        },
        canonical: crate::runtime::client_surface::tooltip_context_canonical,
        methods: &crate::runtime::client_surface::TOOLTIP_CONTEXT_METHODS,
    },
    KindInfo {
        kind: HostKind::TooltipDisplay,
        tag: "ttdsp",
        class: ClassRule::Unknown {
            declared: crate::runtime::client_surface::tooltip_display_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::client_surface::TOOLTIP_DISPLAY_METHODS,
    },
    KindInfo {
        kind: HostKind::TooltipFlag,
        tag: "ttflg",
        class: ClassRule::Unknown {
            declared: crate::runtime::client_surface::tooltip_flag_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::client_surface::TOOLTIP_FLAG_METHODS,
    },
    KindInfo {
        kind: HostKind::TooltipFlagDefault,
        tag: "ttflgd",
        class: ClassRule::FromKey(crate::runtime::client_surface::tooltip_flag_default_class),
        canonical: crate::runtime::client_surface::tooltip_flag_default_canonical,
        methods: &crate::runtime::client_surface::TOOLTIP_FLAG_DEFAULT_METHODS,
    },
    KindInfo {
        kind: HostKind::MenuObject,
        tag: "menu",
        class: ClassRule::FromKey(crate::runtime::jar_object::menu_object_class),
        // Monotonic `#menu<n>` serial per host-synthesized menu object: one key, one object.
        canonical: always_canonical,
        methods: &crate::runtime::jar_object::MENU_OBJECT,
    },
    KindInfo {
        kind: HostKind::ItemStack,
        tag: "istk",
        // `FromKey` rather than `Fixed`: `ItemStack.EMPTY` (`GameValue`), client-frame stacks
        // (`GameTransient`), and jar-allocated `new ItemStack(...)` (`JarObject`) are also
        // `ItemStack` instances.
        class: ClassRule::FromKey(crate::runtime::host_creative_tab::item_stack_class),
        canonical: always_canonical,
        methods: &crate::runtime::host_creative_tab::ITEM_STACK_METHODS,
    },
    KindInfo {
        kind: HostKind::FeatureFlag,
        tag: "fflg",
        class: ClassRule::Fixed("net/minecraft/world/flag/FeatureFlag"),
        canonical: always_canonical,
        methods: &crate::runtime::host_creative_tab::FEATURE_FLAG_METHODS,
    },
    KindInfo {
        kind: HostKind::DataFixReference,
        tag: "dfrf",
        class: ClassRule::Fixed(crate::runtime::data_fix_references::REFERENCE),
        canonical: always_canonical,
        methods: &crate::runtime::data_fix_references::METHODS,
    },
    KindInfo {
        kind: HostKind::FeatureFlagSet,
        tag: "ffset",
        class: ClassRule::Fixed("net/minecraft/world/flag/FeatureFlagSet"),
        // `empty:0` is `EMPTY`, `vanilla:1` is `VANILLA_SET`/`DEFAULT_FLAGS`, and every `of(...)`/
        // `join`/`subtract` allocation carries its own serial `n:<serial>:<mask>`.
        canonical: always_canonical,
        methods: &crate::runtime::host_creative_tab::FEATURE_FLAG_SET_METHODS,
    },
    KindInfo {
        kind: HostKind::ShapeProbe,
        tag: "sprobe",
        class: ClassRule::Unknown { declared: |_| &[] },
        canonical: never_canonical,
        methods: &crate::runtime::voxel_shape::SHAPE_PROBE_METHODS,
    },
    KindInfo {
        kind: HostKind::CommonsFraction,
        tag: "cfrac",
        class: ClassRule::FromKey(crate::runtime::commons_fraction::fraction_class),
        canonical: always_canonical,
        methods: &crate::runtime::commons_fraction::METHODS,
    },
    KindInfo {
        kind: HostKind::StreamCodecOperation,
        tag: "scdo",
        class: ClassRule::Unknown {
            declared: crate::runtime::stream_codec::codec_operation_types,
        },
        canonical: never_canonical,
        methods: &crate::runtime::stream_codec::CODEC_OPERATION_METHODS,
    },
    KindInfo {
        kind: HostKind::InteractionResult,
        tag: "ires",
        class: ClassRule::FromKey(crate::runtime::block_use::interaction_result_class),
        canonical: always_canonical,
        methods: &crate::runtime::block_use::INTERACTION_RESULT_METHODS,
    },
    KindInfo {
        kind: HostKind::InteractionItemContext,
        tag: "ictx",
        class: ClassRule::Fixed(crate::runtime::block_use::INTERACTION_RESULT_ITEM_CONTEXT),
        canonical: always_canonical,
        methods: &crate::runtime::block_use::INTERACTION_ITEM_CONTEXT_METHODS,
    },
    KindInfo {
        kind: HostKind::UnknownValue,
        tag: "unknown",
        class: ClassRule::Unknown { declared: |_| &[] },
        canonical: never_canonical,
        methods: &crate::runtime::UNKNOWN_VALUE_METHODS,
    },
    KindInfo {
        kind: HostKind::MapColor,
        tag: "mapcolor",
        class: ClassRule::Fixed(crate::runtime::bootstrap_constants::MAP_COLOR),
        canonical: |key| crate::runtime::bootstrap_constants::map_color(key).is_some(),
        methods: &crate::runtime::game_object::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::SoundType,
        tag: "soundtype",
        class: ClassRule::Fixed(crate::runtime::bootstrap_constants::SOUND_TYPE),
        canonical: crate::runtime::bootstrap_constants::captured_sound,
        methods: &crate::runtime::game_object::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::NeoForgePermissionType,
        tag: "nfperm",
        class: ClassRule::Fixed(crate::runtime::bootstrap_constants::PERMISSION_TYPE),
        canonical: always_canonical,
        methods: &crate::runtime::game_object::IDENTITY_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricAnyVersionPredicate,
        tag: "fanyver",
        class: ClassRule::Fixed(crate::runtime::fabric_version::ANY_PREDICATE),
        canonical: canonical_when_empty,
        methods: &crate::runtime::fabric_version::PREDICATE_METHODS,
    },
    KindInfo {
        kind: HostKind::FabricSingleVersionPredicate,
        tag: "f1ver",
        class: ClassRule::Fixed(crate::runtime::fabric_version::SINGLE_PREDICATE),
        // Each parse makes a new object, with its own allocation number.
        canonical: always_canonical,
        methods: &crate::runtime::fabric_version::SINGLE_PREDICATE_METHODS,
    },
    KindInfo {
        kind: HostKind::GameRuleCategory,
        tag: "grcat",
        class: ClassRule::MaybeFromKey {
            class_of: |key| {
                crate::runtime::fabric_game_rules::CATEGORIES
                    .contains(&key)
                    .then_some(crate::runtime::fabric_game_rules::CATEGORY)
            },
            declared: |_| &[],
        },
        canonical: always_canonical,
        methods: &Methods {
            // A record with a single Identifier component. Distinct audited
            // category fields have distinct ids. Other records are unproven.
            equals: |h, other, _| {
                Ok(match other {
                    Value::Host(v) if v.kind() == HostKind::GameRuleCategory => Some(v == h),
                    Value::Ref(None) => Some(false),
                    _ => None,
                })
            },
            instance_of: |h, wanted, hierarchy| {
                if wanted == "java/lang/Record" {
                    Some(true)
                } else {
                    instance_of_class(h, wanted, hierarchy)
                }
            },
            crosses_jars: |_, _| false,
            ..crate::runtime::game_object::IDENTITY_METHODS
        },
    },
    KindInfo {
        kind: HostKind::FabricBooleanRuleBuilder,
        tag: "grbool",
        class: ClassRule::FromKey(|_| crate::runtime::fabric_game_rules::BOOLEAN_BUILDER),
        canonical: always_canonical,
        methods: &Methods {
            instance_of: |h, wanted, hierarchy| {
                if wanted == crate::runtime::fabric_game_rules::BUILDER {
                    Some(true)
                } else {
                    instance_of_class(h, wanted, hierarchy)
                }
            },
            crosses_jars: |_, _| false,
            ..crate::runtime::game_object::IDENTITY_METHODS
        },
    },
    KindInfo {
        kind: HostKind::BlockStateProperty,
        tag: "bsprop",
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::StdHost::typed_property_class,
            declared: |_| &[],
        },
        canonical: |key| crate::runtime::StdHost::typed_property_class(key).is_some(),
        methods: &Methods {
            to_string: |h, _| {
                Ok(h.class().and_then(|_| {
                    crate::runtime::vanilla_block_state_properties::property_to_string(h.key())
                }))
            },
            // Property's hash depends on the JVM Class object. Never use a key hash.
            hash_code: |_, _| Ok(None),
            equals: |h, other, _| {
                Ok(match other {
                    Value::Host(other) if h == other && h.canonical() => Some(true),
                    Value::Ref(None) => Some(false),
                    _ => None,
                })
            },
            instance_of: |h, wanted, hierarchy| {
                let class = h.class()?;
                if matches!(
                    wanted,
                    "java/lang/Object"
                        | "net/minecraft/world/level/block/state/properties/Property"
                ) || wanted == class
                {
                    Some(true)
                } else {
                    hierarchy.is_instance(class, wanted)
                }
            },
            crosses_jars: |h, _| h.canonical(),
            compare_to: None,
        },
    },
    KindInfo {
        kind: HostKind::CauldronLevels,
        tag: "cauldronlevels",
        class: ClassRule::Unknown {
            declared: |_| {
                &[
                    "java/util/List",
                    "java/util/Collection",
                    "java/lang/Iterable",
                ]
            },
        },
        canonical: canonical_when_empty,
        methods: &crate::runtime::host_events::DECLARED_TYPE_METHODS,
    },
    KindInfo {
        kind: HostKind::JvmBlockDefinition,
        tag: "jvmblockdef",
        class: ClassRule::Fixed(crate::runtime::hotspot_api::blocks::DEFINITION),
        canonical: always_canonical,
        methods: &JVM_BLOCK_METHODS,
    },
    KindInfo {
        kind: HostKind::JvmBlockState,
        tag: "jvmblockstate",
        // The interpreter also represents block states with content markers.
        // A Fixed row would reject those casts as non-handle values.
        class: ClassRule::FromKey(|_| crate::runtime::hotspot_api::blocks::STATE),
        canonical: always_canonical,
        methods: &JVM_BLOCK_METHODS,
    },
    KindInfo {
        kind: HostKind::JvmProperty,
        tag: "jvmproperty",
        class: ClassRule::MaybeFromKey {
            class_of: crate::runtime::hotspot_api::blocks::created::class,
            declared: |_| &[],
        },
        canonical: never_canonical,
        methods: &JVM_BLOCK_METHODS,
    },
    KindInfo {
        kind: HostKind::VanillaPoiType,
        tag: "vanillapoitype",
        // A mod's own PoiType is a jar object. A Fixed row would reject its casts.
        class: ClassRule::FromKey(|_| crate::runtime::vanilla_poi_types::TYPE),
        canonical: always_canonical,
        methods: &JVM_BLOCK_METHODS,
    },
    KindInfo {
        kind: HostKind::BlockItemState,
        tag: "blockitemstate",
        // A mod's own `new BlockItemStateProperties(map)` is a jar object of this class.
        class: ClassRule::FromKey(|_| BLOCK_ITEM_STATE),
        canonical: always_canonical,
        methods: &Methods {
            to_string: |_, _| Ok(None),
            hash_code: |_, _| Ok(None),
            equals: |h, other, _| {
                Ok(match (h.block_item_states(), other) {
                    (Some(_), Value::Ref(None)) => Some(false),
                    (Some(states), Value::Host(other)) => {
                        other.block_item_states().map(|other| states == other)
                    }
                    _ => None,
                })
            },
            instance_of: |h, wanted, hierarchy| {
                if matches!(
                    wanted,
                    "java/lang/Record" | "net/minecraft/world/item/component/TooltipProvider"
                ) {
                    Some(true)
                } else {
                    instance_of_class(h, wanted, hierarchy)
                }
            },
            crosses_jars: |_, _| false,
            compare_to: None,
        },
    },
];

pub(crate) const BLOCK_ITEM_STATE: &str =
    "net/minecraft/world/item/component/BlockItemStateProperties";
const EMPTY_BLOCK_ITEM_STATE: &str = "BlockItemStateProperties.EMPTY";
const HONEY_BLOCK_ITEM_STATE: &[(&str, &str)] = &[("honey_level", "0")];

const JVM_BLOCK_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |h, other, _| {
        Ok(match other {
            Value::Host(other)
                if h.canonical() && other.canonical() && h.same_object(other) == Some(true) =>
            {
                Some(true)
            }
            Value::Ref(None) => Some(false),
            _ => None,
        })
    },
    instance_of: instance_of_class,
    crosses_jars: |_, _| false,
    compare_to: None,
};

impl HostKind {
    /// The kind's row: `KINDS` is in declaration order, so the discriminant
    /// indexes it (a unit test checks every row's place).
    fn info(self) -> &'static KindInfo {
        &KINDS[self as usize]
    }

    fn from_tag(tag: &str) -> Option<Self> {
        static BY_TAG: OnceLock<HashMap<&'static str, HostKind>> = OnceLock::new();
        BY_TAG
            .get_or_init(|| KINDS.iter().map(|info| (info.tag, info.kind)).collect())
            .get(tag)
            .copied()
    }

    /// `class instanceof wanted` for a class name a kind owns
    /// ([`Self::owning_class`]: a handle's `getClass()` handed to
    /// `Class.isAssignableFrom`, a class walk): a fixed class's row, as for a
    /// handle of it (a fixed class's supertypes do not depend on the key), or
    /// a family's [`ClassSide`]. `None` when no kind owns `class`;
    /// `Some(None)` when the row cannot tell.
    pub(crate) fn class_instance_of(
        class: &str,
        wanted: &str,
        hierarchy: &dyn ClassHierarchy,
    ) -> Option<Option<bool>> {
        let kind = Self::owning_class(class)?;
        Some(match kind.class_side() {
            Some(side) => (side.instance_of)(class, wanted, hierarchy),
            None => HostRef::new(kind, "").instance_of(wanted, hierarchy),
        })
    }

    /// The kind that answers for the class name `class`: a fixed-class kind
    /// whose class it is, else the family kind whose [`ClassSide`] owns it.
    /// Every `Class` call on a name a kind owns answers from the kind or is
    /// counted; it never falls to "a class the runtime does not hold".
    pub(crate) fn owning_class(class: &str) -> Option<Self> {
        Self::of_class(class).or_else(|| {
            debug_assert!(
                CLASS_SIDES
                    .iter()
                    .filter(|(_, side)| (side.owns)(class))
                    .count()
                    <= 1,
                "two kinds own {class}"
            );
            CLASS_SIDES
                .iter()
                .find(|(_, side)| (side.owns)(class))
                .map(|(kind, _)| *kind)
        })
    }

    /// The kind's [`ClassSide`], when it has one.
    pub(crate) fn class_side(self) -> Option<&'static ClassSide> {
        CLASS_SIDES
            .iter()
            .find(|(kind, _)| *kind == self)
            .map(|(_, side)| *side)
    }

    /// The kind of a fixed-class kind whose class is `class` (asked on every
    /// `checkcast`, so a map, not a scan).
    pub(crate) fn of_class(class: &str) -> Option<Self> {
        static BY_CLASS: OnceLock<HashMap<&'static str, HostKind>> = OnceLock::new();
        BY_CLASS
            .get_or_init(|| {
                KINDS
                    .iter()
                    .filter_map(|info| match info.class {
                        ClassRule::Fixed(class) => Some((class, info.kind)),
                        ClassRule::FromKey(_)
                        | ClassRule::MaybeFromKey { .. }
                        | ClassRule::Unknown { .. } => None,
                    })
                    .collect()
            })
            .get(class)
            .copied()
    }
}

impl HostRef {
    /// A handle with `key` as it is (a number, a name). A key that holds
    /// values is built with [`Self::of_values`].
    pub fn new(kind: HostKind, key: impl Into<String>) -> Self {
        Self {
            kind,
            key: Arc::new(key.into()),
            origin: NEXT_ORIGIN.fetch_add(1, AtomicOrdering::Relaxed),
            payload: None,
            held: None,
        }
    }

    /// A callback handle keyed `key` that carries `row` (`callback_marker.rs`).
    pub(crate) fn with_row(kind: HostKind, key: String, row: crate::runtime::callback_marker::Row) -> Self {
        let mut handle = Self::new(kind, key);
        handle.payload = Some(Arc::new(Payload::Callback(row)));
        handle
    }

    /// The row a callback handle carries: every callback the runtime made
    /// has one; a handle decoded from text never does.
    pub(crate) fn row(&self) -> Option<&crate::runtime::callback_marker::Row> {
        match self.payload.as_deref() {
            Some(Payload::Callback(row)) => Some(row),
            _ => None,
        }
    }

    /// A counted fluent setter can return its receiver. Keep that edge for
    /// later reachability walks without letting Java observe the result.
    pub(crate) fn with_builder_alias(mut self, builder: Value) -> Self {
        debug_assert_eq!(self.kind, HostKind::UnknownValue);
        self.held = Some(Arc::new(vec![builder]));
        self
    }

    pub(crate) fn with_food_snapshot(mut self, snapshot: crate::runtime::food_builder::Snapshot) -> Self {
        debug_assert_eq!(self.kind, HostKind::UnknownValue);
        self.payload = Some(Arc::new(Payload::FoodBuild(snapshot)));
        self
    }

    pub(crate) fn food_snapshot(&self) -> Option<&crate::runtime::food_builder::Snapshot> {
        match self.payload.as_deref() {
            Some(Payload::FoodBuild(snapshot)) if self.kind == HostKind::UnknownValue => {
                Some(snapshot)
            }
            _ => None,
        }
    }

    /// The bridge must keep independent builds distinct even when the
    /// refusing placeholder key names the same producing method.
    #[doc(hidden)]
    pub fn has_food_snapshot(&self) -> bool {
        self.food_snapshot().is_some()
    }

    pub(crate) fn vanilla_key_location(id: &str) -> Self {
        let mut handle = Self::new(HostKind::Identifier, id);
        handle.payload = Some(Arc::new(Payload::VanillaKeyLocation));
        handle
    }

    /// Only for a Java factory known to allocate on this call. Reconstructing
    /// a handle from a field's value or an encoded key supplies no such proof.
    pub(crate) fn mark_factory_allocation(&mut self) {
        debug_assert!(matches!(
            self.kind,
            HostKind::Identifier | HostKind::Optional | HostKind::CommandRequirement
        ));
        debug_assert!(self.payload.is_none() && !self.key.is_empty());
        // Evidence of the producer only. Allocation identity is still the
        // handle's origin, so all such handles can share this marker.
        static FACTORY: std::sync::LazyLock<Arc<Payload>> =
            std::sync::LazyLock::new(|| Arc::new(Payload::FactoryAllocation));
        self.payload = Some(FACTORY.clone());
    }

    /// Callers include the firing number and the source slot in the key. A later firing can
    /// see the same object, even if it moved slots or its count changed.
    pub(crate) fn event_stack(key: String, item: &str) -> Self {
        let mut handle = Self::new(HostKind::GameTransient, key);
        handle.payload = Some(Arc::new(Payload::EventStack(item.to_owned())));
        handle
    }

    /// The item in a nonempty stack observed in a firing. A parsed marker has no such proof.
    #[doc(hidden)]
    pub fn event_stack_item(&self) -> Option<&str> {
        match self.payload.as_deref()? {
            Payload::EventStack(item) => Some(item),
            _ => None,
        }
    }

    /// The `BlockHitResult` of one click, and the one `BlockPos` in its final `blockPos` field.
    /// The game makes both for that click, so two of these are one object exactly when they
    /// share an origin, however equal their keys are.
    #[doc(hidden)]
    pub fn event_block_hit(hit: impl Into<String>, pos: impl Into<String>) -> Self {
        let mut held = Self::new(HostKind::GameValue, pos);
        held.payload = Some(Arc::new(Payload::EventAllocation(None)));
        let mut handle = Self::new(HostKind::GameTransient, hit);
        handle.payload = Some(Arc::new(Payload::EventAllocation(Some(held))));
        handle
    }

    /// The `blockPos` of a hit [`Self::event_block_hit`] made; `None` for any other handle.
    #[doc(hidden)]
    pub fn event_hit_pos(&self) -> Option<&HostRef> {
        match self.payload.as_deref()? {
            Payload::EventAllocation(pos) => pos.as_ref(),
            _ => None,
        }
    }

    /// Whether a firing allocated this object for its own click
    /// ([`Self::event_block_hit`]): its identity is its origin, never its key.
    pub fn is_event_allocation(&self) -> bool {
        matches!(self.payload.as_deref(), Some(Payload::EventAllocation(_)))
    }

    /// The position of the `START_DESTROY_BLOCK` packet an attack firing answers.
    pub(crate) fn dig_start_pos(pos: [i32; 3]) -> Self {
        Self::dig_pos(pos, DigPacket::Start)
    }

    /// The position of the `STOP_DESTROY_BLOCK` packet that ended a dig, which
    /// `ServerPlayerGameMode` passes to `destroyBlock` at once or as `delayedDestroyPos`.
    /// `ServerboundPlayerActionPacket` decodes a new `BlockPos`, or copies the ray's
    /// `MutableBlockPos` into one, so no START and no other STOP has this object. Only for a
    /// break known not to run inside a START, whose own position an instant break passes.
    #[doc(hidden)]
    pub fn dig_stop_pos(pos: [i32; 3]) -> Self {
        Self::dig_pos(pos, DigPacket::Stop)
    }

    fn dig_pos([x, y, z]: [i32; 3], packet: DigPacket) -> Self {
        let mut handle = Self::new(HostKind::GameValue, format!("block-pos/{x},{y},{z}"));
        handle.payload = Some(Arc::new(Payload::DigPosition(packet)));
        handle
    }

    fn dig_packet(&self) -> Option<DigPacket> {
        match self.payload.as_deref() {
            Some(Payload::DigPosition(packet)) => Some(*packet),
            _ => None,
        }
    }

    /// Whether [`Self::dig_stop_pos`] made this position.
    #[doc(hidden)]
    pub fn is_dig_stop(&self) -> bool {
        self.dig_packet() == Some(DigPacket::Stop)
    }

    /// The field of `InteractionResult` whose object this handle is (`PASS`), or `None`: a
    /// result made anew (`new InteractionResult.Pass()`) is another object with another key.
    pub fn interaction_constant(&self) -> Option<&'static str> {
        (self.kind == HostKind::InteractionResult)
            .then(|| crate::runtime::block_use::interaction_constant(&self.key))
            .flatten()
    }

    /// Actual fields from a named key factory. A marker decode cannot supply these.
    pub fn resource_key_fields(&self) -> Option<&[Value; 2]> {
        self.key_fields()
            .filter(|_| self.kind == HostKind::ResourceKey)
    }

    /// A ResourceKey stores two identifiers. A TagKey stores the registry
    /// key itself and its location. Only named factory results carry fields.
    pub fn key_fields(&self) -> Option<&[Value; 2]> {
        match self.payload.as_deref()? {
            Payload::KeyFields(fields) => Some(fields),
            _ => None,
        }
    }

    pub(crate) fn hold_block_item_keys(&mut self, keys: [Value; 2]) {
        debug_assert_eq!(self.kind, HostKind::BlockItemId);
        // Preserve the encoded operand pair even when a static and a
        // dynamic Identifier compare equal. Only the keys own references.
        self.held = None;
        self.payload = Some(Arc::new(Payload::BlockItemKeys(keys)));
    }

    pub(crate) fn block_item_keys(&self) -> Option<&[Value; 2]> {
        match self.payload.as_deref()? {
            Payload::BlockItemKeys(keys) => Some(keys),
            _ => None,
        }
    }

    pub(crate) fn weak_key(&self) -> std::sync::Weak<String> {
        Arc::downgrade(&self.key)
    }

    pub(crate) fn server_level(id: &str, scope: u64) -> Self {
        Self::new(HostKind::GameLevel, format!("game/level/{id}")).in_server(scope)
    }

    pub(crate) fn in_server(mut self, scope: u64) -> Self {
        debug_assert!(self.server_scope().is_none());
        self.payload = Some(Arc::new(Payload::ServerScope(scope)));
        self
    }

    pub(crate) fn server_scope(&self) -> Option<u64> {
        match self.payload.as_deref() {
            Some(Payload::ServerScope(scope)) => Some(*scope),
            _ => None,
        }
    }

    /// Mark this handle as the object the game static `root` (`Owner.FIELD`) holds. Only the
    /// static field's own producer may call this (w1220-p1: `BlockPos.ZERO`). A handle that
    /// already carries a payload keeps it and gets no root: `None`, in every build (review P3-4),
    /// so the caller leaves the read unanswered rather than drop the other provenance.
    pub(crate) fn with_static_root(mut self, root: &'static str) -> Option<Self> {
        if self.payload.is_some() {
            return None;
        }
        self.payload = Some(Arc::new(Payload::StaticRoot(root)));
        Some(self)
    }

    /// The game static whose object this handle is, if its producer said so.
    pub fn static_root(&self) -> Option<&'static str> {
        match self.payload.as_deref() {
            Some(Payload::StaticRoot(root)) => Some(root),
            _ => None,
        }
    }

    /// The object of `BlockItemStateProperties.EMPTY`. Only that field's read may call this.
    pub(crate) fn empty_block_item_state() -> Self {
        let mut handle = Self::new(HostKind::BlockItemState, "empty");
        handle.payload = Some(Arc::new(Payload::StaticRoot(EMPTY_BLOCK_ITEM_STATE)));
        handle
    }

    /// A new record that `EMPTY.with(BeehiveBlock.HONEY_LEVEL, 0)` made, equal to every other one
    /// and the same object as none.
    pub(crate) fn honey_block_item_state() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, AtomicOrdering::Relaxed);
        let mut handle = Self::new(HostKind::BlockItemState, format!("honey_level=0/{serial}"));
        handle.payload = Some(Arc::new(Payload::BlockItemState));
        handle
    }

    /// Whether this is the object of `BlockItemStateProperties.EMPTY`.
    pub fn is_empty_block_item_state(&self) -> bool {
        self.kind == HostKind::BlockItemState && self.static_root() == Some(EMPTY_BLOCK_ITEM_STATE)
    }

    /// The property names and values such a record holds. `None` for every handle its producer
    /// did not make, one decoded from text included.
    pub fn block_item_states(&self) -> Option<&'static [(&'static str, &'static str)]> {
        if self.is_empty_block_item_state() {
            return Some(&[]);
        }
        matches!(self.payload.as_deref(), Some(Payload::BlockItemState))
            .then_some(HONEY_BLOCK_ITEM_STATE)
    }

    /// Only a captured registry entry supplies this evidence. A key
    /// decoded from text cannot stand for the game-owned object.
    pub(crate) fn vanilla_entity_type(id: &str) -> Option<Self> {
        if !crate::runtime::vanilla_entity_types::ENTITY_TYPES.contains(&id) {
            return None;
        }
        let mut handle = Self::new(
            HostKind::GameRegistryObject,
            format!("game/entity_type/{id}"),
        );
        handle.payload = Some(Arc::new(Payload::VanillaEntityType));
        Some(handle)
    }

    pub fn is_vanilla_entity_type(&self) -> bool {
        matches!(self.payload.as_deref(), Some(Payload::VanillaEntityType))
    }

    /// The object one `EntityTypes` field holds, whatever the registry answers for it
    /// ([`crate::runtime::StdHost::entity_constants_ready`]).
    pub(crate) fn entity_constant(id: &str) -> Option<Self> {
        let mut handle = Self::vanilla_entity_type(id)?;
        handle.payload = Some(Arc::new(Payload::EntityConstant));
        Some(handle)
    }

    pub fn is_entity_constant(&self) -> bool {
        matches!(self.payload.as_deref(), Some(Payload::EntityConstant))
    }

    /// A named constant or a newly constructed RGB colour. Never promote
    /// decoded markers or reconstructed component JSON to either producer.
    pub(crate) fn text_colour(value: crate::runtime::client_values::Colour) -> Option<Self> {
        use crate::runtime::client_values::{Colour, TEXT_COLOR};
        let code = value.code();
        if Colour::parse(&code) != Some(value) {
            return None;
        }
        let mut handle = Self::new(HostKind::GameValue, format!("{TEXT_COLOR}{code}"));
        handle.payload = Some(Arc::new(Payload::TextColor));
        Some(handle)
    }

    /// `new ClickEvent.CopyToClipboard(text)`.
    pub(crate) fn copy_to_clipboard(text: &str) -> Self {
        let key = format!("{}{text}", crate::runtime::client_values::COPY_EVENT);
        let mut handle = Self::new(HostKind::GameValue, key);
        handle.payload = Some(Arc::new(Payload::CopyToClipboard));
        handle
    }

    /// `new HoverEvent.ShowText(component)`. It holds the component itself,
    /// which may change later.
    pub(crate) fn show_text(component: &Value) -> Option<Self> {
        let Value::Host(shown) = component else {
            return None;
        };
        if shown.kind() != HostKind::Component {
            return None;
        }
        let marker = crate::runtime::host_component::marker(shown);
        let key = format!("{}{marker}", crate::runtime::client_values::TEXT_EVENT);
        let mut handle = Self::new(HostKind::GameValue, key);
        handle.payload = Some(Arc::new(Payload::ShowText));
        handle.held = Some(Arc::new(vec![component.clone()]));
        Some(handle)
    }

    /// The text a proven `ClickEvent.CopyToClipboard` copies.
    pub(crate) fn copied_text(&self) -> Option<&str> {
        match self.payload.as_deref() {
            Some(Payload::CopyToClipboard) => {
                self.key().strip_prefix(crate::runtime::client_values::COPY_EVENT)
            }
            _ => None,
        }
    }

    /// The component a proven `HoverEvent.ShowText` holds.
    pub fn hover_component(&self) -> Option<&Value> {
        match self.payload.as_deref() {
            Some(Payload::ShowText) => self.held().first(),
            _ => None,
        }
    }

    /// The marker of [`Self::hover_component`].
    pub(crate) fn hover_marker(&self) -> Option<&str> {
        match self.hover_component()? {
            Value::Host(shown) => Some(crate::runtime::host_component::marker(shown)),
            _ => None,
        }
    }

    /// A fresh builder result or Style.EMPTY. Colours and events are the
    /// original objects, including as inherited by applyTo or a flag change.
    /// `None` when they are not the ones `fields` names.
    pub(crate) fn text_style(
        fields: &crate::runtime::client_values::Style,
        objects: StyleObjects,
    ) -> Option<Self> {
        use crate::runtime::client_values::{STYLE, Style, TEXT_COLOR};
        let codes = fields.codes();
        if fields.extra || Style::parse(&codes).as_ref() != Some(fields) {
            return None;
        }
        match (fields.colour, &objects.colour) {
            (None, None) => {}
            (Some(value), Some(handle))
                if matches!(handle.payload.as_deref(), Some(Payload::TextColor))
                    && handle.key().strip_prefix(TEXT_COLOR)? == value.code() => {}
            _ => return None,
        }
        match (&fields.click, &objects.click) {
            (None, None) => {}
            (Some(text), Some(event)) if event.copied_text() == Some(text.as_str()) => {}
            _ => return None,
        }
        match (&fields.hover, &objects.hover) {
            (None, None) => {}
            (Some(marker), Some(event)) if event.hover_marker() == Some(marker.as_str()) => {}
            _ => return None,
        }
        let mut handle = Self::new(HostKind::GameValue, format!("{STYLE}{codes}"));
        // What the collector and the unknown-value walk follow to the component.
        handle.held = objects
            .hover
            .as_ref()
            .map(|event| Arc::new(vec![Value::Host(event.clone())]));
        handle.payload = Some(Arc::new(Payload::Style(objects)));
        Some(handle)
    }

    /// Exact chat value class backed by a typed producer. Clones keep
    /// this evidence, key-only handles (including a decode) do not.
    pub fn chat_value_class(&self) -> Option<&'static str> {
        match self.payload.as_deref() {
            Some(Payload::TextColor) => Some("net/minecraft/network/chat/TextColor"),
            Some(Payload::Style(_)) => Some("net/minecraft/network/chat/Style"),
            Some(Payload::CopyToClipboard) => Some(crate::runtime::client_values::COPY_CLASS),
            Some(Payload::ShowText) => Some(crate::runtime::client_values::SHOW_CLASS),
            _ => None,
        }
    }

    /// The object a proven Style stores. The JVM carrier must keep it
    /// reachable over the lifetime of the style, including across a GC.
    pub fn style_colour(&self) -> Option<&Self> {
        self.style_objects()?.colour.as_ref()
    }

    /// The `ClickEvent.CopyToClipboard` a proven Style stores, to be kept
    /// reachable like its colour.
    pub fn style_click(&self) -> Option<&Self> {
        self.style_objects()?.click.as_ref()
    }

    /// The `HoverEvent.ShowText` a proven Style stores, to be kept reachable
    /// like its colour, and so must [`Self::hover_component`] be.
    pub fn style_hover(&self) -> Option<&Self> {
        self.style_objects()?.hover.as_ref()
    }

    pub(crate) fn style_objects(&self) -> Option<&StyleObjects> {
        match self.payload.as_deref() {
            Some(Payload::Style(objects)) => Some(objects),
            _ => None,
        }
    }

    /// A handle whose key holds `values`: each value's marker, separators
    /// escaped, joined with `,`. No values is the empty key. The handle keeps
    /// the values themselves too ([`Self::values`]).
    pub(crate) fn of_values(kind: HostKind, values: &[Value]) -> Self {
        let key = values
            .iter()
            .map(crate::runtime::value_marker)
            .collect::<Vec<_>>()
            .join(",");
        let mut handle = Self::new(kind, key);
        handle.held = Some(Arc::new(values.to_vec()));
        handle
    }

    /// The actual components retained by a converter producer. A handle
    /// rebuilt from its textual key has no evidence of either argument.
    pub fn file_converter_parts(&self) -> Option<(&str, &str)> {
        match (self.kind(), self.held()) {
            (
                HostKind::FileToIdConverter,
                [Value::Ref(Some(prefix)), Value::Ref(Some(extension))],
            ) => Some((prefix, extension)),
            _ => None,
        }
    }

    /// The values a handle holds: exactly what [`Self::of_values`] was
    /// given, or, for a handle rebuilt from a key, the key read back as
    /// untrusted text (`parse_value_marker`), so no callback comes out of
    /// text at any depth however its escapes nest (#261 round-3 B1). `None`
    /// when a marker does not parse.
    pub(crate) fn values(&self) -> Option<Vec<Value>> {
        if let Some(held) = &self.held {
            return Some(held.as_ref().clone());
        }
        if self.key.is_empty() {
            return Some(Vec::new());
        }
        crate::runtime::split_capture_markers(&self.key)
            .ok()?
            .iter()
            .map(|marker| crate::runtime::parse_value_marker(marker).ok())
            .collect()
    }

    /// The values the runtime gave this handle ([`Self::of_values`]),
    /// without reading text: what the collector traces.
    pub(crate) fn held(&self) -> &[Value] {
        self.held.as_deref().map_or(&[], Vec::as_slice)
    }

    pub fn kind(&self) -> HostKind {
        self.kind
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// [`Self::key`] as the `&String` a text reader takes.
    pub(crate) fn key_text(&self) -> &String {
        &self.key
    }

    /// The class this object is (`getClass()`), internal form.
    /// `None` when the runtime class is not known ([`ClassRule::Unknown`]):
    /// the caller counts what needs it.
    pub fn class(&self) -> Option<&str> {
        match self.kind.info().class {
            ClassRule::Fixed(class) => Some(class),
            ClassRule::FromKey(class_of) => Some(class_of(&self.key)),
            ClassRule::MaybeFromKey { class_of, .. } => {
                self.chat_value_class().or_else(|| class_of(&self.key))
            }
            ClassRule::Unknown { .. } => None,
        }
    }

    /// Known Java supertypes when the model leaves the runtime class opaque.
    pub fn declared_types(&self) -> &'static [&'static str] {
        if self.is_vanilla_entity_type() || self.is_entity_constant() {
            return &["net/minecraft/world/entity/EntityType"];
        }
        match self.kind.info().class {
            ClassRule::Unknown { declared } | ClassRule::MaybeFromKey { declared, .. } => {
                declared(&self.key)
            }
            _ => &[],
        }
    }

    pub(crate) fn new_property(row: crate::runtime::hotspot_api::blocks::created::Created) -> Self {
        let mut handle = Self::new(HostKind::JvmProperty, String::new());
        handle.key = Arc::new(format!("{}:{}", row.tag(), handle.origin()));
        handle.payload = Some(Arc::new(Payload::CreatedProperty(row)));
        handle
    }

    pub(crate) fn created_property(&self) -> Option<&crate::runtime::hotspot_api::blocks::created::Created> {
        match self.payload.as_deref() {
            Some(Payload::CreatedProperty(row)) if self.kind == HostKind::JvmProperty => Some(row),
            _ => None,
        }
    }

    /// Only a factory result carries the original value domain and session.
    pub fn property_created_in(&self, session: u64) -> bool {
        self.created_property()
            .is_some_and(|row| row.session == session)
    }

    pub(crate) fn for_block(kind: HostKind, key: impl Into<String>, owner: &HostRef) -> Self {
        let mut result = Self::new(kind, key);
        result.payload = Some(Arc::new(Payload::BlockOwner(
            owner.key().to_owned(),
            owner.origin(),
        )));
        result
    }

    pub(crate) fn block_origin(&self) -> Option<u64> {
        match self.payload.as_deref() {
            Some(Payload::BlockOwner(_, origin)) => Some(*origin),
            _ => None,
        }
    }

    pub(crate) fn block_owner(&self) -> Option<&str> {
        match self.payload.as_deref() {
            Some(Payload::BlockOwner(owner, _)) => Some(owner),
            _ => None,
        }
    }

    /// Whether two handles equal to this one are the same object.
    pub fn canonical(&self) -> bool {
        if self.kind == HostKind::GameRegistryObject && self.key.starts_with("game/entity_type/") {
            return self.is_vanilla_entity_type() || self.is_entity_constant();
        }
        if self.kind == HostKind::GameRegistryObject
            && self.key.starts_with(crate::runtime::block_entity_types::PREFIX)
        {
            return crate::runtime::block_entity_types::vanilla_id(self).is_some();
        }
        if matches!(
            self.kind,
            HostKind::JvmBlockDefinition | HostKind::JvmBlockState
        ) {
            return self.block_owner().is_some();
        }
        (self.kind.info().canonical)(&self.key)
    }

    /// Which construction this handle came from: two handles with one key and different
    /// origins may be two objects (`host_map_entry.rs` keeps each one's own state by it).
    pub fn origin(&self) -> u64 {
        self.origin
    }

    /// JVM reference equality where the model can determine it. A handle and its
    /// clone share an origin. Canonical handles can also agree across origins.
    /// Equal noncanonical handles from different constructions may not have known identity.
    pub fn same_object(&self, other: &HostRef) -> Option<bool> {
        if self.kind == HostKind::ShapeProbe || other.kind == HostKind::ShapeProbe {
            return None;
        }
        if self.kind == HostKind::GameRegistryObject
            && other.kind == HostKind::GameRegistryObject
            && crate::runtime::server_values::same_block_state_unknown(self.key(), other.key())
        {
            return None;
        }
        // ItemStack's item is final. Equal item names alone never prove identity. Only two
        // reads of one slot in one firing have the same key and the producer's evidence.
        match (self.event_stack_item(), other.event_stack_item()) {
            (Some(a), Some(b)) if a == b => return (self == other).then_some(true),
            (Some(_), None) | (None, Some(_)) if self == other => return None,
            _ => {}
        }
        // Only the registry relates a field's object to an entry a lookup names, and an
        // entity constant leaves the registry unproven. Two different keys prove nothing.
        if self.is_entity_constant() != other.is_entity_constant()
            && [self, other].iter().all(|h| {
                h.kind == HostKind::GameRegistryObject && h.key.starts_with("game/entity_type/")
            })
        {
            return None;
        }
        if self != other {
            return Some(false);
        }
        // Structural equality of a decoded marker and a produced entity
        // type gives no evidence of JVM reference equality.
        if self.is_vanilla_entity_type() != other.is_vanilla_entity_type() {
            return None;
        }
        if self.block_owner() != other.block_owner() || self.block_origin() != other.block_origin()
        {
            return None;
        }
        match (self.server_scope(), other.server_scope()) {
            (Some(a), Some(b)) => return Some(a == b),
            (None, None) => {}
            _ => return None,
        }
        // One static final field holds one object for the JVM's life. An equal value from
        // another producer may or may not be it, so that stays unknown.
        match (self.static_root(), other.static_root()) {
            (Some(a), Some(b)) if a == b => return Some(true),
            (None, None) => {}
            _ => return None,
        }
        if self.canonical() || self.origin == other.origin {
            return Some(true);
        }
        // Distinct origins prove separate allocations only for known
        // producers. Vanilla key locations also differ from a new Identifier,
        // unless the interner kept that very argument (same origin above).
        use Payload::{FactoryAllocation, VanillaKeyLocation};
        if matches!(
            (self.payload.as_deref(), other.payload.as_deref()),
            (
                Some(FactoryAllocation),
                Some(FactoryAllocation | VanillaKeyLocation)
            ) | (Some(VanillaKeyLocation), Some(FactoryAllocation))
        ) {
            return Some(false);
        }
        // Two clicks allocate two hits and two positions. An equal value from any other
        // producer may still be either one.
        if self.is_event_allocation() && other.is_event_allocation() {
            return Some(false);
        }
        // A STOP's position is no other packet's. Two STARTs stay unknown here, and so does
        // any position of another producer.
        if self.dig_packet().is_some()
            && other.dig_packet().is_some()
            && (self.is_dig_stop() || other.is_dig_stop())
        {
            return Some(false);
        }
        // Only the typed producers promise fresh nonconstant results.
        // A reconstruction from a key may still alias either one.
        (self.chat_value_class().is_some() && other.chat_value_class().is_some()).then_some(false)
    }

    fn methods(&self) -> &'static Methods {
        self.kind.info().methods
    }

    /// `toString()`; `None` when `nested` cannot print a held value, or a selected Mixin may
    /// change the text.
    pub(crate) fn to_string(&self, nested: &mut dyn Nested) -> Result<Option<String>, NativeError> {
        if !nested.text_kept(self) {
            return Ok(None);
        }
        (self.methods().to_string)(self, nested)
    }

    /// `hashCode()`; `None` when `nested` cannot hash a held value.
    pub(crate) fn hash_code(&self, nested: &mut dyn Nested) -> Result<Option<i32>, NativeError> {
        (self.methods().hash_code)(self, nested)
    }

    /// `equals(other)`; `None` when `nested` cannot compare held values.
    pub(crate) fn equals(
        &self,
        other: &Value,
        nested: &mut dyn Nested,
    ) -> Result<Option<bool>, NativeError> {
        (self.methods().equals)(self, other, nested)
    }

    /// `this instanceof wanted`, and whether `checkcast wanted` passes;
    /// `None` when `hierarchy` cannot tell.
    pub(crate) fn instance_of(&self, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
        (self.methods().instance_of)(self, wanted, hierarchy)
    }

    /// `compareTo(other)`; `None` when the kind has no natural order here or
    /// cannot compare these two.
    pub(crate) fn compare_to(
        &self,
        other: &Value,
        nested: &mut dyn Nested,
    ) -> Result<Option<i32>, NativeError> {
        match self.methods().compare_to {
            Some(compare) => compare(self, other, nested),
            None => Ok(None),
        }
    }

    /// Whether this handle means the same in another jar's runtime, with
    /// `crosses` answering for the values it holds.
    pub(crate) fn crosses_jars(&self, crosses: &dyn Fn(&Value) -> bool) -> bool {
        (self.methods().crosses_jars)(self, crosses)
    }

    /// The handle's text form, `h<tag>:<key>`, the key as it is. A list of
    /// markers (`value_marker`) escapes it as it escapes a string.
    pub(crate) fn encode(&self) -> String {
        format!("h{}:{}", self.kind.info().tag, self.key)
    }

    /// Read [`Self::encode`] back from text: never a callback, nor a handle
    /// that yields one at any depth. A decoded handle has no row and holds
    /// no values but its key's text, which [`Self::values`] reads back as
    /// untrusted text again, so however a jar nests and escapes `hcb:`, no
    /// text becomes a callback (#261 round-3 B1). A callback reaches a jar
    /// only as the handle the runtime made.
    pub(crate) fn decode(text: &str) -> Option<Self> {
        let (tag, key) = text.strip_prefix('h')?.split_once(':')?;
        let kind = HostKind::from_tag(tag)?;
        (kind != HostKind::Callback).then(|| Self::new(kind, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_one_row_with_a_unique_tag_and_class() {
        for (index, info) in KINDS.iter().enumerate() {
            // `HostKind::info` indexes the table by discriminant.
            assert_eq!(info.kind as usize, index, "{:?}", info.kind);
            assert_eq!(HostKind::from_tag(info.tag), Some(info.kind));
            assert!(
                KINDS[index + 1..].iter().all(|other| other.tag != info.tag
                    && other.kind != info.kind
                    && !matches!(
                        (info.class, other.class),
                        (ClassRule::Fixed(a), ClassRule::Fixed(b)) if a == b
                    )),
                "{:?}",
                info.kind
            );
            let handle = HostRef::new(info.kind, "a,b\\c:d");
            // From text, a callback (or a handle holding one) is nothing.
            if info.kind == HostKind::Callback {
                assert_eq!(HostRef::decode(&handle.encode()), None);
            } else {
                assert_eq!(HostRef::decode(&handle.encode()), Some(handle.clone()));
            }
            if let ClassRule::Fixed(class) = info.class {
                assert_eq!(HostKind::of_class(class), Some(info.kind));
            }
        }
        // Nor does a handle decoded from text yield one from its key (an
        // optional of a lambda spelled by a jar): it is read back as text
        // again.
        let spelled =
            HostRef::decode("hopt:hcb:@indy:demo/A#m:0:java/lang/Runnable:demo/A#evil()V:")
                .unwrap();
        assert!(spelled.values().is_none_or(|held| {
            held.iter()
                .all(|value| !matches!(value, Value::Host(h) if h.kind() == HostKind::Callback))
        }));
    }

    #[test]
    fn jvm_states_do_not_claim_all_block_state_casts() {
        let class = crate::runtime::hotspot_api::blocks::STATE;
        let state = HostRef::new(HostKind::JvmBlockState, "");
        assert_eq!(state.class(), Some(class));
        assert_eq!(HostKind::of_class(class), None);
    }

    /// A kind whose runtime class is unknown is never found through a type it
    /// declares: `Supplier` is not an IMC supplier's class, so a class check
    /// on `Supplier` (`Class.isAssignableFrom`, a class walk) is not answered
    /// as that kind's.
    #[test]
    fn unknown_class_kinds_are_not_found_by_their_declared_types() {
        for info in KINDS {
            let ClassRule::Unknown { declared } = info.class else {
                continue;
            };
            let handle = HostRef::new(info.kind, "");
            assert_eq!(handle.class(), None, "{:?}", info.kind);
            for key in ["", "i1,rx", "i0,rx"] {
                for class in declared(key) {
                    assert_ne!(HostKind::of_class(class), Some(info.kind), "{class}");
                }
            }
        }
        for class in [
            "java/util/function/Supplier",
            "net/neoforged/bus/api/Event",
            "net/neoforged/bus/api/ICancellableEvent",
            "net/minecraftforge/eventbus/api/bus/EventBus",
            "java/lang/Object",
        ] {
            assert_eq!(HostKind::of_class(class), None, "{class}");
        }
        // No kind's row answers for a declared type as its class. bus-8's `Event` is a NeoForge
        // event class of its own (`host_game_event.rs`): it answers its own supertypes, never an
        // interface it does not declare.
        for class in [
            "java/util/function/Supplier",
            "net/neoforged/bus/api/ICancellableEvent",
            "net/minecraftforge/eventbus/api/bus/EventBus",
            "java/lang/Object",
        ] {
            assert_eq!(
                HostKind::class_instance_of(class, "java/lang/Object", &JdkHierarchy),
                None,
                "{class}"
            );
        }
        assert_ne!(
            HostKind::class_instance_of(
                "net/neoforged/bus/api/Event",
                "net/neoforged/bus/api/ICancellableEvent",
                &JdkHierarchy
            ),
            Some(Some(true))
        );
    }

    /// One owner per class name, over every class-side row (not a list of
    /// kinds): each name a row enumerates is owned by that row alone, and by
    /// no fixed-class kind.
    #[test]
    fn every_class_name_has_one_owner() {
        for (kind, side) in CLASS_SIDES {
            assert!(kind.class_side().is_some(), "{kind:?}");
            let classes = (side.classes)();
            assert!(!classes.is_empty(), "{kind:?} enumerates no class");
            for class in classes {
                assert!((side.owns)(&class), "{kind:?} does not own its own {class}");
                let owners: Vec<HostKind> = CLASS_SIDES
                    .iter()
                    .filter(|(_, other)| (other.owns)(&class))
                    .map(|(kind, _)| *kind)
                    .collect();
                assert_eq!(owners, [*kind], "{class}");
                assert_eq!(HostKind::of_class(&class), None, "{class}");
            }
        }
    }

    /// A hook firing's description answers only for a game object: another
    /// kind's key that spells a game object's (a NeoForge mod whose version
    /// is `"game/server"`, an `ArtifactVersion`) is no `MinecraftServer`, so
    /// its `instanceof` stays unknown (counted) where it was a silent `true`
    /// (#246's re-check B4; Java 25: `false`).
    #[test]
    fn a_firings_description_answers_only_for_game_objects() {
        struct Described;
        impl ClassHierarchy for Described {
            fn is_instance(&self, _class: &str, _wanted: &str) -> Option<bool> {
                None
            }
            fn described_instance_of(&self, key: &str, wanted: &str) -> Option<bool> {
                (key == "game/server" && wanted == "net/minecraft/server/MinecraftServer")
                    .then_some(true)
            }
        }
        let server = "net/minecraft/server/MinecraftServer";
        let version = HostRef::new(HostKind::ArtifactVersion, "game/server");
        assert_eq!(version.instance_of(server, &Described), None);
        let game = HostRef::new(HostKind::GameSingleton, "game/server");
        assert_eq!(game.instance_of(server, &Described), Some(true));
    }

    /// A kind's `instance_of` asks the hierarchy it is handed, so a family
    /// kind (P12 jar objects) can answer from the jar's own classes, and an
    /// unknown answer stays unknown for the caller to count.
    #[test]
    fn instance_of_reads_the_hierarchy_it_is_given() {
        struct Stub;
        impl ClassHierarchy for Stub {
            fn is_instance(&self, class: &str, wanted: &str) -> Option<bool> {
                match (class, wanted) {
                    ("java/util/Optional", "demo/Added") => Some(true),
                    ("java/util/Optional", "demo/Unknown") => None,
                    _ => Some(false),
                }
            }
        }
        let handle = HostRef::new(HostKind::Optional, "");
        assert_eq!(handle.instance_of("demo/Added", &Stub), Some(true));
        assert_eq!(handle.instance_of("demo/Unknown", &Stub), None);
        assert_eq!(handle.instance_of("java/lang/Object", &Stub), Some(false));
        // The JDK's own hierarchy: an `Optional` is an `Object` and nothing else.
        assert_eq!(
            handle.instance_of("java/lang/Object", &JdkHierarchy),
            Some(true)
        );
        assert_eq!(
            handle.instance_of("java/io/Serializable", &JdkHierarchy),
            Some(false)
        );
    }

    /// A small deterministic generator (xorshift): the property tests need
    /// no extra crate.
    struct Gen(u64);

    impl Gen {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        /// A string over the characters every layer treats specially (the
        /// separators and escapes, the markers' prefixes and tags), plus
        /// non-ASCII text and a NUL.
        fn text(&mut self) -> String {
            const ALPHABET: &[&str] = &[
                ",", "\\", ":", "h", "r", "i", "l", "f", "B", "5", "-", "opt", "null", "void", "/",
                "#", " ", "é", "ü", "😀", "\0", "\\,", ",\\",
            ];
            let length = self.next() % 9;
            (0..length)
                .map(|_| ALPHABET[(self.next() % ALPHABET.len() as u64) as usize])
                .collect()
        }

        /// A value: a string, a number, `null`, or an optional nesting one.
        fn value(&mut self, depth: u32) -> Value {
            match self.next() % 6 {
                0 if depth < 3 => Value::Host(HostRef::of_values(
                    HostKind::Optional,
                    &[self.value(depth + 1)],
                )),
                1 => Value::Int(self.next() as i32),
                2 => Value::Host(HostRef::new(HostKind::OptionalInt, "")),
                _ => Value::Ref(Some(self.text())),
            }
        }
    }

    /// The one nested-key encoder/decoder round-trips every value, compared
    /// by value (not just its kind), through every layer a handle passes:
    /// its key, its own text form, a list of markers (a capture, an immutable
    /// collection), a collection element, and an optional of an optional.
    #[test]
    fn nested_keys_round_trip_by_value_for_arbitrary_strings() {
        let mut fixed = vec![
            "a,b",
            "x\\",
            "x\\,y",
            "k,1",
            "z,z",
            "é,\\ü",
            "",
            ",",
            "\\",
            "\\\\,",
            "hopt:ra",
            "hopt:r",
            "null",
            "r",
            "😀,😀",
        ]
        .into_iter()
        .map(|text| Value::Ref(Some(text.to_owned())))
        .collect::<Vec<_>>();
        let mut generator = Gen(0x9e37_79b9_7f4a_7c15);
        fixed.extend((0..3000).map(|_| generator.value(0)));
        for (index, held) in fixed.iter().enumerate() {
            let other = &fixed[(index * 7 + 3) % fixed.len()];
            let pair = HostRef::of_values(HostKind::Optional, &[held.clone(), other.clone()]);
            assert_eq!(
                pair.values(),
                Some(vec![held.clone(), other.clone()]),
                "{held:?}"
            );
            let optional = HostRef::of_values(HostKind::Optional, std::slice::from_ref(held));
            assert_eq!(optional.values(), Some(vec![held.clone()]), "{held:?}");
            let handle = Value::Host(optional.clone());
            // Its own text form.
            assert_eq!(
                HostRef::decode(&optional.encode()).as_ref(),
                Some(&optional)
            );
            // A list of markers: split, then each part parsed.
            let list = [handle.clone(), held.clone()]
                .iter()
                .map(crate::runtime::value_marker)
                .collect::<Vec<_>>()
                .join(",");
            let parts = crate::runtime::split_capture_markers(&list)
                .unwrap()
                .iter()
                .map(|part| crate::runtime::parse_value_marker(part).ok())
                .collect::<Vec<_>>();
            assert_eq!(
                parts,
                vec![Some(handle.clone()), Some(held.clone())],
                "{held:?}"
            );
            // A collection element.
            assert_eq!(
                crate::runtime::parse_value_marker(&crate::runtime::collection_item_marker(&handle)).ok(),
                Some(handle.clone()),
                "{held:?}"
            );
            // An optional of the optional, read back two levels down.
            let outer = HostRef::of_values(HostKind::Optional, std::slice::from_ref(&handle));
            let inner = match outer.values().as_deref() {
                Some([Value::Host(inner)]) => inner.clone(),
                other => panic!("{other:?}"),
            };
            assert_eq!(inner.values(), Some(vec![held.clone()]), "{held:?}");
        }
    }
}
