//! The block constants of 26.3's `net.minecraft.world.level.block.Blocks`, and
//! the id each registers (#239's review B2).
//!
//! Generated from the 26.3 server jar's bytecode (`javap -c` of `Blocks.<clinit>`:
//! each `putstatic Blocks.<FIELD>` follows a `getstatic` of the
//! `references.BlockIds`/`BlockItemIds` constant whose `<clinit>` holds the id).
//! Only names are kept, no code. Of the 878 constants, every id is its field's
//! name in lower case except the two in [`field_id`]. A field this list lacks
//! (`Blocks.CHAIN`, removed before 26.3) is no 26.3 block: Java fails to link it
//! (`NoSuchFieldError`), so the host answers no block for it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

/// The block id `Blocks.<field>` registers (`minecraft:stone`), `None` for a
/// field 26.3's `Blocks` does not have.
pub(crate) fn field_id(field: &str) -> Option<String> {
    FIELDS.binary_search(&field).ok()?;
    let path = match field {
        "POTTED_AZALEA" => "potted_azalea_bush".to_owned(),
        "POTTED_FLOWERING_AZALEA" => "potted_flowering_azalea_bush".to_owned(),
        _ => field.to_ascii_lowercase(),
    };
    Some(format!("minecraft:{path}"))
}

/// Whether `id` is one of 26.3's 1,286 block registry entries: the 878 the `Blocks` fields
/// hold, plus the 408 [`COLLECTION_IDS`] no field holds.
pub(crate) fn is_vanilla_id(id: &str) -> bool {
    static IDS: LazyLock<HashSet<String>> = LazyLock::new(|| {
        FIELDS
            .iter()
            .filter_map(|field| field_id(field))
            .chain(COLLECTION_IDS.lines().map(str::to_owned))
            .collect()
    });
    IDS.contains(id)
}

/// The exact class of the block 26.3 registers as `id`, for the blocks of [`EXACT_CLASSES`].
/// `None` is unknown, never "a plain `Block`".
pub(crate) fn exact_class(id: &str) -> Option<&'static str> {
    static CLASSES: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
        EXACT_CLASSES
            .iter()
            .flat_map(|(class, fields)| {
                fields
                    .iter()
                    .filter_map(|field| Some((field_id(field)?, *class)))
            })
            .collect()
    });
    CLASSES.get(id).copied()
}

/// The class of the block 26.3 registers as `id`, for every block a `Blocks` constant holds:
/// [`exact_class`], else [`OTHER_CLASSES`]. `None` for a [`COLLECTION_IDS`] block, whose class was
/// not read. Vanilla's own answer: a game Mixin on `Blocks` may change it
/// (`StdHost::game_block_class_exact`).
pub(crate) fn block_class(id: &str) -> Option<&'static str> {
    static CLASSES: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
        OTHER_CLASSES
            .iter()
            .flat_map(|(class, fields)| {
                fields
                    .iter()
                    .filter_map(|field| Some((field_id(field)?, *class)))
            })
            .collect()
    });
    exact_class(id).or_else(|| CLASSES.get(id).copied())
}

/// The `Blocks` constant holding the block `id`: [`field_id`] backwards.
pub(crate) fn id_field(id: &str) -> Option<&'static str> {
    static NAMES: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
        FIELDS
            .iter()
            .filter_map(|field| Some((field_id(field)?, *field)))
            .collect()
    });
    NAMES.get(id).copied()
}

/// Whether `Blocks` has the constant `field`.
pub(crate) fn is_field(field: &str) -> bool {
    FIELDS.binary_search(&field).is_ok()
}

/// Whether `values` names one state of the vanilla block `id` whole: every property the block
/// has, each with a value of its domain, and no other. Where the block's properties are not
/// proved, only a state listing none is taken, as `BlockStateParser.serialize` writes the sole
/// state of a block without properties.
pub(crate) fn is_whole_state(id: &str, values: &BTreeMap<String, String>) -> bool {
    let known = exact_class(id).and_then(crate::runtime::vanilla_block_state_definers::whole_definition);
    let Some(fields) = known else {
        return values.is_empty() && is_vanilla_id(id);
    };
    fields.len() == values.len()
        && fields.iter().all(|field| {
            crate::runtime::vanilla_block_state_properties::domain(field).is_some_and(
                |(name, mut domain)| {
                    values
                        .get(name)
                        .is_some_and(|value| domain.any(|known| known == value))
                },
            )
        })
}

/// The 408 registered 26.3 blocks no `public static final Block` of `Blocks` holds, sorted:
/// the 288 components of the 18 `ColorCollection` statics (`Blocks.WOOL`, `BED`, ...) and the
/// 120 weathering-copper family blocks (bars, chains, lanterns, doors, ...). From the w1220-p1b
/// offline capture (JDK 25.0.5 after `Bootstrap.bootStrap`, under `unshare -rn`), which walked
/// `BuiltInRegistries.BLOCK` and checked for each entry that `getValue(getKey(b)) == b`; every
/// entry is a field block, a ColorCollection component or one of these 120. Like the 752 field
/// blocks sharing an id with an item, every one of these with an item of the same id shares the
/// block key's `Identifier` object with the item key (`vanilla_location`'s rule; only
/// `minecraft:wheat` differs, and it is a field block).
const COLLECTION_IDS: &str = crate::runtime::vendored_block_collection_ids_26_3_txt::VENDORED_DATA;

/// Every `public static final Block` of 26.3's `Blocks`, sorted (bytewise) for
/// the binary search.
#[rustfmt::skip]
const FIELDS: &[&str] = &[
    "ACACIA_BUTTON", "ACACIA_DOOR", "ACACIA_FENCE", "ACACIA_FENCE_GATE", "ACACIA_HANGING_SIGN",
    "ACACIA_LEAVES", "ACACIA_LOG", "ACACIA_PLANKS", "ACACIA_PRESSURE_PLATE", "ACACIA_SAPLING",
    "ACACIA_SHELF", "ACACIA_SIGN", "ACACIA_SLAB", "ACACIA_STAIRS", "ACACIA_TRAPDOOR",
    "ACACIA_WALL_HANGING_SIGN", "ACACIA_WALL_SIGN", "ACACIA_WOOD", "ACTIVATOR_RAIL", "AIR",
    "ALLIUM", "AMETHYST_BLOCK", "AMETHYST_CLUSTER", "ANCIENT_DEBRIS", "ANDESITE", "ANDESITE_SLAB",
    "ANDESITE_STAIRS", "ANDESITE_WALL", "ANVIL", "ATTACHED_MELON_STEM", "ATTACHED_PUMPKIN_STEM",
    "AZALEA", "AZALEA_LEAVES", "AZURE_BLUET", "BAMBOO", "BAMBOO_BLOCK", "BAMBOO_BUTTON",
    "BAMBOO_DOOR", "BAMBOO_FENCE", "BAMBOO_FENCE_GATE", "BAMBOO_HANGING_SIGN", "BAMBOO_MOSAIC",
    "BAMBOO_MOSAIC_SLAB", "BAMBOO_MOSAIC_STAIRS", "BAMBOO_PLANKS", "BAMBOO_PRESSURE_PLATE",
    "BAMBOO_SAPLING", "BAMBOO_SHELF", "BAMBOO_SIGN", "BAMBOO_SLAB", "BAMBOO_STAIRS",
    "BAMBOO_TRAPDOOR", "BAMBOO_WALL_HANGING_SIGN", "BAMBOO_WALL_SIGN", "BARREL", "BARRIER",
    "BASALT", "BEACON", "BEDROCK", "BEEHIVE", "BEETROOTS", "BEE_NEST", "BELL", "BIG_DRIPLEAF",
    "BIG_DRIPLEAF_STEM", "BIRCH_BUTTON", "BIRCH_DOOR", "BIRCH_FENCE", "BIRCH_FENCE_GATE",
    "BIRCH_HANGING_SIGN", "BIRCH_LEAVES", "BIRCH_LOG", "BIRCH_PLANKS", "BIRCH_PRESSURE_PLATE",
    "BIRCH_SAPLING", "BIRCH_SHELF", "BIRCH_SIGN", "BIRCH_SLAB", "BIRCH_STAIRS", "BIRCH_TRAPDOOR",
    "BIRCH_WALL_HANGING_SIGN", "BIRCH_WALL_SIGN", "BIRCH_WOOD", "BLACKSTONE", "BLACKSTONE_SLAB",
    "BLACKSTONE_STAIRS", "BLACKSTONE_WALL", "BLAST_FURNACE", "BLUE_ICE", "BLUE_ORCHID",
    "BONE_BLOCK", "BOOKSHELF", "BRAIN_CORAL", "BRAIN_CORAL_BLOCK", "BRAIN_CORAL_FAN",
    "BRAIN_CORAL_WALL_FAN", "BREWING_STAND", "BRICKS", "BRICK_SLAB", "BRICK_STAIRS", "BRICK_WALL",
    "BROWN_MUSHROOM", "BROWN_MUSHROOM_BLOCK", "BUBBLE_COLUMN", "BUBBLE_CORAL", "BUBBLE_CORAL_BLOCK",
    "BUBBLE_CORAL_FAN", "BUBBLE_CORAL_WALL_FAN", "BUDDING_AMETHYST", "BUSH", "CACTUS",
    "CACTUS_FLOWER", "CAKE", "CALCITE", "CALIBRATED_SCULK_SENSOR", "CAMPFIRE", "CANDLE",
    "CANDLE_CAKE", "CARROTS", "CARTOGRAPHY_TABLE", "CARVED_PUMPKIN", "CAULDRON", "CAVE_AIR",
    "CAVE_VINES", "CAVE_VINES_PLANT", "CHAIN_COMMAND_BLOCK", "CHERRY_BUTTON", "CHERRY_DOOR",
    "CHERRY_FENCE", "CHERRY_FENCE_GATE", "CHERRY_HANGING_SIGN", "CHERRY_LEAVES", "CHERRY_LOG",
    "CHERRY_PLANKS", "CHERRY_PRESSURE_PLATE", "CHERRY_SAPLING", "CHERRY_SHELF", "CHERRY_SIGN",
    "CHERRY_SLAB", "CHERRY_STAIRS", "CHERRY_TRAPDOOR", "CHERRY_WALL_HANGING_SIGN",
    "CHERRY_WALL_SIGN", "CHERRY_WOOD", "CHEST", "CHIPPED_ANVIL", "CHISELED_BOOKSHELF",
    "CHISELED_CINNABAR", "CHISELED_DEEPSLATE", "CHISELED_NETHER_BRICKS",
    "CHISELED_POLISHED_BLACKSTONE", "CHISELED_QUARTZ_BLOCK", "CHISELED_RED_SANDSTONE",
    "CHISELED_RESIN_BRICKS", "CHISELED_SANDSTONE", "CHISELED_STONE_BRICKS", "CHISELED_SULFUR",
    "CHISELED_TUFF", "CHISELED_TUFF_BRICKS", "CHORUS_FLOWER", "CHORUS_PLANT", "CINNABAR",
    "CINNABAR_BRICKS", "CINNABAR_BRICK_SLAB", "CINNABAR_BRICK_STAIRS", "CINNABAR_BRICK_WALL",
    "CINNABAR_SLAB", "CINNABAR_STAIRS", "CINNABAR_WALL", "CLAY", "CLOSED_EYEBLOSSOM", "COAL_BLOCK",
    "COAL_ORE", "COARSE_DIRT", "COBBLED_DEEPSLATE", "COBBLED_DEEPSLATE_SLAB",
    "COBBLED_DEEPSLATE_STAIRS", "COBBLED_DEEPSLATE_WALL", "COBBLESTONE", "COBBLESTONE_SLAB",
    "COBBLESTONE_STAIRS", "COBBLESTONE_WALL", "COBWEB", "COCOA", "COMMAND_BLOCK", "COMPARATOR",
    "COMPOSTER", "CONDUIT", "COPPER_ORE", "COPPER_TORCH", "COPPER_WALL_TORCH", "CORNFLOWER",
    "CRACKED_DEEPSLATE_BRICKS", "CRACKED_DEEPSLATE_TILES", "CRACKED_NETHER_BRICKS",
    "CRACKED_POLISHED_BLACKSTONE_BRICKS", "CRACKED_STONE_BRICKS", "CRAFTER", "CRAFTING_TABLE",
    "CREAKING_HEART", "CREEPER_HEAD", "CREEPER_WALL_HEAD", "CRIMSON_BUTTON", "CRIMSON_DOOR",
    "CRIMSON_FENCE", "CRIMSON_FENCE_GATE", "CRIMSON_FUNGUS", "CRIMSON_HANGING_SIGN",
    "CRIMSON_HYPHAE", "CRIMSON_NYLIUM", "CRIMSON_PLANKS", "CRIMSON_PRESSURE_PLATE", "CRIMSON_ROOTS",
    "CRIMSON_SHELF", "CRIMSON_SIGN", "CRIMSON_SLAB", "CRIMSON_STAIRS", "CRIMSON_STEM",
    "CRIMSON_TRAPDOOR", "CRIMSON_WALL_HANGING_SIGN", "CRIMSON_WALL_SIGN", "CRYING_OBSIDIAN",
    "CUT_RED_SANDSTONE", "CUT_RED_SANDSTONE_SLAB", "CUT_SANDSTONE", "CUT_SANDSTONE_SLAB",
    "DAMAGED_ANVIL", "DANDELION", "DARK_OAK_BUTTON", "DARK_OAK_DOOR", "DARK_OAK_FENCE",
    "DARK_OAK_FENCE_GATE", "DARK_OAK_HANGING_SIGN", "DARK_OAK_LEAVES", "DARK_OAK_LOG",
    "DARK_OAK_PLANKS", "DARK_OAK_PRESSURE_PLATE", "DARK_OAK_SAPLING", "DARK_OAK_SHELF",
    "DARK_OAK_SIGN", "DARK_OAK_SLAB", "DARK_OAK_STAIRS", "DARK_OAK_TRAPDOOR",
    "DARK_OAK_WALL_HANGING_SIGN", "DARK_OAK_WALL_SIGN", "DARK_OAK_WOOD", "DARK_PRISMARINE",
    "DARK_PRISMARINE_SLAB", "DARK_PRISMARINE_STAIRS", "DAYLIGHT_DETECTOR", "DEAD_BRAIN_CORAL",
    "DEAD_BRAIN_CORAL_BLOCK", "DEAD_BRAIN_CORAL_FAN", "DEAD_BRAIN_CORAL_WALL_FAN",
    "DEAD_BUBBLE_CORAL", "DEAD_BUBBLE_CORAL_BLOCK", "DEAD_BUBBLE_CORAL_FAN",
    "DEAD_BUBBLE_CORAL_WALL_FAN", "DEAD_BUSH", "DEAD_FIRE_CORAL", "DEAD_FIRE_CORAL_BLOCK",
    "DEAD_FIRE_CORAL_FAN", "DEAD_FIRE_CORAL_WALL_FAN", "DEAD_HORN_CORAL", "DEAD_HORN_CORAL_BLOCK",
    "DEAD_HORN_CORAL_FAN", "DEAD_HORN_CORAL_WALL_FAN", "DEAD_TUBE_CORAL", "DEAD_TUBE_CORAL_BLOCK",
    "DEAD_TUBE_CORAL_FAN", "DEAD_TUBE_CORAL_WALL_FAN", "DECORATED_POT", "DEEPSLATE",
    "DEEPSLATE_BRICKS", "DEEPSLATE_BRICK_SLAB", "DEEPSLATE_BRICK_STAIRS", "DEEPSLATE_BRICK_WALL",
    "DEEPSLATE_COAL_ORE", "DEEPSLATE_COPPER_ORE", "DEEPSLATE_DIAMOND_ORE", "DEEPSLATE_EMERALD_ORE",
    "DEEPSLATE_GOLD_ORE", "DEEPSLATE_IRON_ORE", "DEEPSLATE_LAPIS_ORE", "DEEPSLATE_REDSTONE_ORE",
    "DEEPSLATE_TILES", "DEEPSLATE_TILE_SLAB", "DEEPSLATE_TILE_STAIRS", "DEEPSLATE_TILE_WALL",
    "DETECTOR_RAIL", "DIAMOND_BLOCK", "DIAMOND_ORE", "DIORITE", "DIORITE_SLAB", "DIORITE_STAIRS",
    "DIORITE_WALL", "DIRT", "DIRT_PATH", "DISPENSER", "DRAGON_EGG", "DRAGON_HEAD",
    "DRAGON_WALL_HEAD", "DRIED_GHAST", "DRIED_KELP_BLOCK", "DRIPSTONE_BLOCK", "DROPPER",
    "EMERALD_BLOCK", "EMERALD_ORE", "ENCHANTING_TABLE", "ENDER_CHEST", "END_GATEWAY", "END_PORTAL",
    "END_PORTAL_FRAME", "END_ROD", "END_STONE", "END_STONE_BRICKS", "END_STONE_BRICK_SLAB",
    "END_STONE_BRICK_STAIRS", "END_STONE_BRICK_WALL", "FARMLAND", "FERN", "FIRE", "FIREFLY_BUSH",
    "FIRE_CORAL", "FIRE_CORAL_BLOCK", "FIRE_CORAL_FAN", "FIRE_CORAL_WALL_FAN", "FLETCHING_TABLE",
    "FLOWERING_AZALEA", "FLOWERING_AZALEA_LEAVES", "FLOWER_POT", "FROGSPAWN", "FROSTED_ICE",
    "FURNACE", "GILDED_BLACKSTONE", "GLASS", "GLASS_PANE", "GLOWSTONE", "GLOW_LICHEN",
    "GOLDEN_DANDELION", "GOLD_BLOCK", "GOLD_ORE", "GRANITE", "GRANITE_SLAB", "GRANITE_STAIRS",
    "GRANITE_WALL", "GRASS_BLOCK", "GRAVEL", "GRINDSTONE", "HANGING_ROOTS", "HAY_BLOCK",
    "HEAVY_CORE", "HEAVY_WEIGHTED_PRESSURE_PLATE", "HONEYCOMB_BLOCK", "HONEY_BLOCK", "HOPPER",
    "HORN_CORAL", "HORN_CORAL_BLOCK", "HORN_CORAL_FAN", "HORN_CORAL_WALL_FAN", "ICE",
    "INFESTED_CHISELED_STONE_BRICKS", "INFESTED_COBBLESTONE", "INFESTED_CRACKED_STONE_BRICKS",
    "INFESTED_DEEPSLATE", "INFESTED_MOSSY_STONE_BRICKS", "INFESTED_STONE", "INFESTED_STONE_BRICKS",
    "IRON_BARS", "IRON_BLOCK", "IRON_CHAIN", "IRON_DOOR", "IRON_ORE", "IRON_TRAPDOOR",
    "JACK_O_LANTERN", "JIGSAW", "JUKEBOX", "JUNGLE_BUTTON", "JUNGLE_DOOR", "JUNGLE_FENCE",
    "JUNGLE_FENCE_GATE", "JUNGLE_HANGING_SIGN", "JUNGLE_LEAVES", "JUNGLE_LOG", "JUNGLE_PLANKS",
    "JUNGLE_PRESSURE_PLATE", "JUNGLE_SAPLING", "JUNGLE_SHELF", "JUNGLE_SIGN", "JUNGLE_SLAB",
    "JUNGLE_STAIRS", "JUNGLE_TRAPDOOR", "JUNGLE_WALL_HANGING_SIGN", "JUNGLE_WALL_SIGN",
    "JUNGLE_WOOD", "KELP", "KELP_PLANT", "LADDER", "LANTERN", "LAPIS_BLOCK", "LAPIS_ORE",
    "LARGE_AMETHYST_BUD", "LARGE_FERN", "LAVA", "LAVA_CAULDRON", "LEAF_LITTER", "LECTERN", "LEVER",
    "LIGHT", "LIGHT_WEIGHTED_PRESSURE_PLATE", "LILAC", "LILY_OF_THE_VALLEY", "LILY_PAD",
    "LODESTONE", "LOOM", "MAGMA_BLOCK", "MANGROVE_BUTTON", "MANGROVE_DOOR", "MANGROVE_FENCE",
    "MANGROVE_FENCE_GATE", "MANGROVE_HANGING_SIGN", "MANGROVE_LEAVES", "MANGROVE_LOG",
    "MANGROVE_PLANKS", "MANGROVE_PRESSURE_PLATE", "MANGROVE_PROPAGULE", "MANGROVE_ROOTS",
    "MANGROVE_SHELF", "MANGROVE_SIGN", "MANGROVE_SLAB", "MANGROVE_STAIRS", "MANGROVE_TRAPDOOR",
    "MANGROVE_WALL_HANGING_SIGN", "MANGROVE_WALL_SIGN", "MANGROVE_WOOD", "MEDIUM_AMETHYST_BUD",
    "MELON", "MELON_STEM", "MOSSY_COBBLESTONE", "MOSSY_COBBLESTONE_SLAB",
    "MOSSY_COBBLESTONE_STAIRS", "MOSSY_COBBLESTONE_WALL", "MOSSY_STONE_BRICKS",
    "MOSSY_STONE_BRICK_SLAB", "MOSSY_STONE_BRICK_STAIRS", "MOSSY_STONE_BRICK_WALL", "MOSS_BLOCK",
    "MOSS_CARPET", "MOVING_PISTON", "MUD", "MUDDY_MANGROVE_ROOTS", "MUD_BRICKS", "MUD_BRICK_SLAB",
    "MUD_BRICK_STAIRS", "MUD_BRICK_WALL", "MUSHROOM_STEM", "MYCELIUM", "NETHERITE_BLOCK",
    "NETHERRACK", "NETHER_BRICKS", "NETHER_BRICK_FENCE", "NETHER_BRICK_SLAB", "NETHER_BRICK_STAIRS",
    "NETHER_BRICK_WALL", "NETHER_GOLD_ORE", "NETHER_PORTAL", "NETHER_QUARTZ_ORE", "NETHER_SPROUTS",
    "NETHER_WART", "NETHER_WART_BLOCK", "NOTE_BLOCK", "OAK_BUTTON", "OAK_DOOR", "OAK_FENCE",
    "OAK_FENCE_GATE", "OAK_HANGING_SIGN", "OAK_LEAVES", "OAK_LOG", "OAK_PLANKS",
    "OAK_PRESSURE_PLATE", "OAK_SAPLING", "OAK_SHELF", "OAK_SIGN", "OAK_SLAB", "OAK_STAIRS",
    "OAK_TRAPDOOR", "OAK_WALL_HANGING_SIGN", "OAK_WALL_SIGN", "OAK_WOOD", "OBSERVER", "OBSIDIAN",
    "OCHRE_FROGLIGHT", "OPEN_EYEBLOSSOM", "ORANGE_POPLAR_LEAVES", "ORANGE_TULIP", "OXEYE_DAISY",
    "PACKED_ICE", "PACKED_MUD", "PALE_HANGING_MOSS", "PALE_MOSS_BLOCK", "PALE_MOSS_CARPET",
    "PALE_OAK_BUTTON", "PALE_OAK_DOOR", "PALE_OAK_FENCE", "PALE_OAK_FENCE_GATE",
    "PALE_OAK_HANGING_SIGN", "PALE_OAK_LEAVES", "PALE_OAK_LOG", "PALE_OAK_PLANKS",
    "PALE_OAK_PRESSURE_PLATE", "PALE_OAK_SAPLING", "PALE_OAK_SHELF", "PALE_OAK_SIGN",
    "PALE_OAK_SLAB", "PALE_OAK_STAIRS", "PALE_OAK_TRAPDOOR", "PALE_OAK_WALL_HANGING_SIGN",
    "PALE_OAK_WALL_SIGN", "PALE_OAK_WOOD", "PEARLESCENT_FROGLIGHT", "PEONY", "PETRIFIED_OAK_SLAB",
    "PIGLIN_HEAD", "PIGLIN_WALL_HEAD", "PINK_PETALS", "PINK_TULIP", "PISTON", "PISTON_HEAD",
    "PITCHER_CROP", "PITCHER_PLANT", "PLAYER_HEAD", "PLAYER_WALL_HEAD", "PODZOL",
    "POINTED_DRIPSTONE", "POLISHED_ANDESITE", "POLISHED_ANDESITE_SLAB", "POLISHED_ANDESITE_STAIRS",
    "POLISHED_BASALT", "POLISHED_BLACKSTONE", "POLISHED_BLACKSTONE_BRICKS",
    "POLISHED_BLACKSTONE_BRICK_SLAB", "POLISHED_BLACKSTONE_BRICK_STAIRS",
    "POLISHED_BLACKSTONE_BRICK_WALL", "POLISHED_BLACKSTONE_BUTTON",
    "POLISHED_BLACKSTONE_PRESSURE_PLATE", "POLISHED_BLACKSTONE_SLAB", "POLISHED_BLACKSTONE_STAIRS",
    "POLISHED_BLACKSTONE_WALL", "POLISHED_CINNABAR", "POLISHED_CINNABAR_SLAB",
    "POLISHED_CINNABAR_STAIRS", "POLISHED_CINNABAR_WALL", "POLISHED_DEEPSLATE",
    "POLISHED_DEEPSLATE_SLAB", "POLISHED_DEEPSLATE_STAIRS", "POLISHED_DEEPSLATE_WALL",
    "POLISHED_DIORITE", "POLISHED_DIORITE_SLAB", "POLISHED_DIORITE_STAIRS", "POLISHED_GRANITE",
    "POLISHED_GRANITE_SLAB", "POLISHED_GRANITE_STAIRS", "POLISHED_SULFUR", "POLISHED_SULFUR_SLAB",
    "POLISHED_SULFUR_STAIRS", "POLISHED_SULFUR_WALL", "POLISHED_TUFF", "POLISHED_TUFF_SLAB",
    "POLISHED_TUFF_STAIRS", "POLISHED_TUFF_WALL", "POPLAR_BUTTON", "POPLAR_DOOR", "POPLAR_FENCE",
    "POPLAR_FENCE_GATE", "POPLAR_HANGING_SIGN", "POPLAR_LOG", "POPLAR_PLANKS",
    "POPLAR_PRESSURE_PLATE", "POPLAR_SAPLING", "POPLAR_SHELF", "POPLAR_SIGN", "POPLAR_SLAB",
    "POPLAR_STAIRS", "POPLAR_TRAPDOOR", "POPLAR_WALL_HANGING_SIGN", "POPLAR_WALL_SIGN",
    "POPLAR_WOOD", "POPPY", "POTATOES", "POTENT_SULFUR", "POTTED_ACACIA_SAPLING", "POTTED_ALLIUM",
    "POTTED_AZALEA", "POTTED_AZURE_BLUET", "POTTED_BAMBOO", "POTTED_BIRCH_SAPLING",
    "POTTED_BLUE_ORCHID", "POTTED_BROWN_MUSHROOM", "POTTED_CACTUS", "POTTED_CHERRY_SAPLING",
    "POTTED_CLOSED_EYEBLOSSOM", "POTTED_CORNFLOWER", "POTTED_CRIMSON_FUNGUS",
    "POTTED_CRIMSON_ROOTS", "POTTED_DANDELION", "POTTED_DARK_OAK_SAPLING", "POTTED_DEAD_BUSH",
    "POTTED_FERN", "POTTED_FLOWERING_AZALEA", "POTTED_GOLDEN_DANDELION", "POTTED_JUNGLE_SAPLING",
    "POTTED_LILY_OF_THE_VALLEY", "POTTED_MANGROVE_PROPAGULE", "POTTED_OAK_SAPLING",
    "POTTED_OPEN_EYEBLOSSOM", "POTTED_ORANGE_TULIP", "POTTED_OXEYE_DAISY",
    "POTTED_PALE_OAK_SAPLING", "POTTED_PINK_TULIP", "POTTED_POPLAR_SAPLING", "POTTED_POPPY",
    "POTTED_RED_MUSHROOM", "POTTED_RED_TULIP", "POTTED_SPRUCE_SAPLING", "POTTED_TORCHFLOWER",
    "POTTED_WARPED_FUNGUS", "POTTED_WARPED_ROOTS", "POTTED_WHITE_TULIP", "POTTED_WITHER_ROSE",
    "POWDER_SNOW", "POWDER_SNOW_CAULDRON", "POWERED_RAIL", "PRISMARINE", "PRISMARINE_BRICKS",
    "PRISMARINE_BRICK_SLAB", "PRISMARINE_BRICK_STAIRS", "PRISMARINE_SLAB", "PRISMARINE_STAIRS",
    "PRISMARINE_WALL", "PUMPKIN", "PUMPKIN_STEM", "PURPUR_BLOCK", "PURPUR_PILLAR", "PURPUR_SLAB",
    "PURPUR_STAIRS", "QUARTZ_BLOCK", "QUARTZ_BRICKS", "QUARTZ_PILLAR", "QUARTZ_SLAB",
    "QUARTZ_STAIRS", "RAIL", "RAW_COPPER_BLOCK", "RAW_GOLD_BLOCK", "RAW_IRON_BLOCK",
    "REDSTONE_BLOCK", "REDSTONE_LAMP", "REDSTONE_ORE", "REDSTONE_TORCH", "REDSTONE_WALL_TORCH",
    "REDSTONE_WIRE", "RED_MUSHROOM", "RED_MUSHROOM_BLOCK", "RED_NETHER_BRICKS",
    "RED_NETHER_BRICK_SLAB", "RED_NETHER_BRICK_STAIRS", "RED_NETHER_BRICK_WALL",
    "RED_POPLAR_LEAVES", "RED_SAND", "RED_SANDSTONE", "RED_SANDSTONE_SLAB", "RED_SANDSTONE_STAIRS",
    "RED_SANDSTONE_WALL", "RED_SHRUB", "RED_TULIP", "REINFORCED_DEEPSLATE", "REPEATER",
    "REPEATING_COMMAND_BLOCK", "RESIN_BLOCK", "RESIN_BRICKS", "RESIN_BRICK_SLAB",
    "RESIN_BRICK_STAIRS", "RESIN_BRICK_WALL", "RESIN_CLUMP", "RESPAWN_ANCHOR", "ROOTED_DIRT",
    "ROSE_BUSH", "SAND", "SANDSTONE", "SANDSTONE_SLAB", "SANDSTONE_STAIRS", "SANDSTONE_WALL",
    "SCAFFOLDING", "SCULK", "SCULK_CATALYST", "SCULK_SENSOR", "SCULK_SHRIEKER", "SCULK_VEIN",
    "SEAGRASS", "SEA_LANTERN", "SEA_PICKLE", "SHELF_MUSHROOM", "SHORT_DRY_GRASS", "SHORT_GRASS",
    "SHROOMLIGHT", "SHULKER_BOX", "SKELETON_SKULL", "SKELETON_WALL_SKULL", "SLIME_BLOCK",
    "SMALL_AMETHYST_BUD", "SMALL_DRIPLEAF", "SMITHING_TABLE", "SMOKER", "SMOOTH_BASALT",
    "SMOOTH_QUARTZ", "SMOOTH_QUARTZ_SLAB", "SMOOTH_QUARTZ_STAIRS", "SMOOTH_RED_SANDSTONE",
    "SMOOTH_RED_SANDSTONE_SLAB", "SMOOTH_RED_SANDSTONE_STAIRS", "SMOOTH_SANDSTONE",
    "SMOOTH_SANDSTONE_SLAB", "SMOOTH_SANDSTONE_STAIRS", "SMOOTH_STONE", "SMOOTH_STONE_SLAB",
    "SNIFFER_EGG", "SNOW", "SNOW_BLOCK", "SOUL_CAMPFIRE", "SOUL_FIRE", "SOUL_LANTERN", "SOUL_SAND",
    "SOUL_SOIL", "SOUL_TORCH", "SOUL_WALL_TORCH", "SPAWNER", "SPONGE", "SPORE_BLOSSOM",
    "SPRUCE_BUTTON", "SPRUCE_DOOR", "SPRUCE_FENCE", "SPRUCE_FENCE_GATE", "SPRUCE_HANGING_SIGN",
    "SPRUCE_LEAVES", "SPRUCE_LOG", "SPRUCE_PLANKS", "SPRUCE_PRESSURE_PLATE", "SPRUCE_SAPLING",
    "SPRUCE_SHELF", "SPRUCE_SIGN", "SPRUCE_SLAB", "SPRUCE_STAIRS", "SPRUCE_TRAPDOOR",
    "SPRUCE_WALL_HANGING_SIGN", "SPRUCE_WALL_SIGN", "SPRUCE_WOOD", "STICKY_PISTON", "STONE",
    "STONECUTTER", "STONE_BRICKS", "STONE_BRICK_SLAB", "STONE_BRICK_STAIRS", "STONE_BRICK_WALL",
    "STONE_BUTTON", "STONE_PRESSURE_PLATE", "STONE_SLAB", "STONE_STAIRS", "STRAW_BED",
    "STRIPPED_ACACIA_LOG", "STRIPPED_ACACIA_WOOD", "STRIPPED_BAMBOO_BLOCK", "STRIPPED_BIRCH_LOG",
    "STRIPPED_BIRCH_WOOD", "STRIPPED_CHERRY_LOG", "STRIPPED_CHERRY_WOOD", "STRIPPED_CRIMSON_HYPHAE",
    "STRIPPED_CRIMSON_STEM", "STRIPPED_DARK_OAK_LOG", "STRIPPED_DARK_OAK_WOOD",
    "STRIPPED_JUNGLE_LOG", "STRIPPED_JUNGLE_WOOD", "STRIPPED_MANGROVE_LOG",
    "STRIPPED_MANGROVE_WOOD", "STRIPPED_OAK_LOG", "STRIPPED_OAK_WOOD", "STRIPPED_PALE_OAK_LOG",
    "STRIPPED_PALE_OAK_WOOD", "STRIPPED_POPLAR_LOG", "STRIPPED_POPLAR_WOOD", "STRIPPED_SPRUCE_LOG",
    "STRIPPED_SPRUCE_WOOD", "STRIPPED_WARPED_HYPHAE", "STRIPPED_WARPED_STEM", "STRUCTURE_BLOCK",
    "STRUCTURE_VOID", "SUGAR_CANE", "SULFUR", "SULFUR_BRICKS", "SULFUR_BRICK_SLAB",
    "SULFUR_BRICK_STAIRS", "SULFUR_BRICK_WALL", "SULFUR_SLAB", "SULFUR_SPIKE", "SULFUR_STAIRS",
    "SULFUR_WALL", "SUNFLOWER", "SUSPICIOUS_GRAVEL", "SUSPICIOUS_SAND", "SWEET_BERRY_BUSH",
    "TALL_DRY_GRASS", "TALL_GRASS", "TALL_SEAGRASS", "TARGET", "TERRACOTTA", "TEST_BLOCK",
    "TEST_INSTANCE_BLOCK", "TINTED_GLASS", "TNT", "TORCH", "TORCHFLOWER", "TORCHFLOWER_CROP",
    "TRAPPED_CHEST", "TRIAL_SPAWNER", "TRIPWIRE", "TRIPWIRE_HOOK", "TUBE_CORAL", "TUBE_CORAL_BLOCK",
    "TUBE_CORAL_FAN", "TUBE_CORAL_WALL_FAN", "TUFF", "TUFF_BRICKS", "TUFF_BRICK_SLAB",
    "TUFF_BRICK_STAIRS", "TUFF_BRICK_WALL", "TUFF_SLAB", "TUFF_STAIRS", "TUFF_WALL", "TURTLE_EGG",
    "TWISTING_VINES", "TWISTING_VINES_PLANT", "VAULT", "VERDANT_FROGLIGHT", "VINE", "VOID_AIR",
    "WALL_TORCH", "WARPED_BUTTON", "WARPED_DOOR", "WARPED_FENCE", "WARPED_FENCE_GATE",
    "WARPED_FUNGUS", "WARPED_HANGING_SIGN", "WARPED_HYPHAE", "WARPED_NYLIUM", "WARPED_PLANKS",
    "WARPED_PRESSURE_PLATE", "WARPED_ROOTS", "WARPED_SHELF", "WARPED_SIGN", "WARPED_SLAB",
    "WARPED_STAIRS", "WARPED_STEM", "WARPED_TRAPDOOR", "WARPED_WALL_HANGING_SIGN",
    "WARPED_WALL_SIGN", "WARPED_WART_BLOCK", "WATER", "WATER_CAULDRON", "WEEPING_VINES",
    "WEEPING_VINES_PLANT", "WET_SPONGE", "WHEAT", "WHITE_TULIP", "WILDFLOWERS", "WITHER_ROSE",
    "WITHER_SKELETON_SKULL", "WITHER_SKELETON_WALL_SKULL", "YELLOW_POPLAR_LEAVES", "ZOMBIE_HEAD",
    "ZOMBIE_WALL_HEAD",
];

/// The `Blocks` constants whose exact class 26.3's `Blocks.<clinit>` shows on its own, for five
/// classes, sorted. From `javap -c -v` of the client jar: the constant is the result of one
/// `register` call whose factory is the constructor reference `<class>::new`, or of the `register`
/// without a factory, which passes `Block::new`. A constant made through a lambda or a helper
/// (`registerStair`, `registerSlab`, ...), and one of any other class, is left out.
#[rustfmt::skip]
const EXACT_CLASSES: &[(&str, &[&str])] = &[
    (
        "net/minecraft/world/level/block/Block",
        &[
            "ACACIA_PLANKS", "ANCIENT_DEBRIS", "ANDESITE", "BAMBOO_MOSAIC", "BAMBOO_PLANKS", "BEDROCK",
            "BIRCH_PLANKS", "BLACKSTONE", "BOOKSHELF", "BRICKS", "CALCITE", "CHERRY_PLANKS",
            "CHISELED_CINNABAR", "CHISELED_DEEPSLATE", "CHISELED_NETHER_BRICKS",
            "CHISELED_POLISHED_BLACKSTONE", "CHISELED_QUARTZ_BLOCK", "CHISELED_RED_SANDSTONE",
            "CHISELED_RESIN_BRICKS", "CHISELED_SANDSTONE", "CHISELED_STONE_BRICKS", "CHISELED_SULFUR",
            "CHISELED_TUFF", "CHISELED_TUFF_BRICKS", "CINNABAR", "CINNABAR_BRICKS", "CLAY",
            "COAL_BLOCK", "COARSE_DIRT", "COBBLED_DEEPSLATE", "COBBLESTONE", "CRACKED_DEEPSLATE_BRICKS",
            "CRACKED_DEEPSLATE_TILES", "CRACKED_NETHER_BRICKS", "CRACKED_POLISHED_BLACKSTONE_BRICKS",
            "CRACKED_STONE_BRICKS", "CRIMSON_PLANKS", "CUT_RED_SANDSTONE", "CUT_SANDSTONE",
            "DARK_OAK_PLANKS", "DARK_PRISMARINE", "DEAD_BRAIN_CORAL_BLOCK", "DEAD_BUBBLE_CORAL_BLOCK",
            "DEAD_FIRE_CORAL_BLOCK", "DEAD_HORN_CORAL_BLOCK", "DEAD_TUBE_CORAL_BLOCK",
            "DEEPSLATE_BRICKS", "DEEPSLATE_TILES", "DIAMOND_BLOCK", "DIORITE", "DIRT",
            "DRIED_KELP_BLOCK", "DRIPSTONE_BLOCK", "EMERALD_BLOCK", "END_STONE", "END_STONE_BRICKS",
            "FLETCHING_TABLE", "GILDED_BLACKSTONE", "GLOWSTONE", "GOLD_BLOCK", "GRANITE",
            "HONEYCOMB_BLOCK", "IRON_BLOCK", "JUNGLE_PLANKS", "LAPIS_BLOCK", "LODESTONE",
            "MANGROVE_PLANKS", "MELON", "MOSSY_COBBLESTONE", "MOSSY_STONE_BRICKS", "MUD_BRICKS",
            "NETHERITE_BLOCK", "NETHER_BRICKS", "NETHER_WART_BLOCK", "OAK_PLANKS", "OBSIDIAN",
            "PACKED_ICE", "PACKED_MUD", "PALE_OAK_PLANKS", "POLISHED_ANDESITE", "POLISHED_BLACKSTONE",
            "POLISHED_BLACKSTONE_BRICKS", "POLISHED_CINNABAR", "POLISHED_DEEPSLATE", "POLISHED_DIORITE",
            "POLISHED_GRANITE", "POLISHED_SULFUR", "POLISHED_TUFF", "POPLAR_PLANKS", "PRISMARINE",
            "PRISMARINE_BRICKS", "PURPUR_BLOCK", "QUARTZ_BLOCK", "QUARTZ_BRICKS", "RAW_COPPER_BLOCK",
            "RAW_GOLD_BLOCK", "RAW_IRON_BLOCK", "RED_NETHER_BRICKS", "RED_SANDSTONE",
            "REINFORCED_DEEPSLATE", "RESIN_BLOCK", "RESIN_BRICKS", "SANDSTONE", "SEA_LANTERN",
            "SHROOMLIGHT", "SMOOTH_BASALT", "SMOOTH_QUARTZ", "SMOOTH_RED_SANDSTONE", "SMOOTH_SANDSTONE",
            "SMOOTH_STONE", "SNOW_BLOCK", "SOUL_SOIL", "SPRUCE_PLANKS", "STONE", "STONE_BRICKS",
            "SULFUR", "SULFUR_BRICKS", "TERRACOTTA", "TUFF", "TUFF_BRICKS", "WARPED_PLANKS",
            "WARPED_WART_BLOCK",
        ],
    ),
    (
        "net/minecraft/world/level/block/CraftingTableBlock",
        &[
            "CRAFTING_TABLE",
        ],
    ),
    (
        "net/minecraft/world/level/block/GrassBlock",
        &[
            "GRASS_BLOCK",
        ],
    ),
    (
        "net/minecraft/world/level/block/RotatedPillarBlock",
        &[
            "ACACIA_LOG", "ACACIA_WOOD", "BAMBOO_BLOCK", "BASALT", "BIRCH_LOG", "BIRCH_WOOD",
            "BONE_BLOCK", "CHERRY_LOG", "CHERRY_WOOD", "CRIMSON_HYPHAE", "CRIMSON_STEM", "DARK_OAK_LOG",
            "DARK_OAK_WOOD", "DEEPSLATE", "JUNGLE_LOG", "JUNGLE_WOOD", "MANGROVE_LOG", "MANGROVE_WOOD",
            "MUDDY_MANGROVE_ROOTS", "OAK_LOG", "OAK_WOOD", "OCHRE_FROGLIGHT", "PALE_OAK_LOG",
            "PALE_OAK_WOOD", "PEARLESCENT_FROGLIGHT", "POLISHED_BASALT", "POPLAR_LOG", "POPLAR_WOOD",
            "PURPUR_PILLAR", "QUARTZ_PILLAR", "SPRUCE_LOG", "SPRUCE_WOOD", "STRIPPED_ACACIA_LOG",
            "STRIPPED_ACACIA_WOOD", "STRIPPED_BAMBOO_BLOCK", "STRIPPED_BIRCH_LOG",
            "STRIPPED_BIRCH_WOOD", "STRIPPED_CHERRY_LOG", "STRIPPED_CHERRY_WOOD",
            "STRIPPED_CRIMSON_HYPHAE", "STRIPPED_CRIMSON_STEM", "STRIPPED_DARK_OAK_LOG",
            "STRIPPED_DARK_OAK_WOOD", "STRIPPED_JUNGLE_LOG", "STRIPPED_JUNGLE_WOOD",
            "STRIPPED_MANGROVE_LOG", "STRIPPED_MANGROVE_WOOD", "STRIPPED_OAK_LOG", "STRIPPED_OAK_WOOD",
            "STRIPPED_PALE_OAK_LOG", "STRIPPED_PALE_OAK_WOOD", "STRIPPED_POPLAR_LOG",
            "STRIPPED_POPLAR_WOOD", "STRIPPED_SPRUCE_LOG", "STRIPPED_SPRUCE_WOOD",
            "STRIPPED_WARPED_HYPHAE", "STRIPPED_WARPED_STEM", "VERDANT_FROGLIGHT", "WARPED_HYPHAE",
            "WARPED_STEM",
        ],
    ),
    (
        "net/minecraft/world/level/block/SnowLayerBlock",
        &[
            "SNOW",
        ],
    ),
];

/// The class of each other `Blocks` constant, sorted. From `javap -v -p` of the client jar, whose
/// `Blocks.<clinit>` has no branch and no local: each constant is stored from one `register*` call
/// and reads one id constant. The factory is `<class>::new`, or a lambda (`registerStair`'s and
/// `registerLegacyStair`'s included) without a branch or a store, whose returned value is its
/// `new <class>`; `registerSlab` and `registerWall` pass `SlabBlock::new` and `WallBlock::new`.
/// Apart from [`EXACT_CLASSES`], which [`is_whole_state`] also reads: only [`block_class`] uses it.
#[rustfmt::skip]
const OTHER_CLASSES: &[(&str, &[&str])] = &[
    ("net/minecraft/world/level/block/AirBlock", &["AIR", "CAVE_AIR", "VOID_AIR"]),
    ("net/minecraft/world/level/block/AmethystBlock", &["AMETHYST_BLOCK"]),
    ("net/minecraft/world/level/block/AmethystClusterBlock", &[
        "AMETHYST_CLUSTER", "LARGE_AMETHYST_BUD", "MEDIUM_AMETHYST_BUD", "SMALL_AMETHYST_BUD",
    ]),
    ("net/minecraft/world/level/block/AnvilBlock", &["ANVIL", "CHIPPED_ANVIL", "DAMAGED_ANVIL"]),
    ("net/minecraft/world/level/block/AttachedStemBlock", &["ATTACHED_MELON_STEM", "ATTACHED_PUMPKIN_STEM"]),
    ("net/minecraft/world/level/block/AzaleaBlock", &["AZALEA", "FLOWERING_AZALEA"]),
    ("net/minecraft/world/level/block/BambooSaplingBlock", &["BAMBOO_SAPLING"]),
    ("net/minecraft/world/level/block/BambooStalkBlock", &["BAMBOO"]),
    ("net/minecraft/world/level/block/BarrelBlock", &["BARREL"]),
    ("net/minecraft/world/level/block/BarrierBlock", &["BARRIER"]),
    ("net/minecraft/world/level/block/BaseCoralFanBlock", &[
        "DEAD_BRAIN_CORAL_FAN", "DEAD_BUBBLE_CORAL_FAN", "DEAD_FIRE_CORAL_FAN",
        "DEAD_HORN_CORAL_FAN", "DEAD_TUBE_CORAL_FAN",
    ]),
    ("net/minecraft/world/level/block/BaseCoralPlantBlock", &[
        "DEAD_BRAIN_CORAL", "DEAD_BUBBLE_CORAL", "DEAD_FIRE_CORAL", "DEAD_HORN_CORAL",
        "DEAD_TUBE_CORAL",
    ]),
    ("net/minecraft/world/level/block/BaseCoralWallFanBlock", &[
        "DEAD_BRAIN_CORAL_WALL_FAN", "DEAD_BUBBLE_CORAL_WALL_FAN", "DEAD_FIRE_CORAL_WALL_FAN",
        "DEAD_HORN_CORAL_WALL_FAN", "DEAD_TUBE_CORAL_WALL_FAN",
    ]),
    ("net/minecraft/world/level/block/BeaconBlock", &["BEACON"]),
    ("net/minecraft/world/level/block/BeehiveBlock", &["BEEHIVE", "BEE_NEST"]),
    ("net/minecraft/world/level/block/BeetrootBlock", &["BEETROOTS"]),
    ("net/minecraft/world/level/block/BellBlock", &["BELL"]),
    ("net/minecraft/world/level/block/BigDripleafBlock", &["BIG_DRIPLEAF"]),
    ("net/minecraft/world/level/block/BigDripleafStemBlock", &["BIG_DRIPLEAF_STEM"]),
    ("net/minecraft/world/level/block/BlastFurnaceBlock", &["BLAST_FURNACE"]),
    ("net/minecraft/world/level/block/BonemealableFeaturePlacerBlock", &["MOSS_BLOCK", "PALE_MOSS_BLOCK"]),
    ("net/minecraft/world/level/block/BrewingStandBlock", &["BREWING_STAND"]),
    ("net/minecraft/world/level/block/BrushableBlock", &["SUSPICIOUS_GRAVEL", "SUSPICIOUS_SAND"]),
    ("net/minecraft/world/level/block/BubbleColumnBlock", &["BUBBLE_COLUMN"]),
    ("net/minecraft/world/level/block/BuddingAmethystBlock", &["BUDDING_AMETHYST"]),
    ("net/minecraft/world/level/block/BushBlock", &["BUSH", "RED_SHRUB"]),
    ("net/minecraft/world/level/block/ButtonBlock", &[
        "ACACIA_BUTTON", "BAMBOO_BUTTON", "BIRCH_BUTTON", "CHERRY_BUTTON", "CRIMSON_BUTTON",
        "DARK_OAK_BUTTON", "JUNGLE_BUTTON", "MANGROVE_BUTTON", "OAK_BUTTON", "PALE_OAK_BUTTON",
        "POLISHED_BLACKSTONE_BUTTON", "POPLAR_BUTTON", "SPRUCE_BUTTON", "STONE_BUTTON",
        "WARPED_BUTTON",
    ]),
    ("net/minecraft/world/level/block/CactusBlock", &["CACTUS"]),
    ("net/minecraft/world/level/block/CactusFlowerBlock", &["CACTUS_FLOWER"]),
    ("net/minecraft/world/level/block/CakeBlock", &["CAKE"]),
    ("net/minecraft/world/level/block/CalibratedSculkSensorBlock", &["CALIBRATED_SCULK_SENSOR"]),
    ("net/minecraft/world/level/block/CampfireBlock", &["CAMPFIRE", "SOUL_CAMPFIRE"]),
    ("net/minecraft/world/level/block/CandleBlock", &["CANDLE"]),
    ("net/minecraft/world/level/block/CandleCakeBlock", &["CANDLE_CAKE"]),
    ("net/minecraft/world/level/block/CarpetBlock", &["MOSS_CARPET"]),
    ("net/minecraft/world/level/block/CarrotBlock", &["CARROTS"]),
    ("net/minecraft/world/level/block/CartographyTableBlock", &["CARTOGRAPHY_TABLE"]),
    ("net/minecraft/world/level/block/CarvedPumpkinBlock", &["CARVED_PUMPKIN", "JACK_O_LANTERN"]),
    ("net/minecraft/world/level/block/CauldronBlock", &["CAULDRON"]),
    ("net/minecraft/world/level/block/CaveVinesBlock", &["CAVE_VINES"]),
    ("net/minecraft/world/level/block/CaveVinesPlantBlock", &["CAVE_VINES_PLANT"]),
    ("net/minecraft/world/level/block/CeilingHangingSignBlock", &[
        "ACACIA_HANGING_SIGN", "BAMBOO_HANGING_SIGN", "BIRCH_HANGING_SIGN", "CHERRY_HANGING_SIGN",
        "CRIMSON_HANGING_SIGN", "DARK_OAK_HANGING_SIGN", "JUNGLE_HANGING_SIGN",
        "MANGROVE_HANGING_SIGN", "OAK_HANGING_SIGN", "PALE_OAK_HANGING_SIGN", "POPLAR_HANGING_SIGN",
        "SPRUCE_HANGING_SIGN", "WARPED_HANGING_SIGN",
    ]),
    ("net/minecraft/world/level/block/ChainBlock", &["IRON_CHAIN"]),
    ("net/minecraft/world/level/block/ChestBlock", &["CHEST"]),
    ("net/minecraft/world/level/block/ChiseledBookShelfBlock", &["CHISELED_BOOKSHELF"]),
    ("net/minecraft/world/level/block/ChorusFlowerBlock", &["CHORUS_FLOWER"]),
    ("net/minecraft/world/level/block/ChorusPlantBlock", &["CHORUS_PLANT"]),
    ("net/minecraft/world/level/block/CocoaBlock", &["COCOA"]),
    ("net/minecraft/world/level/block/ColoredFallingBlock", &["GRAVEL"]),
    ("net/minecraft/world/level/block/CommandBlock", &[
        "CHAIN_COMMAND_BLOCK", "COMMAND_BLOCK", "REPEATING_COMMAND_BLOCK",
    ]),
    ("net/minecraft/world/level/block/ComparatorBlock", &["COMPARATOR"]),
    ("net/minecraft/world/level/block/ComposterBlock", &["COMPOSTER"]),
    ("net/minecraft/world/level/block/ConduitBlock", &["CONDUIT"]),
    ("net/minecraft/world/level/block/CoralBlock", &[
        "BRAIN_CORAL_BLOCK", "BUBBLE_CORAL_BLOCK", "FIRE_CORAL_BLOCK", "HORN_CORAL_BLOCK",
        "TUBE_CORAL_BLOCK",
    ]),
    ("net/minecraft/world/level/block/CoralFanBlock", &[
        "BRAIN_CORAL_FAN", "BUBBLE_CORAL_FAN", "FIRE_CORAL_FAN", "HORN_CORAL_FAN", "TUBE_CORAL_FAN",
    ]),
    ("net/minecraft/world/level/block/CoralPlantBlock", &[
        "BRAIN_CORAL", "BUBBLE_CORAL", "FIRE_CORAL", "HORN_CORAL", "TUBE_CORAL",
    ]),
    ("net/minecraft/world/level/block/CoralWallFanBlock", &[
        "BRAIN_CORAL_WALL_FAN", "BUBBLE_CORAL_WALL_FAN", "FIRE_CORAL_WALL_FAN",
        "HORN_CORAL_WALL_FAN", "TUBE_CORAL_WALL_FAN",
    ]),
    ("net/minecraft/world/level/block/CrafterBlock", &["CRAFTER"]),
    ("net/minecraft/world/level/block/CreakingHeartBlock", &["CREAKING_HEART"]),
    ("net/minecraft/world/level/block/CropBlock", &["WHEAT"]),
    ("net/minecraft/world/level/block/CryingObsidianBlock", &["CRYING_OBSIDIAN"]),
    ("net/minecraft/world/level/block/DaylightDetectorBlock", &["DAYLIGHT_DETECTOR"]),
    ("net/minecraft/world/level/block/DecoratedPotBlock", &["DECORATED_POT"]),
    ("net/minecraft/world/level/block/DetectorRailBlock", &["DETECTOR_RAIL"]),
    ("net/minecraft/world/level/block/DispenserBlock", &["DISPENSER"]),
    ("net/minecraft/world/level/block/DoorBlock", &[
        "ACACIA_DOOR", "BAMBOO_DOOR", "BIRCH_DOOR", "CHERRY_DOOR", "CRIMSON_DOOR", "DARK_OAK_DOOR",
        "IRON_DOOR", "JUNGLE_DOOR", "MANGROVE_DOOR", "OAK_DOOR", "PALE_OAK_DOOR", "POPLAR_DOOR",
        "SPRUCE_DOOR", "WARPED_DOOR",
    ]),
    ("net/minecraft/world/level/block/DoublePlantBlock", &["LARGE_FERN", "PITCHER_PLANT", "TALL_GRASS"]),
    ("net/minecraft/world/level/block/DragonEggBlock", &["DRAGON_EGG"]),
    ("net/minecraft/world/level/block/DriedGhastBlock", &["DRIED_GHAST"]),
    ("net/minecraft/world/level/block/DropExperienceBlock", &[
        "COAL_ORE", "COPPER_ORE", "DEEPSLATE_COAL_ORE", "DEEPSLATE_COPPER_ORE",
        "DEEPSLATE_DIAMOND_ORE", "DEEPSLATE_EMERALD_ORE", "DEEPSLATE_GOLD_ORE",
        "DEEPSLATE_IRON_ORE", "DEEPSLATE_LAPIS_ORE", "DIAMOND_ORE", "EMERALD_ORE", "GOLD_ORE",
        "IRON_ORE", "LAPIS_ORE", "NETHER_GOLD_ORE", "NETHER_QUARTZ_ORE",
    ]),
    ("net/minecraft/world/level/block/DropperBlock", &["DROPPER"]),
    ("net/minecraft/world/level/block/DryVegetationBlock", &["DEAD_BUSH"]),
    ("net/minecraft/world/level/block/EnchantingTableBlock", &["ENCHANTING_TABLE"]),
    ("net/minecraft/world/level/block/EndGatewayBlock", &["END_GATEWAY"]),
    ("net/minecraft/world/level/block/EndPortalBlock", &["END_PORTAL"]),
    ("net/minecraft/world/level/block/EndPortalFrameBlock", &["END_PORTAL_FRAME"]),
    ("net/minecraft/world/level/block/EndRodBlock", &["END_ROD"]),
    ("net/minecraft/world/level/block/EnderChestBlock", &["ENDER_CHEST"]),
    ("net/minecraft/world/level/block/EyeblossomBlock", &["CLOSED_EYEBLOSSOM", "OPEN_EYEBLOSSOM"]),
    ("net/minecraft/world/level/block/FarmlandBlock", &["FARMLAND"]),
    ("net/minecraft/world/level/block/FenceBlock", &[
        "ACACIA_FENCE", "BAMBOO_FENCE", "BIRCH_FENCE", "CHERRY_FENCE", "CRIMSON_FENCE",
        "DARK_OAK_FENCE", "JUNGLE_FENCE", "MANGROVE_FENCE", "NETHER_BRICK_FENCE", "OAK_FENCE",
        "PALE_OAK_FENCE", "POPLAR_FENCE", "SPRUCE_FENCE", "WARPED_FENCE",
    ]),
    ("net/minecraft/world/level/block/FenceGateBlock", &[
        "ACACIA_FENCE_GATE", "BAMBOO_FENCE_GATE", "BIRCH_FENCE_GATE", "CHERRY_FENCE_GATE",
        "CRIMSON_FENCE_GATE", "DARK_OAK_FENCE_GATE", "JUNGLE_FENCE_GATE", "MANGROVE_FENCE_GATE",
        "OAK_FENCE_GATE", "PALE_OAK_FENCE_GATE", "POPLAR_FENCE_GATE", "SPRUCE_FENCE_GATE",
        "WARPED_FENCE_GATE",
    ]),
    ("net/minecraft/world/level/block/FireBlock", &["FIRE"]),
    ("net/minecraft/world/level/block/FireflyBushBlock", &["FIREFLY_BUSH"]),
    ("net/minecraft/world/level/block/FlowerBedBlock", &["PINK_PETALS", "WILDFLOWERS"]),
    ("net/minecraft/world/level/block/FlowerBlock", &[
        "ALLIUM", "AZURE_BLUET", "BLUE_ORCHID", "CORNFLOWER", "DANDELION", "GOLDEN_DANDELION",
        "LILY_OF_THE_VALLEY", "ORANGE_TULIP", "OXEYE_DAISY", "PINK_TULIP", "POPPY", "RED_TULIP",
        "TORCHFLOWER", "WHITE_TULIP",
    ]),
    ("net/minecraft/world/level/block/FlowerPotBlock", &[
        "FLOWER_POT", "POTTED_ACACIA_SAPLING", "POTTED_ALLIUM", "POTTED_AZALEA",
        "POTTED_AZURE_BLUET", "POTTED_BAMBOO", "POTTED_BIRCH_SAPLING", "POTTED_BLUE_ORCHID",
        "POTTED_BROWN_MUSHROOM", "POTTED_CACTUS", "POTTED_CHERRY_SAPLING",
        "POTTED_CLOSED_EYEBLOSSOM", "POTTED_CORNFLOWER", "POTTED_CRIMSON_FUNGUS",
        "POTTED_CRIMSON_ROOTS", "POTTED_DANDELION", "POTTED_DARK_OAK_SAPLING", "POTTED_DEAD_BUSH",
        "POTTED_FERN", "POTTED_FLOWERING_AZALEA", "POTTED_GOLDEN_DANDELION",
        "POTTED_JUNGLE_SAPLING", "POTTED_LILY_OF_THE_VALLEY", "POTTED_MANGROVE_PROPAGULE",
        "POTTED_OAK_SAPLING", "POTTED_OPEN_EYEBLOSSOM", "POTTED_ORANGE_TULIP", "POTTED_OXEYE_DAISY",
        "POTTED_PALE_OAK_SAPLING", "POTTED_PINK_TULIP", "POTTED_POPLAR_SAPLING", "POTTED_POPPY",
        "POTTED_RED_MUSHROOM", "POTTED_RED_TULIP", "POTTED_SPRUCE_SAPLING", "POTTED_TORCHFLOWER",
        "POTTED_WARPED_FUNGUS", "POTTED_WARPED_ROOTS", "POTTED_WHITE_TULIP", "POTTED_WITHER_ROSE",
    ]),
    ("net/minecraft/world/level/block/FrogspawnBlock", &["FROGSPAWN"]),
    ("net/minecraft/world/level/block/FrostedIceBlock", &["FROSTED_ICE"]),
    ("net/minecraft/world/level/block/FurnaceBlock", &["FURNACE"]),
    ("net/minecraft/world/level/block/GlowLichenBlock", &["GLOW_LICHEN"]),
    ("net/minecraft/world/level/block/GrindstoneBlock", &["GRINDSTONE"]),
    ("net/minecraft/world/level/block/HalfTransparentBlock", &["BLUE_ICE"]),
    ("net/minecraft/world/level/block/HangingMossBlock", &["PALE_HANGING_MOSS"]),
    ("net/minecraft/world/level/block/HangingRootsBlock", &["HANGING_ROOTS"]),
    ("net/minecraft/world/level/block/HayBlock", &["HAY_BLOCK"]),
    ("net/minecraft/world/level/block/HeavyCoreBlock", &["HEAVY_CORE"]),
    ("net/minecraft/world/level/block/HoneyBlock", &["HONEY_BLOCK"]),
    ("net/minecraft/world/level/block/HopperBlock", &["HOPPER"]),
    ("net/minecraft/world/level/block/HugeMushroomBlock", &[
        "BROWN_MUSHROOM_BLOCK", "MUSHROOM_STEM", "RED_MUSHROOM_BLOCK",
    ]),
    ("net/minecraft/world/level/block/IceBlock", &["ICE"]),
    ("net/minecraft/world/level/block/InfestedBlock", &[
        "INFESTED_CHISELED_STONE_BRICKS", "INFESTED_COBBLESTONE", "INFESTED_CRACKED_STONE_BRICKS",
        "INFESTED_MOSSY_STONE_BRICKS", "INFESTED_STONE", "INFESTED_STONE_BRICKS",
    ]),
    ("net/minecraft/world/level/block/InfestedRotatedPillarBlock", &["INFESTED_DEEPSLATE"]),
    ("net/minecraft/world/level/block/IronBarsBlock", &["GLASS_PANE", "IRON_BARS"]),
    ("net/minecraft/world/level/block/JigsawBlock", &["JIGSAW"]),
    ("net/minecraft/world/level/block/JukeboxBlock", &["JUKEBOX"]),
    ("net/minecraft/world/level/block/KelpBlock", &["KELP"]),
    ("net/minecraft/world/level/block/KelpPlantBlock", &["KELP_PLANT"]),
    ("net/minecraft/world/level/block/LadderBlock", &["LADDER"]),
    ("net/minecraft/world/level/block/LanternBlock", &["LANTERN", "SOUL_LANTERN"]),
    ("net/minecraft/world/level/block/LavaCauldronBlock", &["LAVA_CAULDRON"]),
    ("net/minecraft/world/level/block/LayeredCauldronBlock", &["POWDER_SNOW_CAULDRON", "WATER_CAULDRON"]),
    ("net/minecraft/world/level/block/LeafLitterBlock", &["LEAF_LITTER"]),
    ("net/minecraft/world/level/block/LeavesBlock", &["SPRUCE_LEAVES"]),
    ("net/minecraft/world/level/block/LecternBlock", &["LECTERN"]),
    ("net/minecraft/world/level/block/LeverBlock", &["LEVER"]),
    ("net/minecraft/world/level/block/LightBlock", &["LIGHT"]),
    ("net/minecraft/world/level/block/LilyPadBlock", &["LILY_PAD"]),
    ("net/minecraft/world/level/block/LiquidBlock", &["LAVA", "WATER"]),
    ("net/minecraft/world/level/block/LoomBlock", &["LOOM"]),
    ("net/minecraft/world/level/block/MagmaBlock", &["MAGMA_BLOCK"]),
    ("net/minecraft/world/level/block/MangroveLeavesBlock", &["MANGROVE_LEAVES"]),
    ("net/minecraft/world/level/block/MangrovePropaguleBlock", &["MANGROVE_PROPAGULE"]),
    ("net/minecraft/world/level/block/MangroveRootsBlock", &["MANGROVE_ROOTS"]),
    ("net/minecraft/world/level/block/MossyCarpetBlock", &["PALE_MOSS_CARPET"]),
    ("net/minecraft/world/level/block/MudBlock", &["MUD"]),
    ("net/minecraft/world/level/block/MultifaceBlock", &["RESIN_CLUMP"]),
    ("net/minecraft/world/level/block/MushroomBlock", &["BROWN_MUSHROOM", "RED_MUSHROOM"]),
    ("net/minecraft/world/level/block/MyceliumBlock", &["MYCELIUM"]),
    ("net/minecraft/world/level/block/NetherFungusBlock", &["CRIMSON_FUNGUS", "WARPED_FUNGUS"]),
    ("net/minecraft/world/level/block/NetherPortalBlock", &["NETHER_PORTAL"]),
    ("net/minecraft/world/level/block/NetherRootsBlock", &["CRIMSON_ROOTS", "WARPED_ROOTS"]),
    ("net/minecraft/world/level/block/NetherSproutsBlock", &["NETHER_SPROUTS"]),
    ("net/minecraft/world/level/block/NetherWartBlock", &["NETHER_WART"]),
    ("net/minecraft/world/level/block/NetherrackBlock", &["NETHERRACK"]),
    ("net/minecraft/world/level/block/NoteBlock", &["NOTE_BLOCK"]),
    ("net/minecraft/world/level/block/NyliumBlock", &["CRIMSON_NYLIUM", "WARPED_NYLIUM"]),
    ("net/minecraft/world/level/block/ObserverBlock", &["OBSERVER"]),
    ("net/minecraft/world/level/block/PathBlock", &["DIRT_PATH"]),
    ("net/minecraft/world/level/block/PiglinWallSkullBlock", &["PIGLIN_WALL_HEAD"]),
    ("net/minecraft/world/level/block/PitcherCropBlock", &["PITCHER_CROP"]),
    ("net/minecraft/world/level/block/PlayerHeadBlock", &["PLAYER_HEAD"]),
    ("net/minecraft/world/level/block/PlayerWallHeadBlock", &["PLAYER_WALL_HEAD"]),
    ("net/minecraft/world/level/block/PointedDripstoneBlock", &["POINTED_DRIPSTONE"]),
    ("net/minecraft/world/level/block/PotatoBlock", &["POTATOES"]),
    ("net/minecraft/world/level/block/PotentSulfurBlock", &["POTENT_SULFUR"]),
    ("net/minecraft/world/level/block/PowderSnowBlock", &["POWDER_SNOW"]),
    ("net/minecraft/world/level/block/PoweredBlock", &["REDSTONE_BLOCK"]),
    ("net/minecraft/world/level/block/PoweredRailBlock", &["ACTIVATOR_RAIL", "POWERED_RAIL"]),
    ("net/minecraft/world/level/block/PressurePlateBlock", &[
        "ACACIA_PRESSURE_PLATE", "BAMBOO_PRESSURE_PLATE", "BIRCH_PRESSURE_PLATE",
        "CHERRY_PRESSURE_PLATE", "CRIMSON_PRESSURE_PLATE", "DARK_OAK_PRESSURE_PLATE",
        "JUNGLE_PRESSURE_PLATE", "MANGROVE_PRESSURE_PLATE", "OAK_PRESSURE_PLATE",
        "PALE_OAK_PRESSURE_PLATE", "POLISHED_BLACKSTONE_PRESSURE_PLATE", "POPLAR_PRESSURE_PLATE",
        "SPRUCE_PRESSURE_PLATE", "STONE_PRESSURE_PLATE", "WARPED_PRESSURE_PLATE",
    ]),
    ("net/minecraft/world/level/block/PumpkinBlock", &["PUMPKIN"]),
    ("net/minecraft/world/level/block/RailBlock", &["RAIL"]),
    ("net/minecraft/world/level/block/RedStoneOreBlock", &["DEEPSLATE_REDSTONE_ORE", "REDSTONE_ORE"]),
    ("net/minecraft/world/level/block/RedstoneLampBlock", &["REDSTONE_LAMP"]),
    ("net/minecraft/world/level/block/RedstoneTorchBlock", &["REDSTONE_TORCH"]),
    ("net/minecraft/world/level/block/RedstoneWallTorchBlock", &["REDSTONE_WALL_TORCH"]),
    ("net/minecraft/world/level/block/RedstoneWireBlock", &["REDSTONE_WIRE"]),
    ("net/minecraft/world/level/block/RepeaterBlock", &["REPEATER"]),
    ("net/minecraft/world/level/block/RespawnAnchorBlock", &["RESPAWN_ANCHOR"]),
    ("net/minecraft/world/level/block/RootedDirtBlock", &["ROOTED_DIRT"]),
    ("net/minecraft/world/level/block/SandBlock", &["RED_SAND", "SAND"]),
    ("net/minecraft/world/level/block/SaplingBlock", &[
        "ACACIA_SAPLING", "BIRCH_SAPLING", "CHERRY_SAPLING", "DARK_OAK_SAPLING", "JUNGLE_SAPLING",
        "OAK_SAPLING", "PALE_OAK_SAPLING", "POPLAR_SAPLING", "SPRUCE_SAPLING",
    ]),
    ("net/minecraft/world/level/block/ScaffoldingBlock", &["SCAFFOLDING"]),
    ("net/minecraft/world/level/block/SculkBlock", &["SCULK"]),
    ("net/minecraft/world/level/block/SculkCatalystBlock", &["SCULK_CATALYST"]),
    ("net/minecraft/world/level/block/SculkSensorBlock", &["SCULK_SENSOR"]),
    ("net/minecraft/world/level/block/SculkShriekerBlock", &["SCULK_SHRIEKER"]),
    ("net/minecraft/world/level/block/SculkVeinBlock", &["SCULK_VEIN"]),
    ("net/minecraft/world/level/block/SeaPickleBlock", &["SEA_PICKLE"]),
    ("net/minecraft/world/level/block/SeagrassBlock", &["SEAGRASS"]),
    ("net/minecraft/world/level/block/ShelfBlock", &[
        "ACACIA_SHELF", "BAMBOO_SHELF", "BIRCH_SHELF", "CHERRY_SHELF", "CRIMSON_SHELF",
        "DARK_OAK_SHELF", "JUNGLE_SHELF", "MANGROVE_SHELF", "OAK_SHELF", "PALE_OAK_SHELF",
        "POPLAR_SHELF", "SPRUCE_SHELF", "WARPED_SHELF",
    ]),
    ("net/minecraft/world/level/block/ShelfMushroomBlock", &["SHELF_MUSHROOM"]),
    ("net/minecraft/world/level/block/ShortDryGrassBlock", &["SHORT_DRY_GRASS"]),
    ("net/minecraft/world/level/block/ShulkerBoxBlock", &["SHULKER_BOX"]),
    ("net/minecraft/world/level/block/SkullBlock", &[
        "CREEPER_HEAD", "DRAGON_HEAD", "PIGLIN_HEAD", "SKELETON_SKULL", "ZOMBIE_HEAD",
    ]),
    ("net/minecraft/world/level/block/SlabBlock", &[
        "ACACIA_SLAB", "ANDESITE_SLAB", "BAMBOO_MOSAIC_SLAB", "BAMBOO_SLAB", "BIRCH_SLAB",
        "BLACKSTONE_SLAB", "BRICK_SLAB", "CHERRY_SLAB", "CINNABAR_BRICK_SLAB", "CINNABAR_SLAB",
        "COBBLED_DEEPSLATE_SLAB", "COBBLESTONE_SLAB", "CRIMSON_SLAB", "CUT_RED_SANDSTONE_SLAB",
        "CUT_SANDSTONE_SLAB", "DARK_OAK_SLAB", "DARK_PRISMARINE_SLAB", "DEEPSLATE_BRICK_SLAB",
        "DEEPSLATE_TILE_SLAB", "DIORITE_SLAB", "END_STONE_BRICK_SLAB", "GRANITE_SLAB",
        "JUNGLE_SLAB", "MANGROVE_SLAB", "MOSSY_COBBLESTONE_SLAB", "MOSSY_STONE_BRICK_SLAB",
        "MUD_BRICK_SLAB", "NETHER_BRICK_SLAB", "OAK_SLAB", "PALE_OAK_SLAB", "PETRIFIED_OAK_SLAB",
        "POLISHED_ANDESITE_SLAB", "POLISHED_BLACKSTONE_BRICK_SLAB", "POLISHED_BLACKSTONE_SLAB",
        "POLISHED_CINNABAR_SLAB", "POLISHED_DEEPSLATE_SLAB", "POLISHED_DIORITE_SLAB",
        "POLISHED_GRANITE_SLAB", "POLISHED_SULFUR_SLAB", "POLISHED_TUFF_SLAB", "POPLAR_SLAB",
        "PRISMARINE_BRICK_SLAB", "PRISMARINE_SLAB", "PURPUR_SLAB", "QUARTZ_SLAB",
        "RED_NETHER_BRICK_SLAB", "RED_SANDSTONE_SLAB", "RESIN_BRICK_SLAB", "SANDSTONE_SLAB",
        "SMOOTH_QUARTZ_SLAB", "SMOOTH_RED_SANDSTONE_SLAB", "SMOOTH_SANDSTONE_SLAB",
        "SMOOTH_STONE_SLAB", "SPRUCE_SLAB", "STONE_BRICK_SLAB", "STONE_SLAB", "SULFUR_BRICK_SLAB",
        "SULFUR_SLAB", "TUFF_BRICK_SLAB", "TUFF_SLAB", "WARPED_SLAB",
    ]),
    ("net/minecraft/world/level/block/SlimeBlock", &["SLIME_BLOCK"]),
    ("net/minecraft/world/level/block/SmallDripleafBlock", &["SMALL_DRIPLEAF"]),
    ("net/minecraft/world/level/block/SmithingTableBlock", &["SMITHING_TABLE"]),
    ("net/minecraft/world/level/block/SmokerBlock", &["SMOKER"]),
    ("net/minecraft/world/level/block/SnifferEggBlock", &["SNIFFER_EGG"]),
    ("net/minecraft/world/level/block/SnowyBlock", &["PODZOL"]),
    ("net/minecraft/world/level/block/SoulFireBlock", &["SOUL_FIRE"]),
    ("net/minecraft/world/level/block/SoulSandBlock", &["SOUL_SAND"]),
    ("net/minecraft/world/level/block/SpawnerBlock", &["SPAWNER"]),
    ("net/minecraft/world/level/block/SpongeBlock", &["SPONGE"]),
    ("net/minecraft/world/level/block/SporeBlossomBlock", &["SPORE_BLOSSOM"]),
    ("net/minecraft/world/level/block/StairBlock", &[
        "ACACIA_STAIRS", "ANDESITE_STAIRS", "BAMBOO_MOSAIC_STAIRS", "BAMBOO_STAIRS", "BIRCH_STAIRS",
        "BLACKSTONE_STAIRS", "BRICK_STAIRS", "CHERRY_STAIRS", "CINNABAR_BRICK_STAIRS",
        "CINNABAR_STAIRS", "COBBLED_DEEPSLATE_STAIRS", "COBBLESTONE_STAIRS", "CRIMSON_STAIRS",
        "DARK_OAK_STAIRS", "DARK_PRISMARINE_STAIRS", "DEEPSLATE_BRICK_STAIRS",
        "DEEPSLATE_TILE_STAIRS", "DIORITE_STAIRS", "END_STONE_BRICK_STAIRS", "GRANITE_STAIRS",
        "JUNGLE_STAIRS", "MANGROVE_STAIRS", "MOSSY_COBBLESTONE_STAIRS", "MOSSY_STONE_BRICK_STAIRS",
        "MUD_BRICK_STAIRS", "NETHER_BRICK_STAIRS", "OAK_STAIRS", "PALE_OAK_STAIRS",
        "POLISHED_ANDESITE_STAIRS", "POLISHED_BLACKSTONE_BRICK_STAIRS",
        "POLISHED_BLACKSTONE_STAIRS", "POLISHED_CINNABAR_STAIRS", "POLISHED_DEEPSLATE_STAIRS",
        "POLISHED_DIORITE_STAIRS", "POLISHED_GRANITE_STAIRS", "POLISHED_SULFUR_STAIRS",
        "POLISHED_TUFF_STAIRS", "POPLAR_STAIRS", "PRISMARINE_BRICK_STAIRS", "PRISMARINE_STAIRS",
        "PURPUR_STAIRS", "QUARTZ_STAIRS", "RED_NETHER_BRICK_STAIRS", "RED_SANDSTONE_STAIRS",
        "RESIN_BRICK_STAIRS", "SANDSTONE_STAIRS", "SMOOTH_QUARTZ_STAIRS",
        "SMOOTH_RED_SANDSTONE_STAIRS", "SMOOTH_SANDSTONE_STAIRS", "SPRUCE_STAIRS",
        "STONE_BRICK_STAIRS", "STONE_STAIRS", "SULFUR_BRICK_STAIRS", "SULFUR_STAIRS",
        "TUFF_BRICK_STAIRS", "TUFF_STAIRS", "WARPED_STAIRS",
    ]),
    ("net/minecraft/world/level/block/StandingSignBlock", &[
        "ACACIA_SIGN", "BAMBOO_SIGN", "BIRCH_SIGN", "CHERRY_SIGN", "CRIMSON_SIGN", "DARK_OAK_SIGN",
        "JUNGLE_SIGN", "MANGROVE_SIGN", "OAK_SIGN", "PALE_OAK_SIGN", "POPLAR_SIGN", "SPRUCE_SIGN",
        "WARPED_SIGN",
    ]),
    ("net/minecraft/world/level/block/StemBlock", &["MELON_STEM", "PUMPKIN_STEM"]),
    ("net/minecraft/world/level/block/StonecutterBlock", &["STONECUTTER"]),
    ("net/minecraft/world/level/block/StrawBedBlock", &["STRAW_BED"]),
    ("net/minecraft/world/level/block/StructureBlock", &["STRUCTURE_BLOCK"]),
    ("net/minecraft/world/level/block/StructureVoidBlock", &["STRUCTURE_VOID"]),
    ("net/minecraft/world/level/block/SugarCaneBlock", &["SUGAR_CANE"]),
    ("net/minecraft/world/level/block/SulfurSpikeBlock", &["SULFUR_SPIKE"]),
    ("net/minecraft/world/level/block/SweetBerryBushBlock", &["SWEET_BERRY_BUSH"]),
    ("net/minecraft/world/level/block/TallDryGrassBlock", &["TALL_DRY_GRASS"]),
    ("net/minecraft/world/level/block/TallFlowerBlock", &["LILAC", "PEONY", "ROSE_BUSH", "SUNFLOWER"]),
    ("net/minecraft/world/level/block/TallGrassBlock", &["FERN", "SHORT_GRASS"]),
    ("net/minecraft/world/level/block/TallSeagrassBlock", &["TALL_SEAGRASS"]),
    ("net/minecraft/world/level/block/TargetBlock", &["TARGET"]),
    ("net/minecraft/world/level/block/TestBlock", &["TEST_BLOCK"]),
    ("net/minecraft/world/level/block/TestInstanceBlock", &["TEST_INSTANCE_BLOCK"]),
    ("net/minecraft/world/level/block/TintedGlassBlock", &["TINTED_GLASS"]),
    ("net/minecraft/world/level/block/TintedParticleLeavesBlock", &[
        "ACACIA_LEAVES", "BIRCH_LEAVES", "DARK_OAK_LEAVES", "JUNGLE_LEAVES", "OAK_LEAVES",
    ]),
    ("net/minecraft/world/level/block/TntBlock", &["TNT"]),
    ("net/minecraft/world/level/block/TorchBlock", &["COPPER_TORCH", "SOUL_TORCH", "TORCH"]),
    ("net/minecraft/world/level/block/TorchflowerCropBlock", &["TORCHFLOWER_CROP"]),
    ("net/minecraft/world/level/block/TransparentBlock", &["GLASS"]),
    ("net/minecraft/world/level/block/TrapDoorBlock", &[
        "ACACIA_TRAPDOOR", "BAMBOO_TRAPDOOR", "BIRCH_TRAPDOOR", "CHERRY_TRAPDOOR",
        "CRIMSON_TRAPDOOR", "DARK_OAK_TRAPDOOR", "IRON_TRAPDOOR", "JUNGLE_TRAPDOOR",
        "MANGROVE_TRAPDOOR", "OAK_TRAPDOOR", "PALE_OAK_TRAPDOOR", "POPLAR_TRAPDOOR",
        "SPRUCE_TRAPDOOR", "WARPED_TRAPDOOR",
    ]),
    ("net/minecraft/world/level/block/TrappedChestBlock", &["TRAPPED_CHEST"]),
    ("net/minecraft/world/level/block/TrialSpawnerBlock", &["TRIAL_SPAWNER"]),
    ("net/minecraft/world/level/block/TripWireBlock", &["TRIPWIRE"]),
    ("net/minecraft/world/level/block/TripWireHookBlock", &["TRIPWIRE_HOOK"]),
    ("net/minecraft/world/level/block/TurtleEggBlock", &["TURTLE_EGG"]),
    ("net/minecraft/world/level/block/TwistingVinesBlock", &["TWISTING_VINES"]),
    ("net/minecraft/world/level/block/TwistingVinesPlantBlock", &["TWISTING_VINES_PLANT"]),
    ("net/minecraft/world/level/block/UntintedParticleLeavesBlock", &[
        "AZALEA_LEAVES", "CHERRY_LEAVES", "FLOWERING_AZALEA_LEAVES", "ORANGE_POPLAR_LEAVES",
        "PALE_OAK_LEAVES", "RED_POPLAR_LEAVES", "YELLOW_POPLAR_LEAVES",
    ]),
    ("net/minecraft/world/level/block/VaultBlock", &["VAULT"]),
    ("net/minecraft/world/level/block/VineBlock", &["VINE"]),
    ("net/minecraft/world/level/block/WallBlock", &[
        "ANDESITE_WALL", "BLACKSTONE_WALL", "BRICK_WALL", "CINNABAR_BRICK_WALL", "CINNABAR_WALL",
        "COBBLED_DEEPSLATE_WALL", "COBBLESTONE_WALL", "DEEPSLATE_BRICK_WALL", "DEEPSLATE_TILE_WALL",
        "DIORITE_WALL", "END_STONE_BRICK_WALL", "GRANITE_WALL", "MOSSY_COBBLESTONE_WALL",
        "MOSSY_STONE_BRICK_WALL", "MUD_BRICK_WALL", "NETHER_BRICK_WALL",
        "POLISHED_BLACKSTONE_BRICK_WALL", "POLISHED_BLACKSTONE_WALL", "POLISHED_CINNABAR_WALL",
        "POLISHED_DEEPSLATE_WALL", "POLISHED_SULFUR_WALL", "POLISHED_TUFF_WALL", "PRISMARINE_WALL",
        "RED_NETHER_BRICK_WALL", "RED_SANDSTONE_WALL", "RESIN_BRICK_WALL", "SANDSTONE_WALL",
        "STONE_BRICK_WALL", "SULFUR_BRICK_WALL", "SULFUR_WALL", "TUFF_BRICK_WALL", "TUFF_WALL",
    ]),
    ("net/minecraft/world/level/block/WallHangingSignBlock", &[
        "ACACIA_WALL_HANGING_SIGN", "BAMBOO_WALL_HANGING_SIGN", "BIRCH_WALL_HANGING_SIGN",
        "CHERRY_WALL_HANGING_SIGN", "CRIMSON_WALL_HANGING_SIGN", "DARK_OAK_WALL_HANGING_SIGN",
        "JUNGLE_WALL_HANGING_SIGN", "MANGROVE_WALL_HANGING_SIGN", "OAK_WALL_HANGING_SIGN",
        "PALE_OAK_WALL_HANGING_SIGN", "POPLAR_WALL_HANGING_SIGN", "SPRUCE_WALL_HANGING_SIGN",
        "WARPED_WALL_HANGING_SIGN",
    ]),
    ("net/minecraft/world/level/block/WallSignBlock", &[
        "ACACIA_WALL_SIGN", "BAMBOO_WALL_SIGN", "BIRCH_WALL_SIGN", "CHERRY_WALL_SIGN",
        "CRIMSON_WALL_SIGN", "DARK_OAK_WALL_SIGN", "JUNGLE_WALL_SIGN", "MANGROVE_WALL_SIGN",
        "OAK_WALL_SIGN", "PALE_OAK_WALL_SIGN", "POPLAR_WALL_SIGN", "SPRUCE_WALL_SIGN",
        "WARPED_WALL_SIGN",
    ]),
    ("net/minecraft/world/level/block/WallSkullBlock", &[
        "CREEPER_WALL_HEAD", "DRAGON_WALL_HEAD", "SKELETON_WALL_SKULL", "ZOMBIE_WALL_HEAD",
    ]),
    ("net/minecraft/world/level/block/WallTorchBlock", &[
        "COPPER_WALL_TORCH", "SOUL_WALL_TORCH", "WALL_TORCH",
    ]),
    ("net/minecraft/world/level/block/WebBlock", &["COBWEB"]),
    ("net/minecraft/world/level/block/WeepingVinesBlock", &["WEEPING_VINES"]),
    ("net/minecraft/world/level/block/WeepingVinesPlantBlock", &["WEEPING_VINES_PLANT"]),
    ("net/minecraft/world/level/block/WeightedPressurePlateBlock", &[
        "HEAVY_WEIGHTED_PRESSURE_PLATE", "LIGHT_WEIGHTED_PRESSURE_PLATE",
    ]),
    ("net/minecraft/world/level/block/WetSpongeBlock", &["WET_SPONGE"]),
    ("net/minecraft/world/level/block/WitherRoseBlock", &["WITHER_ROSE"]),
    ("net/minecraft/world/level/block/WitherSkullBlock", &["WITHER_SKELETON_SKULL"]),
    ("net/minecraft/world/level/block/WitherWallSkullBlock", &["WITHER_SKELETON_WALL_SKULL"]),
    ("net/minecraft/world/level/block/piston/MovingPistonBlock", &["MOVING_PISTON"]),
    ("net/minecraft/world/level/block/piston/PistonBaseBlock", &["PISTON", "STICKY_PISTON"]),
    ("net/minecraft/world/level/block/piston/PistonHeadBlock", &["PISTON_HEAD"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_constants_class_is_a_block_class_listed_once() {
        assert!(OTHER_CLASSES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let mut seen = HashSet::new();
        for (class, fields) in EXACT_CLASSES.iter().chain(OTHER_CLASSES) {
            assert!(
                crate::runtime::vanilla_block_state_definers::is_block_class(class),
                "{class}"
            );
            assert!(fields.windows(2).all(|pair| pair[0] < pair[1]), "{class}");
            for field in *fields {
                assert!(seen.insert(*field), "{field}");
                let id = field_id(field).unwrap();
                assert_eq!(id_field(&id), Some(*field));
                assert_eq!(block_class(&id), Some(*class), "{id}");
            }
        }
        assert!(FIELDS.iter().all(|field| seen.contains(field)));
        assert_eq!(seen.len(), FIELDS.len());
        let package = "net/minecraft/world/level/block/";
        for (id, class) in [
            ("minecraft:leaf_litter", "LeafLitterBlock"),
            ("minecraft:grass_block", "GrassBlock"),
            ("minecraft:podzol", "SnowyBlock"),
            ("minecraft:snow", "SnowLayerBlock"),
            ("minecraft:powder_snow", "PowderSnowBlock"),
            ("minecraft:oak_stairs", "StairBlock"),
            ("minecraft:potted_azalea_bush", "FlowerPotBlock"),
            ("minecraft:piston", "piston/PistonBaseBlock"),
        ] {
            assert_eq!(block_class(id), Some(&*format!("{package}{class}")), "{id}");
        }
        for id in ["minecraft:white_wool", "minecraft:white_bed", "demo:stone"] {
            assert_eq!(block_class(id), None, "{id}");
        }
    }

    #[test]
    fn an_exact_class_is_known_or_unknown_never_assumed() {
        for (class, fields) in EXACT_CLASSES {
            assert!(fields.windows(2).all(|pair| pair[0] < pair[1]), "{class}");
            for field in *fields {
                let id = field_id(field).unwrap();
                assert_eq!(exact_class(&id), Some(*class), "{field} is listed once");
            }
        }
        let package = "net/minecraft/world/level/block/";
        for (id, class) in [
            ("minecraft:stone", "Block"),
            ("minecraft:crafting_table", "CraftingTableBlock"),
            ("minecraft:snow", "SnowLayerBlock"),
            ("minecraft:oak_log", "RotatedPillarBlock"),
        ] {
            assert_eq!(exact_class(id), Some(&*format!("{package}{class}")), "{id}");
        }
        for id in ["minecraft:chest", "minecraft:white_wool", "demo:stone"] {
            assert_eq!(exact_class(id), None, "{id}");
        }
    }

    #[test]
    fn a_whole_state_has_exactly_its_blocks_properties() {
        let whole = |id: &str, values: &[(&str, &str)]| {
            let values = values
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect();
            is_whole_state(id, &values)
        };
        for (class, fields) in EXACT_CLASSES {
            for field in *fields {
                let id = field_id(field).unwrap();
                let pillar = class.ends_with("/RotatedPillarBlock");
                for axis in ["x", "y", "z"] {
                    assert_eq!(whole(&id, &[("axis", axis)]), pillar, "{id}");
                }
                let plain = class.ends_with("/Block") || class.ends_with("/CraftingTableBlock");
                assert_eq!(whole(&id, &[]), plain, "{id}");
            }
        }
        let cases: [(&str, &[(&str, &str)], bool); 12] = [
            ("minecraft:grass_block", &[("snowy", "true")], true),
            ("minecraft:grass_block", &[("snowy", "1")], false),
            ("minecraft:snow", &[("layers", "8")], true),
            ("minecraft:snow", &[("layers", "0")], false),
            ("minecraft:birch_log", &[("axis", "w")], false),
            ("minecraft:birch_log", &[("axis", "x, y")], false),
            (
                "minecraft:birch_log",
                &[("axis", "y"), ("lit", "true")],
                false,
            ),
            // No proof of its class: a state listing no property is still the sole one.
            ("minecraft:iron_ore", &[], true),
            ("minecraft:hay_block", &[("axis", "y")], false),
            ("minecraft:white_wool", &[], true),
            ("demo:stone", &[], false),
            ("demo:log", &[("axis", "y")], false),
        ];
        for (id, values, expected) in cases {
            assert_eq!(whole(id, values), expected, "{id} {values:?}");
        }
    }

    #[test]
    fn the_constants_are_sorted_and_name_their_ids() {
        assert!(FIELDS.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(FIELDS.len(), 878);
        assert_eq!(COLLECTION_IDS.lines().count(), 408);
        // No collection id is also a field's id, and each is a registry entry.
        assert!(COLLECTION_IDS.lines().all(|id| {
            !FIELDS
                .iter()
                .any(|field| field_id(field).as_deref() == Some(id))
        }));
        assert!(is_vanilla_id("minecraft:stone"));
        assert!(!is_vanilla_id("minecraft:potted_azalea"));
        assert!(is_vanilla_id("minecraft:white_wool"));
        assert!(is_vanilla_id("minecraft:black_bed"));
        assert!(is_vanilla_id("minecraft:oxidized_copper_bars"));
        assert!(!is_vanilla_id("minecraft:white_wools"));
        assert_eq!(field_id("STONE").as_deref(), Some("minecraft:stone"));
        assert_eq!(
            field_id("POTTED_AZALEA").as_deref(),
            Some("minecraft:potted_azalea_bush")
        );
        assert_eq!(
            field_id("POTTED_FLOWERING_AZALEA").as_deref(),
            Some("minecraft:potted_flowering_azalea_bush")
        );
        // Removed before 26.3: no block.
        assert_eq!(field_id("CHAIN"), None);
        assert_eq!(field_id("stone"), None);
    }
}
