//! DataFixerUpper's `Pair` and the game's codecs as host handles (#156 P5c). They were the text
//! `dfu-pair/<first>,<second>`, `<Codec type>#codec` (an unmodelled codec call's answer) and
//! `nf-codec/<n>` (a codec node the attachment model builds), which a String could spell: a
//! `"dfu-pair/…"` String answered `getFirst`, and an `"nf-codec/0"` String was a codec a
//! NeoForge attachment serialized through.
//!
//! **`Pair`** (DataFixerUpper 10.0.21, `javap -c`): `Pair.of(f, s)` is `new Pair(f, s)`, so its
//! class is exactly `Pair` (a public, non-final class with a public constructor: an instance of
//! a jar's subclass is a jar object, never this handle). `Pair` implements `App`. The key
//! (`HostRef::of_values`, which escapes) is `[serial, first, second]`, a serial per allocation:
//! one key, one object. `equals` is `o instanceof Pair` and `Objects.equals` on both fields,
//! `hashCode` Guava's `Objects.hashCode(first, second)`, `toString` `"(" + first + ", " + second
//! + ")"`: each exact where its held values' answers are (`Nested`), counted otherwise. A jar
//! object compared with a pair may be a `Pair` subclass: counted.
//!
//! **Opaque codecs.** What an unmodelled call declared to answer a `Codec`, `MapCodec`,
//! `StreamCodec`, `PrimitiveCodec` or `RecordCodecBuilder` answers: a non-null object of that
//! declared type that does nothing. Its class is unknown (`ClassRule::Unknown`, the declared type
//! and its supertypes), and so is its identity: the key is the declared type alone, never
//! canonical, because `ByteBufCodecs.INT` read twice is one object and two `composite(..)` calls
//! are two. `equals` is identity (counted unless one handle flows to both sides).
//!
//! **Modelled codecs** (`attachment_codec.rs`): `CompoundTag.CODEC` and the `fieldOf`/`flatXmap`
//! nodes built from it. The key is `compound-tag` or `codec:<n>`/`map:<n>`, the node's number in
//! the jar's table and whether it is a `MapCodec`, all the runtime's own text: one key, one
//! object. The classes are DataFixerUpper's private implementations: unknown, declared `Codec`
//! or `MapCodec`.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::host_ref::{
    ClassHierarchy, ClassSide, HostKind, HostRef, Methods, Nested, exact_class_rules_out,
};
use crate::runtime::{NativeError, Value};

pub(crate) const PAIR: &str = "com/mojang/datafixers/util/Pair";
const APP: &str = "com/mojang/datafixers/kinds/App";
const OBJECT: &str = "java/lang/Object";
const CODEC: &str = "com/mojang/serialization/Codec";
const MAP_CODEC: &str = "com/mojang/serialization/MapCodec";
/// The key of `CompoundTag.CODEC`.
pub(crate) const COMPOUND_TAG_KEY: &str = "compound-tag";

static NEXT_PAIR: AtomicU64 = AtomicU64::new(0);

/// `Pair.of(first, second)`: a new pair.
pub(crate) fn pair(first: &Value, second: &Value) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DfuPair,
        &[
            Value::Long(NEXT_PAIR.fetch_add(1, Ordering::Relaxed) as i64),
            first.clone(),
            second.clone(),
        ],
    ))
}

fn pair_fields(handle: &HostRef) -> Option<(Value, Value)> {
    if handle.kind() != HostKind::DfuPair {
        return None;
    }
    match <[Value; 3]>::try_from(handle.values()?) {
        Ok([_, first, second]) => Some((first, second)),
        Err(_) => None,
    }
}

/// The two values of a pair handle, `None` for any other value.
pub(crate) fn pair_parts(value: &Value) -> Option<(Value, Value)> {
    match value {
        Value::Host(handle) => pair_fields(handle),
        _ => None,
    }
}

fn pair_text(handle: &HostRef, nested: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    let Some((first, second)) = pair_fields(handle) else {
        return Ok(None);
    };
    let (Some(first), Some(second)) = (nested.text(&first)?, nested.text(&second)?) else {
        return Ok(None);
    };
    Ok(Some(format!("({first}, {second})")))
}

/// Guava's `Objects.hashCode(first, second)`: `Arrays.hashCode`.
fn pair_hash(handle: &HostRef, nested: &mut dyn Nested) -> Result<Option<i32>, NativeError> {
    let Some((first, second)) = pair_fields(handle) else {
        return Ok(None);
    };
    let (Some(first), Some(second)) = (nested.hash(&first)?, nested.hash(&second)?) else {
        return Ok(None);
    };
    Ok(Some(
        31_i32
            .wrapping_add(first)
            .wrapping_mul(31)
            .wrapping_add(second),
    ))
}

fn pair_equals(
    handle: &HostRef,
    other: &Value,
    nested: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    let Some((first, second)) = pair_fields(handle) else {
        return Ok(None);
    };
    // A jar object may be an instance of a `Pair` subclass; a JDK object never is.
    if let Some(class) = crate::runtime::jar_object::object_class(other)
        && !["java/", "javax/", "jdk/"]
            .iter()
            .any(|prefix| class.starts_with(prefix))
    {
        return Ok(None);
    }
    let (their_first, their_second) = match other {
        Value::Host(other) => match pair_fields(other) {
            Some(fields) => fields,
            None => return Ok(Some(false)),
        },
        _ => return Ok(Some(false)),
    };
    Ok(match nested.equals(&first, &their_first)? {
        Some(false) => Some(false),
        Some(true) => nested.equals(&second, &their_second)?,
        None => match nested.equals(&second, &their_second)? {
            Some(false) => Some(false),
            _ => None,
        },
    })
}

/// `class instanceof wanted` for an object of exactly `Pair`.
fn pair_instance_of(class: &str, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if [PAIR, APP, OBJECT].contains(&wanted) || hierarchy.is_instance(class, wanted) == Some(true) {
        return Some(true);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(class, wanted))
        .then_some(false)
}

/// A pair holds the jar's own values: it crosses to another jar only if they all do.
fn pair_crosses(handle: &HostRef, crosses: &dyn Fn(&Value) -> bool) -> bool {
    pair_fields(handle).is_some_and(|(first, second)| crosses(&first) && crosses(&second))
}

pub(crate) const PAIR_METHODS: Methods = Methods {
    to_string: pair_text,
    hash_code: pair_hash,
    equals: pair_equals,
    instance_of: |_, wanted, hierarchy| pair_instance_of(PAIR, wanted, hierarchy),
    crosses_jars: pair_crosses,
    compare_to: None,
};

pub(crate) fn pair_class(_: &str) -> &str {
    PAIR
}

pub(crate) const PAIR_CLASS_SIDE: ClassSide = ClassSide {
    owns: |class| class == PAIR,
    instance_of: pair_instance_of,
    superclass: |_| Some(OBJECT.to_owned()),
    is_interface: |_| Some(false),
    classes: || vec![PAIR.to_owned()],
};

/// The codec types an unmodelled call may be declared to answer.
const OPAQUE_TYPES: [&str; 5] = [
    "net/minecraft/network/codec/StreamCodec",
    CODEC,
    "com/mojang/serialization/codecs/PrimitiveCodec",
    MAP_CODEC,
    "com/mojang/serialization/codecs/RecordCodecBuilder",
];

/// An opaque codec an unmodelled method answers, of the declared type `declared`: its key is
/// that type alone, and two such handles prove nothing about identity.
pub(crate) fn opaque_codec(declared: &str) -> Value {
    Value::Host(HostRef::new(HostKind::OpaqueCodec, declared))
}

/// The opaque codec a library's `static final` field holds (`Codec.STRING`,
/// `ByteBufCodecs.INT`): one object, keyed by the field (`HostRef::of_values`, which escapes):
/// `[declared, owner, name]` (or `[declared, owner, name, "neoforge"]` for NeoForge-renumbered
/// `StreamCodec` fields). Every read of the field is that one object (canonical).
pub(crate) fn static_codec(declared: &str, owner: &str, name: &str) -> Value {
    static_codec_for_loader(declared, owner, name, false)
}

pub(crate) fn static_codec_for_loader(
    declared: &str,
    owner: &str,
    name: &str,
    neoforge: bool,
) -> Value {
    if neoforge {
        Value::Host(HostRef::of_values(
            HostKind::OpaqueCodec,
            &[
                Value::Ref(Some(declared.to_owned())),
                Value::Ref(Some(owner.to_owned())),
                Value::Ref(Some(name.to_owned())),
                Value::Ref(Some("neoforge".to_owned())),
            ],
        ))
    } else {
        Value::Host(HostRef::of_values(
            HostKind::OpaqueCodec,
            &[
                Value::Ref(Some(declared.to_owned())),
                Value::Ref(Some(owner.to_owned())),
                Value::Ref(Some(name.to_owned())),
            ],
        ))
    }
}

const VARIANT_CODECS: &str = "net/fabricmc/fabric/impl/transfer/VariantCodecs";
const VARIANT_STREAM_FIELD: &str = "FLUID_PACKET_CODEC";
/// Fourth key value of [`crate::runtime::StdHost::fluid_variant_stream_codec`]'s handle. The counted
/// read of the same field has three, so it never gets the class or the lifetime.
const VERIFIED_TRANSFER: &str = "fabric-transfer";

impl crate::runtime::StdHost {
    /// `FluidVariant.PACKET_CODEC` of Fabric Transfer API 8.0.29. `FluidVariant.<clinit>` 6..9
    /// copies `VariantCodecs.FLUID_PACKET_CODEC`, where `VariantCodecs.<clinit>` 68..95 stores
    /// the two-component `StreamCodec.composite`, a `StreamCodec$8`. The caller must have checked
    /// the pinned Fabric surface and both fields' Mixins.
    pub fn fluid_variant_stream_codec(r: &crate::runtime::MethodRef) -> Option<Value> {
        (r.owner == "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant"
            && r.name == "PACKET_CODEC"
            && r.descriptor == "Lnet/minecraft/network/codec/StreamCodec;")
            .then(|| {
                Value::Host(HostRef::of_values(
                    HostKind::OpaqueCodec,
                    &[
                        "net/minecraft/network/codec/StreamCodec",
                        VARIANT_CODECS,
                        VARIANT_STREAM_FIELD,
                        VERIFIED_TRANSFER,
                    ]
                    .map(|part| Value::Ref(Some(part.to_owned()))),
                ))
            })
    }
}

const CONTAINER_CONTENTS: &str = "net/minecraft/world/item/component/ItemContainerContents";
/// Fourth key value of [`crate::runtime::StdHost::container_contents_codec`]'s handles, for the reason
/// [`VERIFIED_TRANSFER`] is one.
const VERIFIED_CONTAINER: &str = "container-contents";

impl crate::runtime::StdHost {
    /// `ItemContainerContents.CODEC` or `STREAM_CODEC` of 26.3. `<clinit>` 13..39 stores
    /// `Slot.CODEC.sizeLimitedListOf(256).xmap(..)`: DFU 10.0.21's `ListCodec` inherits
    /// `Codec.xmap`, whose `Codec.of(Encoder, Decoder, String)` makes a `Codec$2`. `<clinit>`
    /// 42..81 stores `ItemStackTemplate.STREAM_CODEC.apply(..).apply(list(256)).map(..)`:
    /// `ByteBufCodecs$26` inherits `StreamCodec.map`, which makes a `StreamCodec$4`. The caller
    /// must have checked the pinned Fabric surface and the field's Mixins.
    pub fn container_contents_codec(r: &crate::runtime::MethodRef) -> Option<Value> {
        let declared = match (r.name.as_str(), r.descriptor.as_str()) {
            ("CODEC", "Lcom/mojang/serialization/Codec;") => CODEC,
            ("STREAM_CODEC", "Lnet/minecraft/network/codec/StreamCodec;") => {
                "net/minecraft/network/codec/StreamCodec"
            }
            _ => return None,
        };
        (r.owner == CONTAINER_CONTENTS).then(|| {
            Value::Host(HostRef::of_values(
                HostKind::OpaqueCodec,
                &[
                    declared,
                    CONTAINER_CONTENTS,
                    r.name.as_str(),
                    VERIFIED_CONTAINER,
                ]
                .map(|part| Value::Ref(Some(part.to_owned()))),
            ))
        })
    }
}

/// The exact class of a [`crate::runtime::StdHost::container_contents_codec`] handle's key, `None` for any
/// other key.
fn verified_container_class(key: &str) -> Option<&'static str> {
    if is_opaque_type(key) {
        return None;
    }
    match HostRef::new(HostKind::OpaqueCodec, key)
        .values()?
        .as_slice()
    {
        [
            Value::Ref(Some(declared)),
            Value::Ref(Some(owner)),
            Value::Ref(Some(name)),
            Value::Ref(Some(marker)),
        ] if owner == CONTAINER_CONTENTS && marker == VERIFIED_CONTAINER => {
            match (declared.as_str(), name.as_str()) {
                (CODEC, "CODEC") => Some("com/mojang/serialization/Codec$2"),
                ("net/minecraft/network/codec/StreamCodec", "STREAM_CODEC") => {
                    Some("net/minecraft/network/codec/StreamCodec$4")
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `key` is [`crate::runtime::StdHost::fluid_variant_stream_codec`]'s.
fn is_verified_variant_stream(key: &str) -> bool {
    !is_opaque_type(key)
        && matches!(
            HostRef::new(HostKind::OpaqueCodec, key).values().as_deref(),
            Some([
                Value::Ref(Some(declared)),
                Value::Ref(Some(owner)),
                Value::Ref(Some(name)),
                Value::Ref(Some(marker)),
            ]) if declared == "net/minecraft/network/codec/StreamCodec"
                && owner == VARIANT_CODECS
                && name == VARIANT_STREAM_FIELD
                && marker == VERIFIED_TRANSFER
        )
}

const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
/// Fourth key value of [`crate::runtime::StdHost::static_stream_codec`]'s handles, for the reason
/// [`VERIFIED_TRANSFER`] is one.
const VERIFIED_STATIC: &str = "static-stream";
/// `STREAM_CODEC` owners of 26.3 whose `<clinit>` stores an object of one known class (javap):
/// `TypedDataComponent` 0..7 stores a new `TypedDataComponent$1`, and `ItemEnchantments` 52..79
/// the one-component `StreamCodec.composite`, which only makes a `StreamCodec$7`.
/// SlotDisplay 26..47 calls ByteBufCodecs.registry (a ByteBufCodecs$32) then
/// StreamCodec.dispatch, which constructs a StreamCodec$6 without invoking either mapper.
const STATIC_STREAMS: &[(&str, &str)] = &[
    (
        "net/minecraft/world/item/crafting/display/SlotDisplay",
        "net/minecraft/network/codec/StreamCodec$6",
    ),
    (
        "net/minecraft/core/component/TypedDataComponent",
        "net/minecraft/core/component/TypedDataComponent$1",
    ),
    (
        "net/minecraft/world/item/enchantment/ItemEnchantments",
        "net/minecraft/network/codec/StreamCodec$7",
    ),
];

impl crate::runtime::StdHost {
    /// The value of a [`STATIC_STREAMS`] owner's `STREAM_CODEC` and its exact class. The caller
    /// must have checked the pinned Fabric surface and the Mixins on the field and the class.
    pub fn static_stream_codec(r: &crate::runtime::MethodRef) -> Option<(Value, &'static str)> {
        if r.name != "STREAM_CODEC" || r.descriptor != "Lnet/minecraft/network/codec/StreamCodec;" {
            return None;
        }
        let (owner, class) = STATIC_STREAMS.iter().find(|(owner, _)| r.owner == *owner)?;
        let value = Value::Host(HostRef::of_values(
            HostKind::OpaqueCodec,
            &[STREAM_CODEC, *owner, "STREAM_CODEC", VERIFIED_STATIC]
                .map(|part| Value::Ref(Some(part.to_owned()))),
        ));
        Some((value, *class))
    }
}

/// The exact class of a [`crate::runtime::StdHost::static_stream_codec`] handle's key, `None` for any
/// other key.
fn verified_static_stream_class(key: &str) -> Option<&'static str> {
    if is_opaque_type(key) {
        return None;
    }
    match HostRef::new(HostKind::OpaqueCodec, key)
        .values()?
        .as_slice()
    {
        [
            Value::Ref(Some(declared)),
            Value::Ref(Some(owner)),
            Value::Ref(Some(name)),
            Value::Ref(Some(marker)),
        ] if declared == STREAM_CODEC && name == "STREAM_CODEC" && marker == VERIFIED_STATIC => {
            STATIC_STREAMS
                .iter()
                .find(|(known, _)| owner == known)
                .map(|(_, class)| *class)
        }
        _ => None,
    }
}

/// Whether `declared` names a codec type an unmodelled call answers an opaque codec for.
pub(crate) fn is_opaque_type(declared: &str) -> bool {
    OPAQUE_TYPES.contains(&declared)
}

/// The `(declared, owner, name, neoforge)` of a static codec's key, `None` for a method result's.
fn static_field_with_loader(key: &str) -> Option<(String, String, String, bool)> {
    if is_opaque_type(key) {
        return None;
    }
    match HostRef::new(HostKind::OpaqueCodec, key)
        .values()?
        .as_slice()
    {
        [
            Value::Ref(Some(declared)),
            Value::Ref(Some(owner)),
            Value::Ref(Some(name)),
        ] => Some((declared.clone(), owner.clone(), name.clone(), false)),
        [
            Value::Ref(Some(declared)),
            Value::Ref(Some(owner)),
            Value::Ref(Some(name)),
            Value::Ref(Some(loader)),
        ] => Some((
            declared.clone(),
            owner.clone(),
            name.clone(),
            loader == "neoforge",
        )),
        _ => None,
    }
}

/// The `[declared, owner, name]` of a static codec's key, `None` for a method result's.
pub(crate) fn static_field(key: &str) -> Option<(String, String, String)> {
    static_field_with_loader(key).map(|(declared, owner, name, _)| (declared, owner, name))
}

/// A static codec's key names one object; a method result's names only its declared type.
pub(crate) fn opaque_canonical(key: &str) -> bool {
    !is_opaque_type(key)
}

/// The declared type of an opaque codec handle, `None` for any other value.
pub(crate) fn opaque_codec_type(value: &Value) -> Option<String> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::OpaqueCodec => Some(
            static_field(handle.key())
                .map_or_else(|| handle.key().to_owned(), |(declared, ..)| declared),
        ),
        _ => None,
    }
}

/// The `(declared, owner, name)` of a canonical static game codec handle, `None` for any other
/// value (including non-canonical opaque codec results of unmodelled calls).
pub(crate) fn static_codec_field(value: &Value) -> Option<(String, String, String)> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::OpaqueCodec => static_field(handle.key()),
        _ => None,
    }
}

/// Whether `handle` (`HostKind::OpaqueCodec`) is the value of a real `public static final`
/// game/loader codec field on the active loader (`neoforge`), rather than a non-static
/// `opaque_codec(declared)` result or freshly allocated `particle_unit_codec`.
pub(crate) fn is_static_game_codec_handle(handle: &HostRef, neoforge: bool) -> bool {
    if handle.kind() != HostKind::OpaqueCodec {
        return false;
    }
    let Some((declared, owner, name, for_neoforge)) = static_field_with_loader(handle.key()) else {
        return false;
    };
    if owner.starts_with("particle/") || (for_neoforge && !neoforge) {
        return false;
    }
    match declared.as_str() {
        "net/minecraft/network/codec/StreamCodec" => {
            crate::runtime::game_codec_fields::stream_codec_field(&owner, &name).is_some()
                || (!neoforge && is_verified_variant_stream(handle.key()))
        }
        CODEC => {
            crate::runtime::game_codecs::vanilla_dfu_codec_class(&owner, &name).is_some()
                || (owner == "net/minecraft/resources/Identifier" && name == "CODEC")
                || (!neoforge && verified_container_class(handle.key()).is_some())
        }
        _ => false,
    }
}

/// A codec's label in a content declaration (`declarations_content.rs`): what it is.
pub(crate) fn codec_label(value: &Value) -> Option<String> {
    if let Some(declared) = crate::runtime::stream_codec::codec_type(value) {
        return Some(declared.to_owned());
    }
    if let Some(declared) = crate::runtime::dfu_codec::codec_type(value) {
        return Some(declared.to_owned());
    }
    if let Some(declared) = opaque_codec_type(value) {
        return Some(declared);
    }
    if let Some(key) = modelled_codec_key(value) {
        return Some(if key == COMPOUND_TAG_KEY {
            "net/minecraft/nbt/CompoundTag#CODEC".to_owned()
        } else {
            modelled_codec_types(key)[0].to_owned()
        });
    }
    crate::runtime::jar_object::object_key(value).map(str::to_owned)
}

/// `toString()` of the DataFixerUpper primitive codec constants (`Codec.STRING` prints
/// `String`, Java 25 on 10.0.21); any other opaque codec's text is counted.
fn opaque_text(handle: &HostRef, _: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    let Some((_, owner, name)) = static_field(handle.key()) else {
        return Ok(None);
    };
    Ok((owner == CODEC)
        .then_some(match name.as_str() {
            "STRING" => Some("String"),
            "INT" => Some("Int"),
            "BOOL" => Some("Bool"),
            _ => None,
        })
        .flatten()
        .map(str::to_owned))
}

fn opaque_equals(
    handle: &HostRef,
    other: &Value,
    nested: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    if let Some((_, owner, name)) = static_field(handle.key())
        && crate::runtime::game_codecs::is_value_equals_dfu_codec(&owner, &name)
    {
        return Ok(match other {
            Value::Ref(None) => Some(false),
            Value::Host(other) if handle.same_object(other) == Some(true) => Some(true),
            _ => None,
        });
    }
    (crate::runtime::host_events::DECLARED_TYPE_METHODS.equals)(handle, other, nested)
}

fn opaque_instance_of(
    handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    if let Some(answer) = crate::runtime::host_ref::instance_of_class(handle, wanted, hierarchy) {
        return Some(answer);
    }
    let exact = opaque_codec_class(handle.key())?;
    if exact == "com/mojang/serialization/MapCodec$MapCodecCodec"
        && wanted != "java/lang/Record"
        && hierarchy.is_interface(wanted) == Some(false)
    {
        return Some(false);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(exact, wanted))
        .then_some(false)
}

pub(crate) const OPAQUE_CODEC_METHODS: Methods = Methods {
    to_string: opaque_text,
    equals: opaque_equals,
    instance_of: opaque_instance_of,
    ..crate::runtime::host_events::DECLARED_TYPE_METHODS
};

/// Exact 26.3 runtime class of an opaque codec handle when oracle-verified (`game_codecs.rs`),
/// `None` for unmodelled call results and other opaque codecs.
pub(crate) fn opaque_codec_class(key: &str) -> Option<&'static str> {
    let (declared, owner, name, neoforge) = static_field_with_loader(key)?;
    if owner == CONTAINER_CONTENTS {
        return verified_container_class(key);
    }
    if declared == CODEC {
        return crate::runtime::game_codecs::vanilla_dfu_codec_class(&owner, &name);
    }
    if declared == "net/minecraft/network/codec/StreamCodec" {
        if owner == VARIANT_CODECS && is_verified_variant_stream(key) {
            return Some("net/minecraft/network/codec/StreamCodec$8");
        }
        if let Some(class) = verified_static_stream_class(key) {
            return Some(class);
        }
        return crate::runtime::game_codecs::vanilla_stream_codec_class(&owner, &name, neoforge);
    }
    None
}

const DFU_OPAQUE_CODEC_CLASSES: &[&str] = &[
    "com/mojang/serialization/MapCodec$MapCodecCodec",
    "net/minecraft/util/StringRepresentable$EnumCodec",
    "com/mojang/serialization/Codec$RecursiveCodec",
    "com/mojang/serialization/Codec$1",
    "com/mojang/serialization/Codec$2",
];

fn opaque_codec_class_supertypes(class: &str) -> Option<&'static [&'static str]> {
    match class {
        "com/mojang/serialization/MapCodec$MapCodecCodec" => Some(&[
            "com/mojang/serialization/MapCodec$MapCodecCodec",
            "java/lang/Record",
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ]),
        "net/minecraft/util/StringRepresentable$EnumCodec" => Some(&[
            "net/minecraft/util/StringRepresentable$EnumCodec",
            "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ]),
        "com/mojang/serialization/Codec$RecursiveCodec" => Some(&[
            "com/mojang/serialization/Codec$RecursiveCodec",
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ]),
        "com/mojang/serialization/Codec$1" => Some(&[
            "com/mojang/serialization/Codec$1",
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ]),
        "com/mojang/serialization/Codec$2" => Some(&[
            "com/mojang/serialization/Codec$2",
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ]),
        _ => None,
    }
}

fn opaque_codec_class_instance_of(
    class: &str,
    wanted: &str,
    hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    let supertypes = opaque_codec_class_supertypes(class)?;
    if wanted == OBJECT
        || supertypes.contains(&wanted)
        || hierarchy.is_instance(class, wanted) == Some(true)
    {
        return Some(true);
    }
    if class == "com/mojang/serialization/MapCodec$MapCodecCodec"
        && wanted != "java/lang/Record"
        && hierarchy.is_interface(wanted) == Some(false)
    {
        return Some(false);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(class, wanted))
        .then_some(false)
}

/// `ClassSide` for the 5 oracle-verified DFU `Codec` implementation classes owned by
/// `HostKind::OpaqueCodec` (`STREAM_CODEC_CLASS_SIDE` owns all `StreamCodec` classes).
pub(crate) const OPAQUE_CODEC_CLASS_SIDE: ClassSide = ClassSide {
    owns: |class| DFU_OPAQUE_CODEC_CLASSES.contains(&class),
    instance_of: opaque_codec_class_instance_of,
    superclass: |class| match class {
        "com/mojang/serialization/MapCodec$MapCodecCodec" => Some("java/lang/Record".to_owned()),
        "net/minecraft/util/StringRepresentable$EnumCodec" => {
            Some("net/minecraft/util/StringRepresentable$StringRepresentableCodec".to_owned())
        }
        "com/mojang/serialization/Codec$RecursiveCodec"
        | "com/mojang/serialization/Codec$1"
        | "com/mojang/serialization/Codec$2" => Some(OBJECT.to_owned()),
        _ => None,
    },
    is_interface: |_| Some(false),
    classes: || {
        DFU_OPAQUE_CODEC_CLASSES
            .iter()
            .map(|&s| s.to_owned())
            .collect()
    },
};

/// The declared type of an opaque codec and every supertype it names (`javap`: DataFixerUpper
/// 10.0.21, Minecraft 26.3).
pub(crate) fn opaque_codec_types(key: &str) -> &'static [&'static str] {
    if let Some(exact) = opaque_codec_class(key) {
        match exact {
            "com/mojang/serialization/MapCodec$MapCodecCodec" => {
                return &[
                    "com/mojang/serialization/MapCodec$MapCodecCodec",
                    "java/lang/Record",
                    CODEC,
                    "com/mojang/serialization/Encoder",
                    "com/mojang/serialization/Decoder",
                ];
            }
            "net/minecraft/util/StringRepresentable$EnumCodec" => {
                return &[
                    "net/minecraft/util/StringRepresentable$EnumCodec",
                    "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
                    CODEC,
                    "com/mojang/serialization/Encoder",
                    "com/mojang/serialization/Decoder",
                ];
            }
            "com/mojang/serialization/Codec$RecursiveCodec" => {
                return &[
                    "com/mojang/serialization/Codec$RecursiveCodec",
                    CODEC,
                    "com/mojang/serialization/Encoder",
                    "com/mojang/serialization/Decoder",
                ];
            }
            "com/mojang/serialization/Codec$1" => {
                return &[
                    "com/mojang/serialization/Codec$1",
                    CODEC,
                    "com/mojang/serialization/Encoder",
                    "com/mojang/serialization/Decoder",
                ];
            }
            "com/mojang/serialization/Codec$2" => {
                return &[
                    "com/mojang/serialization/Codec$2",
                    CODEC,
                    "com/mojang/serialization/Encoder",
                    "com/mojang/serialization/Decoder",
                ];
            }
            _ => {}
        }
    }
    let declared = match static_field(key) {
        Some((declared, ..)) => declared,
        None => key.to_owned(),
    };
    match declared.as_str() {
        "net/minecraft/network/codec/StreamCodec" => &[
            "net/minecraft/network/codec/StreamCodec",
            "net/minecraft/network/codec/StreamEncoder",
            "net/minecraft/network/codec/StreamDecoder",
        ],
        CODEC => &[
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ],
        "com/mojang/serialization/codecs/PrimitiveCodec" => &[
            "com/mojang/serialization/codecs/PrimitiveCodec",
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ],
        MAP_CODEC => MAP_CODEC_TYPES,
        "com/mojang/serialization/codecs/RecordCodecBuilder" => {
            &["com/mojang/serialization/codecs/RecordCodecBuilder", APP]
        }
        _ => &[],
    }
}

const MAP_CODEC_TYPES: &[&str] = &[
    MAP_CODEC,
    "com/mojang/serialization/CompressorHolder",
    "com/mojang/serialization/Compressable",
    "com/mojang/serialization/MapDecoder",
    "com/mojang/serialization/MapEncoder",
    "com/mojang/serialization/Keyable",
];

/// A modelled codec: `CompoundTag.CODEC` ([`COMPOUND_TAG_KEY`]) or node `n` of the jar's table.
pub(crate) fn modelled_codec(key: String) -> Value {
    Value::Host(HostRef::new(HostKind::ModelledCodec, key))
}

/// The key of a modelled codec handle, `None` for any other value.
pub(crate) fn modelled_codec_key(value: &Value) -> Option<&str> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::ModelledCodec => Some(handle.key()),
        _ => None,
    }
}

pub(crate) fn modelled_codec_types(key: &str) -> &'static [&'static str] {
    if key.starts_with("map:") {
        MAP_CODEC_TYPES
    } else {
        &[
            CODEC,
            "com/mojang/serialization/Encoder",
            "com/mojang/serialization/Decoder",
        ]
    }
}

#[cfg(test)]
#[path = "host_codec_tests.rs"]
mod tests;
