//! A block's `getStateForPlacement` runs in a dispatch window of its own on the JVM's owner thread,
//! as a command does (`command_dispatch.rs`), while the game thread waits. Which blocks and what
//! the game is answered: `crate::placement`.
use super::*;
use crate::runtime::BlockPlaceContextData;
use crate::runtime::events::{ClickedState, EventContext, EventFacade};
use embed::placement::{Placement, Request};

/// The world states handed over with a placement, by position.
pub(crate) type States = BTreeMap<[i32; 3], ClickedState>;

pub(super) struct PlacementJob {
    pub(super) block: String,
    pub(super) context: BlockPlaceContextData,
    pub(super) states: States,
    pub(super) reply: Sender<Placement>,
}

impl PlacementJob {
    pub(super) fn execute(self, env: &mut jni::JNIEnv<'_>, facade: Arc<EventFacade>) {
        let Self {
            block,
            context,
            states,
            reply,
        } = self;
        let placed = crate::caught("the HotSpot placement", || {
            embed::placement::place(
                env,
                Request {
                    block: &block,
                    context,
                    states,
                    facade,
                },
            )
        })
        .unwrap_or_else(|panic| refused(format!("panicked: {panic}")));
        let _ = reply.send(placed);
    }
}

/// No answer, and nothing counted for it yet: `crate::placement::answer` counts it.
fn refused(why: String) -> Placement {
    Placement::Refused { why, counted: 0 }
}

/// Why no placement can run, `None` when one can.
fn unavailable() -> Option<String> {
    match owner_slot().as_ref() {
        None => Some(STOPPED.to_owned()),
        Some(owner) => owner.lost.clone().or_else(|| owner.blocked.clone()),
    }
}

/// Run the registered `block`'s own `getStateForPlacement`. When the owner thread does not answer
/// within [`crate::JAR_BUDGET`] the pack's host is lost, as for a listener.
pub(crate) fn place(
    loaded: &mut LoadedJar,
    block: &str,
    context: BlockPlaceContextData,
    states: States,
    facade: Arc<EventFacade>,
) -> Placement {
    if let Some(why) = unavailable() {
        return refused(why);
    }
    let (reply, answer) = mpsc::channel();
    let job = PlacementJob {
        block: block.to_owned(),
        context,
        states,
        reply,
    };
    // The firing carries the facade only: no listener runs. A placement is a block's use.
    let mut firing = EventFiring::new(GameEvent::UseBlock, facade, EventContext::default());
    window_kind(
        loaded,
        &[],
        &mut firing,
        true,
        crate::JAR_BUDGET,
        None,
        None,
        Some(Box::new(job)),
    );
    if let Some(why) = unavailable() {
        return refused(why);
    }
    answer
        .try_recv()
        .unwrap_or_else(|_| refused("the owner thread gave no answer".to_owned()))
}
