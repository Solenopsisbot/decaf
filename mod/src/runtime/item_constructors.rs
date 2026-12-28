//! Whether the launch's Mixins leave `Item.<init>` making what the host records for a new item.
//!
//! The host answers `new Item(properties)`, `new BlockItem(block, properties)` and the
//! [`ITEM_SUPER_ONLY_SUBCLASSES`](crate::runtime::ITEM_SUPER_ONLY_SUBCLASSES) constructors by keeping the
//! builder's record for the new object, which its registration then declares. In 26.3 (javap) all
//! of them end in `Item.<init>(Item$Properties)`: it takes the description id, the model and the
//! finished component initializer from the builder, hands the initializer to
//! `DataComponentInitializers.add` under the builder's id, and stores the crafting remainder and
//! the required features. Real Fabric weaves the selected Mixins into those methods and Decaf
//! weaves none into the game, so one that may run there leaves the constructor counted, and
//! nothing is recorded for the object.
//!
//! The three subclasses need one proof more when a Mixin names the class itself: the object is
//! then answered as an `Item` for every method it inherits, so the Mixin may not override one
//! ([`StdHost::game_item_overrides_nothing`]).
use crate::runtime::{
    GameMixins, ITEM_CLASS, ITEM_PROPERTIES_CLASS, ITEM_PROPERTIES_DESC, MethodRef, NativeError,
    StdHost, Value, expect_ref, item_fuel, jar_object, super_only_item_properties,
};

const INITIALIZERS: &str = "net/minecraft/core/component/DataComponentInitializers";

/// The game methods `Item.<init>` hands the builder's settings through.
const PASSED_THROUGH: [(&str, &str, &str); 5] = [
    (
        ITEM_PROPERTIES_CLASS,
        "itemIdOrThrow",
        "()Lnet/minecraft/resources/ResourceKey;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "effectiveDescriptionId",
        "()Ljava/lang/String;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "effectiveModel",
        "()Lnet/minecraft/resources/Identifier;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "finalizeInitializer",
        "(Lnet/minecraft/network/chat/Component;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
    ),
    (
        INITIALIZERS,
        "add",
        "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)V",
    ),
];

impl StdHost {
    /// Whether what a selected Mixin does in `Item.<init>` depends on the class of the object, so
    /// that [`Self::offer_item_classes`] decides whether a mod's own item is counted.
    pub fn asks_item_classes(&self) -> bool {
        let (name, _) = item_fuel::OWN_ITEMS_ONLY;
        matches!(self.game_mixins(), GameMixins::Selected(selection)
            if selection.on(ITEM_CLASS).iter().any(|m| m.summary.mixin == name))
    }

    /// Tell the host the classes `item`, whose constructor is the next call, is an instance of
    /// (internal names). Without this a mod's own item may be any of them.
    pub fn offer_item_classes(&mut self, item: &Value, classes: &[String]) {
        self.item_under_construction = expect_ref(item).map(|marker| {
            let own = classes
                .iter()
                .any(|class| item_fuel::OWN_ITEMS.contains(&class.as_str()));
            (marker.to_owned(), own)
        });
    }

    /// Whether `Item.<init>` leaves in the item `marker` what 26.3 does, as far as the launch's
    /// Mixins go (module docs). `false` while the selection is pending, incomplete or changed
    /// since it was read.
    pub(crate) fn item_constructor_kept(&self, marker: &str) -> bool {
        let own_item = || match &self.item_under_construction {
            Some((offered, own)) if offered == marker => *own,
            _ => !jar_object::key_class(marker)
                .is_some_and(|class| class.starts_with("net/minecraft/")),
        };
        self.game_constructor_kept(
            ITEM_CLASS,
            &format!("({ITEM_PROPERTIES_DESC})V"),
            &|mixin| self.item_constructor_mixin_known(mixin, &own_item),
        ) && PASSED_THROUGH.iter().all(|(owner, name, descriptor)| {
            self.game_method_untouched(owner, name, descriptor, &|_| false)
        })
    }

    /// Count, unanswered, one of the [`ITEM_SUPER_ONLY_SUBCLASSES`](crate::runtime::ITEM_SUPER_ONLY_SUBCLASSES)
    /// constructors: for an embedder that knows a selected game-target Mixin names the class, so
    /// its 26.3 body may not be the one that runs. `None` (nothing counted) for any other member,
    /// and for a constructor the launch's own selection proves untouched. What the constructor
    /// shares with `Item`'s is asked when it is answered ([`Self::item_constructor_kept`]).
    pub fn count_super_only_item_constructor(
        &mut self,
        r: &MethodRef,
    ) -> Option<Result<Value, NativeError>> {
        // `Absent` proves nothing here: the caller asks because a Mixin does name the class.
        let kept = || {
            matches!(self.game_mixins(), GameMixins::Selected(_))
                && self.game_constructor_kept(&r.owner, &r.descriptor, &|_| false)
                && self.game_item_overrides_nothing(&r.owner)
        };
        let counted = r.name == "<init>"
            && super_only_item_properties(&r.owner, &r.descriptor).is_some()
            && !kept();
        counted.then(|| self.unknown_host_call(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, Host, HostKind, HostRef, Selection, host_ids};
    use std::collections::{BTreeMap, BTreeSet};

    const EGG: &str = "net/minecraft/world/item/SpawnEggItem";
    const ARROW: &str = "net/minecraft/world/item/ArrowItem";
    const STICK: &str = "net/minecraft/world/item/FoodOnAStickItem";
    const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
    const SUPER_ONLY: [&str; 3] = [EGG, ARROW, STICK];

    const STUBS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; public @interface Unique {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyArg.java",
            "package org.spongepowered.asm.mixin.injection; \
             public @interface ModifyArg { String[] method(); At at(); int index() default -1; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Redirect.java",
            "package org.spongepowered.asm.mixin.injection; \
             public @interface Redirect { String[] method(); At at(); }",
        ),
        (
            "com/llamalad7/mixinextras/injector/wrapoperation/WrapOperation.java",
            "package com.llamalad7.mixinextras.injector.wrapoperation; \
             import org.spongepowered.asm.mixin.injection.At; \
             public @interface WrapOperation { String[] method(); At[] at(); }",
        ),
        (
            "com/llamalad7/mixinextras/injector/v2/WrapWithCondition.java",
            "package com.llamalad7.mixinextras.injector.v2; \
             import org.spongepowered.asm.mixin.injection.At; \
             public @interface WrapWithCondition { String[] method(); At[] at(); }",
        ),
        (
            "other/CustomInject.java",
            "package other; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) \
             public @interface CustomInject { String[] method(); }",
        ),
        (
            "net/minecraft/world/item/Item.java",
            "package net.minecraft.world.item; public class Item {}",
        ),
        (
            "net/minecraft/world/flag/FeatureFlagSet.java",
            "package net.minecraft.world.flag; public class FeatureFlagSet {}",
        ),
        (
            "demo/Named.java",
            "package demo; public interface Named { default boolean isEnabled() { return false; } }",
        ),
    ];

    /// A Mixin's name, target (internal), and what follows `class <name>`.
    type Source<'a> = (&'a str, &'a str, &'a str);

    fn hook(method: &str) -> String {
        format!(
            "{{ @Inject(method = \"{method}\", at = @At(\"HEAD\")) \
             private void hook(CallbackInfo ci) {{ System.nanoTime(); }} }}"
        )
    }

    /// The class files of `mixins`. `None` without a javac.
    fn compiled(mixins: &[Source<'_>]) -> Option<BTreeMap<String, ClassFile>> {
        let sources: Vec<(String, String)> = mixins
            .iter()
            .map(|(name, target, body)| {
                let (package, simple) = name.rsplit_once('/').unwrap();
                (
                    format!("{name}.java"),
                    format!(
                        "package {}; import org.spongepowered.asm.mixin.*; \
                         import org.spongepowered.asm.mixin.gen.*; \
                         import org.spongepowered.asm.mixin.injection.*; \
                         import org.spongepowered.asm.mixin.injection.callback.*; \
                         import com.llamalad7.mixinextras.injector.v2.*; \
                         import com.llamalad7.mixinextras.injector.wrapoperation.*; \
                         @Mixin(targets = \"{}\") public abstract class {simple} {body}",
                        package.replace('/', "."),
                        target.replace('/', ".")
                    ),
                )
            })
            .collect();
        let mut all = STUBS.to_vec();
        all.extend(sources.iter().map(|(p, b)| (p.as_str(), b.as_str())));
        let classes = javac("item-constructors", &all)?;
        let parsed = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()));
        Some(parsed.collect())
    }

    /// The selection of exactly `mixins` (name, target) among `classes`.
    fn select(classes: &BTreeMap<String, ClassFile>, mixins: &[(&str, &str)]) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = mixins
            .iter()
            .map(|(name, target)| ((*name).to_owned(), [(*target).to_owned()].into()))
            .collect();
        Selection::build(&rows, vec![], &|name| classes.get(name))
    }

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn object(class: &str) -> Value {
        Value::Host(HostRef::new(HostKind::JarObject, format!("{class}#1")))
    }

    fn constructor(owner: &str) -> MethodRef {
        let before = match owner {
            STICK => "Lnet/minecraft/world/entity/EntityType;I",
            BLOCK_ITEM => "Lnet/minecraft/world/level/block/Block;",
            _ => "",
        };
        call(
            owner,
            "<init>",
            &format!("({before}{ITEM_PROPERTIES_DESC})V"),
        )
    }

    /// An item builder with an id. Made before the Mixins are known: its own calls are other
    /// gates' affair.
    fn builder(host: &mut StdHost) -> Value {
        let builder = object(ITEM_PROPERTIES_CLASS);
        host.invoke_instance(&call(ITEM_PROPERTIES_CLASS, "<init>", "()V"), &builder, &[])
            .unwrap();
        let id = host_ids::resource_key_named("minecraft:item", "demo:egg");
        let set_id = format!("(Lnet/minecraft/resources/ResourceKey;){ITEM_PROPERTIES_DESC}");
        host.invoke_instance(
            &call(ITEM_PROPERTIES_CLASS, "setId", &set_id),
            &builder,
            &[id],
        )
        .unwrap();
        assert!(host.unknown_host_calls().is_empty());
        builder
    }

    /// Construct an item of `class` from `builder` through `owner`'s constructor as the bridge
    /// does, asking the embedder's question first when `named` (a Mixin names `owner`).
    fn construct(host: &mut StdHost, builder: Value, owner: &str, class: &str, named: bool) {
        let init = constructor(owner);
        if named && let Some(counted) = host.count_super_only_item_constructor(&init) {
            counted.unwrap();
            return;
        }
        let mut args = match owner {
            STICK => vec![
                object("net/minecraft/world/entity/EntityType"),
                Value::Int(7),
            ],
            BLOCK_ITEM => vec![object("net/minecraft/world/level/block/Block")],
            _ => vec![],
        };
        args.push(builder);
        host.invoke_instance(&init, &object(class), &args).unwrap();
    }

    /// Whether `owner`'s constructor is answered, with the builder's record on the object, and
    /// not counted once with nothing recorded.
    fn answered(host: &StdHost, owner: &str, class: &str) -> bool {
        let init = constructor(owner);
        let key = format!("{owner}#<init>{}", init.descriptor);
        let recorded = host
            .item_property_builders
            .contains_key(&format!("{class}#1"));
        let counted = host.unknown_host_calls();
        if recorded {
            assert!(counted.is_empty(), "{counted:?}");
        } else {
            assert_eq!(counted, vec![(key, 1)]);
        }
        recorded
    }

    fn answers(mixins: GameMixins, owner: &str, class: &str, named: bool) -> bool {
        let mut host = StdHost::new();
        let builder = builder(&mut host);
        host.install_game_mixins(mixins);
        construct(&mut host, builder, owner, class, named);
        answered(&host, owner, class)
    }

    /// A Mixin on one of the three subclasses counts the constructor when it may have code in it,
    /// or when it gives the class a method the host answers as `Item`'s.
    #[test]
    fn a_super_only_constructor_counts_under_a_mixin_that_reaches_the_item() {
        let merged = |body: &str| format!("{{ public {body} }}");
        let cases: Vec<(String, bool)> = vec![
            (hook("useOn"), true),
            (hook("use"), true),
            ("{ @Unique private int demo$uses = 3; }".into(), true),
            ("{}".into(), true),
            (
                "{ @Unique private void demo$run() { Runnable r = () -> System.nanoTime(); r.run(); } }"
                    .into(),
                true,
            ),
            (
                "{ @Accessor(\"consumeItemDamage\") abstract int demo$damage(); }".into(),
                true,
            ),
            (hook("<init>"), false),
            (hook("*"), false),
            (
                "{ @other.CustomInject(method = \"<init>\") private void custom() {} }".into(),
                false,
            ),
            (
                "{ @other.CustomInject(method = \"useOn\") private void custom() {} }".into(),
                false,
            ),
            (merged("net.minecraft.world.item.Item asItem() { return null; }"), false),
            (merged("boolean isEnabled(net.minecraft.world.flag.FeatureFlagSet flags) { return false; }"), false),
            (merged("String toString() { return \"egg\"; }"), false),
            (merged("int hashCode() { return 1; }"), false),
            (merged("boolean equals(Object other) { return true; }"), false),
            (
                "{ @Accessor(\"consumeItemDamage\") abstract int getDefaultMaxStackSize(); }"
                    .into(),
                false,
            ),
            ("implements demo.Named {}".into(), false),
            // Another Mixin gives `Item` this one, and the class overrides it.
            (merged("String demo$name() { return \"egg\"; }"), false),
            (
                "{ @Shadow private Object descriptionId; { this.descriptionId = null; } }".into(),
                false,
            ),
        ];
        let on_item = "{ public String demo$name() { return \"item\"; } }";
        for owner in SUPER_ONLY {
            let names: Vec<String> = (0..cases.len())
                .map(|at| format!("demo/Case{at}"))
                .collect();
            let mut mixins: Vec<Source<'_>> = names
                .iter()
                .zip(&cases)
                .map(|(name, (body, _))| (name.as_str(), owner, body.as_str()))
                .collect();
            mixins.push(("demo/OnItem", ITEM_CLASS, on_item));
            let Some(classes) = compiled(&mixins) else {
                return;
            };
            for (name, (body, kept)) in names.iter().zip(&cases) {
                let selection = select(&classes, &[(name, owner), ("demo/OnItem", ITEM_CLASS)]);
                let mixins = GameMixins::Selected(selection.into());
                assert_eq!(answers(mixins, owner, owner, true), *kept, "{owner} {body}");
            }
        }
    }

    /// `demo$name` in the case above counts for the Mixin on `Item` alone.
    #[test]
    fn a_name_no_other_mixin_gives_items_overrides_nothing() {
        let body = "{ public String demo$name() { return \"egg\"; } }";
        let Some(classes) = compiled(&[("demo/Name", EGG, body)]) else {
            return;
        };
        let selection = select(&classes, &[("demo/Name", EGG)]);
        assert!(answers(
            GameMixins::Selected(selection.into()),
            EGG,
            EGG,
            true
        ));
    }

    /// Code in `Item.<init>`, or in what it calls with the builder's settings, counts every item:
    /// a plain one, a block item and the three subclasses, named by a harmless Mixin or not.
    #[test]
    fn a_mixin_in_the_item_constructor_counts_every_item() {
        let add = "Lnet/minecraft/core/component/DataComponentInitializers;add(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)V";
        let around = |annotation: &str, handler: &str| {
            format!(
                "{{ @{annotation}(method = \"<init>\", at = @At(value = \"INVOKE\", target = \"{add}\")) {handler} }}"
            )
        };
        let cases: Vec<(&str, String, bool)> =
            vec![
            (ITEM_CLASS, hook("<init>"), false),
            (
                ITEM_CLASS,
                around("ModifyArg", "private Object h(Object o) { return null; }"),
                false,
            ),
            (ITEM_CLASS, around("Redirect", "private void h(Object o) {}"), false),
            (
                ITEM_CLASS,
                around("WrapOperation", "private void h(Object o) {}"),
                false,
            ),
            (
                ITEM_CLASS,
                around(
                    "WrapWithCondition",
                    "private boolean h(Object o) { return false; }",
                ),
                false,
            ),
            (
                ITEM_CLASS,
                "{ @other.CustomInject(method = \"<init>\") private void custom() {} }".into(),
                false,
            ),
            (
                ITEM_CLASS,
                "{ @Shadow private Object requiredFeatures; { this.requiredFeatures = null; } }"
                    .into(),
                false,
            ),
            (ITEM_PROPERTIES_CLASS, hook("finalizeInitializer"), false),
            (ITEM_PROPERTIES_CLASS, hook("effectiveModel"), false),
            (INITIALIZERS, hook("add"), false),
            (ITEM_CLASS, hook("appendHoverText"), true),
            (
                ITEM_CLASS,
                "{ @Unique private final Object demo$seen = new Object(); }".into(),
                true,
            ),
            (
                ITEM_CLASS,
                "{ @Unique private static final boolean demo$on = System.nanoTime() > 0; }".into(),
                true,
            ),
            (ITEM_PROPERTIES_CLASS, hook("rarity"), true),
            (INITIALIZERS, hook("build"), true),
        ];
        let harmless = hook("useOn");
        let names: Vec<String> = (0..cases.len())
            .map(|at| format!("demo/Case{at}"))
            .collect();
        let mut mixins: Vec<Source<'_>> = names
            .iter()
            .zip(&cases)
            .map(|(name, (target, body, _))| (name.as_str(), *target, body.as_str()))
            .collect();
        mixins.push(("demo/Harmless", EGG, harmless.as_str()));
        let Some(classes) = compiled(&mixins) else {
            return;
        };
        for (name, (target, body, kept)) in names.iter().zip(&cases) {
            for owner in [ITEM_CLASS, BLOCK_ITEM, EGG, ARROW, STICK] {
                for named in [false, true] {
                    if named && !SUPER_ONLY.contains(&owner) {
                        continue;
                    }
                    let mut rows = vec![(name.as_str(), *target)];
                    if named {
                        rows.push(("demo/Harmless", owner));
                    }
                    let mixins = GameMixins::Selected(select(&classes, &rows).into());
                    assert_eq!(
                        answers(mixins, owner, owner, named),
                        *kept,
                        "{owner} named {named}: {target} {body}"
                    );
                }
            }
        }
    }

    /// Only a whole selection proves anything. Without one (`Absent`: no launch) the constructors
    /// are answered, unless the embedder knows that a Mixin names the class.
    #[test]
    fn an_unsettled_selection_counts_the_constructors() {
        for owner in [ITEM_CLASS, BLOCK_ITEM, EGG] {
            assert!(answers(GameMixins::Absent, owner, owner, false));
            assert!(!answers(GameMixins::Pending, owner, owner, false));
            let mut selection = Selection::default();
            selection.mark_incomplete(&[ITEM_CLASS.to_owned()].into());
            assert!(!answers(
                GameMixins::Selected(selection.into()),
                owner,
                owner,
                false
            ));
            assert!(answers(
                GameMixins::Selected(Selection::default().into()),
                owner,
                owner,
                false
            ));
        }
        for mixins in [GameMixins::Absent, GameMixins::Pending] {
            assert!(!answers(mixins, EGG, EGG, true));
        }
        // It grew after it was read.
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
        host.note_late_selection();
        assert!(!host.item_constructor_kept(&format!("{ITEM_CLASS}#1")));
        assert!(
            host.count_super_only_item_constructor(&constructor(EGG))
                .is_some()
        );
    }

    /// Core Lib's Mixin drops the initializer of its own items and of no other. Whether a mod's
    /// item is one is the embedder's to say, for the very object.
    #[test]
    fn core_lib_items_are_counted_and_no_others() {
        let (name, digest) = item_fuel::OWN_ITEMS_ONLY;
        let body = hook("<init>");
        let mine = "demo/MyItem";
        let chain = |parents: &[&str]| -> Vec<String> {
            [&[mine], parents, &[ITEM_CLASS]]
                .concat()
                .iter()
                .map(|class| (*class).to_owned())
                .collect()
        };
        let cases = [
            (ITEM_CLASS, ITEM_CLASS, None, true),
            (BLOCK_ITEM, BLOCK_ITEM, None, true),
            (EGG, EGG, None, true),
            (ITEM_CLASS, mine, None, false),
            (ITEM_CLASS, mine, Some((mine, chain(&[]))), true),
            (BLOCK_ITEM, mine, Some((mine, chain(&[BLOCK_ITEM]))), true),
            (
                ITEM_CLASS,
                mine,
                Some((mine, chain(&["demo/Base", item_fuel::OWN_ITEMS[0]]))),
                false,
            ),
            (
                BLOCK_ITEM,
                mine,
                Some((mine, chain(&[item_fuel::OWN_ITEMS[1], BLOCK_ITEM]))),
                false,
            ),
            // The classes of another object say nothing about this one.
            (ITEM_CLASS, mine, Some(("demo/Other", chain(&[]))), false),
        ];
        let Some(classes) = compiled(&[(name, ITEM_CLASS, body.as_str())]) else {
            return;
        };
        for (owner, class, offer, kept) in cases {
            for (found, known) in [(digest.to_owned(), true), ("00".repeat(32), false)] {
                let mut selection = select(&classes, &[(name, ITEM_CLASS)]);
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                let mut launch = LaunchClasses::default();
                let found = crate::runtime::graph_mixins::digest(&found).unwrap();
                launch.mixins.insert(name.to_owned(), (found, edges));
                selection.launch_classes = Some(launch);
                let mut host = StdHost::new();
                let builder = builder(&mut host);
                assert!(!host.asks_item_classes());
                host.install_game_mixins(GameMixins::Selected(selection.into()));
                assert!(host.asks_item_classes());
                if let Some((object_class, classes)) = &offer {
                    host.offer_item_classes(&object(object_class), classes);
                }
                construct(&mut host, builder, owner, class, false);
                assert_eq!(
                    answered(&host, owner, class),
                    kept && known,
                    "{owner} {class} {offer:?} {known}"
                );
            }
        }
    }
}
