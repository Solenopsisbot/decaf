//! The null check of a counted `Consumable.Builder.build()`, for `Placeholders.checked`.
//!
//! `StdHost::built_consumable` holds the proof. This module only finds the value the Java
//! object is linked to; a value rebuilt from the producing call's name carries no proof.
use super::*;

const CONSUMABLE_DESC: &str = "Lnet/minecraft/world/item/component/Consumable;";

/// `Bridge.consumableBuilt(product)`. The build was counted, and this counts nothing.
pub(super) extern "system" fn built<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    product: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| state.consumable_built(env, &product)) {
            Ok(built) => jboolean::from(built),
            // No proof can be read here. The caller refuses the use, naming the build.
            Err(Fail::Reentrant | Fail::WrongThread | Fail::OffThreadBridge | Fail::Inactive) => 0,
            Err(fail) => {
                native_failure(env, fail, |_| format!("{CONSUMABLE_BUILDER}#build"));
                0
            }
        }
    })
}

impl State {
    fn consumable_built(&mut self, env: &mut JNIEnv, product: &JObject) -> Result<bool, Fail> {
        if product.is_null()
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(false);
        }
        let value = self.decode_value(env, product, CONSUMABLE_DESC)?;
        Ok(self.backend.host().built_consumable(&value))
    }
}
