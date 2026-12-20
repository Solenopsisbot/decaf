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
pub(super) const SHULKER: &str = "net/minecraft/world/level/block/ShulkerBoxBlock";
pub(super) const STAINED_GLASS: &str = "net/minecraft/world/level/block/StainedGlassBlock";
const ROTATED_PILLAR: &str = "net/minecraft/world/level/block/RotatedPillarBlock";
const DIRECTIONAL: &str = "net/minecraft/world/level/block/DirectionalBlock";
const HORIZONTAL: &str = "net/minecraft/world/level/block/HorizontalDirectionalBlock";
pub(super) const DOOR_CTOR: &str = "(Lnet/minecraft/world/level/block/state/properties/BlockSetType;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
pub(super) const DYED_CTOR: &str = "(Lnet/minecraft/world/item/DyeColor;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
// ChainBlock's superinterfaces (javap -p): no fields, no <clinit>.
const WATERLOGGABLE: &str = "net/minecraft/world/level/block/SimpleWaterloggedBlock";
const BUCKET_PICKUP: &str = "net/minecraft/world/level/block/BucketPickup";
const LIQUID_CONTAINER: &str = "net/minecraft/world/level/block/LiquidBlockContainer";
const BOOLEAN: &str = "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;";
const ENUM: &str = "Lnet/minecraft/world/level/block/state/properties/EnumProperty;";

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
];

pub(super) fn base(class: &str) -> Option<&'static Base> {
    BASES.iter().find(|b| b.class == class)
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
    // DirectionalBlock.<clinit> 0..3, ShulkerBoxBlock.<clinit> 14..17.
    (DIRECTIONAL, "FACING", ENUM, PROPERTIES, "FACING"),
    (SHULKER, "FACING", ENUM, DIRECTIONAL, "FACING"),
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
    const PIPE: &str = "net/minecraft/world/level/block/PipeBlock";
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
const CLINIT_REACH: &[(&str, &[(&str, &str)])] = &[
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
    ("net/minecraft/world/level/block/PipeBlock", &[]),
    ("net/minecraft/world/level/block/BaseEntityBlock", &[]),
    ("net/minecraft/world/level/block/AbstractChestBlock", &[]),
    ("net/minecraft/world/level/block/EntityBlock", &[]),
    (CHAIN, &[]),
    (ROTATED_PILLAR, &[]),
    (DOOR, &[]),
    (HORIZONTAL, &[]),
    (DIRECTIONAL, &[]),
    (SHULKER, &[]),
    (STAINED_GLASS, &[]),
    (WATERLOGGABLE, &[]),
    (BUCKET_PICKUP, &[]),
    (LIQUID_CONTAINER, &[]),
];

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
