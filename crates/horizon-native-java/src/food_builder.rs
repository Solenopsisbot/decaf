//! Capture the input of a deferred food component. The 26.3 surface has a
//! mutable FoodProperties.Builder with two primitive setters. The product is
//! a different type, a record with saturation rather than saturationModifier.
//! There is no arithmetic, default, getter or equality model here. A build
//! still counts and answers its ordinary #705 placeholder. Only a store into
//! Item.Properties can transfer these inputs without reading that record.

use super::*;

const BUILDER: &str = "net/minecraft/world/food/FoodProperties$Builder";
const BUILD: &str = "()Lnet/minecraft/world/food/FoodProperties;";
const STORE: &str =
    "(Lnet/minecraft/world/food/FoodProperties;)Lnet/minecraft/world/item/Item$Properties;";
const SETTING: &str = "foodBuilderInputs";
const BOTH: &str = "(Lnet/minecraft/world/food/FoodProperties;Lnet/minecraft/world/item/component/Consumable;)Lnet/minecraft/world/item/Item$Properties;";
pub(crate) const CONSUMABLE_BUILDER: &str = "net/minecraft/world/item/component/Consumable$Builder";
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
    // Primitive provenance can be lost on the way through the JVM. Such
    // inputs can still be recorded as writes, never as known numbers.
    uncertain: bool,
}

#[derive(Debug)]
pub(crate) struct Snapshot {
    scope: Arc<()>,
    product: Product,
}

#[derive(Clone, Copy, Debug)]
enum Product {
    Food(Inputs),
    Consumable(Effect),
}

#[derive(Clone, Copy, Debug)]
struct Mob {
    id: &'static str,
    duration: i32,
    amplifier: i32,
    uncertain: bool,
}

#[derive(Clone, Copy, Debug)]
struct Effect {
    mob: Mob,
    probability: u32,
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Instance(Mob),
    Application(Effect),
    Consumer(Option<Effect>),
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
            if r.name == "attributes" {
                return self.store_armor_attributes(r, receiver, args);
            }
            return self.store_food_inputs(r, receiver, args);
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
            }
            (
                "saturationModifier",
                "(F)Lnet/minecraft/world/food/FoodProperties$Builder;",
                [Value::Float(m)],
            ) if (0.0..=1.0).contains(m) && !m.is_sign_negative() && *m == f64::from(*m as f32) => {
                inputs.modifier = Some((*m as f32).to_bits());
            }
            ("build", BUILD, []) if inputs.nutrition.is_some() && inputs.modifier.is_some() => {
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
        inputs.uncertain |= self.counted_numeric_answered;
        self.record(r, Some(receiver), args);
        Some(Ok(receiver.clone()))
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
            && r.owner == "net/minecraft/world/item/component/Consumables"
            && r.name == "defaultFood"
            && r.descriptor == "()Lnet/minecraft/world/item/component/Consumable$Builder;"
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
        self.record(r, None, &[]);
        self.food_inputs
            .effects
            .insert(h.key().to_owned(), (h.origin(), Stage::Consumer(None)));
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
                "(Lnet/minecraft/core/Holder;II)V",
                [holder, Value::Int(duration), Value::Int(amplifier)],
            ) if *duration > 0 && (0..=255).contains(amplifier) => {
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
                    uncertain: self.counted_numeric_answered,
                })
            }
            (
                APPLY,
                "(Lnet/minecraft/world/effect/MobEffectInstance;F)V",
                [Value::Host(instance), Value::Float(p)],
            ) if (0.0..=1.0).contains(p) && !p.is_sign_negative() && *p == f64::from(*p as f32) => {
                let Stage::Instance(mut mob) = self.food_inputs.stage(instance, MOB)? else {
                    return None;
                };
                mob.uncertain |= self.counted_numeric_answered;
                Stage::Application(Effect {
                    mob,
                    probability: (*p as f32).to_bits(),
                })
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
        let Stage::Consumer(current) = self.food_inputs.stage(h, CONSUMABLE_BUILDER)? else {
            return None;
        };
        match (r.name.as_str(), r.descriptor.as_str(), current, args) {
            ("onConsume", ON_CONSUME, None, [Value::Host(application)]) => {
                let Some(Stage::Application(effect)) = self.food_inputs.stage(application, APPLY)
                else {
                    self.food_inputs.forget(h.key());
                    return None;
                };
                self.food_inputs.effects.insert(
                    h.key().to_owned(),
                    (h.origin(), Stage::Consumer(Some(effect))),
                );
                self.record(r, Some(receiver), args);
                Some(Ok(receiver.clone()))
            }
            ("build", CONSUMABLE_BUILD, Some(effect), []) => {
                Some(self.capture_product(r, receiver, Product::Consumable(effect)))
            }
            _ => {
                self.food_inputs.forget(h.key());
                None
            }
        }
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
        let (food, effect) = match (r.descriptor.as_str(), args) {
            (STORE, [food]) => (food, None),
            (BOTH, [food, consumable]) => {
                let Product::Consumable(effect) =
                    self.food_product(consumable, CONSUMABLE_BUILDER, CONSUMABLE_BUILD)?
                else {
                    return None;
                };
                (food, Some(effect))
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
        let marker = jar_object::object_key(receiver)?;
        let row = self.item_property_builders.get(marker)?;
        if !row.contains_key(SETTING)
            && row.iter().count() >= builder_settings::MAX_BUILDER_PROPERTIES
        {
            return None;
        }
        // Diagnostic input only, excluded from item_declaration_properties.
        // The existing FOOD omission still counts at registration.
        let mut supplied = if inputs.uncertain {
            "nutrition=?,saturationModifier=?".to_owned()
        } else {
            format!(
                "nutrition={},saturationModifier=0x{:08x}",
                inputs.nutrition?, inputs.modifier?
            )
        };
        if let Some(effect) = effect {
            use std::fmt::Write as _;
            let mob = effect.mob;
            write!(supplied, ",defaultFood.onConsume={},", mob.id).ok()?;
            if mob.uncertain {
                supplied.push_str("duration=?,amplifier=?,probability=?");
            } else {
                write!(
                    supplied,
                    "duration={},amplifier={},probability=0x{:08x}",
                    mob.duration, mob.amplifier, effect.probability
                )
                .ok()?;
            }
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
}
