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
//!   - The default `FabricBlockEntityType.addValidBlock(Block)` throws `AssertionError`. Only the
//!     woven implementation mutates the set, so an unverified call counts.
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

pub use crate::runtime::entity_type_mixins::EntityTypeEdit;
pub use crate::runtime::helper_mixins::{HelperEdit, KEY_PAIR, Pin, VotePair};
use crate::runtime::jar_object::{self, Numbers};
use crate::runtime::{
    Host, HostKind, HostRef, MethodRef, NativeError, StdHost, Value, expect_float, expect_int,
    host_creative_tab, host_ids,
};
use std::collections::BTreeMap;

pub(crate) const ENTITY_BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
pub(crate) const ENTITY_TYPE: &str = "net/minecraft/world/entity/EntityType";
pub(crate) const ENTITY_TYPES: &str = "net/minecraft/world/entity/EntityTypes";
pub(crate) const ENTITY_DIMENSIONS: &str = "net/minecraft/world/entity/EntityDimensions";
pub(crate) const ENTITY_ATTACHMENT: &str = "net/minecraft/world/entity/EntityAttachment";
pub(crate) const BLOCK_ENTITY_TYPE: &str = "net/minecraft/world/level/block/entity/BlockEntityType";
pub(crate) const BLOCK_ENTITY_TYPES: &str =
    "net/minecraft/world/level/block/entity/BlockEntityTypes";
pub(crate) const FABRIC_BE_BUILDER: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder";
pub(crate) const FABRIC_BE_TYPE: &str =
    "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityType";
pub(crate) const EXTENDED_BE_TYPE: &str =
    "net/fabricmc/fabric/impl/object/builder/ExtendedBlockEntityType";
pub(crate) const BLOCK_TAGS: &str = "net/minecraft/tags/BlockTags";

const ENTITY_ATTACHMENTS: &str = "net/minecraft/world/entity/EntityAttachments";
const ATTACHMENTS_BUILDER: &str = "net/minecraft/world/entity/EntityAttachments$Builder";

const FALLBACK: &str = "net/minecraft/world/entity/EntityAttachment$Fallback";
pub const MOB_CATEGORY: &str = "net/minecraft/world/entity/MobCategory";
pub(crate) const VEC3: &str = "net/minecraft/world/phys/Vec3";
pub(crate) const UTIL: &str = "net/minecraft/util/Util";
const DEPENDANT_NAME: &str = "net/minecraft/resources/DependantName";
pub(crate) const REGISTRY: &str = "net/minecraft/core/Registry";
const FEATURE_FLAGS: &str = "net/minecraft/world/flag/FeatureFlags";

// EntityAttachment.<clinit> loads Fallback.AT_HEIGHT et al. Initializing
// Fallback reads Vec3.ZERO, even before invoking any fallback function.
const ATTACHMENT_INIT: &[&str] = &[FALLBACK, VEC3];

/// 26.3 calls and initialization shared by the boxed bridge and both host
/// dispatch paths. Even an indirect helper or initializer can change the result.
/// The boxed bridge can separately prove some edits harmless ([`FactoryEdits`]).
pub fn entity_companions(r: &MethodRef) -> &'static [&'static str] {
    match (r.owner.as_str(), r.name.as_str()) {
        // The default scalable dimensions already build a complete attachment map.
        (ENTITY_BUILDER, "of" | "createNothing") => &[
            BLOCK_TAGS,
            FEATURE_FLAGS,
            MOB_CATEGORY,
            ENTITY_DIMENSIONS,
            ENTITY_ATTACHMENTS,
            ATTACHMENTS_BUILDER,
            ENTITY_ATTACHMENT,
            FALLBACK,
            VEC3,
            // Before publishing ZERO, Vec3 constructs STREAM_CODEC directly
            // and LP_STREAM_CODEC via StreamCodec.of.
            "net/minecraft/world/phys/Vec3$1",
            "net/minecraft/network/codec/StreamCodec$1",
            UTIL,
        ],
        (ENTITY_BUILDER, "sized") => &[
            ENTITY_DIMENSIONS,
            ENTITY_ATTACHMENTS,
            ATTACHMENTS_BUILDER,
            ENTITY_ATTACHMENT,
            FALLBACK,
            VEC3,
            UTIL,
        ],
        // withAttachments -> Builder.build -> Util.makeEnumMap -> fallback
        // points. The two DependantName lambdas call Util.makeDescriptionId
        // (Identifier.getNamespace/getPath) and ResourceKey.create with
        // Identifier.withPrefix. Serialization also calls Util.fetchChoiceType.
        (ENTITY_BUILDER, "build") => &[
            ENTITY_TYPE,
            ENTITY_DIMENSIONS,
            ENTITY_ATTACHMENTS,
            ATTACHMENTS_BUILDER,
            ENTITY_ATTACHMENT,
            FALLBACK,
            VEC3,
            UTIL,
            DEPENDANT_NAME,
            host_ids::RESOURCE_KEY,
            host_ids::IDENTIFIER,
            "net/minecraft/resources/ResourceKey$InternKey",
            "net/minecraft/core/registries/Registries",
            "net/minecraft/util/datafix/fixes/References",
            "net/minecraft/core/registries/BuiltInRegistries",
            "net/minecraft/core/DefaultedRegistry",
            "net/minecraft/core/MappedRegistry",
            // The class of ENTITY_TYPE. It inherits createIntrusiveHolder, so a
            // Mixin on it alone can introduce an override that build calls.
            "net/minecraft/core/DefaultedMappedRegistry",
            // EntityType.<init> obtains its holder before returning the product.
            // MappedRegistry.createIntrusiveHolder calls Reference.createIntrusive.
            "net/minecraft/core/Holder$Reference",
            // DefaultedRegistry, the call's interface, inherits createIntrusiveHolder from it.
            REGISTRY,
        ],
        (ENTITY_BUILDER, "noLootTable") => &[DEPENDANT_NAME],
        (ENTITY_BUILDER, "eyeHeight")
        | (ENTITY_TYPE, "getWidth" | "getHeight" | "getDimensions") => &[ENTITY_DIMENSIONS],
        // The float overloads of attach (also ridingOffset, nameTagOffset
        // and each float passenger point) construct Vec3(DDD) directly.
        (
            ENTITY_BUILDER,
            "passengerAttachments"
            | "vehicleAttachment"
            | "ridingOffset"
            | "nameTagOffset"
            | "attach",
        ) => &[ATTACHMENTS_BUILDER, ENTITY_ATTACHMENT, FALLBACK, VEC3],
        (ENTITY_ATTACHMENT, _) => ATTACHMENT_INIT,
        (ENTITY_DIMENSIONS, "fixed") if r.descriptor == "()Z" => &[],
        // scale calls makeEnumMap and Vec3.multiply instead of creating defaults.
        (ENTITY_DIMENSIONS, "scalable" | "fixed" | "withAttachments" | "scale") => &[
            ENTITY_ATTACHMENTS,
            ATTACHMENTS_BUILDER,
            ENTITY_ATTACHMENT,
            FALLBACK,
            VEC3,
            UTIL,
        ],
        (ENTITY_BUILDER, "requiredFeatures") => &[
            FEATURE_FLAGS,
            "net/minecraft/world/flag/FeatureFlagRegistry",
            "net/minecraft/world/flag/FeatureFlag",
            "net/minecraft/world/flag/FeatureFlagSet",
        ],
        _ => &[],
    }
}

/// Evidence for one boxed factory call. The bridge must also check the live
/// config, helper targets and loader bytes before dispatching. No host cache.
#[derive(Debug)]
pub struct CategoryCapacityEdit {
    generation: u64,
    selection: std::sync::Arc<crate::runtime::Selection>,
    /// Every Mixin selected for `MobCategory`, by its dotted name, with its SHA-256.
    mixins: Vec<(String, [u8; 32])>,
    extension: Option<String>,
    added: Vec<crate::runtime::category_mixins::Added>,
    interfaces: Vec<String>,
}

impl CategoryCapacityEdit {
    pub fn mixins(&self) -> impl Iterator<Item = (&str, &[u8; 32])> {
        self.mixins
            .iter()
            .map(|(name, digest)| (name.as_str(), digest))
    }

    /// The Mixin that adds constants, by its dotted name. Mixin refuses to apply it, and
    /// `MobCategory` then fails to load, unless its config's `fabric-compat` is at least 17001.
    /// The caller has to read that from the live configs.
    pub fn enum_extension(&self) -> Option<&str> {
        self.extension.as_deref()
    }

    /// The constants that Mixin adds, in order. Mixin numbers them from the target's count and
    /// keeps the target's own in front (sponge-mixin 0.17.5, `MixinApplicatorEnum`).
    pub fn added_constants(&self) -> impl Iterator<Item = &str> {
        self.added.iter().map(|added| added.name.as_str())
    }

    /// From MobCategory.<clinit> through StringRepresentable.fromEnum,
    /// createNameLookup, the two codec constructors and the resolver factories.
    /// An edit there could call the capacity hook on the supplied constants.
    pub fn initialization_dependencies(&self) -> impl Iterator<Item = &str> {
        [
            "net/minecraft/util/StringRepresentable",
            "net/minecraft/util/StringRepresentable$EnumCodec",
            "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
            "net/minecraft/util/ExtraCodecs",
            // A preLaunch enum read can reach ExtraCodecs cold. Bootstrap
            // order alone cannot prove these initializers ran without edits.
            "net/minecraft/nbt/NbtOps",
            "net/minecraft/core/UUIDUtil",
            "net/minecraft/network/codec/StreamCodec",
            // UUIDUtil$1 implements StreamCodec. A superinterface added to
            // either parent can run its initializer if it declares a default method.
            "net/minecraft/network/codec/StreamEncoder",
            "net/minecraft/network/codec/StreamDecoder",
            "net/minecraft/core/UUIDUtil$1",
            "net/minecraft/util/ExtraCodecs$2",
            "com/mojang/serialization/Codec",
        ]
        .into_iter()
        .chain(self.interfaces.iter().map(String::as_str))
    }

    fn current(&self, host: &StdHost, r: &MethodRef) -> bool {
        boxed_factory(r)
            && self.generation == host.launch_mixin_generation()
            && matches!(host.game_mixins(), crate::runtime::GameMixins::Selected(s)
                if std::sync::Arc::ptr_eq(s, &self.selection))
            && host
                .entity_mixins(MOB_CATEGORY)
                .is_some_and(|edits| edits.len() == self.mixins.len())
    }
}

/// The two factories. Only they take a `MobCategory`, so only they can bring a
/// [`CategoryCapacityEdit`].
pub(crate) fn boxed_factory(r: &MethodRef) -> bool {
    r.owner == ENTITY_BUILDER
        && matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            (
                "of",
                "(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
            ) | (
                "createNothing",
                "(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
            )
        )
}

/// The proofs that let one boxed builder call past a class a Mixin may change. Each covers one
/// class of [`entity_companions`], or one that `category` depends on. A class without one has to
/// be untouched.
#[derive(Debug, Default)]
pub struct FactoryEdits {
    /// Constructor only. Never authorizes a product getter or another companion.
    pub entity_type: Option<EntityTypeEdit>,
    pub category: Option<CategoryCapacityEdit>,
    pub helpers: Vec<HelperEdit>,
}

impl FactoryEdits {
    /// Whether the proof for `owner` still holds, or `None` without one.
    fn current(&self, host: &StdHost, r: &MethodRef, owner: &str) -> Option<bool> {
        let helper = |owner: &str| {
            let edit = self.helpers.iter().find(|edit| edit.owner() == owner)?;
            Some(edit.current(host, r))
        };
        if owner == ENTITY_TYPE {
            return self
                .entity_type
                .as_ref()
                .map(|proof| proof.current(host, r));
        }
        if owner != MOB_CATEGORY {
            return helper(owner);
        }
        self.category.as_ref().map(|edit| {
            edit.current(host, r)
                && edit
                    .initialization_dependencies()
                    .all(|name| helper(name).unwrap_or_else(|| !host.entity_owner_hooked(name)))
        })
    }

    /// The proof that only holds for a loot table key with a settled history. The caller has to
    /// tell it whether that key is live ([`HelperEdit::set_loot_key_live`]).
    pub fn key_lifetime(&mut self) -> Option<&mut HelperEdit> {
        self.helpers.iter_mut().find(|edit| edit.keeps_keys())
    }
}

impl StdHost {
    /// Whether `build` on `receiver` is known to make no loot table key.
    pub fn entity_build_without_loot(&self, receiver: &Value) -> bool {
        live_handle(receiver, ENTITY_BUILDER).is_some_and(|(k, origin)| {
            self.entity_builder
                .entity_builders
                .get(&k)
                .is_some_and(|row| {
                    row.origin == origin
                        && row.explicit_no_loot
                        && !row.whole_builder_tainted
                        && row.uncertain & facet::LOOT == 0
                })
        })
    }

    /// The loot table key that `build(key)` on `receiver` makes or finds. `None` when it makes
    /// none, or when the name is unknown.
    pub fn entity_build_loot_key(&self, receiver: &Value, key: &Value) -> Option<Value> {
        if self.entity_build_without_loot(receiver) {
            return None;
        }
        Some(default_entity_loot_table(&extract_resource_key_id(key)?))
    }

    /// Whether `build` would hand out a loot table key whose first object may be gone, under a
    /// proof that a Mixin may have kept it. An exact throw comes before that key is made.
    fn build_key_unsettled(
        &self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        edits: Option<&FactoryEdits>,
    ) -> bool {
        let Some(proof) =
            edits.and_then(|edits| edits.helpers.iter().find(|edit| edit.keeps_keys()))
        else {
            return false;
        };
        let [key] = args else {
            return false;
        };
        let throws = self
            .check_entity_builder_build(receiver, matches!(key, Value::Ref(None)))
            .is_some_and(|checked| checked.is_err());
        r.name == "build"
            && !throws
            && self
                .entity_build_loot_key(receiver, key)
                .is_some_and(|loot| !self.loot_key_settled(&loot, proof.loot_key_live()))
    }

    /// Whether some companion of `r` may be changed and `edits` does not clear it.
    pub(crate) fn entity_companion_unproven(
        &self,
        r: &MethodRef,
        edits: Option<&FactoryEdits>,
    ) -> bool {
        entity_companions(r).iter().any(|&owner| {
            match edits.and_then(|edits| edits.current(self, r, owner)) {
                Some(current) => !current,
                None => self.entity_owner_hooked(owner),
            }
        })
    }

    /// Accept the Mixins on MobCategory only if each has a shape that
    /// `category_mixins` proves cannot reach these two factories. `files` are
    /// their classes, in the selection's order. This proves no answer for any
    /// other member of the enum.
    pub(crate) fn category_capacity_edit(
        &self,
        r: &MethodRef,
        files: &[&crate::runtime::ClassFile],
    ) -> Option<CategoryCapacityEdit> {
        let crate::runtime::GameMixins::Selected(selection) = self.game_mixins() else {
            return None;
        };
        let edits = self.entity_mixins(MOB_CATEGORY)?;
        let classes = selection.launch_classes.as_ref()?;
        if !boxed_factory(r) || edits.is_empty() || edits.len() != files.len() {
            return None;
        }
        let mut merged = crate::runtime::category_mixins::Merged::default();
        let mut mixins = Vec::with_capacity(edits.len());
        let mut interfaces = Vec::new();
        for (edit, file) in edits.iter().zip(files) {
            let summary = &edit.summary;
            let (digest, edges) = classes.mixins.get(&summary.mixin)?;
            if !selection.plugin_edits_harmless(MOB_CATEGORY, &summary.mixin)
                || summary.targets != [MOB_CATEGORY]
                || classes.unresolved.contains(&summary.mixin)
                || edges.is_interface
                || !edges.soft.is_empty()
                || file.name != summary.mixin
                || crate::runtime::hotspot_api::blocks::sha256::sha256(&file.raw) != *digest
                || !selection
                    .rows()
                    .any(|row| row.mixin == summary.mixin && row.targets == [MOB_CATEGORY])
                || !merged.add(summary, file)
            {
                return None;
            }
            // A default-bearing interface can add initialization before the
            // enum. Only trust a resolved leaf with no such initializer.
            match edges.declared.as_slice() {
                [] => {}
                [name] => {
                    let facts = classes.interfaces.get(name)?;
                    if classes.unresolved.contains(name)
                        || facts.default_initializer
                        || !facts.parents.is_empty()
                    {
                        return None;
                    }
                    interfaces.push(name.clone());
                }
                _ => return None,
            }
            mixins.push((summary.mixin.replace('/', "."), *digest));
        }
        Some(CategoryCapacityEdit {
            generation: self.launch_mixin_generation(),
            selection: selection.clone(),
            mixins,
            extension: merged.extension.map(|name| name.replace('/', ".")),
            added: merged.added,
            interfaces,
        })
    }

    /// Model the constants `edit` adds to `MobCategory`. The caller has checked the proof against
    /// the live configs, and the JVM's enum has these constants. `false` when the selection is no
    /// longer the one `edit` was made for, or when it adds none.
    pub fn extend_categories(&mut self, r: &MethodRef, edit: &CategoryCapacityEdit) -> bool {
        if edit.added.is_empty() || !edit.current(self, r) {
            return false;
        }
        self.entity_registration.extend_categories(&edit.added);
        true
    }

    /// The constants [`Self::extend_categories`] modelled, in order.
    pub fn added_categories(&self) -> impl Iterator<Item = &str> {
        self.entity_registration
            .added_categories()
            .iter()
            .map(|added| added.name.as_str())
    }
}

/// The facet a direct write of this private builder field replaces. An access widener can open
/// the field. HotSpot's field keys start their descriptor with ':'.
pub(crate) fn written_facet(field: &MethodRef) -> Option<u32> {
    if field.owner != ENTITY_BUILDER {
        return None;
    }
    let descriptor = field.descriptor.as_str();
    match (
        field.name.as_str(),
        descriptor.strip_prefix(':').unwrap_or(descriptor),
    ) {
        ("dimensions", "Lnet/minecraft/world/entity/EntityDimensions;") => Some(facet::DIMENSIONS),
        ("lootTable", "Lnet/minecraft/resources/DependantName;") => Some(facet::LOOT),
        _ => None,
    }
}

/// All 20 modeled `EntityType` getters shared by `StdHost` and the HotSpot bridge.
pub fn is_modeled_entity_type_getter(name: &str, desc: &str) -> bool {
    matches!(
        (name, desc),
        (
            "canSerialize"
                | "canSummon"
                | "fireImmune"
                | "canSpawnFarFromPlayer"
                | "isAllowedInPeaceful"
                | "trackDeltas"
                | "hasUpdateInterval"
                | "onlyOpCanSetNbt",
            "()Z"
        ) | ("clientTrackingRange" | "updateInterval", "()I")
            | ("getWidth" | "getHeight", "()F")
            | (
                "getDimensions",
                "()Lnet/minecraft/world/entity/EntityDimensions;"
            )
            | ("getDefaultLootTable", "()Ljava/util/Optional;")
            | (
                "requiredFeatures",
                "()Lnet/minecraft/world/flag/FeatureFlagSet;"
            )
            | (
                "getDescriptionId" | "toShortString" | "toString",
                "()Ljava/lang/String;"
            )
            | ("getCategory", "()Lnet/minecraft/world/entity/MobCategory;")
            | (
                "getKey",
                "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;"
            )
    )
}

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
    /// `true` once an unknown builder method was invoked on this builder: irreversible taint
    /// covering ALL facets (including boolean/category/description/op-nbt getters) so constant
    /// setters like `noUpdateInterval()` or `noLootTable()` can never partially clear it.
    whole_builder_tainted: bool,
    factory: Option<Value>,
    category: Option<String>,
    /// A widened field write can store null. None means the operand was a placeholder.
    /// This is independent of whether its numeric dimensions are known.
    dimensions_present: Option<bool>,
    width: f32,
    height: f32,
    eye_height: f32,
    spawn_dimensions_scale: f32,
    immune_to: Option<Value>,
    required_features: Option<Value>,
    attachments: Attachments,
    serialize: bool,
    summon: bool,
    fire_immune: bool,
    can_spawn_far: bool,
    tracking: i32,
    interval: i32,
    explicit_no_loot: bool,
    /// A widened field write stored a null `lootTable`, so `build` throws when it resolves loot.
    /// Any other written value is only known to replace the default: `facet::LOOT`.
    loot_null: bool,
    peaceful: bool,
    track_deltas: bool,
    /// Some attachment setter may have stored a null `Vec3` that `attachments` does not show, so
    /// `build` may throw. A point made from floats is never null, whatever the floats are. Those
    /// only set `facet::ATTACHMENTS`.
    points_unread: bool,
    uncertain: u32,
}

impl EntityBuilderRow {
    /// An attachment setter ran, or may have, with points the host cannot name.
    fn forget_points(&mut self) {
        self.points_unread = true;
        self.uncertain |= facet::ATTACHMENTS;
    }

    fn forget_settings(&mut self) {
        // An unmodelled setter may replace even a known null. No later
        // individual setter establishes what the rest of the builder holds.
        self.explicit_no_loot = false;
        self.dimensions_present = None;
        self.loot_null = false;
        self.whole_builder_tainted = true;
        self.points_unread = true;
        self.uncertain = facet::ALL;
    }

    fn new(
        origin: u64,
        standalone: bool,
        args: &[Value],
        category: Option<String>,
        immune_to: Option<Value>,
    ) -> Self {
        let can_spawn_far = matches!(category.as_deref(), Some("CREATURE" | "MISC"));
        let uncertain = if immune_to.is_some() {
            0
        } else {
            facet::IMMUNE_TO
        };
        Self {
            origin,
            standalone,
            whole_builder_tainted: false,
            // Only of(factory, category) has a caller-owned factory. createNothing
            // supplies a noncapturing vanilla lambda with no outgoing heap edges.
            factory: match args {
                [factory, _] => Some(factory.clone()),
                _ => None,
            },
            category,
            dimensions_present: Some(true),
            width: 0.6_f32,
            height: 1.8_f32,
            eye_height: 1.8_f32 * 0.85_f32,
            spawn_dimensions_scale: 1.0_f32,
            immune_to,
            required_features: Some(host_creative_tab::vanilla_feature_flag_set()),
            attachments: Attachments::default(),
            serialize: true,
            summon: true,
            fire_immune: false,
            can_spawn_far,
            tracking: 5,
            interval: 3,
            explicit_no_loot: false,
            loot_null: false,
            peaceful: true,
            track_deltas: true,
            points_unread: false,
            uncertain,
        }
    }

    fn forget_written(&mut self, written: u32, present: Option<bool>) {
        if written == facet::LOOT {
            self.loot_null = present == Some(false);
        } else {
            self.dimensions_present = present;
        }
        self.uncertain |= written;
    }
}

#[derive(Debug, Clone)]
struct BuiltEntityRow {
    origin: u64,
    standalone: bool,
    whole_builder_tainted: bool,
    factory: Option<Value>,
    category: Option<String>,
    width: f32,
    height: f32,
    eye_height: f32,
    spawn_dimensions_scale: f32,
    immune_to: Option<Value>,
    required_features: Option<Value>,
    attachments: Attachments,
    serialize: bool,
    summon: bool,
    fire_immune: bool,
    can_spawn_far: bool,
    tracking: i32,
    interval: i32,
    loot_table: Option<Value>,
    peaceful: bool,
    track_deltas: bool,
    description_id: String,
    dimensions: Option<Value>,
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
    /// Snapshot of valid blocks (used by `FabricBlockEntityTypeBuilder.build()` and HotSpot).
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

    /// Static enum constants (`EntityAttachment.*`) are unconditional roots; per-object builder
    /// and product tables are traced via [`Self::keyed_root_texts`] / [`Self::keyed_table_keys`]
    /// so unreachable builders and cycles are collected in a single GC pass.
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        for value in self.constants.values() {
            crate::runtime::heap::visit_value_texts(value, |t| out.push(t));
        }
    }

    pub(crate) fn keyed_root_texts<'a>(&'a self, marker: &str, out: &mut Vec<&'a str>) {
        if let Some(row) = self.entity_builders.get(marker) {
            for value in row
                .factory
                .iter()
                .chain(&row.immune_to)
                .chain(&row.required_features)
            {
                crate::runtime::heap::visit_value_texts(value, |t| out.push(t));
            }
        }
        if let Some(row) = self.built_entities.get(marker) {
            for value in row
                .factory
                .iter()
                .chain(&row.immune_to)
                .chain(&row.required_features)
                .chain(&row.dimensions)
                .chain(&row.loot_table)
            {
                crate::runtime::heap::visit_value_texts(value, |t| out.push(t));
            }
        }
        if let Some(row) = self.be_builders.get(marker) {
            if let Some(factory) = &row.factory {
                crate::runtime::heap::visit_value_texts(factory, |t| out.push(t));
            }
            for block in &row.blocks {
                crate::runtime::heap::visit_value_texts(block, |t| out.push(t));
            }
        }
        if let Some(row) = self.block_entities.get(marker) {
            for block in &row.valid_blocks {
                crate::runtime::heap::visit_value_texts(block, |t| out.push(t));
            }
        }
    }

    pub(crate) fn keyed_table_keys(&self) -> impl Iterator<Item = &str> {
        self.entity_builders
            .keys()
            .chain(self.built_entities.keys())
            .chain(self.dimensions.keys())
            .chain(self.be_builders.keys())
            .chain(self.block_entities.keys())
            .map(String::as_str)
    }

    pub(crate) fn note_registered(&mut self, registry: &str, value: &Value) {
        let Some(key) = jar_object::instance_key(value) else {
            return;
        };
        match registry {
            "minecraft:entity_type" => {
                if let Some(row) = self.built_entities.get_mut(key)
                    && matches!(value, Value::Host(h) if row.origin == h.origin())
                {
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

fn npe(message: impl Into<String>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

fn npe_none() -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: None,
        frame: None,
    }
}

/// Exact MC 26.3 + JDK 25 throw order and messages for `EntityType$Builder.build(ResourceKey)`:
/// * When `serialize == true`, `Util.fetchChoiceType(References.ENTITY_TREE, name.identifier().toString())`
///   runs FIRST (NPE on `name == null`), then `dimensions.withAttachments` (`List.copyOf` NPE(None) on null `Vec3`).
/// * When `serialize == false` (`noSave()`), `dimensions.withAttachments` runs FIRST (`NPE(None)` on null `Vec3`),
///   then `descriptionId.get(id)` (`lambda$new$1`, NPE on `id == null`).
/// * `lootTable.get(id)` runs last in both cases (NPE on a null `lootTable`), before the
///   constructor and before any loot key is created.
fn validate_entity_builder_build(
    row: &EntityBuilderRow,
    key_is_null: bool,
) -> Result<(), NativeError> {
    if row.serialize && key_is_null {
        return Err(npe(
            "Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"name\" is null",
        ));
    }
    match row.dimensions_present {
        Some(false) => {
            return Err(npe(
                "Cannot invoke \"net.minecraft.world.entity.EntityDimensions.withAttachments(net.minecraft.world.entity.EntityAttachments$Builder)\" because \"this.dimensions\" is null",
            ));
        }
        // The dispatch path refuses an indeterminate receiver before creating a product.
        None => return Ok(()),
        Some(true) => {}
    }
    if row.attachments.has_null_point() {
        return Err(npe_none());
    }
    if key_is_null {
        return Err(npe(
            "Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"id\" is null",
        ));
    }
    // An attachment the host could not read, or any unknown setter, may hold a null point.
    // Java rejects that point first, so the dispatch path refuses instead.
    if row.loot_null && row.uncertain & facet::ATTACHMENTS == 0 {
        return Err(npe(
            "Cannot invoke \"net.minecraft.resources.DependantName.get(net.minecraft.resources.ResourceKey)\" because \"this.lootTable\" is null",
        ));
    }
    Ok(())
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
    host_ids::resource_key_named("minecraft:loot_table", &entity_loot_id(id))
}

fn entity_loot_id(id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("{namespace}:entities/{path}")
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

impl StdHost {
    /// `EntityAttachment.values()`: constants in ordinal order, gated on the shared game Mixin selection.
    pub(crate) fn entity_builder_enum_values(
        &mut self,
        owner: &str,
        mut numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Vec<Value>, NativeError>> {
        if owner != ENTITY_ATTACHMENT {
            return None;
        }
        if self.entity_owner_hooked(ENTITY_ATTACHMENT)
            || ATTACHMENT_INIT
                .iter()
                .any(|owner| self.entity_owner_hooked(owner))
        {
            let r = MethodRef {
                owner: ENTITY_ATTACHMENT.into(),
                name: "values".into(),
                descriptor: format!("()[L{ENTITY_ATTACHMENT};"),
            };
            return Some(self.unknown_host_call(&r).map(|_| Vec::new()));
        }
        let constants = ATTACHMENT_NAMES
            .iter()
            .map(|name| attachment_constant(&mut self.entity_builder, numbers.as_deref_mut(), name))
            .collect::<Option<Vec<_>>>()?;
        Some(constants.into_iter().collect())
    }

    // The vanilla constructor reads this static before any immuneTo setter.
    // Keep the entity model's whole-owner veto even for a disjoint tag hook.
    fn default_immune_to_tag(&mut self) -> Option<Value> {
        if self.entity_owner_hooked(BLOCK_TAGS) {
            return None;
        }
        let decl = crate::runtime::vanilla_values::tag_declaration(
            "minecraft:root",
            "minecraft:block",
            "minecraft:default_immune_to",
        )?;
        self.read_declared_tag(BLOCK_TAGS, decl)
    }

    /// Static fields owned by this module (`BlockTags.DEFAULT_IMMUNE_TO`, `EntityAttachment.*`),
    /// gated on the shared game Mixin selection (failing closed to counted whenever targeted or selection is unknown).
    pub(crate) fn entity_builder_static_field(
        &mut self,
        r: &MethodRef,
        numbers: Option<&mut Numbers<'_>>,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner == BLOCK_TAGS
            && r.name == "DEFAULT_IMMUNE_TO"
            && r.descriptor == "Lnet/minecraft/tags/TagKey;"
        {
            return Some(match self.default_immune_to_tag() {
                Some(tag) => Ok(tag),
                None => self.unknown_host_call(r),
            });
        }
        if r.owner == ENTITY_ATTACHMENT
            && r.descriptor == "Lnet/minecraft/world/entity/EntityAttachment;"
            && ATTACHMENT_NAMES.contains(&r.name.as_str())
        {
            if self.entity_owner_hooked(ENTITY_ATTACHMENT)
                || ATTACHMENT_INIT
                    .iter()
                    .any(|owner| self.entity_owner_hooked(owner))
            {
                return Some(self.unknown_host_call(r));
            }
            return attachment_constant(&mut self.entity_builder, numbers, &r.name);
        }
        None
    }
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

    /// Uncertain facets mask for a built `EntityType` (`0` when all fields are exact).
    pub fn entity_type_uncertain_facets(&self, value: &Value) -> Option<u32> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin).then_some(if row.whole_builder_tainted {
            facet::ALL
        } else {
            row.uncertain
        })
    }

    /// Exact `f32` `(width, height, eyeHeight)` of a built `EntityType` when `DIMENSIONS` is known.
    pub fn entity_type_exact_dims(&self, value: &Value) -> Option<(f32, f32, f32)> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin
            && !row.whole_builder_tainted
            && (row.uncertain & facet::DIMENSIONS) == 0)
            .then_some((row.width, row.height, row.eye_height))
    }

    /// Exact `spawnDimensionsScale` of a built `EntityType` when `SPAWN_SCALE` is known.
    pub fn entity_type_spawn_dimensions_scale(&self, value: &Value) -> Option<f32> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin
            && !row.whole_builder_tainted
            && (row.uncertain & facet::SPAWN_SCALE) == 0)
            .then_some(row.spawn_dimensions_scale)
    }

    /// Exact `MobCategory` name of a built `EntityType` (`Some(None)` if constructed with `null`).
    pub fn entity_type_category(&self, value: &Value) -> Option<Option<&str>> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin && !row.whole_builder_tainted).then_some(row.category.as_deref())
    }

    /// Exact `descriptionId` (`Util.makeDescriptionId("entity", id)`) of a built `EntityType`.
    pub fn entity_type_description_id(&self, value: &Value) -> Option<&str> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin && !row.whole_builder_tainted).then_some(row.description_id.as_str())
    }

    // Builder.build resolves the DependantName before returning. Keep the Optional
    // on this product, so its key owns the winning fields even before registration.
    fn build_entity_loot_table(&mut self, builder: &EntityBuilderRow, id: &str) -> Option<Value> {
        if builder.whole_builder_tainted || builder.uncertain & facet::LOOT != 0 {
            return None;
        }
        if builder.explicit_no_loot {
            return Some(crate::runtime::host_optional::empty_optional());
        }
        let loot_id = entity_loot_id(id);
        let location = Value::Host(HostRef::vanilla_key_location(&loot_id));
        let key = host_ids::resource_key_named("minecraft:loot_table", &loot_id);
        let key = self.bind_resource_key(key, None, &location);
        Some(
            if self.resource_keys.mode == crate::runtime::host_ref::KeyInterning::Native {
                crate::runtime::host_optional::factory_optional(key)
            } else {
                crate::runtime::host_optional::optional_wrap(key)
            },
        )
    }

    /// Default loot table key of a built `EntityType`: `Some(None)` when `noLootTable()` was set,
    /// `Some(Some(ResourceKey))` for the default `entities/<path>` key, `None` if unknown/tainted.
    pub fn entity_type_default_loot_table(&self, value: &Value) -> Option<Option<Value>> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin || row.whole_builder_tainted || (row.uncertain & facet::LOOT) != 0 {
            return None;
        }
        Some(crate::runtime::host_optional::optional_present(
            row.loot_table.as_ref()?,
        ))
    }

    /// Fresh feature sets are eligible for a JVM carrier only while a live snapshot
    /// owns this exact setter result. A matching mask or copied key is insufficient.
    pub fn owns_entity_feature_set(&self, handle: &HostRef) -> bool {
        self.entity_builder.built_entities.values().any(|row| {
            row.registered && !row.whole_builder_tainted && row.uncertain & facet::FEATURES == 0
                && matches!(&row.required_features, Some(Value::Host(set)) if set.origin() == handle.origin() && set == handle)
        })
    }

    /// Required feature mask of a built `EntityType`, `None` if unknown/tainted.
    pub fn entity_type_required_features(&self, value: &Value) -> Option<u64> {
        host_creative_tab::feature_flag_set_mask(&self.entity_type_feature_set(value)?)
    }

    /// The exact setter result, shared by all products built before the next setter.
    pub fn entity_type_feature_set(&self, value: &Value) -> Option<Value> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin
            || row.whole_builder_tainted
            || (row.uncertain & facet::FEATURES) != 0
        {
            return None;
        }
        row.required_features.clone()
    }

    /// `immuneTo` `TagKey<Block>` of a built `EntityType`, `None` if unknown/tainted.
    pub fn entity_type_immune_to(&self, value: &Value) -> Option<Option<Value>> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        if row.origin != origin
            || row.whole_builder_tainted
            || (row.uncertain & facet::IMMUNE_TO) != 0
        {
            return None;
        }
        Some(row.immune_to.clone())
    }

    /// Explicit attachments recorded on a built `EntityType`, `None` if unknown/tainted.
    pub fn entity_type_attachments(&self, value: &Value) -> Option<&Attachments> {
        let (k, origin) = live_handle(value, ENTITY_TYPE)?;
        let row = self.entity_builder.built_entities.get(&k)?;
        (row.origin == origin
            && !row.whole_builder_tainted
            && (row.uncertain & facet::ATTACHMENTS) == 0)
            .then_some(&row.attachments)
    }

    /// Exact MC 26.3 build-time validation (`serialize == true` checks `name == null` before
    /// null `Vec3`; `serialize == false` checks null `Vec3` before `id == null`).
    pub fn check_entity_builder_build(
        &self,
        receiver: &Value,
        key_is_null: bool,
    ) -> Option<Result<(), NativeError>> {
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        let row = self.entity_builder.entity_builders.get(&k)?;
        if row.origin != origin {
            return None;
        }
        Some(validate_entity_builder_build(row, key_is_null))
    }

    /// Whether this `build` leaves what the proofs of `helper_mixins` cover, from its operands.
    ///
    /// * `Util`: `build` first runs `Util.fetchChoiceType`, and with it `SharedConstants` and
    ///   `DataFixers`, whose Mixins no proof has read. `lookup_skipped` states that it does not.
    /// * `Vec3`: `List.copyOf` throws for a null point. The setters that take a `Vec3` refuse
    ///   while the class has a Mixin, so a refused one may have stored a null. The ones that take
    ///   floats store a `new Vec3`. An unproven float leaves the product's points unknown, not
    ///   whether `build` returns it.
    pub fn entity_build_outside_proof(
        &self,
        receiver: &Value,
        lookup_skipped: bool,
        edits: &FactoryEdits,
    ) -> bool {
        let cleared = |owner| edits.helpers.iter().any(|edit| edit.owner() == owner);
        let points_known = || {
            live_handle(receiver, ENTITY_BUILDER).is_some_and(|(k, origin)| {
                let row = self.entity_builder.entity_builders.get(&k);
                row.is_some_and(|row| row.origin == origin && !row.points_unread)
            })
        };
        (cleared(UTIL) && !lookup_skipped) || (cleared(VEC3) && !points_known())
    }

    /// Whether `build(key)` never reaches `Util.fetchChoiceType`. Vanilla reads the key first, so
    /// a null one throws before it. Fabric's `EntityTypeBuilderMixin` wraps the call and answers
    /// null for every namespace but the game's. Its bytes are the bridge's to check.
    fn entity_build_skips_schema(&mut self, key: &Value) -> bool {
        if matches!(key, Value::Ref(None)) {
            return true;
        }
        let wrapped = self.entity_mixins(ENTITY_BUILDER).is_some_and(|edits| {
            edits.iter().any(|edit| {
                edit.summary.mixin
                    == "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin"
            })
        });
        wrapped
            && self.key_location(key).is_some_and(|location| {
                host_ids::identifier_key(&location)
                    .and_then(|id| id.split_once(':'))
                    .is_some_and(|(namespace, _)| namespace != "minecraft")
            })
    }

    /// For a report: what the host knows too little about to `build` `receiver`, in the order it
    /// asks. A point that may be null only stops a `build` that needs a proof for `Vec3`
    /// ([`Self::entity_build_outside_proof`]). Decides nothing.
    pub fn entity_build_blockers(&self, receiver: &Value) -> Vec<&'static str> {
        let row = live_handle(receiver, ENTITY_BUILDER).and_then(|(k, origin)| {
            let row = self.entity_builder.entity_builders.get(&k)?;
            (row.origin == origin).then_some(row)
        });
        let Some(row) = row else {
            return vec!["receiver_untracked"];
        };
        [
            (
                row.points_unread && self.entity_owner_hooked(VEC3),
                "points_unknown",
            ),
            (row.dimensions_present.is_none(), "dimensions_unknown"),
            (row.whole_builder_tainted, "builder_tainted"),
            (row.uncertain & facet::LOOT != 0, "loot_unknown"),
        ]
        .into_iter()
        .filter_map(|(fails, check)| fails.then_some(check))
        .collect()
    }

    /// For a report: the Mixins that may be on `owner`, and whether exactly those are. `None`
    /// when some may be unseen. Decides nothing.
    pub fn entity_reported_mixins(&self, owner: &str) -> Option<(Vec<String>, bool)> {
        let exact = self.entity_mixins(owner);
        let mixins = exact.or_else(|| self.possible_mixins(owner))?;
        let names = mixins.iter().map(|edit| edit.summary.mixin.clone());
        Some((names.collect(), exact.is_some()))
    }

    /// The bridge observed a write of `field` but could not identify its receiver.
    pub fn forget_unidentified_builder_field(&mut self, field: &MethodRef) {
        self.forget_every_written_block_setting(field);
        self.forget_written_item_fuel(None, field);
        self.forget_written_item_description(None, field);
        self.forget_written_item_resistance(None, field);
        self.forget_written_item_food(None, field);
        if let Some(written) = written_facet(field) {
            for row in self.entity_builder.entity_builders.values_mut() {
                row.forget_written(written, None);
            }
        }
    }

    /// Forget what a widened write of `field` replaced on a live builder. Neither runtime reads
    /// the written object, and `present` only tells null from non-null (`None`: a placeholder).
    /// Products built before the write keep their own values. Answers whether this is a modeled
    /// field of an entity builder at all: the caller must count that write either way. A write of
    /// a block builder's setting or an item builder's components is forgotten here too and
    /// answers `false`.
    ///
    /// * `dimensions`: products built from now on count their size, until `sized` stores a known
    ///   object again. `eyeHeight` derives from the unknown one.
    /// * `lootTable`: `build` would run the written `DependantName`, which chooses the loot and
    ///   may intern any key. So `build` counts and stops, until `noLootTable`, the only setter
    ///   that assigns this field.
    pub fn forget_written_builder_field(
        &mut self,
        receiver: &Value,
        field: &MethodRef,
        present: Option<bool>,
    ) -> bool {
        let Some(written) = written_facet(field) else {
            self.forget_written_block_setting(receiver, field);
            self.forget_written_item_fuel(Some(receiver), field);
            self.forget_written_item_description(Some(receiver), field);
            self.forget_written_item_resistance(Some(receiver), field);
            self.forget_written_item_food(Some(receiver), field);
            return false;
        };
        let Some((k, origin)) = live_handle(receiver, ENTITY_BUILDER) else {
            return false;
        };
        if let Some(row) = self
            .entity_builder
            .entity_builders
            .get_mut(&k)
            .filter(|row| row.origin == origin)
        {
            row.forget_written(written, present);
        }
        true
    }

    /// Whether a built `EntityType` has been passed to `Registry.register(ENTITY_TYPE, ...)`.
    pub fn is_registered_entity_type(&self, value: &Value) -> bool {
        matches!(value, Value::Host(h) if self.registered_entity_handle(h))
    }

    pub(crate) fn registered_entity_handle(&self, h: &HostRef) -> bool {
        h.kind() == HostKind::JarObject
            && h.class() == Some(ENTITY_TYPE)
            && self
                .entity_builder
                .built_entities
                .get(h.key())
                .is_some_and(|row| row.origin == h.origin() && row.registered)
    }

    /// Whether `value` is a live standalone built `EntityType` (allocated by `entity_builder` on a
    /// `null`-category `build()` call rather than `entity_registration.entities`).
    pub fn is_standalone_built_entity_type(&self, value: &Value) -> bool {
        let Some((k, origin)) = live_handle(value, ENTITY_TYPE) else {
            return false;
        };
        self.entity_builder
            .built_entities
            .get(&k)
            .is_some_and(|row| row.origin == origin && row.standalone)
    }

    /// Whether a modeled getter `(name, desc)` on a tracked built `EntityType` must count due to
    /// whole-builder taint (P1-4), per-facet uncertainty, or unregistered status.
    pub fn entity_type_getter_must_count(&self, value: &Value, name: &str, desc: &str) -> bool {
        let Some((k, origin)) = live_handle(value, ENTITY_TYPE) else {
            return false;
        };
        let Some(row) = self.entity_builder.built_entities.get(&k) else {
            return false;
        };
        if row.origin != origin {
            return false;
        }
        if !row.registered || row.whole_builder_tainted {
            return true;
        }
        match (name, desc) {
            ("getWidth" | "getHeight", "()F")
            | ("getDimensions", "()Lnet/minecraft/world/entity/EntityDimensions;") => {
                (row.uncertain & facet::DIMENSIONS) != 0
            }
            ("clientTrackingRange", "()I") => (row.uncertain & facet::TRACKING) != 0,
            ("updateInterval", "()I") | ("hasUpdateInterval", "()Z") => {
                (row.uncertain & facet::INTERVAL) != 0
            }
            ("requiredFeatures", "()Lnet/minecraft/world/flag/FeatureFlagSet;") => {
                (row.uncertain & facet::FEATURES) != 0 || row.required_features.is_none()
            }
            ("getDefaultLootTable", "()Ljava/util/Optional;") => (row.uncertain & facet::LOOT) != 0,
            _ => false,
        }
    }

    /// Bridge helper: record a HotSpot JVM-allocated `EntityDimensions` so scalar lane calls
    /// (`fixed()Z`) reaching `StdHost` enforce the shared game Mixin selection and answer exact values.
    pub fn register_jvm_entity_dimensions(
        &mut self,
        product: &Value,
        width: f32,
        height: f32,
        eye_height: f32,
        fixed: bool,
        uncertain: bool,
    ) -> bool {
        let Some((k, origin)) = live_handle(product, ENTITY_DIMENSIONS) else {
            return false;
        };
        self.entity_builder.dimensions.insert(
            k,
            DimensionsRow {
                origin,
                width,
                height,
                eye_height,
                fixed,
                uncertain,
            },
        );
        true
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
            // Both callers have checked the companions, with proofs this cannot see.
            let _ = self.record_passenger_offsets(&method, receiver, elements);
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

    pub(crate) fn has_callback_builders(&self) -> bool {
        self.entity_builder
            .entity_builders
            .values()
            .any(|row| !row.whole_builder_tainted)
    }

    pub(crate) fn forget_callback_builder(
        &mut self,
        receiver: Option<&Value>,
        setter: Option<&MethodRef>,
    ) {
        // An unreadable attachment does not replace unrelated settings or
        // change which loot table a subsequent build will intern.
        let forget = |row: &mut EntityBuilderRow| {
            if setter.is_some_and(|r| {
                matches!(
                    r.name.as_str(),
                    "vehicleAttachment" | "passengerAttachments" | "attach"
                )
            }) {
                row.forget_points();
            } else {
                row.forget_settings();
            }
        };
        if let Some(value) = receiver {
            if let Some((key, origin)) = live_handle(value, ENTITY_BUILDER)
                && let Some(row) = self.entity_builder.entity_builders.get_mut(&key)
                && row.origin == origin
            {
                forget(row);
            }
        } else {
            for row in self.entity_builder.entity_builders.values_mut() {
                forget(row);
            }
        }
    }

    /// The game may have completed a counted `requiredFeatures` with a set Decaf cannot
    /// name. Forget the builder's old set until an exact call replaces it. It may as well have
    /// stored the point of a counted attachment setter, which stays unknown. Products built
    /// earlier keep theirs, and any other call or receiver leaves every builder as it was.
    pub fn forget_refused_entity_features(&mut self, r: &MethodRef, receiver: &Value) {
        let attaches = matches!(
            r.name.as_str(),
            "vehicleAttachment"
                | "passengerAttachments"
                | "attach"
                | "ridingOffset"
                | "nameTagOffset"
        );
        if r.owner != ENTITY_BUILDER || !(attaches || r.name == "requiredFeatures") {
            return;
        }
        let Some((k, origin)) = live_handle(receiver, ENTITY_BUILDER) else {
            return;
        };
        if let Some(row) = self.entity_builder.entity_builders.get_mut(&k)
            && row.origin == origin
        {
            if attaches {
                row.forget_points();
            } else {
                row.required_features = None;
                row.uncertain |= facet::FEATURES;
            }
        }
    }

    /// Bridge helper for `EntityType$Builder.requiredFeatures(FeatureFlag...)`.
    /// Real MC 26.3 (`FeatureFlagRegistry.subset`) checks each flag in order: throws NPE on
    /// `null` (`f.universe`), and throws `IllegalStateException` on a foreign-universe flag.
    /// Any unknown / foreign flag therefore counts honestly instead of returning `this` uncounted.
    pub fn entity_builder_required_features(
        &mut self,
        receiver: &Value,
        flags: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (k, origin) = live_handle(receiver, ENTITY_BUILDER)?;
        if self
            .entity_builder
            .entity_builders
            .get(&k)
            .is_none_or(|row| row.origin != origin)
        {
            return None;
        }
        let mut mask = 0_u64;
        for flag in flags {
            if matches!(flag, Value::Ref(None)) {
                return Some(Err(npe(
                    "Cannot read field \"universe\" because \"f\" is null",
                )));
            }
            match host_creative_tab::feature_flag_mask(flag) {
                Some(bit) => mask |= bit,
                None => {
                    if let Some(row) = self.entity_builder.entity_builders.get_mut(&k) {
                        row.required_features = None;
                        row.uncertain |= facet::FEATURES;
                    }
                    let req = MethodRef {
                        owner: ENTITY_BUILDER.into(),
                        name: "requiredFeatures".into(),
                        descriptor: format!(
                            "([Lnet/minecraft/world/flag/FeatureFlag;)L{ENTITY_BUILDER};"
                        ),
                    };
                    return Some(self.unknown_host_call(&req));
                }
            }
        }
        let row = self.entity_builder.entity_builders.get_mut(&k)?;
        row.required_features = Some(host_creative_tab::new_feature_flag_set(
            &mut self.creative_tab,
            mask,
        ));
        if !row.whole_builder_tainted {
            row.uncertain &= !facet::FEATURES;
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

    /// Bridge helper: query `onlyOpCanSetNbt()` on a tracked `BlockEntityType`.
    /// Returns `Some(Some(flag))` when known, `Some(None)` when tainted or Mixin-hidden (must count),
    /// `None` if untracked.
    pub fn block_entity_only_op_can_set_nbt(&self, product: &Value) -> Option<Option<bool>> {
        if let Some(id) = crate::runtime::game_object::handle_key(product).and_then(|k| {
            k.strip_prefix("client/block-entity-type/")
                .or_else(|| k.strip_prefix("client/block_entity_type/"))
        }) {
            if self.entity_owner_hooked(BLOCK_ENTITY_TYPE)
                || self.entity_owner_hooked(BLOCK_ENTITY_TYPES)
            {
                return Some(None);
            }
            return Some(Some(OP_ONLY_BLOCK_ENTITIES.contains(&id)));
        }
        let (k, origin, _) = live_handle_any_of(product, &[BLOCK_ENTITY_TYPE, EXTENDED_BE_TYPE])?;
        let row = self.entity_builder.block_entities.get(&k)?;
        if row.origin != origin {
            return None;
        }
        if row.extended {
            if self.entity_owner_hooked(EXTENDED_BE_TYPE) {
                return Some(None);
            }
            if row.uncertain_op_nbt {
                return Some(None);
            }
            if let Some(explicit) = row.can_execute_commands {
                return Some(Some(explicit));
            }
        }
        // Delegates to `BlockEntityType.onlyOpCanSetNbt()` -> `BlockEntityTypes.OP_ONLY_CUSTOM_DATA`.
        if self.entity_owner_hooked(BLOCK_ENTITY_TYPE)
            || self.entity_owner_hooked(BLOCK_ENTITY_TYPES)
        {
            return Some(None);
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
        if row.origin != origin {
            return None;
        }
        Some(row.valid_blocks.as_slice())
    }

    /// Verified HotSpot bridge entry point for `EntityType$Builder` calls when the bridge has
    /// proven that ONLY the audited Fabric API `EntityTypeBuilderMixin` targets `EntityType$Builder`
    /// or that the builder has no edits. The live JVM audit is required in addition to coverage.
    /// Direct `StdHost` / lane / interpreter callers NEVER enter here and always check the whole owner.
    pub fn dispatch_verified_entity_builder_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        next_object: &mut usize,
    ) -> Option<Result<Value, NativeError>> {
        let edits = FactoryEdits::default();
        self.dispatch_audited_entity_builder(r, receiver, args, next_object, edits)
    }

    /// As above with the live proofs for this call, which consumes them.
    pub fn dispatch_audited_entity_builder(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        next_object: &mut usize,
        edits: FactoryEdits,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != ENTITY_BUILDER {
            return None;
        }
        // The live proof only covers Fabric's specific wrapper on a vanilla
        // builder. Never let that proof waive incomplete or late membership.
        if self.entity_mixins(ENTITY_BUILDER).is_none_or(|edits| {
            edits.iter().any(|edit| {
                edit.summary.mixin
                    != "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin"
            })
        }) {
            if let Some(receiver) = receiver {
                self.forget_refused_entity_features(r, receiver);
            }
            return Some(self.unknown_host_call(r));
        }
        let mut numbers = jar_object::Numbers::new(next_object);
        let answer = match receiver {
            None => self.entity_builder_static_call_inner(
                r,
                args,
                Some(&mut numbers),
                true,
                Some(&edits),
            ),
            Some(recv) => self.entity_builder_instance_call_inner(
                r,
                recv,
                args,
                Some(&mut numbers),
                true,
                Some(&edits),
            ),
        };
        let answer = if answer.is_some() {
            answer
        } else {
            let delegated = match receiver {
                None => crate::runtime::entity_registration::static_call(
                    &mut self.entity_registration,
                    r,
                    args,
                    Some(&mut numbers),
                ),
                Some(recv) => crate::runtime::entity_registration::instance_call(
                    &mut self.entity_registration,
                    r,
                    recv,
                    args,
                    Some(&mut numbers),
                ),
            };
            if let Some(Ok(ref value)) = delegated {
                self.entity_builder_observe_registration_call(r, receiver, args, value);
            }
            delegated
        };
        if let Some(class) = numbers.take_exhausted() {
            self.note_allocation_numbers_exhausted(&class);
        }
        answer
    }

    /// Hook called at the start of `StdHost::allocating_call`, before `entity_registration`.
    /// Enforces the shared game Mixin selection for every modeled & companion class so neither the interpreter nor
    /// HotSpot's scalar/object lanes can bypass Mixin gating.
    pub(crate) fn entity_builder_allocating_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        numbers: &mut Numbers<'_>,
    ) -> Option<Result<Value, NativeError>> {
        match receiver {
            None => self.entity_builder_static_call_inner(r, args, Some(numbers), false, None),
            Some(recv) => {
                self.entity_builder_instance_call_inner(r, recv, args, Some(numbers), false, None)
            }
        }
    }

    /// Hook called in `StdHost::invoke` (non-allocating static calls).
    pub(crate) fn entity_builder_static_call_no_alloc(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        self.entity_builder_static_call_inner(r, args, None, false, None)
    }

    /// Hook called in `StdHost::invoke_instance` (non-allocating instance calls).
    pub(crate) fn entity_builder_instance_call_no_alloc(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        self.entity_builder_instance_call_inner(r, receiver, args, None, false, None)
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
            let immune_to = self.default_immune_to_tag();
            self.entity_builder.entity_builders.insert(
                k,
                EntityBuilderRow::new(origin, false, args, cat, immune_to),
            );
            return;
        }
        if let Some(recv) = receiver
            && r.owner == ENTITY_BUILDER
            && r.name == "build"
            && let Some((bk, b_origin)) = live_handle(recv, ENTITY_BUILDER)
            && let Some((ek, e_origin)) = live_handle(result, ENTITY_TYPE)
        {
            // Clone instead of removing so repeated `build(ResourceKey)` calls on the same builder
            // remain exact (P2-3).
            let Some(builder) = self
                .entity_builder
                .entity_builders
                .get(&bk)
                .filter(|b| b.origin == b_origin)
                .cloned()
            else {
                return;
            };
            let key_id = args
                .first()
                .and_then(extract_resource_key_id)
                .unwrap_or_default();
            let description_id = make_entity_description_id(&key_id);
            let loot_table = self.build_entity_loot_table(&builder, &key_id);
            self.entity_builder.built_entities.insert(
                ek,
                BuiltEntityRow {
                    origin: e_origin,
                    standalone: false,
                    whole_builder_tainted: builder.whole_builder_tainted,
                    factory: builder.factory,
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
                    loot_table,
                    peaceful: builder.peaceful,
                    track_deltas: builder.track_deltas,
                    description_id,
                    dimensions: None,
                    uncertain: builder.uncertain,
                    registered: false,
                },
            );
        }
    }

    fn mob_category_name(&mut self, value: &Value) -> Option<String> {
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
        // Borrow `self.entity_registration` directly instead of cloning `State` (P3-1):
        // `MobCategory.name()` with `numbers = None` is purely read-only.
        let method = MethodRef {
            owner: "net/minecraft/world/entity/MobCategory".into(),
            name: "name".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };
        match crate::runtime::entity_registration::instance_call(
            &mut self.entity_registration,
            &method,
            value,
            &[],
            None,
        ) {
            Some(Ok(Value::Ref(Some(name))))
                if names.contains(&name.as_str())
                    || self.added_categories().any(|added| added == name) =>
            {
                Some(name)
            }
            _ => None,
        }
    }

    fn entity_builder_static_call_inner(
        &mut self,
        r: &MethodRef,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
        verified_entity_builder: bool,
        // Only `dispatch_audited_entity_builder` has any.
        edits: Option<&FactoryEdits>,
    ) -> Option<Result<Value, NativeError>> {
        if self.entity_companion_unproven(r, edits) {
            return Some(self.unknown_host_call(r));
        }
        // Gate ALL `EntityType$Builder` static calls before `entity_registration` can run.
        if r.owner == ENTITY_BUILDER {
            if !verified_entity_builder && self.entity_owner_hooked(ENTITY_BUILDER) {
                return Some(self.unknown_host_call(r));
            }
            // `EntityType$Builder.of(factory, null)` / `createNothing(null)`:
            // MC 26.3 uses `if_acmpeq` against CREATURE/MISC, so `null` category is valid and sets
            // `canSpawnFarFromPlayer = false`. `entity_registration` declines `null` category.
            if (r.name == "of"
                && r.descriptor
                    == "(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
                && args.len() == 2
                && matches!(args[1], Value::Ref(None)))
                || (r.name == "createNothing"
                    && r.descriptor
                        == "(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
                    && args.len() == 1
                    && matches!(args[0], Value::Ref(None)))
            {
                let v = match numbers?.handle(ENTITY_BUILDER) {
                    Ok(v) => v,
                    Err(err) => return Some(Err(err)),
                };
                let (k, origin) = live_handle(&v, ENTITY_BUILDER)?;
                let immune_to = self.default_immune_to_tag();
                self.entity_builder.entity_builders.insert(
                    k,
                    EntityBuilderRow::new(origin, true, args, None, immune_to),
                );
                return Some(Ok(v));
            }
            return None;
        }

        // `EntityDimensions.scalable(float, float)` and `EntityDimensions.fixed(float, float)`
        if r.owner == ENTITY_DIMENSIONS {
            if self.entity_owner_hooked(ENTITY_DIMENSIONS) {
                return Some(self.unknown_host_call(r));
            }
            if matches!(r.name.as_str(), "scalable" | "fixed")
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
            return None;
        }

        // `EntityAttachment.valueOf(String)`
        if r.owner == ENTITY_ATTACHMENT {
            if self.entity_owner_hooked(ENTITY_ATTACHMENT) {
                return Some(self.unknown_host_call(r));
            }
            if r.name == "valueOf"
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
                        message: Some(format!(
                            "No enum constant net.minecraft.world.entity.EntityAttachment.{name}"
                        )),
                        frame: None,
                    }));
                }
                return attachment_constant(&mut self.entity_builder, numbers, name);
            }
            return None;
        }

        // `EntityType.getKey(EntityType<?>)` -> `BuiltInRegistries.ENTITY_TYPE.getKey(type)`
        if r.owner == ENTITY_TYPE
            && r.name == "getKey"
            && r.descriptor
                == "(Lnet/minecraft/world/entity/EntityType;)Lnet/minecraft/resources/Identifier;"
            && args.len() == 1
        {
            if self.entity_owner_hooked(ENTITY_TYPE) {
                return Some(self.unknown_host_call(r));
            }
            // `DefaultedMappedRegistry.getKey` answers `minecraft:pig` for an object it does
            // not find, so a key needs the registry itself, not the field's object.
            if matches!(&args[0], Value::Host(h) if h.is_entity_constant()
                || h.is_vanilla_entity_type() && !self.vanilla_entities_ready())
            {
                return Some(self.unknown_host_call(r));
            }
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
        if r.owner == FABRIC_BE_BUILDER {
            if self.entity_owner_hooked(FABRIC_BE_BUILDER) {
                return Some(self.unknown_host_call(r));
            }
            if r.name == "create"
                && r.descriptor
                    == "(Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;[Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;"
                && args.len() == 2
            {
                // `create` calls `new FabricBlockEntityTypeBuilder(factory).addBlocks(blocks)` ->
                // `Collections.addAll(this.blocks, blocks)` throws NPE if `blocks == null`.
                if matches!(args[1], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot read the array length because \"<local3>\" is null",
                    )));
                }
                let factory = match &args[0] {
                    Value::Ref(None) => None,
                    other => Some(other.clone()),
                };
                // On the interpreter/direct-StdHost path, a non-null array value may be passed as
                // an array marker (`args[1]`). Read its elements if the host holds them; unknown
                // array contents decline rather than guessing.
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
            return None;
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

    pub(crate) fn entity_companion_hidden(&self, r: &MethodRef) -> bool {
        self.entity_companion_unproven(r, None)
    }

    fn entity_builder_instance_call_inner(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        numbers: Option<&mut Numbers<'_>>,
        verified_entity_builder: bool,
        edits: Option<&FactoryEdits>,
    ) -> Option<Result<Value, NativeError>> {
        let marker = jar_object::value_marker_class(receiver);

        if self.entity_companion_unproven(r, edits) {
            self.forget_refused_entity_features(r, receiver);
            return Some(self.unknown_host_call(r));
        }
        if let (Some(edits), "build", [key]) = (edits, r.name.as_str(), args)
            && r.owner == ENTITY_BUILDER
            && !edits.helpers.is_empty()
        {
            let lookup_skipped = self.entity_build_skips_schema(key);
            if self.entity_build_outside_proof(receiver, lookup_skipped, edits) {
                return Some(self.unknown_host_call(r));
            }
        }

        // 1. `EntityType$Builder` methods (gate before `entity_registration`!)
        if r.owner == ENTITY_BUILDER || marker == Some(ENTITY_BUILDER) {
            if !verified_entity_builder && self.entity_owner_hooked(ENTITY_BUILDER) {
                self.forget_refused_entity_features(r, receiver);
                return Some(self.unknown_host_call(r));
            }
            if self.build_key_unsettled(r, receiver, args, edits) {
                self.record_counted_host_call(r);
                return Some(Err(NativeError::UnknownHostCall(r.clone())));
            }
            return self.entity_type_builder_call(r, receiver, args, numbers);
        }

        // 2. `EntityType` methods (gate ALL modeled getters before `entity_registration`!)
        if r.owner == ENTITY_TYPE || marker == Some(ENTITY_TYPE) {
            if r.owner == ENTITY_TYPE && is_modeled_entity_type_getter(&r.name, &r.descriptor) {
                if self.entity_owner_hooked(ENTITY_TYPE) {
                    return Some(self.unknown_host_call(r));
                }
                if r.name == "onlyOpCanSetNbt" && self.entity_owner_hooked(ENTITY_TYPES) {
                    return Some(self.unknown_host_call(r));
                }
            }
            if marker == Some(ENTITY_TYPE) {
                return self.built_entity_type_call(r, receiver, args, numbers);
            }
            return None;
        }

        // 3. `EntityDimensions` methods (gate before `entity_registration`!)
        if r.owner == ENTITY_DIMENSIONS || marker == Some(ENTITY_DIMENSIONS) {
            if self.entity_owner_hooked(ENTITY_DIMENSIONS) {
                return Some(self.unknown_host_call(r));
            }
            if marker == Some(ENTITY_DIMENSIONS) {
                return self.entity_dimensions_call(r, receiver, args, numbers);
            }
            return None;
        }

        // 4. `EntityAttachment` enum methods
        if r.owner == ENTITY_ATTACHMENT || marker == Some(ENTITY_ATTACHMENT) {
            if self.entity_owner_hooked(ENTITY_ATTACHMENT) {
                return Some(self.unknown_host_call(r));
            }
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
            return None;
        }

        // 5. `FabricBlockEntityTypeBuilder` methods
        if r.owner == FABRIC_BE_BUILDER || marker == Some(FABRIC_BE_BUILDER) {
            if self.entity_owner_hooked(FABRIC_BE_BUILDER) {
                return Some(self.unknown_host_call(r));
            }
            if marker == Some(FABRIC_BE_BUILDER) {
                return self.fabric_be_builder_call(r, receiver, args, numbers);
            }
            return None;
        }

        // 6. `BlockEntityType` / `ExtendedBlockEntityType` / `FabricBlockEntityType` methods
        if matches!(
            r.owner.as_str(),
            BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE | FABRIC_BE_TYPE
        ) || matches!(marker, Some(BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE))
            || crate::runtime::game_object::handle_key(receiver).is_some_and(|k| {
                k.starts_with("client/block-entity-type/")
                    || k.starts_with("client/block_entity_type/")
            })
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
        // None delegates to entity_registration. Reject missing and stale
        // receivers conclusively before either setters or build can delegate.
        let Some((k, origin)) = live_handle(receiver, ENTITY_BUILDER) else {
            return Some(self.unknown_host_call(r));
        };
        let Some(row) = self
            .entity_builder
            .entity_builders
            .get(&k)
            .filter(|row| row.origin == origin)
        else {
            return Some(self.unknown_host_call(r));
        };
        if r.owner != ENTITY_BUILDER {
            return None;
        }
        let local_only = row.standalone;
        let tainted = self.counted_numeric_answered;
        let ret_builder = format!("L{ENTITY_BUILDER};");

        // `build(ResourceKey)`
        if r.name == "build"
            && r.descriptor
                == "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
            && args.len() == 1
        {
            if let Err(err) =
                validate_entity_builder_build(row, matches!(args[0], Value::Ref(None)))
            {
                return Some(Err(err));
            }
            // Resolving the loot table may intern a key before either build
            // path returns. A placeholder would let a caller discard the result
            // and observe an incorrect winning Identifier on the next lookup.
            if row.dimensions_present.is_none()
                || row.whole_builder_tainted
                || row.uncertain & facet::LOOT != 0
            {
                self.record_counted_host_call(r);
                return Some(Err(NativeError::UnknownHostCall(r.clone())));
            }
            if !row.standalone {
                // Registration snapshots the builder and the observer mirrors its metadata.
                return None;
            }
            let key_id = extract_resource_key_id(&args[0])?;
            let builder = row.clone();
            let v = match numbers?.handle(ENTITY_TYPE) {
                Ok(v) => v,
                Err(err) => return Some(Err(err)),
            };
            let (ek, e_origin) = live_handle(&v, ENTITY_TYPE)?;
            let description_id = make_entity_description_id(&key_id);
            let loot_table = self.build_entity_loot_table(&builder, &key_id);
            self.entity_builder.built_entities.insert(
                ek,
                BuiltEntityRow {
                    origin: e_origin,
                    standalone: true,
                    whole_builder_tainted: builder.whole_builder_tainted,
                    factory: builder.factory,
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
                    loot_table,
                    peaceful: builder.peaceful,
                    track_deltas: builder.track_deltas,
                    description_id,
                    dimensions: None,
                    uncertain: builder.uncertain,
                    registered: false,
                },
            );
            return Some(Ok(v));
        }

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
                } else if !row.whole_builder_tainted {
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
                if !row.whole_builder_tainted {
                    row.uncertain &= !facet::IMMUNE_TO;
                }
                Some(Ok(receiver.clone()))
            }
            ("requiredFeatures", desc)
                if desc == format!("([Lnet/minecraft/world/flag/FeatureFlag;){ret_builder}")
                    && args.len() == 1 =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe_none()));
                }
                let Some(elements) = self.read_host_array_elements(&args[0]) else {
                    self.forget_refused_entity_features(r, receiver);
                    return None;
                };
                self.entity_builder_required_features(receiver, &elements)
            }
            ("passengerAttachments", desc)
                if args.len() == 1
                    && (desc == format!("([F){ret_builder}")
                        || desc == format!("([Lnet/minecraft/world/phys/Vec3;){ret_builder}")) =>
            {
                if matches!(args[0], Value::Ref(None)) {
                    return Some(Err(npe(
                        "Cannot read the array length because \"<local2>\" is null",
                    )));
                }
                // The interpreter can hold the array outside the host heap.
                // A counted append leaves all earlier products untouched.
                let Some(elements) = self.read_host_array_elements(&args[0]) else {
                    self.forget_callback_builder(Some(receiver), Some(r));
                    return None;
                };
                if desc.starts_with("([F)") {
                    return self.entity_builder_passenger_floats(receiver, &elements);
                }
                let mut points = Vec::with_capacity(elements.len());
                for elem in &elements {
                    if matches!(elem, Value::Ref(None)) {
                        points.push(None);
                    } else {
                        let Some(coords) = vec3_coords(elem) else {
                            if let Some(row) = self.entity_builder.entity_builders.get_mut(&k) {
                                row.forget_points();
                            }
                            return Some(self.unknown_host_call(r));
                        };
                        points.push(Some(coords));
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
                    let Some(coords) = vec3_coords(&args[0]) else {
                        if let Some(row) = self.entity_builder.entity_builders.get_mut(&k) {
                            row.forget_points();
                        }
                        return Some(self.unknown_host_call(r));
                    };
                    Some(coords)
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
                        "Cannot invoke \"Object.getClass()\" because \"key\" is null",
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
                        "Cannot invoke \"Object.getClass()\" because \"key\" is null",
                    )));
                }
                let kind = attachment_name(&self.entity_builder, &args[0])?;
                let point = if matches!(args[1], Value::Ref(None)) {
                    None
                } else {
                    let Some(coords) = vec3_coords(&args[1]) else {
                        if let Some(row) = self.entity_builder.entity_builders.get_mut(&k) {
                            row.forget_points();
                        }
                        return Some(self.unknown_host_call(r));
                    };
                    Some(coords)
                };
                self.entity_builder_attach_vec3(receiver, kind, point)
            }
            // Setters shared with `entity_registration`: mirror exact f32/taint state here, then
            // let `entity_registration` run when `!local_only` (or answer directly if `local_only`).
            ("sized", desc) if desc == format!("(FF){ret_builder}") && args.len() == 2 => {
                let w = expect_float(r, &args[0]).ok()? as f32;
                let h = expect_float(r, &args[1]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.dimensions_present = Some(true);
                row.width = w;
                row.height = h;
                row.eye_height = h * 0.85_f32;
                if tainted {
                    row.uncertain |= facet::DIMENSIONS;
                } else if !row.whole_builder_tainted {
                    row.uncertain &= !facet::DIMENSIONS;
                }
                local_only.then(|| Ok(receiver.clone()))
            }
            ("eyeHeight", desc) if desc == format!("(F){ret_builder}") && args.len() == 1 => {
                match row.dimensions_present {
                    Some(false) => {
                        return Some(Err(npe(
                            "Cannot invoke \"net.minecraft.world.entity.EntityDimensions.withEyeHeight(float)\" because \"this.dimensions\" is null",
                        )));
                    }
                    None => return Some(self.unknown_host_call(r)),
                    Some(true) => {}
                }
                let eh = expect_float(r, &args[0]).ok()? as f32;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.eye_height = eh;
                if tainted {
                    row.uncertain |= facet::DIMENSIONS;
                }
                local_only.then(|| Ok(receiver.clone()))
            }
            ("clientTrackingRange", desc)
                if desc == format!("(I){ret_builder}") && args.len() == 1 =>
            {
                let range = expect_int(r, &args[0]).ok()?;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.tracking = range;
                if tainted {
                    row.uncertain |= facet::TRACKING;
                } else if !row.whole_builder_tainted {
                    row.uncertain &= !facet::TRACKING;
                }
                local_only.then(|| Ok(receiver.clone()))
            }
            ("updateInterval", desc) if desc == format!("(I){ret_builder}") && args.len() == 1 => {
                let interval = expect_int(r, &args[0]).ok()?;
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.interval = interval;
                if tainted {
                    row.uncertain |= facet::INTERVAL;
                } else if !row.whole_builder_tainted {
                    row.uncertain &= !facet::INTERVAL;
                }
                local_only.then(|| Ok(receiver.clone()))
            }
            ("noUpdateInterval", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.interval = i32::MAX;
                // Constant write (`Integer.MAX_VALUE`): clears interval uncertainty unless whole
                // builder was irreversibly tainted by an unknown builder method (P1-4).
                if !row.whole_builder_tainted {
                    row.uncertain &= !facet::INTERVAL;
                }
                local_only.then(|| Ok(receiver.clone()))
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
                local_only.then(|| Ok(receiver.clone()))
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
                local_only.then(|| Ok(receiver.clone()))
            }
            ("fireImmune", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.fire_immune = true;
                local_only.then(|| Ok(receiver.clone()))
            }
            ("noSummon", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.summon = false;
                local_only.then(|| Ok(receiver.clone()))
            }
            ("noSave", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.serialize = false;
                local_only.then(|| Ok(receiver.clone()))
            }
            ("canSpawnFarFromPlayer", desc)
                if desc == format!("(){ret_builder}") && args.is_empty() =>
            {
                self.entity_builder
                    .entity_builders
                    .get_mut(&k)?
                    .can_spawn_far = true;
                local_only.then(|| Ok(receiver.clone()))
            }
            ("notInPeaceful", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder.entity_builders.get_mut(&k)?.peaceful = false;
                local_only.then(|| Ok(receiver.clone()))
            }
            ("dontTrackDeltas", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                self.entity_builder
                    .entity_builders
                    .get_mut(&k)?
                    .track_deltas = false;
                local_only.then(|| Ok(receiver.clone()))
            }
            ("noLootTable", desc) if desc == format!("(){ret_builder}") && args.is_empty() => {
                let row = self.entity_builder.entity_builders.get_mut(&k)?;
                row.explicit_no_loot = true;
                row.loot_null = false;
                if !row.whole_builder_tainted {
                    row.uncertain &= !facet::LOOT;
                }
                local_only.then(|| Ok(receiver.clone()))
            }
            _ => {
                // Unknown builder method: irreversibly taint the whole builder so a reused
                // builder never exposes unproven settings even after later setters (P1-4).
                if let Some(row) = self.entity_builder.entity_builders.get_mut(&k) {
                    row.forget_settings();
                }
                Some(self.unknown_host_call(r))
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
        if row.origin != origin {
            return Some(self.unknown_host_call(r));
        }
        // Guard both models, even if only the registration table saw registration.
        if is_modeled_entity_type_getter(&r.name, &r.descriptor)
            && self.entity_type_getter_must_count(receiver, &r.name, &r.descriptor)
        {
            return Some(self.unknown_host_call(r));
        }
        if !row.registered {
            return None;
        }

        // Exact new/refined getters on registered built `EntityType`:
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("hasUpdateInterval", "()Z") => {
                Some(Ok(Value::Int(i32::from(row.interval != i32::MAX))))
            }
            ("requiredFeatures", "()Lnet/minecraft/world/flag/FeatureFlagSet;") => {
                Some(Ok(row.required_features.clone()?))
            }
            ("getDefaultLootTable", "()Ljava/util/Optional;") => {
                Some(Ok(row.loot_table.clone()?))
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
                if let Some(dims) = &row.dimensions {
                    return Some(Ok(dims.clone()));
                }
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
                self.entity_builder.built_entities.get_mut(&k)?.dimensions = Some(v.clone());
                Some(Ok(v))
            }
            ("onlyOpCanSetNbt", "()Z") => {
                // Mod-built `EntityType` is never in vanilla `EntityTypes.OP_ONLY_CUSTOM_DATA`.
                Some(Ok(Value::Int(0)))
            }
            _ if row.standalone => {
                // Standalone (`null`-category) entities aren't in `entity_registration.entities`.
                match (r.name.as_str(), r.descriptor.as_str()) {
                    ("getCategory", "()Lnet/minecraft/world/entity/MobCategory;") => {
                        match row.category.clone() {
                            None => Some(Ok(Value::Ref(None))),
                            Some(cat) => {
                                let field = MethodRef {
                                    owner: "net/minecraft/world/entity/MobCategory".into(),
                                    name: cat,
                                    descriptor: "Lnet/minecraft/world/entity/MobCategory;".into(),
                                };
                                crate::runtime::entity_registration::static_field(
                                    &mut self.entity_registration,
                                    &field,
                                    numbers,
                                )
                            }
                        }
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
                    _ => Some(self.unknown_host_call(r)),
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
            ("scale", desc) if desc == format!("(F)L{ENTITY_DIMENSIONS};") && args.len() == 1 => {
                let factor = expect_float(r, &args[0]).ok()? as f32;
                let tainted = row.uncertain || self.counted_numeric_answered;
                if row.fixed {
                    return Some(Ok(receiver.clone()));
                }
                // P1-6: Under taint when `!fixed`, `factor` may be `1.0f` (which returns `this`),
                // so allocating a distinct object breaks reference identity: count honestly!
                if tainted {
                    return Some(self.unknown_host_call(r));
                }
                if factor == 1.0_f32 {
                    return Some(Ok(receiver.clone()));
                }
                let v = match numbers?.handle(ENTITY_DIMENSIONS) {
                    Ok(v) => v,
                    Err(err) => return Some(Err(err)),
                };
                let (dk, d_origin) = live_handle(&v, ENTITY_DIMENSIONS)?;
                self.entity_builder.dimensions.insert(
                    dk,
                    DimensionsRow {
                        origin: d_origin,
                        width: row.width * factor,
                        height: row.height * factor,
                        eye_height: row.eye_height * factor,
                        fixed: false,
                        uncertain: false,
                    },
                );
                Some(Ok(v))
            }
            ("scale", desc) if desc == format!("(FF)L{ENTITY_DIMENSIONS};") && args.len() == 2 => {
                let wf = expect_float(r, &args[0]).ok()? as f32;
                let hf = expect_float(r, &args[1]).ok()? as f32;
                let tainted = row.uncertain || self.counted_numeric_answered;
                if row.fixed {
                    return Some(Ok(receiver.clone()));
                }
                if tainted {
                    return Some(self.unknown_host_call(r));
                }
                if wf == 1.0_f32 && hf == 1.0_f32 {
                    return Some(Ok(receiver.clone()));
                }
                let v = match numbers?.handle(ENTITY_DIMENSIONS) {
                    Ok(v) => v,
                    Err(err) => return Some(Err(err)),
                };
                let (dk, d_origin) = live_handle(&v, ENTITY_DIMENSIONS)?;
                self.entity_builder.dimensions.insert(
                    dk,
                    DimensionsRow {
                        origin: d_origin,
                        width: row.width * wf,
                        height: row.height * hf,
                        eye_height: row.eye_height * hf,
                        fixed: false,
                        uncertain: false,
                    },
                );
                Some(Ok(v))
            }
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
            _ => Some(self.unknown_host_call(r)),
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
                        "Cannot read the array length because \"<local3>\" is null",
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
                if self.entity_owner_hooked(EXTENDED_BE_TYPE)
                    || self.entity_owner_hooked(BLOCK_ENTITY_TYPE)
                {
                    return Some(self.unknown_host_call(r));
                }
                let snapshot = self.entity_builder.be_builders.get(&k)?.clone();
                if snapshot.factory.is_none() {
                    return Some(Err(npe_none()));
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
            _ => Some(self.unknown_host_call(r)),
        }
    }

    fn collection_key<'a>(&self, arg: &'a Value) -> Option<&'a str> {
        let key = match arg {
            Value::Host(h) => h.key(),
            Value::Ref(Some(key)) => key.as_str(),
            _ => return None,
        };
        self.mutable_collections.contains_key(key).then_some(key)
    }

    fn collection_elements_snapshot(&self, arg: &Value) -> Option<Vec<Value>> {
        let key = self.collection_key(arg)?;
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
            // A direct constructor must both install an intrusive holder and preserve
            // the caller's Set identity. StdHost has no holder for this path.
            return Some(self.unknown_host_call(r));
        }

        // P1-3: `FabricBlockEntityType.addValidBlock(Block)` is a default interface method that
        // throws `AssertionError("Implemented in Mixin")` unless Fabric's `BlockEntityTypeMixin`
        // is woven into `BlockEntityType`. `StdHost` never weaves game classes, so count honestly
        // instead of silently mutating!
        if matches!(
            r.owner.as_str(),
            FABRIC_BE_TYPE | BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE
        ) && r.name == "addValidBlock"
            && r.descriptor == "(Lnet/minecraft/world/level/block/Block;)V"
            && args.len() == 1
        {
            return Some(self.unknown_host_call(r));
        }

        // `onlyOpCanSetNbt()`
        if matches!(r.owner.as_str(), BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE)
            && r.name == "onlyOpCanSetNbt"
            && r.descriptor == "()Z"
            && args.is_empty()
        {
            return match self.block_entity_only_op_can_set_nbt(receiver) {
                Some(Some(flag)) => Some(Ok(Value::Int(i32::from(flag)))),
                Some(None) | None => Some(self.unknown_host_call(r)),
            };
        }

        // `isValid(BlockState)`
        if matches!(r.owner.as_str(), BLOCK_ENTITY_TYPE | EXTENDED_BE_TYPE)
            && r.name == "isValid"
            && r.descriptor == "(Lnet/minecraft/world/level/block/state/BlockState;)Z"
            && args.len() == 1
        {
            let is_extended = r.owner == EXTENDED_BE_TYPE
                || jar_object::value_marker_class(receiver) == Some(EXTENDED_BE_TYPE);
            if self.entity_owner_hooked(BLOCK_ENTITY_TYPE)
                || (is_extended && self.entity_owner_hooked(EXTENDED_BE_TYPE))
            {
                return Some(self.unknown_host_call(r));
            }
            if matches!(args[0], Value::Ref(None)) {
                return Some(Err(npe(
                    "Cannot invoke \"net.minecraft.world.level.block.state.BlockState.getBlock()\" because \"state\" is null",
                )));
            }
            let Some(block) = self.block_of_state(&args[0]) else {
                return Some(self.unknown_host_call(r));
            };
            let Some(valid) = self.block_entity_contains_block(receiver, &block) else {
                return Some(self.unknown_host_call(r));
            };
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

    fn select_hook(host: &mut StdHost, selector: &str) {
        let owner = selector.split('#').next().unwrap();
        let mixin = if owner == ENTITY_BUILDER {
            "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin"
        } else {
            "test/Hook"
        };
        select_with_decision(host, owner, mixin, Some(format!("{mixin}\t1\t{owner}")));
    }

    fn select_with_decision(
        host: &mut StdHost,
        owner: &str,
        mixin: &str,
        decision: Option<String>,
    ) {
        if let Some(row) = decision {
            host.set_launch_mixin_decisions(
                crate::runtime::mixin_plugins::LaunchMixinDecisions::parse(&[row]).unwrap(),
            );
        }
        let selected = [(mixin.to_owned(), [owner.to_owned()].into())].into();
        host.install_game_mixins(crate::runtime::GameMixins::Selected(
            crate::runtime::Selection::build(&selected, vec![], &|_| None).into(),
        ));
    }

    #[test]
    fn audited_builder_name_does_not_clear_an_uncertain_decision() {
        let mixin = "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin";
        for decision in [
            None,
            Some(format!("{mixin}\t0\t{ENTITY_BUILDER}")),
            Some(format!(
                "{mixin}\tearly\t{ENTITY_BUILDER}\t{ENTITY_BUILDER}"
            )),
            Some(format!("other/Mixin\t1\t{ENTITY_BUILDER}")),
            Some(format!("{mixin}\t1\t")),
        ] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            let missing = decision.is_none();
            select_with_decision(&mut host, ENTITY_BUILDER, mixin, decision);
            assert!(host.entity_mixins(ENTITY_BUILDER).is_none());
            assert_eq!(host.entity_owner_hooked(ENTITY_DIMENSIONS), missing);
        }
    }

    #[test]
    fn verified_builder_still_requires_complete_current_selection() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_launch_mixin_decisions(crate::runtime::mixin_plugins::LaunchMixinDecisions::default());
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let call = builder_method("createNothing", "Lnet/minecraft/world/entity/MobCategory;");
        let before = next;
        for owner in [ENTITY_BUILDER, VEC3, UTIL, BLOCK_TAGS] {
            let mut selection = crate::runtime::Selection::default();
            selection.mark_incomplete(&[owner.to_owned()].into());
            host.install_game_mixins(crate::runtime::GameMixins::Selected(selection.into()));
            assert!(matches!(
                host.dispatch_verified_entity_builder_call(
                    &call,
                    None,
                    std::slice::from_ref(&misc),
                    &mut next
                ),
                Some(Err(NativeError::UnknownHostCall(_)))
            ));
        }
        host.install_game_mixins(crate::runtime::GameMixins::Selected(Default::default()));
        assert!(!host.entity_owner_hooked(UTIL));
        host.note_late_selection();
        assert!(host.entity_owner_hooked(UTIL));
        for pending in [false, true] {
            if pending {
                host.install_game_mixins(crate::runtime::GameMixins::Pending);
            }
            assert!(matches!(
                host.dispatch_verified_entity_builder_call(
                    &call,
                    None,
                    std::slice::from_ref(&misc),
                    &mut next
                ),
                Some(Err(NativeError::UnknownHostCall(_)))
            ));
        }
        assert_eq!(next, before);
    }

    #[test]
    fn dimensions_follow_product_through_collection_and_companion_hooks() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let builder = make_builder(&mut host, &mut next, misc);
        let entity = build_entity(&mut host, &mut next, &builder, "demo:stored");
        register(&mut host, "minecraft:entity_type", "demo:stored", &entity);
        let getter = method(
            ENTITY_TYPE,
            "getDimensions",
            "()Lnet/minecraft/world/entity/EntityDimensions;",
        );
        let dims = host
            .allocating_call(&getter, Some(&entity), &[], &mut next)
            .unwrap()
            .unwrap();
        for owner in [
            ENTITY_DIMENSIONS,
            ENTITY_ATTACHMENTS,
            ATTACHMENTS_BUILDER,
            ENTITY_ATTACHMENT,
        ] {
            select_hook(&mut host, owner);
            let sized = builder_method("sized", "FF");
            let args = [Value::Float(2.0), Value::Float(3.0)];
            assert!(matches!(
                host.dispatch_verified_entity_builder_call(
                    &sized,
                    Some(&builder),
                    &args,
                    &mut next
                ),
                Some(Err(NativeError::UnknownHostCall(_)))
            ));
            if owner == ENTITY_DIMENSIONS {
                for name in ["getWidth", "getHeight"] {
                    assert!(matches!(
                        host.invoke_instance(&method(ENTITY_TYPE, name, "()F"), &entity, &[]),
                        Err(NativeError::UnknownHostCall(_))
                    ));
                }
            }
        }
        host.clear_launch_mixin_decisions();
        host.install_game_mixins(crate::runtime::GameMixins::Absent);
        let mut heap = crate::runtime::heap::JavaHeap::default();
        heap.next_object = 1 << 40;
        // Only the registry owns the product. Its keyed row must trace dimensions.
        crate::runtime::heap::collect(&mut heap, &mut host, &[]);
        assert_eq!(host.invoke_instance(&getter, &entity, &[]).unwrap(), dims);
        assert_eq!(
            host.invoke_instance(&method(ENTITY_DIMENSIONS, "width", "()F"), &dims, &[])
                .unwrap(),
            Value::Float(f64::from(0.6_f32))
        );
    }

    #[test]
    fn only_registered_products_are_session_roots() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let entity = build_entity(&mut host, &mut next, &b, "demo:one");
        let sibling = build_entity(&mut host, &mut next, &b, "demo:two");
        let Value::Host(h) = &entity else { panic!() };
        let Value::Host(other) = &sibling else {
            panic!()
        };
        assert!(!host.is_strongly_reachable_handle(h));
        register(&mut host, "minecraft:entity_type", "demo:one", &entity);
        assert!(host.is_strongly_reachable_handle(h));
        assert!(!host.is_strongly_reachable_handle(other));
        assert!(!host.is_strongly_reachable_handle(&HostRef::new(h.kind(), h.key())));
        assert!(!StdHost::new().is_strongly_reachable_handle(h));
        let for_holder = method(
            "net/minecraft/core/Registry",
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        host.invoke(
            &for_holder,
            &[
                host_registry::registry("minecraft:entity_type"),
                host_ids::resource_key_named("minecraft:entity_type", "demo:two"),
                sibling.clone(),
            ],
        )
        .unwrap();
        // A synthetic back edge exercises the product's keyed references. No
        // registration owns this cycle, even though it shares a builder.
        let dead = build_entity(&mut host, &mut next, &b, "demo:discard");
        let Value::Host(dead_handle) = &dead else {
            panic!()
        };
        let cycle = format!("java/util/ArrayList#{next}");
        host.mutable_collections
            .insert(cycle.clone(), vec![dead.clone()]);
        host.entity_builder
            .built_entities
            .get_mut(dead_handle.key())
            .unwrap()
            .dimensions = Some(Value::Ref(Some(cycle.clone())));
        let mut heap = crate::runtime::heap::JavaHeap::default();
        heap.next_object = 1 << 40;
        crate::runtime::heap::collect(&mut heap, &mut host, &[]);
        assert!(!host.mutable_collections.contains_key(&cycle));
        assert!(!host.is_built_entity_type_exact(dead_handle));
        assert!(host.is_strongly_reachable_handle(h));
        assert!(host.is_strongly_reachable_handle(other));
    }

    #[test]
    fn transitive_entity_hooks_count_before_mutation_or_allocation() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let key = host_ids::resource_key_named("minecraft:entity_type", "demo:one");
        let f = Value::Float(1.0);
        let passenger = builder_method("passengerAttachments", "[F");
        let before = next;
        for (selector, call, args) in [
            (
                "net/minecraft/util/Util#makeDescriptionId",
                build.clone(),
                vec![key.clone()],
            ),
            (
                "net/minecraft/resources/Identifier#withPrefix",
                build.clone(),
                vec![key.clone()],
            ),
            (
                "net/minecraft/resources/ResourceKey#identifier",
                build,
                vec![key],
            ),
            (
                "net/minecraft/util/Util#makeEnumMap",
                builder_method("sized", "FF"),
                vec![f.clone(), f.clone()],
            ),
            (
                "net/minecraft/world/phys/Vec3#<init>(DDD)V",
                passenger,
                vec![Value::Ref(None)],
            ),
            (
                "net/minecraft/world/phys/Vec3#<clinit>()V",
                builder_method("ridingOffset", "F"),
                vec![f.clone()],
            ),
            (
                "net/minecraft/world/entity/EntityAttachment$Fallback#<clinit>",
                builder_method("nameTagOffset", "F"),
                vec![f.clone()],
            ),
            (
                "net/minecraft/resources/DependantName#fixed",
                builder_method("noLootTable", ""),
                vec![],
            ),
        ] {
            select_hook(&mut host, selector);
            let counts = host.unknown_host_call_count();
            assert!(
                matches!(
                    host.invoke_instance(&call, &b, &args),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{selector}"
            );
            assert!(
                matches!(
                    host.allocating_call(&call, Some(&b), &args, &mut next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                ),
                "{selector}"
            );
            assert!(
                matches!(
                    host.dispatch_verified_entity_builder_call(&call, Some(&b), &args, &mut next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                ),
                "{selector}"
            );
            assert_eq!(next, before);
            assert_eq!(host.unknown_host_call_count(), counts + 3);
        }
        for selector in [
            "net/minecraft/util/Util#makeEnumMap",
            "net/minecraft/world/phys/Vec3#<init>(DDD)V",
            "net/minecraft/world/entity/EntityAttachment$Fallback#<clinit>",
        ] {
            select_hook(&mut host, selector);
            if !selector.starts_with("net/minecraft/util/Util#") {
                assert!(matches!(
                    host.allocating_enum_values(ENTITY_ATTACHMENT, &mut next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                ));
                let field = method(
                    ENTITY_ATTACHMENT,
                    "PASSENGER",
                    "Lnet/minecraft/world/entity/EntityAttachment;",
                );
                assert!(matches!(
                    host.get_static(&field),
                    Err(NativeError::UnknownHostCall(_))
                ));
                assert!(
                    host.capture_passenger_offsets(
                        &builder_method("passengerAttachments", "[F"),
                        &b,
                        std::slice::from_ref(&f)
                    )
                    .is_none()
                );
            }
            for name in ["scalable", "fixed"] {
                let call = method(
                    ENTITY_DIMENSIONS,
                    name,
                    "(FF)Lnet/minecraft/world/entity/EntityDimensions;",
                );
                assert!(matches!(
                    host.allocating_call(&call, None, &[f.clone(), f.clone()], &mut next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                ));
            }
            assert_eq!(next, before);
        }
    }

    #[test]
    fn forged_builder_cannot_reach_registration_fallback() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let builder = make_builder(&mut host, &mut next, misc);
        let Value::Host(h) = &builder else { panic!() };
        let fake = Value::Host(HostRef::new(h.kind(), h.key()));
        let setter = builder_method("noSave", "");
        let set = host.invoke_instance(&setter, &fake, &[]);
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let key = host_ids::resource_key_named("minecraft:entity_type", "demo:fake");
        let built = host.allocating_call(&build, Some(&fake), &[key], &mut next);
        assert!(
            matches!(set, Err(NativeError::UnknownHostCall(_))),
            "{set:?} {built:?}"
        );
        assert!(matches!(built, Some(Err(NativeError::UnknownHostCall(_)))));
        assert_eq!(host.unknown_host_call_count(), 2);
        assert!(matches!(
            host.dispatch_verified_entity_builder_call(&setter, Some(&fake), &[], &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        let entity = build_entity(&mut host, &mut next, &builder, "demo:real");
        register(&mut host, "minecraft:entity_type", "demo:real", &entity);
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "canSerialize", "()Z"), &entity, &[])
                .unwrap(),
            Value::Int(1)
        );
    }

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

    /// The two private fields the host models a direct write of.
    fn written_fields() -> [MethodRef; 2] {
        [
            (
                "dimensions",
                "Lnet/minecraft/world/entity/EntityDimensions;",
            ),
            ("lootTable", "Lnet/minecraft/resources/DependantName;"),
        ]
        .map(|(name, descriptor)| method(ENTITY_BUILDER, name, descriptor))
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
    fn default_immunity_uses_the_live_static_tag_for_reads_and_builders() {
        for path in ["direct", "allocating", "of", "null"] {
            let mut host = StdHost::with_counted_history()
                .with_neoforge_game_classes(false)
                .with_strict_unknown_host_calls();
            host.set_resource_key_pre_launch(true);
            let field = method(
                BLOCK_TAGS,
                "DEFAULT_IMMUNE_TO",
                "Lnet/minecraft/tags/TagKey;",
            );
            let registry = host_ids::registry_key_of("minecraft:block");
            let first = host_ids::identifier_of_text("minecraft:default_immune_to");
            let live = host.create_tag_key(&registry, &first, host_ids::named_id(&first));
            let mut next = 0;
            let tag = match path {
                "direct" => host.get_static(&field).unwrap(),
                "allocating" => host
                    .allocating_static_field(&field, &mut next)
                    .unwrap()
                    .unwrap(),
                _ => {
                    let b = if path == "of" {
                        let misc = mob_category(&mut host, &mut next, "MISC");
                        make_builder(&mut host, &mut next, misc)
                    } else {
                        host.allocating_call(
                            &builder_method(
                                "createNothing",
                                "Lnet/minecraft/world/entity/MobCategory;",
                            ),
                            None,
                            &[Value::Ref(None)],
                            &mut next,
                        )
                        .unwrap()
                        .unwrap()
                    };
                    assert!(host.key_owner_initialized(BLOCK_TAGS), "{path}");
                    let product = build_entity(&mut host, &mut next, &b, "fixture:tag_owner");
                    host.entity_type_immune_to(&product).unwrap().unwrap()
                }
            };
            let Value::Host(h) = &tag else { panic!() };
            assert!(host.is_strongly_reachable_handle(h), "{path}");
            assert_eq!(crate::runtime::same_java_object(&live, &tag), Some(true), "{path}");
            let [_, location] = h.key_fields().unwrap();
            assert_eq!(
                crate::runtime::same_java_object(location, &first),
                Some(true),
                "{path}"
            );

            // The same initialization also owns both the direct and shared tags.
            for id in ["minecraft:dragon_immune", "minecraft:wool"] {
                let later = host
                    .invoke(
                        &method(
                            "net/minecraft/resources/Identifier",
                            "parse",
                            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                        ),
                        &[Value::Ref(Some(id.into()))],
                    )
                    .unwrap();
                let sibling = host.create_tag_key(&registry, &later, host_ids::named_id(&later));
                let Value::Host(handle) = sibling else {
                    panic!()
                };
                let [_, stored] = handle.key_fields().unwrap();
                assert_eq!(
                    crate::runtime::same_java_object(stored, &later),
                    Some(false),
                    "{path} {id}"
                );
            }
            assert_eq!(host.unknown_host_call_count(), 0, "{path}");
        }
    }

    #[test]
    fn rejected_default_immunity_reads_leave_both_tag_owners_pending() {
        let mut host = StdHost::with_counted_history()
            .with_neoforge_game_classes(false)
            .with_strict_unknown_host_calls();
        host.set_resource_key_pre_launch(true);
        select_hook(&mut host, BLOCK_TAGS);
        let mut next = 0;
        let field = method(
            BLOCK_TAGS,
            "DEFAULT_IMMUNE_TO",
            "Lnet/minecraft/tags/TagKey;",
        );
        assert!(matches!(
            host.allocating_static_field(&field, &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert!(matches!(
            host.allocating_call(
                &builder_method("createNothing", "Lnet/minecraft/world/entity/MobCategory;"),
                None,
                &[Value::Ref(None)],
                &mut next,
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert_eq!(host.unknown_host_call_count(), 2);
        assert_eq!(next, 0);
        assert!(!host.key_owner_initialized(BLOCK_TAGS));
        assert!(!host.key_owner_initialized("net/minecraft/tags/BlockItemTags"));
    }

    #[test]
    fn entity_loot_interns_both_fields_at_build() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let create = method(
            host_ids::RESOURCE_KEY,
            "create",
            crate::runtime::hotspot_api::RESOURCE_KEY_CREATE,
        );
        let get = method(ENTITY_TYPE, "getDefaultLootTable", "()Ljava/util/Optional;");
        let loot = host
            .get_static(&method(
                "net/minecraft/core/registries/Registries",
                "LOOT_TABLE",
                "Lnet/minecraft/resources/ResourceKey;",
            ))
            .unwrap();
        let handle = |value: Value| {
            let Value::Host(h) = value else { panic!() };
            h
        };
        let name = handle(host.key_location(&loot).unwrap());
        // Both the registration observer and the standalone builder resolve loot.
        for (id, category) in [("normal", misc), ("standalone", Value::Ref(None))] {
            let builder = make_builder(&mut host, &mut next, category);
            let path = format!("demo:nested/{id}");
            let product = build_entity(&mut host, &mut next, &builder, &path);
            let late = host
                .invoke(
                    &method(
                        host_ids::IDENTIFIER,
                        "parse",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                    ),
                    &[Value::Ref(Some(format!("demo:entities/nested/{id}")))],
                )
                .unwrap();
            let request = host.invoke(&create, &[loot.clone(), late.clone()]).unwrap();
            let actual = handle(host.key_location(&request).unwrap());
            assert_eq!(actual.same_object(&handle(late)), Some(false));
            register(&mut host, "minecraft:entity_type", &path, &product);
            let mut heap = crate::runtime::heap::JavaHeap::default();
            heap.next_object = 1 << 40;
            crate::runtime::heap::collect(&mut heap, &mut host, &[]);
            let stored = host.invoke_instance(&get, &product, &[]).unwrap();
            assert_eq!(
                handle(stored.clone()).origin(),
                handle(host.invoke_instance(&get, &product, &[]).unwrap()).origin()
            );
            let key = crate::runtime::host_optional::optional_present(&stored).unwrap();
            assert_eq!(key, request);
            assert_eq!(
                handle(host.key_location(&key).unwrap()).origin(),
                actual.origin()
            );
            assert_eq!(
                handle(host.key_registry_name(&key).unwrap()).origin(),
                name.origin()
            );
        }

        // An earlier key can have a distinct registry-name Identifier too.
        let first = host_ids::identifier_of_text("demo:entities/before");
        let other = host_ids::identifier_of_text("minecraft:loot_table");
        let parent = host
            .invoke(
                &create,
                &[host_ids::registry_key_of("demo:other"), other.clone()],
            )
            .unwrap();
        let earlier = host.invoke(&create, &[parent, first.clone()]).unwrap();
        let builder = make_builder(&mut host, &mut next, Value::Ref(None));
        let product = build_entity(&mut host, &mut next, &builder, "demo:before");
        drop(earlier);
        let key = host
            .entity_type_default_loot_table(&product)
            .unwrap()
            .unwrap();
        assert_eq!(
            handle(host.key_location(&key).unwrap()).origin(),
            handle(first).origin()
        );
        assert_eq!(
            handle(host.key_registry_name(&key).unwrap()).origin(),
            handle(other).origin()
        );

        host.invoke_instance(&builder_method("noLootTable", ""), &builder, &[])
            .unwrap();
        let empty = build_entity(&mut host, &mut next, &builder, "demo:empty");
        assert_eq!(host.entity_type_default_loot_table(&empty), Some(None));
        let free = host_ids::identifier_of_text("demo:entities/empty");
        let key = host.invoke(&create, &[loot, free.clone()]).unwrap();
        assert_eq!(
            handle(host.key_location(&key).unwrap()).origin(),
            handle(free).origin()
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn string_entity_registration_promotes_the_live_key_before_later_factories() {
        let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let builder = make_builder(&mut host, &mut next, misc);
        let registry = host_registry::registry("minecraft:entity_type");
        let owner = host_ids::registry_key_of("minecraft:entity_type");
        let register = method(
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let get = method(
            "net/minecraft/core/Registry",
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let create = method(
            host_ids::RESOURCE_KEY,
            "create",
            crate::runtime::hotspot_api::RESOURCE_KEY_CREATE,
        );
        for text in ["demo:fresh", "demo:early", "bare_path"] {
            let product = build_entity(&mut host, &mut next, &builder, "demo:build");
            let first = host_ids::identifier_of_text(text);
            let earlier = (text == "demo:early").then(|| {
                host.invoke(&create, &[owner.clone(), first.clone()])
                    .unwrap()
            });
            let args = [
                registry.clone(),
                Value::Ref(Some(text.into())),
                product.clone(),
            ];
            assert_eq!(host.invoke(&register, &args).unwrap(), product);
            drop(earlier);
            let late = host
                .invoke(
                    &method(
                        host_ids::IDENTIFIER,
                        "parse",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                    ),
                    &[Value::Ref(Some(text.into()))],
                )
                .unwrap();
            let reopened = host
                .invoke(&create, &[owner.clone(), late.clone()])
                .unwrap();
            let stored = host.key_location(&reopened).unwrap();
            assert_eq!(stored, first);
            if text == "demo:early" {
                assert_eq!(crate::runtime::same_java_object(&stored, &first), Some(true));
            } else {
                assert_eq!(crate::runtime::same_java_object(&stored, &late), Some(false));
            }
            for _ in 0..2 {
                let reverse = host
                    .invoke_instance(&get, &registry, std::slice::from_ref(&product))
                    .unwrap();
                assert_eq!(crate::runtime::same_java_object(&reverse, &stored), Some(true));
            }
        }
        assert_eq!(host.registrations().len(), 3);
        assert_eq!(host.unknown_host_call_count(), 0);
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
        assert_eq!(
            host_ids::tag_key_parts(&immune_tag),
            Some((
                "minecraft:root".into(),
                "minecraft:block".into(),
                "minecraft:default_immune_to".into()
            ))
        );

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
    fn unknown_setter_invalidates_a_previously_null_size() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let [size, _] = written_fields();
        assert!(host.forget_written_builder_field(&b, &size, Some(false)));
        for (call, args) in [
            (builder_method("customModSetter", ""), vec![]),
            (builder_method("eyeHeight", "F"), vec![Value::Float(1.0)]),
            (
                method(
                    ENTITY_BUILDER,
                    "build",
                    "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
                ),
                vec![host_ids::resource_key_named(
                    "minecraft:entity_type",
                    "check:unknown",
                )],
            ),
        ] {
            assert!(
                matches!(
                    host.allocating_call(&call, Some(&b), &args, &mut next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                ),
                "{call:?}"
            );
        }
        assert_eq!(host.unknown_host_call_count(), 3);
        assert!(host.registrations().is_empty());
    }

    #[test]
    fn null_dimensions_follow_build_order_and_unknown_dimensions_refuse() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let [size, _] = written_fields();
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        for category in [misc, Value::Ref(None)] {
            let standalone = matches!(category, Value::Ref(None));
            let b = make_builder(&mut host, &mut next, category);
            assert!(host.forget_written_builder_field(&b, &size, Some(false)));
            let null_error = |host: &StdHost| {
                let err = host
                    .check_entity_builder_build(&b, true)
                    .unwrap()
                    .unwrap_err();
                let NativeError::UncaughtException { class, message, .. } = err else {
                    panic!("{err:?}")
                };
                assert_eq!(class, "java/lang/NullPointerException");
                message.unwrap()
            };
            assert!(null_error(&host).contains("\"name\" is null"));
            host.allocating_call(&builder_method("noSave", ""), Some(&b), &[], &mut next)
                .unwrap()
                .unwrap();
            assert!(null_error(&host).contains("withAttachments("));
            // A counted reference may represent either null or a real size.
            if standalone {
                host.forget_unidentified_builder_field(&size);
            } else {
                assert!(host.forget_written_builder_field(&b, &size, None));
            }
            let key = host_ids::resource_key_named("minecraft:entity_type", "check:unknown_size");
            assert!(matches!(
                host.allocating_call(&build, Some(&b), &[key], &mut next),
                Some(Err(NativeError::UnknownHostCall(_)))
            ));
            assert!(host.forget_written_builder_field(&b, &size, Some(true)));
            let product = build_entity(&mut host, &mut next, &b, "check:restored_size");
            assert_eq!(
                host.entity_type_uncertain_facets(&product),
                Some(facet::DIMENSIONS)
            );
        }
        assert_eq!(host.unknown_host_call_count(), 2);
    }

    #[test]
    fn written_dimensions_forget_only_that_builders_size() {
        fn set(host: &mut StdHost, next: &mut usize, b: &Value, call: &MethodRef, args: &[Value]) {
            let answer = host.allocating_call(call, Some(b), args, next);
            assert_eq!(answer.unwrap().unwrap(), *b);
        }
        fn product(host: &mut StdHost, next: &mut usize, b: &Value, id: &str) -> Value {
            let product = build_entity(host, next, b, id);
            register(host, "minecraft:entity_type", id, &product);
            product
        }
        const DIMS: &str = "Lnet/minecraft/world/entity/EntityDimensions;";
        let field = method(ENTITY_BUILDER, "dimensions", DIMS);
        let sized = builder_method("sized", "FF");
        let eye_height = builder_method("eyeHeight", "F");
        let tracking = builder_method("clientTrackingRange", "I");

        // A null category builds through the standalone path, the other through registration.
        for standalone in [false, true] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            let mut next = 0;
            let misc = mob_category(&mut host, &mut next, "MISC");
            let category = if standalone {
                Value::Ref(None)
            } else {
                misc.clone()
            };
            let b = make_builder(&mut host, &mut next, category);
            let sibling = make_builder(&mut host, &mut next, misc);
            let small = [Value::Float(2.0), Value::Float(3.0)];
            set(&mut host, &mut next, &b, &sized, &small);
            set(&mut host, &mut next, &sibling, &sized, &small);
            set(&mut host, &mut next, &b, &tracking, &[Value::Int(7)]);
            let old = product(&mut host, &mut next, &b, "demo:old");

            // Only this field of this live builder is meant.
            let Value::Host(h) = &b else { panic!() };
            let forged = Value::Host(HostRef::new(h.kind(), h.key()));
            assert!(host.entity_builder_field_written(&forged, &field, Some(true)));
            assert!(!host.entity_builder_field_written(&old, &field, Some(true)));
            for other in [
                method(ENTITY_TYPE, "dimensions", DIMS),
                method(ENTITY_BUILDER, "size", DIMS),
                method(ENTITY_BUILDER, "dimensions", "Ljava/lang/Object;"),
            ] {
                assert!(!host.entity_builder_field_written(&b, &other, Some(true)));
            }
            let kept = product(&mut host, &mut next, &b, "demo:kept");

            assert!(host.entity_builder_field_written(&b, &field, Some(true)));
            let changed = product(&mut host, &mut next, &b, "demo:changed");
            // Java derives the new eye height from the written object.
            set(&mut host, &mut next, &b, &eye_height, &[Value::Float(1.0)]);
            let eyed = product(&mut host, &mut next, &b, "demo:eyed");
            let large = [Value::Float(8.0), Value::Float(9.0)];
            set(&mut host, &mut next, &b, &sized, &large);
            let reset = product(&mut host, &mut next, &b, "demo:reset");
            let sibling = product(&mut host, &mut next, &sibling, "demo:sibling");

            for (known, width, height) in [
                (&old, 2.0_f32, 3.0_f32),
                (&kept, 2.0, 3.0),
                (&reset, 8.0, 9.0),
                (&sibling, 2.0, 3.0),
            ] {
                assert_eq!(host.entity_type_uncertain_facets(known), Some(0));
                assert_eq!(
                    host.entity_type_exact_dims(known),
                    Some((width, height, height * 0.85_f32))
                );
            }
            let range = method(ENTITY_TYPE, "clientTrackingRange", "()I");
            for unknown in [&changed, &eyed] {
                // Nothing but the size became uncertain, and the loot key was still interned.
                let facets = host.entity_type_uncertain_facets(unknown);
                assert_eq!(facets, Some(facet::DIMENSIONS));
                assert!(matches!(
                    host.entity_type_default_loot_table(unknown),
                    Some(Some(_))
                ));
                let answer = host.invoke_instance(&range, unknown, &[]);
                assert_eq!(answer.unwrap(), Value::Int(7));
            }
            assert_eq!(host.unknown_host_call_count(), 0);

            let getters = [
                method(ENTITY_TYPE, "getWidth", "()F"),
                method(ENTITY_TYPE, "getHeight", "()F"),
                method(ENTITY_TYPE, "getDimensions", &format!("(){DIMS}")),
            ];
            for unknown in [&changed, &eyed] {
                for getter in &getters {
                    assert!(matches!(
                        host.allocating_call(getter, Some(unknown), &[], &mut next),
                        Some(Err(NativeError::UnknownHostCall(_)))
                    ));
                }
            }
            assert_eq!(host.unknown_host_call_count(), 6);
        }
    }

    #[test]
    fn written_loot_stops_the_build_until_no_loot_table() {
        fn set(host: &mut StdHost, next: &mut usize, b: &Value, name: &str) {
            let answer = host.allocating_call(&builder_method(name, ""), Some(b), &[], next);
            assert_eq!(answer.unwrap().unwrap(), *b);
        }
        // Whether nothing holds the default loot key of `id`, so a later Identifier wins.
        fn free(host: &mut StdHost, id: &str) -> bool {
            let late = host_ids::identifier_of_text(&entity_loot_id(id));
            let create = method(
                host_ids::RESOURCE_KEY,
                "create",
                crate::runtime::hotspot_api::RESOURCE_KEY_CREATE,
            );
            let parent = host_ids::registry_key_of("minecraft:loot_table");
            let key = host.invoke(&create, &[parent, late.clone()]).unwrap();
            let (Some(Value::Host(location)), Value::Host(late)) = (host.key_location(&key), late)
            else {
                panic!()
            };
            location.origin() == late.origin()
        }
        // One attempt to build `id`: its answer, after proving it left nothing behind.
        fn failed(
            host: &mut StdHost,
            next: &mut usize,
            b: &Value,
            id: &str,
        ) -> (NativeError, usize) {
            let build = method(
                ENTITY_BUILDER,
                "build",
                "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
            );
            let key = host_ids::resource_key_named("minecraft:entity_type", id);
            let (objects, counts) = (*next, host.unknown_host_call_count());
            let products = host.entity_builder.built_entities.len();
            let answer = host.allocating_call(&build, Some(b), &[key], next);
            assert_eq!(*next, objects);
            assert_eq!(host.entity_builder.built_entities.len(), products);
            assert!(host.registrations().is_empty());
            let counted = host.unknown_host_call_count() - counts;
            assert!(free(host, id), "{id}");
            (answer.unwrap().unwrap_err(), counted)
        }
        let [size, field] = written_fields();
        // HotSpot's keys for the same fields.
        for (field, written) in [(&size, facet::DIMENSIONS), (&field, facet::LOOT)] {
            let key = method(
                ENTITY_BUILDER,
                &field.name,
                &format!(":{}", field.descriptor),
            );
            assert_eq!(written_facet(&key), Some(written));
        }

        // A null category builds through the standalone path, the other through registration.
        for standalone in [false, true] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            let mut next = 0;
            let misc = mob_category(&mut host, &mut next, "MISC");
            let category = if standalone {
                Value::Ref(None)
            } else {
                misc.clone()
            };
            let b = make_builder(&mut host, &mut next, category);
            let sibling = make_builder(&mut host, &mut next, misc);
            let old = build_entity(&mut host, &mut next, &b, "demo:old");

            // Only this field of this live builder is meant.
            let Value::Host(h) = &b else { panic!() };
            let forged = Value::Host(HostRef::new(h.kind(), h.key()));
            assert!(host.entity_builder_field_written(&forged, &field, Some(true)));
            assert!(!host.entity_builder_field_written(&old, &field, Some(true)));
            for other in [
                method(ENTITY_TYPE, "lootTable", &field.descriptor),
                method(ENTITY_BUILDER, "descriptionId", &field.descriptor),
                method(ENTITY_BUILDER, "lootTable", "Ljava/util/Optional;"),
            ] {
                assert!(!host.entity_builder_field_written(&b, &other, Some(true)));
            }
            let kept = build_entity(&mut host, &mut next, &b, "demo:kept");

            // A real object, a placeholder, then a proven null. No other setter restores it.
            for (present, id) in [
                (Some(true), "demo:object"),
                (None, "demo:placeholder"),
                (Some(false), "demo:null"),
            ] {
                assert!(host.entity_builder_field_written(&b, &field, present));
                set(&mut host, &mut next, &b, "fireImmune");
                let (error, counted) = failed(&mut host, &mut next, &b, id);
                let null_key = host.check_entity_builder_build(&b, true).unwrap();
                assert!(
                    matches!(&null_key, Err(NativeError::UncaughtException { message: Some(m), .. })
                        if m.contains("\"name\" is null")),
                    "{null_key:?}"
                );
                if present == Some(false) {
                    // Java's own failure, so nothing is counted.
                    assert_eq!(counted, 0);
                    assert!(
                        matches!(&error, NativeError::UncaughtException { class, message: Some(m), .. }
                            if class == "java/lang/NullPointerException"
                                && m.contains("\"this.lootTable\" is null")),
                        "{error:?}"
                    );
                } else {
                    assert_eq!(counted, 1);
                    assert!(
                        matches!(&error, NativeError::UnknownHostCall(call) if call.name == "build"),
                        "{error:?}"
                    );
                }
                set(&mut host, &mut next, &b, "noLootTable");
                let id = format!("{id}_reset");
                let empty = build_entity(&mut host, &mut next, &b, &id);
                assert_eq!(host.entity_type_default_loot_table(&empty), Some(None));
                assert_eq!(host.entity_type_uncertain_facets(&empty), Some(0));
                assert!(free(&mut host, &id));
            }

            let sibling = build_entity(&mut host, &mut next, &sibling, "demo:sibling");
            for (known, id) in [
                (&old, "demo:old"),
                (&kept, "demo:kept"),
                (&sibling, "demo:sibling"),
            ] {
                assert!(matches!(
                    host.entity_type_default_loot_table(known),
                    Some(Some(_))
                ));
                assert!(!free(&mut host, id));
            }

            // An unknown setter may replace the null, and it may also have added a null
            // attachment. Neither a later null nor noLootTable proves what `build` does.
            assert!(host.entity_builder_field_written(&b, &field, Some(false)));
            let unknown = host.allocating_call(
                &builder_method("customModSetter", ""),
                Some(&b),
                &[],
                &mut next,
            );
            assert!(matches!(
                unknown,
                Some(Err(NativeError::UnknownHostCall(_)))
            ));
            let sized = builder_method("sized", "FF");
            let args = [Value::Float(1.0), Value::Float(1.0)];
            let answer = host.allocating_call(&sized, Some(&b), &args, &mut next);
            assert_eq!(answer.unwrap().unwrap(), b);
            for step in ["demo:setter", "demo:null_again", "demo:none_again"] {
                match step {
                    "demo:null_again" => {
                        assert!(host.entity_builder_field_written(&b, &field, Some(false)));
                    }
                    "demo:none_again" => set(&mut host, &mut next, &b, "noLootTable"),
                    _ => {}
                }
                let (error, counted) = failed(&mut host, &mut next, &b, step);
                assert!(matches!(error, NativeError::UnknownHostCall(_)), "{step}");
                assert_eq!(counted, 1, "{step}");
            }
        }
    }

    /// 26.3 `build` with real bytecode, every combination: a null `name`, `dimensions`, a null
    /// attachment point, a null `id`, then `lootTable`.
    #[test]
    fn a_null_loot_table_fails_after_every_earlier_null() {
        let [size, loot] = written_fields();
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        for case in 0..16 {
            let [no_save, null_size, null_point, null_key] =
                [1, 2, 4, 8].map(|bit| case & bit != 0);
            let b = make_builder(&mut host, &mut next, misc.clone());
            assert!(host.forget_written_builder_field(&b, &loot, Some(false)));
            if null_size {
                assert!(host.forget_written_builder_field(&b, &size, Some(false)));
            }
            let point = builder_method("vehicleAttachment", "Lnet/minecraft/world/phys/Vec3;");
            for (call, args, wanted) in [
                (builder_method("noSave", ""), vec![], no_save),
                (point, vec![Value::Ref(None)], null_point),
            ] {
                if wanted {
                    let answer = host.allocating_call(&call, Some(&b), &args, &mut next);
                    assert_eq!(answer.unwrap().unwrap(), b);
                }
            }
            let expected = match (null_key, null_size, null_point) {
                (true, _, _) if !no_save => Some("\"name\" is null"),
                (_, true, _) => Some("\"this.dimensions\" is null"),
                (_, _, true) => None,
                (true, _, _) => Some("\"id\" is null"),
                _ => Some("\"this.lootTable\" is null"),
            };
            let error = host.check_entity_builder_build(&b, null_key);
            let Some(Err(NativeError::UncaughtException { message, .. })) = error else {
                panic!("{case}: {error:?}")
            };
            assert_eq!(message.is_some(), expected.is_some(), "{case}: {message:?}");
            assert!(
                message
                    .unwrap_or_default()
                    .contains(expected.unwrap_or_default()),
                "{case}"
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn no_loot_table_restores_the_loot_and_nothing_else() {
        let [size, loot] = written_fields();
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let none = builder_method("noLootTable", "");
        let key = host_ids::resource_key_named("minecraft:entity_type", "demo:stopped");
        for standalone in [false, true] {
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            let mut next = 0;
            let misc = mob_category(&mut host, &mut next, "MISC");
            let category = if standalone { Value::Ref(None) } else { misc };
            let b = make_builder(&mut host, &mut next, category.clone());
            let sibling = make_builder(&mut host, &mut next, category);
            let old = build_entity(&mut host, &mut next, &b, "demo:old");
            let counts = |host: &mut StdHost, next: &mut usize, b: &Value| {
                matches!(
                    host.allocating_call(&build, Some(b), std::slice::from_ref(&key), next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                )
            };
            let restore = |host: &mut StdHost, next: &mut usize, b: &Value| {
                let answer = host.allocating_call(&none, Some(b), &[], next);
                assert_eq!(answer.unwrap().unwrap(), *b);
            };

            // A number counted earlier taints only the setters that take one.
            host.mark_counted_numeric_for_test();

            // A size replaced beside the loot table stays unknown.
            assert!(host.forget_written_builder_field(&b, &size, Some(true)));
            assert!(host.forget_written_builder_field(&b, &loot, Some(true)));
            assert!(counts(&mut host, &mut next, &b));
            restore(&mut host, &mut next, &b);
            let product = build_entity(&mut host, &mut next, &b, "demo:size");
            assert_eq!(
                host.entity_type_uncertain_facets(&product),
                Some(facet::DIMENSIONS)
            );
            assert_eq!(host.entity_type_default_loot_table(&product), Some(None));

            // An unknown receiver can be either builder, so even a proven null is forgotten and
            // each needs its own noLootTable. Earlier products keep their loot tables.
            assert!(host.forget_written_builder_field(&b, &loot, Some(false)));
            host.forget_unidentified_builder_field(&method(ENTITY_BUILDER, "serialize", "Z"));
            assert!(matches!(
                host.check_entity_builder_build(&b, false),
                Some(Err(NativeError::UncaughtException { .. }))
            ));
            host.forget_unidentified_builder_field(&loot);
            for builder in [&b, &sibling] {
                assert!(counts(&mut host, &mut next, builder));
                restore(&mut host, &mut next, builder);
                let product = build_entity(&mut host, &mut next, builder, "demo:restored");
                assert_eq!(host.entity_type_default_loot_table(&product), Some(None));
            }
            assert_eq!(host.entity_type_uncertain_facets(&old), Some(0));
            assert!(matches!(
                host.entity_type_default_loot_table(&old),
                Some(Some(_))
            ));

            // The size still decides whether `build` can run at all.
            assert!(host.forget_written_builder_field(&b, &loot, Some(false)));
            assert!(host.forget_written_builder_field(&b, &size, None));
            assert!(counts(&mut host, &mut next, &b));
            restore(&mut host, &mut next, &b);
            assert!(counts(&mut host, &mut next, &b));

            // An unreadable point may be null, which Java rejects before the loot table.
            let point = builder_method("vehicleAttachment", "Lnet/minecraft/world/phys/Vec3;");
            let opaque = [crate::runtime::callback_marker::test_token("point")];
            assert!(host.forget_written_builder_field(&sibling, &loot, Some(false)));
            assert!(matches!(
                host.allocating_call(&point, Some(&sibling), &opaque, &mut next),
                Some(Err(NativeError::UnknownHostCall(_)))
            ));
            assert!(counts(&mut host, &mut next, &sibling));
            restore(&mut host, &mut next, &sibling);
            let product = build_entity(&mut host, &mut next, &sibling, "demo:point");
            assert_eq!(
                host.entity_type_uncertain_facets(&product),
                Some(facet::ATTACHMENTS)
            );
            assert_eq!(host.entity_type_default_loot_table(&product), Some(None));
            assert!(host.registrations().is_empty());
            // Six stopped builds and the unreadable point.
            assert_eq!(host.unknown_host_call_count(), 7);
        }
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

        // Numeric uncertainty does not change the default loot choice.
        let late = host
            .invoke(
                &method(
                    host_ids::IDENTIFIER,
                    "parse",
                    "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                ),
                &[Value::Ref(Some("demo:entities/tainted".into()))],
            )
            .unwrap();
        let parent = host_ids::registry_key_of("minecraft:loot_table");
        let key = host
            .invoke(
                &method(
                    host_ids::RESOURCE_KEY,
                    "create",
                    crate::runtime::hotspot_api::RESOURCE_KEY_CREATE,
                ),
                &[parent, late.clone()],
            )
            .unwrap();
        let Some(Value::Host(location)) = host.key_location(&key) else {
            panic!()
        };
        let Value::Host(late) = late else { panic!() };
        assert_eq!(location.same_object(&late), Some(false));
        assert_eq!(
            host.entity_type_default_loot_table(&entity),
            Some(Some(key))
        );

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
        // P1-3: `FabricBlockEntityType.addValidBlock` is implemented in `BlockEntityTypeMixin`
        // (its default interface method throws `AssertionError("Implemented in Mixin")`).
        // On `StdHost` (where Mixin weaving is not proven active), `addValidBlock` MUST count
        // instead of silently mutating `validBlocks`!
        let add_valid = method(
            FABRIC_BE_TYPE,
            "addValidBlock",
            "(Lnet/minecraft/world/level/block/Block;)V",
        );
        let before_add = host.unknown_host_call_count();
        assert!(matches!(
            host.invoke_instance(&add_valid, &first, &[oak]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), before_add + 1);
        assert_eq!(
            host.invoke_instance(&is_valid, &first, &[oak_state])
                .unwrap(),
            Value::Int(0)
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

    fn assert_intrusive_hook_stops_build(owner: &str) {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        select_hook(&mut host, owner);
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let id = host_ids::resource_key_named("minecraft:entity_type", "demo:intrusive");
        let before = next;
        let counts = host.unknown_host_call_count();
        assert!(matches!(
            host.allocating_call(&build, Some(&b), &[id], &mut next),
            Some(Err(NativeError::UnknownHostCall(ref call))) if call == &build
        ));
        assert_eq!(host.unknown_host_call_count(), counts + 1);
        assert_eq!(next, before);
        assert!(host.entity_builder.built_entities.is_empty());
        assert!(host.registrations().is_empty());
    }

    #[test]
    fn a_hook_on_intrusive_holder_creation_stops_build_before_allocation() {
        assert_intrusive_hook_stops_build("net/minecraft/core/Holder$Reference");
    }

    /// The Mixin can add `createIntrusiveHolder`, which this class only inherits.
    #[test]
    fn a_hook_on_the_entity_registry_class_stops_build_before_allocation() {
        assert_intrusive_hook_stops_build("net/minecraft/core/DefaultedMappedRegistry");
    }

    #[test]
    fn a_hook_on_the_registry_interface_stops_build_before_allocation() {
        assert_intrusive_hook_stops_build(REGISTRY);
    }

    /// `build` gives the product its one holder. The host does not have that object, before
    /// registration or after.
    #[test]
    fn the_holder_of_a_built_entity_still_counts() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let entity = build_entity(&mut host, &mut next, &b, "demo:held");
        let holder = method(
            ENTITY_TYPE,
            "builtInRegistryHolder",
            "()Lnet/minecraft/core/Holder$Reference;",
        );
        assert!(!is_modeled_entity_type_getter(
            &holder.name,
            &holder.descriptor
        ));
        for registered in [false, true] {
            if registered {
                register(&mut host, "minecraft:entity_type", "demo:held", &entity);
            }
            let counts = host.unknown_host_call_count();
            assert!(matches!(
                host.invoke_instance(&holder, &entity, &[]),
                Err(NativeError::UnknownHostCall(ref call)) if call == &holder
            ));
            assert_eq!(host.unknown_host_call_count(), counts + 1);
        }
    }

    #[test]
    fn p1_2_stdhost_selection_gates_all_modeled_and_companion_classes() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;

        // First allocate clean handles before installing a selection.
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc.clone());
        let entity = build_entity(&mut host, &mut next, &b, "demo:gated");
        register(&mut host, "minecraft:entity_type", "demo:gated", &entity);
        let dims = host
            .allocating_call(
                &method(
                    ENTITY_DIMENSIONS,
                    "scalable",
                    "(FF)Lnet/minecraft/world/entity/EntityDimensions;",
                ),
                None,
                &[Value::Float(1.0), Value::Float(2.0)],
                &mut next,
            )
            .unwrap()
            .unwrap();
        let passenger = host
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
        let factory = crate::runtime::callback_marker::test_token("f");
        let empty_arr_key = format!("[Lnet/minecraft/world/level/block/Block;#{next}");
        next += 1;
        host.heap.arrays.insert(
            empty_arr_key.clone(),
            crate::runtime::array_data::ArrayData::from(Vec::new()),
        );
        let empty_arr = Value::Ref(Some(empty_arr_key));
        let be_create = method(
            FABRIC_BE_BUILDER,
            "create",
            "(Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;[Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;",
        );
        let be_builder = host
            .allocating_call(
                &be_create,
                None,
                &[factory.clone(), empty_arr.clone()],
                &mut next,
            )
            .unwrap()
            .unwrap();
        let be_build = method(
            FABRIC_BE_BUILDER,
            "build",
            "()Lnet/minecraft/world/level/block/entity/BlockEntityType;",
        );
        let be_ext = host
            .allocating_call(&be_build, Some(&be_builder), &[], &mut next)
            .unwrap()
            .unwrap();

        // 1. Companion `EntityTypes` Mixin hides `EntityType.onlyOpCanSetNbt()` only.
        select_hook(&mut host, ENTITY_TYPES);
        assert!(matches!(
            host.invoke_instance(&method(ENTITY_TYPE, "onlyOpCanSetNbt", "()Z"), &entity, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "canSummon", "()Z"), &entity, &[])
                .unwrap(),
            Value::Int(1)
        );

        // 2. Companion `BlockEntityTypes` Mixin hides `BlockEntityType.onlyOpCanSetNbt()`.
        select_hook(&mut host, BLOCK_ENTITY_TYPES);
        assert!(matches!(
            host.invoke_instance(
                &method(BLOCK_ENTITY_TYPE, "onlyOpCanSetNbt", "()Z"),
                &be_ext,
                &[]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));

        // 3. Companion `BlockTags` Mixin hides `BlockTags.DEFAULT_IMMUNE_TO` AND `EntityType$Builder.of`.
        select_hook(&mut host, BLOCK_TAGS);
        assert!(matches!(
            host.get_static(&method(
                BLOCK_TAGS,
                "DEFAULT_IMMUNE_TO",
                "Lnet/minecraft/tags/TagKey;",
            )),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.allocating_call(
                &builder_method("createNothing", "Lnet/minecraft/world/entity/MobCategory;"),
                None,
                std::slice::from_ref(&misc),
                &mut next,
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));

        // 4. `EntityType$Builder` Mixin blocks direct `StdHost` calls, while verified dispatch works.
        select_hook(&mut host, ENTITY_BUILDER);
        assert!(matches!(
            host.allocating_call(
                &builder_method("createNothing", "Lnet/minecraft/world/entity/MobCategory;"),
                None,
                std::slice::from_ref(&misc),
                &mut next,
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        let verified_b = host
            .dispatch_verified_entity_builder_call(
                &builder_method("createNothing", "Lnet/minecraft/world/entity/MobCategory;"),
                None,
                std::slice::from_ref(&misc),
                &mut next,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            host.dispatch_verified_entity_builder_call(
                &builder_method("fireImmune", ""),
                Some(&verified_b),
                &[],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            verified_b
        );

        // 5. `GameMixins::Pending` (incomplete/revoked selection) fails closed on EVERY class!
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(matches!(
            host.allocating_enum_values(ENTITY_ATTACHMENT, &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert!(matches!(
            host.invoke_instance(
                &method(ENTITY_ATTACHMENT, "ordinal", "()I"),
                &passenger,
                &[]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.invoke_instance(&method(ENTITY_TYPE, "canSummon", "()Z"), &entity, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.invoke_instance(&method(ENTITY_DIMENSIONS, "width", "()F"), &dims, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.allocating_call(&be_create, None, &[factory, empty_arr], &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert!(matches!(
            host.allocating_call(&be_build, Some(&be_builder), &[], &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
    }

    #[test]
    fn p1_4_whole_builder_taint_irreversible_and_blocks_all_getters() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);

        // Unknown builder method taints the entire builder irreversibly!
        let unknown_setter = builder_method("customModSetter", "");
        assert!(matches!(
            host.allocating_call(&unknown_setter, Some(&b), &[], &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        // Subsequent constant setters (`noUpdateInterval`, `noLootTable`, `fireImmune`, `sized`)
        // MUST NOT clear whole-builder taint!
        let _ = host
            .allocating_call(
                &builder_method("noUpdateInterval", ""),
                Some(&b),
                &[],
                &mut next,
            )
            .unwrap()
            .unwrap();
        let _ = host
            .allocating_call(&builder_method("noLootTable", ""), Some(&b), &[], &mut next)
            .unwrap()
            .unwrap();
        let _ = host
            .allocating_call(&builder_method("fireImmune", ""), Some(&b), &[], &mut next)
            .unwrap()
            .unwrap();
        let _ = host
            .allocating_call(
                &builder_method("sized", "FF"),
                Some(&b),
                &[Value::Float(1.0), Value::Float(2.0)],
                &mut next,
            )
            .unwrap()
            .unwrap();

        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let key = host_ids::resource_key_named("minecraft:entity_type", "demo:tainted_all");
        let before = next;
        assert!(matches!(
            host.allocating_call(&build, Some(&b), &[key], &mut next),
            Some(Err(NativeError::UnknownHostCall(ref call))) if call == &build
        ));
        assert_eq!(next, before);
        assert!(host.entity_builder.built_entities.is_empty());
        assert!(host.registrations().is_empty());

        // Keep the getter checks independent of the refusal above. Seed a
        // snapshot with whole-product uncertainty explicitly.
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let entity = build_entity(&mut host, &mut next, &b, "demo:tainted_all");
        register(
            &mut host,
            "minecraft:entity_type",
            "demo:tainted_all",
            &entity,
        );

        let (id, _) = live_handle(&entity, ENTITY_TYPE).unwrap();
        host.entity_builder
            .built_entities
            .get_mut(&id)
            .unwrap()
            .whole_builder_tainted = true;

        assert!(host.entity_type_exact_dims(&entity).is_none());
        assert!(host.entity_type_default_loot_table(&entity).is_none());
        assert!(host.entity_type_description_id(&entity).is_none());
        assert!(host.entity_type_category(&entity).is_none());
        assert_eq!(host.entity_type_uncertain_facets(&entity), Some(facet::ALL));

        for (name, desc) in [
            ("canSerialize", "()Z"),
            ("canSummon", "()Z"),
            ("fireImmune", "()Z"),
            ("canSpawnFarFromPlayer", "()Z"),
            ("isAllowedInPeaceful", "()Z"),
            ("trackDeltas", "()Z"),
            ("hasUpdateInterval", "()Z"),
            ("onlyOpCanSetNbt", "()Z"),
            ("clientTrackingRange", "()I"),
            ("updateInterval", "()I"),
            ("getWidth", "()F"),
            ("getHeight", "()F"),
            (
                "getDimensions",
                "()Lnet/minecraft/world/entity/EntityDimensions;",
            ),
            ("getDefaultLootTable", "()Ljava/util/Optional;"),
            (
                "requiredFeatures",
                "()Lnet/minecraft/world/flag/FeatureFlagSet;",
            ),
            ("getDescriptionId", "()Ljava/lang/String;"),
            ("toShortString", "()Ljava/lang/String;"),
            ("toString", "()Ljava/lang/String;"),
            ("getCategory", "()Lnet/minecraft/world/entity/MobCategory;"),
        ] {
            let m = method(ENTITY_TYPE, name, desc);
            assert!(
                matches!(
                    host.allocating_call(&m, Some(&entity), &[], &mut next),
                    Some(Err(NativeError::UnknownHostCall(_)))
                ),
                "expected {name}{desc} to count under whole-builder taint"
            );
        }
    }

    /// The report's reasons are those `build` refuses for, and asking for them changes nothing.
    #[test]
    fn build_blockers_name_what_build_refuses() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let build = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let loot = method(
            ENTITY_BUILDER,
            "lootTable",
            "Lnet/minecraft/resources/DependantName;",
        );
        let size = method(
            ENTITY_BUILDER,
            "dimensions",
            "Lnet/minecraft/world/entity/EntityDimensions;",
        );
        let builders: Vec<_> = (0..4)
            .map(|_| {
                let misc = mob_category(&mut host, &mut next, "MISC");
                make_builder(&mut host, &mut next, misc)
            })
            .collect();
        assert!(host.forget_written_builder_field(&builders[1], &loot, Some(true)));
        assert!(host.forget_written_builder_field(&builders[2], &size, None));
        assert!(matches!(
            host.allocating_call(
                &builder_method("customModSetter", ""),
                Some(&builders[3]),
                &[],
                &mut next,
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        let expected: [&[&str]; 4] = [
            &[],
            &["loot_unknown"],
            &["dimensions_unknown"],
            &["dimensions_unknown", "builder_tainted", "loot_unknown"],
        ];
        for (n, (builder, expected)) in builders.iter().zip(expected).enumerate() {
            let before = (next, host.unknown_host_call_count());
            assert_eq!(host.entity_build_blockers(builder), expected, "{n}");
            assert_eq!((next, host.unknown_host_call_count()), before, "{n}");
            let key = host_ids::resource_key_named("minecraft:entity_type", &format!("demo:b{n}"));
            let refused = matches!(
                host.allocating_call(&build, Some(builder), &[key], &mut next),
                Some(Err(NativeError::UnknownHostCall(_)))
            );
            assert_eq!(refused, !expected.is_empty(), "{n}");
            // A refusal leaves the builder as the report then describes it.
            assert_eq!(host.entity_build_blockers(builder), expected, "{n}");
        }
        assert_eq!(
            host.entity_build_blockers(&Value::Ref(None)),
            ["receiver_untracked"]
        );
        assert_eq!(
            host.entity_reported_mixins(ENTITY_TYPE),
            Some((Vec::new(), true))
        );
    }

    #[test]
    fn p1_5_direct_constructor_counts_null_and_mutable_sets_without_a_holder() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let init = method(
            BLOCK_ENTITY_TYPE,
            "<init>",
            "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V",
        );
        let set = "java/util/HashSet#caller".to_string();
        host.mutable_collections.insert(set.clone(), Vec::new());
        for blocks in [Value::Ref(None), Value::Ref(Some(set))] {
            let product = crate::runtime::jar_object::Numbers::new(&mut next)
                .handle(BLOCK_ENTITY_TYPE)
                .unwrap();
            let supplier = crate::runtime::callback_marker::test_token("supplier");
            assert!(matches!(
                host.invoke_instance(&init, &product, &[supplier, blocks]),
                Err(NativeError::UnknownHostCall(_))
            ));
            assert!(host.block_entity_valid_blocks(&product).is_none());
        }
        assert_eq!(host.unknown_host_call_count(), 2);
    }

    #[test]
    fn p1_6_entity_dimensions_scale_counts_under_taint_when_not_fixed() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let scalable = host
            .allocating_call(
                &method(
                    ENTITY_DIMENSIONS,
                    "scalable",
                    "(FF)Lnet/minecraft/world/entity/EntityDimensions;",
                ),
                None,
                &[Value::Float(1.0), Value::Float(2.0)],
                &mut next,
            )
            .unwrap()
            .unwrap();
        let fixed = host
            .allocating_call(
                &method(
                    ENTITY_DIMENSIONS,
                    "fixed",
                    "(FF)Lnet/minecraft/world/entity/EntityDimensions;",
                ),
                None,
                &[Value::Float(1.0), Value::Float(2.0)],
                &mut next,
            )
            .unwrap()
            .unwrap();
        let scale1 = method(
            ENTITY_DIMENSIONS,
            "scale",
            "(F)Lnet/minecraft/world/entity/EntityDimensions;",
        );
        let scale2 = method(
            ENTITY_DIMENSIONS,
            "scale",
            "(FF)Lnet/minecraft/world/entity/EntityDimensions;",
        );

        // Untainted: scale(1.0f) returns `this` cleanly.
        assert_eq!(
            host.allocating_call(&scale1, Some(&scalable), &[Value::Float(1.0)], &mut next)
                .unwrap()
                .unwrap(),
            scalable
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        // Under `counted_numeric_answered`, `!fixed` scale(F) and scale(FF) MUST count!
        host.mark_counted_numeric_for_test();
        assert!(matches!(
            host.allocating_call(&scale1, Some(&scalable), &[Value::Float(1.0)], &mut next),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert!(matches!(
            host.allocating_call(
                &scale2,
                Some(&scalable),
                &[Value::Float(1.0), Value::Float(1.0)],
                &mut next,
            ),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert_eq!(host.unknown_host_call_count(), 2);

        // Fixed dimensions ALWAYS return `this`, even under taint!
        assert_eq!(
            host.allocating_call(&scale1, Some(&fixed), &[Value::Float(2.0)], &mut next)
                .unwrap()
                .unwrap(),
            fixed
        );
        assert_eq!(
            host.allocating_call(
                &scale2,
                Some(&fixed),
                &[Value::Float(2.0), Value::Float(3.0)],
                &mut next,
            )
            .unwrap()
            .unwrap(),
            fixed
        );
        assert_eq!(host.unknown_host_call_count(), 2);
    }

    #[test]
    fn p1_8_required_features_foreign_flag_counts() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc);
        let foreign_flag = Value::Ref(Some("foreign/FeatureFlag#1".into()));

        let before = host.unknown_host_call_count();
        assert!(matches!(
            host.entity_builder_required_features(&b, &[foreign_flag]),
            Some(Err(NativeError::UnknownHostCall(_)))
        ));
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    const FLAG_ARRAY: &str = "[Lnet/minecraft/world/flag/FeatureFlag;";

    fn feature_flag_array(host: &mut StdHost, flag: &str) -> Value {
        let flag = host
            .get_static(&method(
                FEATURE_FLAGS,
                flag,
                "Lnet/minecraft/world/flag/FeatureFlag;",
            ))
            .unwrap();
        let key = format!("{FLAG_ARRAY}#refused_setter");
        host.heap
            .arrays
            .insert(key.clone(), crate::runtime::array_data::ArrayData::from(vec![flag]));
        Value::Ref(Some(key))
    }

    fn entity_with_features(
        host: &mut StdHost,
        next: &mut usize,
        builder: &Value,
        id: &str,
    ) -> (Value, Option<Value>) {
        let entity = build_entity(host, next, builder, id);
        register(host, "minecraft:entity_type", id, &entity);
        let set = host.entity_type_feature_set(&entity);
        (entity, set)
    }

    /// `spawnEgg` copies the type's set. The default is every item's own, so nothing is left out;
    /// a flag of the type's, a type whose set is not known, one the host does not have and a
    /// getter a Mixin may change are counted.
    #[test]
    fn a_spawn_egg_takes_its_types_required_features() {
        use crate::runtime::item_fuel::tests as items;
        const KEY: &str = "required features";
        let hook = "@Inject(method = \"requiredFeatures\", at = @At(\"HEAD\"), cancellable = true) \
                    private void h(CallbackInfo ci) {}";
        for case in [
            "default",
            "flag",
            "tainted",
            "foreign",
            "hooked",
            "elsewhere",
        ] {
            let mut host = StdHost::new();
            let mut next = 0;
            let misc = mob_category(&mut host, &mut next, "MISC");
            let types = make_builder(&mut host, &mut next, misc);
            if case == "flag" {
                let args = [feature_flag_array(&mut host, "TRADE_REBALANCE")];
                let setter = builder_method("requiredFeatures", FLAG_ARRAY);
                host.invoke_instance(&setter, &types, &args).unwrap();
            }
            if case == "tainted" {
                let refused = builder_method("requiredFeatures", FLAG_ARRAY);
                host.forget_refused_entity_features(&refused, &types);
            }
            let (kind, _) = entity_with_features(&mut host, &mut next, &types, "demo:beast");
            if let Some(target) = match case {
                "hooked" => Some(ENTITY_TYPE),
                "elsewhere" => Some("net/minecraft/world/entity/Entity"),
                _ => None,
            } {
                let Some(mixins) = items::one_mixin("demo/Hook", target, hook, None) else {
                    return;
                };
                host.install_game_mixins(mixins);
            }
            let kind = match case {
                "foreign" => Value::Host(HostRef::new(HostKind::JarObject, "demo/Type#7")),
                _ => kind,
            };
            let egg = items::builder(&mut host, "beast_spawn_egg", 1);
            let class = "Lnet/minecraft/world/entity/EntityType;";
            items::set(&mut host, &egg, "spawnEgg", class, &[kind]);
            let item = items::item(&mut host, &egg, "net/minecraft/world/item/SpawnEggItem", 1);
            items::register(&mut host, "beast_spawn_egg", &item);
            let counted = host
                .unknown_host_calls()
                .iter()
                .any(|(call, _)| call.ends_with(KEY));
            assert_eq!(counted, !matches!(case, "default" | "elsewhere"), "{case}");
        }
    }

    /// `r` refused `refused` times, plus the one late selection each cleared launch counts.
    fn assert_refusals(host: &StdHost, r: &MethodRef, refused: usize, cleared: usize) {
        let mut counted = host.unknown_host_calls();
        counted.sort();
        assert_eq!(
            counted,
            [
                ("decaf/GameMixins#<late selection>()V".to_owned(), cleared),
                (format!("{}#{}{}", r.owner, r.name, r.descriptor), refused),
            ]
        );
    }

    /// The hook may replace the set, or throw and keep the old one. The mod can catch the
    /// refusal, or ignore the placeholder, and build. That product may not answer the old set.
    #[test]
    fn refused_required_features_leaves_no_stale_set_in_later_products() {
        let setter = builder_method("requiredFeatures", FLAG_ARRAY);
        let getter = method(
            ENTITY_TYPE,
            "requiredFeatures",
            "()Lnet/minecraft/world/flag/FeatureFlagSet;",
        );
        // `of` already counts under a FeatureFlags hook, so that one can only arrive later.
        for &owner in entity_companions(&setter) {
            for path in ["direct", "allocating", "verified"] {
                for (strict, set_before) in
                    [(true, false), (true, true), (false, false), (false, true)]
                {
                    let case = format!("{owner} {path} strict={strict} set={set_before}");
                    let mut host = StdHost::new();
                    if strict {
                        host = host.with_strict_unknown_host_calls();
                    }
                    let mut next = 0;
                    let misc = mob_category(&mut host, &mut next, "MISC");
                    let builder = make_builder(&mut host, &mut next, misc.clone());
                    let other = make_builder(&mut host, &mut next, misc);
                    let args = [feature_flag_array(&mut host, "TRADE_REBALANCE")];
                    if set_before {
                        assert_eq!(
                            host.invoke_instance(&setter, &builder, &args).unwrap(),
                            builder
                        );
                    }
                    let (earlier, kept) =
                        entity_with_features(&mut host, &mut next, &builder, "demo:earlier");
                    let kept = kept.unwrap();
                    assert_eq!(
                        kept == host_creative_tab::vanilla_feature_flag_set(),
                        !set_before
                    );
                    assert_eq!(host.unknown_host_call_count(), 0, "{case}");

                    select_hook(&mut host, owner);
                    let refused = match path {
                        "direct" => host.invoke_instance(&setter, &builder, &args),
                        "allocating" => host
                            .allocating_call(&setter, Some(&builder), &args, &mut next)
                            .unwrap(),
                        _ => host
                            .dispatch_verified_entity_builder_call(
                                &setter,
                                Some(&builder),
                                &args,
                                &mut next,
                            )
                            .unwrap(),
                    };
                    assert_eq!(refused.is_err(), strict, "{case} {refused:?}");
                    assert_eq!(host.unknown_host_call_count(), 1, "{case}");

                    let (later, set) =
                        entity_with_features(&mut host, &mut next, &builder, "demo:later");
                    assert_eq!(set, None, "{case}");
                    assert_eq!(
                        host.entity_type_uncertain_facets(&later),
                        host.entity_type_uncertain_facets(&earlier)
                            .map(|facets| facets | facet::FEATURES),
                        "{case}"
                    );
                    // Building, registering and every other getter stay exact.
                    assert_eq!(
                        host.invoke_instance(&method(ENTITY_TYPE, "getWidth", "()F"), &later, &[])
                            .unwrap(),
                        Value::Float(f64::from(0.6_f32))
                    );
                    assert_eq!(host.unknown_host_call_count(), 1, "{case}");
                    assert_eq!(
                        host.invoke_instance(&getter, &later, &[]).is_err(),
                        strict,
                        "{case}"
                    );
                    assert!(
                        host.allocating_call(&getter, Some(&later), &[], &mut next)
                            .is_some_and(|answer| answer.is_err() == strict),
                        "{case}"
                    );
                    assert_eq!(host.unknown_host_call_count(), 3, "{case}");

                    // Neither the earlier product nor another builder shares the doubt.
                    let (clean, set) =
                        entity_with_features(&mut host, &mut next, &other, "demo:clean");
                    let default = host_creative_tab::vanilla_feature_flag_set();
                    assert_eq!(set.as_ref(), Some(&default), "{case}");
                    for (entity, set) in [(&earlier, &kept), (&clean, &default)] {
                        assert_eq!(
                            &host.invoke_instance(&getter, entity, &[]).unwrap(),
                            set,
                            "{case}"
                        );
                    }
                    assert_eq!(host.unknown_host_call_count(), 3, "{case}");
                    assert_eq!(host.registrations().len(), 3, "{case}");
                }
            }
        }
    }

    #[test]
    fn only_an_exact_setter_restores_refused_required_features() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let builder = make_builder(&mut host, &mut next, misc);
        let setter = builder_method("requiredFeatures", FLAG_ARRAY);
        let args = [feature_flag_array(&mut host, "TRADE_REBALANCE")];
        let fabric = "net/fabricmc/fabric/mixin/object/builder/EntityTypeBuilderMixin";
        // The unverified owner gate and the audited membership gate both refuse the setter.
        // A clean selection afterwards does not say which set the earlier call stored.
        for (mixin, verified) in [(fabric, false), ("test/Hook", false), ("test/Hook", true)] {
            assert_eq!(
                host.invoke_instance(&setter, &builder, &args).unwrap(),
                builder
            );
            let exact = build_entity(&mut host, &mut next, &builder, "demo:exact");
            assert!(host.entity_type_feature_set(&exact).is_some(), "{mixin}");
            select_with_decision(
                &mut host,
                ENTITY_BUILDER,
                mixin,
                Some(format!("{mixin}\t1\t{ENTITY_BUILDER}")),
            );
            let refused = if verified {
                host.dispatch_verified_entity_builder_call(
                    &setter,
                    Some(&builder),
                    &args,
                    &mut next,
                )
                .unwrap()
            } else {
                host.invoke_instance(&setter, &builder, &args)
            };
            assert!(matches!(refused, Err(NativeError::UnknownHostCall(_))));
            host.clear_launch_mixin_decisions();
            host.install_game_mixins(crate::runtime::GameMixins::Absent);
            let stale = build_entity(&mut host, &mut next, &builder, "demo:stale");
            assert_eq!(host.entity_type_feature_set(&stale), None, "{mixin}");
        }
        assert_refusals(&host, &setter, 3, 3);

        // An array the host cannot read stays unanswered here, and its caller counts it.
        host.invoke_instance(&setter, &builder, &args).unwrap();
        let missing = [Value::Ref(Some(format!("{FLAG_ARRAY}#missing")))];
        assert!(
            host.dispatch_verified_entity_builder_call(
                &setter,
                Some(&builder),
                &missing,
                &mut next
            )
            .is_none()
        );
        let stale = build_entity(&mut host, &mut next, &builder, "demo:unreadable");
        assert_eq!(host.entity_type_feature_set(&stale), None);
        assert_refusals(&host, &setter, 3, 3);
    }

    #[test]
    fn exact_throws_and_foreign_receivers_keep_the_required_features() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let builder = make_builder(&mut host, &mut next, misc);
        let setter = builder_method("requiredFeatures", FLAG_ARRAY);
        let args = [feature_flag_array(&mut host, "TRADE_REBALANCE")];
        host.invoke_instance(&setter, &builder, &args).unwrap();
        let (_, set) = entity_with_features(&mut host, &mut next, &builder, "demo:set");
        assert!(set.is_some());

        // 26.3 throws in FeatureFlagRegistry.subset, before the setter's putfield.
        let null_flag = format!("{FLAG_ARRAY}#null_flag");
        host.heap.arrays.insert(
            null_flag.clone(),
            crate::runtime::array_data::ArrayData::from(vec![Value::Ref(None)]),
        );
        for arg in [Value::Ref(None), Value::Ref(Some(null_flag))] {
            assert!(matches!(
                host.invoke_instance(&setter, &builder, &[arg]),
                Err(NativeError::UncaughtException { ref class, .. })
                    if class == "java/lang/NullPointerException"
            ));
        }
        // The same key without the live handle's origin names no builder, and other calls
        // say nothing about features.
        let Value::Host(h) = &builder else { panic!() };
        let fake = Value::Host(HostRef::new(h.kind(), h.key()));
        host.forget_refused_entity_features(&setter, &fake);
        host.forget_refused_entity_features(&setter, &Value::Ref(None));
        host.forget_refused_entity_features(&builder_method("sized", "FF"), &builder);
        select_hook(&mut host, VEC3);
        assert!(matches!(
            host.invoke_instance(
                &builder_method("sized", "FF"),
                &builder,
                &[Value::Float(1.0), Value::Float(2.0)]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        host.clear_launch_mixin_decisions();
        host.install_game_mixins(crate::runtime::GameMixins::Absent);
        let (_, after) = entity_with_features(&mut host, &mut next, &builder, "demo:after");
        assert_eq!(after, set);
        assert_refusals(&host, &builder_method("sized", "FF"), 1, 1);
    }

    #[test]
    fn p1_9_exact_mc26_3_exception_messages_and_throw_order() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;

        // 1. EntityAttachment.valueOf invalid -> dotted class name in IAE.
        assert!(matches!(
            host.allocating_call(
                &method(
                    ENTITY_ATTACHMENT,
                    "valueOf",
                    "(Ljava/lang/String;)Lnet/minecraft/world/entity/EntityAttachment;",
                ),
                None,
                &[Value::Ref(Some("BOGUS".into()))],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/IllegalArgumentException"
                    && message.as_deref() == Some("No enum constant net.minecraft.world.entity.EntityAttachment.BOGUS")
        ));

        let misc = mob_category(&mut host, &mut next, "MISC");
        let b = make_builder(&mut host, &mut next, misc.clone());

        // 2. requiredFeatures((FeatureFlag[]) null) -> NPE with message None.
        assert!(matches!(
            host.allocating_call(
                &builder_method("requiredFeatures", "[Lnet/minecraft/world/flag/FeatureFlag;"),
                Some(&b),
                &[Value::Ref(None)],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException" && message.is_none()
        ));

        // 3. requiredFeatures([null]) -> NPE with LVT `f`.
        assert!(matches!(
            host.entity_builder_required_features(&b, &[Value::Ref(None)]),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Cannot read field \"universe\" because \"f\" is null")
        ));

        // 4. attach(null, ...) -> `Object.getClass()` because `key` is null.
        assert!(matches!(
            host.allocating_call(
                &builder_method("attach", "Lnet/minecraft/world/entity/EntityAttachment;FFF"),
                Some(&b),
                &[Value::Ref(None), Value::Float(0.0), Value::Float(1.0), Value::Float(0.0)],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Cannot invoke \"Object.getClass()\" because \"key\" is null")
        ));

        // 5. passengerAttachments((float[]) null) & ((Vec3[]) null) -> `<local2>`.
        for param in ["[F", "[Lnet/minecraft/world/phys/Vec3;"] {
            assert!(matches!(
                host.allocating_call(
                    &builder_method("passengerAttachments", param),
                    Some(&b),
                    &[Value::Ref(None)],
                    &mut next,
                ),
                Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                    if class == "java/lang/NullPointerException"
                        && message.as_deref() == Some("Cannot read the array length because \"<local2>\" is null")
            ));
        }

        // 6. build(null) throw order:
        //    - serialize == true + null Vec3 -> `name` is null FIRST!
        //    - serialize == false (noSave) + null Vec3 -> List.copyOf NPE(None) FIRST!
        //    - serialize == false (noSave) without null Vec3 -> `id` is null!
        let build_m = method(
            ENTITY_BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let b_ser = make_builder(&mut host, &mut next, misc.clone());
        let _ = host
            .allocating_call(
                &builder_method("vehicleAttachment", "Lnet/minecraft/world/phys/Vec3;"),
                Some(&b_ser),
                &[Value::Ref(None)],
                &mut next,
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            host.allocating_call(&build_m, Some(&b_ser), &[Value::Ref(None)], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"name\" is null")
        ));

        let b_nosave_vec = make_builder(&mut host, &mut next, misc.clone());
        let _ = host
            .allocating_call(
                &builder_method("noSave", ""),
                Some(&b_nosave_vec),
                &[],
                &mut next,
            )
            .unwrap()
            .unwrap();
        let _ = host
            .allocating_call(
                &builder_method("vehicleAttachment", "Lnet/minecraft/world/phys/Vec3;"),
                Some(&b_nosave_vec),
                &[Value::Ref(None)],
                &mut next,
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            host.allocating_call(&build_m, Some(&b_nosave_vec), &[Value::Ref(None)], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException" && message.is_none()
        ));

        let b_nosave_clean = make_builder(&mut host, &mut next, misc);
        let _ = host
            .allocating_call(
                &builder_method("noSave", ""),
                Some(&b_nosave_clean),
                &[],
                &mut next,
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            host.allocating_call(&build_m, Some(&b_nosave_clean), &[Value::Ref(None)], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"id\" is null")
        ));

        // 7. FabricBlockEntityTypeBuilder.create(f, null) & addBlocks((Block[]) null) -> `<local3>`;
        //    build() with null factory -> NPE(None).
        let factory = crate::runtime::callback_marker::test_token("f");
        let create = method(
            FABRIC_BE_BUILDER,
            "create",
            "(Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder$Factory;[Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;",
        );
        assert!(matches!(
            host.allocating_call(&create, None, &[factory.clone(), Value::Ref(None)], &mut next),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Cannot read the array length because \"<local3>\" is null")
        ));
        let empty_arr_key = format!("[Lnet/minecraft/world/level/block/Block;#{next}");
        next += 1;
        host.heap.arrays.insert(
            empty_arr_key.clone(),
            crate::runtime::array_data::ArrayData::from(Vec::new()),
        );
        let empty_arr = Value::Ref(Some(empty_arr_key));
        let be_b = host
            .allocating_call(&create, None, &[Value::Ref(None), empty_arr], &mut next)
            .unwrap()
            .unwrap();
        assert!(matches!(
            host.invoke_instance(
                &method(
                    FABRIC_BE_BUILDER,
                    "addBlocks",
                    "([Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder;",
                ),
                &be_b,
                &[Value::Ref(None)],
            ),
            Err(NativeError::UncaughtException { ref class, ref message, .. })
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Cannot read the array length because \"<local3>\" is null")
        ));
        assert!(matches!(
            host.allocating_call(
                &method(
                    FABRIC_BE_BUILDER,
                    "build",
                    "()Lnet/minecraft/world/level/block/entity/BlockEntityType;",
                ),
                Some(&be_b),
                &[],
                &mut next,
            ),
            Some(Err(NativeError::UncaughtException { ref class, ref message, .. }))
                if class == "java/lang/NullPointerException" && message.is_none()
        ));
    }

    #[test]
    fn p2_1_keyed_gc_collects_unreachable_builders_and_cycles() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;

        let misc = mob_category(&mut host, &mut next, "MISC");
        let _dead_eb = make_builder(&mut host, &mut next, misc);
        let _dead_dims = host
            .allocating_call(
                &method(
                    ENTITY_DIMENSIONS,
                    "scalable",
                    "(FF)Lnet/minecraft/world/entity/EntityDimensions;",
                ),
                None,
                &[Value::Float(1.0), Value::Float(1.0)],
                &mut next,
            )
            .unwrap()
            .unwrap();
        // Exercise both directions of a cycle through a product row. Use a collection
        // marker as a synthetic block reference to test tracing Value::Ref as well as Host.
        let mut cycle = || {
            let product = crate::runtime::jar_object::Numbers::new(&mut next)
                .handle(EXTENDED_BE_TYPE)
                .unwrap();
            let key = format!("java/util/HashSet#{next}");
            next += 1;
            host.mutable_collections
                .insert(key.clone(), vec![product.clone()]);
            assert!(host.register_jvm_block_entity_type(
                &product,
                true,
                vec![Value::Ref(Some(key.clone()))],
                None,
                false,
            ));
            (product, key)
        };
        let (_, set_key) = cycle();
        let (live_be, live_set_key) = cycle();
        assert_eq!(host.entity_builder.entity_builders.len(), 1);
        assert_eq!(host.entity_builder.dimensions.len(), 1);
        assert_eq!(host.entity_builder.block_entities.len(), 2);

        // Only the rooted cycle should survive the first collection.
        let live_key = match &live_be {
            Value::Host(h) => h.key().to_owned(),
            other => panic!("expected host handle, got {other:?}"),
        };
        let mut heap = crate::runtime::heap::JavaHeap::default();
        heap.next_object = 1 << 40;
        crate::runtime::heap::collect(&mut heap, &mut host, &[live_key]);
        assert_eq!(host.entity_builder.entity_builders.len(), 0);
        assert_eq!(host.entity_builder.dimensions.len(), 0);
        assert_eq!(host.entity_builder.block_entities.len(), 1);
        assert!(!host.mutable_collections.contains_key(&set_key));
        assert!(host.mutable_collections.contains_key(&live_set_key));
    }

    #[test]
    fn entity_factory_edges_follow_live_builders_and_products() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let misc = mob_category(&mut host, &mut next, "MISC");
        let of = builder_method(
            "of",
            "Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;",
        );
        // Collection markers let us observe tracing through the factory, including
        // a back edge to a product. Neither side of that cycle is itself a root.
        let mut make = || {
            let key = format!("java/util/HashSet#{next}");
            next += 1;
            host.mutable_collections.insert(key.clone(), Vec::new());
            let builder = host
                .allocating_call(
                    &of,
                    None,
                    &[Value::Ref(Some(key.clone())), misc.clone()],
                    &mut next,
                )
                .unwrap()
                .unwrap();
            (builder, key)
        };
        let (a, first) = make();
        let (b, second) = make();
        let mut heap = crate::runtime::heap::JavaHeap::default();
        heap.next_object = 1 << 40;
        let root = |value: &Value| jar_object::object_key(value).unwrap().to_owned();
        crate::runtime::heap::collect(&mut heap, &mut host, &[root(&a), root(&b)]);
        assert!(host.mutable_collections.contains_key(&first));
        assert!(host.mutable_collections.contains_key(&second));

        let product = build_entity(&mut host, &mut next, &a, "demo:first");
        let _discarded = build_entity(&mut host, &mut next, &a, "demo:discarded");
        let cycle = build_entity(&mut host, &mut next, &b, "demo:cycle");
        host.mutable_collections
            .get_mut(&second)
            .unwrap()
            .push(cycle);
        crate::runtime::heap::collect(&mut heap, &mut host, &[root(&product)]);
        assert!(host.entity_builder.entity_builders.is_empty());
        assert_eq!(host.entity_builder.built_entities.len(), 1);
        assert!(host.mutable_collections.contains_key(&first));
        assert!(!host.mutable_collections.contains_key(&second));

        // The unrooted cycle also lost its claim on the prefixed loot key.
        let fresh = host_ids::identifier_of_text("demo:entities/cycle");
        let replacement =
            host.bind_resource_key(default_entity_loot_table("demo:cycle"), None, &fresh);
        let (Value::Host(id), Value::Host(location)) =
            (fresh, host.key_location(&replacement).unwrap())
        else {
            panic!()
        };
        assert_eq!(location.origin(), id.origin());

        register(&mut host, "minecraft:entity_type", "demo:first", &product);
        crate::runtime::heap::collect(&mut heap, &mut host, &[]);
        assert!(host.mutable_collections.contains_key(&first));
    }

    #[test]
    fn p2_3_repeated_entity_builder_build_clones_and_keeps_category() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let monster = mob_category(&mut host, &mut next, "MONSTER");
        let b = make_builder(&mut host, &mut next, monster.clone());
        let _ = host
            .allocating_call(
                &builder_method("sized", "FF"),
                Some(&b),
                &[Value::Float(0.8), Value::Float(1.9)],
                &mut next,
            )
            .unwrap()
            .unwrap();

        let first = build_entity(&mut host, &mut next, &b, "demo:first");
        let _ = host
            .allocating_call(&builder_method("fireImmune", ""), Some(&b), &[], &mut next)
            .unwrap()
            .unwrap();
        let second = build_entity(&mut host, &mut next, &b, "demo:second");
        assert_ne!(first, second);
        register(&mut host, "minecraft:entity_type", "demo:first", &first);
        register(&mut host, "minecraft:entity_type", "demo:second", &second);

        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "fireImmune", "()Z"), &first, &[])
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "fireImmune", "()Z"), &second, &[])
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY_TYPE, "getWidth", "()F"), &second, &[])
                .unwrap(),
            Value::Float(f64::from(0.8_f32))
        );
        assert_eq!(
            host.invoke_instance(
                &method(
                    ENTITY_TYPE,
                    "getCategory",
                    "()Lnet/minecraft/world/entity/MobCategory;"
                ),
                &second,
                &[],
            )
            .unwrap(),
            monster
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }
}
