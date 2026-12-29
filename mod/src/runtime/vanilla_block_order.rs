//! 26.3's block registry in `byId` order, with the class of each block.
//!
//! `vanilla_block_order_26_3.tsv` holds one block a line: the path of its id and its class below
//! `net/minecraft/world/level/block/`. It was written by running the 26.3 server's own
//! `Bootstrap.bootStrap()` on JDK 25 and walking `BuiltInRegistries.BLOCK`. Only names are kept.
//! `Blocks` is the only class of the game that registers into it, and its initializer runs top to
//! bottom, so the order is the same on every launch. A Mixin on that class may change both
//! ([`StdHost::vanilla_blocks_kept`](crate::runtime::StdHost)).
use std::collections::HashMap;
use std::sync::LazyLock;

const PACKAGE: &str = "net/minecraft/world/level/block/";

/// Each block's id and class, in registration order.
static BLOCKS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    crate::runtime::vendored_vanilla_block_order_26_3_tsv::VENDORED_DATA
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(path, class)| (format!("minecraft:{path}"), format!("{PACKAGE}{class}")))
        .collect()
});

/// Every vanilla block id, in the order `BuiltInRegistries.BLOCK` walks them.
pub(crate) fn ids() -> impl ExactSizeIterator<Item = &'static str> {
    BLOCKS.iter().map(|(id, _)| id.as_str())
}

/// The class of the block 26.3 registers as `id`, also for one that no `Blocks` constant holds.
pub(crate) fn class(id: &str) -> Option<&'static str> {
    static CLASSES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
        BLOCKS
            .iter()
            .map(|(id, class)| (id.as_str(), class.as_str()))
            .collect()
    });
    CLASSES.get(id).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vanilla_block_is_listed_once_with_the_class_its_constant_has() {
        assert_eq!(BLOCKS.len(), 1286);
        let distinct: std::collections::HashSet<_> = ids().collect();
        assert_eq!(distinct.len(), 1286);
        for id in ids() {
            assert!(crate::runtime::vanilla_blocks::is_vanilla_id(id), "{id}");
            let class = class(id).unwrap();
            if let Some(known) = crate::runtime::vanilla_blocks::block_class(id) {
                assert_eq!(known, class, "{id}");
            }
            assert!(
                crate::runtime::vanilla_block_use_methods::extends(
                    class,
                    "net/minecraft/world/level/block/Block"
                ),
                "{class}"
            );
        }
        assert_eq!(
            ids().take(3).collect::<Vec<_>>(),
            ["minecraft:air", "minecraft:stone", "minecraft:granite"]
        );
        assert_eq!(class("minecraft:not_a_block"), None);
    }
}
