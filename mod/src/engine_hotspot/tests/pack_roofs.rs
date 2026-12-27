//! A real embedded client with the release pack. Only the blocks around the click are fixtures.
//! This tests the owner thread, the mod and the bridge. It cannot test the game's world updates.
use super::super::placement::{Reshape, States, place, reshape};
use super::*;
use crate::runtime::events::{ClickedState, EventFacade, FacadeLevel, ServerLevels};
use crate::runtime::{BlockPlaceContextData, HostKind, HostRef, Placer, Value};
use embed::placement::Placement;
use mod_api::Direction;
use std::collections::BTreeMap;

const ROOF: &str = "mcwroofs:oak_planks_roof";
const OVERWORLD: &str = "minecraft:overworld";
const POS: [i32; 3] = [1, 64, 3];
const FRONT: [i32; 3] = [1, 64, 2];

fn named(facing: &str, shape: &str) -> ClickedState {
    ClickedState::parse(&format!(
        "{ROOF}[facing={facing},half=bottom,shape={shape}]"
    ))
    .unwrap()
}

fn nearby() -> States {
    let mut states = States::new();
    for x in -1..=3 {
        for z in 1..=5 {
            states.insert([x, 64, z], ClickedState::parse("minecraft:air").unwrap());
        }
    }
    states
}

fn measured(
    jar: &mut LoadedJar,
    name: &str,
    call: impl FnOnce(&mut LoadedJar) -> Placement,
) -> (Placement, usize) {
    let before: BTreeMap<_, _> = jar.host.unknown_host_calls().into_iter().collect();
    let answer = call(jar);
    let mut total = 0;
    for (key, n) in jar.host.unknown_host_calls() {
        let delta = n.saturating_sub(before.get(&key).copied().unwrap_or(0));
        if delta != 0 {
            total += delta;
            eprintln!("{name} counted {delta} {key}");
        }
    }
    eprintln!("{name} returned {answer:?}");
    (answer, total)
}

#[test]
#[ignore = "requires the pinned 198 jars and a fresh embedded HotSpot client"]
fn the_packs_roof_places_and_updates_on_the_owner_thread() {
    let mut state = start_configured_pack();
    assert_eq!(state.jars.len() + state.pack_members.len(), 198);
    assert!(state.refused.is_empty());
    let jar = &mut state.jars[0];
    eprintln!(
        "Returned {} entrypoints with {} reported failures across all phases",
        jar.stages_ran,
        jar.failures.len()
    );
    if client_tasks_waiting() {
        client_tick_begins();
        client_tick(jar);
    }
    server_boundary(jar, embed::ServerBoundary::Start { dedicated: false });
    let levels = Arc::new(ServerLevels {
        epoch: 1,
        ordered: [OVERWORLD, "minecraft:the_nether", "minecraft:the_end"]
            .map(|id| (id.to_owned(), 0))
            .into(),
    });
    server_boundary(jar, embed::ServerBoundary::Levels(Some(levels)));
    let facade = Arc::new(EventFacade {
        dedicated: false,
        levels: vec![FacadeLevel {
            id: OVERWORLD.into(),
            ..FacadeLevel::default()
        }],
        ..EventFacade::default()
    });
    let level = Value::Host(HostRef::new(
        HostKind::GameLevel,
        format!("game/level/{OVERWORLD}"),
    ));
    let context = BlockPlaceContextData {
        clicked_pos: POS,
        clicked_face: crate::placement_direction(Direction::Up),
        click_location: [1.5, 64.0, 3.5],
        inside: false,
        replacing_clicked_on_block: false,
        can_place: true,
        placer: Placer::Player {
            player: Value::Host(HostRef::new(HostKind::GameEntity, "placement/player")),
            yaw: 180.0,
            pitch: 0.0,
            rotation: None,
            secondary_use: false,
        },
        item_in_hand: Value::Host(HostRef::new(HostKind::ItemStack, "placement/item/roof")),
        level: level.clone(),
    };
    let straight = named("north", "straight");
    let corner = named("north", "outer_left");
    let west = named("west", "straight");
    let mut states = nearby();
    let plain = measured(jar, "place alone", |j| {
        place(j, ROOF, context.clone(), states.clone(), facade.clone())
    });
    states.insert(FRONT, west.clone());
    let with_neighbour = measured(jar, "place beside roof", |j| {
        place(j, ROOF, context, states.clone(), facade.clone())
    });
    states.insert(POS, straight.clone());
    let update = measured(jar, "reshape", |j| {
        reshape(
            j,
            ROOF,
            Reshape {
                level,
                pos: POS,
                neighbour_pos: FRONT,
                direction: crate::placement_direction(Direction::North),
                state: straight.clone(),
                neighbour: west,
                states,
            },
            facade,
        )
    });
    shutdown();
    assert_eq!(plain, (Placement::State(straight), 0));
    assert_eq!(with_neighbour, (Placement::State(corner.clone()), 0));
    assert_eq!(update, (Placement::State(corner), 0));
}
