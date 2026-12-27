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

#[cfg(test)]
mod tests {
    use super::*;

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
