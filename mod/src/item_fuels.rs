//! The item fuels handed to the game: Sunrise's own `Item.components`, for the
//! `minecraft:cooking_fuel` components the runtime proved exact (`runtime/item_fuel.rs`).
//!
//! The runtime counts every component a declaration may lack at registration, before any game has
//! it, and that count stays as it is. It names no component, so this tally says beside it how many
//! fuels were proven and how many of those the game's declaration event then accepted. A fuel the
//! runtime could not prove is in the count alone.
use serde_json::json;

use crate::runtime::item_fuel::{COMPONENT, SPEED_MULTIPLIER};
use mod_api::Tag;

/// What became of one jar's proven item fuels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Items whose exact fuel the runtime recorded.
    proven: usize,
    /// Those on item declarations the game's event accepted.
    delivered: usize,
}

impl Tally {
    /// The jar has `count` proven fuels, none of them given to this load's game yet.
    pub(crate) fn proven(&mut self, count: usize) {
        *self = Self {
            proven: count,
            delivered: 0,
        };
    }

    /// The game's event accepted a declaration carrying a fuel.
    pub(crate) fn delivered(&mut self) {
        self.delivered += 1;
    }

    pub(crate) fn json(&self) -> serde_json::Value {
        json!({
            "delivered": self.delivered,
            "undelivered": self.proven.saturating_sub(self.delivered),
        })
    }
}

/// The component patch entry of a fuel whose `burn_time` is the provider `burn_time`.
pub(crate) fn component(burn_time: &str) -> (String, Option<Tag>) {
    (
        COMPONENT.to_owned(),
        Some(Tag::compound([
            ("burn_time", Tag::String(burn_time.into())),
            ("speed_multiplier", Tag::String(SPEED_MULTIPLIER.into())),
        ])),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuels_the_game_was_not_given_stay_undelivered() {
        let mut tally = Tally::default();
        assert_eq!(tally.json(), json!({ "delivered": 0, "undelivered": 0 }));
        tally.proven(3);
        assert_eq!(tally.json(), json!({ "delivered": 0, "undelivered": 3 }));
        tally.delivered();
        tally.delivered();
        assert_eq!(tally.json(), json!({ "delivered": 2, "undelivered": 1 }));
        // Another declaration pass starts over.
        tally.proven(3);
        assert_eq!(tally.json(), json!({ "delivered": 0, "undelivered": 3 }));
    }

    #[test]
    fn a_fuel_is_the_two_field_component() {
        let (id, value) = component("minecraft:cooking/time_wood_blocks");
        assert_eq!(id, "minecraft:cooking_fuel");
        assert_eq!(
            value,
            Some(Tag::compound([
                (
                    "burn_time",
                    Tag::String("minecraft:cooking/time_wood_blocks".into())
                ),
                (
                    "speed_multiplier",
                    Tag::String("minecraft:cooking/speed_default".into())
                ),
            ]))
        );
    }
}
