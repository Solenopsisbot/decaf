//! `DyeColor.getMapColor()` and `getTerracottaColor()`: the `MapColor` constants the game's
//! `DyeColor` constants were built with.
//!
//! **`defaultMapColor()` of a vanilla block is counted.** Its answer comes from the block's
//! stored builder, which a Mixin may replace in a constructor (`@ModifyVariable`, `@ModifyArg`,
//! `@Redirect` on `BlockBehaviour.<init>`) or recolour after the fact, and no gate here read every
//! one of those ways. Nothing answers it.
//!
//! What stays: the 16 `DyeColor` rows below. Each is the pair of constants `DyeColor.<clinit>`
//! gives the constructor (javap of 26.3), and the enum's two getters return them. A builder is not
//! involved. A Mixin could change them only by naming `DyeColor` or `MapColor`: the bridge answers
//! only while `game_class_exact(DyeColor)` holds (no selected Mixin on the class), and
//! [`StdHost::map_colors_kept`] holds (none on `MapColor`).

use super::*;

pub(crate) const MAP_COLOR: &str = "net/minecraft/world/level/material/MapColor";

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

impl StdHost {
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

    #[test]
    fn every_dye_names_two_map_color_constants() {
        for (_, map, clay) in DYES {
            assert!(bootstrap_constants::map_color(map).is_some(), "{map}");
            assert!(bootstrap_constants::map_color(clay).is_some(), "{clay}");
        }
    }

    #[test]
    fn a_dye_answers_its_two_constants() {
        let host = StdHost::new();
        let color = |name: &str| Some(Value::Host(HostRef::new(HostKind::MapColor, name)));
        assert_eq!(host.dye_map_color("WHITE", false), color("SNOW"));
        assert_eq!(host.dye_map_color("WHITE", true), color("TERRACOTTA_WHITE"));
        assert_eq!(host.dye_map_color("NOPE", false), None);
    }
}
