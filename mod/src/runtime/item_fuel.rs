//! The cooking fuel an item's `Item$Properties` was given, as the `minecraft:cooking_fuel`
//! component Sunrise's item declaration takes.
//!
//! MC 26.3 (javap): `cookingFuel(ResourceKey)` is
//! `component(DataComponents.COOKING_FUEL, new CookingFuel(key, ContextFloatProviders.COOKING_DEFAULT_SPEED_MULTIPLIER))`,
//! whose constructor wraps both keys with `ResolvableInt.fromKey` / `ResolvableFloat.fromKey`.
//! `CookingFuel.CODEC` has two required fields, `burn_time` and `speed_multiplier`, and a wrapped
//! key is written as its id. So one vanilla `ContextIntProviders` key is the whole component. What
//! the provider evaluates to is data pack content the game resolves itself.
//!
//! Everything else stays undelivered: a key that is not one of 26.3's own, a `CookingFuel` given
//! to `component` or a delayed initializer (either replaces what `cookingFuel` set), a NeoForge
//! surface, and a fuel the launch's Mixins may change on its way to the item
//! ([`StdHost::item_fuel_kept`]).
//!
//! A registration whose declaration states the fuel is not counted for it. An embedder that
//! declares it to a game reports what the game took (`mod/src/item_fuels.rs`).
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::runtime::{
    ClassFile, Host, ITEM_CLASS, ITEM_PROPERTIES_CLASS, ITEM_PROPERTIES_DESC, MethodRef,
    RegistryDeclaration, StdHost, Value, builder_row_mut, expect_ref, game_object, host_ids,
    vanilla_registry_keys,
};

/// The component's id.
pub const COMPONENT: &str = "minecraft:cooking_fuel";

/// The `ContextFloatProviders.COOKING_DEFAULT_SPEED_MULTIPLIER` id every `cookingFuel` call uses.
pub const SPEED_MULTIPLIER: &str = "minecraft:cooking/speed_default";

/// The [`RegistryDeclaration::Item`] property holding the component's JSON.
pub(crate) const PROPERTY: &str = "component:minecraft:cooking_fuel";

const INT_PROVIDER: &str = "minecraft:context_int_provider";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";

/// The component as `CookingFuel.CODEC` writes it.
pub(crate) fn component_json(burn_time: &str) -> serde_json::Value {
    serde_json::json!({ "burn_time": burn_time, "speed_multiplier": SPEED_MULTIPLIER })
}

/// The provider id `setter` stores, when its argument proves one.
fn constant(setter: &MethodRef, args: &[Value]) -> Option<&'static str> {
    let [key] = args else {
        return None;
    };
    let params = setter
        .descriptor
        .strip_prefix('(')?
        .strip_suffix(ITEM_PROPERTIES_DESC)?
        .strip_suffix(')')?;
    if params != KEY {
        return None;
    }
    let (registry, id) = host_ids::resource_key_parts(key)?;
    if registry != INT_PROVIDER {
        return None;
    }
    vanilla_registry_keys::captured_key_location(INT_PROVIDER, &id)
}

/// Whether `kind` is `DataComponents.COOKING_FUEL`.
fn is_fuel_type(kind: Option<&Value>) -> bool {
    kind.and_then(game_object::handle_key)
        .and_then(|key| key.strip_prefix("game/data-component-type/"))
        == Some(COMPONENT)
}

impl StdHost {
    /// Note what the builder method `setter` left as the cooking fuel of the tracked item builder
    /// `marker`. `cookingFuel` replaces an earlier fuel, with an unknown one unless [`constant`]
    /// proves it. So does a component call of the fuel's own type, whose value is not read (a
    /// `null` removes the component). Any other method changes nothing here: one that may write
    /// any component leaves the whole record unknown, and nothing is declared from it.
    pub(crate) fn note_item_fuel(&mut self, marker: &str, setter: &MethodRef, args: &[Value]) {
        if setter.owner != ITEM_PROPERTIES_CLASS {
            return;
        }
        let fuel = match setter.name.as_str() {
            "cookingFuel" => constant(setter, args).filter(|_| !self.is_neoforge_game_classes()),
            "component" | "delayedComponent" | "delayedHolderComponent"
                if is_fuel_type(args.first()) =>
            {
                None
            }
            _ => return,
        };
        // A call that changes nothing leaves the record shared.
        if self
            .item_property_builders
            .get(marker)
            .is_some_and(|row| row.cooking_fuel() != fuel)
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.set_cooking_fuel(fuel);
        }
    }

    /// Forget the fuel of the builder `receiver` (of every item record when it is not known) when
    /// `field` is the builder's component initializer: the host does not read what was written.
    /// A later proven `cookingFuel` makes it known again, and an item already built from an
    /// identified builder keeps the one its constructor read.
    pub(crate) fn forget_written_item_fuel(&mut self, receiver: Option<&Value>, field: &MethodRef) {
        let descriptor = field.descriptor.as_str();
        if field.name != "componentInitializer"
            || descriptor.strip_prefix(':').unwrap_or(descriptor) != INITIALIZER_DESC
        {
            return;
        }
        let Some(receiver) = receiver else {
            for row in self.item_property_builders.values_mut() {
                if row.cooking_fuel().is_some() {
                    Arc::make_mut(row).set_cooking_fuel(None);
                }
            }
            return;
        };
        if let Some(marker) = expect_ref(receiver)
            && self
                .item_property_builders
                .get(marker)
                .is_some_and(|row| row.cooking_fuel().is_some())
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.set_cooking_fuel(None);
        }
    }
}

const FUEL: &str = "net/minecraft/world/item/component/CookingFuel";
const COMPONENTS: &str = "net/minecraft/core/component/DataComponents";
const INITIALIZERS: &str = "net/minecraft/core/component/DataComponentInitializers";
const INITIALIZER: &str = "net/minecraft/core/component/DataComponentInitializers$Initializer";
pub(crate) const INITIALIZER_DESC: &str =
    "Lnet/minecraft/core/component/DataComponentInitializers$Initializer;";
const MAP_BUILDER: &str = "net/minecraft/core/component/DataComponentMap$Builder";
const INTS: &str = "net/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt";
const INT_REFERENCE: &str =
    "net/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt$Reference";
const FLOATS: &str =
    "net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat";
const FLOAT_REFERENCE: &str =
    "net/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat$Reference";
const FLOAT_PROVIDERS: &str =
    "net/minecraft/world/level/storage/loot/providers/number/floats/ContextFloatProviders";

/// Every method between the setter's argument and the fuel, as 26.3 runs them. What takes a
/// component on to the item is [`COMPONENT_METHODS`].
const METHODS: &[(&str, &str, &str)] = &[
    (
        ITEM_PROPERTIES_CLASS,
        "cookingFuel",
        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        FUEL,
        "<init>",
        "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/ResourceKey;)V",
    ),
    (
        FUEL,
        "<init>",
        "(Lnet/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt;Lnet/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat;)V",
    ),
    (
        FUEL,
        "burnTime",
        "()Lnet/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt;",
    ),
    (
        FUEL,
        "speedMultiplier",
        "()Lnet/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat;",
    ),
    (
        INTS,
        "fromKey",
        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt;",
    ),
    (
        FLOATS,
        "fromKey",
        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat;",
    ),
    (
        INT_REFERENCE,
        "<init>",
        "(Lnet/minecraft/resources/ResourceKey;)V",
    ),
    (
        FLOAT_REFERENCE,
        "<init>",
        "(Lnet/minecraft/resources/ResourceKey;)V",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "component",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;",
    ),
];

/// Every method that takes the components of an `Item$Properties` to the item built from it.
pub(crate) const COMPONENT_METHODS: &[(&str, &str, &str)] = &[
    (
        ITEM_PROPERTIES_CLASS,
        "finalizeInitializer",
        "(Lnet/minecraft/network/chat/Component;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
    ),
    (
        INITIALIZER,
        "add",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
    ),
    (
        INITIALIZER,
        "andThen",
        "(Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
    ),
    (
        INITIALIZERS,
        "add",
        "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/component/DataComponentInitializers$Initializer;)V",
    ),
    (
        MAP_BUILDER,
        "set",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/core/component/DataComponentMap$Builder;",
    ),
    (
        MAP_BUILDER,
        "setUnchecked",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)V",
    ),
];

/// The fields that hold the fuel on the way.
const FIELDS: &[(&str, &str, &str)] = &[
    (
        COMPONENTS,
        "COOKING_FUEL",
        "Lnet/minecraft/core/component/DataComponentType;",
    ),
    (
        FUEL,
        "burnTime",
        "Lnet/minecraft/world/level/storage/loot/providers/number/ints/ResolvableInt;",
    ),
    (
        FUEL,
        "speedMultiplier",
        "Lnet/minecraft/world/level/storage/loot/providers/number/floats/ResolvableFloat;",
    ),
];

/// The field that holds a builder's components.
const COMPONENT_FIELD: (&str, &str, &str) = (
    ITEM_PROPERTIES_CLASS,
    "componentInitializer",
    INITIALIZER_DESC,
);

/// The class files whose `Item.<init>` handler was read and leaves the item's components alone:
/// both run at `RETURN`, after the initializer was handed over, and neither reads or writes it.
/// Fabric API's (`fabric-item-api-v1` 14.8.3) copies the equipment slot and damage handler,
/// Architectury's (22.1.7) puts the item in a creative tab.
const CONSTRUCTOR_READ: [(&str, &str); 2] = [
    (
        "net/fabricmc/fabric/mixin/item/ItemMixin",
        "0e082bfba513734eb4e9171af6d6ee147e125290e9599b1334ee378c9af6f932",
    ),
    (
        "dev/architectury/mixin/inject/MixinItem",
        "b396a1d29a04b059969994151079ec8884d187d367cbc6459e328a3eb972b957",
    ),
];

/// SuperMartijn642's Core Lib 1.1.27: its `@WrapWithCondition` drops the initializer of an item
/// that is `instanceof` one of [`CORE_ITEMS`], and of no other.
const OWN_ITEMS_ONLY: (&str, &str) = (
    "com/supermartijn642/core/mixin/ItemMixin",
    "e39c3de7eb7275d3fa9d19aef317e01db709dba48c29c2deb83e0f8cf91a9b72",
);

/// The two classes [`OWN_ITEMS_ONLY`] asks for. Both are the library's own.
const CORE_ITEMS: [&str; 2] = [
    "com/supermartijn642/core/item/BaseItem",
    "com/supermartijn642/core/item/BaseBlockItem",
];

/// Whether `file`, the mods' own copy of `mixin`, is one of [`CONSTRUCTOR_READ`].
pub(crate) fn constructor_file_read(mixin: &str, file: &ClassFile) -> bool {
    file.name == mixin
        && CONSTRUCTOR_READ.iter().any(|(name, hex)| {
            *name == mixin
                && crate::runtime::graph_mixins::digest(hex)
                    == Some(crate::runtime::hotspot_api::blocks::sha256::sha256(&file.raw))
        })
}

impl StdHost {
    /// Whether `item` has the component its builder's record holds, as far as the launch's Mixins
    /// go: no selected Mixin may have code in or in place of one of `methods`, of
    /// [`COMPONENT_METHODS`] or of `Item.<init>`, nor open one of `fields` or
    /// [`COMPONENT_FIELD`] for a later store. The constructor handlers of [`CONSTRUCTOR_READ`]
    /// and [`OWN_ITEMS_ONLY`] are known by the class file the launch gives real Mixin. Fabric
    /// API's has a Decaf shim of the same name on the parent class path, so the loader has no one
    /// answer for it: it is known by the file in the mods' jars, the one real Fabric weaves
    /// ([`Self::item_constructor_read`]).
    ///
    /// `false` while the selection is pending, incomplete or changed since it was read.
    pub(crate) fn item_component_kept(
        &self,
        item: &Value,
        methods: &[(&str, &str, &str)],
        fields: &[(&str, &str, &str)],
    ) -> bool {
        let none = |_: &str| false;
        let is = |(name, hex): (&str, &str), mixin: &str| {
            name == mixin
                && crate::runtime::graph_mixins::digest(hex)
                    .is_some_and(|digest| self.launch_mixin_is(name, &digest))
        };
        let constructor = |mixin: &str| {
            self.item_constructor_read(mixin)
                || CONSTRUCTOR_READ.into_iter().any(|pin| is(pin, mixin))
                || is(OWN_ITEMS_ONLY, mixin) && self.descends_from(item, &CORE_ITEMS) == Some(false)
        };
        !self.is_neoforge_game_classes()
            && methods
                .iter()
                .chain(COMPONENT_METHODS)
                .all(|(owner, name, descriptor)| {
                    self.game_method_untouched(owner, name, descriptor, &none)
                })
            && self.game_method_untouched(
                ITEM_CLASS,
                "<init>",
                "(Lnet/minecraft/world/item/Item$Properties;)V",
                &constructor,
            )
            && fields
                .iter()
                .chain([&COMPONENT_FIELD])
                .all(|(owner, name, descriptor)| self.game_field_untouched(owner, name, descriptor))
    }

    /// Whether `item` has the fuel its builder's record holds ([`Self::item_component_kept`]), at
    /// the vanilla speed multiplier.
    fn item_fuel_kept(&self, item: &Value) -> bool {
        self.item_component_kept(item, METHODS, FIELDS)
            && self.game_static_exact(FLOAT_PROVIDERS, "COOKING_DEFAULT_SPEED_MULTIPLIER", KEY)
    }

    /// Add the fuel the builder record of the registered `item` holds to its declaration.
    pub(crate) fn declare_item_fuel(
        &self,
        item: &Value,
        properties: &mut BTreeMap<String, String>,
    ) {
        if let Some(burn_time) = expect_ref(item)
            .and_then(|marker| self.item_property_builders.get(marker))
            .and_then(|row| row.cooking_fuel())
            && self.item_fuel_kept(item)
        {
            properties.insert(PROPERTY.to_owned(), component_json(burn_time).to_string());
        }
    }

    /// The `burn_time` provider id of each fuel an embedder may declare, by item id; the other
    /// field is [`SPEED_MULTIPLIER`]. The first typed declaration of an id decides, as it is the
    /// one the game is given. A selection that changed after the registration proves none.
    pub fn declared_item_fuels(&self) -> BTreeMap<String, String> {
        let mut fuels = BTreeMap::new();
        for entry in self.registrations() {
            if let Some(RegistryDeclaration::Item { properties, .. }) = &entry.declaration {
                fuels.entry(entry.id.clone()).or_insert_with(|| {
                    burn_time(properties.get(PROPERTY)?)
                        .filter(|_| self.item_fuel_kept(&entry.value))
                });
            }
        }
        fuels
            .into_iter()
            .filter_map(|(id, fuel)| Some((id, fuel?)))
            .collect()
    }

    /// How many items were registered with the component in their declaration: each is one the
    /// registration did not count.
    pub fn stated_item_fuels(&self) -> usize {
        self.registrations()
            .iter()
            .filter(|entry| {
                matches!(&entry.declaration, Some(RegistryDeclaration::Item { properties, .. })
                    if properties.contains_key(PROPERTY))
            })
            .count()
    }
}

/// The provider id in a component this module wrote, `None` for any other text.
fn burn_time(text: &str) -> Option<String> {
    let component: serde_json::Value = serde_json::from_str(text).ok()?;
    let burn_time = component["burn_time"].as_str()?;
    (component == component_json(burn_time)).then(|| burn_time.to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::runtime::builder_settings::uncarried;
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{GameMixins, HostKind, HostRef, Selection, content, identifier_value};
    use std::collections::BTreeSet;

    const TYPE_AND_VALUE: &str =
        "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;";
    const WOOD: &str = "minecraft:cooking/time_wood_blocks";
    pub(crate) const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";

    pub(crate) fn properties(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: format!("({params}){ITEM_PROPERTIES_DESC}"),
        }
    }

    fn provider(id: &str) -> Value {
        host_ids::resource_key_named(INT_PROVIDER, id)
    }

    pub(crate) fn component_type(id: &str) -> Value {
        game_object::server_value(format!("game/data-component-type/{id}"))
    }

    pub(crate) fn set(
        host: &mut StdHost,
        builder: &Value,
        name: &str,
        params: &str,
        args: &[Value],
    ) {
        host.invoke_instance(&properties(name, params), builder, args)
            .unwrap();
    }

    fn fuel(host: &mut StdHost, builder: &Value, id: &str) {
        set(host, builder, "cookingFuel", KEY, &[provider(id)]);
    }

    pub(crate) fn builder(host: &mut StdHost, id: &str, serial: usize) -> Value {
        let builder = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{ITEM_PROPERTIES_CLASS}#{serial}"),
        ));
        let init = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        host.invoke_instance(&init, &builder, &[]).unwrap();
        let key = host_ids::resource_key_named("minecraft:item", &format!("demo:{id}"));
        set(host, &builder, "setId", KEY, &[key]);
        builder
    }

    /// An item of `class` built from `builder`, not registered yet.
    pub(crate) fn item(host: &mut StdHost, builder: &Value, class: &str, serial: usize) -> Value {
        let item = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{class}#{serial}"),
        ));
        let constructor = MethodRef {
            owner: ITEM_CLASS.into(),
            name: "<init>".into(),
            descriptor: format!("({ITEM_PROPERTIES_DESC})V"),
        };
        host.invoke_instance(&constructor, &item, std::slice::from_ref(builder))
            .unwrap();
        item
    }

    pub(crate) fn register(host: &mut StdHost, id: &str, item: &Value) {
        let registry = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "ITEM".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        host.invoke(
            &MethodRef {
                owner: "net/minecraft/core/Registry".into(),
                name: "register".into(),
                descriptor: "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;".into(),
            },
            &[registry, identifier_value("demo", id), item.clone()],
        )
        .unwrap();
    }

    /// The fuel property of the last registration, which must be a typed item.
    fn recorded(host: &StdHost) -> Option<&str> {
        let Some(RegistryDeclaration::Item { properties, .. }) =
            &host.registrations().last().unwrap().declaration
        else {
            panic!("no typed declaration");
        };
        properties.get(PROPERTY).map(String::as_str)
    }

    fn omissions(host: &StdHost) -> usize {
        let key = uncarried::KEYS
            .iter()
            .find_map(|(kind, key)| (*kind == uncarried::OTHER).then_some(*key));
        host.unknown_host_calls()
            .into_iter()
            .find_map(|(name, count)| (Some(name.as_str()) == key).then_some(count))
            .unwrap_or(0)
    }

    /// A captured provider key proves its id; another registry's key, a mod's own provider,
    /// a wrong descriptor and a value that is no key prove none.
    #[test]
    fn only_a_vanilla_provider_key_is_a_fuel() {
        let setter = properties("cookingFuel", KEY);
        for id in [
            WOOD,
            "minecraft:cooking/time_coal",
            "minecraft:cooking/time_boats",
        ] {
            assert_eq!(constant(&setter, &[provider(id)]), Some(id));
        }
        for key in [
            provider("demo:fuel"),
            provider("minecraft:cooking/time_no_such"),
            host_ids::resource_key_named("minecraft:context_float_provider", WOOD),
            host_ids::resource_key_named("minecraft:context_float_provider", SPEED_MULTIPLIER),
            Value::Ref(None),
            Value::Host(HostRef::new(HostKind::JarObject, "demo/Key#1")),
        ] {
            assert_eq!(
                constant(&setter, std::slice::from_ref(&key)),
                None,
                "{key:?}"
            );
        }
        assert_eq!(
            constant(
                &properties("cookingFuel", "Ljava/lang/Object;"),
                &[provider(WOOD)]
            ),
            None
        );
        // The other field is the key `cookingFuel` reads.
        assert_eq!(
            vanilla_registry_keys::captured_key_static(&MethodRef {
                owner: FLOAT_PROVIDERS.into(),
                name: "COOKING_DEFAULT_SPEED_MULTIPLIER".into(),
                descriptor: KEY.into(),
            }),
            Some(host_ids::resource_key_named(
                "minecraft:context_float_provider",
                SPEED_MULTIPLIER
            ))
        );
    }

    /// Trading Post's block item: the declaration holds the exact component, the content file
    /// has it, and nothing is counted.
    #[test]
    fn a_registered_item_declares_the_fuel_it_was_built_with() {
        let mut host = StdHost::new();
        let shared = builder(&mut host, "trading_post", 1);
        fuel(&mut host, &shared, "minecraft:cooking/time_coal");
        fuel(&mut host, &shared, WOOD);
        let wood = item(&mut host, &shared, BLOCK_ITEM, 1);
        // The constructor read the builder: a later setter is another item's.
        fuel(&mut host, &shared, "minecraft:cooking/time_bamboo");
        let plain = builder(&mut host, "plain", 2);
        let plain = item(&mut host, &plain, BLOCK_ITEM, 2);
        assert_eq!(host.unknown_host_call_count(), 0);
        register(&mut host, "trading_post", &wood);
        register(&mut host, "plain", &plain);
        assert_eq!(recorded(&host), None);
        assert_eq!(
            host.declared_item_fuels(),
            BTreeMap::from([("demo:trading_post".to_owned(), WOOD.to_owned())])
        );
        let files: Vec<_> = content::declarations(host.registrations())
            .iter()
            .map(|declaration| declaration.file_json())
            .collect();
        assert_eq!(
            files[0]["components"],
            serde_json::json!({ COMPONENT: {
                "burn_time": WOOD,
                "speed_multiplier": SPEED_MULTIPLIER,
            } })
        );
        assert!(files[1].get("components").is_none());
        assert_eq!(omissions(&host), 0);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// A later call that may set another fuel withdraws a proven one, and only another proven
    /// `cookingFuel` brings one back. An item without a proven one stays typed and is counted.
    #[test]
    fn a_later_fuel_replaces_a_proven_one() {
        let unread = Value::Host(HostRef::new(HostKind::JarObject, "demo/Value#9"));
        let delayed = "Lnet/minecraft/core/component/DataComponentType;Lnet/minecraft/core/component/DataComponentInitializers$SingleComponentInitializer;";
        let cases: Vec<(&str, &str, Vec<Value>, bool)> = vec![
            ("cookingFuel", KEY, vec![provider("demo:fuel")], false),
            (
                "component",
                TYPE_AND_VALUE,
                vec![component_type(COMPONENT), unread.clone()],
                false,
            ),
            (
                "component",
                TYPE_AND_VALUE,
                vec![component_type(COMPONENT), Value::Ref(None)],
                false,
            ),
            (
                "delayedComponent",
                delayed,
                vec![component_type(COMPONENT), unread.clone()],
                false,
            ),
            // Other components leave the fuel alone.
            (
                "brewingFuel",
                KEY,
                vec![provider("minecraft:brewing/uses_default")],
                true,
            ),
            (
                "component",
                TYPE_AND_VALUE,
                vec![component_type("minecraft:brewing_fuel"), unread],
                true,
            ),
            ("stacksTo", "I", vec![Value::Int(16)], true),
        ];
        for (name, params, args, kept) in cases {
            for again in [false, true] {
                let mut host = StdHost::new();
                let builder = builder(&mut host, "fuel", 1);
                fuel(&mut host, &builder, WOOD);
                set(&mut host, &builder, name, params, &args);
                if again {
                    fuel(&mut host, &builder, WOOD);
                }
                let item = item(&mut host, &builder, BLOCK_ITEM, 1);
                register(&mut host, "fuel", &item);
                let stated = recorded(&host).is_some();
                assert_eq!(stated, kept || again, "{name} {params}");
                // A brewing fuel is another component no declaration has.
                let brewing = name == "brewingFuel"
                    || args.first() == Some(&component_type("minecraft:brewing_fuel"));
                let missing = !stated || brewing;
                assert_eq!(omissions(&host), usize::from(missing), "{name} {params}");
            }
        }
    }

    /// A fuel beside another component no declaration carries: the fuel is declared, and the
    /// registration still says something is missing.
    #[test]
    fn a_partly_carried_item_stays_counted() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, "partial", 1);
        fuel(&mut host, &builder, WOOD);
        set(&mut host, &builder, "fireResistant", "", &[]);
        let key = provider("minecraft:compostable/low");
        set(&mut host, &builder, "compostable", KEY, &[key]);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        register(&mut host, "partial", &item);
        assert!(recorded(&host).is_some());
        // The declaration has the fire resistance and the fuel, not the compost chance.
        assert_eq!(omissions(&host), 1);
        assert_eq!(host.unknown_host_call_count(), 1);
        assert_eq!(host.declaration_omission_count(), 1);
    }

    /// FriendsAndFoes' beehive items. The value is known, and the SDK still has no place for it.
    #[test]
    fn a_known_block_state_component_is_still_left_out() {
        for (with, left_out) in [(false, 0), (true, 1)] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, "hive", 1);
            if with {
                let value = Value::Host(HostRef::honey_block_item_state());
                let kind = component_type("minecraft:block_state");
                set(
                    &mut host,
                    &builder,
                    "component",
                    TYPE_AND_VALUE,
                    &[kind, value],
                );
            }
            let item = item(&mut host, &builder, BLOCK_ITEM, 1);
            register(&mut host, "hive", &item);
            assert_eq!(omissions(&host), left_out, "{with}");
        }
    }

    /// An unmodelled setter may write any component: nothing at all is declared.
    #[test]
    fn an_unknown_setter_declares_no_fuel() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, "unknown", 1);
        fuel(&mut host, &builder, WOOD);
        set(&mut host, &builder, "setFlammable", "", &[]);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        register(&mut host, "unknown", &item);
        assert!(host.registrations()[0].declaration.is_none());
        assert!(host.declared_item_fuels().is_empty());
        assert!(host.unknown_host_call_count() > 0);
    }

    /// A direct write of the builder's components: only that builder loses its fuel, and an item
    /// already built keeps its own. One whose receiver is not known takes every record's.
    #[test]
    fn a_written_component_initializer_forgets_the_fuel() {
        for descriptor in [INITIALIZER_DESC.to_owned(), format!(":{INITIALIZER_DESC}")] {
            let field = MethodRef {
                owner: ITEM_PROPERTIES_CLASS.into(),
                name: "componentInitializer".into(),
                descriptor,
            };
            let mut host = StdHost::new();
            let written = builder(&mut host, "written", 1);
            let sibling = builder(&mut host, "sibling", 2);
            fuel(&mut host, &written, WOOD);
            fuel(&mut host, &sibling, WOOD);
            let built = item(&mut host, &written, BLOCK_ITEM, 1);
            let row = |host: &StdHost, value: &Value| {
                host.item_property_builders[expect_ref(value).unwrap()].cooking_fuel()
            };
            let other = MethodRef {
                name: "model".into(),
                ..field.clone()
            };
            assert!(!host.forget_written_builder_field(&written, &other, Some(true)));
            host.forget_unidentified_builder_field(&other);
            assert_eq!(row(&host, &written), Some(WOOD));
            assert!(!host.forget_written_builder_field(&written, &field, Some(true)));
            assert_eq!(row(&host, &written), None);
            assert_eq!(row(&host, &sibling), Some(WOOD));
            assert_eq!(row(&host, &built), Some(WOOD));
            host.forget_unidentified_builder_field(&field);
            assert_eq!(row(&host, &sibling), None);
            assert_eq!(row(&host, &built), None);
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    #[test]
    fn a_neoforge_surface_declares_no_fuel() {
        let mut host = StdHost::new();
        host.set_neoforge_game_classes_if_unset(true);
        let builder = builder(&mut host, "fuel", 1);
        fuel(&mut host, &builder, WOOD);
        let row = &host.item_property_builders[expect_ref(&builder).unwrap()];
        assert_eq!(row.cooking_fuel(), None);
        assert_eq!(row.uncarried(), uncarried::FUEL);
    }

    #[test]
    fn only_this_modules_component_is_read_back() {
        assert_eq!(
            burn_time(&component_json(WOOD).to_string()).as_deref(),
            Some(WOOD)
        );
        for text in [
            "{}",
            "not json",
            r#"{"burn_time":300,"speed_multiplier":"minecraft:cooking/speed_default"}"#,
            r#"{"burn_time":"minecraft:cooking/time_coal","speed_multiplier":1.0}"#,
        ] {
            assert_eq!(burn_time(text), None, "{text}");
        }
    }

    /// Whether `demo:guarded`, a wood fuel of `class`, is declared under `mixins`. It stays typed,
    /// and is counted once, alone, when the fuel is not declared.
    fn declares_wood(mixins: GameMixins, class: &str) -> bool {
        declares_wood_in(StdHost::new(), mixins, class)
    }

    fn declares_wood_in(mut host: StdHost, mixins: GameMixins, class: &str) -> bool {
        let builder = builder(&mut host, "guarded", 1);
        fuel(&mut host, &builder, WOOD);
        let item = item(&mut host, &builder, class, 1);
        host.install_game_mixins(mixins);
        register(&mut host, "guarded", &item);
        let declared = recorded(&host).is_some();
        let counted = usize::from(!declared);
        assert_eq!(omissions(&host), counted);
        assert_eq!(host.unknown_host_call_count(), counted);
        assert_eq!(!host.declared_item_fuels().is_empty(), declared);
        declared
    }

    pub(crate) fn selection(
        classes: &BTreeMap<String, ClassFile>,
        rows: &[(&str, &str)],
    ) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = rows
            .iter()
            .map(|(mixin, target)| ((*mixin).to_owned(), [(*target).to_owned()].into()))
            .collect();
        Selection::build(&rows, vec![], &|name| classes.get(name))
    }

    /// Only a selection known to be whole proves that nothing changes the fuel.
    #[test]
    fn an_unsettled_selection_withholds_the_fuel() {
        let selected = |selection: Selection| GameMixins::Selected(selection.into());
        let unread = |target: &str| selection(&BTreeMap::new(), &[("demo/Unread", target)]);
        let incomplete = |target: &str| {
            let mut selection = Selection::default();
            selection.mark_incomplete(&[target.to_owned()].into());
            selection
        };
        assert!(declares_wood(GameMixins::Absent, BLOCK_ITEM));
        assert!(!declares_wood(GameMixins::Pending, BLOCK_ITEM));
        assert!(declares_wood(selected(Selection::default()), BLOCK_ITEM));
        let level = "net/minecraft/world/level/Level";
        assert!(declares_wood(selected(unread(level)), BLOCK_ITEM));
        let owners: BTreeSet<&str> = METHODS
            .iter()
            .chain(COMPONENT_METHODS)
            .chain(FIELDS)
            .map(|(owner, ..)| *owner)
            .chain([ITEM_CLASS, FLOAT_PROVIDERS])
            .collect();
        for owner in owners {
            assert!(
                !declares_wood(selected(unread(owner)), BLOCK_ITEM),
                "{owner}"
            );
            assert!(
                !declares_wood(selected(incomplete(owner)), BLOCK_ITEM),
                "{owner}"
            );
        }
    }

    /// A selection that changes after the registration takes the recorded fuel back.
    #[test]
    fn a_late_selection_withholds_the_fuel() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, "late", 1);
        fuel(&mut host, &builder, WOOD);
        let item = item(&mut host, &builder, BLOCK_ITEM, 1);
        host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
        register(&mut host, "late", &item);
        assert_eq!(host.declared_item_fuels().len(), 1);
        host.note_late_selection();
        // Not counted at its registration: the embedder's report has it as undelivered.
        assert!(host.declared_item_fuels().is_empty());
        assert_eq!((host.stated_item_fuels(), omissions(&host)), (1, 0));
    }

    /// `name`, compiled with `body` as the one Mixin on `target`, with `found` as the digest the
    /// launch has for its file. `None` without a javac.
    pub(crate) fn one_mixin(
        name: &str,
        target: &str,
        body: &str,
        found: Option<&str>,
    ) -> Option<GameMixins> {
        let (package, simple) = name.rsplit_once('/').unwrap();
        let path = format!("{name}.java");
        let source = format!(
            "package {}; import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.gen.*; \
             import org.spongepowered.asm.mixin.injection.*; \
             import org.spongepowered.asm.mixin.injection.callback.*; \
             @Mixin(targets = \"{}\") public abstract class {simple} {{ {body} }}",
            package.replace('/', "."),
            target.replace('/', ".")
        );
        let classes: BTreeMap<String, ClassFile> =
            javac("item-fuel-mixin", &[(path.as_str(), source.as_str())])?
                .into_iter()
                .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
                .collect();
        let mut selection = selection(&classes, &[(name, target)]);
        let mut launch = LaunchClasses::default();
        if let Some(found) = found {
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft: vec![],
            };
            let digest = crate::runtime::graph_mixins::digest(found).unwrap();
            launch.mixins.insert(name.to_owned(), (digest, edges));
        }
        selection.launch_classes = Some(launch);
        Some(GameMixins::Selected(selection.into()))
    }

    /// Each Mixin that may come between the setter and the item's map withholds the fuel.
    #[test]
    fn a_mixin_on_the_way_withholds_the_fuel() {
        let inject = |method: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) \
                 private void h(CallbackInfo ci) {{}}"
            )
        };
        let setter = "@Accessor(\"componentInitializer\") abstract void demo$set(Object value);";
        let cases = [
            (ITEM_PROPERTIES_CLASS, inject("cookingFuel"), false),
            (ITEM_PROPERTIES_CLASS, inject("component"), false),
            (ITEM_PROPERTIES_CLASS, inject("finalizeInitializer"), false),
            (ITEM_PROPERTIES_CLASS, setter.to_owned(), false),
            (ITEM_PROPERTIES_CLASS, inject("rarity"), true),
            (FUEL, inject("<init>"), false),
            (FUEL, inject("burnTime"), false),
            (INTS, inject("fromKey"), false),
            (FLOATS, inject("fromKey"), false),
            (INITIALIZER, inject("add"), false),
            (MAP_BUILDER, inject("set"), false),
            (FLOAT_PROVIDERS, inject("<clinit>"), false),
            (ITEM_CLASS, inject("<init>"), false),
            (ITEM_CLASS, inject("getUseDuration"), true),
        ];
        for (target, body, kept) in cases {
            let Some(mixins) = one_mixin("demo/Guard", target, &body, None) else {
                return;
            };
            assert_eq!(declares_wood(mixins, BLOCK_ITEM), kept, "{target} {body}");
        }
    }

    /// The three read constructor Mixins pass by their files. The one that drops its own items'
    /// components passes for an object of a vanilla class only.
    #[test]
    fn the_read_constructor_mixins_pass_by_their_files() {
        let body = "@Inject(method = \"<init>\", at = @At(\"RETURN\")) \
                    private void h(CallbackInfo ci) {}";
        let other = "00".repeat(32);
        for (name, digest) in CONSTRUCTOR_READ.into_iter().chain([OWN_ITEMS_ONLY]) {
            let own = name == OWN_ITEMS_ONLY.0;
            for (found, class, kept) in [
                (Some(digest), BLOCK_ITEM, true),
                (Some(digest), "demo/MyItem", !own),
                (Some(other.as_str()), BLOCK_ITEM, false),
                (None, BLOCK_ITEM, false),
            ] {
                let Some(mixins) = one_mixin(name, ITEM_CLASS, body, found) else {
                    return;
                };
                assert_eq!(
                    declares_wood(mixins, class),
                    kept,
                    "{name} {class} {found:?}"
                );
            }
        }
    }

    /// The library's Mixin drops the components of its own two classes and what extends them. A
    /// mod's class is told from those by the class files of its chain.
    #[test]
    fn the_library_drops_its_own_items_components_alone() {
        let class = |name: &str, body: &str| (format!("{name}.java"), body.to_owned());
        let files = [
            class(
                "com/supermartijn642/core/item/BaseItem",
                "package com.supermartijn642.core.item; \
                 public class BaseItem extends net.minecraft.world.item.Item {}",
            ),
            class(
                "net/minecraft/world/item/Item",
                "package net.minecraft.world.item; public class Item {}",
            ),
            class(
                "demo/Plain",
                "package demo; public class Plain extends net.minecraft.world.item.Item {}",
            ),
            class(
                "demo/Next",
                "package demo; public class Next extends Plain {}",
            ),
            class(
                "demo/Own",
                "package demo; public class Own extends com.supermartijn642.core.item.BaseItem {}",
            ),
        ];
        let files: Vec<_> = files
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        let Some(classes) = javac("item-fuel-own", &files) else {
            return;
        };
        let body = "@Inject(method = \"<init>\", at = @At(\"RETURN\")) \
                    private void h(CallbackInfo ci) {}";
        for (class, linked, kept) in [
            ("demo/Plain", true, true),
            ("demo/Next", true, true),
            ("demo/Own", true, false),
            (CORE_ITEMS[0], true, false),
            (CORE_ITEMS[1], false, false),
            ("demo/Plain", false, false),
        ] {
            let mut host = StdHost::new();
            if linked {
                let files = classes
                    .iter()
                    .filter(|(name, _)| !name.starts_with("net/"))
                    .map(|(_, bytes)| ClassFile::parse(bytes).unwrap());
                host.link_classes("fixture", files).unwrap();
            }
            let (name, digest) = OWN_ITEMS_ONLY;
            let mixins = one_mixin(name, ITEM_CLASS, body, Some(digest)).unwrap();
            assert_eq!(
                declares_wood_in(host, mixins, class),
                kept,
                "{class} {linked}"
            );
        }
    }

    /// `mixins` after `edit` of each selected Mixin.
    fn edited(
        mixins: GameMixins,
        edit: impl Fn(&crate::runtime::game_mixin_gate::SelectedMixin) -> crate::runtime::game_mixin_gate::SelectedMixin,
    ) -> Selection {
        let GameMixins::Selected(selection) = mixins else {
            panic!("no selection");
        };
        let mut selection = Arc::into_inner(selection).unwrap();
        selection.replace_mixins(|_, mixin| Some(Arc::new(edit(mixin))));
        selection
    }

    /// The parent's shim of Fabric API's Mixin leaves the loader without an answer, so the launch
    /// has no digest for it. The hash of the mods' own file lets it pass, also from the cache;
    /// another file of that name, and one whose plugin may edit `Item`, withhold the fuel.
    #[test]
    fn a_shimmed_constructor_mixin_passes_by_the_mods_own_file() {
        let body = "@Inject(method = \"<init>\", at = @At(\"RETURN\")) \
                    private void h(CallbackInfo ci) {}";
        let name = CONSTRUCTOR_READ[0].0;
        for (pinned, veto, kept) in [
            (true, false, true),
            (false, false, false),
            (true, true, false),
        ] {
            for cached in [false, true] {
                let Some(mixins) = one_mixin(name, ITEM_CLASS, body, None) else {
                    return;
                };
                let mut selection = edited(mixins, |mixin| {
                    // Compiled here, so not the pinned bytes.
                    assert!(!mixin.item_constructor_read);
                    let mut mixin = if veto {
                        mixin.opaque("its plugin may edit Item".into())
                    } else {
                        mixin.clone()
                    };
                    mixin.item_constructor_read = pinned;
                    mixin
                });
                if cached {
                    selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
                }
                assert_eq!(
                    declares_wood(GameMixins::Selected(selection.into()), BLOCK_ITEM),
                    kept,
                    "pinned {pinned} veto {veto} cached {cached}"
                );
            }
        }
    }

    /// The pin stands for one file under one name.
    #[test]
    #[ignore = "requires DECAF_FABRIC_ITEM_API_JAR for fabric-item-api-v1 14.8.3 (26.3)"]
    fn the_real_fabric_item_mixin_matches_its_pin() {
        let path = std::env::var_os("DECAF_FABRIC_ITEM_API_JAR").unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let name = CONSTRUCTOR_READ[0].0;
        let mut bytes = Vec::new();
        let mut entry = zip.by_name(&format!("{name}.class")).unwrap();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        let file = ClassFile::parse(&bytes).unwrap();
        assert!(constructor_file_read(name, &file));
        assert!(!constructor_file_read(CONSTRUCTOR_READ[1].0, &file));
        let classes = BTreeMap::from([(name.to_owned(), file)]);
        // No loader answer at all, as under the shim.
        let selected = |target: &str| selection(&classes, &[(name, target)]);
        assert!(selected(ITEM_CLASS).on(ITEM_CLASS)[0].item_constructor_read);
        assert!(!selected(FUEL).on(FUEL)[0].item_constructor_read);
        assert!(declares_wood(
            GameMixins::Selected(selected(ITEM_CLASS).into()),
            BLOCK_ITEM
        ));
    }
}
