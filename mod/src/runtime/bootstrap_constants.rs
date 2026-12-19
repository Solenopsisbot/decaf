//! Stable values observed in Minecraft 26.3 and NeoForge's permission API.

use crate::runtime::{HostKind, HostRef, MethodRef, Value};

pub(crate) const SOUND_TYPE: &str = "net/minecraft/world/level/block/SoundType";
pub(crate) const MAP_COLOR: &str = "net/minecraft/world/level/material/MapColor";
pub(crate) const PERMISSION_TYPE: &str =
    "net/neoforged/neoforge/server/permission/nodes/PermissionType";

// `MapColor.<clinit>` in the 26.3 server. Other entries still go to the
// ordinary unknown field policy until their values are modelled.
pub(crate) fn map_color(name: &str) -> Option<(i32, i32)> {
    match name {
        // MapColor.<clinit> 184..195 and 296..307, separate allocations.
        "WOOD" => Some((13, 9_402_184)),
        "COLOR_GRAY" => Some((21, 5_000_268)),
        "ICE" => Some((5, 10_526_975)),
        "WATER" => Some((12, 4_210_943)),
        _ => None,
    }
}

// SoundType.<clinit> allocates separate objects at 27 and 135,
// publishing them at 51 and 159. No sound-event accessor is implied.
pub(crate) fn captured_sound(name: &str) -> bool {
    // Distinct static final fields reached by identity in the vanilla
    // BlockSetType and WoodType initializer capture (wood_26_3.tsv).
    matches!(
        name,
        "WOOD"
            | "STONE"
            | "IRON"
            | "COPPER"
            | "METAL"
            | "CHERRY_WOOD"
            | "BAMBOO_WOOD"
            | "NETHER_WOOD"
            | "HANGING_SIGN"
            | "NETHER_WOOD_HANGING_SIGN"
            | "BAMBOO_WOOD_HANGING_SIGN"
            | "CHERRY_WOOD_HANGING_SIGN"
    )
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
        (
            "mapColor",
            "(Lnet/minecraft/world/level/material/MapColor;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
            MAP_COLOR,
            "COLOR_BLACK"
            | "COLOR_BLUE"
            | "COLOR_BROWN"
            | "COLOR_CYAN"
            | "COLOR_GRAY"
            | "COLOR_GREEN"
            | "COLOR_LIGHT_BLUE"
            | "COLOR_LIGHT_GRAY"
            | "COLOR_LIGHT_GREEN"
            | "COLOR_MAGENTA"
            | "COLOR_ORANGE"
            | "COLOR_PINK"
            | "COLOR_PURPLE"
            | "COLOR_RED"
            | "COLOR_YELLOW"
            | "GRASS"
            | "METAL"
            | "NONE"
            | "PLANT"
            | "QUARTZ"
            | "STONE"
            | "TERRACOTTA_BLACK"
            | "TERRACOTTA_BLUE"
            | "TERRACOTTA_BROWN"
            | "TERRACOTTA_CYAN"
            | "TERRACOTTA_GRAY"
            | "TERRACOTTA_GREEN"
            | "TERRACOTTA_LIGHT_BLUE"
            | "TERRACOTTA_LIGHT_GRAY"
            | "TERRACOTTA_MAGENTA"
            | "TERRACOTTA_ORANGE"
            | "TERRACOTTA_PINK"
            | "TERRACOTTA_PURPLE"
            | "TERRACOTTA_RED"
            | "TERRACOTTA_WHITE"
            | "TERRACOTTA_YELLOW"
            | "WOOD"
            | "WOOL",
            "Lnet/minecraft/world/level/material/MapColor;",
        ) => Some(uncarried::OPAQUE_MAP_COLOR),
        (
            "sound",
            "(Lnet/minecraft/world/level/block/SoundType;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
            "net/minecraft/world/level/block/SoundType",
            "AZALEA_LEAVES" | "BAMBOO" | "BAMBOO_WOOD" | "CALCITE" | "CHAIN" | "CHERRY_LEAVES"
            | "CHERRY_WOOD" | "CORAL_BLOCK" | "DECORATED_POT" | "DEEPSLATE" | "GLASS" | "GRASS"
            | "HONEY_BLOCK" | "LANTERN" | "METAL" | "MUD_BRICKS" | "NETHER_BRICKS" | "NETHER_WOOD"
            | "POPLAR_LEAVES" | "ROOTED_DIRT" | "SAND" | "SCAFFOLDING" | "STONE" | "WET_GRASS"
            | "WOOD" | "WOOL",
            "Lnet/minecraft/world/level/block/SoundType;",
        ) => Some(uncarried::OPAQUE_SOUND_TYPE),
        (
            "pushReaction",
            "(Lnet/minecraft/world/level/material/PushReaction;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
            "net/minecraft/world/level/material/PushReaction",
            "POPPED",
            "Lnet/minecraft/world/level/material/PushReaction;",
        ) => Some(uncarried::OPAQUE_PUSH_REACTION),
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
