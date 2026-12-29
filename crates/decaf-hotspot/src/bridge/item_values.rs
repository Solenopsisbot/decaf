//! JVM-owned 26.3 item values (wave 1220 P4): `AttributeModifier`, `ItemAttributeModifiers` with
//! its builder, entries and default display, `ArmorMaterial.createAttributes`,
//! `Filterable.passThrough`, `WrittenBookContent`, a mod's own `ToolMaterial`, and a `CookingFuel`
//! made from a constant burn time and a named speed (`ResolvableFloat.fromKey`).
//!
//! Every class here is a record (or, for the builder, a class with one Guava field) whose 26.3
//! canonical constructor is `Record.<init>` followed by straight field stores (`javap -c -p` of the
//! pinned `server-26.3.jar`; `WrittenBookContent` first checks `0 <= generation <= 3`). So the
//! JVM object keeps the mod's own references in its real fields, exactly as the game does, and
//! the accessors read them back: identity, `null`s and the mod's mutable collections included.
//! Library work (Guava's `ImmutableList.Builder`, `Optional.empty`) is the real library, run
//! with the state released. Calls that the game makes through other members
//! (`Display.attributeModifiers()`, `Attributes.ARMOR`, `ArmorType.getSlot`, the record
//! constructors themselves) go back through their own shim routes, so each is answered or
//! counted by its own model. A counted placeholder never lands in a record field: the
//! constructors refuse one, as `equipment.rs` does.
//!
//! `equals`, `hashCode`, `toString` and every method not listed here stay with the host, which
//! counts them for these Java-origin receivers.
use super::*;
use jni::objects::{GlobalRef, JValueOwned};

#[cfg(test)]
mod farmers_delight;

// The SDK mirror excludes crate test modules, even in its own tests. Install the
// observer only for the real-jar test on the thread dispatching its entrypoints.
#[cfg(test)]
type ListObserver = fn(&mut JNIEnv, Option<&JObject>) -> Result<(), Fail>;
#[cfg(test)]
thread_local! {
    static OBSERVER: std::cell::Cell<Option<ListObserver>> = const { std::cell::Cell::new(None) };
}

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
pub(super) const TOOL_MATERIAL: &str = "net/minecraft/world/item/ToolMaterial";
const TAG_KEY_DESC: &str = "Lnet/minecraft/tags/TagKey;";
const ARMOR: &str = "net/minecraft/world/item/equipment/ArmorMaterial";
const FUEL: &str = "net/minecraft/world/item/component/CookingFuel";
const INT_CONSTANT: &str =
    "net/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt$Constant";
const FLOATS: &str =
    "net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat";
const FLOAT_REFERENCE: &str =
    "net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat$Reference";
const ARMOR_TYPE: &str = "net/minecraft/world/item/equipment/ArmorType";
const GROUP: &str = "net/minecraft/world/entity/EquipmentSlotGroup";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";

const HOLDER_DESC: &str = "Lnet/minecraft/core/Holder;";
const MODIFIER_DESC: &str = "Lnet/minecraft/world/entity/ai/attributes/AttributeModifier;";
const OPERATION_DESC: &str =
    "Lnet/minecraft/world/entity/ai/attributes/AttributeModifier$Operation;";
const GROUP_DESC: &str = "Lnet/minecraft/world/entity/EquipmentSlotGroup;";
const DISPLAY_DESC: &str = "Lnet/minecraft/world/item/component/ItemAttributeModifiers$Display;";
const LIST_BUILDER_DESC: &str = "Lcom/google/common/collect/ImmutableList$Builder;";
const IDENTIFIER_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const FILTERABLE_DESC: &str = "Lnet/minecraft/server/network/Filterable;";
const KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";
const INTS_DESC: &str =
    "Lnet/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt;";
const FLOATS_DESC: &str =
    "Lnet/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat;";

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
    /// `player_identity.rs`'s `NameAndId`.
    pub(in super::super) const NAME_AND_ID: u8 = 10;
    pub(in super::super) const INT_CONSTANT: u8 = 11;
    pub(in super::super) const FLOAT_REFERENCE: u8 = 12;
    pub(in super::super) const FUEL: u8 = 13;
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
    // (`tool_material.rs`) that cross as the exact shim, their fields unset: every accessor is
    // routed to the host. They never reach this constructor; `applyToolProperties` and
    // `applySwordProperties` stay with the host, which counts them for a mod's material. The
    // tool helpers of `Item.Properties` read it through `offer_tool_material`.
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
    // The three records behind `new CookingFuel(new ResolvableInt.Constant(ticks),
    // ResolvableFloat.fromKey(key))`. `CookingFuel` has a second constructor, over two keys: it and
    // the unused `ResolvableInt.Reference` and `ResolvableFloat.Constant` stay with the host.
    // `get(LootContext, float)` does too: a reference asks the loot registries.
    Record {
        class: INT_CONSTANT,
        kind: kind::INT_CONSTANT,
        fields: &[("value", "I")],
    },
    Record {
        class: FLOAT_REFERENCE,
        kind: kind::FLOAT_REFERENCE,
        fields: &[("key", KEY_DESC)],
    },
    Record {
        class: FUEL,
        kind: kind::FUEL,
        fields: &[("burnTime", INTS_DESC), ("speedMultiplier", FLOATS_DESC)],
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
/// `entity_surface`, `identity_surface`, `holder_surface` and `poi_surface` are the pinned-surface
/// checks of `entity_data.rs`, `player_identity.rs`, `holder_references.rs` and `poi_types.rs`, kept here so the session has one field for all.
#[derive(Default)]
pub(super) struct Session {
    surface: Option<bool>,
    /// The pinned-surface check of the `CookingFuel` records, apart from `surface` so that one
    /// launch's change to either leaves the other answered.
    fuel_surface: Option<bool>,
    display: Option<GlobalRef>,
    pub(super) entity_surface: Option<bool>,
    /// The pinned-surface check of `forValueType` in `entity_data.rs`.
    pub(super) value_serializer_surface: Option<bool>,
    pub(super) identity_surface: Option<bool>,
    pub(super) holder_surface: Option<bool>,
    pub(super) poi_surface: Option<bool>,
    /// The pinned-surface check of `saved_data_flags.rs`.
    pub(super) saved_data_flag_surface: Option<bool>,
    /// The pinned-surface check of `saved_data_types.rs`.
    pub(super) saved_data_surface: Option<bool>,
    /// The pinned-surface check of `attribute_builders.rs`.
    pub(super) attribute_surface: Option<bool>,
    /// The pinned-surface check of `registration_lookup.rs`.
    pub(super) lookup_surface: Option<bool>,
    /// The pinned-surface check of `state_predicates.rs`.
    pub(super) predicate_surface: Option<bool>,
    /// The pinned-surface check of `entity_type_matchers.rs`.
    pub(super) entity_type_test_surface: Option<bool>,
    /// A Mixin's handler has run in `createLivingAttributes()`, so its class is initialized.
    pub(super) attribute_handler_ran: bool,
    /// The entries mods wrote to `PoiTypes.TYPE_BY_STATE`, by the state's handle (`poi_types.rs`).
    pub(super) poi_map: HashMap<i64, super::poi_types::Entry>,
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
        id: i64,
        entry: &'static str,
        operands: Vec<JObject<'l>>,
    },
    /// `Builder.build()`: `new ItemAttributeModifiers(entries.build())`. `whole`: the mod's code
    /// shows every `add` ([`State::list_whole`]).
    Build { receiver: JObject<'l>, whole: bool },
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
    /// `ResolvableFloat.fromKey(key)`: `new ResolvableFloat.Reference(key)` (offsets 0..8).
    FloatFromKey { key: JObject<'l> },
    /// `Player.nameAndId()`: `new NameAndId(gameProfile)` (`player_identity.rs`).
    NameAndId {
        uuid: JObject<'l>,
        name: JObject<'l>,
    },
}

/// The host's counted-call total, read with the state borrowed.
pub(super) fn counted_total(env: &mut JNIEnv) -> Result<usize, Fail> {
    retrying(env, |state, _| {
        Ok(state.backend.host().unknown_host_call_count())
    })
}

/// `Builder.add`'s `entries.add(new Entry(...))`.
fn add_entry(
    env: &mut JNIEnv,
    builder: &JObject,
    entry: &str,
    operands: &[JObject],
) -> Result<(), Fail> {
    let args: Vec<_> = operands.iter().map(JValue::Object).collect();
    // The entry's own constructor route answers or refuses its operands; a counted one would
    // leave a field-less entry in the list.
    let before = counted_total(env)?;
    let made = env.new_object(ENTRY, entry, &args)?;
    if counted_total(env)? != before {
        return Err(Fail::Refuse("attribute modifier entry was counted".into()));
    }
    let entries = env.get_field(builder, "entries", LIST_BUILDER_DESC)?.l()?;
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
    Ok(())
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
            Self::NewBuilder => {
                #[cfg(test)]
                if let Some(observe) = OBSERVER.get() {
                    observe(env, None)?;
                }
                Ok(env.new_object(IAM_BUILDER, "()V", &[])?)
            }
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
                id,
                entry,
                operands,
            } => {
                let added = add_entry(env, &receiver, entry, &operands);
                if added.is_err() {
                    // A mod that catches the refusal must not build a list without this entry.
                    // A Java exception may be pending, so this makes no JNI call.
                    access(|state| {
                        state.handles.mark_record(id, 0);
                        Ok(())
                    })?;
                }
                added.map(|()| receiver)
            }
            Self::Build { receiver, whole } => {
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
                if whole {
                    retrying(env, |state, env| {
                        if let Some(id) = state.made_record(env, &built, IAM, kind::IAM)? {
                            state.handles.mark_known_numbers(id);
                        }
                        Ok(())
                    })?;
                }
                #[cfg(test)]
                if let Some(observe) = OBSERVER.get() {
                    observe(env, Some(&built))?;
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
            Self::FloatFromKey { key } => {
                let before = counted_total(env)?;
                let made = env.new_object(
                    FLOAT_REFERENCE,
                    format!("({KEY_DESC})V"),
                    &[JValue::Object(&key)],
                )?;
                if counted_total(env)? != before {
                    return Err(Fail::Refuse("float provider reference was counted".into()));
                }
                Ok(made)
            }
            Self::NameAndId { uuid, name } => player_identity::new_name_and_id(env, uuid, name),
        }
    }
}

/// Game classes whose 26.3 bytecode `createAttributes`' replay reads directly, besides the
/// records it builds through their own routes: `ArmorType`'s slot/name table and
/// `EquipmentSlotGroup.bySlot`'s switch.
const CREATE_ATTRIBUTES_TABLES: [&str; 3] = [
    ARMOR_TYPE,
    GROUP,
    "net/minecraft/world/entity/EquipmentSlotGroup$1",
];

/// The game classes whose 26.3 bytecode [`State::known_attribute_list`] reads a list through.
#[cfg_attr(not(test), allow(dead_code))]
const ATTRIBUTE_LIST_CLASSES: [&str; 8] = [
    IAM,
    IAM_BUILDER,
    ENTRY,
    MODIFIER,
    OPERATION,
    DISPLAY,
    DISPLAY_DEFAULT,
    GROUP,
];

use horizon_native_java::ItemAttributeModifier as KnownAttribute;

/// The other game classes whose 26.3 bytecode a tool helper's recorded components stand for
/// (`horizon_native_java`'s `tool_inputs.rs`), besides `Item.Properties` itself, whose hooked
/// answers the dispatch notes.
const TOOL_COMPONENT_CLASSES: [&str; 7] = [
    TOOL_MATERIAL,
    IAM,
    MODIFIER,
    "net/minecraft/world/item/component/Tool",
    "net/minecraft/world/item/component/Weapon",
    "net/minecraft/world/item/enchantment/Enchantable",
    "net/minecraft/world/item/enchantment/Repairable",
];

const ITEM: &str = "net/minecraft/world/item/Item";
const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";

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

    /// The pinned shim classes of the `CookingFuel` records (`Carriers.isCookingFuelSurface`),
    /// checked once per session.
    fn cooking_fuel_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.fuel_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isCookingFuelSurface", "()Z", &[])?
            .z()?;
        self.item_values.fuel_surface = Some(known);
        Ok(known)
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

    /// Whether no number of this call of `r` may come from a counted call: none was answered yet
    /// in the session, or the mod's code pushes them as constants (`decaf.rt.ToolNumbers`).
    fn tool_numbers_known(
        &mut self,
        env: &mut JNIEnv,
        r: &MethodRef,
        raw: &JObjectArray,
    ) -> Result<bool, Fail> {
        if !self.backend.host().is_counted_numeric_answered() {
            return Ok(true);
        }
        let owner = env.new_string(&r.owner)?;
        let name = env.new_string(&r.name)?;
        let descriptor = env.new_string(&r.descriptor)?;
        let known = env
            .call_static_method(
                "decaf/rt/ToolNumbers",
                "verified",
                "([Ljava/lang/Object;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
                &[
                    JValue::Object(raw),
                    JValue::Object(&owner),
                    JValue::Object(&name),
                    JValue::Object(&descriptor),
                ],
            )?
            .z()?;
        env.delete_local_ref(owner)?;
        env.delete_local_ref(name)?;
        env.delete_local_ref(descriptor)?;
        Ok(known)
    }

    /// Whether the `amount` of the `new AttributeModifier(..)` being answered, with `raw`, comes
    /// from no counted call: none has answered a number in the session, or the mod's code pushes
    /// it as a constant, or it is a constant plus the bonus of the vanilla `ToolMaterial` that a
    /// mod's `static final` field is given by name (`decaf.rt.AttributeNumbers`). The object in the
    /// field must be the constant of that name, and the sum, made again here from the host's own
    /// bonus, must be the amount that arrived, bit for bit.
    fn modifier_amount_known(
        &mut self,
        env: &mut JNIEnv,
        raw: &JObjectArray,
        amount: f64,
    ) -> Result<bool, Fail> {
        if !self.backend.host().is_counted_numeric_answered() {
            return Ok(true);
        }
        let shown = env
            .call_static_method(
                "decaf/rt/AttributeNumbers",
                "evidence",
                "([Ljava/lang/Object;)[Ljava/lang/Object;",
                &[JValue::Object(raw)],
            )?
            .l()?;
        if shown.is_null() {
            return Ok(false);
        }
        let shown = JObjectArray::from(shown);
        if env.get_array_length(&shown)? == 1 {
            return Ok(true);
        }
        let constant = env.get_object_array_element(&shown, 0)?;
        let constant = env.call_method(&constant, "floatValue", "()F", &[])?.f()?;
        // The mod's own read of the field has initialized its class.
        let class = JClass::from(env.get_object_array_element(&shown, 1)?);
        let field = JString::from(env.get_object_array_element(&shown, 2)?);
        let field = String::from(env.get_string(&field)?);
        let name = JString::from(env.get_object_array_element(&shown, 3)?);
        let name = String::from(env.get_string(&name)?);
        let ty = format!("L{TOOL_MATERIAL};");
        let material = env.get_static_field(&class, field, &ty)?.l()?;
        let Value::Host(material) = self.decode_value(env, &material, &ty)? else {
            return Ok(false);
        };
        Ok(self
            .backend
            .host()
            .tool_material_constant_attack_bonus(&material, &name)
            .is_some_and(|bonus| f64::from(constant + bonus).to_bits() == amount.to_bits()))
    }

    /// Whether the mod's code shows every `add` of the list whose `build()` is being answered
    /// (`decaf.rt.AttributeNumbers`). Not asked while no counted call has answered a number or a
    /// boolean: the record's constructor marks such a list.
    fn list_whole(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        Ok(self.backend.host().is_counted_numeric_answered()
            && env
                .call_static_method("decaf/rt/AttributeNumbers", "built", "()Z", &[])?
                .z()?)
    }

    /// Pass one builder its complete list for the next dispatch. An absent offer
    /// still lets the setter withdraw an earlier list. Neither case changes counts.
    pub(super) fn offer_item_attributes(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<(), Fail> {
        if route.kind != RouteKind::Virtual || !StdHost::takes_item_attributes(&route.member) {
            return Ok(());
        }
        let (Some(receiver), Some(raw), [value]) = (receiver, raw, args) else {
            return Ok(());
        };
        if !java_allocated(receiver) || raw.is_null() || env.get_array_length(raw)? != 1 {
            return Ok(());
        }
        let list = env.get_object_array_element(raw, 0)?;
        if !list.is_null()
            && (!self.backend.host().is_counted_numeric_answered()
                || env
                    .call_static_method("decaf/rt/AttributeNumbers", "submitted", "()Z", &[])?
                    .z()?)
            && let Some(entries) = self.known_attribute_list(env, &list)?
        {
            self.backend
                .host()
                .offer_item_attributes(&route.member, receiver, value, &entries);
        }
        Ok(())
    }

    /// The entries of `list`, an `ItemAttributeModifiers` these models built, in order, when every
    /// part of every one is known, and so is that no counted answer left one out
    /// ([`Self::list_whole`]). `None` otherwise: never a shorter list. An empty list is `Some` of
    /// none. It reads fields, so it runs no code of a mod and counts nothing.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn known_attribute_list(
        &mut self,
        env: &mut JNIEnv,
        list: &JObject,
    ) -> Result<Option<Vec<KnownAttribute>>, Fail> {
        if !self.pinned_fabric_surface()
            || !self.item_value_surface(env)?
            || !block_entities::selection_complete(env)
            || self.mixin_targeted(env, &ATTRIBUTE_LIST_CLASSES)?
            || !self
                .made_record(env, list, IAM, kind::IAM)?
                .is_some_and(|id| self.handles.known_numbers(id))
        {
            return Ok(None);
        }
        let entries = env.get_field(list, "modifiers", "Ljava/util/List;")?.l()?;
        // The record's constructor takes any list, and a mod's own would run its code here.
        if entries.is_null()
            || !(self.is_instance_of(
                env,
                &entries,
                "com/google/common/collect/RegularImmutableList",
            )? || self.is_instance_of(
                env,
                &entries,
                "com/google/common/collect/SingletonImmutableList",
            )?)
        {
            return Ok(None);
        }
        let size = env.call_method(&entries, "size", "()I", &[])?.i()?;
        if !(0..=KnownAttribute::MAX_ENTRIES).contains(&size) {
            return Ok(None);
        }
        let mut known = Vec::with_capacity(size as usize);
        for index in 0..size {
            let Some(entry) = env.with_local_frame(32, |env| {
                let entry = env
                    .call_method(
                        &entries,
                        "get",
                        "(I)Ljava/lang/Object;",
                        &[JValue::Int(index)],
                    )?
                    .l()?;
                self.known_attribute(env, &entry)
            })?
            else {
                return Ok(None);
            };
            known.push(entry);
        }
        Ok(Some(known))
    }

    /// One entry of [`Self::known_attribute_list`].
    #[cfg_attr(not(test), allow(dead_code))]
    fn known_attribute(
        &mut self,
        env: &mut JNIEnv,
        entry: &JObject,
    ) -> Result<Option<KnownAttribute>, Fail> {
        if self.made_record(env, entry, ENTRY, kind::ENTRY)?.is_none() {
            return Ok(None);
        }
        let display = env.get_field(entry, "display", DISPLAY_DESC)?.l()?;
        let default = match &self.item_values.display {
            Some(shared) => env.is_same_object(&display, shared.as_obj())?,
            None => false,
        };
        let modifier = env.get_field(entry, "modifier", MODIFIER_DESC)?.l()?;
        let made = self.made_record(env, &modifier, MODIFIER, kind::MODIFIER)?;
        if !default || !made.is_some_and(|id| self.handles.known_numbers(id)) {
            return Ok(None);
        }
        let amount = env.get_field(&modifier, "amount", "D")?.d()?;
        let attribute = env.get_field(entry, "attribute", HOLDER_DESC)?.l()?;
        let attribute = self.decode_value(env, &attribute, HOLDER_DESC)?;
        let id = env.get_field(&modifier, "id", IDENTIFIER_DESC)?.l()?;
        let id = self.decode_value(env, &id, IDENTIFIER_DESC)?;
        // A mod's own holder or identifier object is not one the host knows.
        let unknown = |value: &Value| {
            matches!(value, Value::Ref(None))
                || placeholder_call(value).is_some()
                || java_allocated(value)
        };
        if !amount.is_finite() || unknown(&attribute) || unknown(&id) {
            return Ok(None);
        }
        let operation = env.get_field(&modifier, "operation", OPERATION_DESC)?.l()?;
        let slot = env.get_field(entry, "slot", GROUP_DESC)?.l()?;
        let (Some(operation), Some(slot)) = (
            enum_constant_name(env, &operation)?,
            enum_constant_name(env, &slot)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(KnownAttribute {
            attribute,
            id,
            amount,
            operation,
            slot,
        }))
    }

    /// The handle of `object` when it is the `class` record of `kind` these models filled.
    #[cfg_attr(not(test), allow(dead_code))]
    fn made_record(
        &mut self,
        env: &mut JNIEnv,
        object: &JObject,
        class: &str,
        kind: u8,
    ) -> Result<Option<i64>, Fail> {
        if object.is_null() || !self.is_instance_of(env, object, class)? {
            return Ok(None);
        }
        let value = self.decode_value(env, object, &format!("L{class};"))?;
        Ok(self
            .handles
            .id(&value)
            .filter(|&id| self.handles.record(id) == kind))
    }

    /// Give the host the fields of a mod's own `ToolMaterial` for the tool helper of
    /// `Item.Properties` it is dispatched next. The caller clears them after that call. Anything
    /// else, a material with a number that may be a counted call's 0 included, offers nothing.
    pub(super) fn offer_tool_material(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        raw: Option<&JObjectArray>,
    ) -> Result<(), Fail> {
        let (Some(receiver), Some(raw)) = (receiver, raw.filter(|array| !array.is_null())) else {
            return Ok(());
        };
        if route.kind != RouteKind::Virtual
            || !StdHost::takes_tool_material(&route.member)
            || !java_allocated(receiver)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || env.get_array_length(raw)? != 3
        {
            return Ok(());
        }
        let material = env.get_object_array_element(raw, 0)?;
        if material.is_null() || !self.is_instance_of(env, &material, TOOL_MATERIAL)? {
            return Ok(());
        }
        let value = self.decode_value(env, &material, &format!("L{TOOL_MATERIAL};"))?;
        if !self.handles.id(&value).is_some_and(|id| {
            self.handles.record(id) == kind::TOOL_MATERIAL && self.handles.known_numbers(id)
        }) || self.mixin_targeted(env, &TOOL_COMPONENT_CLASSES)?
        {
            return Ok(());
        }
        let incorrect = env
            .get_field(&material, "incorrectBlocksForDrops", TAG_KEY_DESC)?
            .l()?;
        let repair = env.get_field(&material, "repairItems", TAG_KEY_DESC)?.l()?;
        // 26.3 looks both tags up, and a `null` one throws there.
        if incorrect.is_null() || repair.is_null() {
            return Ok(());
        }
        let inputs = horizon_native_java::ToolMaterialInputs {
            incorrect_blocks: self.decode_value(env, &incorrect, TAG_KEY_DESC)?,
            durability: env.get_field(&material, "durability", "I")?.i()?,
            speed: env.get_field(&material, "speed", "F")?.f()?,
            attack_damage_bonus: env.get_field(&material, "attackDamageBonus", "F")?.f()?,
            enchantment_value: env.get_field(&material, "enchantmentValue", "I")?.i()?,
            repair_items: self.decode_value(env, &repair, TAG_KEY_DESC)?,
        };
        // The call's own two numbers are masked by the host unless they are proven too.
        if self.backend.host().is_counted_numeric_answered()
            && self.tool_numbers_known(env, &route.member, raw)?
        {
            self.backend.host().prove_block_numbers(&route.member);
        }
        self.backend
            .host()
            .offer_tool_material(&route.member, inputs);
        Ok(())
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
        if route.is_constructor
            && (SUPER_ONLY_ITEMS.contains(&owner) || matches!(owner, ITEM | BLOCK_ITEM))
            && let Some(item) = receiver.filter(|value| java_allocated(value))
            && self.backend.host().asks_item_classes()
        {
            // Core Lib's Mixin on `Item.<init>` asks what the object is an instance of, and
            // Fabric's transfer API hashes it there. `Item` has `Object`'s `hashCode`.
            let classes = block_item_put::class_chain(env, recv)?;
            let object = env.find_class("java/lang/Object")?;
            let own_hash = block_item_put::overrides(env, recv, &object, &[("hashCode", "()I")])?;
            env.delete_local_ref(object)?;
            self.backend
                .host()
                .offer_item_classes(item, &classes, own_hash);
        }
        // The host declares these constructors from their 26.3 bodies. A selected Mixin on the
        // class counts the call unless the host proves that it leaves the constructor and what
        // the object inherits alone.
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
                | INT_CONSTANT
                | FLOATS
                | FLOAT_REFERENCE
                | FUEL
        ) || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        if owner == ARMOR && r.name != "createAttributes" {
            // equipment.rs owns every other ArmorMaterial member.
            return Ok(None);
        }
        if owner == FLOATS && r.name != "fromKey" {
            return Ok(None);
        }
        let pinned = if matches!(owner, INT_CONSTANT | FLOATS | FLOAT_REFERENCE | FUEL) {
            self.cooking_fuel_surface(env)?
        } else {
            self.item_value_surface(env)?
        };
        if !pinned {
            return Ok(None);
        }
        // Every class whose bytecode this answer stands for: the owner, the default display
        // that `attributeModifiers()` and the 3-argument entry make, the reference that `fromKey`
        // makes, and createAttributes' tables. A selected game-target mixin on any of them leaves
        // the call to the host, which counts it.
        let mut classes = vec![owner];
        if matches!(owner, DISPLAY | ENTRY) {
            classes.extend([DISPLAY, DISPLAY_DEFAULT]);
        }
        if owner == FLOATS {
            classes.push(FLOAT_REFERENCE);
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
            } else if owner == FLOATS
                && name == "fromKey"
                && desc == format!("({KEY_DESC}){FLOATS_DESC}")
                && arity == 1
            {
                // A `null` key is stored as the game stores it.
                let key = self.record_operand(env, args.unwrap(), 0, KEY_DESC)?.l()?;
                Produced::ItemValue(Call::FloatFromKey { key })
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
                if owner == TOOL_MATERIAL && self.tool_numbers_known(env, r, args.unwrap())? {
                    self.handles.mark_known_numbers(id);
                }
                if owner == IAM && !self.backend.host().is_counted_numeric_answered() {
                    self.handles.mark_known_numbers(id);
                }
                if owner == MODIFIER {
                    let amount = values[1].borrow().d()?;
                    if self.modifier_amount_known(env, args.unwrap(), amount)? {
                        self.handles.mark_known_numbers(id);
                    }
                }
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
                    id,
                    entry,
                    operands,
                })
            } else if name == "build" && desc == format!("()L{IAM};") && arity == 0 {
                Produced::ItemValue(Call::Build {
                    whole: self.list_whole(env)?,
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

/// `Enum.name()`, final in `java.lang.Enum`; `None` for `null`.
#[cfg_attr(not(test), allow(dead_code))]
fn enum_constant_name(env: &mut JNIEnv, constant: &JObject) -> Result<Option<String>, Fail> {
    if constant.is_null() {
        return Ok(None);
    }
    let name: JString = env
        .call_method(constant, "name", "()Ljava/lang/String;", &[])?
        .l()?
        .into();
    Ok(Some(String::from(env.get_string(&name)?)))
}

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
