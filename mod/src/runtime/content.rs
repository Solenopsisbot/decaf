//! A typed registration as the fork's content declaration: the one mapping both the game bridge
//! (`mod/src/content.rs`) and the offline bake (`tools/bake.py`, through the probe's `content`
//! object) use.
//!
//! The runtime records what a jar's `Registry.register` calls built — an item's
//! `Item.Properties` chain, a block's `BlockBehaviour.Properties` chain — as typed
//! [`RegistryDeclaration`]s with the property strings the host understood. This module turns
//! those into the narrow vocabulary a content package declares
//! (`data/<namespace>/sunrise/{block,item}/<path>.json`): the template plus the property keys the
//! fork reads. Anything else stays in the jar's row and is mapped in `docs/m3-content-design.md`,
//! never guessed into content.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::runtime::block_gameplay::Gameplay;
use crate::runtime::hotspot_api::blocks::{doors::SPAWN_RULE, exact_kinds::GATE_SOUNDS};
use crate::runtime::{RegistryDeclaration, RegistryEntry, block_item_links::BLOCK_PROPERTY};

/// `content::Rarity`, by its file spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    Epic,
}

impl Rarity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Common => "common",
            Self::Uncommon => "uncommon",
            Self::Rare => "rare",
            Self::Epic => "epic",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "common" => Some(Self::Common),
            "uncommon" => Some(Self::Uncommon),
            "rare" => Some(Self::Rare),
            "epic" => Some(Self::Epic),
            _ => None,
        }
    }
}

/// A block a jar registered, in the content vocabulary.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: String,
    /// The vanilla block it copies, `minecraft:<path>`.
    pub template: String,
    /// Whether it brings a block item of the same id. False when the jar registered the block's
    /// item, or an item of the block's id, itself ([`declarations`]).
    pub item: bool,
    /// The item the jar registered for the block (`Block.asItem()`), of any id.
    pub block_item: Option<String>,
    pub hardness: Option<f32>,
    pub explosion_resistance: Option<f32>,
    pub friction: Option<f32>,
    pub requires_tool: Option<bool>,
    pub state_properties: BTreeMap<String, StateProperty>,
    pub default_state: BTreeMap<String, String>,
    pub occludes: Option<bool>,
    /// Its map color, sounds and the other settings the game asks a state for.
    pub gameplay: Gameplay,
    /// Whether mobs spawn on it by `BlockBehaviour$Properties`' own rule: a sturdy top and a
    /// light below 14. Otherwise by the template's.
    pub default_spawn_rule: bool,
    /// A fence gate's sounds of opening and closing (`WoodType`), of a gate template alone.
    pub gate_sounds: Option<[String; 2]>,
    /// Block-local outline shape table (`sunrise-mod-package` `BlockShapes`), resolved by running
    /// the block's own `getShape` across every state.
    pub shapes: Option<BlockShapes>,
    /// Block-local collision shape table (`sunrise-mod-package` `BlockShapes`), emitted when
    /// `getCollisionShape` differs from `getShape` on any state (e.g. `Properties.noCollision()`
    /// or a separate `getCollisionShape` override).
    pub collision_shapes: Option<BlockShapes>,
}

/// Block-local outline boxes selected by an ordered tuple of state properties
/// (`sunrise-mod-package/src/content.rs` `BlockShapes`).
#[derive(Clone, Debug, PartialEq)]
pub struct BlockShapes {
    /// State property names selecting a shape, in tuple order. Empty when `default` applies to
    /// every state.
    pub properties: Vec<String>,
    /// Comma-separated property-value tuples mapped to boxes `[min_x, min_y, min_z, max_x, max_y, max_z]`.
    pub values: BTreeMap<String, Vec<[f64; 6]>>,
    /// Boxes used when no tuple matches (or for every state when `properties`/`values` are empty).
    pub default: Option<Vec<[f64; 6]>>,
}

impl BlockShapes {
    /// Serialize into Sunrise's `BlockFile.shapes` JSON object.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        if !self.properties.is_empty() {
            object.insert("properties".into(), json!(self.properties));
        }
        if !self.values.is_empty() {
            let values = self
                .values
                .iter()
                .map(|(k, boxes)| (k.clone(), json!(boxes)))
                .collect::<Map<_, _>>();
            object.insert("values".into(), Value::Object(values));
        }
        if let Some(default) = &self.default {
            object.insert("default".into(), json!(default));
        }
        Value::Object(object)
    }

    /// Parse from the JSON representation stored on a `RegistryDeclaration::Block`.
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let parse_boxes = |value: &Value| -> Option<Vec<[f64; 6]>> {
            value
                .as_array()?
                .iter()
                .map(|entry| {
                    let coords = entry.as_array()?;
                    if coords.len() != 6 {
                        return None;
                    }
                    let mut out = [0.0; 6];
                    for (slot, raw) in out.iter_mut().zip(coords) {
                        *slot = raw.as_f64()?;
                    }
                    Some(out)
                })
                .collect()
        };
        let properties = match object.get("properties") {
            Some(raw) => raw
                .as_array()?
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
            None => Vec::new(),
        };
        let values = match object.get("values") {
            Some(raw) => raw
                .as_object()?
                .iter()
                .map(|(key, entry)| Some((key.clone(), parse_boxes(entry)?)))
                .collect::<Option<BTreeMap<_, _>>>()?,
            None => BTreeMap::new(),
        };
        let default = match object.get("default") {
            Some(raw) => Some(parse_boxes(raw)?),
            None => None,
        };
        Some(Self {
            properties,
            values,
            default,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateProperty {
    pub kind: String,
    pub values: Vec<String>,
}

/// An item a jar registered, in the content vocabulary.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    /// The vanilla item it copies, `minecraft:<path>`.
    pub template: String,
    pub max_stack_size: Option<u8>,
    pub rarity: Option<Rarity>,
    pub crafting_remainder: Option<String>,
    /// The registered block the item places (`BlockItem.getBlock()`): one of the jar's typed
    /// blocks, or a vanilla one.
    pub block: Option<String>,
    /// The 26.3 data component patch over the template the jar's `Item.Properties.component`
    /// calls set (only the types the host encodes exactly): `minecraft:lore` as its codec writes
    /// it to JSON, and each type the jar built and registered with a persistent codec as the JSON
    /// Sunrise reads back as the NBT that codec writes (`jar_components.rs`). The loader's
    /// `components` key (`sunrise-mod-package` `ItemFile`).
    pub components: BTreeMap<String, Value>,
}

/// One block or item a jar registered.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentDeclaration {
    Block(Block),
    Item(Item),
}

impl ContentDeclaration {
    pub fn id(&self) -> &str {
        match self {
            Self::Block(block) => &block.id,
            Self::Item(item) => &item.id,
        }
    }

    /// The namespace half of the id.
    pub fn namespace(&self) -> &str {
        self.id()
            .split_once(':')
            .map_or("", |(namespace, _)| namespace)
    }

    /// The path half of the id: the declaration file's name.
    pub fn path(&self) -> &str {
        self.id().split_once(':').map_or("", |(_, path)| path)
    }

    /// Whether the declaration is a block.
    pub fn is_block(&self) -> bool {
        matches!(self, Self::Block(_))
    }

    /// The `data/<namespace>/sunrise/{block,item}/<path>.json` value the content loader reads
    /// (`sunrise-mod-package/src/content.rs`, `BlockFile`/`ItemFile`).
    pub fn file_json(&self) -> Value {
        match self {
            Self::Block(block) => {
                let mut properties = Map::new();
                if let Some(value) = block.hardness {
                    properties.insert("hardness".into(), json!(value));
                }
                if let Some(value) = block.explosion_resistance {
                    properties.insert("explosion_resistance".into(), json!(value));
                }
                if let Some(value) = block.friction {
                    properties.insert("friction".into(), json!(value));
                }
                if let Some(value) = block.requires_tool {
                    properties.insert("requires_tool".into(), json!(value));
                }
                if let Some(value) = block.occludes {
                    properties.insert("occludes".into(), json!(value));
                }
                block.gameplay.write_json(&mut properties);
                if block.default_spawn_rule {
                    let (key, rule) = SPAWN_RULE;
                    properties.insert(key.into(), json!(rule));
                }
                let state_properties = block
                    .state_properties
                    .iter()
                    .map(|(name, property)| {
                        let output_kind = if property.kind == "integer" {
                            "enum"
                        } else {
                            property.kind.as_str()
                        };
                        let mut value = json!({"type": output_kind});
                        if property.kind == "enum" || property.kind == "integer" {
                            value["values"] = json!(property.values);
                        }
                        (name.clone(), value)
                    })
                    .collect::<Map<_, _>>();
                let mut file = json!({
                    "template": block.template,
                    "properties": Value::Object(properties),
                    "state_properties": Value::Object(state_properties),
                    "default_state": block.default_state,
                    "item": block.item,
                });
                if let Some(item) = &block.block_item {
                    file["block_item"] = json!(item);
                }
                if let Some(sounds) = &block.gate_sounds {
                    for (key, sound) in GATE_SOUNDS.into_iter().zip(sounds) {
                        file[key] = json!(sound);
                    }
                }
                if let Some(shapes) = &block.shapes {
                    file["shapes"] = shapes.to_json();
                }
                if let Some(collision_shapes) = &block.collision_shapes {
                    file["collision_shapes"] = collision_shapes.to_json();
                }
                file
            }
            Self::Item(item) => {
                let mut value = json!({ "template": item.template });
                if let Some(size) = item.max_stack_size {
                    value["max_stack_size"] = json!(size);
                }
                if let Some(rarity) = item.rarity {
                    value["rarity"] = json!(rarity.name());
                }
                if let Some(remainder) = &item.crafting_remainder {
                    value["crafting_remainder"] = json!(remainder);
                }
                if let Some(block) = &item.block {
                    value["block"] = json!(block);
                }
                if !item.components.is_empty() {
                    value["components"] = json!(item.components);
                }
                value
            }
        }
    }
}

/// Every typed block and item registration of a jar, in registration order, each block with the
/// item the jar registered for it (`link_blocks_to_items`).
pub fn declarations(entries: &[RegistryEntry]) -> Vec<ContentDeclaration> {
    let mut declarations = typed_registrations(entries);
    link_blocks_to_items(&mut declarations);
    declarations
}

/// Give each block the item the jar registered for it, in place of the one its declaration would
/// bring.
///
/// `Item.BY_BLOCK` is a map each `BlockItem` registration writes, so the last item registered for
/// a block is its `asItem()`, whichever of the two was registered first and whatever the item's
/// id. The content loader refuses a block that brings its own item beside an item of the same id,
/// and one that names a `block_item` while it brings its own: the jar's registrations win, with
/// the properties the jar gave them. A plain item of the block's id is not the block's item, so
/// that block has none.
///
/// The loader takes the first declaration of an id, so a later item of a used id links nothing.
fn link_blocks_to_items(declarations: &mut [ContentDeclaration]) {
    let mut items = BTreeSet::new();
    let mut by_block = BTreeMap::new();
    for declaration in declarations.iter() {
        if let ContentDeclaration::Item(item) = declaration
            && items.insert(item.id.clone())
            && let Some(block) = &item.block
        {
            by_block.insert(block.clone(), item.id.clone());
        }
    }
    for declaration in declarations {
        if let ContentDeclaration::Block(block) = declaration
            && (by_block.contains_key(&block.id) || items.contains(&block.id))
        {
            block.item = false;
            block.block_item = by_block.get(&block.id).cloned();
        }
    }
}

fn typed_registrations(entries: &[RegistryEntry]) -> Vec<ContentDeclaration> {
    entries
        .iter()
        .filter_map(|entry| match &entry.declaration {
            Some(RegistryDeclaration::Block {
                template,
                properties,
                item,
            }) => Some(ContentDeclaration::Block(Block {
                id: entry.id.clone(),
                template: template.clone(),
                item: *item,
                block_item: None,
                hardness: number(properties, "hardness"),
                explosion_resistance: number(properties, "explosion_resistance"),
                friction: number(properties, "friction"),
                requires_tool: properties.get("requires_tool").map(|value| value == "true"),
                state_properties: state_properties(properties),
                default_state: default_state(properties),
                occludes: properties
                    .get("occludes")
                    .and_then(|value| value.parse().ok()),
                gameplay: Gameplay::from_properties(properties),
                default_spawn_rule: properties
                    .get(SPAWN_RULE.0)
                    .is_some_and(|rule| rule == SPAWN_RULE.1),
                gate_sounds: GATE_SOUNDS
                    .iter()
                    .map(|key| properties.get(*key).cloned())
                    .collect::<Option<Vec<_>>>()
                    .and_then(|sounds| sounds.try_into().ok()),
                shapes: properties
                    .get("shapes")
                    .and_then(|value| serde_json::from_str::<Value>(value).ok())
                    .and_then(|value| BlockShapes::from_json(&value)),
                collision_shapes: properties
                    .get("collision_shapes")
                    .and_then(|value| serde_json::from_str::<Value>(value).ok())
                    .and_then(|value| BlockShapes::from_json(&value)),
            })),
            Some(RegistryDeclaration::Item {
                template,
                properties,
            }) => Some(ContentDeclaration::Item(Item {
                id: entry.id.clone(),
                template: template.clone(),
                max_stack_size: properties
                    .get("max_stack_size")
                    .and_then(|value| value.parse().ok())
                    .filter(|size| (1..=99).contains(size)),
                rarity: properties
                    .get("rarity")
                    .and_then(|rarity| Rarity::parse(rarity)),
                crafting_remainder: properties.get("crafting_remainder").cloned(),
                block: properties.get(BLOCK_PROPERTY).cloned(),
                components: item_components(properties),
            })),
            _ => None,
        })
        .collect()
}

/// The `component:<type>` properties as a component patch: each value is the component's JSON
/// as the host encoded it; one that does not parse is left out.
fn item_components(properties: &BTreeMap<String, String>) -> BTreeMap<String, Value> {
    properties
        .iter()
        .filter_map(|(key, value)| {
            let kind = key.strip_prefix("component:")?;
            Some((kind.to_owned(), serde_json::from_str(value).ok()?))
        })
        .collect()
}

fn number(properties: &BTreeMap<String, String>, key: &str) -> Option<f32> {
    properties.get(key).and_then(|value| value.parse().ok())
}

fn state_properties(properties: &BTreeMap<String, String>) -> BTreeMap<String, StateProperty> {
    properties
        .iter()
        .filter_map(|(key, value)| {
            let name = key.strip_prefix("state_property:")?;
            let (kind, values) = value.split_once('|')?;
            Some((
                name.to_owned(),
                StateProperty {
                    kind: kind.to_owned(),
                    values: values
                        .split(',')
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned)
                        .collect(),
                },
            ))
        })
        .collect()
}

fn default_state(properties: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    properties
        .iter()
        .filter_map(|(key, value)| {
            Some((
                key.strip_prefix("default_state:")?.to_owned(),
                value.clone(),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, declaration: RegistryDeclaration) -> RegistryEntry {
        RegistryEntry {
            registry: "minecraft:item".into(),
            id: id.into(),
            value: crate::runtime::Value::Void,
            declaration: Some(declaration),
        }
    }

    /// The content file is the vocabulary the fork reads, with only the keys the runtime
    /// recorded: a block's properties, and an item's stack size, rarity and remainder.
    #[test]
    fn declarations_become_the_content_file_json() {
        let properties = BTreeMap::from([
            ("hardness".to_owned(), "3".to_owned()),
            ("explosion_resistance".to_owned(), "3".to_owned()),
            ("requires_tool".to_owned(), "true".to_owned()),
            ("light".to_owned(), "7".to_owned()),
        ]);
        let entries = vec![
            entry(
                "m3_fixture:ruby_block",
                RegistryDeclaration::Block {
                    template: "minecraft:stone".into(),
                    properties: properties.clone(),
                    item: true,
                },
            ),
            entry(
                "m3_fixture:ruby",
                RegistryDeclaration::Item {
                    template: "minecraft:stick".into(),
                    properties: BTreeMap::from([
                        ("max_stack_size".to_owned(), "16".to_owned()),
                        ("rarity".to_owned(), "rare".to_owned()),
                        (
                            "crafting_remainder".to_owned(),
                            "minecraft:paper".to_owned(),
                        ),
                    ]),
                },
            ),
        ];
        let declarations = declarations(&entries);
        let block = declarations[0].file_json();
        assert_eq!(block["template"], "minecraft:stone");
        assert_eq!(block["item"], true);
        assert_eq!(block["properties"]["hardness"], 3.0);
        assert_eq!(block["properties"]["requires_tool"], true);
        // `light` is a content key since `block_gameplay.rs`; no other setting is invented.
        assert_eq!(block["properties"]["light"], 7);
        assert!(block["properties"].get("sounds").is_none());
        let item = declarations[1].file_json();
        assert_eq!(item["template"], "minecraft:stick");
        assert_eq!(item["max_stack_size"], 16);
        assert_eq!(item["rarity"], "rare");
        assert_eq!(item["crafting_remainder"], "minecraft:paper");
        assert_eq!(declarations[1].namespace(), "m3_fixture");
        assert_eq!(declarations[1].path(), "ruby");
    }

    fn block(id: &str) -> RegistryEntry {
        entry(
            id,
            RegistryDeclaration::Block {
                template: "minecraft:stone".into(),
                properties: BTreeMap::new(),
                item: true,
            },
        )
    }

    fn item(id: &str, block: Option<&str>) -> RegistryEntry {
        entry(
            id,
            RegistryDeclaration::Item {
                template: "minecraft:stick".into(),
                properties: block
                    .map(|block| (BLOCK_PROPERTY.to_owned(), block.to_owned()))
                    .into_iter()
                    .collect(),
            },
        )
    }

    /// The content loader refuses a block that brings its own item beside an item of its id, and
    /// a `block_item` on one that does: a block whose item the jar registered brings none.
    #[test]
    fn a_registered_item_replaces_the_one_its_block_would_bring() {
        // (registrations, each block's `item` and `block_item`)
        let named = |id: &str| json!(id);
        let cases = [
            (vec![block("a:b")], json!(true), json!(null)),
            (
                vec![block("a:b"), item("a:b", Some("a:b"))],
                json!(false),
                named("a:b"),
            ),
            (
                vec![item("a:b", Some("a:b")), block("a:b")],
                json!(false),
                named("a:b"),
            ),
            // The last item registered for the block, whatever its id.
            (
                vec![
                    block("a:b"),
                    item("a:b", Some("a:b")),
                    item("a:other", Some("a:b")),
                ],
                json!(false),
                named("a:other"),
            ),
            (
                vec![item("a:other", Some("a:b")), block("a:b")],
                json!(false),
                named("a:other"),
            ),
            // An item that is not the block's.
            (
                vec![block("a:b"), item("a:b", None)],
                json!(false),
                json!(null),
            ),
            (
                vec![block("a:b"), item("a:c", Some("a:d"))],
                json!(true),
                json!(null),
            ),
            // Only the first declaration of an id is used, so the second one's link is not.
            (
                vec![block("a:b"), item("a:c", None), item("a:c", Some("a:b"))],
                json!(true),
                json!(null),
            ),
        ];
        for (index, (entries, own, block_item)) in cases.into_iter().enumerate() {
            let file = declarations(&entries)
                .iter()
                .find(|declaration| declaration.is_block())
                .unwrap()
                .file_json();
            assert_eq!(file["item"], own, "case {index}");
            assert_eq!(file["block_item"], block_item, "case {index}");
        }
        let linked = declarations(&[item("a:b", Some("a:b"))])[0].file_json();
        assert_eq!(
            linked,
            json!({"template": "minecraft:stick", "block": "a:b"})
        );
        let plain = declarations(&[item("a:b", None)])[0].file_json();
        assert_eq!(plain, json!({"template": "minecraft:stick"}));
    }

    /// BUGS-3d34-round2 #4: a `component:<type>` property is the item file's component patch,
    /// the value as the host encoded it; one that is not JSON is left out.
    #[test]
    fn recorded_components_become_the_item_files_component_patch() {
        let entries = vec![entry(
            "m3_fixture:pouch",
            RegistryDeclaration::Item {
                template: "minecraft:stick".into(),
                properties: BTreeMap::from([
                    ("max_stack_size".to_owned(), "1".to_owned()),
                    (
                        "component:minecraft:lore".to_owned(),
                        r#"[{"translate":"item.m3_fixture.pouch.hint","color":"gray"}]"#.to_owned(),
                    ),
                    (
                        "component:minecraft:broken".to_owned(),
                        "not json".to_owned(),
                    ),
                ]),
            },
        )];
        let item = declarations(&entries)[0].file_json();
        assert_eq!(
            item["components"],
            json!({"minecraft:lore": [{"translate": "item.m3_fixture.pouch.hint", "color": "gray"}]})
        );
        assert_eq!(item["max_stack_size"], 1);
    }

    /// A recorded stack size outside the content vocabulary's range is not carried, as the
    /// bridge has always refused it.
    #[test]
    fn an_out_of_range_stack_size_is_left_out() {
        let entries = vec![entry(
            "m3_fixture:ruby",
            RegistryDeclaration::Item {
                template: "minecraft:stick".into(),
                properties: BTreeMap::from([("max_stack_size".to_owned(), "1000".to_owned())]),
            },
        )];
        assert!(declarations(&entries)[0].file_json()["max_stack_size"].is_null());
    }

    /// Block shapes serialize at the top level (`"shapes"`) — never inside `"properties"`, which
    /// Sunrise parses with `#[serde(deny_unknown_fields)]` — supporting both uniform (`default`)
    /// and per-state (`properties` + `values`) tables.
    #[test]
    fn block_shapes_round_trip_at_top_level_for_uniform_and_per_state() {
        let uniform = BlockShapes {
            properties: Vec::new(),
            values: BTreeMap::new(),
            default: Some(vec![[0.125, 0.0, 0.125, 0.875, 0.25, 0.875]]),
        };
        let per_state = BlockShapes {
            properties: vec!["facing".to_owned()],
            values: BTreeMap::from([
                (
                    "east".to_owned(),
                    vec![[0.625, 0.0, 0.125, 1.0, 0.75, 0.875]],
                ),
                (
                    "north".to_owned(),
                    vec![[0.125, 0.0, 0.0, 0.875, 0.75, 0.375]],
                ),
                (
                    "south".to_owned(),
                    vec![[0.125, 0.0, 0.625, 0.875, 0.75, 1.0]],
                ),
                (
                    "west".to_owned(),
                    vec![[0.0, 0.0, 0.125, 0.375, 0.75, 0.875]],
                ),
            ]),
            default: None,
        };
        let entries = vec![
            entry(
                "m3_fixture:pedestal",
                RegistryDeclaration::Block {
                    template: "minecraft:stone".into(),
                    properties: BTreeMap::from([
                        ("shapes".to_owned(), uniform.to_json().to_string()),
                        (
                            "collision_shapes".to_owned(),
                            BlockShapes {
                                properties: Vec::new(),
                                values: BTreeMap::new(),
                                default: Some(Vec::new()),
                            }
                            .to_json()
                            .to_string(),
                        ),
                    ]),
                    item: false,
                },
            ),
            entry(
                "m3_fixture:directional",
                RegistryDeclaration::Block {
                    template: "minecraft:stone".into(),
                    properties: BTreeMap::from([(
                        "shapes".to_owned(),
                        per_state.to_json().to_string(),
                    )]),
                    item: false,
                },
            ),
        ];
        let parsed = declarations(&entries);
        let pedestal_json = parsed[0].file_json();
        assert_eq!(
            pedestal_json["shapes"],
            json!({ "default": [[0.125, 0.0, 0.125, 0.875, 0.25, 0.875]] })
        );
        assert_eq!(pedestal_json["collision_shapes"], json!({ "default": [] }));
        assert!(pedestal_json["properties"].get("shapes").is_none());
        assert!(
            pedestal_json["properties"]
                .get("collision_shapes")
                .is_none()
        );

        let dir_json = parsed[1].file_json();
        assert_eq!(
            dir_json["shapes"],
            json!({
                "properties": ["facing"],
                "values": {
                    "east": [[0.625, 0.0, 0.125, 1.0, 0.75, 0.875]],
                    "north": [[0.125, 0.0, 0.0, 0.875, 0.75, 0.375]],
                    "south": [[0.125, 0.0, 0.625, 0.875, 0.75, 1.0]],
                    "west": [[0.0, 0.0, 0.125, 0.375, 0.75, 0.875]],
                }
            })
        );
        assert!(dir_json.get("collision_shapes").is_none());
        assert!(dir_json["properties"].get("shapes").is_none());
    }
}
