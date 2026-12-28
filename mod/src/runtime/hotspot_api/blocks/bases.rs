//! Vanilla block bases a mod block may extend, with what their 26.3
//! constructors and createBlockStateDefinition do, pinned from javap of the
//! real server classes. A base is listed only when its whole constructor
//! chain down to `Block.<init>` was read: the properties it adds (through
//! the static aliases its `<clinit>` copies from BlockStateProperties), the
//! default it registers, and how many registerDefaultState calls it makes
//! (a selected hook on that method intercepts every one).
use super::*;

pub(super) const CHAIN: &str = "net/minecraft/world/level/block/ChainBlock";
pub(super) const DOOR: &str = "net/minecraft/world/level/block/DoorBlock";
pub(super) const SLAB: &str = "net/minecraft/world/level/block/SlabBlock";
pub(super) const STAIR: &str = "net/minecraft/world/level/block/StairBlock";
pub(super) const STAIR_CTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
pub(super) const WALL: &str = "net/minecraft/world/level/block/WallBlock";
pub(super) const SHULKER: &str = "net/minecraft/world/level/block/ShulkerBoxBlock";
pub(super) const STAINED_GLASS: &str = "net/minecraft/world/level/block/StainedGlassBlock";
pub(super) const DOUBLE_PLANT: &str = "net/minecraft/world/level/block/DoublePlantBlock";
pub(super) const VEGETATION: &str = "net/minecraft/world/level/block/VegetationBlock";
pub(super) const LANTERN: &str = "net/minecraft/world/level/block/LanternBlock";
pub(super) const ROTATED_PILLAR: &str = "net/minecraft/world/level/block/RotatedPillarBlock";
const DIRECTIONAL: &str = "net/minecraft/world/level/block/DirectionalBlock";
pub(super) const HORIZONTAL: &str = "net/minecraft/world/level/block/HorizontalDirectionalBlock";
pub(super) const CARPET: &str = "net/minecraft/world/level/block/CarpetBlock";
pub(super) const IRON_BARS: &str = "net/minecraft/world/level/block/IronBarsBlock";
pub(super) const STAINED_PANE: &str = "net/minecraft/world/level/block/StainedGlassPaneBlock";
pub(super) const FENCE_GATE: &str = "net/minecraft/world/level/block/FenceGateBlock";
pub(super) const FENCE_GATE_CTOR: &str = "(Lnet/minecraft/world/level/block/state/properties/WoodType;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
pub(super) const BEEHIVE: &str = "net/minecraft/world/level/block/BeehiveBlock";
pub(super) const PIPE: &str = "net/minecraft/world/level/block/PipeBlock";
pub(super) const VINE: &str = "net/minecraft/world/level/block/VineBlock";
pub(super) const PIPE_CTOR: &str =
    "(FLnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
pub(super) const MULTIFACE: &str = "net/minecraft/world/level/block/MultifaceBlock";
/// Abstract, with only a delegating constructor and `getSpreader` (javap -p -c 26.3).
pub(super) const MULTIFACE_SPREADEABLE: &str =
    "net/minecraft/world/level/block/MultifaceSpreadeableBlock";
/// The BlockStateProperties fields in PipeBlock.PROPERTY_BY_DIRECTION (`<clinit>` 0..81).
pub(super) const PIPE_FIELDS: [&str; 6] = ["NORTH", "EAST", "SOUTH", "WEST", "UP", "DOWN"];
pub(super) const DOOR_CTOR: &str = "(Lnet/minecraft/world/level/block/state/properties/BlockSetType;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
pub(super) const DYED_CTOR: &str = "(Lnet/minecraft/world/item/DyeColor;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
/// BedBlock(DyeColor, Properties), whose state code is all its superclass's.
pub(super) const BED: &str = "net/minecraft/world/level/block/BedBlock";
pub(super) const ABSTRACT_BED: &str = "net/minecraft/world/level/block/AbstractBedBlock";
// ChainBlock's superinterfaces (javap -p): no fields, no <clinit>.
pub(super) const WATERLOGGABLE: &str = "net/minecraft/world/level/block/SimpleWaterloggedBlock";
pub(super) const BUCKET_PICKUP: &str = "net/minecraft/world/level/block/BucketPickup";
pub(super) const LIQUID_CONTAINER: &str = "net/minecraft/world/level/block/LiquidBlockContainer";
// Likewise no fields, <clinit> or superinterfaces (javap -p).
pub(super) const BONEMEALABLE: &str = "net/minecraft/world/level/block/BonemealableBlock";
pub(super) const BOOLEAN: &str =
    "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;";
pub(super) const ENUM: &str = "Lnet/minecraft/world/level/block/state/properties/EnumProperty;";
const INTEGER: &str = "Lnet/minecraft/world/level/block/state/properties/IntegerProperty;";

/// One vanilla base. `properties` are BlockStateProperties field names in the
/// order its createBlockStateDefinition adds them; `default` is what its
/// constructor sets on `stateDefinition.any()` before registering it (every
/// other property keeps its first value); `registers` counts registerDefaultState
/// calls in the constructor chain, `Block.<init>`'s at 61 included.
pub(super) struct Base {
    pub class: &'static str,
    pub properties: &'static [&'static str],
    /// The `getstatic`s its createBlockStateDefinition makes, one per
    /// property, resolved (JVMS 5.4.3.2) to the [`ALIASES`] row that declares
    /// the field, with the classes resolution passes through first.
    pub reads: &'static [(&'static str, &'static str, &'static [&'static str])],
    pub default: &'static [(&'static str, &'static str)],
    pub registers: usize,
}

/// MultifaceBlock.createBlockStateDefinition adds the property of each supported direction, in
/// `Direction.values()` order (0..51), then WATERLOGGED (54..68). Its isFaceSupported is
/// `true` (0..1); [`multiface_calls_inherited`] rules out another.
const MULTIFACE_PROPERTIES: &[&str] = &[
    "DOWN",
    "UP",
    "NORTH",
    "SOUTH",
    "WEST",
    "EAST",
    "WATERLOGGED",
];

/// getFaceProperty (40) reads MultifaceBlock.PROPERTY_BY_DIRECTION, which is PipeBlock's map
/// (`<clinit>` 6..9). PipeBlock.<clinit> 36..81 fills that ImmutableMap from its own six fields.
/// 61 is `getstatic MultifaceBlock.WATERLOGGED`.
const MULTIFACE_READS: &[(&str, &str, &[&str])] = &[
    (PIPE, "DOWN", &[]),
    (PIPE, "UP", &[]),
    (PIPE, "NORTH", &[]),
    (PIPE, "SOUTH", &[]),
    (PIPE, "WEST", &[]),
    (PIPE, "EAST", &[]),
    (MULTIFACE, "WATERLOGGED", &[]),
];

/// getDefaultMultifaceState 0..71: any() with WATERLOGGED=false, then every face false.
const MULTIFACE_DEFAULT: &[(&str, &str)] = &[
    ("DOWN", "false"),
    ("UP", "false"),
    ("NORTH", "false"),
    ("SOUTH", "false"),
    ("WEST", "false"),
    ("EAST", "false"),
    ("WATERLOGGED", "false"),
];

/// The two methods MultifaceBlock's construction calls virtually on the new block: isFaceSupported
/// (createBlockStateDefinition 25, `<init>` 32..114), which picks the properties, and
/// getShapeForEachState (makeShapes 29), which runs after the default is registered. Neither is
/// final, so a mod's own could add fewer faces or register another default. `makeShapes`
/// is private: a method of that name in a subclass is not called.
pub(super) fn multiface_calls_inherited(classes: &[&ClassFile]) -> bool {
    !classes
        .iter()
        .flat_map(|class| &class.methods)
        .any(|m| matches!(&*m.name, "isFaceSupported" | "getShapeForEachState"))
}

/// IronBarsBlock.createBlockStateDefinition 0..35. It declares no field and has no interface, so
/// each `getstatic IronBarsBlock.X` is CrossCollisionBlock's (JVMS 5.4.3.2).
const BARS_PROPERTIES: &[&str] = &["NORTH", "EAST", "WEST", "SOUTH", "WATERLOGGED"];
const BARS_READS: &[(&str, &str, &[&str])] = &[
    (cross_collision::CLASS, "NORTH", &[IRON_BARS]),
    (cross_collision::CLASS, "EAST", &[IRON_BARS]),
    (cross_collision::CLASS, "WEST", &[IRON_BARS]),
    (cross_collision::CLASS, "SOUTH", &[IRON_BARS]),
    (cross_collision::CLASS, "WATERLOGGED", &[IRON_BARS]),
];
const BARS_DEFAULT: &[(&str, &str)] = &[
    ("NORTH", "false"),
    ("EAST", "false"),
    ("WEST", "false"),
    ("SOUTH", "false"),
    ("WATERLOGGED", "false"),
];

const BASES: &[Base] = &[
    // Block.<init> 50..61 registers any().
    Base {
        class: BLOCK_CLASS,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // BaseEntityBlock and HorizontalDirectionalBlock delegate (0..5).
    Base {
        class: ENTITY_BASE,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    Base {
        class: HORIZONTAL,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // AbstractChestBlock(Properties, Supplier) delegates, then stores the
    // Supplier: ChestBlock (offsets 4..22) and EnderChestBlock read
    // stateDefinition only after it.
    Base {
        class: CHEST,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // StainedGlassBlock(DyeColor, Properties) 0..2 calls TransparentBlock, which
    // calls HalfTransparentBlock (0..2), which calls Block (0..2); the only
    // other store is `color` (5..7). None of them declares a definition.
    Base {
        class: STAINED_GLASS,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // PipeBlock(float, Properties) 0..2 calls Block, then stores `shapes` (5..11). It declares
    // no definition; `makeShapes` reads PIPE_FIELDS from every state a subclass defines.
    Base {
        class: PIPE,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // CrossCollisionBlock(float x5, Properties): see [`cross_collision`].
    Base {
        class: cross_collision::CLASS,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // RotatedPillarBlock.createBlockStateDefinition adds AXIS (0..15). Its <init> calls
    // Block (0..2), then 5..22 registers defaultBlockState() with AXIS=y.
    Base {
        class: ROTATED_PILLAR,
        properties: &["AXIS"],
        // getstatic RotatedPillarBlock.AXIS (7).
        reads: &[(ROTATED_PILLAR, "AXIS", &[])],
        default: &[("AXIS", "y")],
        registers: 2,
    },
    // ChainBlock.createBlockStateDefinition adds WATERLOGGED (0..11) and AXIS
    // (14..24). RotatedPillarBlock.<init> 5..22 registers AXIS=y; ChainBlock.<init>
    // 5..41 registers any() with WATERLOGGED=false and AXIS=y.
    Base {
        class: CHAIN,
        properties: &["WATERLOGGED", "AXIS"],
        // getstatic ChainBlock.WATERLOGGED (7) and ChainBlock.AXIS (20); the
        // latter resolves through ChainBlock's fieldless superinterfaces to
        // RotatedPillarBlock.AXIS.
        reads: &[
            (CHAIN, "WATERLOGGED", &[]),
            (
                ROTATED_PILLAR,
                "AXIS",
                &[WATERLOGGABLE, BUCKET_PICKUP, LIQUID_CONTAINER],
            ),
        ],
        default: &[("WATERLOGGED", "false"), ("AXIS", "y")],
        registers: 3,
    },
    // DoorBlock.createBlockStateDefinition adds HALF, FACING, OPEN, HINGE and
    // POWERED (0..35). DoorBlock(BlockSetType, Properties) 17..90 registers any()
    // with FACING=north, OPEN=false, HINGE=left, POWERED=false, HALF=lower.
    Base {
        class: DOOR,
        properties: &[
            "DOUBLE_BLOCK_HALF",
            "HORIZONTAL_FACING",
            "OPEN",
            "DOOR_HINGE",
            "POWERED",
        ],
        // getstatic DoorBlock.HALF, FACING, OPEN, HINGE, POWERED (7..31).
        reads: &[
            (DOOR, "HALF", &[]),
            (DOOR, "FACING", &[]),
            (DOOR, "OPEN", &[]),
            (DOOR, "HINGE", &[]),
            (DOOR, "POWERED", &[]),
        ],
        default: &[
            ("HORIZONTAL_FACING", "north"),
            ("OPEN", "false"),
            ("DOOR_HINGE", "left"),
            ("POWERED", "false"),
            ("DOUBLE_BLOCK_HALF", "lower"),
        ],
        registers: 2,
    },
    // SlabBlock.createBlockStateDefinition adds TYPE and WATERLOGGED (0..17).
    // SlabBlock(Properties) 0..2 calls Block, then 5..35 registers
    // defaultBlockState(), which is any(), with TYPE=bottom and WATERLOGGED=false.
    Base {
        class: SLAB,
        properties: &["SLAB_TYPE", "WATERLOGGED"],
        // getstatic SlabBlock.TYPE (7) and WATERLOGGED (13).
        reads: &[(SLAB, "TYPE", &[]), (SLAB, "WATERLOGGED", &[])],
        default: &[("SLAB_TYPE", "bottom"), ("WATERLOGGED", "false")],
        registers: 2,
    },
    // StairBlock.createBlockStateDefinition adds FACING, HALF, SHAPE and WATERLOGGED (0..29).
    // StairBlock(BlockState, Properties) 0..2 calls Block, then 5..65 registers any() with
    // FACING=north, HALF=bottom, SHAPE=straight and WATERLOGGED=false. The rest stores the
    // state and its block (68..78).
    Base {
        class: STAIR,
        properties: &["HORIZONTAL_FACING", "HALF", "STAIRS_SHAPE", "WATERLOGGED"],
        // getstatic StairBlock.FACING (7), HALF (13), SHAPE (19), WATERLOGGED (25).
        reads: &[
            (STAIR, "FACING", &[]),
            (STAIR, "HALF", &[]),
            (STAIR, "SHAPE", &[]),
            (STAIR, "WATERLOGGED", &[]),
        ],
        default: &[
            ("HORIZONTAL_FACING", "north"),
            ("HALF", "bottom"),
            ("STAIRS_SHAPE", "straight"),
            ("WATERLOGGED", "false"),
        ],
        registers: 2,
    },
    // WallBlock.createBlockStateDefinition adds UP, NORTH, EAST, WEST, SOUTH and
    // WATERLOGGED. WallBlock(Properties) 0..2 calls Block, then 5..90 registers
    // any() with UP=true, the four sides none and WATERLOGGED=false. The rest makes
    // its two shape functions (99, 111).
    Base {
        class: WALL,
        properties: &[
            "UP",
            "NORTH_WALL",
            "EAST_WALL",
            "WEST_WALL",
            "SOUTH_WALL",
            "WATERLOGGED",
        ],
        // getstatic of WallBlock's own six (8, 14, 20, 26, 32, 38).
        reads: &[
            (WALL, "UP", &[]),
            (WALL, "NORTH", &[]),
            (WALL, "EAST", &[]),
            (WALL, "WEST", &[]),
            (WALL, "SOUTH", &[]),
            (WALL, "WATERLOGGED", &[]),
        ],
        default: &[
            ("UP", "true"),
            ("NORTH_WALL", "none"),
            ("EAST_WALL", "none"),
            ("WEST_WALL", "none"),
            ("SOUTH_WALL", "none"),
            ("WATERLOGGED", "false"),
        ],
        registers: 2,
    },
    // ShulkerBoxBlock.createBlockStateDefinition adds FACING (0..11).
    // ShulkerBoxBlock(DyeColor, Properties) 0..2 calls BaseEntityBlock, stores
    // `color`, then 10..33 registers any() with FACING=up.
    Base {
        class: SHULKER,
        properties: &["FACING"],
        // getstatic ShulkerBoxBlock.FACING (7).
        reads: &[(SHULKER, "FACING", &[])],
        default: &[("FACING", "up")],
        registers: 2,
    },
    // VegetationBlock.<init> only calls Block (0..2). It has no field, <clinit>,
    // interface or createBlockStateDefinition (javap -p -c 26.3).
    Base {
        class: VEGETATION,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // DoublePlantBlock.createBlockStateDefinition adds HALF (0..14). Its
    // <init> calls VegetationBlock (0..2), which only calls Block (0..2),
    // then registers any() with HALF=lower (5..28).
    Base {
        class: DOUBLE_PLANT,
        properties: &["DOUBLE_BLOCK_HALF"],
        // getstatic DoublePlantBlock.HALF (7).
        reads: &[(DOUBLE_PLANT, "HALF", &[])],
        default: &[("DOUBLE_BLOCK_HALF", "lower")],
        registers: 2,
    },
    // LanternBlock.createBlockStateDefinition adds HANGING and WATERLOGGED
    // (0..17). Its <init> calls Block (0..2), then 5..42 registers any() with
    // HANGING=false and WATERLOGGED=false.
    Base {
        class: LANTERN,
        properties: &["HANGING", "WATERLOGGED"],
        // getstatic LanternBlock.HANGING (7) and WATERLOGGED (13).
        reads: &[(LANTERN, "HANGING", &[]), (LANTERN, "WATERLOGGED", &[])],
        default: &[("HANGING", "false"), ("WATERLOGGED", "false")],
        registers: 2,
    },
    // BedBlock(DyeColor, Properties) 0..2 calls AbstractBedBlock, then stores
    // `color` (5..7). It declares no definition and has no interface.
    // AbstractBedBlock.createBlockStateDefinition adds FACING, PART and OCCUPIED
    // (0..23). Its <init> calls HorizontalDirectionalBlock (0..2), which only
    // calls Block, then 5..41 registers any() with PART=foot and OCCUPIED=false.
    Base {
        class: BED,
        properties: &["HORIZONTAL_FACING", "BED_PART", "OCCUPIED"],
        // getstatic AbstractBedBlock.FACING (7), PART (13), OCCUPIED (19).
        reads: &[
            (ABSTRACT_BED, "FACING", &[]),
            (ABSTRACT_BED, "PART", &[]),
            (ABSTRACT_BED, "OCCUPIED", &[]),
        ],
        default: &[("BED_PART", "foot"), ("OCCUPIED", "false")],
        registers: 2,
    },
    // CarpetBlock.<init> only calls Block (0..2). It declares no definition.
    Base {
        class: CARPET,
        properties: &[],
        reads: &[],
        default: &[],
        registers: 1,
    },
    // IronBarsBlock.<init> 0..10 calls CrossCollisionBlock, which calls Block and makes shapes,
    // then 13..89 registers any() with its five properties false.
    Base {
        class: IRON_BARS,
        properties: BARS_PROPERTIES,
        reads: BARS_READS,
        default: BARS_DEFAULT,
        registers: 2,
    },
    // StainedGlassPaneBlock(DyeColor, Properties) 0..2 calls IronBarsBlock, stores `color`
    // (5..7), then 10..86 registers the same default again. It declares no definition.
    Base {
        class: STAINED_PANE,
        properties: BARS_PROPERTIES,
        reads: BARS_READS,
        default: BARS_DEFAULT,
        registers: 3,
    },
    // FenceGateBlock.createBlockStateDefinition adds FACING, OPEN, POWERED and IN_WALL (0..29).
    // FenceGateBlock(WoodType, Properties) 0..9 calls HorizontalDirectionalBlock, which only
    // calls Block, stores `type`, then 17..67 registers any() with the three flags false.
    Base {
        class: FENCE_GATE,
        properties: &["HORIZONTAL_FACING", "OPEN", "POWERED", "IN_WALL"],
        // getstatic FenceGateBlock.FACING (7), the superclass's, OPEN (13), POWERED (19) and
        // IN_WALL (25).
        reads: &[
            (FENCE_GATE, "FACING", &[]),
            (FENCE_GATE, "OPEN", &[]),
            (FENCE_GATE, "POWERED", &[]),
            (FENCE_GATE, "IN_WALL", &[]),
        ],
        default: &[
            ("OPEN", "false"),
            ("POWERED", "false"),
            ("IN_WALL", "false"),
        ],
        registers: 2,
    },
    // MultifaceBlock.<init> 0..2 calls Block, then 5..13 registers
    // getDefaultMultifaceState(stateDefinition). The rest stores its shapes and
    // three flags.
    Base {
        class: MULTIFACE,
        properties: MULTIFACE_PROPERTIES,
        reads: MULTIFACE_READS,
        default: MULTIFACE_DEFAULT,
        registers: 2,
    },
    // MultifaceSpreadeableBlock.<init> only calls MultifaceBlock (0..2). It has no
    // field, <clinit>, interface or createBlockStateDefinition.
    Base {
        class: MULTIFACE_SPREADEABLE,
        properties: MULTIFACE_PROPERTIES,
        reads: MULTIFACE_READS,
        default: MULTIFACE_DEFAULT,
        registers: 2,
    },
];

pub(super) fn base(class: &str) -> Option<&'static Base> {
    BASES.iter().find(|b| b.class == class)
}

/// Classes verified against the 26.3 game jar. A scan of all 11,383
/// classes found 149 callers of registerDefaultState, all constructors, and
/// no method handles to it. Restrict this evidence to the reviewed vanilla
/// bases and ancestors, including ones missing from vanilla_host_methods.
/// The caller rules out jar replacements. Mixins are judged separately.
pub(super) fn registers_only_in_constructors(class: &str) -> bool {
    matches!(
        class,
        ENTITY_BASE
            | HORIZONTAL
            | BED
            | ABSTRACT_BED
            | CHEST
            | STAINED_GLASS
            | PIPE
            | cross_collision::CLASS
            | CHAIN
            | DOOR
            | SLAB
            | STAIR
            | WALL
            | SHULKER
            | DOUBLE_PLANT
            | VEGETATION
            | LANTERN
            | MULTIFACE
            | MULTIFACE_SPREADEABLE
            | VINE
            | TURTLE_EGG
            | FENCE
            | ROTATED_PILLAR
            | CARPET
            | IRON_BARS
            | STAINED_PANE
            | FENCE_GATE
            | "net/minecraft/world/level/block/HalfTransparentBlock"
            | "net/minecraft/world/level/block/TransparentBlock"
    )
}

/// Static aliases of BlockStateProperties fields on these bases, each read
/// from the declaring class's `<clinit>`: (owner, field, descriptor, source
/// owner it copies, source field). A source on another vanilla block class
/// resolves through [`StdHost::block_property_alias`].
const ALIASES: &[(&str, &str, &str, &str, &str)] = &[
    // ChainBlock.<clinit> 0..3.
    (CHAIN, "WATERLOGGED", BOOLEAN, PROPERTIES, "WATERLOGGED"),
    // RotatedPillarBlock.<clinit> 0..3.
    (ROTATED_PILLAR, "AXIS", ENUM, PROPERTIES, "AXIS"),
    // DoorBlock.<clinit> 0..27.
    (DOOR, "FACING", ENUM, HORIZONTAL, "FACING"),
    (DOOR, "HALF", ENUM, PROPERTIES, "DOUBLE_BLOCK_HALF"),
    (DOOR, "HINGE", ENUM, PROPERTIES, "DOOR_HINGE"),
    (DOOR, "OPEN", BOOLEAN, PROPERTIES, "OPEN"),
    (DOOR, "POWERED", BOOLEAN, PROPERTIES, "POWERED"),
    // SlabBlock.<clinit> 0..9.
    (SLAB, "TYPE", ENUM, PROPERTIES, "SLAB_TYPE"),
    (SLAB, "WATERLOGGED", BOOLEAN, PROPERTIES, "WATERLOGGED"),
    // StairBlock.<clinit> 0..21.
    (STAIR, "FACING", ENUM, HORIZONTAL, "FACING"),
    (STAIR, "HALF", ENUM, PROPERTIES, "HALF"),
    (STAIR, "SHAPE", ENUM, PROPERTIES, "STAIRS_SHAPE"),
    (STAIR, "WATERLOGGED", BOOLEAN, PROPERTIES, "WATERLOGGED"),
    // WallBlock.<clinit> 0..27 and 66..69. `StdHost::block_property_alias` answers these
    // reads first; the rows give [`fields`] the same descriptors.
    (WALL, "UP", BOOLEAN, PROPERTIES, "UP"),
    (WALL, "NORTH", ENUM, PROPERTIES, "NORTH_WALL"),
    (WALL, "EAST", ENUM, PROPERTIES, "EAST_WALL"),
    (WALL, "WEST", ENUM, PROPERTIES, "WEST_WALL"),
    (WALL, "SOUTH", ENUM, PROPERTIES, "SOUTH_WALL"),
    (WALL, "WATERLOGGED", BOOLEAN, PROPERTIES, "WATERLOGGED"),
    // CrossCollisionBlock.<clinit> 0..27. `StdHost::block_property_alias` answers these reads
    // first; the rows give [`fields`] the same descriptors.
    (cross_collision::CLASS, "NORTH", BOOLEAN, PIPE, "NORTH"),
    (cross_collision::CLASS, "EAST", BOOLEAN, PIPE, "EAST"),
    (cross_collision::CLASS, "SOUTH", BOOLEAN, PIPE, "SOUTH"),
    (cross_collision::CLASS, "WEST", BOOLEAN, PIPE, "WEST"),
    (
        cross_collision::CLASS,
        "WATERLOGGED",
        BOOLEAN,
        PROPERTIES,
        "WATERLOGGED",
    ),
    // FenceGateBlock.<clinit> 0..15. FACING is HorizontalDirectionalBlock's.
    (FENCE_GATE, "FACING", ENUM, HORIZONTAL, "FACING"),
    (FENCE_GATE, "OPEN", BOOLEAN, PROPERTIES, "OPEN"),
    (FENCE_GATE, "POWERED", BOOLEAN, PROPERTIES, "POWERED"),
    (FENCE_GATE, "IN_WALL", BOOLEAN, PROPERTIES, "IN_WALL"),
    // DirectionalBlock.<clinit> 0..3, ShulkerBoxBlock.<clinit> 14..17.
    (DIRECTIONAL, "FACING", ENUM, PROPERTIES, "FACING"),
    (SHULKER, "FACING", ENUM, DIRECTIONAL, "FACING"),
    // DoublePlantBlock.<clinit> 0..3.
    (DOUBLE_PLANT, "HALF", ENUM, PROPERTIES, "DOUBLE_BLOCK_HALF"),
    // LanternBlock.<clinit> 0..9.
    (LANTERN, "HANGING", BOOLEAN, PROPERTIES, "HANGING"),
    (LANTERN, "WATERLOGGED", BOOLEAN, PROPERTIES, "WATERLOGGED"),
    // AbstractBedBlock.<clinit> 0..9. It declares no FACING, nor BedBlock any of
    // the three, and neither has an interface: resolution goes on to the
    // superclass (JVMS 5.4.3.2), so a Mixin on a class it passes counts too.
    (ABSTRACT_BED, "PART", ENUM, PROPERTIES, "BED_PART"),
    (ABSTRACT_BED, "OCCUPIED", BOOLEAN, PROPERTIES, "OCCUPIED"),
    (ABSTRACT_BED, "FACING", ENUM, HORIZONTAL, "FACING"),
    (BED, "PART", ENUM, ABSTRACT_BED, "PART"),
    (BED, "OCCUPIED", BOOLEAN, ABSTRACT_BED, "OCCUPIED"),
    (BED, "FACING", ENUM, ABSTRACT_BED, "FACING"),
    // PipeBlock.<clinit> 0..33.
    (PIPE, "NORTH", BOOLEAN, PROPERTIES, "NORTH"),
    (PIPE, "EAST", BOOLEAN, PROPERTIES, "EAST"),
    (PIPE, "SOUTH", BOOLEAN, PROPERTIES, "SOUTH"),
    (PIPE, "WEST", BOOLEAN, PROPERTIES, "WEST"),
    (PIPE, "UP", BOOLEAN, PROPERTIES, "UP"),
    (PIPE, "DOWN", BOOLEAN, PROPERTIES, "DOWN"),
    // MultifaceBlock.<clinit> 0..3. MultifaceSpreadeableBlock declares no field and
    // has no interface, so its WATERLOGGED is the superclass's (JVMS 5.4.3.2).
    (MULTIFACE, "WATERLOGGED", BOOLEAN, PROPERTIES, "WATERLOGGED"),
    (
        MULTIFACE_SPREADEABLE,
        "WATERLOGGED",
        BOOLEAN,
        MULTIFACE,
        "WATERLOGGED",
    ),
    // VineBlock.<clinit> 0..27. It extends Block and declares no DOWN.
    (VINE, "UP", BOOLEAN, PIPE, "UP"),
    (VINE, "NORTH", BOOLEAN, PIPE, "NORTH"),
    (VINE, "EAST", BOOLEAN, PIPE, "EAST"),
    (VINE, "SOUTH", BOOLEAN, PIPE, "SOUTH"),
    (VINE, "WEST", BOOLEAN, PIPE, "WEST"),
    // BeehiveBlock.<clinit> 6..9. Its FACING is not answered here.
    (BEEHIVE, "HONEY_LEVEL", INTEGER, PROPERTIES, "LEVEL_HONEY"),
];

/// The captured BlockStateProperties value a base's static alias holds, under
/// the same conditions as [`StdHost::block_property_alias`]: the exact typed
/// descriptor, Fabric game classes, and neither the alias's owner, the class
/// it copies, nor BlockStateProperties replaced by a jar or targeted by a
/// selected Mixin configuration.
pub(super) fn alias(host: &StdHost, mixed: Mixed<'_>, field: &MethodRef) -> Option<Value> {
    if let Some(value) = host.block_property_alias(field) {
        // The host table checks these classes against the pack map only,
        // which the configured CLI launch leaves empty.
        return [field.owner.as_str(), PROPERTIES]
            .iter()
            .chain(host_alias_path(field))
            .all(|&class| !mixed(class))
            .then_some(value);
    }
    let &(owner, _, descriptor, source, name) = ALIASES
        .iter()
        .find(|row| row.0 == field.owner && row.1 == field.name)?;
    if field.descriptor != descriptor
        || host.is_neoforge_game_classes()
        || [owner, source, PROPERTIES]
            .iter()
            .any(|&class| host.linked_classes.contains_key(class) || mixed(class))
    {
        return None;
    }
    if source != PROPERTIES {
        return alias(
            host,
            mixed,
            &MethodRef {
                owner: source.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
        );
    }
    let class = StdHost::typed_property_class(name)?;
    (descriptor == format!("L{class};"))
        .then(|| Value::Host(HostRef::new(HostKind::BlockStateProperty, name)))
}

/// The vanilla classes a [`StdHost::block_property_alias`] value passes
/// through between the read's owner and BlockStateProperties (javap -p -c
/// 26.3). FenceBlock declares no fields or interfaces, so getstatic resolves
/// its five to CrossCollisionBlock's own (JVMS 5.4.3.2), whose `<clinit>`
/// copies the four cardinal ones from PipeBlock; PipeBlock's copies them
/// from BlockStateProperties. A Mixin on any of them can change the value.
fn host_alias_path(field: &MethodRef) -> &'static [&'static str] {
    const FENCE: &str = "net/minecraft/world/level/block/FenceBlock";
    const CROSS: &str = "net/minecraft/world/level/block/CrossCollisionBlock";
    let cardinal = matches!(field.name.as_str(), "NORTH" | "EAST" | "SOUTH" | "WEST");
    match field.owner.as_str() {
        FENCE if cardinal => &[CROSS, PIPE],
        FENCE => &[CROSS],
        CROSS if cardinal => &[PIPE],
        _ => &[],
    }
}

/// What each game class a property source may name runs of itself from its
/// `<clinit>` (javap -c -p -v of the 26.3 server classes, JDK 25): the
/// `invokedynamic` lambdas it creates and own methods it invokes. None of
/// these constructs its own class there.
pub(super) const CLINIT_REACH: &[(&str, &[(&str, &str)])] = &[
    (
        PROPERTIES,
        &[
            ("lambda$static$0", "(Lnet/minecraft/core/Direction;)Z"),
            (
                "lambda$static$1",
                "(Lnet/minecraft/world/level/block/state/properties/RailShape;)Z",
            ),
        ],
    ),
    (
        "net/minecraft/world/level/block/CrossCollisionBlock",
        &[("lambda$static$0", "(Ljava/util/Map$Entry;)Z")],
    ),
    // No `<clinit>` and no static field of its own (javap -p, w1220-p1b):
    // FenceBlock.NORTH and the rest resolve to CrossCollisionBlock's.
    ("net/minecraft/world/level/block/FenceBlock", &[]),
    (PIPE, &[]),
    // Two getstatics, `Direction.values()` and three putstatics.
    (MULTIFACE, &[]),
    // No `<clinit>`.
    (MULTIFACE_SPREADEABLE, &[]),
    // 30..64 filters PipeBlock's map into PROPERTY_BY_DIRECTION.
    (VINE, &[("lambda$static$0", "(Ljava/util/Map$Entry;)Z")]),
    ("net/minecraft/world/level/block/BaseEntityBlock", &[]),
    ("net/minecraft/world/level/block/AbstractChestBlock", &[]),
    ("net/minecraft/world/level/block/EntityBlock", &[]),
    (CHAIN, &[]),
    (ROTATED_PILLAR, &[]),
    (DOOR, &[]),
    // Its two shapes are `Block.column` (12..37).
    (SLAB, &[]),
    // Its shapes are `Block.column`, `Block.box` and `Shapes` methods (24..153).
    (STAIR, &[]),
    // Its maps and test shapes come from Maps, Direction, Block and Shapes methods only.
    (WALL, &[]),
    // Its shape is `Block.column` (0..5).
    (CARPET, &[]),
    // No `<clinit>`.
    (IRON_BARS, &[]),
    (STAINED_PANE, &[]),
    // Its shapes come from Block, Shapes, Util and VoxelShape methods and two lambdas.
    (
        FENCE_GATE,
        &[
            (
                "lambda$static$0",
                "(Lnet/minecraft/world/phys/shapes/VoxelShape;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            ),
            (
                "lambda$static$1",
                "(Lnet/minecraft/world/phys/shapes/VoxelShape;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            ),
        ],
    ),
    (HORIZONTAL, &[]),
    (DIRECTIONAL, &[]),
    (SHULKER, &[]),
    (STAINED_GLASS, &[]),
    (WATERLOGGABLE, &[]),
    (BUCKET_PICKUP, &[]),
    (LIQUID_CONTAINER, &[]),
    // One getstatic and one putstatic; it runs nothing of its own.
    (DOUBLE_PLANT, &[]),
    // Its shapes come from Block.column, Shapes and VoxelShape methods only.
    (LANTERN, &[]),
    // Copies HATCH and EGGS (0..9); its shapes are `Block.box` and `Block.column`.
    (TURTLE_EGG, &[]),
    (BONEMEALABLE, &[]),
    // Two getstatics and two putstatics; it runs nothing of its own.
    (ABSTRACT_BED, &[]),
    // `SHAPES` through Util.make: its lambda calls only Block and Shapes methods.
    (BED, &[("lambda$static$0", "()Ljava/util/Map;")]),
];

/// The classes `BlockStateProperties.<clinit>` builds its values from
/// (javap -c -p 26.3: every `ldc` class, `getstatic` owner and
/// `invokestatic` owner other than BlockStateProperties and the property
/// classes). EnumProperty.create takes each enum's values through
/// `Class.getEnumConstants` (its `values()`) and names each with
/// `StringRepresentable.getSerializedName`; HORIZONTAL_FACING filters
/// Direction with `Direction$Plane.test`, which calls `Direction.getAxis`
/// and `Direction$Axis.getPlane`; ROTATION_16's bound is
/// `RotationSegment.getMaxSegmentIndex()`. A Mixin on one of these can change
/// what a captured property holds (review R-P2-2).
pub(super) const PROPERTY_VALUE_CLASSES: &[&str] = &[
    "net/minecraft/core/Direction",
    "net/minecraft/core/Direction$Axis",
    "net/minecraft/core/Direction$Plane",
    "net/minecraft/core/FrontAndTop",
    "net/minecraft/world/level/block/CopperGolemStatueBlock$Pose",
    "net/minecraft/world/level/block/entity/trialspawner/TrialSpawnerState",
    "net/minecraft/world/level/block/entity/vault/VaultState",
    "net/minecraft/world/level/block/state/properties/AttachFace",
    "net/minecraft/world/level/block/state/properties/BambooLeaves",
    "net/minecraft/world/level/block/state/properties/BedPart",
    "net/minecraft/world/level/block/state/properties/BellAttachType",
    "net/minecraft/world/level/block/state/properties/ChestType",
    "net/minecraft/world/level/block/state/properties/ComparatorMode",
    "net/minecraft/world/level/block/state/properties/CreakingHeartState",
    "net/minecraft/world/level/block/state/properties/DoorHingeSide",
    "net/minecraft/world/level/block/state/properties/DoubleBlockHalf",
    "net/minecraft/world/level/block/state/properties/Half",
    "net/minecraft/world/level/block/state/properties/NoteBlockInstrument",
    "net/minecraft/world/level/block/state/properties/PistonType",
    "net/minecraft/world/level/block/state/properties/PotentSulfurState",
    "net/minecraft/world/level/block/state/properties/RailShape",
    "net/minecraft/world/level/block/state/properties/RedstoneSide",
    "net/minecraft/world/level/block/state/properties/RotationSegment",
    "net/minecraft/world/level/block/state/properties/SculkSensorPhase",
    "net/minecraft/world/level/block/state/properties/SideChainPart",
    "net/minecraft/world/level/block/state/properties/SlabType",
    "net/minecraft/world/level/block/state/properties/SpeleothemThickness",
    "net/minecraft/world/level/block/state/properties/StairsShape",
    "net/minecraft/world/level/block/state/properties/StructureMode",
    "net/minecraft/world/level/block/state/properties/TestBlockMode",
    "net/minecraft/world/level/block/state/properties/Tilt",
    "net/minecraft/world/level/block/state/properties/WallSide",
];

/// The methods of [`PROPERTY_VALUE_CLASSES`] that building the properties
/// runs (the javap facts above), and the initializers that make the values.
pub(super) const PROPERTY_VALUE_METHODS: &[&str] = &[
    "$values",
    "values",
    "getSerializedName",
    "test",
    "getAxis",
    "getPlane",
    "getMaxSegmentIndex",
    "<clinit>",
    "<init>",
];

pub(super) const VEC3I: &str = "net/minecraft/core/Vec3i";

/// The bytecode part of the proof. Summaries alone lose throws, the receiver
/// of a call, and whether an alleged added field is renamed on collision.
/// Kept separately so the launch can compute it while it has the class.
pub(super) fn property_code_kept(
    summary: &crate::runtime::mixin_handlers::MixinSummary,
    file: &ClassFile,
) -> bool {
    use crate::runtime::mixin_handlers::{Owner, Role};
    if !file.meta.reparsable || file.name != summary.mixin {
        return false;
    }
    summary.members.iter().all(|member| {
        let cache = matches!(member.role, Role::Injector(_))
            && member.selectors.iter().any(|s| s.may_select("<init>"));
        let method = || file.method(&member.name, &member.descriptor);
        if cache {
            return summary.targets == ["net/minecraft/core/Direction"]
                && method()
                    .and_then(|m| initializers::direction_cache(file, m))
                    .is_some();
        }
        if matches!(member.role, Role::Initializer | Role::StaticInitializer) {
            return method()
                .and_then(|m| initializers::constant(file, m))
                .is_some();
        }
        let own = |f: &crate::runtime::mixin_handlers::FieldKey| {
            f.owner != Owner::Target || initializers::unique(file, &f.name, &f.descriptor)
        };
        member.effects.writes.iter().all(own)
            && (!member.effects.array_stores || member.effects.reads.iter().all(own))
    })
}

/// Whether a selected Mixin on a [`PROPERTY_VALUE_CLASSES`] class leaves the
/// values BlockStateProperties builds as the game's own: a readable summary
/// with no `@Mutable` and no accessor setter; no handler, overwrite or merged
/// method that may select one of [`PROPERTY_VALUE_METHODS`] (an unresolved
/// selector may), except a non-cancellable `RETURN`/`TAIL` `@Inject` on
/// `<init>` that caches pure `Vec3i` getter values into the Mixin's own added
/// fields (lithium's `fast_blockpos/DirectionMixin`); its own initializers
/// bounded with only literal stores ([`property_code_kept`]); and no member storing a field of the target
/// (other than one the Mixin adds) or an array element read from one. A
/// Lithium-style overwrite of an unrelated method (`getOpposite`) keeps them.
pub(super) fn keeps_property_values(
    summary: &crate::runtime::mixin_handlers::MixinSummary,
    method_exact: &dyn Fn(&str, &str, &str) -> bool,
) -> bool {
    use crate::runtime::mixin_handlers::{FieldKey, Owner, Point, Role, Selector};
    if summary.opaque.is_some() || !summary.mutable.is_empty() {
        return false;
    }
    let target_field = |field: &FieldKey| match &field.owner {
        Owner::Target => !summary
            .added_fields
            .iter()
            .any(|(name, desc)| *name == field.name && *desc == field.descriptor),
        Owner::Class(owner) => summary.targets.contains(owner),
    };
    let safe_init_cache = |member: &crate::runtime::mixin_handlers::MemberSummary| {
        let Role::Injector(kind) = &member.role else {
            return false;
        };
        let effects = &member.effects;
        crate::runtime::game_mixin_gate::plain_inject(member, kind)
            && !member.selectors.is_empty()
            && member
                .selectors
                .iter()
                .all(|s| matches!(s, Selector::Exact { name, .. } if name == "<init>"))
            && !member.points.is_empty()
            && member
                .points
                .iter()
                .all(|p| matches!(p, Point::Return | Point::Tail))
            && initializers::bounded(effects)
            && effects
                .writes
                .iter()
                .all(|f| matches!(&f.owner, Owner::Target) && !target_field(f))
            && effects.calls.iter().all(|call| {
                // javap 26.3: `Vec3i.getX/getY/getZ()I` are pure field reads;
                // lithium's `math/fast_blockpos/DirectionMixin` caches them in
                // its own added fields at `Direction.<init>` RETURN.
                matches!(
                    (&call.owner, call.name.as_str(), call.descriptor.as_str()),
                    (Owner::Class(owner), "getX" | "getY" | "getZ", "()I")
                        if owner == VEC3I && call.opcode == 0xb6
                            && method_exact(owner, &call.name, &call.descriptor)
                )
            })
    };
    summary.members.iter().all(|member| {
        let effects = &member.effects;
        if effects.cut
            || effects.writes.iter().any(target_field)
            || (effects.array_stores && effects.reads.iter().any(target_field))
        {
            return false;
        }
        match member.role {
            Role::Shadow | Role::Invoker => true,
            Role::Accessor => !member.descriptor.ends_with(")V"),
            // Named for where they are merged: judged by their bodies.
            Role::Initializer | Role::StaticInitializer => initializers::bounded(effects)
                && effects
                    .writes
                    .iter()
                    .all(|f| f.owner == Owner::Target && !target_field(f))
                && effects.calls.iter().all(|c| {
                    member.role == Role::Initializer
                        && c.opcode == 0xb7
                        && c.name == "<init>"
                        && matches!(&c.owner, Owner::Class(owner) if owner == "java/lang/Object")
                }),
            _ => {
                safe_init_cache(member)
                    || !member.selectors.iter().any(|selector| {
                        PROPERTY_VALUE_METHODS
                            .iter()
                            .any(|name| selector.may_select(name))
                    })
            }
        }
    })
}

/// The pinned [`CLINIT_REACH`] fact for `class`, if any.
pub(super) fn clinit_reach(class: &str) -> Option<crate::runtime::mixin_handlers::ClinitReach> {
    CLINIT_REACH
        .iter()
        .find(|(name, _)| *name == class)
        .map(|(_, methods)| crate::runtime::mixin_handlers::ClinitReach::pinned(methods, false))
}

/// The base's own properties as captured sources, in declaration order.
/// Each is the value of the `getstatic` the base's own
/// createBlockStateDefinition makes, followed through [`alias`] exactly as
/// a mod's read would be: every class on the way (the base, the classes a
/// static is copied from such as HorizontalDirectionalBlock for DoorBlock,
/// the interfaces resolution passes, and BlockStateProperties) must be
/// neither replaced by a jar nor mixed.
pub(super) fn fields(host: &StdHost, mixed: Mixed<'_>, base: &Base) -> Option<Vec<PropertySource>> {
    if base.reads.len() != base.properties.len()
        || (!base.properties.is_empty()
            && (host.is_neoforge_game_classes()
                || [base.class, PROPERTIES]
                    .iter()
                    .any(|&c| host.linked_classes.contains_key(c) || mixed(c))))
    {
        return None;
    }
    base.properties
        .iter()
        .zip(base.reads)
        .map(|(&name, &(owner, field, via))| {
            StdHost::typed_property_class(name)?;
            if via
                .iter()
                .any(|&c| host.linked_classes.contains_key(c) || mixed(c))
            {
                return None;
            }
            let &(_, _, descriptor, _, _) = ALIASES
                .iter()
                .find(|row| row.0 == owner && row.1 == field)?;
            let read = MethodRef {
                owner: owner.into(),
                name: field.into(),
                descriptor: descriptor.into(),
            };
            let value = alias(host, mixed, &read)?;
            let expected = Value::Host(HostRef::new(HostKind::BlockStateProperty, name));
            (value == expected).then_some(PropertySource::Captured(value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::runtime::mixin_handlers::{Effects, MemberSummary, MixinSummary, Point, Role, Selector};

    /// A handler whose closure was cut short may store to the target past the
    /// cap, so the class's values are not kept on the stores it names.
    #[test]
    fn a_cut_closure_keeps_no_property_value() {
        let summary = |cut: bool| MixinSummary {
            mixin: "demo/M".into(),
            targets: vec!["net/minecraft/T".into()],
            interfaces: Vec::new(),
            added_fields: Vec::new(),
            mutable: Vec::new(),
            members: vec![MemberSummary {
                name: "h".into(),
                descriptor: "()V".into(),
                access: 0,
                role: Role::Injector("Inject".into()),
                selectors: vec![Selector::Exact {
                    name: "tick".into(),
                    descriptor: None,
                }],
                points: vec![Point::Head],
                cancellable: false,
                effects: Effects {
                    reflection: ["java/lang/Class#getDeclaredField".to_owned()].into(),
                    cut,
                    ..Effects::default()
                },
            }],
            opaque: None,
        };
        assert!(super::keeps_property_values(&summary(false), &|_, _, _| {
            true
        }));
        assert!(!super::keeps_property_values(&summary(true), &|_, _, _| {
            true
        }));
    }

    #[test]
    fn init_return_cache_keeps_property_values_only_when_pure() {
        use crate::runtime::mixin_handlers::{CallKey, FieldKey, Owner};
        let mk =
            |point: Point, cancellable: bool, call_name: &str, writes_own: bool| MixinSummary {
                mixin: "demo/DirectionMixin".into(),
                targets: vec!["net/minecraft/core/Direction".into()],
                interfaces: Vec::new(),
                added_fields: vec![("offsetX".into(), "I".into())],
                mutable: Vec::new(),
                members: vec![MemberSummary {
                    name: "reinit".into(),
                    descriptor: "()V".into(),
                    access: 0,
                    role: Role::Injector("Inject".into()),
                    selectors: vec![Selector::Exact {
                        name: "<init>".into(),
                        descriptor: None,
                    }],
                    points: vec![point],
                    cancellable,
                    effects: Effects {
                        writes: [FieldKey {
                            owner: Owner::Target,
                            name: if writes_own { "offsetX" } else { "name" }.into(),
                            descriptor: "I".into(),
                        }]
                        .into(),
                        calls: [CallKey {
                            opcode: 0xb6,
                            owner: Owner::Class("net/minecraft/core/Vec3i".into()),
                            name: call_name.into(),
                            descriptor: "()I".into(),
                        }]
                        .into(),
                        ..Effects::default()
                    },
                }],
                opaque: None,
            };
        assert!(super::keeps_property_values(
            &mk(Point::Return, false, "getX", true),
            &|_, _, _| true
        ));
        assert!(!super::keeps_property_values(
            &mk(Point::Return, false, "getX", true),
            &|_, _, _| false
        ));
        assert!(!super::keeps_property_values(
            &mk(Point::Head, false, "getX", true),
            &|_, _, _| true
        ));
        assert!(!super::keeps_property_values(
            &mk(Point::Return, true, "getX", true),
            &|_, _, _| true
        ));
        assert!(!super::keeps_property_values(
            &mk(Point::Return, false, "mutate", true),
            &|_, _, _| true
        ));
        assert!(!super::keeps_property_values(
            &mk(Point::Return, false, "getX", false),
            &|_, _, _| true
        ));
        let mut with_opaque = mk(Point::Return, false, "getX", true);
        with_opaque.members[0]
            .effects
            .opaque
            .insert("unresolved class demo/Helper".into());
        assert!(!super::keeps_property_values(&with_opaque, &|_, _, _| true));
        let mut with_init = mk(Point::Return, false, "getX", true);
        with_init.members[0]
            .effects
            .initializes
            .insert("demo/Helper".into());
        assert!(!super::keeps_property_values(&with_init, &|_, _, _| true));
    }
}
