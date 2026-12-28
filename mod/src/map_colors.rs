//! The block map colors handed to the game: Sunrise's own `BlockProperties.map_color`, for the
//! colors the runtime proved constant (`runtime/block_map_color.rs`).
//!
//! The runtime counts each requested color it cannot prove at registration. A proven one is on the
//! block's declaration and is not counted. This tally says how many colors the game's declaration
//! event accepted, and how many the game was not given: the counted ones, and the proven ones of
//! blocks that were not declared.
use std::collections::BTreeMap;

use serde_json::json;

use crate::runtime::block_map_color::OMISSION;

/// What became of one jar's requested map colors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Typed blocks whose color the runtime proved.
    proven: usize,
    /// Colors on block declarations the game's event accepted.
    delivered: usize,
}

impl Tally {
    /// A typed block with a proven color, declared to the game or not.
    pub(crate) fn proven(&mut self) {
        self.proven += 1;
    }

    /// The game's event accepted a declaration carrying a color.
    pub(crate) fn delivered(&mut self) {
        self.delivered += 1;
    }

    /// `counted`: the jar's counted calls by name when its start finished.
    pub(crate) fn json(&self, counted: &BTreeMap<String, usize>) -> serde_json::Value {
        let unproven = counted.get(OMISSION).copied().unwrap_or(0);
        json!({
            "delivered": self.delivered,
            "undelivered": unproven + self.proven.saturating_sub(self.delivered),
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
        for _ in 0..3 {
            tally.proven();
        }
        assert_eq!(
            tally.json(&counted),
            json!({ "delivered": 0, "undelivered": 6 })
        );
        tally.delivered();
        tally.delivered();
        assert_eq!(
            tally.json(&counted),
            json!({ "delivered": 2, "undelivered": 4 })
        );
        assert_eq!(
            Tally::default().json(&BTreeMap::new()),
            json!({ "delivered": 0, "undelivered": 0 })
        );
    }
}
