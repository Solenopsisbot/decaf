//! A block's `getStateForPlacement` or `updateShape` runs in a dispatch window of its own on the JVM's owner thread,
//! as a command does (`command_dispatch.rs`), while the game thread waits. Which blocks and what
//! the game is answered: `crate::placement`.
use super::*;
use crate::runtime::BlockPlaceContextData;
use crate::runtime::events::{ClickedState, EventContext, EventFacade};
use embed::placement::{Placement, Request, ShapeRequest};

/// The world states handed over with a placement or a shape update, by position.
pub(crate) type States = BTreeMap<[i32; 3], ClickedState>;

/// One `updateShape`, as [`ShapeRequest`] names its parts.
#[derive(Clone, Debug)]
pub(crate) struct Reshape {
    pub(crate) level: runtime::Value,
    pub(crate) pos: [i32; 3],
    pub(crate) neighbour_pos: [i32; 3],
    pub(crate) direction: runtime::Value,
    pub(crate) state: ClickedState,
    pub(crate) neighbour: ClickedState,
    pub(crate) states: States,
}

/// The one method a window runs.
pub(super) enum Call {
    Place {
        context: BlockPlaceContextData,
        states: States,
    },
    Reshape(Reshape),
}

pub(super) struct PlacementJob {
    pub(super) block: String,
    pub(super) call: Call,
    pub(super) reply: Sender<Placement>,
}

impl PlacementJob {
    pub(super) fn execute(self, env: &mut jni::JNIEnv<'_>, facade: Arc<EventFacade>) {
        let Self { block, call, reply } = self;
        let what = match &call {
            Call::Place { .. } => "the HotSpot placement",
            Call::Reshape(_) => "the HotSpot shape update",
        };
        let placed = crate::caught(what, || match call {
            Call::Place { context, states } => embed::placement::place(
                env,
                Request {
                    block: &block,
                    context,
                    states,
                    facade,
                },
            ),
            Call::Reshape(Reshape {
                level,
                pos,
                neighbour_pos,
                direction,
                state,
                neighbour,
                states,
            }) => embed::placement::reshape(
                env,
                ShapeRequest {
                    block: &block,
                    level,
                    pos,
                    neighbour_pos,
                    direction,
                    state,
                    neighbour,
                    states,
                    facade,
                },
            ),
        })
        .unwrap_or_else(|panic| refused(format!("panicked: {panic}")));
        let _ = reply.send(placed);
    }
}

/// No answer, and nothing counted for it yet: `crate::placement` counts it.
fn refused(why: String) -> Placement {
    Placement::Refused { why, counted: 0 }
}

/// Why no window can run, `None` when one can.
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
    run(loaded, block, Call::Place { context, states }, facade)
}

/// Run the registered `block`'s own `updateShape`, with [`place`]'s rules.
pub(crate) fn reshape(
    loaded: &mut LoadedJar,
    block: &str,
    reshape: Reshape,
    facade: Arc<EventFacade>,
) -> Placement {
    run(loaded, block, Call::Reshape(reshape), facade)
}

fn run(loaded: &mut LoadedJar, block: &str, call: Call, facade: Arc<EventFacade>) -> Placement {
    if let Some(why) = unavailable() {
        return refused(why);
    }
    let (reply, answer) = mpsc::channel();
    let job = PlacementJob {
        block: block.to_owned(),
        call,
        reply,
    };
    // The firing carries the facade only: no listener runs, whatever its event. A placement is a
    // block's use, and a shape update has no event of its own.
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
