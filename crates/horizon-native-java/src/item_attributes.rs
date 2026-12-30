//! The exact `ItemAttributeModifiers` a mod gave `Item$Properties.attributes`, as the
//! `minecraft:attribute_modifiers` component of the item's declaration.
//!
//! On HotSpot the list is a JVM record the host only holds a handle to. The bridge reads its
//! entries (`bridge/item_values.rs`) and offers them for the one setter call it dispatches next
//! ([`StdHost::offer_item_attributes`]). MC 26.3's `attributes(list)` is
//! `component(DataComponents.ATTRIBUTE_MODIFIERS, list)`: it replaces the whole component. So a
//! list is recorded whole, in order, or not at all, and one that was not offered leaves nothing.
//!
//! The record keeps the component's JSON text outside its bounded settings. Later calls replace
//! or withdraw it:
//!
//! * another `attributes`, and each helper that ends in it (`pickaxe`, `humanoidArmor`, ..):
//!   `StdHost::apply_builder_effect`, by [`uncarried::ATTRIBUTES`];
//! * a component call of this type, a `null` value included, and any setter or counted call that
//!   may have written it: [`facet::ATTRIBUTES`];
//! * a direct write of the builder's component initializer
//!   ([`StdHost::forget_written_item_fuel`]).
//!
//! The registration keeps its [`uncarried::ATTRIBUTES`] count in every case.

use super::*;

/// The [`RegistryDeclaration::Item`] property holding the component's JSON.
const PROPERTY: &str = "component:minecraft:attribute_modifiers";
const NAME: &str = "attributes";
const DESCRIPTOR: &str = "(Lnet/minecraft/world/item/component/ItemAttributeModifiers;)Lnet/minecraft/world/item/Item$Properties;";
/// The longest list kept. A longer one is refused whole.
const MAX_MODIFIERS: usize = 256;
/// The constant `attributes` stores the list under.
const COMPONENT_TYPE: (&str, &str, &str) = (
    "net/minecraft/core/component/DataComponents",
    "ATTRIBUTE_MODIFIERS",
    "Lnet/minecraft/core/component/DataComponentType;",
);

/// One entry of an `ItemAttributeModifiers`, with the default display.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemAttributeModifier {
    /// The entry's `Holder<Attribute>`.
    pub attribute: Value,
    /// The modifier's `Identifier`.
    pub id: Value,
    /// The modifier's amount. The caller has proved it comes from no counted call.
    pub amount: f64,
    /// `AttributeModifier.Operation`'s constant.
    pub operation: String,
    /// `EquipmentSlotGroup`'s constant.
    pub slot: String,
}

impl ItemAttributeModifier {
    /// Bound the work of the JVM reader before it starts walking the list.
    pub const MAX_ENTRIES: i32 = MAX_MODIFIERS as i32;
}

/// A list offered for one call.
#[derive(Debug, Clone)]
pub(crate) struct Offer {
    setter: MethodRef,
    receiver: Value,
    list: Value,
    json: Box<str>,
}

/// One entry as the component's codec takes it. `None` for a part the host cannot name exactly.
/// Only the constants whose codec names the tool components already use are known
/// (`tool_inputs.rs`).
fn entry_json(entry: &ItemAttributeModifier) -> Option<serde_json::Value> {
    let attribute = vanilla_holders::attribute_id(&entry.attribute)?;
    let id = host_ids::identifier_key(&entry.id)?;
    let operation = match entry.operation.as_str() {
        "ADD_VALUE" => "add_value",
        _ => return None,
    };
    let slot = match entry.slot.as_str() {
        "MAINHAND" => "mainhand",
        _ => return None,
    };
    // JSON has no other number.
    entry.amount.is_finite().then(|| {
        serde_json::json!({
            "type": attribute,
            "id": id,
            "amount": entry.amount,
            "operation": operation,
            "slot": slot,
        })
    })
}

/// The component of a whole list, `[]` for an empty one.
fn component_json(modifiers: &[ItemAttributeModifier]) -> Option<Box<str>> {
    if modifiers.len() > MAX_MODIFIERS {
        return None;
    }
    let entries = modifiers
        .iter()
        .map(entry_json)
        .collect::<Option<Vec<_>>>()?;
    Some(serde_json::Value::Array(entries).to_string().into())
}

impl StdHost {
    /// Whether `r` is the setter [`Self::offer_item_attributes`] serves.
    pub fn takes_item_attributes(r: &MethodRef) -> bool {
        r.owner == ITEM_PROPERTIES_CLASS && r.name == NAME && r.descriptor == DESCRIPTOR
    }

    /// Offer every entry of `list`, in order, for the call `receiver.r(list)` dispatched next.
    /// Answers whether all of them can be recorded; if not, nothing is offered. Either way an
    /// earlier offer has ended. The call itself needs no other care: without an offer it
    /// withdraws what the builder held.
    ///
    /// The bridge must call [`Self::clear_item_attributes`] when that call has returned, whatever
    /// it answered.
    pub fn offer_item_attributes(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        list: &Value,
        modifiers: &[ItemAttributeModifier],
    ) -> bool {
        self.item_attributes = None;
        if !Self::takes_item_attributes(r)
            || matches!(list, Value::Ref(None))
            || is_unknown_value(list)
        {
            return false;
        }
        let Some(json) = component_json(modifiers) else {
            return false;
        };
        self.item_attributes = Some(Offer {
            setter: r.clone(),
            receiver: receiver.clone(),
            list: list.clone(),
            json,
        });
        true
    }

    /// Ends [`Self::offer_item_attributes`]: no later call may take an unused offer.
    pub fn clear_item_attributes(&mut self) {
        self.item_attributes = None;
    }

    /// Record the offer made for exactly this call on the tracked item builder `marker`, whose
    /// record `apply_builder_effect` has already cleared of an earlier list.
    pub(crate) fn note_item_attributes(
        &mut self,
        marker: &str,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) {
        if !Self::takes_item_attributes(r) {
            return;
        }
        if let Some(offer) = self.item_attributes.take()
            && offer.setter == *r
            && offer.receiver == *receiver
            && matches!(args, [list] if *list == offer.list)
            && let Some(row) = builder_row_mut(&mut self.item_property_builders, marker)
        {
            row.set_item_attributes(Some(offer.json));
        }
    }

    /// Recheck before delivery. A late selection invalidates declarations made
    /// while the component type still looked unchanged.
    pub fn item_attribute_type_known(&self) -> bool {
        self.game_field_untouched(COMPONENT_TYPE.0, COMPONENT_TYPE.1, COMPONENT_TYPE.2)
    }

    /// Add the list `builder`, the record of the registered `item`, holds to its declaration.
    /// The text goes in as it was recorded.
    pub(crate) fn declare_item_attributes(
        &self,
        item: &Value,
        builder: &BuilderSettings,
        properties: &mut BTreeMap<String, String>,
    ) {
        if let Some(json) = builder.item_attributes()
            && self.game_method_untouched(ITEM_PROPERTIES_CLASS, NAME, DESCRIPTOR, &|_| false)
            && self.item_attribute_type_known()
            && self.item_components_kept_for(item, builder.attributes_outside_core_lib)
        {
            properties.insert(PROPERTY.to_owned(), json.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
    const TYPE_AND_VALUE: &str =
        "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;";
    const LIST: &str = "Lnet/minecraft/world/item/component/ItemAttributeModifiers;";
    const TOOL_MATERIAL: &str = "Lnet/minecraft/world/item/ToolMaterial;FF";
    const INITIALIZER: &str =
        "Lnet/minecraft/core/component/DataComponentInitializers$Initializer;";

    fn object(class: &str, serial: usize) -> Value {
        Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("{class}#{serial}"),
        ))
    }

    fn list(serial: usize) -> Value {
        object(
            "net/minecraft/world/item/component/ItemAttributeModifiers",
            serial,
        )
    }

    fn properties(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: format!("({params}){ITEM_PROPERTIES_DESC}"),
        }
    }

    fn component_type(id: &str) -> Value {
        game_object::server_value(format!("game/data-component-type/{id}"))
    }

    fn set(host: &mut StdHost, builder: &Value, name: &str, params: &str, args: &[Value]) {
        host.invoke_instance(&properties(name, params), builder, args)
            .unwrap();
    }

    fn builder(host: &mut StdHost, serial: usize) -> Value {
        let builder = object(ITEM_PROPERTIES_CLASS, serial);
        let init = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        host.invoke_instance(&init, &builder, &[]).unwrap();
        let key = host_ids::resource_key_named("minecraft:item", "demo:skillet");
        set(host, &builder, "setId", KEY, &[key]);
        builder
    }

    fn modifier(field: &str, id: &str, amount: f64) -> ItemAttributeModifier {
        ItemAttributeModifier {
            attribute: vanilla_holders::static_field(&MethodRef {
                owner: "net/minecraft/world/entity/ai/attributes/Attributes".into(),
                name: field.into(),
                descriptor: "Lnet/minecraft/core/Holder;".into(),
            })
            .unwrap(),
            id: host_ids::identifier_of_text(id),
            amount,
            operation: "ADD_VALUE".into(),
            slot: "MAINHAND".into(),
        }
    }

    /// A list of one entry with this amount.
    fn one(amount: f64) -> Vec<ItemAttributeModifier> {
        vec![modifier("ATTACK_DAMAGE", "demo:one", amount)]
    }

    /// `builder.attributes(list)` as the bridge dispatches it. Answers whether the host took the
    /// offer.
    fn attributes(
        host: &mut StdHost,
        builder: &Value,
        serial: usize,
        modifiers: &[ItemAttributeModifier],
    ) -> bool {
        let setter = properties(NAME, LIST);
        let offered = host.offer_item_attributes(&setter, builder, &list(serial), modifiers);
        host.invoke_instance(&setter, builder, &[list(serial)])
            .unwrap();
        host.clear_item_attributes();
        offered
    }

    fn item(host: &mut StdHost, builder: &Value, serial: usize) -> Value {
        let item = object(ITEM_CLASS, serial);
        let constructor = MethodRef {
            owner: ITEM_CLASS.into(),
            name: "<init>".into(),
            descriptor: format!("({ITEM_PROPERTIES_DESC})V"),
        };
        host.invoke_instance(&constructor, &item, std::slice::from_ref(builder))
            .unwrap();
        item
    }

    fn register(host: &mut StdHost, item: &Value) {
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
            &[registry, identifier_value("demo", "skillet"), item.clone()],
        )
        .unwrap();
    }

    /// The component of the last registration, which must be a typed item.
    fn declared(host: &StdHost) -> Option<&str> {
        let Some(RegistryDeclaration::Item { properties, .. }) =
            &host.registrations().last().unwrap().declaration
        else {
            panic!("no typed declaration");
        };
        properties.get(PROPERTY).map(String::as_str)
    }

    /// How often a registration said it does not carry the component.
    fn omissions(host: &StdHost) -> usize {
        let key = uncarried::KEYS
            .iter()
            .find_map(|(kind, key)| (*kind == uncarried::ATTRIBUTES).then_some(*key));
        host.unknown_host_calls()
            .into_iter()
            .find_map(|(name, count)| (Some(name.as_str()) == key).then_some(count))
            .unwrap_or(0)
    }

    fn held(host: &StdHost, value: &Value) -> Option<String> {
        host.item_property_builders[expect_ref(value).unwrap()]
            .item_attributes()
            .map(str::to_owned)
    }

    fn text(modifiers: &[ItemAttributeModifier]) -> Option<String> {
        component_json(modifiers).map(String::from)
    }

    /// Farmer's Delight's skillet, its calls in their order. The numbers are the test's input.
    #[test]
    fn a_registered_item_declares_the_exact_list_and_stays_counted() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, 1);
        let entries = [
            modifier("ATTACK_DAMAGE", "minecraft:base_attack_damage", 7.0),
            modifier(
                "ATTACK_SPEED",
                "minecraft:base_attack_speed",
                f64::from(-3.1_f32),
            ),
            modifier(
                "ATTACK_KNOCKBACK",
                "farmersdelight:base_attack_knockback",
                1.0,
            ),
        ];
        set(&mut host, &builder, "stacksTo", "I", &[Value::Int(1)]);
        set(&mut host, &builder, "durability", "I", &[Value::Int(250)]);
        set(&mut host, &builder, "enchantable", "I", &[Value::Int(14)]);
        assert!(attributes(&mut host, &builder, 1, &entries));
        for (serial, id) in [(1, "minecraft:tool"), (2, "minecraft:weapon")] {
            let value = object("demo/Value", serial);
            let args = [component_type(id), value];
            set(&mut host, &builder, "component", TYPE_AND_VALUE, &args);
        }
        let key = host_ids::resource_key_named("minecraft:item", "demo:skillet");
        set(&mut host, &builder, "setId", KEY, &[key]);
        set(&mut host, &builder, "useBlockDescriptionPrefix", "", &[]);
        set(&mut host, &builder, "durability", "I", &[Value::Int(250)]);
        let item = item(&mut host, &builder, 1);
        register(&mut host, &item);

        let component = declared(&host).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(component).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!([
                {
                    "type": "minecraft:attack_damage",
                    "id": "minecraft:base_attack_damage",
                    "amount": 7.0,
                    "operation": "add_value",
                    "slot": "mainhand"
                },
                {
                    "type": "minecraft:attack_speed",
                    "id": "minecraft:base_attack_speed",
                    "amount": -3.0999999046325684,
                    "operation": "add_value",
                    "slot": "mainhand"
                },
                {
                    "type": "minecraft:attack_knockback",
                    "id": "farmersdelight:base_attack_knockback",
                    "amount": 1.0,
                    "operation": "add_value",
                    "slot": "mainhand"
                }
            ])
        );
        for (index, entry) in entries.iter().enumerate() {
            let amount = parsed[index]["amount"].as_f64().unwrap();
            assert_eq!(amount.to_bits(), entry.amount.to_bits());
        }
        assert_eq!(omissions(&host), 1);
    }

    /// The text follows the list: its order, its repeats, and every bit of its amounts.
    #[test]
    fn order_repeats_and_bits_are_the_lists_own() {
        let amounts = [
            -0.0,
            0.1 + 0.2,
            f64::from_bits(1),
            f64::MAX,
            f64::MIN_POSITIVE,
            -0.0,
        ];
        let forward: Vec<_> = amounts.iter().flat_map(|amount| one(*amount)).collect();
        let backward: Vec<_> = forward.iter().rev().cloned().collect();
        for modifiers in [&forward, &backward] {
            let text = text(modifiers).unwrap();
            let parsed: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
            let bits = |amount: f64| amount.to_bits();
            assert_eq!(
                parsed
                    .iter()
                    .map(|entry| bits(entry["amount"].as_f64().unwrap()))
                    .collect::<Vec<_>>(),
                modifiers
                    .iter()
                    .map(|entry| bits(entry.amount))
                    .collect::<Vec<_>>()
            );
        }
    }

    /// An empty list is the component `[]`. A list that was not offered is no component. Both
    /// registrations count the same.
    #[test]
    fn an_empty_list_is_not_an_absent_one() {
        for (offer, expected) in [(true, Some("[]")), (false, None)] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, 1);
            if offer {
                assert!(attributes(&mut host, &builder, 1, &[]));
            } else {
                set(&mut host, &builder, NAME, LIST, &[list(1)]);
            }
            let item = item(&mut host, &builder, 1);
            register(&mut host, &item);
            assert_eq!(declared(&host), expected);
            assert_eq!(omissions(&host), 1);
        }
    }

    /// Every call that may write the component withdraws the list, and a new list replaces what
    /// is left. Calls that write other components leave it.
    #[test]
    fn a_later_write_replaces_the_list() {
        let delayed = "Lnet/minecraft/core/component/DataComponentType;Lnet/minecraft/core/component/DataComponentInitializers$SingleComponentInitializer;";
        let delayed_holder =
            "Lnet/minecraft/core/component/DataComponentType;Lnet/minecraft/resources/ResourceKey;";
        let own = || component_type("minecraft:attribute_modifiers");
        let value = || object("demo/Value", 9);
        let material = object("net/minecraft/world/item/ToolMaterial", 2);
        let numbers = [material, Value::Float(1.0), Value::Float(-2.0)];
        let cases: Vec<(&str, &str, Vec<Value>, bool)> = vec![
            (NAME, LIST, vec![list(2)], false),
            (NAME, LIST, vec![Value::Ref(None)], false),
            ("component", TYPE_AND_VALUE, vec![own(), value()], false),
            (
                "component",
                TYPE_AND_VALUE,
                vec![own(), Value::Ref(None)],
                false,
            ),
            ("delayedComponent", delayed, vec![own(), value()], false),
            (
                "delayedHolderComponent",
                delayed_holder,
                vec![own(), value()],
                false,
            ),
            ("pickaxe", TOOL_MATERIAL, numbers.to_vec(), false),
            ("sword", TOOL_MATERIAL, numbers.to_vec(), false),
            // Not a method of 26.3: it may write anything.
            ("setFlammable", "", vec![], false),
            ("durability", "I", vec![Value::Int(5)], true),
            ("stacksTo", "I", vec![Value::Int(1)], true),
            ("fireResistant", "", vec![], true),
            (
                "component",
                TYPE_AND_VALUE,
                vec![component_type("minecraft:tool"), value()],
                true,
            ),
            (
                "component",
                TYPE_AND_VALUE,
                vec![component_type("minecraft:tool"), Value::Ref(None)],
                true,
            ),
        ];
        for (name, params, args, kept) in cases {
            let mut host = StdHost::new();
            let builder = builder(&mut host, 1);
            // Twice, so a withdrawal after a withdrawal is seen too.
            for (serial, amount) in [(1, 1.5), (3, 2.5)] {
                assert!(attributes(&mut host, &builder, serial, &one(amount)));
                assert_eq!(held(&host, &builder), text(&one(amount)));
                set(&mut host, &builder, name, params, &args);
                let expected = text(&one(amount)).filter(|_| kept);
                assert_eq!(held(&host, &builder), expected, "{name} {args:?}");
            }
            let row = &host.item_property_builders[expect_ref(&builder).unwrap()];
            assert_ne!(row.uncarried() & uncarried::ATTRIBUTES, 0, "{name}");
        }
    }

    /// `attributes(A)` then `component(ATTRIBUTE_MODIFIERS, null)`: nothing is declared, and the
    /// registration is still counted.
    #[test]
    fn a_removed_component_is_not_declared() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, 1);
        assert!(attributes(&mut host, &builder, 1, &one(1.0)));
        let removed = [
            component_type("minecraft:attribute_modifiers"),
            Value::Ref(None),
        ];
        set(&mut host, &builder, "component", TYPE_AND_VALUE, &removed);
        let item = item(&mut host, &builder, 1);
        register(&mut host, &item);
        assert_eq!(declared(&host), None);
        assert_eq!(omissions(&host), 1);
    }

    /// An item holds what its constructor read. Its builder's later list, a write of the
    /// builder's initializer and a counted call that reached the builder change the builder only.
    #[test]
    fn a_built_item_holds_its_own_list() {
        let field = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "componentInitializer".into(),
            descriptor: INITIALIZER.into(),
        };
        let mut host = StdHost::new();
        let shared = builder(&mut host, 1);
        let sibling = builder(&mut host, 2);
        assert!(attributes(&mut host, &shared, 1, &one(1.0)));
        assert!(attributes(&mut host, &sibling, 4, &one(4.0)));
        let first = item(&mut host, &shared, 1);
        assert!(attributes(&mut host, &shared, 2, &one(2.0)));
        let second = item(&mut host, &shared, 2);

        assert!(!host.forget_written_builder_field(&shared, &field, Some(true)));
        assert_eq!(held(&host, &shared), None);
        assert!(attributes(&mut host, &shared, 3, &one(3.0)));
        host.counted_call_reached(&shared);
        assert_eq!(held(&host, &shared), None);

        assert_eq!(held(&host, &first), text(&one(1.0)));
        assert_eq!(held(&host, &second), text(&one(2.0)));
        assert_eq!(held(&host, &sibling), text(&one(4.0)));
        register(&mut host, &first);
        assert_eq!(declared(&host), text(&one(1.0)).as_deref());

        // A write to an unknown builder may be to any.
        host.forget_unidentified_builder_field(&field);
        for value in [&first, &second, &sibling] {
            assert_eq!(held(&host, value), None);
        }
    }

    #[test]
    fn a_counted_call_that_may_reach_everything_withdraws_the_list() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, 1);
        assert!(attributes(&mut host, &builder, 1, &one(1.0)));
        let item = item(&mut host, &builder, 1);
        host.counted_call_reached_everything();
        assert_eq!(held(&host, &builder), None);
        assert_eq!(held(&host, &item), text(&one(1.0)));
    }

    /// One part the host cannot name refuses the whole list, and the call then withdraws the
    /// earlier one.
    #[test]
    fn a_list_with_one_unknown_part_is_refused_whole() {
        let good = || modifier("ATTACK_SPEED", "demo:good", 1.0);
        let bad = [
            ItemAttributeModifier {
                amount: f64::NAN,
                ..good()
            },
            ItemAttributeModifier {
                amount: f64::NEG_INFINITY,
                ..good()
            },
            ItemAttributeModifier {
                attribute: object("demo/Attribute", 1),
                ..good()
            },
            ItemAttributeModifier {
                id: Value::Ref(None),
                ..good()
            },
            // A string is no `Identifier`.
            ItemAttributeModifier {
                id: Value::Ref(Some("demo:text".into())),
                ..good()
            },
            ItemAttributeModifier {
                operation: "ADD_MULTIPLIED_BASE".into(),
                ..good()
            },
            ItemAttributeModifier {
                slot: "FEET".into(),
                ..good()
            },
        ];
        let long = vec![good(); MAX_MODIFIERS + 1];
        assert!(component_json(&long[1..]).is_some());
        let lists = bad.into_iter().map(|bad| vec![good(), bad, good()]);
        for modifiers in lists.chain([long]) {
            let mut host = StdHost::new();
            let builder = builder(&mut host, 1);
            assert!(attributes(&mut host, &builder, 1, &one(1.0)));
            assert!(!attributes(&mut host, &builder, 2, &modifiers));
            assert_eq!(held(&host, &builder), None);
        }
    }

    /// An offer serves one call, and only the one it names. A refused offer ends the last.
    #[test]
    fn an_offer_is_for_one_call() {
        let setter = properties(NAME, LIST);
        let mut host = StdHost::new();
        let first = builder(&mut host, 1);
        let other = builder(&mut host, 2);
        // Another builder's call, and another list.
        for (receiver, given) in [(&other, 1), (&first, 2)] {
            assert!(host.offer_item_attributes(&setter, &first, &list(1), &one(1.0)));
            set(&mut host, receiver, NAME, LIST, &[list(given)]);
            assert_eq!(held(&host, receiver), None);
            host.clear_item_attributes();
        }
        // Taken once.
        assert!(host.offer_item_attributes(&setter, &first, &list(1), &one(1.0)));
        set(&mut host, &first, NAME, LIST, &[list(1)]);
        assert_eq!(held(&host, &first), text(&one(1.0)));
        set(&mut host, &first, NAME, LIST, &[list(1)]);
        assert_eq!(held(&host, &first), None);
        // Cleared, or ended by a refused one.
        let mut nan = one(f64::NAN);
        nan.extend(one(1.0));
        for refuse in [false, true] {
            assert!(host.offer_item_attributes(&setter, &first, &list(1), &one(1.0)));
            if refuse {
                assert!(!host.offer_item_attributes(&setter, &first, &list(1), &nan));
            } else {
                host.clear_item_attributes();
            }
            set(&mut host, &first, NAME, LIST, &[list(1)]);
            assert_eq!(held(&host, &first), None);
        }
        // No list to offer, and another method.
        for given in [Value::Ref(None), unknown_value(&setter)] {
            assert!(!host.offer_item_attributes(&setter, &first, &given, &one(1.0)));
        }
        let component = properties("component", TYPE_AND_VALUE);
        assert!(!host.offer_item_attributes(&component, &first, &list(1), &one(1.0)));
    }

    /// A mod's own tool material and an exact list: the later call is the whole component.
    #[test]
    fn the_later_of_a_tool_and_a_list_is_declared() {
        let tag = |registry: &str, id: &str| {
            let registry = host_ids::resource_key_named("minecraft:root", registry);
            host_ids::tag_key(&registry, &Value::Ref(None), Some(id.to_owned()))
        };
        for tool_last in [false, true] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, 1);
            for tool in [!tool_last, tool_last] {
                if !tool {
                    assert!(attributes(&mut host, &builder, 1, &one(1.5)));
                    continue;
                }
                host.offer_tool_material(
                    &properties("pickaxe", TOOL_MATERIAL),
                    ToolMaterialInputs {
                        incorrect_blocks: tag("minecraft:block", "demo:incorrect"),
                        durability: 100,
                        speed: 2.0,
                        attack_damage_bonus: 3.0,
                        enchantment_value: 5,
                        repair_items: tag("minecraft:item", "demo:repairs"),
                    },
                );
                let args = [
                    object("net/minecraft/world/item/ToolMaterial", 2),
                    Value::Float(1.0),
                    Value::Float(-2.0),
                ];
                set(&mut host, &builder, "pickaxe", TOOL_MATERIAL, &args);
                host.clear_tool_material();
            }
            let item = item(&mut host, &builder, 1);
            register(&mut host, &item);
            let component = declared(&host).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(component).unwrap();
            if tool_last {
                assert_eq!(parsed.as_array().unwrap().len(), 2);
                assert_eq!(parsed[0]["amount"], 4.0);
            } else {
                assert_eq!(Some(component), text(&one(1.5)).as_deref());
            }
            assert_eq!(omissions(&host), 1);
        }
    }

    #[test]
    fn a_late_selection_withholds_an_already_declared_list_from_delivery() {
        let mut host = StdHost::new();
        let builder = builder(&mut host, 1);
        assert!(attributes(&mut host, &builder, 1, &one(1.0)));
        let item = item(&mut host, &builder, 1);
        host.install_game_mixins(GameMixins::Selected(
            Selection::default().with_empty_field_stores().into(),
        ));
        register(&mut host, &item);
        assert!(declared(&host).is_some());
        assert!(host.item_attribute_type_known());
        host.note_late_selection();
        assert!(!host.item_attribute_type_known());
    }

    #[test]
    fn a_pending_selection_withholds_the_list() {
        for (mixins, kept) in [
            (
                GameMixins::Selected(Selection::default().with_empty_field_stores().into()),
                true,
            ),
            (GameMixins::Pending, false),
        ] {
            let mut host = StdHost::new();
            let builder = builder(&mut host, 1);
            assert!(attributes(&mut host, &builder, 1, &one(1.0)));
            let item = item(&mut host, &builder, 1);
            host.install_game_mixins(mixins);
            register(&mut host, &item);
            assert_eq!(declared(&host).is_some(), kept);
            assert_eq!(omissions(&host), 1);
        }
    }
}
