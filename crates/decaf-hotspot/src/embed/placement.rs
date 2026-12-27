//! One block placement on HotSpot: the registered mod block's own
//! `getStateForPlacement(BlockPlaceContext)`, run on its Java object.
//!
//! The caller is the game's `BlockItem` step. It takes the click from the live world as the
//! interpreter's [`BlockPlaceContextData`], together with the states around it, and gets back the exact
//! state, `null`, or a refusal. It never gets a default in place of an answer: a call Decaf
//! could not answer during the run makes the result a [`Placement::Refused`], also when the mod
//! caught the refusal, because the state it then chose may rest on it.
//!
//! What the mod can read is in `bridge/placement.rs`. `BlockItem.place`, `canPlace` and the Mixins on
//! them are the caller's: this runs one method of one block.

use super::{FailureCause, failure_cause};
use crate::bridge::{self, placement as scope};
use crate::mixin::game;
use horizon_native_java::events::{ClickedState, EventFacade};
use horizon_native_java::{BlockPlaceContextData, Value};
use jni::JNIEnv;
use jni::objects::{JObject, JThrowable, JValue};
use std::collections::BTreeMap;
use std::sync::Arc;

const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
const CONTEXT: &str = "Lnet/minecraft/world/item/context/BlockPlaceContext;";
const METHOD: &str = "getStateForPlacement";
const DESCRIPTOR: &str = "(Lnet/minecraft/world/item/context/BlockPlaceContext;)Lnet/minecraft/world/level/block/state/BlockState;";

/// One placement, as the game has it when `BlockItem` asks the block.
#[derive(Clone, Debug)]
pub struct Request<'a> {
    /// The block's registry id.
    pub block: &'a str,
    /// The click. `level` is the server level's `game/level/<dimension>` value.
    pub context: BlockPlaceContextData,
    /// Live states by position, each with every property it has
    /// ([`ClickedState::parse`] of `BlockStateParser.serialize`). Leave out what is not known: a read
    /// of it is then counted.
    pub states: BTreeMap<[i32; 3], ClickedState>,
    /// The server's facts, as a listener firing of this tick carries them.
    pub facade: Arc<EventFacade>,
}

/// What the block answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// The pack registered no such block of its own. No code ran and nothing was counted.
    NotRun(String),
    /// This state, with every property it has.
    State(ClickedState),
    /// The default state of this vanilla block. Its properties are not listed.
    VanillaDefault(String),
    /// `null`: the block is not placed.
    Null,
    /// The mod threw, and nothing Decaf counted or refused is behind it.
    Threw(String),
    /// No exact answer. The reason is in the host's counted calls; `counted` is how many calls
    /// this placement added there (a refusal the bridge logged itself arrives with the next
    /// `Session::hand_over`, and is not in the number).
    Refused { why: String, counted: usize },
}

/// How the Java call ended, before the counts are looked at.
#[derive(Debug)]
enum End {
    Answer(Placement),
    /// The call failed, or answered something Decaf can't read.
    Unread(String),
}

/// Ends the placement in the bridge, also when the call unwinds.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        let _ = bridge::try_with(|state| state.close_placement());
    }
}

/// Run `request`'s block. On the session's attached thread with the host in the session, as for
/// [`super::run_listeners`], outside any Java call and any firing, while the server runs.
pub fn place(env: &mut JNIEnv<'_>, request: Request<'_>) -> Placement {
    let before = match marks() {
        Ok(before) => before,
        Err(why) => return Placement::Refused { why, counted: 0 },
    };
    let block = match bridge::try_with(|state| state.placement_block(request.block)) {
        Ok(Some(block)) => block,
        Ok(None) => {
            return Placement::NotRun(format!(
                "{} is no block the pack registered with a Java object",
                request.block
            ));
        }
        Err(fail) => {
            return Placement::Refused {
                why: format!("bridge session: {fail:?}"),
                counted: 0,
            };
        }
    };
    let id = request.block.to_owned();
    let end = env
        .with_local_frame(32, |env| {
            Ok::<_, jni::errors::Error>(run(env, request, block, before))
        })
        // Only the frame's own push or pop fails here.
        .unwrap_or_else(|error| End::Unread(format!("{error}: {}", crate::java_error(env))));
    settled(&id, end, before)
}

fn run(env: &mut JNIEnv<'_>, request: Request<'_>, block: Value, before: Marks) -> End {
    let block = match bridge::java_for_or_why(env, block, BLOCK) {
        Ok(block) => block,
        Err(why) => return unread(env, format!("its block object can't cross: {why}")),
    };
    let proofs = proofs(env);
    let opened = bridge::try_with_model(|state| {
        state.open_placement(request.context, request.states, request.facade, proofs)
    })
    .map_err(|fail| format!("bridge session: {fail:?}"))
    .and_then(|opened| opened);
    let context = match opened {
        Ok(context) => context,
        Err(why) => return End::Unread(why),
    };
    let _running = Running;
    let context = match bridge::java_for_or_why(env, context, CONTEXT) {
        Ok(context) => context,
        Err(why) => return unread(env, format!("no BlockPlaceContext to hand it: {why}")),
    };
    let answer = env
        .call_method(
            block.as_obj(),
            METHOD,
            DESCRIPTOR,
            &[JValue::Object(context.as_obj())],
        )
        .and_then(|answer| answer.l());
    match answer {
        Ok(state) => read(env, &state),
        Err(error) => threw(env, &error, before),
    }
}

/// The state the block answered.
fn read(env: &mut JNIEnv<'_>, state: &JObject<'_>) -> End {
    if state.is_null() {
        return End::Answer(Placement::Null);
    }
    let value = match bridge::linked_value(env, state) {
        Ok(Some(value)) => value,
        Ok(None) => return End::Unread("it answered a BlockState Decaf never saw".into()),
        Err(why) => return unread(env, format!("its BlockState can't be read: {why}")),
    };
    match bridge::try_with(|state| state.placed_state(&value)) {
        Ok(Some(scope::Placed::State(state))) => End::Answer(Placement::State(state)),
        Ok(Some(scope::Placed::VanillaDefault(id))) => End::Answer(Placement::VanillaDefault(id)),
        Ok(None) => End::Unread("it answered a BlockState whose properties are not known".into()),
        Err(fail) => End::Unread(format!("bridge session: {fail:?}")),
    }
}

/// The end of a call that failed with `error`. The exception is cleared.
fn threw(env: &mut JNIEnv<'_>, error: &jni::errors::Error, before: Marks) -> End {
    if !env.exception_check().unwrap_or(false) {
        return End::Unread(format!("{METHOD}: {error}"));
    }
    let exception = env.exception_occurred();
    let _ = env.exception_clear();
    let Ok(exception) = exception else {
        return End::Unread(format!("{METHOD}: {error}"));
    };
    let text = text(env, &exception);
    // A `VirtualMachineError` or `LinkageError` is about this JVM, not the mod's answer.
    let machine = ["java/lang/VirtualMachineError", "java/lang/LinkageError"]
        .iter()
        .any(|class| env.is_instance_of(&exception, *class).unwrap_or(true));
    match failure_cause(&text, (before.raised, before.host)) {
        FailureCause::Untraced { counted: false } if !machine => {
            End::Answer(Placement::Threw(text))
        }
        cause => End::Unread(format!("{text} ({})", cause.key())),
    }
}

/// `exception.toString()`, which is the mod's own code and may throw too.
fn text(env: &mut JNIEnv<'_>, exception: &JThrowable<'_>) -> String {
    let text = env
        .call_method(exception, "toString", "()Ljava/lang/String;", &[])
        .and_then(|text| text.l())
        .ok()
        .filter(|text| !text.is_null())
        .and_then(|text| env.get_string((&text).into()).ok().map(String::from));
    clear(env);
    text.unwrap_or_else(|| "unprintable Java exception".into())
}

fn unread(env: &mut JNIEnv<'_>, why: String) -> End {
    clear(env);
    End::Unread(why)
}

fn clear(env: &mut JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

/// Which pinned Mixins this launch holds, and whether Carpet leaves the player's direction alone.
/// Its handlers read these two fields at each call, so they are read at each placement. What can't be
/// read is not proved.
fn proofs(env: &mut JNIEnv<'_>) -> scope::Proofs {
    let pinned = scope::PINS
        .iter()
        .filter(|(mixin, digest)| {
            game::launch_class_sha256(env, mixin).is_some_and(|found| found == *digest)
        })
        .map(|(mixin, _)| *mixin)
        .collect::<std::collections::BTreeSet<_>>();
    let carpet = [scope::CARPET_CONTEXT, scope::CARPET_DIRECTION]
        .iter()
        .any(|mixin| pinned.contains(mixin));
    let mut off =
        |field| game::launch_static_boolean(env, "carpet/CarpetSettings", field) == Some(false);
    let carpet_idle = !carpet || (off("flippinCactus") && off("placementRotationFix"));
    scope::Proofs {
        pinned,
        carpet_idle,
    }
}

/// What this thread's code had been refused, and the session had counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Marks {
    raised: usize,
    /// The host's own counted calls.
    host: usize,
    /// Those and the bridge's.
    counted: usize,
}

fn marks() -> Result<Marks, String> {
    bridge::try_with_model(|state| Marks {
        raised: state.context_refusal_count(bridge::current_exec_context()),
        host: state.backend.host().unknown_host_call_count(),
        counted: state.unknown_count(),
    })
    .map_err(|fail| format!("bridge session: {fail:?}"))
}

/// The outcome, once nothing was refused or counted since `before`. A refusal without a count of
/// its own is counted here, once.
fn settled(block: &str, end: End, before: Marks) -> Placement {
    let read = bridge::try_with(|state| {
        (
            state.context_refusal_at(bridge::current_exec_context(), before.raised),
            state.unknown_count(),
        )
    });
    let (refusal, after) = match read {
        Ok(read) => read,
        Err(fail) => (Some(format!("bridge session: {fail:?}")), before.counted),
    };
    let counted = after.saturating_sub(before.counted);
    match concluded(end, refusal, counted) {
        Err((why, true)) => {
            super::count(format!("{METHOD} of {block}: {why}"));
            Placement::Refused { why, counted: 1 }
        }
        Err((why, false)) => Placement::Refused { why, counted },
        Ok(placement) => placement,
    }
}

/// The rule of [`settled`]: the answer, or why there is none and whether that is still uncounted.
fn concluded(
    end: End,
    refusal: Option<String>,
    counted: usize,
) -> Result<Placement, (String, bool)> {
    let clean = refusal.is_none() && counted == 0;
    match (end, refusal) {
        (End::Answer(answer), None) if clean => Ok(answer),
        (End::Answer(_), None) => Err((
            format!("{counted} calls without an exact answer while it ran"),
            false,
        )),
        (End::Answer(_), Some(why)) => Err((format!("the mod caught a refusal: {why}"), false)),
        (End::Unread(why), _) => Err((why, clean)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Placement {
        Placement::State(ClickedState::parse("demo:roof[facing=east,half=bottom]").unwrap())
    }

    #[test]
    fn an_answer_stands_only_when_nothing_was_refused_or_counted() {
        for answer in [
            state(),
            Placement::Null,
            Placement::VanillaDefault("minecraft:stone".into()),
            Placement::Threw("demo.Oops".into()),
        ] {
            let end = || End::Answer(answer.clone());
            assert_eq!(concluded(end(), None, 0), Ok(answer.clone()));
            for (refusal, counted) in [
                (None, 1),
                (Some("no".to_owned()), 0),
                (Some("no".into()), 2),
            ] {
                let (_, uncounted) = concluded(end(), refusal, counted).unwrap_err();
                assert!(!uncounted, "the session has it already");
            }
        }
    }

    #[test]
    fn an_unread_answer_is_counted_once() {
        let end = || End::Unread("why".into());
        assert_eq!(concluded(end(), None, 0), Err(("why".into(), true)));
        assert_eq!(concluded(end(), None, 3), Err(("why".into(), false)));
        assert_eq!(
            concluded(end(), Some("refused".into()), 0),
            Err(("why".into(), false))
        );
    }
}
