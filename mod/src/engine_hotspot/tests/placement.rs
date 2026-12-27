//! The placement and shape hooks' answers over a mock owner thread: what Java is handed and what the
//! game gets.
//! The JVM's side of the window is `embed::placement`'s own test.
use super::super::placement::Call;
use super::*;
use crate::game_dispatch::StateHandle;
use crate::placement::{self as roofs, Tally, Update};
use embed::placement::Placement;
use mod_api::{BlockPos, BlockState, Direction, LevelHost, LevelSide, PlacementContext};
use runtime::events::{ClickedState, FacadeLevel};
use serde_json::json;
use std::cell::RefCell;

const OVER: &str = "minecraft:overworld";
const ROOF: &str = "mcwroofs:oak_roof";
const PLACED: &str = "mcwroofs:oak_roof[facing=east,half=top,shape=outer_left]";
const AT: [i32; 3] = [1, 64, 3];

/// A level that names each state by its text, with some positions filled and one not loaded.
#[derive(Default)]
struct TextLevel {
    names: RefCell<Vec<&'static str>>,
    blocks: BTreeMap<[i32; 3], &'static str>,
    unloaded: Option<[i32; 3]>,
}

impl TextLevel {
    fn state(&self, name: &str) -> BlockState {
        let mut names = self.names.borrow_mut();
        let at = names
            .iter()
            .position(|known| *known == name)
            .unwrap_or_else(|| {
                names.push(name.to_owned().leak());
                names.len() - 1
            });
        mod_api::__private::block_state_from_ordinal(
            mod_api::__private::parts_installation::block_key(u32::try_from(at).unwrap() + 1),
            0,
        )
    }

    fn name(&self, state: BlockState) -> Option<&'static str> {
        let names = self.names.borrow().clone();
        names.into_iter().find(|name| self.state(name) == state)
    }
}

impl mod_api::LevelRandomHost for TextLevel {}

impl LevelHost for TextLevel {
    fn block_entity_data(&self, _: mod_api::BlockEntityRef) -> Option<mod_api::Compound> {
        None
    }
    fn is_loaded(&self, pos: [i32; 3]) -> bool {
        self.unloaded != Some(pos)
    }
    /// Air where nothing is, an unloaded position included, as Sunrise reads it.
    fn block_state(&self, pos: [i32; 3]) -> Option<BlockState> {
        Some(self.state(self.blocks.get(&pos).copied().unwrap_or("minecraft:air")))
    }
    fn state_string(&self, state: BlockState) -> Option<String> {
        self.name(state).map(str::to_owned)
    }
    fn state_block(&self, state: BlockState) -> Option<&str> {
        self.name(state)?.split('[').next()
    }
    fn state_with_property(&self, state: BlockState, key: &str, value: &str) -> Option<BlockState> {
        if value == "sideways" {
            return None;
        }
        let mut state = ClickedState::parse(self.name(state)?)?;
        state.properties.insert(key.to_owned(), value.to_owned());
        let listed: Vec<String> = (state.properties.iter())
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        Some(self.state(&format!("{}[{}]", state.block, listed.join(","))))
    }
}

/// What the owner thread was handed with a placement or a shape update.
#[derive(Debug)]
struct Asked {
    block: String,
    pos: [i32; 3],
    level: String,
    states: BTreeMap<[i32; 3], ClickedState>,
    /// An update's own: its state, the neighbour's state and position, and the direction.
    update: Option<(ClickedState, ClickedState, [i32; 3], String)>,
}

/// A started pack whose owner thread answers each call with the next of `answers`.
fn pack(file: &str, answers: Vec<Placement>) -> (State, Arc<Mutex<Vec<Asked>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let mut answers = answers.into_iter();
    install_mock_observed(Vec::new(), usize::MAX, false, false, move |fire| {
        let Some(job) = fire.placement.take() else {
            return;
        };
        let (pos, level, states, update) = match job.call {
            Call::Place { context, states } => (context.clicked_pos, context.level, states, None),
            Call::Reshape(asked) => {
                let runtime::Value::Ref(Some(direction)) = &asked.direction else {
                    panic!("the direction is an enum constant")
                };
                let own = (
                    asked.state,
                    asked.neighbour,
                    asked.neighbour_pos,
                    direction.to_string(),
                );
                (asked.pos, asked.level, asked.states, Some(own))
            }
        };
        let runtime::Value::Host(level) = &level else {
            panic!("the level is a handle")
        };
        seen.lock().unwrap().push(Asked {
            block: job.block.clone(),
            pos,
            level: level.key().to_owned(),
            states,
            update,
        });
        if let Some(answer) = answers.next() {
            job.reply.send(answer).unwrap();
        }
    });
    let mut jar = pack_jar(file, Vec::new());
    jar.row.placement = Some(Tally::of([ROOF]));
    let state = State {
        jars: vec![jar],
        levels: vec![FacadeLevel {
            id: OVER.to_owned(),
            game_time: 0,
            day_time: 0,
            world_border: None,
        }],
        ..State::default()
    };
    (state, asked)
}

fn click() -> PlacementContext {
    PlacementContext::new(BlockPos::new(AT[0], AT[1], AT[2]), Direction::Up, None)
}

fn place(
    state: &mut State,
    level: LevelSide<'_>,
    current: BlockState,
) -> Option<Option<BlockState>> {
    let at = roofs::covering(state, &level, current).expect("a bound block");
    roofs::answer(state, at, level, OVER, current, &click())
}

/// The mod's real `Hooks::register` for a pack on HotSpot: the part goes on the bound roofs that a
/// package of this game declares, and no other part of this mod goes on any of the pack's blocks.
#[test]
fn only_the_bound_roofs_of_a_declared_package_get_the_part() {
    use mod_api::{HookId, ModEntry, PackageInfo, PackageKind, Side};
    let _serial = serial();
    let package = |id: &str, kind: PackageKind| {
        PackageInfo::new(
            id.to_owned(),
            "1".to_owned(),
            kind,
            Side::Both,
            vec![id.to_owned()],
            vec![],
        )
    };
    let register = |content: &str| {
        let mut jar = pack_jar("roof-parts.jar", Vec::new());
        jar.row.placement = Some(Tally::of([ROOF, "undeclared:roof"]));
        let java = crate::HorizonJava::default();
        let state = Arc::clone(&java.state);
        *state.lock().unwrap() = State {
            jars: vec![jar],
            loaded: true,
            ..State::default()
        };
        let mods: mod_api::Mods =
            vec![ModEntry::new(crate::content::MOD_ID, Box::new(java))].into();
        let packages = vec![
            package(crate::content::MOD_ID, PackageKind::Code),
            package(content, PackageKind::Content),
        ];
        let requested =
            |id: &str| mod_api::__private::parts_installation::requested_block_key(id).is_some();
        let installed = mod_api::__private::with_test_package_inventory(packages, || {
            mod_api::testing::with_mods(mods.clone(), || {
                mod_api::__private::part_tests::install_parts_fixture(&mods)
                    .expect("install the parts");
                (
                    mod_api::__private::has_part_hook(HookId::StateForPlacement),
                    mod_api::__private::has_part_hook(HookId::UpdateShape),
                    mod_api::__private::has_part_hook(HookId::UseWithoutItem),
                    requested(ROOF),
                    requested("undeclared:roof"),
                )
            })
        });
        let report = state.lock().unwrap().jars[0].row.json()["placement"].clone();
        assert_eq!(report["shape"]["attached"], report["attached"]);
        (installed, report["attached"].clone())
    };
    assert_eq!(
        register("mcwroofs"),
        ((true, true, false, true, false), 1.into())
    );
    assert_eq!(
        register("other"),
        ((false, false, false, false, false), 0.into())
    );
    not_interpreted().remove("roof-parts.jar");
}

fn finish(file: &str) {
    shutdown();
    not_interpreted().remove(file);
}

#[test]
fn a_roof_gets_the_state_java_returned_from_the_states_around_it() {
    let _serial = serial();
    let answer = Placement::State(ClickedState::parse(PLACED).unwrap());
    let (mut state, asked) = pack("roof-answer.jar", vec![answer.clone(), answer]);
    let beside = "mcwroofs:birch_roof[facing=north,half=top,shape=straight]";
    let level = TextLevel {
        blocks: [([2, 64, 3], beside), ([1, 63, 3], "minecraft:stone")].into(),
        unloaded: Some([1, 64, 2]),
        ..TextLevel::default()
    };
    let current = level.state("mcwroofs:oak_roof[facing=north,half=bottom,shape=straight]");
    // Both sides of an integrated game ask, and get the same answer.
    for side in [LevelSide::Client(&level), LevelSide::Server(&level)] {
        assert_eq!(
            place(&mut state, side, current),
            Some(Some(level.state(PLACED)))
        );
    }
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert_eq!((asked[0].block.as_str(), asked[0].pos), (ROOF, AT));
        assert_eq!(asked[0].level, "game/level/minecraft:overworld");
        // The unloaded neighbour is not called air: it is left out.
        let air = ClickedState::parse("minecraft:air").unwrap();
        assert_eq!(
            asked[0].states,
            BTreeMap::from([
                ([2, 64, 3], ClickedState::parse(beside).unwrap()),
                ([1, 64, 4], air.clone()),
                ([0, 64, 3], air),
            ])
        );
    }
    let report = state.jars[0].row.json();
    assert_eq!(report["placement"]["answered"], 2);
    assert_eq!(report["placement"]["refused"], 0);
    assert_eq!(report["placement"]["states"][PLACED], 2);
    // Every other block keeps the interpreter's path, a door and an unbound roof included.
    for other in ["minecraft:oak_door", "mcwdoors:oak_door", "mcwroofs:gutter"] {
        let other = level.state(other);
        assert_eq!(
            roofs::covering(&state, &LevelSide::Server(&level), other),
            None
        );
    }
    finish("roof-answer.jar");
}

#[test]
fn null_and_a_throw_refuse_the_placement_and_no_answer_is_counted_and_unclaimed() {
    let _serial = serial();
    let sideways = "mcwroofs:oak_roof[facing=sideways,half=top,shape=straight]";
    let (mut state, asked) = pack(
        "roof-refusal.jar",
        vec![
            Placement::Null,
            Placement::Threw("demo.Oops".into()),
            Placement::Refused {
                why: "a gap".into(),
                counted: 1,
            },
            Placement::State(ClickedState::parse(sideways).unwrap()),
        ],
    );
    let level = TextLevel::default();
    let current = level.state("mcwroofs:oak_roof[facing=north,half=bottom,shape=straight]");
    let mut ask = || place(&mut state, LevelSide::Server(&level), current);
    assert_eq!(ask(), Some(None), "null");
    assert_eq!(ask(), Some(None), "a throw");
    assert_eq!(ask(), None, "a refusal");
    assert_eq!(ask(), None, "a state the game does not have");
    assert_eq!(ask(), None, "a window without an answer");
    let report = state.jars[0].row.json();
    let placement = &report["placement"];
    for (what, count) in [("null", 1), ("threw", 1), ("refused", 3), ("answered", 0)] {
        assert_eq!(placement[what], count, "{what}");
    }
    assert_eq!(placement["reasons"]["a gap"], 1);
    assert_eq!(asked.lock().unwrap().len(), 5);

    // A guest's client has no server level here: it asks nothing and counts nothing.
    let counted_before = state.jars[0].host.unknown_host_call_count();
    state.levels.clear();
    assert_eq!(place(&mut state, LevelSide::Client(&level), current), None);
    assert_eq!(asked.lock().unwrap().len(), 5);
    assert_eq!(state.jars[0].host.unknown_host_call_count(), counted_before);
    assert_eq!(state.jars[0].row.json()["placement"]["left_to_server"], 1);

    // After the JVM stopped a placement is unclaimed and counted, never run elsewhere.
    finish("roof-refusal.jar");
    assert_eq!(place(&mut state, LevelSide::Server(&level), current), None);
    let key = "bridge: hotspot: placement not answered";
    assert_eq!(counted(&state.jars[0].host, key), 1);
    assert_eq!(state.jars[0].row.json()["placement"]["reasons"][STOPPED], 1);
}

const STRAIGHT: &str = "mcwroofs:oak_roof[facing=north,half=bottom,shape=straight]";
const CORNER: &str = "mcwroofs:oak_roof[facing=north,half=bottom,shape=outer_left]";
const TURNED: &str = "mcwroofs:oak_roof[facing=west,half=bottom,shape=straight]";
const UNSHAPED: &str = "bridge: hotspot: shape update not answered";

/// [`pack`] as the shape part holds it.
fn shaped(file: &str, answers: Vec<Placement>) -> (crate::HorizonJava, Arc<Mutex<Vec<Asked>>>) {
    let (state, asked) = pack(file, answers);
    let java = crate::HorizonJava::default();
    *java.lock() = state;
    (java, asked)
}

/// An update of the roof at [`AT`] from its northern neighbour.
fn update(level: &TextLevel, state: &str, neighbour: &str) -> Update<'static> {
    Update {
        dimension: OVER,
        pos: AT,
        state: level.state(state),
        direction: Direction::North,
        neighbour_pos: [1, 64, 2],
        neighbour: level.state(neighbour),
    }
}

/// The hook's answer, by the state's name, with `missed` taken as the part took it at its start.
fn reshape(
    java: &crate::HorizonJava,
    missed: &roofs::Missed,
    level: &TextLevel,
    update: &Update<'_>,
) -> Option<&'static str> {
    let wait = Duration::from_millis(5);
    roofs::reshape(&StateHandle::new(java), missed, wait, level, update)
        .map(|state| level.name(state).expect("a state of the level"))
}

fn missed(java: &crate::HorizonJava) -> Arc<roofs::Missed> {
    java.lock().jars[0].row.placement.as_ref().unwrap().missed()
}

/// The shape report, and that its outcomes add up to what was asked.
fn shape_report(java: &crate::HorizonJava) -> serde_json::Value {
    let mut state = java.lock();
    state.sync_counted();
    let report = state.jars[0].row.json()["placement"]["shape"].clone();
    let count = |what: &str| report[what].as_u64().unwrap();
    let ended = ["changed", "unchanged", "null", "threw", "refused"].map(count);
    assert_eq!(ended.iter().sum::<u64>(), count("asked"), "{report}");
    report
}

/// What the reviewed Java hands up to `BlockBehaviour` never reaches the JVM, nor the mod's lock.
#[test]
fn an_update_the_roof_does_not_answer_is_left_before_any_lock() {
    let _serial = serial();
    let (java, asked) = shaped("shape-gate.jar", Vec::new());
    let missed = missed(&java);
    let level = TextLevel::default();
    let held = java.lock();
    for direction in [Direction::Up, Direction::Down] {
        let vertical = Update {
            direction,
            ..update(&level, STRAIGHT, TURNED)
        };
        assert_eq!(reshape(&java, &missed, &level, &vertical), None);
    }
    for other in [
        "minecraft:air",
        "mcwroofs:birch_roof[facing=west,half=bottom,shape=straight]",
    ] {
        let other = update(&level, STRAIGHT, other);
        assert_eq!(reshape(&java, &missed, &level, &other), None);
    }
    drop(held);
    assert!(asked.lock().unwrap().is_empty());
    let report = shape_report(&java);
    assert_eq!(report["asked"], 0);
    assert_eq!(java.lock().jars[0].host.unknown_host_call_count(), 0);
    finish("shape-gate.jar");
}

/// Java gets the hook's two states, not the world's, with the live sides that are loaded beside
/// them; the game gets the shape Java chose, and the report says for which state.
#[test]
fn a_same_block_neighbour_gives_the_roof_the_shape_java_chose() {
    let _serial = serial();
    let answer = |text: &str| Placement::State(ClickedState::parse(text).unwrap());
    let (java, asked) = shaped(
        "shape-answer.jar",
        vec![answer(CORNER), answer(STRAIGHT), answer(CORNER)],
    );
    let missed = missed(&java);
    // The world holds another state at each of the two positions than the hook tells.
    let live = "mcwroofs:oak_roof[facing=east,half=bottom,shape=straight]";
    let level = TextLevel {
        blocks: [(AT, "minecraft:stone"), ([1, 64, 2], live)].into(),
        unloaded: Some([0, 64, 3]),
        ..TextLevel::default()
    };
    let straight = update(&level, STRAIGHT, TURNED);
    assert_eq!(reshape(&java, &missed, &level, &straight), Some(CORNER));
    assert_eq!(reshape(&java, &missed, &level, &straight), Some(STRAIGHT));
    let elsewhere = Update {
        pos: [5, 64, 3],
        neighbour_pos: [5, 64, 2],
        ..straight
    };
    assert_eq!(reshape(&java, &missed, &level, &elsewhere), Some(CORNER));
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 3);
        assert_eq!((asked[0].block.as_str(), asked[0].pos), (ROOF, AT));
        assert_eq!(asked[0].level, "game/level/minecraft:overworld");
        let parsed = |text: &str| ClickedState::parse(text).unwrap();
        assert_eq!(
            asked[0].update,
            Some((
                parsed(STRAIGHT),
                parsed(TURNED),
                [1, 64, 2],
                "enum/net/minecraft/core/Direction/NORTH".to_owned()
            ))
        );
        assert_eq!(
            asked[0].states,
            BTreeMap::from([
                ([1, 64, 2], parsed(live)),
                ([2, 64, 3], parsed("minecraft:air")),
                ([1, 64, 4], parsed("minecraft:air")),
            ])
        );
    }
    let report = shape_report(&java);
    for (what, count) in [
        ("asked", 3),
        ("changed", 2),
        ("unchanged", 1),
        ("refused", 0),
    ] {
        assert_eq!(report[what], count, "{what}");
    }
    let case = |outcome: &str, became: &str, count: usize, last: [i32; 3]| {
        json!({
            "state": STRAIGHT,
            "direction": "north",
            "neighbour": TURNED,
            "outcome": outcome,
            "became": became,
            "count": count,
            "first": { "dimension": OVER, "pos": AT },
            "last": { "dimension": OVER, "pos": last },
        })
    };
    assert_eq!(
        report["cases"],
        json!([
            case("changed", CORNER, 2, [5, 64, 3]),
            case("unchanged", STRAIGHT, 1, AT),
        ])
    );
    // Placement has its own numbers.
    assert_eq!(java.lock().jars[0].row.json()["placement"]["answered"], 0);
    finish("shape-answer.jar");
}

#[test]
fn an_update_without_an_exact_answer_keeps_the_roof_and_is_counted() {
    let _serial = serial();
    let answer = |text: &str| Placement::State(ClickedState::parse(text).unwrap());
    let (java, asked) = shaped(
        "shape-refusal.jar",
        vec![
            Placement::Null,
            Placement::Threw("demo.Oops".into()),
            Placement::Refused {
                why: "a gap".into(),
                counted: 1,
            },
            // The shape alone may change, to one the game has, of this block.
            answer("mcwroofs:oak_roof[facing=west,half=bottom,shape=outer_left]"),
            answer("mcwroofs:oak_roof[facing=north,half=top,shape=outer_left]"),
            answer("mcwroofs:oak_roof[facing=north,half=bottom,shape=sideways]"),
            answer("minecraft:air"),
            Placement::VanillaDefault("minecraft:air".into()),
            Placement::NotRun("no such block".into()),
            // A placement straight after all that is answered as ever.
            answer(PLACED),
        ],
    );
    let missed = missed(&java);
    let level = TextLevel::default();
    let straight = update(&level, STRAIGHT, TURNED);
    for at in 0..9 {
        let kept = reshape(&java, &missed, &level, &straight);
        assert_eq!(kept, Some(STRAIGHT), "answer {at}");
    }
    assert_eq!(
        place(&mut java.lock(), LevelSide::Server(&level), straight.state),
        Some(Some(level.state(PLACED)))
    );
    // A window without an answer.
    assert_eq!(reshape(&java, &missed, &level, &straight), Some(STRAIGHT));
    assert_eq!(asked.lock().unwrap().len(), 11);
    let report = shape_report(&java);
    for (what, count) in [("asked", 10), ("null", 1), ("threw", 1), ("refused", 8)] {
        assert_eq!(report[what], count, "{what}");
    }
    assert_eq!(report["reasons"]["a gap"], 1);
    assert_eq!(report["reasons"]["threw: demo.Oops"], 1);
    assert_eq!(report["reasons"]["Java returned null"], 1);
    for case in report["cases"].as_array().unwrap() {
        assert_eq!(case["became"], STRAIGHT, "{case}");
    }
    // The mock's window counts a call of its own, as the bridge does for a refusal: no second one.
    assert_eq!(counted(&java.lock().jars[0].host, UNSHAPED), 0);

    // After the JVM stopped nothing else counts it.
    finish("shape-refusal.jar");
    assert_eq!(reshape(&java, &missed, &level, &straight), Some(STRAIGHT));
    assert_eq!(counted(&java.lock().jars[0].host, UNSHAPED), 1);
    assert_eq!(shape_report(&java)["reasons"][STOPPED], 1);
}

/// An update inside this mod's own hold, or while another thread keeps the state, ends: it keeps the
/// roof, asks no Java, and is in the report and the host's counts once someone has the state.
#[test]
fn an_update_that_cannot_have_the_state_keeps_the_roof_and_is_counted_later() {
    let _serial = serial();
    let answer = Placement::State(ClickedState::parse(CORNER).unwrap());
    let (java, asked) = shaped("shape-held.jar", vec![answer]);
    let missed = missed(&java);
    let level = TextLevel::default();
    let straight = update(&level, STRAIGHT, TURNED);
    {
        let _held = java.lock();
        for _ in 0..2 {
            let kept = reshape(&java, &missed, &level, &straight);
            assert_eq!(kept, Some(STRAIGHT));
        }
    }
    std::thread::scope(|scope| {
        let (locked, is_locked) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let java = &java;
        scope.spawn(move || {
            let _held = java.lock();
            locked.send(()).unwrap();
            let _ = released.recv();
        });
        is_locked.recv().unwrap();
        let kept = reshape(java, &missed, &level, &straight);
        drop(release);
        assert_eq!(kept, Some(STRAIGHT));
    });
    assert!(asked.lock().unwrap().is_empty());
    let report = shape_report(&java);
    assert_eq!(report["asked"], 3);
    assert_eq!(report["refused"], 3);
    let mut reasons: Vec<_> = (report["reasons"].as_object().unwrap().values())
        .map(|count| count.as_u64().unwrap())
        .collect();
    reasons.sort_unstable();
    assert_eq!(reasons, [1, 2]);
    {
        let state = java.lock();
        assert_eq!(counted(&state.jars[0].host, UNSHAPED), 3);
        assert_eq!(state.jars[0].row.counted_since_start[UNSHAPED], 3);
        assert_eq!(state.jars[0].row.callback_unknown_host_calls, 3);
    }
    // Counted once, and the next update runs.
    assert_eq!(reshape(&java, &missed, &level, &straight), Some(CORNER));
    let report = shape_report(&java);
    assert_eq!(report["asked"], 4);
    assert_eq!(report["changed"], 1);
    assert_eq!(counted(&java.lock().jars[0].host, UNSHAPED), 3);
    finish("shape-held.jar");
}
