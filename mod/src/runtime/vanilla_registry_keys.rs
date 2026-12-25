//! Vanilla registry `ResourceKey` constants used by 26.3 mod bootstrap.
use crate::runtime::{MethodRef, Value};
const ENCHANTMENTS: &str = "net/minecraft/world/item/enchantment/Enchantments";
const CREATIVE_MODE_TABS: &str = "net/minecraft/world/item/CreativeModeTabs";
const DAMAGE_TYPES: &str = "net/minecraft/world/damagesource/DamageTypes";
const EQUIPMENT_ASSETS: &str = "net/minecraft/world/item/equipment/EquipmentAssets";
const EQUIPMENT_ROOT: &str = "minecraft:equipment_asset";
const POI_TYPES: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
const POI_REGISTRY: &str = "minecraft:point_of_interest_type";
const ARMORER: &str = "minecraft:armorer";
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

fn captured(name: &str) -> Option<&'static str> {
    crate::runtime::vanilla_registry_captures::ENCHANTMENTS
        .lines()
        .find_map(|l| {
            let (n, rest) = l.split_once('|')?;
            (n == name).then_some(rest)
        })
}

/// Whether `(registry, location)` is the exact value of a `public static final ResourceKey`
/// field in vanilla 26.3 (`Registries.*`, `Enchantments.*`, `CreativeModeTabs.*`,
/// `DamageTypes.*`, `Level.OVERWORLD/NETHER/END`, and the captured `Biomes`, `LevelStem`, `Noises`,
/// `WorldPresets` and `ContextFloatProviders` keys) or, on NeoForge only, `NeoForgeRegistries$Keys.*`.
///
/// Built directly from the authoritative 26.3 static-field tables (never heuristics),
/// so a dynamic `ResourceKey.create` matching any static field interns to the same
/// pinned object, while every other `ResourceKey` remains weak as in real `ResourceKey.VALUES`.
pub(crate) fn is_static_resource_key(registry: &str, location: &str, neoforge: bool) -> bool {
    match registry {
        "minecraft:root" => {
            location == EQUIPMENT_ROOT
                || crate::runtime::vanilla_registries::is_known_registry_key(location)
                || (neoforge && crate::runtime::neoforge_registries::is_known_key(location))
        }
        POI_REGISTRY => location == ARMORER,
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
        "minecraft:worldgen/biome"
        | "minecraft:worldgen/noise"
        | "minecraft:worldgen/world_preset"
        | "minecraft:context_float_provider" => is_captured_key(registry, location),
        _ => false,
    }
}

/// A captured `Biomes`/`LevelStem`/`Noises`/`WorldPresets`/`ContextFloatProviders` field
/// ([`CAPTURED_KEYS`]): the interned key. Read only through `StdHost::captured_vanilla_static`,
/// which first checks the launch's selected game Mixins (`game_mixin_gate`).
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
    // 26.3 PoiTypes.<clinit> 0..6 calls createKey("armorer"). Only
    // the interned key is known independently of registry bootstrap.
    if r.owner == POI_TYPES && r.name == "ARMORER" {
        return Some(crate::runtime::host_ids::resource_key_named(POI_REGISTRY, ARMORER));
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
            owner: POI_TYPES.into(),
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
        assert!(is_static_resource_key(POI_REGISTRY, ARMORER, false));
        let lookup = MethodRef {
            owner: "net/minecraft/core/MappedRegistry".into(),
            name: "get".into(),
            descriptor: "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;".into(),
        };
        let registry = crate::runtime::host_registry::registry(POI_REGISTRY);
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
        assert_eq!(CAPTURED_KEYS.lines().count(), 145);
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
}
