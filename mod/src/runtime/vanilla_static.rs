//! Vanilla static fields whose initializers produce host handles.

use crate::runtime::{MethodRef, Value, host_codec, host_ids};

const COMMON_COMPONENTS: &str = "net/minecraft/network/chat/CommonComponents";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const COMPONENT: &str = "Lnet/minecraft/network/chat/Component;";
const CODEC: &str = "Lcom/mojang/serialization/Codec;";

pub(crate) const COMMON_COMPONENTS_EMPTY_KEY: &str = "CommonComponents.EMPTY:{\"text\":\"\"}";

pub(crate) fn is_static_component(handle: &crate::runtime::host_ref::HostRef) -> bool {
    handle.kind() == crate::runtime::host_ref::HostKind::Component
        && (handle.key() == COMMON_COMPONENTS_EMPTY_KEY
            || handle.key() == crate::runtime::host_component::INVENTORY_DEFAULT_NAME_KEY)
}

/// `Item.BASE_ATTACK_DAMAGE_ID` and `BASE_ATTACK_SPEED_ID`. `Item.<clinit>` in 26.3 (offsets 58
/// to 73) stores one `Identifier.withDefaultNamespace(<literal>)` in each, so every read is the
/// same object, and an identifier a mod makes from the same text is another one.
///
/// The caller checks the launch: a pinned Fabric identifier, on an `Item` whose stores no selected
/// Mixin changes (`clinit_inputs_26_3.tsv`).
pub(crate) fn attack_modifier_id(r: &MethodRef) -> Option<Value> {
    if r.owner != "net/minecraft/world/item/Item"
        || r.descriptor != "Lnet/minecraft/resources/Identifier;"
    {
        return None;
    }
    let id = match r.name.as_str() {
        "BASE_ATTACK_DAMAGE_ID" => "minecraft:base_attack_damage",
        "BASE_ATTACK_SPEED_ID" => "minecraft:base_attack_speed",
        _ => return None,
    };
    Some(host_ids::static_identifier(id))
}

pub(crate) fn static_field(r: &MethodRef) -> Option<Value> {
    match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (COMMON_COMPONENTS, "EMPTY", COMPONENT) => {
            Some(Value::Host(crate::runtime::host_ref::HostRef::new(
                crate::runtime::host_ref::HostKind::Component,
                COMMON_COMPONENTS_EMPTY_KEY,
            )))
        }
        (IDENTIFIER, "CODEC", CODEC) => Some(host_codec::static_codec(
            "com/mojang/serialization/Codec",
            IDENTIFIER,
            "CODEC",
        )),
        _ => None,
    }
}
