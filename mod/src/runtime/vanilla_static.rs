//! Vanilla static fields whose initializers produce host handles.

use crate::runtime::{MethodRef, Value, host_codec};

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
