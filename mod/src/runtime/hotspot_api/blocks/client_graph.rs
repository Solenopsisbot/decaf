//! Narrow observations about 26.3 handlers on Block, DoublePlantBlock and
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
const MODEL: Pin = (
    "org/embeddedt/modernfix/common/mixin/perf/dynamic_resources/MixinBlockState",
    "e34d44cead9fd489a4a17fac70cc172ad2a5e3421da9913e8f8b19d8b2b53504",
);
const SHAPE: Pin = (
    "ca/fxco/moreculling/mixin/models/cullshape/BlockStateBase_cullShapeMixin",
    "d3e11fec10f0931c60ecff5166e53cb13ffc0601fe11e6786d8c468a917b17df",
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

fn candidate(target: &str, name: &str) -> Option<(Handler, Pin)> {
    if target == BLOCK_CLASS {
        return [(Handler::Puzzles, PUZZLES), (Handler::Claims, CLAIMS)]
            .into_iter()
            .find(|(_, pin)| pin.0 == name);
    }
    if target == bases::DOUBLE_PLANT {
        return (name == AXIOM_PLANT.0).then_some((Handler::AxiomPlant, AXIOM_PLANT));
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

/// [`MixinSummary::keeps_declared_statics`] for `summary` woven into
/// `target`, with one array store read past.
///
/// That rule refuses a member that reads a target field while its closure
/// stores into any array: the array might be one a static holds. In
/// [`AXIOM_PLANT`]'s `setPlacedBy` the read is `stateDefinition`, an instance
/// field, and the store is in slf4j 1.x's `LoggerFactory.<clinit>`, which Axiom
/// bundles and `Axiom.<clinit>` reaches. The pinned bytecode only calls
/// `getOwner()` on the definition and compares the answer. Neither is stored or
/// passed on, so no array store is handed anything read from the target.
///
/// This is about that read of that exact class. A read of any other target
/// field, `HALF` included, is refused as before, and so is every other way
/// to change a static.
pub(crate) fn declared_statics_kept<'a>(
    target: &str,
    summary: &MixinSummary,
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
    reach: &ClinitReach,
) -> bool {
    let compared = target == bases::DOUBLE_PLANT
        && summary.mixin == AXIOM_PLANT.0
        && lookup(AXIOM_PLANT.0).is_some_and(|file| matches_pin(file, AXIOM_PLANT));
    summary.keeps_declared_statics_past(lookup, reach, &|field| {
        compared
            && field.owner == Owner::Target
            && field.name == DEFINITION_FIELD
            && field.descriptor == DEFINITION_DESC
    })
}

/// What [`declared_statics_kept`] adds to a launch selection's stored verdicts.
pub(super) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"declared-statics-past-v1");
    sink(AXIOM_PLANT.0.as_bytes());
    sink(AXIOM_PLANT.1.as_bytes());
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
            || (matches!(handler, Handler::Axiom | Handler::AxiomPlant) && !helper(AXIOM_CLIENT))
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
                Handler::Puzzles | Handler::Claims | Handler::AxiomPlant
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
    if matches!(handler, Handler::Axiom | Handler::AxiomPlant)
        && class == ZSTD.0
        && method == "defaultCompressionLevel"
    {
        return Some((
            ZSTD,
            &["native method com/github/luben/zstd/Zstd#defaultCompressionLevel"],
        ));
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
        for h in [Handler::Ordinary, Handler::Shape, Handler::Model] {
            assert!(!review(h).default_reflection_kept());
        }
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
        ] {
            assert_eq!(
                reviewed_site(h, caller.0, member),
                Some((caller, &[op][..]))
            );
            assert!(reviewed_site(h, caller.0, "setReflectFieldValue").is_none());
            assert!(reviewed_site(h, SERVER_CORE.0, member).is_none());
            assert!(reviewed_site(Handler::Ordinary, caller.0, member).is_none());
        }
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
                vec![AXIOM, AXIOM_PLANT, AXIOM_CLIENT, ZSTD],
            ),
            (
                "SubtleEffects-fabric-26.3-1.15.3.jar",
                std::iter::once(SUBTLE)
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
