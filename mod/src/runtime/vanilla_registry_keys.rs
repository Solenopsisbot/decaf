//! Vanilla registry `ResourceKey` constants used by 26.3 mod bootstrap.
use crate::runtime::{Host, MethodRef, Value, vanilla_entity_types, vanilla_poi_types};
const ENCHANTMENTS: &str = "net/minecraft/world/item/enchantment/Enchantments";
const CREATIVE_MODE_TABS: &str = "net/minecraft/world/item/CreativeModeTabs";
const DAMAGE_TYPES: &str = "net/minecraft/world/damagesource/DamageTypes";
pub(crate) const EQUIPMENT_ASSETS: &str = "net/minecraft/world/item/equipment/EquipmentAssets";
const EQUIPMENT_ROOT: &str = "minecraft:equipment_asset";
const CONTEXT_INT_PROVIDERS: &str =
    "net/minecraft/world/level/storage/loot/providers/number/ints/ContextIntProviders";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";

/// All 14 vanilla 26.3 `CreativeModeTabs` `public static final ResourceKey` constants
/// (`server-26.3.jar` `net.minecraft.world.item.CreativeModeTabs.<clinit>`).
const CREATIVE_MODE_TAB_FIELDS: &[(&str, &str)] = &[
    ("BUILDING_BLOCKS", "minecraft:building_blocks"),
    ("COLORED_BLOCKS", "minecraft:colored_blocks"),
    ("NATURAL_BLOCKS", "minecraft:natural_blocks"),
    ("FUNCTIONAL_BLOCKS", "minecraft:functional_blocks"),
    ("REDSTONE_BLOCKS", "minecraft:redstone_blocks"),
    ("HOTBAR", "minecraft:hotbar"),
    ("SEARCH", "minecraft:search"),
    ("TOOLS_AND_UTILITIES", "minecraft:tools_and_utilities"),
    ("COMBAT", "minecraft:combat"),
    ("FOOD_AND_DRINKS", "minecraft:food_and_drinks"),
    ("INGREDIENTS", "minecraft:ingredients"),
    ("SPAWN_EGGS", "minecraft:spawn_eggs"),
    ("OP_BLOCKS", "minecraft:op_blocks"),
    ("INVENTORY", "minecraft:inventory"),
];

/// All 3 vanilla 26.3 `Level` `public static final ResourceKey<Level>` constants.
pub(crate) const LEVEL_DIMENSION_FIELDS: &[(&str, &str)] = &[
    ("OVERWORLD", "minecraft:overworld"),
    ("NETHER", "minecraft:the_nether"),
    ("END", "minecraft:the_end"),
];

/// Every `public static final ResourceKey` of 26.3's `Biomes` (67), `LevelStem` (3), `Noises`
/// (64), `WorldPresets` (7) and `ContextFloatProviders` (4): owner, field, registry id,
/// location. From the w1220-p1b offline capture (JDK 25.0.5 after `Bootstrap.bootStrap`, under
/// `unshare -rn`), which checked for every field: exactly `ResourceKey`, no aliasing within its
/// class, `ResourceKey.create(createRegistryKey(registry), location)` returns that very object
/// (interned), and `hashCode()` is the identity hash. `LevelStem.OVERWORLD/NETHER/END` are the
/// same objects as `Level`'s ([`LEVEL_DIMENSION_FIELDS`]): both registries are
/// `minecraft:dimension`.
///
/// The 26 `ContextIntProviders` rows were read from the 26.3 client jar's bytecode, not from that
/// capture: `<clinit>` passes one distinct literal per field to `createKey`, which is
/// `ResourceKey.create(Registries.CONTEXT_INT_PROVIDER, Identifier.withDefaultNamespace(name))`.
/// They name the keys only. What a provider evaluates to is data pack content, not known here.
///
/// The 13 `EquipmentAssets` rows were read the same way: one distinct literal per field, passed
/// to `createId` (`equipment_assets.rs`). Its `CARPETS` and `HARNESSES` maps hold 32 more keys
/// ([`is_equipment_asset`]).
const CAPTURED_KEYS: &str = crate::runtime::vendored_resource_keys_26_3_tsv::VENDORED_DATA;

type KeyRows =
    std::collections::HashMap<(&'static str, &'static str), (&'static str, &'static str)>;

/// [`CAPTURED_KEYS`] by `(owner, field)`: read on every worldgen key static a mod touches.
static CAPTURED_KEY_FIELDS: std::sync::LazyLock<KeyRows> = std::sync::LazyLock::new(|| {
    CAPTURED_KEYS
        .lines()
        .filter_map(|line| {
            let mut row = line.split('\t');
            Some(((row.next()?, row.next()?), (row.next()?, row.next()?)))
        })
        .collect()
});

fn captured_key(owner: &str, field: &str) -> Option<(&'static str, &'static str)> {
    CAPTURED_KEY_FIELDS.get(&(owner, field)).copied()
}

fn is_captured_key(registry: &str, location: &str) -> bool {
    static KEYS: std::sync::LazyLock<std::collections::HashSet<(&'static str, &'static str)>> =
        std::sync::LazyLock::new(|| CAPTURED_KEY_FIELDS.values().copied().collect());
    KEYS.contains(&(registry, location))
}

/// Whether `location` names a key 26.3's `EquipmentAssets.<clinit>` makes: a field's, or one of
/// `CARPETS` and `HARNESSES`, which call `createId` with each `DyeColor`'s serialized name and
/// `_carpet` or `_harness`. Read from the client jar's bytecode.
fn is_equipment_asset(location: &str) -> bool {
    is_captured_key(EQUIPMENT_ROOT, location)
        || location.strip_prefix("minecraft:").is_some_and(|name| {
            ["_carpet", "_harness"]
                .iter()
                .filter_map(|suffix| name.strip_suffix(suffix))
                .any(crate::runtime::color_collection::is_dye_name)
        })
}

/// The captured key `registry` / `location`'s own location text.
pub(crate) fn captured_key_location(registry: &str, location: &str) -> Option<&'static str> {
    CAPTURED_KEY_FIELDS
        .values()
        .find(|(of, id)| *of == registry && *id == location)
        .map(|(_, id)| *id)
}

fn captured(name: &str) -> Option<&'static str> {
    crate::runtime::vanilla_registry_captures::ENCHANTMENTS
        .lines()
        .find_map(|l| {
            let (n, rest) = l.split_once('|')?;
            (n == name).then_some(rest)
        })
}

/// Whether `(registry, location)` is a vanilla block/item registration or the exact value
/// of a static key in 26.3 (`Registries.*`, `Enchantments.*`, `CreativeModeTabs.*`,
/// `DamageTypes.*`, `PoiTypes.*`, `Level.OVERWORLD/NETHER/END`, and the captured `Biomes`, `LevelStem`, `Noises`,
/// `WorldPresets`, `ContextFloatProviders`, `ContextIntProviders` and `EquipmentAssets` keys) or,
/// on NeoForge only, `NeoForgeRegistries$Keys.*`.
///
/// Declaration only. Reachability also depends on the owner's initialization.
pub(crate) fn is_static_resource_key(registry: &str, location: &str, neoforge: bool) -> bool {
    match registry {
        "minecraft:root" => {
            location == EQUIPMENT_ROOT
                || crate::runtime::vanilla_registries::is_known_registry_key(location)
                || (neoforge && crate::runtime::neoforge_registries::is_known_key(location))
        }
        vanilla_poi_types::REGISTRY => vanilla_poi_types::FIELDS
            .iter()
            .any(|&(_, loc)| loc == location),
        "minecraft:block" | "minecraft:item" => {
            crate::runtime::host_registry_holder::vanilla_block_or_item(registry, location)
        }
        vanilla_entity_types::REGISTRY => {
            !neoforge && vanilla_entity_types::ENTITY_TYPES.contains(&location)
        }
        "minecraft:sound_event" => crate::runtime::sound_event::is_vanilla_sound(location),
        "minecraft:enchantment" => crate::runtime::vanilla_registry_captures::ENCHANTMENTS
            .lines()
            .any(|l| l.rsplit_once('|').is_some_and(|(_, loc)| loc == location)),
        "minecraft:creative_mode_tab" => CREATIVE_MODE_TAB_FIELDS
            .iter()
            .any(|(_, loc)| *loc == location),
        "minecraft:damage_type" => crate::runtime::vanilla_registry_captures::DAMAGE_TYPES
            .lines()
            .any(|l| l.split_once('|').is_some_and(|(_, loc)| loc == location)),
        "minecraft:dimension" => LEVEL_DIMENSION_FIELDS
            .iter()
            .any(|(_, loc)| *loc == location),
        EQUIPMENT_ROOT => is_equipment_asset(location),
        "minecraft:worldgen/biome"
        | "minecraft:worldgen/noise"
        | "minecraft:worldgen/world_preset"
        | "minecraft:context_float_provider"
        | "minecraft:context_int_provider" => is_captured_key(registry, location),
        _ => false,
    }
}

const BLOCK_ITEM_IDS: &str = "net/minecraft/references/BlockItemIds";
const BLOCK_IDS: &str = "net/minecraft/references/BlockIds";
const ITEM_IDS: &str = "net/minecraft/references/ItemIds";

/// A declaration only becomes a root at class initialization. Both 26.3
/// bootstrap_clinit_order traces include EquipmentAssets and Biomes, but
/// neither includes Noises, WorldPresets or Enchantments. The vanilla
/// factory-before-field probes verify that these latter keys are still free.
/// Keep the loader's existing NeoForge policy separate from the Fabric traces.
const DEFERRED_OWNERS: &[(&str, &str)] = &[
    ("minecraft:root", EQUIPMENT_ASSETS),
    (EQUIPMENT_ROOT, EQUIPMENT_ASSETS),
    ("minecraft:damage_type", DAMAGE_TYPES),
    (
        vanilla_entity_types::REGISTRY,
        vanilla_entity_types::KEY_OWNER,
    ),
    // Both bootstrap traces include all three classes. Before bootstrap
    // a lookup of a single class must reserve only its own keys.
    ("minecraft:block", BLOCK_ITEM_IDS),
    ("minecraft:item", BLOCK_ITEM_IDS),
    ("minecraft:block", BLOCK_IDS),
    ("minecraft:item", ITEM_IDS),
    (
        "minecraft:worldgen/biome",
        "net/minecraft/world/level/biome/Biomes",
    ),
    (
        "minecraft:worldgen/noise",
        "net/minecraft/world/level/levelgen/Noises",
    ),
    (
        "minecraft:worldgen/world_preset",
        "net/minecraft/world/level/levelgen/presets/WorldPresets",
    ),
    ("minecraft:enchantment", ENCHANTMENTS),
    // In both bootstrap traces. Its codecs are lazy, so no registry is read.
    ("minecraft:context_int_provider", CONTEXT_INT_PROVIDERS),
    // In both bootstrap traces.
    (vanilla_poi_types::REGISTRY, vanilla_poi_types::OWNER),
];

// Walking the three reference classes' fields and record components on
// 26.3 gives 144 BlockIds, 516 ItemIds and 1,142 BlockItemIds pairs.
// Of the pairs, 1,128 share a name. These are the 14 two-name calls to
// BlockItemId.create in BlockItemIds.<clinit>. ItemIds.WHEAT is independent.
const SPLIT_PAIRS: &[(&str, &str)] = &[
    ("minecraft:redstone_wire", "minecraft:redstone"),
    ("minecraft:tripwire", "minecraft:string"),
    ("minecraft:powder_snow", "minecraft:powder_snow_bucket"),
    ("minecraft:wheat", "minecraft:wheat_seeds"),
    ("minecraft:cocoa", "minecraft:cocoa_beans"),
    ("minecraft:carrots", "minecraft:carrot"),
    ("minecraft:potatoes", "minecraft:potato"),
    ("minecraft:torchflower_crop", "minecraft:torchflower_seeds"),
    ("minecraft:pitcher_crop", "minecraft:pitcher_pod"),
    ("minecraft:beetroots", "minecraft:beetroot_seeds"),
    ("minecraft:sweet_berry_bush", "minecraft:sweet_berries"),
    ("minecraft:cave_vines", "minecraft:glow_berries"),
    ("minecraft:pumpkin_stem", "minecraft:pumpkin_seeds"),
    ("minecraft:melon_stem", "minecraft:melon_seeds"),
];

fn paired_key(registry: &str, id: &str) -> bool {
    match registry {
        "minecraft:block" => {
            crate::runtime::vanilla_items::is_vanilla_item_id(id)
                || SPLIT_PAIRS.iter().any(|&(block, _)| block == id)
        }
        "minecraft:item" => {
            (id != "minecraft:wheat" && crate::runtime::vanilla_blocks::is_vanilla_id(id))
                || SPLIT_PAIRS.iter().any(|&(_, item)| item == id)
        }
        _ => false,
    }
}

fn deferred_owner(registry: &str, id: &str) -> Option<&'static str> {
    if registry == "minecraft:root" && id != EQUIPMENT_ROOT {
        return None;
    }
    DEFERRED_OWNERS.iter().find_map(|&(name, owner)| {
        (name == registry && (owner != BLOCK_ITEM_IDS || paired_key(registry, id))).then_some(owner)
    })
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum PendingKey {
    Resource(String, String),
    Tag(&'static crate::runtime::vanilla_values::TagDeclaration),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StaticKeys {
    pub(crate) pre_launch: bool,
    initialized: std::collections::BTreeSet<&'static str>,
    // Only names from the finite declaration table. Never hold a caller's
    // key or Identifier while the declaring class is still uninitialized.
    pending: std::collections::BTreeMap<&'static str, std::collections::BTreeSet<PendingKey>>,
    jvm_candidates: Vec<Value>,
    pub(crate) tags: crate::runtime::vanilla_values::StaticTags,
}

impl crate::runtime::StdHost {
    pub(crate) fn unverified_entity_key(&self, key: &Value) -> bool {
        crate::runtime::host_ids::resource_key_parts(key).is_some_and(|(registry, id)| {
            registry == vanilla_entity_types::REGISTRY
                && vanilla_entity_types::ENTITY_TYPES.contains(&id.as_str())
                && !self.entity_keys_exact()
        })
    }

    pub(crate) fn owns_static_key(&self, registry: &str, id: &str) -> bool {
        is_static_resource_key(registry, id, self.is_neoforge_game_classes())
            && self.pending_key_owner(registry, id).is_none()
            && (registry != vanilla_entity_types::REGISTRY || self.entity_keys_exact())
    }

    pub(crate) fn pending_key_owner(&self, registry: &str, id: &str) -> Option<&'static str> {
        if self.neoforge_game_classes == Some(true)
            || (self.resource_keys.mode == crate::runtime::host_ref::KeyInterning::Unverified
                && !self.static_keys.pre_launch)
        {
            return None;
        }
        let owner = deferred_owner(registry, id)?;
        (!self.key_owner_initialized(owner)).then_some(owner)
    }

    pub(crate) fn key_owner_initialized(&self, owner: &str) -> bool {
        self.static_keys.initialized.contains(owner)
            || (!self.static_keys.pre_launch
                && crate::runtime::bootstrap_mixins::initialized_before_mods(self.mixin_side(), owner))
    }

    /// A structural key before its owner runs does not identify either
    /// allocation. In particular, an unaudited JVM factory cannot bind them.
    pub(crate) fn unresolved_early_key(&self, key: &Value) -> bool {
        self.static_keys.pre_launch
            && matches!(key, Value::Host(h) if h.resource_key_fields().is_none())
            && crate::runtime::host_ids::resource_key_parts(key).is_some_and(|(registry, id)| {
                is_static_resource_key(&registry, &id, self.is_neoforge_game_classes())
                    && self.pending_key_owner(&registry, &id).is_some()
            })
    }

    pub(crate) fn note_pending_key(&mut self, owner: &'static str, registry: String, id: String) {
        self.static_keys
            .pending
            .entry(owner)
            .or_default()
            .insert(PendingKey::Resource(registry, id));
    }

    pub(crate) fn note_pending_tag(
        &mut self,
        decl: &'static crate::runtime::vanilla_values::TagDeclaration,
    ) {
        self.static_keys
            .pending
            .entry(&decl.owner)
            .or_default()
            .insert(PendingKey::Tag(decl));
    }

    /// Ordinary mod entrypoints run after bootstrap. Fabric preLaunch runs
    /// earlier and may itself initialize a class or intern one of its keys.
    pub fn set_resource_key_pre_launch(&mut self, early: bool) {
        if std::mem::replace(&mut self.static_keys.pre_launch, early) && !early {
            let owners: Vec<_> = self.static_keys.pending.keys().copied().collect();
            for owner in owners {
                if crate::runtime::bootstrap_mixins::initialized_before_mods(self.mixin_side(), owner) {
                    self.initialize_key_owner(owner);
                }
            }
        }
    }

    /// Whether the code that runs next runs before the game's `main` got to its bootstrap.
    pub(crate) fn before_bootstrap(&self) -> bool {
        self.static_keys.pre_launch
    }

    /// Called only after a successful, gated static read. All siblings are
    /// initialized together, including ones the mod has not yet read.
    pub(crate) fn observe_key_static(&mut self, key: &Value) {
        if let Some((registry, id)) = crate::runtime::host_ids::resource_key_parts(key)
            && let Some(owner) = self.pending_key_owner(&registry, &id)
        {
            self.initialize_key_owner(owner);
        }
    }

    /// The bridge verified a parent-owned release shim for an initializing
    /// Class.forName. There is no field read to gate, so require the selection
    /// to preserve the whole initializer before promoting any siblings.
    pub fn observe_key_class_initialization(&mut self, class: &str) -> bool {
        if self.resource_keys.mode != crate::runtime::host_ref::KeyInterning::Jvm
            || self.is_neoforge_game_classes()
            || !self.game_class_statics_exact(class)
        {
            return false;
        }
        // The real Blocks and Items initializers fail before bootstrap
        // (game_event registry). Empty shims cannot establish their success.
        if matches!(
            class,
            "net/minecraft/world/level/block/Blocks" | "net/minecraft/world/item/Items"
        ) {
            return !self.static_keys.pre_launch && self.key_owner_initialized(class);
        }
        if class == crate::runtime::entity_builder::ENTITY_TYPES {
            return self.vanilla_entities_ready() && self.entity_keys_exact();
        }
        if class == vanilla_entity_types::KEY_OWNER && !self.entity_keys_exact() {
            return false;
        }
        if class.starts_with("net/minecraft/tags/") {
            return self.observe_tag_class_initialization(class);
        }
        let Some(owner) = DEFERRED_OWNERS
            .iter()
            .find_map(|&(_, owner)| (owner == class).then_some(owner))
        else {
            return false;
        };
        self.initialize_key_owner(owner);
        true
    }

    pub(crate) fn initialize_key_owner(&mut self, owner: &'static str) {
        if owner == vanilla_entity_types::KEY_OWNER && !self.entity_keys_exact() {
            return;
        }
        self.static_keys.initialized.insert(owner);
        let Some(keys) = self.static_keys.pending.remove(owner) else {
            return;
        };
        for pending in keys {
            let (registry, id) = match pending {
                PendingKey::Resource(registry, id) => (registry, id),
                PendingKey::Tag(decl) => {
                    if self.tag_initialized(decl) {
                        if self.resource_keys.mode == crate::runtime::host_ref::KeyInterning::Jvm {
                            self.static_keys.jvm_candidates.push(decl.key());
                        } else {
                            self.static_tag(decl);
                        }
                    }
                    continue;
                }
            };
            let mut key = crate::runtime::host_ids::resource_key_named(&registry, &id);
            if self.resource_keys.mode == crate::runtime::host_ref::KeyInterning::Jvm {
                self.static_keys.jvm_candidates.push(key);
            } else if let Value::Host(handle) = &mut key {
                // Only a live generation can override the ordinary static
                // fields. In particular a dead block or item key must still
                // get the shared BlockItemIds location at bootstrap.
                self.resource_keys.restore_live_fields(handle);
                self.retain_static_key_fields(&key);
            }
        }
    }

    /// The JVM must check the Java weak reference before promoting a generation.
    pub fn take_static_key_candidates(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.static_keys.jvm_candidates)
    }

    /// Retain only an initialized declaration backed by a typed factory.
    pub fn retain_static_key_fields(&mut self, key: &Value) {
        if crate::runtime::host_ids::is_tag_key(key) {
            return self.retain_static_tag(key);
        }
        if let Value::Host(handle) = key
            && let Some(fields) = handle.resource_key_fields()
            && let Some((registry, id)) = crate::runtime::host_ids::resource_key_parts(key)
            && self.resource_keys.mode != crate::runtime::host_ref::KeyInterning::Unverified
            && self.owns_static_key(&registry, &id)
        {
            self.resource_keys
                .promoted
                .entry(handle.key().to_owned())
                .or_insert_with(|| fields.clone());
        }
    }
}

/// A captured `Biomes`/`LevelStem`/`Noises`/`WorldPresets`/`ContextFloatProviders`/
/// `ContextIntProviders`/`EquipmentAssets` field ([`CAPTURED_KEYS`]): the interned key. Read only through
/// `StdHost::captured_vanilla_static`, which first checks the launch's selected game Mixins
/// (`game_mixin_gate`).
pub(crate) fn captured_key_static(r: &MethodRef) -> Option<Value> {
    if r.descriptor != KEY {
        return None;
    }
    let (registry, location) = captured_key(&r.owner, &r.name)?;
    Some(crate::runtime::host_ids::resource_key_named(registry, location))
}

pub(crate) fn static_field(r: &MethodRef) -> Option<Value> {
    if r.descriptor != KEY {
        return None;
    }
    // 26.3 EquipmentAssets.<clinit> 0..8 calls createRegistryKey,
    // independently of Registries (this is a client asset key).
    if r.owner == EQUIPMENT_ASSETS && r.name == "ROOT_ID" {
        return Some(crate::runtime::host_ids::registry_key_of(EQUIPMENT_ROOT));
    }
    // 26.3 PoiTypes.<clinit> calls createKey once for each field. Only
    // the interned key is known independently of registry bootstrap.
    if r.owner == vanilla_poi_types::OWNER {
        let location = vanilla_poi_types::FIELDS
            .iter()
            .find_map(|&(name, loc)| (name == r.name).then_some(loc))?;
        return Some(crate::runtime::host_ids::resource_key_named(
            vanilla_poi_types::REGISTRY,
            location,
        ));
    }
    if r.owner == DAMAGE_TYPES {
        let location = crate::runtime::vanilla_registry_captures::DAMAGE_TYPES
            .lines()
            .find_map(|l| {
                let (name, location) = l.split_once('|')?;
                (name == r.name).then_some(location)
            })?;
        return Some(crate::runtime::host_ids::resource_key_named(
            "minecraft:damage_type",
            location,
        ));
    }
    if r.owner == CREATIVE_MODE_TABS {
        let location = CREATIVE_MODE_TAB_FIELDS
            .iter()
            .find_map(|&(name, loc)| (name == r.name).then_some(loc))?;
        return Some(crate::runtime::host_ids::resource_key_named(
            "minecraft:creative_mode_tab",
            location,
        ));
    }
    if r.owner != ENCHANTMENTS {
        return None;
    }
    let rest = captured(&r.name)?;
    let (_registry, location) = rest.split_once('|')?;
    Some(crate::runtime::host_ids::resource_key_named(
        "minecraft:enchantment",
        location,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflective_initialization_requires_a_verified_session_and_settled_selection() {
        let owner = "net/minecraft/world/level/levelgen/Noises";
        let registry = "minecraft:worldgen/noise";
        let id = "minecraft:temperature";
        let mut host = crate::runtime::StdHost::new();
        host.use_jvm_resource_keys(false);
        assert!(!host.observe_key_class_initialization(owner));
        host.use_jvm_resource_keys(true);
        host.note_pending_key(owner, registry.into(), id.into());
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!host.observe_key_class_initialization(owner));
        assert_eq!(host.pending_key_owner(registry, id), Some(owner));
        assert!(host.take_static_key_candidates().is_empty());

        host.install_game_mixins(crate::runtime::GameMixins::Absent);
        assert!(host.observe_key_class_initialization(owner));
        assert_eq!(host.pending_key_owner(registry, id), None);
        assert_eq!(
            host.take_static_key_candidates(),
            [crate::runtime::host_ids::resource_key_named(registry, id)]
        );
        assert!(host.observe_key_class_initialization(owner));
        assert!(host.take_static_key_candidates().is_empty());
    }

    #[test]
    fn pre_launch_reference_classes_own_only_their_declarations() {
        let mut host = crate::runtime::StdHost::new().with_neoforge_game_classes(false);
        host.use_jvm_resource_keys(true);
        host.set_resource_key_pre_launch(true);
        for class in [
            "net/minecraft/world/level/block/Blocks",
            "net/minecraft/world/item/Items",
        ] {
            assert!(!host.observe_key_class_initialization(class));
        }
        for (registry, id, owner) in [
            ("minecraft:item", "minecraft:stick", ITEM_IDS),
            ("minecraft:block", "minecraft:water", BLOCK_IDS),
            ("minecraft:block", "minecraft:stone", BLOCK_ITEM_IDS),
            ("minecraft:item", "minecraft:stone", BLOCK_ITEM_IDS),
            ("minecraft:block", "minecraft:wheat", BLOCK_ITEM_IDS),
            ("minecraft:item", "minecraft:wheat_seeds", BLOCK_ITEM_IDS),
            ("minecraft:item", "minecraft:wheat", ITEM_IDS),
        ] {
            assert_eq!(host.pending_key_owner(registry, id), Some(owner));
            host.note_pending_key(owner, registry.into(), id.into());
        }
        for (owner, count) in [(BLOCK_ITEM_IDS, 4), (ITEM_IDS, 2), (BLOCK_IDS, 1)] {
            assert!(host.observe_key_class_initialization(owner));
            assert_eq!(host.take_static_key_candidates().len(), count);
        }
    }

    #[test]
    fn an_early_poi_key_waits_for_its_declaration() {
        use crate::runtime::Host;
        let mut host = crate::runtime::StdHost::new().with_neoforge_game_classes(false);
        host.set_resource_key_pre_launch(true);
        let (registry, owner) = (vanilla_poi_types::REGISTRY, vanilla_poi_types::OWNER);
        for (_, id) in vanilla_poi_types::FIELDS {
            assert_eq!(host.pending_key_owner(registry, id), Some(owner), "{id}");
            assert!(!host.owns_static_key(registry, id), "{id}");
        }
        // One read runs the whole initializer.
        let read = MethodRef {
            owner: owner.into(),
            name: "LIGHTNING_ROD".into(),
            descriptor: KEY.into(),
        };
        assert!(host.get_static(&read).is_ok());
        for (_, id) in vanilla_poi_types::FIELDS {
            assert!(host.owns_static_key(registry, id), "{id}");
        }
        assert!(!host.owns_static_key(registry, "minecraft:nitwit"));
    }

    #[test]
    fn reflective_tag_aliases_require_selection_before_shared_promotion() {
        let mut host = crate::runtime::StdHost::new().with_neoforge_game_classes(false);
        host.use_jvm_resource_keys(true);
        host.set_resource_key_pre_launch(true);
        let wool = crate::runtime::vanilla_values::tag_declaration(
            "minecraft:root",
            "minecraft:block",
            "minecraft:wool",
        )
        .unwrap();
        host.note_pending_tag(wool);
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!host.observe_key_class_initialization("net/minecraft/tags/BlockTags"));
        assert!(!host.key_owner_initialized(&wool.owner));
        assert!(host.take_static_key_candidates().is_empty());
        host.install_game_mixins(crate::runtime::GameMixins::Absent);
        assert!(host.observe_key_class_initialization("net/minecraft/tags/ItemTags"));
        assert_eq!(host.take_static_key_candidates(), [wool.key()]);
        assert!(!host.key_owner_initialized("net/minecraft/tags/BlockTags"));
        assert!(host.observe_key_class_initialization("net/minecraft/tags/BlockTags"));
        assert!(host.take_static_key_candidates().is_empty());
    }

    #[test]
    fn equipment_asset_root_is_an_interned_registry_key() {
        let mut r = MethodRef {
            owner: EQUIPMENT_ASSETS.into(),
            name: "ROOT_ID".into(),
            descriptor: KEY.into(),
        };
        let root = static_field(&r).unwrap();
        let created =
            crate::runtime::host_ids::resource_key_named("minecraft:root", "minecraft:equipment_asset");
        assert_eq!(root, created);
        assert!(is_static_resource_key(
            "minecraft:root",
            "minecraft:equipment_asset",
            false
        ));
        r.name = "ROOT".into();
        assert_eq!(static_field(&r), None);
        r.name = "ROOT_ID".into();
        r.descriptor = "Ljava/lang/Object;".into();
        assert_eq!(static_field(&r), None);
    }

    #[test]
    fn armorer_poi_key_preserves_identity_without_claiming_a_holder() {
        use crate::runtime::{Host, StdHost};
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut field = MethodRef {
            owner: vanilla_poi_types::OWNER.into(),
            name: "ARMORER".into(),
            descriptor: KEY.into(),
        };
        let key = host.get_static(&field).ok();
        let created = crate::runtime::host_ids::resource_key_named(
            "minecraft:point_of_interest_type",
            "minecraft:armorer",
        );
        assert_eq!(key.as_ref(), Some(&created));
        let key = key.unwrap();
        assert!(is_static_resource_key(
            vanilla_poi_types::REGISTRY,
            "minecraft:armorer",
            false
        ));
        let lookup = MethodRef {
            owner: "net/minecraft/core/MappedRegistry".into(),
            name: "get".into(),
            descriptor: "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;".into(),
        };
        let registry = crate::runtime::host_registry::registry(vanilla_poi_types::REGISTRY);
        assert!(host.invoke_instance(&lookup, &registry, &[key]).is_err());
        assert_eq!(host.unknown_host_call_count(), 1);
        field.descriptor = "Ljava/lang/Object;".into();
        assert_eq!(static_field(&field), None);
    }

    #[test]
    fn canonical_enchantment_key_is_interned() {
        let r = MethodRef {
            owner: ENCHANTMENTS.into(),
            name: "KNOCKBACK".into(),
            descriptor: KEY.into(),
        };
        let field = static_field(&r).unwrap();
        let created =
            crate::runtime::host_ids::resource_key_named("minecraft:enchantment", "minecraft:knockback");
        assert_eq!(field, created);
        match (field, created) {
            (Value::Host(a), Value::Host(b)) => assert_eq!(a.same_object(&b), Some(true)),
            _ => panic!("expected canonical host keys"),
        }
    }
}
#[cfg(test)]
mod captured_walk_tests {
    use super::*;
    #[test]
    fn all_captured_rows_are_correct_and_interned() {
        let mut correct = 0;
        let mut counted = 0;
        let mut wrong = 0;
        for line in crate::runtime::vanilla_registry_captures::ENCHANTMENTS.lines() {
            let mut p = line.split('|');
            let name = p.next().unwrap();
            let registry = p.next().unwrap();
            let location = p.next().unwrap();
            let r = MethodRef {
                owner: ENCHANTMENTS.into(),
                name: name.into(),
                descriptor: KEY.into(),
            };
            match static_field(&r) {
                Some(Value::Host(_)) => {
                    correct += 1;
                    let constructed = crate::runtime::host_ids::resource_key_named(registry, location);
                    assert_eq!(static_field(&r), Some(constructed));
                }
                None => counted += 1,
                _ => wrong += 1,
            }
        }
        assert_eq!((correct, counted, wrong), (43, 0, 0));
    }
}

#[cfg(test)]
mod method_semantics_tests {
    #[test]
    fn canonical_key_exposes_registry_and_identifier_parts() {
        let key =
            crate::runtime::host_ids::resource_key_named("minecraft:enchantment", "minecraft:knockback");
        assert_eq!(
            crate::runtime::host_ids::resource_key_parts(&key),
            Some(("minecraft:enchantment".into(), "minecraft:knockback".into()))
        );
    }
}

#[cfg(test)]
mod captured_key_tests {
    use super::*;

    /// w1220-p1b: the captured worldgen keys are the interned `ResourceKey`s, pinned.
    #[test]
    fn captured_worldgen_keys_are_the_interned_keys() {
        assert_eq!(CAPTURED_KEYS.lines().count(), 184);
        let read = |owner: &str, field: &str| {
            captured_key_static(&MethodRef {
                owner: owner.into(),
                name: field.into(),
                descriptor: KEY.into(),
            })
        };
        assert_eq!(
            read("net/minecraft/world/level/biome/Biomes", "PLAINS"),
            Some(crate::runtime::host_ids::resource_key_named(
                "minecraft:worldgen/biome",
                "minecraft:plains"
            ))
        );
        assert!(is_static_resource_key(
            "minecraft:worldgen/biome",
            "minecraft:plains",
            false
        ));
        assert!(!is_static_resource_key(
            "minecraft:worldgen/biome",
            "minecraft:no_such_biome",
            false
        ));
        assert!(read("net/minecraft/world/level/biome/Biomes", "NO_SUCH_FIELD").is_none());
        // `LevelStem.OVERWORLD` is `Level.OVERWORLD`'s object: one key, `minecraft:dimension`.
        assert_eq!(
            read("net/minecraft/world/level/dimension/LevelStem", "OVERWORLD"),
            Some(crate::runtime::host_ids::resource_key_named(
                "minecraft:dimension",
                "minecraft:overworld"
            ))
        );
        assert!(
            static_field(&MethodRef {
                owner: "net/minecraft/world/level/biome/Biomes".into(),
                name: "PLAINS".into(),
                descriptor: KEY.into(),
            })
            .is_none()
        );
    }

    /// Every `ContextIntProviders` key is the interned key its `createKey` literal names. A
    /// field of another name or type, and a mod's id in the registry, stay unanswered.
    #[test]
    fn context_int_provider_keys_are_the_interned_keys() {
        let registry = "minecraft:context_int_provider";
        let field = |name: &str, descriptor: &str| MethodRef {
            owner: CONTEXT_INT_PROVIDERS.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let rows: Vec<_> = CAPTURED_KEYS
            .lines()
            .map(|line| line.split('\t').collect::<Vec<_>>())
            .filter(|row| row[0] == CONTEXT_INT_PROVIDERS)
            .collect();
        assert_eq!(rows.len(), 26);
        let mut host = crate::runtime::StdHost::new().with_strict_unknown_host_calls();
        for row in &rows {
            assert_eq!(row[2], registry);
            let key = host.get_static(&field(row[1], KEY)).unwrap();
            assert_eq!(key, crate::runtime::host_ids::resource_key_named(registry, row[3]));
            assert!(is_static_resource_key(registry, row[3], false));
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        assert_eq!(
            captured_key(CONTEXT_INT_PROVIDERS, "COOKING_TIME_WOOD_BLOCKS"),
            Some((registry, "minecraft:cooking/time_wood_blocks"))
        );
        assert!(
            captured_key_static(&field("COOKING_TIME_WOOD_BLOCKS", "Ljava/lang/Object;")).is_none()
        );
        assert!(captured_key_static(&field("COOKING_TIME_NO_SUCH", KEY)).is_none());
        assert!(captured_key_static(&field("CODEC", "Lcom/mojang/serialization/Codec;")).is_none());
        assert!(!is_static_resource_key(registry, "demo:fuel", false));
    }

    /// Before bootstrap the class has not run, so its keys are not yet its own.
    #[test]
    fn context_int_provider_keys_wait_for_their_owner_before_bootstrap() {
        let (registry, id) = (
            "minecraft:context_int_provider",
            "minecraft:cooking/time_wood_blocks",
        );
        let mut host = crate::runtime::StdHost::new().with_neoforge_game_classes(false);
        host.use_jvm_resource_keys(true);
        assert_eq!(host.pending_key_owner(registry, id), None);
        assert!(host.owns_static_key(registry, id));
        host.set_resource_key_pre_launch(true);
        assert_eq!(
            host.pending_key_owner(registry, id),
            Some(CONTEXT_INT_PROVIDERS)
        );
        assert!(!host.owns_static_key(registry, id));
        host.set_resource_key_pre_launch(false);
        assert!(host.owns_static_key(registry, id));
    }
}
