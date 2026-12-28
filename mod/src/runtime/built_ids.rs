//! An item or block built with one key and registered under another.
//!
//! `Item$Properties.setId` and `BlockBehaviour$Properties.setId` (26.3) take the key the object
//! is built for. The constructor makes from it what a declaration makes from the id it is
//! registered under: an item's name and `minecraft:item_model`, a block's name and loot table.
//! Nothing in the game makes a mod register the object under the same key. Where it does not, the
//! declaration says what the object is not, and the registration counts it.
use crate::runtime::builder_settings::BuilderSettings;
use crate::runtime::{StdHost, Value, expect_ref, host_ids};

pub(crate) const ITEM: &str = "net/minecraft/core/Registry#register minecraft:item: the item was built with another id's key, which gives its name and model";
pub(crate) const BLOCK: &str = "net/minecraft/core/Registry#register minecraft:block: the block was built with another id's key, which gives its name and loot table";

/// Whether `row` holds a key that is not `id`'s, or one the host cannot read.
fn another(row: &BuilderSettings, id: &str) -> bool {
    row.id()
        .is_some_and(|key| host_ids::resource_key_parts(key).is_none_or(|(_, built)| built != id))
}

impl StdHost {
    /// The key to count the registration of `value` as `id` under, when its builder had another.
    pub(crate) fn built_under_another_id(
        &self,
        registry: &str,
        id: &str,
        value: &Value,
    ) -> Option<&'static str> {
        let marker = expect_ref(value)?;
        let (rows, key) = match registry {
            "minecraft:item" => (&self.item_property_builders, ITEM),
            "minecraft:block" => (&self.block_property_builders, BLOCK),
            _ => return None,
        };
        another(rows.get(marker)?, id).then_some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::ITEM_CLASS;
    use crate::runtime::item_fuel::tests::{builder, item, register};

    /// The name and model come from the key of the builder, whatever the registration's id is.
    #[test]
    fn an_item_registered_under_another_id_than_it_was_built_for_is_counted() {
        for (id, counted) in [("lamp", 0), ("lantern", 1)] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, "lamp", 1);
            let item = item(&mut host, &builder, ITEM_CLASS, 1);
            register(&mut host, id, &item);
            let calls = host.unknown_host_calls();
            let count = calls.iter().find(|(key, _)| key.as_str() == ITEM);
            assert_eq!(
                count.map_or(0, |(_, count)| *count),
                counted,
                "{id}: {calls:?}"
            );
        }
    }
}
