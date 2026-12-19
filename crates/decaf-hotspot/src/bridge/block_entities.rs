//! The original ExtendedBlockEntityType invokespecial enters the parent
//! constructor through the release shim. Retain its count. Only recover the
//! three independently verified fields for the pinned, mutable-set product.
use super::{Fail, JNIEnv, JObject, JValue, Route, State, Value};

const OWNER: &str = "net/minecraft/world/level/block/entity/BlockEntityType";
const SUPPLIER: &str =
    "Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;";
const HOLDER: &str = "Lnet/minecraft/core/Holder$Reference;";

pub(super) fn constructor(route: &Route) -> bool {
    route.is_constructor
        && route.member.owner == OWNER
        && route.member.descriptor
            == "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V"
}

impl State {
    pub(super) fn block_entity_fields(
        &mut self,
        env: &mut JNIEnv,
        product: &Value,
        receiver: &JObject,
        factory: &JObject,
        blocks: &JObject,
    ) -> Result<(), Fail> {
        if self.registry_initialization != Some(true)
            || !self.supports_transfer_api()
            || factory.is_null()
            || blocks.is_null()
            || !self.is_instance_of(env, factory, &SUPPLIER[1..SUPPLIER.len() - 1])?
            || !env
                .call_static_method(
                    "decaf/rt/fabric/BlockEntityBuilders",
                    "constructorProduct",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                    &[JValue::Object(receiver), JValue::Object(blocks)],
                )?
                .z()?
        {
            return Ok(());
        }
        let Some(id) = self
            .handles
            .id(product)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(());
        };
        let window = self
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .registry_window();
        let Some(reference) = self.backend.host().begin_block_entity(product, window) else {
            return Ok(());
        };
        // 26.3 BlockEntityType.<init> bci 4..27. MappedRegistry owns the
        // pending pair by identity even before a registry key exists.
        self.pin_for_session(env, id, receiver)?;
        let holder = self.encode_value(env, reference, HOLDER)?;
        env.set_field(
            receiver,
            "builtInRegistryHolder",
            HOLDER,
            JValue::Object(&holder),
        )?;
        env.set_field(receiver, "factory", SUPPLIER, JValue::Object(factory))?;
        env.set_field(
            receiver,
            "validBlocks",
            "Ljava/util/Set;",
            JValue::Object(blocks),
        )?;
        Ok(())
    }
}
