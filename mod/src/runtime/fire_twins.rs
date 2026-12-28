//! The fire odds a mod registered for its block, as the vanilla block its declaration copies.
//!
//! `FireBlock.bootStrap` (26.3) fills a table of vanilla blocks: their odds of catching fire and
//! of burning away. No class and no builder setting says them, and a mod's block is in no such
//! table: `FireBlock.getIgniteOdds` answers 0 for it. Fabric's `FlammableBlockRegistry` is the
//! only way in (`fabric_flammable.rs`).
//!
//! The engine copies its template's odds to the declared block, and a declaration has no key for
//! them. So every template the runtime picks has none ([`UNBURNT`]), and a block whose mod gave
//! it odds copies a vanilla block that has those very odds and is the same in all else the
//! template lends: its class, shapes, light and the flags the game keeps of a state. (Compared by
//! machine over the prepared 26.3 data, state by state.) What the two do differ in, their
//! settings, the declaration must state itself. The twin's item burns as fuel, so a block whose
//! declaration also brings an item keeps its template.
//!
//! Odds no twin has, odds that may be a counted call's placeholder, and a block that is not
//! declared stay counted ([`StdHost::seal_fabric_flammable`]).
use std::collections::BTreeSet;

use crate::runtime::content::{Block, ContentDeclaration, declarations};
use crate::runtime::{RegistryDeclaration, StdHost, Value, jar_object};

/// Every template the runtime names for a block, but the doors and dyed panes ([`unburnt`]).
const UNBURNT: [&str; 11] = [
    "minecraft:stone",
    "minecraft:crafting_table",
    "minecraft:stone_slab",
    "minecraft:stone_stairs",
    "minecraft:stone_brick_wall",
    "minecraft:purpur_pillar",
    "minecraft:moss_carpet",
    "minecraft:glass_pane",
    "minecraft:crimson_fence",
    "minecraft:crimson_fence_gate",
    "minecraft:iron_door",
];

/// Template, `(igniteOdds, burnOdds)`, and the block with those odds that is otherwise the same.
const TWINS: [(&str, (i32, i32), &str); 11] = [
    ("minecraft:stone", (5, 20), "minecraft:oak_planks"),
    ("minecraft:stone", (30, 60), "minecraft:white_wool"),
    ("minecraft:stone", (30, 20), "minecraft:bookshelf"),
    ("minecraft:stone", (5, 5), "minecraft:coal_block"),
    ("minecraft:stone_slab", (5, 20), "minecraft:oak_slab"),
    (
        "minecraft:stone_slab",
        (30, 60),
        "minecraft:white_wool_slab",
    ),
    ("minecraft:stone_stairs", (5, 20), "minecraft:oak_stairs"),
    (
        "minecraft:stone_stairs",
        (30, 60),
        "minecraft:white_wool_stairs",
    ),
    (
        "minecraft:purpur_pillar",
        (5, 5),
        "minecraft:stripped_oak_log",
    ),
    ("minecraft:crimson_fence", (5, 20), "minecraft:oak_fence"),
    (
        "minecraft:crimson_fence_gate",
        (5, 20),
        "minecraft:oak_fence_gate",
    ),
];

/// Whether fire never takes the vanilla block `template`. No door and no pane is in the table.
fn unburnt(template: &str) -> bool {
    UNBURNT.contains(&template)
        || template.ends_with("_door")
        || template.ends_with("_stained_glass_pane")
}

/// The template that gives `block` the odds `odds`: its own when they are none.
fn template(block: &Block, odds: (i32, i32)) -> Option<&str> {
    let own = block.template.as_str();
    if odds == (0, 0) {
        return unburnt(own).then_some(own);
    }
    let given = &block.gameplay;
    let stated = block.hardness.is_some()
        && block.explosion_resistance.is_some()
        && block.friction.is_some()
        && block.requires_tool.is_some()
        && block.occludes.is_some()
        && given.map_color.is_some()
        && given.sounds.is_some()
        && given.push_reaction.is_some()
        && given.light.is_some()
        && given.instrument.is_some()
        && given.ignited_by_lava.is_some()
        && given.replaceable.is_some();
    let &(_, _, twin) = TWINS
        .iter()
        .find(|(template, has, _)| *template == own && *has == odds)?;
    (stated && !block.item).then_some(twin)
}

impl StdHost {
    /// Every typed block and item registration, as [`declarations`] has them, each block with the
    /// fire odds its mod registered where a declaration can give them.
    pub fn content_declarations(&self) -> Vec<ContentDeclaration> {
        let mut all = declarations(self.registrations());
        self.give_fire_odds(&mut all);
        all
    }

    /// How many of the flammable entries mods wrote no declaration delivers.
    pub(crate) fn undelivered_fire_odds(&self) -> usize {
        let entries = self.fabric_flammable_entries().len();
        if entries == 0 {
            return 0;
        }
        entries - self.give_fire_odds(&mut declarations(self.registrations()))
    }

    /// Give the blocks among `all` their odds. The entries that arrive.
    fn give_fire_odds(&self, all: &mut [ContentDeclaration]) -> usize {
        let entries = self.fabric_flammable_entries();
        if entries.is_empty() {
            return 0;
        }
        let mut delivered = 0;
        // The game is given the first declaration of an id.
        let mut seen = BTreeSet::new();
        for declaration in all {
            let ContentDeclaration::Block(block) = declaration else {
                continue;
            };
            if !seen.insert(block.id.clone()) {
                continue;
            }
            let odds = self
                .declared_block_object(&block.id)
                .and_then(|value| entries.iter().find(|(held, _)| held == value))
                .and_then(|(_, odds)| *odds);
            if let Some(twin) = odds.and_then(|odds| template(block, odds)) {
                block.template = twin.to_owned();
                delivered += 1;
            }
        }
        delivered
    }

    /// The object the first typed declaration of the block `id` was made from.
    fn declared_block_object(&self, id: &str) -> Option<&Value> {
        self.registrations()
            .iter()
            .find(|entry| {
                entry.id == id
                    && matches!(entry.declaration, Some(RegistryDeclaration::Block { .. }))
            })
            .map(|entry| &entry.value)
            .filter(|value| jar_object::object_key(value).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::fabric_flammable::NOT_APPLIED;
    use crate::runtime::{HostKind, HostRef, RegistryEntry};

    fn object(serial: usize) -> Value {
        Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("net/minecraft/world/level/block/Block#{serial}"),
        ))
    }

    /// The registration of a block that states every setting, as `inferred_declaration` does.
    fn registered(template: &str) -> RegistryEntry {
        let properties = [
            ("hardness", "2.0"),
            ("explosion_resistance", "3.0"),
            ("friction", "0.6"),
            ("requires_tool", "false"),
            ("occludes", "true"),
            ("map_color", "13"),
            ("sounds", "minecraft:stone"),
            ("push_reaction", "PUSH_PULL"),
            ("light", "0"),
            ("instrument", "HARP"),
            ("ignited_by_lava", "false"),
            ("replaceable", "false"),
        ];
        RegistryEntry {
            registry: "minecraft:block".into(),
            id: "demo:thing".into(),
            value: object(1),
            declaration: Some(RegistryDeclaration::Block {
                template: template.into(),
                properties: properties
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .into(),
                item: false,
            }),
        }
    }

    fn stated(template: &str) -> Block {
        match declarations(&[registered(template)]).remove(0) {
            ContentDeclaration::Block(block) => block,
            other => panic!("{other:?}"),
        }
    }

    /// Only odds a twin has arrive, and only for a block that states what the two differ in.
    #[test]
    fn a_twin_gives_the_odds_it_has_and_no_other() {
        for (own, odds, twin) in TWINS {
            assert_eq!(template(&stated(own), odds), Some(twin));
            assert_eq!(template(&stated(own), (1, 1)), None, "{own}");
        }
        let stone = "minecraft:stone";
        assert_eq!(template(&stated(stone), (0, 0)), Some(stone));
        // The kinds without a twin.
        for own in [
            "minecraft:oak_door",
            "minecraft:glass_pane",
            "minecraft:moss_carpet",
        ] {
            assert_eq!(template(&stated(own), (5, 20)), None, "{own}");
            assert_eq!(template(&stated(own), (0, 0)), Some(own), "{own}");
        }
        // The twin's item is a fuel.
        let mut brings_item = stated(stone);
        brings_item.item = true;
        assert_eq!(template(&brings_item, (5, 20)), None);
        let unstate: [fn(&mut Block); 4] = [
            |block| block.hardness = None,
            |block| block.gameplay.sounds = None,
            |block| block.gameplay.map_color = None,
            |block| block.gameplay.ignited_by_lava = None,
        ];
        for edit in unstate {
            let mut block = stated(stone);
            edit(&mut block);
            assert_eq!(template(&block, (5, 20)), None);
        }
    }

    /// A template that burns would lend its odds to a block no mod gave any.
    #[test]
    fn a_twin_is_never_a_template_of_its_own() {
        for (own, _, twin) in TWINS {
            assert!(unburnt(own), "{own}");
            assert!(!unburnt(twin), "{twin}");
        }
    }

    /// The whole road: the entry of the registered object, the declaration, and the count.
    #[test]
    fn a_registered_blocks_odds_arrive_or_are_counted() {
        for (odds, template, counted) in [
            (Some((5, 20)), "minecraft:oak_planks", 0),
            (Some((0, 0)), "minecraft:stone", 0),
            (Some((7, 7)), "minecraft:stone", 1),
            // A counted call's placeholder.
            (None, "minecraft:stone", 1),
        ] {
            let mut host = StdHost::new();
            host.registrations.push(registered("minecraft:stone"));
            host.hold_flammable(object(1), odds);
            let ContentDeclaration::Block(block) = &host.content_declarations()[0] else {
                panic!("no block")
            };
            assert_eq!(block.template, template, "{odds:?}");
            host.seal_fabric_flammable();
            host.seal_fabric_flammable();
            let calls = host.unknown_host_calls();
            let key = format!("bridge: {NOT_APPLIED}");
            let count = calls.iter().find(|(name, _)| name.as_str() == key);
            assert_eq!(count.map_or(0, |(_, count)| *count), counted, "{odds:?}");
        }
        // An entry for a block that no declaration carries.
        let mut host = StdHost::new();
        host.hold_flammable(object(2), Some((5, 20)));
        assert_eq!(host.undelivered_fire_odds(), 1);
    }
}
