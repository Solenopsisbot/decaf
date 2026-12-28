//! What an `Item$Properties` builder was given to eat, as the `minecraft:food` and
//! `minecraft:consumable` components the item's declaration takes.
//!
//! `food_builder.rs` follows the calls. MC 26.3 (javap) says what they make:
//!
//! * `FoodProperties$Builder.<init>` stores nothing, so an unset field is 0, 0.0 or false, and the
//!   three setters only store. `build()` is `new FoodProperties(nutrition,
//!   FoodConstants.saturationByModifier(nutrition, modifier), canAlwaysEat)`, and that function is
//!   `nutrition * modifier * 2.0F`.
//! * `Item$Properties.food(food)` is `food(food, Consumables.DEFAULT_FOOD)`, which is
//!   `component(FOOD, food).component(CONSUMABLE, consumable)`.
//! * `Consumables.defaultFood()` sets each field of the builder to the default
//!   `Consumable.CODEC` gives a missing one, and `defaultDrink()` differs from it in the animation,
//!   the sound and the particles. `consumeSeconds` stores and `onConsume` appends.
//! * `new MobEffectInstance(effect, duration, amplifier)` is not ambient and shows its particles
//!   and its icon. The five-argument one shows the icon when it shows the particles.
//!
//! `Item.use`, `finishUsingItem`, `getUseDuration` and `getUseAnimation` read the two components
//! of the stack, so an item whose class leaves them to `Item` is eaten as its components say.
//!
//! Counted as before, with nothing stated: a number that may be a counted call's 0, an effect the
//! trace cannot name, any other component of the kind (`use_remainder`, `use_cooldown`,
//! `villager_food`), a class with its own say in how it is used, and a value the launch's Mixins
//! may change on its way ([`StdHost::item_component_kept`]).
use std::collections::BTreeMap;

use serde_json::{Value as Json, json};

use crate::runtime::builder_settings::uncarried;
use crate::runtime::item_fuel::INITIALIZER_DESC;
use crate::runtime::{
    ITEM_CLASS, ITEM_PROPERTIES_CLASS, MethodRef, RegistryDeclaration, StdHost, Value,
    builder_row_mut, expect_ref, game_object, jar_object,
};

/// The two components an item is eaten by.
pub const FOOD: &str = "minecraft:food";
pub const CONSUMABLE: &str = "minecraft:consumable";

/// The [`RegistryDeclaration::Item`] properties holding their JSON.
const FOOD_PROPERTY: &str = "component:minecraft:food";
const CONSUMABLE_PROPERTY: &str = "component:minecraft:consumable";

const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
const FOODS: &str = "net/minecraft/world/food/FoodProperties";
const FOOD_BUILDER: &str = "net/minecraft/world/food/FoodProperties$Builder";
const CONSTANTS: &str = "net/minecraft/world/food/FoodConstants";
const CONSUMABLE_CLASS: &str = "net/minecraft/world/item/component/Consumable";
const CONSUMABLE_BUILDER: &str = "net/minecraft/world/item/component/Consumable$Builder";
const CONSUMABLES: &str = "net/minecraft/world/item/component/Consumables";
const COMPONENTS: &str = "net/minecraft/core/component/DataComponents";
const TYPE: &str = "Lnet/minecraft/core/component/DataComponentType;";

/// Every method between the calls and the components of any item, beside those that take the
/// components on.
const METHODS: &[(&str, &str, &str)] = &[
    (
        ITEM_PROPERTIES_CLASS,
        "food",
        "(Lnet/minecraft/world/food/FoodProperties;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "food",
        "(Lnet/minecraft/world/food/FoodProperties;Lnet/minecraft/world/item/component/Consumable;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "component",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (FOODS, "<init>", "(IFZ)V"),
    (CONSTANTS, "saturationByModifier", "(IF)F"),
    (
        CONSUMABLE_CLASS,
        "<init>",
        "(FLnet/minecraft/world/item/ItemUseAnimation;Lnet/minecraft/core/Holder;ZLjava/util/List;)V",
    ),
    (
        CONSUMABLE_CLASS,
        "builder",
        "()Lnet/minecraft/world/item/component/Consumable$Builder;",
    ),
];

/// The classes whose every member is on the way.
const CLASSES: &[&str] = &[FOOD_BUILDER, CONSUMABLE_BUILDER, CONSUMABLES];

const FIELDS: &[(&str, &str, &str)] = &[
    (COMPONENTS, "FOOD", TYPE),
    (COMPONENTS, "CONSUMABLE", TYPE),
    (FOODS, "nutrition", "I"),
    (FOODS, "saturation", "F"),
    (FOODS, "canAlwaysEat", "Z"),
    (CONSUMABLE_CLASS, "consumeSeconds", "F"),
    (
        CONSUMABLE_CLASS,
        "animation",
        "Lnet/minecraft/world/item/ItemUseAnimation;",
    ),
    (CONSUMABLE_CLASS, "sound", "Lnet/minecraft/core/Holder;"),
    (CONSUMABLE_CLASS, "hasConsumeParticles", "Z"),
    (CONSUMABLE_CLASS, "onConsumeEffects", "Ljava/util/List;"),
];

/// The classes a stated effect is made by.
const EFFECT_CLASSES: &[&str] = &[
    "net/minecraft/world/effect/MobEffectInstance",
    "net/minecraft/world/item/consume_effects/ApplyStatusEffectsConsumeEffect",
];

/// The methods of `Item` (26.3) that read the two components of the stack, or that an item is
/// asked while it is used: a class with its own is not eaten as its components say.
const USES: &[(&str, &str)] = &[
    (
        "use",
        "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/InteractionHand;)Lnet/minecraft/world/InteractionResult;",
    ),
    (
        "finishUsingItem",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/LivingEntity;)Lnet/minecraft/world/item/ItemStack;",
    ),
    (
        "getUseDuration",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/entity/LivingEntity;)I",
    ),
    (
        "getUseAnimation",
        "(Lnet/minecraft/world/item/ItemStack;)Lnet/minecraft/world/item/ItemUseAnimation;",
    ),
    (
        "releaseUsing",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/LivingEntity;I)Z",
    ),
    (
        "onUseTick",
        "(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/item/ItemStack;I)V",
    ),
    ("useOnRelease", "(Lnet/minecraft/world/item/ItemStack;)Z"),
];

/// The fields of one `FoodProperties`, floats as bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Food {
    nutrition: i32,
    saturation: u32,
    always: bool,
}

impl Food {
    /// What `FoodProperties$Builder.build()` makes of its three fields.
    pub(crate) fn built(nutrition: i32, modifier: f32, always: bool) -> Self {
        let saturation = nutrition as f32 * modifier * 2.0;
        Self {
            nutrition,
            saturation: saturation.to_bits(),
            always,
        }
    }

    /// As `FoodProperties.DIRECT_CODEC` writes it.
    fn json(self) -> Json {
        let mut food = json!({
            "nutrition": self.nutrition,
            "saturation": f32::from_bits(self.saturation),
        });
        if self.always {
            food["can_always_eat"] = json!(true);
        }
        food
    }
}

/// One status effect a `Consumable` applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) id: &'static str,
    pub(crate) duration: i32,
    pub(crate) amplifier: i32,
    pub(crate) ambient: bool,
    pub(crate) visible: bool,
    /// The float's bits.
    pub(crate) probability: u32,
}

/// One `Consumable` made from a `Consumables` factory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Eaten {
    /// Made by `defaultDrink()`, not `defaultFood()`.
    pub(crate) drink: bool,
    /// The bits `consumeSeconds` was given.
    pub(crate) seconds: Option<u32>,
    pub(crate) effect: Option<Status>,
}

impl Eaten {
    /// `Consumables.DEFAULT_FOOD` or `DEFAULT_DRINK`.
    pub(crate) fn factory(drink: bool) -> Self {
        Self {
            drink,
            seconds: None,
            effect: None,
        }
    }

    /// As `Consumable.CODEC` writes it, which leaves out what `defaultFood()` sets.
    fn json(self) -> Json {
        let mut eaten = json!({});
        if self.drink {
            eaten["animation"] = json!("drink");
            eaten["sound"] = json!("minecraft:entity.generic.drink");
            eaten["has_consume_particles"] = json!(false);
        }
        if let Some(seconds) = self.seconds {
            eaten["consume_seconds"] = json!(f32::from_bits(seconds));
        }
        if let Some(status) = self.effect {
            eaten["on_consume_effects"] = json!([{
                "type": "minecraft:apply_effects",
                "effects": [{
                    "id": status.id,
                    "duration": status.duration,
                    "amplifier": status.amplifier,
                    "ambient": status.ambient,
                    "show_particles": status.visible,
                    "show_icon": status.visible,
                }],
                "probability": f32::from_bits(status.probability),
            }]);
        }
        eaten
    }
}

/// What the calls of one item builder that set a component of the kind left it with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Foods {
    food: Option<Food>,
    eaten: Option<Eaten>,
    /// Some call of the kind was not read. It stays so: a later one may not undo all it did.
    unread: bool,
}

impl StdHost {
    fn change_item_foods(&mut self, marker: &str, change: impl FnOnce(&mut Foods)) {
        let Some(row) = self.item_property_builders.get(marker) else {
            return;
        };
        let before = row.foods.as_deref().copied();
        let mut foods = before.unwrap_or_default();
        change(&mut foods);
        // A call that changes nothing leaves the record shared.
        if before != Some(foods)
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.foods = Some(Box::new(foods));
        }
    }

    /// `Item$Properties.food` was called with these two, `None` for one the trace cannot state.
    pub(crate) fn store_item_food(
        &mut self,
        marker: &str,
        food: Option<Food>,
        eaten: Option<Eaten>,
    ) {
        self.change_item_foods(marker, |foods| {
            foods.unread |= food.is_none() || eaten.is_none();
            (foods.food, foods.eaten) = (food, eaten);
        });
    }

    /// `component(CONSUMABLE, ..)` was called with this one.
    pub(crate) fn store_item_consumable(&mut self, marker: &str, eaten: Option<Eaten>) {
        self.change_item_foods(marker, |foods| {
            foods.unread |= eaten.is_none();
            foods.eaten = eaten;
        });
    }

    /// Note that the item builder `marker` was given a component of the kind by a call the trace
    /// did not take: what it made is not known.
    pub(crate) fn note_item_food(&mut self, marker: &str, setter: &MethodRef, args: &[Value]) {
        if setter.owner != ITEM_PROPERTIES_CLASS {
            return;
        }
        let unread = match setter.name.as_str() {
            "food" | "villagerFood" | "usingConvertsTo" | "useCooldown" => true,
            // A `null` removes the component.
            "component" | "delayedComponent" | "delayedHolderComponent" => args
                .first()
                .and_then(game_object::handle_key)
                .and_then(|key| key.strip_prefix("game/data-component-type/"))
                .is_some_and(|id| uncarried::of_component(id) == uncarried::FOOD),
            _ => false,
        };
        if unread {
            self.change_item_foods(marker, |foods| foods.unread = true);
        }
    }

    /// Forget what the builder `receiver` holds when `field` is its component initializer: the
    /// host does not read what was written.
    pub(crate) fn forget_written_item_food(&mut self, receiver: Option<&Value>, field: &MethodRef) {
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
                    row.foods.is_some() && !self.constructed_items.contains(*marker)
                })
                .map(|(marker, _)| marker.clone())
                .collect(),
        };
        for marker in markers {
            self.change_item_foods(&marker, |foods| foods.unread = true);
        }
    }

    /// Whether `item`'s class leaves every method of [`USES`] to `Item`. `BlockItem` declares
    /// none; no other vanilla class is asked for.
    fn eaten_as_an_item(&self, item: &Value) -> bool {
        let Some(mut class) = jar_object::value_marker_class(item) else {
            return false;
        };
        for _ in 0..64 {
            if class == ITEM_CLASS || class == BLOCK_ITEM {
                return true;
            }
            if class.starts_with("net/minecraft/") || !self.mod_class_unmixed(class) {
                return false;
            }
            let Some(file) = self.linked_classes.get(class) else {
                return false;
            };
            if USES
                .iter()
                .any(|(name, descriptor)| file.method(name, descriptor).is_some())
            {
                return false;
            }
            class = &file.super_name;
        }
        false
    }

    /// The components of the kind the registered `item` has, by id, or `None` when any of them is
    /// not known exactly.
    fn item_foods(&self, item: &Value) -> Option<BTreeMap<&'static str, Json>> {
        let foods = expect_ref(item)
            .and_then(|marker| self.item_property_builders.get(marker))
            .and_then(|row| row.foods.as_deref())
            .filter(|foods| !foods.unread)?;
        let effect = foods.eaten.is_some_and(|eaten| eaten.effect.is_some());
        let classes = CLASSES
            .iter()
            .chain(if effect { EFFECT_CLASSES } else { &[] });
        if !classes
            .into_iter()
            .all(|class| self.game_class_untargeted(class))
            || !self.item_component_kept(item, METHODS, FIELDS)
            || !self.eaten_as_an_item(item)
        {
            return None;
        }
        let food = foods.food.map(|food| (FOOD, food.json()));
        let eaten = foods.eaten.map(|eaten| (CONSUMABLE, eaten.json()));
        Some(food.into_iter().chain(eaten).collect())
    }

    /// Add the components to the declaration of the registered `item` that is known to have them.
    pub(crate) fn declare_item_foods(
        &self,
        item: &Value,
        properties: &mut BTreeMap<String, String>,
    ) {
        for (id, component) in self.item_foods(item).unwrap_or_default() {
            let property = if id == FOOD {
                FOOD_PROPERTY
            } else {
                CONSUMABLE_PROPERTY
            };
            properties.insert(property.to_owned(), component.to_string());
        }
    }

    /// The components of each item an embedder may declare with them, by item id. The first typed
    /// declaration of an id decides, as it is the one the game is given. A selection that changed
    /// after the registration proves none.
    pub fn declared_item_foods(&self) -> BTreeMap<String, BTreeMap<&'static str, Json>> {
        let mut found = BTreeMap::new();
        for entry in self.registrations() {
            if let Some(RegistryDeclaration::Item { properties, .. }) = &entry.declaration {
                found.entry(entry.id.clone()).or_insert_with(|| {
                    states_food(properties)
                        .then(|| self.item_foods(&entry.value))
                        .flatten()
                });
            }
        }
        found
            .into_iter()
            .filter_map(|(id, foods)| Some((id, foods?)))
            .collect()
    }

    /// How many items were registered with the components in their declaration: each is one the
    /// registration did not count.
    pub fn stated_item_foods(&self) -> usize {
        self.registrations()
            .iter()
            .filter(|entry| {
                matches!(&entry.declaration, Some(RegistryDeclaration::Item { properties, .. })
                    if states_food(properties))
            })
            .count()
    }
}

/// Whether an item declaration has all its builder was given of the kind.
pub(crate) fn states_food(properties: &BTreeMap<String, String>) -> bool {
    properties.contains_key(FOOD_PROPERTY) || properties.contains_key(CONSUMABLE_PROPERTY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::item_fuel::tests::{builder, component_type, item, one_mixin, register, set};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, content, vanilla_holders};

    const MOB: &str = "net/minecraft/world/effect/MobEffectInstance";
    const APPLY: &str = "net/minecraft/world/item/consume_effects/ApplyStatusEffectsConsumeEffect";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// The mod's calls, each with whether the bridge proved its numbers to be constants.
    struct Mod {
        host: StdHost,
        serial: usize,
    }

    impl Mod {
        fn new() -> Self {
            let mut host = StdHost::new();
            host.emit_unknown_value_markers = true;
            Self { host, serial: 100 }
        }

        fn made(&mut self, class: &str) -> Value {
            self.serial += 1;
            jar_object::handle(format!("{class}#{}", self.serial))
        }

        fn call(&mut self, r: &MethodRef, on: &Value, args: &[Value], proven: bool) -> Value {
            if proven {
                self.host.prove_block_numbers(r);
            }
            let answer = self.host.capture_food_call(r, on, args);
            self.host.clear_block_number_proof();
            answer.expect("a followed call").unwrap()
        }

        /// `new FoodProperties.Builder().nutrition(n).saturationModifier(m).build()`.
        fn food(&mut self, nutrition: i32, modifier: f32, always: bool, proven: bool) -> Value {
            let food = self.made(FOOD_BUILDER);
            let own = |params: &str| format!("({params})L{FOOD_BUILDER};");
            self.call(&member(FOOD_BUILDER, "<init>", "()V"), &food, &[], false);
            let nutrition = [Value::Int(nutrition)];
            let setter = member(FOOD_BUILDER, "nutrition", &own("I"));
            self.call(&setter, &food, &nutrition, proven);
            let modifier = [Value::Float(modifier.into())];
            let setter = member(FOOD_BUILDER, "saturationModifier", &own("F"));
            self.call(&setter, &food, &modifier, proven);
            if always {
                let setter = member(FOOD_BUILDER, "alwaysEdible", &own(""));
                self.call(&setter, &food, &[], false);
            }
            let build = member(FOOD_BUILDER, "build", &format!("()L{FOODS};"));
            self.call(&build, &food, &[], false)
        }

        /// A `Consumables` factory's builder with these calls, built.
        fn consumable(
            &mut self,
            factory: &str,
            seconds: Option<f32>,
            effect: Option<Value>,
            proven: bool,
        ) -> Value {
            let own = |params: &str| format!("({params})L{CONSUMABLE_BUILDER};");
            let builder = self.made(CONSUMABLE_BUILDER);
            let create = member(CONSUMABLES, factory, &own(""));
            let builder = self.host.open_default_food(&create, builder).unwrap();
            if let Some(seconds) = seconds {
                let setter = member(CONSUMABLE_BUILDER, "consumeSeconds", &own("F"));
                self.call(&setter, &builder, &[Value::Float(seconds.into())], proven);
            }
            if let Some(effect) = effect {
                let append = own("Lnet/minecraft/world/item/consume_effects/ConsumeEffect;");
                let append = member(CONSUMABLE_BUILDER, "onConsume", &append);
                self.call(&append, &builder, &[effect], false);
            }
            let build = member(
                CONSUMABLE_BUILDER,
                "build",
                &format!("()L{CONSUMABLE_CLASS};"),
            );
            self.call(&build, &builder, &[], false)
        }

        /// `new ApplyStatusEffectsConsumeEffect(new MobEffectInstance(POISON, 100, 1), 0.5F)`.
        fn poison(&mut self, proven: bool) -> Value {
            let holder = "Lnet/minecraft/core/Holder;";
            let effects = "net/minecraft/world/effect/MobEffects";
            let poison = vanilla_holders::static_field(&member(effects, "POISON", holder)).unwrap();
            let status = self.made(MOB);
            let init = member(MOB, "<init>", &format!("({holder}II)V"));
            let args = [poison, Value::Int(100), Value::Int(1)];
            self.call(&init, &status, &args, proven);
            let apply = self.made(APPLY);
            let init = member(APPLY, "<init>", &format!("(L{MOB};F)V"));
            self.call(&init, &apply, &[status, Value::Float(0.5)], proven);
            apply
        }

        fn eat(&mut self, item: &Value, food: Value, consumable: Option<Value>) {
            let params = match consumable {
                Some(_) => format!("L{FOODS};L{CONSUMABLE_CLASS};"),
                None => format!("L{FOODS};"),
            };
            let store = member(
                ITEM_PROPERTIES_CLASS,
                "food",
                &format!("({params})L{ITEM_PROPERTIES_CLASS};"),
            );
            let args: Vec<_> = [food].into_iter().chain(consumable).collect();
            self.call(&store, item, &args, false);
        }

        /// Register an item of `class` built from `builder`: its components of the kind, and how
        /// often the registration was counted for them.
        fn registered(&mut self, builder: &Value, class: &str) -> (Json, usize) {
            self.serial += 1;
            let id = format!("item_{}", self.serial);
            let item = item(&mut self.host, builder, class, self.serial);
            let before = counted(&self.host);
            register(&mut self.host, &id, &item);
            let entry = self.host.registrations().last().unwrap();
            assert!(entry.declaration.is_some());
            let file = content::declarations(std::slice::from_ref(entry))[0].file_json();
            let foods: serde_json::Map<String, Json> = [FOOD, CONSUMABLE]
                .into_iter()
                .filter_map(|id| Some((id.to_owned(), file["components"].get(id)?.clone())))
                .collect();
            let given = self.host.declared_item_foods();
            assert_eq!(
                given
                    .get(&format!("demo:{id}"))
                    .map_or(json!({}), |given| json!(given)),
                Json::Object(foods.clone())
            );
            (Json::Object(foods), counted(&self.host) - before)
        }
    }

    fn counted(host: &StdHost) -> usize {
        let key = uncarried::KEYS
            .iter()
            .find_map(|(kind, key)| (*kind == uncarried::FOOD).then_some(*key));
        host.unknown_host_calls()
            .into_iter()
            .find_map(|(name, count)| (Some(name.as_str()) == key).then_some(count))
            .unwrap_or(0)
    }

    fn plain() -> Json {
        json!({ FOOD: { "nutrition": 6, "saturation": 6.0_f32 * 0.6 * 2.0 }, CONSUMABLE: {} })
    }

    #[test]
    fn a_food_is_stated_with_the_saturation_the_game_computes() {
        let mut m = Mod::new();
        let stew = builder(&mut m.host, "stew", 1);
        let food = m.food(6, 0.6, false, false);
        m.eat(&stew, food, None);
        for class in [ITEM_CLASS, BLOCK_ITEM] {
            assert_eq!(m.registered(&stew, class), (plain(), 0), "{class}");
        }
        assert_eq!(m.host.stated_item_foods(), 2);

        let cider = builder(&mut m.host, "cider", 2);
        let food = m.food(1, 0.1, true, false);
        let effect = m.poison(false);
        let consumable = m.consumable("defaultDrink", Some(2.0), Some(effect), false);
        m.eat(&cider, food, Some(consumable));
        assert_eq!(
            m.registered(&cider, ITEM_CLASS),
            (
                json!({
                    FOOD: { "nutrition": 1, "saturation": 0.1_f32 * 2.0, "can_always_eat": true },
                    CONSUMABLE: {
                        "animation": "drink",
                        "sound": "minecraft:entity.generic.drink",
                        "has_consume_particles": false,
                        "consume_seconds": 2.0_f32,
                        "on_consume_effects": [{
                            "type": "minecraft:apply_effects",
                            "effects": [{
                                "id": "minecraft:poison",
                                "duration": 100,
                                "amplifier": 1,
                                "ambient": false,
                                "show_particles": true,
                                "show_icon": true,
                            }],
                            "probability": 0.5_f32,
                        }],
                    },
                }),
                0
            )
        );
    }

    /// After a counted 0 every number needs the bridge's proof, whichever call takes it.
    #[test]
    fn a_number_that_may_be_a_counted_answer_is_not_stated() {
        for unproven in [None, Some("food"), Some("seconds"), Some("effect")] {
            let mut m = Mod::new();
            m.host.counted_numeric_answered = true;
            let pie = builder(&mut m.host, "pie", 1);
            let food = m.food(6, 0.6, false, unproven != Some("food"));
            let effect = m.poison(unproven != Some("effect"));
            let proven = unproven != Some("seconds");
            let consumable = m.consumable("defaultFood", Some(0.8), Some(effect), proven);
            m.eat(&pie, food, Some(consumable));
            let (foods, counted) = m.registered(&pie, ITEM_CLASS);
            if unproven.is_none() {
                assert_eq!(foods[CONSUMABLE]["consume_seconds"], json!(0.8_f32));
                assert_eq!(counted, 0);
            } else {
                assert_eq!((foods, counted), (json!({}), 1), "{unproven:?}");
            }
        }
        // A proof of another call proves nothing.
        let mut m = Mod::new();
        m.host.counted_numeric_answered = true;
        let setter = member(FOOD_BUILDER, "nutrition", &format!("(I)L{FOOD_BUILDER};"));
        assert!(m.host.wants_item_number_proof(&setter));
        let build = member(FOOD_BUILDER, "build", &format!("()L{FOODS};"));
        assert!(!m.host.wants_item_number_proof(&build));
        m.host.prove_block_numbers(&member(
            FOOD_BUILDER,
            "saturationModifier",
            &format!("(F)L{FOOD_BUILDER};"),
        ));
        let food = m.made(FOOD_BUILDER);
        let init = member(FOOD_BUILDER, "<init>", "()V");
        m.host
            .capture_food_call(&init, &food, &[])
            .unwrap()
            .unwrap();
        m.host
            .capture_food_call(&setter, &food, &[Value::Int(3)])
            .unwrap()
            .unwrap();
        let setter = member(
            FOOD_BUILDER,
            "saturationModifier",
            &format!("(F)L{FOOD_BUILDER};"),
        );
        m.call(&setter, &food, &[Value::Float(0.5)], true);
        let food = m.call(&build, &food, &[], false);
        let pie = builder(&mut m.host, "pie", 1);
        m.eat(&pie, food, None);
        assert_eq!(m.registered(&pie, ITEM_CLASS), (json!({}), 1));
    }

    /// Any other component of the kind, and one whose value is not read, is counted.
    #[test]
    fn a_component_the_trace_did_not_take_is_counted() {
        let params = "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;";
        let other = || jar_object::handle("demo/Value#1".into());
        for (id, expected) in [
            ("minecraft:use_remainder", (json!({}), 1)),
            ("minecraft:use_cooldown", (json!({}), 1)),
            (CONSUMABLE, (json!({}), 1)),
            (FOOD, (json!({}), 1)),
            // Another kind's component changes nothing of these.
            ("minecraft:item_name", (plain(), 0)),
        ] {
            let mut m = Mod::new();
            let stew = builder(&mut m.host, "stew", 1);
            let food = m.food(6, 0.6, false, false);
            m.eat(&stew, food, None);
            let args = [component_type(id), other()];
            set(&mut m.host, &stew, "component", params, &args);
            assert_eq!(m.registered(&stew, ITEM_CLASS), expected, "{id}");
        }
        // An effect of the mod's own.
        let mut m = Mod::new();
        let stew = builder(&mut m.host, "stew", 1);
        let food = m.food(6, 0.6, false, false);
        let effect = m.made("demo/Hiccups");
        let consumable = m.consumable("defaultFood", None, Some(effect), false);
        m.eat(&stew, food, Some(consumable));
        assert_eq!(m.registered(&stew, ITEM_CLASS), (json!({}), 1));
    }

    /// A direct write of the initializer hides what the builder holds from then on.
    #[test]
    fn a_written_initializer_is_not_known() {
        let field = member(
            ITEM_PROPERTIES_CLASS,
            "componentInitializer",
            INITIALIZER_DESC,
        );
        for identified in [true, false] {
            let mut m = Mod::new();
            let stew = builder(&mut m.host, "stew", 1);
            let food = m.food(6, 0.6, false, false);
            m.eat(&stew, food, None);
            assert_eq!(m.registered(&stew, ITEM_CLASS), (plain(), 0));
            if identified {
                m.host
                    .forget_written_builder_field(&stew, &field, Some(true));
            } else {
                m.host.forget_unidentified_builder_field(&field);
            }
            assert_eq!(m.registered(&stew, ITEM_CLASS), (json!({}), 1));
        }
    }

    /// A class with its own say in how it is used, one that was not read and a vanilla one that
    /// is not a plain item are not eaten as the components say.
    #[test]
    fn a_class_that_answers_its_own_use_is_counted() {
        let sources = [
            (
                "net/minecraft/world/item/ItemStack.java",
                "package net.minecraft.world.item; public class ItemStack {}",
            ),
            (
                "net/minecraft/world/item/Item.java",
                "package net.minecraft.world.item; public class Item { public boolean useOnRelease(ItemStack s) { return false; } }",
            ),
            (
                "demo/Plain.java",
                "package demo; public class Plain extends net.minecraft.world.item.Item { public boolean useOnRelease() { return true; } }",
            ),
            (
                "demo/Own.java",
                "package demo; public class Own extends Plain { @Override public boolean useOnRelease(net.minecraft.world.item.ItemStack s) { return true; } }",
            ),
            (
                "demo/Below.java",
                "package demo; public class Below extends Own {}",
            ),
        ];
        let Some(classes) = javac("item-food-uses", &sources) else {
            return;
        };
        let mut m = Mod::new();
        let parsed = ["demo/Plain", "demo/Own", "demo/Below"]
            .map(|name| ClassFile::parse(&classes[name]).unwrap());
        m.host.link_classes("fixture", parsed).unwrap();
        let stew = builder(&mut m.host, "stew", 1);
        let food = m.food(6, 0.6, false, false);
        m.eat(&stew, food, None);
        for (class, kept) in [
            ("demo/Plain", true),
            ("demo/Own", false),
            ("demo/Below", false),
            ("demo/Unread", false),
            ("net/minecraft/world/item/BowItem", false),
        ] {
            let expected = if kept { (plain(), 0) } else { (json!({}), 1) };
            assert_eq!(m.registered(&stew, class), expected, "{class}");
        }
    }

    /// A Mixin on the way takes the proof back, one elsewhere does not.
    #[test]
    fn a_mixin_on_the_way_withholds_the_food() {
        for (target, method, kept) in [
            (CONSTANTS, "saturationByModifier", false),
            (CONSUMABLE_CLASS, "consumeTicks", true),
            (MOB, "tick", true),
        ] {
            let body = format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) \
                 private static void hook(CallbackInfo ci) {{}}"
            );
            let Some(mixins) = one_mixin("demo/Hook", target, &body, None) else {
                return;
            };
            for effect in [false, true] {
                let mut m = Mod::new();
                m.host.install_game_mixins(mixins.clone());
                let stew = builder(&mut m.host, "stew", 1);
                let food = m.food(6, 0.6, false, false);
                let effect = effect.then(|| m.poison(false));
                // Any Mixin on the effect's own classes withholds an effect.
                let kept = kept && (effect.is_none() || target != MOB);
                let consumable = m.consumable("defaultFood", Some(0.8), effect, false);
                m.eat(&stew, food, Some(consumable));
                let (foods, counted) = m.registered(&stew, ITEM_CLASS);
                assert_eq!(
                    (foods.get(FOOD).is_some(), counted),
                    (kept, usize::from(!kept)),
                    "{method}"
                );
            }
        }
        let mut m = Mod::new();
        let stew = builder(&mut m.host, "stew", 1);
        let food = m.food(6, 0.6, false, false);
        m.eat(&stew, food, None);
        m.host.install_game_mixins(GameMixins::Pending);
        assert_eq!(m.registered(&stew, ITEM_CLASS), (json!({}), 1));
    }
}
