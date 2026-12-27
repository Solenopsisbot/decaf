//! What the launch does to 26.3's attribute builders: `LivingEntity.createLivingAttributes()`,
//! `Mob.createMobAttributes()` and `AttributeSupplier.Builder`.
//!
//! **What 26.3 does** (`javap -c -p` of the 26.3 game jar):
//!
//! - `createLivingAttributes()` is `AttributeSupplier.builder()` and one `add(holder)` for each
//!   of [`LIVING_ATTRIBUTES`], in that order, with one return.
//! - `createMobAttributes()` is `createLivingAttributes().add(Attributes.FOLLOW_RANGE, 16.0)`.
//! - `Builder.add` makes an `AttributeInstance`, whose constructor reads
//!   `holder.value().getDefaultValue()`, and puts it in a Guava map builder. It returns `this`.
//!
//! Decaf weaves no Mixin into a game class, so each one that real Fabric would run in these
//! bodies must be known. BetterEnd's `LivingEntityMixin` injects at the return of
//! `createLivingAttributes`. Its whole handler is
//! `EndAttributes.addLivingEntityAttributes((Builder) info.getReturnValue())`: it neither
//! cancels nor replaces the return. That file is known by its SHA-256, and only when the launch is
//! certain that it applies. [`StdHost::living_attributes`] then names the mod's method, and the
//! caller has to run the mod's own bytecode there. Other content under that name, an open vote
//! and any other Mixin in these bodies refuse the answer.

use crate::runtime::{MethodRef, StdHost, Value};

const LIVING: &str = "net/minecraft/world/entity/LivingEntity";
const MOB: &str = "net/minecraft/world/entity/Mob";
const SUPPLIER: &str = "net/minecraft/world/entity/ai/attributes/AttributeSupplier";
const BUILDER: &str = "net/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder";
const INSTANCE: &str = "net/minecraft/world/entity/ai/attributes/AttributeInstance";
const ATTRIBUTE: &str = "net/minecraft/world/entity/ai/attributes/Attribute";
const CREATE: &str = "()Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;";

const BETTER_END: &str = "org/betterx/betterend/mixin/common/LivingEntityMixin";
const BETTER_END_SHA256: &str = "81aa7cecb8556210e776d073f59bd544a0e20667082f31c4190a465602ba03f1";

/// The `Attributes` constants `createLivingAttributes()` adds, in its order.
pub const LIVING_ATTRIBUTES: [&str; 26] = [
    "MAX_HEALTH",
    "KNOCKBACK_RESISTANCE",
    "MOVEMENT_SPEED",
    "ARMOR",
    "ARMOR_TOUGHNESS",
    "MAX_ABSORPTION",
    "STEP_HEIGHT",
    "SCALE",
    "GRAVITY",
    "SAFE_FALL_DISTANCE",
    "FALL_DAMAGE_MULTIPLIER",
    "JUMP_STRENGTH",
    "ENTITY_INTERACTION_RANGE",
    "OXYGEN_BONUS",
    "BURNING_TIME",
    "EXPLOSION_KNOCKBACK_RESISTANCE",
    "WATER_MOVEMENT_EFFICIENCY",
    "MOVEMENT_EFFICIENCY",
    "ATTACK_KNOCKBACK",
    "CAMERA_DISTANCE",
    "WAYPOINT_TRANSMIT_RANGE",
    "BOUNCINESS",
    "AIR_DRAG_MODIFIER",
    "FRICTION_MODIFIER",
    "NAME_TAG_DISTANCE",
    "BELOW_NAME_DISTANCE",
];

/// A mod's `static Builder name(Builder)` that runs at the return of `createLivingAttributes()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReturnHandler {
    /// Binary name, as a class loader takes it.
    pub class: &'static str,
    pub name: &'static str,
}

const BETTER_END_HANDLER: ReturnHandler = ReturnHandler {
    class: "org.betterx.betterend.registry.EndAttributes",
    name: "addLivingEntityAttributes",
};

/// The members `add` and the constructor run.
const BUILDER_BODIES: [(&str, &str, &str); 7] = [
    (BUILDER, "<init>", "()V"),
    (
        BUILDER,
        "create",
        "(Lnet/minecraft/core/Holder;)Lnet/minecraft/world/entity/ai/attributes/AttributeInstance;",
    ),
    (
        BUILDER,
        "add",
        "(Lnet/minecraft/core/Holder;)Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;",
    ),
    (
        BUILDER,
        "add",
        "(Lnet/minecraft/core/Holder;D)Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier$Builder;",
    ),
    (
        INSTANCE,
        "<init>",
        "(Lnet/minecraft/core/Holder;Ljava/util/function/Consumer;)V",
    ),
    (INSTANCE, "setBaseValue", "(D)V"),
    (ATTRIBUTE, "getDefaultValue", "()D"),
];

impl StdHost {
    /// How to replay `createLivingAttributes()`, and `createMobAttributes()` for `mob`: `None`
    /// when a Mixin may change it, else the mod method to run at the return, if any.
    pub fn living_attributes(&self, mob: bool) -> Option<Option<ReturnHandler>> {
        let none = |_: &str| false;
        if !self.attribute_builder_exact()
            || !self.game_method_untouched(SUPPLIER, "builder", CREATE, &none)
            || mob && !self.game_method_untouched(MOB, "createMobAttributes", CREATE, &none)
            || !self.game_method_untouched(LIVING, "createLivingAttributes", CREATE, &|mixin| {
                self.better_end_attributes_known(mixin)
            })
        {
            return None;
        }
        let edits = self.possible_mixins(LIVING)?;
        Some(
            edits
                .iter()
                .any(|edit| edit.summary.mixin == BETTER_END)
                .then_some(BETTER_END_HANDLER),
        )
    }

    /// Whether `mixin` is the BetterEnd file read above and certainly applies.
    fn better_end_attributes_known(&self, mixin: &str) -> bool {
        mixin == BETTER_END
            && crate::runtime::graph_mixins::digest(BETTER_END_SHA256)
                .is_some_and(|digest| self.launch_mixin_is(mixin, &digest))
            && self.launch_mixin_decisions().is_some_and(|launch| {
                launch
                    .mixins_targeting(LIVING)
                    .iter()
                    .any(|(name, certain)| *certain && name == mixin)
            })
    }

    /// Whether 26.3's own bodies run when a mod makes a `Builder` and adds to it.
    pub fn attribute_builder_exact(&self) -> bool {
        BUILDER_BODIES
            .iter()
            .all(|(owner, name, desc)| self.game_method_untouched(owner, name, desc, &|_| false))
    }

    /// Whether 26.3's own body of this `Attribute` member runs.
    pub fn attribute_member_exact(&self, r: &MethodRef) -> bool {
        r.owner == ATTRIBUTE
            && self.game_method_untouched(ATTRIBUTE, &r.name, &r.descriptor, &|_| false)
    }

    /// Whether `holder` is one of the `Attributes` constants.
    pub fn is_vanilla_attribute_holder(&self, holder: &Value) -> bool {
        crate::runtime::vanilla_holders::attribute_id(holder).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, LaunchMixinDecisions, Selection};
    use std::collections::{BTreeMap, BTreeSet};

    const HEAD: &str = "import org.spongepowered.asm.mixin.*; \
         import org.spongepowered.asm.mixin.injection.*; \
         import org.spongepowered.asm.mixin.injection.callback.*; ";

    fn inject(package: &str, class: &str, target: &str, method: &str) -> (String, String) {
        (
            format!("{}/{class}.java", package.replace('.', "/")),
            format!(
                "package {package}; {HEAD} @Mixin(targets = \"{}\") public class {class} {{ \
                 @Inject(method = \"{method}\", at = @At(\"RETURN\"), cancellable = true) \
                 private static void h(CallbackInfo info) {{}} }}",
                target.replace('/', ".")
            ),
        )
    }

    fn classes(name: &str, sources: &[(String, String)]) -> Option<BTreeMap<String, ClassFile>> {
        let sources: Vec<_> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        Some(
            javac(name, &sources)?
                .into_iter()
                .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
                .collect(),
        )
    }

    /// A launch that selects `(mixin, target, vote)` and gives real Mixin `digests`.
    fn launch(
        classes: &BTreeMap<String, ClassFile>,
        selected: &[(&str, &str, &str)],
        digests: &[(&str, [u8; 32])],
    ) -> StdHost {
        let rows: BTreeMap<String, BTreeSet<String>> = selected
            .iter()
            .map(|(mixin, target, _)| ((*mixin).to_owned(), [(*target).to_owned()].into()))
            .collect();
        let mut selection = Selection::build(&rows, vec![], &|name| classes.get(name));
        let mut files = LaunchClasses::default();
        for (name, digest) in digests {
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft: vec![],
            };
            files.mixins.insert((*name).to_owned(), (*digest, edges));
        }
        selection.launch_classes = Some(files);
        let votes: Vec<String> = selected
            .iter()
            .map(|(mixin, target, vote)| format!("{mixin}\t{vote}\t{target}"))
            .collect();
        let mut host = StdHost::new();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&votes).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    #[test]
    fn the_added_constants_are_vanilla_attribute_holders() {
        let host = StdHost::new();
        let seen: BTreeSet<_> = LIVING_ATTRIBUTES.iter().collect();
        assert_eq!(seen.len(), LIVING_ATTRIBUTES.len());
        for name in LIVING_ATTRIBUTES.into_iter().chain(["FOLLOW_RANGE"]) {
            let holder = crate::runtime::vanilla_holders::static_field(&MethodRef {
                owner: "net/minecraft/world/entity/ai/attributes/Attributes".into(),
                name: name.into(),
                descriptor: "Lnet/minecraft/core/Holder;".into(),
            })
            .unwrap_or_else(|| panic!("{name}"));
            assert!(host.is_vanilla_attribute_holder(&holder), "{name}");
        }
        assert!(!host.is_vanilla_attribute_holder(&Value::Ref(None)));
    }

    #[test]
    fn without_mixins_the_vanilla_bodies_run() {
        let mut host = StdHost::new();
        assert_eq!(host.living_attributes(true), Some(None));
        assert_eq!(host.living_attributes(false), Some(None));
        host.install_game_mixins(GameMixins::Pending);
        assert_eq!(host.living_attributes(true), None);
        assert!(!host.attribute_builder_exact());
    }

    /// Only the pinned file, certain to apply, names its handler.
    #[test]
    fn better_ends_handler_is_known_by_its_file_and_vote() {
        let (package, class) = BETTER_END.rsplit_once('/').unwrap();
        let source = inject(
            &package.replace('/', "."),
            class,
            LIVING,
            "createLivingAttributes",
        );
        let Some(classes) = classes("better-end-attributes", &[source]) else {
            return;
        };
        let digest = crate::runtime::graph_mixins::digest(BETTER_END_SHA256).unwrap();
        for (vote, digests, expected) in [
            ("1", vec![], None),
            ("1", vec![(BETTER_END, [0; 32])], None),
            ("0", vec![(BETTER_END, digest)], None),
            (
                "1",
                vec![(BETTER_END, digest)],
                Some(Some(BETTER_END_HANDLER)),
            ),
        ] {
            let host = launch(&classes, &[(BETTER_END, LIVING, vote)], &digests);
            assert_eq!(host.living_attributes(true), expected, "{vote} {digests:?}");
            assert_eq!(host.living_attributes(false), expected);
        }
    }

    #[test]
    fn any_other_mixin_in_these_bodies_refuses() {
        let cases = [
            ("OnLiving", LIVING, "createLivingAttributes", None, None),
            (
                "OnMob",
                MOB,
                "createMobAttributes",
                None,
                Some(None::<ReturnHandler>),
            ),
            ("OnAdd", BUILDER, "add", None, None),
            ("OnInstance", INSTANCE, "setBaseValue", None, None),
            // One elsewhere on the class changes nothing.
            ("Elsewhere", LIVING, "tick", Some(None), Some(None)),
        ];
        let sources: Vec<_> = cases
            .iter()
            .map(|(class, target, method, ..)| inject("demo", class, target, method))
            .collect();
        let Some(classes) = classes("other-attribute-mixins", &sources) else {
            return;
        };
        for (class, target, _, mob, living) in cases {
            let mixin = format!("demo/{class}");
            // An open vote is as good as a certain one: it may apply.
            for vote in ["1", "0"] {
                let host = launch(&classes, &[(&mixin, target, vote)], &[]);
                assert_eq!(host.living_attributes(true), mob, "{class} {vote}");
                assert_eq!(host.living_attributes(false), living, "{class} {vote}");
            }
        }
    }
}
