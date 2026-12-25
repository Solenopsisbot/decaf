//! JVM-owned 26.3 item values (wave 1220 P4 & wave 2 W2-D): `AttributeModifier`,
//! `ItemAttributeModifiers` with its builder, entries and default display,
//! `ArmorMaterial.createAttributes`, `Filterable.passThrough`, `WrittenBookContent`, a mod's own
//! `ToolMaterial`, and `FoodProperties` / `FoodProperties$Builder` / `FoodConstants` / `Foods` /
//! `Consumable` / `Consumable$Builder` / `Consumables` / `PlaySoundConsumeEffect` /
//! `Item$Properties#food(...)`.
//!
//! Every class here is a record (or, for the builders, a class with pinned 26.3 fields) whose 26.3
//! canonical constructor is `Record.<init>` followed by straight field stores (`javap -c -p` of the
//! pinned `server-26.3.jar`; `WrittenBookContent` first checks `0 <= generation <= 3`). So the
//! JVM object keeps the mod's own references in its real fields, exactly as the game does, and
//! the accessors read them back: identity, `null`s and the mod's mutable collections included.
//! Library work (Guava's `ImmutableList.Builder`, `Optional.empty`, `ArrayList`) is the real
//! library, run with the state released. Calls that the game makes through other members
//! (`Display.attributeModifiers()`, `Attributes.ARMOR`, `ArmorType.getSlot`, the record
//! constructors themselves) go back through their own shim routes, so each is answered or
//! counted by its own model. A counted placeholder never lands in a record field: the
//! constructors refuse one, as `equipment.rs` does.
//!
//! For the wave 1220 records, `equals`, `hashCode`, `toString` and every unlisted method stay with
//! the host; for `FoodProperties`, `Consumable`, and `PlaySoundConsumeEffect`, exact JDK 25
//! `equals`/`hashCode`/`toString` are also modelled from the JVM fields.
use super::*;
use horizon_native_java::food_properties::{self, ConsumableSummary, FoodPropertiesRecord};
use jni::objects::{GlobalRef, JValueOwned};
use std::collections::HashMap;

pub(super) const MODIFIER: &str = "net/minecraft/world/entity/ai/attributes/AttributeModifier";
const OPERATION: &str = "net/minecraft/world/entity/ai/attributes/AttributeModifier$Operation";
const ATTRIBUTES: &str = "net/minecraft/world/entity/ai/attributes/Attributes";
pub(super) const IAM: &str = "net/minecraft/world/item/component/ItemAttributeModifiers";
pub(super) const IAM_BUILDER: &str =
    "net/minecraft/world/item/component/ItemAttributeModifiers$Builder";
const ENTRY: &str = "net/minecraft/world/item/component/ItemAttributeModifiers$Entry";
const DISPLAY: &str = "net/minecraft/world/item/component/ItemAttributeModifiers$Display";
const DISPLAY_DEFAULT: &str =
    "net/minecraft/world/item/component/ItemAttributeModifiers$Display$Default";
pub(super) const FILTERABLE: &str = "net/minecraft/server/network/Filterable";
pub(super) const BOOK: &str = "net/minecraft/world/item/component/WrittenBookContent";
const TOOL_MATERIAL: &str = "net/minecraft/world/item/ToolMaterial";
const TAG_KEY_DESC: &str = "Lnet/minecraft/tags/TagKey;";
const ARMOR: &str = "net/minecraft/world/item/equipment/ArmorMaterial";
const ARMOR_TYPE: &str = "net/minecraft/world/item/equipment/ArmorType";
const GROUP: &str = "net/minecraft/world/entity/EquipmentSlotGroup";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const FOOD_PROPERTIES: &str = "net/minecraft/world/food/FoodProperties";
const FOOD_BUILDER: &str = "net/minecraft/world/food/FoodProperties$Builder";
const FOOD_CONSTANTS: &str = "net/minecraft/world/food/FoodConstants";
const FOODS: &str = "net/minecraft/world/food/Foods";
const CONSUMABLE: &str = "net/minecraft/world/item/component/Consumable";
const CONSUMABLE_BUILDER_CLASS: &str = "net/minecraft/world/item/component/Consumable$Builder";
const CONSUMABLES: &str = "net/minecraft/world/item/component/Consumables";
const ITEM_USE_ANIMATION: &str = "net/minecraft/world/item/ItemUseAnimation";
const PLAY_SOUND_CONSUME_EFFECT: &str =
    "net/minecraft/world/item/consume_effects/PlaySoundConsumeEffect";
const SOUND_EVENTS: &str = "net/minecraft/sounds/SoundEvents";
const ITEM_PROPERTIES: &str = "net/minecraft/world/item/Item$Properties";

const HOLDER_DESC: &str = "Lnet/minecraft/core/Holder;";
const HOLDER_REF_DESC: &str = "Lnet/minecraft/core/Holder$Reference;";
const FOOD_PROPERTIES_DESC: &str = "Lnet/minecraft/world/food/FoodProperties;";
const FOOD_BUILDER_DESC: &str = "Lnet/minecraft/world/food/FoodProperties$Builder;";
const CONSUMABLE_DESC: &str = "Lnet/minecraft/world/item/component/Consumable;";
const CONSUMABLE_BUILDER_DESC: &str = "Lnet/minecraft/world/item/component/Consumable$Builder;";
const ITEM_USE_ANIMATION_DESC: &str = "Lnet/minecraft/world/item/ItemUseAnimation;";
const CONSUME_EFFECT_DESC: &str = "Lnet/minecraft/world/item/consume_effects/ConsumeEffect;";
const CONSUMABLE_CTOR: &str =
    "(FLnet/minecraft/world/item/ItemUseAnimation;Lnet/minecraft/core/Holder;ZLjava/util/List;)V";
const ITEM_FOOD_1: &str =
    "(Lnet/minecraft/world/food/FoodProperties;)Lnet/minecraft/world/item/Item$Properties;";
const ITEM_FOOD_2: &str = "(Lnet/minecraft/world/food/FoodProperties;Lnet/minecraft/world/item/component/Consumable;)Lnet/minecraft/world/item/Item$Properties;";
const ITEM_COMPONENT: &str = "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;";
const MODIFIER_DESC: &str = "Lnet/minecraft/world/entity/ai/attributes/AttributeModifier;";
const OPERATION_DESC: &str =
    "Lnet/minecraft/world/entity/ai/attributes/AttributeModifier$Operation;";
const GROUP_DESC: &str = "Lnet/minecraft/world/entity/EquipmentSlotGroup;";
const DISPLAY_DESC: &str = "Lnet/minecraft/world/item/component/ItemAttributeModifiers$Display;";
const LIST_BUILDER_DESC: &str = "Lcom/google/common/collect/ImmutableList$Builder;";
const IDENTIFIER_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const FILTERABLE_DESC: &str = "Lnet/minecraft/server/network/Filterable;";

/// `Handles::record` kinds. `0` is "not constructed by these models in this generation".
pub(super) mod kind {
    pub(in super::super) const MODIFIER: u8 = 1;
    pub(in super::super) const BUILDER: u8 = 2;
    pub(in super::super) const IAM: u8 = 3;
    pub(in super::super) const ENTRY: u8 = 4;
    pub(in super::super) const DISPLAY_DEFAULT: u8 = 5;
    pub(in super::super) const FILTERABLE: u8 = 6;
    pub(in super::super) const BOOK: u8 = 7;
    /// `entity_data.rs`'s `EntityDataAccessor`.
    pub(in super::super) const ACCESSOR: u8 = 8;
    pub(in super::super) const TOOL_MATERIAL: u8 = 9;
    pub(in super::super) const FOOD_PROPERTIES: u8 = 10;
    pub(in super::super) const FOOD_BUILDER: u8 = 11;
    pub(in super::super) const CONSUMABLE: u8 = 12;
    pub(in super::super) const CONSUMABLE_BUILDER: u8 = 13;
    pub(in super::super) const PLAY_SOUND_CONSUME_EFFECT: u8 = 14;
}

type Fields = &'static [(&'static str, &'static str)];

/// A record whose canonical constructor is `Record.<init>` and one `putfield` per component, in
/// declaration order, and whose accessors are the component names (26.3 `javap -c -p`).
pub(super) struct Record {
    pub(super) class: &'static str,
    pub(super) kind: u8,
    pub(super) fields: Fields,
}

pub(super) const RECORDS: &[Record] = &[
    Record {
        class: MODIFIER,
        kind: kind::MODIFIER,
        fields: &[
            ("id", IDENTIFIER_DESC),
            ("amount", "D"),
            ("operation", OPERATION_DESC),
        ],
    },
    Record {
        class: IAM,
        kind: kind::IAM,
        fields: &[("modifiers", "Ljava/util/List;")],
    },
    Record {
        class: ENTRY,
        kind: kind::ENTRY,
        fields: &[
            ("attribute", HOLDER_DESC),
            ("modifier", MODIFIER_DESC),
            ("slot", GROUP_DESC),
            ("display", DISPLAY_DESC),
        ],
    },
    Record {
        class: DISPLAY_DEFAULT,
        kind: kind::DISPLAY_DEFAULT,
        fields: &[],
    },
    Record {
        class: FILTERABLE,
        kind: kind::FILTERABLE,
        fields: &[
            ("raw", "Ljava/lang/Object;"),
            ("filtered", "Ljava/util/Optional;"),
        ],
    },
    // The constructor first throws `IllegalArgumentException("Generation was " + g + ", but must
    // be between 0 and 3")` for `g < 0 || g > 3` (offsets 4..26), after `Record.<init>`.
    Record {
        class: BOOK,
        kind: kind::BOOK,
        fields: &[
            ("title", FILTERABLE_DESC),
            ("author", "Ljava/lang/String;"),
            ("generation", "I"),
            ("pages", "Ljava/util/List;"),
            ("resolved", "Z"),
        ],
    },
    // A mod's own `new ToolMaterial(..)` (offsets 0..37). The vanilla constants are host values
    // (`tool_material.rs`) and never reach this constructor; `applyToolProperties` and
    // `applySwordProperties` stay with the host, which counts them for a mod's material.
    Record {
        class: TOOL_MATERIAL,
        kind: kind::TOOL_MATERIAL,
        fields: &[
            ("incorrectBlocksForDrops", TAG_KEY_DESC),
            ("durability", "I"),
            ("speed", "F"),
            ("attackDamageBonus", "F"),
            ("enchantmentValue", "I"),
            ("repairItems", TAG_KEY_DESC),
        ],
    },
];

/// The `(fields)V` descriptor of a canonical constructor.
pub(super) fn ctor(fields: Fields) -> String {
    let params: String = fields.iter().map(|&(_, ty)| ty).collect();
    format!("({params})V")
}

const ENTRY3: &str = "(Lnet/minecraft/core/Holder;Lnet/minecraft/world/entity/ai/attributes/AttributeModifier;Lnet/minecraft/world/entity/EquipmentSlotGroup;)V";
const ADD3: &str = "(Lnet/minecraft/core/Holder;Lnet/minecraft/world/entity/ai/attributes/AttributeModifier;Lnet/minecraft/world/entity/EquipmentSlotGroup;)Lnet/minecraft/world/item/component/ItemAttributeModifiers$Builder;";
const ADD4: &str = "(Lnet/minecraft/core/Holder;Lnet/minecraft/world/entity/ai/attributes/AttributeModifier;Lnet/minecraft/world/entity/EquipmentSlotGroup;Lnet/minecraft/world/item/component/ItemAttributeModifiers$Display;)Lnet/minecraft/world/item/component/ItemAttributeModifiers$Builder;";
const MODIFIER_CTOR: &str = "(Lnet/minecraft/resources/Identifier;DLnet/minecraft/world/entity/ai/attributes/AttributeModifier$Operation;)V";

/// Per-session state: whether the shim surface is the pinned one, and the one
/// `Display.Default.INSTANCE` (a `private static final` field, reachable only through
/// `Display.attributeModifiers()` and the 3-argument `Entry` constructor that calls it). The
/// global reference keeps that object, and so its identity, for the whole session, as the static
/// field keeps it for the game's.
///
/// `entity_surface` is `entity_data.rs`'s pinned-surface check, kept here so the session has
/// one field for both.
#[derive(Default)]
pub(super) struct Session {
    surface: Option<bool>,
    display: Option<GlobalRef>,
    pub(super) entity_surface: Option<bool>,
    food_surface: Option<bool>,
    foods: HashMap<&'static str, GlobalRef>,
    consumables: HashMap<&'static str, GlobalRef>,
}

pub(crate) enum Call<'l> {
    /// `ItemAttributeModifiers.builder()`: `new Builder()`, through its own constructor route.
    NewBuilder,
    /// `Builder.<init>()`: `entries = ImmutableList.builder()` (offsets 4..8).
    InitBuilder {
        receiver: JObject<'l>,
        id: i64,
        session: u64,
    },
    /// `Builder.add(...)`: `entries.add(new Entry(...)); return this` (offsets 0..19 / 0..21).
    Add {
        receiver: JObject<'l>,
        entry: &'static str,
        operands: Vec<JObject<'l>>,
    },
    /// `Builder.build()`: `new ItemAttributeModifiers(entries.build())`.
    Build { receiver: JObject<'l> },
    /// `Entry.<init>(holder, modifier, slot)`: `this(holder, modifier, slot,
    /// Display.attributeModifiers())`.
    DefaultEntry {
        receiver: JObject<'l>,
        id: i64,
        operands: Vec<JObject<'l>>,
        session: u64,
    },
    /// The first `Display.attributeModifiers()` of the session: `new Display.Default()`.
    NewDisplay { session: u64 },
    /// `ArmorMaterial.createAttributes(type)`, offsets 0..139, call by call.
    CreateAttributes {
        material: JObject<'l>,
        armor_type: JObject<'l>,
    },
    /// `Filterable.passThrough(value)`: `new Filterable(value, Optional.empty())`.
    PassThrough { value: JObject<'l> },
    /// `FoodProperties$Builder.build()`: `FoodConstants.saturationByModifier`, then
    /// `new FoodProperties(nutrition, saturation, canAlwaysEat)`.
    BuildFood {
        nutrition: i32,
        saturation_modifier: f32,
        can_always_eat: bool,
    },
    /// `FoodProperties.toString()`: JDK 25 record format using `Float.toString(saturation)`.
    FoodToString {
        nutrition: i32,
        saturation: f32,
        can_always_eat: bool,
    },
    /// First read of a vanilla `Foods.<NAME>` constant in the session.
    VanillaFoodStatic {
        field: &'static str,
        nutrition: i32,
        saturation_modifier: f32,
        can_always_eat: bool,
        session: u64,
    },
    /// `Consumable.builder()` / `Consumables.defaultFood()` / `Consumables.defaultDrink()`.
    NewConsumableBuilder {
        session: u64,
        consume_seconds: f32,
        animation_name: &'static str,
        sound_field: &'static str,
        has_consume_particles: bool,
    },
    /// `Consumable$Builder.onConsume(effect)`: `this.onConsumeEffects.add(effect); return this`.
    ConsumableBuilderOnConsume {
        receiver: JObject<'l>,
        effect: JObject<'l>,
    },
    /// `Consumable$Builder.soundAfterConsume(sound)`:
    /// `return this.onConsume(new PlaySoundConsumeEffect(sound))`.
    ConsumableBuilderSoundAfterConsume {
        receiver: JObject<'l>,
        sound: JObject<'l>,
    },
    /// `Consumable$Builder.build()`: `new Consumable(consumeSeconds, animation, sound,
    /// hasConsumeParticles, onConsumeEffects)`.
    ConsumableBuilderBuild { receiver: JObject<'l> },
    /// First read of a modelled vanilla `Consumables.<NAME>` constant in the session.
    VanillaConsumableStatic { field: &'static str, session: u64 },
    /// `Consumable.equals(other)` on two verified JVM-owned `Consumable` records.
    ConsumableEquals { lhs: JObject<'l>, rhs: JObject<'l> },
    /// `Consumable.hashCode()` on a verified JVM-owned `Consumable` record.
    ConsumableHashCode { receiver: JObject<'l> },
    /// `Consumable.toString()` on a verified JVM-owned `Consumable` record.
    ConsumableToString { receiver: JObject<'l> },
    /// `PlaySoundConsumeEffect.equals(other)` on two verified records.
    PlaySoundEquals { lhs: JObject<'l>, rhs: JObject<'l> },
    /// `PlaySoundConsumeEffect.hashCode()` on a verified record.
    PlaySoundHashCode { receiver: JObject<'l> },
    /// `PlaySoundConsumeEffect.toString()` on a verified record.
    PlaySoundToString { receiver: JObject<'l> },
}

/// The host's counted-call total, read with the state borrowed.
pub(super) fn counted_total(env: &mut JNIEnv) -> Result<usize, Fail> {
    retrying(env, |state, _| {
        Ok(state.backend.host().unknown_host_call_count())
    })
}

/// `createAttributes` once one of its steps was counted: that step's value may stand in the
/// record, so the answer is the counted call's placeholder, as for any host call that counted a
/// reference-producing call while it ran (or a counted opaque result when none produced one).
/// No later step runs on the counted value.
fn counted_answer<'l>(env: &mut JNIEnv<'l>, before: usize) -> Result<JObject<'l>, Fail> {
    retrying(env, |state, env| {
        match state.backend.host().counted_reference_call_since(before) {
            Some(call) => state.encode_value(env, placeholder_value(&call), &format!("L{IAM};")),
            None => Err(Fail::Counted),
        }
    })
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::NewBuilder => Ok(env.new_object(IAM_BUILDER, "()V", &[])?),
            Self::InitBuilder {
                receiver,
                id,
                session,
            } => {
                let entries = env
                    .call_static_method(
                        "com/google/common/collect/ImmutableList",
                        "builder",
                        format!("(){LIST_BUILDER_DESC}"),
                        &[],
                    )?
                    .l()?;
                retrying(env, |state, env| {
                    if state.session_id != session
                        || !state.handles.java_origin(id)
                        || state.handles.record(id) != 0
                    {
                        return Err(Fail::Refuse("stale attribute modifier builder".into()));
                    }
                    env.set_field(
                        &receiver,
                        "entries",
                        LIST_BUILDER_DESC,
                        JValue::Object(&entries),
                    )?;
                    state.handles.mark_record(id, kind::BUILDER);
                    Ok(JObject::null())
                })
            }
            Self::Add {
                receiver,
                entry,
                operands,
            } => {
                let args: Vec<_> = operands.iter().map(JValue::Object).collect();
                // The entry's own constructor route answers or refuses its operands; a counted
                // one would leave a field-less entry in the list.
                let before = counted_total(env)?;
                let made = env.new_object(ENTRY, entry, &args)?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse("attribute modifier entry was counted".into()));
                }
                let entries = env
                    .get_field(&receiver, "entries", LIST_BUILDER_DESC)?
                    .l()?;
                if entries.is_null() {
                    return Err(Fail::Refuse(
                        "attribute modifier builder lost its entries".into(),
                    ));
                }
                env.call_method(
                    &entries,
                    "add",
                    format!("(Ljava/lang/Object;){LIST_BUILDER_DESC}"),
                    &[JValue::Object(&made)],
                )?;
                Ok(receiver)
            }
            Self::Build { receiver } => {
                let entries = env
                    .get_field(&receiver, "entries", LIST_BUILDER_DESC)?
                    .l()?;
                if entries.is_null() {
                    return Err(Fail::Refuse(
                        "attribute modifier builder lost its entries".into(),
                    ));
                }
                let list = env
                    .call_method(
                        &entries,
                        "build",
                        "()Lcom/google/common/collect/ImmutableList;",
                        &[],
                    )?
                    .l()?;
                let before = counted_total(env)?;
                let built = env.new_object(IAM, "(Ljava/util/List;)V", &[JValue::Object(&list)])?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse(
                        "attribute modifiers record was counted".into(),
                    ));
                }
                Ok(built)
            }
            Self::DefaultEntry {
                receiver,
                id,
                operands,
                session,
            } => {
                let display = env
                    .call_static_method(
                        DISPLAY,
                        "attributeModifiers",
                        format!("(){DISPLAY_DESC}"),
                        &[],
                    )?
                    .l()?;
                retrying(env, |state, env| {
                    if state.session_id != session
                        || !state.handles.java_origin(id)
                        || state.handles.record(id) != 0
                    {
                        return Err(Fail::Refuse("stale attribute modifier entry".into()));
                    }
                    let fields = [
                        ("attribute", HOLDER_DESC, &operands[0]),
                        ("modifier", MODIFIER_DESC, &operands[1]),
                        ("slot", GROUP_DESC, &operands[2]),
                        ("display", DISPLAY_DESC, &display),
                    ];
                    for (name, ty, value) in fields {
                        env.set_field(&receiver, name, ty, JValue::Object(value))?;
                    }
                    state.handles.mark_record(id, kind::ENTRY);
                    Ok(JObject::null())
                })
            }
            Self::NewDisplay { session } => {
                let made = env.new_object(DISPLAY_DEFAULT, "()V", &[])?;
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale attribute display".into()));
                    }
                    // Two first calls can race on worker threads: the first one stored wins,
                    // as the class initializer runs once.
                    if let Some(existing) = &state.item_values.display {
                        return Ok(env.new_local_ref(existing.as_obj())?);
                    }
                    state.item_values.display = Some(env.new_global_ref(&made)?);
                    Ok(env.new_local_ref(&made)?)
                })
            }
            Self::CreateAttributes {
                material,
                armor_type,
            } => {
                let before = counted_total(env)?;
                // 0..20: defense.getOrDefault(type, Integer.valueOf(0)).intValue()
                let defense = env
                    .get_field(&material, "defense", "Ljava/util/Map;")?
                    .l()?;
                if defense.is_null() {
                    return Err(Fail::Refuse("armor material without a defense map".into()));
                }
                let zero = env
                    .call_static_method(
                        "java/lang/Integer",
                        "valueOf",
                        "(I)Ljava/lang/Integer;",
                        &[JValue::Int(0)],
                    )?
                    .l()?;
                let boxed = env
                    .call_method(
                        &defense,
                        "getOrDefault",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                        &[JValue::Object(&armor_type), JValue::Object(&zero)],
                    )?
                    .l()?;
                // A null or non-Integer value throws (NullPointerException, ClassCastException)
                // with JDK-built messages: refused rather than imitated.
                if boxed.is_null() || !env.is_instance_of(&boxed, "java/lang/Integer")? {
                    return Err(Fail::Refuse("armor defense is not an Integer".into()));
                }
                let defense = env.call_method(&boxed, "intValue", "()I", &[])?.i()?;
                // 21..46
                let builder = env
                    .call_static_method(IAM, "builder", format!("()L{IAM_BUILDER};"), &[])?
                    .l()?;
                // `EquipmentSlotGroup.bySlot(type.getSlot())` and `type.getName()`, read from
                // their 26.3 tables rather than through routes the host does not model:
                // `ArmorType.<clinit>` gives each constant its slot and `ldc` name (HELMET HEAD
                // "helmet", CHESTPLATE CHEST "chestplate", LEGGINGS LEGS "leggings", BOOTS FEET
                // "boots", BODY BODY "body"), `getSlot`/`getName` return those fields, and
                // `bySlot`'s switch (`EquipmentSlotGroup$1`'s map) answers the group of the same
                // name. The constant is told by `Enum.name()`, final in `java.lang.Enum`.
                let constant: JString = env
                    .call_method(&armor_type, "name", "()Ljava/lang/String;", &[])?
                    .l()?
                    .into();
                let constant = String::from(env.get_string(&constant)?);
                let (group, literal) = match constant.as_str() {
                    "HELMET" => ("HEAD", "helmet"),
                    "CHESTPLATE" => ("CHEST", "chestplate"),
                    "LEGGINGS" => ("LEGS", "leggings"),
                    "BOOTS" => ("FEET", "boots"),
                    "BODY" => ("BODY", "body"),
                    _ => return Err(Fail::Refuse("unknown armor type".into())),
                };
                let group = env.get_static_field(GROUP, group, GROUP_DESC)?.l()?;
                if group.is_null() {
                    return Err(Fail::Refuse("equipment slot group not initialized".into()));
                }
                // The `ldc` literal is the interned string; `"armor." + name`
                // (StringConcatFactory recipe "armor.\u0001") is a new string either way.
                let name: JObject = env.new_string(literal)?.into();
                let name = env
                    .call_method(&name, "intern", "()Ljava/lang/String;", &[])?
                    .l()?;
                let prefix: JObject = env.new_string("armor.")?.into();
                let text = env
                    .call_method(
                        &prefix,
                        "concat",
                        "(Ljava/lang/String;)Ljava/lang/String;",
                        &[JValue::Object(&name)],
                    )?
                    .l()?;
                let id = env
                    .call_static_method(
                        IDENTIFIER,
                        "withDefaultNamespace",
                        format!("(Ljava/lang/String;){IDENTIFIER_DESC}"),
                        &[JValue::Object(&text)],
                    )?
                    .l()?;
                if counted_total(env)? != before {
                    return counted_answer(env, before);
                }
                let add_value = env
                    .get_static_field(OPERATION, "ADD_VALUE", OPERATION_DESC)?
                    .l()?;
                let toughness = env.get_field(&material, "toughness", "F")?.f()?;
                let knockback = env.get_field(&material, "knockbackResistance", "F")?.f()?;
                // 48..71 ARMOR, 72..98 ARMOR_TOUGHNESS, then 99..105 `fcmpl; ifle`: a NaN or a
                // value <= 0 skips KNOCKBACK_RESISTANCE.
                let rows = [
                    ("ARMOR", f64::from(defense), true),
                    ("ARMOR_TOUGHNESS", f64::from(toughness), true),
                    (
                        "KNOCKBACK_RESISTANCE",
                        f64::from(knockback),
                        knockback > 0.0,
                    ),
                ];
                for (field, amount, present) in rows {
                    if !present {
                        continue;
                    }
                    let holder = env
                        .call_static_method(
                            ATTRIBUTES,
                            format!("$decaf$get${field}"),
                            format!("(){HOLDER_DESC}"),
                            &[],
                        )?
                        .l()?;
                    if counted_total(env)? != before {
                        return counted_answer(env, before);
                    }
                    let modifier = env.new_object(
                        MODIFIER,
                        MODIFIER_CTOR,
                        &[
                            JValue::Object(&id),
                            JValue::Double(amount),
                            JValue::Object(&add_value),
                        ],
                    )?;
                    env.call_method(
                        &builder,
                        "add",
                        ADD3,
                        &[
                            JValue::Object(&holder),
                            JValue::Object(&modifier),
                            JValue::Object(&group),
                        ],
                    )?;
                }
                let built = env
                    .call_method(&builder, "build", format!("()L{IAM};"), &[])?
                    .l()?;
                if counted_total(env)? != before {
                    return counted_answer(env, before);
                }
                Ok(built)
            }
            Self::PassThrough { value } => {
                let empty = env
                    .call_static_method(
                        "java/util/Optional",
                        "empty",
                        "()Ljava/util/Optional;",
                        &[],
                    )?
                    .l()?;
                Ok(env.new_object(
                    FILTERABLE,
                    "(Ljava/lang/Object;Ljava/util/Optional;)V",
                    &[JValue::Object(&value), JValue::Object(&empty)],
                )?)
            }
            Self::BuildFood {
                nutrition,
                saturation_modifier,
                can_always_eat,
            } => {
                let before = counted_total(env)?;
                let saturation = env
                    .call_static_method(
                        FOOD_CONSTANTS,
                        "saturationByModifier",
                        "(IF)F",
                        &[JValue::Int(nutrition), JValue::Float(saturation_modifier)],
                    )?
                    .f()?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse(
                        "FoodConstants.saturationByModifier was counted".into(),
                    ));
                }
                let built = env.new_object(
                    FOOD_PROPERTIES,
                    "(IFZ)V",
                    &[
                        JValue::Int(nutrition),
                        JValue::Float(saturation),
                        JValue::Bool(u8::from(can_always_eat)),
                    ],
                )?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse("FoodProperties record was counted".into()));
                }
                Ok(built)
            }
            Self::FoodToString {
                nutrition,
                saturation,
                can_always_eat,
            } => {
                let sat_text = float_to_string(env, saturation)?;
                let text = format!(
                    "FoodProperties[nutrition={nutrition}, saturation={sat_text}, canAlwaysEat={can_always_eat}]"
                );
                Ok(env.new_string(text)?.into())
            }
            Self::VanillaFoodStatic {
                field,
                nutrition,
                saturation_modifier,
                can_always_eat,
                session,
            } => {
                let before = counted_total(env)?;
                let saturation = env
                    .call_static_method(
                        FOOD_CONSTANTS,
                        "saturationByModifier",
                        "(IF)F",
                        &[JValue::Int(nutrition), JValue::Float(saturation_modifier)],
                    )?
                    .f()?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let made = env.new_object(
                    FOOD_PROPERTIES,
                    "(IFZ)V",
                    &[
                        JValue::Int(nutrition),
                        JValue::Float(saturation),
                        JValue::Bool(u8::from(can_always_eat)),
                    ],
                )?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale vanilla food constant".into()));
                    }
                    if let Some(existing) = state.item_values.foods.get(field) {
                        return Ok(env.new_local_ref(existing.as_obj())?);
                    }
                    state
                        .item_values
                        .foods
                        .insert(field, env.new_global_ref(&made)?);
                    Ok(env.new_local_ref(&made)?)
                })
            }
            Self::NewConsumableBuilder {
                session,
                consume_seconds,
                animation_name,
                sound_field,
                has_consume_particles,
            } => {
                let before = counted_total(env)?;
                let animation = env
                    .get_static_field(ITEM_USE_ANIMATION, animation_name, ITEM_USE_ANIMATION_DESC)?
                    .l()?;
                if animation.is_null() {
                    return Err(Fail::Refuse("ItemUseAnimation not initialized".into()));
                }
                let sound = env
                    .call_static_method(
                        SOUND_EVENTS,
                        format!("$decaf$get${sound_field}"),
                        format!("(){HOLDER_REF_DESC}"),
                        &[],
                    )?
                    .l()?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let effects = env.new_object("java/util/ArrayList", "()V", &[])?;
                // Allocate via the Marker constructor so the private `<init>()` refusal in
                // `bridge/mod.rs` remains active against direct mod reflection while this factory
                // initializes all five 26.3 fields directly.
                let builder = env.new_object(
                    CONSUMABLE_BUILDER_CLASS,
                    "(Ldecaf/rt/Marker;)V",
                    &[JValue::Object(&JObject::null())],
                )?;
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale consumable builder".into()));
                    }
                    let sound_val = state.decode_value(env, &sound, HOLDER_DESC)?;
                    if !matches!(&sound_val, Value::Host(h) if h.is_vanilla_sound_holder()) {
                        return Err(Fail::Refuse("unverified consumable sound".into()));
                    }
                    env.set_field(
                        &builder,
                        "consumeSeconds",
                        "F",
                        JValue::Float(consume_seconds),
                    )?;
                    env.set_field(
                        &builder,
                        "animation",
                        ITEM_USE_ANIMATION_DESC,
                        JValue::Object(&animation),
                    )?;
                    env.set_field(&builder, "sound", HOLDER_DESC, JValue::Object(&sound))?;
                    env.set_field(
                        &builder,
                        "hasConsumeParticles",
                        "Z",
                        JValue::Bool(u8::from(has_consume_particles)),
                    )?;
                    env.set_field(
                        &builder,
                        "onConsumeEffects",
                        "Ljava/util/List;",
                        JValue::Object(&effects),
                    )?;
                    let value = state.backend.java_object(CONSUMABLE_BUILDER_CLASS)?;
                    let id = match state.upcall(
                        env,
                        Upcall::Adopt,
                        &[JValue::Object(&builder).as_jni()],
                    )? {
                        Answer::Long(id) => id,
                        Answer::Object(_) => return Err(Fail::Jni),
                    };
                    state.remember(id, value, true);
                    state.handles.mark_record(id, kind::CONSUMABLE_BUILDER);
                    Ok(env.new_local_ref(&builder)?)
                })
            }
            Self::ConsumableBuilderOnConsume { receiver, effect } => {
                let effects = env
                    .get_field(&receiver, "onConsumeEffects", "Ljava/util/List;")?
                    .l()?;
                if effects.is_null() {
                    return Err(Fail::Refuse(
                        "consumable builder lost its onConsumeEffects".into(),
                    ));
                }
                env.call_method(
                    &effects,
                    "add",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(&effect)],
                )?;
                Ok(receiver)
            }
            Self::ConsumableBuilderSoundAfterConsume { receiver, sound } => {
                let before = counted_total(env)?;
                let effect = env.new_object(
                    PLAY_SOUND_CONSUME_EFFECT,
                    format!("({HOLDER_DESC})V"),
                    &[JValue::Object(&sound)],
                )?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse("PlaySoundConsumeEffect was counted".into()));
                }
                let result = env
                    .call_method(
                        &receiver,
                        "onConsume",
                        format!("({CONSUME_EFFECT_DESC}){CONSUMABLE_BUILDER_DESC}"),
                        &[JValue::Object(&effect)],
                    )?
                    .l()?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse(
                        "Consumable$Builder.onConsume was counted".into(),
                    ));
                }
                Ok(result)
            }
            Self::ConsumableBuilderBuild { receiver } => {
                let consume_seconds = env.get_field(&receiver, "consumeSeconds", "F")?.f()?;
                let animation = env
                    .get_field(&receiver, "animation", ITEM_USE_ANIMATION_DESC)?
                    .l()?;
                let sound = env.get_field(&receiver, "sound", HOLDER_DESC)?.l()?;
                let has_consume_particles =
                    env.get_field(&receiver, "hasConsumeParticles", "Z")?.z()?;
                let effects = env
                    .get_field(&receiver, "onConsumeEffects", "Ljava/util/List;")?
                    .l()?;
                if effects.is_null() {
                    return Err(Fail::Refuse(
                        "consumable builder lost its onConsumeEffects".into(),
                    ));
                }
                let before = counted_total(env)?;
                let built = env.new_object(
                    CONSUMABLE,
                    CONSUMABLE_CTOR,
                    &[
                        JValue::Float(consume_seconds),
                        JValue::Object(&animation),
                        JValue::Object(&sound),
                        JValue::Bool(u8::from(has_consume_particles)),
                        JValue::Object(&effects),
                    ],
                )?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse("Consumable record was counted".into()));
                }
                Ok(built)
            }
            Self::VanillaConsumableStatic { field, session } => {
                let before = counted_total(env)?;
                let builder_sig = format!("(){CONSUMABLE_BUILDER_DESC}");
                let builder = match field {
                    "DEFAULT_FOOD" | "DRIED_KELP" => env
                        .call_static_method(CONSUMABLES, "defaultFood", &builder_sig, &[])?
                        .l()?,
                    "DEFAULT_DRINK" | "OMINOUS_BOTTLE" => env
                        .call_static_method(CONSUMABLES, "defaultDrink", &builder_sig, &[])?
                        .l()?,
                    _ => return Err(Fail::Refuse("unknown Consumables constant".into())),
                };
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let builder = match field {
                    "DRIED_KELP" => env
                        .call_method(
                            &builder,
                            "consumeSeconds",
                            format!("(F){CONSUMABLE_BUILDER_DESC}"),
                            &[JValue::Float(0.8_f32)],
                        )?
                        .l()?,
                    "OMINOUS_BOTTLE" => {
                        let sound = env
                            .call_static_method(
                                SOUND_EVENTS,
                                "$decaf$get$OMINOUS_BOTTLE_DISPOSE",
                                format!("(){HOLDER_REF_DESC}"),
                                &[],
                            )?
                            .l()?;
                        if counted_total(env)? != before {
                            return Err(Fail::Counted);
                        }
                        env.call_method(
                            &builder,
                            "soundAfterConsume",
                            format!("({HOLDER_DESC}){CONSUMABLE_BUILDER_DESC}"),
                            &[JValue::Object(&sound)],
                        )?
                        .l()?
                    }
                    _ => builder,
                };
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let made = env
                    .call_method(&builder, "build", format!("(){CONSUMABLE_DESC}"), &[])?
                    .l()?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale vanilla consumable constant".into()));
                    }
                    if let Some(existing) = state.item_values.consumables.get(field) {
                        return Ok(env.new_local_ref(existing.as_obj())?);
                    }
                    state
                        .item_values
                        .consumables
                        .insert(field, env.new_global_ref(&made)?);
                    Ok(env.new_local_ref(&made)?)
                })
            }
            Self::ConsumableEquals { lhs, rhs } => {
                let before = counted_total(env)?;
                // Match JDK 25 `ObjectMethods.makeEquals` component evaluation order:
                // onConsumeEffects, hasConsumeParticles, sound, animation, consumeSeconds.
                let l_eff = env
                    .get_field(&lhs, "onConsumeEffects", "Ljava/util/List;")?
                    .l()?;
                let r_eff = env
                    .get_field(&rhs, "onConsumeEffects", "Ljava/util/List;")?
                    .l()?;
                let mut eq = objects_equals(env, &l_eff, &r_eff)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                if eq {
                    let l_hcp = env.get_field(&lhs, "hasConsumeParticles", "Z")?.z()?;
                    let r_hcp = env.get_field(&rhs, "hasConsumeParticles", "Z")?.z()?;
                    eq = l_hcp == r_hcp;
                }
                if eq {
                    let l_snd = env.get_field(&lhs, "sound", HOLDER_DESC)?.l()?;
                    let r_snd = env.get_field(&rhs, "sound", HOLDER_DESC)?.l()?;
                    eq = objects_equals(env, &l_snd, &r_snd)?;
                    if counted_total(env)? != before {
                        return Err(Fail::Counted);
                    }
                }
                if eq {
                    let l_anim = env
                        .get_field(&lhs, "animation", ITEM_USE_ANIMATION_DESC)?
                        .l()?;
                    let r_anim = env
                        .get_field(&rhs, "animation", ITEM_USE_ANIMATION_DESC)?
                        .l()?;
                    eq = objects_equals(env, &l_anim, &r_anim)?;
                    if counted_total(env)? != before {
                        return Err(Fail::Counted);
                    }
                }
                if eq {
                    let l_cs = env.get_field(&lhs, "consumeSeconds", "F")?.f()?;
                    let r_cs = env.get_field(&rhs, "consumeSeconds", "F")?.f()?;
                    eq = food_properties::java_float_eq(l_cs, r_cs);
                }
                box_boolean(env, eq)
            }
            Self::ConsumableHashCode { receiver } => {
                let before = counted_total(env)?;
                let cs = env.get_field(&receiver, "consumeSeconds", "F")?.f()?;
                let anim = env
                    .get_field(&receiver, "animation", ITEM_USE_ANIMATION_DESC)?
                    .l()?;
                let snd = env.get_field(&receiver, "sound", HOLDER_DESC)?.l()?;
                let hcp = env.get_field(&receiver, "hasConsumeParticles", "Z")?.z()?;
                let eff = env
                    .get_field(&receiver, "onConsumeEffects", "Ljava/util/List;")?
                    .l()?;
                let anim_h = objects_hash_code(env, &anim)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let snd_h = objects_hash_code(env, &snd)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let eff_h = objects_hash_code(env, &eff)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let hash = food_properties::consumable_hash(cs, anim_h, snd_h, hcp, eff_h);
                box_int(env, hash)
            }
            Self::ConsumableToString { receiver } => {
                let before = counted_total(env)?;
                let cs = env.get_field(&receiver, "consumeSeconds", "F")?.f()?;
                let anim = env
                    .get_field(&receiver, "animation", ITEM_USE_ANIMATION_DESC)?
                    .l()?;
                let snd = env.get_field(&receiver, "sound", HOLDER_DESC)?.l()?;
                let hcp = env.get_field(&receiver, "hasConsumeParticles", "Z")?.z()?;
                let eff = env
                    .get_field(&receiver, "onConsumeEffects", "Ljava/util/List;")?
                    .l()?;
                let cs_s = float_to_string(env, cs)?;
                let anim_s = string_value_of(env, &anim)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let snd_s = string_value_of(env, &snd)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let eff_s = string_value_of(env, &eff)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                let text = format!(
                    "Consumable[consumeSeconds={cs_s}, animation={anim_s}, sound={snd_s}, hasConsumeParticles={hcp}, onConsumeEffects={eff_s}]"
                );
                Ok(env.new_string(text)?.into())
            }
            Self::PlaySoundEquals { lhs, rhs } => {
                let before = counted_total(env)?;
                let l_snd = env.get_field(&lhs, "sound", HOLDER_DESC)?.l()?;
                let r_snd = env.get_field(&rhs, "sound", HOLDER_DESC)?.l()?;
                let eq = objects_equals(env, &l_snd, &r_snd)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                box_boolean(env, eq)
            }
            Self::PlaySoundHashCode { receiver } => {
                let before = counted_total(env)?;
                let snd = env.get_field(&receiver, "sound", HOLDER_DESC)?.l()?;
                let hash = objects_hash_code(env, &snd)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                box_int(env, hash)
            }
            Self::PlaySoundToString { receiver } => {
                let before = counted_total(env)?;
                let snd = env.get_field(&receiver, "sound", HOLDER_DESC)?.l()?;
                let snd_s = string_value_of(env, &snd)?;
                if counted_total(env)? != before {
                    return Err(Fail::Counted);
                }
                Ok(env
                    .new_string(format!("PlaySoundConsumeEffect[sound={snd_s}]"))?
                    .into())
            }
        }
    }
}

fn float_to_string(env: &mut JNIEnv, value: f32) -> Result<String, Fail> {
    let text: JString = env
        .call_static_method(
            "java/lang/Float",
            "toString",
            "(F)Ljava/lang/String;",
            &[JValue::Float(value)],
        )?
        .l()?
        .into();
    Ok(String::from(env.get_string(&text)?))
}

fn string_value_of(env: &mut JNIEnv, value: &JObject) -> Result<String, Fail> {
    let text: JString = env
        .call_static_method(
            "java/lang/String",
            "valueOf",
            "(Ljava/lang/Object;)Ljava/lang/String;",
            &[JValue::Object(value)],
        )?
        .l()?
        .into();
    Ok(String::from(env.get_string(&text)?))
}

fn objects_equals(env: &mut JNIEnv, a: &JObject, b: &JObject) -> Result<bool, Fail> {
    Ok(env
        .call_static_method(
            "java/util/Objects",
            "equals",
            "(Ljava/lang/Object;Ljava/lang/Object;)Z",
            &[JValue::Object(a), JValue::Object(b)],
        )?
        .z()?)
}

fn objects_hash_code(env: &mut JNIEnv, obj: &JObject) -> Result<i32, Fail> {
    Ok(env
        .call_static_method(
            "java/util/Objects",
            "hashCode",
            "(Ljava/lang/Object;)I",
            &[JValue::Object(obj)],
        )?
        .i()?)
}

fn box_boolean<'l>(env: &mut JNIEnv<'l>, value: bool) -> Result<JObject<'l>, Fail> {
    Ok(env
        .call_static_method(
            "java/lang/Boolean",
            "valueOf",
            "(Z)Ljava/lang/Boolean;",
            &[JValue::Bool(u8::from(value))],
        )?
        .l()?)
}

fn box_int<'l>(env: &mut JNIEnv<'l>, value: i32) -> Result<JObject<'l>, Fail> {
    Ok(env
        .call_static_method(
            "java/lang/Integer",
            "valueOf",
            "(I)Ljava/lang/Integer;",
            &[JValue::Int(value)],
        )?
        .l()?)
}

/// Game classes whose 26.3 bytecode `createAttributes`' replay reads directly, besides the
/// records it builds through their own routes: `ArmorType`'s slot/name table and
/// `EquipmentSlotGroup.bySlot`'s switch.
const CREATE_ATTRIBUTES_TABLES: [&str; 3] = [
    ARMOR_TYPE,
    GROUP,
    "net/minecraft/world/entity/EquipmentSlotGroup$1",
];

/// The vanilla `Item` subclasses whose constructors the host declares as `Item.<init>`
/// (`horizon_native_java`'s `ITEM_SUPER_ONLY_SUBCLASSES`).
const SUPER_ONLY_ITEMS: [&str; 3] = [
    "net/minecraft/world/item/SpawnEggItem",
    "net/minecraft/world/item/ArrowItem",
    "net/minecraft/world/item/FoodOnAStickItem",
];

impl State {
    /// Whether a selected game-target mixin names any of `classes` (`GameMixins.targeted`, the
    /// HotSpot launch's own record of Mixin's selection). HotSpot applies none of them, so a
    /// value answered from such a class's 26.3 bytecode might not be the game's: it is counted.
    pub(super) fn mixin_targeted(
        &mut self,
        env: &mut JNIEnv,
        classes: &[&str],
    ) -> Result<bool, Fail> {
        for class in classes {
            let name = env.new_string(class)?;
            let hit = env
                .call_static_method(
                    "decaf/rt/GameMixins",
                    "targeted",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&name)],
                )?
                .z()?;
            if hit {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Refuse `obj` if it is a counted placeholder (`Placeholders.isPlaceholder`: a placeholder
    /// object, or the object of a counted constructor), naming the counted call as every
    /// placeholder use does. Any other object is stored as it is: a record keeps the very object
    /// it was given, so the host's view of it (an unmodelled enum constant decodes as a counted
    /// static read) does not matter, and is not asked for.
    pub(super) fn refuse_placeholder_object(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
        ty: &str,
    ) -> Result<(), Fail> {
        let placeholder = env
            .call_static_method(
                "decaf/rt/Placeholders",
                "isPlaceholder",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(obj)],
            )?
            .z()?;
        if placeholder {
            let value = self.decode_value(env, obj, ty)?;
            Door::Host.refuse_placeholder_arguments(&[value])?;
            return Err(Fail::Refuse("counted placeholder operand".into()));
        }
        Ok(())
    }

    /// The pinned shim classes, checked once per session (`Carriers.isItemValueSurface`).
    fn item_value_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isItemValueSurface", "()Z", &[])?
            .z()?;
        self.item_values.surface = Some(known);
        Ok(known)
    }

    /// The pinned food/consumable shim classes, checked once per session
    /// (`Carriers.isFoodValueSurface`).
    fn food_value_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.food_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isFoodValueSurface", "()Z", &[])?
            .z()?;
        self.item_values.food_surface = Some(known);
        Ok(known)
    }

    fn is_placeholder_object(env: &mut JNIEnv, obj: &JObject) -> Result<bool, Fail> {
        if obj.is_null() {
            return Ok(false);
        }
        Ok(env
            .call_static_method(
                "decaf/rt/Placeholders",
                "isPlaceholder",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(obj)],
            )?
            .z()?)
    }

    fn record_kind_of(&mut self, env: &mut JNIEnv, obj: &JObject, ty: &str) -> Result<u8, Fail> {
        if obj.is_null() {
            return Ok(0);
        }
        let value = self.decode_value(env, obj, ty)?;
        Ok(self
            .handles
            .id(&value)
            .filter(|id| self.handles.java_origin(*id))
            .map_or(0, |id| self.handles.record(id)))
    }

    fn read_food_record(env: &mut JNIEnv, obj: &JObject) -> Result<FoodPropertiesRecord, Fail> {
        Ok(FoodPropertiesRecord {
            nutrition: env.get_field(obj, "nutrition", "I")?.i()?,
            saturation: env.get_field(obj, "saturation", "F")?.f()?,
            can_always_eat: env.get_field(obj, "canAlwaysEat", "Z")?.z()?,
        })
    }

    fn read_consumable_summary(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
    ) -> Result<ConsumableSummary, Fail> {
        let consume_seconds = env.get_field(obj, "consumeSeconds", "F")?.f()?;
        let animation_obj = env
            .get_field(obj, "animation", ITEM_USE_ANIMATION_DESC)?
            .l()?;
        let animation = if animation_obj.is_null() {
            None
        } else {
            let name: JString = env
                .call_method(&animation_obj, "name", "()Ljava/lang/String;", &[])?
                .l()?
                .into();
            Some(String::from(env.get_string(&name)?))
        };
        let sound_obj = env.get_field(obj, "sound", HOLDER_DESC)?.l()?;
        let sound = if sound_obj.is_null() {
            None
        } else {
            let value = self.decode_value(env, &sound_obj, HOLDER_DESC)?;
            food_properties::sound_holder_id(&value)
        };
        let has_consume_particles = env.get_field(obj, "hasConsumeParticles", "Z")?.z()?;
        let effects_obj = env
            .get_field(obj, "onConsumeEffects", "Ljava/util/List;")?
            .l()?;
        // Only query `size()` on an exact `java.util.ArrayList` (pure JDK, cannot re-enter the
        // bridge while `STATE` is borrowed). Custom `List` subclasses leave `effect_count = None`.
        let effect_count = if effects_obj.is_null() {
            None
        } else {
            let cls = env.get_object_class(&effects_obj)?;
            let array_list = env.find_class("java/util/ArrayList")?;
            if env.is_same_object(&cls, &array_list)? {
                let size = env.call_method(&effects_obj, "size", "()I", &[])?.i()?;
                usize::try_from(size).ok()
            } else {
                None
            }
        };
        Ok(ConsumableSummary {
            consume_seconds,
            animation,
            sound,
            has_consume_particles,
            effect_count,
        })
    }

    fn count_food<'l>(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let value = self
            .backend
            .host()
            .count_food_call(&route.member, receiver, &[])
            .map_err(native_fail)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }

    fn food_value_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !matches!(
            owner,
            FOOD_PROPERTIES
                | FOOD_BUILDER
                | FOOD_CONSTANTS
                | FOODS
                | CONSUMABLE
                | CONSUMABLE_BUILDER_CLASS
                | CONSUMABLES
                | PLAY_SOUND_CONSUME_EFFECT
                | ITEM_PROPERTIES
        ) || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        if owner == ITEM_PROPERTIES
            && !(route.kind == RouteKind::Virtual
                && matches!(
                    (name, desc),
                    ("food", ITEM_FOOD_1 | ITEM_FOOD_2) | ("component", ITEM_COMPONENT)
                ))
        {
            return Ok(None);
        }
        if !self.food_value_surface(env)? {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;

        // ---- Static fields (`Foods.*`, `Consumables.DEFAULT_FOOD|DEFAULT_DRINK|DRIED_KELP|OMINOUS_BOTTLE`) ----
        if route.kind == RouteKind::StaticField {
            if !recv.is_null() || arity != 0 {
                return Ok(None);
            }
            if owner == FOODS
                && desc == FOOD_PROPERTIES_DESC
                && self.routes.fact_static_field(FOODS, name, desc)
                && let Some((nutrition, saturation_modifier, can_always_eat)) =
                    food_properties::vanilla_food(name)
            {
                if self
                    .mixin_targeted(env, &[FOODS, FOOD_PROPERTIES, FOOD_BUILDER, FOOD_CONSTANTS])?
                {
                    return Ok(None);
                }
                let field = food_properties::VANILLA_FOODS
                    .iter()
                    .find(|&&(n, _, _, _)| n == name)
                    .unwrap()
                    .0;
                self.backend.host_calls += 1;
                if let Some(cached) = self.item_values.foods.get(field) {
                    return Ok(Some(Produced::GlobalObject(
                        env.new_local_ref(cached.as_obj())?,
                    )));
                }
                return Ok(Some(Produced::ItemValue(Call::VanillaFoodStatic {
                    field,
                    nutrition,
                    saturation_modifier,
                    can_always_eat,
                    session: self.session_id,
                })));
            }
            if owner == CONSUMABLES
                && desc == CONSUMABLE_DESC
                && self.routes.fact_static_field(CONSUMABLES, name, desc)
                && let Some(field) = match name {
                    "DEFAULT_FOOD" => Some("DEFAULT_FOOD"),
                    "DEFAULT_DRINK" => Some("DEFAULT_DRINK"),
                    "DRIED_KELP" => Some("DRIED_KELP"),
                    "OMINOUS_BOTTLE" => Some("OMINOUS_BOTTLE"),
                    _ => None,
                }
            {
                let mut gate = vec![
                    CONSUMABLES,
                    CONSUMABLE,
                    CONSUMABLE_BUILDER_CLASS,
                    ITEM_USE_ANIMATION,
                    SOUND_EVENTS,
                ];
                if field == "OMINOUS_BOTTLE" {
                    gate.push(PLAY_SOUND_CONSUME_EFFECT);
                }
                if self.mixin_targeted(env, &gate)? {
                    return Ok(None);
                }
                self.backend.host_calls += 1;
                if let Some(cached) = self.item_values.consumables.get(field) {
                    return Ok(Some(Produced::GlobalObject(
                        env.new_local_ref(cached.as_obj())?,
                    )));
                }
                return Ok(Some(Produced::ItemValue(Call::VanillaConsumableStatic {
                    field,
                    session: self.session_id,
                })));
            }
            return Ok(None);
        }

        // ---- Static methods (`FoodConstants.saturationByModifier`, `Consumable.builder`, `Consumables.defaultFood|defaultDrink`) ----
        if route.kind == RouteKind::Static {
            if !recv.is_null() {
                return Ok(None);
            }
            if owner == FOOD_CONSTANTS
                && name == "saturationByModifier"
                && desc == "(IF)F"
                && arity == 2
            {
                if self.mixin_targeted(env, &[FOOD_CONSTANTS])? {
                    // Explicit count so StdHost::invoke_static cannot answer it uncounted.
                    return self.count_food(route, None);
                }
                let nutrition = self.record_operand(env, args.unwrap(), 0, "I")?.i()?;
                let modifier = self.record_operand(env, args.unwrap(), 1, "F")?.f()?;
                let sat = food_properties::saturation_by_modifier(nutrition, modifier);
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Value(
                    Value::Float(f64::from(sat)),
                    Arc::clone(&route.result),
                )));
            }
            if owner == CONSUMABLE
                && name == "builder"
                && desc == format!("(){CONSUMABLE_BUILDER_DESC}")
                && arity == 0
            {
                if self.mixin_targeted(
                    env,
                    &[
                        CONSUMABLE,
                        CONSUMABLE_BUILDER_CLASS,
                        ITEM_USE_ANIMATION,
                        SOUND_EVENTS,
                    ],
                )? {
                    return Ok(None);
                }
                self.backend.host_calls += 1;
                return Ok(Some(Produced::ItemValue(Call::NewConsumableBuilder {
                    session: self.session_id,
                    consume_seconds: food_properties::DEFAULT_CONSUME_SECONDS,
                    animation_name: "EAT",
                    sound_field: "GENERIC_EAT",
                    has_consume_particles: true,
                })));
            }
            if owner == CONSUMABLES
                && desc == format!("(){CONSUMABLE_BUILDER_DESC}")
                && arity == 0
                && matches!(name, "defaultFood" | "defaultDrink")
            {
                if self.mixin_targeted(
                    env,
                    &[
                        CONSUMABLES,
                        CONSUMABLE_BUILDER_CLASS,
                        ITEM_USE_ANIMATION,
                        SOUND_EVENTS,
                    ],
                )? {
                    // Explicit count so `food_builder.rs`'s `defaultFood` route cannot answer
                    // uncounted when a selected Mixin targets `Consumables`, `Consumable$Builder`,
                    // `ItemUseAnimation`, or `SoundEvents`.
                    return self.count_food(route, None);
                }
                if self.mixin_targeted(env, &[CONSUMABLE])? {
                    return Ok(None);
                }
                self.backend.host_calls += 1;
                let (animation_name, sound_field, has_consume_particles) = if name == "defaultFood"
                {
                    ("EAT", "GENERIC_EAT", true)
                } else {
                    ("DRINK", "GENERIC_DRINK", false)
                };
                return Ok(Some(Produced::ItemValue(Call::NewConsumableBuilder {
                    session: self.session_id,
                    consume_seconds: food_properties::DEFAULT_CONSUME_SECONDS,
                    animation_name,
                    sound_field,
                    has_consume_particles,
                })));
            }
            return Ok(None);
        }

        // ---- Virtual methods & constructors ----
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, owner)?
        {
            return Ok(None);
        }

        // `Item$Properties#food(...)` and `component(DataComponents.FOOD|CONSUMABLE, ...)`.
        if owner == ITEM_PROPERTIES {
            let args = args.ok_or_else(|| Fail::Refuse("missing Item$Properties args".into()))?;
            if name == "food" && desc == ITEM_FOOD_1 && arity == 1 {
                let food_obj = env.get_object_array_element(args, 0)?;
                if food_obj.is_null() || Self::is_placeholder_object(env, &food_obj)? {
                    return Ok(None);
                }
                if self.record_kind_of(env, &food_obj, FOOD_PROPERTIES_DESC)?
                    != kind::FOOD_PROPERTIES
                {
                    return Ok(None);
                }
                if self.mixin_targeted(
                    env,
                    &[
                        ITEM_PROPERTIES,
                        FOOD_PROPERTIES,
                        CONSUMABLES,
                        CONSUMABLE,
                        CONSUMABLE_BUILDER_CLASS,
                        ITEM_USE_ANIMATION,
                        SOUND_EVENTS,
                    ],
                )? {
                    return self.count_food(route, Some(receiver));
                }
                let fp = Self::read_food_record(env, &food_obj)?;
                let default_c = ConsumableSummary::default_food();
                return match self.backend.host().record_item_food_properties(
                    r,
                    receiver,
                    Some(fp),
                    Some(&default_c),
                ) {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                };
            }
            if name == "food" && desc == ITEM_FOOD_2 && arity == 2 {
                let food_obj = env.get_object_array_element(args, 0)?;
                let consumable_obj = env.get_object_array_element(args, 1)?;
                if food_obj.is_null()
                    || consumable_obj.is_null()
                    || Self::is_placeholder_object(env, &food_obj)?
                    || Self::is_placeholder_object(env, &consumable_obj)?
                {
                    return Ok(None);
                }
                let food_is_ours = self.record_kind_of(env, &food_obj, FOOD_PROPERTIES_DESC)?
                    == kind::FOOD_PROPERTIES;
                let consumable_is_ours =
                    self.record_kind_of(env, &consumable_obj, CONSUMABLE_DESC)? == kind::CONSUMABLE;
                if !food_is_ours && !consumable_is_ours {
                    return Ok(None);
                }
                if self.mixin_targeted(env, &[ITEM_PROPERTIES, FOOD_PROPERTIES, CONSUMABLE])? {
                    return self.count_food(route, Some(receiver));
                }
                let fp = if food_is_ours {
                    Some(Self::read_food_record(env, &food_obj)?)
                } else {
                    None
                };
                let summary = if consumable_is_ours {
                    Some(self.read_consumable_summary(env, &consumable_obj)?)
                } else {
                    None
                };
                return match self.backend.host().record_item_food_properties(
                    r,
                    receiver,
                    fp,
                    summary.as_ref(),
                ) {
                    Some(Ok(_)) => {
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                    }
                    Some(Err(err)) => Err(native_fail(err)),
                    None => Ok(None),
                };
            }
            if name == "component" && desc == ITEM_COMPONENT && arity == 2 {
                let kind_obj = env.get_object_array_element(args, 0)?;
                let val_obj = env.get_object_array_element(args, 1)?;
                if kind_obj.is_null()
                    || val_obj.is_null()
                    || Self::is_placeholder_object(env, &kind_obj)?
                    || Self::is_placeholder_object(env, &val_obj)?
                {
                    return Ok(None);
                }
                let kind_val = self.decode_value(
                    env,
                    &kind_obj,
                    "Lnet/minecraft/core/component/DataComponentType;",
                )?;
                let component_id =
                    food_properties::vanilla_data_component_id(&kind_val).map(str::to_owned);
                match component_id.as_deref() {
                    Some("minecraft:food")
                        if self.record_kind_of(env, &val_obj, FOOD_PROPERTIES_DESC)?
                            == kind::FOOD_PROPERTIES =>
                    {
                        if self.mixin_targeted(env, &[ITEM_PROPERTIES, FOOD_PROPERTIES])? {
                            return self.count_food(route, Some(receiver));
                        }
                        let fp = Self::read_food_record(env, &val_obj)?;
                        return match self.backend.host().record_item_food_component(
                            r,
                            receiver,
                            "minecraft:food",
                            Some(fp),
                            None,
                        ) {
                            Some(Ok(_)) => {
                                self.backend.host_calls += 1;
                                Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                            }
                            Some(Err(err)) => Err(native_fail(err)),
                            None => Ok(None),
                        };
                    }
                    Some("minecraft:consumable")
                        if self.record_kind_of(env, &val_obj, CONSUMABLE_DESC)?
                            == kind::CONSUMABLE =>
                    {
                        if self.mixin_targeted(env, &[ITEM_PROPERTIES, CONSUMABLE])? {
                            return self.count_food(route, Some(receiver));
                        }
                        let summary = self.read_consumable_summary(env, &val_obj)?;
                        return match self.backend.host().record_item_food_component(
                            r,
                            receiver,
                            "minecraft:consumable",
                            None,
                            Some(&summary),
                        ) {
                            Some(Ok(_)) => {
                                self.backend.host_calls += 1;
                                Ok(Some(Produced::GlobalObject(env.new_local_ref(recv)?)))
                            }
                            Some(Err(err)) => Err(native_fail(err)),
                            None => Ok(None),
                        };
                    }
                    _ => return Ok(None),
                }
            }
            return Ok(None);
        }

        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let made = self.handles.record(id);

        // ---- FoodProperties$Builder ----
        if owner == FOOD_BUILDER {
            if self.mixin_targeted(env, &[FOOD_BUILDER])? {
                // Explicit count so `food_builder.rs` cannot answer setters uncounted when a
                // selected Mixin targets `FoodProperties$Builder`.
                return self.count_food(route, Some(receiver));
            }
            if self.mixin_targeted(env, &[FOOD_PROPERTIES, FOOD_CONSTANTS])? {
                return Ok(None);
            }
            let answer = if route.is_constructor {
                if made != 0 || desc != "()V" || arity != 0 {
                    return Ok(None);
                }
                env.set_field(recv, "nutrition", "I", JValue::Int(0))?;
                env.set_field(recv, "saturationModifier", "F", JValue::Float(0.0))?;
                env.set_field(recv, "canAlwaysEat", "Z", JValue::Bool(0))?;
                self.handles.mark_record(id, kind::FOOD_BUILDER);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else if made != kind::FOOD_BUILDER {
                return Ok(None);
            } else if name == "nutrition" && desc == format!("(I){FOOD_BUILDER_DESC}") && arity == 1
            {
                let v = self.record_operand(env, args.unwrap(), 0, "I")?;
                env.set_field(recv, "nutrition", "I", v.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "saturationModifier"
                && desc == format!("(F){FOOD_BUILDER_DESC}")
                && arity == 1
            {
                let v = self.record_operand(env, args.unwrap(), 0, "F")?;
                env.set_field(recv, "saturationModifier", "F", v.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "alwaysEdible"
                && desc == format!("(){FOOD_BUILDER_DESC}")
                && arity == 0
            {
                env.set_field(recv, "canAlwaysEat", "Z", JValue::Bool(1))?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "build" && desc == format!("(){FOOD_PROPERTIES_DESC}") && arity == 0 {
                let nutrition = env.get_field(recv, "nutrition", "I")?.i()?;
                let saturation_modifier = env.get_field(recv, "saturationModifier", "F")?.f()?;
                let can_always_eat = env.get_field(recv, "canAlwaysEat", "Z")?.z()?;
                Produced::ItemValue(Call::BuildFood {
                    nutrition,
                    saturation_modifier,
                    can_always_eat,
                })
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }

        // ---- FoodProperties ----
        if owner == FOOD_PROPERTIES {
            if self.mixin_targeted(env, &[FOOD_PROPERTIES])? {
                return Ok(None);
            }
            let answer = if route.is_constructor {
                if made != 0 || desc != "(IFZ)V" || arity != 3 {
                    return Ok(None);
                }
                let n = self.record_operand(env, args.unwrap(), 0, "I")?;
                let s = self.record_operand(env, args.unwrap(), 1, "F")?;
                let c = self.record_operand(env, args.unwrap(), 2, "Z")?;
                env.set_field(recv, "nutrition", "I", n.borrow())?;
                env.set_field(recv, "saturation", "F", s.borrow())?;
                env.set_field(recv, "canAlwaysEat", "Z", c.borrow())?;
                self.handles.mark_record(id, kind::FOOD_PROPERTIES);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else if made != kind::FOOD_PROPERTIES {
                return Ok(None);
            } else if name == "nutrition" && desc == "()I" && arity == 0 {
                read_field(env, recv, "nutrition", "I", route)?
            } else if name == "saturation" && desc == "()F" && arity == 0 {
                read_field(env, recv, "saturation", "F", route)?
            } else if name == "canAlwaysEat" && desc == "()Z" && arity == 0 {
                read_field(env, recv, "canAlwaysEat", "Z", route)?
            } else if name == "hashCode" && desc == "()I" && arity == 0 {
                let fp = Self::read_food_record(env, recv)?;
                Produced::Value(Value::Int(fp.hash_code()), Arc::clone(&route.result))
            } else if name == "equals" && desc == "(Ljava/lang/Object;)Z" && arity == 1 {
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                if !other.is_null() {
                    self.refuse_placeholder_object(env, &other, "Ljava/lang/Object;")?;
                }
                let equal = if env.is_same_object(recv, &other)? {
                    true
                } else if other.is_null() || !self.is_instance_of(env, &other, FOOD_PROPERTIES)? {
                    false
                } else if self.record_kind_of(env, &other, FOOD_PROPERTIES_DESC)?
                    != kind::FOOD_PROPERTIES
                {
                    return Ok(None);
                } else {
                    let lhs = Self::read_food_record(env, recv)?;
                    let rhs = Self::read_food_record(env, &other)?;
                    lhs.equals(&rhs)
                };
                Produced::Value(Value::Int(i32::from(equal)), Arc::clone(&route.result))
            } else if name == "toString" && desc == "()Ljava/lang/String;" && arity == 0 {
                let fp = Self::read_food_record(env, recv)?;
                Produced::ItemValue(Call::FoodToString {
                    nutrition: fp.nutrition,
                    saturation: fp.saturation,
                    can_always_eat: fp.can_always_eat,
                })
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }

        // ---- Consumable$Builder ----
        if owner == CONSUMABLE_BUILDER_CLASS {
            if self.mixin_targeted(env, &[CONSUMABLE_BUILDER_CLASS])? {
                return self.count_food(route, Some(receiver));
            }
            if self.mixin_targeted(env, &[CONSUMABLE])? {
                return Ok(None);
            }
            if route.is_constructor || made != kind::CONSUMABLE_BUILDER {
                return Ok(None);
            }
            let answer = if name == "consumeSeconds"
                && desc == format!("(F){CONSUMABLE_BUILDER_DESC}")
                && arity == 1
            {
                let v = self.record_operand(env, args.unwrap(), 0, "F")?;
                env.set_field(recv, "consumeSeconds", "F", v.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "animation"
                && desc == format!("({ITEM_USE_ANIMATION_DESC}){CONSUMABLE_BUILDER_DESC}")
                && arity == 1
            {
                let v = self.record_operand(env, args.unwrap(), 0, ITEM_USE_ANIMATION_DESC)?;
                env.set_field(recv, "animation", ITEM_USE_ANIMATION_DESC, v.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "sound"
                && desc == format!("({HOLDER_DESC}){CONSUMABLE_BUILDER_DESC}")
                && arity == 1
            {
                let v = self.record_operand(env, args.unwrap(), 0, HOLDER_DESC)?;
                env.set_field(recv, "sound", HOLDER_DESC, v.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "hasConsumeParticles"
                && desc == format!("(Z){CONSUMABLE_BUILDER_DESC}")
                && arity == 1
            {
                let v = self.record_operand(env, args.unwrap(), 0, "Z")?;
                env.set_field(recv, "hasConsumeParticles", "Z", v.borrow())?;
                Produced::GlobalObject(env.new_local_ref(recv)?)
            } else if name == "onConsume"
                && desc == format!("({CONSUME_EFFECT_DESC}){CONSUMABLE_BUILDER_DESC}")
                && arity == 1
            {
                let effect = self
                    .record_operand(env, args.unwrap(), 0, CONSUME_EFFECT_DESC)?
                    .l()?;
                Produced::ItemValue(Call::ConsumableBuilderOnConsume {
                    receiver: env.new_local_ref(recv)?,
                    effect,
                })
            } else if name == "soundAfterConsume"
                && desc == format!("({HOLDER_DESC}){CONSUMABLE_BUILDER_DESC}")
                && arity == 1
            {
                if self.mixin_targeted(env, &[PLAY_SOUND_CONSUME_EFFECT])? {
                    return Ok(None);
                }
                let sound = self
                    .record_operand(env, args.unwrap(), 0, HOLDER_DESC)?
                    .l()?;
                Produced::ItemValue(Call::ConsumableBuilderSoundAfterConsume {
                    receiver: env.new_local_ref(recv)?,
                    sound,
                })
            } else if name == "build" && desc == format!("(){CONSUMABLE_DESC}") && arity == 0 {
                Produced::ItemValue(Call::ConsumableBuilderBuild {
                    receiver: env.new_local_ref(recv)?,
                })
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }

        // ---- Consumable ----
        if owner == CONSUMABLE {
            if self.mixin_targeted(env, &[CONSUMABLE])? {
                return Ok(None);
            }
            let answer = if route.is_constructor {
                if made != 0 || desc != CONSUMABLE_CTOR || arity != 5 {
                    return Ok(None);
                }
                let cs = self.record_operand(env, args.unwrap(), 0, "F")?;
                let anim = self.record_operand(env, args.unwrap(), 1, ITEM_USE_ANIMATION_DESC)?;
                let snd = self.record_operand(env, args.unwrap(), 2, HOLDER_DESC)?;
                let hcp = self.record_operand(env, args.unwrap(), 3, "Z")?;
                let eff = self.record_operand(env, args.unwrap(), 4, "Ljava/util/List;")?;
                env.set_field(recv, "consumeSeconds", "F", cs.borrow())?;
                env.set_field(recv, "animation", ITEM_USE_ANIMATION_DESC, anim.borrow())?;
                env.set_field(recv, "sound", HOLDER_DESC, snd.borrow())?;
                env.set_field(recv, "hasConsumeParticles", "Z", hcp.borrow())?;
                env.set_field(recv, "onConsumeEffects", "Ljava/util/List;", eff.borrow())?;
                self.handles.mark_record(id, kind::CONSUMABLE);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else if made != kind::CONSUMABLE {
                return Ok(None);
            } else if name == "consumeSeconds" && desc == "()F" && arity == 0 {
                read_field(env, recv, "consumeSeconds", "F", route)?
            } else if name == "animation"
                && desc == format!("(){ITEM_USE_ANIMATION_DESC}")
                && arity == 0
            {
                read_field(env, recv, "animation", ITEM_USE_ANIMATION_DESC, route)?
            } else if name == "sound" && desc == format!("(){HOLDER_DESC}") && arity == 0 {
                read_field(env, recv, "sound", HOLDER_DESC, route)?
            } else if name == "hasConsumeParticles" && desc == "()Z" && arity == 0 {
                read_field(env, recv, "hasConsumeParticles", "Z", route)?
            } else if name == "onConsumeEffects" && desc == "()Ljava/util/List;" && arity == 0 {
                read_field(env, recv, "onConsumeEffects", "Ljava/util/List;", route)?
            } else if name == "consumeTicks" && desc == "()I" && arity == 0 {
                let cs = env.get_field(recv, "consumeSeconds", "F")?.f()?;
                Produced::Value(
                    Value::Int(food_properties::consumable_ticks(cs)),
                    Arc::clone(&route.result),
                )
            } else if name == "shouldEmitParticlesAndSounds" && desc == "(I)Z" && arity == 1 {
                let remaining = self.record_operand(env, args.unwrap(), 0, "I")?.i()?;
                let cs = env.get_field(recv, "consumeSeconds", "F")?.f()?;
                let emit =
                    food_properties::consumable_should_emit_particles_and_sounds(cs, remaining);
                Produced::Value(Value::Int(i32::from(emit)), Arc::clone(&route.result))
            } else if name == "equals" && desc == "(Ljava/lang/Object;)Z" && arity == 1 {
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                if !other.is_null() {
                    self.refuse_placeholder_object(env, &other, "Ljava/lang/Object;")?;
                }
                if env.is_same_object(recv, &other)? {
                    Produced::Value(Value::Int(1), Arc::clone(&route.result))
                } else if other.is_null() || !self.is_instance_of(env, &other, CONSUMABLE)? {
                    Produced::Value(Value::Int(0), Arc::clone(&route.result))
                } else if self.record_kind_of(env, &other, CONSUMABLE_DESC)? != kind::CONSUMABLE {
                    return Ok(None);
                } else {
                    Produced::ItemValue(Call::ConsumableEquals {
                        lhs: env.new_local_ref(recv)?,
                        rhs: other,
                    })
                }
            } else if name == "hashCode" && desc == "()I" && arity == 0 {
                Produced::ItemValue(Call::ConsumableHashCode {
                    receiver: env.new_local_ref(recv)?,
                })
            } else if name == "toString" && desc == "()Ljava/lang/String;" && arity == 0 {
                Produced::ItemValue(Call::ConsumableToString {
                    receiver: env.new_local_ref(recv)?,
                })
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }

        // ---- PlaySoundConsumeEffect ----
        if owner == PLAY_SOUND_CONSUME_EFFECT {
            if self.mixin_targeted(env, &[PLAY_SOUND_CONSUME_EFFECT])? {
                return Ok(None);
            }
            let answer = if route.is_constructor {
                if made != 0 || desc != format!("({HOLDER_DESC})V") || arity != 1 {
                    return Ok(None);
                }
                let snd = self.record_operand(env, args.unwrap(), 0, HOLDER_DESC)?;
                env.set_field(recv, "sound", HOLDER_DESC, snd.borrow())?;
                self.handles
                    .mark_record(id, kind::PLAY_SOUND_CONSUME_EFFECT);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else if made != kind::PLAY_SOUND_CONSUME_EFFECT {
                return Ok(None);
            } else if name == "sound" && desc == format!("(){HOLDER_DESC}") && arity == 0 {
                read_field(env, recv, "sound", HOLDER_DESC, route)?
            } else if name == "equals" && desc == "(Ljava/lang/Object;)Z" && arity == 1 {
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                if !other.is_null() {
                    self.refuse_placeholder_object(env, &other, "Ljava/lang/Object;")?;
                }
                if env.is_same_object(recv, &other)? {
                    Produced::Value(Value::Int(1), Arc::clone(&route.result))
                } else if other.is_null()
                    || !self.is_instance_of(env, &other, PLAY_SOUND_CONSUME_EFFECT)?
                {
                    Produced::Value(Value::Int(0), Arc::clone(&route.result))
                } else if self.record_kind_of(
                    env,
                    &other,
                    &format!("L{PLAY_SOUND_CONSUME_EFFECT};"),
                )? != kind::PLAY_SOUND_CONSUME_EFFECT
                {
                    return Ok(None);
                } else {
                    Produced::ItemValue(Call::PlaySoundEquals {
                        lhs: env.new_local_ref(recv)?,
                        rhs: other,
                    })
                }
            } else if name == "hashCode" && desc == "()I" && arity == 0 {
                Produced::ItemValue(Call::PlaySoundHashCode {
                    receiver: env.new_local_ref(recv)?,
                })
            } else if name == "toString" && desc == "()Ljava/lang/String;" && arity == 0 {
                Produced::ItemValue(Call::PlaySoundToString {
                    receiver: env.new_local_ref(recv)?,
                })
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }

        Ok(None)
    }

    /// One record operand of declared type `ty`, unboxed for a primitive. A reference keeps the
    /// mod's own Java object; a counted placeholder is refused, never stored.
    pub(super) fn record_operand<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        args: &JObjectArray,
        index: i32,
        ty: &str,
    ) -> Result<JValueOwned<'l>, Fail> {
        let arg = env.get_object_array_element(args, index)?;
        let (class, unbox, sig) = match ty {
            "I" => ("java/lang/Integer", "intValue", "()I"),
            "D" => ("java/lang/Double", "doubleValue", "()D"),
            "F" => ("java/lang/Float", "floatValue", "()F"),
            "Z" => ("java/lang/Boolean", "booleanValue", "()Z"),
            _ => {
                if arg.is_null() {
                    return Ok(JValueOwned::Object(arg));
                }
                if !self.is_instance_of(env, &arg, &ty[1..ty.len() - 1])? {
                    return Err(Fail::Refuse("invalid record operand".into()));
                }
                self.refuse_placeholder_object(env, &arg, ty)?;
                return Ok(JValueOwned::Object(arg));
            }
        };
        if arg.is_null() || !self.is_instance_of(env, &arg, class)? {
            return Err(Fail::Refuse("invalid record operand".into()));
        }
        Ok(env.call_method(arg, unbox, sig, &[])?)
    }

    pub(super) fn item_value_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        // The host declares these constructors from their 26.3 bodies; with a selected mixin on
        // the class that body is not known to be the one that runs, so the call is counted.
        if route.is_constructor
            && SUPER_ONLY_ITEMS.contains(&owner)
            && self.mixin_targeted(env, &[owner])?
        {
            return match self.backend.host().count_super_only_item_constructor(r) {
                Some(Ok(value)) => Ok(Some(Produced::Value(value, Arc::clone(&route.result)))),
                Some(Err(error)) => Err(native_fail(error)),
                None => Ok(None),
            };
        }
        if let Some(answer) = self.food_value_answer(env, route, receiver, recv, args)? {
            return Ok(Some(answer));
        }
        if !matches!(
            owner,
            MODIFIER
                | IAM
                | IAM_BUILDER
                | ENTRY
                | DISPLAY
                | DISPLAY_DEFAULT
                | FILTERABLE
                | BOOK
                | ARMOR
                | TOOL_MATERIAL
        ) || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        if owner == ARMOR && r.name != "createAttributes" {
            // equipment.rs owns every other ArmorMaterial member.
            return Ok(None);
        }
        if !self.item_value_surface(env)? {
            return Ok(None);
        }
        // Every class whose bytecode this answer stands for: the owner, the default display
        // that `attributeModifiers()` and the 3-argument entry make, and createAttributes'
        // tables. A selected game-target mixin on any of them leaves the call to the host,
        // which counts it.
        let mut classes = vec![owner];
        if matches!(owner, DISPLAY | ENTRY) {
            classes.extend([DISPLAY, DISPLAY_DEFAULT]);
        }
        if owner == ARMOR {
            classes.extend(CREATE_ATTRIBUTES_TABLES);
        }
        if self.mixin_targeted(env, &classes)? {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        if route.kind == RouteKind::Static {
            if !recv.is_null() {
                return Ok(None);
            }
            let answer = if owner == IAM
                && name == "builder"
                && desc == format!("()L{IAM_BUILDER};")
                && arity == 0
            {
                Produced::ItemValue(Call::NewBuilder)
            } else if owner == DISPLAY
                && name == "attributeModifiers"
                && desc == format!("(){DISPLAY_DESC}")
                && arity == 0
            {
                match &self.item_values.display {
                    Some(display) => Produced::GlobalObject(env.new_local_ref(display.as_obj())?),
                    None => Produced::ItemValue(Call::NewDisplay {
                        session: self.session_id,
                    }),
                }
            } else if owner == FILTERABLE
                && name == "passThrough"
                && desc == format!("(Ljava/lang/Object;){FILTERABLE_DESC}")
                && arity == 1
            {
                let value = self
                    .record_operand(env, args.unwrap(), 0, "Ljava/lang/Object;")?
                    .l()?;
                Produced::ItemValue(Call::PassThrough { value })
            } else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some(answer));
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, owner)?
        {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let made = self.handles.record(id);
        let answer = if owner == ARMOR {
            // createAttributes reads the record's own fields: only one the equipment
            // constructor populated in this generation.
            if desc != format!("(L{ARMOR_TYPE};)L{IAM};")
                || arity != 1
                || !self.handles.equipment(id)
            {
                return Ok(None);
            }
            let armor_type = env.get_object_array_element(args.unwrap(), 0)?;
            if armor_type.is_null() || !self.is_instance_of(env, &armor_type, ARMOR_TYPE)? {
                return Ok(None);
            }
            self.refuse_placeholder_object(env, &armor_type, &format!("L{ARMOR_TYPE};"))?;
            Produced::ItemValue(Call::CreateAttributes {
                material: env.new_local_ref(recv)?,
                armor_type,
            })
        } else if route.is_constructor {
            if made != 0 {
                return Ok(None);
            }
            if owner == IAM_BUILDER && desc == "()V" && arity == 0 {
                Produced::ItemValue(Call::InitBuilder {
                    receiver: env.new_local_ref(recv)?,
                    id,
                    session: self.session_id,
                })
            } else if owner == ENTRY && desc == ENTRY3 && arity == 3 {
                let mut operands = Vec::with_capacity(3);
                for (i, ty) in [HOLDER_DESC, MODIFIER_DESC, GROUP_DESC]
                    .into_iter()
                    .enumerate()
                {
                    operands.push(self.record_operand(env, args.unwrap(), i as i32, ty)?.l()?);
                }
                Produced::ItemValue(Call::DefaultEntry {
                    receiver: env.new_local_ref(recv)?,
                    id,
                    operands,
                    session: self.session_id,
                })
            } else if let Some(record) = RECORDS.iter().find(|record| record.class == owner)
                && desc == ctor(record.fields)
                && arity == record.fields.len()
            {
                let mut values = Vec::with_capacity(arity);
                for (i, &(_, ty)) in record.fields.iter().enumerate() {
                    values.push(self.record_operand(env, args.unwrap(), i as i32, ty)?);
                }
                if owner == BOOK {
                    let generation = values[2].borrow().i()?;
                    if !(0..=3).contains(&generation) {
                        self.backend.host_calls += 1;
                        return Err(Fail::Throw {
                            class: "java/lang/IllegalArgumentException".into(),
                            message: Some(format!(
                                "Generation was {generation}, but must be between 0 and 3"
                            )),
                        });
                    }
                }
                for (&(field, ty), value) in record.fields.iter().zip(&values) {
                    env.set_field(recv, field, ty, value.borrow())?;
                }
                self.handles.mark_record(id, record.kind);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            } else {
                return Ok(None);
            }
        } else if made == kind::BUILDER && owner == IAM_BUILDER {
            if name == "add" && (desc == ADD3 && arity == 3 || desc == ADD4 && arity == 4) {
                let mut operands = Vec::with_capacity(arity);
                for i in 0..arity {
                    operands.push(env.get_object_array_element(args.unwrap(), i as i32)?);
                }
                let entry = if arity == 3 { ENTRY3 } else { ENTRY4 };
                Produced::ItemValue(Call::Add {
                    receiver: env.new_local_ref(recv)?,
                    entry,
                    operands,
                })
            } else if name == "build" && desc == format!("()L{IAM};") && arity == 0 {
                Produced::ItemValue(Call::Build {
                    receiver: env.new_local_ref(recv)?,
                })
            } else {
                return Ok(None);
            }
        } else if let Some(record) = RECORDS
            .iter()
            .find(|record| record.class == owner && record.kind == made)
            && arity == 0
            && let Some(&(field, ty)) = record
                .fields
                .iter()
                .find(|&&(field, ty)| field == name && desc == format!("(){ty}"))
        {
            read_field(env, recv, field, ty, route)?
        } else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}

const ENTRY4: &str = "(Lnet/minecraft/core/Holder;Lnet/minecraft/world/entity/ai/attributes/AttributeModifier;Lnet/minecraft/world/entity/EquipmentSlotGroup;Lnet/minecraft/world/item/component/ItemAttributeModifiers$Display;)V";

/// A record component read back from the JVM field: the stored reference itself, or the
/// primitive as the host's value.
pub(super) fn read_field<'l>(
    env: &mut JNIEnv<'l>,
    recv: &JObject,
    field: &str,
    ty: &str,
    route: &Route,
) -> Result<Produced<'l>, Fail> {
    let v = env.get_field(recv, field, ty)?;
    Ok(if ty.starts_with('L') {
        Produced::GlobalObject(v.l()?)
    } else {
        let value = match ty {
            "I" => Value::Int(v.i()?),
            "Z" => Value::Int(i32::from(v.z()?)),
            "F" => Value::Float(f64::from(v.f()?)),
            "D" => Value::Float(v.d()?),
            _ => return Err(Fail::Refuse("unsupported record component".into())),
        };
        Produced::Value(value, Arc::clone(&route.result))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Direct bridge test (pinned Fabric shims) verifying `Item$Properties#food(...)` recording
    /// before and after `counted_numeric_answered`, placeholder refusal in `equals`, and
    /// `GameMixins.markTargeted` gating across every food/consumable class.
    #[test]
    fn w2d_food_properties_honesty_and_mixin_guards() {
        let Some(shims_dir) = std::env::var_os("DECAF_MODMETA_SHIMS").map(PathBuf::from) else {
            return;
        };
        if std::env::var_os("DECAF_SCAN_LIBS_CP").is_none() {
            return;
        }
        // Run in a fresh child process so this unit test gets its own embedded JVM cleanly.
        if std::env::var_os("DECAF_W2D_TEST_CHILD").is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "bridge::item_values::tests::w2d_food_properties_honesty_and_mixin_guards",
                    "--nocapture",
                ])
                .env("DECAF_W2D_TEST_CHILD", "1")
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

        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let out = std::env::temp_dir().join(format!("decaf-w2d-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let mut sources = Vec::new();
        fn walk_rt(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    if p.ends_with("mixin/impl")
                        || p.ends_with("logging/impl")
                        || p.ends_with("fixtures")
                    {
                        continue;
                    }
                    walk_rt(&p, out);
                } else if p.extension().is_some_and(|e| e == "java") {
                    out.push(p);
                }
            }
        }
        walk_rt(&crate_dir.join("java/decaf/rt"), &mut sources);
        let compile_cp = std::env::join_paths(std::iter::once(shims_dir.join("shims.jar")).chain(
            std::env::split_paths(&std::env::var_os("DECAF_SCAN_LIBS_CP").unwrap()),
        ))
        .unwrap();
        let compiled = std::process::Command::new("javac")
            .args(["--release", "25", "-cp"])
            .arg(&compile_cp)
            .arg("-d")
            .arg(&out)
            .args(&sources)
            .output()
            .unwrap();
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let run_cp = std::env::join_paths(
            [out.clone(), shims_dir.join("shims.jar")]
                .into_iter()
                .chain(std::env::split_paths(
                    &std::env::var_os("DECAF_SCAN_LIBS_CP").unwrap(),
                )),
        )
        .unwrap();
        let config = crate::vm::VmConfig::from_env(&run_cp.to_string_lossy()).unwrap();
        let vm = crate::vm::Vm::create(&config).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();

        scope(&mut env, |env| {
            let facts = Facts::read(shims_dir.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);

            // 1. Clean Item$Properties.food(fp) records exact foodProperties + consumableProperties.
            let fb = env
                .new_object(FOOD_BUILDER, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            env.call_method(&fb, "nutrition", format!("(I){FOOD_BUILDER_DESC}"), &[JValue::Int(6)])
                .map_err(|_| crate::java_error(env))?;
            env.call_method(
                &fb,
                "saturationModifier",
                format!("(F){FOOD_BUILDER_DESC}"),
                &[JValue::Float(0.8)],
            )
            .map_err(|_| crate::java_error(env))?;
            env.call_method(&fb, "alwaysEdible", format!("(){FOOD_BUILDER_DESC}"), &[])
                .map_err(|_| crate::java_error(env))?;
            let fp = env
                .call_method(&fb, "build", format!("(){FOOD_PROPERTIES_DESC}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;

            let props1 = env
                .new_object(ITEM_PROPERTIES, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let ret1 = env
                .call_method(&props1, "food", ITEM_FOOD_1, &[JValue::Object(&fp)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&props1, &ret1).unwrap());

            with(|s| {
                assert_eq!(s.unknown_count(), 0);
                let val = s.decode_value(env, &props1, "Ljava/lang/Object;").unwrap();
                let Value::Host(h) = &val else { panic!() };
                let map = s.backend.host().item_properties(h.key()).unwrap();
                assert_eq!(
                    map.get(food_properties::FOOD_SETTING).map(String::as_str),
                    Some("nutrition=6,saturation=0x4119999a,canAlwaysEat=true")
                );
                assert_eq!(
                    map.get(food_properties::CONSUMABLE_SETTING)
                        .map(String::as_str),
                    Some(
                        "consumeSeconds=0x3fcccccd,animation=EAT,sound=minecraft:entity.generic.eat,hasConsumeParticles=true,effects=0"
                    )
                );
            });

            // 2. Placeholder refusal in FoodProperties.equals(placeholder).
            let unknown = with(|s| {
                let call = MethodRef {
                    owner: "demo/Unmodelled".into(),
                    name: "getFood".into(),
                    descriptor: format!("(){FOOD_PROPERTIES_DESC}"),
                };
                s.backend.host().count_food_call(&call, None, &[]).unwrap()
            });
            let placeholder =
                retrying(env, |s, env| s.encode_value(env, unknown.clone(), FOOD_PROPERTIES_DESC))
                    .unwrap();
            assert!(
                env.call_method(
                    &fp,
                    "equals",
                    "(Ljava/lang/Object;)Z",
                    &[JValue::Object(&placeholder)]
                )
                .is_err()
            );
            let err = crate::java_error(env);
            assert!(err.contains("demo/Unmodelled#getFood"), "{err}");

            // 3. `counted_numeric_answered` rule: once a counted numeric call has answered,
            // recording into Item$Properties MUST write `?`, never unproven numbers!
            with(|s| {
                let numeric_call = MethodRef {
                    owner: "demo/Unmodelled".into(),
                    name: "roll".into(),
                    descriptor: "()I".into(),
                };
                let _ = s
                    .backend
                    .host()
                    .count_food_call(&numeric_call, None, &[])
                    .unwrap();
                assert!(s.backend.host().counted_numeric_answered());
            });
            let props2 = env
                .new_object(ITEM_PROPERTIES, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let cb = env
                .call_static_method(
                    CONSUMABLES,
                    "defaultDrink",
                    format!("(){CONSUMABLE_BUILDER_DESC}"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let consumable = env
                .call_method(&cb, "build", format!("(){CONSUMABLE_DESC}"), &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let ret2 = env
                .call_method(
                    &props2,
                    "food",
                    ITEM_FOOD_2,
                    &[JValue::Object(&fp), JValue::Object(&consumable)],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(env.is_same_object(&props2, &ret2).unwrap());
            with(|s| {
                let val = s.decode_value(env, &props2, "Ljava/lang/Object;").unwrap();
                let Value::Host(h) = &val else { panic!() };
                let map = s.backend.host().item_properties(h.key()).unwrap();
                assert_eq!(
                    map.get(food_properties::FOOD_SETTING).map(String::as_str),
                    Some(food_properties::FOOD_UNKNOWN)
                );
                assert_eq!(
                    map.get(food_properties::CONSUMABLE_SETTING)
                        .map(String::as_str),
                    Some(food_properties::CONSUMABLE_UNKNOWN)
                );
            });

            // 4. Mixin gate: targeting FoodConstants counts saturationByModifier (even though
            // StdHost::invoke_static models it!).
            let mark = |env: &mut JNIEnv, class: &str| {
                let s = env.new_string(class).unwrap();
                env.call_static_method(
                    "decaf/rt/GameMixins",
                    "markTargeted",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&s)],
                )
                .unwrap();
            };
            let before = with(|s| s.unknown_count());
            mark(env, "net.minecraft.world.food.FoodConstants");
            let _ = env
                .call_static_method(
                    FOOD_CONSTANTS,
                    "saturationByModifier",
                    "(IF)F",
                    &[JValue::Int(4), JValue::Float(0.3)],
                )
                .map_err(|_| crate::java_error(env))?;
            assert_eq!(with(|s| s.unknown_count()), before + 1);

            // 5. Mixin gate: targeting Item$Properties counts Item$Properties#food(fp) and returns
            // a placeholder instead of recording cleanly.
            let before = with(|s| s.unknown_count());
            mark(env, "net.minecraft.world.item.Item$Properties");
            let props3 = env
                .new_object(ITEM_PROPERTIES, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let res3 = env
                .call_method(&props3, "food", ITEM_FOOD_1, &[JValue::Object(&fp)])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            assert!(State::is_placeholder_object(env, &res3).unwrap());
            assert_eq!(with(|s| s.unknown_count()), before + 1);
            Ok(())
        })
        .unwrap();

        attachment.detach().unwrap();
        // SAFETY: session closed and owner detached.
        unsafe { vm.destroy() }.unwrap();
        let _ = std::fs::remove_dir_all(&out);
    }
}
