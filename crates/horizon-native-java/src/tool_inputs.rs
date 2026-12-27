//! What `Item$Properties.pickaxe(material, ..)` and the four other tool helpers write when the
//! material is a mod's own `new ToolMaterial(..)`.
//!
//! On HotSpot such a material is a JVM record whose fields hold the mod's constructor arguments
//! (`bridge/item_values.rs`). The bridge reads them and offers them for the one setter call it
//! dispatches next ([`StdHost::offer_tool_material`]). The 26.3 helpers end in
//! `ToolMaterial.applyToolProperties` / `applySwordProperties`, which run `applyCommonProperties`
//! first (`javap -c -p`):
//!
//! * `durability(this.durability)`: `MAX_DAMAGE`, `MAX_STACK_SIZE` 1 and `DAMAGE` 0;
//! * `repairable(this.repairItems)` and `enchantable(this.enchantmentValue)`;
//! * for `pickaxe(material, damage, speed)`, which is `tool(material, MINEABLE_WITH_PICKAXE,
//!   damage, speed, 0.0F)`: `TOOL` with the rules `deniesDrops(incorrectBlocksForDrops)` and
//!   `minesAndDrops(MINEABLE_WITH_PICKAXE, this.speed)`, then `(1.0F, 1, true)`; `attributes`
//!   with `damage + attackDamageBonus` and `speed` for the main hand; and `new Weapon(2, 0.0F)`.
//!
//! The components are kept as the JSON their 26.3 codecs write, a field at its codec's default
//! left out, and travel with the item's declaration. The other four helpers keep only what
//! `applyCommonProperties` writes: their own `TOOL` and attributes stay counted. So do the
//! pickaxe's, whose tags only the loader can resolve; only `minecraft:max_damage` stops being
//! counted, since the declaration then holds it.

use super::*;

/// The builder setting holding the components, as one JSON object. Any later setter that may
/// write one of them removes it ([`keeps`]).
pub(crate) const SETTING: &str = "toolMaterialComponents";
const SETTER: &str =
    "(Lnet/minecraft/world/item/ToolMaterial;FF)Lnet/minecraft/world/item/Item$Properties;";
const MAX_DAMAGE_PROPERTY: &str = "component:minecraft:max_damage";

/// The fields of a mod's own `ToolMaterial`, each number known to be the mod's.
#[derive(Debug, Clone)]
pub struct ToolMaterialInputs {
    /// `incorrectBlocksForDrops`, a block `TagKey`.
    pub incorrect_blocks: Value,
    /// `durability`.
    pub durability: i32,
    /// `speed`.
    pub speed: f32,
    /// `attackDamageBonus`.
    pub attack_damage_bonus: f32,
    /// `enchantmentValue`.
    pub enchantment_value: i32,
    /// `repairItems`, an item `TagKey`.
    pub repair_items: Value,
}

/// Whether `Item$Properties.<method>` writes none of the components [`SETTING`] can hold.
pub(crate) fn keeps(method: &str) -> bool {
    matches!(
        method,
        "setId"
            | "fireResistant"
            | "rarity"
            | "stacksTo"
            | "craftRemainder"
            | "requiredFeatures"
            | "overrideDescription"
            | "useBlockDescriptionPrefix"
            | "useItemDescriptionPrefix"
    )
}

/// `#<id>` of a named tag of `registry`, as `RegistryCodecs.holderSet` writes a named set.
fn tag(value: &Value, registry: &str) -> Option<String> {
    let (of, id) = recipe_models::tag_key_parts(value)?;
    (of == registry).then(|| format!("#{id}"))
}

/// The effect of tool helper `r` given `inputs`. `args` are the call's as a setter may record
/// them: a number that may be a counted call's placeholder is no number here. `None` leaves the
/// call to the ordinary setter table: 26.3 throws for a material with no enchantment value and
/// rejects a maximum damage under 1, and a full record has no room.
pub(crate) fn effect(
    inputs: &ToolMaterialInputs,
    r: &MethodRef,
    args: &[Value],
    row: &BuilderSettings,
) -> Option<SetterEffect> {
    if inputs.durability < 1 || inputs.enchantment_value < 1 {
        return None;
    }
    let missing = ["durability", "stacksTo", "damage", SETTING]
        .into_iter()
        .filter(|setting| !row.contains_key(setting))
        .count();
    if row.iter().count() + missing > builder_settings::MAX_BUILDER_PROPERTIES {
        return None;
    }
    let mut components = serde_json::json!({
        "minecraft:max_damage": inputs.durability,
        "minecraft:damage": 0,
        "minecraft:enchantable": { "value": inputs.enchantment_value },
    });
    if let Some(items) = tag(&inputs.repair_items, "minecraft:item") {
        components["minecraft:repairable"] = serde_json::json!({ "items": items });
    }
    if r.name == "pickaxe" {
        components["minecraft:weapon"] = serde_json::json!({ "item_damage_per_attack": 2 });
        // `Tool.Rule.CODEC`'s speed is a `POSITIVE_FLOAT`.
        if let Some(incorrect) = tag(&inputs.incorrect_blocks, "minecraft:block")
            && inputs.speed.is_finite()
            && inputs.speed > 0.0
        {
            components["minecraft:tool"] = serde_json::json!({ "rules": [
                { "blocks": incorrect, "correct_for_drops": false },
                {
                    "blocks": "#minecraft:mineable/pickaxe",
                    "speed": f64::from(inputs.speed),
                    "correct_for_drops": true,
                },
            ] });
        }
        if let [_, Value::Float(damage), Value::Float(speed)] = args {
            // `fadd`, then `f2d`.
            let damage = *damage as f32 + inputs.attack_damage_bonus;
            if damage.is_finite() && speed.is_finite() {
                let modifier = |attribute: &str, id: &str, amount: f64| {
                    serde_json::json!({
                        "type": attribute,
                        "id": id,
                        "amount": amount,
                        "operation": "add_value",
                        "slot": "mainhand",
                    })
                };
                components["minecraft:attribute_modifiers"] = serde_json::json!([
                    modifier(
                        "minecraft:attack_damage",
                        "minecraft:base_attack_damage",
                        f64::from(damage),
                    ),
                    modifier(
                        "minecraft:attack_speed",
                        "minecraft:base_attack_speed",
                        *speed,
                    ),
                ]);
            }
        }
    }
    let SetterEffect::Writes {
        mut writes,
        unknown,
    } = durability_effect(Some(inputs.durability))
    else {
        return None;
    };
    writes.push((SETTING.into(), components.to_string()));
    Some(SetterEffect::Writes { writes, unknown })
}

/// Add the components `row` holds to an item declaration's `properties`.
pub(crate) fn declare(row: &BuilderSettings, properties: &mut BTreeMap<String, String>) {
    if row.unknown(facet::MAX_DAMAGE | facet::DAMAGE) {
        return;
    }
    let Some(components) = row
        .get(SETTING)
        .and_then(|text| serde_json::from_str::<BTreeMap<String, serde_json::Value>>(text).ok())
    else {
        return;
    };
    for (id, value) in components {
        properties.insert(format!("component:{id}"), value.to_string());
    }
}

/// Whether a declaration with `properties` holds all that `row` set of the
/// [`uncarried::MAX_DAMAGE`] kind: `UNBREAKABLE` is of that kind too, and is not carried.
pub(crate) fn carries_max_damage(
    row: &BuilderSettings,
    properties: &BTreeMap<String, String>,
) -> bool {
    properties.contains_key(MAX_DAMAGE_PROPERTY) && !row.unknown(facet::UNBREAKABLE)
}

impl StdHost {
    /// Whether `r` is a tool helper that reads a `ToolMaterial` this module models.
    pub fn takes_tool_material(r: &MethodRef) -> bool {
        r.owner == ITEM_PROPERTIES_CLASS
            && r.descriptor == SETTER
            && matches!(
                r.name.as_str(),
                "pickaxe" | "axe" | "hoe" | "shovel" | "sword"
            )
    }

    /// The fields of the material given to `r`, for the call dispatched next only. The bridge
    /// must call [`Self::clear_tool_material`] when that call has returned, whatever it answered.
    pub fn offer_tool_material(&mut self, r: &MethodRef, inputs: ToolMaterialInputs) {
        self.tool_inputs = Some((r.clone(), inputs));
    }

    /// Ends [`Self::offer_tool_material`]: no later call may take an unused offer.
    pub fn clear_tool_material(&mut self) {
        self.tool_inputs = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROPS_DESC: &str = "Lnet/minecraft/world/item/Item$Properties;";
    const MARKER: &str = "net/minecraft/world/item/Item$Properties#1";
    const COUNTED: &str = "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:";

    fn tag_of(registry: &str, id: &str) -> Value {
        let registry = host_ids::resource_key_named("minecraft:root", registry);
        host_ids::tag_key(&registry, &Value::Ref(None), Some(id.to_owned()))
    }

    /// `ModToolMaterials.NETHERITE_DIAMOND` of Advanced Netherite 2.4.4 (`<clinit>` 57..73 and
    /// `material(..)`).
    fn netherite_diamond() -> ToolMaterialInputs {
        ToolMaterialInputs {
            incorrect_blocks: tag_of(
                "minecraft:block",
                "advancednetherite:incorrect_for_netherite_diamond_tool",
            ),
            durability: 3092,
            speed: 1.0,
            attack_damage_bonus: 5.0,
            enchantment_value: 15,
            repair_items: tag_of(
                "minecraft:item",
                "advancednetherite:repairs_netherite_diamond_tools",
            ),
        }
    }

    fn call(host: &mut StdHost, name: &str, params: &str, args: &[Value]) {
        let builder = Value::Host(HostRef::new(HostKind::JarObject, MARKER));
        let r = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: format!("({params}){PROPS_DESC}"),
        };
        host.invoke_instance(&r, &builder, args).unwrap();
    }

    /// A tracked builder with an id, and `name(material, 1.0F, -2.8F)` run on it with `inputs`.
    fn tool(host: &mut StdHost, name: &str, inputs: Option<ToolMaterialInputs>) {
        let builder = Value::Host(HostRef::new(HostKind::JarObject, MARKER));
        let init = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        host.invoke_instance(&init, &builder, &[]).unwrap();
        call(
            host,
            "setId",
            "Lnet/minecraft/resources/ResourceKey;",
            &[host_ids::resource_key_named(
                "minecraft:item",
                "demo:pickaxe",
            )],
        );
        let r = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: SETTER.into(),
        };
        assert!(StdHost::takes_tool_material(&r));
        if let Some(inputs) = inputs {
            host.offer_tool_material(&r, inputs);
        }
        let material = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/item/ToolMaterial#2",
        ));
        let args = [
            material,
            Value::Float(1.0),
            Value::Float(f64::from(-2.8_f32)),
        ];
        host.invoke_instance(&r, &builder, &args).unwrap();
        host.clear_tool_material();
    }

    /// The components the builder's item would be declared with, and whether its maximum damage
    /// is carried whole.
    fn declared(host: &StdHost) -> (BTreeMap<String, serde_json::Value>, bool) {
        let row = &host.item_property_builders[MARKER];
        let mut properties = item_declaration_properties(row);
        declare(row, &mut properties);
        let carried = carries_max_damage(row, &properties);
        let components = properties
            .iter()
            .filter_map(|(key, text)| {
                let id = key.strip_prefix("component:")?;
                Some((id.to_owned(), serde_json::from_str(text).unwrap()))
            })
            .collect();
        (components, carried)
    }

    #[test]
    fn a_mods_pickaxe_material_becomes_its_components() {
        let mut host = StdHost::new();
        tool(&mut host, "pickaxe", Some(netherite_diamond()));
        // The setting the mod's item constructor adds next leaves them alone.
        call(&mut host, "fireResistant", "", &[]);
        let (components, carried) = declared(&host);
        assert!(carried);
        assert_eq!(host.unknown_host_call_count(), 0);
        assert_eq!(
            serde_json::to_value(components).unwrap(),
            serde_json::json!({
                "minecraft:max_damage": 3092,
                "minecraft:damage": 0,
                "minecraft:enchantable": { "value": 15 },
                "minecraft:repairable": {
                    "items": "#advancednetherite:repairs_netherite_diamond_tools"
                },
                "minecraft:weapon": { "item_damage_per_attack": 2 },
                "minecraft:tool": { "rules": [
                    {
                        "blocks": "#advancednetherite:incorrect_for_netherite_diamond_tool",
                        "correct_for_drops": false
                    },
                    {
                        "blocks": "#minecraft:mineable/pickaxe",
                        "speed": 1.0,
                        "correct_for_drops": true
                    }
                ] },
                "minecraft:attribute_modifiers": [
                    {
                        "type": "minecraft:attack_damage",
                        "id": "minecraft:base_attack_damage",
                        "amount": 6.0,
                        "operation": "add_value",
                        "slot": "mainhand"
                    },
                    {
                        "type": "minecraft:attack_speed",
                        "id": "minecraft:base_attack_speed",
                        "amount": f64::from(-2.8_f32),
                        "operation": "add_value",
                        "slot": "mainhand"
                    }
                ]
            })
        );
    }

    /// The registration declares the components, stops counting the maximum damage it now holds
    /// and still counts every other kind the tool set.
    #[test]
    fn only_the_carried_maximum_damage_stops_being_counted() {
        for (inputs, max_damage) in [(Some(netherite_diamond()), 0), (None, 1)] {
            let mut host = StdHost::new();
            tool(&mut host, "pickaxe", inputs);
            let builder = Value::Host(HostRef::new(HostKind::JarObject, MARKER));
            let item = Value::Host(HostRef::new(HostKind::JarObject, "demo/Pickaxe#3"));
            let init = MethodRef {
                owner: ITEM_CLASS.into(),
                name: "<init>".into(),
                descriptor: format!("({PROPS_DESC})V"),
            };
            host.invoke_instance(&init, &item, &[builder]).unwrap();
            let declaration = host.inferred_declaration("minecraft:item", &item);
            let Some(RegistryDeclaration::Item { properties, .. }) = &declaration else {
                panic!("{declaration:?}");
            };
            assert_eq!(properties["max_stack_size"], "1");
            assert_eq!(
                properties.get(MAX_DAMAGE_PROPERTY).map(String::as_str),
                (max_damage == 0).then_some("3092")
            );
            host.count_uncarried_item_components(&item, declaration.as_ref());
            let counted: BTreeMap<_, _> = host.unknown_host_calls().into_iter().collect();
            for (kind, times) in [
                ("max_damage", max_damage),
                ("tool / weapon components", 1),
                ("attribute_modifiers", 1),
                ("enchantable / repairable", 1),
            ] {
                assert_eq!(
                    counted
                        .get(&format!("{COUNTED}{kind}"))
                        .copied()
                        .unwrap_or(0),
                    times,
                    "{kind}: {counted:?}"
                );
            }
        }
    }

    /// The other helpers write their own `TOOL` and attributes, which are not modelled.
    #[test]
    fn another_tool_keeps_only_the_common_properties() {
        for name in ["axe", "hoe", "shovel", "sword"] {
            let mut host = StdHost::new();
            tool(&mut host, name, Some(netherite_diamond()));
            let (components, carried) = declared(&host);
            assert!(carried, "{name}");
            assert_eq!(
                components.keys().map(String::as_str).collect::<Vec<_>>(),
                [
                    "minecraft:damage",
                    "minecraft:enchantable",
                    "minecraft:max_damage",
                    "minecraft:repairable"
                ],
                "{name}"
            );
        }
    }

    /// A setter that may write one of the components drops them all.
    #[test]
    fn a_later_component_write_drops_the_recorded_ones() {
        for (name, params, args) in [
            ("durability", "I", vec![Value::Int(5)]),
            ("enchantable", "I", vec![Value::Int(3)]),
            (
                "component",
                "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;",
                vec![
                    game_object::server_value("game/data-component-type/minecraft:tool".into()),
                    Value::Ref(None),
                ],
            ),
        ] {
            let mut host = StdHost::new();
            tool(&mut host, "pickaxe", Some(netherite_diamond()));
            call(&mut host, name, params, &args);
            let (components, carried) = declared(&host);
            assert!(components.is_empty(), "{name}: {components:?}");
            assert!(!carried, "{name}");
        }
    }

    /// After a counted number, the call's own numbers need the bridge's proof. The material's
    /// have theirs from its constructor.
    #[test]
    fn unproven_attack_numbers_are_left_out() {
        let mut host = StdHost::new();
        host.counted_numeric_answered = true;
        tool(&mut host, "pickaxe", Some(netherite_diamond()));
        let (components, carried) = declared(&host);
        assert!(carried);
        assert!(!components.contains_key("minecraft:attribute_modifiers"));
        assert!(components.contains_key("minecraft:tool"));
    }

    /// Values 26.3 refuses, tags the host cannot name and an offer for another call.
    #[test]
    fn unusable_inputs_are_not_recorded() {
        for inputs in [
            ToolMaterialInputs {
                durability: 0,
                ..netherite_diamond()
            },
            ToolMaterialInputs {
                enchantment_value: 0,
                ..netherite_diamond()
            },
        ] {
            let mut host = StdHost::new();
            tool(&mut host, "pickaxe", Some(inputs));
            assert!(declared(&host).0.is_empty());
        }
        let mut host = StdHost::new();
        let unnamed = ToolMaterialInputs {
            incorrect_blocks: Value::Ref(None),
            repair_items: tag_of("minecraft:block", "demo:not_items"),
            ..netherite_diamond()
        };
        tool(&mut host, "pickaxe", Some(unnamed));
        let (components, _) = declared(&host);
        assert!(!components.contains_key("minecraft:tool"));
        assert!(!components.contains_key("minecraft:repairable"));
        assert_eq!(components["minecraft:max_damage"], 3092);

        let mut host = StdHost::new();
        let axe = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "axe".into(),
            descriptor: SETTER.into(),
        };
        host.offer_tool_material(&axe, netherite_diamond());
        tool(&mut host, "pickaxe", None);
        assert!(declared(&host).0.is_empty());
    }
}
