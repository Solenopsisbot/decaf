//! What the launch does to 26.3's attribute builders: `LivingEntity.createLivingAttributes()`,
//! the `Mob`, `Monster`, `Animal` and `AbstractHorse` factories that call it ([`Factory`]), and
//! `AttributeSupplier.Builder`.
//!
//! **What 26.3 does** (`javap -c -p` of the 26.3 game jar):
//!
//! - `createLivingAttributes()` is `AttributeSupplier.builder()` and one `add(holder)` for each
//!   of [`LIVING_ATTRIBUTES`], in that order, with one return.
//! - `createMobAttributes()` is `createLivingAttributes().add(Attributes.FOLLOW_RANGE, 16.0)`.
//! - `Monster.createMonsterAttributes()` is
//!   `Mob.createMobAttributes().add(Attributes.ATTACK_DAMAGE)`.
//! - `Animal.createAnimalAttributes()` is
//!   `Mob.createMobAttributes().add(Attributes.TEMPT_RANGE, 10.0)`.
//! - `AbstractHorse.createBaseHorseAttributes()` is `Animal.createAnimalAttributes()` and the six
//!   `add(holder, base)` of [`Factory::adds`]. `SkeletonHorse` inherits it.
//! - `AbstractCow.createAttributes()` is `Animal.createAnimalAttributes()` and two
//!   `add(holder, base)`.
//! - A static method is inherited, so a mod's subclass of `TamableAnimal`, `Skeleton` or
//!   `AbstractChestedHorse` reaches the factory of `Mob`, `Monster` or `AbstractHorse` through it.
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
const MONSTER: &str = "net/minecraft/world/entity/monster/Monster";
const ANIMAL: &str = "net/minecraft/world/entity/animal/Animal";
const ABSTRACT_HORSE: &str = "net/minecraft/world/entity/animal/equine/AbstractHorse";
const SKELETON_HORSE: &str = "net/minecraft/world/entity/animal/equine/SkeletonHorse";
const PATHFINDER: &str = "net/minecraft/world/entity/PathfinderMob";
const AGEABLE: &str = "net/minecraft/world/entity/AgeableMob";
const TAMABLE: &str = "net/minecraft/world/entity/TamableAnimal";
const COW: &str = "net/minecraft/world/entity/animal/cow/AbstractCow";
const CHESTED_HORSE: &str = "net/minecraft/world/entity/animal/equine/AbstractChestedHorse";
const SKELETON: &str = "net/minecraft/world/entity/monster/skeleton/Skeleton";
const ABSTRACT_SKELETON: &str = "net/minecraft/world/entity/monster/skeleton/AbstractSkeleton";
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

/// A 26.3 call this module knows that makes a builder with its attributes added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factory {
    Living,
    Mob,
    Monster,
    Animal,
    BaseHorse,
    /// `AbstractHorse`'s factory, called through `SkeletonHorse`. The bridge names a call by the
    /// first game class a mod class's own chain reaches, so this is the call of a mod's subclass
    /// of `SkeletonHorse`. That class declares no such method in 26.3 and extends `AbstractHorse`
    /// directly, so the inherited body runs unless a Mixin adds one to `SkeletonHorse`.
    SkeletonHorse,
    /// The same for `AbstractHorse`'s factory called through `AbstractChestedHorse`, which
    /// extends it directly. Its own factory has another name.
    ChestedHorse,
    /// `AbstractCow.createAttributes()`.
    Cow,
    /// `Mob`'s factory called through `TamableAnimal` ([`Factory::passes`]).
    TamableMob,
    /// `Monster`'s factory called through `Skeleton` ([`Factory::passes`]).
    SkeletonMonster,
}

impl Factory {
    const ALL: [Self; 10] = [
        Self::Living,
        Self::Mob,
        Self::Monster,
        Self::Animal,
        Self::BaseHorse,
        Self::SkeletonHorse,
        Self::ChestedHorse,
        Self::Cow,
        Self::TamableMob,
        Self::SkeletonMonster,
    ];

    /// The factory a call names by its owner. Any other subclass
    /// (`Zombie.createMonsterAttributes`) is not known.
    pub fn of(owner: &str, name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|factory| factory.method() == (owner, name))
    }

    /// The class a call names, and the method.
    fn method(self) -> (&'static str, &'static str) {
        match self {
            Self::Living => (LIVING, "createLivingAttributes"),
            Self::Mob => (MOB, "createMobAttributes"),
            Self::Monster => (MONSTER, "createMonsterAttributes"),
            Self::Animal => (ANIMAL, "createAnimalAttributes"),
            Self::BaseHorse => (ABSTRACT_HORSE, "createBaseHorseAttributes"),
            Self::SkeletonHorse => (SKELETON_HORSE, "createBaseHorseAttributes"),
            Self::ChestedHorse => (CHESTED_HORSE, "createBaseHorseAttributes"),
            Self::Cow => (COW, "createAttributes"),
            Self::TamableMob => (TAMABLE, "createMobAttributes"),
            Self::SkeletonMonster => (SKELETON, "createMonsterAttributes"),
        }
    }

    /// The superclasses, after the class the call names, that the JVM looks in before it finds
    /// an inherited factory (JVMS 5.4.3.3). None declares it in 26.3. A Mixin that added one to
    /// any of them would answer the call instead.
    fn passes(self) -> &'static [&'static str] {
        match self {
            Self::TamableMob => &[ANIMAL, AGEABLE, PATHFINDER],
            Self::SkeletonMonster => &[ABSTRACT_SKELETON],
            _ => &[],
        }
    }

    /// Every factory the call goes through, the innermost first and this one last.
    pub fn chain(self) -> &'static [Self] {
        match self {
            Self::Living => &[Self::Living],
            Self::Mob => &[Self::Living, Self::Mob],
            Self::Monster => &[Self::Living, Self::Mob, Self::Monster],
            Self::Animal => &[Self::Living, Self::Mob, Self::Animal],
            Self::BaseHorse => &[Self::Living, Self::Mob, Self::Animal, Self::BaseHorse],
            Self::SkeletonHorse => &[
                Self::Living,
                Self::Mob,
                Self::Animal,
                Self::BaseHorse,
                Self::SkeletonHorse,
            ],
            Self::ChestedHorse => &[
                Self::Living,
                Self::Mob,
                Self::Animal,
                Self::BaseHorse,
                Self::ChestedHorse,
            ],
            Self::Cow => &[Self::Living, Self::Mob, Self::Animal, Self::Cow],
            Self::TamableMob => &[Self::Living, Self::Mob, Self::TamableMob],
            Self::SkeletonMonster => &[
                Self::Living,
                Self::Mob,
                Self::Monster,
                Self::SkeletonMonster,
            ],
        }
    }

    /// What the body adds, in order, to the builder of the factory it calls: a constant of
    /// `Attributes`, and the base value where it passes one. `createLivingAttributes()` calls no
    /// other factory; its own are [`LIVING_ATTRIBUTES`].
    pub fn adds(self) -> &'static [(&'static str, Option<f64>)] {
        match self {
            Self::Living
            | Self::SkeletonHorse
            | Self::ChestedHorse
            | Self::TamableMob
            | Self::SkeletonMonster => &[],
            Self::Mob => &[("FOLLOW_RANGE", Some(16.0))],
            Self::Monster => &[("ATTACK_DAMAGE", None)],
            Self::Animal => &[("TEMPT_RANGE", Some(10.0))],
            Self::BaseHorse => &[
                ("JUMP_STRENGTH", Some(0.7)),
                ("MAX_HEALTH", Some(53.0)),
                // 26.3 stores the float 0.225 widened to a double.
                ("MOVEMENT_SPEED", Some(0.22499999403953552)),
                ("STEP_HEIGHT", Some(1.0)),
                ("SAFE_FALL_DISTANCE", Some(6.0)),
                ("FALL_DAMAGE_MULTIPLIER", Some(0.5)),
            ],
            Self::Cow => &[
                ("MAX_HEALTH", Some(10.0)),
                // The float 0.2 widened to a double.
                ("MOVEMENT_SPEED", Some(0.20000000298023224)),
            ],
        }
    }
}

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
    /// How to replay `factory`: `None` when a Mixin may change it or a factory it calls, else the
    /// mod method to run at the return of `createLivingAttributes()`, if any.
    pub fn living_attributes(&self, factory: Factory) -> Option<Option<ReturnHandler>> {
        let none = |_: &str| false;
        if !self.attribute_builder_exact()
            || !self.game_method_untouched(SUPPLIER, "builder", CREATE, &none)
            || !factory.chain().iter().all(|step| {
                let (owner, name) = step.method();
                self.game_method_untouched(owner, name, CREATE, &|mixin| {
                    *step == Factory::Living && self.better_end_attributes_known(mixin)
                }) && step
                    .passes()
                    .iter()
                    .all(|passed| self.game_method_untouched(passed, name, CREATE, &none))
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
        for name in LIVING_ATTRIBUTES
            .into_iter()
            .chain(Factory::ALL.iter().flat_map(|f| f.adds()).map(|add| add.0))
        {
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
    fn a_factory_is_named_by_its_owner() {
        for (owner, name, factory) in [
            (MONSTER, "createMonsterAttributes", Factory::Monster),
            (ANIMAL, "createAnimalAttributes", Factory::Animal),
            (
                ABSTRACT_HORSE,
                "createBaseHorseAttributes",
                Factory::BaseHorse,
            ),
            (
                SKELETON_HORSE,
                "createBaseHorseAttributes",
                Factory::SkeletonHorse,
            ),
            (
                CHESTED_HORSE,
                "createBaseHorseAttributes",
                Factory::ChestedHorse,
            ),
            (COW, "createAttributes", Factory::Cow),
            (TAMABLE, "createMobAttributes", Factory::TamableMob),
            (
                SKELETON,
                "createMonsterAttributes",
                Factory::SkeletonMonster,
            ),
        ] {
            assert_eq!(Factory::of(owner, name), Some(factory), "{owner}.{name}");
        }
        for (owner, name) in [
            (
                "net/minecraft/world/entity/monster/zombie/Zombie",
                "createMonsterAttributes",
            ),
            (ABSTRACT_SKELETON, "createMonsterAttributes"),
            // Each of these has a body of its own.
            (CHESTED_HORSE, "createBaseChestedHorseAttributes"),
            (SKELETON, "createAttributes"),
            (MONSTER, "createMobAttributes"),
            (MOB, "createMonsterAttributes"),
            // Inherited too, but no proof covers these owners.
            (TAMABLE, "createAnimalAttributes"),
            (ABSTRACT_HORSE, "createAnimalAttributes"),
            (SKELETON_HORSE, "createAnimalAttributes"),
            (
                "net/minecraft/world/entity/animal/equine/ZombieHorse",
                "createBaseHorseAttributes",
            ),
            // `SkeletonHorse`'s own factory adds more.
            (SKELETON_HORSE, "createAttributes"),
            (
                "net/adventurez/entity/NightmareEntity",
                "createBaseHorseAttributes",
            ),
        ] {
            assert_eq!(Factory::of(owner, name), None, "{owner}.{name}");
        }
    }

    /// The operands of each body, in order, as the 26.3 constant pools hold them.
    #[test]
    fn each_factory_adds_the_exact_doubles_of_its_body() {
        let added = |factory: Factory| -> Vec<(&'static str, Option<u64>)> {
            factory
                .chain()
                .iter()
                .flat_map(|step| step.adds())
                .map(|(name, base)| (*name, base.map(f64::to_bits)))
                .collect()
        };
        let mob = ("FOLLOW_RANGE", Some(0x4030_0000_0000_0000));
        let animal = [mob, ("TEMPT_RANGE", Some(0x4024_0000_0000_0000))];
        assert!(added(Factory::Living).is_empty());
        assert_eq!(added(Factory::Mob), [mob]);
        assert_eq!(added(Factory::Monster), [mob, ("ATTACK_DAMAGE", None)]);
        assert_eq!(added(Factory::Animal), animal);
        let horse = [
            ("JUMP_STRENGTH", Some(0x3fe6_6666_6666_6666)),
            ("MAX_HEALTH", Some(0x404a_8000_0000_0000)),
            ("MOVEMENT_SPEED", Some(0x3fcc_cccc_c000_0000)),
            ("STEP_HEIGHT", Some(0x3ff0_0000_0000_0000)),
            ("SAFE_FALL_DISTANCE", Some(0x4018_0000_0000_0000)),
            ("FALL_DAMAGE_MULTIPLIER", Some(0x3fe0_0000_0000_0000)),
        ];
        let horse: Vec<_> = animal.into_iter().chain(horse).collect();
        assert_eq!(added(Factory::BaseHorse), horse);
        assert_eq!(added(Factory::SkeletonHorse), horse);
        assert_eq!(added(Factory::ChestedHorse), horse);
        assert_eq!(added(Factory::TamableMob), [mob]);
        assert_eq!(
            added(Factory::SkeletonMonster),
            [mob, ("ATTACK_DAMAGE", None)]
        );
        let cow = [
            ("MAX_HEALTH", Some(0x4024_0000_0000_0000)),
            ("MOVEMENT_SPEED", Some(0x3fc9_9999_a000_0000)),
        ];
        let cow: Vec<_> = animal.into_iter().chain(cow).collect();
        assert_eq!(added(Factory::Cow), cow);
    }

    #[test]
    fn without_mixins_the_vanilla_bodies_run() {
        let mut host = StdHost::new();
        for factory in Factory::ALL {
            assert_eq!(host.living_attributes(factory), Some(None));
        }
        host.install_game_mixins(GameMixins::Pending);
        for factory in Factory::ALL {
            assert_eq!(host.living_attributes(factory), None);
        }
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
            for factory in Factory::ALL {
                assert_eq!(
                    host.living_attributes(factory),
                    expected,
                    "{factory:?} {vote} {digests:?}"
                );
            }
        }
    }

    #[test]
    fn any_other_mixin_in_these_bodies_refuses() {
        // The innermost factory each one refuses. Every factory that goes through it is refused
        // too, and no other: `Monster` and `Animal` are on separate branches.
        let cases = [
            (
                "OnLiving",
                LIVING,
                "createLivingAttributes",
                Some(Factory::Living),
            ),
            ("OnMob", MOB, "createMobAttributes", Some(Factory::Mob)),
            (
                "OnMonster",
                MONSTER,
                "createMonsterAttributes",
                Some(Factory::Monster),
            ),
            (
                "OnAnimal",
                ANIMAL,
                "createAnimalAttributes",
                Some(Factory::Animal),
            ),
            (
                "OnHorse",
                ABSTRACT_HORSE,
                "createBaseHorseAttributes",
                Some(Factory::BaseHorse),
            ),
            (
                "OnSkeletonHorse",
                SKELETON_HORSE,
                "createBaseHorseAttributes",
                Some(Factory::SkeletonHorse),
            ),
            ("OnAdd", BUILDER, "add", Some(Factory::Living)),
            (
                "OnInstance",
                INSTANCE,
                "setBaseValue",
                Some(Factory::Living),
            ),
            (
                "OnChestedHorse",
                CHESTED_HORSE,
                "createBaseHorseAttributes",
                Some(Factory::ChestedHorse),
            ),
            ("OnCow", COW, "createAttributes", Some(Factory::Cow)),
            (
                "OnTamable",
                TAMABLE,
                "createMobAttributes",
                Some(Factory::TamableMob),
            ),
            // The JVM looks in each of these before it finds the inherited factory.
            (
                "OnAnimalMob",
                ANIMAL,
                "createMobAttributes",
                Some(Factory::TamableMob),
            ),
            (
                "OnAgeable",
                AGEABLE,
                "createMobAttributes",
                Some(Factory::TamableMob),
            ),
            (
                "OnPathfinder",
                PATHFINDER,
                "createMobAttributes",
                Some(Factory::TamableMob),
            ),
            (
                "OnSkeleton",
                SKELETON,
                "createMonsterAttributes",
                Some(Factory::SkeletonMonster),
            ),
            (
                "OnAbstractSkeleton",
                ABSTRACT_SKELETON,
                "createMonsterAttributes",
                Some(Factory::SkeletonMonster),
            ),
            // One elsewhere on the class changes nothing.
            ("ElsewhereOnTamable", TAMABLE, "tick", None),
            ("ElsewhereOnPathfinder", PATHFINDER, "tick", None),
            ("Elsewhere", LIVING, "tick", None),
            ("ElsewhereOnMonster", MONSTER, "aiStep", None),
            ("ElsewhereOnAnimal", ANIMAL, "aiStep", None),
            ("ElsewhereOnHorse", ABSTRACT_HORSE, "tickRidden", None),
            // 26.3's `createAttributes()` calls the inherited factory, not the other way round.
            (
                "ElsewhereOnSkeletonHorse",
                SKELETON_HORSE,
                "createAttributes",
                None,
            ),
        ];
        let sources: Vec<_> = cases
            .iter()
            .map(|(class, target, method, ..)| inject("demo", class, target, method))
            .collect();
        let Some(classes) = classes("other-attribute-mixins", &sources) else {
            return;
        };
        for (class, target, _, first) in cases {
            let mixin = format!("demo/{class}");
            // An open vote is as good as a certain one: it may apply.
            for vote in ["1", "0"] {
                let host = launch(&classes, &[(&mixin, target, vote)], &[]);
                for factory in Factory::ALL {
                    let expected = if first.is_some_and(|first| factory.chain().contains(&first)) {
                        None
                    } else {
                        Some(None)
                    };
                    assert_eq!(
                        host.living_attributes(factory),
                        expected,
                        "{class} {vote} {factory:?}"
                    );
                }
            }
        }
    }

    /// The shapes of the three Mixins the 26.3 pack puts on `Monster`: carpet's `@Redirect`,
    /// naturalist's cancellable `@Inject` and Puzzles Lib's `@ModifyReturnValue` on a Mixin that
    /// extends a game class. All are certain, and none names the factory.
    #[test]
    fn the_packs_monster_mixins_leave_the_factory() {
        let source = |path: &str, body: &str| (path.to_owned(), body.to_owned());
        let sources = [
            source(
                "org/spongepowered/asm/mixin/injection/Redirect.java",
                "package org.spongepowered.asm.mixin.injection; \
                 public @interface Redirect { String[] method() default {}; At at(); }",
            ),
            source(
                "com/llamalad7/mixinextras/injector/ModifyReturnValue.java",
                "package com.llamalad7.mixinextras.injector; \
                 import org.spongepowered.asm.mixin.injection.At; \
                 public @interface ModifyReturnValue { String[] method(); At[] at(); }",
            ),
            source(
                "net/minecraft/world/entity/PathfinderMob.java",
                "package net.minecraft.world.entity; public class PathfinderMob {}",
            ),
            source(
                "demo/Temples.java",
                &format!(
                    "package demo; {HEAD} \
                     @Mixin(targets = \"net.minecraft.world.entity.monster.Monster\") \
                     public class Temples {{ \
                     @Redirect(method = \"checkSurfaceMonstersSpawnRules\", \
                     at = @At(value = \"INVOKE\", target = \"Ldemo/Level;canSeeSky()Z\")) \
                     private static boolean visible(Object level) {{ return false; }} }}"
                ),
            ),
            inject("demo", "Rest", MONSTER, "isPreventingPlayerRest"),
            source(
                "demo/Projectile.java",
                &format!(
                    "package demo; {HEAD} \
                     @Mixin(targets = \"net.minecraft.world.entity.monster.Monster\") \
                     abstract class Projectile extends net.minecraft.world.entity.PathfinderMob {{ \
                     @com.llamalad7.mixinextras.injector.ModifyReturnValue( \
                     method = \"getProjectile\", at = @At(\"RETURN\")) \
                     public Object getProjectile(Object projectile) {{ return projectile; }} }}"
                ),
            ),
        ];
        let Some(mut classes) = classes("pack-monster-mixins", &sources) else {
            return;
        };
        // The launch's lookup reads mod classes only.
        classes.retain(|name, _| !name.starts_with("net/minecraft/"));
        let pack = [
            ("demo/Temples", MONSTER, "1"),
            ("demo/Rest", MONSTER, "1"),
            ("demo/Projectile", MONSTER, "1"),
        ];
        let host = launch(&classes, &pack, &[]);
        for factory in Factory::ALL {
            assert_eq!(host.living_attributes(factory), Some(None), "{factory:?}");
        }
    }

    /// A Mixin that gives `SkeletonHorse` a static method of its own with the inherited one's
    /// name and descriptor: 26.3's lookup then finds that one, but only through `SkeletonHorse`.
    /// Another descriptor is another method.
    #[test]
    fn a_method_a_mixin_adds_hides_the_inherited_factory() {
        fn adding(class: &str, parameter: &str) -> (String, String) {
            (
                format!("demo/{class}.java"),
                format!(
                    "package demo; {HEAD} \
                     import net.minecraft.world.entity.ai.attributes.AttributeSupplier; \
                     @Mixin(targets = \"{}\") public class {class} {{ \
                     private static AttributeSupplier.Builder createBaseHorseAttributes({parameter}) \
                     {{ return null; }} }}",
                    SKELETON_HORSE.replace('/', ".")
                ),
            )
        }
        let builder = (
            "net/minecraft/world/entity/ai/attributes/AttributeSupplier.java".to_owned(),
            "package net.minecraft.world.entity.ai.attributes; \
             public class AttributeSupplier { public static class Builder {} }"
                .to_owned(),
        );
        let sources = [builder, adding("Hides", ""), adding("Overloads", "int age")];
        let Some(mut classes) = classes("added-horse-factory", &sources) else {
            return;
        };
        classes.retain(|name, _| !name.starts_with("net/minecraft/"));
        for vote in ["1", "0"] {
            let host = launch(&classes, &[("demo/Hides", SKELETON_HORSE, vote)], &[]);
            assert_eq!(host.living_attributes(Factory::SkeletonHorse), None);
            assert_eq!(host.living_attributes(Factory::BaseHorse), Some(None));
            let host = launch(&classes, &[("demo/Overloads", SKELETON_HORSE, vote)], &[]);
            assert_eq!(host.living_attributes(Factory::SkeletonHorse), Some(None));
        }
    }

    /// The shapes on `Animal`, `AbstractHorse` and `SkeletonHorse` in the 26.3 pack that are not
    /// a plain injector: Friends&Foes' horse Mixin extends its `Animal` Mixin, Animal Feeding
    /// Trough's has a static field with an initializer, Jade's is an accessor and ServerCore's
    /// only adds a method. Collective's votes are open.
    #[test]
    fn the_packs_animal_and_horse_mixins_leave_the_factories() {
        fn source(class: &str, target: &str, body: &str) -> (String, String) {
            (
                format!("demo/{class}.java"),
                format!(
                    "package demo; {HEAD} @Mixin(targets = \"{}\") {body}",
                    target.replace('/', ".")
                ),
            )
        }
        let sources = [
            source(
                "OnAnimal",
                ANIMAL,
                "public abstract class OnAnimal { \
                 @Inject(method = \"addAdditionalSaveData\", at = @At(\"TAIL\")) \
                 public void save(CallbackInfo info) {} }",
            ),
            source(
                "OnHorse",
                ABSTRACT_HORSE,
                "public abstract class OnHorse extends OnAnimal { \
                 @Inject(method = \"aiStep\", at = @At(\"TAIL\")) \
                 protected void step(CallbackInfo info) {} }",
            ),
            source(
                "Trough",
                ANIMAL,
                "public class Trough { \
                 private static Object[] forbidden = null; \
                 private static Object[] forbidden() { return forbidden; } \
                 @Inject(method = \"<init>\", at = @At(\"TAIL\")) \
                 private void goal(CallbackInfo info) { forbidden(); } }",
            ),
            source(
                "Access",
                ABSTRACT_HORSE,
                "public interface Access { \
                 @org.spongepowered.asm.mixin.gen.Accessor Object getInventory(); }",
            ),
            source(
                "Inactive",
                SKELETON_HORSE,
                "public abstract class Inactive { public void demo$inactiveTick() {} }",
            ),
            inject("demo", "Open", ANIMAL, "spawnChildFromBreeding"),
            inject("demo", "OpenHorse", ABSTRACT_HORSE, "tickRidden"),
        ];
        let Some(classes) = classes("pack-animal-mixins", &sources) else {
            return;
        };
        let pack = [
            ("demo/OnAnimal", ANIMAL, "1"),
            ("demo/OnHorse", ABSTRACT_HORSE, "1"),
            ("demo/Trough", ANIMAL, "1"),
            ("demo/Access", ABSTRACT_HORSE, "1"),
            ("demo/Inactive", SKELETON_HORSE, "1"),
            ("demo/Open", ANIMAL, "0"),
            ("demo/OpenHorse", ABSTRACT_HORSE, "0"),
        ];
        let host = launch(&classes, &pack, &[]);
        for factory in Factory::ALL {
            assert_eq!(host.living_attributes(factory), Some(None), "{factory:?}");
        }
    }
}
