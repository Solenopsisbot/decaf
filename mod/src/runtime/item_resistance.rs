//! `Item$Properties.fireResistant()`, as the `minecraft:damage_resistant` component an item's
//! declaration takes.
//!
//! MC 26.3 (javap): `fireResistant()` is `delayedComponent(DAMAGE_RESISTANT, lookup -> new
//! DamageResistant(lookup.getOrThrow(DamageTypeTags.IS_FIRE)))`. It takes no argument, so the call
//! alone is the whole component, and `DamageResistant.CODEC` writes a named holder set as its tag:
//! `{"types": "#minecraft:is_fire"}`. The tag's own entries are data the game reads itself. The
//! only reader of the component is `ItemStack.canBeHurtBy`, which asks the stack and no item class.
//!
//! The initializers run in the order they were added, so the last one decides. Counted as before:
//! a builder given the component any other way after it, a NeoForge surface, and a component the
//! launch's Mixins may change on its way ([`StdHost::item_component_kept`]).
use std::collections::{BTreeMap, BTreeSet};

use crate::runtime::item_fuel::INITIALIZER_DESC;
use crate::runtime::{
    ITEM_PROPERTIES_CLASS, MethodRef, RegistryDeclaration, StdHost, Value, builder_row_mut,
    expect_ref, game_object,
};

/// The component's id.
pub const COMPONENT: &str = "minecraft:damage_resistant";

/// The tag every `fireResistant()` call names, as the codec writes it.
pub const TYPES: &str = "#minecraft:is_fire";

/// The [`RegistryDeclaration::Item`] property holding the component's JSON.
pub(crate) const PROPERTY: &str = "component:minecraft:damage_resistant";

const RESISTANT: &str = "net/minecraft/world/item/component/DamageResistant";
const SINGLE: &str =
    "net/minecraft/core/component/DataComponentInitializers$SingleComponentInitializer";
const RETURNS_SELF: &str = "()Lnet/minecraft/world/item/Item$Properties;";

/// Every method between the setter and the component, beside those that take the components on.
const METHODS: &[(&str, &str, &str)] = &[
    (ITEM_PROPERTIES_CLASS, "fireResistant", RETURNS_SELF),
    (
        ITEM_PROPERTIES_CLASS,
        "lambda$fireResistant$0",
        "(Lnet/minecraft/core/HolderLookup$Provider;)Lnet/minecraft/world/item/component/DamageResistant;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "delayedComponent",
        "(Lnet/minecraft/core/component/DataComponentType;Lnet/minecraft/core/component/DataComponentInitializers$SingleComponentInitializer;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        SINGLE,
        "asInitializer",
        "(Lnet/minecraft/core/component/DataComponentType;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
    ),
    (
        SINGLE,
        "lambda$asInitializer$0",
        "(Lnet/minecraft/core/component/DataComponentType;Lnet/minecraft/core/component/DataComponentMap$Builder;Lnet/minecraft/core/HolderLookup$Provider;Lnet/minecraft/resources/ResourceKey;)V",
    ),
    (RESISTANT, "<init>", "(Lnet/minecraft/core/HolderSet;)V"),
];

/// The fields that hold the value on the way.
const FIELDS: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/core/component/DataComponents",
        "DAMAGE_RESISTANT",
        "Lnet/minecraft/core/component/DataComponentType;",
    ),
    (
        "net/minecraft/tags/DamageTypeTags",
        "IS_FIRE",
        "Lnet/minecraft/tags/TagKey;",
    ),
    (RESISTANT, "types", "Lnet/minecraft/core/HolderSet;"),
];

/// The component as `DamageResistant.CODEC` writes it.
pub(crate) fn component_json() -> serde_json::Value {
    serde_json::json!({ "types": TYPES })
}

impl StdHost {
    /// Note whether the builder method `setter` left the tracked item builder `marker` with the
    /// component `fireResistant()` sets. The caller keeps `uncarried::FIRE_RESISTANT` either way.
    pub(crate) fn note_item_resistance(
        &mut self,
        marker: &str,
        setter: &MethodRef,
        args: &[Value],
    ) {
        if setter.owner != ITEM_PROPERTIES_CLASS {
            return;
        }
        let resistant = match setter.name.as_str() {
            "fireResistant" => setter.descriptor == RETURNS_SELF && args.is_empty(),
            // Its value is not read, and a `null` removes the component.
            "component" | "delayedComponent" | "delayedHolderComponent"
                if args
                    .first()
                    .and_then(game_object::handle_key)
                    .and_then(|key| key.strip_prefix("game/data-component-type/"))
                    == Some(COMPONENT) =>
            {
                false
            }
            _ => return,
        };
        self.set_item_resistance(marker, resistant);
    }

    fn set_item_resistance(&mut self, marker: &str, resistant: bool) {
        // A call that changes nothing leaves the record shared.
        if self
            .item_property_builders
            .get(marker)
            .is_some_and(|row| row.fire_resistant != resistant)
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.fire_resistant = resistant;
        }
    }

    /// Forget the component of the builder `receiver` when `field` is its component initializer:
    /// the host does not read what was written.
    pub(crate) fn forget_written_item_resistance(
        &mut self,
        receiver: Option<&Value>,
        field: &MethodRef,
    ) {
        let descriptor = field.descriptor.as_str();
        if field.name != "componentInitializer"
            || descriptor.strip_prefix(':').unwrap_or(descriptor) != INITIALIZER_DESC
        {
            return;
        }
        let markers: Vec<String> = match receiver {
            Some(receiver) => expect_ref(receiver).cloned().into_iter().collect(),
            // An item already built read its builder before.
            None => self
                .item_property_builders
                .iter()
                .filter(|(marker, row)| {
                    row.fire_resistant && !self.constructed_items.contains(*marker)
                })
                .map(|(marker, _)| marker.clone())
                .collect(),
        };
        for marker in markers {
            self.set_item_resistance(&marker, false);
        }
    }

    /// Whether the registered `item` has exactly the component `fireResistant()` sets.
    fn item_fire_resistant(&self, item: &Value) -> bool {
        expect_ref(item)
            .and_then(|marker| self.item_property_builders.get(marker))
            .is_some_and(|row| row.fire_resistant)
            && self.item_component_kept(item, METHODS, FIELDS)
    }

    /// Add the component to the declaration of the registered `item` that has it.
    pub(crate) fn declare_item_resistance(
        &self,
        item: &Value,
        properties: &mut BTreeMap<String, String>,
    ) {
        if self.item_fire_resistant(item) {
            properties.insert(PROPERTY.to_owned(), component_json().to_string());
        }
    }

    /// The ids of the items an embedder may declare with the component. The first typed
    /// declaration of an id decides, as it is the one the game is given. A selection that changed
    /// after the registration proves none.
    pub fn declared_fire_resistant_items(&self) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        self.registrations()
            .iter()
            .filter(|entry| match &entry.declaration {
                Some(RegistryDeclaration::Item { properties, .. }) => {
                    seen.insert(entry.id.as_str())
                        && properties.contains_key(PROPERTY)
                        && self.item_fire_resistant(&entry.value)
                }
                _ => false,
            })
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// How many items were registered with the component in their declaration: each is one the
    /// registration did not count.
    pub fn stated_fire_resistant_items(&self) -> usize {
        self.registrations()
            .iter()
            .filter(|entry| {
                matches!(&entry.declaration, Some(RegistryDeclaration::Item { properties, .. })
                    if properties.contains_key(PROPERTY))
            })
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::builder_settings::uncarried;
    use crate::runtime::item_fuel::tests::{
        BLOCK_ITEM, builder, component_type, item, one_mixin, register, set,
    };
    use crate::runtime::{GameMixins, HostKind, HostRef, content};

    /// Whether the last registration states the component, and how many it was counted for.
    fn stated(host: &StdHost) -> (bool, usize) {
        let Some(RegistryDeclaration::Item { properties, .. }) =
            &host.registrations().last().unwrap().declaration
        else {
            panic!("no typed declaration: {:?}", host.unknown_host_calls());
        };
        let key = uncarried::KEYS
            .iter()
            .find_map(|(kind, key)| (*kind == uncarried::FIRE_RESISTANT).then_some(*key));
        let counted = host
            .unknown_host_calls()
            .into_iter()
            .find_map(|(name, count)| (Some(name.as_str()) == key).then_some(count));
        (properties.contains_key(PROPERTY), counted.unwrap_or(0))
    }

    fn resistant(host: &mut StdHost, id: &str) -> Value {
        let builder = builder(host, id, 1);
        set(host, &builder, "fireResistant", "", &[]);
        builder
    }

    #[test]
    fn a_fire_resistant_item_states_the_vanilla_tag() {
        let mut host = StdHost::new();
        let builder = resistant(&mut host, "ingot");
        for (id, class, serial) in [
            ("ingot", crate::runtime::ITEM_CLASS, 1),
            ("block", BLOCK_ITEM, 2),
            ("own", "demo/Unread", 3),
        ] {
            let item = item(&mut host, &builder, class, serial);
            register(&mut host, id, &item);
            assert_eq!(stated(&host), (true, 0), "{id}");
        }
        assert_eq!(host.stated_fire_resistant_items(), 3);
        assert_eq!(
            host.declared_fire_resistant_items(),
            ["demo:block", "demo:ingot", "demo:own"]
                .map(str::to_owned)
                .into()
        );
        assert_eq!(
            content::declarations(host.registrations())[0].file_json()["components"],
            serde_json::json!({ COMPONENT: { "types": "#minecraft:is_fire" } })
        );
    }

    /// The last initializer decides. One whose value is not read stays counted.
    #[test]
    fn a_later_component_of_the_type_is_counted() {
        let params = "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;";
        let other = || Value::Host(HostRef::new(HostKind::JarObject, "demo/Resistant#1"));
        for (after, expected) in [(true, (false, 1)), (false, (true, 0))] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, "mixed", 1);
            if after {
                set(&mut host, &builder, "fireResistant", "", &[]);
            }
            let args = [component_type(COMPONENT), other()];
            set(&mut host, &builder, "component", params, &args);
            if !after {
                set(&mut host, &builder, "fireResistant", "", &[]);
            }
            let item = item(&mut host, &builder, BLOCK_ITEM, 1);
            register(&mut host, "mixed", &item);
            assert_eq!(stated(&host), expected, "after: {after}");
        }
        // Another component changes nothing of it.
        let mut host = StdHost::new();
        let builder = resistant(&mut host, "named");
        let args = [component_type("minecraft:item_name"), other()];
        set(&mut host, &builder, "component", params, &args);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        register(&mut host, "named", &item);
        assert_eq!(stated(&host), (true, 0));
    }

    /// A direct write of the initializer hides what the builder holds from then on.
    #[test]
    fn a_written_initializer_is_not_known() {
        let field = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "componentInitializer".into(),
            descriptor: INITIALIZER_DESC.into(),
        };
        for identified in [true, false] {
            let mut host = StdHost::new();
            let builder = resistant(&mut host, "written");
            let before = item(&mut host, &builder, BLOCK_ITEM, 1);
            if identified {
                host.forget_written_builder_field(&builder, &field, Some(true));
            } else {
                host.forget_unidentified_builder_field(&field);
            }
            let after = item(&mut host, &builder, BLOCK_ITEM, 2);
            for (id, item, expected) in [("before", &before, true), ("after", &after, false)] {
                register(&mut host, id, item);
                assert_eq!(stated(&host).0, expected, "{identified} {id}");
            }
            assert_eq!(stated(&host).1, 1, "{identified}");
        }
    }

    /// A Mixin in a method on the way takes the proof back, one elsewhere does not.
    #[test]
    fn a_mixin_on_the_way_withholds_the_component() {
        let states = |mixins: GameMixins| {
            let mut host = StdHost::new();
            host.install_game_mixins(mixins);
            let builder = resistant(&mut host, "ingot");
            let item = item(&mut host, &builder, BLOCK_ITEM, 1);
            register(&mut host, "ingot", &item);
            let typed = host.registrations().last().unwrap().declaration.is_some();
            (typed.then(|| stated(&host)), host.unknown_host_call_count())
        };
        // A hooked setter leaves the whole builder unknown: nothing is declared, and it counts.
        let unknown = |(declared, counted): (Option<(bool, usize)>, usize)| {
            declared.is_none_or(|stated| stated == (false, 1)) && counted > 0
        };
        assert!(unknown(states(GameMixins::Pending)));
        for (method, kept) in [
            ("fireResistant", false),
            ("delayedComponent", false),
            ("stacksTo", true),
        ] {
            let body = format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) \
                 private void hook(CallbackInfo ci) {{}}"
            );
            let Some(mixins) = one_mixin("demo/Hook", ITEM_PROPERTIES_CLASS, &body, None) else {
                return;
            };
            let states = states(mixins);
            if kept {
                assert_eq!(states, (Some((true, 0)), 0), "{method}");
            } else {
                assert!(unknown(states), "{method}: {states:?}");
            }
        }
    }
}
