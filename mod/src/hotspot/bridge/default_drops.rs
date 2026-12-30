//! A read of `BlockBehaviour$Properties.drops` through a class tweaker (Core Lib). The shim's field
//! is private, so the rewritten site asks here first (`sandbox/Tweaks.java`). The host knows
//! whether the builder still holds what its constructor stored (horizon-native-java
//! `default_drops.rs`).

use super::*;

const PROPERTIES: &str = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
const DROPS: &str = "Lnet/minecraft/resources/DependantName;";

/// `Bridge.blockDrops(builder)`: null when the read is to be counted.
pub(super) extern "system" fn block_drops<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    builder: JObject<'l>,
) -> jobject {
    native_object(
        &mut env,
        |_| format!("{PROPERTIES}#drops:{DROPS}"),
        |state, env| {
            let drops = if state.pinned_fabric_surface()
                && state.routes.uses_facts(&state.facts)
                && state.is_instance_of(env, &builder, PROPERTIES)?
                && state.backend.answers_for(&[(PROPERTIES, "drops", DROPS)])
            {
                let builder = state.decode_value(env, &builder, &format!("L{PROPERTIES};"))?;
                state.backend.host().block_drops(&builder)
            } else {
                None
            };
            Ok(Produced::Value(
                drops.unwrap_or(Value::Ref(None)),
                DROPS.into(),
            ))
        },
    )
}
