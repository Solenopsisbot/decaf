//! `BlockBehaviour.defaultMapColor()` of a vanilla block (Wover's wood and material sets, which
//! give a mod's block the color of vanilla's).
//!
//! MC 26.3 (javap): the method applies the `mapColor` function of the block's builder to its
//! default state, and no block class overrides it. `vanilla_map_colors_26_3.tsv` holds the answer
//! of the real, bootstrapped game for the 1,256 of its 1,286 blocks whose function gives one
//! `MapColor` object for every state they have; each row is a `MapColor` constant and its blocks.
//! The other 30 (most logs, the beds, wheat, the barrier and the light block) depend on the
//! default state and stay counted.
//!
//! So the answer stands while the block keeps the builder `Blocks.<clinit>` made for it and
//! nothing gives that builder another color: no selected Mixin ([`StdHost::vanilla_map_color_kept`]),
//! no mod's entry under the block's id, and no counted member that hands out a block's live builder
//! ([`StdHost::block_properties_exposed`]).

use std::collections::HashMap;
use std::sync::LazyLock;

use super::*;

const ROWS: &str = crate::runtime::vendored_vanilla_map_colors_26_3_tsv::VENDORED_DATA;
pub(crate) const MAP_COLOR: &str = "net/minecraft/world/level/material/MapColor";
pub(crate) const DEFAULT_MAP_COLOR: (&str, &str) = (
    "defaultMapColor",
    "()Lnet/minecraft/world/level/material/MapColor;",
);

/// Each `DyeColor` constant with the `MapColor` constants its constructor is given for `mapColor`
/// and `terracottaColor` (javap of 26.3's `DyeColor.<clinit>`).
const DYES: [(&str, &str, &str); 16] = [
    ("WHITE", "SNOW", "TERRACOTTA_WHITE"),
    ("ORANGE", "COLOR_ORANGE", "TERRACOTTA_ORANGE"),
    ("MAGENTA", "COLOR_MAGENTA", "TERRACOTTA_MAGENTA"),
    ("LIGHT_BLUE", "COLOR_LIGHT_BLUE", "TERRACOTTA_LIGHT_BLUE"),
    ("YELLOW", "COLOR_YELLOW", "TERRACOTTA_YELLOW"),
    ("LIME", "COLOR_LIGHT_GREEN", "TERRACOTTA_LIGHT_GREEN"),
    ("PINK", "COLOR_PINK", "TERRACOTTA_PINK"),
    ("GRAY", "COLOR_GRAY", "TERRACOTTA_GRAY"),
    ("LIGHT_GRAY", "COLOR_LIGHT_GRAY", "TERRACOTTA_LIGHT_GRAY"),
    ("CYAN", "COLOR_CYAN", "TERRACOTTA_CYAN"),
    ("PURPLE", "COLOR_PURPLE", "TERRACOTTA_PURPLE"),
    ("BLUE", "COLOR_BLUE", "TERRACOTTA_BLUE"),
    ("BROWN", "COLOR_BROWN", "TERRACOTTA_BROWN"),
    ("GREEN", "COLOR_GREEN", "TERRACOTTA_GREEN"),
    ("RED", "COLOR_RED", "TERRACOTTA_RED"),
    ("BLACK", "COLOR_BLACK", "TERRACOTTA_BLACK"),
];

/// The `MapColor` constant every state of the vanilla block `id` has.
fn color(id: &str) -> Option<&'static str> {
    static COLORS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
        ROWS.lines()
            .filter_map(|row| row.split_once('\t'))
            .flat_map(|(color, blocks)| blocks.split(',').map(move |block| (block, color)))
            .collect()
    });
    COLORS.get(id.strip_prefix("minecraft:")?).copied()
}

impl StdHost {
    /// The color of the vanilla block `receiver`. `None` when it may have changed and for every
    /// other receiver.
    pub(crate) fn vanilla_map_color(&self, r: &MethodRef, receiver: &Value) -> Option<Value> {
        if (r.name.as_str(), r.descriptor.as_str()) != DEFAULT_MAP_COLOR
            || self.is_neoforge_game_classes()
            || self.block_properties_exposed
            || !self.derived_kept(derived_answers::Derived::Builders)
        {
            return None;
        }
        let id = game_object::handle_key(receiver)?.strip_prefix("game/block/")?;
        let color = color(id)?;
        (self
            .observed_registry_entry("minecraft:block", id)
            .is_none()
            && self.vanilla_map_color_kept(id))
        .then(|| Value::Host(HostRef::new(HostKind::MapColor, color.to_owned())))
    }

    /// `getMapColor()` or `getTerracottaColor()` of the `DyeColor` constant `dye`, while no Mixin
    /// is on `MapColor`. Whether `DyeColor` itself is vanilla's is the caller's question.
    pub fn dye_map_color(&self, dye: &str, terracotta: bool) -> Option<Value> {
        let (_, map, clay) = DYES.iter().find(|(name, _, _)| *name == dye)?;
        let color = if terracotta { clay } else { map };
        (!self.is_neoforge_game_classes() && self.map_colors_kept())
            .then(|| Value::Host(HostRef::new(HostKind::MapColor, (*color).to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(host: &StdHost, block: &str) -> Option<Value> {
        let method = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: DEFAULT_MAP_COLOR.0.into(),
            descriptor: DEFAULT_MAP_COLOR.1.into(),
        };
        let block = game_object::server_value(format!("game/block/{block}"));
        host.vanilla_map_color(&method, &block)
    }

    #[test]
    fn every_row_names_a_color_and_a_vanilla_block_once() {
        let mut blocks = BTreeSet::new();
        for row in ROWS.lines() {
            let (color, ids) = row.split_once('\t').unwrap();
            assert!(bootstrap_constants::map_color(color).is_some(), "{color}");
            for id in ids.split(',') {
                assert!(
                    vanilla_blocks::is_vanilla_id(&format!("minecraft:{id}")),
                    "{id}"
                );
                assert!(blocks.insert(id), "{id}");
            }
        }
        assert_eq!(blocks.len(), 1256);
        for (_, map, clay) in DYES {
            assert!(bootstrap_constants::map_color(map).is_some(), "{map}");
            assert!(bootstrap_constants::map_color(clay).is_some(), "{clay}");
        }
    }

    #[test]
    fn a_block_answers_the_constant_until_a_builder_is_handed_out() {
        let constant = |name: &str| {
            Some(Value::Host(HostRef::new(
                HostKind::MapColor,
                name.to_owned(),
            )))
        };
        let mut host = StdHost::new();
        assert_eq!(answer(&host, "minecraft:stone"), constant("STONE"));
        assert_eq!(answer(&host, "minecraft:oak_planks"), constant("WOOD"));
        assert_eq!(answer(&host, "minecraft:white_wool"), constant("SNOW"));
        // By the state: the end of a log, the head of a bed, ripe wheat.
        for block in ["oak_log", "red_bed", "wheat", "light"] {
            assert_eq!(
                answer(&host, &format!("minecraft:{block}")),
                None,
                "{block}"
            );
        }
        assert_eq!(answer(&host, "demo:stone"), None);
        host.block_properties_exposed = true;
        assert_eq!(answer(&host, "minecraft:stone"), None);
    }
}
