//! What `Item.craftingRemainingItem` holds for each vanilla 26.3 item when `Items.<clinit>` ends.
//!
//! `vanilla_item_remainders_26_3.tsv` has one row per registered item: the id, then the id of the
//! remainder's item, or `null` where the field is proven null. It was derived from the bytecode of
//! the 26.3 client jar (SHA-256 `4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d`)
//! and checked independently on the extracted server. The derivation and both hashes are in
//! `tests/fixtures/vanilla_item_remainders/`.
//!
//! A remainder is `new ItemStackTemplate(item)`: count 1 and an empty component patch.
//!
//! These are initial values of unmodified vanilla classes. The caller checks that the launch runs
//! the pinned game and that no selected Mixin changes the field, its constructor or `Items`.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::runtime::StdHost;

const TABLE: &str = crate::runtime::vendored_vanilla_item_remainders_26_3_tsv::VENDORED_DATA;

type Remainder = Option<&'static str>;

/// One row. `None` for any other shape, so a damaged row reads as unknown and never as null.
fn row(line: &'static str) -> Option<(&'static str, Remainder)> {
    let (id, remainder) = line.split_once('\t')?;
    match remainder {
        "null" => Some((id, None)),
        _ if remainder.starts_with("minecraft:") => Some((id, Some(remainder))),
        _ => None,
    }
}

fn initial_remainder(id: &str) -> Option<Remainder> {
    static ROWS: OnceLock<HashMap<&'static str, Remainder>> = OnceLock::new();
    ROWS.get_or_init(|| TABLE.lines().filter_map(row).collect())
        .get(id)
        .copied()
}

impl StdHost {
    /// The item in the initial `craftingRemainingItem` of the vanilla 26.3 item `id`
    /// (`minecraft:...`). `None` when the table has no row for `id`; `Some(None)` when the field is
    /// proven null.
    pub fn vanilla_item_remainder(&self, id: &str) -> Option<Option<&'static str>> {
        initial_remainder(id)
    }
}

impl StdHost {
    /// The only lowered accessor reads POTION. The caller checks the exact config, class,
    /// getter, setter and accessor bytes, and the absence of access changes on the field.
    /// An access that may have stored the field, or another item in `Items.POTION`, ends it.
    #[doc(hidden)]
    pub fn potion_remainder_known(&self) -> bool {
        let reason = if !self.derived_kept(crate::runtime::derived_answers::Derived::PotionRemainder) {
            "a counted operation may have changed the field"
        } else if !self.vanilla_item_unreplaced("minecraft:potion") {
            "the potion item may have been replaced"
        } else if self.vanilla_item_remainder("minecraft:potion") != Some(None) {
            "the initial value is unverified"
        } else if !self.potion_remainder_kept() {
            "the Mixin selection or writer audit is incomplete"
        } else {
            return true;
        };
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| eprintln!("decaf: potion remainder refused because {reason}"));
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str = crate::runtime::vendored_vanilla_item_ids_java25_txt::VENDORED_DATA;

    #[test]
    fn every_registered_item_has_exactly_one_row() {
        let rows: Vec<_> = TABLE
            .lines()
            .map(|line| row(line).unwrap_or_else(|| panic!("bad row {line:?}")))
            .collect();
        let ids: Vec<&str> = rows.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, REGISTRY.lines().collect::<Vec<_>>());
        assert_eq!(ids.len(), 1658);
        let host = StdHost::default();
        for (id, remainder) in rows {
            assert_eq!(host.vanilla_item_remainder(id), Some(remainder), "{id}");
        }
    }

    /// The `craftRemainder` calls of `Items.<clinit>`: 15588, 15619, 15714, 20223 and 22839.
    #[test]
    fn only_the_five_craft_remainder_calls_give_a_remainder() {
        let present: Vec<_> = TABLE
            .lines()
            .filter_map(row)
            .filter_map(|(id, remainder)| Some((id, remainder?)))
            .collect();
        assert_eq!(
            present,
            [
                ("minecraft:dragon_breath", "minecraft:glass_bottle"),
                ("minecraft:honey_bottle", "minecraft:glass_bottle"),
                ("minecraft:lava_bucket", "minecraft:bucket"),
                ("minecraft:milk_bucket", "minecraft:bucket"),
                ("minecraft:water_bucket", "minecraft:bucket"),
            ]
        );
        let host = StdHost::default();
        for (_, remainder) in present {
            assert_eq!(host.vanilla_item_remainder(remainder), Some(None));
        }
    }

    /// `POTION` calls `usingConvertsTo(GLASS_BOTTLE)`, a component, and never `craftRemainder`.
    #[test]
    fn potion_and_glass_bottle_are_proven_null() {
        let host = StdHost::default();
        for id in ["minecraft:potion", "minecraft:glass_bottle"] {
            assert_eq!(host.vanilla_item_remainder(id), Some(None), "{id}");
        }
    }

    #[test]
    fn anything_without_a_row_is_unknown() {
        let host = StdHost::default();
        for id in [
            "",
            "potion",
            "POTION",
            "minecraft:",
            "minecraft:Potion",
            "minecraft:potion ",
            "minecraft:potion\tnull",
            "minecraft:not_an_item",
            "demo:potion",
        ] {
            assert_eq!(host.vanilla_item_remainder(id), None, "{id:?}");
        }
        for line in [
            "",
            "minecraft:potion",
            "minecraft:potion\t",
            "minecraft:potion\tNULL",
        ] {
            assert_eq!(row(line), None, "{line:?}");
        }
    }
}
