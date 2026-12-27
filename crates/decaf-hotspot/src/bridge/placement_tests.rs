//! The answers of one placement, without a JVM: the bridge's own rules and dispatch on host values.
use super::*;
use crate::facts::Facts;
use horizon_native_java::{Placer, StdHost};

const FACE: usize = 0;
const POS: usize = 1;
const CLICK: usize = 2;
const LOOK: usize = 3;
const RELATIVE: usize = 4;
const ABOVE: usize = 5;
const Y: usize = 6;
const STATE: usize = 7;

fn state(host: StdHost) -> State {
    let spec = |kind, owner: &str, name: &str, descriptor: &str| RouteSpec {
        kind,
        member: MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        },
    };
    use RouteKind::{InstanceField, Virtual};
    let mut state = State::new(host, Facts::default())
        .with_routes([
            spec(
                Virtual,
                PLACE_CONTEXT,
                "getClickedFace",
                "()Lnet/minecraft/core/Direction;",
            ),
            spec(
                Virtual,
                PLACE_CONTEXT,
                "getClickedPos",
                "()Lnet/minecraft/core/BlockPos;",
            ),
            spec(
                Virtual,
                PLACE_CONTEXT,
                "getClickLocation",
                "()Lnet/minecraft/world/phys/Vec3;",
            ),
            spec(
                Virtual,
                PLACE_CONTEXT,
                "getHorizontalDirection",
                "()Lnet/minecraft/core/Direction;",
            ),
            spec(
                Virtual,
                BLOCK_POS,
                "relative",
                "(Lnet/minecraft/core/Direction;)Lnet/minecraft/core/BlockPos;",
            ),
            spec(
                Virtual,
                BLOCK_POS,
                "above",
                "()Lnet/minecraft/core/BlockPos;",
            ),
            spec(InstanceField, VEC3, "y", "D"),
            spec(
                Virtual,
                "net/minecraft/world/level/Level",
                "getBlockState",
                "(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/state/BlockState;",
            ),
        ])
        .unwrap();
    state.ensure_models_bound().unwrap();
    state
}

fn direction(name: &str) -> Value {
    Value::Ref(Some(format!("{DIRECTION_VALUE}{name}")))
}

fn level() -> Value {
    Value::Host(HostRef::new(
        HostKind::GameLevel,
        "game/level/minecraft:overworld",
    ))
}

fn data() -> BlockPlaceContextData {
    BlockPlaceContextData {
        clicked_pos: [3, 64, i32::MIN],
        clicked_face: direction("EAST"),
        click_location: [3.0, 64.75, 0.5],
        inside: false,
        replacing_clicked_on_block: false,
        can_place: true,
        placer: Placer::Player {
            player: Value::Ref(None),
            yaw: 90.0,
            pitch: 0.0,
            rotation: None,
            secondary_use: false,
        },
        item_in_hand: Value::Ref(None),
        level: level(),
    }
}

fn open(state: &mut State, carpet_idle: bool) -> Result<Value, String> {
    let known = ClickedState::parse("minecraft:oak_log[axis=y]").unwrap();
    state.open_placement(
        data(),
        BTreeMap::from([([4, 64, i32::MIN], known)]),
        Arc::default(),
        Proofs {
            pinned: BTreeSet::new(),
            carpet_idle,
        },
    )
}

/// The call as `boxed_route_answer` makes it, less the JVM.
fn call(state: &mut State, id: usize, receiver: &Value, args: &[Value]) -> Result<Value, Fail> {
    let route = Arc::clone(state.route(id as i32)?);
    let ask = state
        .placement
        .as_ref()
        .and_then(|open| open.ask(&route, receiver));
    if let Some(ask) = ask
        && let Some(answer) = state.placement_value(&route, receiver, ask, args)?
    {
        return Ok(answer);
    }
    state.backend.dispatch(&route, Some(receiver), args, &[])
}

#[test]
fn the_click_and_its_neighbours_are_exact() {
    let mut state = state(StdHost::new());
    let before = state.unknown_count();
    let context = open(&mut state, true).unwrap();
    assert_eq!(
        call(&mut state, FACE, &context, &[]).unwrap(),
        direction("EAST")
    );
    assert_eq!(
        call(&mut state, LOOK, &context, &[]).unwrap(),
        direction("WEST")
    );
    let click = call(&mut state, CLICK, &context, &[]).unwrap();
    assert_eq!(
        call(&mut state, Y, &click, &[]).unwrap(),
        Value::Float(64.75)
    );

    let pos = call(&mut state, POS, &context, &[]).unwrap();
    assert_eq!(pos_of(&pos), Some([3, 64, i32::MIN]));
    let again = call(&mut state, POS, &context, &[]).unwrap();
    assert!(same(&pos, &again), "one object per context");
    // Java's ints wrap.
    let north = call(&mut state, RELATIVE, &pos, &[direction("NORTH")]).unwrap();
    assert_eq!(pos_of(&north), Some([3, 64, i32::MAX]));
    let above = call(&mut state, ABOVE, &north, &[]).unwrap();
    assert_eq!(pos_of(&above), Some([3, 65, i32::MAX]));
    let back = call(&mut state, RELATIVE, &north, &[direction("SOUTH")]).unwrap();
    assert_eq!(pos_of(&back), pos_of(&pos));
    assert!(!same(&back, &pos), "`relative` makes a new position");
    assert_eq!(state.unknown_count(), before);
    state.close_placement();
}

#[test]
fn a_state_is_the_callers_or_counted() {
    let mut state = state(StdHost::new());
    let context = open(&mut state, true).unwrap();
    let pos = call(&mut state, POS, &context, &[]).unwrap();
    let east = call(&mut state, RELATIVE, &pos, &[direction("EAST")]).unwrap();
    let before = state.unknown_count();
    let log = call(&mut state, STATE, &level(), &[east]).unwrap();
    assert_eq!(state.unknown_count(), before);
    assert_eq!(
        state.placed_state(&log),
        Some(Placed::State(
            ClickedState::parse("minecraft:oak_log[axis=y]").unwrap()
        ))
    );
    assert!(!state.backend.host().holds_clicked_state());

    let west = call(&mut state, RELATIVE, &pos, &[direction("WEST")]).unwrap();
    assert_eq!(
        state.unknown_count(),
        before,
        "asking for it is what counts"
    );
    // Refused to Java, which the bridge counts as it throws, or counted by the host.
    let read = call(&mut state, STATE, &level(), &[west]);
    assert!(read.is_err() || state.unknown_count() > before, "{read:?}");
    state.close_placement();
}

#[test]
fn a_placement_ends_with_its_context() {
    let mut state = state(StdHost::new());
    let context = open(&mut state, true).unwrap();
    assert!(open(&mut state, true).is_err(), "placements do not nest");
    assert_eq!(state.backend.host().block_place_context_count(), 1);
    state.close_placement();
    assert_eq!(state.backend.host().block_place_context_count(), 0);
    let before = state.unknown_count();
    // Counted. Whether Java then gets a placeholder is the dispatch's rule.
    let _ = call(&mut state, FACE, &context, &[]);
    assert_eq!(state.unknown_count(), before + 1);
    // The next one is another context.
    assert!(!same(&open(&mut state, true).unwrap(), &context));
}

#[test]
fn a_stopped_server_places_nothing() {
    let mut state = state(StdHost::new());
    state.server_stopped = true;
    assert!(open(&mut state, true).is_err());
    assert_eq!(state.backend.host().block_place_context_count(), 0);
}

#[test]
fn an_unproved_mixin_selection_or_carpet_rule_counts() {
    let mut ruled = state(StdHost::new());
    let context = open(&mut ruled, false).unwrap();
    let before = ruled.unknown_count();
    assert!(call(&mut ruled, FACE, &context, &[]).is_ok());
    assert!(matches!(
        call(&mut ruled, LOOK, &context, &[]),
        Err(Fail::Counted)
    ));
    assert_eq!(ruled.unknown_count(), before + 1);

    let mut pending = state(StdHost::new());
    pending
        .backend
        .host()
        .install_game_mixins(GameMixins::Pending);
    let context = open(&mut pending, true).unwrap();
    for id in [FACE, POS, CLICK, LOOK] {
        let before = pending.unknown_count();
        assert!(matches!(
            call(&mut pending, id, &context, &[]),
            Err(Fail::Counted)
        ));
        assert_eq!(pending.unknown_count(), before + 1);
    }
}

#[test]
fn only_exact_states_are_read() {
    let mut state = state(StdHost::new());
    let mut read = |key: &str| {
        state.placed_state(&Value::Host(HostRef::new(
            HostKind::GameRegistryObject,
            key,
        )))
    };
    assert_eq!(
        read("game/default-block-state/minecraft:stone"),
        Some(Placed::VanillaDefault("minecraft:stone".into()))
    );
    // A bare world state says nothing about its properties.
    assert_eq!(read("game/block-state/minecraft:oak_log"), None);
    assert_eq!(read("game/block/minecraft:stone"), None);
    assert_eq!(state.placed_state(&Value::Ref(None)), None);
}

#[test]
fn only_a_plain_selector_names_another_method() {
    for raw in [
        "<init>*",
        "Lnet/minecraft/world/level/Level;setBlock(Lnet/minecraft/core/BlockPos;)Z",
        "tick()V",
    ] {
        assert!(names_other(raw, GET_STATE), "{raw}");
    }
    for raw in [
        "getBlockState(Lnet/minecraft/core/BlockPos;)V",
        "Lnet/minecraft/world/level/Level;getBlockState(I)V",
        "get*",
        "getBlock*(I)V",
        "/^tick$/",
        "/tick(A|B)/",
        "tick",
        "",
    ] {
        assert!(!names_other(raw, GET_STATE), "{raw}");
    }
}

#[test]
fn every_pin_is_one_sha256() {
    let names: BTreeSet<_> = PINS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names.len(), PINS.len());
    for (name, digest) in PINS {
        assert!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{name}"
        );
    }
}
