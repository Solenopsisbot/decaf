//! Narrow observations about 26.3 handlers on Block, ChainBlock,
//! DoublePlantBlock, LanternBlock, TurtleEggBlock, AbstractBedBlock and
//! BlockStateBase.
//! Keep every selector, plugin, initialization and write check. In
//! particular, identifying a reflective operation does not settle default
//! writes on other paths and does not prove an answer to a gameplay query.
use super::{
    hooks::{DEFINITION_DESC, DEFINITION_FIELD, STATE_BASE},
    *,
};
use crate::runtime::mixin_handlers::{self, ClinitReach, FieldKey, MixinSummary, Owner};
use std::sync::Arc;

type Pin = (&'static str, &'static str);
const PUZZLES: Pin = (
    "fuzs/puzzleslib/fabric/mixin/BlockFabricMixin",
    "a2a7a04a9b2995859174b8708d016fc87aafe8f927cbf2e29c17aeed5ad2795a",
);
const FACTORY: Pin = (
    "fuzs/puzzleslib/fabric/api/event/v1/core/FabricEventFactory",
    "ef2eaac07ca96940fc777f2f471d8540e647172d699c97b6a2f4439e56460c84",
);
const CLAIMS: Pin = (
    "xaero/pac/common/mixin/MixinFabricBlock",
    "d505e5d09ec0beab68fdcb5bf9b4454b8f986c48a4cc490a256458a88919d27c",
);
const FIELD_LOOKUP: Pin = (
    "xaero/pac/common/reflect/Reflection",
    "6227d329b2cd7c19aff1aa426e4554f44107f210313e4c35790780440f73e3ce",
);
const SERVER_CORE: Pin = (
    "xaero/pac/common/server/core/ServerCore",
    "9aab5f4c7be569f86a309ebac90369ec2ca9b9fc21ed8c5fd86af4e01415abd5",
);
const LEVEL_EVENTS: Pin = (
    "fuzs/puzzleslib/fabric/api/event/v1/FabricLevelEvents",
    "55ec04af11f9d09438ba2467fdc01a8f73a1565e8d0978cb3e66c3a1cd4077a2",
);
const AXIOM: Pin = (
    "com/moulberry/axiom/mixin/special_place/MixinBlockStateBase",
    "8325d6d4850e504d53f0d25be3d9a419df213bb7aab880bafe7103671aca264a",
);
/// Axiom's Mixin on `DoublePlantBlock` (6.2.0, javap): a constructor that
/// only throws and two `@Inject`s. `getStateForPlacementReturn` asks
/// `SpecialPlace.isForcePlacing`, as [`AXIOM`]'s `updateShapeHead` asks
/// `isCancellingUpdates`. `setPlacedBy` tests a config flag, then whether
/// `stateDefinition.getOwner()` is `Blocks.TALL_GRASS`, and may cancel.
const AXIOM_PLANT: Pin = (
    "com/moulberry/axiom/mixin/special_place/MixinDoublePlantBlock",
    "41dcb7a768be324f50c935ec2e18db0f12ebe6e18df135a4c6f6b77143760fce",
);
/// Axiom's Mixin on `LanternBlock` (6.2.0, javap): one `@ModifyReturnValue`
/// on `getStateForPlacement`. A null answer asks `SpecialPlace.isForcePlacing`
/// as [`AXIOM_PLANT`]'s handler does, then reads `defaultBlockState()` and
/// sets HANGING and WATERLOGGED on it. It names no field of its target.
const AXIOM_LANTERN: Pin = (
    "com/moulberry/axiom/mixin/special_place/MixinLanternBlock",
    "e733245b60becac7d92c914b405be67e4a76742de67ec6b83e103e42dd01cdec",
);
/// Axiom's two Mixins on `TurtleEggBlock` (6.2.0, javap): an empty constructor
/// and one cancellable `@Inject` at the HEAD of `fallOn` or `stepOn`. The
/// handler takes the level and the entity by `@Local(argsOnly = true)`, asks
/// `Capability.PHANTOM.isEnabled()` or [`AXIOM_SERVER`]'s
/// `isNoPhysicalTrigger`, and may cancel. Neither has a field or an interface,
/// or names a member of its target.
const AXIOM_FALL: Pin = (
    "com/moulberry/axiom/mixin/no_physical_trigger/MixinCancelFallOn",
    "193db1f5d1ab75998f7291495bdbd8693cd47644974df94c43e810d8fb9daba6",
);
const AXIOM_STEP: Pin = (
    "com/moulberry/axiom/mixin/no_physical_trigger/MixinCancelStepOn",
    "8e1e416ec00e76d82df825edbbd8f9441d22509fbfa4db51da22fb1b9567f3cb",
);
const AXIOM_SERVER: Pin = (
    "com/moulberry/axiom/AxiomServer",
    "04b417f53d2c4255f8cab6573c743145f214cacfe3801d05599d35a9074df090",
);
/// Carpet's Mixin on `ChainBlock` (26.3+v260915, javap): an empty constructor
/// and the two methods of its own fieldless `BlockPistonBehaviourInterface`,
/// which only piston movement asks.
const CARPET_CHAIN: Pin = (
    "carpet/mixins/ChainBlock_customStickyMixin",
    "374f60612e845143e8ebe90a63ebdbab40671039df8bc099b685f7e1d9990921",
);
/// wover-story's Mixin on `AbstractBedBlock` (26.302.2, javap): one `@Inject`
/// at `setPlacedBy`'s TAIL that asks [`WOVER_HOME`] for the bed's head and
/// remembers the bed.
const WOVER_BED: Pin = (
    "de/ambertation/wover/story/mixin/AbstractBedBlockMixin",
    "f2981bdf9d270df47c618bda2b59e4465e25d5c9a8a9468f1f3190f776603253",
);
/// Every read of a bed property in that handler's closure is in this class
/// (`headOf`, `isBedHead`, `whyNotFree`).
const WOVER_HOME: Pin = (
    "de/ambertation/wover/story/impl/HomeLogic",
    "d4e786576c9da9dc46ff5d537199cdc1ed1580fd12da4bf8818c781d0196af9d",
);
/// XaeroPlus' Mixin on `AbstractBedBlock` (2.37.3, javap): one `@Inject` at
/// `useWithoutItem`'s HEAD that reads OCCUPIED and posts the bed's position to
/// `XaeroPlus.EVENT_BUS`.
const XAERO_BED: Pin = (
    "xaeroplus/mixin/client/mc/MixinAbstractBedBlock",
    "5cc226e36bb22aa0510e74f17ff26787c398d92ffee6680d5baaa355e7b69680",
);
/// `XaeroPlus.<clinit>` builds that bus with a new [`XAERO_GENERATOR`].
const XAERO_PLUS: Pin = (
    "xaeroplus/XaeroPlus",
    "d7016c0c1072ca39095d1cff90d4025b207028a830ceaeaa47d002b9e53f8a91",
);
const XAERO_BUS: Pin = (
    "net/lenni0451/lambdaevents/LambdaManager",
    "3a5e5545409c42095fcb54d3e15717f941e2a834d9e6dcd5d6ac120c433e5dc5",
);
const XAERO_GENERATOR: Pin = (
    "net/lenni0451/lambdaevents/generator/LambdaMetaFactoryGenerator",
    "2fefaa8cce50113b9a7824da475a72cbe51bd82bd8a1fdcf2a4c3723953b2efb",
);
const XAERO_BED_HELPERS: &[Pin] = &[XAERO_PLUS, XAERO_BUS, XAERO_GENERATOR];
const MODEL: Pin = (
    "org/embeddedt/modernfix/common/mixin/perf/dynamic_resources/MixinBlockState",
    "e34d44cead9fd489a4a17fac70cc172ad2a5e3421da9913e8f8b19d8b2b53504",
);
const SHAPE: Pin = (
    "ca/fxco/moreculling/mixin/models/cullshape/BlockStateBase_cullShapeMixin",
    "d3e11fec10f0931c60ecff5166e53cb13ffc0601fe11e6786d8c468a917b17df",
);
// The beehive useItemOn handler reaches the same reviewed config reflection
// as BlockStateBaseMixin. Require its own bytes and the same helper checks.
const SUBTLE_HIVE: Pin = (
    "einstein/subtle_effects/mixin/client/block/BeehiveBlockMixin",
    "8bdc21b0e358fbd931e5b2135d186650d78ea114aadd56a11dc42057027ecf4e",
);
const SUBTLE: Pin = (
    "einstein/subtle_effects/mixin/client/block/BlockStateBaseMixin",
    "6e5308f581ff5d1138b733517e023754b44fd0e1c24f9ecc4dc74d5b7405f20c",
);
const ZSTD: Pin = (
    "com/github/luben/zstd/Zstd",
    "dbd7999860a8fdd8f5a2a84b1521e1b871ebda816f617e8e91109ca80d036000",
);
const AXIOM_CLIENT: Pin = (
    "com/moulberry/axiom/AxiomClient",
    "16c5036ddea5847399887e6153d06a413c0af7b7719b79163145787966b95315",
);
const CONFIG: Pin = (
    "me/fzzyhmstrs/fzzy_config/impl/ConfigApiImpl",
    "ea44a667f4e625444ee92f323243d30359bc930c8d93c72dbf944a806140ecd4",
);
const SUB_CLIENTUTIL: Pin = (
    "einstein/subtle_effects/util/ClientUtil",
    "6f1588c1dc6391ca1eae4a027fcd840b6d69216c3258078da960006bb92e0029",
);
const SUB_MATHUTIL: Pin = (
    "einstein/subtle_effects/util/MathUtil",
    "c8f1a6a313ebc6c282237b34e44a636eddeba225a61d26b5f793d5c3acc8b3ca",
);
const SUB_PARTICLESPAWNUTIL: Pin = (
    "einstein/subtle_effects/util/ParticleSpawnUtil",
    "c0321a1e668442645e96ba8ecd0eaade087e0e402ccb30c297c57e3cc0c56e0e",
);
const SUB_UTIL: Pin = (
    "einstein/subtle_effects/util/Util",
    "f013f8f1aafd7c09768a14de6865f9fe25d3521dc9236c8d1816ae46e6dc3669",
);
const SUB_COMPATHELPER: Pin = (
    "einstein/subtle_effects/compat/CompatHelper",
    "eea6c7a0f5b3e981b6b6e64ff7b2aeedb58d14a6d9a4027da0d315121090f41d",
);
const SUB_MODCONFIGS: Pin = (
    "einstein/subtle_effects/init/ModConfigs",
    "e4393fac0453a58cde779ba8f7e5aee5b8d491d24e17d495bc37b58f03eb1381",
);
const SUB_MODBLOCKCONFIGS: Pin = (
    "einstein/subtle_effects/configs/ModBlockConfigs",
    "0a755eb33bd6ddbc14484e95f401560cfb5eb35dc99bfa85430141b29e8a4751",
);
const SUB_SUBTLEEFFECTS: Pin = (
    "einstein/subtle_effects/SubtleEffects",
    "db01c669cdf15c9979644a8a939002a3414d1c5339079e50fc516813a0844a9d",
);
const SUBTLE_HELPERS: &[Pin] = &[
    SUB_CLIENTUTIL,
    SUB_MATHUTIL,
    SUB_PARTICLESPAWNUTIL,
    SUB_UTIL,
    SUB_COMPATHELPER,
    SUB_MODCONFIGS,
    SUB_MODBLOCKCONFIGS,
    SUB_SUBTLEEFFECTS,
];

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Handler {
    Ordinary,
    Puzzles,
    Claims,
    Model,
    Shape,
    Axiom,
    AxiomPlant,
    AxiomTrigger,
    XaeroBed,
    Subtle,
}

pub(super) struct Review {
    pub(super) summary: Arc<MixinSummary>,
    handler: Handler,
}

// Pins apply only to the exact parsed class. Reuse the digest result for
// subsequent blocks with the same immutable ClassFile, never just by name.
fn matches_pin(file: &ClassFile, (name, hash): Pin) -> bool {
    if file.name != name {
        return false;
    }
    type Checked = std::collections::BTreeMap<Pin, (ClassFile, bool)>;
    thread_local! {
        static CHECKED:std::cell::RefCell<Checked>=const {std::cell::RefCell::new(Checked::new())};
    }
    CHECKED.with(|slot| {
        let mut cache = slot.borrow_mut();
        if let Some((prior, result)) = cache.get(&(name, hash))
            && Arc::ptr_eq(&prior.0, &file.0)
        {
            return *result;
        }
        let result = initializers::pinned(file, hash);
        cache.insert((name, hash), (file.clone(), result));
        result
    })
}

/// Whether `file` is one of the two Axiom Mixins read on `TurtleEggBlock`: a
/// handler on one gameplay method, with no field, initializer, added interface
/// or replaced method. `mixins::handlers_only` cannot say so of them because
/// each also names other target classes and takes `@Local` arguments.
pub(super) fn gameplay_handler(target: &str, file: &ClassFile) -> bool {
    target == TURTLE_EGG
        && [AXIOM_FALL, AXIOM_STEP]
            .into_iter()
            .any(|pin| matches_pin(file, pin))
}

fn candidate(target: &str, name: &str) -> Option<(Handler, Pin)> {
    if target == BLOCK_CLASS {
        return [(Handler::Puzzles, PUZZLES), (Handler::Claims, CLAIMS)]
            .into_iter()
            .find(|(_, pin)| pin.0 == name);
    }
    if target == bases::DOUBLE_PLANT {
        return (name == AXIOM_PLANT.0).then_some((Handler::AxiomPlant, AXIOM_PLANT));
    }
    // The same path through SpecialPlace, with the same reviewed sites.
    if target == bases::LANTERN {
        return (name == AXIOM_LANTERN.0).then_some((Handler::AxiomPlant, AXIOM_LANTERN));
    }
    if target == TURTLE_EGG {
        return [AXIOM_FALL, AXIOM_STEP]
            .into_iter()
            .find(|pin| pin.0 == name)
            .map(|pin| (Handler::AxiomTrigger, pin));
    }
    if target == bases::ABSTRACT_BED {
        return (name == XAERO_BED.0).then_some((Handler::XaeroBed, XAERO_BED));
    }
    if target == bases::BEEHIVE {
        return (name == SUBTLE_HIVE.0).then_some((Handler::Subtle, SUBTLE_HIVE));
    }
    if target != STATE_BASE {
        return None;
    }
    [
        (Handler::Model, MODEL),
        (Handler::Shape, SHAPE),
        (Handler::Axiom, AXIOM),
        (Handler::Subtle, SUBTLE),
    ]
    .into_iter()
    .find(|(_, pin)| pin.0 == name)
}

/// Whether `field` is one of the three properties [`WOVER_HOME`] reads through
/// `AbstractBedBlock`, by exact name and descriptor.
fn bed_property(field: &FieldKey) -> bool {
    matches!(&field.owner, Owner::Class(owner) if owner == bases::ABSTRACT_BED)
        && matches!(
            (field.name.as_str(), field.descriptor.as_str()),
            ("PART" | "FACING", bases::ENUM) | ("OCCUPIED", bases::BOOLEAN)
        )
}

/// One target field a pinned Mixin reads while its closure stores into arrays,
/// where no store can be handed that field's array ([`declared_statics_kept`]).
struct Apart {
    target: &'static str,
    mixin: Pin,
    /// The class the read names, or `None` for the Mixin's own `@Shadow`.
    owner: Option<&'static str>,
    name: &'static str,
    descriptor: &'static str,
}

const APART: &[Apart] = &[
    // `setPlacedBy` reads `stateDefinition`, an instance field. The store is in
    // slf4j 1.x's `LoggerFactory.<clinit>`, which Axiom bundles and
    // `Axiom.<clinit>` reaches. The pinned bytecode only calls `getOwner()` on
    // the definition and compares the answer. Neither is stored or passed on.
    Apart {
        target: bases::DOUBLE_PLANT,
        mixin: AXIOM_PLANT,
        owner: None,
        name: DEFINITION_FIELD,
        descriptor: DEFINITION_DESC,
    },
    // `isStickyToNeighbor` hands `ChainBlock.AXIS` to `BlockState.getValue`
    // (offsets 1 and 51) and nowhere else. The stores are the `$values` of
    // Carpet's enums and `CarpetSettings.<clinit>`'s own `int[]`. AXIS is
    // declared an `EnumProperty`, a final class and no array, so no array store
    // can take it, wherever in the closure it is read. The one array inside it
    // is private and no method answers it (javap 26.3 EnumProperty, Property).
    Apart {
        target: bases::CHAIN,
        mixin: CARPET_CHAIN,
        owner: Some(bases::CHAIN),
        name: "AXIS",
        descriptor: bases::ENUM,
    },
];

impl Apart {
    fn is(&self, field: &FieldKey) -> bool {
        field.name == self.name
            && field.descriptor == self.descriptor
            && match &field.owner {
                Owner::Target => self.owner.is_none(),
                Owner::Class(owner) => self.owner == Some(owner.as_str()),
            }
    }
}

/// [`MixinSummary::keeps_declared_statics`] for `summary` woven into
/// `target`, with the array stores of an [`APART`] row or [`WOVER_BED`] read past.
///
/// That rule refuses a member that reads a target field while its closure
/// stores into any array: the array might be one a static holds. Each row is
/// about one read by one exact class. A read of any other target field,
/// `DoublePlantBlock.HALF` included, is refused as before, and so is every
/// other way to change a static.
///
/// [`WOVER_BED`]'s closure reads PART, FACING and OCCUPIED in [`WOVER_HOME`] and
/// stores into arrays (enum `$values`, switch maps, text arguments). Each read
/// is only the argument of `BlockState.hasProperty` or `getValue`. Nor could
/// one hand out an array: a `getstatic` resolves by its descriptor (JVMS
/// 5.4.3.2), here EnumProperty or BooleanProperty, final classes and no arrays.
/// The one array in either, `EnumProperty.ordinalToIndex`, is private and no
/// method returns it (javap 26.3). An array store cannot replace the static.
///
pub(crate) fn declared_statics_kept<'a>(
    target: &str,
    summary: &MixinSummary,
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
    reach: &ClinitReach,
) -> bool {
    let apart = APART.iter().find(|row| {
        row.target == target
            && row.mixin.0 == summary.mixin
            && lookup(row.mixin.0).is_some_and(|file| matches_pin(file, row.mixin))
    });
    let bed = target == bases::ABSTRACT_BED
        && summary.mixin == WOVER_BED.0
        && [WOVER_BED, WOVER_HOME]
            .into_iter()
            .all(|pin| lookup(pin.0).is_some_and(|file| matches_pin(file, pin)));
    summary.keeps_declared_statics_past(lookup, reach, &|field| {
        apart.is_some_and(|row| row.is(field)) || (bed && bed_property(field))
    })
}

/// What [`declared_statics_kept`] adds to a launch selection's stored verdicts.
pub(super) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"declared-statics-past-v3");
    for row in APART {
        sink(row.target.as_bytes());
        sink(row.mixin.0.as_bytes());
        sink(row.mixin.1.as_bytes());
        sink(row.owner.unwrap_or_default().as_bytes());
        sink(row.name.as_bytes());
        sink(row.descriptor.as_bytes());
    }
    for (name, hash) in [WOVER_BED, WOVER_HOME] {
        sink(name.as_bytes());
        sink(hash.as_bytes());
    }
}

impl Review {
    pub(super) fn for_mixin(ctx: &HostContext<'_, '_>, target: &str, name: &str) -> Self {
        let lookup = |class: &str| ctx.runtime.mixin_class(class);
        let ordinary = || Self {
            summary: mixin_handlers::summarize(name, &lookup),
            handler: Handler::Ordinary,
        };
        let Some((handler, pin)) = candidate(target, name) else {
            return ordinary();
        };
        if ctx.runtime.host.is_neoforge_game_classes()
            || !lookup(name).is_some_and(|f| matches_pin(f, pin))
        {
            return ordinary();
        }
        if matches!(handler, Handler::Model | Handler::Shape) {
            return Self {
                summary: mixin_handlers::summarize(name, &lookup),
                handler,
            };
        }
        let helper = |pin: Pin| {
            initializers::untouched(ctx, pin.0)
                && ctx
                    .runtime
                    .class(pin.0)
                    .is_some_and(|f| matches_pin(f, pin))
        };
        if (handler == Handler::Subtle && !SUBTLE_HELPERS.iter().copied().all(helper))
            || (matches!(
                handler,
                Handler::Axiom | Handler::AxiomPlant | Handler::AxiomTrigger
            ) && !helper(AXIOM_CLIENT))
            || (handler == Handler::XaeroBed && !XAERO_BED_HELPERS.iter().copied().all(helper))
            || (handler == Handler::Puzzles && !(helper(LEVEL_EVENTS) && helper(FACTORY)))
            || (handler == Handler::Claims && !(helper(SERVER_CORE) && helper(FIELD_LOOKUP)))
        {
            return ordinary();
        }
        let (summary, sites) = mixin_handlers::trace_reflection(name, &lookup);
        if summary.opaque.is_some()
            || summary.members.iter().any(|m| m.effects.cut)
            || !sites.0.iter().all(|((class, method), ops)| {
                reviewed_site(handler, class, method).is_some_and(|(pin, expected)| {
                    helper(pin)
                        && ops.len() == expected.len()
                        && expected.iter().all(|&op| ops.contains(op))
                })
            })
        {
            return ordinary();
        }
        Self { summary, handler }
    }

    pub(super) fn reflection_kept(&self) -> bool {
        matches!(self.handler, Handler::Subtle | Handler::Axiom)
    }
    /// All reflective paths in these handlers have been checked separately
    /// from the constructor proof. None writes the private default or calls
    /// its setter. Still check ordinary stores and calls, incomplete walks,
    /// and a block chain with its own way to call the protected setter.
    pub(super) fn default_reflection_kept(&self) -> bool {
        self.reflection_kept()
            || matches!(
                self.handler,
                Handler::Puzzles
                    | Handler::Claims
                    | Handler::AxiomPlant
                    | Handler::AxiomTrigger
                    | Handler::XaeroBed
            )
    }

    // ModernFix's setter writes its own private, unannotated cache.
    // No field with this name occurs in BlockStateBase or StateHolder.
    pub(super) fn private_cache(&self, field: &FieldKey) -> bool {
        self.handler == Handler::Model
            && field.owner == Owner::Target
            && field.name == "mfix$model"
            && field.descriptor == "Ljava/lang/ref/SoftReference;"
    }
    // The four 26.3 renderer inputs are allocated separately from the
    // property keys, values and neighbours. Never generalize by array type.
    pub(super) fn shape_input(&self, field: &FieldKey) -> bool {
        self.handler == Handler::Shape
            && field.owner == Owner::Target
            && matches!(
                (field.name.as_str(), field.descriptor.as_str()),
                ("DIRECTIONS", "[Lnet/minecraft/core/Direction;")
                    | (
                        "occlusionShapesByFace"
                            | "EMPTY_OCCLUSION_SHAPES"
                            | "FULL_BLOCK_OCCLUSION_SHAPES",
                        "[Lnet/minecraft/world/phys/shapes/VoxelShape;"
                    )
            )
    }
}

// Only these callers were read. The same reflection in another caller,
// including a second site in a different helper, invalidates the proof.
fn reviewed_site(
    handler: Handler,
    class: &str,
    method: &str,
) -> Option<(Pin, &'static [&'static str])> {
    // BlockFabricMixin.playerDestroy$1 dispatches the experience-drop event.
    // The factory initializer makes a MethodType. The two array-backed event
    // factories construct proxies for listener interfaces, not field handles.
    if handler == Handler::Puzzles && class == FACTORY.0 {
        return Some((
            FACTORY,
            match method {
                "<clinit>" => &["java/lang/invoke/MethodType#methodType"],
                "lambda$create$0" | "lambda$createResult$0" => {
                    &["java/lang/reflect/Proxy#newProxyInstance"]
                }
                _ => return None,
            },
        ));
    }
    // Both resource-drop hooks pass just the entity to ServerCore. Its
    // initializer at 102-105 looks up Entity.portalProcess. A reflective
    // store or any other use of the reflection helper fails this review.
    if handler == Handler::Claims && class == FIELD_LOOKUP.0 && method == "getFieldReflection" {
        return Some((FIELD_LOOKUP, &["java/lang/Class#getDeclaredField"]));
    }
    // AxiomClient.<clinit> requests zstd's no-argument default level.
    // It takes no argument: no block or state is handed to native code.
    if matches!(
        handler,
        Handler::Axiom | Handler::AxiomPlant | Handler::AxiomTrigger
    ) && class == ZSTD.0
        && method == "defaultCompressionLevel"
    {
        return Some((
            ZSTD,
            &["native method com/github/luben/zstd/Zstd#defaultCompressionLevel"],
        ));
    }
    // `isNoPhysicalTrigger` asks whether the player may use Axiom. The lookup
    // (10..40) names fabric-permissions-api's `Permissions` and its public
    // static `getPermissionValue(Entity, String)`, and keeps the Method in a
    // private static no other code stores but null. `calculatePermissions` 82
    // invokes it with the player and a permission's node. So it is an ordinary
    // call to code this walk does not follow, given no block or state, and it
    // neither names nor opens a field.
    if handler == Handler::AxiomTrigger && class == AXIOM_SERVER.0 {
        return Some((
            AXIOM_SERVER,
            match method {
                "checkForFabricPermissionAPI" => {
                    &["java/lang/Class#forName", "java/lang/Class#getMethod"]
                }
                "calculatePermissions" => &["java/lang/reflect/Method#invoke"],
                _ => return None,
            },
        ));
    }
    // XaeroPlus.<clinit> 8..15 makes the generator. Its no-argument constructor
    // takes its own class's Lookup and the other one stores it; neither uses
    // it. `generate`, which does, runs when a listener registers, not here.
    if handler == Handler::XaeroBed && class == XAERO_GENERATOR.0 && method == "<init>" {
        return Some((XAERO_GENERATOR, &["java/lang/invoke/MethodHandles#lookup"]));
    }
    if handler != Handler::Subtle {
        return None;
    }
    // ModConfigs' initializer also runs at client setup, independently
    // of this useWithoutItem wrapper. Kotlin probes for java.lang.ClassValue
    // and resolves serializer() on configuration objects or companions.
    // Both invokes are restricted by the pinned code to that method name
    // and serializer arguments. No block or state is handed to this code.
    const CACHING: Pin = (
        "kotlinx/serialization/internal/CachingKt",
        "808ae0c3196198159f45ce2d3efa31ad00cb14b5b2cedc83c19cac00ae317afe",
    );
    if class == CACHING.0 {
        return Some((
            CACHING,
            match method {
                "<clinit>" => &["java/lang/Class#forName"],
                _ => return None,
            },
        ));
    }
    const SERIALIZERS: Pin = (
        "kotlinx/serialization/internal/PlatformKt",
        "a92d6b32247398ac455cb35a68752f2b18adf639ef3b66673f4de4e4ac6c97f5",
    );
    if class == SERIALIZERS.0 {
        return Some((
            SERIALIZERS,
            match method {
                "companionOrNull" => &[
                    "java/lang/Class#getDeclaredField",
                    "java/lang/reflect/Field#get",
                    "java/lang/reflect/Field#setAccessible",
                ],
                "findInNamedCompanion" => {
                    &["java/lang/Class#getField", "java/lang/reflect/Field#get"]
                }
                "findNamedCompanionByAnnotation" => &[
                    "java/lang/Class#getDeclaredFields",
                    "java/lang/reflect/Field#get",
                    "java/lang/reflect/Field#getModifiers",
                    "java/lang/reflect/Field#getType",
                    "java/lang/reflect/Field#setAccessible",
                    "java/lang/reflect/Modifier#isStatic",
                ],
                "findObjectSerializer" => &[
                    "java/lang/Class#getDeclaredFields",
                    "java/lang/Class#getMethods",
                    "java/lang/reflect/Field#get",
                    "java/lang/reflect/Field#getModifiers",
                    "java/lang/reflect/Field#getName",
                    "java/lang/reflect/Field#getType",
                    "java/lang/reflect/Method#getName",
                    "java/lang/reflect/Method#getParameterTypes",
                    "java/lang/reflect/Method#getReturnType",
                    "java/lang/reflect/Method#invoke",
                    "java/lang/reflect/Modifier#isStatic",
                ],
                "invokeSerializerOnCompanion" => &[
                    "java/lang/Class#getDeclaredMethod",
                    "java/lang/reflect/InvocationTargetException#<init>",
                    "java/lang/reflect/InvocationTargetException#getCause",
                    "java/lang/reflect/InvocationTargetException#getMessage",
                    "java/lang/reflect/Method#invoke",
                ],
                _ => return None,
            },
        ));
    }
    if class != CONFIG.0 {
        return None;
    }
    // The useWithoutItem wrapper passes no state to the config initializer.
    // The only Field.get reads VanillaRegistries.WORLD_BUILDER and
    // RELOADABLE_BUILDER. No Field.set, Method.invoke or array access.
    Some((
        CONFIG,
        match method {
            "getWrapperLookup$fzzy_config" => &[
                "java/lang/Class#getDeclaredField",
                "java/lang/reflect/Field#get",
                "java/lang/reflect/Field#setAccessible",
            ],
            "deserializeFromToml$fzzy_config" => &[
                "java/lang/reflect/Field#getModifiers",
                "java/lang/reflect/Modifier#isTransient",
            ],
            "serializeToToml$fzzy_config" => &[
                "java/lang/Class#getDeclaredFields",
                "java/lang/reflect/Field#getModifiers",
                "java/lang/reflect/Field#getName",
                "java/lang/reflect/Modifier#isTransient",
            ],
            "trySetAccessible" => &[
                "java/lang/reflect/Field#trySetAccessible",
                "java/lang/reflect/Method#trySetAccessible",
            ],
            _ => return None,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_are_member_and_target_specific() {
        let review = |handler| Review {
            handler,
            summary: mixin_handlers::summarize("unread", &|_| None),
        };
        for pin in [PUZZLES, CLAIMS] {
            let (h, exact) = candidate(BLOCK_CLASS, pin.0).unwrap();
            assert_eq!(pin, exact);
            assert!(candidate(STATE_BASE, pin.0).is_none());
            assert!(candidate(BLOCK_CLASS, &format!("{}2", pin.0)).is_none());
            assert!(review(h).default_reflection_kept());
            assert!(!review(h).reflection_kept());
        }
        assert_eq!(
            candidate(bases::DOUBLE_PLANT, AXIOM_PLANT.0),
            Some((Handler::AxiomPlant, AXIOM_PLANT))
        );
        assert!(review(Handler::AxiomPlant).default_reflection_kept());
        assert!(!review(Handler::AxiomPlant).reflection_kept());
        for target in [
            BLOCK_CLASS,
            STATE_BASE,
            "net/minecraft/world/level/block/VegetationBlock",
            "net/minecraft/world/level/block/TallFlowerBlock",
        ] {
            assert!(candidate(target, AXIOM_PLANT.0).is_none(), "{target}");
        }
        for name in [
            AXIOM.0,
            "snownee/snow/mixin/DoublePlantBlockMixin",
            "com/moulberry/axiom/mixin/special_place/MixinDoublePlantBlock2",
        ] {
            assert!(candidate(bases::DOUBLE_PLANT, name).is_none(), "{name}");
        }
        assert_eq!(
            candidate(bases::LANTERN, AXIOM_LANTERN.0),
            Some((Handler::AxiomPlant, AXIOM_LANTERN))
        );
        assert!(candidate(bases::LANTERN, AXIOM_PLANT.0).is_none());
        assert!(candidate(bases::DOUBLE_PLANT, AXIOM_LANTERN.0).is_none());
        for pin in [AXIOM_FALL, AXIOM_STEP] {
            assert_eq!(
                candidate(TURTLE_EGG, pin.0),
                Some((Handler::AxiomTrigger, pin))
            );
            // Each is also woven into other blocks, which were not reviewed.
            for target in [
                BLOCK_CLASS,
                STATE_BASE,
                bases::LANTERN,
                "net/minecraft/world/level/block/FarmlandBlock",
                "net/minecraft/world/level/block/RedStoneOreBlock",
            ] {
                assert!(candidate(target, pin.0).is_none(), "{target}");
            }
            assert!(candidate(TURTLE_EGG, &format!("{}2", pin.0)).is_none());
        }
        assert!(review(Handler::AxiomTrigger).default_reflection_kept());
        assert!(!review(Handler::AxiomTrigger).reflection_kept());
        // Claims' egg handler needs no review and gets none.
        for name in [
            AXIOM_PLANT.0,
            "xaero/pac/common/mixin/MixinFabricTurtleEggBlock",
        ] {
            assert!(candidate(TURTLE_EGG, name).is_none(), "{name}");
        }
        // Carpet's Mixin has one read excused, and none of its reflection.
        assert!(candidate(bases::CHAIN, CARPET_CHAIN.0).is_none());
        assert_eq!(
            candidate(bases::ABSTRACT_BED, XAERO_BED.0),
            Some((Handler::XaeroBed, XAERO_BED))
        );
        assert!(review(Handler::XaeroBed).default_reflection_kept());
        assert!(!review(Handler::XaeroBed).reflection_kept());
        for target in [BLOCK_CLASS, STATE_BASE, bases::BED, bases::DOUBLE_PLANT] {
            assert!(candidate(target, XAERO_BED.0).is_none(), "{target}");
        }
        // wover's handler needs no reflection review and gets none.
        for name in [
            WOVER_BED.0,
            "xaeroplus/mixin/client/mc/MixinRespawnAnchor",
            "xaeroplus/mixin/client/mc/MixinAbstractBedBlock2",
        ] {
            assert!(candidate(bases::ABSTRACT_BED, name).is_none(), "{name}");
        }
        for h in [Handler::Ordinary, Handler::Shape, Handler::Model] {
            assert!(!review(h).default_reflection_kept());
        }
        assert_eq!(
            candidate(bases::BEEHIVE, SUBTLE_HIVE.0),
            Some((Handler::Subtle, SUBTLE_HIVE))
        );
        assert!(candidate(STATE_BASE, SUBTLE_HIVE.0).is_none());
        assert!(candidate(bases::BEEHIVE, SUBTLE.0).is_none());
        assert!(candidate(bases::BEEHIVE, &format!("{}2", SUBTLE_HIVE.0)).is_none());
        for pin in [AXIOM, MODEL, SHAPE, SUBTLE] {
            assert_eq!(candidate(STATE_BASE, pin.0).unwrap().1, pin);
            assert!(candidate(STATE, pin.0).is_none());
            assert!(candidate(STATE_BASE, &format!("{}2", pin.0)).is_none());
        }
        let mut f = FieldKey {
            owner: Owner::Target,
            name: "DIRECTIONS".into(),
            descriptor: "[Lnet/minecraft/core/Direction;".into(),
        };
        assert!(review(Handler::Shape).shape_input(&f));
        assert!(!review(Handler::Axiom).shape_input(&f));
        f.name = "neighbors".into();
        assert!(!review(Handler::Shape).shape_input(&f));
        f.name = "occlusionShapesByFace".into();
        assert!(!review(Handler::Shape).shape_input(&f));
        f.descriptor = "[Lnet/minecraft/world/phys/shapes/VoxelShape;".into();
        assert!(review(Handler::Shape).shape_input(&f));
        f.owner = Owner::Class(HOLDER.into());
        assert!(!review(Handler::Shape).shape_input(&f));
        f.name = "mfix$model".into();
        f.descriptor = "Ljava/lang/ref/SoftReference;".into();
        assert!(!review(Handler::Model).private_cache(&f));
        f.owner = Owner::Target;
        assert!(review(Handler::Model).private_cache(&f));
        assert!(!review(Handler::Shape).private_cache(&f));
        f.name = "owner".into();
        assert!(!review(Handler::Model).private_cache(&f));
    }

    /// Each row excuses the one field as its Mixin spells it.
    #[test]
    fn a_read_kept_apart_is_one_exact_field() {
        let field = |owner: Option<&str>, name: &str, descriptor: &str| FieldKey {
            owner: owner.map_or(Owner::Target, |owner| Owner::Class(owner.into())),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let [plant, chain] = APART else {
            panic!("a new row needs its own cases")
        };
        assert!(plant.is(&field(None, DEFINITION_FIELD, DEFINITION_DESC)));
        assert!(!plant.is(&field(
            Some(bases::DOUBLE_PLANT),
            DEFINITION_FIELD,
            DEFINITION_DESC
        )));
        assert!(!plant.is(&field(None, "HALF", bases::ENUM)));
        assert!(chain.is(&field(Some(bases::CHAIN), "AXIS", bases::ENUM)));
        for other in [
            field(None, "AXIS", bases::ENUM),
            field(Some(bases::LANTERN), "AXIS", bases::ENUM),
            field(Some(bases::CHAIN), "SHAPES", "Ljava/util/Map;"),
            field(Some(bases::CHAIN), "WATERLOGGED", bases::ENUM),
            field(
                Some(bases::CHAIN),
                "AXIS",
                "[Lnet/minecraft/world/level/block/state/properties/EnumProperty;",
            ),
        ] {
            assert!(!chain.is(&other), "{other:?}");
        }
    }

    /// Only the three bed properties, as `AbstractBedBlock`'s own, by their
    /// exact descriptors. An array-typed field of the same name is another field.
    #[test]
    fn only_the_typed_bed_properties_are_read_past() {
        let key = |owner: Owner, name: &str, descriptor: &str| FieldKey {
            owner,
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let bed = || Owner::Class(bases::ABSTRACT_BED.into());
        for (name, descriptor) in [
            ("PART", bases::ENUM),
            ("FACING", bases::ENUM),
            ("OCCUPIED", bases::BOOLEAN),
        ] {
            assert!(bed_property(&key(bed(), name, descriptor)), "{name}");
            let array = format!("[{descriptor}");
            assert!(!bed_property(&key(bed(), name, &array)), "{name}");
            assert!(!bed_property(&key(Owner::Target, name, descriptor)));
            let other = Owner::Class(bases::DOUBLE_PLANT.into());
            assert!(!bed_property(&key(other, name, descriptor)), "{name}");
        }
        for (name, descriptor) in [
            ("PART", bases::BOOLEAN),
            ("OCCUPIED", bases::ENUM),
            ("HALF", bases::ENUM),
            (DEFINITION_FIELD, DEFINITION_DESC),
        ] {
            assert!(!bed_property(&key(bed(), name, descriptor)), "{name}");
        }
    }

    #[test]
    fn a_reflective_operation_requires_its_exact_caller() {
        let getter = "getWrapperLookup$fzzy_config";
        assert!(
            reviewed_site(Handler::Subtle, CONFIG.0, getter)
                .unwrap()
                .1
                .contains(&"java/lang/reflect/Field#get")
        );
        assert!(
            !reviewed_site(Handler::Subtle, CONFIG.0, getter)
                .unwrap()
                .1
                .contains(&"java/lang/reflect/Field#set")
        );
        assert!(reviewed_site(Handler::Subtle, CONFIG.0, "getWrapperLookup").is_none());
        assert!(reviewed_site(Handler::Subtle, "other/ConfigApiImpl", getter).is_none());
        assert!(reviewed_site(Handler::Axiom, CONFIG.0, getter).is_none());
        assert!(reviewed_site(Handler::Shape, ZSTD.0, "defaultCompressionLevel").is_none());
        assert_eq!(
            reviewed_site(Handler::AxiomPlant, ZSTD.0, "defaultCompressionLevel"),
            reviewed_site(Handler::Axiom, ZSTD.0, "defaultCompressionLevel")
        );
        assert!(reviewed_site(Handler::AxiomPlant, ZSTD.0, "compress").is_none());
        assert_eq!(
            reviewed_site(Handler::AxiomTrigger, ZSTD.0, "defaultCompressionLevel"),
            reviewed_site(Handler::Axiom, ZSTD.0, "defaultCompressionLevel")
        );
        assert_eq!(
            reviewed_site(
                Handler::AxiomTrigger,
                AXIOM_SERVER.0,
                "calculatePermissions"
            ),
            Some((AXIOM_SERVER, &["java/lang/reflect/Method#invoke"][..]))
        );
        // A third method invokes the same Method. No reviewed handler reaches it.
        assert!(
            reviewed_site(
                Handler::AxiomTrigger,
                AXIOM_SERVER.0,
                "usingDeprecatedAxiomStarPermission"
            )
            .is_none()
        );
        assert!(
            reviewed_site(Handler::AxiomPlant, AXIOM_SERVER.0, "calculatePermissions").is_none()
        );
        assert!(reviewed_site(Handler::AxiomPlant, CONFIG.0, getter).is_none());
        assert!(
            reviewed_site(
                Handler::AxiomPlant,
                "org/slf4j/LoggerFactory",
                "findPossibleStaticLoggerBinderPathSet"
            )
            .is_none()
        );
    }

    /// The real Mixin, read as the launch's gate reads it: Axiom's own slf4j
    /// is found, so the shared rule alone refuses `DoublePlantBlock`'s statics.
    #[test]
    #[ignore = "requires the 26.3 client jars"]
    fn real_axiom_double_plant_mixin_keeps_the_declared_half() {
        use std::io::Read;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("Axiom-6.2.0-for-MC26.3.jar")).unwrap();
        let mut zip = zip::ZipArchive::new(jar).unwrap();
        let mut classes = std::collections::BTreeMap::new();
        let mut plant = Vec::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let path = entry.name().unwrap().into_owned();
            let Some(name) = path.strip_suffix(".class").map(str::to_owned) else {
                continue;
            };
            // Everything `setPlacedBy`'s closure reaches in the jar.
            if name != AXIOM_PLANT.0
                && name != "com/moulberry/axiom/Axiom"
                && !name.starts_with("com/moulberry/axiom/configuration/")
                && !name.starts_with("org/slf4j/")
            {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            classes.insert(name.clone(), ClassFile::parse(&bytes).unwrap());
            if name == AXIOM_PLANT.0 {
                plant = bytes;
            }
        }
        let reach = bases::clinit_reach(bases::DOUBLE_PLANT).unwrap();
        let lookup = |name: &str| classes.get(name);
        let summary = mixin_handlers::summarize(AXIOM_PLANT.0, &lookup);
        let placed = summary
            .members
            .iter()
            .find(|m| m.name == "setPlacedBy")
            .unwrap();
        assert!(placed.effects.array_stores);
        assert!(!summary.keeps_declared_statics(&lookup, &reach));
        assert!(declared_statics_kept(
            bases::DOUBLE_PLANT,
            &summary,
            &lookup,
            &reach
        ));
        assert!(!declared_statics_kept(
            BLOCK_CLASS,
            &summary,
            &lookup,
            &reach
        ));

        // The same code under any other bytes has not been read.
        plant[5] ^= 1;
        let mut changed = classes.clone();
        changed.insert(AXIOM_PLANT.0.into(), ClassFile::parse(&plant).unwrap());
        let lookup = |name: &str| changed.get(name);
        let summary = mixin_handlers::summarize(AXIOM_PLANT.0, &lookup);
        assert!(!declared_statics_kept(
            bases::DOUBLE_PLANT,
            &summary,
            &lookup,
            &reach
        ));
    }

    /// Beautify's Rope extends ChainBlock, whose statics Carpet's real Mixin
    /// leaves alone: the shared rule alone refuses them for the enum arrays.
    #[test]
    #[ignore = "requires the 26.3 client jars"]
    fn real_carpet_chain_mixin_keeps_the_declared_axis() {
        use std::io::Read;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("fabric-carpet-26.3+v260915.jar")).unwrap();
        let mut zip = zip::ZipArchive::new(jar).unwrap();
        let mut classes = std::collections::BTreeMap::new();
        let mut chain = Vec::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let path = entry.name().unwrap().into_owned();
            let Some(name) = path.strip_suffix(".class").map(str::to_owned) else {
                continue;
            };
            if name != CARPET_CHAIN.0
                && name != "carpet/fakes/BlockPistonBehaviourInterface"
                && !name.starts_with("carpet/CarpetSettings")
            {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            classes.insert(name.clone(), ClassFile::parse(&bytes).unwrap());
            if name == CARPET_CHAIN.0 {
                chain = bytes;
            }
        }
        let reach = bases::clinit_reach(bases::CHAIN).unwrap();
        let lookup = |name: &str| classes.get(name);
        let summary = mixin_handlers::summarize(CARPET_CHAIN.0, &lookup);
        let sticky = summary
            .members
            .iter()
            .find(|m| m.name == "isStickyToNeighbor")
            .unwrap();
        assert!(sticky.effects.array_stores && !sticky.effects.cut);
        assert!(!summary.keeps_declared_statics(&lookup, &reach));
        let kept = |target: &str| declared_statics_kept(target, &summary, &lookup, &reach);
        assert!(kept(bases::CHAIN));
        assert!(!kept(bases::LANTERN));

        // The same code under any other bytes has not been read.
        chain[5] ^= 1;
        let mut changed = classes.clone();
        changed.insert(CARPET_CHAIN.0.into(), ClassFile::parse(&chain).unwrap());
        let lookup = |name: &str| changed.get(name);
        let summary = mixin_handlers::summarize(CARPET_CHAIN.0, &lookup);
        assert!(!declared_statics_kept(
            bases::CHAIN,
            &summary,
            &lookup,
            &reach
        ));
    }

    #[test]
    fn default_review_is_specific_to_the_reflective_site() {
        for (h, caller, member, op) in [
            (
                Handler::Claims,
                FIELD_LOOKUP,
                "getFieldReflection",
                "java/lang/Class#getDeclaredField",
            ),
            (
                Handler::Puzzles,
                FACTORY,
                "<clinit>",
                "java/lang/invoke/MethodType#methodType",
            ),
            (
                Handler::Puzzles,
                FACTORY,
                "lambda$create$0",
                "java/lang/reflect/Proxy#newProxyInstance",
            ),
            (
                Handler::Puzzles,
                FACTORY,
                "lambda$createResult$0",
                "java/lang/reflect/Proxy#newProxyInstance",
            ),
            (
                Handler::XaeroBed,
                XAERO_GENERATOR,
                "<init>",
                "java/lang/invoke/MethodHandles#lookup",
            ),
        ] {
            assert_eq!(
                reviewed_site(h, caller.0, member),
                Some((caller, &[op][..]))
            );
            assert!(reviewed_site(h, caller.0, "setReflectFieldValue").is_none());
            assert!(reviewed_site(h, SERVER_CORE.0, member).is_none());
            assert!(reviewed_site(Handler::Ordinary, caller.0, member).is_none());
        }
        // The generator's own use of the Lookup was not reviewed.
        assert!(reviewed_site(Handler::XaeroBed, XAERO_GENERATOR.0, "generate").is_none());
        assert!(reviewed_site(Handler::XaeroBed, XAERO_BUS.0, "<init>").is_none());
        assert!(reviewed_site(Handler::XaeroBed, ZSTD.0, "defaultCompressionLevel").is_none());
    }

    #[test]
    #[ignore = "requires the 26.3 client jars"]
    fn real_block_state_pins_reject_changed_bytes() {
        use std::io::Read;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        for (jar, pins) in [
            (
                "puzzleslib-v26.3.19-mc26.3.x+fabric.jar",
                vec![PUZZLES, FACTORY, LEVEL_EVENTS],
            ),
            (
                "open-parties-and-claims-fabric-26.3-0.34.1.jar",
                vec![CLAIMS, FIELD_LOOKUP, SERVER_CORE],
            ),
            ("modernfix-5.27.21-build.1.jar", vec![MODEL]),
            ("moreculling-fabric-26.3-1.9.2.jar", vec![SHAPE]),
            (
                "Axiom-6.2.0-for-MC26.3.jar",
                vec![
                    AXIOM,
                    AXIOM_PLANT,
                    AXIOM_LANTERN,
                    AXIOM_FALL,
                    AXIOM_STEP,
                    AXIOM_SERVER,
                    AXIOM_CLIENT,
                    ZSTD,
                ],
            ),
            ("fabric-carpet-26.3+v260915.jar", vec![CARPET_CHAIN]),
            (
                "SubtleEffects-fabric-26.3-1.15.3.jar",
                [SUBTLE, SUBTLE_HIVE]
                    .into_iter()
                    .chain(SUBTLE_HELPERS.iter().copied())
                    .collect(),
            ),
            ("fzzy_config-0.7.7+fix3+26.3.jar", vec![CONFIG]),
        ] {
            let mut zip =
                zip::ZipArchive::new(std::fs::File::open(root.join(jar)).unwrap()).unwrap();
            for pin in pins {
                let mut bytes = Vec::new();
                zip.by_name(&format!("{}.class", pin.0))
                    .unwrap()
                    .read_to_end(&mut bytes)
                    .unwrap();
                let file = ClassFile::parse(&bytes).unwrap();
                assert!(matches_pin(&file, pin), "{}", pin.0);
                bytes[5] ^= 1;
                let changed = ClassFile::parse(&bytes).unwrap();
                assert!(!matches_pin(&changed, pin));
                assert!(matches_pin(&file, pin));
            }
        }
    }
}
