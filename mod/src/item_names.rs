//! The item names handed to the game: Sunrise's own `Item.components`, for the
//! `minecraft:item_name` components the runtime proved exact (`runtime/item_description.rs`).
//!
//! The registration does not count a name its declaration states. The jar row's
//! `content.item_names` says how many of those the game's declaration event accepted: one that was
//! not is `undelivered`, whether the event refused the item or a selection that changed after the
//! registration took the proof back.
use crate::runtime::item_description::COMPONENT;
use mod_api::Tag;

/// The component patch entry of an item named by the translation key `key`.
pub(crate) fn component(key: &str) -> (String, Option<Tag>) {
    (
        COMPONENT.to_owned(),
        Some(Tag::compound([("translate", Tag::String(key.into()))])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_translatable_text() {
        let (id, value) = component("block.demo.lamp");
        assert_eq!(id, "minecraft:item_name");
        assert_eq!(
            value,
            Some(Tag::compound([(
                "translate",
                Tag::String("block.demo.lamp".into())
            )]))
        );
    }
}
