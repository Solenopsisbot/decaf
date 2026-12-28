//! Capture the input of a deferred food component. The 26.3 surface has a
//! mutable FoodProperties.Builder with two primitive setters and the no-argument
//! alwaysEdible, which only stores true and returns its receiver. The product is
//! a different type, a record with saturation rather than saturationModifier.
//! There is no getter or equality model here. A build still counts and answers
//! its ordinary #705 placeholder. Only a store into Item.Properties can transfer
//! these inputs without reading that record; what the item is then declared with
//! is item_food.rs's.

use super::*;
use crate::runtime::item_food::{Eaten, Food, Status};

const BUILDER: &str = "net/minecraft/world/food/FoodProperties$Builder";
const BUILD: &str = "()Lnet/minecraft/world/food/FoodProperties;";
const ALWAYS_EDIBLE: &str = "()Lnet/minecraft/world/food/FoodProperties$Builder;";
const STORE: &str =
    "(Lnet/minecraft/world/food/FoodProperties;)Lnet/minecraft/world/item/Item$Properties;";
const SETTING: &str = "foodBuilderInputs";
const COMPONENT: &str = "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;";
const CONSUMABLE_TYPE: &str = "game/data-component-type/minecraft:consumable";
const FOOD_TYPE: &str = "game/data-component-type/minecraft:food";
const BOTH: &str = "(Lnet/minecraft/world/food/FoodProperties;Lnet/minecraft/world/item/component/Consumable;)Lnet/minecraft/world/item/Item$Properties;";
pub(crate) const CONSUMABLE_BUILDER: &str = "net/minecraft/world/item/component/Consumable$Builder";
const CONSUMABLES: &str = "net/minecraft/world/item/component/Consumables";
const CONSUME_SECONDS: &str = "(F)Lnet/minecraft/world/item/component/Consumable$Builder;";
const CONSUMABLE_BUILD: &str = "()Lnet/minecraft/world/item/component/Consumable;";
const ON_CONSUME: &str = "(Lnet/minecraft/world/item/consume_effects/ConsumeEffect;)Lnet/minecraft/world/item/component/Consumable$Builder;";
const MOB: &str = "net/minecraft/world/effect/MobEffectInstance";
const APPLY: &str = "net/minecraft/world/item/consume_effects/ApplyStatusEffectsConsumeEffect";

#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    // A decoded marker or a result from another host cannot authorize a store.
    scope: Arc<()>,
    builders: BTreeMap<String, Inputs>,
    // Constructor argument copies only. No retained Java callback, simulated
    // status effect, default fields or claim about the current effect state.
    effects: BTreeMap<String, (u64, Stage)>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Inputs {
    origin: u64,
    nutrition: Option<i32>,
    modifier: Option<u32>,
    // The call was made. False only means it was not seen, never a field value.
    always_edible: bool,
    // Primitive provenance can be lost on the way through the JVM. Such
    // inputs can still be recorded as writes, never as known numbers.
    uncertain: bool,
}

impl Inputs {
    /// Both numbers, or alwaysEdible alone (Farmer's Delight apple cider).
    /// One number without the other, or an untouched builder, stays unsupported.
    fn buildable(&self) -> bool {
        match (self.nutrition, self.modifier) {
            (Some(_), Some(_)) => true,
            (None, None) => self.always_edible,
            _ => false,
        }
    }

    /// The food `build` makes of a [`Self::buildable`] builder, `None` when a number of it may be
    /// a counted call's.
    fn stated(&self) -> Option<Food> {
        // A field no setter wrote is what `Object.<init>` left: 0, 0.0 and false.
        let modifier = f32::from_bits(self.modifier.unwrap_or(0));
        (!self.uncertain)
            .then(|| Food::built(self.nutrition.unwrap_or(0), modifier, self.always_edible))
    }
}

#[derive(Debug)]
pub(crate) struct Snapshot {
    scope: Arc<()>,
    product: Product,
}

#[derive(Clone, Copy, Debug)]
enum Product {
    Food(Inputs),
    Consumable(Consumable),
}

#[derive(Clone, Copy, Debug)]
struct Mob {
    id: &'static str,
    duration: i32,
    amplifier: i32,
    // ambient and visible, for the constructor that takes them.
    flags: Option<(bool, bool)>,
    uncertain: bool,
}

#[derive(Clone, Copy, Debug)]
struct Effect {
    mob: Mob,
    probability: u32,
}

/// The calls made on one `Consumables` factory builder, never the record's
/// fields. A default the factory set is only known by the factory's name.
#[derive(Clone, Copy, Debug)]
struct Consumable {
    factory: &'static str,
    // The float's bits, and whether its provenance is uncertain.
    seconds: Option<(u32, bool)>,
    effect: Option<Applied>,
}

#[derive(Clone, Copy, Debug)]
enum Applied {
    Status(Effect),
    // The builder holds the mod's object. Nothing here can say what it does,
    // so the onConsume call that supplied it was counted.
    Opaque,
}

impl Consumable {
    /// The consumable the calls make, `None` when a number of it or what its effect does is not
    /// known.
    fn stated(&self) -> Option<Eaten> {
        let mut eaten = Eaten::factory(self.factory == "defaultDrink");
        if let Some((bits, uncertain)) = self.seconds {
            if uncertain {
                return None;
            }
            eaten.seconds = Some(bits);
        }
        eaten.effect = match self.effect {
            Some(Applied::Status(Effect { mob, probability })) if !mob.uncertain => {
                // 26.3: `this(effect, duration, amplifier, false, true)`.
                let (ambient, visible) = mob.flags.unwrap_or((false, true));
                Some(Status {
                    id: mob.id,
                    duration: mob.duration,
                    amplifier: mob.amplifier,
                    ambient,
                    visible,
                    probability,
                })
            }
            Some(_) => return None,
            None => None,
        };
        Some(eaten)
    }

    /// The diagnostic text of the calls.
    fn text(&self) -> String {
        let mut text = self.factory.to_owned();
        match self.seconds {
            Some((_, true)) => text.push_str(".consumeSeconds=?"),
            Some((bits, false)) => text.push_str(&format!(".consumeSeconds=0x{bits:08x}")),
            None => {}
        }
        match self.effect {
            Some(Applied::Status(Effect { mob, probability })) => {
                text.push_str(&format!(".onConsume={},", mob.id));
                if mob.uncertain {
                    text.push_str("duration=?,amplifier=?,probability=?");
                } else {
                    text.push_str(&format!(
                        "duration={},amplifier={},probability=0x{probability:08x}",
                        mob.duration, mob.amplifier
                    ));
                }
                match mob.flags {
                    Some(_) if mob.uncertain => text.push_str(",ambient=?,visible=?"),
                    Some((ambient, visible)) => {
                        text.push_str(&format!(",ambient={ambient},visible={visible}"));
                    }
                    None => {}
                }
            }
            Some(Applied::Opaque) => text.push_str(".onConsume=?"),
            None => {}
        }
        text
    }
}

/// The part of a recorded [`SETTING`] that `food` wrote, without the consumable
/// a later `component(CONSUMABLE, ..)` replaces.
fn food_part(text: &str) -> Option<&str> {
    text.starts_with("nutrition=").then(|| {
        text.find(",default")
            .or_else(|| text.find(",DEFAULT_"))
            .map_or(text, |end| &text[..end])
    })
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Instance(Mob),
    Application(Effect),
    // A status effect application whose constructor ran with an instance this
    // trace did not capture.
    Opaque,
    Consumer(Consumable),
}

impl State {
    pub(crate) fn heap_bytes(&self) -> usize {
        fn bytes<T>(rows: &BTreeMap<String, T>) -> usize {
            rows.keys()
                .map(|key| key.capacity() + 2 * std::mem::size_of::<(String, T)>())
                .sum()
        }
        bytes(&self.builders) + bytes(&self.effects)
    }

    pub(crate) fn len(&self) -> usize {
        self.builders.len() + self.effects.len()
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &String> {
        self.builders.keys().chain(self.effects.keys())
    }

    pub(crate) fn forget(&mut self, key: &str) {
        self.builders.remove(key);
        self.effects.remove(key);
    }

    pub(crate) fn clear(&mut self) {
        self.builders.clear();
        self.effects.clear();
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.builders.retain(|key, _| keep(key));
        self.effects.retain(|key, _| keep(key));
    }

    fn stage(&self, value: &HostRef, class: &str) -> Option<Stage> {
        let (origin, stage) = self.effects.get(value.key())?;
        (value.kind() == HostKind::JarObject
            && value.class() == Some(class)
            && *origin == value.origin())
        .then_some(*stage)
    }
}

impl StdHost {
    /// On the pinned Fabric declaration only. The bridge supplies the Java
    /// allocation's original handle, never a model allocation or an alias
    /// route. Unsupported shapes keep the normal call and refusal paths.
    #[doc(hidden)]
    pub fn capture_food_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        if !self.emit_unknown_value_markers
            || self.strict_unknown_host_calls
            || handle.kind() != HostKind::JarObject
            || handle.class() != Some(r.owner.as_str())
        {
            return None;
        }
        if r.owner == ITEM_PROPERTIES_CLASS {
            // The ordinary call counts a setter a selected Mixin may change,
            // and drops the builder's record.
            if !self.game_builder_exact(r) {
                return None;
            }
            return match r.name.as_str() {
                "attributes" => self.store_armor_attributes(r, receiver, args),
                "component" => self.store_component(r, receiver, args),
                _ => self.store_food_inputs(r, receiver, args),
            };
        }
        if r.owner == CONSUMABLE_BUILDER {
            return self.consume_step(r, receiver, handle, args);
        }
        if r.owner == MOB || r.owner == APPLY {
            return self.capture_effect(r, receiver, handle, args);
        }
        if r.owner != BUILDER {
            return None;
        }
        let marker = handle.key();
        // Setter identity and the stored inputs require the vanilla builder. A
        // newly unknown selection also invalidates a previously observed chain.
        if !self.game_class_untargeted(BUILDER) {
            self.food_inputs.builders.remove(marker);
            return None;
        }
        if matches!(
            (r.name.as_str(), r.descriptor.as_str(), args),
            ("<init>", "()V", [])
        ) {
            if self.food_inputs.len() >= property_builder_row_cap()
                || self.food_inputs.builders.contains_key(marker)
            {
                return None;
            }
            self.record(r, Some(receiver), args);
            // Constructor defaults are unavailable. Keep that call counted.
            let result = self.unknown_host_call(r);
            if result.is_ok() {
                self.food_inputs.builders.insert(
                    marker.to_owned(),
                    Inputs {
                        origin: handle.origin(),
                        ..Inputs::default()
                    },
                );
            }
            return Some(result);
        }
        let doubted = self.numbers_doubted(r);
        let inputs = self.food_inputs.builders.get_mut(marker)?;
        if inputs.origin != handle.origin() {
            return None;
        }
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            (
                "nutrition",
                "(I)Lnet/minecraft/world/food/FoodProperties$Builder;",
                [Value::Int(n)],
            ) if (1..=20).contains(n) => {
                inputs.nutrition = Some(*n);
                inputs.uncertain |= doubted;
            }
            (
                "saturationModifier",
                "(F)Lnet/minecraft/world/food/FoodProperties$Builder;",
                [Value::Float(m)],
            ) if (0.0..=1.0).contains(m) && !m.is_sign_negative() && *m == f64::from(*m as f32) => {
                inputs.modifier = Some((*m as f32).to_bits());
                inputs.uncertain |= doubted;
            }
            // No operand, so no numeric provenance to lose.
            ("alwaysEdible", ALWAYS_EDIBLE, []) => inputs.always_edible = true,
            ("build", BUILD, []) if inputs.buildable() => {
                let product = Product::Food(*inputs);
                return Some(self.capture_product(r, receiver, product));
            }
            _ => {
                // In particular, a counted setter followed by a build through
                // another alias must never recover old settings.
                self.food_inputs.builders.remove(marker);
                return None;
            }
        }
        self.record(r, Some(receiver), args);
        Some(Ok(receiver.clone()))
    }

    /// Whether the call of `r` is one the bridge should look for a proof of the numbers of
    /// ([`Self::prove_block_numbers`]): each is stored in an item's
    /// builder, a food, a consumable or an effect.
    #[doc(hidden)]
    pub fn wants_item_number_proof(&self, r: &MethodRef) -> bool {
        self.counted_numeric_answered
            && matches!(
                (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()),
                (
                    BUILDER,
                    "nutrition",
                    "(I)Lnet/minecraft/world/food/FoodProperties$Builder;"
                ) | (
                    BUILDER,
                    "saturationModifier",
                    "(F)Lnet/minecraft/world/food/FoodProperties$Builder;"
                ) | (CONSUMABLE_BUILDER, "consumeSeconds", CONSUME_SECONDS)
                    | (
                        ITEM_PROPERTIES_CLASS,
                        "stacksTo" | "durability",
                        "(I)Lnet/minecraft/world/item/Item$Properties;"
                    )
                    | (
                        MOB,
                        "<init>",
                        "(Lnet/minecraft/core/Holder;II)V" | "(Lnet/minecraft/core/Holder;IIZZ)V"
                    )
                    | (
                        APPLY,
                        "<init>",
                        "(Lnet/minecraft/world/effect/MobEffectInstance;F)V"
                    )
            )
    }

    /// Whether a number or a boolean of this call of `r` may be a counted call's 0 or false: one
    /// was answered in the session, and the bridge did not prove this call's to be constants.
    fn numbers_doubted(&self, r: &MethodRef) -> bool {
        let proven = self
            .clean_primitive_args
            .as_ref()
            .filter(|(call, _)| call == r)
            .map_or(0, |(_, mask)| *mask);
        self.counted_numeric_answered
            && descriptor_arguments(&r.descriptor)
                .iter()
                .enumerate()
                .any(|(index, parameter)| {
                    (parameter == "Z" || is_numeric_descriptor(parameter))
                        && (index >= 64 || proven & (1u64 << index) == 0)
                })
    }

    fn capture_product(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        product: Product,
    ) -> Result<Value, NativeError> {
        let snapshot = Snapshot {
            scope: self.food_inputs.scope.clone(),
            product,
        };
        self.record(r, Some(receiver), &[]);
        self.unknown_host_call(r).map(|answer| match answer {
            Value::Host(h) if h.kind() == HostKind::UnknownValue => {
                Value::Host(h.with_food_snapshot(snapshot))
            }
            _ => answer,
        })
    }

    pub(crate) fn accepts_default_food(&self, r: &MethodRef) -> bool {
        self.emit_unknown_value_markers
            && !self.strict_unknown_host_calls
            && self.food_inputs.len() < property_builder_row_cap()
            && r.owner == CONSUMABLES
            && matches!(r.name.as_str(), "defaultFood" | "defaultDrink")
            && r.descriptor == "()Lnet/minecraft/world/item/component/Consumable$Builder;"
            // The factory runs the builder's own setters. HotSpot applies no
            // game Mixin to either class, so any one leaves the call counted.
            && self.game_class_untargeted(CONSUMABLES)
            && self.game_class_untargeted(CONSUMABLE_BUILDER)
    }

    pub(crate) fn open_default_food(&mut self, r: &MethodRef, builder: Value) -> Option<Value> {
        let Value::Host(h) = &builder else {
            return None;
        };
        if !self.accepts_default_food(r)
            || h.kind() != HostKind::JarObject
            || h.class() != Some(CONSUMABLE_BUILDER)
            || self.food_inputs.effects.contains_key(h.key())
        {
            return None;
        }
        let consumable = Consumable {
            factory: if r.name == "defaultDrink" {
                "defaultDrink"
            } else {
                "defaultFood"
            },
            seconds: None,
            effect: None,
        };
        self.record(r, None, &[]);
        self.food_inputs.effects.insert(
            h.key().to_owned(),
            (h.origin(), Stage::Consumer(consumable)),
        );
        Some(builder)
    }

    /// Direct bridge calls bypass the interpreter's counted reachability walk.
    /// A counted operation could have changed a builder through another alias.
    #[doc(hidden)]
    pub fn invalidate_food_operand(&mut self, value: &Value) {
        if let Value::Host(h) = value
            && h.kind() == HostKind::JarObject
        {
            self.food_inputs.forget(h.key());
        }
    }

    /// Authorization to materialize this exact host allocation, never an
    /// arbitrary JarObject with a matching class or reconstructed key.
    #[doc(hidden)]
    pub fn owns_consumable_builder(&self, h: &HostRef) -> bool {
        matches!(
            self.food_inputs.stage(h, CONSUMABLE_BUILDER),
            Some(Stage::Consumer(_))
        )
    }

    fn capture_effect(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        h: &HostRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if r.name != "<init>"
            || self.food_inputs.len() >= property_builder_row_cap()
            || self.food_inputs.effects.contains_key(h.key())
        {
            return None;
        }
        let stage = match (r.owner.as_str(), r.descriptor.as_str(), args) {
            (
                MOB,
                descriptor,
                [
                    holder,
                    Value::Int(duration),
                    Value::Int(amplifier),
                    flags @ ..,
                ],
            ) if *duration > 0 && (0..=255).contains(amplifier) => {
                let flags = match (descriptor, flags) {
                    ("(Lnet/minecraft/core/Holder;II)V", []) => None,
                    (
                        "(Lnet/minecraft/core/Holder;IIZZ)V",
                        [Value::Int(ambient @ (0 | 1)), Value::Int(visible @ (0 | 1))],
                    ) => Some((*ambient == 1, *visible == 1)),
                    _ => return None,
                };
                let id = host_registry_holder::registered_id(holder)?;
                let &(name, id, _) = vanilla_holders_table::MOB_EFFECT_FIELDS
                    .iter()
                    .find(|(_, candidate, _)| *candidate == id)?;
                let field = MethodRef {
                    owner: "net/minecraft/world/effect/MobEffects".into(),
                    name: name.into(),
                    descriptor: "Lnet/minecraft/core/Holder;".into(),
                };
                if vanilla_holders::static_field(&field).as_ref() != Some(holder) {
                    return None;
                }
                Stage::Instance(Mob {
                    id,
                    duration: *duration,
                    amplifier: *amplifier,
                    flags,
                    uncertain: self.numbers_doubted(r),
                })
            }
            (APPLY, descriptor, [Value::Host(instance), probability @ ..])
                if instance.kind() == HostKind::JarObject && instance.class() == Some(MOB) =>
            {
                let probability = match (descriptor, probability) {
                    ("(Lnet/minecraft/world/effect/MobEffectInstance;F)V", [Value::Float(p)])
                        if (0.0..=1.0).contains(p)
                            && !p.is_sign_negative()
                            && *p == f64::from(*p as f32) =>
                    {
                        *p as f32
                    }
                    // 26.3 offsets 0-3: this(effect, 1.0F).
                    ("(Lnet/minecraft/world/effect/MobEffectInstance;)V", [])
                        if self.game_class_untargeted(APPLY) =>
                    {
                        1.0
                    }
                    _ => return None,
                };
                if let Some(Stage::Instance(mut mob)) = self.food_inputs.stage(instance, MOB) {
                    mob.uncertain |= self.numbers_doubted(r);
                    Stage::Application(Effect {
                        mob,
                        probability: probability.to_bits(),
                    })
                } else {
                    Stage::Opaque
                }
            }
            _ => return None,
        };
        // Keep the regular constructor dispatch and all counts. No modeled
        // status effect or probability can be observed through this trace.
        let answer = self.invoke_instance(r, receiver, args);
        if matches!(answer, Ok(Value::Void)) {
            self.food_inputs
                .effects
                .insert(h.key().to_owned(), (h.origin(), stage));
        }
        Some(answer)
    }

    fn consume_step(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        h: &HostRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let Stage::Consumer(mut consumable) = self.food_inputs.stage(h, CONSUMABLE_BUILDER)? else {
            return None;
        };
        // A selection that changed since the factory answered proves nothing.
        if !self.game_class_untargeted(CONSUMABLE_BUILDER) {
            self.food_inputs.forget(h.key());
            return None;
        }
        let mut undelivered = false;
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            // 26.3 offsets 0-6: a store into the field, then `return this`.
            ("consumeSeconds", CONSUME_SECONDS, [Value::Float(seconds)])
                if seconds.is_finite()
                    && !seconds.is_sign_negative()
                    && *seconds == f64::from(*seconds as f32) =>
            {
                consumable.seconds = Some(((*seconds as f32).to_bits(), self.numbers_doubted(r)));
            }
            // 26.3 offsets 0-12: ArrayList.add of the operand, then `return
            // this`. The receiver is the answer whatever the effect is.
            ("onConsume", ON_CONSUME, [Value::Host(effect)])
                if consumable.effect.is_none() && effect.kind() == HostKind::JarObject =>
            {
                let applied = match self.food_inputs.stage(effect, APPLY) {
                    Some(Stage::Application(effect)) => Applied::Status(effect),
                    Some(Stage::Opaque) => Applied::Opaque,
                    // The mod's own ConsumeEffect. A game class here is one
                    // whose constructor this trace never saw.
                    _ if effect
                        .class()
                        .is_some_and(|class| !class.starts_with("net/minecraft/")) =>
                    {
                        Applied::Opaque
                    }
                    _ => {
                        self.food_inputs.forget(h.key());
                        return None;
                    }
                };
                undelivered = matches!(applied, Applied::Opaque);
                consumable.effect = Some(applied);
            }
            ("build", CONSUMABLE_BUILD, [])
                if consumable.seconds.is_some() || consumable.effect.is_some() =>
            {
                return Some(self.capture_product(r, receiver, Product::Consumable(consumable)));
            }
            _ => {
                self.food_inputs.forget(h.key());
                return None;
            }
        }
        self.food_inputs.effects.insert(
            h.key().to_owned(),
            (h.origin(), Stage::Consumer(consumable)),
        );
        self.record(r, Some(receiver), args);
        if undelivered && let Err(error) = self.unknown_host_call(r) {
            return Some(Err(error));
        }
        Some(Ok(receiver.clone()))
    }

    /// Whether `value` is this host's counted `Consumable.Builder.build()` of a
    /// builder followed from its factory, so the game's value is not null. 26.3
    /// offsets 0-27 are `new Consumable(..)` and `areturn`, and no selected
    /// Mixin may change that body. Nothing about the record's contents is known.
    #[doc(hidden)]
    pub fn built_consumable(&self, value: &Value) -> bool {
        self.emit_unknown_value_markers
            && !self.strict_unknown_host_calls
            && self.game_class_untargeted(CONSUMABLES)
            && self.game_class_untargeted(CONSUMABLE_BUILDER)
            && matches!(
                self.food_product(value, CONSUMABLE_BUILDER, CONSUMABLE_BUILD),
                Some(Product::Consumable(_))
            )
    }

    fn food_product(&self, value: &Value, owner: &str, descriptor: &str) -> Option<Product> {
        let Value::Host(product) = value else {
            return None;
        };
        let snapshot = product.food_snapshot()?;
        let source = unknown_value_call(value)?;
        (Arc::ptr_eq(&snapshot.scope, &self.food_inputs.scope)
            && source.owner == owner
            && source.name == "build"
            && source.descriptor == descriptor
            && self.counted_unknown_method_calls(&source) > 0)
            .then_some(snapshot.product)
    }

    // 26.3 Item.Properties.attributes only forwards to component.
    // Initializer.add captures this value without inspecting it. The
    // attributes producer and inferred declaration omission both count.
    fn store_armor_attributes(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let [attributes] = args else { return None };
        let source = unknown_value_call(attributes)?;
        let marker = jar_object::object_key(receiver)?;
        if r.descriptor
            != "(Lnet/minecraft/world/item/component/ItemAttributeModifiers;)Lnet/minecraft/world/item/Item$Properties;"
            || source.owner != "net/minecraft/world/item/equipment/ArmorMaterial"
            || source.name != "createAttributes"
            || source.descriptor
                != "(Lnet/minecraft/world/item/equipment/ArmorType;)Lnet/minecraft/world/item/component/ItemAttributeModifiers;"
            || self.counted_unknown_method_calls(&source) == 0
            || !self.item_property_builders.contains_key(marker)
            || self.constructed_items.contains(marker)
            || item_setter_effect(&self.tool_material, &r.name, &r.descriptor, args)
                != SetterEffect::none()
            || item_setter_uncarried(&r.name, &r.descriptor, args) != uncarried::ATTRIBUTES
        {
            return None;
        }
        self.record(r, Some(receiver), args);
        Some(
            self.apply_builder_effect(true, marker, SetterEffect::none(), uncarried::ATTRIBUTES, r)
                .map(|()| receiver.clone()),
        )
    }

    fn store_food_inputs(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (food, consumable) = match (r.descriptor.as_str(), args) {
            (STORE, [food]) => (food, None),
            (BOTH, [food, consumable]) => {
                let Product::Consumable(consumable) =
                    self.food_product(consumable, CONSUMABLE_BUILDER, CONSUMABLE_BUILD)?
                else {
                    return None;
                };
                (food, Some(consumable))
            }
            _ => return None,
        };
        let Product::Food(inputs) = self.food_product(food, BUILDER, BUILD)? else {
            return None;
        };
        if r.name != "food"
            || item_setter_effect(&self.tool_material, &r.name, &r.descriptor, args)
                != SetterEffect::none()
            || item_setter_uncarried(&r.name, &r.descriptor, args) != uncarried::FOOD
        {
            return None;
        }
        // Diagnostic input only, excluded from item_declaration_properties.
        // The registration counts the FOOD omission unless the declaration states the
        // components (`item_food.rs`).
        let mut supplied = match (inputs.nutrition, inputs.modifier) {
            (Some(_), Some(_)) if inputs.uncertain => "nutrition=?,saturationModifier=?".to_owned(),
            (Some(n), Some(m)) => format!("nutrition={n},saturationModifier=0x{m:08x}"),
            // Setters the mod never called, not a claim about the record's values.
            (None, None) => "nutrition=unset,saturationModifier=unset".to_owned(),
            _ => return None,
        };
        if inputs.always_edible {
            supplied.push_str(",alwaysEdible=true");
        }
        if let Some(consumable) = consumable {
            supplied.push(',');
            supplied.push_str(&consumable.text());
        }
        let answer = self.write_inputs(r, receiver, args, supplied);
        if matches!(answer, Some(Ok(_)))
            && let Some(marker) = jar_object::object_key(receiver)
        {
            // `food(food)` is `food(food, Consumables.DEFAULT_FOOD)`.
            let eaten = consumable.map_or(Some(Eaten::factory(false)), |given| given.stated());
            self.store_item_food(marker, inputs.stated(), eaten);
        }
        answer
    }

    /// `component(FOOD or CONSUMABLE, ..)`. One this trace cannot follow
    /// replaces what an earlier setter supplied, so that is dropped.
    fn store_component(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let kind = args.first().and_then(game_object::handle_key)?;
        if !matches!(kind, CONSUMABLE_TYPE | FOOD_TYPE) {
            return None;
        }
        let answer = self.store_consumable(r, receiver, args);
        if answer.is_none()
            && let Some(marker) = jar_object::object_key(receiver)
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.remove(SETTING);
        }
        answer
    }

    // 26.3 Item.Properties.component only passes both operands to
    // Initializer.add, which captures them for a later run. The build or the
    // static read that produced the value was counted, and the registration counts the FOOD
    // omission unless the declaration states the components (`item_food.rs`).
    fn store_consumable(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let [kind, value] = args else { return None };
        if r.descriptor != COMPONENT || game_object::handle_key(kind) != Some(CONSUMABLE_TYPE) {
            return None;
        }
        let (supplied, eaten) = match self.food_product(value, CONSUMABLE_BUILDER, CONSUMABLE_BUILD)
        {
            Some(Product::Consumable(consumable)) => (consumable.text(), consumable.stated()),
            _ => {
                let name = self.counted_default_consumable(value)?;
                let eaten = Eaten::factory(name == "DEFAULT_DRINK");
                (name.to_owned(), Some(eaten))
            }
        };
        let marker = jar_object::object_key(receiver)?;
        if self.constructed_items.contains(marker)
            || item_setter_effect(&self.tool_material, &r.name, &r.descriptor, args)
                != SetterEffect::none()
            || item_setter_uncarried(&r.name, &r.descriptor, args) != uncarried::FOOD
        {
            return None;
        }
        let food = self
            .item_property_builders
            .get(marker)?
            .get(SETTING)
            .and_then(|text| food_part(text));
        let supplied = match food {
            Some(food) => format!("{food},{supplied}"),
            None => supplied,
        };
        let answer = self.write_inputs(r, receiver, args, supplied);
        if matches!(answer, Some(Ok(_))) {
            self.store_item_consumable(marker, eaten);
        }
        answer
    }

    /// The counted placeholder of `Consumables.DEFAULT_FOOD` or `DEFAULT_DRINK`,
    /// by the field's name. Its contents stay unread.
    fn counted_default_consumable(&self, value: &Value) -> Option<&'static str> {
        let source = unknown_value_call(value)?;
        if source.owner != CONSUMABLES
            || source.descriptor != "Lnet/minecraft/world/item/component/Consumable;"
            || self.counted_unknown_method_calls(&source) == 0
        {
            return None;
        }
        ["DEFAULT_FOOD", "DEFAULT_DRINK"]
            .into_iter()
            .find(|name| source.name == *name)
    }

    /// Record `supplied` on the item builder, with the omission it stands for.
    fn write_inputs(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
        supplied: String,
    ) -> Option<Result<Value, NativeError>> {
        let marker = jar_object::object_key(receiver)?;
        let row = self.item_property_builders.get(marker)?;
        if !row.contains_key(SETTING)
            && row.iter().count() >= builder_settings::MAX_BUILDER_PROPERTIES
        {
            return None;
        }
        let effect = SetterEffect::Writes {
            writes: vec![(SETTING.into(), supplied)],
            unknown: 0,
        };
        self.record(r, Some(receiver), args);
        Some(
            self.apply_builder_effect(true, marker, effect, uncarried::FOOD, r)
                .map(|()| receiver.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn call(host: &mut StdHost, builder: &Value, name: &str, args: &[Value]) -> Value {
        let descriptor = match name {
            "<init>" => "()V".to_owned(),
            "build" => BUILD.to_owned(),
            "nutrition" => format!("(I)L{BUILDER};"),
            "saturationModifier" => format!("(F)L{BUILDER};"),
            "alwaysEdible" => ALWAYS_EDIBLE.to_owned(),
            _ => unreachable!(),
        };
        host.capture_food_call(&member(BUILDER, name, &descriptor), builder, args)
            .expect("supported input")
            .unwrap()
    }

    fn chain() -> (StdHost, Value, Value) {
        let mut host = StdHost::new();
        host.emit_unknown_value_markers = true;
        let item = jar_object::handle(format!("{ITEM_PROPERTIES_CLASS}#01"));
        host.invoke_instance(&member(ITEM_PROPERTIES_CLASS, "<init>", "()V"), &item, &[])
            .unwrap();
        let builder = jar_object::handle(format!("{BUILDER}#02"));
        call(&mut host, &builder, "<init>", &[]);
        let alias = call(&mut host, &builder, "nutrition", &[Value::Int(3)]);
        let alias = call(
            &mut host,
            &alias,
            "saturationModifier",
            &[Value::Float(0.3_f32.into())],
        );
        assert_eq!(alias, builder);
        (host, builder, item)
    }

    #[test]
    fn armor_attribute_store_keeps_counted_producer_opaque() {
        let (mut host, _, item) = chain();
        let source = member(
            "net/minecraft/world/item/equipment/ArmorMaterial",
            "createAttributes",
            "(Lnet/minecraft/world/item/equipment/ArmorType;)Lnet/minecraft/world/item/component/ItemAttributeModifiers;",
        );
        let store = member(
            ITEM_PROPERTIES_CLASS,
            "attributes",
            "(Lnet/minecraft/world/item/component/ItemAttributeModifiers;)Lnet/minecraft/world/item/Item$Properties;",
        );
        assert!(
            host.capture_food_call(&store, &item, &[unknown_value(&source)])
                .is_none()
        );
        let attributes = host.unknown_host_call(&source).unwrap();
        let before = host.unknown_host_call_count();
        assert_eq!(
            host.capture_food_call(&store, &item, std::slice::from_ref(&attributes))
                .unwrap()
                .unwrap(),
            item
        );
        assert_eq!(
            host.item_property_builders[jar_object::object_key(&item).unwrap()].uncarried(),
            uncarried::ATTRIBUTES
        );
        assert_eq!(host.unknown_host_call_count(), before);
        assert!(refuse_unknown_value(&attributes).is_err());
        let wrong = member(&source.owner, "other", &source.descriptor);
        let wrong = host.unknown_host_call(&wrong).unwrap();
        assert!(host.capture_food_call(&store, &item, &[wrong]).is_none());
    }

    #[test]
    fn food_builds_stay_opaque_and_store_independent_inputs() {
        let (mut host, builder, item) = chain();
        let first = call(&mut host, &builder, "build", &[]);
        call(&mut host, &builder, "nutrition", &[Value::Int(8)]);
        let second = call(&mut host, &builder, "build", &[]);
        let source = member(BUILDER, "build", BUILD);
        let store = member(ITEM_PROPERTIES_CLASS, "food", STORE);
        assert_eq!(
            host.counted_unknown_method_calls(&member(BUILDER, "<init>", "()V")),
            1
        );
        assert_eq!(host.counted_unknown_method_calls(&source), 2);
        let marker = jar_object::object_key(&item).unwrap();
        for (n, food) in [(8, second), (3, first)] {
            assert_eq!(unknown_value_call(&food), Some(source.clone()));
            let result = host
                .capture_food_call(&store, &item, std::slice::from_ref(&food))
                .and_then(Result::ok);
            assert_eq!(result.as_ref(), Some(&item));
            let row = &host.item_property_builders[marker];
            assert_eq!(
                row.get(SETTING),
                Some(&format!("nutrition={n},saturationModifier=0x3e99999a"))
            );
            assert_eq!(row.uncarried(), uncarried::FOOD);
            assert!(item_declaration_properties(row).is_empty());
            assert!(matches!(
                host.invoke_instance(&member("net/minecraft/world/food/FoodProperties", "nutrition", "()I"), &food, &[]),
                Err(NativeError::UnknownValueUsed { call }) if call == source
            ));
        }
        assert_eq!(host.counted_unknown_method_calls(&store), 0);
        let before = host.unknown_host_call_count();
        host.count_uncarried_item_components(
            &item,
            Some(&RegistryDeclaration::Item {
                template: INFERRED_ITEM_TEMPLATE.to_owned(),
                properties: BTreeMap::new(),
            }),
        );
        assert_eq!(host.unknown_host_call_count(), before + 1);
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(key, n)| key.contains("cannot carry minecraft:food") && *n == 1)
        );
    }

    #[test]
    fn always_edible_build_without_numbers_stays_counted_and_opaque() {
        let (mut host, _, item) = chain();
        // An earlier counted number must not taint a call that takes none.
        host.counted_numeric_answered = true;
        let builder = jar_object::handle(format!("{BUILDER}#05"));
        call(&mut host, &builder, "<init>", &[]);
        let before = host.unknown_host_call_count();
        let alias = call(&mut host, &builder, "alwaysEdible", &[]);
        assert_eq!(alias, builder);
        assert_eq!(host.unknown_host_call_count(), before);
        let food = call(&mut host, &alias, "build", &[]);
        let source = member(BUILDER, "build", BUILD);
        assert_eq!(unknown_value_call(&food), Some(source.clone()));
        assert_eq!(host.counted_unknown_method_calls(&source), 1);
        assert_eq!(host.unknown_host_call_count(), before + 1);
        let store = member(ITEM_PROPERTIES_CLASS, "food", STORE);
        let result = host.capture_food_call(&store, &item, std::slice::from_ref(&food));
        assert_eq!(result.unwrap().unwrap(), item);
        let row = &host.item_property_builders[jar_object::object_key(&item).unwrap()];
        assert_eq!(
            row.get(SETTING).unwrap(),
            "nutrition=unset,saturationModifier=unset,alwaysEdible=true"
        );
        assert_eq!(row.uncarried(), uncarried::FOOD);
        assert!(item_declaration_properties(row).is_empty());
        for (name, descriptor) in [
            ("nutrition", "()I"),
            ("saturation", "()F"),
            ("canAlwaysEat", "()Z"),
        ] {
            let getter = member("net/minecraft/world/food/FoodProperties", name, descriptor);
            assert!(matches!(
                host.invoke_instance(&getter, &food, &[]),
                Err(NativeError::UnknownValueUsed { call }) if call == source
            ));
        }
    }

    #[test]
    fn always_edible_is_kept_per_build_beside_the_numbers() {
        let (mut host, builder, item) = chain();
        let plain = call(&mut host, &builder, "build", &[]);
        call(&mut host, &builder, "alwaysEdible", &[]);
        let edible = call(&mut host, &builder, "build", &[]);
        let store = member(ITEM_PROPERTIES_CLASS, "food", STORE);
        let marker = jar_object::object_key(&item).unwrap();
        for (food, suffix) in [(edible, ",alwaysEdible=true"), (plain, "")] {
            host.capture_food_call(&store, &item, &[food])
                .unwrap()
                .unwrap();
            let expected = format!("nutrition=3,saturationModifier=0x3e99999a{suffix}");
            assert_eq!(
                host.item_property_builders[marker].get(SETTING),
                Some(&expected)
            );
        }
    }

    #[test]
    fn always_edible_needs_its_exact_call_and_a_complete_builder() {
        let build = member(BUILDER, "build", BUILD);
        let edible = member(BUILDER, "alwaysEdible", ALWAYS_EDIBLE);
        let fresh = |setters: &[(&str, Value)]| {
            let (mut host, _, _) = chain();
            let builder = jar_object::handle(format!("{BUILDER}#05"));
            call(&mut host, &builder, "<init>", &[]);
            for (name, value) in setters {
                call(&mut host, &builder, name, std::slice::from_ref(value));
            }
            (host, builder)
        };
        // No setter at all, then one number without the other.
        let (mut host, builder) = fresh(&[]);
        assert!(host.capture_food_call(&build, &builder, &[]).is_none());
        for setter in [
            ("nutrition", Value::Int(3)),
            ("saturationModifier", Value::Float(0.5)),
        ] {
            let (mut host, builder) = fresh(&[setter]);
            call(&mut host, &builder, "alwaysEdible", &[]);
            assert!(host.capture_food_call(&build, &builder, &[]).is_none());
            assert!(host.capture_food_call(&edible, &builder, &[]).is_none());
        }
        // A different descriptor or operand drops the inputs.
        let other = member(BUILDER, "alwaysEdible", "()V");
        for (r, args) in [(&other, vec![]), (&edible, vec![Value::Int(1)])] {
            let (mut host, builder) = fresh(&[]);
            assert!(host.capture_food_call(r, &builder, &args).is_none());
            assert!(host.capture_food_call(&edible, &builder, &[]).is_none());
        }
        // An unseen constructor, a rebuilt handle and strict mode are refused.
        let (mut host, builder) = fresh(&[]);
        let unseen = jar_object::handle(format!("{BUILDER}#06"));
        assert!(host.capture_food_call(&edible, &unseen, &[]).is_none());
        let rebuilt = jar_object::handle(format!("{BUILDER}#05"));
        assert!(host.capture_food_call(&edible, &rebuilt, &[]).is_none());
        host.set_strict_unknown_host_calls(true);
        assert!(host.capture_food_call(&edible, &builder, &[]).is_none());
    }

    #[test]
    fn food_stores_need_an_authenticated_in_scope_build_and_exact_descriptor() {
        let (mut host, builder, item) = chain();
        let food = call(&mut host, &builder, "build", &[]);
        let store = member(ITEM_PROPERTIES_CLASS, "food", STORE);
        let (mut foreign, other, _) = chain();
        let elsewhere = call(&mut foreign, &other, "build", &[]);
        let forged = unknown_value(&member(BUILDER, "build", BUILD));
        for bad in [forged, elsewhere, Value::Ref(None)] {
            assert!(host.capture_food_call(&store, &item, &[bad]).is_none());
        }
        let other_store = member(
            ITEM_PROPERTIES_CLASS,
            "food",
            "(Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;",
        );
        assert!(
            host.capture_food_call(&other_store, &item, std::slice::from_ref(&food))
                .is_none()
        );
        assert!(
            host.capture_food_call(
                &store,
                &Value::Ref(Some(format!("{ITEM_PROPERTIES_CLASS}#01"))),
                std::slice::from_ref(&food)
            )
            .is_none()
        );
        host.set_strict_unknown_host_calls(true);
        assert!(host.capture_food_call(&store, &item, &[food]).is_none());
        assert_eq!(
            host.item_property_builders[jar_object::object_key(&item).unwrap()].uncarried(),
            0
        );
    }

    #[test]
    fn food_inputs_reject_invalid_and_stale_aliases_and_keep_primitive_taint() {
        let (mut host, builder, item) = chain();
        host.counted_numeric_answered = true;
        call(&mut host, &builder, "nutrition", &[Value::Int(5)]);
        let product = call(&mut host, &builder, "build", &[]);
        host.capture_food_call(
            &member(ITEM_PROPERTIES_CLASS, "food", STORE),
            &item,
            &[product],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            host.item_properties(jar_object::object_key(&item).unwrap())
                .unwrap()[SETTING],
            "nutrition=?,saturationModifier=?"
        );
        let build = member(BUILDER, "build", BUILD);
        let rebuilt = jar_object::handle(format!("{BUILDER}#02"));
        assert!(host.capture_food_call(&build, &rebuilt, &[]).is_none());
        let setter = member(BUILDER, "saturationModifier", &format!("(F)L{BUILDER};"));
        assert!(
            host.capture_food_call(&setter, &builder, &[Value::Float(f64::NAN)])
                .is_none()
        );
        assert!(host.capture_food_call(&build, &builder, &[]).is_none());
        let (mut host, builder, _) = chain();
        host.invalidate_food_operand(&builder);
        assert!(host.capture_food_call(&build, &builder, &[]).is_none());
        let (mut host, builder, _) = chain();
        host.counted_call_reached(&builder);
        assert!(host.capture_food_call(&build, &builder, &[]).is_none());
    }

    fn consumer(host: &mut StdHost) -> Value {
        let create = member(
            "net/minecraft/world/item/component/Consumables",
            "defaultFood",
            "()Lnet/minecraft/world/item/component/Consumable$Builder;",
        );
        host.open_default_food(
            &create,
            jar_object::handle(format!("{CONSUMABLE_BUILDER}#9")),
        )
        .unwrap()
    }

    #[test]
    fn food_status_effect_inputs_preserve_constructors_and_refuse_getters() {
        let (mut host, builder, item) = chain();
        let food = call(&mut host, &builder, "build", &[]);
        let consumer = consumer(&mut host);
        let status = jar_object::handle(format!("{MOB}#03"));
        let apply = jar_object::handle(format!("{APPLY}#04"));
        let effect_field = member(
            "net/minecraft/world/effect/MobEffects",
            "POISON",
            "Lnet/minecraft/core/Holder;",
        );
        let effect = vanilla_holders::static_field(&effect_field).unwrap();
        let status_init = member(MOB, "<init>", "(Lnet/minecraft/core/Holder;II)V");
        let apply_init = member(
            APPLY,
            "<init>",
            "(Lnet/minecraft/world/effect/MobEffectInstance;F)V",
        );
        let append = member(CONSUMABLE_BUILDER, "onConsume", ON_CONSUME);
        let finish = member(CONSUMABLE_BUILDER, "build", CONSUMABLE_BUILD);
        let store = member(ITEM_PROPERTIES_CLASS, "food", BOTH);
        host.capture_food_call(
            &status_init,
            &status,
            &[effect, Value::Int(100), Value::Int(0)],
        )
        .unwrap()
        .unwrap();
        host.capture_food_call(&apply_init, &apply, &[status, Value::Float(1.0)])
            .unwrap()
            .unwrap();
        assert_eq!(
            host.capture_food_call(&append, &consumer, &[apply])
                .unwrap()
                .unwrap(),
            consumer
        );
        let built = host
            .capture_food_call(&finish, &consumer, &[])
            .unwrap()
            .unwrap();
        assert_eq!(unknown_value_call(&built), Some(finish.clone()));
        assert_eq!(host.counted_unknown_method_calls(&status_init), 1);
        assert_eq!(host.counted_unknown_method_calls(&apply_init), 1);
        assert_eq!(host.counted_unknown_method_calls(&finish), 1);
        assert!(
            host.capture_food_call(&store, &item, &[food.clone(), unknown_value(&finish)])
                .is_none()
        );
        assert_eq!(
            host.capture_food_call(&store, &item, &[food, built.clone()])
                .unwrap()
                .unwrap(),
            item
        );
        let row = &host.item_property_builders[jar_object::object_key(&item).unwrap()];
        assert_eq!(row.uncarried(), uncarried::FOOD);
        assert!(row.get(SETTING).unwrap().ends_with(
            "defaultFood.onConsume=minecraft:poison,duration=100,amplifier=0,probability=0x3f800000"
        ));
        assert!(matches!(
            host.invoke_instance(&member("net/minecraft/world/item/component/Consumable", "consumeSeconds", "()F"), &built, &[]),
            Err(NativeError::UnknownValueUsed {call}) if call == finish
        ));
    }

    #[test]
    fn food_consumer_requires_its_allocated_builder_and_verified_effect() {
        let (mut host, _, _) = chain();
        let consumer = consumer(&mut host);
        let Value::Host(h) = &consumer else { panic!() };
        assert!(host.owns_consumable_builder(h));
        assert!(!host.owns_consumable_builder(&HostRef::new(HostKind::JarObject, h.key())));
        let fake_effect = jar_object::handle(format!("{APPLY}#04"));
        let append = member(CONSUMABLE_BUILDER, "onConsume", ON_CONSUME);
        assert!(
            host.capture_food_call(&append, &consumer, &[fake_effect])
                .is_none()
        );
        assert!(!host.owns_consumable_builder(h));
        let status = jar_object::handle(format!("{MOB}#03"));
        let status_init = member(MOB, "<init>", "(Lnet/minecraft/core/Holder;II)V");
        let other_registry = vanilla_holders::static_field(&member(
            "net/minecraft/world/entity/ai/attributes/Attributes",
            "ARMOR",
            "Lnet/minecraft/core/Holder;",
        ))
        .unwrap();
        assert!(
            host.capture_food_call(
                &status_init,
                &status,
                &[other_registry, Value::Int(100), Value::Int(0)]
            )
            .is_none()
        );
    }

    fn factory(host: &mut StdHost, name: &str, key: &str) -> Value {
        let create = member(CONSUMABLES, name, &format!("()L{CONSUMABLE_BUILDER};"));
        host.open_default_food(
            &create,
            jar_object::handle(format!("{CONSUMABLE_BUILDER}#{key}")),
        )
        .unwrap()
    }

    fn consume(host: &mut StdHost, builder: &Value, name: &str, args: &[Value]) -> Option<Value> {
        let descriptor = match name {
            "consumeSeconds" => CONSUME_SECONDS,
            "onConsume" => ON_CONSUME,
            "build" => CONSUMABLE_BUILD,
            _ => unreachable!(),
        };
        host.capture_food_call(&member(CONSUMABLE_BUILDER, name, descriptor), builder, args)
            .map(Result::unwrap)
    }

    fn component(host: &mut StdHost, item: &Value, kind: &str, value: Value) -> Option<Value> {
        let kind = game_object::server_value(format!("game/data-component-type/{kind}"));
        host.capture_food_call(
            &member(ITEM_PROPERTIES_CLASS, "component", COMPONENT),
            item,
            &[kind, value],
        )
        .map(Result::unwrap)
    }

    fn setting(host: &StdHost, item: &Value) -> Option<String> {
        host.item_property_builders[jar_object::object_key(item).unwrap()]
            .get(SETTING)
            .cloned()
    }

    fn poison() -> Value {
        vanilla_holders::static_field(&member(
            "net/minecraft/world/effect/MobEffects",
            "POISON",
            "Lnet/minecraft/core/Holder;",
        ))
        .unwrap()
    }

    fn construct(
        host: &mut StdHost,
        class: &str,
        key: &str,
        args: &str,
        values: &[Value],
    ) -> Value {
        let object = jar_object::handle(format!("{class}#{key}"));
        host.capture_food_call(
            &member(class, "<init>", &format!("({args})V")),
            &object,
            values,
        )
        .unwrap()
        .unwrap();
        object
    }

    #[test]
    fn consume_seconds_is_recorded_and_its_build_stays_counted_and_opaque() {
        let (mut host, builder, item) = chain();
        let consumer = factory(&mut host, "defaultFood", "9");
        let before = host.unknown_host_call_count();
        for seconds in [2.4_f32, 0.8] {
            let answer = consume(
                &mut host,
                &consumer,
                "consumeSeconds",
                &[Value::Float(seconds.into())],
            );
            assert_eq!(answer.as_ref(), Some(&consumer));
        }
        assert_eq!(host.unknown_host_call_count(), before);
        let built = consume(&mut host, &consumer, "build", &[]).unwrap();
        let source = member(CONSUMABLE_BUILDER, "build", CONSUMABLE_BUILD);
        assert_eq!(unknown_value_call(&built), Some(source.clone()));
        assert_eq!(host.unknown_host_call_count(), before + 1);
        let getter = member(
            "net/minecraft/world/item/component/Consumable",
            "consumeSeconds",
            "()F",
        );
        assert!(matches!(
            host.invoke_instance(&getter, &built, &[]),
            Err(NativeError::UnknownValueUsed { call }) if call == source
        ));

        // The store keeps the food beside it, and a later food replaces both.
        let text = "defaultFood.consumeSeconds=0x3f4ccccd";
        assert_eq!(
            component(&mut host, &item, "minecraft:consumable", built.clone()).as_ref(),
            Some(&item)
        );
        assert_eq!(setting(&host, &item).as_deref(), Some(text));
        let food = call(&mut host, &builder, "build", &[]);
        let store = member(ITEM_PROPERTIES_CLASS, "food", STORE);
        host.capture_food_call(&store, &item, &[food])
            .unwrap()
            .unwrap();
        let plain = "nutrition=3,saturationModifier=0x3e99999a";
        assert_eq!(setting(&host, &item).as_deref(), Some(plain));
        for _ in 0..2 {
            component(&mut host, &item, "minecraft:consumable", built.clone()).unwrap();
            assert_eq!(setting(&host, &item), Some(format!("{plain},{text}")));
        }
        let row = &host.item_property_builders[jar_object::object_key(&item).unwrap()];
        assert_eq!(row.uncarried(), uncarried::FOOD);
        assert!(item_declaration_properties(row).is_empty());
    }

    #[test]
    fn a_drink_with_an_unmodelled_effect_counts_the_effect_it_does_not_deliver() {
        let (mut host, _, item) = chain();
        let consumer = factory(&mut host, "defaultDrink", "9");
        let append = member(CONSUMABLE_BUILDER, "onConsume", ON_CONSUME);
        let effect = jar_object::handle("demo/HealConsumeEffect#04".into());
        let before = host.unknown_host_call_count();
        assert_eq!(
            consume(
                &mut host,
                &consumer,
                "onConsume",
                std::slice::from_ref(&effect)
            )
            .as_ref(),
            Some(&consumer)
        );
        assert_eq!(host.counted_unknown_method_calls(&append), 1);
        assert_eq!(host.unknown_host_call_count(), before + 1);
        let built = consume(&mut host, &consumer, "build", &[]).unwrap();
        component(&mut host, &item, "minecraft:consumable", built).unwrap();
        assert_eq!(
            setting(&host, &item).as_deref(),
            Some("defaultDrink.onConsume=?")
        );
        // One effect only. A second drops the builder, as it did before.
        assert!(consume(&mut host, &consumer, "onConsume", &[effect]).is_none());
        assert!(consume(&mut host, &consumer, "build", &[]).is_none());
    }

    #[test]
    fn status_effect_constructors_record_only_what_they_were_given() {
        let (mut host, _, item) = chain();
        let holder = "Lnet/minecraft/core/Holder;";
        let given = [Value::Int(400), Value::Int(0)];
        let flags = [Value::Int(0), Value::Int(1)];
        let known: Vec<_> = [poison()].into_iter().chain(given).collect();
        let plain = construct(&mut host, MOB, "010", &format!("{holder}II"), &known);
        let known: Vec<_> = known.into_iter().chain(flags).collect();
        let flagged = construct(&mut host, MOB, "011", &format!("{holder}IIZZ"), &known);
        let status = "duration=400,amplifier=0,probability=0x3f800000";
        for (index, (mob, suffix)) in [(plain, ""), (flagged, ",ambient=false,visible=true")]
            .into_iter()
            .enumerate()
        {
            let apply = construct(
                &mut host,
                APPLY,
                &format!("02{index}"),
                &format!("L{MOB};"),
                &[mob],
            );
            let consumer = factory(&mut host, "defaultDrink", &format!("3{index}"));
            let append = member(CONSUMABLE_BUILDER, "onConsume", ON_CONSUME);
            consume(&mut host, &consumer, "onConsume", &[apply]).unwrap();
            assert_eq!(host.counted_unknown_method_calls(&append), 0);
            let built = consume(&mut host, &consumer, "build", &[]).unwrap();
            component(&mut host, &item, "minecraft:consumable", built).unwrap();
            assert_eq!(
                setting(&host, &item),
                Some(format!(
                    "defaultDrink.onConsume=minecraft:poison,{status}{suffix}"
                ))
            );
        }
        let init = member(APPLY, "<init>", &format!("(L{MOB};)V"));
        assert_eq!(host.counted_unknown_method_calls(&init), 2);

        // An instance the trace did not capture: the effect is counted, not named.
        let unseen = jar_object::handle(format!("{MOB}#012"));
        let apply = construct(&mut host, APPLY, "022", &format!("L{MOB};"), &[unseen]);
        let consumer = factory(&mut host, "defaultFood", "32");
        let append = member(CONSUMABLE_BUILDER, "onConsume", ON_CONSUME);
        consume(&mut host, &consumer, "onConsume", &[apply]).unwrap();
        assert_eq!(host.counted_unknown_method_calls(&append), 1);
    }

    #[test]
    fn unsupported_consumable_calls_and_stores_drop_the_inputs() {
        let nan = Value::Float(f64::NAN);
        for (name, args) in [
            ("build", vec![]),
            ("consumeSeconds", vec![nan]),
            ("consumeSeconds", vec![Value::Float(-0.5)]),
            ("onConsume", vec![Value::Ref(None)]),
        ] {
            let (mut host, _, _) = chain();
            let consumer = factory(&mut host, "defaultDrink", "9");
            assert!(consume(&mut host, &consumer, name, &args).is_none());
            let seconds = [Value::Float(0.5)];
            assert!(consume(&mut host, &consumer, "consumeSeconds", &seconds).is_none());
        }
        let (mut host, _, item) = chain();
        host.counted_numeric_answered = true;
        let consumer = factory(&mut host, "defaultFood", "9");
        consume(&mut host, &consumer, "consumeSeconds", &[Value::Float(0.5)]).unwrap();
        let built = consume(&mut host, &consumer, "build", &[]).unwrap();
        let mut store = |kind: &str, value: &Value| {
            let answer = component(&mut host, &item, kind, value.clone());
            (answer.is_some(), setting(&host, &item))
        };
        let kept = Some("defaultFood.consumeSeconds=?".to_owned());
        assert_eq!(store("minecraft:consumable", &built), (true, kept.clone()));
        // Another component type leaves the record. Values without a counted
        // producer in this host, or of the wrong type, do not.
        assert_eq!(store("minecraft:tool", &built), (false, kept));
        assert_eq!(store("minecraft:food", &built), (false, None));
        let (mut foreign, _, _) = chain();
        let other = factory(&mut foreign, "defaultFood", "9");
        consume(&mut foreign, &other, "consumeSeconds", &[Value::Float(0.5)]).unwrap();
        let foreign = consume(&mut foreign, &other, "build", &[]).unwrap();
        let field = |name: &str| {
            member(
                CONSUMABLES,
                name,
                "Lnet/minecraft/world/item/component/Consumable;",
            )
        };
        for bad in [
            foreign,
            unknown_value(&field("DEFAULT_FOOD")),
            Value::Ref(None),
        ] {
            assert_eq!(store("minecraft:consumable", &bad), (false, None));
        }
        for (name, stored) in [
            ("DEFAULT_FOOD", true),
            ("DEFAULT_DRINK", true),
            ("HONEY_BOTTLE", false),
        ] {
            let value = host.unknown_host_call(&field(name)).unwrap();
            let before = host.unknown_host_call_count();
            let answer = component(&mut host, &item, "minecraft:consumable", value);
            assert_eq!(answer.is_some(), stored, "{name}");
            let text = setting(&host, &item);
            assert_eq!(text.as_deref(), stored.then_some(name));
            assert_eq!(host.unknown_host_call_count(), before);
        }
    }

    #[test]
    fn only_a_captured_consumable_build_is_known_to_be_non_null() {
        let (mut host, builder, _) = chain();
        host.install_game_mixins(crate::runtime::GameMixins::Selected(
            crate::runtime::Selection::default().into(),
        ));
        let consumer = factory(&mut host, "defaultFood", "9");
        let seconds = [Value::Float(0.5)];
        consume(&mut host, &consumer, "consumeSeconds", &seconds).unwrap();
        let built = consume(&mut host, &consumer, "build", &[]).unwrap();
        let before = host.unknown_host_call_count();
        assert!(host.built_consumable(&built));
        // The same call by name, a food, a counted static and null prove nothing.
        let source = member(CONSUMABLE_BUILDER, "build", CONSUMABLE_BUILD);
        let field = member(
            CONSUMABLES,
            "DEFAULT_FOOD",
            "Lnet/minecraft/world/item/component/Consumable;",
        );
        let food = call(&mut host, &builder, "build", &[]);
        for other in [
            unknown_value(&source),
            unknown_value(&field),
            food,
            consumer,
            Value::Ref(None),
        ] {
            assert!(!host.built_consumable(&other));
        }
        // Only the food build above counted.
        assert_eq!(host.unknown_host_call_count(), before + 1);
        let (foreign, _, _) = chain();
        assert!(!foreign.built_consumable(&built));
        host.strict_unknown_host_calls = true;
        assert!(!host.built_consumable(&built));
        host.strict_unknown_host_calls = false;
        // A Mixin on the record leaves its builder's body alone.
        for (target, known) in [
            ("net/minecraft/world/item/component/Consumable", true),
            (CONSUMABLES, false),
            (CONSUMABLE_BUILDER, false),
        ] {
            let mut selection = crate::runtime::Selection::default();
            selection.mark_incomplete(&[target.to_owned()].into());
            host.install_game_mixins(crate::runtime::GameMixins::Selected(selection.into()));
            assert_eq!(host.built_consumable(&built), known, "{target}");
        }
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!host.built_consumable(&built));
    }

    #[test]
    fn a_mixin_on_a_consumable_class_or_the_item_builder_leaves_the_calls_counted() {
        let selected = |target: Option<&str>| {
            let mut selection = crate::runtime::Selection::default();
            if let Some(target) = target {
                selection.mark_incomplete(&[target.to_owned()].into());
            }
            crate::runtime::GameMixins::Selected(selection.into())
        };
        let create = |name: &str| member(CONSUMABLES, name, &format!("()L{CONSUMABLE_BUILDER};"));
        for (mixins, open) in [
            (selected(None), true),
            (selected(Some(CONSUMABLES)), false),
            (selected(Some(CONSUMABLE_BUILDER)), false),
            (crate::runtime::GameMixins::Pending, false),
        ] {
            let mut host = StdHost::new();
            host.emit_unknown_value_markers = true;
            host.install_game_mixins(mixins);
            for name in ["defaultFood", "defaultDrink"] {
                assert_eq!(host.accepts_default_food(&create(name)), open, "{name}");
            }
        }
        let edible = member(BUILDER, "alwaysEdible", ALWAYS_EDIBLE);
        let (mut host, _, _) = chain();
        let builder = jar_object::handle(format!("{BUILDER}#98"));
        call(&mut host, &builder, "<init>", &[]);
        host.install_game_mixins(selected(Some(BUILDER)));
        assert!(host.capture_food_call(&edible, &builder, &[]).is_none());
        host.install_game_mixins(selected(None));
        assert!(host.capture_food_call(&edible, &builder, &[]).is_none());
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(
            host.capture_food_call(&member(BUILDER, "<init>", "()V"), &builder, &[])
                .is_none()
        );
        // A selection found late ends a chain already open.
        let (mut host, _, item) = chain();
        host.install_game_mixins(selected(None));
        let consumer = factory(&mut host, "defaultFood", "9");
        let seconds = [Value::Float(0.5)];
        consume(&mut host, &consumer, "consumeSeconds", &seconds).unwrap();
        let built = consume(&mut host, &consumer, "build", &[]).unwrap();
        component(&mut host, &item, "minecraft:consumable", built.clone()).unwrap();
        host.install_game_mixins(selected(Some(ITEM_PROPERTIES_CLASS)));
        assert!(component(&mut host, &item, "minecraft:consumable", built).is_none());
        host.note_late_selection();
        assert!(consume(&mut host, &consumer, "build", &[]).is_none());
        let Value::Host(h) = &consumer else { panic!() };
        assert!(!host.owns_consumable_builder(h));
    }
}
