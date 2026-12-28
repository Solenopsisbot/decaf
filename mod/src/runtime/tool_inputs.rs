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
//!
//! An item class may override `Item.getDestroySpeed` and mine at another speed than its `TOOL`
//! says. The bridge measures that speed after the entrypoints ([`StdHost::record_mining_speed`]).
//! It is kept beside the components, which stay what the constructor wrote, and only the content
//! the game is given states it ([`tool_with_mining_speed`]).

use super::*;

/// The builder setting holding the components, as one JSON object. Any later setter that may
/// write one of them removes it ([`keeps`]).
pub(crate) const SETTING: &str = "toolMaterialComponents";
const SETTER: &str =
    "(Lnet/minecraft/world/item/ToolMaterial;FF)Lnet/minecraft/world/item/Item$Properties;";
const MAX_DAMAGE_PROPERTY: &str = "component:minecraft:max_damage";

/// The declaration property holding a measured mining speed, as the bits of its `float`.
const MINING_SPEED_PROPERTY: &str = "measured_mining_speed";
/// The only recorded speed [`tool_with_mining_speed`] replaces: also `Tool`'s default speed.
pub const TOOL_BASE_SPEED: f32 = 1.0;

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

/// Every method and field between `durability(int)` and the item's components, beside those that
/// take the components on ([`StdHost::item_component_kept`]).
const DURABILITY_METHODS: &[(&str, &str, &str)] = &[
    (
        ITEM_PROPERTIES_CLASS,
        "durability",
        "(I)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "component",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;",
    ),
];
const COMPONENT_TYPES: &str = "net/minecraft/core/component/DataComponents";
const COMPONENT_TYPE_DESC: &str = "Lnet/minecraft/core/component/DataComponentType;";
const DURABILITY_FIELDS: &[(&str, &str, &str)] = &[
    (COMPONENT_TYPES, "MAX_DAMAGE", COMPONENT_TYPE_DESC),
    (COMPONENT_TYPES, "MAX_STACK_SIZE", COMPONENT_TYPE_DESC),
    (COMPONENT_TYPES, "DAMAGE", COMPONENT_TYPE_DESC),
];

impl StdHost {
    /// Add the maximum damage and the damage `row` holds without a tool material's record: what
    /// `durability(int)` writes beside the stack size the declaration has a key for. 26.3
    /// rejects a maximum damage under 1.
    pub(crate) fn declare_item_durability(
        &self,
        item: &Value,
        row: &BuilderSettings,
        properties: &mut BTreeMap<String, String>,
    ) {
        let number = |setting: &str| row.get(setting)?.parse::<i32>().ok();
        if row.unknown(facet::MAX_DAMAGE | facet::DAMAGE)
            || properties.contains_key(MAX_DAMAGE_PROPERTY)
        {
            return;
        }
        if let Some(most) = number("durability").filter(|most| *most > 0)
            && let Some(damage) = number("damage")
            && self.item_component_kept(item, DURABILITY_METHODS, DURABILITY_FIELDS)
        {
            properties.insert(MAX_DAMAGE_PROPERTY.to_owned(), most.to_string());
            properties.insert("component:minecraft:damage".to_owned(), damage.to_string());
        }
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

/// The rules that give `speed` to the blocks `tool` is the correct tool for, and the default to
/// every other one: what an override answers that turns [`TOOL_BASE_SPEED`] into `speed` exactly
/// when `Item.isCorrectToolForDrops`.
///
/// `Tool.getMiningSpeed` takes the first matching rule that has a speed, and
/// `isCorrectForDrops` the first that has `correct_for_drops`. A block of both tags is not the
/// tool's, so the first rule needs a speed of its own, or the second would give it `speed`.
/// `None` for any other `tool` than the one `effect` records at the base speed: only there is
/// a block's own speed the default one whichever rule matches.
pub fn tool_with_mining_speed(tool: &serde_json::Value, speed: f32) -> Option<serde_json::Value> {
    let rules = |incorrect: serde_json::Value, speed: f32| {
        serde_json::json!({ "rules": [
            incorrect,
            {
                "blocks": "#minecraft:mineable/pickaxe",
                "speed": f64::from(speed),
                "correct_for_drops": true,
            },
        ] })
    };
    let incorrect = tool["rules"][0]["blocks"].as_str()?;
    let recorded = serde_json::json!({ "blocks": incorrect, "correct_for_drops": false });
    if !speed.is_finite() || speed <= 0.0 || *tool != rules(recorded, TOOL_BASE_SPEED) {
        return None;
    }
    let slow = serde_json::json!({
        "blocks": incorrect,
        "speed": f64::from(TOOL_BASE_SPEED),
        "correct_for_drops": false,
    });
    Some(rules(slow, speed))
}

/// The speed [`StdHost::record_mining_speed`] kept for item `id`.
pub fn measured_mining_speed(entries: &[RegistryEntry], id: &str) -> Option<f32> {
    entries
        .iter()
        .find(|entry| entry.registry == "minecraft:item" && entry.id == id)
        .and_then(mining_speed)
}

fn mining_speed(entry: &RegistryEntry) -> Option<f32> {
    let Some(RegistryDeclaration::Item { properties, .. }) = &entry.declaration else {
        return None;
    };
    let bits = properties.get(MINING_SPEED_PROPERTY)?.parse().ok()?;
    Some(f32::from_bits(bits))
}

/// Every measured speed by item id, for a launch's report.
pub fn measured_mining_speeds(entries: &[RegistryEntry]) -> BTreeMap<String, f32> {
    entries
        .iter()
        .filter_map(|entry| Some((entry.id.clone(), mining_speed(entry)?)))
        .collect()
}

impl StdHost {
    /// Keep the `speed` item `id`'s own `getDestroySpeed` gave for a block it is the correct tool
    /// for, from [`TOOL_BASE_SPEED`]. False, with nothing kept, when the item's declaration has
    /// no `TOOL` that can state it ([`tool_with_mining_speed`]).
    pub fn record_mining_speed(&mut self, id: &str, speed: f32) -> bool {
        let Some(RegistryDeclaration::Item { properties, .. }) = self
            .registrations
            .iter_mut()
            .find(|entry| entry.registry == "minecraft:item" && entry.id == id)
            .and_then(|entry| entry.declaration.as_mut())
        else {
            return false;
        };
        let stated = properties
            .get("component:minecraft:tool")
            .and_then(|text| serde_json::from_str(text).ok())
            .and_then(|tool| tool_with_mining_speed(&tool, speed));
        if stated.is_none() {
            return false;
        }
        properties.insert(MINING_SPEED_PROPERTY.into(), speed.to_bits().to_string());
        true
    }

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

    /// `Tool.getMiningSpeed` and `Tool.isCorrectForDrops` over blocks named by their tags.
    fn ask(tool: &serde_json::Value, tags: &[&str]) -> (f32, bool) {
        let first = |field: &str| {
            tool["rules"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|rule| tags.contains(&rule["blocks"].as_str().unwrap()))
                .find_map(|rule| rule.get(field).cloned())
        };
        (
            first("speed").map_or(1.0, |speed| speed.as_f64().unwrap() as f32),
            first("correct_for_drops").is_some_and(|correct| correct.as_bool().unwrap()),
        )
    }

    /// The delivered rules answer what the override does for a block in either tag, both or
    /// neither, and leave what the tool is correct for alone.
    #[test]
    fn a_measured_speed_is_stated_for_the_correct_blocks_only() {
        let mut host = StdHost::new();
        tool(&mut host, "pickaxe", Some(netherite_diamond()));
        let recorded = declared(&host).0["minecraft:tool"].clone();
        let incorrect = "#advancednetherite:incorrect_for_netherite_diamond_tool";
        let mineable = "#minecraft:mineable/pickaxe";
        for speed in [7.25_f32, 0.1, 1.0, f32::MAX] {
            let stated = tool_with_mining_speed(&recorded, speed).unwrap();
            let blocks: [&[&str]; 4] = [&[], &[mineable], &[incorrect], &[incorrect, mineable]];
            for tags in blocks {
                let (base, correct) = ask(&recorded, tags);
                assert_eq!(base, 1.0);
                let expected = if correct { base * speed } else { base };
                assert_eq!(ask(&stated, tags), (expected, correct), "{speed} {tags:?}");
            }
            // Never applied twice.
            assert!(speed == 1.0 || tool_with_mining_speed(&stated, speed).is_none());
        }
    }

    #[test]
    fn a_speed_the_tool_cannot_state_is_not_kept() {
        let tool = |speed: f64| {
            serde_json::json!({ "rules": [
                { "blocks": "#demo:incorrect", "correct_for_drops": false },
                { "blocks": "#minecraft:mineable/pickaxe", "speed": speed, "correct_for_drops": true },
            ] })
        };
        let host = |tool: Option<serde_json::Value>| {
            let mut host = StdHost::new();
            let properties = tool
                .map(|tool| ("component:minecraft:tool".to_owned(), tool.to_string()))
                .into_iter()
                .collect();
            host.registrations.push(RegistryEntry::typed(
                "minecraft:item",
                "demo:pickaxe",
                RegistryDeclaration::Item {
                    template: "minecraft:brick".into(),
                    properties,
                },
            ));
            host
        };
        let mut other_default = tool(1.0);
        other_default["default_mining_speed"] = serde_json::json!(2.0);
        let mut other_tag = tool(1.0);
        other_tag["rules"][1]["blocks"] = serde_json::json!("#minecraft:mineable/axe");
        let mut third_rule = tool(1.0);
        let copy = third_rule["rules"][1].clone();
        third_rule["rules"].as_array_mut().unwrap().push(copy);
        for unfit in [
            None,
            Some(tool(2.0)),
            Some(other_default),
            Some(other_tag),
            Some(third_rule),
        ] {
            let mut host = host(unfit);
            assert!(!host.record_mining_speed("demo:pickaxe", 7.25));
            assert_eq!(
                measured_mining_speed(host.registrations(), "demo:pickaxe"),
                None
            );
        }
        let mut host = host(Some(tool(1.0)));
        for speed in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(!host.record_mining_speed("demo:pickaxe", speed), "{speed}");
        }
        assert!(!host.record_mining_speed("demo:other", 7.25));
        assert!(host.record_mining_speed("demo:pickaxe", 7.3));
        let entries = host.registrations();
        assert_eq!(measured_mining_speed(entries, "demo:pickaxe"), Some(7.3));
        assert_eq!(measured_mining_speed(entries, "demo:other"), None);
        assert_eq!(
            measured_mining_speeds(entries),
            BTreeMap::from([("demo:pickaxe".to_owned(), 7.3)])
        );
        // The declared component is still the constructor's.
        let Some(RegistryDeclaration::Item { properties, .. }) = &entries[0].declaration else {
            panic!("{entries:?}");
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&properties["component:minecraft:tool"])
                .unwrap(),
            tool(1.0)
        );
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

    /// A constant `durability(int)` is two components and a stack size, all of them stated. One
    /// that may be a counted call's number, one 26.3 rejects, one an `UNBREAKABLE` joined and one
    /// a Mixin may change are counted.
    #[test]
    fn a_constant_durability_is_carried() {
        use crate::runtime::item_fuel::tests as items;
        let durability = MethodRef {
            owner: ITEM_PROPERTIES_CLASS.into(),
            name: "durability".into(),
            descriptor: format!("(I){PROPS_DESC}"),
        };
        let hook = "@Inject(method = \"durability\", at = @At(\"HEAD\"), cancellable = true) \
                    private void h(CallbackInfo ci) {}";
        for (case, most, carried) in [
            ("plain", 250, true),
            ("proven", 250, true),
            ("doubted", 0, false),
            ("doubted", 250, false),
            ("rejected", 0, false),
            ("unbreakable", 250, false),
            ("late hook", 250, false),
        ] {
            let mut host = StdHost::new();
            let builder = items::builder(&mut host, "worn", 1);
            if matches!(case, "proven" | "doubted") {
                host.mark_counted_numeric_for_test();
                assert!(host.wants_item_number_proof(&durability));
            }
            if case == "proven" {
                host.prove_block_numbers(&durability);
            }
            items::set(&mut host, &builder, "durability", "I", &[Value::Int(most)]);
            host.clear_block_number_proof();
            if case == "unbreakable" {
                let params = "Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;";
                let kind = items::component_type("minecraft:unbreakable");
                let unit = Value::Host(HostRef::new(HostKind::JarObject, "demo/Unit#9"));
                items::set(&mut host, &builder, "component", params, &[kind, unit]);
            }
            let item = items::item(&mut host, &builder, ITEM_CLASS, 1);
            if case == "late hook" {
                let Some(mixins) = items::one_mixin("demo/Hook", ITEM_PROPERTIES_CLASS, hook, None)
                else {
                    return;
                };
                host.install_game_mixins(mixins);
            }
            items::register(&mut host, "worn", &item);
            let counted = host
                .unknown_host_calls()
                .iter()
                .any(|(call, _)| call == &format!("{COUNTED}max_damage"));
            assert_eq!(counted, !carried, "{case} {most}");
            let Some(RegistryDeclaration::Item { properties, .. }) =
                &host.registrations()[0].declaration
            else {
                panic!("{case}: no declaration");
            };
            assert_eq!(properties["max_stack_size"], "1");
            if carried {
                assert_eq!(properties[MAX_DAMAGE_PROPERTY], "250");
                assert_eq!(properties["component:minecraft:damage"], "0");
            }
        }
    }
}
