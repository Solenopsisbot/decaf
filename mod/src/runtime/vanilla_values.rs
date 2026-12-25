//! Pure vanilla 26.3 value families used during mod bootstrap.

use crate::runtime::{
    MethodRef, NativeError, StdHost, Value, host_ids,
    host_ref::{ClassHierarchy, HostKind, HostRef, Methods},
};

pub(crate) const MOB_EFFECT_CATEGORY: &str = "net/minecraft/world/effect/MobEffectCategory";
pub(crate) const RANGED_ATTRIBUTE: &str =
    "net/minecraft/world/entity/ai/attributes/RangedAttribute";
const ATTRIBUTE: &str = "net/minecraft/world/entity/ai/attributes/Attribute";
const ENTITY_TYPE_TAGS: &str = "net/minecraft/tags/EntityTypeTags";
const TAG_KEY: &str = "net/minecraft/tags/TagKey";
const CHAT_FORMATTING: &str = "net/minecraft/ChatFormatting";
const ENTITY_TYPE_TAG_NAMES: &[&str] = &[
    "SKELETONS",
    "ZOMBIES",
    "RAIDERS",
    "UNDEAD",
    "BURN_IN_DAYLIGHT",
    "BEEHIVE_INHABITORS",
    "ARROWS",
    "IMPACT_PROJECTILES",
    "POWDER_SNOW_WALKABLE_MOBS",
    "AXOLOTL_ALWAYS_HOSTILES",
    "AXOLOTL_HUNT_TARGETS",
    "FREEZE_IMMUNE_ENTITY_TYPES",
    "FREEZE_HURTS_EXTRA_TYPES",
    "CAN_BREATHE_UNDER_WATER",
    "FROG_FOOD",
    "FALL_DAMAGE_IMMUNE",
    "DISMOUNTS_UNDERWATER",
    "NON_CONTROLLING_RIDER",
    "DEFLECTS_PROJECTILES",
    "CAN_TURN_IN_BOATS",
    "ILLAGER",
    "AQUATIC",
    "ARTHROPOD",
    "IGNORES_POISON_AND_REGEN",
    "INVERTED_HEALING_AND_HARM",
    "WITHER_FRIENDS",
    "ILLAGER_FRIENDS",
    "NOT_SCARY_FOR_PUFFERFISH",
    "SENSITIVE_TO_IMPALING",
    "SENSITIVE_TO_BANE_OF_ARTHROPODS",
    "SENSITIVE_TO_SMITE",
    "NO_ANGER_FROM_WIND_CHARGE",
    "IMMUNE_TO_OOZING",
    "IMMUNE_TO_INFESTED",
    "REDIRECTABLE_PROJECTILE",
    "BOAT",
    "CAN_EQUIP_SADDLE",
    "CAN_EQUIP_HARNESS",
    "CAN_WEAR_HORSE_ARMOR",
    "CAN_WEAR_NAUTILUS_ARMOR",
    "FOLLOWABLE_FRIENDLY_MOBS",
    "CANNOT_BE_PUSHED_ONTO_BOATS",
    "ACCEPTS_IRON_GOLEM_GIFT",
    "CANDIDATE_FOR_IRON_GOLEM_GIFT",
    "NAUTILUS_HOSTILES",
    "CAN_FLOAT_WHILE_RIDDEN",
    "CANNOT_BE_AGE_LOCKED",
    "NOT_AFFECTED_BY_GEYSERS",
    "CANNOT_BE_DISMOUNTED_BY_ITEM_USAGE",
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RangedAttributeState {
    pub description_id: Option<String>,
    pub default_value: f64,
    pub min_value: f64,
    pub max_value: f64,
    pub syncable: bool,
}

fn enum_name(handle: &HostRef) -> &str {
    handle.key()
}

fn enum_ordinal(name: &str) -> Option<i32> {
    Some(match name {
        "BENEFICIAL" => 0,
        "HARMFUL" => 1,
        "NEUTRAL" => 2,
        _ => return None,
    })
}

fn enum_format(name: &str) -> Option<&'static str> {
    Some(match name {
        "BENEFICIAL" | "NEUTRAL" => "BLUE",
        "HARMFUL" => "RED",
        _ => return None,
    })
}

pub(crate) fn mob_effect_category(name: &str) -> Option<Value> {
    enum_ordinal(name).map(|_| Value::Host(HostRef::new(HostKind::MobEffectCategory, name)))
}

const MOB_EFFECT_CATEGORIES: &[&str] = &["BENEFICIAL", "HARMFUL", "NEUTRAL"];

pub(crate) fn enum_constant_names(owner: &str) -> Option<&'static [&'static str]> {
    (owner == MOB_EFFECT_CATEGORY).then_some(MOB_EFFECT_CATEGORIES)
}

pub(crate) fn mob_effect_category_values() -> Vec<Value> {
    MOB_EFFECT_CATEGORIES
        .iter()
        .copied()
        .map(|name| mob_effect_category(name).unwrap())
        .collect()
}

fn enum_instance_of(_: &HostRef, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if matches!(
        wanted,
        MOB_EFFECT_CATEGORY | "java/lang/Enum" | "java/lang/Object" | "java/lang/Comparable"
    ) {
        return Some(true);
    }
    if matches!(wanted, CHAT_FORMATTING | TAG_KEY | ATTRIBUTE) {
        return Some(false);
    }
    hierarchy.is_instance(MOB_EFFECT_CATEGORY, wanted)
}

fn enum_compare(handle: &HostRef, other: &Value) -> Result<Option<i32>, NativeError> {
    let Some(other) = (match other {
        Value::Host(other) if other.kind() == HostKind::MobEffectCategory => Some(other),
        Value::Ref(None) => {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        _ => None,
    }) else {
        return Ok(None);
    };
    Ok(Some(
        enum_ordinal(enum_name(handle)).unwrap() - enum_ordinal(enum_name(other)).unwrap(),
    ))
}

pub(crate) const MOB_EFFECT_CATEGORY_METHODS: Methods = Methods {
    to_string: |handle, _| Ok(Some(enum_name(handle).to_owned())),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(Some(
            matches!(other, Value::Host(other) if other.kind() == HostKind::MobEffectCategory && handle == other),
        ))
    },
    instance_of: enum_instance_of,
    crosses_jars: |_, _| true,
    compare_to: Some(|handle, other, _| enum_compare(handle, other)),
};

fn ranged_instance_of(_: &HostRef, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if matches!(wanted, RANGED_ATTRIBUTE | ATTRIBUTE | "java/lang/Object") {
        return Some(true);
    }
    if wanted == MOB_EFFECT_CATEGORY {
        return Some(false);
    }
    hierarchy.is_instance(RANGED_ATTRIBUTE, wanted)
}

pub(crate) const RANGED_ATTRIBUTE_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other.kind() == HostKind::RangedAttribute => {
                handle.same_object(other)
            }
            _ => Some(false),
        })
    },
    instance_of: ranged_instance_of,
    crosses_jars: |_, _| false,
    compare_to: None,
};

/// Every 26.3 `BlockItemTags` field: name, block tag id, item tag id. Captured offline (w1220-p1,
/// JDK 25.0.5 after `Bootstrap.bootStrap`, `unshare -rn`): each record is exactly
/// `BlockItemTagId.create(...)`, whose two keys are `TagKey.create` results, so both are the
/// interned keys every equal `TagKey.create` returns.
const BLOCK_ITEM_TAGS: &str = crate::runtime::vendored_block_item_tags_26_3_tsv::VENDORED_DATA;

/// The captured `(field name, block tag id, item tag id)` row of `BlockItemTags.<name>`.
fn block_item_tag_ids(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    BLOCK_ITEM_TAGS.lines().find_map(|line| {
        let mut row = line.split('\t');
        let field = row.next().filter(|&field| field == name)?;
        Some((field, row.next()?, row.next()?))
    })
}

impl StdHost {
    /// The 26.3 static record `BlockItemTags.<name>`: the field's own name and its two interned
    /// `TagKey`s in record component order (`block`, `item`), or `None` for any other name.
    pub fn block_item_tag(name: &str) -> Option<(&'static str, Value, Value)> {
        let (field, block, item) = block_item_tag_ids(name)?;
        let key = |registry: &str, id: &str| {
            host_ids::tag_key(
                &host_ids::registry_key_of(registry),
                &host_ids::identifier_of_text(id),
                Some(id.to_owned()),
            )
        };
        Some((
            field,
            key("minecraft:block", block),
            key("minecraft:item", item),
        ))
    }
}

/// Every `public static final TagKey` of the 20 26.3 `net.minecraft.tags.*Tags` classes
/// (857 rows: simple class name, field, registry id, tag location), from the w1220-p1b offline
/// capture (JDK 25.0.5 after `Bootstrap.bootStrap`, under `unshare -rn`). The capture checked for
/// every field: exactly `TagKey`, no field aliases another, `TagKey.create(registry, location)`
/// returns that very object (interned), the registry key is the `Registries` field's own object
/// in `minecraft:root`, and `hashCode() == 31 * identityHashCode(registry) + location.hashCode()`.
const TAG_KEYS: &str = crate::runtime::vendored_tag_keys_26_3_tsv::VENDORED_DATA;

type TagRows =
    std::collections::HashMap<(&'static str, &'static str), (&'static str, &'static str)>;

/// [`TAG_KEYS`] by `(class, field)`: read on every tag static a mod touches.
static TAG_FIELDS: std::sync::LazyLock<TagRows> = std::sync::LazyLock::new(|| {
    TAG_KEYS
        .lines()
        .filter_map(|line| {
            let mut row = line.split('\t');
            Some(((row.next()?, row.next()?), (row.next()?, row.next()?)))
        })
        .collect()
});

/// The registry id and tag location of `net.minecraft.tags.<class>.<field>`, from [`TAG_KEYS`].
fn captured_tag(owner: &str, field: &str) -> Option<(&'static str, &'static str)> {
    let class = owner.strip_prefix("net/minecraft/tags/")?;
    TAG_FIELDS.get(&(class, field)).copied()
}

/// Whether `(registry, location)` is one of the captured static tag fields: asked for every
/// `TagKey` a mod makes.
fn is_captured_tag(registry: &str, location: &str) -> bool {
    static KEYS: std::sync::LazyLock<std::collections::HashSet<(&'static str, &'static str)>> =
        std::sync::LazyLock::new(|| TAG_FIELDS.values().copied().collect());
    KEYS.contains(&(registry, location))
}

impl StdHost {
    /// For `TagKey#hashCode`: a named tag's registry key (`Registries.<X>`, the `minecraft:root` key
    /// of its registry) and its location's `Identifier.hashCode()`, or `None` for an unnamed tag.
    ///
    /// 26.3 `TagKey` is a record whose `hashCode` is the `ObjectMethods` bootstrap over
    /// `(registry, location)`: `31 * registry.hashCode() + location.hashCode()`. `ResourceKey`
    /// declares no `hashCode` (identity), and `Identifier.hashCode` is
    /// `31 * namespace.hashCode() + path.hashCode()` (javap; c2me's `@Overwrite` on `Identifier`
    /// replaces only `toString`). The registry key's identity hash exists only in the JVM, so the
    /// caller combines it with this location hash.
    pub fn tag_hash_parts(value: &Value) -> Option<(Value, i32)> {
        let (key_registry, key_location, location) = host_ids::tag_key_parts(value)?;
        if key_registry != "minecraft:root" {
            return None;
        }
        let (namespace, path) = location.split_once(':')?;
        let hash = 31i32
            .wrapping_mul(java_string_hash(namespace))
            .wrapping_add(java_string_hash(path));
        Some((host_ids::registry_key_of(&key_location), hash))
    }
}

/// `String.hashCode()`: `h = 31 * h + c` over the UTF-16 code units, wrapping.
pub(crate) fn java_string_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

pub(crate) fn is_static_tag_key(key_registry: &str, key_location: &str, location: &str) -> bool {
    // Every captured `*Tags` field: the class's static final field keeps the interned key
    // strongly reachable once read, and a later `TagKey.create` of the same pair interns to it.
    if key_registry == "minecraft:root" && is_captured_tag(key_location, location) {
        return true;
    }
    // `BlockItemTags` is initialized during bootstrap (bootstrap_clinit_order_26_3), so its
    // records keep their interned keys strongly reachable for the whole run.
    if key_registry == "minecraft:root"
        && matches!(key_location, "minecraft:block" | "minecraft:item")
        && BLOCK_ITEM_TAGS.lines().any(|line| {
            let mut row = line.split('\t').skip(1);
            let (block, item) = (row.next(), row.next());
            if key_location == "minecraft:block" {
                block == Some(location)
            } else {
                item == Some(location)
            }
        })
    {
        return true;
    }
    if key_registry == "minecraft:root" && key_location == "minecraft:block" {
        return matches!(
            location,
            "minecraft:blocks_motion_no_leaves" | "minecraft:dirt"
        );
    }
    if key_registry != "minecraft:root" || key_location != "minecraft:entity_type" {
        return false;
    }
    let Some(path) = location.strip_prefix("minecraft:") else {
        return false;
    };
    if !path
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
    {
        return false;
    }
    ENTITY_TYPE_TAG_NAMES
        .iter()
        .any(|name| name.eq_ignore_ascii_case(path))
}

/// A captured `net.minecraft.tags.*Tags` field ([`TAG_KEYS`]): the interned key. Read only
/// through `StdHost::captured_vanilla_static`, which first checks the launch's selected game
/// Mixins (`game_mixin_gate`); [`static_field`] never answers these fields itself.
pub(crate) fn captured_tag_static(r: &MethodRef) -> Option<Value> {
    if r.descriptor != format!("L{TAG_KEY};") {
        return None;
    }
    let (registry, location) = captured_tag(&r.owner, &r.name)?;
    Some(host_ids::tag_key(
        &host_ids::registry_key_of(registry),
        &host_ids::identifier_of_text(location),
        Some(location.to_owned()),
    ))
}

pub(crate) fn static_field(r: &MethodRef) -> Option<Value> {
    // 26.3 BlockTags.<clinit> 837..843 and 2457..2463 call create directly.
    // At 369..375 DIRT reads BlockItemTags.DIRT.block(), whose paired
    // tags share the literal "dirt" (BlockItemTags.<clinit> 465..471).
    if r.owner == "net/minecraft/tags/BlockTags" && r.descriptor == "Lnet/minecraft/tags/TagKey;" {
        let id = match r.name.as_str() {
            "BLOCKS_MOTION_NO_LEAVES" => "minecraft:blocks_motion_no_leaves",
            "CROPS" => "minecraft:crops",
            "DIRT" => "minecraft:dirt",
            _ => return None,
        };
        return Some(host_ids::tag_key(
            &host_ids::registry_key_of("minecraft:block"),
            &host_ids::identifier_of_text(id),
            Some(id.to_owned()),
        ));
    }
    if r.owner == ENTITY_TYPE_TAGS
        && r.descriptor == format!("L{};", TAG_KEY)
        && ENTITY_TYPE_TAG_NAMES.contains(&r.name.as_str())
    {
        let location = r.name.to_ascii_lowercase();
        return Some(host_ids::tag_key(
            &host_ids::registry_key_of("minecraft:entity_type"),
            &host_ids::identifier_of_text(&format!("minecraft:{location}")),
            Some(format!("minecraft:{location}")),
        ));
    }
    if r.owner == MOB_EFFECT_CATEGORY && r.descriptor == format!("L{};", MOB_EFFECT_CATEGORY) {
        return mob_effect_category(&r.name);
    }
    None
}

pub(crate) fn enum_values(r: &MethodRef) -> Option<Vec<Value>> {
    (r.owner == MOB_EFFECT_CATEGORY
        && r.name == "values"
        && r.descriptor == format!("()[L{};", MOB_EFFECT_CATEGORY))
    .then(mob_effect_category_values)
}

pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != MOB_EFFECT_CATEGORY {
        return None;
    }
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("valueOf", "(Ljava/lang/String;)Lnet/minecraft/world/effect/MobEffectCategory;") => {
            let name = args.first().and_then(crate::runtime::expect_ref)?;
            Some(
                mob_effect_category(name).ok_or_else(|| NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("No enum constant {MOB_EFFECT_CATEGORY}.{name}")),
                    frame: None,
                }),
            )
        }
        _ => Some(host.unknown_host_call(r)),
    }
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    match handle.kind() {
        HostKind::MobEffectCategory => match (r.name.as_str(), r.descriptor.as_str()) {
            ("name", "()Ljava/lang/String;") => {
                Some(Ok(Value::Ref(Some(enum_name(handle).to_owned()))))
            }
            ("ordinal", "()I") => Some(Ok(Value::Int(enum_ordinal(enum_name(handle))?))),
            ("getTooltipFormatting", "()Lnet/minecraft/ChatFormatting;") => {
                Some(Ok(Value::Ref(Some(format!(
                    "enum/{CHAT_FORMATTING}/{}",
                    enum_format(enum_name(handle))?
                )))))
            }
            _ => None,
        },
        HostKind::RangedAttribute if ranged_method(r) => {
            Some(ranged_instance(host, r, handle, args))
        }
        _ => None,
    }
}

fn ranged_method(r: &MethodRef) -> bool {
    matches!(
        (r.name.as_str(), r.descriptor.as_str()),
        ("<init>", "(Ljava/lang/String;DDD)V")
            | ("getDefaultValue", "()D")
            | ("getMinValue", "()D")
            | ("getMaxValue", "()D")
            | ("getDescriptionId", "()Ljava/lang/String;")
            | ("isClientSyncable", "()Z")
            | (
                "setSyncable",
                "(Z)Lnet/minecraft/world/entity/ai/attributes/Attribute;"
            )
            | ("sanitizeValue", "(D)D")
    )
}

pub(crate) fn new_ranged_attribute(host: &mut StdHost) -> Value {
    let key = format!("ranged-attribute/{}", host.next_ranged_attribute);
    host.next_ranged_attribute = host.next_ranged_attribute.saturating_add(1);
    host.ranged_attributes.insert(
        key.clone(),
        RangedAttributeState {
            description_id: None,
            default_value: 0.0,
            min_value: 0.0,
            max_value: 0.0,
            syncable: false,
        },
    );
    Value::Host(HostRef::new(HostKind::RangedAttribute, key))
}

fn ranged_instance(
    host: &mut StdHost,
    r: &MethodRef,
    handle: &HostRef,
    args: &[Value],
) -> Result<Value, NativeError> {
    let key = handle.key().to_owned();
    let Some(state) = host.ranged_attributes.get_mut(&key) else {
        return host.unknown_host_call(r);
    };
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("<init>", "(Ljava/lang/String;DDD)V") => {
            let id = match StdHost::argument(r, args, 0)? {
                Value::Ref(Some(id)) => Some(id.clone()),
                Value::Ref(None) => None,
                other => Some(crate::runtime::expect_string(other).to_owned()),
            };
            let default_value = crate::runtime::expect_float(r, StdHost::argument(r, args, 1)?)?;
            let min_value = crate::runtime::expect_float(r, StdHost::argument(r, args, 2)?)?;
            let max_value = crate::runtime::expect_float(r, StdHost::argument(r, args, 3)?)?;
            if min_value > max_value {
                return Err(illegal(
                    "Minimum value cannot be bigger than maximum value!",
                ));
            }
            if default_value < min_value {
                return Err(illegal("Default value cannot be lower than minimum value!"));
            }
            if default_value > max_value {
                return Err(illegal(
                    "Default value cannot be bigger than maximum value!",
                ));
            }
            state.description_id = id;
            state.default_value = default_value;
            state.min_value = min_value;
            state.max_value = max_value;
            Ok(Value::Void)
        }
        ("getDefaultValue", "()D") => Ok(Value::Float(state.default_value)),
        ("getMinValue", "()D") => Ok(Value::Float(state.min_value)),
        ("getMaxValue", "()D") => Ok(Value::Float(state.max_value)),
        ("getDescriptionId", "()Ljava/lang/String;") => {
            Ok(Value::Ref(state.description_id.clone()))
        }
        ("isClientSyncable", "()Z") => Ok(Value::Int(state.syncable as i32)),
        ("setSyncable", "(Z)Lnet/minecraft/world/entity/ai/attributes/Attribute;") => {
            state.syncable = crate::runtime::expect_int(r, StdHost::argument(r, args, 0)?)? != 0;
            Ok(Value::Host(handle.clone()))
        }
        ("sanitizeValue", "(D)D") => {
            let value = crate::runtime::expect_float(r, StdHost::argument(r, args, 0)?)?;
            Ok(Value::Float(if value.is_nan() || value < state.min_value {
                state.min_value
            } else {
                crate::runtime::java_float_min(value, state.max_value)
            }))
        }
        _ => host.unknown_host_call(r),
    }
}

fn illegal(message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/IllegalArgumentException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

pub(crate) fn random_new(host: &mut StdHost, class: &str) -> Option<Value> {
    (class == RANGED_ATTRIBUTE).then(|| new_ranged_attribute(host))
}

#[cfg(test)]
mod block_item_tag_tests {
    use super::*;

    #[test]
    fn block_item_tags_are_the_captured_interned_keys() {
        assert_eq!(BLOCK_ITEM_TAGS.lines().count(), 83);
        // Three records pair different ids; the rest share one.
        assert_eq!(
            block_item_tag_ids("SIGNS"),
            Some(("SIGNS", "minecraft:standing_signs", "minecraft:signs"))
        );
        assert_eq!(
            block_item_tag_ids("BUTTONS"),
            Some(("BUTTONS", "minecraft:buttons", "minecraft:buttons"))
        );
        let (field, block, item) = StdHost::block_item_tag("BEE_FOOD").unwrap();
        assert_eq!(field, "BEE_FOOD");
        assert_eq!(
            host_ids::tag_key_parts(&block),
            Some((
                "minecraft:root".into(),
                "minecraft:block".into(),
                "minecraft:bee_attractive".into()
            ))
        );
        assert_eq!(
            host_ids::tag_key_parts(&item),
            Some((
                "minecraft:root".into(),
                "minecraft:item".into(),
                "minecraft:bee_food".into()
            ))
        );
        // The same key `TagKey.create` names, so one handle and one pinned object.
        assert_eq!(
            block,
            host_ids::tag_key(
                &host_ids::registry_key_of("minecraft:block"),
                &host_ids::identifier_of_text("minecraft:bee_attractive"),
                Some("minecraft:bee_attractive".into()),
            )
        );
        assert!(is_static_tag_key(
            "minecraft:root",
            "minecraft:block",
            "minecraft:bee_attractive"
        ));
        assert!(is_static_tag_key(
            "minecraft:root",
            "minecraft:item",
            "minecraft:bee_food"
        ));
        // Not crossed over: bee_food is only an item tag of this record.
        assert!(!is_static_tag_key(
            "minecraft:root",
            "minecraft:block",
            "minecraft:bee_food"
        ));
        assert!(!is_static_tag_key(
            "minecraft:root",
            "minecraft:item",
            "minecraft:not_a_tag"
        ));
        for name in ["NOT_A_FIELD", "", "buttons"] {
            assert!(StdHost::block_item_tag(name).is_none(), "{name}");
        }
    }
}

#[cfg(test)]
mod captured_tag_tests {
    use super::*;

    fn read(owner: &str, field: &str) -> Option<Value> {
        captured_tag_static(&MethodRef {
            owner: owner.into(),
            name: field.into(),
            descriptor: format!("L{TAG_KEY};"),
        })
    }

    /// w1220-p1b: every captured `*Tags` field is its interned key, pinned, with 26.3's record
    /// hash parts.
    #[test]
    fn captured_tags_are_the_interned_keys_with_their_record_hash() {
        assert_eq!(TAG_KEYS.lines().count(), 857);
        let dragon = read("net/minecraft/tags/BlockTags", "DRAGON_IMMUNE").unwrap();
        assert_eq!(
            host_ids::tag_key_parts(&dragon),
            Some((
                "minecraft:root".into(),
                "minecraft:block".into(),
                "minecraft:dragon_immune".into()
            ))
        );
        assert!(is_static_tag_key(
            "minecraft:root",
            "minecraft:block",
            "minecraft:dragon_immune"
        ));
        assert!(!is_static_tag_key(
            "minecraft:root",
            "minecraft:block",
            "minecraft:no_such_tag"
        ));
        assert!(read("net/minecraft/tags/BlockTags", "NO_SUCH_FIELD").is_none());
        assert!(read("net/minecraft/tags/ItemTags", "BOATS").is_some());
        // `String.hashCode` (JDK 25): "minecraft" 695073197, "dragon_immune" -1816395729.
        assert_eq!(java_string_hash("minecraft"), 695073197);
        assert_eq!(java_string_hash("dragon_immune"), -1816395729);
        let (registry, hash) = StdHost::tag_hash_parts(&dragon).unwrap();
        assert_eq!(registry, host_ids::registry_key_of("minecraft:block"));
        assert_eq!(hash, -1743963102);
        // `static_field` itself never answers a captured field: only the gated path does.
        assert!(
            static_field(&MethodRef {
                owner: "net/minecraft/tags/BlockTags".into(),
                name: "DRAGON_IMMUNE".into(),
                descriptor: format!("L{TAG_KEY};"),
            })
            .is_none()
        );
    }
}
