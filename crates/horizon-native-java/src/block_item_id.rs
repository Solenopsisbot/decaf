//! Vanilla 26.3's `net.minecraft.references.BlockItemId`.
//!
//! The record pairs a block key and an item key; `create` builds both with
//! `ResourceKey.create(Registries.BLOCK/ITEM, id)` and mods register a block
//! under `blockItemId.block()` (Farmer's Delight's `ModBlockItemIds`). The
//! host keeps the structural id pair for encoding and the actual interned
//! keys for as long as the record lives.

use super::*;

const OWNER: &str = "net/minecraft/references/BlockItemId";
const RESOURCE_KEY_CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";

impl StdHost {
    /// `BlockItemId.create(...)`; `None` for every other static call.
    pub(super) fn block_item_id_static(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != OWNER || r.name != "create" {
            return None;
        }
        // `Identifier.withDefaultNamespace(name)`, which validates the path
        // (`BlockItemId.create("a:b", ..)` throws, as on 26.3).
        let default_namespace = |host: &mut Self, value: &Value| {
            let with_default = MethodRef {
                owner: "net/minecraft/resources/Identifier".into(),
                name: "withDefaultNamespace".into(),
                descriptor: "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;".into(),
            };
            host.invoke(&with_default, std::slice::from_ref(value))
        };
        Some(match (r.descriptor.as_str(), args) {
            (
                "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/references/BlockItemId;",
                [block, item],
            ) => Ok(self.create_block_item_id(block, item)),
            (
                "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/references/BlockItemId;",
                [block, item],
            ) => default_namespace(self, block).and_then(|block| {
                let item = default_namespace(self, item)?;
                Ok(self.create_block_item_id(&block, &item))
            }),
            ("(Ljava/lang/String;)Lnet/minecraft/references/BlockItemId;", [name]) => {
                default_namespace(self, name).map(|id| self.create_block_item_id(&id, &id))
            }
            _ => return None,
        })
    }

    fn create_block_item_id(&mut self, block: &Value, item: &Value) -> Value {
        // Java materializes both keys when encoding the audited record. Its
        // handle table, not the Rust weak map, decides the live generation.
        let mut record = host_ids::block_item_id(block, item);
        if self.resource_keys.mode == host_ref::KeyInterning::Native
            && let (Some(block_id), Some(item_id)) = (
                host_ids::identifier_key(block),
                host_ids::identifier_key(item),
            )
            && let Value::Host(handle) = &mut record
        {
            let block_key = host_ids::resource_key_named("minecraft:block", block_id);
            let item_key = host_ids::resource_key_named("minecraft:item", item_id);
            handle.hold_block_item_keys([
                self.bind_resource_key(block_key, None, block),
                self.bind_resource_key(item_key, None, item),
            ]);
        }
        record
    }

    /// `block()`/`item()` on a modelled id: the key `ResourceKey.create`
    /// builds for that registry and identifier.
    pub(super) fn block_item_id_instance(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != OWNER || r.descriptor != "()Lnet/minecraft/resources/ResourceKey;" {
            return None;
        }
        if let Value::Host(handle) = receiver
            && let Some([block, item]) = handle.block_item_keys()
        {
            return match r.name.as_str() {
                "block" => Some(Ok(block.clone())),
                "item" => Some(Ok(item.clone())),
                _ => None,
            };
        }
        let (block, item) = host_ids::block_item_id_parts(receiver)?;
        let (registry, id) = match r.name.as_str() {
            "block" => ("BLOCK", block),
            "item" => ("ITEM", item),
            _ => return None,
        };
        let registry = MethodRef {
            owner: "net/minecraft/core/registries/Registries".into(),
            name: registry.into(),
            descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
        };
        let create = MethodRef {
            owner: "net/minecraft/resources/ResourceKey".into(),
            name: "create".into(),
            descriptor: RESOURCE_KEY_CREATE.into(),
        };
        Some(
            self.get_static(&registry)
                .and_then(|registry| self.invoke(&create, &[registry, id])),
        )
    }
}
