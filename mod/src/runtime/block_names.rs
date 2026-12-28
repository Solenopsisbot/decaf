//! What the engine decides about a block from its id, where 26.3 asks its class, its set type or
//! a tag.
//!
//! A declared block has its template's class, shapes and state properties. Its id is its own, and
//! no declaration changes what the engine makes of that. Read in the engine at the commit the mod
//! pins:
//!
//! * **Fence.** `Level.clip` with visual shapes (a creaking looking for a player) takes a fence's
//!   outline, one block high. The engine does so for the ids `minecraft:*_fence` alone, and clips
//!   at the collision shape, one and a half high, for every other. No id a mod can use is right.
//! * **Panes and bars.** A beacon's beam takes the colour of `minecraft:*_stained_glass_pane`
//!   alone, where 26.3 asks for a `BeaconBeamBlock`, and an iron golem stands on a pane by its id.
//!   The face between two bars goes by the tag `bars`, which the template's table answers.
//! * **Slab and stair.** Vanilla registers its own with a view-blocking rule of their outline. The
//!   engine gives that rule to every id ending in `_slab` or `_stairs`. A mod's builder that set no
//!   rule has the default, a full collision shape.
//! * **Door.** A mob opens a door whose id ends in `_door`, and does not jump at one. 26.3 asks the
//!   class, the set type (`doors.rs` leaves the iron one counted) and the tag `minecraft:doors`.
//! * **Gate.** What an entity stands on, and the sound of its step, look through a fence gate:
//!   26.3 asks the class, the engine the tag `minecraft:fence_gates`.
//! * **Any other block** whose id ends as one of these kinds is taken for it ([`KINDS`]).
//!
//! Each is counted once at the registration of a block it is wrong for. The tags a mod's jar puts
//! its blocks in are read from the launch's jars ([`crate::runtime::block_tags`]).
use crate::runtime::block_tags::{DOORS, FENCE_GATES};
use crate::runtime::builder_settings::{BuilderSettings, uncarried};
use crate::runtime::hotspot_api::blocks::{doors, exact_kinds, slabs, stairs};
use crate::runtime::{StdHost, Value, jar_object};

pub(crate) const FENCE: &str = "net/minecraft/core/Registry#register minecraft:block: the game looks over a fence by vanilla's ids, not the block's class";
pub(crate) const PANE: &str = "net/minecraft/core/Registry#register minecraft:block: the game tells glass panes and bars by vanilla's ids and tags, not the block's class";
pub(crate) const VIEW: &str = "net/minecraft/core/Registry#register minecraft:block: the game tells by its id whether a slab or stair blocks the view";
pub(crate) const DOOR: &str = "net/minecraft/core/Registry#register minecraft:block: the game tells a door by its id, not by its class and the tag #minecraft:doors";
pub(crate) const GATE: &str = "net/minecraft/core/Registry#register minecraft:block: the game tells a fence gate by the tag #minecraft:fence_gates, not the block's class";
pub(crate) const KIND: &str = "net/minecraft/core/Registry#register minecraft:block: the game takes the block for another kind by its id";

/// The endings of an id the engine takes for a kind, and the declared classes that are of it.
const KINDS: &[(&str, &[&str])] = &[
    ("_door", &[doors::CLASS]),
    ("fence", &[exact_kinds::FENCE_CLASS]),
    ("_slab", &[slabs::CLASS]),
    ("_stairs", &[stairs::CLASS]),
    ("_bars", &[exact_kinds::BARS_CLASS]),
    (
        "glass_pane",
        &[exact_kinds::BARS_CLASS, exact_kinds::PANE_CLASS],
    ),
    // `TransparentBlock`, `LeavesBlock` and the rest are never declared from their class.
    ("glass", &[]),
    ("leaves", &[]),
    ("copper_grate", &[]),
    ("_trapdoor", &[]),
    ("_button", &[]),
    ("_pressure_plate", &[]),
    ("cauldron", &[]),
    ("shulker_box", &[]),
    ("candle", &[]),
    ("candle_cake", &[]),
    ("campfire", &[]),
    ("copper_bulb", &[]),
    ("copper_golem_statue", &[]),
    ("_lightning_rod", &[]),
    ("anvil", &[]),
    ("_shelf", &[]),
    ("_bed", &[]),
    ("_banner", &[]),
    ("_skull", &[]),
    ("_head", &[]),
    ("mushroom", &[]),
];

impl StdHost {
    /// What the engine gets wrong about `block`, declared as `id`, by looking at that id.
    pub(crate) fn named_kind_omissions(
        &self,
        id: &str,
        block: &Value,
        builder: &BuilderSettings,
    ) -> Vec<&'static str> {
        let class = jar_object::object_class(block).unwrap_or_default();
        let path = id.split_once(':').map_or(id, |(_, path)| path);
        // A rule the builder was given is counted as a setting already.
        let own_view = builder.uncarried() & uncarried::block_setting("isViewBlocking") != 0;
        let mut omissions = Vec::new();
        match class {
            exact_kinds::FENCE_CLASS => omissions.push(FENCE),
            exact_kinds::BARS_CLASS | exact_kinds::PANE_CLASS => omissions.push(PANE),
            slabs::CLASS if path.ends_with("_slab") && !own_view => omissions.push(VIEW),
            stairs::CLASS if path.ends_with("_stairs") && !own_view => omissions.push(VIEW),
            doors::CLASS if !path.ends_with("_door") || !self.mod_tag_lists(DOORS, id) => {
                omissions.push(DOOR);
            }
            exact_kinds::GATE_CLASS if !self.mod_tag_lists(FENCE_GATES, id) => {
                omissions.push(GATE);
            }
            _ => {}
        }
        if KINDS
            .iter()
            .any(|(ending, classes)| path.ends_with(ending) && !classes.contains(&class))
        {
            omissions.push(KIND);
        }
        omissions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{HostKind, HostRef};

    const BLOCK: &str = "net/minecraft/world/level/block/Block";

    fn omissions(host: &StdHost, class: &str, path: &str, setting: &str) -> Vec<&'static str> {
        let mut builder = BuilderSettings::default();
        builder.mark_uncarried(uncarried::block_setting(setting));
        let block = Value::Host(HostRef::new(HostKind::JarObject, format!("{class}#07")));
        host.named_kind_omissions(&format!("demo:{path}"), &block, &builder)
    }

    #[test]
    fn a_block_the_engine_tells_by_its_id_is_counted() {
        let host = StdHost::new();
        for (class, path, setting, expected) in [
            // No id a mod has is a vanilla fence's or pane's.
            (exact_kinds::FENCE_CLASS, "oak_fence", "", FENCE),
            (exact_kinds::PANE_CLASS, "red_stained_glass_pane", "", PANE),
            (exact_kinds::BARS_CLASS, "steel_bars", "", PANE),
            (slabs::CLASS, "mud_slab", "", VIEW),
            (stairs::CLASS, "mud_stairs", "", VIEW),
            (doors::CLASS, "oak_door", "", DOOR),
            (exact_kinds::GATE_CLASS, "oak_fence_gate", "", GATE),
            (BLOCK, "oak_door", "", KIND),
            (BLOCK, "smoky_glass", "", KIND),
            (BLOCK, "dry_leaves", "", KIND),
        ] {
            assert_eq!(omissions(&host, class, path, setting), [expected], "{path}");
        }
        // The other way round: the name of one kind on a block of another.
        assert_eq!(
            omissions(&host, exact_kinds::FENCE_CLASS, "mud_slab", ""),
            [FENCE, KIND]
        );
    }

    #[test]
    fn a_block_the_engine_is_right_about_is_not_counted() {
        let mut host = StdHost::new();
        for path in ["oak_door", "hatch", "oak_fence_gate"] {
            host.list_in_tags(&format!("demo:{path}"));
        }
        for (class, path, setting) in [
            (BLOCK, "ruby_block", ""),
            // An ending of its own, not of the kind.
            (BLOCK, "indoor", ""),
            (BLOCK, "door", ""),
            (doors::CLASS, "oak_door", ""),
            (exact_kinds::GATE_CLASS, "oak_fence_gate", ""),
            // The view rule is a full shape for both, or was set and is counted as a setting.
            (slabs::CLASS, "half_block", ""),
            (slabs::CLASS, "mud_slab", "isViewBlocking"),
            (stairs::CLASS, "mud_stairs", "isViewBlocking"),
        ] {
            assert!(omissions(&host, class, path, setting).is_empty(), "{path}");
        }
        // Listed as a door, and no mob opens it by this id.
        assert_eq!(omissions(&host, doors::CLASS, "hatch", ""), [DOOR]);
        // In the tag of its kind under another id only.
        assert_eq!(omissions(&host, doors::CLASS, "iron_door", ""), [DOOR]);
    }
}
