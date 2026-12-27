//! The placement hook's answer over a mock owner thread: what Java is handed and what the game gets.
//! The JVM's side of the window is `embed::placement`'s own test.
use super::*;
use crate::placement::{self as roofs, Tally};
use embed::placement::Placement;
use mod_api::{BlockPos, BlockState, Direction, LevelHost, LevelSide, PlacementContext};
use runtime::events::{ClickedState, FacadeLevel};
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

/// What the owner thread was handed with a placement.
#[derive(Debug)]
struct Asked {
    block: String,
    pos: [i32; 3],
    level: String,
    states: BTreeMap<[i32; 3], ClickedState>,
}

/// A started pack whose owner thread answers each placement with the next of `answers`.
fn pack(file: &str, answers: Vec<Placement>) -> (State, Arc<Mutex<Vec<Asked>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let mut answers = answers.into_iter();
    install_mock_observed(Vec::new(), usize::MAX, false, false, move |fire| {
        let Some(job) = fire.placement.take() else {
            return;
        };
        let runtime::Value::Host(level) = &job.context.level else {
            panic!("the level is a handle")
        };
        seen.lock().unwrap().push(Asked {
            block: job.block.clone(),
            pos: job.context.clicked_pos,
            level: level.key().to_owned(),
            states: job.states.clone(),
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
                    mod_api::__private::has_part_hook(HookId::UseWithoutItem),
                    requested(ROOF),
                    requested("undeclared:roof"),
                )
            })
        });
        let attached = state.lock().unwrap().jars[0].row.json()["placement"]["attached"].clone();
        (installed, attached)
    };
    assert_eq!(register("mcwroofs"), ((true, false, true, false), 1.into()));
    assert_eq!(register("other"), ((false, false, false, false), 0.into()));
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
