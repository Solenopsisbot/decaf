//! A breaking player's main hand over real Java objects: refused without a window, one object in a
//! break with one, and gone after it, so the next break of the same tool is read again without a
//! collection between them (`bridge/stack_window.rs`). Which listener gets a window is
//! `decaf.rt.StackCallbacks`' to say (`tests/embed_ticks/falling_tree.rs`).

use super::*;
use crate::bridge::stack_window::{StackWindow, begin_if_verified};

const STACK_TYPE: &str = "()Lnet/minecraft/world/item/ItemStack;";

/// Start a new break by the player, who holds a worn iron axe each time.
fn strike() {
    use horizon_native_java::events::{
        BreakHand, Durability, EventContext, EventFacade, EventFiring, FacadePlayer, FacadeStack,
        GameEvent,
    };
    let facade = EventFacade {
        players: vec![FacadePlayer {
            uuid: UUID,
            name: "Alex".into(),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(7),
            session: 2,
            life: 1,
        }],
        ..EventFacade::default()
    };
    let context = EventContext {
        level: Some("minecraft:overworld".into()),
        player: Some(UUID),
        break_hand: Some(BreakHand {
            stack: FacadeStack {
                item: "minecraft:iron_axe".into(),
                count: 1,
            },
            tags: None,
            durability: Durability::Worn {
                max: 250,
                damage: 7,
            },
            cuts_oak_log: None,
        }),
        ..EventContext::default()
    };
    let firing = EventFiring::new(GameEvent::BlockBreakBefore, facade.into(), context);
    with(|s| s.backend.host().set_game_event_firing(Some(firing)));
}

/// What `stack_window::open` does for a break listener that is known to keep no stack.
fn open() -> StackWindow {
    let window = begin_if_verified(true).unwrap();
    window.admit_break_hand();
    window
}

/// `player.getMainHandItem()`, or `None` when it was refused, which is counted.
fn main_hand(env: &mut JNIEnv, player: &GlobalRef) -> Option<GlobalRef> {
    let before = refusals();
    let read = env
        .call_method(player.as_obj(), "getMainHandItem", STACK_TYPE, &[])
        .and_then(|v| v.l());
    let Ok(stack) = read else {
        assert!(env.exception_check().unwrap());
        env.exception_clear().unwrap();
        assert!(refusals() > before, "a refusal was not counted");
        return None;
    };
    let held = env.new_global_ref(&stack).unwrap();
    env.delete_local_ref(stack).unwrap();
    Some(held)
}

fn damage(env: &mut JNIEnv, stack: &GlobalRef) -> Option<i32> {
    let read = env
        .call_method(stack.as_obj(), "getDamageValue", "()I", &[])
        .and_then(|v| v.i());
    if read.is_err() {
        env.exception_clear().unwrap();
    }
    read.ok()
}

#[test]
fn a_break_reads_its_tool_only_in_a_window() {
    if in_child("bridge::player_tests::break_window::a_break_reads_its_tool_only_in_a_window") {
        return;
    }
    with_vm("break-window", |env| {
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        strike();
        let alex = cross(env, &player(2, 1, 7), SERVER_PLAYER).object;
        assert!(main_hand(env, &alex).is_none(), "no window");
        assert!(begin_if_verified(false).is_none());
        assert!(main_hand(env, &alex).is_none(), "an unproven listener");

        // Three logs with one axe. Nothing is collected between them.
        for log in 0..3 {
            strike();
            let window = open();
            let before = refusals();
            let axe = main_hand(env, &alex).unwrap_or_else(|| panic!("log {log} refused"));
            let again = main_hand(env, &alex).unwrap();
            assert!(same(env, &axe, &again), "log {log}: a second stack");
            assert_eq!(damage(env, &axe), Some(7));
            assert_eq!(refusals(), before);
            drop((axe, again));
            drop(window);
            assert!(main_hand(env, &alex).is_none(), "the window is closed");
        }

        // A write the game never saw ends the reads of that break, and only of that one.
        strike();
        let window = open();
        let axe = main_hand(env, &alex).unwrap();
        let before = refusals();
        env.call_method(axe.as_obj(), "shrink", "(I)V", &[JValue::Int(1)])
            .unwrap_err();
        env.exception_clear().unwrap();
        assert!(refusals() > before, "the write was not counted");
        assert_eq!(damage(env, &axe), None);
        assert!(main_hand(env, &alex).is_none());
        drop(axe);
        drop(window);

        // Other mod code run inside the listener does not get the hand, and ends its reads.
        strike();
        crate::bridge::mod_call(|| {
            let window = open();
            assert!(crate::bridge::mod_call(|| main_hand(env, &alex)).is_none());
            assert!(main_hand(env, &alex).is_none(), "the window is shut");
            drop(window);
        });

        // A stack that is kept after all: the next break's could be it or an equal one.
        strike();
        with(|s| s.backend.host().admit_break_hand(true));
        let kept = main_hand(env, &alex).unwrap();
        strike();
        let window = open();
        assert!(
            main_hand(env, &alex).is_none(),
            "a second stack beside a kept one"
        );
        assert_eq!(damage(env, &kept), None, "a stack of an earlier break");
        drop(window);

        drop((kept, alex));
        drop(session);
        Ok(())
    });
}
