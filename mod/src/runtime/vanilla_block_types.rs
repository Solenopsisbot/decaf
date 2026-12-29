//! Every type above 26.3's vanilla blocks, so that a type test on one can be answered.
//!
//! `vanilla_block_types_26_3.tsv` has one line for each class and interface that some vanilla
//! block is an instance of, `java.lang.Object` left out: its name, its superclass, and the
//! interfaces its class file names. `tools/VanillaBlockTypesExporter.java` wrote it from the 26.3
//! server's class files, for the classes in `vanilla_block_order_26_3.tsv`. Only names are kept.
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

struct Row {
    superclass: &'static str,
    interfaces: Vec<&'static str>,
}

static TYPES: LazyLock<HashMap<&'static str, Row>> = LazyLock::new(|| {
    crate::runtime::vendored_vanilla_block_types_26_3_tsv::VENDORED_DATA
        .lines()
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let name = columns.next()?;
            let superclass = columns.next()?;
            let interfaces = columns.next().unwrap_or_default();
            let interfaces = interfaces.split(',').filter(|name| !name.is_empty());
            Some((
                name,
                Row {
                    superclass,
                    interfaces: interfaces.collect(),
                },
            ))
        })
        .collect()
});

/// Whether some vanilla block is an instance of `name`.
pub(crate) fn known(name: &str) -> bool {
    TYPES.contains_key(name)
}

/// The block class `class` with every class and interface above it but `Object`. `None` for a
/// class that no vanilla block is an instance of.
pub(crate) fn above(class: &str) -> Option<HashSet<&'static str>> {
    let mut found = HashSet::new();
    let mut waiting = vec![*TYPES.get_key_value(class)?.0];
    while let Some(name) = waiting.pop() {
        if name == "java/lang/Object" || !found.insert(name) {
            continue;
        }
        // The exporter follows every name but the JDK's.
        let row = TYPES.get(name)?;
        waiting.push(row.superclass);
        waiting.extend(&row.interfaces);
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = "net/minecraft/world/level/block/";

    #[test]
    fn every_vanilla_blocks_types_are_known() {
        assert_eq!(TYPES.len(), 321);
        for id in crate::runtime::vanilla_block_order::ids() {
            let class = crate::runtime::vanilla_block_order::class(id).unwrap();
            let types = above(class).unwrap();
            for name in [
                class,
                "net/minecraft/world/level/block/Block",
                "net/minecraft/world/level/block/state/BlockBehaviour",
                "net/minecraft/world/level/ItemLike",
                "net/minecraft/world/flag/FeatureElement",
            ] {
                assert!(types.contains(name), "{id} {name}");
            }
            // The other table, made from the same jar, has the same superclasses.
            let mut current = class;
            while let Some(above) = crate::runtime::vanilla_block_use_methods::superclass(current) {
                assert_eq!(TYPES[current].superclass, above, "{current}");
                current = above;
            }
        }
    }

    #[test]
    fn a_blocks_types_are_its_own() {
        let fence = above(&format!("{PACKAGE}FenceBlock")).unwrap();
        for (name, is) in [
            ("FenceBlock", true),
            ("CrossCollisionBlock", true),
            // An interface of the superclass.
            ("SimpleWaterloggedBlock", true),
            // And one above that.
            ("BucketPickup", true),
            ("LiquidBlockContainer", true),
            ("WallBlock", false),
            ("EntityBlock", false),
        ] {
            let name = format!("{PACKAGE}{name}");
            assert!(known(&name), "{name}");
            assert_eq!(fence.contains(&*name), is, "{name}");
        }
        assert!(above("net/minecraft/world/item/Item").is_none());
        assert!(!known("net/minecraft/world/item/Item"));
        let fences = crate::runtime::vanilla_block_order::ids().filter(|id| {
            crate::runtime::vanilla_block_order::class(id) == Some(&*format!("{PACKAGE}FenceBlock"))
        });
        assert_eq!(fences.count(), 14);
    }
}
