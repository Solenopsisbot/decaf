//! What `BlockBehaviour$Properties.ofFullCopy` and `ofLegacyCopy` copy from a vanilla block of
//! 26.3, for the sources whose `Blocks.<clinit>` dataflow is pinned.
//!
//! A copy reads its source's live `properties` (javap: `ofLegacyCopy` offset 8). For every other
//! source the host does not know them, so the copied facets stay unknown and a block built from
//! them has no declaration (review16 R1), except a mod's own plain block whose builder is proved
//! unchanged (`hotspot_api/blocks/plain_copies.rs`).
//!
//! From the 26.3 server jar (`a362163e...`): `Blocks.<clinit>` 26730..26763 is
//! `register(BlockItemIds.NETHERITE_BLOCK, of().mapColor(COLOR_BLACK).requiresCorrectToolForDrops()
//! .strength(50F, 1200F).sound(NETHERITE_BLOCK))`. A bootstrap of the original jar confirms the
//! nine fields the declaration and the collision reader use, that only the map color and the sound
//! differ from `of()` besides them, and that `ofFullCopy` of each of its 1,286 blocks holds that
//! block's own values.
//!
//! The 14 doors that are plain `DoorBlock`s (`OAK_DOOR` 8136..8183 to `WARPED_DOOR` 26125..26169)
//! are `register(BlockItemIds.X_DOOR, p -> new DoorBlock(BlockSetType.X, p), of()
//! .mapColor(X_PLANKS.defaultMapColor()).instrument(BASS).strength(3F).noOcclusion()
//! .ignitedByLava().pushReaction(POPPED))`: `CRIMSON` and `WARPED` without `ignitedByLava`, `IRON`
//! (10055..10090) as `of().mapColor(METAL).strength(5F).noOcclusion().pushReaction(POPPED)`.
//! `DoorBlock.<init>` (0..9) then writes the set type's sound to that builder. No constructor in
//! the chain writes any other field.
//!
//! The 18 minerals are the base blocks of Stoneworks' families, whose plain blocks are all
//! `new Block(ofFullCopy(base))`. Each is `register(BlockItemIds.X, of().mapColor(..)
//! .instrument(BASEDRUM).requiresCorrectToolForDrops().strength(..))`, some with a `sound(..)`
//! (`STONE` 53..85 to `DEEPSLATE` 30083..30127), and passes no other method. `BASALT` and
//! `DEEPSLATE` are made by `RotatedPillarBlock.<init>`, `NETHERRACK` by `NetherrackBlock.<init>`:
//! `super(properties)`, then at most a default state, so neither writes the builder. Their
//! dataflow facts are a table of their own (`clinit_copy_sources_26_3.tsv`), which answers for a
//! copied builder only and never for the static field.
//!
//! The answer stands only while the launch's selected game Mixins leave that dataflow, both block
//! constructors and the builder methods it ran as vanilla has them
//! ([`StdHost::game_block_properties_exact`]), and until a counted member hands out a block's live
//! builder ([`StdHost::block_properties_exposed`]). A handler on another game class that changes
//! the builder through an accessor is not seen, as for every `game_static_exact` answer.
use crate::runtime::builder_settings::{BuilderSettings, CopiedFrom, uncarried};
use crate::runtime::hotspot_api::blocks::doors;
use crate::runtime::{
    BLOCK_PROPERTIES_CLASS, BLOCK_PROPERTIES_DESC, Host, HostKind, MethodRef, StdHost, Value,
};

/// One pinned source. A field left out (`hasCollision`, `canOcclude`, `isRandomlyTicking`,
/// `speedFactor`, `jumpFactor`) holds what `of()` gives it, as an unset field of any builder does.
#[derive(Debug, PartialEq)]
pub(crate) struct CopySource {
    /// Its `Blocks` field.
    field: &'static str,
    id: &'static str,
    /// The settings a builder records for its fields, as `block_setter_effect` spells them.
    settings: &'static [(&'static str, &'static str)],
    /// Settings that differ from `of()` and that no declaration carries.
    omitted: &'static [&'static str],
    /// The builder methods `Blocks` runs for it, with their parameters.
    built_with: &'static [(&'static str, &'static str)],
    /// Its class and that class's constructor descriptor, when it is not a plain `Block`.
    class: Option<(&'static str, &'static str)>,
}

const NETHERITE: CopySource = CopySource {
    field: "NETHERITE_BLOCK",
    id: "minecraft:netherite_block",
    settings: &[
        ("destroyTime", "50"),
        ("explosionResistance", "1200"),
        ("friction", "0.6"),
        ("requiresCorrectToolForDrops", "true"),
    ],
    omitted: &["mapColor", "sound"],
    built_with: NETHERITE_WITH,
    class: None,
};

const fn door(
    field: &'static str,
    id: &'static str,
    settings: &'static [(&'static str, &'static str)],
    omitted: &'static [&'static str],
) -> CopySource {
    CopySource {
        field,
        id,
        settings,
        omitted,
        built_with: DOOR_WITH,
        class: Some((doors::CLASS, doors::CTOR)),
    }
}

const WOOD: &[(&str, &str)] = &[
    ("destroyTime", "3"),
    ("explosionResistance", "3"),
    ("friction", "0.6"),
    ("noOcclusion", "true"),
];
const IRON: &[(&str, &str)] = &[
    ("destroyTime", "5"),
    ("explosionResistance", "5"),
    ("friction", "0.6"),
    ("noOcclusion", "true"),
];
const BURNS: &[&str] = &[
    "mapColor",
    "sound",
    "pushReaction",
    "instrument",
    "ignitedByLava",
];
const NETHER: &[&str] = &["mapColor", "sound", "pushReaction", "instrument"];
const METAL: &[&str] = &["mapColor", "sound", "pushReaction"];

/// A mineral's settings: its `strength` as `Blocks.<clinit>` has it, and the required tool.
macro_rules! mineral {
    ($hardness:literal, $resistance:literal) => {
        &[
            ("destroyTime", $hardness),
            ("explosionResistance", $resistance),
            ("friction", "0.6"),
            ("requiresCorrectToolForDrops", "true"),
        ]
    };
}

const fn mineral(
    field: &'static str,
    id: &'static str,
    settings: &'static [(&'static str, &'static str)],
    omitted: &'static [&'static str],
    class: Option<(&'static str, &'static str)>,
) -> CopySource {
    CopySource {
        field,
        id,
        settings,
        omitted,
        built_with: MINERAL_WITH,
        class,
    }
}

const SILENT: &[&str] = &["mapColor", "instrument"];
const SOUNDED: &[&str] = &["mapColor", "sound", "instrument"];
const PROPS_CTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
const PILLAR: (&str, &str) = (
    "net/minecraft/world/level/block/RotatedPillarBlock",
    PROPS_CTOR,
);
const NETHERRACK_CLASS: (&str, &str) = (
    "net/minecraft/world/level/block/NetherrackBlock",
    PROPS_CTOR,
);

const SOURCES: &[CopySource] = &[
    NETHERITE,
    door("OAK_DOOR", "minecraft:oak_door", WOOD, BURNS),
    door("SPRUCE_DOOR", "minecraft:spruce_door", WOOD, BURNS),
    door("BIRCH_DOOR", "minecraft:birch_door", WOOD, BURNS),
    door("JUNGLE_DOOR", "minecraft:jungle_door", WOOD, BURNS),
    door("ACACIA_DOOR", "minecraft:acacia_door", WOOD, BURNS),
    door("CHERRY_DOOR", "minecraft:cherry_door", WOOD, BURNS),
    door("DARK_OAK_DOOR", "minecraft:dark_oak_door", WOOD, BURNS),
    door("PALE_OAK_DOOR", "minecraft:pale_oak_door", WOOD, BURNS),
    door("MANGROVE_DOOR", "minecraft:mangrove_door", WOOD, BURNS),
    door("POPLAR_DOOR", "minecraft:poplar_door", WOOD, BURNS),
    door("BAMBOO_DOOR", "minecraft:bamboo_door", WOOD, BURNS),
    door("CRIMSON_DOOR", "minecraft:crimson_door", WOOD, NETHER),
    door("WARPED_DOOR", "minecraft:warped_door", WOOD, NETHER),
    door("IRON_DOOR", "minecraft:iron_door", IRON, METAL),
    mineral(
        "STONE",
        "minecraft:stone",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "GRANITE",
        "minecraft:granite",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "DIORITE",
        "minecraft:diorite",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "ANDESITE",
        "minecraft:andesite",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "SANDSTONE",
        "minecraft:sandstone",
        mineral!("0.8", "0.8"),
        SILENT,
        None,
    ),
    mineral(
        "NETHERRACK",
        "minecraft:netherrack",
        mineral!("0.4", "0.4"),
        SOUNDED,
        Some(NETHERRACK_CLASS),
    ),
    mineral(
        "BASALT",
        "minecraft:basalt",
        mineral!("1.25", "4.2"),
        SOUNDED,
        Some(PILLAR),
    ),
    mineral(
        "NETHER_BRICKS",
        "minecraft:nether_bricks",
        mineral!("2", "6"),
        SOUNDED,
        None,
    ),
    mineral(
        "END_STONE",
        "minecraft:end_stone",
        mineral!("3", "9"),
        SILENT,
        None,
    ),
    mineral(
        "QUARTZ_BLOCK",
        "minecraft:quartz_block",
        mineral!("0.8", "0.8"),
        SILENT,
        None,
    ),
    mineral(
        "PRISMARINE",
        "minecraft:prismarine",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "DARK_PRISMARINE",
        "minecraft:dark_prismarine",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "RED_SANDSTONE",
        "minecraft:red_sandstone",
        mineral!("0.8", "0.8"),
        SILENT,
        None,
    ),
    mineral(
        "PURPUR_BLOCK",
        "minecraft:purpur_block",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "BLACKSTONE",
        "minecraft:blackstone",
        mineral!("1.5", "6"),
        SILENT,
        None,
    ),
    mineral(
        "TUFF",
        "minecraft:tuff",
        mineral!("1.5", "6"),
        SOUNDED,
        None,
    ),
    mineral(
        "CALCITE",
        "minecraft:calcite",
        mineral!("0.75", "0.75"),
        SOUNDED,
        None,
    ),
    mineral(
        "DEEPSLATE",
        "minecraft:deepslate",
        mineral!("3", "6"),
        SOUNDED,
        Some(PILLAR),
    ),
];

/// Every builder method any of the minerals runs.
const MINERAL_WITH: &[(&str, &str)] = &[
    ("of", ""),
    ("mapColor", "Lnet/minecraft/world/level/material/MapColor;"),
    (
        "instrument",
        "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
    ),
    ("requiresCorrectToolForDrops", ""),
    ("strength", "F"),
    ("strength", "FF"),
    ("sound", "Lnet/minecraft/world/level/block/SoundType;"),
    ("setId", "Lnet/minecraft/resources/ResourceKey;"),
];

const DOOR_WITH: &[(&str, &str)] = &[
    ("of", ""),
    ("mapColor", "Lnet/minecraft/world/level/material/MapColor;"),
    (
        "instrument",
        "Lnet/minecraft/world/level/block/state/properties/NoteBlockInstrument;",
    ),
    ("strength", "F"),
    ("noOcclusion", ""),
    ("ignitedByLava", ""),
    (
        "pushReaction",
        "Lnet/minecraft/world/level/material/PushReaction;",
    ),
    ("sound", "Lnet/minecraft/world/level/block/SoundType;"),
    ("setId", "Lnet/minecraft/resources/ResourceKey;"),
];

const NETHERITE_WITH: &[(&str, &str)] = &[
    ("of", ""),
    ("mapColor", "Lnet/minecraft/world/level/material/MapColor;"),
    ("requiresCorrectToolForDrops", ""),
    ("strength", "FF"),
    ("sound", "Lnet/minecraft/world/level/block/SoundType;"),
    ("setId", "Lnet/minecraft/resources/ResourceKey;"),
];

/// The builder fields a [`CopySource`] speaks for (26.3 javap).
const FIELDS: [(&str, &str); 9] = [
    ("destroyTime", "F"),
    ("explosionResistance", "F"),
    ("friction", "F"),
    ("speedFactor", "F"),
    ("jumpFactor", "F"),
    ("hasCollision", "Z"),
    ("canOcclude", "Z"),
    ("isRandomlyTicking", "Z"),
    ("requiresCorrectToolForDrops", "Z"),
];

impl CopySource {
    /// Record the copy on its new builder: the settings the source holds, and the omissions a
    /// declaration made from it is counted for. `copied`: the facets left unknown should the
    /// builder not hold every setting.
    pub(crate) fn write(&self, row: &mut BuilderSettings, copied: u32) {
        let mut whole = true;
        for &(setting, text) in self.settings {
            whole &= row.insert(setting.into(), text.to_owned());
        }
        if !whole {
            row.mark_unknown(copied);
        }
        for setting in self.omitted {
            row.mark_uncarried(uncarried::block_setting(setting));
        }
        row.copied_from = Some(self.copied_from());
    }

    /// What a copy of it is recorded as.
    pub(crate) fn copied_from(&self) -> CopiedFrom {
        CopiedFrom::Vanilla(self.id)
    }

    /// The recorded text of `setting`; `None` when it holds what `of()` gives it.
    pub(crate) fn setting(&self, setting: &str) -> Option<&'static str> {
        self.settings
            .iter()
            .find(|(name, _)| *name == setting)
            .map(|(_, text)| *text)
    }

    /// Its class and that class's constructor descriptor, when it is not a plain `Block`.
    pub(crate) fn block_class(&self) -> Option<(&'static str, &'static str)> {
        self.class
    }
}

impl StdHost {
    /// What a copy of `block` holds: only for the game's own registered block, while nothing in
    /// the launch may have changed its builder.
    pub(crate) fn vanilla_copy_source(&self, block: &Value) -> Option<&'static CopySource> {
        let Value::Host(handle) = block else {
            return None;
        };
        if handle.kind() != HostKind::GameRegistryObject || !handle.canonical() {
            return None;
        }
        let id = handle.key().strip_prefix("game/block/")?;
        let source = SOURCES.iter().find(|source| source.id == id)?;
        (!self.is_neoforge_game_classes()
            && !self.block_properties_exposed
            && self
                .observed_registry_entry("minecraft:block", id)
                .is_none()
            && self.game_block_properties_exact(source.field)
            && source.class.is_none_or(|(class, constructor)| {
                self.block_subclass_keeps_builder(class, constructor)
            })
            && source.built_with.iter().all(|(name, params)| {
                self.game_builder_exact(&MethodRef {
                    owner: BLOCK_PROPERTIES_CLASS.into(),
                    name: (*name).into(),
                    descriptor: format!("({params}){BLOCK_PROPERTIES_DESC}"),
                })
            })
            && self.copied_fields_kept())
        .then_some(source)
    }

    /// Whether no selected game Mixin opens one of [`FIELDS`] for a store of its own.
    pub(crate) fn copied_fields_kept(&self) -> bool {
        FIELDS.iter().all(|(name, descriptor)| {
            self.game_final_field_kept(BLOCK_PROPERTIES_CLASS, name, descriptor)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::GameMixins;
    use crate::runtime::builder_settings::facet;

    const NETHERITE: &str = "game/block/minecraft:netherite_block";

    fn block(key: &str) -> Value {
        crate::runtime::game_object::server_value(key.into())
    }

    fn settings(source: &CopySource, copied: u32) -> BuilderSettings {
        let mut row = BuilderSettings::default();
        source.write(&mut row, copied);
        row
    }

    #[test]
    fn a_captured_source_leaves_no_copied_facet_unknown() {
        let host = StdHost::new();
        let source = host.vanilla_copy_source(&block(NETHERITE)).unwrap();
        for copied in [facet::LEGACY_COPY, facet::FULL_COPY] {
            let row = settings(source, copied);
            assert_eq!(row.unknown_bits(), 0);
            assert_eq!(
                row.iter().collect::<Vec<_>>(),
                [
                    ("destroyTime", &"50".to_owned()),
                    ("explosionResistance", &"1200".to_owned()),
                    ("friction", &"0.6".to_owned()),
                    ("requiresCorrectToolForDrops", &"true".to_owned()),
                ]
            );
            assert_eq!(
                row.uncarried(),
                uncarried::OPAQUE_MAP_COLOR | uncarried::OPAQUE_SOUND_TYPE
            );
        }
    }

    /// Only the registered object is a source: another block, an item or state of that id, text
    /// spelling the key and `null` are not.
    #[test]
    fn nothing_else_is_a_captured_source() {
        let host = StdHost::new();
        for other in [
            block("game/block/minecraft:cobblestone"),
            block("game/block/demo:netherite_block"),
            block("game/item/minecraft:netherite_block"),
            block("game/default-block-state/minecraft:netherite_block"),
            Value::Ref(Some(NETHERITE.into())),
            Value::Ref(None),
        ] {
            assert_eq!(host.vanilla_copy_source(&other), None, "{other:?}");
        }
    }

    #[test]
    fn a_source_needs_a_settled_fabric_selection_and_an_unexposed_builder() {
        let netherite = block(NETHERITE);
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(pending.vanilla_copy_source(&netherite), None);

        let mut neoforge = StdHost::new();
        neoforge.set_neoforge_game_classes_if_unset(true);
        assert_eq!(neoforge.vanilla_copy_source(&netherite), None);

        let member = |owner: &str, name: &str, descriptor: String| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor,
        };
        // A counted builder method answers the chain's own builder: no block's was handed out.
        let mut host = StdHost::new();
        host.unknown_host_call(&member(
            BLOCK_PROPERTIES_CLASS,
            "of",
            format!("(){BLOCK_PROPERTIES_DESC}"),
        ))
        .unwrap();
        assert!(host.vanilla_copy_source(&netherite).is_some());
        for (owner, name, descriptor) in [
            (
                "net/minecraft/world/level/block/Block",
                "properties",
                format!("(){BLOCK_PROPERTIES_DESC}"),
            ),
            (
                "demo/BlockBehaviourAccessor",
                "getProperties",
                format!("(){BLOCK_PROPERTIES_DESC}"),
            ),
            (
                "net/minecraft/world/level/block/Block",
                "properties",
                BLOCK_PROPERTIES_DESC.to_owned(),
            ),
        ] {
            let mut host = StdHost::new();
            host.unknown_host_call(&member(owner, name, descriptor))
                .unwrap();
            assert_eq!(
                host.vanilla_copy_source(&netherite),
                None,
                "{owner}.{name} may have handed out the live builder"
            );
        }
    }
}
