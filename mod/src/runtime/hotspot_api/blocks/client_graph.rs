//! Narrow observations about 26.3 handlers on Block, ChainBlock,
//! DoublePlantBlock, LanternBlock, TurtleEggBlock, AbstractBedBlock and
//! BlockStateBase.
//! Keep every selector, plugin, initialization and write check. A review never stands in for
//! the walk: a handler that was not read to its end is refused here as everywhere.
use super::{hooks::STATE_BASE, *};
use crate::runtime::mixin_handlers::{FieldKey, MixinSummary, Owner};
use std::sync::Arc;

type Pin = (&'static str, &'static str);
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
const MODEL: Pin = (
    "org/embeddedt/modernfix/common/mixin/perf/dynamic_resources/MixinBlockState",
    "e34d44cead9fd489a4a17fac70cc172ad2a5e3421da9913e8f8b19d8b2b53504",
);
const SHAPE: Pin = (
    "ca/fxco/moreculling/mixin/models/cullshape/BlockStateBase_cullShapeMixin",
    "d3e11fec10f0931c60ecff5166e53cb13ffc0601fe11e6786d8c468a917b17df",
);
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Handler {
    Ordinary,
    Model,
    Shape,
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
    if target != STATE_BASE {
        return None;
    }
    [(Handler::Model, MODEL), (Handler::Shape, SHAPE)]
        .into_iter()
        .find(|(_, pin)| pin.0 == name)
}

impl Review {
    pub(super) fn for_mixin(ctx: &HostContext<'_, '_>, target: &str, name: &str) -> Self {
        let pinned = candidate(target, name).filter(|(_, pin)| {
            !ctx.runtime.host.is_neoforge_game_classes()
                && ctx
                    .runtime
                    .mixin_class(name)
                    .is_some_and(|file| matches_pin(file, *pin))
        });
        Self {
            summary: ctx.handler_summary(target, name),
            handler: pinned.map_or(Handler::Ordinary, |(handler, _)| handler),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_are_member_and_target_specific() {
        let review = |handler| Review {
            handler,
            summary: crate::runtime::mixin_handlers::summarize("unread", &|_| None),
        };
        for pin in [MODEL, SHAPE] {
            assert_eq!(candidate(STATE_BASE, pin.0).unwrap().1, pin);
            assert!(candidate(STATE, pin.0).is_none());
            assert!(candidate(BLOCK_CLASS, pin.0).is_none());
            assert!(candidate(STATE_BASE, &format!("{}2", pin.0)).is_none());
        }
        let mut f = FieldKey {
            owner: Owner::Target,
            name: "DIRECTIONS".into(),
            descriptor: "[Lnet/minecraft/core/Direction;".into(),
        };
        assert!(review(Handler::Shape).shape_input(&f));
        assert!(!review(Handler::Ordinary).shape_input(&f));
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
    #[ignore = "requires the 26.3 client jars"]
    fn real_block_state_pins_reject_changed_bytes() {
        use std::io::Read;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        for (jar, pins) in [
            ("modernfix-5.27.21-build.1.jar", vec![MODEL]),
            ("moreculling-fabric-26.3-1.9.2.jar", vec![SHAPE]),
            ("Axiom-6.2.0-for-MC26.3.jar", vec![AXIOM_FALL, AXIOM_STEP]),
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
