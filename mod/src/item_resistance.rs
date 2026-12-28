//! The fire resistance handed to the game: Sunrise's own `Item.components`, for the
//! `minecraft:damage_resistant` components the runtime proved exact
//! (`runtime/item_resistance.rs`).
//!
//! The jar row's `content.item_resistance` says how many of the declared ones the game's
//! declaration event accepted, as `content.item_names` does.
use crate::runtime::item_resistance::{COMPONENT, TYPES};
use mod_api::Tag;

/// The component patch entry of an item built with `fireResistant()`.
pub(crate) fn component() -> (String, Option<Tag>) {
    (
        COMPONENT.to_owned(),
        Some(Tag::compound([("types", Tag::String(TYPES.into()))])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_component_names_the_vanilla_tag() {
        let (id, value) = component();
        assert_eq!(id, "minecraft:damage_resistant");
        let types = Tag::String("#minecraft:is_fire".into());
        assert_eq!(value, Some(Tag::compound([("types", types)])));
    }
}
