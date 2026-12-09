//! Stable values observed in Minecraft 26.3 and NeoForge's permission API.

use crate::runtime::{HostKind, HostRef, MethodRef, Value};

pub(crate) const MAP_COLOR: &str = "net/minecraft/world/level/material/MapColor";
pub(crate) const PERMISSION_TYPE: &str =
    "net/neoforged/neoforge/server/permission/nodes/PermissionType";

// `MapColor.<clinit>` in the 26.3 server. Other entries still go to the
// ordinary unknown field policy until their values are modelled.
fn map_color(name: &str) -> Option<(i32, i32)> {
    match name {
        "ICE" => Some((5, 10_526_975)),
        "WATER" => Some((12, 4_210_943)),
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
