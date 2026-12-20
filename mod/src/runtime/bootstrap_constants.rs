//! Stable values observed in Minecraft 26.3 and NeoForge's permission API.

use crate::runtime::{HostKind, HostRef, MethodRef, Value};

pub(crate) const SOUND_TYPE: &str = "net/minecraft/world/level/block/SoundType";
pub(crate) const MAP_COLOR: &str = "net/minecraft/world/level/material/MapColor";
pub(crate) const PUSH_REACTION: &str = "net/minecraft/world/level/material/PushReaction";
pub(crate) const OFFSET_TYPE: &str =
    "net/minecraft/world/level/block/state/BlockBehaviour$OffsetType";
/// 26.3 `PushReaction` constants in declaration order. The capture checked ordinals, that no
/// constant has its own body (each `getClass()` is `PushReaction`) and field identity.
pub(crate) const PUSH_REACTION_CONSTANTS: &[&str] =
    &["PUSH_PULL", "PUSH", "POPPED", "IMMOVEABLE", "IGNORE_ENTITY"];
/// 26.3 `BlockBehaviour$OffsetType` constants in declaration order, checked the same way.
pub(crate) const OFFSET_TYPE_CONSTANTS: &[&str] = &["NONE", "XZ", "XYZ"];
pub(crate) const PERMISSION_TYPE: &str =
    "net/neoforged/neoforge/server/permission/nodes/PermissionType";

// Every public static final `MapColor` and `SoundType` of the 26.3 server, captured after
// `SharedConstants.tryDetectVersion` and `Bootstrap.bootStrap` from the pinned server jar under
// JDK 25.0.5 (`hj-scratch/w1220-p1/capture/Capture.java`, run under `unshare -rn`). Each row
// is one distinct object: the capture checked by identity that no field aliases another and
// that every object's class is exactly `MapColor` / `SoundType`. Only names and numbers are
// kept, no game code. `MapColor` rows are `name<TAB>id<TAB>col`, `SoundType` rows are names.
const MAP_COLORS: &str = crate::runtime::vendored_map_colors_26_3_tsv::VENDORED_DATA;
const SOUND_TYPES: &str = crate::runtime::vendored_sound_types_26_3_tsv::VENDORED_DATA;

/// The captured `(id, col)` of `MapColor.<name>`, or `None` for a name 26.3's `MapColor` does
/// not declare. Each constant is its own `new MapColor(id, col)` in `MapColor.<clinit>`, so
/// two names never share an object (verified by identity in the capture).
pub(crate) fn map_color(name: &str) -> Option<(i32, i32)> {
    MAP_COLORS.lines().find_map(|line| {
        let mut row = line.split('\t');
        (row.next()? == name).then_some(())?;
        let id = row.next()?.parse().ok()?;
        let col = row.next()?.parse().ok()?;
        row.next().is_none().then_some((id, col))
    })
}

/// Whether `SoundType.<name>` is one of the 131 captured 26.3 constants. Each is a distinct
/// object (no aliases, verified by identity in the capture). No sound-event accessor is
/// implied: reading a `SoundType`'s sounds or volume stays counted.
pub(crate) fn captured_sound(name: &str) -> bool {
    !name.is_empty() && SOUND_TYPES.lines().any(|line| line == name)
}

/// A stored builder field no longer represents the result after
/// a fluent write, even when the declaration cannot carry its value.
pub(crate) fn captured_field(setter: &MethodRef) -> Option<(&'static str, &'static str)> {
    let param = setter
        .descriptor
        .strip_prefix('(')?
        .strip_suffix(crate::runtime::BLOCK_PROPERTIES_DESC)?
        .strip_suffix(')')?;
    match (setter.name.as_str(), param) {
        (
            "mapColor",
            "Lnet/minecraft/world/item/DyeColor;"
            | "Lnet/minecraft/world/level/material/MapColor;"
            | "Ljava/util/function/Function;",
        ) => Some(("mapColor", "Ljava/util/function/Function;")),
        ("sound", "Lnet/minecraft/world/level/block/SoundType;") => {
            Some(("soundType", "Lnet/minecraft/world/level/block/SoundType;"))
        }
        ("pushReaction", "Lnet/minecraft/world/level/material/PushReaction;") => Some((
            "pushReaction",
            "Lnet/minecraft/world/level/material/PushReaction;",
        )),
        ("lightLevel", "Ljava/util/function/ToIntFunction;") => {
            Some(("lightEmission", "Ljava/util/function/ToIntFunction;"))
        }
        (
            "instrument",
            "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
        ) => Some((
            "instrument",
            "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
        )),
        ("offsetType", "Lnet/minecraft/world/level/block/state/BlockBehaviour$OffsetType;") => {
            Some((
                "offsetFunction",
                "Lnet/minecraft/world/level/block/state/BlockBehaviour$OffsetFunction;",
            ))
        }
        _ => None,
    }
}

/// Exact field-to-setter pairs used in 26.3 block declarations. These
/// constant-pool references identify the source of a counted value only.
/// They do not establish its class, nullness, identity or numeric fields.
pub(crate) fn opaque_block_setting(setter: &MethodRef, field: &MethodRef) -> Option<u32> {
    use crate::runtime::builder_settings::uncarried;

    if setter.owner != crate::runtime::BLOCK_PROPERTIES_CLASS {
        return None;
    }
    match (
        setter.name.as_str(),
        setter.descriptor.as_str(),
        field.owner.as_str(),
        field.name.as_str(),
        field.descriptor.as_str(),
    ) {
        // Any captured 26.3 constant of the parameter's own class (`map_colors_26_3.tsv`,
        // `sound_types_26_3.tsv`, the `PushReaction` enum). These setters never inspect the
        // argument: `mapColor(MapColor)` captures it in a lambda, `sound` and `pushReaction`
        // are `aload_0; aload_1; putfield; aload_0; areturn` (javap, w1220-p1 setters.tsv).
        (
            "mapColor",
            "(Lnet/minecraft/world/level/material/MapColor;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
            MAP_COLOR,
            name,
            "Lnet/minecraft/world/level/material/MapColor;",
        ) if map_color(name).is_some() => Some(uncarried::OPAQUE_MAP_COLOR),
        (
            "sound",
            "(Lnet/minecraft/world/level/block/SoundType;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
            SOUND_TYPE,
            name,
            "Lnet/minecraft/world/level/block/SoundType;",
        ) if captured_sound(name) => Some(uncarried::OPAQUE_SOUND_TYPE),
        (
            "pushReaction",
            "(Lnet/minecraft/world/level/material/PushReaction;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
            PUSH_REACTION,
            name,
            "Lnet/minecraft/world/level/material/PushReaction;",
        ) if PUSH_REACTION_CONSTANTS.contains(&name) => Some(uncarried::OPAQUE_PUSH_REACTION),
        _ => None,
    }
}

// NeoForge 26.3.x PermissionTypes declares these four singleton instances.
fn permission_class(name: &str) -> Option<&'static str> {
    match name {
        "boolean" => Some("java/lang/Boolean"),
        "integer" => Some("java/lang/Integer"),
        "string" => Some("java/lang/String"),
        "component" => Some("net/minecraft/network/chat/Component"),
        _ => None,
    }
}

/// Whether `handle` is one of NeoForge `PermissionTypes`'s four `public static final` singletons.
pub(crate) fn is_static_permission_type(handle: &HostRef) -> bool {
    handle.kind() == HostKind::NeoForgePermissionType && permission_class(handle.key()).is_some()
}

pub(crate) fn static_field(r: &MethodRef) -> Option<Value> {
    let (kind, key) = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (SOUND_TYPE, name, "Lnet/minecraft/world/level/block/SoundType;")
            if captured_sound(name) =>
        {
            (HostKind::SoundType, name.to_owned())
        }
        (MAP_COLOR, name, "Lnet/minecraft/world/level/material/MapColor;") => {
            map_color(name)?;
            (HostKind::MapColor, name.to_owned())
        }
        (
            "net/neoforged/neoforge/server/permission/nodes/PermissionTypes",
            name,
            "Lnet/neoforged/neoforge/server/permission/nodes/PermissionType;",
        ) => {
            let name = match name {
                "BOOLEAN" => "boolean",
                "INTEGER" => "integer",
                "STRING" => "string",
                "COMPONENT" => "component",
                _ => return None,
            };
            (HostKind::NeoForgePermissionType, name.to_owned())
        }
        _ => return None,
    };
    Some(Value::Host(HostRef::new(kind, key)))
}

pub(crate) fn field(receiver: &Value, r: &MethodRef) -> Option<Value> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if handle.kind() != HostKind::MapColor || r.owner != MAP_COLOR || r.descriptor != "I" {
        return None;
    }
    let (id, rgb) = map_color(handle.key())?;
    Some(Value::Int(match r.name.as_str() {
        "id" => id,
        "col" => rgb,
        _ => return None,
    }))
}

pub(crate) fn virtual_call(receiver: &Value, r: &MethodRef) -> Option<Value> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if handle.kind() != HostKind::NeoForgePermissionType || r.owner != PERMISSION_TYPE {
        return None;
    }
    let token = permission_class(handle.key())?;
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("typeName", "()Ljava/lang/String;") => Some(Value::Ref(Some(handle.key().to_owned()))),
        ("typeToken", "()Ljava/lang/Class;") => {
            Some(Value::Host(HostRef::new(HostKind::Class, token)))
        }
        _ => None,
    }
}
