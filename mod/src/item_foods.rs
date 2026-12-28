//! What can be eaten, handed to the game: Sunrise's own `Item.components`, for the
//! `minecraft:food` and `minecraft:consumable` components the runtime proved exact
//! (`runtime/item_food.rs`).
//!
//! The jar row's `content.item_foods` says how many of the items declared with them the game's
//! declaration event accepted, as `content.item_names` does.
use std::collections::BTreeMap;

use mod_api::{Compound, Tag};
use serde_json::Value;

/// The component patch entries of one item, by component id.
pub(crate) fn components(
    foods: &BTreeMap<&'static str, Value>,
) -> impl Iterator<Item = (String, Option<Tag>)> {
    foods
        .iter()
        .map(|(id, component)| ((*id).to_owned(), Some(tag(component))))
}

/// The tag of a component the runtime built. Its whole numbers are ints and its others floats.
fn tag(value: &Value) -> Tag {
    match value {
        // The runtime writes none.
        Value::Null => Tag::Compound(Compound::new()),
        Value::Bool(flag) => Tag::Byte(i8::from(*flag)),
        Value::Number(number) => match number.as_i64().and_then(|n| i32::try_from(n).ok()) {
            Some(whole) => Tag::Int(whole),
            None => Tag::Float((number.as_f64().unwrap_or(0.0) as f32).to_bits()),
        },
        Value::String(text) => Tag::String(text.as_str().into()),
        Value::Array(items) => Tag::List(items.iter().map(tag).collect()),
        Value::Object(fields) => {
            let mut compound = Compound::new();
            for (name, value) in fields {
                compound.insert(name.as_str().into(), tag(value));
            }
            Tag::Compound(compound)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::item_food::{CONSUMABLE, FOOD};
    use serde_json::json;

    #[test]
    fn a_food_keeps_its_numbers() {
        let foods = BTreeMap::from([
            (
                FOOD,
                json!({ "nutrition": 6, "saturation": 7.2_f32, "can_always_eat": true }),
            ),
            (
                CONSUMABLE,
                json!({
                    "consume_seconds": 2.0_f32,
                    "on_consume_effects": [{
                        "type": "minecraft:apply_effects",
                        "effects": [{ "id": "minecraft:hunger", "duration": 600 }],
                    }],
                }),
            ),
        ]);
        let effect = Tag::compound([
            ("id", Tag::String("minecraft:hunger".into())),
            ("duration", Tag::Int(600)),
        ]);
        let applied = Tag::compound([
            ("type", Tag::String("minecraft:apply_effects".into())),
            ("effects", Tag::List(vec![effect])),
        ]);
        assert_eq!(
            components(&foods).collect::<Vec<_>>(),
            [
                (
                    "minecraft:consumable".to_owned(),
                    Some(Tag::compound([
                        // A whole float stays a float.
                        ("consume_seconds", Tag::Float(2.0_f32.to_bits())),
                        ("on_consume_effects", Tag::List(vec![applied])),
                    ]))
                ),
                (
                    "minecraft:food".to_owned(),
                    Some(Tag::compound([
                        ("nutrition", Tag::Int(6)),
                        ("saturation", Tag::Float(7.2_f32.to_bits())),
                        ("can_always_eat", Tag::Byte(1)),
                    ]))
                ),
            ]
        );
    }
}
