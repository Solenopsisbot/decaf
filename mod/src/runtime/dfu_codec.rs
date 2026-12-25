//! Bounded DataFixerUpper codec construction handles.
//!
//! This family records construction structure and callback roots exactly. Codec
//! execution (encode/decode/parse) and the broad factory surface remain counted.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::host_ref::{ClassHierarchy, HostKind, HostRef, Methods, Nested};
use crate::runtime::{Host, MethodRef, NativeError, Nbt, Runtime, Value};

const CODEC: &str = "com/mojang/serialization/Codec";
const MAP_CODEC: &str = "com/mojang/serialization/MapCodec";
const PRIMITIVE: &str = "com/mojang/serialization/codecs/PrimitiveCodec";
const RECORD_BUILDER: &str = "com/mojang/serialization/codecs/RecordCodecBuilder";
const APP: &str = "com/mojang/datafixers/kinds/App";
const OBJECT: &str = "java/lang/Object";
const DATA_RESULT: &str = "com/mojang/serialization/DataResult";

const MAX_FIELD_NAME_BYTES: usize = 256;
const MAX_GRAPH_NODES: usize = 256;
const MAX_CALLBACK_ROOTS: usize = 64;
const MAX_NODE_DEPTH: usize = 64;
static NEXT_NODE: AtomicU64 = AtomicU64::new(1);

const CONSTANT: &str = "dfu-constant";
const FIELD: &str = "dfu-field";
const OPTIONAL: &str = "dfu-optional";
const XMAP: &str = "dfu-xmap";
const MAP_XMAP: &str = "dfu-map-xmap";
const GETTER: &str = "dfu-builder-getter";
const OR_ELSE: &str = "dfu-or-else";
const UNIT: &str = "dfu-unit";
const UNIT_CODEC: &str = "dfu-unit-codec";
const MAP_TO_CODEC: &str = "dfu-map-to-codec";
const INT_RANGE: &str = "dfu-int-range";
const FLOAT_RANGE: &str = "dfu-float-range";
const INT_PROVIDER_CODEC: &str = "dfu-int-provider-codec";
const LIST: &str = "dfu-list";
const FLAT_XMAP: &str = "dfu-flat-xmap";
const COMAP_FLAT_MAP: &str = "dfu-comap-flat-map";
const RECORD: &str = "dfu-record";
const RECORD_MAP: &str = "dfu-record-map";
const INSTANCE: &str = "dfu-builder-instance";
const PRODUCT: &str = "dfu-product";
const APPLIED: &str = "dfu-applied";
const POINT: &str = "dfu-point";
const LIFECYCLE: &str = "dfu-lifecycle";
const COLLECTION_PREDICATE: &str = "dfu-collection-predicate";
const FABRIC_INGREDIENT: &str = "dfu-fabric-ingredient";
const NON_EMPTY_LIST: &str = "dfu-non-empty-list";
const COMPACT_LIST: &str = "dfu-compact-list";
const OR_COMPRESSED: &str = "dfu-or-compressed";

const COLLECTION_PREDICATE_OWNER: &str =
    "net/minecraft/advancements/predicates/CollectionPredicate";
const COLLECTION_CONTENTS_PREDICATE_OWNER: &str =
    "net/minecraft/advancements/predicates/CollectionContentsPredicate";
const COLLECTION_COUNTS_PREDICATE_OWNER: &str =
    "net/minecraft/advancements/predicates/CollectionCountsPredicate";

const CODEC_TYPES: &[&str] = &[
    CODEC,
    "com/mojang/serialization/Encoder",
    "com/mojang/serialization/Decoder",
];
const MAP_TYPES: &[&str] = &[
    MAP_CODEC,
    "com/mojang/serialization/CompressorHolder",
    "com/mojang/serialization/Compressable",
    "com/mojang/serialization/MapDecoder",
    "com/mojang/serialization/MapEncoder",
    "com/mojang/serialization/Keyable",
];
const BUILDER_TYPES: &[&str] = &[RECORD_BUILDER, APP];
const INSTANCE_TYPES: &[&str] = &[
    "com/mojang/serialization/codecs/RecordCodecBuilder$Instance",
    APP,
];
const PRODUCT_TYPES: &[&str] = &["com/mojang/datafixers/Products", APP];
const LIFECYCLE_TYPES: &[&str] = &["com/mojang/serialization/Lifecycle"];

fn held_values(value: &Value) -> Option<Vec<Value>> {
    let Value::Host(handle) = value else {
        return None;
    };
    (handle.kind() == HostKind::DfuCodec).then(|| handle.held().to_vec())
}

fn tag(value: &Value) -> Option<String> {
    held_values(value)?.first().and_then(|value| match value {
        Value::Ref(Some(tag)) => Some(tag.clone()),
        _ => None,
    })
}

pub(super) fn is_unit_map(value: &Value) -> bool {
    tag(value).as_deref() == Some(UNIT)
}

fn constant_info(value: &Value) -> Option<(String, String)> {
    let values = held_values(value)?;
    let [
        Value::Ref(Some(tag)),
        Value::Ref(Some(declared)),
        _,
        Value::Ref(Some(name)),
    ] = values.as_slice()
    else {
        return None;
    };
    (tag == CONSTANT).then(|| (declared.clone(), name.clone()))
}

fn is_callback(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::Callback)
}

fn map_codec(value: &Value) -> bool {
    if crate::runtime::host_codec::opaque_codec_type(value).is_some_and(|t| t == MAP_CODEC) {
        return true;
    }
    let Some(tag) = tag(value) else {
        return false;
    };
    if matches!(
        tag.as_str(),
        FIELD | OPTIONAL | MAP_XMAP | GETTER | UNIT | OR_ELSE | RECORD_MAP
    ) {
        return tag != GETTER;
    }
    constant_info(value).is_some_and(|(declared, name)| declared == MAP_CODEC || name == "EMPTY")
}

fn codec_receiver(value: &Value) -> bool {
    if crate::runtime::host_codec::opaque_codec_type(value).is_some_and(|t| t == CODEC || t == PRIMITIVE) {
        return true;
    }
    let Some(tag) = tag(value) else {
        return false;
    };
    (matches!(
        tag.as_str(),
        CONSTANT
            | FABRIC_INGREDIENT
            | XMAP
            | FLAT_XMAP
            | COMAP_FLAT_MAP
            | UNIT_CODEC
            | MAP_TO_CODEC
            | INT_RANGE
            | FLOAT_RANGE
            | INT_PROVIDER_CODEC
            | LIST
            | NON_EMPTY_LIST
            | COMPACT_LIST
            | OR_COMPRESSED
            | RECORD
            | COLLECTION_PREDICATE
    ) || crate::runtime::host_codec::opaque_codec_type(value).is_some_and(|t| t == CODEC || t == PRIMITIVE))
        && !map_codec(value)
}

fn map_receiver(value: &Value) -> bool {
    if crate::runtime::host_codec::opaque_codec_type(value).is_some_and(|t| t == MAP_CODEC) {
        return true;
    }
    map_codec(value) && !matches!(tag(value).as_deref(), Some(GETTER))
}

fn opaque_codec_result(descriptor: &str) -> Option<Value> {
    let declared = if descriptor.ends_with("Lcom/mojang/serialization/MapCodec;") {
        MAP_CODEC
    } else if descriptor.ends_with("Lcom/mojang/serialization/Codec;") {
        CODEC
    } else if descriptor.ends_with("Lcom/mojang/serialization/codecs/RecordCodecBuilder;") {
        RECORD_BUILDER
    } else {
        return None;
    };
    Some(crate::runtime::host_codec::opaque_codec(declared))
}

fn is_opaque_product(value: &Value) -> bool {
    product_arity(value).is_some() && product_parts(value).is_none()
}

fn is_opaque_app(value: &Value) -> bool {
    tag(value).as_deref() == Some(APPLIED) && held_values(value).is_some_and(|v| v.len() < 5)
}

#[derive(Default)]
struct GraphStats {
    nodes: usize,
    depth: usize,
    callback_roots: BTreeSet<String>,
    seen: HashSet<String>,
}

fn walk(value: &Value, depth: usize, stats: &mut GraphStats) {
    if is_callback(value) {
        if let Value::Host(handle) = value {
            stats.callback_roots.insert(handle.key().to_owned());
            for child in handle.held() {
                walk(child, depth, stats);
            }
        }
        return;
    }
    let Value::Host(handle) = value else {
        return;
    };
    if handle.kind() != HostKind::DfuCodec || !stats.seen.insert(handle.key().to_owned()) {
        return;
    }
    stats.nodes = stats.nodes.saturating_add(1);
    stats.depth = stats.depth.max(depth);
    for child in handle.held() {
        walk(child, depth.saturating_add(1), stats);
    }
}

/// A bare `RecordCodecBuilder.create` node (`kind == "record"`), for tests that need a codec
/// handle exactly as the runtime's DFU model makes one.
#[cfg(test)]
pub(crate) fn node_for_test(host: &mut dyn Host, kind: &str) -> Value {
    let tag = match kind {
        "record" => RECORD,
        other => panic!("no test node kind {other}"),
    };
    node(host, tag, Vec::new()).expect("a bare DFU node fits every budget")
}

fn node(host: &mut dyn Host, tag: &str, values: Vec<Value>) -> Result<Value, String> {
    let mut stats = GraphStats::default();
    for value in &values {
        walk(value, 1, &mut stats);
    }
    if stats.nodes.saturating_add(1) > MAX_GRAPH_NODES {
        return Err(
            "DFU codec graph budget exceeded: current graph exceeds maximum 256 nodes".into(),
        );
    }
    if stats.depth > MAX_NODE_DEPTH {
        return Err("DFU codec nesting depth exceeded: current depth exceeds maximum 64".into());
    }
    if stats.callback_roots.len() > MAX_CALLBACK_ROOTS {
        return Err(
            "DFU codec callback-root budget exceeded: current graph exceeds maximum 64 roots"
                .into(),
        );
    }
    host.reserve_dfu_codec(1, &stats.callback_roots)?;
    let mut held = Vec::with_capacity(values.len() + 2);
    held.push(Value::Ref(Some(tag.to_owned())));
    held.push(Value::Long(NEXT_NODE.fetch_add(1, Ordering::Relaxed) as i64));
    held.extend(values);
    let value = Value::Host(HostRef::of_values(HostKind::DfuCodec, &held));
    Ok(value)
}

fn constant(declared: &str, owner: &str, name: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DfuCodec,
        &[
            Value::Ref(Some(CONSTANT.to_owned())),
            Value::Ref(Some(declared.to_owned())),
            Value::Ref(Some(owner.to_owned())),
            Value::Ref(Some(name.to_owned())),
        ],
    ))
}

/// Canonical handle for Fabric API 0.168.0's replacement `Ingredient.CODEC`
/// (`fabric_ingredient_codec.rs`), distinct from vanilla's `CONSTANT` handle so
/// no vanilla-codec decode/encode/NBT path can confuse the two.
pub(crate) fn fabric_ingredient_codec() -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DfuCodec,
        &[
            Value::Ref(Some(FABRIC_INGREDIENT.to_owned())),
            Value::Ref(Some(CODEC.to_owned())),
            Value::Ref(Some(crate::runtime::fabric_ingredient_codec::INGREDIENT.to_owned())),
            Value::Ref(Some("CODEC".to_owned())),
        ],
    ))
}

/// Whether `handle` is the canonical Fabric API `Ingredient.CODEC` handle.
pub(crate) fn is_fabric_ingredient_codec(handle: &HostRef) -> bool {
    handle.kind() == HostKind::DfuCodec
        && matches!(
            handle.values().as_deref(),
            Some([
                Value::Ref(Some(tag)),
                Value::Ref(Some(declared)),
                Value::Ref(Some(owner)),
                Value::Ref(Some(name)),
            ]) if tag == FABRIC_INGREDIENT
                && declared == CODEC
                && owner == crate::runtime::fabric_ingredient_codec::INGREDIENT
                && name == "CODEC"
        )
}

fn lifecycle(name: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DfuCodec,
        &[
            Value::Ref(Some(LIFECYCLE.to_owned())),
            Value::Ref(Some(name.to_owned())),
        ],
    ))
}

fn instance_of(handle: &HostRef, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    let declared = dfu_codec_types(handle.key());
    if wanted == OBJECT
        || declared.contains(&wanted)
        || hierarchy.is_instance(declared[0], wanted) == Some(true)
    {
        return Some(true);
    }
    (hierarchy.is_interface(wanted) == Some(false)
        || crate::runtime::host_ref::exact_class_rules_out(declared[0], wanted))
    .then_some(false)
}

fn constant_text(owner: &str, name: &str) -> Option<&'static str> {
    if owner == CODEC {
        return primitive_text(name);
    }
    if owner == "net/minecraft/util/ExtraCodecs" {
        return Some(match name {
            "JSON" => "passthrough[xmapped]",
            "POSITIVE_FLOAT" | "NON_NEGATIVE_FLOAT" => "Float[flatXmapped]",
            "PATTERN" => "String[comapFlatMapped]",
            "NON_EMPTY_STRING" => "String[flatXmapped]",
            _ => return None,
        });
    }
    None
}

fn primitive_text(name: &str) -> Option<&'static str> {
    Some(match name {
        "BOOL" => "Bool",
        "BYTE" => "Byte",
        "SHORT" => "Short",
        "INT" => "Int",
        "LONG" => "Long",
        "FLOAT" => "Float",
        "DOUBLE" => "Double",
        "STRING" => "String",
        "BYTE_BUFFER" => "ByteBuffer",
        "INT_STREAM" => "IntStream",
        "LONG_STREAM" => "LongStream",
        "PASSTHROUGH" => "passthrough",
        "EMPTY" => "Unit[Unit]",
        _ => return None,
    })
}

fn is_null_record_codec(value: &Value) -> bool {
    let Some(values) = held_values(value) else {
        return false;
    };
    match values.first() {
        Some(Value::Ref(Some(kind))) if matches!(kind.as_str(), RECORD | RECORD_MAP) => {
            matches!(values.get(2), Some(Value::Ref(None)))
        }
        Some(Value::Ref(Some(kind))) if kind == MAP_TO_CODEC => {
            values.get(2).is_some_and(is_null_record_codec)
        }
        _ => false,
    }
}

fn null_record_npe(field: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(format!(
            "Cannot read field \"{field}\" because \"this.val$builder\" is null"
        )),
        frame: None,
    }
}

fn text(handle: &HostRef, nested: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    if handle.kind() != HostKind::DfuCodec {
        return Ok(None);
    }
    let values = handle.held();
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(None);
    };
    match kind.as_str() {
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return Ok(None);
            };
            Ok(constant_text(owner, name).map(str::to_owned))
        }
        FIELD | OPTIONAL => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return Ok(None);
            };
            let Some(inner) = nested.text(inner)? else {
                return Ok(None);
            };
            let mut text = if kind == FIELD {
                format!("Field[{name}: {inner}]")
            } else {
                format!("OptionalFieldCodec[{name}: {inner}]")
            };
            if kind == OPTIONAL {
                if !matches!(values.get(6), Some(Value::Void) | None)
                    || !matches!(values.get(7), Some(Value::Void) | None)
                {
                    text.push_str("[flatXmapped]");
                } else if !matches!(values.get(5), Some(Value::Void) | None) {
                    text.push_str("[xmapped]");
                }
            }
            Ok(Some(text))
        }
        RECORD | RECORD_MAP => {
            if matches!(values.get(2), Some(Value::Ref(None))) {
                Err(null_record_npe("decoder"))
            } else {
                Ok(None)
            }
        }
        MAP_TO_CODEC => {
            if values.get(2).is_some_and(is_null_record_codec) {
                Err(null_record_npe("decoder"))
            } else {
                Ok(None)
            }
        }
        // DFU's `orElse` is `mapResult(OrElse[...])`, whose text includes the fallback's own
        // `toString`: not modelled, so the text stays counted rather than invented.
        OR_ELSE => Ok(None),
        UNIT | UNIT_CODEC => {
            let Some(value) = values.get(2) else {
                return Ok(None);
            };
            Ok(nested.text(value)?.map(|text| format!("Unit[{text}]")))
        }
        LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            Ok(nested.text(inner)?.map(|text| format!("ListCodec[{text}]")))
        }
        NON_EMPTY_LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            Ok(nested
                .text(inner)?
                .map(|text| format!("{text}[flatXmapped]")))
        }
        COMPACT_LIST => {
            let (Some(elem), Some(list)) = (values.get(2), values.get(3)) else {
                return Ok(None);
            };
            let (Some(list_text), Some(elem_text)) = (nested.text(list)?, nested.text(elem)?)
            else {
                return Ok(None);
            };
            Ok(Some(format!(
                "EitherCodec[first={list_text}, second={elem_text}][xmapped]"
            )))
        }
        OR_COMPRESSED => {
            let (Some(normal), Some(compressed)) = (values.get(2), values.get(3)) else {
                return Ok(None);
            };
            let (Some(normal_text), Some(compressed_text)) =
                (nested.text(normal)?, nested.text(compressed)?)
            else {
                return Ok(None);
            };
            Ok(Some(format!(
                "{normal_text} orCompressed {compressed_text}"
            )))
        }
        XMAP | MAP_XMAP => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            Ok(nested.text(inner)?.map(|text| format!("{text}[xmapped]")))
        }
        FLAT_XMAP | COMAP_FLAT_MAP => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            let suffix = if kind == FLAT_XMAP {
                "flatXmapped"
            } else {
                "comapFlatMapped"
            };
            Ok(nested.text(inner)?.map(|text| format!("{text}[{suffix}]")))
        }
        LIFECYCLE => {
            let Some(Value::Ref(Some(name))) = values.get(1) else {
                return Ok(None);
            };
            Ok(Some(
                match name.as_str() {
                    "stable" => "Stable",
                    "experimental" => "Experimental",
                    _ => return Ok(None),
                }
                .to_owned(),
            ))
        }
        _ => Ok(None),
    }
}

fn crosses(handle: &HostRef, f: &dyn Fn(&Value) -> bool) -> bool {
    handle.held().iter().all(f)
}

/// `Products.P1`..`P16` are Java records: equal when their components are. The same handle is
/// equal to itself; two distinct product handles may hold equal components, which this model does
/// not compare, so that `equals` is counted (#410 review). Codec handles keep identity equality.
fn dfu_equals(
    handle: &HostRef,
    other: &Value,
    nested: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    if tag(&Value::Host(handle.clone())).as_deref() == Some(PRODUCT) {
        return Ok(match other {
            Value::Host(other) if handle.same_object(other) == Some(true) => Some(true),
            _ => None,
        });
    }
    (crate::runtime::host_events::DECLARED_TYPE_METHODS.equals)(handle, other, nested)
}

pub(crate) const DFU_CODEC_METHODS: Methods = Methods {
    to_string: text,
    hash_code: crate::runtime::host_events::DECLARED_TYPE_METHODS.hash_code,
    equals: dfu_equals,
    instance_of,
    crosses_jars: crosses,
    compare_to: None,
};

pub(crate) fn dfu_codec_types(key: &str) -> &'static [&'static str] {
    let tag = key
        .split(',')
        .next()
        .unwrap_or_default()
        .strip_prefix('r')
        .unwrap_or_default();
    let declared = key
        .split(',')
        .nth(1)
        .and_then(|part| part.strip_prefix('r'));
    if matches!(tag, FIELD | OPTIONAL | MAP_XMAP | UNIT | RECORD_MAP)
        || (tag == CONSTANT && declared == Some(MAP_CODEC))
    {
        MAP_TYPES
    } else if tag == GETTER {
        BUILDER_TYPES
    } else if tag == INSTANCE {
        INSTANCE_TYPES
    } else if tag == PRODUCT || tag == APPLIED || tag == POINT {
        PRODUCT_TYPES
    } else if tag == LIFECYCLE {
        LIFECYCLE_TYPES
    } else {
        CODEC_TYPES
    }
}

pub(crate) fn codec_type(value: &Value) -> Option<&'static str> {
    let Value::Host(handle) = value else {
        return None;
    };
    (handle.kind() == HostKind::DfuCodec).then(|| dfu_codec_types(handle.key())[0])
}

pub(crate) fn static_field(r: &MethodRef) -> Option<Value> {
    if matches!(
        (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()),
        (
            "net/minecraft/resources/Identifier" | "net/minecraft/core/BlockPos",
            "CODEC",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/world/item/crafting/Recipe$CommonInfo",
            "MAP_CODEC",
            "Lcom/mojang/serialization/MapCodec;"
        ) | (
            "net/minecraft/world/item/crafting/Ingredient",
            "CODEC",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/world/item/ItemStackTemplate",
            "CODEC",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/world/item/ItemStackTemplate",
            "MAP_CODEC",
            "Lcom/mojang/serialization/MapCodec;"
        ) | (
            "net/minecraft/core/component/DataComponentPatch",
            "CODEC",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/world/item/Item",
            "CODEC",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/util/ExtraCodecs",
            "JSON"
                | "POSITIVE_INT"
                | "NON_NEGATIVE_INT"
                | "POSITIVE_FLOAT"
                | "NON_NEGATIVE_FLOAT"
                | "PATTERN"
                | "NON_EMPTY_STRING",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/advancements/predicates/ItemPredicate",
            "CODEC",
            "Lcom/mojang/serialization/Codec;"
        ) | (
            "net/minecraft/util/valueproviders/IntProviders",
            "CODEC" | "NON_NEGATIVE_CODEC" | "POSITIVE_CODEC",
            "Lcom/mojang/serialization/Codec;"
        )
    ) {
        return Some(constant(
            &r.descriptor[1..r.descriptor.len() - 1],
            &r.owner,
            &r.name,
        ));
    }
    if r.owner != CODEC
        || !matches!(
            r.descriptor.as_str(),
            "Lcom/mojang/serialization/codecs/PrimitiveCodec;"
                | "Lcom/mojang/serialization/Codec;"
                | "Lcom/mojang/serialization/MapCodec;"
        )
    {
        return None;
    }
    let names = [
        "BOOL",
        "BYTE",
        "SHORT",
        "INT",
        "LONG",
        "FLOAT",
        "DOUBLE",
        "STRING",
        "BYTE_BUFFER",
        "INT_STREAM",
        "LONG_STREAM",
        "PASSTHROUGH",
        "EMPTY",
    ];
    names
        .contains(&r.name.as_str())
        .then(|| constant(&r.descriptor[1..r.descriptor.len() - 1], &r.owner, &r.name))
}

/// If `handle` is a static `final` `DfuCodec` constant produced by [`static_field`], returns
/// `(owner, field_name)`. Derived codecs (e.g. `fieldOf`, `listOf`, `xmap`) return `None`.
pub(crate) fn static_constant_parts(handle: &HostRef) -> Option<(String, String)> {
    if handle.kind() != HostKind::DfuCodec {
        return None;
    }
    let values = handle.values()?;
    match values.as_slice() {
        [
            Value::Ref(Some(tag)),
            Value::Ref(Some(_declared)),
            Value::Ref(Some(owner)),
            Value::Ref(Some(name)),
        ] if tag == CONSTANT => Some((owner.clone(), name.clone())),
        _ => None,
    }
}

fn field_name(args: &[Value]) -> Result<String, String> {
    let Some(Value::Ref(Some(name))) = args.first() else {
        return Err("DFU codec field name is not a String".into());
    };
    if name.len() > MAX_FIELD_NAME_BYTES {
        return Err(format!(
            "DFU codec field-name budget exceeded: current {}, maximum {}",
            name.len(),
            MAX_FIELD_NAME_BYTES
        ));
    }
    Ok(name.clone())
}

fn refuse(host: &mut dyn Host, r: &MethodRef, reason: String) -> Option<Value> {
    host.dfu_codec_refused(format!(
        "{}#{}{}: {}",
        r.owner, r.name, r.descriptor, reason
    ));
    None
}

fn build(host: &mut dyn Host, r: &MethodRef, tag: &str, values: Vec<Value>) -> Option<Value> {
    match node(host, tag, values) {
        Ok(value) => Some(value),
        Err(reason) => refuse(host, r, reason),
    }
}

fn optional_parts(descriptor: &str, args: &[Value]) -> Option<(Value, Value, Value)> {
    match descriptor {
        "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;" => {
            Some((Value::Void, Value::Void, Value::Void))
        }
        "(Ljava/lang/String;Ljava/lang/Object;)Lcom/mojang/serialization/MapCodec;" => {
            Some((args.get(1)?.clone(), Value::Void, Value::Void))
        }
        "(Ljava/lang/String;Ljava/lang/Object;Lcom/mojang/serialization/Lifecycle;)Lcom/mojang/serialization/MapCodec;" => {
            Some((
                args.get(1)?.clone(),
                lifecycle("experimental"),
                args.get(2)?.clone(),
            ))
        }
        "(Ljava/lang/String;Lcom/mojang/serialization/Lifecycle;Ljava/lang/Object;Lcom/mojang/serialization/Lifecycle;)Lcom/mojang/serialization/MapCodec;" => {
            Some((
                args.get(2)?.clone(),
                args.get(1)?.clone(),
                args.get(3)?.clone(),
            ))
        }
        _ => None,
    }
}

fn receiver_held_value(value: &Value) -> Option<Value> {
    held_values(value)?.get(2).cloned()
}

fn unit_source(value: &Value) -> Option<Value> {
    let tag = tag(value)?;
    matches!(tag.as_str(), UNIT | UNIT_CODEC).then(|| receiver_held_value(value))?
}

/// Evaluate a `MapCodec.unit` / `Codec.unit` value or supplier callback.
///
/// Returns `Ok(None)` if evaluating the callback triggered any counted unknown call (including
/// throwing after a counted unknown call) or if the callback could not be invoked, so the
/// enclosing codec operation is counted rather than answering with a value derived from an
/// unmodelled call.
fn unit_value<H: Host>(
    runtime: &mut Runtime<'_, H>,
    source: &Value,
) -> Result<Option<Value>, NativeError> {
    if !is_callback(source) {
        return Ok(Some(source.clone()));
    }
    let before = runtime.host.counted_unknown_calls();
    match runtime.invoke_callback(source, &[]) {
        Ok(Some(value)) => {
            if runtime.host.counted_unknown_calls() != before {
                Ok(None)
            } else {
                Ok(Some(value))
            }
        }
        Ok(None) => Ok(None),
        Err(NativeError::UncaughtException { .. })
            if runtime.host.counted_unknown_calls() != before =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

fn value_text<H: Host>(
    _runtime: &mut Runtime<'_, H>,
    value: &Value,
) -> Result<Option<String>, NativeError> {
    Ok(match value {
        Value::Ref(Some(text)) => Some(text.clone()),
        Value::Ref(None) => Some("null".to_owned()),
        Value::Int(value) => Some(value.to_string()),
        Value::Long(value) => Some(value.to_string()),
        Value::Float(value) => Some(value.to_string()),
        _ => None,
    })
}

fn runtime_text<H: Host>(
    runtime: &mut Runtime<'_, H>,
    value: &Value,
) -> Result<Option<String>, NativeError> {
    let Some(handle) = (match value {
        Value::Host(handle) if handle.kind() == HostKind::DfuCodec => Some(handle),
        _ => None,
    }) else {
        return Ok(None);
    };
    let values = handle.held();
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(None);
    };
    match kind.as_str() {
        UNIT | UNIT_CODEC => {
            let Some(source) = values.get(2) else {
                return Ok(None);
            };
            let Some(value) = unit_value(runtime, source)? else {
                return Ok(None);
            };
            Ok(value_text(runtime, &value)?.map(|text| format!("Unit[{text}]")))
        }
        FIELD | OPTIONAL => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return Ok(None);
            };
            let Some(inner) = runtime_text(runtime, inner)? else {
                return Ok(None);
            };
            let mut text = if kind == FIELD {
                format!("Field[{name}: {inner}]")
            } else {
                format!("OptionalFieldCodec[{name}: {inner}]")
            };
            if kind == OPTIONAL {
                if !matches!(values.get(6), Some(Value::Void) | None)
                    || !matches!(values.get(7), Some(Value::Void) | None)
                {
                    text.push_str("[flatXmapped]");
                } else if !matches!(values.get(5), Some(Value::Void) | None) {
                    text.push_str("[xmapped]");
                }
            }
            Ok(Some(text))
        }
        RECORD | RECORD_MAP => {
            if matches!(values.get(2), Some(Value::Ref(None))) {
                Err(null_record_npe("decoder"))
            } else {
                Ok(None)
            }
        }
        MAP_TO_CODEC => {
            if values.get(2).is_some_and(is_null_record_codec) {
                Err(null_record_npe("decoder"))
            } else {
                Ok(None)
            }
        }
        XMAP | MAP_XMAP => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            Ok(runtime_text(runtime, inner)?.map(|text| format!("{text}[xmapped]")))
        }
        FLAT_XMAP | COMAP_FLAT_MAP => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            let suffix = if kind == FLAT_XMAP {
                "flatXmapped"
            } else {
                "comapFlatMapped"
            };
            Ok(runtime_text(runtime, inner)?.map(|text| format!("{text}[{suffix}]")))
        }
        NON_EMPTY_LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(None);
            };
            Ok(runtime_text(runtime, inner)?.map(|text| format!("{text}[flatXmapped]")))
        }
        COMPACT_LIST => {
            let (Some(elem), Some(list)) = (values.get(2), values.get(3)) else {
                return Ok(None);
            };
            let (Some(list_text), Some(elem_text)) =
                (runtime_text(runtime, list)?, runtime_text(runtime, elem)?)
            else {
                return Ok(None);
            };
            Ok(Some(format!(
                "EitherCodec[first={list_text}, second={elem_text}][xmapped]"
            )))
        }
        OR_COMPRESSED => {
            let (Some(normal), Some(compressed)) = (values.get(2), values.get(3)) else {
                return Ok(None);
            };
            let (Some(normal_text), Some(compressed_text)) = (
                runtime_text(runtime, normal)?,
                runtime_text(runtime, compressed)?,
            ) else {
                return Ok(None);
            };
            Ok(Some(format!(
                "{normal_text} orCompressed {compressed_text}"
            )))
        }
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return Ok(None);
            };
            Ok(constant_text(owner, name).map(str::to_owned))
        }
        _ => Ok(None),
    }
}

fn product_arity_from_descriptor(descriptor: &str) -> Option<usize> {
    descriptor
        .rsplit_once("$P")?
        .1
        .strip_suffix(';')?
        .parse()
        .ok()
}

fn product_parts(value: &Value) -> Option<(usize, Vec<Value>)> {
    let values = held_values(value)?;
    if tag(value).as_deref() != Some(PRODUCT) {
        return None;
    }
    let Value::Int(arity) = values.get(2)? else {
        return None;
    };
    let arity = usize::try_from(*arity).ok()?;
    let parts = values.get(3..3 + arity)?.to_vec();
    (parts.len() == arity).then_some((arity, parts))
}

/// A counted product keeps DFU's non-null construction invariant after a bounded graph refusal.
/// It carries only its arity; component reads remain unknown calls rather than fabricated values.
fn opaque_product(arity: usize) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DfuCodec,
        &[
            Value::Ref(Some(PRODUCT.to_owned())),
            Value::Long(NEXT_NODE.fetch_add(1, Ordering::Relaxed) as i64),
            Value::Int(arity as i32),
        ],
    ))
}

fn opaque_app() -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DfuCodec,
        &[
            Value::Ref(Some(APPLIED.to_owned())),
            Value::Long(NEXT_NODE.fetch_add(1, Ordering::Relaxed) as i64),
        ],
    ))
}

/// Counted fallback for a vanilla product constructor whose full codec graph is over budget.
pub(crate) fn counted_product(host: &mut dyn Host, r: &MethodRef) -> Option<Value> {
    let arity = r
        .descriptor
        .rsplit_once("$P")
        .and_then(|(_, rest)| rest.strip_suffix(';'))
        .and_then(|rest| rest.parse().ok())?;
    if !(1..=16).contains(&arity) {
        return None;
    }
    host.unknown_operand_call(r).ok()?;
    Some(opaque_product(arity))
}

/// Counted fallback for a product application whose receiver was lost after an earlier bounded
/// refusal. The real DFU application is non-null; keeping an opaque App lets the enclosing codec
/// construction remain counted instead of turning the refusal into an impossible receiver NPE.
pub(crate) fn counted_app(host: &mut dyn Host, r: &MethodRef) -> Option<Value> {
    host.unknown_operand_call(r).ok()?;
    Some(opaque_app())
}

fn product_arity(value: &Value) -> Option<usize> {
    let values = held_values(value)?;
    if tag(value).as_deref() != Some(PRODUCT) {
        return None;
    }
    let Value::Int(arity) = values.get(2)? else {
        return None;
    };
    usize::try_from(*arity)
        .ok()
        .filter(|arity| (1..=16).contains(arity))
}

fn product_and_values(receiver: &Value, argument: &Value) -> Option<Vec<Value>> {
    // An opaque product carries only its arity.  Treating it as one component
    // would let an exact product meet the descriptor's arity and fabricate a
    // precise result after a counted refusal.
    if (product_arity(receiver).is_some() && product_parts(receiver).is_none())
        || (product_arity(argument).is_some() && product_parts(argument).is_none())
    {
        return None;
    }
    let (_, receiver_parts) = product_parts(receiver)?;
    let mut values = receiver_parts;
    if let Some((_, argument_parts)) = product_parts(argument) {
        values.extend(argument_parts);
    } else {
        values.push(argument.clone());
    }
    Some(values)
}

fn runtime_refuse<H: Host>(
    runtime: &mut Runtime<'_, H>,
    r: &MethodRef,
    reason: String,
) -> Result<Option<Value>, NativeError> {
    Ok(refuse(runtime.host, r, reason))
}

fn runtime_record_builder<H: Host>(
    runtime: &mut Runtime<'_, H>,
    r: &MethodRef,
    args: &[Value],
    output_tag: &str,
) -> Result<Option<Value>, NativeError> {
    let Some(callback) = args.first().filter(|value| is_callback(value)) else {
        return Ok(None);
    };
    let instance = match node(runtime.host, INSTANCE, Vec::new()) {
        Ok(value) => value,
        Err(reason) => return runtime_refuse(runtime, r, reason),
    };
    let declared = if output_tag == RECORD_MAP {
        MAP_CODEC
    } else {
        CODEC
    };
    let before = runtime.host.counted_unknown_calls();
    let app_result = runtime.invoke_callback(callback, &[instance]);
    let counted_delta = runtime.host.counted_unknown_calls() != before;
    let app_opt = match app_result {
        Ok(value) => value,
        Err(NativeError::UncaughtException { .. }) if counted_delta => {
            runtime_refuse(
                runtime,
                r,
                "RecordCodecBuilder callback threw after a counted unknown call".into(),
            )?;
            runtime.host.unknown_operand_call(r)?;
            return Ok(Some(crate::runtime::host_codec::opaque_codec(declared)));
        }
        Err(err) => return Err(err),
    };
    if counted_delta {
        runtime_refuse(
            runtime,
            r,
            "RecordCodecBuilder callback invoked a counted unknown call".into(),
        )?;
        runtime.host.unknown_operand_call(r)?;
        return Ok(Some(crate::runtime::host_codec::opaque_codec(declared)));
    }
    let Some(app) = app_opt else {
        runtime_refuse(
            runtime,
            r,
            "RecordCodecBuilder callback returned null".into(),
        )?;
        runtime.host.unknown_operand_call(r)?;
        return Ok(Some(crate::runtime::host_codec::opaque_codec(declared)));
    };
    if matches!(app, Value::Ref(None)) {
        // In DFU 10.0.21, `RecordCodecBuilder.create(i -> null)` and `mapCodec(i -> null)`
        // succeed and return a `MapCodecCodec(RecordCodecBuilder$2(null))` / `RecordCodecBuilder$2(null)`;
        // later calls (`toString`, `decode`, `keys` -> `.decoder`; `encode` -> `.encoder`)
        // dereference `this.val$builder` and throw Java's helpful NPE.
        return match node(runtime.host, output_tag, vec![Value::Ref(None)]) {
            Ok(value) => Ok(Some(value)),
            Err(reason) => {
                runtime_refuse(runtime, r, reason)?;
                runtime.host.unknown_operand_call(r)?;
                Ok(Some(crate::runtime::host_codec::opaque_codec(declared)))
            }
        };
    }
    if matches!(app, Value::Void) {
        runtime_refuse(
            runtime,
            r,
            "RecordCodecBuilder callback returned void".into(),
        )?;
        runtime.host.unknown_operand_call(r)?;
        return Ok(Some(crate::runtime::host_codec::opaque_codec(declared)));
    }
    if !matches!(tag(&app).as_deref(), Some(APPLIED) | Some(POINT)) || is_opaque_app(&app) {
        runtime_refuse(
            runtime,
            r,
            if is_opaque_app(&app) {
                "RecordCodecBuilder callback returned an opaque App node".into()
            } else {
                "RecordCodecBuilder callback did not return an App node".into()
            },
        )?;
        runtime.host.unknown_operand_call(r)?;
        return Ok(Some(crate::runtime::host_codec::opaque_codec(declared)));
    }
    match node(runtime.host, output_tag, vec![app]) {
        Ok(value) => Ok(Some(value)),
        Err(reason) => {
            runtime_refuse(runtime, r, reason)?;
            runtime.host.unknown_operand_call(r)?;
            Ok(Some(crate::runtime::host_codec::opaque_codec(declared)))
        }
    }
}

/// Runtime-dependent members of the unit MapCodec nodes. Construction stays in [`invoke`]
/// because it only needs the host's per-jar budget; execution needs the callback/runtime.
#[inline(never)]
pub(crate) fn runtime_instance_call<H: Host>(
    runtime: &mut Runtime<'_, H>,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    if receiver.is_none() {
        if matches!(
            r.owner.as_str(),
            COLLECTION_PREDICATE_OWNER
                | COLLECTION_CONTENTS_PREDICATE_OWNER
                | COLLECTION_COUNTS_PREDICATE_OWNER
        ) && r.name == "codec"
            && r.descriptor == "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;"
            && matches!(args.first(), Some(Value::Ref(None)))
        {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        if r.owner == "com/mojang/serialization/Lifecycle"
            && r.descriptor == "()Lcom/mojang/serialization/Lifecycle;"
        {
            return Ok(match r.name.as_str() {
                "stable" => Some(lifecycle("stable")),
                "experimental" => Some(lifecycle("experimental")),
                _ => None,
            });
        }
        if r.owner == RECORD_BUILDER {
            if r.name == "instance"
                && r.descriptor == "()Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;"
            {
                return Ok(Some(match node(runtime.host, INSTANCE, Vec::new()) {
                    Ok(value) => value,
                    Err(reason) => {
                        return runtime_refuse(runtime, r, reason);
                    }
                }));
            }
            if r.name == "create"
                && r.descriptor == "(Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;"
            {
                return runtime_record_builder(runtime, r, args, RECORD);
            }
            if r.name == "mapCodec"
                && r.descriptor
                    == "(Ljava/util/function/Function;)Lcom/mojang/serialization/MapCodec;"
            {
                return runtime_record_builder(runtime, r, args, RECORD_MAP);
            }
            if matches!(r.name.as_str(), "stable" | "point")
                && r.descriptor.starts_with("(Ljava/lang/Object;")
            {
                let Some(value) = args.first().cloned() else {
                    return Ok(None);
                };
                let mut values = vec![value];
                values.push(args.get(1).cloned().unwrap_or(Value::Void));
                return match node(runtime.host, POINT, values) {
                    Ok(value) => Ok(Some(value)),
                    Err(reason) => runtime_refuse(runtime, r, reason),
                };
            }
        }
        if r.owner == DATA_RESULT
            && r.name == "success"
            && r.descriptor == "(Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;"
        {
            return Ok(args
                .first()
                .cloned()
                .map(|v| runtime.data_result("success", v)));
        }
        if r.owner == DATA_RESULT
            && r.name == "error"
            && r.descriptor
                == "(Ljava/util/function/Supplier;)Lcom/mojang/serialization/DataResult;"
        {
            return Ok(args
                .first()
                .cloned()
                .map(|s| runtime.data_result("error", s)));
        }
        if r.owner == DATA_RESULT
            && r.name == "error"
            && r.descriptor
                == "(Ljava/util/function/Supplier;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;"
        {
            let (Some(supplier), Some(partial)) = (args.first(), args.get(1)) else {
                return Ok(None);
            };
            if matches!(partial, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: None,
                    frame: None,
                });
            }
            return Ok(Some(
                runtime.data_result_error(supplier.clone(), Some(partial.clone())),
            ));
        }
    }
    if r.owner == DATA_RESULT && r.name == "result" && r.descriptor == "()Ljava/util/Optional;" {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        return match runtime.read_data_result(receiver) {
            Ok(Value::Ref(None)) => Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            }),
            Ok(value) => Ok(Some(crate::runtime::optional_wrap(value))),
            Err(None) => Ok(Some(crate::runtime::empty_optional())),
            Err(Some(_)) => Ok(None),
        };
    }
    if r.owner == DATA_RESULT
        && r.name == "resultOrPartial"
        && r.descriptor == "()Ljava/util/Optional;"
    {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        return match runtime.read_data_result(receiver) {
            Ok(Value::Ref(None)) => Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            }),
            Ok(value) => Ok(Some(crate::runtime::optional_wrap(value))),
            Err(None) => Ok(Some(
                runtime
                    .read_data_result_error_partial(receiver)
                    .map(crate::runtime::optional_wrap)
                    .unwrap_or_else(crate::runtime::empty_optional),
            )),
            Err(Some(_)) => Ok(None),
        };
    }
    if r.owner == DATA_RESULT && r.name == "isSuccess" && r.descriptor == "()Z" {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        return Ok(match runtime.read_data_result(receiver) {
            Ok(_) => Some(Value::Int(1)),
            Err(None) => Some(Value::Int(0)),
            Err(Some(_)) => None,
        });
    }
    if r.owner == DATA_RESULT && r.name == "isError" && r.descriptor == "()Z" {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        return Ok(match runtime.read_data_result(receiver) {
            Ok(_) => Some(Value::Int(0)),
            Err(None) => Some(Value::Int(1)),
            Err(Some(_)) => None,
        });
    }
    if r.owner == DATA_RESULT && r.name == "getOrThrow" && r.descriptor == "()Ljava/lang/Object;" {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        return match runtime.read_data_result(receiver) {
            Ok(value) => Ok(Some(value)),
            Err(None) => {
                let Some(supplier) = runtime.read_data_result_error_supplier(receiver) else {
                    return Ok(None);
                };
                let before = runtime.host.counted_unknown_calls();
                let msg = match runtime.invoke_callback(&supplier, &[])? {
                    Some(Value::Ref(Some(text)))
                        if runtime.host.counted_unknown_calls() == before =>
                    {
                        text
                    }
                    _ => return Ok(None),
                };
                Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalStateException".into(),
                    message: Some(msg),
                    frame: None,
                })
            }
            Err(Some(_)) => Ok(None),
        };
    }
    if r.owner == DATA_RESULT
        && r.name == "map"
        && r.descriptor == "(Ljava/util/function/Function;)Lcom/mojang/serialization/DataResult;"
    {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        let Some(mapper_arg) = args.first() else {
            return Ok(None);
        };
        return match runtime.read_data_result(receiver) {
            Ok(value) => {
                if matches!(mapper_arg, Value::Ref(None)) {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"java.util.function.Function.apply(Object)\" because \"function\" is null"
                                .into(),
                        ),
                        frame: None,
                    });
                }
                if !is_callback(mapper_arg) {
                    return Ok(None);
                }
                let before = runtime.host.counted_unknown_calls();
                match runtime.invoke_callback(mapper_arg, &[value]) {
                    Ok(Some(mapped)) if runtime.host.counted_unknown_calls() == before => {
                        Ok(Some(runtime.data_result("success", mapped)))
                    }
                    Ok(_) => Ok(None),
                    Err(NativeError::UncaughtException { .. })
                        if runtime.host.counted_unknown_calls() != before =>
                    {
                        Ok(None)
                    }
                    Err(err) => Err(err),
                }
            }
            Err(None) => {
                let Some(partial) = runtime.read_data_result_error_partial(receiver) else {
                    return Ok(Some(receiver.clone()));
                };
                if matches!(mapper_arg, Value::Ref(None)) {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: None,
                        frame: None,
                    });
                }
                if !is_callback(mapper_arg) {
                    return Ok(None);
                }
                let Some(supplier) = runtime.read_data_result_error_supplier(receiver) else {
                    return Ok(None);
                };
                let before = runtime.host.counted_unknown_calls();
                match runtime.invoke_callback(mapper_arg, &[partial]) {
                    Ok(Some(mapped)) if runtime.host.counted_unknown_calls() == before => {
                        let next_partial = (!matches!(mapped, Value::Ref(None))).then_some(mapped);
                        Ok(Some(runtime.data_result_error(supplier, next_partial)))
                    }
                    Ok(_) => Ok(None),
                    Err(NativeError::UncaughtException { .. })
                        if runtime.host.counted_unknown_calls() != before =>
                    {
                        Ok(None)
                    }
                    Err(err) => Err(err),
                }
            }
            Err(Some(_)) => Ok(None),
        };
    }
    let Some(receiver) = receiver else {
        return Ok(None);
    };
    let receiver_tag = tag(receiver);
    if receiver_tag.as_deref() == Some(PRODUCT)
        && r.owner.starts_with("com/mojang/datafixers/Products$P")
        && r.name.starts_with('t')
        && r.descriptor
            .starts_with("()Lcom/mojang/datafixers/kinds/App;")
    {
        let Some(index) = r.name[1..]
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
        else {
            return Ok(None);
        };
        let Some((_, parts)) = product_parts(receiver) else {
            return runtime.host.unknown_operand_call(r).map(Some);
        };
        return match parts.get(index).cloned() {
            Some(value) => Ok(Some(value)),
            None => runtime.host.unknown_operand_call(r).map(Some),
        };
    }
    if receiver_tag.as_deref() == Some(INSTANCE)
        && r.owner == "com/mojang/serialization/codecs/RecordCodecBuilder$Instance"
    {
        if matches!(r.name.as_str(), "stable" | "point")
            && r.descriptor.starts_with("(Ljava/lang/Object;")
        {
            if args.iter().any(is_opaque_product) {
                runtime.host.unknown_operand_call(r)?;
                return Ok(Some(opaque_app()));
            }
            let Some(value) = args.first().cloned() else {
                return Ok(None);
            };
            let mut values = vec![value];
            values.push(args.get(1).cloned().unwrap_or(Value::Void));
            return match node(runtime.host, POINT, values) {
                Ok(value) => Ok(Some(value)),
                Err(reason) => runtime_refuse(runtime, r, reason),
            };
        }
        if r.name == "group" {
            let Some(arity) = product_arity_from_descriptor(&r.descriptor) else {
                return Ok(None);
            };
            if !(1..=16).contains(&arity) || args.len() != arity {
                return runtime_refuse(
                    runtime,
                    r,
                    format!("RecordCodecBuilder group arity {} is outside 1..16", arity),
                );
            }
            if args.iter().any(|arg| {
                is_opaque_product(arg) || crate::runtime::host_codec::opaque_codec_type(arg).is_some()
            }) {
                runtime.host.unknown_operand_call(r)?;
                return Ok(Some(opaque_product(arity)));
            }
            let mut values = vec![Value::Int(arity as i32)];
            values.extend_from_slice(args);
            return match node(runtime.host, PRODUCT, values) {
                Ok(value) => Ok(Some(value)),
                Err(reason) => {
                    runtime_refuse(runtime, r, reason)?;
                    runtime
                        .host
                        .unknown_operand_call(r)
                        .map(|_| Some(opaque_product(arity)))
                }
            };
        }
    }
    if r.owner.starts_with("com/mojang/datafixers/Products$P") && r.name == "and" {
        let Some(argument) = args.first() else {
            return Ok(None);
        };
        // An `and` whose result arity the descriptor does not name is counted, never guessed.
        let Some(arity) = product_arity_from_descriptor(&r.descriptor) else {
            return Ok(None);
        };
        if !(1..=16).contains(&arity) {
            return Ok(None);
        }
        let Some(parts) = product_and_values(receiver, argument) else {
            if is_opaque_product(receiver) || is_opaque_product(argument) {
                runtime.host.unknown_operand_call(r)?;
                return Ok(Some(opaque_product(arity)));
            }
            return Ok(None);
        };
        if parts.len() != arity {
            return Ok(None);
        }
        let mut values = vec![Value::Int(arity as i32)];
        values.extend(parts);
        return match node(runtime.host, PRODUCT, values) {
            Ok(value) => Ok(Some(value)),
            Err(reason) => {
                runtime_refuse(runtime, r, reason)?;
                runtime
                    .host
                    .unknown_operand_call(r)
                    .map(|_| Some(opaque_product(arity)))
            }
        };
    }
    if receiver_tag.as_deref() == Some(PRODUCT)
        && r.owner.starts_with("com/mojang/datafixers/Products$P")
        && r.name == "apply"
    {
        if is_opaque_product(receiver) || args.iter().any(is_opaque_product) {
            runtime.host.unknown_operand_call(r)?;
            return Ok(Some(opaque_app()));
        }
        let Some(constructor) = args.get(1).filter(|value| is_callback(value)) else {
            runtime.host.unknown_operand_call(r)?;
            return Ok(Some(opaque_app()));
        };
        return match node(
            runtime.host,
            APPLIED,
            vec![receiver.clone(), args[0].clone(), constructor.clone()],
        ) {
            Ok(value) => Ok(Some(value)),
            Err(reason) => {
                runtime_refuse(runtime, r, reason)?;
                runtime
                    .host
                    .unknown_operand_call(r)
                    .map(|_| Some(opaque_app()))
            }
        };
    }
    if r.name == "toString" && r.descriptor == "()Ljava/lang/String;" {
        return Ok(runtime_text(runtime, receiver)?.map(|text| Value::Ref(Some(text))));
    }
    if is_null_record_codec(receiver) {
        match (receiver_tag.as_deref(), r.name.as_str()) {
            (Some(RECORD_MAP), "decode" | "keys") => return Err(null_record_npe("decoder")),
            (Some(RECORD_MAP), "encode") => return Err(null_record_npe("encoder")),
            (Some(RECORD | MAP_TO_CODEC), "encode" | "encodeStart") => {
                return Err(null_record_npe("encoder"));
            }
            _ => {}
        }
    }
    let Some(source) = unit_source(receiver) else {
        return Ok(None);
    };
    let tag = tag(receiver).unwrap_or_default();
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("keys", "(Lcom/mojang/serialization/DynamicOps;)Ljava/util/stream/Stream;")
            if tag == UNIT =>
        {
            Ok(Some(runtime.new_stream(
                "java/util/stream/Stream",
                "empty",
                Vec::new(),
            )))
        }
        (
            "decode",
            "(Lcom/mojang/serialization/DynamicOps;Lcom/mojang/serialization/MapLike;)Lcom/mojang/serialization/DataResult;",
        ) if tag == UNIT => {
            let Some(value) = unit_value(runtime, &source)? else {
                return Ok(None);
            };
            if matches!(value, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: None,
                    frame: None,
                });
            }
            Ok(Some(runtime.data_result("success", value)))
        }
        (
            "encode",
            "(Ljava/lang/Object;Lcom/mojang/serialization/DynamicOps;Lcom/mojang/serialization/RecordBuilder;)Lcom/mojang/serialization/RecordBuilder;",
        ) if tag == UNIT => Ok(Some(args.get(2).cloned().unwrap_or(Value::Ref(None)))),
        _ => Ok(None),
    }
}

pub(crate) fn invoke(
    host: &mut dyn Host,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> Option<Value> {
    // Mojang's loot base class is a tiny DFU helper. Mirror its bytecode's
    // optionalFieldOf -> forGetter -> group sequence, including the callback
    // captured by the method reference in the real class.
    if r.owner == "net/minecraft/world/level/storage/loot/functions/LootItemConditionalFunction"
        && r.name == "commonFields"
        && r.descriptor
            == "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P1;"
    {
        let instance = args.first()?;
        if matches!(instance, Value::Ref(None)) {
            return None;
        }
        let codec = constant(
            CODEC,
            "net/minecraft/world/level/storage/loot/predicates/LootItemCondition",
            "CODEC",
        );
        let optional = invoke(
            host,
            &MethodRef {
                owner: CODEC.into(),
                name: "optionalFieldOf".into(),
                descriptor: "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;".into(),
            },
            Some(&codec),
            &[Value::Ref(Some("condition".into()))],
        )?;
        let callback = crate::runtime::callback_marker::lambda(
            r.owner.as_str(),
            11,
            "java/util/function/Function",
            Some(MethodRef {
                owner: r.owner.clone(),
                name: "lambda$commonFields$0".into(),
                descriptor: "(Lnet/minecraft/world/level/storage/loot/functions/LootItemConditionalFunction;)Ljava/util/Optional;".into(),
            }),
            Some(6),
            Vec::new(),
            false,
        );
        let getter = match invoke(
            host,
            &MethodRef {
                owner: MAP_CODEC.into(),
                name: "forGetter".into(),
                descriptor: "(Ljava/util/function/Function;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;".into(),
            },
            Some(&optional),
            &[callback],
        ) {
            Some(getter) => getter,
            None => {
                // The exact getter is known, but this jar has exhausted the bounded callback
                // graph. Count the commonFields call and keep Java's non-null P1 invariant so a
                // following `P1.and` cannot turn a bounded refusal into an impossible NPE.
                host.unknown_operand_call(r).ok()?;
                return Some(opaque_product(1));
            }
        };
        return match build(host, r, PRODUCT, vec![Value::Int(1), getter]) {
            Some(value) => Some(value),
            None => {
                host.unknown_operand_call(r).ok()?;
                Some(opaque_product(1))
            }
        };
    }
    if receiver.is_some_and(|value| crate::runtime::host_codec::opaque_codec_type(value).is_some()) {
        let result = opaque_codec_result(&r.descriptor)?;
        host.unknown_operand_call(r).ok()?;
        return Some(result);
    }
    if r.owner.starts_with("com/mojang/datafixers/Products$P") && r.name == "and" {
        let receiver = receiver?.clone();
        let argument = args.first()?.clone();
        let arity = product_arity_from_descriptor(&r.descriptor)?;
        if !(1..=16).contains(&arity) {
            return None;
        }
        let Some(parts) = product_and_values(&receiver, &argument) else {
            if is_opaque_product(&receiver) || is_opaque_product(&argument) {
                host.unknown_operand_call(r).ok()?;
                return Some(opaque_product(arity));
            }
            return None;
        };
        return (parts.len() == arity).then(|| {
            let mut values = vec![Value::Int(arity as i32)];
            values.extend(parts);
            build(host, r, PRODUCT, values)
        })?;
    }
    if r.owner.starts_with("com/mojang/datafixers/Products$P")
        && r.name == "apply"
        && receiver.is_some_and(is_opaque_product)
    {
        host.unknown_operand_call(r).ok()?;
        return Some(opaque_app());
    }
    match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (
            COLLECTION_PREDICATE_OWNER
            | COLLECTION_CONTENTS_PREDICATE_OWNER
            | COLLECTION_COUNTS_PREDICATE_OWNER,
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => {
            let arg = args.first()?;
            if crate::runtime::host_codec::opaque_codec_type(arg).is_some() {
                host.unknown_operand_call(r).ok()?;
                return Some(crate::runtime::host_codec::opaque_codec(CODEC));
            }
            if !codec_receiver(arg) {
                return None;
            }
            build(
                host,
                r,
                COLLECTION_PREDICATE,
                vec![Value::Ref(Some(r.owner.clone())), arg.clone()],
            )
        }
        ("net/minecraft/util/ExtraCodecs", "intRange", "(II)Lcom/mojang/serialization/Codec;") => {
            let (Some(Value::Int(min)), Some(Value::Int(max))) = (args.first(), args.get(1)) else {
                return None;
            };
            build(host, r, INT_RANGE, vec![Value::Int(*min), Value::Int(*max)])
        }
        (
            "net/minecraft/util/ExtraCodecs",
            "nonEmptyList",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => {
            let arg = args.first()?;
            if !codec_receiver(arg) {
                return None;
            }
            build(host, r, NON_EMPTY_LIST, vec![arg.clone()])
        }
        (
            "net/minecraft/util/ExtraCodecs",
            "compactListCodec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => {
            let elem = args.first()?;
            if !codec_receiver(elem) {
                return None;
            }
            let list = build(host, r, LIST, vec![elem.clone()])?;
            build(host, r, COMPACT_LIST, vec![elem.clone(), list])
        }
        (
            "net/minecraft/util/ExtraCodecs",
            "compactListCodec",
            "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => {
            let (Some(elem), Some(list)) = (args.first(), args.get(1)) else {
                return None;
            };
            if !codec_receiver(elem) || !codec_receiver(list) {
                return None;
            }
            build(host, r, COMPACT_LIST, vec![elem.clone(), list.clone()])
        }
        (
            "net/minecraft/util/ExtraCodecs",
            "orCompressed",
            "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => {
            let (Some(normal), Some(compressed)) = (args.first(), args.get(1)) else {
                return None;
            };
            if !codec_receiver(normal) || !codec_receiver(compressed) {
                return None;
            }
            build(
                host,
                r,
                OR_COMPRESSED,
                vec![normal.clone(), compressed.clone()],
            )
        }
        (CODEC, "floatRange", "(FF)Lcom/mojang/serialization/Codec;") => {
            let (Some(Value::Float(min)), Some(Value::Float(max))) = (args.first(), args.get(1))
            else {
                return None;
            };
            build(
                host,
                r,
                FLOAT_RANGE,
                vec![Value::Float(*min), Value::Float(*max)],
            )
        }
        (
            "net/minecraft/util/valueproviders/IntProviders",
            "codec",
            "(II)Lcom/mojang/serialization/Codec;",
        ) => {
            let (Some(Value::Int(min)), Some(Value::Int(max))) = (args.first(), args.get(1)) else {
                return None;
            };
            build(
                host,
                r,
                INT_PROVIDER_CODEC,
                vec![Value::Int(*min), Value::Int(*max)],
            )
        }
        (
            "net/minecraft/util/valueproviders/IntProviders",
            "validateCodec",
            "(IILcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) => {
            let (Some(Value::Int(min)), Some(Value::Int(max)), Some(inner)) =
                (args.first(), args.get(1), args.get(2))
            else {
                return None;
            };
            if !codec_receiver(inner) {
                return None;
            }
            build(
                host,
                r,
                INT_PROVIDER_CODEC,
                vec![Value::Int(*min), Value::Int(*max), inner.clone()],
            )
        }
        (MAP_CODEC, "unit", "(Ljava/lang/Object;)Lcom/mojang/serialization/MapCodec;")
        | (
            MAP_CODEC,
            "unit",
            "(Ljava/util/function/Supplier;)Lcom/mojang/serialization/MapCodec;",
        ) => build(host, r, UNIT, vec![args.first().cloned()?]),
        (
            CODEC | PRIMITIVE,
            "fieldOf",
            "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;",
        ) => {
            let inner = receiver.filter(|value| codec_receiver(value))?.clone();
            let name = match field_name(args) {
                Ok(name) => name,
                Err(reason) => return refuse(host, r, reason),
            };
            build(
                host,
                r,
                FIELD,
                vec![
                    inner,
                    Value::Ref(Some(name)),
                    Value::Ref(Some("required".to_owned())),
                    Value::Void,
                    Value::Void,
                ],
            )
        }
        (CODEC | PRIMITIVE, "optionalFieldOf", descriptor)
            if descriptor.starts_with("(Ljava/lang/String;")
                && descriptor.ends_with(")Lcom/mojang/serialization/MapCodec;") =>
        {
            let inner = receiver.filter(|value| codec_receiver(value))?.clone();
            let name = match field_name(args) {
                Ok(name) => name,
                Err(reason) => return refuse(host, r, reason),
            };
            let (default, field_lifecycle, default_lifecycle) = optional_parts(descriptor, args)?;
            build(
                host,
                r,
                OPTIONAL,
                vec![
                    inner,
                    Value::Ref(Some(name)),
                    Value::Ref(Some("optional".to_owned())),
                    default,
                    field_lifecycle,
                    default_lifecycle,
                ],
            )
        }
        (
            MAP_CODEC,
            "forGetter",
            "(Ljava/util/function/Function;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
        ) => {
            let inner = receiver.filter(|value| map_receiver(value))?.clone();
            let getter = args.first().filter(|value| is_callback(value))?.clone();
            build(host, r, GETTER, vec![inner, getter])
        }
        (MAP_CODEC, name, descriptor)
            if matches!(name, "orElse" | "orElseGet")
                && descriptor.ends_with(")Lcom/mojang/serialization/MapCodec;") =>
        {
            let inner = receiver.filter(|value| map_receiver(value))?.clone();
            let fallback = if args.len() >= 2 {
                args.get(1).cloned()
            } else {
                args.first().cloned()
            };
            build(
                host,
                r,
                OR_ELSE,
                vec![inner, fallback.unwrap_or(Value::Void)],
            )
        }
        (MAP_CODEC, "codec", "()Lcom/mojang/serialization/Codec;") => {
            let receiver = receiver.filter(|value| map_receiver(value))?;
            match tag(receiver).as_deref() {
                Some(UNIT) => build(host, r, UNIT_CODEC, vec![receiver_held_value(receiver)?]),
                Some(
                    RECORD_MAP | FIELD | OPTIONAL | MAP_XMAP | FLAT_XMAP | COMAP_FLAT_MAP | OR_ELSE,
                ) => build(host, r, MAP_TO_CODEC, vec![receiver.clone()]),
                Some(CONSTANT) => {
                    let values = held_values(receiver)?;
                    match (values.get(2), values.get(3)) {
                        (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name))))
                            if matches!(
                                (owner.as_str(), name.as_str()),
                                (
                                    "net/minecraft/world/item/crafting/Recipe$CommonInfo",
                                    "MAP_CODEC"
                                ) | ("net/minecraft/world/item/ItemStackTemplate", "MAP_CODEC")
                            ) =>
                        {
                            build(host, r, MAP_TO_CODEC, vec![receiver.clone()])
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        (CODEC | PRIMITIVE, "listOf", descriptor)
            if (descriptor == "()Lcom/mojang/serialization/Codec;"
                || descriptor == "(II)Lcom/mojang/serialization/Codec;") =>
        {
            let inner = receiver.filter(|value| codec_receiver(value))?.clone();
            let mut values = vec![inner];
            if descriptor == "(II)Lcom/mojang/serialization/Codec;" {
                values.push(args.first().cloned()?);
                values.push(args.get(1).cloned()?);
            }
            build(host, r, LIST, values)
        }
        (
            CODEC | PRIMITIVE | MAP_CODEC,
            "flatXmap",
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
        )
        | (
            CODEC | PRIMITIVE | MAP_CODEC,
            "comapFlatMap",
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
        )
        | (
            MAP_CODEC,
            "flatXmap",
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/MapCodec;",
        ) => {
            let inner = receiver?;
            let is_map = map_codec(inner);
            if (r.owner == MAP_CODEC && !is_map) || (r.owner != MAP_CODEC && is_map) {
                return None;
            }
            if !is_map && !codec_receiver(inner) || is_map && !map_receiver(inner) {
                return None;
            }
            let to = args.first().filter(|value| is_callback(value))?.clone();
            let from = args.get(1).filter(|value| is_callback(value))?.clone();
            build(
                host,
                r,
                if r.name == "flatXmap" {
                    FLAT_XMAP
                } else {
                    COMAP_FLAT_MAP
                },
                vec![inner.clone(), to, from],
            )
        }
        (
            CODEC | PRIMITIVE | MAP_CODEC,
            "xmap",
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
        )
        | (
            CODEC | PRIMITIVE | MAP_CODEC,
            "xmap",
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/MapCodec;",
        ) => {
            let inner = receiver?;
            let is_map = map_codec(inner);
            if (r.owner == MAP_CODEC && !is_map) || (r.owner != MAP_CODEC && is_map) {
                return None;
            }
            if !is_map && !codec_receiver(inner) || is_map && !map_receiver(inner) {
                return None;
            }
            let to = args.first().filter(|value| is_callback(value))?.clone();
            let from = args.get(1).filter(|value| is_callback(value))?.clone();
            build(
                host,
                r,
                if is_map { MAP_XMAP } else { XMAP },
                vec![inner.clone(), to, from],
            )
        }
        _ => None,
    }
}

/// Invoke a mod callback and reject the result if any inner call was counted as unknown.
fn invoke_callback_exact<H: Host>(
    runtime: &mut Runtime<'_, H>,
    cb: &Value,
    args: &[Value],
    label: &str,
) -> Result<Result<Value, crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    let before = runtime.host.counted_unknown_calls();
    match runtime.invoke_callback(cb, args) {
        Ok(Some(value)) => {
            if runtime.host.counted_unknown_calls() != before {
                Ok(Err(DecodeError::Unmodelled(format!(
                    "counted unknown call inside {label}"
                ))))
            } else {
                Ok(Ok(value))
            }
        }
        Ok(None) => Ok(Err(DecodeError::Unmodelled(format!(
            "{label} callback could not be invoked"
        )))),
        Err(NativeError::UncaughtException { class, message, .. }) => {
            if runtime.host.counted_unknown_calls() != before {
                Ok(Err(DecodeError::Unmodelled(format!(
                    "counted unknown call before exception in {label}"
                ))))
            } else {
                Ok(Err(DecodeError::Invalid(format!(
                    "{}{}",
                    class.replace('/', "."),
                    message.map(|m| format!(": {m}")).unwrap_or_default()
                ))))
            }
        }
        Err(other) => Err(other),
    }
}

fn unit_value_exact<H: Host>(
    runtime: &mut Runtime<'_, H>,
    source: &Value,
) -> Result<Result<Value, crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    match unit_value(runtime, source)? {
        Some(value) => Ok(Ok(value)),
        None => Ok(Err(DecodeError::Unmodelled(
            "counted unknown call inside MapCodec.unit supplier".into(),
        ))),
    }
}

/// Result of converting a [`DfuNumber`] to a Java primitive for DFU `PrimitiveCodec`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NumConv<T> {
    /// Exact Java/DFU answer matching the real `DynamicOps` (`JsonOps` or `NbtOps`).
    Ok(T),
    /// Cannot be answered without guessing (e.g. Gson `NumberLimits.parseBigDecimal`
    /// throws `NumberFormatException`, or a pre-parsed `serde_json::Number` discarded
    /// the original decimal spelling at a rounding/truncation boundary). Caller counts.
    Unmodelled(&'static str),
}

/// Returns `true` iff `f` sits on an exact IEEE-754 `f32` rounding midpoint (normal,
/// subnormal, underflow-to-zero, or overflow-to-infinity) or is non-finite.
///
/// When `serde_json` (with `float_roundtrip`) parsed a decimal JSON token into `f`,
/// single-rounded `Float.parseFloat(text)` is guaranteed to equal `f as f32` iff
/// `!is_f32_midpoint(f)`. At a midpoint, two decimals strictly below and above the
/// midpoint both round to `f` in `f64` yet round to different `f32` values (for
/// example `1.00000005960464478`, `3.4028235677973366e38`, `7.006492321624085e-46`).
pub(crate) fn is_f32_midpoint(f: f64) -> bool {
    let bits = f.abs().to_bits();
    let exp_bits = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & 0x000f_ffff_ffff_ffff;
    if exp_bits == 0x7ff {
        return true;
    }
    if exp_bits == 0 {
        return false;
    }
    let exp = exp_bits - 1023;
    if (-126..=127).contains(&exp) {
        (frac & 0x1fff_ffff) == 0x1000_0000
    } else if (-149..=-127).contains(&exp) {
        let half_bit = 1u64 << ((-98 - exp) as u32);
        let mask = (half_bit << 1) - 1;
        (frac & mask) == half_bit
    } else if exp == -150 {
        frac == 0
    } else {
        false
    }
}

/// A numeric value supplied to a DFU codec decode, preserving its `DynamicOps` carrier:
/// raw JSON decimal text (`JsonOps` / Gson `LazilyParsedNumber`), an exact NBT numeric
/// tag (`NbtOps`), or a pre-parsed `serde_json::Number`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DfuNumber {
    JsonText(String),
    NbtByte(i8),
    NbtShort(i16),
    NbtInt(i32),
    NbtLong(i64),
    NbtFloat(u32),
    NbtDouble(u64),
    Serde(serde_json::Number),
}

impl std::fmt::Display for DfuNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::JsonText(text) => f.write_str(text),
            Self::NbtByte(n) => write!(f, "{n}"),
            Self::NbtShort(n) => write!(f, "{n}"),
            Self::NbtInt(n) => write!(f, "{n}"),
            Self::NbtLong(n) => write!(f, "{n}"),
            Self::NbtFloat(bits) => write!(f, "{}", f32::from_bits(*bits)),
            Self::NbtDouble(bits) => write!(f, "{}", f64::from_bits(*bits)),
            Self::Serde(num) => write!(f, "{num}"),
        }
    }
}

impl DfuNumber {
    fn json_text_low_bits(text: &str) -> NumConv<u64> {
        if let Some(n) = crate::runtime::gson_tree::java_long(text) {
            return NumConv::Ok(n as u64);
        }
        match crate::runtime::gson_tree::big_decimal_low_bits(text) {
            Ok(Some(bits)) => NumConv::Ok(bits),
            Ok(None) => NumConv::Unmodelled("unparsed JSON number token for integer codec"),
            Err(_) => {
                NumConv::Unmodelled("JSON number exceeds Gson NumberLimits (NumberFormatException)")
            }
        }
    }

    pub(crate) fn to_byte(&self) -> NumConv<i8> {
        match self.to_int() {
            NumConv::Ok(n) => NumConv::Ok(n as i8),
            NumConv::Unmodelled(why) => NumConv::Unmodelled(why),
        }
    }

    pub(crate) fn to_short(&self) -> NumConv<i16> {
        match self.to_int() {
            NumConv::Ok(n) => NumConv::Ok(n as i16),
            NumConv::Unmodelled(why) => NumConv::Unmodelled(why),
        }
    }

    pub(crate) fn to_int(&self) -> NumConv<i32> {
        match self {
            Self::JsonText(text) => match Self::json_text_low_bits(text) {
                NumConv::Ok(bits) => NumConv::Ok(bits as i32),
                NumConv::Unmodelled(why) => NumConv::Unmodelled(why),
            },
            Self::NbtByte(n) => NumConv::Ok(i32::from(*n)),
            Self::NbtShort(n) => NumConv::Ok(i32::from(*n)),
            Self::NbtInt(n) => NumConv::Ok(*n),
            Self::NbtLong(n) => NumConv::Ok(*n as i32),
            Self::NbtFloat(bits) => NumConv::Ok(f32::from_bits(*bits) as i32),
            Self::NbtDouble(bits) => NumConv::Ok(f64::from_bits(*bits) as i32),
            Self::Serde(num) => {
                if let Some(i) = num.as_i64() {
                    NumConv::Ok(i as i32)
                } else if let Some(u) = num.as_u64() {
                    NumConv::Ok(u as i32)
                } else {
                    NumConv::Unmodelled(
                        "pre-parsed JSON float lost decimal spelling for integer codec",
                    )
                }
            }
        }
    }

    pub(crate) fn to_long(&self) -> NumConv<i64> {
        match self {
            Self::JsonText(text) => match Self::json_text_low_bits(text) {
                NumConv::Ok(bits) => NumConv::Ok(bits as i64),
                NumConv::Unmodelled(why) => NumConv::Unmodelled(why),
            },
            Self::NbtByte(n) => NumConv::Ok(i64::from(*n)),
            Self::NbtShort(n) => NumConv::Ok(i64::from(*n)),
            Self::NbtInt(n) => NumConv::Ok(i64::from(*n)),
            Self::NbtLong(n) => NumConv::Ok(*n),
            Self::NbtFloat(bits) => NumConv::Ok(f32::from_bits(*bits) as i64),
            Self::NbtDouble(bits) => NumConv::Ok(f64::from_bits(*bits) as i64),
            Self::Serde(num) => {
                if let Some(i) = num.as_i64() {
                    NumConv::Ok(i)
                } else if let Some(u) = num.as_u64() {
                    NumConv::Ok(u as i64)
                } else {
                    NumConv::Unmodelled(
                        "pre-parsed JSON float lost decimal spelling for long codec",
                    )
                }
            }
        }
    }

    pub(crate) fn to_float_bits(&self) -> NumConv<u32> {
        match self {
            Self::JsonText(text) => match text.parse::<f32>() {
                Ok(v) => NumConv::Ok(v.to_bits()),
                Err(_) => NumConv::Unmodelled("unparsed JSON number token for float codec"),
            },
            Self::NbtByte(n) => NumConv::Ok(f32::from(*n).to_bits()),
            Self::NbtShort(n) => NumConv::Ok(f32::from(*n).to_bits()),
            Self::NbtInt(n) => NumConv::Ok((*n as f32).to_bits()),
            Self::NbtLong(n) => NumConv::Ok((*n as f32).to_bits()),
            Self::NbtFloat(bits) => NumConv::Ok(*bits),
            Self::NbtDouble(bits) => NumConv::Ok((f64::from_bits(*bits) as f32).to_bits()),
            Self::Serde(num) => {
                if let Some(i) = num.as_i64() {
                    NumConv::Ok((i as f32).to_bits())
                } else if let Some(u) = num.as_u64() {
                    NumConv::Ok((u as f32).to_bits())
                } else if let Some(f) = num.as_f64() {
                    if is_f32_midpoint(f) {
                        NumConv::Unmodelled(
                            "pre-parsed JSON float sits on an f32 rounding midpoint",
                        )
                    } else {
                        NumConv::Ok((f as f32).to_bits())
                    }
                } else {
                    NumConv::Unmodelled("unsupported serde_json::Number for float codec")
                }
            }
        }
    }

    pub(crate) fn to_double(&self) -> NumConv<f64> {
        match self {
            Self::JsonText(text) => match text.parse::<f64>() {
                Ok(v) => NumConv::Ok(v),
                Err(_) => NumConv::Unmodelled("unparsed JSON number token for double codec"),
            },
            Self::NbtByte(n) => NumConv::Ok(f64::from(*n)),
            Self::NbtShort(n) => NumConv::Ok(f64::from(*n)),
            Self::NbtInt(n) => NumConv::Ok(f64::from(*n)),
            Self::NbtLong(n) => NumConv::Ok(*n as f64),
            Self::NbtFloat(bits) => NumConv::Ok(f64::from(f32::from_bits(*bits))),
            Self::NbtDouble(bits) => NumConv::Ok(f64::from_bits(*bits)),
            Self::Serde(num) => {
                if let Some(i) = num.as_i64() {
                    NumConv::Ok(i as f64)
                } else if let Some(u) = num.as_u64() {
                    NumConv::Ok(u as f64)
                } else if let Some(f) = num.as_f64() {
                    NumConv::Ok(f)
                } else {
                    NumConv::Unmodelled("unsupported serde_json::Number for double codec")
                }
            }
        }
    }
}

/// Insertion-ordered map input for DFU `MapCodec` decoding (preserving duplicate-key
/// last-value-at-first-position order as Gson's `JsonObject` does).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DfuObject(pub(crate) Vec<(String, DfuInput)>);

impl DfuObject {
    pub(crate) fn from_serde_map(map: &serde_json::Map<String, serde_json::Value>) -> Self {
        Self(
            map.iter()
                .map(|(k, v)| (k.clone(), DfuInput::from_serde(v)))
                .collect(),
        )
    }

    pub(crate) fn get(&self, key: &str) -> Option<&DfuInput> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &DfuInput)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
}

impl std::fmt::Display for DfuObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("{")?;
        for (idx, (k, v)) in self.0.iter().enumerate() {
            if idx > 0 {
                f.write_str(",")?;
            }
            let escaped = serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\""));
            write!(f, "{escaped}:{v}")?;
        }
        f.write_str("}")
    }
}

/// Decoded-input value tree for DFU codecs, carrying exact [`DfuNumber`] values for
/// `JsonOps` (raw token text), `NbtOps` (exact numeric tags), and `serde_json::Value`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DfuInput {
    Null,
    Bool(bool),
    Number(DfuNumber),
    String(String),
    Array(Vec<DfuInput>),
    Object(DfuObject),
}

pub(crate) enum StrictJsonParse {
    Value(DfuInput),
    SyntaxError(String),
    Unsupported,
}

impl DfuInput {
    pub(crate) fn from_serde(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(*b),
            serde_json::Value::Number(n) => Self::Number(DfuNumber::Serde(n.clone())),
            serde_json::Value::String(s) => Self::String(s.clone()),
            serde_json::Value::Array(items) => {
                Self::Array(items.iter().map(Self::from_serde).collect())
            }
            serde_json::Value::Object(map) => Self::Object(DfuObject::from_serde_map(map)),
        }
    }

    fn from_gson_tree(tree: crate::runtime::gson_tree::parse::Tree) -> Self {
        use crate::runtime::gson_tree::parse::Tree;
        match tree {
            Tree::Null => Self::Null,
            Tree::Bool(b) => Self::Bool(b),
            Tree::Num(text) => Self::Number(DfuNumber::JsonText(text)),
            Tree::Str(s) => Self::String(s),
            Tree::Array(items) => {
                Self::Array(items.into_iter().map(Self::from_gson_tree).collect())
            }
            Tree::Object(members) => Self::Object(DfuObject(
                members
                    .into_iter()
                    .map(|(k, v)| (k, Self::from_gson_tree(v)))
                    .collect(),
            )),
        }
    }

    /// Parse raw JSON text matching Gson's `JsonParser.parseString`, preserving raw number text.
    pub(crate) fn parse_json_str(text: &str) -> Option<Self> {
        match crate::runtime::gson_tree::parse::Parser::parse(text) {
            crate::runtime::gson_tree::parse::Parsed::Value(tree) => Some(Self::from_gson_tree(tree)),
            _ => None,
        }
    }

    /// Parse strict RFC 8259 JSON matching MC 26.3's `StrictJsonParser`, preserving raw number text.
    pub(crate) fn parse_strict_json_str(text: &str) -> StrictJsonParse {
        match crate::runtime::gson_tree::parse::Parser::parse_strict(text) {
            crate::runtime::gson_tree::parse::Parsed::Value(tree) => {
                StrictJsonParse::Value(Self::from_gson_tree(tree))
            }
            crate::runtime::gson_tree::parse::Parsed::TooDeep(message) => {
                StrictJsonParse::SyntaxError(message)
            }
            crate::runtime::gson_tree::parse::Parsed::StrictSyntaxError => StrictJsonParse::SyntaxError(
                "strict Gson JsonReader rejected malformed number token".into(),
            ),
            crate::runtime::gson_tree::parse::Parsed::Empty
            | crate::runtime::gson_tree::parse::Parsed::Unsupported => StrictJsonParse::Unsupported,
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn as_number(&self) -> Option<&DfuNumber> {
        match self {
            Self::Number(n) => Some(n),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[DfuInput]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub(crate) fn as_object(&self) -> Option<&DfuObject> {
        match self {
            Self::Object(obj) => Some(obj),
            _ => None,
        }
    }
}

impl std::fmt::Display for DfuInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Number(n) => write!(f, "{n}"),
            Self::String(s) => {
                let escaped = serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""));
                f.write_str(&escaped)
            }
            Self::Array(items) => {
                f.write_str("[")?;
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str("]")
            }
            Self::Object(obj) => write!(f, "{obj}"),
        }
    }
}

/// Decode a JSON object using a DFU `MapCodec` node built by the mod's own bytecode.
///
/// Reuses the exact DFU construction graph recorded by [`invoke`] and [`runtime_instance_call`].
/// Any unmodelled node, opaque codec, or counted inner call returns
/// `Ok(Err(DecodeError::Unmodelled(_)))` rather than guessing a value.
pub(crate) fn decode_map_json<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    map: &serde_json::Map<String, serde_json::Value>,
) -> Result<Result<Value, crate::runtime::recipe_models::DecodeError>, NativeError> {
    let obj = DfuObject::from_serde_map(map);
    decode_map_input(runtime, codec, &obj)
}

/// Decode a [`DfuObject`] using a DFU `MapCodec` node built by the mod's own bytecode.
pub(crate) fn decode_map_input<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    map: &DfuObject,
) -> Result<Result<Value, crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    Ok(match decode_map_json_depth(runtime, codec, map, 0)? {
        DfuCodecResult::Ok(v) => Ok(v),
        DfuCodecResult::Error { message, .. } => Err(DecodeError::Invalid(message)),
        DfuCodecResult::Unmodelled(msg) => Err(DecodeError::Unmodelled(msg)),
    })
}

fn decode_map_json_depth<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    map: &DfuObject,
    depth: usize,
) -> Result<DfuCodecResult<Value>, NativeError> {
    if depth > MAX_NODE_DEPTH {
        return Ok(DfuCodecResult::Unmodelled(
            "DFU decode recursion depth exceeded".into(),
        ));
    }
    let Some(values) = held_values(codec) else {
        return Ok(DfuCodecResult::Unmodelled(
            "MapCodec handle is not a modelled DFU node".into(),
        ));
    };
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(DfuCodecResult::Unmodelled("DFU node missing tag".into()));
    };
    match kind.as_str() {
        RECORD_MAP => {
            let Some(app) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "RecordCodecBuilder map node missing App".into(),
                ));
            };
            decode_app_json(runtime, app, map, depth + 1)
        }
        APPLIED | POINT => decode_app_json(runtime, codec, map, depth + 1),
        GETTER => {
            let Some(inner) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "RecordCodecBuilder getter node missing inner MapCodec".into(),
                ));
            };
            decode_map_json_depth(runtime, inner, map, depth + 1)
        }
        FIELD => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "fieldOf node missing inner codec or field name".into(),
                ));
            };
            // DFU JsonOps MapLike.get(String) treats JsonNull identically to a missing key.
            let Some(field_val) = map.get(name).filter(|v| !v.is_null()) else {
                return Ok(DfuCodecResult::Error {
                    message: format!("No key {name} in MapLike[{map}]"),
                    partial: None,
                });
            };
            decode_value_json_depth(runtime, inner, field_val, depth + 1)
        }
        OPTIONAL => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "optionalFieldOf node missing inner codec or field name".into(),
                ));
            };
            let default = values.get(5).cloned().unwrap_or(Value::Void);
            let has_default = !matches!(default, Value::Void);
            // DFU JsonOps MapLike.get(String) converts JsonNull to Java null, so OptionalFieldCodec
            // treats JSON `null` the same as an absent field (returning Optional.empty() / default).
            match map.get(name).filter(|v| !v.is_null()) {
                None => {
                    if has_default {
                        Ok(DfuCodecResult::Ok(default))
                    } else {
                        Ok(DfuCodecResult::Ok(crate::runtime::empty_optional()))
                    }
                }
                Some(field_val) => {
                    match decode_value_json_depth(runtime, inner, field_val, depth + 1)? {
                        DfuCodecResult::Ok(decoded) => {
                            if has_default {
                                Ok(DfuCodecResult::Ok(decoded))
                            } else {
                                Ok(DfuCodecResult::Ok(crate::runtime::optional_wrap(decoded)))
                            }
                        }
                        DfuCodecResult::Error { message, partial } => {
                            // `OptionalFieldCodec.decode` does:
                            //   `res.map(Optional::of).setPartial(res.resultOrPartial())`
                            // so a failing field always sets a partial (`Optional.of(p)` or
                            // `Optional.empty()`), which `optionalFieldOf(name, default)` then
                            // maps via `opt.orElse(default)`.
                            let mapped_partial = if has_default {
                                Some(partial.unwrap_or(default))
                            } else {
                                Some(
                                    partial
                                        .map(crate::runtime::optional_wrap)
                                        .unwrap_or_else(crate::runtime::empty_optional),
                                )
                            };
                            Ok(DfuCodecResult::Error {
                                message,
                                partial: mapped_partial,
                            })
                        }
                        DfuCodecResult::Unmodelled(msg) => Ok(DfuCodecResult::Unmodelled(msg)),
                    }
                }
            }
        }
        OR_ELSE => {
            let Some(inner) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "orElse node missing inner MapCodec".into(),
                ));
            };
            let fallback = values.get(3).cloned().unwrap_or(Value::Void);
            match decode_map_json_depth(runtime, inner, map, depth + 1)? {
                DfuCodecResult::Ok(decoded) => Ok(DfuCodecResult::Ok(decoded)),
                DfuCodecResult::Error { .. } => {
                    if is_callback(&fallback) {
                        Ok(DfuCodecResult::from(invoke_callback_exact(
                            runtime,
                            &fallback,
                            &[],
                            "MapCodec.orElseGet",
                        )?))
                    } else if !matches!(fallback, Value::Void) {
                        Ok(DfuCodecResult::Ok(fallback))
                    } else {
                        Ok(DfuCodecResult::Unmodelled(
                            "orElse node missing fallback".into(),
                        ))
                    }
                }
                DfuCodecResult::Unmodelled(msg) => Ok(DfuCodecResult::Unmodelled(msg)),
            }
        }
        UNIT => {
            let Some(source) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "MapCodec.unit node missing value".into(),
                ));
            };
            Ok(DfuCodecResult::from(unit_value_exact(runtime, source)?))
        }
        MAP_XMAP => {
            let (Some(inner), Some(to_cb)) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "MapCodec.xmap node missing inner or function".into(),
                ));
            };
            match decode_map_json_depth(runtime, inner, map, depth + 1)? {
                DfuCodecResult::Ok(v) => Ok(DfuCodecResult::from(invoke_callback_exact(
                    runtime,
                    to_cb,
                    &[v],
                    "MapCodec.xmap",
                )?)),
                DfuCodecResult::Error {
                    message,
                    partial: Some(p),
                } => match invoke_callback_exact(runtime, to_cb, &[p], "MapCodec.xmap")? {
                    Ok(mapped) => Ok(DfuCodecResult::Error {
                        message,
                        partial: Some(mapped),
                    }),
                    Err(crate::runtime::recipe_models::DecodeError::Invalid(msg2)) => {
                        Ok(DfuCodecResult::Error {
                            message: format!("{message}; {msg2}"),
                            partial: None,
                        })
                    }
                    Err(crate::runtime::recipe_models::DecodeError::Unmodelled(u)) => {
                        Ok(DfuCodecResult::Unmodelled(u))
                    }
                },
                other => Ok(other),
            }
        }
        FLAT_XMAP | COMAP_FLAT_MAP => {
            let (Some(inner), Some(to_cb)) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "MapCodec flatXmap/comapFlatMap node missing inner or function".into(),
                ));
            };
            match decode_map_json_depth(runtime, inner, map, depth + 1)? {
                DfuCodecResult::Ok(v) => run_data_result_callback(runtime, to_cb, v),
                DfuCodecResult::Error {
                    message,
                    partial: Some(p),
                } => match run_data_result_callback(runtime, to_cb, p)? {
                    DfuCodecResult::Ok(mapped) => Ok(DfuCodecResult::Error {
                        message,
                        partial: Some(mapped),
                    }),
                    DfuCodecResult::Error {
                        message: msg2,
                        partial: p2,
                    } => Ok(DfuCodecResult::Error {
                        message: format!("{message}; {msg2}"),
                        partial: p2,
                    }),
                    DfuCodecResult::Unmodelled(u) => Ok(DfuCodecResult::Unmodelled(u)),
                },
                other => Ok(other),
            }
        }
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return Ok(DfuCodecResult::Unmodelled(
                    "DFU constant MapCodec missing owner/name".into(),
                ));
            };
            let Some(std_host) = runtime.host.as_std_host_mut() else {
                return Ok(DfuCodecResult::Unmodelled(
                    "host does not support recipe codec decoding".into(),
                ));
            };
            match (owner.as_str(), name.as_str()) {
                ("net/minecraft/world/item/crafting/Recipe$CommonInfo", "MAP_CODEC") => {
                    Ok(DfuCodecResult::from(
                        crate::runtime::recipe_models::decode_common_info_map(std_host, map),
                    ))
                }
                ("net/minecraft/world/item/ItemStackTemplate", "MAP_CODEC") => Ok(
                    crate::runtime::recipe_models::decode_item_stack_template_map(std_host, map),
                ),
                _ => Ok(DfuCodecResult::Unmodelled(format!(
                    "constant MapCodec {owner}.{name}"
                ))),
            }
        }
        other => Ok(DfuCodecResult::Unmodelled(format!(
            "unsupported MapCodec node kind: {other}"
        ))),
    }
}

fn decode_app_json<H: Host>(
    runtime: &mut Runtime<'_, H>,
    app: &Value,
    map: &DfuObject,
    depth: usize,
) -> Result<DfuCodecResult<Value>, NativeError> {
    if depth > MAX_NODE_DEPTH {
        return Ok(DfuCodecResult::Unmodelled(
            "DFU App decode depth exceeded".into(),
        ));
    }
    if matches!(app, Value::Ref(None)) {
        return Err(null_record_npe("decoder"));
    }
    let Some(values) = held_values(app) else {
        return Ok(DfuCodecResult::Unmodelled(
            "App is not a modelled DFU node".into(),
        ));
    };
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(DfuCodecResult::Unmodelled("App node missing tag".into()));
    };
    match kind.as_str() {
        POINT => {
            let Some(val) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "RecordCodecBuilder.point missing value".into(),
                ));
            };
            Ok(DfuCodecResult::Ok(val.clone()))
        }
        GETTER => {
            let Some(inner) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "RecordCodecBuilder getter missing MapCodec".into(),
                ));
            };
            decode_map_json_depth(runtime, inner, map, depth + 1)
        }
        APPLIED => {
            let (Some(product), Some(ctor_cb)) = (values.get(2), values.get(4)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "opaque or incomplete Products.apply node".into(),
                ));
            };
            let Some((_, parts)) = product_parts(product) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "opaque Products node in apply".into(),
                ));
            };
            // RecordCodecBuilder evaluates every field in field order, accumulating all errors
            // (combined in reverse field order as DFU's `apN` does) and invoking `ctor_cb`
            // whenever every field produced either a result or a partial.
            let mut part_values: Vec<Option<Value>> = Vec::with_capacity(parts.len());
            let mut invalid_errors = Vec::new();
            let mut first_unmodelled: Option<String> = None;
            for part in &parts {
                match decode_app_json(runtime, part, map, depth + 1)? {
                    DfuCodecResult::Ok(v) => part_values.push(Some(v)),
                    DfuCodecResult::Error { message, partial } => {
                        invalid_errors.push(message);
                        part_values.push(partial);
                    }
                    DfuCodecResult::Unmodelled(msg) => {
                        if first_unmodelled.is_none() {
                            first_unmodelled = Some(msg);
                        }
                        part_values.push(None);
                    }
                }
            }
            if let Some(msg) = first_unmodelled {
                return Ok(DfuCodecResult::Unmodelled(msg));
            }
            if invalid_errors.is_empty() {
                let decoded_args: Vec<Value> = part_values.into_iter().flatten().collect();
                return Ok(DfuCodecResult::from(invoke_callback_exact(
                    runtime,
                    ctor_cb,
                    &decoded_args,
                    "RecordCodecBuilder constructor",
                )?));
            }
            let message = invalid_errors
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("; ");
            if part_values.iter().all(Option::is_some) {
                let partial_args: Vec<Value> = part_values.into_iter().flatten().collect();
                match invoke_callback_exact(
                    runtime,
                    ctor_cb,
                    &partial_args,
                    "RecordCodecBuilder constructor",
                )? {
                    Ok(built) => Ok(DfuCodecResult::Error {
                        message,
                        partial: Some(built),
                    }),
                    Err(crate::runtime::recipe_models::DecodeError::Invalid(msg2)) => {
                        Ok(DfuCodecResult::Error {
                            message: format!("{message}; {msg2}"),
                            partial: None,
                        })
                    }
                    Err(crate::runtime::recipe_models::DecodeError::Unmodelled(u)) => {
                        Ok(DfuCodecResult::Unmodelled(u))
                    }
                }
            } else {
                Ok(DfuCodecResult::Error {
                    message,
                    partial: None,
                })
            }
        }
        _ => decode_map_json_depth(runtime, app, map, depth + 1),
    }
}

fn run_data_result_callback<H: Host>(
    runtime: &mut Runtime<'_, H>,
    cb: &Value,
    arg: Value,
) -> Result<DfuCodecResult<Value>, NativeError> {
    let result = match invoke_callback_exact(runtime, cb, &[arg], "codec DataResult")? {
        Ok(v) => v,
        Err(err) => return Ok(DfuCodecResult::from(Err(err))),
    };
    let before = runtime.host.counted_unknown_calls();
    let parsed = runtime.read_data_result(&result);
    if runtime.host.counted_unknown_calls() != before {
        return Ok(DfuCodecResult::Unmodelled(
            "counted unknown call reading DataResult".into(),
        ));
    }
    match parsed {
        Ok(v) => Ok(DfuCodecResult::Ok(v)),
        Err(None) => {
            let Some(supplier) = runtime.read_data_result_error_supplier(&result) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "DataResult.error missing message supplier".into(),
                ));
            };
            if matches!(supplier, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some(
                        "Cannot invoke \"java.util.function.Supplier.get()\" because \"this.messageSupplier\" is null"
                            .into(),
                    ),
                    frame: None,
                });
            }
            let before_msg = runtime.host.counted_unknown_calls();
            let msg = match runtime.invoke_callback(&supplier, &[]) {
                Ok(Some(Value::Ref(Some(text))))
                    if runtime.host.counted_unknown_calls() == before_msg =>
                {
                    text
                }
                Ok(_) => {
                    return Ok(DfuCodecResult::Unmodelled(
                        "counted or non-String DataResult.error message supplier".into(),
                    ));
                }
                Err(NativeError::UncaughtException { .. })
                    if runtime.host.counted_unknown_calls() != before_msg =>
                {
                    return Ok(DfuCodecResult::Unmodelled(
                        "counted unknown call inside DataResult.error supplier".into(),
                    ));
                }
                Err(err) => return Err(err),
            };
            let partial = runtime.read_data_result_error_partial(&result);
            Ok(DfuCodecResult::Error {
                message: msg,
                partial,
            })
        }
        Err(Some(why)) => Ok(DfuCodecResult::Unmodelled(why)),
    }
}

fn decode_value_json_depth<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &DfuInput,
    depth: usize,
) -> Result<DfuCodecResult<Value>, NativeError> {
    use crate::runtime::Boxed;
    if depth > MAX_NODE_DEPTH {
        return Ok(DfuCodecResult::Unmodelled(
            "DFU value decode depth exceeded".into(),
        ));
    }
    let Some(values) = held_values(codec) else {
        return Ok(DfuCodecResult::Unmodelled(
            "Codec handle is not a modelled DFU node".into(),
        ));
    };
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(DfuCodecResult::Unmodelled("Codec node missing tag".into()));
    };
    match kind.as_str() {
        RECORD => {
            let Some(app) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "RecordCodecBuilder.create node missing App".into(),
                ));
            };
            let Some(obj) = value.as_object() else {
                return Ok(DfuCodecResult::Error {
                    message: format!("Not a JSON object: {value}"),
                    partial: None,
                });
            };
            decode_app_json(runtime, app, obj, depth + 1)
        }
        MAP_TO_CODEC => {
            let Some(inner) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "MapCodec.codec() node missing inner MapCodec".into(),
                ));
            };
            let Some(obj) = value.as_object() else {
                return Ok(DfuCodecResult::Error {
                    message: format!("Not a JSON object: {value}"),
                    partial: None,
                });
            };
            decode_map_json_depth(runtime, inner, obj, depth + 1)
        }
        UNIT_CODEC => {
            let Some(source) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "Unit codec missing value".into(),
                ));
            };
            Ok(DfuCodecResult::from(unit_value_exact(runtime, source)?))
        }
        INT_RANGE => {
            let (Some(Value::Int(min)), Some(Value::Int(max))) = (values.get(2), values.get(3))
            else {
                return Ok(DfuCodecResult::Unmodelled(
                    "ExtraCodecs.intRange missing bounds".into(),
                ));
            };
            let Some(num) = value.as_number() else {
                return Ok(DfuCodecResult::Error {
                    message: format!("Not a number: {value}"),
                    partial: None,
                });
            };
            let n = match num.to_int() {
                NumConv::Ok(n) => n,
                NumConv::Unmodelled(why) => return Ok(DfuCodecResult::Unmodelled(why.to_owned())),
            };
            if n < *min || n > *max {
                return Ok(DfuCodecResult::Error {
                    message: format!("Value must be within range [{min};{max}]: {n}"),
                    partial: None,
                });
            }
            Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(n))))
        }
        LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "ListCodec missing element codec".into(),
                ));
            };
            let Some(arr) = value.as_array() else {
                return Ok(DfuCodecResult::Error {
                    message: format!("Not a JSON array: {value}"),
                    partial: None,
                });
            };
            let bounds = match (values.get(3), values.get(4)) {
                (Some(Value::Int(min)), Some(Value::Int(max))) => Some((*min, *max)),
                _ => None,
            };
            let max_limit = bounds.map(|(_, max)| max).unwrap_or(i32::MAX);
            let mut decoded_elems = Vec::with_capacity(arr.len());
            let mut invalid_errors = Vec::new();
            let mut first_unmodelled: Option<String> = None;
            let mut total_count = 0_i32;
            for elem in arr {
                total_count = total_count.saturating_add(1);
                if (decoded_elems.len() as i32) >= max_limit {
                    continue;
                }
                match decode_value_json_depth(runtime, inner, elem, depth + 1)? {
                    DfuCodecResult::Ok(v) => decoded_elems.push(v),
                    DfuCodecResult::Error { message, partial } => {
                        invalid_errors.push(message);
                        if let Some(p) = partial {
                            decoded_elems.push(p);
                        }
                    }
                    DfuCodecResult::Unmodelled(msg) => {
                        if first_unmodelled.is_none() {
                            first_unmodelled = Some(msg);
                        }
                    }
                }
            }
            if let Some(msg) = first_unmodelled {
                return Ok(DfuCodecResult::Unmodelled(msg));
            }
            if let Some((min, max)) = bounds
                && (decoded_elems.len() as i32) < min
            {
                return Ok(DfuCodecResult::Error {
                    message: format!(
                        "List is too short: {}, expected range [{min}-{max}]",
                        decoded_elems.len()
                    ),
                    partial: None,
                });
            }
            let Some(std_host) = runtime.host.as_std_host_mut() else {
                return Ok(DfuCodecResult::Unmodelled(
                    "host cannot construct decoded List".into(),
                ));
            };
            let list_val = std_host.unmodifiable_values("list", decoded_elems);
            if let Some((min, max)) = bounds
                && total_count > max
            {
                return Ok(DfuCodecResult::Error {
                    message: format!(
                        "List is too long: {total_count}, expected range [{min}-{max}]"
                    ),
                    partial: Some(list_val),
                });
            }
            if !invalid_errors.is_empty() {
                return Ok(DfuCodecResult::Error {
                    message: invalid_errors.join("; "),
                    partial: Some(list_val),
                });
            }
            Ok(DfuCodecResult::Ok(list_val))
        }
        XMAP => {
            let (Some(inner), Some(to_cb)) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "Codec.xmap node missing inner or function".into(),
                ));
            };
            match decode_value_json_depth(runtime, inner, value, depth + 1)? {
                DfuCodecResult::Ok(v) => Ok(DfuCodecResult::from(invoke_callback_exact(
                    runtime,
                    to_cb,
                    &[v],
                    "Codec.xmap",
                )?)),
                DfuCodecResult::Error {
                    message,
                    partial: Some(p),
                } => match invoke_callback_exact(runtime, to_cb, &[p], "Codec.xmap")? {
                    Ok(mapped) => Ok(DfuCodecResult::Error {
                        message,
                        partial: Some(mapped),
                    }),
                    Err(crate::runtime::recipe_models::DecodeError::Invalid(msg2)) => {
                        Ok(DfuCodecResult::Error {
                            message: format!("{message}; {msg2}"),
                            partial: None,
                        })
                    }
                    Err(crate::runtime::recipe_models::DecodeError::Unmodelled(u)) => {
                        Ok(DfuCodecResult::Unmodelled(u))
                    }
                },
                other => Ok(other),
            }
        }
        FLAT_XMAP | COMAP_FLAT_MAP => {
            let (Some(inner), Some(to_cb)) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "Codec flatXmap/comapFlatMap node missing inner or function".into(),
                ));
            };
            match decode_value_json_depth(runtime, inner, value, depth + 1)? {
                DfuCodecResult::Ok(v) => run_data_result_callback(runtime, to_cb, v),
                DfuCodecResult::Error {
                    message,
                    partial: Some(p),
                } => match run_data_result_callback(runtime, to_cb, p)? {
                    DfuCodecResult::Ok(mapped) => Ok(DfuCodecResult::Error {
                        message,
                        partial: Some(mapped),
                    }),
                    DfuCodecResult::Error {
                        message: msg2,
                        partial: p2,
                    } => Ok(DfuCodecResult::Error {
                        message: format!("{message}; {msg2}"),
                        partial: p2,
                    }),
                    DfuCodecResult::Unmodelled(u) => Ok(DfuCodecResult::Unmodelled(u)),
                },
                other => Ok(other),
            }
        }
        NON_EMPTY_LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "ExtraCodecs.nonEmptyList missing inner codec".into(),
                ));
            };
            match decode_value_json_depth(runtime, inner, value, depth + 1)? {
                DfuCodecResult::Ok(list_val) => match read_list_elements_exact(runtime, &list_val)?
                {
                    Ok(elems) if elems.is_empty() => Ok(DfuCodecResult::Error {
                        message: "List must have contents".into(),
                        partial: None,
                    }),
                    Ok(_) => Ok(DfuCodecResult::Ok(list_val)),
                    Err(crate::runtime::recipe_models::DecodeError::Invalid(message)) => {
                        Ok(DfuCodecResult::Error {
                            message,
                            partial: None,
                        })
                    }
                    Err(crate::runtime::recipe_models::DecodeError::Unmodelled(msg)) => {
                        Ok(DfuCodecResult::Unmodelled(msg))
                    }
                },
                other => Ok(other),
            }
        }
        COMPACT_LIST => {
            let (Some(elem), Some(list)) = (values.get(2), values.get(3)) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "ExtraCodecs.compactListCodec missing codecs".into(),
                ));
            };
            match decode_value_json_depth(runtime, list, value, depth + 1)? {
                DfuCodecResult::Ok(v) => Ok(DfuCodecResult::Ok(v)),
                DfuCodecResult::Unmodelled(u) => Ok(DfuCodecResult::Unmodelled(u)),
                DfuCodecResult::Error {
                    message: first_msg,
                    partial: first_partial,
                } => match decode_value_json_depth(runtime, elem, value, depth + 1)? {
                    DfuCodecResult::Ok(single) => {
                        let Some(std_host) = runtime.host.as_std_host_mut() else {
                            return Ok(DfuCodecResult::Unmodelled(
                                "host cannot construct decoded List".into(),
                            ));
                        };
                        Ok(DfuCodecResult::Ok(
                            std_host.unmodifiable_values("list", vec![single]),
                        ))
                    }
                    DfuCodecResult::Unmodelled(u) => Ok(DfuCodecResult::Unmodelled(u)),
                    DfuCodecResult::Error {
                        message: second_msg,
                        partial: second_partial,
                    } => {
                        let partial = match (first_partial, second_partial) {
                            (Some(p), _) => Some(p),
                            (None, Some(s)) => runtime
                                .host
                                .as_std_host_mut()
                                .map(|h| h.unmodifiable_values("list", vec![s])),
                            (None, None) => None,
                        };
                        Ok(DfuCodecResult::Error {
                            message: format!(
                                "Failed to parse either. First: {first_msg}. Second: {second_msg}"
                            ),
                            partial,
                        })
                    }
                },
            }
        }
        OR_COMPRESSED => {
            let Some(normal) = values.get(2) else {
                return Ok(DfuCodecResult::Unmodelled(
                    "ExtraCodecs.orCompressed missing normal codec".into(),
                ));
            };
            // JsonOps / NbtOps are uncompressed (`compressMaps() == false`).
            decode_value_json_depth(runtime, normal, value, depth + 1)
        }
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return Ok(DfuCodecResult::Unmodelled(
                    "DFU constant Codec missing owner/name".into(),
                ));
            };
            match (owner.as_str(), name.as_str()) {
                (CODEC, "BOOL") => match value.as_bool() {
                    Some(b) => Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Boolean(b)))),
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a boolean: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "BYTE") => match value.as_number() {
                    Some(num) => match num.to_byte() {
                        NumConv::Ok(n) => Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Byte(n)))),
                        NumConv::Unmodelled(why) => Ok(DfuCodecResult::Unmodelled(why.to_owned())),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a number: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "SHORT") => match value.as_number() {
                    Some(num) => match num.to_short() {
                        NumConv::Ok(n) => Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Short(n)))),
                        NumConv::Unmodelled(why) => Ok(DfuCodecResult::Unmodelled(why.to_owned())),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a number: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "INT") => match value.as_number() {
                    Some(num) => match num.to_int() {
                        NumConv::Ok(n) => Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(n)))),
                        NumConv::Unmodelled(why) => Ok(DfuCodecResult::Unmodelled(why.to_owned())),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a number: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "LONG") => match value.as_number() {
                    Some(num) => match num.to_long() {
                        NumConv::Ok(n) => Ok(DfuCodecResult::Ok(Value::Long(n))),
                        NumConv::Unmodelled(why) => Ok(DfuCodecResult::Unmodelled(why.to_owned())),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a number: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "FLOAT") => match value.as_number() {
                    Some(num) => match num.to_float_bits() {
                        NumConv::Ok(bits) => {
                            Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Float(bits))))
                        }
                        NumConv::Unmodelled(why) => Ok(DfuCodecResult::Unmodelled(why.to_owned())),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a number: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "DOUBLE") => match value.as_number() {
                    Some(num) => match num.to_double() {
                        NumConv::Ok(n) => Ok(DfuCodecResult::Ok(Value::Float(n))),
                        NumConv::Unmodelled(why) => Ok(DfuCodecResult::Unmodelled(why.to_owned())),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a number: {value}"),
                        partial: None,
                    }),
                },
                ("net/minecraft/util/ExtraCodecs", "POSITIVE_INT") => {
                    let Some(num) = value.as_number() else {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Not a number: {value}"),
                            partial: None,
                        });
                    };
                    let n = match num.to_int() {
                        NumConv::Ok(n) => n,
                        NumConv::Unmodelled(why) => {
                            return Ok(DfuCodecResult::Unmodelled(why.to_owned()));
                        }
                    };
                    if n < 1 {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Value must be positive: {n}"),
                            partial: None,
                        });
                    }
                    Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(n))))
                }
                ("net/minecraft/util/ExtraCodecs", "NON_NEGATIVE_INT") => {
                    let Some(num) = value.as_number() else {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Not a number: {value}"),
                            partial: None,
                        });
                    };
                    let n = match num.to_int() {
                        NumConv::Ok(n) => n,
                        NumConv::Unmodelled(why) => {
                            return Ok(DfuCodecResult::Unmodelled(why.to_owned()));
                        }
                    };
                    if n < 0 {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Value must be non-negative: {n}"),
                            partial: None,
                        });
                    }
                    Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(n))))
                }
                ("net/minecraft/util/ExtraCodecs", "POSITIVE_FLOAT") => {
                    let Some(num) = value.as_number() else {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Not a number: {value}"),
                            partial: None,
                        });
                    };
                    let bits = match num.to_float_bits() {
                        NumConv::Ok(bits) => bits,
                        NumConv::Unmodelled(why) => {
                            return Ok(DfuCodecResult::Unmodelled(why.to_owned()));
                        }
                    };
                    let f = f32::from_bits(bits);
                    if f.is_nan() || !(f > 0.0 && f <= f32::MAX) {
                        return Ok(DfuCodecResult::Error {
                            message: format!(
                                "Value must be positive: {}",
                                crate::runtime::format_java_float32(f64::from(f))
                            ),
                            partial: None,
                        });
                    }
                    Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Float(bits))))
                }
                ("net/minecraft/util/ExtraCodecs", "NON_NEGATIVE_FLOAT") => {
                    let Some(num) = value.as_number() else {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Not a number: {value}"),
                            partial: None,
                        });
                    };
                    let bits = match num.to_float_bits() {
                        NumConv::Ok(bits) => bits,
                        NumConv::Unmodelled(why) => {
                            return Ok(DfuCodecResult::Unmodelled(why.to_owned()));
                        }
                    };
                    let f = f32::from_bits(bits);
                    if f.is_nan() || f > f32::MAX || f < 0.0 || (f == 0.0 && f.is_sign_negative()) {
                        return Ok(DfuCodecResult::Error {
                            message: format!(
                                "Value must be non-negative: {}",
                                crate::runtime::format_java_float32(f64::from(f))
                            ),
                            partial: None,
                        });
                    }
                    Ok(DfuCodecResult::Ok(Value::Boxed(Boxed::Float(bits))))
                }
                ("net/minecraft/util/ExtraCodecs", "NON_EMPTY_STRING") => match value.as_str() {
                    Some("") => Ok(DfuCodecResult::Error {
                        message: "Expected non-empty string".into(),
                        partial: None,
                    }),
                    Some(s) => Ok(DfuCodecResult::Ok(Value::Ref(Some(s.to_owned())))),
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a string: {value}"),
                        partial: None,
                    }),
                },
                (CODEC, "STRING") => match value.as_str() {
                    Some(s) => Ok(DfuCodecResult::Ok(Value::Ref(Some(s.to_owned())))),
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a string: {value}"),
                        partial: None,
                    }),
                },
                ("net/minecraft/resources/Identifier", "CODEC") => match value.as_str() {
                    Some(raw) => match crate::runtime::recipe_models::normalize_id(raw) {
                        Some(id) => {
                            Ok(DfuCodecResult::Ok(crate::runtime::host_ids::identifier_of_text(&id)))
                        }
                        None => Ok(DfuCodecResult::Error {
                            message: format!("Not a valid resource location: {raw}"),
                            partial: None,
                        }),
                    },
                    None => Ok(DfuCodecResult::Error {
                        message: format!("Not a string: {value}"),
                        partial: None,
                    }),
                },
                ("net/minecraft/world/item/crafting/Ingredient", "CODEC") => {
                    let Some(std_host) = runtime.host.as_std_host_mut() else {
                        return Ok(DfuCodecResult::Unmodelled(
                            "host does not support Ingredient decoding".into(),
                        ));
                    };
                    Ok(DfuCodecResult::from(
                        crate::runtime::recipe_models::decode_ingredient_json(std_host, value),
                    ))
                }
                ("net/minecraft/world/item/ItemStackTemplate", "CODEC") => {
                    let Some(std_host) = runtime.host.as_std_host_mut() else {
                        return Ok(DfuCodecResult::Unmodelled(
                            "host does not support ItemStackTemplate decoding".into(),
                        ));
                    };
                    Ok(crate::runtime::recipe_models::decode_item_stack_template_json(
                        std_host, value,
                    ))
                }
                ("net/minecraft/core/component/DataComponentPatch", "CODEC") => {
                    let Some(std_host) = runtime.host.as_std_host_mut() else {
                        return Ok(DfuCodecResult::Unmodelled(
                            "host does not support DataComponentPatch decoding".into(),
                        ));
                    };
                    Ok(DfuCodecResult::from(
                        crate::runtime::recipe_models::decode_component_patch_json(std_host, value)
                            .map(|patch| std_host.recipes.alloc_patch(patch)),
                    ))
                }
                ("net/minecraft/world/item/Item", "CODEC") => {
                    let Some(raw) = value.as_str() else {
                        return Ok(DfuCodecResult::Error {
                            message: format!("Not a string: {value}"),
                            partial: None,
                        });
                    };
                    let Some(std_host) = runtime.host.as_std_host() else {
                        return Ok(DfuCodecResult::Unmodelled(
                            "host does not support Item decoding".into(),
                        ));
                    };
                    Ok(DfuCodecResult::from(
                        crate::runtime::recipe_models::decode_non_air_item_id(std_host, raw)
                            .map(|id| crate::runtime::recipe_models::item_holder_for_id(std_host, &id)),
                    ))
                }
                _ => Ok(DfuCodecResult::Unmodelled(format!(
                    "constant Codec {owner}.{name}"
                ))),
            }
        }
        other => Ok(DfuCodecResult::Unmodelled(format!(
            "unsupported Codec node kind: {other}"
        ))),
    }
}

/// Outcome of decoding or encoding a value through a modelled DFU `Codec`.
#[derive(Clone, Debug, PartialEq)]
pub enum DfuCodecResult<T> {
    /// Exact DFU `DataResult.success(value)` with zero counted unknown host calls.
    Ok(T),
    /// Exact DFU `DataResult.error(...)` (missing field, type mismatch, range failure,
    /// callback `DataResult.error`, or Java exception thrown by a codec callback),
    /// retaining any partial value produced by DFU's `apply`/`listOf`/`optionalFieldOf`/`xmap`.
    Error { message: String, partial: Option<T> },
    /// Something outside the bounded model (an opaque codec, an unmodelled constant codec,
    /// or a counted unknown host call inside a codec callback).
    Unmodelled(String),
}

impl<T> From<Result<T, crate::runtime::recipe_models::DecodeError>> for DfuCodecResult<T> {
    fn from(value: Result<T, crate::runtime::recipe_models::DecodeError>) -> Self {
        match value {
            Ok(v) => Self::Ok(v),
            Err(crate::runtime::recipe_models::DecodeError::Invalid(message)) => Self::Error {
                message,
                partial: None,
            },
            Err(crate::runtime::recipe_models::DecodeError::Unmodelled(msg)) => Self::Unmodelled(msg),
        }
    }
}

/// Decode a pre-parsed JSON value using a modelled DFU `Codec` node built by jar bytecode.
pub(crate) fn decode_value_json<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &serde_json::Value,
) -> Result<DfuCodecResult<Value>, NativeError> {
    let input = DfuInput::from_serde(value);
    decode_value_input(runtime, codec, &input)
}

/// Decode a raw JSON string using a modelled DFU `Codec` node built by jar bytecode,
/// preserving exact `LazilyParsedNumber` token spelling (matching DFU `JsonOps` + Gson).
pub(crate) fn decode_value_json_str<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    raw_json: &str,
) -> Result<DfuCodecResult<Value>, NativeError> {
    let Some(input) = DfuInput::parse_json_str(raw_json) else {
        runtime.host.unknown_operand_call(&MethodRef {
            owner: CODEC.into(),
            name: "parse".into(),
            descriptor: "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;".into(),
        })?;
        return Ok(DfuCodecResult::Unmodelled(
            "JSON input outside modelled Gson parser".into(),
        ));
    };
    decode_value_input(runtime, codec, &input)
}

/// Decode an NBT tag using a modelled DFU `Codec` node built by jar bytecode,
/// matching MC 26.3's `NbtOps.INSTANCE`.
pub(crate) fn decode_value_nbt<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    nbt: &crate::runtime::java_nbt::Nbt,
) -> Result<DfuCodecResult<Value>, NativeError> {
    let Some(input) = codec_nbt_shape(codec).and_then(|shape| codec_input_from_nbt(&shape, nbt))
    else {
        runtime.host.unknown_operand_call(&MethodRef {
            owner: CODEC.into(),
            name: "parse".into(),
            descriptor: "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;".into(),
        })?;
        return Ok(DfuCodecResult::Unmodelled(
            "NBT input outside modelled NbtOps shape".into(),
        ));
    };
    decode_value_input(runtime, codec, &input)
}

/// Decode a [`DfuInput`] using a modelled DFU `Codec` node built by jar bytecode.
pub(crate) fn decode_value_input<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &DfuInput,
) -> Result<DfuCodecResult<Value>, NativeError> {
    let before = runtime.host.counted_unknown_calls();
    let res = decode_value_json_depth(runtime, codec, value, 0)?;
    if runtime.host.counted_unknown_calls() != before {
        return Ok(DfuCodecResult::Unmodelled(
            "counted unknown call during DFU decode".into(),
        ));
    }
    if matches!(res, DfuCodecResult::Unmodelled(_)) {
        runtime.host.unknown_operand_call(&MethodRef {
            owner: CODEC.into(),
            name: "parse".into(),
            descriptor: "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;".into(),
        })?;
    }
    Ok(res)
}

/// The `DynamicOps` an encode writes with. The codec graph is walked the same way for both; they
/// differ only in what a primitive becomes (`Encoded::into_json`, `Encoded::into_nbt`) and in what
/// each refuses: `JsonOps` has no non-finite number, and the text components a
/// `DataComponentPatch` holds are written here only as JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EncodeOps {
    /// DFU's `JsonOps.INSTANCE`.
    Json,
    /// Minecraft 26.3's `NbtOps.INSTANCE`.
    Nbt,
}

/// One encoded value before it is JSON or NBT: the primitive the codec handed its ops, with its
/// Java type kept, so the NBT side can write the tag `NbtOps` does (`createBoolean` is a
/// `ByteTag`, `createFloat` a `FloatTag`, ...). Floats and doubles keep their bits.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Encoded {
    Bool(bool),
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(u32),
    Double(u64),
    String(String),
    List(Vec<Encoded>),
    Map(EncodedMap),
    /// JSON only `JsonOps` writes here (a `DataComponentPatch` text component); the NBT walk
    /// never makes one (it answers unmodelled at that leaf instead).
    Json(serde_json::Value),
}

/// A record or map being encoded, in insertion order: `RecordBuilder.add` on a key already
/// present replaces its value where it stands, as JSON's (insertion-ordered) object does. NBT's
/// `CompoundTag` has no order, so only the JSON side reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EncodedMap(Vec<(String, Encoded)>);

impl EncodedMap {
    pub(crate) fn insert(&mut self, key: String, value: Encoded) {
        match self.0.iter_mut().find(|(existing, _)| *existing == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }
}

impl From<i32> for Encoded {
    fn from(value: i32) -> Self {
        Self::Int(value)
    }
}

impl Encoded {
    /// What `JsonOps` built. The encode walk refused every non-finite float and double in JSON
    /// mode, so each number has a JSON spelling.
    fn into_json(self) -> serde_json::Value {
        use serde_json::Value as J;
        let number = |value: f64| serde_json::Number::from_f64(value).map_or(J::Null, J::Number);
        match self {
            Self::Bool(value) => J::Bool(value),
            Self::Byte(value) => J::from(value),
            Self::Short(value) => J::from(value),
            Self::Int(value) => J::from(value),
            Self::Long(value) => J::from(value),
            Self::Float(bits) => number(f64::from(f32::from_bits(bits))),
            Self::Double(bits) => number(f64::from_bits(bits)),
            Self::String(value) => J::String(value),
            Self::List(values) => J::Array(values.into_iter().map(Self::into_json).collect()),
            Self::Map(map) => J::Object(
                map.0
                    .into_iter()
                    .map(|(key, value)| (key, value.into_json()))
                    .collect(),
            ),
            Self::Json(value) => value,
        }
    }

    /// What `NbtOps` built (26.3 `javap -c -p net.minecraft.nbt.NbtOps`): a boolean is a
    /// `ByteTag` of 1 or 0 (`createBoolean`), each number its own tag, a list a `ListTag` of the
    /// elements as they are (a `ListCodec` merges into `ops.empty()`, an `EndTag`, whose
    /// collector is `GenericListCollector`: it never packs ints into an `IntArrayTag`), and a map
    /// or record a `CompoundTag`. `createFloat`/`createDouble` go through `FloatTag.valueOf`/
    /// `DoubleTag.valueOf`, which answer their shared `ZERO` (`+0.0`) for any value `== 0.0`, so
    /// `-0.0` is written as `+0.0`; a NaN keeps its bits. `None` for JSON only `JsonOps` writes.
    fn into_nbt(self) -> Option<crate::runtime::java_nbt::Nbt> {
        use crate::runtime::java_nbt::Nbt;
        Some(match self {
            Self::Bool(value) => Nbt::Byte(i8::from(value)),
            Self::Byte(value) => Nbt::Byte(value),
            Self::Short(value) => Nbt::Short(value),
            Self::Int(value) => Nbt::Int(value),
            Self::Long(value) => Nbt::Long(value),
            Self::Float(bits) if f32::from_bits(bits) == 0.0 => Nbt::Float(0),
            Self::Float(bits) => Nbt::Float(bits),
            Self::Double(bits) if f64::from_bits(bits) == 0.0 => Nbt::Double(0),
            Self::Double(bits) => Nbt::Double(bits),
            Self::String(value) => Nbt::String(value),
            Self::List(values) => Nbt::List(
                values
                    .into_iter()
                    .map(Self::into_nbt)
                    .collect::<Option<_>>()?,
            ),
            Self::Map(map) => Nbt::Compound(
                map.0
                    .into_iter()
                    .map(|(key, value)| Some((key, value.into_nbt()?)))
                    .collect::<Option<_>>()?,
            ),
            Self::Json(_) => return None,
        })
    }
}

/// Encode a runtime value with a modelled DFU `Codec` node built by jar bytecode, as `ops` would.
/// A counted unknown call inside the walk (a getter or `xmap` callback the runtime does not
/// model) makes the whole result unmodelled, and an unmodelled result is counted once as the
/// `Codec.encodeStart` it stands for.
fn encode_value<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &Value,
    ops: EncodeOps,
) -> Result<DfuCodecResult<Encoded>, NativeError> {
    let before = runtime.host.counted_unknown_calls();
    let res = encode_value_depth(runtime, codec, value, ops, 0)?;
    if runtime.host.counted_unknown_calls() != before {
        return Ok(DfuCodecResult::Unmodelled(
            "counted unknown call during DFU encode".into(),
        ));
    }
    let out = DfuCodecResult::from(res);
    if matches!(out, DfuCodecResult::Unmodelled(_)) {
        runtime.host.unknown_operand_call(&MethodRef {
            owner: CODEC.into(),
            name: "encodeStart".into(),
            descriptor: "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;".into(),
        })?;
    }
    Ok(out)
}

/// Encode a runtime value into JSON using a modelled DFU `Codec` node built by jar bytecode.
pub(crate) fn encode_value_json<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &Value,
) -> Result<DfuCodecResult<serde_json::Value>, NativeError> {
    Ok(
        match encode_value(runtime, codec, value, EncodeOps::Json)? {
            DfuCodecResult::Ok(encoded) => DfuCodecResult::Ok(encoded.into_json()),
            DfuCodecResult::Error { message, .. } => DfuCodecResult::Error {
                message,
                partial: None,
            },
            DfuCodecResult::Unmodelled(reason) => DfuCodecResult::Unmodelled(reason),
        },
    )
}

/// Encode a runtime value into the NBT `codec.encodeStart(NbtOps.INSTANCE, value)` gives, using a
/// modelled DFU `Codec` node built by jar bytecode: the value a data component of that codec is
/// saved as.
pub(crate) fn encode_value_nbt<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &Value,
) -> Result<DfuCodecResult<crate::runtime::java_nbt::Nbt>, NativeError> {
    Ok(match encode_value(runtime, codec, value, EncodeOps::Nbt)? {
        DfuCodecResult::Ok(encoded) => match encoded.into_nbt() {
            Some(nbt) => DfuCodecResult::Ok(nbt),
            // Unreachable by construction (the NBT walk makes no JSON leaf), and still counted
            // rather than answered if it ever were.
            None => {
                runtime.host.unknown_operand_call(&MethodRef {
                    owner: CODEC.into(),
                    name: "encodeStart".into(),
                    descriptor: "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;".into(),
                })?;
                DfuCodecResult::Unmodelled("JSON-only value in an NBT encode".into())
            }
        },
        DfuCodecResult::Error { message, .. } => DfuCodecResult::Error {
            message,
            partial: None,
        },
        DfuCodecResult::Unmodelled(reason) => DfuCodecResult::Unmodelled(reason),
    })
}

fn objects_equals_exact<H: Host>(
    runtime: &mut Runtime<'_, H>,
    left: &Value,
    right: &Value,
) -> Result<Result<bool, crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    match (left, right) {
        (Value::Ref(None), Value::Ref(None)) => return Ok(Ok(true)),
        (Value::Ref(None), _) | (_, Value::Ref(None)) => return Ok(Ok(false)),
        _ => {}
    }
    let before = runtime.host.counted_unknown_calls();
    match runtime.call_virtual(
        crate::runtime::jdk_call::Site::Virtual,
        OBJECT,
        "equals",
        "(Ljava/lang/Object;)Z",
        left,
        std::slice::from_ref(right),
    ) {
        Ok(Value::Int(eq)) => {
            if runtime.host.counted_unknown_calls() != before {
                Ok(Err(DecodeError::Unmodelled(
                    "counted unknown call inside Objects.equals during optionalFieldOf encode"
                        .into(),
                )))
            } else {
                Ok(Ok(eq != 0))
            }
        }
        Ok(_) => Ok(Err(DecodeError::Unmodelled(
            "non-boolean result from Object.equals".into(),
        ))),
        Err(NativeError::UncaughtException { class, message, .. }) => {
            if runtime.host.counted_unknown_calls() != before {
                Ok(Err(DecodeError::Unmodelled(
                    "counted unknown call before exception in Object.equals".into(),
                )))
            } else {
                Ok(Err(DecodeError::Invalid(format!(
                    "{}{}",
                    class.replace('/', "."),
                    message.map(|m| format!(": {m}")).unwrap_or_default()
                ))))
            }
        }
        Err(err) => Err(err),
    }
}

fn encode_map_depth<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &Value,
    map: &mut EncodedMap,
    ops: EncodeOps,
    depth: usize,
) -> Result<Result<(), crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    if depth > MAX_NODE_DEPTH {
        return Ok(Err(DecodeError::Unmodelled(
            "DFU encode recursion depth exceeded".into(),
        )));
    }
    let Some(values) = held_values(codec) else {
        return Ok(Err(DecodeError::Unmodelled(
            "MapCodec handle is not a modelled DFU node".into(),
        )));
    };
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(Err(DecodeError::Unmodelled("DFU node missing tag".into())));
    };
    match kind.as_str() {
        RECORD_MAP => {
            let Some(app) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "RecordCodecBuilder map node missing App".into(),
                )));
            };
            encode_app(runtime, app, value, map, ops, depth + 1)
        }
        APPLIED | POINT => encode_app(runtime, codec, value, map, ops, depth + 1),
        GETTER => {
            let (Some(inner), Some(getter_cb)) = (values.get(2), values.get(3)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "RecordCodecBuilder getter missing MapCodec or callback".into(),
                )));
            };
            let field_val = match invoke_callback_exact(
                runtime,
                getter_cb,
                std::slice::from_ref(value),
                "RecordCodecBuilder.forGetter",
            )? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            encode_map_depth(runtime, inner, &field_val, map, ops, depth + 1)
        }
        FIELD => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "fieldOf node missing inner codec or field name".into(),
                )));
            };
            let encoded = match encode_value_depth(runtime, inner, value, ops, depth + 1)? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            map.insert(name.clone(), encoded);
            Ok(Ok(()))
        }
        OPTIONAL => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "optionalFieldOf node missing inner codec or field name".into(),
                )));
            };
            let default = values.get(5).cloned().unwrap_or(Value::Void);
            let has_default = !matches!(default, Value::Void);
            if has_default {
                match objects_equals_exact(runtime, &default, value)? {
                    Ok(true) => Ok(Ok(())),
                    Ok(false) => {
                        let encoded =
                            match encode_value_depth(runtime, inner, value, ops, depth + 1)? {
                                Ok(v) => v,
                                Err(err) => return Ok(Err(err)),
                            };
                        map.insert(name.clone(), encoded);
                        Ok(Ok(()))
                    }
                    Err(err) => Ok(Err(err)),
                }
            } else {
                if !crate::runtime::host_optional::is_optional(value) {
                    return Ok(Err(DecodeError::Invalid(format!(
                        "Expected Optional for optionalFieldOf({name})"
                    ))));
                }
                if let Some(present) = crate::runtime::host_optional::optional_present(value) {
                    let encoded =
                        match encode_value_depth(runtime, inner, &present, ops, depth + 1)? {
                            Ok(v) => v,
                            Err(err) => return Ok(Err(err)),
                        };
                    map.insert(name.clone(), encoded);
                }
                Ok(Ok(()))
            }
        }
        UNIT => Ok(Ok(())),
        MAP_XMAP => {
            let (Some(inner), Some(from_cb)) = (values.get(2), values.get(4)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "MapCodec.xmap node missing inner or function".into(),
                )));
            };
            let mapped = match invoke_callback_exact(
                runtime,
                from_cb,
                std::slice::from_ref(value),
                "MapCodec.xmap",
            )? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            encode_map_depth(runtime, inner, &mapped, map, ops, depth + 1)
        }
        FLAT_XMAP => {
            let (Some(inner), Some(from_cb)) = (values.get(2), values.get(4)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "MapCodec.flatXmap node missing inner or function".into(),
                )));
            };
            let mapped = match run_data_result_callback(runtime, from_cb, value.clone())? {
                DfuCodecResult::Ok(v) => v,
                DfuCodecResult::Error { message, .. } => {
                    return Ok(Err(DecodeError::Invalid(message)));
                }
                DfuCodecResult::Unmodelled(u) => return Ok(Err(DecodeError::Unmodelled(u))),
            };
            encode_map_depth(runtime, inner, &mapped, map, ops, depth + 1)
        }
        COMAP_FLAT_MAP => {
            let (Some(inner), Some(from_cb)) = (values.get(2), values.get(4)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "MapCodec.comapFlatMap node missing inner or function".into(),
                )));
            };
            let mapped = match invoke_callback_exact(
                runtime,
                from_cb,
                std::slice::from_ref(value),
                "MapCodec.comapFlatMap",
            )? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            encode_map_depth(runtime, inner, &mapped, map, ops, depth + 1)
        }
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return Ok(Err(DecodeError::Unmodelled(
                    "DFU constant MapCodec missing owner/name".into(),
                )));
            };
            let Some(std_host) = runtime.host.as_std_host() else {
                return Ok(Err(DecodeError::Unmodelled(
                    "host does not support constant MapCodec encoding".into(),
                )));
            };
            match (owner.as_str(), name.as_str()) {
                ("net/minecraft/world/item/ItemStackTemplate", "MAP_CODEC") => {
                    Ok(encode_item_stack_template_map(std_host, value, map, ops))
                }
                ("net/minecraft/world/item/crafting/Recipe$CommonInfo", "MAP_CODEC") => {
                    let Value::Host(handle) = value else {
                        return Ok(Err(DecodeError::Invalid(
                            "Expected Recipe$CommonInfo".into(),
                        )));
                    };
                    let Some(&show_notification) = std_host.recipes.common_infos.get(handle.key())
                    else {
                        return Ok(Err(DecodeError::Unmodelled(
                            "unmodelled Recipe$CommonInfo handle".into(),
                        )));
                    };
                    if !show_notification {
                        map.insert("show_notification".to_owned(), Encoded::Bool(false));
                    }
                    Ok(Ok(()))
                }
                _ => Ok(Err(DecodeError::Unmodelled(format!(
                    "constant MapCodec {owner}.{name}"
                )))),
            }
        }
        other => Ok(Err(DecodeError::Unmodelled(format!(
            "unsupported MapCodec node kind for encode: {other}"
        )))),
    }
}

fn encode_app<H: Host>(
    runtime: &mut Runtime<'_, H>,
    app: &Value,
    value: &Value,
    map: &mut EncodedMap,
    ops: EncodeOps,
    depth: usize,
) -> Result<Result<(), crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    if depth > MAX_NODE_DEPTH {
        return Ok(Err(DecodeError::Unmodelled(
            "DFU App encode depth exceeded".into(),
        )));
    }
    if matches!(app, Value::Ref(None)) {
        return Err(null_record_npe("encoder"));
    }
    let Some(values) = held_values(app) else {
        return Ok(Err(DecodeError::Unmodelled(
            "App is not a modelled DFU node".into(),
        )));
    };
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(Err(DecodeError::Unmodelled("App node missing tag".into())));
    };
    match kind.as_str() {
        POINT => Ok(Ok(())),
        GETTER => encode_map_depth(runtime, app, value, map, ops, depth + 1),
        APPLIED => {
            let Some(product) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "opaque or incomplete Products.apply node".into(),
                )));
            };
            let Some((_, parts)) = product_parts(product) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "opaque Products node in apply".into(),
                )));
            };
            let mut invalid_errors = Vec::new();
            let mut first_unmodelled: Option<String> = None;
            for part in &parts {
                match encode_app(runtime, part, value, map, ops, depth + 1)? {
                    Ok(()) => {}
                    Err(DecodeError::Invalid(msg)) => invalid_errors.push(msg),
                    Err(DecodeError::Unmodelled(msg)) => {
                        if first_unmodelled.is_none() {
                            first_unmodelled = Some(msg);
                        }
                    }
                }
            }
            if let Some(msg) = first_unmodelled {
                return Ok(Err(DecodeError::Unmodelled(msg)));
            }
            if !invalid_errors.is_empty() {
                return Ok(Err(DecodeError::Invalid(invalid_errors.join("; "))));
            }
            Ok(Ok(()))
        }
        _ => encode_map_depth(runtime, app, value, map, ops, depth + 1),
    }
}

/// A `DataComponentPatch` as `DataComponentPatch.CODEC` writes it: the int components, removals
/// (`!<type>`: an empty map, `Codec.unit`) and, in JSON only, the text names. Every other type,
/// and a text name under NBT, is unmodelled.
fn encode_component_patch(
    patch: &crate::runtime::recipe_models::ComponentPatch,
    ops: EncodeOps,
) -> Result<Encoded, crate::runtime::recipe_models::DecodeError> {
    use crate::runtime::Boxed;
    use crate::runtime::recipe_models::DecodeError;
    let mut obj = EncodedMap::default();
    for (id, entry) in &patch.entries {
        let Some(val) = entry else {
            obj.insert(format!("!{id}"), Encoded::Map(EncodedMap::default()));
            continue;
        };
        let encoded = match id.as_str() {
            "minecraft:max_stack_size" => match val {
                Value::Int(n) | Value::Boxed(Boxed::Integer(n)) => {
                    if !(1..=99).contains(n) {
                        return Err(DecodeError::Invalid(format!(
                            "Value must be within range [1;99]: {n}"
                        )));
                    }
                    Encoded::Int(*n)
                }
                _ => return Err(DecodeError::Invalid(format!("Not an int for {id}"))),
            },
            "minecraft:max_damage" => match val {
                Value::Int(n) | Value::Boxed(Boxed::Integer(n)) => {
                    if *n < 1 {
                        return Err(DecodeError::Invalid(format!(
                            "Value must be positive for {id}: {n}"
                        )));
                    }
                    Encoded::Int(*n)
                }
                _ => return Err(DecodeError::Invalid(format!("Not an int for {id}"))),
            },
            "minecraft:damage" | "minecraft:repair_cost" => match val {
                Value::Int(n) | Value::Boxed(Boxed::Integer(n)) => {
                    if *n < 0 {
                        return Err(DecodeError::Invalid(format!(
                            "Value must be non-negative for {id}: {n}"
                        )));
                    }
                    Encoded::Int(*n)
                }
                _ => return Err(DecodeError::Invalid(format!("Not an int for {id}"))),
            },
            "minecraft:custom_name" | "minecraft:item_name" if ops == EncodeOps::Json => {
                let Some(json) = crate::runtime::host_component::json_in(val, None, &|_| None) else {
                    return Err(DecodeError::Unmodelled(format!(
                        "unmodelled component value for {id}"
                    )));
                };
                if let Some(lit) = crate::runtime::host_component::bare_literal(&json) {
                    Encoded::String(lit)
                } else {
                    Encoded::Json(json)
                }
            }
            _ => {
                return Err(DecodeError::Unmodelled(format!(
                    "DataComponentPatch JSON encode for {id}"
                )));
            }
        };
        obj.insert(id.clone(), encoded);
    }
    Ok(Encoded::Map(obj))
}

fn encode_item_stack_template_map(
    host: &crate::runtime::StdHost,
    value: &Value,
    map: &mut EncodedMap,
    ops: EncodeOps,
) -> Result<(), crate::runtime::recipe_models::DecodeError> {
    use crate::runtime::recipe_models::DecodeError;
    let Value::Host(handle) = value else {
        return Err(DecodeError::Invalid("Expected ItemStackTemplate".into()));
    };
    if handle.kind() != HostKind::ItemStackTemplate {
        return Err(DecodeError::Invalid("Expected ItemStackTemplate".into()));
    }
    let Some(tpl) = host.recipes.templates.get(handle.key()) else {
        return Err(DecodeError::Unmodelled(
            "unmodelled ItemStackTemplate handle".into(),
        ));
    };
    let item_id = tpl.item_id.as_str();
    if item_id == "minecraft:air" {
        return Err(DecodeError::Invalid(
            "Item must not be minecraft:air".into(),
        ));
    }
    if !(1..=99).contains(&tpl.count) {
        return Err(DecodeError::Invalid(format!(
            "Value must be within range [1;99]: {}",
            tpl.count
        )));
    }
    map.insert("id".to_owned(), Encoded::String(item_id.to_owned()));
    if tpl.count != 1 {
        map.insert("count".to_owned(), Encoded::Int(tpl.count));
    }
    if !tpl.patch.is_empty() {
        map.insert(
            "components".to_owned(),
            encode_component_patch(&tpl.patch, ops)?,
        );
    }
    Ok(())
}

fn read_list_elements_exact<H: Host>(
    runtime: &mut Runtime<'_, H>,
    list: &Value,
) -> Result<Result<Vec<Value>, crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::recipe_models::DecodeError;
    if matches!(list, Value::Ref(None)) {
        return Ok(Err(DecodeError::Invalid("List value is null".into())));
    }
    let before = runtime.host.counted_unknown_calls();
    let size = match runtime.call_virtual(
        crate::runtime::jdk_call::Site::Interface,
        "java/util/List",
        "size",
        "()I",
        list,
        &[],
    ) {
        Ok(Value::Int(n)) if runtime.host.counted_unknown_calls() == before => n,
        Ok(_) => {
            return Ok(Err(DecodeError::Unmodelled(
                "counted unknown call reading List.size()".into(),
            )));
        }
        Err(NativeError::UncaughtException { class, message, .. }) => {
            if runtime.host.counted_unknown_calls() != before {
                return Ok(Err(DecodeError::Unmodelled(
                    "counted unknown call before exception in List.size()".into(),
                )));
            }
            return Ok(Err(DecodeError::Invalid(format!(
                "{}{}",
                class.replace('/', "."),
                message.map(|m| format!(": {m}")).unwrap_or_default()
            ))));
        }
        Err(err) => return Err(err),
    };
    if size < 0 {
        return Ok(Err(DecodeError::Unmodelled("negative List.size()".into())));
    }
    let mut elements = Vec::with_capacity(size as usize);
    for idx in 0..size {
        let before_get = runtime.host.counted_unknown_calls();
        let elem = match runtime.call_virtual(
            crate::runtime::jdk_call::Site::Interface,
            "java/util/List",
            "get",
            "(I)Ljava/lang/Object;",
            list,
            &[Value::Int(idx)],
        ) {
            Ok(v) if runtime.host.counted_unknown_calls() == before_get => v,
            Ok(_) => {
                return Ok(Err(DecodeError::Unmodelled(
                    "counted unknown call reading List.get()".into(),
                )));
            }
            Err(NativeError::UncaughtException { class, message, .. }) => {
                if runtime.host.counted_unknown_calls() != before_get {
                    return Ok(Err(DecodeError::Unmodelled(
                        "counted unknown call before exception in List.get()".into(),
                    )));
                }
                return Ok(Err(DecodeError::Invalid(format!(
                    "{}{}",
                    class.replace('/', "."),
                    message.map(|m| format!(": {m}")).unwrap_or_default()
                ))));
            }
            Err(err) => return Err(err),
        };
        elements.push(elem);
    }
    Ok(Ok(elements))
}

fn encode_value_depth<H: Host>(
    runtime: &mut Runtime<'_, H>,
    codec: &Value,
    value: &Value,
    ops: EncodeOps,
    depth: usize,
) -> Result<Result<Encoded, crate::runtime::recipe_models::DecodeError>, NativeError> {
    use crate::runtime::Boxed;
    use crate::runtime::recipe_models::DecodeError;
    if depth > MAX_NODE_DEPTH {
        return Ok(Err(DecodeError::Unmodelled(
            "DFU value encode depth exceeded".into(),
        )));
    }
    let Some(values) = held_values(codec) else {
        return Ok(Err(DecodeError::Unmodelled(
            "Codec handle is not a modelled DFU node".into(),
        )));
    };
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return Ok(Err(DecodeError::Unmodelled(
            "Codec node missing tag".into(),
        )));
    };
    match kind.as_str() {
        RECORD => {
            let Some(app) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "RecordCodecBuilder.create node missing App".into(),
                )));
            };
            let mut map = EncodedMap::default();
            match encode_app(runtime, app, value, &mut map, ops, depth + 1)? {
                Ok(()) => Ok(Ok(Encoded::Map(map))),
                Err(err) => Ok(Err(err)),
            }
        }
        MAP_TO_CODEC => {
            let Some(inner) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "MapCodec.codec() node missing inner MapCodec".into(),
                )));
            };
            let mut map = EncodedMap::default();
            match encode_map_depth(runtime, inner, value, &mut map, ops, depth + 1)? {
                Ok(()) => Ok(Ok(Encoded::Map(map))),
                Err(err) => Ok(Err(err)),
            }
        }
        UNIT_CODEC => Ok(Ok(Encoded::Map(EncodedMap::default()))),
        INT_RANGE => {
            let (Some(Value::Int(min)), Some(Value::Int(max))) = (values.get(2), values.get(3))
            else {
                return Ok(Err(DecodeError::Unmodelled(
                    "ExtraCodecs.intRange missing bounds".into(),
                )));
            };
            let n = match value {
                Value::Int(n) | Value::Boxed(Boxed::Integer(n)) => *n,
                _ => {
                    return Ok(Err(DecodeError::Invalid(
                        "Not an Integer for intRange".into(),
                    )));
                }
            };
            if n < *min || n > *max {
                return Ok(Err(DecodeError::Invalid(format!(
                    "Value must be within range [{min};{max}]: {n}"
                ))));
            }
            Ok(Ok(Encoded::Int(n)))
        }
        LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "ListCodec missing element codec".into(),
                )));
            };
            let elements = match read_list_elements_exact(runtime, value)? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            if let (Some(Value::Int(min)), Some(Value::Int(max))) = (values.get(3), values.get(4)) {
                let len = elements.len() as i64;
                if len < i64::from(*min) {
                    return Ok(Err(DecodeError::Invalid(format!(
                        "List is too short: {len}, expected range [{min}-{max}]"
                    ))));
                }
                if len > i64::from(*max) {
                    return Ok(Err(DecodeError::Invalid(format!(
                        "List is too long: {len}, expected range [{min}-{max}]"
                    ))));
                }
            }
            let mut encoded = Vec::with_capacity(elements.len());
            let mut invalid_errors = Vec::new();
            let mut first_unmodelled: Option<String> = None;
            for elem in &elements {
                match encode_value_depth(runtime, inner, elem, ops, depth + 1)? {
                    Ok(v) => encoded.push(v),
                    Err(DecodeError::Invalid(msg)) => invalid_errors.push(msg),
                    Err(DecodeError::Unmodelled(msg)) => {
                        if first_unmodelled.is_none() {
                            first_unmodelled = Some(msg);
                        }
                    }
                }
            }
            if let Some(msg) = first_unmodelled {
                return Ok(Err(DecodeError::Unmodelled(msg)));
            }
            if !invalid_errors.is_empty() {
                return Ok(Err(DecodeError::Invalid(invalid_errors.join("; "))));
            }
            Ok(Ok(Encoded::List(encoded)))
        }
        XMAP => {
            let (Some(inner), Some(from_cb)) = (values.get(2), values.get(4)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "Codec.xmap node missing inner or function".into(),
                )));
            };
            let mapped = match invoke_callback_exact(
                runtime,
                from_cb,
                std::slice::from_ref(value),
                "Codec.xmap",
            )? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            encode_value_depth(runtime, inner, &mapped, ops, depth + 1)
        }
        FLAT_XMAP => {
            let (Some(inner), Some(from_cb)) = (values.get(2), values.get(4)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "Codec.flatXmap node missing inner or function".into(),
                )));
            };
            let mapped = match run_data_result_callback(runtime, from_cb, value.clone())? {
                DfuCodecResult::Ok(v) => v,
                DfuCodecResult::Error { message, .. } => {
                    return Ok(Err(DecodeError::Invalid(message)));
                }
                DfuCodecResult::Unmodelled(u) => return Ok(Err(DecodeError::Unmodelled(u))),
            };
            encode_value_depth(runtime, inner, &mapped, ops, depth + 1)
        }
        COMAP_FLAT_MAP => {
            let (Some(inner), Some(from_cb)) = (values.get(2), values.get(4)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "Codec.comapFlatMap node missing inner or function".into(),
                )));
            };
            let mapped = match invoke_callback_exact(
                runtime,
                from_cb,
                std::slice::from_ref(value),
                "Codec.comapFlatMap",
            )? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            encode_value_depth(runtime, inner, &mapped, ops, depth + 1)
        }
        NON_EMPTY_LIST => {
            let Some(inner) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "ExtraCodecs.nonEmptyList missing inner codec".into(),
                )));
            };
            match read_list_elements_exact(runtime, value)? {
                Ok(elems) if elems.is_empty() => {
                    return Ok(Err(DecodeError::Invalid("List must have contents".into())));
                }
                Ok(_) => {}
                Err(err) => return Ok(Err(err)),
            }
            encode_value_depth(runtime, inner, value, ops, depth + 1)
        }
        COMPACT_LIST => {
            let (Some(elem), Some(list)) = (values.get(2), values.get(3)) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "ExtraCodecs.compactListCodec missing codecs".into(),
                )));
            };
            let elements = match read_list_elements_exact(runtime, value)? {
                Ok(v) => v,
                Err(err) => return Ok(Err(err)),
            };
            if elements.len() == 1 {
                encode_value_depth(runtime, elem, &elements[0], ops, depth + 1)
            } else {
                encode_value_depth(runtime, list, value, ops, depth + 1)
            }
        }
        OR_COMPRESSED => {
            let Some(normal) = values.get(2) else {
                return Ok(Err(DecodeError::Unmodelled(
                    "ExtraCodecs.orCompressed missing normal codec".into(),
                )));
            };
            encode_value_depth(runtime, normal, value, ops, depth + 1)
        }
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return Ok(Err(DecodeError::Unmodelled(
                    "DFU constant Codec missing owner/name".into(),
                )));
            };
            match (owner.as_str(), name.as_str()) {
                (CODEC, "BOOL") => match value {
                    Value::Boxed(Boxed::Boolean(b)) => Ok(Ok(Encoded::Bool(*b))),
                    Value::Int(n) => Ok(Ok(Encoded::Bool(*n != 0))),
                    _ => Ok(Err(DecodeError::Invalid("Not a Boolean".into()))),
                },
                (CODEC, "BYTE") => match value {
                    Value::Boxed(Boxed::Byte(b)) => Ok(Ok(Encoded::Byte(*b))),
                    Value::Int(n) => Ok(Ok(Encoded::Byte(*n as i8))),
                    _ => Ok(Err(DecodeError::Invalid("Not a Byte".into()))),
                },
                (CODEC, "SHORT") => match value {
                    Value::Boxed(Boxed::Short(s)) => Ok(Ok(Encoded::Short(*s))),
                    Value::Int(n) => Ok(Ok(Encoded::Short(*n as i16))),
                    _ => Ok(Err(DecodeError::Invalid("Not a Short".into()))),
                },
                (CODEC, "INT") => match value {
                    Value::Boxed(Boxed::Integer(n)) | Value::Int(n) => Ok(Ok(Encoded::Int(*n))),
                    _ => Ok(Err(DecodeError::Invalid("Not an Integer".into()))),
                },
                (CODEC, "LONG") => match value {
                    Value::Long(n) => Ok(Ok(Encoded::Long(*n))),
                    _ => Ok(Err(DecodeError::Invalid("Not a Long".into()))),
                },
                (CODEC, "FLOAT") => {
                    let bits = match value {
                        Value::Boxed(Boxed::Float(bits)) => *bits,
                        Value::Float(v) => (*v as f32).to_bits(),
                        _ => return Ok(Err(DecodeError::Invalid("Not a Float".into()))),
                    };
                    let f = f64::from(f32::from_bits(bits));
                    // `NbtOps.createFloat` takes any float; only JSON has no NaN or infinity.
                    if ops == EncodeOps::Json && !f.is_finite() {
                        return Ok(Err(DecodeError::Invalid(format!(
                            "Non-finite float for JSON: {f}"
                        ))));
                    }
                    Ok(Ok(Encoded::Float(bits)))
                }
                (CODEC, "DOUBLE") => {
                    let Value::Float(d) = value else {
                        return Ok(Err(DecodeError::Invalid("Not a Double".into())));
                    };
                    if ops == EncodeOps::Json && !d.is_finite() {
                        return Ok(Err(DecodeError::Invalid(format!(
                            "Non-finite double for JSON: {d}"
                        ))));
                    }
                    Ok(Ok(Encoded::Double(d.to_bits())))
                }
                ("net/minecraft/util/ExtraCodecs", "POSITIVE_INT") => {
                    let n = match value {
                        Value::Boxed(Boxed::Integer(n)) | Value::Int(n) => *n,
                        _ => return Ok(Err(DecodeError::Invalid("Not an Integer".into()))),
                    };
                    if n < 1 {
                        return Ok(Err(DecodeError::Invalid(format!(
                            "Value must be positive: {n}"
                        ))));
                    }
                    Ok(Ok(Encoded::Int(n)))
                }
                ("net/minecraft/util/ExtraCodecs", "NON_NEGATIVE_INT") => {
                    let n = match value {
                        Value::Boxed(Boxed::Integer(n)) | Value::Int(n) => *n,
                        _ => return Ok(Err(DecodeError::Invalid("Not an Integer".into()))),
                    };
                    if n < 0 {
                        return Ok(Err(DecodeError::Invalid(format!(
                            "Value must be non-negative: {n}"
                        ))));
                    }
                    Ok(Ok(Encoded::Int(n)))
                }
                ("net/minecraft/util/ExtraCodecs", "POSITIVE_FLOAT") => {
                    let bits = match value {
                        Value::Boxed(Boxed::Float(bits)) => *bits,
                        Value::Float(v) => (*v as f32).to_bits(),
                        _ => return Ok(Err(DecodeError::Invalid("Not a Float".into()))),
                    };
                    let f = f32::from_bits(bits);
                    if f.is_nan() || !(f > 0.0 && f <= f32::MAX) {
                        return Ok(Err(DecodeError::Invalid(format!(
                            "Value must be positive: {}",
                            crate::runtime::format_java_float32(f64::from(f))
                        ))));
                    }
                    Ok(Ok(Encoded::Float(bits)))
                }
                ("net/minecraft/util/ExtraCodecs", "NON_NEGATIVE_FLOAT") => {
                    let bits = match value {
                        Value::Boxed(Boxed::Float(bits)) => *bits,
                        Value::Float(v) => (*v as f32).to_bits(),
                        _ => return Ok(Err(DecodeError::Invalid("Not a Float".into()))),
                    };
                    let f = f32::from_bits(bits);
                    if f.is_nan() || f > f32::MAX || f < 0.0 || (f == 0.0 && f.is_sign_negative()) {
                        return Ok(Err(DecodeError::Invalid(format!(
                            "Value must be non-negative: {}",
                            crate::runtime::format_java_float32(f64::from(f))
                        ))));
                    }
                    Ok(Ok(Encoded::Float(bits)))
                }
                ("net/minecraft/util/ExtraCodecs", "NON_EMPTY_STRING") => match value {
                    Value::Ref(Some(s)) if crate::runtime::value_class::is_plain_string(s) => {
                        if s.is_empty() {
                            Ok(Err(DecodeError::Invalid(
                                "Expected non-empty string".into(),
                            )))
                        } else {
                            Ok(Ok(Encoded::String(s.clone())))
                        }
                    }
                    _ => Ok(Err(DecodeError::Invalid("Not a String".into()))),
                },
                (CODEC, "STRING") => match value {
                    Value::Ref(Some(s)) if crate::runtime::value_class::is_plain_string(s) => {
                        Ok(Ok(Encoded::String(s.clone())))
                    }
                    _ => Ok(Err(DecodeError::Invalid("Not a String".into()))),
                },
                ("net/minecraft/resources/Identifier", "CODEC") => {
                    match crate::runtime::host_ids::identifier_key(value) {
                        Some(id) => Ok(Ok(Encoded::String(id.to_owned()))),
                        None => Ok(Err(DecodeError::Invalid("Not an Identifier".into()))),
                    }
                }
                ("net/minecraft/world/item/Item", "CODEC") => {
                    let Some(std_host) = runtime.host.as_std_host() else {
                        return Ok(Err(DecodeError::Unmodelled(
                            "host does not support Item encoding".into(),
                        )));
                    };
                    let Some(id) = crate::runtime::recipe_models::resolve_item_id(std_host, value) else {
                        return Ok(Err(DecodeError::Unmodelled(
                            "unmodelled Item handle for encode".into(),
                        )));
                    };
                    if id == "minecraft:air" {
                        return Ok(Err(DecodeError::Invalid(
                            "Item must not be minecraft:air".into(),
                        )));
                    }
                    Ok(Ok(Encoded::String(id)))
                }
                ("net/minecraft/world/item/ItemStackTemplate", "CODEC") => {
                    let Some(std_host) = runtime.host.as_std_host() else {
                        return Ok(Err(DecodeError::Unmodelled(
                            "host does not support ItemStackTemplate encoding".into(),
                        )));
                    };
                    let mut map = EncodedMap::default();
                    match encode_item_stack_template_map(std_host, value, &mut map, ops) {
                        Ok(()) => Ok(Ok(Encoded::Map(map))),
                        Err(err) => Ok(Err(err)),
                    }
                }
                ("net/minecraft/core/component/DataComponentPatch", "CODEC") => {
                    let Some(std_host) = runtime.host.as_std_host() else {
                        return Ok(Err(DecodeError::Unmodelled(
                            "host does not support DataComponentPatch encoding".into(),
                        )));
                    };
                    let Some(patch) = std_host.recipes.patch_of(value) else {
                        return Ok(Err(DecodeError::Unmodelled(
                            "unmodelled DataComponentPatch handle".into(),
                        )));
                    };
                    Ok(encode_component_patch(patch, ops))
                }
                _ => Ok(Err(DecodeError::Unmodelled(format!(
                    "constant Codec {owner}.{name}"
                )))),
            }
        }
        other => Ok(Err(DecodeError::Unmodelled(format!(
            "unsupported Codec node kind for encode: {other}"
        )))),
    }
}

// ---------------------------------------------------------------------------
// NbtOps view of a modelled codec's JSON (jar data component values)
// ---------------------------------------------------------------------------

/// The NBT shape `NbtOps` gives a value a modelled codec encodes, read from the codec's node
/// tree alone. A jar's data component value is stored as the NBT its own codec encodes with
/// `NbtOps` (encoded by [`encode_value_nbt`]); Decaf decodes it with its JSON interpreter
/// (`decode_value_json`) through this shape, which says which tag type each value must have
/// for `NbtOps` and the JSON reading to agree (`server-26.3.jar`: `createBoolean` is a
/// `ByteTag`, DFU's `ListCodec` builder a `ListTag` through `GenericListCollector`, a record a
/// `CompoundTag` through `NbtRecordBuilder`).
///
/// A node kind with no shape here (a dispatch, an `either`, `orElse`, a codec Decaf runs but
/// cannot type, an `ItemStackTemplate` with components) has none: the caller counts the value
/// instead of guessing a tag type.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NbtShape {
    /// A `CompoundTag` of these fields (`fieldOf` / `optionalFieldOf`): a field may be absent.
    Compound(Vec<(String, NbtShape)>),
    /// A `ListTag` of elements of one shape.
    List(Box<NbtShape>),
    Bool,
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
    /// A `StringTag` (`Codec.STRING`, `Identifier.CODEC`, `Item.CODEC`'s holder id).
    String,
    /// A field the codec reads but Decaf cannot type: present, it refuses the whole value.
    Untyped,
}

/// The NBT shape of `codec` (a modelled `Codec` node), or `None` when Decaf can't type it.
pub(crate) fn codec_nbt_shape(codec: &Value) -> Option<NbtShape> {
    value_shape(codec, 0)
}

fn value_shape(codec: &Value, depth: usize) -> Option<NbtShape> {
    if depth > MAX_NODE_DEPTH {
        return None;
    }
    let values = held_values(codec)?;
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return None;
    };
    match kind.as_str() {
        RECORD | MAP_TO_CODEC => {
            let mut fields = Vec::new();
            map_shape(values.get(2)?, &mut fields, depth + 1)?;
            Some(NbtShape::Compound(fields))
        }
        UNIT_CODEC => Some(NbtShape::Compound(Vec::new())),
        INT_RANGE => Some(NbtShape::Int),
        LIST => Some(NbtShape::List(Box::new(value_shape(
            values.get(2)?,
            depth + 1,
        )?))),
        NON_EMPTY_LIST => value_shape(values.get(2)?, depth + 1),
        XMAP | FLAT_XMAP | COMAP_FLAT_MAP => value_shape(values.get(2)?, depth + 1),
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return None;
            };
            Some(match (owner.as_str(), name.as_str()) {
                (CODEC, "BOOL") => NbtShape::Bool,
                (CODEC, "BYTE") => NbtShape::Byte,
                (CODEC, "SHORT") => NbtShape::Short,
                (CODEC, "INT")
                | ("net/minecraft/util/ExtraCodecs", "POSITIVE_INT" | "NON_NEGATIVE_INT") => {
                    NbtShape::Int
                }
                (CODEC, "LONG") => NbtShape::Long,
                (CODEC, "FLOAT")
                | ("net/minecraft/util/ExtraCodecs", "POSITIVE_FLOAT" | "NON_NEGATIVE_FLOAT") => {
                    NbtShape::Float
                }
                (CODEC, "DOUBLE") => NbtShape::Double,
                (CODEC, "STRING")
                | ("net/minecraft/util/ExtraCodecs", "NON_EMPTY_STRING" | "PATTERN")
                | ("net/minecraft/resources/Identifier", "CODEC")
                | ("net/minecraft/world/item/Item", "CODEC") => NbtShape::String,
                // `ItemStackTemplate.CODEC`: `{id, count (omitted at 1), components}`. A
                // template with components is refused by `template_fields` below.
                ("net/minecraft/world/item/ItemStackTemplate", "CODEC") => {
                    NbtShape::Compound(template_fields())
                }
                _ => return None,
            })
        }
        _ => None,
    }
}

/// `ItemStackTemplate.MAP_CODEC`'s fields Decaf types: `id` (the item holder's id) and `count`
/// (`ExtraCodecs.intRange(1, 99)`). `components` (a `DataComponentPatch`, each value in its own
/// type's codec) has no shape here, so a template that carries one is counted.
fn template_fields() -> Vec<(String, NbtShape)> {
    vec![
        ("id".to_owned(), NbtShape::String),
        ("count".to_owned(), NbtShape::Int),
        ("components".to_owned(), NbtShape::Untyped),
    ]
}

/// The fields of a `MapCodec` node (a record's `App`, a `fieldOf`, ...), appended to `fields`.
fn map_shape(node: &Value, fields: &mut Vec<(String, NbtShape)>, depth: usize) -> Option<()> {
    if depth > MAX_NODE_DEPTH || fields.len() > MAX_GRAPH_NODES {
        return None;
    }
    let values = held_values(node)?;
    let Some(Value::Ref(Some(kind))) = values.first() else {
        return None;
    };
    match kind.as_str() {
        RECORD_MAP => map_shape(values.get(2)?, fields, depth + 1),
        POINT | UNIT => Some(()),
        GETTER => map_shape(values.get(2)?, fields, depth + 1),
        APPLIED => {
            let (_, parts) = product_parts(values.get(2)?)?;
            for part in &parts {
                map_shape(part, fields, depth + 1)?;
            }
            Some(())
        }
        FIELD | OPTIONAL => {
            let (Some(inner), Some(Value::Ref(Some(name)))) = (values.get(2), values.get(3)) else {
                return None;
            };
            let shape = value_shape(inner, depth + 1)?;
            if fields.iter().any(|(field, _)| field == name) {
                // Two fields under one key: NbtOps' record builder would merge them.
                return None;
            }
            fields.push((name.clone(), shape));
            Some(())
        }
        MAP_XMAP | FLAT_XMAP | COMAP_FLAT_MAP => map_shape(values.get(2)?, fields, depth + 1),
        CONSTANT => {
            let (Some(Value::Ref(Some(owner))), Some(Value::Ref(Some(name)))) =
                (values.get(2), values.get(3))
            else {
                return None;
            };
            if owner == "net/minecraft/world/item/ItemStackTemplate" && name == "MAP_CODEC" {
                fields.extend(template_fields());
                Some(())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The [`DfuInput`] the codec of `shape` decodes identically to `NbtOps.INSTANCE` on `nbt`,
/// preserving exact NBT numeric tag carriers (`NbtByte`/`NbtShort`/`NbtInt`/`NbtLong`/
/// `NbtFloat`/`NbtDouble`) so `NbtOps` `NumericTag.box()` conversions match MC 26.3 bit-for-bit
/// without lossy `serde_json` double-rounding. Returns `None` where `NbtOps` and the shape
/// cannot agree (non-matching tag kind, untyped field, list of mixed element kinds): the caller
/// counts it.
pub(crate) fn codec_input_from_nbt(shape: &NbtShape, nbt: &Nbt) -> Option<DfuInput> {
    input_from_nbt_depth(shape, nbt, 0)
}

fn input_from_nbt_depth(shape: &NbtShape, nbt: &Nbt, depth: usize) -> Option<DfuInput> {
    if depth > crate::runtime::java_nbt::MAX_DEPTH {
        return None;
    }
    Some(match (shape, nbt) {
        (NbtShape::Compound(fields), Nbt::Compound(entries)) => {
            let mut object = Vec::new();
            for (name, field) in fields {
                if let Some(tag) = entries.get(name) {
                    object.push((name.clone(), input_from_nbt_depth(field, tag, depth + 1)?));
                }
            }
            DfuInput::Object(DfuObject(object))
        }
        (NbtShape::List(element), Nbt::List(items)) => DfuInput::Array(
            items
                .iter()
                .map(|item| input_from_nbt_depth(element, item, depth + 1))
                .collect::<Option<_>>()?,
        ),
        (NbtShape::Bool, Nbt::Byte(b)) => DfuInput::Bool(*b != 0),
        (
            NbtShape::Byte
            | NbtShape::Short
            | NbtShape::Int
            | NbtShape::Long
            | NbtShape::Float
            | NbtShape::Double,
            Nbt::Byte(n),
        ) => DfuInput::Number(DfuNumber::NbtByte(*n)),
        (
            NbtShape::Byte
            | NbtShape::Short
            | NbtShape::Int
            | NbtShape::Long
            | NbtShape::Float
            | NbtShape::Double,
            Nbt::Short(n),
        ) => DfuInput::Number(DfuNumber::NbtShort(*n)),
        (
            NbtShape::Byte
            | NbtShape::Short
            | NbtShape::Int
            | NbtShape::Long
            | NbtShape::Float
            | NbtShape::Double,
            Nbt::Int(n),
        ) => DfuInput::Number(DfuNumber::NbtInt(*n)),
        (
            NbtShape::Byte
            | NbtShape::Short
            | NbtShape::Int
            | NbtShape::Long
            | NbtShape::Float
            | NbtShape::Double,
            Nbt::Long(n),
        ) => DfuInput::Number(DfuNumber::NbtLong(*n)),
        (
            NbtShape::Byte
            | NbtShape::Short
            | NbtShape::Int
            | NbtShape::Long
            | NbtShape::Float
            | NbtShape::Double,
            Nbt::Float(bits),
        ) => DfuInput::Number(DfuNumber::NbtFloat(*bits)),
        (
            NbtShape::Byte
            | NbtShape::Short
            | NbtShape::Int
            | NbtShape::Long
            | NbtShape::Float
            | NbtShape::Double,
            Nbt::Double(bits),
        ) => DfuInput::Number(DfuNumber::NbtDouble(*bits)),
        (NbtShape::String, Nbt::String(s)) => DfuInput::String(s.clone()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::callback_marker;

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn nodes_hold_callbacks_and_reject_forged_strings_and_other_families() {
        let callback = callback_marker::lambda_from_text(
            "demo/P",
            0,
            "java/util/function/Function",
            "demo/P#f(Ljava/lang/Object;)Ljava/lang/Object;",
            "",
        );
        let mut host = crate::runtime::StdHost::new();
        let inner = constant(
            "com/mojang/serialization/codecs/PrimitiveCodec",
            CODEC,
            "INT",
        );
        let field = invoke(
            &mut host,
            &method(
                CODEC,
                "fieldOf",
                "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;",
            ),
            Some(&inner),
            &[Value::Ref(Some("n".into()))],
        )
        .unwrap();
        assert_eq!(tag(&field).as_deref(), Some(FIELD));
        let forged_text = held_values(&field).unwrap();
        assert!(matches!(forged_text.first(), Some(Value::Ref(Some(tag))) if tag == FIELD));
        let getter = invoke(
            &mut host,
            &method(
                MAP_CODEC,
                "forGetter",
                "(Ljava/util/function/Function;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
            ),
            Some(&field),
            std::slice::from_ref(&callback),
        )
        .unwrap();
        assert_eq!(tag(&getter).as_deref(), Some(GETTER));
        assert!(held_values(&getter).unwrap().iter().any(is_callback));
        let stream = Value::Host(HostRef::new(HostKind::StreamCodec, "stream"));
        assert!(
            invoke(
                &mut host,
                &method(
                    CODEC,
                    "xmap",
                    "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
                ),
                Some(&stream),
                &[callback.clone(), callback.clone()],
            )
            .is_none()
        );
        let forged = Value::Ref(Some("dfu-field,1".into()));
        assert!(
            invoke(
                &mut host,
                &method(
                    MAP_CODEC,
                    "forGetter",
                    "(Ljava/util/function/Function;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;",
                ),
                Some(&forged),
                std::slice::from_ref(&callback),
            )
            .is_none()
        );
    }

    #[test]
    fn common_fields_and_products_and_keep_builder_construction_non_null() {
        let mut host = crate::runtime::StdHost::new();
        let instance = node(&mut host, INSTANCE, Vec::new()).unwrap();
        let common = invoke(
            &mut host,
            &method(
                "net/minecraft/world/level/storage/loot/functions/LootItemConditionalFunction",
                "commonFields",
                "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P1;",
            ),
            None,
            std::slice::from_ref(&instance),
        )
        .unwrap();
        let extra = node(
            &mut host,
            PRODUCT,
            vec![
                Value::Int(3),
                constant(MAP_CODEC, MAP_CODEC, "extra-1"),
                constant(MAP_CODEC, MAP_CODEC, "extra-2"),
                constant(MAP_CODEC, MAP_CODEC, "extra-3"),
            ],
        )
        .unwrap();
        let combined = invoke(
            &mut host,
            &method(
                "com/mojang/datafixers/Products$P1",
                "and",
                "(Lcom/mojang/datafixers/Products$P3;)Lcom/mojang/datafixers/Products$P4;",
            ),
            Some(&common),
            &[extra],
        )
        .unwrap();
        assert_eq!(tag(&common).as_deref(), Some(PRODUCT));
        assert_eq!(tag(&combined).as_deref(), Some(PRODUCT));
        assert!(host.unknown_host_calls().is_empty());
    }

    #[test]
    fn opaque_products_never_become_exact_products_or_apps() {
        let and = method(
            "com/mojang/datafixers/Products$P1",
            "and",
            "(Lcom/mojang/datafixers/Products$P1;)Lcom/mojang/datafixers/Products$P2;",
        );
        let apply = method(
            "com/mojang/datafixers/Products$P1",
            "apply",
            "(Ljava/util/function/Function;)Lcom/mojang/datafixers/kinds/App;",
        );
        for (receiver_opaque, argument_opaque) in [(false, true), (true, false), (true, true)] {
            let mut host = crate::runtime::StdHost::new();
            let receiver = if receiver_opaque {
                opaque_product(1)
            } else {
                node(&mut host, PRODUCT, vec![Value::Int(1), Value::Void]).unwrap()
            };
            let argument = if argument_opaque {
                opaque_product(1)
            } else {
                node(&mut host, PRODUCT, vec![Value::Int(1), Value::Void]).unwrap()
            };
            let result = invoke(&mut host, &and, Some(&receiver), &[argument]).unwrap();
            assert_eq!(tag(&result).as_deref(), Some(PRODUCT));
            assert_eq!(held_values(&result).unwrap().len(), 3);
            assert_eq!(host.unknown_host_call_count(), 1);
        }

        let mut host = crate::runtime::StdHost::new();
        let opaque = opaque_product(1);
        let result = invoke(&mut host, &apply, Some(&opaque), &[Value::Ref(None)]).unwrap();
        assert_eq!(tag(&result).as_deref(), Some(APPLIED));
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    /// `Products.Pn` are records: a product equals itself, and the model counts `equals` between
    /// two distinct products rather than answering identity (their components may be equal).
    #[test]
    fn product_equals_is_identity_for_itself_and_counted_otherwise() {
        use crate::runtime::Host;
        let mut host = crate::runtime::StdHost::new();
        let instance = node(&mut host, INSTANCE, Vec::new()).unwrap();
        let common = |host: &mut crate::runtime::StdHost| {
            invoke(
                host,
                &method(
                    "net/minecraft/world/level/storage/loot/functions/LootItemConditionalFunction",
                    "commonFields",
                    "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P1;",
                ),
                None,
                std::slice::from_ref(&instance),
            )
            .unwrap()
        };
        let first = common(&mut host);
        let second = common(&mut host);
        let equals = method(
            "com/mojang/datafixers/Products$P1",
            "equals",
            "(Ljava/lang/Object;)Z",
        );
        let itself = host
            .invoke_instance(&equals, &first, std::slice::from_ref(&first))
            .unwrap();
        assert_eq!(itself, Value::Int(1));
        assert!(host.unknown_host_calls().is_empty());
        let _ = host.invoke_instance(&equals, &first, &[second]);
        assert_eq!(
            host.unknown_host_call_count(),
            1,
            "{:?}",
            host.unknown_host_calls()
        );
    }

    #[test]
    fn collector_keeps_xmap_callback_after_sources_are_dropped() {
        let callback = callback_marker::lambda_from_text(
            "demo/P",
            1,
            "java/util/function/Function",
            "demo/P#g(Ljava/lang/Object;)Ljava/lang/Object;",
            "",
        );
        let inner = constant(
            "com/mojang/serialization/codecs/PrimitiveCodec",
            CODEC,
            "INT",
        );
        let mut host = crate::runtime::StdHost::new();
        let mapped = invoke(
            &mut host,
            &method(
                CODEC,
                "xmap",
                "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
            ),
            Some(&inner),
            &[callback.clone(), callback.clone()],
        )
        .unwrap();
        let mut host = crate::runtime::StdHost::new();
        std::sync::Arc::make_mut(&mut host.persistent_static_fields)
            .insert("demo/Main.CODEC".into(), mapped.clone());
        drop(callback);
        drop(inner);
        let mut heap = crate::runtime::heap::JavaHeap::default();
        for _ in 0..3 {
            crate::runtime::heap::collect(&mut heap, &mut host, &[]);
        }
        assert!(held_values(&mapped).unwrap().iter().any(is_callback));
    }
    #[test]
    fn per_jar_budgets_refuse_with_current_and_maximum() {
        let field_method = method(
            CODEC,
            "fieldOf",
            "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;",
        );
        let inner = constant(
            "com/mojang/serialization/codecs/PrimitiveCodec",
            CODEC,
            "INT",
        );
        let mut host = crate::runtime::StdHost::new();
        for index in 0..256 {
            let name = Value::Ref(Some(format!("field-{index}")));
            assert!(invoke(&mut host, &field_method, Some(&inner), &[name]).is_some());
        }
        assert!(
            invoke(
                &mut host,
                &field_method,
                Some(&inner),
                &[Value::Ref(Some("overflow".into()))]
            )
            .is_none()
        );
        assert!(host.dfu_codec_refusals().iter().any(|text| {
            text.contains("node budget exceeded")
                && text.contains("current 256")
                && text.contains("maximum 256")
        }));

        let mut callback_host = crate::runtime::StdHost::new();
        let xmap_method = method(
            CODEC,
            "xmap",
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
        );
        for index in 0..64 {
            let callback = callback_marker::lambda_from_text(
                "demo/Budget",
                index as u16,
                "java/util/function/Function",
                "demo/Budget#map(Ljava/lang/Object;)Ljava/lang/Object;",
                "",
            );
            assert!(
                invoke(
                    &mut callback_host,
                    &xmap_method,
                    Some(&inner),
                    &[callback.clone(), callback],
                )
                .is_some()
            );
        }
        let callback = callback_marker::lambda_from_text(
            "demo/Budget",
            64,
            "java/util/function/Function",
            "demo/Budget#map(Ljava/lang/Object;)Ljava/lang/Object;",
            "",
        );
        assert!(
            invoke(
                &mut callback_host,
                &xmap_method,
                Some(&inner),
                &[callback.clone(), callback],
            )
            .is_none()
        );
        assert!(callback_host.dfu_codec_refusals().iter().any(|text| {
            text.contains("callback-root budget exceeded")
                && text.contains("current 64")
                && text.contains("maximum 64")
        }));

        let mut name_host = crate::runtime::StdHost::new();
        let long_name = Value::Ref(Some("x".repeat(MAX_FIELD_NAME_BYTES + 1)));
        assert!(invoke(&mut name_host, &field_method, Some(&inner), &[long_name]).is_none());
        assert!(name_host.dfu_codec_refusals().iter().any(|text| {
            text.contains("field-name budget exceeded")
                && text.contains("current 257")
                && text.contains("maximum 256")
        }));
    }

    #[test]
    fn optional_field_of_four_arg_retains_both_lifecycles() {
        let mut host = crate::runtime::StdHost::new();
        let inner = constant(
            "com/mojang/serialization/codecs/PrimitiveCodec",
            CODEC,
            "INT",
        );
        let field_lc = lifecycle("stable");
        let default_lc = lifecycle("experimental");
        let opt4 = invoke(
            &mut host,
            &method(
                CODEC,
                "optionalFieldOf",
                "(Ljava/lang/String;Lcom/mojang/serialization/Lifecycle;Ljava/lang/Object;Lcom/mojang/serialization/Lifecycle;)Lcom/mojang/serialization/MapCodec;",
            ),
            Some(&inner),
            &[
                Value::Ref(Some("x".into())),
                field_lc.clone(),
                Value::Boxed(crate::runtime::Boxed::Integer(7)),
                default_lc.clone(),
            ],
        )
        .expect("4-arg optionalFieldOf");
        let held = held_values(&opt4).expect("held values");
        assert_eq!(held.get(5), Some(&Value::Boxed(crate::runtime::Boxed::Integer(7))));
        assert_eq!(held.get(6), Some(&field_lc));
        assert_eq!(held.get(7), Some(&default_lc));

        let opt3 = invoke(
            &mut host,
            &method(
                CODEC,
                "optionalFieldOf",
                "(Ljava/lang/String;Ljava/lang/Object;Lcom/mojang/serialization/Lifecycle;)Lcom/mojang/serialization/MapCodec;",
            ),
            Some(&inner),
            &[
                Value::Ref(Some("y".into())),
                Value::Boxed(crate::runtime::Boxed::Integer(9)),
                field_lc.clone(),
            ],
        )
        .expect("3-arg optionalFieldOf");
        let held3 = held_values(&opt3).expect("held3 values");
        assert_eq!(held3.get(5), Some(&Value::Boxed(crate::runtime::Boxed::Integer(9))));
        assert_eq!(held3.get(6), Some(&lifecycle("experimental")));
        assert_eq!(held3.get(7), Some(&field_lc));
    }

    #[test]
    fn int_providers_and_float_range_build_and_keep_use_counted() {
        let mut host = crate::runtime::StdHost::new();
        for field in ["CODEC", "NON_NEGATIVE_CODEC", "POSITIVE_CODEC"] {
            let static_ref = method(
                "net/minecraft/util/valueproviders/IntProviders",
                field,
                "Lcom/mojang/serialization/Codec;",
            );
            let c = static_field(&static_ref).unwrap_or_else(|| panic!("missing {field}"));
            assert!(codec_receiver(&c), "{field} must be a codec receiver");
            assert_eq!(codec_type(&c), Some(CODEC));
        }

        let ip_codec = invoke(
            &mut host,
            &method(
                "net/minecraft/util/valueproviders/IntProviders",
                "codec",
                "(II)Lcom/mojang/serialization/Codec;",
            ),
            None,
            &[Value::Int(0), Value::Int(16)],
        )
        .expect("IntProviders.codec(0, 16)");
        assert_eq!(tag(&ip_codec).as_deref(), Some(INT_PROVIDER_CODEC));
        assert!(codec_receiver(&ip_codec));

        let validated = invoke(
            &mut host,
            &method(
                "net/minecraft/util/valueproviders/IntProviders",
                "validateCodec",
                "(IILcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            None,
            &[Value::Int(1), Value::Int(8), ip_codec.clone()],
        )
        .expect("IntProviders.validateCodec");
        assert_eq!(tag(&validated).as_deref(), Some(INT_PROVIDER_CODEC));
        assert!(codec_receiver(&validated));

        // Invalid/null inner codec must stay unmodelled (counted).
        assert!(
            invoke(
                &mut host,
                &method(
                    "net/minecraft/util/valueproviders/IntProviders",
                    "validateCodec",
                    "(IILcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                ),
                None,
                &[Value::Int(1), Value::Int(8), Value::Ref(None)],
            )
            .is_none()
        );

        let flt = invoke(
            &mut host,
            &method(CODEC, "floatRange", "(FF)Lcom/mojang/serialization/Codec;"),
            None,
            &[Value::Float(0.0), Value::Float(1.0)],
        )
        .expect("Codec.floatRange(0.0f, 1.0f)");
        assert_eq!(tag(&flt).as_deref(), Some(FLOAT_RANGE));
        assert!(codec_receiver(&flt));

        // Combinators (CherryFoliagePlacer.<clinit> pattern) accept both codecs with zero counts.
        let field_of = method(
            CODEC,
            "fieldOf",
            "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;",
        );
        let ip_field = invoke(
            &mut host,
            &field_of,
            Some(&ip_codec),
            &[Value::Ref(Some("height".into()))],
        )
        .expect("IntProviders.codec.fieldOf");
        assert_eq!(tag(&ip_field).as_deref(), Some(FIELD));

        let flt_field = invoke(
            &mut host,
            &field_of,
            Some(&flt),
            &[Value::Ref(Some("corner_hole_chance".into()))],
        )
        .expect("Codec.floatRange.fieldOf");
        assert_eq!(tag(&flt_field).as_deref(), Some(FIELD));

        // Decode/encode remain unmodelled (counted).
        let decode = method(
            CODEC,
            "decode",
            "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;",
        );
        assert!(
            invoke(
                &mut host,
                &decode,
                Some(&ip_codec),
                &[Value::Ref(None), Value::Ref(None)],
            )
            .is_none()
        );
        assert!(
            invoke(
                &mut host,
                &decode,
                Some(&flt),
                &[Value::Ref(None), Value::Ref(None)],
            )
            .is_none()
        );
        assert!(host.unknown_host_calls().is_empty());
    }

    #[test]
    fn is_f32_midpoint_detects_normal_overflow_subnormal_and_underflow_boundaries() {
        // Normal midpoint: 1.0 + 2^-24 (both 1.00000005960464478 and 1.00000005960464477 round here in f64).
        let mid_one: f64 = "1.00000005960464478".parse().unwrap();
        assert!(is_f32_midpoint(mid_one));
        assert!(is_f32_midpoint(-mid_one));
        assert!(!is_f32_midpoint(f64::from_bits(mid_one.to_bits() + 1)));
        assert!(!is_f32_midpoint(f64::from_bits(mid_one.to_bits() - 1)));

        // Overflow midpoint: (2 - 2^-24) * 2^127 (both 3.4028235677973366e38 and ...3367e38 round here).
        let mid_ovf: f64 = "3.4028235677973366e38".parse().unwrap();
        assert!(is_f32_midpoint(mid_ovf));
        assert!(is_f32_midpoint(-mid_ovf));
        assert!(!is_f32_midpoint(f64::from_bits(mid_ovf.to_bits() - 1)));
        assert!(!is_f32_midpoint(f64::from_bits(mid_ovf.to_bits() + 1)));
        assert!(!is_f32_midpoint(1e39));

        // Subnormal midpoint between largest subnormal and smallest normal (2^-126 - 2^-150).
        let sub_hi = f64::from(f32::MIN_POSITIVE) - 2.0_f64.powi(-150);
        assert!(is_f32_midpoint(sub_hi));
        assert!(!is_f32_midpoint(f64::from_bits(sub_hi.to_bits() - 1)));
        assert!(!is_f32_midpoint(f64::from_bits(sub_hi.to_bits() + 1)));

        // Subnormal midpoint 1.5 * 2^-149 (exp == -149).
        let sub_lo = 1.5 * 2.0_f64.powi(-149);
        assert!(is_f32_midpoint(sub_lo));
        assert!(!is_f32_midpoint(f64::from_bits(sub_lo.to_bits() - 1)));
        assert!(!is_f32_midpoint(f64::from_bits(sub_lo.to_bits() + 1)));

        // Underflow-to-zero midpoint: 2^-150 (7.006492321624085e-46 vs ...086e-46).
        let underflow_mid: f64 = "7.006492321624085e-46".parse().unwrap();
        assert!(is_f32_midpoint(underflow_mid));
        assert!(is_f32_midpoint(-underflow_mid));
        assert!(!is_f32_midpoint(f64::from_bits(
            underflow_mid.to_bits() - 1
        )));
        assert!(!is_f32_midpoint(f64::from_bits(
            underflow_mid.to_bits() + 1
        )));

        // Ordinary values and zeros are never midpoints.
        for safe in [0.0, -0.0, 0.5, 1.0, 1.25, 0.1, 1e-50, 1e-320] {
            assert!(!is_f32_midpoint(safe), "unexpected midpoint for {safe}");
        }
        assert!(is_f32_midpoint(f64::NAN));
        assert!(is_f32_midpoint(f64::INFINITY));
    }

    #[test]
    fn dfu_number_conversions_match_gson_and_nbtops_oracles() {
        // Gson LazilyParsedNumber (JsonText)
        let n_float = DfuNumber::JsonText("1.00000005960464478".into());
        assert_eq!(n_float.to_float_bits(), NumConv::Ok(0x3f80_0001));
        assert_eq!(n_float.to_int(), NumConv::Ok(1));

        let n_max = DfuNumber::JsonText("3.4028235677973366e38".into());
        assert_eq!(n_max.to_float_bits(), NumConv::Ok(0x7f7f_ffff));
        assert_eq!(n_max.to_int(), NumConv::Ok(-377_487_360));
        assert_eq!(n_max.to_long(), NumConv::Ok(4_220_827_102_007_525_376));

        let n_1e20 = DfuNumber::JsonText("1e20".into());
        assert_eq!(n_1e20.to_int(), NumConv::Ok(1_661_992_960));
        assert_eq!(n_1e20.to_long(), NumConv::Ok(7_766_279_631_452_241_920));
        assert_eq!(n_1e20.to_short(), NumConv::Ok(0));
        assert_eq!(n_1e20.to_byte(), NumConv::Ok(0));

        // Scale >= 10000 throws NumberFormatException on int/long -> Unmodelled, exact on float/double.
        let n_huge = DfuNumber::JsonText("1e10000".into());
        assert!(matches!(n_huge.to_int(), NumConv::Unmodelled(_)));
        assert!(matches!(n_huge.to_long(), NumConv::Unmodelled(_)));
        assert_eq!(n_huge.to_float_bits(), NumConv::Ok(0x7f80_0000));
        assert_eq!(n_huge.to_double(), NumConv::Ok(f64::INFINITY));

        // NbtOps numeric tags
        let nbt_1e20 = DfuNumber::NbtDouble(1e20_f64.to_bits());
        assert_eq!(nbt_1e20.to_int(), NumConv::Ok(i32::MAX));
        assert_eq!(nbt_1e20.to_long(), NumConv::Ok(i64::MAX));
        let nbt_mid = DfuNumber::NbtDouble(1.0000000596046448_f64.to_bits());
        assert_eq!(nbt_mid.to_float_bits(), NumConv::Ok(0x3f80_0000));
        let nbt_long = DfuNumber::NbtLong((1_i64 << 54) + (1_i64 << 30) + 1);
        assert_eq!(nbt_long.to_float_bits(), NumConv::Ok(0x5a80_0001));

        // Pre-parsed serde_json::Number counts midpoints on FLOAT and all floats on INT/LONG.
        let serde_mid: serde_json::Value = serde_json::from_str("1.00000005960464478").unwrap();
        let DfuInput::Number(n_serde_mid) = DfuInput::from_serde(&serde_mid) else {
            panic!("expected number");
        };
        assert!(matches!(
            n_serde_mid.to_float_bits(),
            NumConv::Unmodelled(_)
        ));
        assert!(matches!(n_serde_mid.to_int(), NumConv::Unmodelled(_)));
        assert_eq!(n_serde_mid.to_double(), NumConv::Ok(1.0000000596046448));

        let serde_1e20: serde_json::Value = serde_json::from_str("1e20").unwrap();
        let DfuInput::Number(n_serde_1e20) = DfuInput::from_serde(&serde_1e20) else {
            panic!("expected number");
        };
        assert!(matches!(n_serde_1e20.to_int(), NumConv::Unmodelled(_)));
        assert_eq!(n_serde_1e20.to_float_bits(), NumConv::Ok(0x60ad_78ec));
    }

    #[test]
    fn extra_codecs_w2c_constants_and_factories_round_trip() {
        let mut host = crate::runtime::StdHost::new();
        let field = |owner: &str, name: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "Lcom/mojang/serialization/Codec;".into(),
        };
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let str_codec = host.get_static(&field(CODEC, "STRING")).unwrap();
        let to_str = MethodRef {
            owner: "java/lang/Object".into(),
            name: "toString".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };

        for (name, expected_text) in [
            ("JSON", "passthrough[xmapped]"),
            ("POSITIVE_FLOAT", "Float[flatXmapped]"),
            ("NON_NEGATIVE_FLOAT", "Float[flatXmapped]"),
            ("PATTERN", "String[comapFlatMapped]"),
            ("NON_EMPTY_STRING", "String[flatXmapped]"),
        ] {
            let c = host
                .get_static(&field("net/minecraft/util/ExtraCodecs", name))
                .unwrap();
            assert!(host.unknown_host_calls().is_empty(), "{name}");
            assert_eq!(
                host.invoke_instance(&to_str, &c, &[]).unwrap(),
                Value::Ref(Some(expected_text.into())),
                "{name}"
            );
        }

        let str_list = invoke(
            &mut host,
            &call(CODEC, "listOf", "()Lcom/mojang/serialization/Codec;"),
            Some(&str_codec),
            &[],
        )
        .unwrap();
        let non_empty = invoke(
            &mut host,
            &call(
                "net/minecraft/util/ExtraCodecs",
                "nonEmptyList",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            None,
            std::slice::from_ref(&str_list),
        )
        .unwrap();
        assert_eq!(
            host.invoke_instance(&to_str, &non_empty, &[]).unwrap(),
            Value::Ref(Some("ListCodec[String][flatXmapped]".into()))
        );

        let compact1 = invoke(
            &mut host,
            &call(
                "net/minecraft/util/ExtraCodecs",
                "compactListCodec",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            None,
            std::slice::from_ref(&str_codec),
        )
        .unwrap();
        let compact2 = invoke(
            &mut host,
            &call(
                "net/minecraft/util/ExtraCodecs",
                "compactListCodec",
                "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            None,
            &[str_codec.clone(), str_list.clone()],
        )
        .unwrap();
        let expected_compact = "EitherCodec[first=ListCodec[String], second=String][xmapped]";
        assert_eq!(
            host.invoke_instance(&to_str, &compact1, &[]).unwrap(),
            Value::Ref(Some(expected_compact.into()))
        );
        assert_eq!(
            host.invoke_instance(&to_str, &compact2, &[]).unwrap(),
            Value::Ref(Some(expected_compact.into()))
        );

        let int_codec = host.get_static(&field(CODEC, "INT")).unwrap();
        let compressed = invoke(
            &mut host,
            &call(
                "net/minecraft/util/ExtraCodecs",
                "orCompressed",
                "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            None,
            &[str_codec.clone(), int_codec],
        )
        .unwrap();
        assert_eq!(
            host.invoke_instance(&to_str, &compressed, &[]).unwrap(),
            Value::Ref(Some("String orCompressed Int".into()))
        );
        assert!(host.unknown_host_calls().is_empty());

        // Exact JSON decode/encode checks through NativeJar.
        let pos_f = host
            .get_static(&field("net/minecraft/util/ExtraCodecs", "POSITIVE_FLOAT"))
            .unwrap();
        let nn_f = host
            .get_static(&field(
                "net/minecraft/util/ExtraCodecs",
                "NON_NEGATIVE_FLOAT",
            ))
            .unwrap();
        let nes = host
            .get_static(&field("net/minecraft/util/ExtraCodecs", "NON_EMPTY_STRING"))
            .unwrap();
        let jar = crate::runtime::NativeJar::from_classes(Vec::new());
        assert!(matches!(
            jar.decode_dfu_codec_json_str(&pos_f, "0.0", &mut host)
                .unwrap(),
            DfuCodecResult::Error { ref message, .. } if message == "Value must be positive: 0.0"
        ));
        assert!(matches!(
            jar.decode_dfu_codec_json_str(&nn_f, "-0.0", &mut host)
                .unwrap(),
            DfuCodecResult::Error { ref message, .. } if message == "Value must be non-negative: -0.0"
        ));
        assert!(matches!(
            jar.decode_dfu_codec_json_str(&nn_f, "0.0", &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Boxed(crate::runtime::Boxed::Float(0)))
        ));
        assert!(matches!(
            jar.decode_dfu_codec_json_str(&nes, "\"\"", &mut host)
                .unwrap(),
            DfuCodecResult::Error { ref message, .. } if message == "Expected non-empty string"
        ));
        assert_eq!(
            jar.decode_dfu_codec_json_str(&nes, "\"hi\"", &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Ref(Some("hi".into())))
        );
        assert!(matches!(
            jar.decode_dfu_codec_json_str(&non_empty, "[]", &mut host)
                .unwrap(),
            DfuCodecResult::Error { ref message, .. } if message == "List must have contents"
        ));
        let single_decoded = jar
            .decode_dfu_codec_json_str(&compact1, "\"a\"", &mut host)
            .unwrap();
        let DfuCodecResult::Ok(single_list) = single_decoded else {
            panic!("expected compact single ok: {single_decoded:?}");
        };
        assert_eq!(
            jar.encode_dfu_codec_json(&compact1, &single_list, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(serde_json::json!("a"))
        );
        assert_eq!(
            jar.decode_dfu_codec_json_str(&compressed, "\"abc\"", &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Ref(Some("abc".into())))
        );
    }
}
