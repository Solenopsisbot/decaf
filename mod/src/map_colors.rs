//! The block map colors handed to the game: Sunrise's own `BlockProperties.map_color`, for the
//! colors the runtime proved constant (`runtime/block_map_color.rs`).
//!
//! The runtime counts every requested color at registration, before any game has it, and that
//! count stays as it is. This tally says how many the game's declaration event then accepted; the
//! rest of the count is what the game was not given.
use std::collections::BTreeMap;

use serde_json::json;

use crate::runtime::block_map_color::OMISSION;

/// What became of one jar's requested map colors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Colors on block declarations the game's event accepted.
    delivered: usize,
}

impl Tally {
    /// The game's event accepted a declaration carrying a color.
    pub(crate) fn delivered(&mut self) {
        self.delivered += 1;
    }

    /// `counted`: the jar's counted calls by name when its start finished.
    pub(crate) fn json(&self, counted: &BTreeMap<String, usize>) -> serde_json::Value {
        let requested = counted.get(OMISSION).copied().unwrap_or(0);
        json!({
            "delivered": self.delivered,
            "undelivered": requested.saturating_sub(self.delivered),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_the_game_was_not_given_stay_counted() {
        let counted = BTreeMap::from([(OMISSION.to_owned(), 3), ("other".to_owned(), 9)]);
        let mut tally = Tally::default();
        assert_eq!(
            tally.json(&counted),
            json!({ "delivered": 0, "undelivered": 3 })
        );
        tally.delivered();
        tally.delivered();
        assert_eq!(
            tally.json(&counted),
            json!({ "delivered": 2, "undelivered": 1 })
        );
        assert_eq!(
            Tally::default().json(&BTreeMap::new()),
            json!({ "delivered": 0, "undelivered": 0 })
        );
    }
}
