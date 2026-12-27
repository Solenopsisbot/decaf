//! Which breaks end a dig that an earlier packet began.
//!
//! `ServerPlayerGameMode` passes `destroyBlock` one of two positions. A START that breaks its block
//! at once (creative, or an instant block) passes the object Fabric's `AttackBlockCallback` got.
//! Every other dig passes the position of its STOP packet, at once or from the delayed destroy.
//! Sunrise's `break_block` hook names no packet, so this tells the two apart:
//!
//! * Sunrise tells `left_click_block` and then breaks an instant block inside one packet's
//!   handling, and no server tick starts or ends in there. A START heard before the last tick
//!   boundary has therefore returned.
//! * A START begins every dig a STOP can end, for the same player, level and block.
//!
//! A break without both facts stays unknown, which includes a STOP in its START's own tick.

use std::collections::BTreeMap;

use crate::runtime::events::EventContext;

/// Each player's last START that no break at its block has answered.
#[derive(Default)]
pub(crate) struct DigStarts(BTreeMap<u128, Start>);

struct Start {
    level: String,
    pos: [i32; 3],
    /// No server tick started or ended since, so its packet may still be running.
    this_tick: bool,
}

impl DigStarts {
    /// A `left_click_block`. One that names no player, level or block could be anybody's, so it
    /// leaves nothing known.
    pub(crate) fn started(&mut self, click: &EventContext) {
        let (Some(player), Some(level), Some(pos)) = (click.player, &click.level, click.pos) else {
            self.0.clear();
            return;
        };
        let start = Start {
            level: level.clone(),
            pos,
            this_tick: true,
        };
        self.0.insert(player, start);
    }

    /// A server tick started or ended.
    pub(crate) fn tick_boundary(&mut self) {
        for start in self.0.values_mut() {
            start.this_tick = false;
        }
    }

    /// Whether this break ends a dig whose START has returned. It uses that START up, whatever
    /// the answer.
    pub(crate) fn take_ended(&mut self, broken: &EventContext) -> bool {
        let Some(player) = broken.player else {
            return false;
        };
        let answers = self.0.get(&player).is_some_and(|start| {
            broken.level.as_ref() == Some(&start.level) && broken.pos == Some(start.pos)
        });
        answers && self.0.remove(&player).is_some_and(|start| !start.this_tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(player: u128, level: &str, x: i32) -> EventContext {
        EventContext {
            player: Some(player),
            level: Some(level.to_owned()),
            pos: Some([x, 200, 172]),
            ..EventContext::default()
        }
    }

    const HERE: &str = "minecraft:overworld";

    #[test]
    fn a_break_after_a_tick_boundary_ends_the_dig_once() {
        let mut digs = DigStarts::default();
        let block = at(7, HERE, 154);
        assert!(!digs.take_ended(&block), "no START was heard");
        digs.started(&block);
        digs.tick_boundary();
        assert!(digs.take_ended(&block));
        assert!(!digs.take_ended(&block), "one START ends one dig");
    }

    // A native player_break_canceled query fires the same break hook. It can
    // consume a pending START. Never reuse that evidence for the later STOP.
    #[test]
    fn a_break_query_consumes_the_evidence_for_a_later_stop() {
        let mut digs = DigStarts::default();
        let block = at(7, HERE, 154);
        digs.started(&block);
        digs.tick_boundary();
        assert!(digs.take_ended(&block));
        digs.tick_boundary();
        assert!(!digs.take_ended(&block));
    }

    /// An instant break runs inside its START, also when an older dig was under way there.
    #[test]
    fn a_break_in_its_starts_own_tick_stays_unknown() {
        let mut digs = DigStarts::default();
        let block = at(7, HERE, 154);
        digs.started(&block);
        assert!(!digs.take_ended(&block));
        digs.tick_boundary();
        assert!(!digs.take_ended(&block), "that START was answered");

        digs.started(&block);
        digs.tick_boundary();
        digs.started(&block);
        assert!(!digs.take_ended(&block));
    }

    #[test]
    fn another_player_level_or_block_ends_no_dig() {
        let mut digs = DigStarts::default();
        let block = at(7, HERE, 154);
        digs.started(&block);
        digs.started(&at(8, HERE, 160));
        digs.tick_boundary();
        for other in [
            at(8, HERE, 154),
            at(7, "minecraft:the_nether", 154),
            at(7, HERE, 155),
            EventContext {
                player: None,
                ..block.clone()
            },
            EventContext {
                level: None,
                ..block.clone()
            },
        ] {
            assert!(!digs.take_ended(&other), "{other:?}");
        }
        assert!(digs.take_ended(&block));
        assert!(digs.take_ended(&at(8, HERE, 160)));
    }

    /// A click nobody can be named for may be any player's.
    #[test]
    fn an_unnamed_click_forgets_every_dig() {
        let mut digs = DigStarts::default();
        let block = at(7, HERE, 154);
        digs.started(&block);
        digs.tick_boundary();
        digs.started(&EventContext::default());
        assert!(!digs.take_ended(&block));
    }
}
