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
/// `$values` builds every enum's `$VALUES` array (Fabric enum-extension Mixins
/// hook it).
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

/// Pure getter methods that a plain non-cancellable `<init>` `RETURN`/`TAIL`
/// `@Inject` may call while caching values in its own added fields (lithium's
/// `fast_blockpos.DirectionMixin` caches `vector.getX()/getY()/getZ()`).
pub(super) const PURE_CTOR_CALLS: &[(&str, &str, &str)] = &[
    ("net/minecraft/core/Vec3i", "getX", "()I"),
    ("net/minecraft/core/Vec3i", "getY", "()I"),
    ("net/minecraft/core/Vec3i", "getZ", "()I"),
];

/// Whether a selected Mixin on a [`PROPERTY_VALUE_CLASSES`] class leaves the
/// values BlockStateProperties builds as the game's own: a readable summary
/// with no `@Mutable` and no accessor setter; no handler, overwrite or merged
/// method that may select one of [`PROPERTY_VALUE_METHODS`] (an unresolved
/// selector may), except a plain non-cancellable `@Inject` at `RETURN`/`TAIL`
/// of `<init>` whose bounded closure does no array stores, initializes no
/// other class, reads and writes only the Mixin's own added fields, and calls
/// only [`PURE_CTOR_CALLS`] (lithium's `fast_blockpos.DirectionMixin`); its
/// own initializers bounded, without array stores or mod instances, writing
/// only added fields and calling no target method; and no member storing a
/// field of the target (other than one the Mixin adds) or an array element
/// read from one. A Lithium-style overwrite of an unrelated method
/// (`getOpposite`) keeps them.
pub(super) fn keeps_property_values(summary: &crate::runtime::mixin_handlers::MixinSummary) -> bool {
    use crate::runtime::mixin_handlers::{CallKey, FieldKey, Owner, Point, Role};
    if summary.opaque.is_some() || !summary.mutable.is_empty() {
        return false;
    }
    let added = |field: &FieldKey| {
        field.owner == Owner::Target
            && summary
                .added_fields
                .iter()
                .any(|(name, desc)| *name == field.name && *desc == field.descriptor)
    };
    let target_field = |field: &FieldKey| {
        !added(field)
            && match &field.owner {
                Owner::Target => true,
                Owner::Class(owner) => summary.targets.contains(owner),
            }
    };
    let target_call = |call: &CallKey| match &call.owner {
        Owner::Target => true,
        Owner::Class(owner) => summary.targets.contains(owner),
    };
    let pure_ctor_call = |call: &CallKey| {
        matches!(
            &call.owner,
            Owner::Class(owner)
                if PURE_CTOR_CALLS.contains(&(
                    owner.as_str(),
                    call.name.as_str(),
                    call.descriptor.as_str(),
                ))
        )
    };
    summary.members.iter().all(|member| {
        let effects = &member.effects;
        if effects.cut
            || effects.writes.iter().any(target_field)
            || (effects.array_stores && effects.reads.iter().any(target_field))
        {
            return false;
        }
        match &member.role {
            Role::Shadow | Role::Invoker => true,
            Role::Accessor => !member.descriptor.ends_with(")V"),
            // Named for where they are merged: judged by their bodies.
            Role::Initializer | Role::StaticInitializer => {
                effects.complete()
                    && !effects.reflective()
                    && effects.instances.is_empty()
                    && !effects.array_stores
                    && effects.writes.iter().all(added)
                    && !effects.calls.iter().any(target_call)
            }
            role => {
                let plain_ctor_inject = matches!(role, Role::Injector(kind) if kind == "Inject")
                    && !member.cancellable
                    && !member.points.is_empty()
                    && member
                        .points
                        .iter()
                        .all(|p| matches!(p, Point::Return | Point::Tail))
                    && effects.complete()
                    && !effects.reflective()
                    && effects.instances.is_empty()
                    && !effects.array_stores
                    && effects.initializes.is_empty()
                    && effects.writes.iter().all(added)
                    && effects.reads.iter().all(added)
                    && effects.calls.iter().all(pure_ctor_call);
                !member.selectors.iter().any(|selector| {
                    PROPERTY_VALUE_METHODS.iter().any(|&name| {
                        selector.may_select(name) && !(name == "<init>" && plain_ctor_inject)
                    })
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
        assert!(super::keeps_property_values(&summary(false)));
        assert!(!super::keeps_property_values(&summary(true)));
    }

    /// Review P1-4: `$values` enum extension, unsafe `<init>` injections (non-allowlisted calls,
    /// static/external field reads, array stores, `HEAD` point), and unsafe `Initializer` /
    /// `StaticInitializer` bodies are all rejected while Lithium's `DirectionMixin` shape
    /// (`RETURN` calling `Vec3i.getX/Y/Z` and writing only its own added fields) is admitted.
    #[test]
    fn keeps_property_values_rejects_enum_extension_and_impure_ctor_injects() {
        use crate::runtime::mixin_handlers::{CallKey, FieldKey, Owner};

        let base = |member: MemberSummary| MixinSummary {
            mixin: "demo/DirMixin".into(),
            targets: vec!["net/minecraft/core/Direction".into()],
            interfaces: Vec::new(),
            added_fields: vec![("offsetX".into(), "I".into())],
            mutable: Vec::new(),
            members: vec![member],
            opaque: None,
        };
        let ctor_inject = |points: Vec<Point>, effects: Effects| {
            base(MemberSummary {
                name: "reinit".into(),
                descriptor: "()V".into(),
                access: 0,
                role: Role::Injector("Inject".into()),
                selectors: vec![Selector::Exact {
                    name: "<init>".into(),
                    descriptor: None,
                }],
                points,
                cancellable: false,
                effects,
            })
        };

        // Lithium's exact shape: `@Inject(method = "<init>", at = @At("RETURN"))` calling
        // `Vec3i#getX/Y/Z()I` and writing only its own added field `offsetX`.
        let lithium = ctor_inject(
            vec![Point::Return],
            Effects {
                writes: [FieldKey {
                    owner: Owner::Target,
                    name: "offsetX".into(),
                    descriptor: "I".into(),
                }]
                .into(),
                calls: [CallKey {
                    opcode: 0xb6,
                    owner: Owner::Class("net/minecraft/core/Vec3i".into()),
                    name: "getX".into(),
                    descriptor: "()I".into(),
                }]
                .into(),
                ..Effects::default()
            },
        );
        assert!(super::keeps_property_values(&lithium));

        // 1. `$values` enum extension (`@ModifyReturnValue` or `@Inject`).
        let enum_ext = base(MemberSummary {
            name: "extend".into(),
            descriptor: "([Lnet/minecraft/core/Direction;)[Lnet/minecraft/core/Direction;".into(),
            access: 0,
            role: Role::Injector("ModifyReturnValue".into()),
            selectors: vec![Selector::Exact {
                name: "$values".into(),
                descriptor: None,
            }],
            points: vec![Point::Return],
            cancellable: false,
            effects: Effects::default(),
        });
        assert!(!super::keeps_property_values(&enum_ext));

        // 2. Non-allowlisted call (e.g., `Vec3i#setX`, `System#setProperty`).
        let mut bad_call = lithium.clone();
        bad_call.members[0].effects.calls.insert(CallKey {
            opcode: 0xb6,
            owner: Owner::Class("net/minecraft/core/Vec3i".into()),
            name: "setX".into(),
            descriptor: "(I)Lnet/minecraft/core/Vec3i;".into(),
        });
        assert!(!super::keeps_property_values(&bad_call));

        // 3. Reading a static field of another game class (re-entrant `<clinit>`).
        let mut bad_read = lithium.clone();
        bad_read.members[0].effects.reads.insert(FieldKey {
            owner: Owner::Class("net/minecraft/core/Direction$Plane".into()),
            name: "HORIZONTAL".into(),
            descriptor: "Lnet/minecraft/core/Direction$Plane;".into(),
        });
        assert!(!super::keeps_property_values(&bad_read));

        // 4. Direct array store inside `<init>` (e.g., mutating `faces[0]` in `Direction$Plane`).
        let mut bad_array = lithium.clone();
        bad_array.members[0].effects.array_stores = true;
        assert!(!super::keeps_property_values(&bad_array));

        // 5. `@At("HEAD")` instead of `RETURN`/`TAIL`.
        let head_inject = ctor_inject(vec![Point::Head], Effects::default());
        assert!(!super::keeps_property_values(&head_inject));

        // 6. `Role::Initializer` or `Role::StaticInitializer` with target call / array store /
        //    mod instance / external field write.
        for role in [Role::Initializer, Role::StaticInitializer] {
            for bad_effects in [
                Effects {
                    instances: ["demo/Obj".into()].into(),
                    ..Effects::default()
                },
                Effects {
                    array_stores: true,
                    ..Effects::default()
                },
                Effects {
                    calls: [CallKey {
                        opcode: 0xb6,
                        owner: Owner::Target,
                        name: "values".into(),
                        descriptor: "()[Lnet/minecraft/core/Direction;".into(),
                    }]
                    .into(),
                    ..Effects::default()
                },
                Effects {
                    writes: [FieldKey {
                        owner: Owner::Class("demo/Other".into()),
                        name: "x".into(),
                        descriptor: "I".into(),
                    }]
                    .into(),
                    ..Effects::default()
                },
            ] {
                let s = base(MemberSummary {
                    name: "<clinit>".into(),
                    descriptor: "()V".into(),
                    access: 0,
                    role: role.clone(),
                    selectors: Vec::new(),
                    points: Vec::new(),
                    cancellable: false,
                    effects: bad_effects,
                });
                assert!(!super::keeps_property_values(&s), "{role:?}");
            }
        }
    }
}
