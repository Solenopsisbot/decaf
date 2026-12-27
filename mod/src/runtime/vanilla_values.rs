//! Pure vanilla 26.3 value families used during mod bootstrap.

use crate::runtime::{
    MethodRef, NativeError, StdHost, Value, host_ids,
    host_ref::{ClassHierarchy, HostKind, HostRef, Methods},
};

pub(crate) const MOB_EFFECT_CATEGORY: &str = "net/minecraft/world/effect/MobEffectCategory";
pub(crate) const RANGED_ATTRIBUTE: &str =
    "net/minecraft/world/entity/ai/attributes/RangedAttribute";
const ATTRIBUTE: &str = "net/minecraft/world/entity/ai/attributes/Attribute";
const TAG_KEY: &str = "net/minecraft/tags/TagKey";
const CHAT_FORMATTING: &str = "net/minecraft/ChatFormatting";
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
    pub fn block_item_tag(&mut self, name: &str) -> Option<(&'static str, Value, Value)> {
        let (field, block, item) = block_item_tag_ids(name)?;
        let block = tag_declaration("minecraft:root", "minecraft:block", block)?;
        let item = tag_declaration("minecraft:root", "minecraft:item", item)?;
        if !block.exact(self) {
            return None;
        }
        self.initialize_key_owner(BLOCK_ITEM_TAG_CLASS);
        Some((field, self.static_tag(block), self.static_tag(item)))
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

const BLOCK_ITEM_TAG_CLASS: &str = "net/minecraft/tags/BlockItemTags";
const BLOCK_TAGS: &str = "net/minecraft/tags/BlockTags";
const ITEM_TAGS: &str = "net/minecraft/tags/ItemTags";

/// The initializer that actually calls TagKey.create. Many BlockTags and
/// ItemTags fields are aliases, and some record components have no alias.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TagDeclaration {
    pub(crate) owner: String,
    field: &'static str,
    registry: &'static str,
    id: &'static str,
    shared: bool,
}

type TagId = (&'static str, &'static str);

type TagOwners = std::collections::HashMap<
    &'static str,
    std::collections::HashMap<&'static str, TagDeclaration>,
>;

static TAG_OWNERS: std::sync::LazyLock<TagOwners> = std::sync::LazyLock::new(|| {
    let mut owners = TagOwners::new();
    let mut add = |decl: TagDeclaration| {
        owners
            .entry(decl.registry)
            .or_default()
            .insert(decl.id, decl);
    };
    for (&(class, field), &(registry, id)) in TAG_FIELDS.iter() {
        add(TagDeclaration {
            owner: format!("net/minecraft/tags/{class}"),
            field,
            registry,
            id,
            shared: false,
        });
    }
    for line in BLOCK_ITEM_TAGS.lines() {
        let mut row = line.split('\t');
        let (Some(field), Some(block), Some(item)) = (row.next(), row.next(), row.next()) else {
            continue;
        };
        for (registry, id) in [("minecraft:block", block), ("minecraft:item", item)] {
            add(TagDeclaration {
                owner: BLOCK_ITEM_TAG_CLASS.into(),
                field,
                registry,
                id,
                // 26.3 BlockItemTags.<clinit>: the 80 one-string calls
                // pass one Identifier to both factories. Three use two.
                shared: block == item,
            });
        }
    }
    owners
});

pub(crate) fn tag_declaration(
    root: &str,
    registry: &str,
    id: &str,
) -> Option<&'static TagDeclaration> {
    if root != "minecraft:root" {
        return None;
    }
    TAG_OWNERS.get(registry)?.get(id)
}

impl TagDeclaration {
    pub(crate) fn key(&self) -> Value {
        host_ids::tag_key(
            &host_ids::registry_key_of(self.registry),
            &Value::Ref(None),
            Some(self.id.into()),
        )
    }

    pub(crate) fn exact(&self, host: &StdHost) -> bool {
        let descriptor = if self.owner == BLOCK_ITEM_TAG_CLASS {
            "Lnet/minecraft/tags/BlockItemTagId;"
        } else {
            "Lnet/minecraft/tags/TagKey;"
        };
        host.game_static_exact(&self.owner, self.field, descriptor)
    }
}

/// Populated lazily only for initialized declarations. The shared input is
/// the vanilla allocation, never a mod's earlier winner for just one side.
#[derive(Debug, Clone, Default)]
pub(crate) struct StaticTags {
    keys: std::collections::BTreeMap<TagId, Value>,
    // A successful static read proves the object even on a surface
    // without verified interner fields. Keep those origins separate.
    field_reads: std::collections::BTreeMap<TagId, Value>,
    shared: std::collections::BTreeMap<&'static str, Value>,
}

impl StdHost {
    pub(crate) fn tag_initialized(&self, decl: &'static TagDeclaration) -> bool {
        self.key_owner_initialized(&decl.owner) && decl.exact(self)
    }

    pub(crate) fn owns_static_tag(&self, decl: &'static TagDeclaration, handle: &HostRef) -> bool {
        if !self.tag_initialized(decl) {
            return false;
        }
        if self.resource_keys.mode == crate::runtime::host_ref::KeyInterning::Unverified {
            return matches!(
                self.static_keys.tags.field_reads.get(&(decl.registry, decl.id)),
                Some(Value::Host(read)) if read.origin() == handle.origin()
            );
        }
        handle.key_fields().is_some()
    }

    pub(crate) fn static_tag(&mut self, decl: &'static TagDeclaration) -> Value {
        let pair = (decl.registry, decl.id);
        if self.resource_keys.mode == crate::runtime::host_ref::KeyInterning::Unverified {
            return self
                .static_keys
                .tags
                .field_reads
                .entry(pair)
                .or_insert_with(|| decl.key())
                .clone();
        }
        if let Some(key) = self.static_keys.tags.keys.get(&pair) {
            return key.clone();
        }
        let fresh = || Value::Host(HostRef::vanilla_key_location(decl.id));
        let location = if decl.shared {
            self.static_keys
                .tags
                .shared
                .entry(decl.field)
                .or_insert_with(fresh)
                .clone()
        } else {
            fresh()
        };
        let mut tag = decl.key();
        if let Value::Host(handle) = &mut tag {
            self.resource_keys
                .bind(handle, [host_ids::registry_key_of(decl.registry), location]);
        }
        self.static_keys.tags.keys.insert(pair, tag.clone());
        tag
    }

    /// A live JVM generation beats the lazy vanilla pair. Only the bridge
    /// can distinguish it from an unreaped slot whose weak reference died.
    pub(crate) fn retain_static_tag(&mut self, key: &Value) {
        if let Value::Host(handle) = key
            && handle.key_fields().is_some()
            && let Some((root, registry, id)) = host_ids::tag_key_parts(key)
            && let Some(decl) = tag_declaration(&root, &registry, &id)
            && self.tag_initialized(decl)
        {
            self.static_keys
                .tags
                .keys
                .insert((decl.registry, decl.id), key.clone());
        }
    }

    /// The caller has verified the class and the selection on it. Check
    /// the shared record owner too, before promoting either set of siblings.
    pub(crate) fn observe_tag_class_initialization(&mut self, class: &str) -> bool {
        let Some(owner) = TAG_OWNERS
            .values()
            .flat_map(|rows| rows.values())
            .map(|decl| decl.owner.as_str())
            .find(|&owner| owner == class)
        else {
            return false;
        };
        if matches!(owner, BLOCK_TAGS | ITEM_TAGS)
            && !self.game_class_statics_exact(BLOCK_ITEM_TAG_CLASS)
        {
            return false;
        }
        self.initialize_tag_owner(owner);
        true
    }

    // Both BlockTags and ItemTags read BlockItemTags in their initializers.
    fn initialize_tag_owner(&mut self, owner: &'static str) {
        if matches!(owner, BLOCK_TAGS | ITEM_TAGS) {
            self.initialize_key_owner(BLOCK_ITEM_TAG_CLASS);
        }
        self.initialize_key_owner(owner);
    }

    /// Only successful field reads initialize siblings.
    pub(crate) fn read_tag_static(
        &mut self,
        r: &MethodRef,
        tag: Value,
    ) -> Result<Value, NativeError> {
        let Some((root, registry, id)) = host_ids::tag_key_parts(&tag) else {
            return Ok(tag);
        };
        let Some(decl) = tag_declaration(&root, &registry, &id) else {
            return self.unknown_host_call(r);
        };
        match self.read_declared_tag(&r.owner, decl) {
            Some(tag) => Ok(tag),
            None => self.unknown_host_call(r),
        }
    }

    /// Explicit field reads and implicit reads in modeled constructors
    /// must promote the same live key and initialize the same siblings.
    pub(crate) fn read_declared_tag(
        &mut self,
        owner: &str,
        decl: &'static TagDeclaration,
    ) -> Option<Value> {
        if !decl.exact(self) {
            return None;
        }
        let owner: &'static str = match owner {
            BLOCK_TAGS => BLOCK_TAGS,
            ITEM_TAGS => ITEM_TAGS,
            _ => &decl.owner,
        };
        self.initialize_tag_owner(owner);
        Some(self.static_tag(decl))
    }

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
        let mut host = StdHost::new();
        let (field, block, item) = host.block_item_tag("BEE_FOOD").unwrap();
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
        assert!(
            tag_declaration(
                "minecraft:root",
                "minecraft:block",
                "minecraft:bee_attractive"
            )
            .is_some()
        );
        assert!(
            tag_declaration("minecraft:root", "minecraft:item", "minecraft:bee_food").is_some()
        );
        // Not crossed over: bee_food is only an item tag of this record.
        assert!(
            tag_declaration("minecraft:root", "minecraft:block", "minecraft:bee_food").is_none()
        );
        assert!(
            tag_declaration("minecraft:root", "minecraft:item", "minecraft:not_a_tag").is_none()
        );
        for name in ["NOT_A_FIELD", "", "buttons"] {
            assert!(host.block_item_tag(name).is_none(), "{name}");
        }
    }
}

#[cfg(test)]
mod captured_tag_tests {
    use super::*;
    use crate::runtime::Host;

    fn tag_field(host: &mut StdHost, class: &str, name: &str) -> Value {
        host.get_static(&MethodRef {
            owner: format!("net/minecraft/tags/{class}"),
            name: name.into(),
            descriptor: format!("L{TAG_KEY};"),
        })
        .unwrap()
    }

    fn handle(value: &Value) -> &HostRef {
        let Value::Host(h) = value else { panic!() };
        h
    }

    #[test]
    fn bootstrap_promotes_only_live_tag_generations() {
        for read_alias in [false, true] {
            let mut host = StdHost::with_counted_history()
                .with_neoforge_game_classes(false)
                .with_strict_unknown_host_calls();
            host.set_resource_key_pre_launch(true);
            let registry = host_ids::registry_key_of("minecraft:block");
            let wool = host_ids::identifier_of_text("wool");
            let winner = handle(&wool).weak_key();
            let live = host.create_tag_key(&registry, &wool, host_ids::named_id(&wool));
            assert!(!host.is_strongly_reachable_handle(handle(&live)));
            let dirt = host_ids::identifier_of_text("dirt");
            let dead = handle(&dirt).weak_key();
            drop(host.create_tag_key(&registry, &dirt, host_ids::named_id(&dirt)));
            drop(dirt);
            assert!(dead.upgrade().is_none());
            if read_alias {
                tag_field(&mut host, "ItemTags", "PLANKS");
            } else {
                host.set_resource_key_pre_launch(false);
            }
            assert!(host.is_strongly_reachable_handle(handle(&live)));
            drop((live, wool));
            assert!(winner.upgrade().is_some());
            let (_, block, item) = host.block_item_tag("WOOL").unwrap();
            let [reg, id] = handle(&block).key_fields().unwrap();
            assert_eq!(handle(reg).origin(), handle(&registry).origin());
            assert!(winner.ptr_eq(&handle(id).weak_key()));
            // An earlier block tag cannot donate its location to the item.
            assert_ne!(
                handle(id).origin(),
                handle(&host_ids::key_location(&item).unwrap()).origin()
            );
            drop((block, item));
            let (_, block, item) = host.block_item_tag("DIRT").unwrap();
            let location = host_ids::key_location(&block).unwrap();
            assert_eq!(
                handle(&location).same_object(handle(&host_ids::key_location(&item).unwrap())),
                Some(true)
            );
            let loser = host_ids::identifier_of_text("dirt");
            let lost = handle(&loser).weak_key();
            let again = host.create_tag_key(&registry, &loser, host_ids::named_id(&loser));
            drop(loser);
            assert!(lost.upgrade().is_none());
            assert_eq!(
                handle(&location).same_object(handle(&host_ids::key_location(&again).unwrap())),
                Some(true)
            );
            assert_eq!(host.unknown_host_call_count(), 0);
            drop((host, block, item));
            assert!(winner.upgrade().is_none());
        }
    }

    #[test]
    fn an_unverified_surface_roots_only_the_read_tag_without_claiming_fields() {
        let mut host = StdHost::with_counted_history().with_neoforge_game_classes(false);
        host.use_jvm_resource_keys(false);
        let registry = host_ids::registry_key_of("minecraft:entity_type");
        let arrows = host_ids::identifier_of_text("arrows");
        let factory = host.create_tag_key(&registry, &arrows, host_ids::named_id(&arrows));
        assert!(!host.is_strongly_reachable_handle(handle(&factory)));
        let tag = tag_field(&mut host, "EntityTypeTags", "ARROWS");
        let decoded = HostRef::new(HostKind::TagKey, handle(&tag).key());
        assert_eq!(factory, tag);
        assert!(!host.is_strongly_reachable_handle(handle(&factory)));
        assert!(!host.is_strongly_reachable_handle(&decoded));
        assert!(host.is_strongly_reachable_handle(handle(&tag)));
        assert!(handle(&tag).key_fields().is_none());
        let again = tag_field(&mut host, "EntityTypeTags", "ARROWS");
        assert_eq!(handle(&tag).origin(), handle(&again).origin());
        let read = MethodRef {
            owner: TAG_KEY.into(),
            name: "location".into(),
            descriptor: "()Lnet/minecraft/resources/Identifier;".into(),
        };
        host.invoke_instance(&read, &tag, &[]).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!host.is_strongly_reachable_handle(handle(&tag)));
    }

    #[test]
    fn a_decoded_tag_has_no_field_provenance() {
        let mut host = StdHost::with_counted_history();
        let tag = tag_field(&mut host, "BlockTags", "WOOL");
        let decoded = Value::Host(HostRef::new(HostKind::TagKey, handle(&tag).key()));
        assert!(!host.is_strongly_reachable_handle(handle(&decoded)));
        for (name, ty) in [("location", "Identifier"), ("registry", "ResourceKey")] {
            let read = MethodRef {
                owner: TAG_KEY.into(),
                name: name.into(),
                descriptor: format!("()Lnet/minecraft/resources/{ty};"),
            };
            host.invoke_instance(&read, &decoded, &[]).unwrap();
        }
        assert_eq!(host.unknown_host_call_count(), 2);
        let id = host_ids::key_location(&tag).unwrap();
        assert_eq!(
            handle(&id).same_object(handle(&host_ids::identifier_of_text("wool"))),
            None
        );
    }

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
        assert!(
            tag_declaration(
                "minecraft:root",
                "minecraft:block",
                "minecraft:dragon_immune"
            )
            .is_some()
        );
        assert!(
            tag_declaration("minecraft:root", "minecraft:block", "minecraft:no_such_tag").is_none()
        );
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
