//! One block placement on HotSpot: the registered mod block's own
//! `getStateForPlacement(BlockPlaceContext)`, run on its Java object.
//!
//! The caller is the game's `BlockItem` step. It takes the click from the live world as the
//! interpreter's [`BlockPlaceContextData`], together with the states around it, and gets back the exact
//! state, `null`, or a refusal. It never gets a default in place of an answer: a call Decaf
//! could not answer during the run makes the result a [`Placement::Refused`], also when the mod
//! caught the refusal, because the state it then chose may rest on it.
//!
//! [`reshape`] does the same for the block's `updateShape`, for the callers its docs name only.
//!
//! What the mod can read is in `bridge/placement.rs`. `BlockItem.place`, `canPlace` and the Mixins on
//! them are the caller's: this runs one method of one block.

use super::{FailureCause, failure_cause};
use crate::bridge::{self, placement as scope};
use crate::mixin::game;
use horizon_native_java::events::{ClickedState, EventFacade};
use horizon_native_java::{BlockPlaceContextData, CountedTrace, Value};
use jni::JNIEnv;
use jni::objects::{JObject, JThrowable, JValue};
use std::collections::BTreeMap;
use std::sync::Arc;

const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
const CONTEXT: &str = "Lnet/minecraft/world/item/context/BlockPlaceContext;";
const PLACE: &str = "getStateForPlacement";
const PLACE_DESCRIPTOR: &str = "(Lnet/minecraft/world/item/context/BlockPlaceContext;)Lnet/minecraft/world/level/block/state/BlockState;";

const LEVEL: &str = "Lnet/minecraft/world/level/Level;";
const POS: &str = "Lnet/minecraft/core/BlockPos;";
const DIRECTION: &str = "Lnet/minecraft/core/Direction;";
const STATE: &str = "Lnet/minecraft/world/level/block/state/BlockState;";
const RANDOM: &str = "Lnet/minecraft/util/RandomSource;";
const SHAPE: &str = "updateShape";
const SHAPE_DESCRIPTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/LevelReader;Lnet/minecraft/world/level/ScheduledTickAccess;Lnet/minecraft/core/BlockPos;Lnet/minecraft/core/Direction;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/util/RandomSource;)Lnet/minecraft/world/level/block/state/BlockState;";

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

/// One shape update, as the game has it when it asks the block. [`reshape`] says who may ask.
#[derive(Clone, Debug)]
pub struct ShapeRequest<'a> {
    /// The block's registry id.
    pub block: &'a str,
    /// The server level's `game/level/<dimension>` value.
    pub level: Value,
    pub pos: [i32; 3],
    /// `pos` plus one step in `direction`.
    pub neighbour_pos: [i32; 3],
    /// From `pos` to the neighbour, horizontal: `enum/net/minecraft/core/Direction/<NAME>`, as
    /// [`BlockPlaceContextData::clicked_face`].
    pub direction: Value,
    /// The event's own state of the block, with every property. The world may not have it yet.
    pub state: ClickedState,
    /// The event's own state of the neighbour, of the same block. The game queued it, so the live
    /// one in `states` can differ. Neither replaces the other.
    pub neighbour: ClickedState,
    /// The live states Java may read, as [`Request::states`].
    pub states: BTreeMap<[i32; 3], ClickedState>,
    /// As [`Request::facade`].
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
    /// `null`: the block is not placed. No `updateShape` may answer it.
    Null,
    /// The mod threw, and nothing Decaf counted or refused is behind it.
    Threw(String),
    /// No exact answer. The reason is in the host's counted calls; `counted` is how many calls
    /// this placement added there (a refusal the bridge logged itself arrives with the next
    /// `Session::hand_over`, and is not in the number). `why` names the first few distinct members
    /// among those calls.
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
    let id = request.block;
    asked(env, id, PLACE, |env, block, before| {
        run_place(env, request, block, before)
    })
}

/// Run the `updateShape` of `request`'s block: what it returned is the block's new state, and
/// nothing is written here. When and where to call it is as for [`place`].
///
/// # Who may call it
///
/// Java gets every argument of the game's call but the last. The game passes the level's live
/// random stream there, and nobody lends it to this call, so the mod gets a placeholder which
/// refuses to be used. The answer is therefore exact only for a method that does not read its
/// random. This function can't see that in a class, so the caller must have proved it: it calls
/// this only for the four `updateShape` overrides of Macaw's Roofs that were read (`BaseRoof`,
/// `Lower`, `Steep`, `SteepRoof`), each by the SHA-256 of its class file, and only for a horizontal
/// neighbour of the same block. On that path they never forward the random either.
///
/// # What is enforced
///
/// * A vertical or unknown direction, a neighbour position that is not one step that way, or a
///   state of another block is refused before any code of the mod runs.
/// * A use of the random is refused in Java, and the update with it, also when the mod caught the
///   refusal. It is counted here. The placeholder guards see the uses listed in
///   docs/hotspot/bridge.md, and with them off (`decaf.placeholders.unguarded`) nothing runs.
///   Storing it or passing it on is no use, and a later use of a stored one is refused but not
///   counted. That is what the caller's proof covers.
/// * Of the level only `getBlockState` is answered, from [`ShapeRequest::states`]. Every other call
///   on it is refused and counted, so no block is written and no tick is scheduled.
///
/// Except for [`Placement::State`] the caller keeps the state it had. A `null` or a throw crashes
/// the game, and neither means air.
pub fn reshape(env: &mut JNIEnv<'_>, request: ShapeRequest<'_>) -> Placement {
    let id = request.block;
    asked(env, id, SHAPE, |env, block, before| {
        run_shape(env, request, block, before)
    })
}

/// Run `method` of the registered block `id` through `run`, and settle what came of it.
fn asked(
    env: &mut JNIEnv<'_>,
    id: &str,
    method: &str,
    run: impl FnOnce(&mut JNIEnv<'_>, Value, Marks) -> End,
) -> Placement {
    let before = match marks() {
        Ok(before) => before,
        Err(why) => return Placement::Refused { why, counted: 0 },
    };
    let block = match bridge::try_with(|state| {
        let block = state.placement_block(id);
        if block.is_some() {
            // [`settled`] takes it. One a panic leaves behind is small, and the next replaces it.
            state.backend.host().start_counted_trace();
        }
        block
    }) {
        Ok(Some(block)) => block,
        Ok(None) => {
            return Placement::NotRun(format!(
                "{id} is no block the pack registered with a Java object"
            ));
        }
        Err(fail) => {
            return Placement::Refused {
                why: format!("bridge session: {fail:?}"),
                counted: 0,
            };
        }
    };
    let end = env
        .with_local_frame(32, |env| {
            Ok::<_, jni::errors::Error>(run(env, block, before))
        })
        // Only the frame's own push or pop fails here.
        .unwrap_or_else(|error| End::Unread(format!("{error}: {}", crate::java_error(env))));
    settled(id, method, end, before)
}

fn run_place(env: &mut JNIEnv<'_>, request: Request<'_>, block: Value, before: Marks) -> End {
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
    let answer = bridge::mod_call(|| {
        env.call_method(
            block.as_obj(),
            PLACE,
            PLACE_DESCRIPTOR,
            &[JValue::Object(context.as_obj())],
        )
    })
    .and_then(|answer| answer.l());
    match answer {
        Ok(state) => read(env, &state),
        Err(error) => threw(env, PLACE, &error, before),
    }
}

fn run_shape(env: &mut JNIEnv<'_>, request: ShapeRequest<'_>, block: Value, before: Marks) -> End {
    if let Some(why) = outside(&request) {
        return End::Unread(why);
    }
    if !guarded(env) {
        return unread(
            env,
            "the placeholder guards its random needs are off".into(),
        );
    }
    let block = match bridge::java_for_or_why(env, block, BLOCK) {
        Ok(block) => block,
        Err(why) => return unread(env, format!("its block object can't cross: {why}")),
    };
    let proofs = proofs(env);
    let direction = request.direction;
    let opened = bridge::try_with_model(|state| {
        state.open_shape(
            request.level,
            request.pos,
            request.neighbour_pos,
            &request.state,
            &request.neighbour,
            request.states,
            request.facade,
            proofs,
        )
    })
    .map_err(|fail| format!("bridge session: {fail:?}"))
    .and_then(|opened| opened);
    let args = match opened {
        Ok(args) => args,
        Err(why) => return End::Unread(why),
    };
    let _running = Running;
    let mut java = Vec::with_capacity(7);
    for (what, value, ty) in [
        ("state", args.state, STATE),
        ("level", args.level, LEVEL),
        ("position", args.pos, POS),
        ("direction", direction, DIRECTION),
        ("neighbour position", args.neighbour_pos, POS),
        ("neighbour state", args.neighbour, STATE),
        ("random", scope::random_argument(), RANDOM),
    ] {
        match bridge::java_for_or_why(env, value, ty) {
            Ok(object) if !object.as_obj().is_null() => java.push(object),
            Ok(_) => return End::Unread(format!("its {what} crossed as null")),
            Err(why) => return unread(env, format!("no {what} to hand it: {why}")),
        }
    }
    let [
        state,
        level,
        pos,
        direction,
        neighbour_pos,
        neighbour,
        random,
    ] = java.as_slice()
    else {
        return End::Unread("its arguments did not all cross".into());
    };
    let answer = bridge::mod_call(|| {
        env.call_method(
            block.as_obj(),
            SHAPE,
            SHAPE_DESCRIPTOR,
            &[
                JValue::Object(state.as_obj()),
                // One object, as in the game: the `LevelReader` is the `ScheduledTickAccess`.
                JValue::Object(level.as_obj()),
                JValue::Object(level.as_obj()),
                JValue::Object(pos.as_obj()),
                JValue::Object(direction.as_obj()),
                JValue::Object(neighbour_pos.as_obj()),
                JValue::Object(neighbour.as_obj()),
                JValue::Object(random.as_obj()),
            ],
        )
    })
    .and_then(|answer| answer.l());
    match answer {
        Ok(state) => read(env, &state),
        Err(error) => threw(env, SHAPE, &error, before),
    }
}

/// Whether mod code was rewritten to refuse the uses of a placeholder that call no method of it.
fn guarded(env: &mut JNIEnv<'_>) -> bool {
    env.get_static_field("decaf/rt/sandbox/Rewrite", "GUARDED", "Z")
        .and_then(|guarded| guarded.z())
        .unwrap_or(false)
}

/// Why `request` is not one [`reshape`] may run, `None` when it is.
fn outside(request: &ShapeRequest<'_>) -> Option<String> {
    let Some(step) = scope::horizontal_step(&request.direction) else {
        return Some(format!(
            "{:?} is no horizontal direction",
            request.direction
        ));
    };
    if scope::moved(request.pos, step) != request.neighbour_pos {
        return Some(format!(
            "the neighbour at {:?} is not one step from {:?} that way",
            request.neighbour_pos, request.pos
        ));
    }
    [
        ("state", &request.state.block),
        ("neighbour", &request.neighbour.block),
    ]
    .into_iter()
    .find(|(_, block)| *block != request.block)
    .map(|(which, block)| format!("its {which} is of {block}"))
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
fn threw(env: &mut JNIEnv<'_>, method: &str, error: &jni::errors::Error, before: Marks) -> End {
    if !env.exception_check().unwrap_or(false) {
        return End::Unread(format!("{method}: {error}"));
    }
    let exception = env.exception_occurred();
    let _ = env.exception_clear();
    let Ok(exception) = exception else {
        return End::Unread(format!("{method}: {error}"));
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
/// its own is counted here, once. So are the uses of [`scope::random_argument`], which the bridge
/// takes for a placeholder's and thinks counted: once for all of this run's.
fn settled(block: &str, method: &str, end: End, before: Marks) -> Placement {
    let read = bridge::try_with(|state| {
        let context = bridge::current_exec_context();
        let refusals: Vec<_> = (before.raised..state.context_refusal_count(context))
            .filter_map(|index| state.context_refusal_at(context, index))
            .collect();
        let trace = state.backend.host().take_counted_trace();
        (refusals, state.unknown_count(), trace)
    });
    let (refusals, after, trace) = match read {
        Ok(read) => read,
        Err(fail) => (
            vec![format!("bridge session: {fail:?}")],
            before.counted,
            CountedTrace::default(),
        ),
    };
    let traced = after.saturating_sub(before.counted);
    let mut counted = traced;
    if refusals.iter().any(|why| uses_random(why)) {
        super::count(format!("{method} of {block}: its random argument was used"));
        counted += 1;
    }
    let refusal = refusals.into_iter().next();
    let only_counted = refusal.is_none() && matches!(end, End::Answer(_));
    match concluded(end, refusal, counted) {
        Err((why, true)) => {
            super::count(format!("{method} of {block}: {why}"));
            Placement::Refused { why, counted: 1 }
        }
        Err((why, false)) => Placement::Refused {
            why: named(why, &trace, traced, only_counted),
            counted,
        },
        Ok(placement) => placement,
    }
}

/// `why` with the members of `trace` it does not name yet, sorted, so the same members read the
/// same in any order. When the `counted` calls are the whole reason (`only_counted`), it also says
/// how many of them the trace does not name.
fn named(why: String, trace: &CountedTrace, counted: usize, only_counted: bool) -> String {
    let unnamed = counted.saturating_sub(trace.named_calls());
    let rest = format!("{unnamed} not named");
    let mut calls: Vec<&str> = trace
        .members()
        .iter()
        .map(String::as_str)
        .filter(|member| !why.contains(*member))
        .collect();
    calls.sort_unstable();
    if only_counted && unnamed > 0 {
        calls.push(&rest);
    }
    if calls.is_empty() {
        return why;
    }
    format!("{why} [counted: {}]", calls.join(", "))
}

/// Whether `refusal` is of a use of [`scope::random_argument`].
fn uses_random(refusal: &str) -> bool {
    refusal.contains(scope::RANDOM_ARGUMENT)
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
    fn a_refusal_names_the_members_that_were_counted() {
        use horizon_native_java::{Host, MethodRef, StdHost};

        let trace = |names: &[&str], tags: usize| {
            let mut host = StdHost::new();
            host.start_counted_trace();
            for name in names {
                let member = MethodRef {
                    owner: "demo/Unknown".into(),
                    name: (*name).into(),
                    descriptor: "()V".into(),
                };
                host.invoke(&member, &[]).unwrap();
            }
            for _ in 0..tags {
                host.note_unknown_game_hook("hotspot: text of a run");
            }
            host.take_counted_trace()
        };
        let why = || "why".to_owned();
        let both = "why [counted: demo/Unknown#a()V, demo/Unknown#b()V]";
        assert_eq!(named(why(), &trace(&["b", "a", "b"], 0), 3, true), both);
        assert_eq!(named(why(), &trace(&["a", "b"], 0), 2, true), both);
        // A tag's text is not repeated, only that it was there.
        assert_eq!(
            named(why(), &trace(&["a"], 1), 2, true),
            "why [counted: demo/Unknown#a()V, 1 not named]"
        );
        assert_eq!(
            named(why(), &trace(&[], 1), 1, true),
            "why [counted: 1 not named]"
        );
        // A reason of its own stays as it is, unless a member is missing from it.
        assert_eq!(named(why(), &trace(&[], 1), 1, false), "why");
        let says = "demo/Unknown#a()V: refused";
        assert_eq!(named(says.into(), &trace(&["a"], 0), 1, false), says);
        assert_eq!(
            named(says.into(), &trace(&["a", "b"], 0), 2, false),
            "demo/Unknown#a()V: refused [counted: demo/Unknown#b()V]"
        );
    }

    fn direction(name: &str) -> Value {
        Value::Ref(Some(format!("enum/net/minecraft/core/Direction/{name}")))
    }

    fn shape() -> ShapeRequest<'static> {
        let roof = ClickedState::parse("demo:roof[facing=east,half=bottom]").unwrap();
        ShapeRequest {
            block: "demo:roof",
            level: Value::Ref(None),
            pos: [3, 64, i32::MIN],
            neighbour_pos: [3, 64, i32::MAX],
            direction: direction("NORTH"),
            state: roof.clone(),
            neighbour: roof,
            states: BTreeMap::new(),
            facade: Arc::default(),
        }
    }

    #[test]
    fn only_a_horizontal_neighbour_of_the_same_block_is_reshaped() {
        // Java's ints wrap.
        assert_eq!(outside(&shape()), None);
        for (name, neighbour_pos) in [("UP", [3, 65, i32::MIN]), ("DOWN", [3, 63, i32::MIN])] {
            let vertical = ShapeRequest {
                direction: direction(name),
                neighbour_pos,
                ..shape()
            };
            assert!(outside(&vertical).unwrap().contains("horizontal"));
        }
        for unknown in [direction("north"), Value::Ref(None), Value::Int(2)] {
            let unknown = ShapeRequest {
                direction: unknown,
                ..shape()
            };
            assert!(outside(&unknown).is_some());
        }
        let apart = ShapeRequest {
            direction: direction("SOUTH"),
            ..shape()
        };
        assert!(outside(&apart).unwrap().contains("one step"));
        let other = ClickedState::parse("demo:other[facing=east,half=bottom]").unwrap();
        let state = ShapeRequest {
            state: other.clone(),
            ..shape()
        };
        assert_eq!(outside(&state).unwrap(), "its state is of demo:other");
        let neighbour = ShapeRequest {
            neighbour: other,
            ..shape()
        };
        assert_eq!(
            outside(&neighbour).unwrap(),
            "its neighbour is of demo:other"
        );
    }

    #[test]
    fn a_use_of_the_random_is_known_by_its_text() {
        assert!(uses_random(&format!(
            "net/minecraft/util/RandomSource#nextInt()I: unknown value from counted host call {} \
             was used",
            scope::RANDOM_ARGUMENT
        )));
        assert!(!uses_random(
            "ifnull: unknown value from counted host call \
             net/minecraft/world/level/Level#getRandom()Lnet/minecraft/util/RandomSource; was used"
        ));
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
