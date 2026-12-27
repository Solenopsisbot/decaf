//! `setInvisible` on the item frame, plain or glow, a player attacks, delivered to the game.
//!
//! A listener's `setInvisible` is recorded in its firing and read back from there
//! (`runtime/facade_frame.rs`). The pack's Java runs on another thread without the `ServerHost`,
//! so the write is delivered here as each listener returns, while the server thread still waits
//! and before the listener's answer may cancel the attack.
//!
//! - **Which entity.** [`Target`] holds the frame as it was when the firing started: its handle
//!   (the id and the open of the world), its type and its UUID. All three are read again before
//!   the write, so an entity that took the id since is never touched.
//! - **Whether it landed.** The SDK's own answer, and the flag read back.
//! - **When it did not**, or when the façade refused the call, the listener's answer is void
//!   ([`Before::settle`]): its `SUCCESS` stood for an effect the game does not show, so the attack
//!   goes on, the later listeners run, and the jar's report counts it.
//!
//! A write by a listener that then throws is delivered, as in the game. A listener that ran out of
//! time gives no firing back, so nothing of it is.

use std::sync::atomic::AtomicBool;

use mod_api::{EntityRef, EntityTypeKey, ServerHost};

use crate::runtime::events::{EventContext, EventFiring, FrameWrite, GameEvent};
use crate::server_facts::read_or_warn;

const REFUSED: &str = "attack_entity: answer dropped: setInvisible on the item frame was refused";
const NOT_TAKEN: &str =
    "attack_entity: answer dropped: the game did not take setInvisible on the item frame";

/// Whether a write landed. An error is what the frame's flag now reads, `None` when unknown.
pub(crate) type Delivered = Result<(), Option<bool>>;

/// The attacked item frame of one firing.
pub(crate) struct Target {
    id: u32,
    identity: (EntityRef, EntityTypeKey, u128),
}

impl Target {
    /// The frame `context` is about, `None` when the firing carries none or the host does not say
    /// all of what tells it from another entity.
    pub(crate) fn of(
        host: &mut dyn ServerHost,
        event: GameEvent,
        context: &EventContext,
    ) -> Option<Self> {
        if event != GameEvent::AttackEntity || context.frame.is_none() {
            return None;
        }
        let id = crate::sound::sound_entity_id(context.entity.as_ref()?.id)?;
        Some(Self {
            id,
            identity: identity(host, id)?,
        })
    }

    /// Sets the frame's flag in the game.
    pub(crate) fn deliver(&self, host: &mut dyn ServerHost, on: bool) -> Delivered {
        deliver(&mut Sdk { target: self, host }, on)
    }
}

fn identity(host: &mut dyn ServerHost, id: u32) -> Option<(EntityRef, EntityTypeKey, u128)> {
    static ENTITY: AtomicBool = AtomicBool::new(false);
    static KIND: AtomicBool = AtomicBool::new(false);
    static UUID: AtomicBool = AtomicBool::new(false);
    let entity = read_or_warn("Host::entity", &ENTITY, || host.entity(id)).flatten()?;
    let kind = read_or_warn("EntityRef::kind", &KIND, || entity.kind(&*host)).flatten()?;
    let uuid = read_or_warn("EntityRef::uuid", &UUID, || entity.uuid(&mut *host)).flatten()?;
    Some((entity, kind, uuid))
}

/// What [`deliver`] asks of the game.
trait LiveFrame {
    /// Whether the entity is still the one that was attacked.
    fn is_same(&mut self) -> bool;
    fn invisible(&mut self) -> Option<bool>;
    /// Whether the game accepted it.
    fn set_invisible(&mut self, on: bool) -> bool;
}

struct Sdk<'a> {
    target: &'a Target,
    host: &'a mut dyn ServerHost,
}

impl LiveFrame for Sdk<'_> {
    fn is_same(&mut self) -> bool {
        identity(&mut *self.host, self.target.id) == Some(self.target.identity)
    }

    fn invisible(&mut self) -> Option<bool> {
        static READ: AtomicBool = AtomicBool::new(false);
        let (entity, host) = (self.target.identity.0, &*self.host);
        read_or_warn("EntityRef::is_invisible", &READ, || {
            entity.is_invisible(host)
        })
        .flatten()
    }

    fn set_invisible(&mut self, on: bool) -> bool {
        static WRITE: AtomicBool = AtomicBool::new(false);
        let (entity, host) = (self.target.identity.0, &mut *self.host);
        read_or_warn("EntityRef::set_invisible", &WRITE, || {
            entity.set_invisible(host, on)
        })
        .unwrap_or(false)
    }
}

fn deliver(frame: &mut impl LiveFrame, on: bool) -> Delivered {
    if !frame.is_same() {
        return Err(None);
    }
    // Vanilla's entity data ignores a value it already holds; the SDK would mark the chunk.
    if frame.invisible() == Some(on) {
        return Ok(());
    }
    let accepted = frame.set_invisible(on);
    let now = frame.invisible();
    if accepted && now == Some(on) {
        Ok(())
    } else {
        Err(now)
    }
}

/// A firing's decision, and the frame's flag, before one listener ran.
pub(crate) struct Before {
    cancelled: bool,
    interaction: Option<String>,
    invisible: Option<bool>,
}

impl Before {
    /// `None` for a firing that attacks no item frame.
    pub(crate) fn of(firing: &EventFiring) -> Option<Self> {
        firing.attacks_frame().then(|| Self {
            cancelled: firing.cancelled,
            interaction: firing.interaction.clone(),
            invisible: firing
                .context
                .frame
                .as_ref()
                .and_then(|frame| frame.invisible),
        })
    }

    /// Delivers what the listener wrote. When the game does not show it, puts the decision back,
    /// leaves the next listener the frame's live flag, and answers why.
    pub(crate) fn settle(
        self,
        firing: &mut EventFiring,
        deliver: &mut dyn FnMut(bool) -> Delivered,
    ) -> Option<&'static str> {
        let (live, why) = match std::mem::take(&mut firing.frame_write) {
            FrameWrite::None => return None,
            FrameWrite::Invisible(on) => match deliver(on) {
                Ok(()) => return None,
                Err(live) => (live, NOT_TAKEN),
            },
            // Nothing of this listener's was delivered.
            FrameWrite::Refused => (self.invisible, REFUSED),
        };
        firing.cancelled = self.cancelled;
        firing.interaction = self.interaction;
        if let Some(frame) = &mut firing.context.frame {
            frame.invisible = live;
        }
        Some(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{FacadeEntity, FacadeFrame};
    use std::sync::Arc;

    struct Fake {
        same: bool,
        invisible: Option<bool>,
        accepts: bool,
        /// Whether an accepted write changes the flag.
        applies: bool,
        writes: Vec<bool>,
    }

    impl Fake {
        fn new(invisible: bool) -> Self {
            Self {
                same: true,
                invisible: Some(invisible),
                accepts: true,
                applies: true,
                writes: Vec::new(),
            }
        }
    }

    impl LiveFrame for Fake {
        fn is_same(&mut self) -> bool {
            self.same
        }
        fn invisible(&mut self) -> Option<bool> {
            self.invisible
        }
        fn set_invisible(&mut self, on: bool) -> bool {
            self.writes.push(on);
            if self.accepts && self.applies {
                self.invisible = Some(on);
            }
            self.accepts
        }
    }

    #[test]
    fn a_write_lands_only_on_the_same_frame_that_shows_it() {
        for on in [true, false] {
            let mut frame = Fake::new(!on);
            assert_eq!(deliver(&mut frame, on), Ok(()));
            assert_eq!((frame.invisible, frame.writes), (Some(on), vec![on]));
            // Already so: nothing to write.
            let mut frame = Fake::new(on);
            assert_eq!(deliver(&mut frame, on), Ok(()));
            assert!(frame.writes.is_empty());
            // Another entity has the id now.
            let mut frame = Fake {
                same: false,
                ..Fake::new(!on)
            };
            assert_eq!(deliver(&mut frame, on), Err(None));
            assert!(frame.writes.is_empty());
            for (accepts, applies) in [(false, false), (true, false)] {
                let mut frame = Fake {
                    accepts,
                    applies,
                    ..Fake::new(!on)
                };
                assert_eq!(deliver(&mut frame, on), Err(Some(!on)), "{accepts}");
            }
        }
    }

    fn attack(kind: &str) -> EventFiring {
        EventFiring::new(
            GameEvent::AttackEntity,
            Arc::default(),
            EventContext {
                entity: Some(FacadeEntity {
                    id: 9,
                    kind: kind.into(),
                    level: None,
                }),
                frame: Some(FacadeFrame {
                    invisible: Some(false),
                    writable: true,
                    ..FacadeFrame::default()
                }),
                ..EventContext::default()
            },
        )
    }

    /// A listener that wrote `write` and answered `SUCCESS`.
    fn answered(firing: &mut EventFiring, write: FrameWrite) {
        firing.frame_write = write;
        firing.context.frame.as_mut().unwrap().invisible = Some(true);
        firing.cancelled = true;
        firing.interaction = Some("SUCCESS".into());
    }

    #[test]
    fn an_answer_stands_only_with_its_write() {
        let on = FrameWrite::Invisible(true);
        for (write, delivered, calls, stands, flag) in [
            (FrameWrite::None, Err(None), 0, true, Some(true)),
            (on, Ok(()), 1, true, Some(true)),
            (on, Err(Some(false)), 1, false, Some(false)),
            (on, Err(None), 1, false, None),
            (FrameWrite::Refused, Ok(()), 0, false, Some(false)),
        ] {
            let mut firing = attack("minecraft:item_frame");
            let before = Before::of(&firing).unwrap();
            answered(&mut firing, write);
            let mut seen = Vec::new();
            let why = before.settle(&mut firing, &mut |on| {
                seen.push(on);
                delivered
            });
            assert_eq!(seen, vec![true; calls], "{write:?}");
            assert_eq!(why.is_none(), stands, "{write:?} {delivered:?}");
            assert_eq!(firing.cancelled, stands);
            assert_eq!(firing.interaction.is_some(), stands);
            assert_eq!(firing.context.frame.unwrap().invisible, flag);
            assert_eq!(firing.frame_write, FrameWrite::None);
        }
    }

    /// Only what this listener decided is dropped.
    #[test]
    fn an_earlier_decision_survives_a_failed_write() {
        let mut firing = attack("minecraft:item_frame");
        firing.cancelled = true;
        firing.interaction = Some("FAIL".into());
        let before = Before::of(&firing).unwrap();
        answered(&mut firing, FrameWrite::Refused);
        assert!(before.settle(&mut firing, &mut |_| Ok(())).is_some());
        assert!(firing.cancelled);
        assert_eq!(firing.interaction.as_deref(), Some("FAIL"));
    }

    #[test]
    fn another_entity_has_nothing_to_settle() {
        assert!(Before::of(&attack("minecraft:painting")).is_none());
        assert!(Before::of(&attack("demo:glow_item_frame")).is_none());
        assert!(Before::of(&attack("minecraft:zombie")).is_none());
    }

    #[test]
    fn a_glow_frames_answer_needs_its_write_too() {
        for (delivered, stands, flag) in [(Ok(()), true, true), (Err(Some(false)), false, false)] {
            let mut firing = attack("minecraft:glow_item_frame");
            let before = Before::of(&firing).unwrap();
            answered(&mut firing, FrameWrite::Invisible(true));
            let mut seen = Vec::new();
            let why = before.settle(&mut firing, &mut |on| {
                seen.push(on);
                delivered
            });
            assert_eq!(seen, [true]);
            assert_eq!(why.is_none(), stands);
            assert_eq!(firing.cancelled, stands);
            assert_eq!(firing.interaction.is_some(), stands);
            assert_eq!(firing.context.frame.unwrap().invisible, Some(flag));
        }
    }
}
