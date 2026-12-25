//! Exact MC 26.3 `EntityType$Builder` / `EntityType` / `EntityDimensions` / `EntityAttachment`
//! and `BlockEntityType` / `FabricBlockEntityTypeBuilder` / `ExtendedBlockEntityType` host models.
//!
//! Bytecode verified via `javap -c -p` against `server-26.3.jar` and
//! `fabric-object-builder-api-v1-24.1.15+e2f63d3e5d.jar`:
//!
//! * `EntityType$Builder`:
//!   - Defaults: `immuneTo = BlockTags.DEFAULT_IMMUNE_TO`, `serialize = true`, `summon = true`,
//!     `fireImmune = false`, `canSpawnFarFromPlayer = (category == CREATURE || category == MISC)`,
//!     `clientTrackingRange = 5`, `updateInterval = 3`, `dimensions = EntityDimensions.scalable(0.6f, 1.8f)`
//!     (`eyeHeight = 1.8f * 0.85f` in `f32`, `fixed = false`), `spawnDimensionsScale = 1.0f`,
//!     `attachments = EntityAttachments.builder()`, `requiredFeatures = FeatureFlags.VANILLA_SET`,
//!     `lootTable = key -> Optional.of(ResourceKey.create(Registries.LOOT_TABLE, key.identifier().withPrefix("entities/")))`,
//!     `descriptionId = key -> Util.makeDescriptionId("entity", key.identifier())`,
//!     `allowedInPeaceful = true`, `trackDeltas = true`.
//!   - `immuneTo` takes `TagKey<Block>` in 26.3 (default `BlockTags.DEFAULT_IMMUNE_TO`).
//!   - `ridingOffset(y)` attaches `VEHICLE` at `(0.0, (-y) as f64, 0.0)`;
//!     `nameTagOffset(y)` attaches `NAME_TAG` at `(0.0, y as f64, 0.0)`;
//!     `passengerAttachments(float...)` attaches `PASSENGER` at `(0.0, y as f64, 0.0)` for each
//!     element (throwing `NullPointerException` if the array is `null`);
//!     `passengerAttachments(Vec3...)` attaches `PASSENGER` for each element (throwing NPE if
//!     the array is `null`, and deferring `null`-element NPE to `EntityAttachments$Builder.build`
//!     via `List.copyOf`);
//!     `attach(EntityAttachment, ...)` throws `NullPointerException` immediately when the
//!     `EntityAttachment` key is `null` (`EnumMap.computeIfAbsent`).
//!   - `requiredFeatures(FeatureFlag...)` computes `FeatureFlags.REGISTRY.subset(features)`
//!     (throwing NPE on `null` array or `null` element).
//!   - `build(ResourceKey)` throws NPE on `null` key (or `null` `Vec3` stored in attachments),
//!     computes `Util.makeDescriptionId("entity", key.identifier())` (replacing `'/'` with `'.'`
//!     in path), and constructs an `EntityType` without touching world/level state.
//! * `FabricBlockEntityTypeBuilder` / `ExtendedBlockEntityType` / `BlockEntityType`:
//!   - `create(Factory, Block...)` stores `factory` (nullable until `build()`), initializes a
//!     `HashSet<Block>`, and calls `addBlocks(blocks)` (throwing NPE if `blocks == null`).
//!   - `addBlock`, `addBlocks(Block...)`, `addBlocks(Collection)`, `canPotentiallyExecuteCommands(boolean)`
//!     mutate the builder and return `this`.
//!   - `build()` / `build(Type)` calls `Objects.requireNonNull(factory)`, snapshots the block set
//!     and `canPotentiallyExecuteCommands` flag independently onto a fresh `ExtendedBlockEntityType`,
//!     and leaves the builder reusable for subsequent `build()` calls.
//!   - `BlockEntityType.onlyOpCanSetNbt()` checks `BlockEntityTypes.OP_ONLY_CUSTOM_DATA.contains(this)`;
//!     `ExtendedBlockEntityType.onlyOpCanSetNbt()` returns the explicit `Boolean` if non-null, else
//!     delegates to `super.onlyOpCanSetNbt()`.
//!   - `FabricBlockEntityType.addValidBlock(Block)` calls `Objects.requireNonNull(block, "block")`
//!     and adds `block` to `validBlocks`.
//!
//! Honesty rules:
//! * After `StdHost::counted_numeric_answered` is set (and unless the interpreter's
//!   `primitive_origin` proves the arguments clean on the interpreter path; HotSpot never has
//!   such a proof), any builder setter that consumes a primitive (`float`, `int`, `double`,
//!   `boolean`, `float[]`) marks its facet uncertain so reading it back counts rather than
//!   returning an unproven number/boolean.
//! * Zero-argument constant setters (`noUpdateInterval`, `noLootTable`, `fireImmune`, etc.)
//!   write a constant and clear uncertainty on that specific facet only.
//! * Forged handles without matching live `origin` never authorize reads or mutations.

use crate::runtime::jar_object::{self, Numbers};
use crate::runtime::{
    HostKind, HostRef, MethodRef, NativeError, StdHost, Value, expect_float, expect_int,
    host_creative_tab, host_ids,
};
use std::collections::BTreeMap;

pub(crate) const ENTITY_BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
pub(crate) const ENTITY_TYPE: &str = "net/minecraft/world/entity/EntityType";
pub(crate) const ENTITY_DIMENSIONS: &str = "net/minecraft/world/entity/EntityDimensions";
pub(crate) const ENTITY_ATTACHMENT: &str = "net/minecraft/world/entity/EntityAttachment";
pub(crate) const BLOCK_ENTITY_TYPE: &str = "net/minecraft/world/level/block/entity/BlockEntityType";
pub(crate) const FABRIC_BE_BUILDER: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder";
pub(crate) const FABRIC_BE_TYPE: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityType";
pub(crate) const EXTENDED_BE_TYPE: &str =
    "net/fabricmc/fabric/impl/object/builder/ExtendedBlockEntityType";
pub(crate) const BLOCK_TAGS: &str = "net/minecraft/tags/BlockTags";

/// MC 26.3 `EntityAttachment` enum constants, in declaration/ordinal order.
const ATTACHMENT_NAMES: [&str; 4] = ["PASSENGER", "VEHICLE", "NAME_TAG", "WARDEN_CHEST"];

/// MC 26.3 `BlockEntityTypes.OP_ONLY_CUSTOM_DATA` (`server-26.3.jar`).
const OP_ONLY_BLOCK_ENTITIES: [&str; 6] = [
    "minecraft:command_block",
    "minecraft:lectern",
    "minecraft:sign",
    "minecraft:hanging_sign",
    "minecraft:mob_spawner",
    "minecraft:trial_spawner",
];

/// Per-facet uncertainty bits for `EntityType$Builder` / `EntityType`.
pub mod facet {
    pub const DIMENSIONS: u32 = 1 << 0;
    pub const SPAWN_SCALE: u32 = 1 << 1;
    pub const TRACKING: u32 = 1 << 2;
    pub const INTERVAL: u32 = 1 << 3;
    pub const ATTACHMENTS: u32 = 1 << 4;
    pub const FEATURES: u32 = 1 << 5;
    pub const IMMUNE_TO: u32 = 1 << 6;
    pub const LOOT: u32 = 1 << 7;
    pub const ALL: u32 = u32::MAX;
}

/// Recorded attachment points by `EntityAttachment` kind.
/// `None` represents a `null` `Vec3` appended via `attach`/`vehicleAttachment`/`passengerAttachments`,
/// which `ArrayList.add` accepts and `EntityAttachments$Builder.build` (`List.copyOf`) later rejects
/// with `NullPointerException`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Attachments {
    pub passenger: Vec<Option<[f64; 3]>>,
    pub vehicle: Vec<Option<[f64; 3]>>,
    pub name_tag: Vec<Option<[f64; 3]>>,
    pub warden_chest: Vec<Option<[f64; 3]>>,
}

impl Attachments {
    fn push(&mut self, kind: &str, point: Option<[f64; 3]>) -> bool {
        match kind {
            "PASSENGER" => self.passenger.push(point),
            "VEHICLE" => self.vehicle.push(point),
            "NAME_TAG" => self.name_tag.push(point),
            "WARDEN_CHEST" => self.warden_chest.push(point),
            _ => return false,
        }
        true
    }

    fn has_null_point(&self) -> bool {
        self.passenger
            .iter()
            .chain(&self.vehicle)
            .chain(&self.name_tag)
            .chain(&self.warden_chest)
            .any(Option::is_none)
    }
}

#[derive(Debug, Clone)]
struct EntityBuilderRow {
    origin: u64,
    /// `true` when constructed with a `null` `MobCategory` (not tracked by `entity_registration`).
    standalone: bool,
    category: Option<String>,
    width: f32,
    height: f32,
    eye_height: f32,
    spawn_dimensions_scale: f32,
    immune_to: Option<Value>,
    required_features: Option<u64>,
    attachments: Attachments,
    serialize: bool,
    summon: bool,
    fire_immune: bool,
    can_spawn_far: bool,
    tracking: i32,
    interval: i32,
    explicit_no_loot: bool,
    peaceful: bool,
    track_deltas: bool,
    uncertain: u32,
}

impl EntityBuilderRow {
    fn new(origin: u64, standalone: bool, category: Option<String>) -> Self {
        let can_spawn_far = matches!(category.as_deref(), Some("CREATURE" | "MISC"));
        Self {
            origin,
            standalone,
            category,
            width: 0.6_f32,
            height: 1.8_f32,
            eye_height: 1.8_f32 * 0.85_f32,
            spawn_dimensions_scale: 1.0_f32,
            immune_to: Some(default_immune_to_tag()),
            required_features: Some(host_creative_tab::FEATURE_VANILLA_SET),
            attachments: Attachments::default(),
            serialize: true,
            summon: true,
            fire_immune: false,
            can_spawn_far,
            tracking: 5,
            interval: 3,
            explicit_no_loot: false,
            peaceful: true,
            track_deltas: true,
            uncertain: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct BuiltEntityRow {
    origin: u64,
    standalone: bool,
    category: Option<String>,
    width: f32,
    height: f32,
    eye_height: f32,
    spawn_dimensions_scale: f32,
    immune_to: Option<Value>,
    required_features: Option<u64>,
    attachments: Attachments,
    serialize: bool,
    summon: bool,
    fire_immune: bool,
    can_spawn_far: bool,
    tracking: i32,
    interval: i32,
    explicit_no_loot: bool,
    peaceful: bool,
    track_deltas: bool,
    key_id: String,
    description_id: String,
    uncertain: u32,
    registered: bool,
}

#[derive(Debug, Clone, Copy)]
struct DimensionsRow {
    origin: u64,
    width: f32,
    height: f32,
    eye_height: f32,
    fixed: bool,
    uncertain: bool,
}

#[derive(Debug, Clone)]
struct BlockEntityBuilderRow {
    origin: u64,
    factory: Option<Value>,
    blocks: Vec<Value>,
    can_execute_commands: Option<bool>,
    uncertain_op_nbt: bool,
}

#[derive(Debug, Clone)]
struct BlockEntityTypeRow {
    origin: u64,
    extended: bool,
    valid_blocks: Vec<Value>,
    can_execute_commands: Option<bool>,
    uncertain_op_nbt: bool,
    registered: bool,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct State {
    entity_builders: BTreeMap<String, EntityBuilderRow>,
    built_entities: BTreeMap<String, BuiltEntityRow>,
    dimensions: BTreeMap<String, DimensionsRow>,
    be_builders: BTreeMap<String, BlockEntityBuilderRow>,
    block_entities: BTreeMap<String, BlockEntityTypeRow>,
    /// Static `EntityAttachment` constants, keyed as `<class>.<NAME>`.
    constants: BTreeMap<String, Value>,
}

impl State {
    pub(crate) fn entry_count(&self) -> usize {
        self.entity_builders.len()
            + self.built_entities.len()
            + self.dimensions.len()
            + self.be_builders.len()
            + self.block_entities.len()
    }

    pub(crate) fn retain_keys(&mut self, keep: impl Fn(&str) -> bool) {
        self.entity_builders.retain(|k, _| keep(k));
        self.built_entities.retain(|k, _| keep(k));
        self.dimensions.retain(|k, _| keep(k));
        self.be_builders.retain(|k, _| keep(k));
        self.block_entities.retain(|k, _| keep(k));
    }

    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        out.extend(self.constants.values().filter_map(jar_object::object_key));
        for row in self.entity_builders.values() {
            if let Some(tag) = &row.immune_to {
                push_value_root(tag, out);
            }
        }
        for row in self.built_entities.values() {
            if let Some(tag) = &row.immune_to {
                push_value_root(tag, out);
            }
        }
        for row in self.be_builders.values() {
            if let Some(factory) = &row.factory {
                push_value_root(factory, out);
            }
            for block in &row.blocks {
                push_value_root(block, out);
            }
        }
        for row in self.block_entities.values() {
            for block in &row.valid_blocks {
                push_value_root(block, out);
            }
        }
    }

    pub(crate) fn note_registered(&mut self, registry: &str, value: &Value) {
        let Some(key) = jar_object::instance_key(value) else {
            return;
        };
        match registry {
            "minecraft:entity_type" => {
                if let Some(row) = self.built_entities.get_mut(key) {
                    row.registered = true;
                }
            }
            "minecraft:block_entity_type" => {
                if let Some(row) = self.block_entities.get_mut(key) {
                    row.registered = true;
                }
            }
            _ => {}
        }
    }
}

fn push_value_root<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::Ref(Some(text)) => out.push(text.as_str()),
        Value::Host(handle) => {
            if let Some(key) = jar_object::object_key(value) {
                out.push(key);
            } else {
                out.push(handle.key());
            }
        }
        _ => {}
    }
}

fn npe(message: impl Into<String>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

/// Canonical `BlockTags.DEFAULT_IMMUNE_TO` (`minecraft:block` / `minecraft:default_immune_to`).
pub(crate) fn default_immune_to_tag() -> Value {
    host_ids::tag_key(
        &host_ids::registry_key_of("minecraft:block"),
        &host_ids::identifier_of_text("minecraft:default_immune_to"),
        Some("minecraft:default_immune_to".to_owned()),
    )
}

/// MC 26.3 `Util.makeDescriptionId("entity", id)`:
/// `"entity." + namespace + "." + path.replace('/', '.')`.
pub fn make_entity_description_id(id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("entity.{namespace}.{}", path.replace('/', "."))
}

/// MC 26.3 `EntityType.toShortString()`: substring after the last `'.'` of `descriptionId`.
pub fn entity_short_string(description_id: &str) -> &str {
    match description_id.rfind('.') {
        Some(idx) => &description_id[idx + 1..],
        None => description_id,
    }
}

/// MC 26.3 default loot table key for an entity key `ns:path`:
/// `ResourceKey.create(Registries.LOOT_TABLE, id.withPrefix("entities/"))`.
pub fn default_entity_loot_table(id: &str) -> Value {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let loot_id = format!("{namespace}:entities/{path}");
    host_ids::resource_key_named("minecraft:loot_table", &loot_id)
}

fn attachment_constant(
    state: &mut State,
    numbers: Option<&mut Numbers<'_>>,
    name: &str,
) -> Option<Result<Value, NativeError>> {
    ATTACHMENT_NAMES.contains(&name).then_some(())?;
    let slot = format!("{ENTITY_ATTACHMENT}.{name}");
    if let Some(existing) = state.constants.get(&slot) {
        return Some(Ok(existing.clone()));
    }
    let value = match numbers?.handle(ENTITY_ATTACHMENT) {
        Ok(v) => v,
        Err(err) => return Some(Err(err)),
    };
    state.constants.insert(slot, value.clone());
    Some(Ok(value))
}

fn attachment_name(state: &State, value: &Value) -> Option<&'static str> {
    if let Some(name) = ATTACHMENT_NAMES.iter().copied().find(|name| {
        state
            .constants
            .get(&format!("{ENTITY_ATTACHMENT}.{name}"))
            .is_some_and(|c| c == value)
    }) {
        return Some(name);
    }
    crate::runtime::expect_ref(value)
        .and_then(|s| s.strip_prefix("enum/net/minecraft/world/entity/EntityAttachment/"))
        .and_then(|name| ATTACHMENT_NAMES.iter().copied().find(|&c| c == name))
}

/// `EntityAttachment.values()`: constants in ordinal order.
pub(crate) fn enum_values(
    state: &mut State,
    owner: &str,
    mut numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Vec<Value>, NativeError>> {
    if owner != ENTITY_ATTACHMENT {
        return None;
    }
    let constants = ATTACHMENT_NAMES
        .iter()
        .map(|name| attachment_constant(state, numbers.as_deref_mut(), name))
        .collect::<Option<Vec<_>>>()?;
    Some(constants.into_iter().collect())
}

/// Static fields owned by this module: `BlockTags.DEFAULT_IMMUNE_TO` and `EntityAttachment.*`.
pub(crate) fn static_field(
    state: &mut State,
    r: &MethodRef,
    numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Value, NativeError>> {
    if r.owner == BLOCK_TAGS
        && r.name == "DEFAULT_IMMUNE_TO"
        && r.descriptor == "Lnet/minecraft/tags/TagKey;"
    {
        return Some(Ok(default_immune_to_tag()));
    }
    if r.owner == ENTITY_ATTACHMENT
        && r.descriptor == "Lnet/minecraft/world/entity/EntityAttachment;"
    {
        return attachment_constant(state, numbers, &r.name);
    }
    None
}

fn live_handle(value: &Value, expected_class: &str) -> Option<(String, u64)> {
    let Value::Host(h) = value else {
        return None;
    };
    if h.kind() != HostKind::JarObject || h.class() != Some(expected_class) {
        return None;
    }
    Some((h.key().to_owned(), h.origin()))
}

fn live_handle_any_of(value: &Value, expected_classes: &[&str]) -> Option<(String, u64, String)> {
    let Value::Host(h) = value else {
        return None;
    };
    if h.kind() != HostKind::JarObject {
        return None;
    }
    let cls = h.class()?;
    expected_classes
        .contains(&cls)
        .then(|| (h.key().to_owned(), h.origin(), cls.to_owned()))
}

fn extract_resource_key_id(arg: &Value) -> Option<String> {
    host_ids::key_location(arg)
        .and_then(|v| host_ids::identifier_key(&v).map(str::to_owned))
        .or_else(|| host_ids::identifier_key(arg).map(str::to_owned))
        .or_else(|| crate::runtime::expect_ref(arg).cloned())
}

fn vec3_coords(value: &Value) -> Option<[f64; 3]> {
    if let Value::Host(h) = value
        && h.kind() == HostKind::GameValue
        && let Some(coords) = h
            .key()
            .strip_prefix("client/vec3/")
            .or_else(|| h.key().strip_prefix("vec3/"))
    {
        let mut parts = coords.split(',');
        let x = parts.next()?.parse::<f64>().ok()?;
        let y = parts.next()?.parse::<f64>().ok()?;
        let z = parts.next()?.parse::<f64>().ok()?;
        if parts.next().is_none() {
            return Some([x, y, z]);
        }
    }
    None
}

fn add_unique_block(blocks: &mut Vec<Value>, block: Value) {
    if !blocks.contains(&block) {
        blocks.push(block);
    }
}

impl StdHost {
    /// Whether `counted_numeric_answered` is currently set on this host.
    pub fn is_counted_numeric_answered(&self) -> bool {
        self.counted_numeric_answered
    }

    /// Test helper: simulate an earlier counted numeric host call on this host.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn mark_counted_numeric_for_test(&mut self) {
        self.counted_numeric_answered = true;
    }

    /// Whether `handle` is a live `EntityType` constructed by either `entity_registration`
    /// or `entity_builder` (including `null`-category builders).
    pub fn is_built_entity_type_exact(&self, handle: &HostRef) -> bool {
        self.is_built_entity_type(handle)
            || (handle.kind() == HostKind::JarObject
                && self
                    .entity_builder
                    .built_entities
                    .get(handle.key())
                    .is_some_and(|row| row.origin == handle.origin()))
    }

    /// Uncertain facets mask for a built `EntityType` (empty = `0` when all fields are exact).
    pub fn entity_type_uncertain_facets(&self, value: &Value) -> Option<u32> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin).then_some(row.uncertain)
    }

    /// Exact `f32` `(width, height, eyeHeight)` of a built `EntityType` when `DIMENSIONS` is known.
    pub fn entity_type_exact_dims(&self, value: &Value) -> Option<(f32, f32, f32)> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin && (row.uncertain & facet::DIMENSIONS) == 0).then_some((
            row.width,
            row.height,
            row.eye_height,
        ))
    }

    /// Exact `spawnDimensionsScale` of a built `EntityType` when `SPAWN_SCALE` is known.
    pub fn entity_type_spawn_dimensions_scale(&self, value: &Value) -> Option<f32> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin && (row.uncertain & facet::SPAWN_SCALE) == 0)
            .then_some(row.spawn_dimensions_scale)
    }

    /// Exact `MobCategory` name of a built `EntityType` (`Some(None)` if constructed with `null`).
    pub fn entity_type_category(&self, value: &Value) -> Option<Option<&str>> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin).then_some(row.category.as_deref())
    }

    /// Exact `descriptionId` (`Util.makeDescriptionId("entity", id)`) of a built `EntityType`.
    pub fn entity_type_description_id(&self, value: &Value) -> Option<&str> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin).then_some(row.description_id.as_str())
    }

    /// Default loot table key of a built `EntityType`: `Some(None)` when `noLootTable()` was set,
    /// `Some(Some(ResourceKey))` for the default `entities/<path>` key, `None` if unknown/tainted.
    pub fn entity_type_default_loot_table(&self, value: &Value) -> Option<Option<Value>> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin || (row.uncertain & facet::LOOT) != 0 {
            return None;
        }
        if row.explicit_no_loot {
            Some(None)
        } else {
            Some(Some(default_entity_loot_table(&row.key_id)))
        }
    }

    /// Required feature mask of a built `EntityType`, `None` if unknown/tainted.
    pub fn entity_type_required_features(&self, value: &Value) -> Option<u64> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin || (row.uncertain & facet::FEATURES) != 0 {
            return None;
        }
        row.required_features
    }

    /// `immuneTo` `TagKey<Block>` of a built `EntityType`, `None` if unknown/tainted.
    pub fn entity_type_immune_to(&self, value: &Value) -> Option<Option<Value>> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin || (row.uncertain & facet::IMMUNE_TO) != 0 {
            return None;
        }
        Some(row.immune_to.clone())
    }

    /// Explicit attachments recorded on a built `EntityType`, `None` if unknown/tainted.
    pub fn entity_type_attachments(&self, value: &Value) -> Option<&Attachments> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin && (row.uncertain & facet::ATTACHMENTS) == 0)
            .then_some(&row.attachments)
    }

    /// Whether a built `EntityType` has been passed to `Registry.register(ENTITY_TYPE, ...)`.
    pub fn is_registered_entity_type(&self, value: &Value) -> bool {
        let Some((k, origin)) = live_handle(value, ENTITY_TYPE) else {
            return false;
        };
        self.entity_builder
            .built_entities
            .get(&k)
            .is_some_and(|row| row.origin == origin && row.registered)
    }

    /// Bridge helper for `EntityType$Builder.passengerAttachments(float...)` with exact
    /// `counted_numeric_answered` tracking.
    pub fn entity_builder_passenger_floats(
        &mut self,
        receiver: &Value,
        elements: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        let tainted = self.counted_numeric_answered;
        let row = self.entity_builder.entity_builders.get_mut(&k)?;
        if row.origin != origin {
            return None;
        }
        let mut points = Vec::with_capacity(elements.len());
        for element in elements {
            let Value::Float(y) = element else {
                return None;
            };
            points.push(Some([0.0_f64, f64::from(*y as f32), 0.0_f64]));
        }
        if tainted && !elements.is_empty() {
            row.uncertain |= facet::ATTACHMENTS;
        }
        row.attachments.passenger.extend(points);
        if !row.standalone {
            let method = MethodRef {
                owner: ENTITY_BUILDER.into(),
                name: "passengerAttachments".into(),
                descriptor: format!("([F)L{ENTITY_BUILDER};"),
            };
            let _ = self.capture_passenger_offsets(&method, receiver, elements);
        }
        Some(Ok(receiver.clone()))
    }

    /// Bridge helper for `EntityType$Builder.passengerAttachments(Vec3...)`.
    pub fn entity_builder_passenger_vec3s(
        &mut self,
        receiver: &Value,
        points: &[Option<[f64; 3]>],
    ) -> Option<Result<Value, NativeError>> {
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        let tainted = self.counted_numeric_answered;
        let row = self.entity_builder.entity_builders.get_mut(&k)?;
        if row.origin != origin {
            return None;
        }
        if tainted && !points.is_empty() {
            row.uncertain |= facet::ATTACHMENTS;
        }
        row.attachments.passenger.extend_from_slice(points);
        Some(Ok(receiver.clone()))
    }

    /// Bridge helper for `EntityType$Builder.vehicleAttachment(Vec3)` and
    /// `attach(EntityAttachment, Vec3)` with already-decoded coordinates (or `None` for null `Vec3`).
    pub fn entity_builder_attach_vec3(
        &mut self,
        receiver: &Value,
        attachment_kind: &str,
        point: Option<[f64; 3]>,
    ) -> Option<Result<Value, NativeError>> {
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        let tainted = self.counted_numeric_answered;
        let row = self.entity_builder.entity_builders.get_mut(&k)?;
        if row.origin != origin {
            return None;
        }
        if !row.attachments.push(attachment_kind, point) {
            return None;
        }
        if tainted {
            row.uncertain |= facet::ATTACHMENTS;
        }
        Some(Ok(receiver.clone()))
    }

    /// Bridge helper for `EntityType$Builder.requiredFeatures(FeatureFlag...)`.
    pub fn entity_builder_required_features(
        &mut self,
        receiver: &Value,
        flags: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        let row = self.entity_builder.entity_builders.get_mut(&k)?;
        if row.origin != origin {
            return None;
        }
        let mut mask = 0_u64;
        let mut known = true;
        for flag in flags {
            if matches!(flag, Value::Ref(None)) {
                return Some(Err(npe(
                    "Cannot read field \"universe\" because \"flag\" is null",
                )));
            }
            match host_creative_tab::feature_flag_mask(flag) {
                Some(bit) => mask |= bit,
                None => known = false,
            }
        }
        if known {
            row.required_features = Some(mask);
            row.uncertain &= !facet::FEATURES;
        } else {
            row.required_features = None;
            row.uncertain |= facet::FEATURES;
        }
        Some(Ok(receiver.clone()))
    }

    /// Bridge helper: record a HotSpot JVM-allocated `BlockEntityType` / `ExtendedBlockEntityType`.
    pub fn register_jvm_block_entity_type(
        &mut self,
        product: &Value,
        extended: bool,
        valid_blocks: Vec<Value>,
        can_execute_commands: Option<bool>,
        uncertain_op_nbt: bool,
    ) -> bool {
        let expected = if extended {
            EXTENDED_BE_TYPE
        } else {
            BLOCK_ENTITY_TYPE
        };
        let Some((k, origin)) = live_handle(product, expected) else {
            return false;
        };
        let mut deduped = Vec::with_capacity(valid_blocks.len());
        for b in valid_blocks {
            add_unique_block(&mut deduped, b);
        }
        self.entity_builder.block_entities.insert(
            k,
            BlockEntityTypeRow {
                origin,
                extended,
                valid_blocks: deduped,
                can_execute_commands,
                uncertain_op_nbt,
                registered: false,
            },
        );
        true
    }

    /// Bridge helper: add a valid block to a tracked `BlockEntityType`.
    pub fn block_entity_add_valid_block(&mut self, product: &Value, block: Value) -> bool {
        let Some((k, origin, _)) =
            live_handle_any_of(product, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])
        else {
            return false;
        };
        let Some(row) = self.entity_builder.block_entities.get_mut(&k) else {
            return false;
        };
        if row.origin != origin {
            return false;
        }
        add_unique_block(&mut row.valid_blocks, block);
        true
    }

    /// Bridge helper: query `onlyOpCanSetNbt()` on a tracked `BlockEntityType`.
    /// Returns `Some(Some(flag))` when known, `Some(None)` when tainted (must count), `None` if untracked.
    pub fn block_entity_only_op_can_set_nbt(&self, product: &Value) -> Option<Option<bool>> {
        if let Some(id) = crate::runtime::game_object::handle_key(product).and_then(|k| {
            k.strip_prefix("client/block-entity-type/")
                .or_else(|| k.strip_prefix("client/block_entity_type/"))
        }) {
            return Some(Some(OP_ONLY_BLOCK_ENTITIES.contains(&id)));
        }
        let (k, origin, _) = live_handle_any_of(product, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])?;
        let row = self.entity_builder.block_entities.get(&k)?;
        if row.origin != origin {
            return None;
        }
        if row.extended {
            if row.uncertain_op_nbt {
                return Some(None);
            }
            if let Some(explicit) = row.can_execute_commands {
                return Some(Some(explicit));
            }
        }
        // Any mod-constructed BlockEntityType is not in vanilla `OP_ONLY_CUSTOM_DATA`.
        Some(Some(false))
    }

    /// Bridge helper: check whether `block` is in `validBlocks` of a tracked `BlockEntityType`.
    pub fn block_entity_contains_block(&self, product: &Value, block: &Value) -> Option<bool> {
        let (k, origin, _) = live_handle_any_of(product, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])?;
        let row = self.entity_builder.block_entities.get(&k)?;
        if row.origin != origin {
            return None;
        }
        Some(row.valid_blocks.contains(block))
    }

    /// Bridge helper: snapshot of valid blocks of a tracked `BlockEntityType`.
    pub fn block_entity_valid_blocks(&self, product: &Value) -> Option<&[Value]> {
        let (k, origin, _) = live_handle_any_of(product, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])?;
        let row = self.entity_builder.block_entities.get(&k)?;
        (row.origin == origin).then_some(row.valid_blocks.as_slice())
    }

    /// Hook called at the start of `StdHost::allocating_call`, before `entity_registration`.
    /// Handles new MC 26.3 `EntityType$Builder`, `EntityType`, `EntityDimensions`,
    /// `EntityAttachment`, `FabricBlockEntityTypeBuilder`, `ExtendedBlockEntityType`, and
    /// `BlockEntityType` operations while keeping `entity_registration` synchronized for
    /// backwards compatibility with existing callers/tests.
    pub(crate) fn entity_builder_allocating_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        numbers: &mut Numbers<'_>,
    ) -> Option<Result<Value, NativeError>> {
        match receiver {
            None => self.entity_builder_static_call(r, args, Some(numbers)),
            Some(recv) => self.entity_builder_instance_call(r, recv, args, Some(numbers)),
        }
    }

    /// Hook called in `StdHost::invoke` (non-allocating static calls).
    pub(crate) fn entity_builder_static_call_no_alloc(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        self.entity_builder_static_call(r, args, None)
    }

    /// Hook called in `StdHost::invoke_instance` (non-allocating instance calls).
    pub(crate) fn entity_builder_instance_call_no_alloc(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        self.entity_builder_instance_call(r, receiver, args, None)
    }

    /// Hook called right after `entity_registration::static_call` / `instance_call` in
    /// `allocating_call` when `entity_registration` created a builder or built an entity,
    /// keeping `entity_builder` metadata in sync without stealing allocation numbers.
    pub(crate) fn entity_builder_observe_registration_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        result: &Value,
    ) {
        if receiver.is_none()
            && r.owner == ENTITY_BUILDER
            && matches!(r.name.as_str(), "of" | "createNothing")
            && let Some((k, origin)) = live_handle(result, ENTITY_BUILDER)
        {
            let cat_arg = if r.name == "of" {
                args.get(1)
            } else {
                args.first()
            };
            let cat = cat_arg.and_then(|v| self.mob_category_name(v));
            self.entity_builder
                .entity_builders
                .insert(k, EntityBuilderRow::new(origin, false, cat));
            return;
        }
        if let Some(recv) = receiver
            && r.owner == ENTITY_BUILDER
            && r.name == "build"
            && let Some((bk, b_origin)) = live_handle(recv, ENTITY_BUILDER)
            && let Some((ek, e_origin)) = live_handle(result, ENTITY_TYPE)
        {
            let builder = self
                .entity_builder
                .entity_builders
                .remove(&bk)
                .filter(|b| b.origin == b_origin)
                .unwrap_or_else(|| EntityBuilderRow::new(b_origin, false, None));
            let key_id = args
                .first()
                .and_then(extract_resource_key_id)
                .unwrap_or_default();
            let description_id = make_entity_description_id(&key_id);
            self.entity_builder.built_entities.insert(
                ek,
                BuiltEntityRow {
                    origin: e_origin,
                    standalone: false,
                    category: builder.category,
                    width: builder.width,
                    height: builder.height,
                    eye_height: builder.eye_height,
                    spawn_dimensions_scale: builder.spawn_dimensions_scale,
                    immune_to: builder.immune_to,
                    required_features: builder.required_features,
                    attachments: builder.attachments,
                    serialize: builder.serialize,
                    summon: builder.summon,
                    fire_immune: builder.fire_immune,
                    can_spawn_far: builder.can_spawn_far,
                    tracking: builder.tracking,
                    interval: builder.interval,
                    explicit_no_loot: builder.explicit_no_loot,
                    peaceful: builder.peaceful,
                    track_deltas: builder.track_deltas,
                    key_id,
                    description_id,
                    uncertain: builder.uncertain,
                    registered: false,
                },
            );
        }
    }

    fn mob_category_name(&self, value: &Value) -> Option<String> {
        let names = [
            "MONSTER",
            "CREATURE",
            "AMBIENT",
            "AXOLOTLS",
            "UNDERGROUND_WATER_CREATURE",
            "WATER_CREATURE",
            "WATER_AMBIENT",
            "MISC",
        ];
        if let Some(text) = crate::runtime::expect_ref(value)
            && let Some(name) = text.strip_prefix("enum/net/minecraft/world/entity/MobCategory/")
            && names.contains(&name)
        {
            return Some(name.to_owned());
        }
        // Check `entity_registration` via its `name()` method indirectly by matching host handle key.
        // We don't need private fields of `entity_registration`: any constant we see on `of`/`createNothing`
        // that wasn't a string enum is a `MobCategory#n` jar object whose name we read via `entity_registration`.
        let mut reg = self.entity_registration.clone();
        let method = MethodRef {
            owner: "net/minecraft/world/entity/MobCategory".into(),
            name: "name".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };
        match crate::runtime::entity_registration::instance_call(&mut reg, &method, value, &[], None) {
            Some(Ok(Value::Ref(Some(name)))) if names.contains(&name.as_str()) => Some(name),
            _ => None,
        }
    }

    fn entity_builder_static_call(
        &mut self,
        r: &MethodRef,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        // `EntityType$Builder.of(factory, null)` / `createNothing(null)`:
        // MC 26.3 uses `if_acmpeq` against CREATURE/MISC, so `null` category is valid and sets
        // `canSpawnFarFromPlayer = false`. `entity_registration` declines `null` category.
        if r.owner == ENTITY_BUILDER
            && ((r.name == "of"
                && r.descriptor
                    == "(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
                && args.len() == 2
                && matches!(args[1], Value::Ref(None)))
                || (r.name == "createNothing"
                    && r.descriptor
                        == "(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
                    && args.len() == 1
                    && matches!(args[0], Value::Ref(None))))
        {
            let v = match numbers?.handle(ENTITY_BUILDER) {
                Ok(v) => v,
                Err(err) => return Some(Err(err)),
            };
            let (k, origin) = live_handle(&v, ENTITY_BUILDER)?;
            self.entity_builder
                .entity_builders
                .insert(k, EntityBuilderRow::new(origin, true, None));
            return Some(Ok(v));
        }

        // `EntityDimensions.scalable(float, float)` and `EntityDimensions.fixed(float, float)`
        if r.owner == ENTITY_DIMENSIONS
            && matches!(r.name.as_str(), "scalable" | "fixed")
            && r.descriptor == format!("(FF)L{ENTITY_DIMENSIONS};")
            && args.len() == 2
        {
            let w = expect_float(r, &args[0]).ok()? as f32;
            let h = expect_float(r, &args[1]).ok()? as f32;
            let fixed = r.name == "fixed";
            let uncertain = self.counted_numeric_answered;
            let v = match numbers?.handle(ENTITY_DIMENSIONS) {
                Ok(v) => v,
                Err(err) => return Some(Err(err)),
            };
            let (k, origin) = live_handle(&v, ENTITY_DIMENSIONS)?;
            self.entity_builder.dimensions.insert(
                k,
                DimensionsRow {
                    origin,
                    width: w,
                    height: h,
                    eye_height: h * 0.85_f32,
                    fixed,
                    uncertain,
                },
            );
            return Some(Ok(v));
        }

        // `EntityAttachment.valueOf(String)`
        if r.owner == ENTITY_ATTACHMENT
            && r.name == "valueOf"
            && r.descriptor == format!("(Ljava/lang/String;)L{ENTITY_ATTACHMENT};")
            && args.len() == 1
        {
            if matches!(args[0], Value::Ref(None)) {
                return Some(Err(npe("Name is null")));
            }
            let name = crate::runtime::expect_ref(&args[0])?;
            if !ATTACHMENT_NAMES.contains(&name.as_str()) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("No enum constant {ENTITY_ATTACHMENT}.{name}")),
                    frame: None,
                }));
            }
            return attachment_constant(&mut self.entity_builder, numbers, name);
        }

        // `EntityType.getKey(EntityType<?>)` -> `BuiltInRegistries.ENTITY_TYPE.getKey(type)`
        if r.owner == ENTITY_TYPE
            && r.name == "getKey"
            && r.descriptor
                == "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;"
            && args.len() == 1
        {
            if let Value::Host(h) = &args[0]
                && h.is_vanilla_entity_type()
                && let Some(id) = h.key().strip_prefix("game/entity_type/")
            {
                return Some(Ok(host_ids::identifier_of_text(id)));
            }
            if let Some(entry) = self
                .registrations
                .iter()
                .rev()
                .find(|e| e.registry == "minecraft:entity_type" && e.value == args[0])
            {
                return Some(Ok(host_ids::identifier_of_text(&entry.id)));
            }
            return None;
        }

        // `FabricBlockEntityTypeBuilder.create(Factory, Block...)`
        if r.owner == FABRIC_BE_BUILDER
            && r.name == "create"
            && r.descriptor
                == "(Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;[Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;"
            && args.len() == 2
        {
            // `create` calls `new FabricBlockEntityTypeBuilder(factory).addBlocks(blocks)` ->
            // `Collections.addAll(this.blocks, blocks)` throws NPE if `blocks == null`.
            if matches!(args[1], Value::Ref(None)) {
                return Some(Err(npe(
                    "Cannot read the array length because \"elements\" is null",
                )));
            }
            let factory = match &args[0] {
                Value::Ref(None) => None,
                other => Some(other.clone()),
            };
            // On the interpreter/direct-StdHost path, a non-null array value may be passed as
            // an array marker (`args[1]`). Read its elements if the host holds them, or accept
            // an empty sentinel slice; unknown array contents decline rather than guessing.
            let blocks = self.read_host_array_elements(&args[1])?;
            let v = match numbers?.handle(FABRIC_BE_BUILDER) {
                Ok(v) => v,
                Err(err) => return Some(Err(err)),
            };
            let (k, origin) = live_handle(&v, FABRIC_BE_BUILDER)?;
            let mut deduped = Vec::with_capacity(blocks.len());
            for block in blocks {
                add_unique_block(&mut deduped, block);
            }
            self.entity_builder.be_builders.insert(
                k,
                BlockEntityBuilderRow {
                    origin,
                    factory,
                    blocks: deduped,
                    can_execute_commands: None,
                    uncertain_op_nbt: false,
                },
            );
            return Some(Ok(v));
        }

        None
    }

    /// Helper for `StdHost` direct tests / interpreter array arguments when no HotSpot JNI array
    /// bridge is active.
    fn read_host_array_elements(&self, arg: &Value) -> Option<Vec<Value>> {
        let key = match arg {
            Value::Host(h) => h.key(),
            Value::Ref(Some(key)) => key.as_str(),
            _ => return None,
        };
        self.heap.arrays.get(key).map(|a| a.values().into_owned())
    }

    fn entity_builder_instance_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        let marker = jar_object::value_marker_class(receiver);

        // 1. `EntityType$Builder` methods
        if marker == Some(ENTITY_BUILDER) {
            return self.entity_type_builder_call(r, receiver, args, numbers);
        }

        // 2. `EntityType` methods
        if marker == Some(ENTITY_TYPE) {
            return self.built_entity_type_call(r, receiver, args, numbers);
        }

        // 3. `EntityDimensions` methods
        if marker == Some(ENTITY_DIMENSIONS) {
            return self.entity_dimensions_call(r, receiver, args, numbers);
        }

        // 4. `EntityAttachment` enum methods
        if marker == Some(ENTITY_ATTACHMENT) {
            let name = attachment_name(&self.entity_builder, receiver)?;
            let ordinal = ATTACHMENT_NAMES.iter().position(|&c| c == name)? as i32;
            return match (r.name.as_str(), r.descriptor.as_str()) {
                ("name" | "toString", "()Ljava/lang/String;") if args.is_empty() => {
                    Some(Ok(Value::Ref(Some(name.to_owned()))))
                }
                ("ordinal", "()I") if args.is_empty() => Some(Ok(Value::Int(ordinal))),
                _ => None,
            };
        }

        // 5. `FabricBlockEntityTypeBuilder` methods
        if marker == Some(FABRIC_BE_BUILDER) {
            return self.fabric_be_builder_call(r, receiver, args, numbers);
        }

        // 6. `BlockEntityType` / `ExtendedBlockEntityType` methods
        if matches!(marker, Some(BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE))
            || crate::runtime::game_object::handle_key(receiver)
                .is_some_and(|k| k.starts_with("client/block-entity-type/"))
        {
            return self.block_entity_type_call(r, receiver, args);
        }

        None
    }

    fn entity_type_builder_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != ENTITY_BUILDER {
            return None;
        }
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        let tainted = self.counted_numeric_answered;
        let ret_builder = format!("L{ENTITY_BUILDER};");

        // `build(ResourceKey)`
        if r.name == "build"
            && r.descriptor
                == "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
            && args.len() == 1
        {
            let row = self.entity_builder.entity_builders.get(&k)?;
            if row.origin != origin {
                return None;
            }
            if matches!(args[0], Value::Ref(None)) {
                return Some(Err(npe(
                    "Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"id\" is null",
                )));
            }
            if row.attachments.has_null_point() {
                return Some(Err(npe("null")));
            }
            if !row.standalone {
                // Delegate allocation to `entity_registration` so `host.is_built_entity_type`
                // and `entity_registration.entities` remain consistent; `observe_registration_call`
                // mirrors the built row into `entity_builder.built_entities`.
                return None;
            }
            let key_id = extract_resource_key_id(&args[0])?;
            let numbers = numbers?;
            let v = match numbers.handle(ENTITY_TYPE) {
                Ok(v) => v,
                Err(err) => return Some(Err(err)),
            };
            let (ek, e_origin) = live_handle(&v, ENTITY_TYPE)?;
            let builder = self.entity_builder.entity_builders.remove(&k)?;
            let description_id = make_entity_description_id(&key_id);
            self.entity_builder.built_entities.insert(
                ek,
                BuiltEntityRow {
                    origin: e_origin,
                    standalone: true,
                    category: builder.category,
                    width: builder.width,
                    height: builder.height,
                    eye_height: builder.eye_height,
                    spawn_dimensions_scale: builder.spawn_dimensions_scale,
                    immune_to: builder.immune_to,
                    required_features: builder.required_features,
                    attachments: builder.attachments,
                    serialize: builder.serialize,
                    summon: builder.summon,
                    fire_immune: builder.fire_immune,
                    can_spawn_far: builder.can_spawn_far,
                    tracking: builder.tracking,
                    interval: builder.interval,
                    explicit_no_loot: builder.explicit_no_loot,
                    peaceful: builder.peaceful,
                    track_deltas: builder.track_deltas,
                    key_id,
                    description_id,
                    uncertain: builder.uncertain,
                    registered: false,
                },
            );
            return Some(Ok(v));
        }

        // First validate that this builder is live and owned by this host.
        let standalone = {
            let row = self.entity_builder.entity_builders.get(&k)?;
            if row.origin != origin {
                return None;
            }
            row.standalone
        };

        // Handle methods NOT implemented by `entity_registration`, PLUS exact null checks and
        // `counted_numeric_answered` tracking for all setters.
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("spawnDimensionsScale", desc)
                if desc == format!("(F){ret_builder}") && args.len() == 1 =>
            {
                let scale = expect_float(r, &args[0]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.spawn_dimensions_scale = scale;
                if tainted {
                    row.uncertain |= facet::SPAWN_SCALE;
                } else {
                    row.uncertain &= !facet::SPAWN_SCALE;
                }
                Some(Ok(receiver.clone()))
            }
            ("immuneTo", desc)
                if desc == format!("(Lnet/minecraft/tags/TagKey;){ret_builder}")
                    && args.len() == 1 =>
            {
                let tag = match &args[0] {
                    Value::Ref(None) => None,
                    other => Some(other.clone()),
                };
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.immune_to = tag;
                row.uncertain &= !facet::IMMUNE_TO;
                Some(Ok(receiver.clone()))
            }
            ("requiredFeatures", desc)
                if desc == format!("([Lnet/minecraft/world/flag/FeatureFlag;){ret_builder}")
                    && args.len() == 1 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot read the array length because \"a\" is null",
                    )));
                }
                let elements = self.read_host_array_elements(&args[0])?;
                self.entity_builder_required_features(receiver, &elements)
            }
            ("passengerAttachments", desc)
                if desc == format!("([F){ret_builder}") && args.len() == 1 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot read the array length because \"ys\" is null",
                    )));
                }
                let elements = self.read_host_array_elements(&args[0])?;
                self.entity_builder_passenger_floats(receiver, &elements)
            }
            ("passengerAttachments", desc)
                if desc == format!("([Lnet/minecraft/world/phys/Vec3;){ret_builder}")
                    && args.len() == 1 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot read the array length because \"offsets\" is null",
                    )));
                }
                let elements = self.read_host_array_elements(&args[0])?;
                let mut points = Vec::with_capacity(elements.len());
                for elem in &elements {
                    if matches!(elem, Value::Ref(None)) {
                        points.push(None);
                    } else {
                        points.push(Some(vec3_coords(elem)?));
                    }
                }
                self.entity_builder_passenger_vec3s(receiver, &points)
            }
            ("vehicleAttachment", desc)
                if desc == format!("(Lnet/minecraft/world/phys/Vec3;){ret_builder}")
                    && args.len() == 1 =>
            {
                let point = if matches!(args[0], Value::Ref(None)) {
                    None
                } else {
                    Some(vec3_coords(&args[0])?)
                };
                self.entity_builder_attach_vec3(receiver, "VEHICLE", point)
            }
            ("attach", desc)
                if desc
                    == format!(
                        "(Lnet/minecraft/world/entity/EntityAttachment;FFF){ret_builder}"
                    )
                    && args.len() == 4 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot invoke \"java.lang.Enum.ordinal()\" because \"key\" is null",
                    )));
                }
                let kind = attachment_name(&self.entity_builder, &args[0])?;
                let x = expect_float(r, &args[1]).ok()? as f32;
                let y = expect_float(r, &args[2]).ok()? as f32;
                let z = expect_float(r, &args[3]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.attachments
                    .push(kind, Some([f64::from(x), f64::from(y), f64::from(z)]));
                if tainted {
                    row.uncertain |= facet::ATTACHMENTS;
                }
                Some(Ok(receiver.clone()))
            }
            ("attach", desc)
                if desc
                    == format!(
                        "(Lnet/minecraft/world/entity/EntityAttachment;Lnet/minecraft/world/phys/Vec3;){ret_builder}"
                    )
                    && args.len() == 2 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot invoke \"java.lang.Enum.ordinal()\" because \"key\" is null",
                    )));
                }
                let kind = attachment_name(&self.entity_builder, &args[0])?;
                let point = if matches!(args[1], Value::Ref(None)) {
                    None
                } else {
                    Some(vec3_coords(&args[1])?)
                };
                self.entity_builder_attach_vec3(receiver, kind, point)
            }
            // Setters shared with `entity_registration`: mirror exact f32/taint state here, then
            // let `entity_registration` run when `!standalone` (or answer directly if `standalone`).
            ("sized", desc) if desc == format!("(FF){ret_builder}") && args.len() == 2 => {
                let w = expect_float(r, &args[0]).ok()? as f32;
                let h = expect_float(r, &args[1]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.width = w;
                row.height = h;
                row.eye_height = h * 0.85_f32;
                if tainted {
                    row.uncertain |= facet::DIMENSIONS;
                } else {
                    row.uncertain &= !facet::DIMENSIONS;
                }
                standalone.then(|| Ok(receiver.clone()))
            }
            ("eyeHeight", desc) if desc == format!("(F){ret_builder}") && args.len() == 1 => {
                let eh = expect_float(r, &args[0]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.eye_height = eh;
                if tainted {
                    row.uncertain |= facet::DIMENSIONS;
                }
                standalone.then(|| Ok(receiver.clone()))
            }
            ("clientTrackingRange", desc)
                if desc == format!("(I){ret_builder}") && args.len() == 1 =>
            {
                let range = expect_int(r, &args[0]).ok()?;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.tracking = range;
                if tainted {
                    row.uncertain |= facet::TRACKING;
                } else {
                    row.uncertain &= !facet::TRACKING;
                }
                standalone.then(|| Ok(receiver.clone()))
            }
            ("updateInterval", desc) if desc == format!("(I){ret_builder}") && args.len() == 1 => {
                let interval = expect_int(r, &args[0]).ok()?;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.interval = interval;
                if tainted {
                    row.uncertain |= facet::INTERVAL;
                } else {
                    row.uncertain &= !facet::INTERVAL;
                }
                standalone.then(|| Ok(receiver.clone()))
            }
            ("noUpdateInterval", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.interval = i32::MAX;
                // Constant write (`Integer.MAX_VALUE`): clears interval uncertainty.
                row.uncertain &= !facet::INTERVAL;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("ridingOffset", desc)
                if desc == format!("(F){ret_builder}") && matches!(args, [Value::Float(_)]) =>
            {
                let y = expect_float(r, &args[0]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.attachments
                    .vehicle
                    .push(Some([0.0, f64::from(-y), 0.0]));
                if tainted {
                    row.uncertain |= facet::ATTACHMENTS;
                }
                standalone.then(|| Ok(receiver.clone()))
            }
            ("nameTagOffset", desc)
                if desc == format!("(F){ret_builder}") && matches!(args, [Value::Float(_)]) =>
            {
                let y = expect_float(r, &args[0]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.attachments
                    .name_tag
                    .push(Some([0.0, f64::from(y), 0.0]));
                if tainted {
                    row.uncertain |= facet::ATTACHMENTS;
                }
                standalone.then(|| Ok(receiver.clone()))
            }
            ("fireImmune", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.fire_immune = true;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("noSummon", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.summon = false;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("noSave", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.serialize = false;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("canSpawnFarFromPlayer", desc)
                if desc == format!("(){ret_builder}") && args.is_empty() =>
            {
                self.entity_builder
                    .entity_builders
                    .get_mut(&k)?
                    .can_spawn_far = true;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("notInPeaceful", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.peaceful = false;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("dontTrackDeltas", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder
                    .entity_builders
                    .get_mut(&k)?
                    .track_deltas = false;
                standalone.then(|| Ok(receiver.clone()))
            }
            ("noLootTable", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.explicit_no_loot = true;
                row.uncertain &= !facet::LOOT;
                standalone.then(|| Ok(receiver.clone()))
            }
            _ => {
                // Unknown builder method: taint all facets so a reused builder never exposes
                // unproven settings.
                if let Some(row) = self.entity_builder.entity_builders.get_mut(&k) {
                    row.explicit_no_loot = false;
                    row.uncertain = facet::ALL;
                }
                None
            }
        }
    }

    fn built_entity_type_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != ENTITY_TYPE || !args.is_empty() {
            return None;
        }
        let (k, origin) = live_handle(receiver, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin || !row.registered {
            return None;
        }
        let uncertain = row.uncertain;
        // Guard tainted numeric/feature facets BEFORE `entity_registration` can answer stale values!
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("getWidth" | "getHeight", "()F")
            | ("getDimensions", "()Lnet/minecraft/world/entity/EntityDimensions;")
                if (uncertain & facet::DIMENSIONS) != 0 =>
            {
                return Some(self.unknown_host_call(r));
            }
            ("clientTrackingRange", "()I") if (uncertain & facet::TRACKING) != 0 => {
                return Some(self.unknown_host_call(r));
            }
            ("updateInterval", "()I") | ("hasUpdateInterval", "()Z")
                if (uncertain & facet::INTERVAL) != 0 =>
            {
                return Some(self.unknown_host_call(r));
            }
            ("requiredFeatures", "()Lnet/minecraft/world/flag/FeatureFlagSet;")
                if (uncertain & facet::FEATURES) != 0 =>
            {
                return Some(self.unknown_host_call(r));
            }
            ("getDefaultLootTable", "()Ljava/util/Optional;") if (uncertain & facet::LOOT) != 0 => {
                return Some(self.unknown_host_call(r));
            }
            _ => {}
        }

        // Exact new/refined getters on registered built `EntityType`:
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("hasUpdateInterval", "()Z") => {
                Some(Ok(Value::Int(i32::from(row.interval != i32::MAX))))
            }
            ("requiredFeatures", "()Lnet/minecraft/world/flag/FeatureFlagSet;") => {
                let mask = row.required_features?;
                let set = if mask == host_creative_tab::FEATURE_VANILLA_SET {
                    host_creative_tab::vanilla_feature_flag_set()
                } else {
                    host_creative_tab::new_feature_flag_set(&mut self.creative_tab, mask)
                };
                Some(Ok(set))
            }
            ("getDescriptionId" | "toString", "()Ljava/lang/String;") => {
                Some(Ok(Value::Ref(Some(row.description_id.clone()))))
            }
            ("toShortString", "()Ljava/lang/String;") => Some(Ok(Value::Ref(Some(
                entity_short_string(&row.description_id).to_owned(),
            )))),
            ("getWidth", "()F") => {
                // Exact MC 26.3 `f32` (not clamped to >= 0.0).
                Some(Ok(Value::Float(f64::from(row.width))))
            }
            ("getHeight", "()F") => Some(Ok(Value::Float(f64::from(row.height)))),
            ("getDimensions", "()Lnet/minecraft/world/entity/EntityDimensions;") => {
                let (w, h, eh) = (row.width, row.height, row.eye_height);
                let v = match numbers?.handle(ENTITY_DIMENSIONS) {
                    Ok(v) => v,
                    Err(err) => return Some(Err(err)),
                };
                let (dk, d_origin) = live_handle(&v, ENTITY_DIMENSIONS)?;
                self.entity_builder.dimensions.insert(
                    dk,
                    DimensionsRow {
                        origin: d_origin,
                        width: w,
                        height: h,
                        eye_height: eh,
                        fixed: false,
                        uncertain: false,
                    },
                );
                Some(Ok(v))
            }
            ("onlyOpCanSetNbt", "()Z") => {
                // Mod-built `EntityType` is never in vanilla `EntityTypes.OP_ONLY_CUSTOM_DATA`.
                Some(Ok(Value::Int(0)))
            }
            _ if row.standalone => {
                // Standalone `null`-category entities aren't in `entity_registration.entities`.
                match (r.name.as_str(), r.descriptor.as_str()) {
                    ("getCategory", "()Lnet/minecraft/world/entity/MobCategory;") => {
                        Some(Ok(Value::Ref(None)))
                    }
                    ("canSerialize", "()Z") => Some(Ok(Value::Int(i32::from(row.serialize)))),
                    ("canSummon", "()Z") => Some(Ok(Value::Int(i32::from(row.summon)))),
                    ("fireImmune", "()Z") => Some(Ok(Value::Int(i32::from(row.fire_immune)))),
                    ("canSpawnFarFromPlayer", "()Z") => {
                        Some(Ok(Value::Int(i32::from(row.can_spawn_far))))
                    }
                    ("isAllowedInPeaceful", "()Z") => Some(Ok(Value::Int(i32::from(row.peaceful)))),
                    ("trackDeltas", "()Z") => Some(Ok(Value::Int(i32::from(row.track_deltas)))),
                    ("clientTrackingRange", "()I") => Some(Ok(Value::Int(row.tracking))),
                    ("updateInterval", "()I") => Some(Ok(Value::Int(row.interval))),
                    ("getDefaultLootTable", "()Ljava/util/Optional;") if row.explicit_no_loot => {
                        Some(Ok(crate::runtime::host_optional::empty_optional()))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn entity_dimensions_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != ENTITY_DIMENSIONS {
            return None;
        }
        let (k, origin) = live_handle(receiver, ENTITY_DIMENSIONS)?;
        let row = *self.entity_builder.dimensions.get(&k)?;
        if row.origin != origin {
            return None;
        }
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("width", "()F") if args.is_empty() => {
                if row.uncertain {
                    return Some(self.unknown_host_call(r));
                }
                Some(Ok(Value::Float(f64::from(row.width))))
            }
            ("height", "()F") if args.is_empty() => {
                if row.uncertain {
                    return Some(self.unknown_host_call(r));
                }
                Some(Ok(Value::Float(f64::from(row.height))))
            }
            ("eyeHeight", "()F") if args.is_empty() => {
                if row.uncertain {
                    return Some(self.unknown_host_call(r));
                }
                Some(Ok(Value::Float(f64::from(row.eye_height))))
            }
            ("fixed", "()Z") if args.is_empty() => Some(Ok(Value::Int(i32::from(row.fixed)))),
            ("withEyeHeight", desc)
                if desc == format!("(F)L{ENTITY_DIMENSIONS};") && args.len() == 1 =>
            {
                let eh = expect_float(r, &args[0]).ok()? as f32;
                let uncertain = row.uncertain || self.counted_numeric_answered;
                let v = match numbers?.handle(ENTITY_DIMENSIONS) {
                    Ok(v) => v,
                    Err(err) => return Some(Err(err)),
                };
                let (dk, d_origin) = live_handle(&v, ENTITY_DIMENSIONS)?;
                self.entity_builder.dimensions.insert(
                    dk,
                    DimensionsRow {
                        origin: d_origin,
                        width: row.width,
                        height: row.height,
                        eye_height: eh,
                        fixed: row.fixed,
                        uncertain,
                    },
                );
                Some(Ok(v))
            }
            _ => None,
        }
    }

    fn fabric_be_builder_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != FABRIC_BE_BUILDER {
            return None;
        }
        let (k, origin) = live_handle(receiver, FABRIC_BE_BUILDER)?;
        let ret_builder = format!("L{FABRIC_BE_BUILDER};");
        if self
            .entity_builder
            .be_builders
            .get(&k)
            .is_none_or(|row| row.origin != origin)
        {
            return None;
        }
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("addBlock", desc)
                if desc == format!("(Lnet/minecraft/world/level/block/Block;){ret_builder}")
                    && args.len() == 1 =>
            {
                let row = self.entity_builder.be_builders.get_mut(&k)?;
                add_unique_block(&mut row.blocks, args[0].clone());
                Some(Ok(receiver.clone()))
            }
            ("addBlocks", desc)
                if desc == format!("([Lnet/minecraft/world/level/block/Block;){ret_builder}")
                    && args.len() == 1 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot read the array length because \"elements\" is null",
                    )));
                }
                let elements = self.read_host_array_elements(&args[0])?;
                let row = self.entity_builder.be_builders.get_mut(&k)?;
                for elem in elements {
                    add_unique_block(&mut row.blocks, elem);
                }
                Some(Ok(receiver.clone()))
            }
            ("addBlocks", desc)
                if desc == format!("(Ljava/util/Collection;){ret_builder}") && args.len() == 1 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot invoke \"java.util.Collection.iterator()\" because \"c\" is null",
                    )));
                }
                let elements = self.collection_elements_snapshot(&args[0])?;
                let row = self.entity_builder.be_builders.get_mut(&k)?;
                for elem in elements {
                    add_unique_block(&mut row.blocks, elem);
                }
                Some(Ok(receiver.clone()))
            }
            ("canPotentiallyExecuteCommands", desc)
                if desc == format!("(Z){ret_builder}") && args.len() == 1 =>
            {
                let flag = expect_int(r, &args[0]).ok()? != 0;
                let tainted = self.counted_numeric_answered;
                let row = self.entity_builder.be_builders.get_mut(&k)?;
                row.can_execute_commands = Some(flag);
                row.uncertain_op_nbt = tainted;
                Some(Ok(receiver.clone()))
            }
            ("build", desc)
                if (desc == format!("()L{BLOCK_ENTITY_TYPE};") && args.is_empty())
                    || (desc
                        == format!(
                            "(Lcom/mojang/datafixers/types/Type;)L{BLOCK_ENTITY_TYPE};"
                        )
                        && args.len() == 1) =>
            {
                let snapshot = self.entity_builder.be_builders.get(&k)?.clone();
                if snapshot.factory.is_none() {
                    return Some(Err(npe("null")));
                }
                let v = match numbers?.handle(EXTENDED_BE_TYPE) {
                    Ok(v) => v,
                    Err(err) => return Some(Err(err)),
                };
                let (ek, e_origin) = live_handle(&v, EXTENDED_BE_TYPE)?;
                self.entity_builder.block_entities.insert(
                    ek,
                    BlockEntityTypeRow {
                        origin: e_origin,
                        extended: true,
                        valid_blocks: snapshot.blocks,
                        can_execute_commands: snapshot.can_execute_commands,
                        uncertain_op_nbt: snapshot.uncertain_op_nbt,
                        registered: false,
                    },
                );
                Some(Ok(v))
            }
            _ => None,
        }
    }

    fn collection_elements_snapshot(&self, arg: &Value) -> Option<Vec<Value>> {
        let key = match arg {
            Value::Host(h) => h.key(),
            Value::Ref(Some(key)) => key.as_str(),
            _ => return None,
        };
        self.mutable_collections.get(key).cloned()
    }

    fn block_entity_type_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        // Direct `new BlockEntityType(BlockEntitySupplier, Set<Block>)`
        if r.owner == BLOCK_ENTITY_TYPE
            && r.name == "<init>"
            && r.descriptor
                == "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V"
            && args.len() == 2
        {
            let (k, origin, cls) =
                live_handle_any_of(receiver, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])?;
            let valid_blocks = if matches!(args[1], Value::Ref(None)) {
                Vec::new()
            } else {
                self.collection_elements_snapshot(&args[1])?
            };
            let mut deduped = Vec::with_capacity(valid_blocks.len());
            for block in valid_blocks {
                add_unique_block(&mut deduped, block);
            }
            self.entity_builder.block_entities.insert(
                k,
                BlockEntityTypeRow {
                    origin,
                    extended: cls == EXTENDED_BE_TYPE,
                    valid_blocks: deduped,
                    can_execute_commands: None,
                    uncertain_op_nbt: false,
                    registered: false,
                },
            );
            return Some(Ok(Value::Void));
        }

        // `FabricBlockEntityType.addValidBlock(Block)`
        if matches!(
            r.owner.as_str(),
            FABRIC_BE_TYPE | BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE
        ) && r.name == "addValidBlock"
            && r.descriptor == "(Lnet/minecraft/world/level/block/Block;)V"
            && args.len() == 1
        {
            let (k, origin, _) =
                live_handle_any_of(receiver, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])?;
            let row = self.entity_builder.block_entities.get_mut(&k)?;
            if row.origin != origin {
                return None;
            }
            if matches!(args[0], Value::Ref(None)) {
                return Some(Err(npe("block")));
            }
            add_unique_block(&mut row.valid_blocks, args[0].clone());
            return Some(Ok(Value::Void));
        }

        // `onlyOpCanSetNbt()`
        if matches!(r.owner.as_str(), BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE)
            && r.name == "onlyOpCanSetNbt"
            && r.descriptor == "()Z"
            && args.is_empty()
        {
            return match self.block_entity_only_op_can_set_nbt(receiver)? {
                Some(flag) => Some(Ok(Value::Int(i32::from(flag)))),
                None => Some(self.unknown_host_call(r)),
            };
        }

        // `isValid(BlockState)`
        if matches!(r.owner.as_str(), BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE)
            && r.name == "isValid"
            && r.descriptor == "(Lnet/minecraft/world/level/block/state/BlockState;)Z"
            && args.len() == 1
        {
            if matches!(args[0], Value::Ref(None)) {
                return Some(Err(npe(
                    "Cannot invoke \"net.minecraft.world.level.block.state.BlockState.getBlock()\" because \"state\" is null",
                )));
            }
            let block = self.block_of_state(&args[0])?;
            let valid = self.block_entity_contains_block(receiver, &block)?;
            return Some(Ok(Value::Int(i32::from(valid))));
        }

        None
    }

    fn block_of_state(&self, state: &Value) -> Option<Value> {
        let key = match state {
            Value::Host(h) => h.key(),
            Value::Ref(Some(k)) => k.as_str(),
            _ => return None,
        };
        if let Some(id) = key
            .strip_prefix("block-state/")
            .or_else(|| key.strip_prefix("game/block-state/"))
        {
            let block_id = id.split('[').next()?;
            return Some(crate::runtime::game_object::server_value(format!(
                "game/block/{block_id}"
            )));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, StdHost, host_ids, host_registry};

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn builder_method(name: &str, params: &str) -> MethodRef {
        method(
            ENTITY_BUILDER,
            name,
            &format!("({params})L{ENTITY_BUILDER};"),
        )
    }

    fn mob_category(host: &mut StdHost, next: &mut usize, name: &str) -> Value {
        host.allocating_static_field(
            &method(
                "net/minecraft/world/entity/MobCategory",
                name,
                "Lnet/minecraft/world/entity/MobCategory;",
            ),
            next,
        )
        .unwrap()
        .unwrap()
    }

    fn make_builder(host: &mut StdHost, next: &mut usize, category: Value) -> Value {
        let of = builder_method(
            "of",
            "Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;",
        );
        host.allocating_call(
            &of,
            None,
            &[crate::runtime::callback_marker::test_token("factory"), category],
            next,
        )
        .unwrap()
        .unwrap()
    }

    fn build_entity(host: &mut StdHost, next: &mut usize, builder: &Value, id: &str) -> Value {
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let key = host_ids::resource_key_named("minecraft:entity_type", id);
        host.allocating_call(&build, Some(builder), &[key], next)
            .unwrap()
            .unwrap()
    }

    fn register(host: &mut StdHost, registry: &str, id: &str, value: &Value) -> Value {
        let reg_call = method(
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        host.invoke(
            &reg_call,
            &[
                host_registry::registry(registry),
                host_ids::identifier_of_text(id),
                value.clone(),
            ],
        )
        .unwrap()
    }

    #[test]
    fn entity_builder_exact_26_3_setters_and_registry_flow() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let monster = mob_category(&mut host, &mut next, "MONSTER");
        let b = make_builder(&mut host, &mut next, monster);

        // All MC 26.3 builder setters including 26.3-specific TagKey immuneTo,
        // spawnDimensionsScale, attach(EntityAttachment, f, f, f), requiredFeatures,
        // noUpdateInterval, notInPeaceful, dontTrackDeltas, noLootTable.
        let immune_tag = host
            .get_static(&method(
                BLOCK_TAGS,
                "DEFAULT_IMMUNE_TO",
                "Lnet/minecraft/tags/TagKey;",
            ))
            .unwrap();
        assert_eq!(immune_tag, default_immune_to_tag());

        let passenger_enum = host
            .allocating_static_field(
                &method(
                    ENTITY_ATTACHMENT,
                    "PASSENGER",
                    "Lnet/minecraft/world/entity/EntityAttachment;",
                ),
                &mut next,
            )
            .unwrap()
            .unwrap();
        let warden_enum = host
            .allocating_static_field(
                &method(
                    ENTITY_ATTACHMENT,
                    "WARDEN_CHEST",
                    "Lnet/minecraft/world/entity/EntityAttachment;",
                ),
                &mut next,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_ATTACHMENT, "ordinal", "()I"),
                &warden_enum,
                &[]
            )
            .unwrap(),
            Value::Int(3)
        );
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_ATTACHMENT, "name", "()Ljava/lang/String;"),
                &passenger_enum,
                &[]
            )
            .unwrap(),
            Value::Ref(Some("PASSENGER".into()))
        );

        let custom_tag = host_ids::tag_key(
            &host_ids::registry_key_of("minecraft:block"),
            &host_ids::identifier("demo", "custom_immune"),
            Some("demo:custom_immune".into()),
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("sized", "FF"),
                Some(&b),
                &[
                    Value::Float(f64::from(0.75_f32)),
                    Value::Float(f64::from(1.95_f32))
                ],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("spawnDimensionsScale", "F"),
                Some(&b),
                &[Value::Float(f64::from(1.5_f32))],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("immuneTo", "Lnet/minecraft/tags/TagKey;"),
                Some(&b),
                std::slice::from_ref(&custom_tag),
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("attach", "Lnet/minecraft/world/entity/EntityAttachment;FFF"),
                Some(&b),
                &[
                    passenger_enum,
                    Value::Float(0.25),
                    Value::Float(1.5),
                    Value::Float(-0.5),
                ],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("noUpdateInterval", ""),
                Some(&b),
                &[],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(&builder_method("fireImmune", ""), Some(&b), &[], &mut next,)
                .unwrap()
                .unwrap(),
            b
        );
        let trade = host
            .get_static(&method(
                "net/minecraft/world/flag/FeatureFlags",
                "TRADE_REBALANCE",
                "Lnet/minecraft/world/flag/FeatureFlag;",
            ))
            .unwrap();
        assert_eq!(
            host.entity_builder_required_features(&b, &[trade])
                .unwrap()
                .unwrap(),
            b
        );

        let entity = build_entity(&mut host, &mut next, &b, "demo:boss/golem");
        assert!(matches!(&entity, Value::Host(h) if host.is_built_entity_type_exact(h)));
        assert_eq!(
            register(
                &mut host,
                "minecraft:entity_type",
                "demo:boss/golem",
                &entity
            ),
            entity
        );

        // Exact f32 dimensions (including exact f32 `height * 0.85f`), descriptionId with '/' -> '.',
        // toShortString, hasUpdateInterval == false, requiredFeatures == TRADE_REBALANCE, spawnDimensionsScale,
        // immuneTo, default loot table, and attachments.
        assert_eq!(
            host.entity_type_exact_dims(&entity),
            Some((0.75_f32, 1.95_f32, 1.95_f32 * 0.85_f32))
        );
        assert_eq!(
            host.entity_type_spawn_dimensions_scale(&entity),
            Some(1.5_f32)
        );
        assert_eq!(host.entity_type_immune_to(&entity), Some(Some(custom_tag)));
        assert_eq!(
            host.entity_type_required_features(&entity),
            Some(host_creative_tab::FEATURE_TRADE_REBALANCE)
        );
        assert_eq!(
            host.entity_type_default_loot_table(&entity),
            Some(Some(host_ids::resource_key_named(
                "minecraft:loot_table",
                "demo:entities/boss/golem",
            )))
        );
        assert_eq!(
            host.entity_type_attachments(&entity).unwrap().passenger,
            vec![Some([0.25, 1.5, -0.5])]
        );
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_TYPE, "getDescriptionId", "()Ljava/lang/String;"),
                &entity,
                &[]
            )
            .unwrap(),
            Value::Ref(Some("entity.demo.boss.golem".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_TYPE, "toShortString", "()Ljava/lang/String;"),
                &entity,
                &[]
            )
            .unwrap(),
            Value::Ref(Some("golem".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_TYPE, "hasUpdateInterval", "()Z"),
                &entity,
                &[]
            )
            .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "onlyOpCanSetNbt", "()Z"), &entity, &[])
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "getWidth", "()F"), &entity, &[])
                .unwrap(),
            Value::Float(f64::from(0.75_f32))
        );
        assert_eq!(
            host.invoke(
                &method(
                    ENTITY_TYPE,
                    "getKey",
                    "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;",
                ),
                std::slice::from_ref(&entity),
            )
            .unwrap(),
            host_ids::identifier("demo", "boss/golem")
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn entity_builder_null_and_edge_exceptions_match_26_3() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;

        // `of(factory, null)` does NOT throw in 26.3 (`if_acmpeq` on CREATURE/MISC) and sets
        // `canSpawnFarFromPlayer == false`.
        let b_null_cat = make_builder(&mut host, &mut next, Value::Ref(None));
        // `build(null)` throws NullPointerException.
        let build_m = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        assert!(matches!(
            host.allocating_call(&build_m, Some(&b_null_cat), &[Value::Ref(None)], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));
        // `attach(null, f, f, f)` throws NullPointerException immediately (`EnumMap`).
        assert!(matches!(
            host.allocating_call(
                &builder_method("attach", "Lnet/minecraft/world/entity/EntityAttachment;FFF"),
                Some(&b_null_cat),
                &[Value::Ref(None), Value::Float(0.0), Value::Float(1.0), Value::Float(0.0)],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));
        // `passengerAttachments((float[]) null)` throws NullPointerException.
        assert!(matches!(
            host.allocating_call(
                &builder_method("passengerAttachments", "[F"),
                Some(&b_null_cat),
                &[Value::Ref(None)],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));
        // `requiredFeatures(null)` and `requiredFeatures(new FeatureFlag[]{null})` throw NPE.
        assert!(matches!(
            host.allocating_call(
                &builder_method("requiredFeatures", "[Lnet/minecraft/world/flag/FeatureFlag;"),
                Some(&b_null_cat),
                &[Value::Ref(None)],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));
        assert!(matches!(
            host.entity_builder_required_features(&b_null_cat, &[Value::Ref(None)]),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));
        // Negative width/height are NOT clamped in 26.3 (`EntityDimensions.scalable`).
        assert_eq!(
            host.allocating_call(
                &builder_method("sized", "FF"),
                Some(&b_null_cat),
                &[Value::Float(-0.5), Value::Float(-1.0)],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b_null_cat
        );
        let e = build_entity(&mut host, &mut next, &b_null_cat, "demo:neg");
        register(&mut host, "minecraft:entity_type", "demo:neg", &e);
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "getWidth", "()F"), &e, &[])
                .unwrap(),
            Value::Float(-0.5)
        );
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_TYPE, "canSpawnFarFromPlayer", "()Z"),
                &e,
                &[]
            )
            .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(
                &method(
                    ENTITY_TYPE,
                    "getCategory",
                    "()Lnet/minecraft/world/entity/MobCategory;"
                ),
                &e,
                &[]
            )
            .unwrap(),
            Value::Ref(None)
        );

        // `vehicleAttachment(null)` succeeds at attach time, then `build()` throws NPE via `List.copyOf`.
        let b2 = make_builder(&mut host, &mut next, Value::Ref(None));
        assert_eq!(
            host.allocating_call(
                &builder_method("vehicleAttachment", "Lnet/minecraft/world/phys/Vec3;"),
                Some(&b2),
                &[Value::Ref(None)],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b2
        );
        let key = host_ids::resource_key_named("minecraft:entity_type", "demo:null_vec3");
        assert!(matches!(
            host.allocating_call(&build_m, Some(&b2), &[key], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn entity_builder_respects_counted_numeric_answered_rule() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);

        // Simulate an earlier counted numeric host call in the session.
        host.mark_counted_numeric_for_test();

        // Numeric setters still succeed and return `this`, but mark their facets uncertain.
        assert_eq!(
            host.allocating_call(
                &builder_method("sized", "FF"),
                Some(&b),
                &[Value::Float(1.0), Value::Float(2.0)],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("clientTrackingRange", "I"),
                Some(&b),
                &[Value::Int(12)],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(
                &builder_method("updateInterval", "I"),
                Some(&b),
                &[Value::Int(4)],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        // Zero-arg constant setter `noUpdateInterval()` overwrites `interval` with `Integer.MAX_VALUE`,
        // clearing INTERVAL uncertainty while leaving DIMENSIONS and TRACKING uncertain!
        assert_eq!(
            host.allocating_call(
                &builder_method("noUpdateInterval", ""),
                Some(&b),
                &[],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            b
        );
        assert_eq!(
            host.allocating_call(&builder_method("fireImmune", ""), Some(&b), &[], &mut next,)
                .unwrap()
                .unwrap(),
            b
        );

        let entity = build_entity(&mut host, &mut next, &b, "demo:tainted");
        register(&mut host, "minecraft:entity_type", "demo:tainted", &entity);

        // Tainted numeric getters MUST count instead of returning potentially wrong numbers!
        let before = host.unknown_host_call_count();
        assert!(matches!(
            host.invoke_instance(&method(ENTITY_TYPE, "getWidth", "()F"), &entity, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.invoke_instance(&method(ENTITY_TYPE, "getHeight", "()F"), &entity, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.invoke_instance(
                &method(ENTITY_TYPE, "clientTrackingRange", "()I"),
                &entity,
                &[]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), before + 3);
        assert!(host.entity_type_exact_dims(&entity).is_none());

        // Constant-written facets (`noUpdateInterval`, `fireImmune`) remain exact and uncounted!
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY_TYPE, "hasUpdateInterval", "()Z"),
                &entity,
                &[]
            )
            .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "fireImmune", "()Z"), &entity, &[])
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(host.unknown_host_call_count(), before + 3);
    }

    #[test]
    fn fabric_block_entity_builder_snapshots_nulls_taint_and_registry() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;

        let create = method(
            FABRIC_BE_BUILDER,
            "create",
            "(Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;[Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;",
        );
        let add_block = method(
            FABRIC_BE_BUILDER,
            "addBlock",
            "(Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;",
        );
        let can_cmd = method(
            FABRIC_BE_BUILDER,
            "canPotentiallyExecuteCommands",
            "(Z)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;",
        );
        let build = method(
            FABRIC_BE_BUILDER,
            "build",
            "()Lnet/minecraft/world/level/block/entity/BlockEntityType;",
        );
        let factory = crate::runtime::callback_marker::test_token("be_factory");
        let stone = crate::runtime::game_object::server_value("game/block/minecraft:stone".to_string());
        let oak = crate::runtime::game_object::server_value("game/block/minecraft:oak_planks".to_string());
        let empty_arr_key = format!("[Lnet/minecraft/world/level/block/Block;#{next}");
        next += 1;
        host.heap.arrays.insert(
            empty_arr_key.clone(),
            crate::runtime::array_data::ArrayData::from(Vec::new()),
        );
        let empty_arr = Value::Ref(Some(empty_arr_key));

        // `create(factory, null)` throws NullPointerException.
        assert!(matches!(
            host.allocating_call(&create, None, &[factory.clone(), Value::Ref(None)], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));

        // `create(null, blocks)` succeeds, then `build()` throws NullPointerException.
        let missing = host
            .allocating_call(
                &create,
                None,
                &[Value::Ref(None), empty_arr.clone()],
                &mut next,
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            host.allocating_call(&build, Some(&missing), &[], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, .. })) if class == "java/lang/NullPointerException"
        ));

        // Independent snapshots across multiple `build()` calls on one builder.
        let builder = host
            .allocating_call(&create, None, &[factory, empty_arr], &mut next)
            .unwrap()
            .unwrap();
        assert_eq!(
            host.invoke_instance(&add_block, &builder, std::slice::from_ref(&stone))
                .unwrap(),
            builder
        );
        assert_eq!(
            host.invoke_instance(&can_cmd, &builder, &[Value::Int(1)])
                .unwrap(),
            builder
        );
        let first = host
            .allocating_call(&build, Some(&builder), &[], &mut next)
            .unwrap()
            .unwrap();
        assert_eq!(
            host.invoke_instance(&add_block, &builder, std::slice::from_ref(&oak))
                .unwrap(),
            builder
        );
        assert_eq!(
            host.invoke_instance(&can_cmd, &builder, &[Value::Int(0)])
                .unwrap(),
            builder
        );
        let second = host
            .allocating_call(&build, Some(&builder), &[], &mut next)
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            host.invoke_instance(
                &method(BLOCK_ENTITY_TYPE, "onlyOpCanSetNbt", "()Z"),
                &first,
                &[]
            )
            .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            host.invoke_instance(
                &method(BLOCK_ENTITY_TYPE, "onlyOpCanSetNbt", "()Z"),
                &second,
                &[]
            )
            .unwrap(),
            Value::Int(0)
        );
        let stone_state = Value::Ref(Some("block-state/minecraft:stone".into()));
        let oak_state = Value::Ref(Some("block-state/minecraft:oak_planks".into()));
        let is_valid = method(
            BLOCK_ENTITY_TYPE,
            "isValid",
            "(Lnet/minecraft/world/level/block/state/BlockState;)Z",
        );
        assert_eq!(
            host.invoke_instance(&is_valid, &first, std::slice::from_ref(&stone_state))
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            host.invoke_instance(&is_valid, &first, std::slice::from_ref(&oak_state))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&is_valid, &second, std::slice::from_ref(&oak_state))
                .unwrap(),
            Value::Int(1)
        );
        // `addValidBlock(null)` throws NPE("block"); `addValidBlock(oak)` mutates only `first`.
        let add_valid = method(
            FABRIC_BE_TYPE,
            "addValidBlock",
            "(Lnet/minecraft/world/level/block/Block;)V",
        );
        assert!(matches!(
            host.invoke_instance(&add_valid, &first, &[Value::Ref(None)]),
            Err(NativeError::UncaughtException { ref class, ref message, .. })
                if class == "java/lang/NullPointerException" && message.as_deref() == Some("block")
        ));
        host.invoke_instance(&add_valid, &first, &[oak]).unwrap();
        assert_eq!(
            host.invoke_instance(&is_valid, &first, &[oak_state])
                .unwrap(),
            Value::Int(1)
        );
        // Registration through `BuiltInRegistries.BLOCK_ENTITY_TYPE`.
        assert_eq!(
            register(
                &mut host,
                "minecraft:block_entity_type",
                "demo:furnace",
                &first
            ),
            first
        );
        assert!(
            host.registrations()
                .iter()
                .any(|r| { r.registry == "minecraft:block_entity_type" && r.id == "demo:furnace" })
        );

        // `counted_numeric_answered` taints `canPotentiallyExecuteCommands(boolean)` -> `onlyOpCanSetNbt` counts!
        host.mark_counted_numeric_for_test();
        host.invoke_instance(&can_cmd, &builder, &[Value::Int(1)])
            .unwrap();
        let third = host
            .allocating_call(&build, Some(&builder), &[], &mut next)
            .unwrap()
            .unwrap();
        assert!(matches!(
            host.invoke_instance(
                &method(BLOCK_ENTITY_TYPE, "onlyOpCanSetNbt", "()Z"),
                &third,
                &[]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
    }
}
