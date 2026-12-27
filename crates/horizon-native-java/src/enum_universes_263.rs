//! Independently captured enum facts for Minecraft 26.3 and loader 12.0.12.
//!
//! Captured with JDK 25 `javap -p -v` on the real jars, not from the values() model.
//! Minecraft jar SHA-256: 4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d.
//! See tests/fixtures/enum_universe_review/enum-audit.tsv for every inspected model.
//! An absent class is deliberately not trusted, even if another model returns values.

pub(crate) const GAME_ENUMS: &[(&str, &[&str])] = &[
    (
        "net/minecraft/core/Direction",
        &["DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"],
    ),
    ("net/minecraft/world/level/EmptyBlockGetter", &["INSTANCE"]),
    (
        "net/minecraft/core/FrontAndTop",
        &[
            "DOWN_EAST",
            "DOWN_NORTH",
            "DOWN_SOUTH",
            "DOWN_WEST",
            "UP_EAST",
            "UP_NORTH",
            "UP_SOUTH",
            "UP_WEST",
            "WEST_UP",
            "EAST_UP",
            "NORTH_UP",
            "SOUTH_UP",
        ],
    ),
    (
        "net/minecraft/world/level/block/CopperGolemStatueBlock$Pose",
        &["STANDING", "SITTING", "RUNNING", "STAR"],
    ),
    (
        "net/minecraft/world/level/block/entity/trialspawner/TrialSpawnerState",
        &[
            "INACTIVE",
            "WAITING_FOR_PLAYERS",
            "ACTIVE",
            "WAITING_FOR_REWARD_EJECTION",
            "EJECTING_REWARD",
            "COOLDOWN",
        ],
    ),
    (
        "net/minecraft/world/level/block/entity/vault/VaultState",
        &["INACTIVE", "ACTIVE", "UNLOCKING", "EJECTING"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/AttachFace",
        &["FLOOR", "WALL", "CEILING"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/BambooLeaves",
        &["NONE", "SMALL", "LARGE"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/BedPart",
        &["HEAD", "FOOT"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/BellAttachType",
        &["FLOOR", "CEILING", "SINGLE_WALL", "DOUBLE_WALL"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/ChestType",
        &["SINGLE", "LEFT", "RIGHT"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/ComparatorMode",
        &["COMPARE", "SUBTRACT"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/CreakingHeartState",
        &["UPROOTED", "DORMANT", "AWAKE"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/DoorHingeSide",
        &["LEFT", "RIGHT"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/DoubleBlockHalf",
        &["UPPER", "LOWER"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/Half",
        &["TOP", "BOTTOM"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/NoteBlockInstrument",
        &[
            "HARP",
            "BASEDRUM",
            "SNARE",
            "HAT",
            "BASS",
            "FLUTE",
            "BELL",
            "GUITAR",
            "CHIME",
            "XYLOPHONE",
            "IRON_XYLOPHONE",
            "COW_BELL",
            "DIDGERIDOO",
            "BIT",
            "BANJO",
            "PLING",
            "TRUMPET",
            "TRUMPET_EXPOSED",
            "TRUMPET_OXIDIZED",
            "TRUMPET_WEATHERED",
            "ZOMBIE",
            "SKELETON",
            "CREEPER",
            "DRAGON",
            "WITHER_SKELETON",
            "PIGLIN",
            "CUSTOM_HEAD",
        ],
    ),
    (
        "net/minecraft/world/level/block/state/properties/PistonType",
        &["DEFAULT", "STICKY"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/PotentSulfurState",
        &["DRY", "WET", "DORMANT", "ERUPTING", "CONTINUOUS"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/RailShape",
        &[
            "NORTH_SOUTH",
            "EAST_WEST",
            "ASCENDING_EAST",
            "ASCENDING_WEST",
            "ASCENDING_NORTH",
            "ASCENDING_SOUTH",
            "SOUTH_EAST",
            "SOUTH_WEST",
            "NORTH_WEST",
            "NORTH_EAST",
        ],
    ),
    (
        "net/minecraft/world/level/block/state/properties/RedstoneSide",
        &["UP", "SIDE", "NONE"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/SculkSensorPhase",
        &["INACTIVE", "ACTIVE", "COOLDOWN"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/SideChainPart",
        &["UNCONNECTED", "RIGHT", "CENTER", "LEFT"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/SlabType",
        &["TOP", "BOTTOM", "DOUBLE"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/SpeleothemThickness",
        &["TIP_MERGE", "TIP", "FRUSTUM", "MIDDLE", "BASE"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/StairsShape",
        &[
            "STRAIGHT",
            "INNER_LEFT",
            "INNER_RIGHT",
            "OUTER_LEFT",
            "OUTER_RIGHT",
        ],
    ),
    (
        "net/minecraft/world/level/block/state/properties/StructureMode",
        &["SAVE", "LOAD", "CORNER", "DATA"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/TestBlockMode",
        &["START", "LOG", "FAIL", "ACCEPT"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/Tilt",
        &["NONE", "UNSTABLE", "PARTIAL", "FULL"],
    ),
    (
        "net/minecraft/world/level/block/state/properties/WallSide",
        &["NONE", "LOW", "TALL"],
    ),
    (
        "net/minecraft/world/phys/HitResult$Type",
        &["MISS", "BLOCK", "ENTITY"],
    ),
    ("net/minecraft/core/Direction$Axis", &["X", "Y", "Z"]),
    (
        "net/minecraft/core/Direction$AxisDirection",
        &["POSITIVE", "NEGATIVE"],
    ),
    (
        "net/minecraft/world/InteractionHand",
        &["MAIN_HAND", "OFF_HAND"],
    ),
    (
        "net/minecraft/world/inventory/ContainerInput",
        &[
            "PICKUP",
            "QUICK_MOVE",
            "SWAP",
            "CLONE",
            "THROW",
            "QUICK_CRAFT",
            "PICKUP_ALL",
        ],
    ),
    (
        "net/minecraft/world/inventory/ClickAction",
        &["PRIMARY", "SECONDARY"],
    ),
    (
        "net/minecraft/util/Prediction",
        &["PREDICTED", "SERVER_ONLY"],
    ),
    (
        "net/minecraft/world/InteractionResult$SwingSource",
        &["NONE", "PREDICTED", "SERVER_ONLY"],
    ),
    (
        "net/minecraft/world/item/CreativeModeTab$TabVisibility",
        &[
            "PARENT_AND_SEARCH_TABS",
            "PARENT_TAB_ONLY",
            "SEARCH_TAB_ONLY",
        ],
    ),
    (
        "net/minecraft/sounds/SoundSource",
        &[
            "MASTER", "MUSIC", "RECORDS", "WEATHER", "BLOCKS", "HOSTILE", "NEUTRAL", "PLAYERS",
            "AMBIENT", "VOICE", "UI",
        ],
    ),
    (
        "net/minecraft/world/entity/ai/attributes/AttributeModifier$Operation",
        &["ADD_VALUE", "ADD_MULTIPLIED_BASE", "ADD_MULTIPLIED_TOTAL"],
    ),
    ("net/minecraft/world/entity/HumanoidArm", &["LEFT", "RIGHT"]),
    (
        "net/minecraft/world/entity/EquipmentSlot",
        &[
            "MAINHAND", "OFFHAND", "FEET", "LEGS", "CHEST", "HEAD", "BODY", "SADDLE",
        ],
    ),
    (
        "net/minecraft/world/level/block/Rotation",
        &[
            "NONE",
            "CLOCKWISE_90",
            "CLOCKWISE_180",
            "COUNTERCLOCKWISE_90",
        ],
    ),
    (
        "net/minecraft/world/level/block/Mirror",
        &["NONE", "LEFT_RIGHT", "FRONT_BACK"],
    ),
    ("net/minecraft/core/Holder$Kind", &["REFERENCE", "DIRECT"]),
    (
        "net/minecraft/server/packs/PackType",
        &["CLIENT_RESOURCES", "SERVER_DATA"],
    ),
    (
        "net/minecraft/world/entity/MobCategory",
        &[
            "MONSTER",
            "CREATURE",
            "AMBIENT",
            "AXOLOTLS",
            "UNDERGROUND_WATER_CREATURE",
            "WATER_CREATURE",
            "WATER_AMBIENT",
            "MISC",
        ],
    ),
    (
        "net/minecraft/world/effect/MobEffectCategory",
        &["BENEFICIAL", "HARMFUL", "NEUTRAL"],
    ),
    (
        "net/minecraft/core/Holder$Reference$Type",
        &["STAND_ALONE", "INTRUSIVE"],
    ),
];

pub(crate) fn game_constants(class: &str) -> Option<&'static [&'static str]> {
    GAME_ENUMS
        .iter()
        .find_map(|(name, constants)| (*name == class).then_some(*constants))
}

// The loader model only supplies the path roots below. Their positions are
// captured from loader-12.0.12.jar's enum declaration; this is not a values() model.
pub(crate) const FML_PATH_MEMBERS: &[&str] = &["GAMEDIR", "MODSDIR", "CONFIGDIR"];
const FML_PATH_ORDER: &[&str] = &[
    "GAMEDIR",
    "JIJ_CACHEDIR",
    "MODSDIR",
    "CONFIGDIR",
    "FMLCONFIG",
];

pub(crate) fn fml_path_ordinal(name: &str) -> Option<i32> {
    FML_PATH_ORDER
        .iter()
        .position(|constant| *constant == name)
        .map(|index| index as i32)
}
