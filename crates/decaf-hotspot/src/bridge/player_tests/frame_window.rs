//! Two attacks on one item frame, over real Java objects and without a collection between them:
//! what a listener that keeps no stack leaves behind (`bridge/stack_window.rs`), and what any
//! other listener does. Which listener keeps none is `decaf.rt.StackCallbacks`' to say, and is not
//! tested here.

use super::*;

const FRAME: i32 = 9;
const ENTITY_TYPE: &str = "Lnet/minecraft/world/entity/Entity;";

/// Start a new attack on the frame, which holds a map each time.
fn attack() {
    use horizon_native_java::events::{
        EventContext, EventFacade, EventFiring, FacadeEntity, FacadeFrame, FacadeStack, GameEvent,
    };
    let facade = EventFacade {
        entity_incarnations: [(FRAME, 1)].into(),
        ..EventFacade::default()
    };
    let context = EventContext {
        entity: Some(FacadeEntity {
            id: FRAME,
            kind: "minecraft:item_frame".into(),
            level: None,
        }),
        frame: Some(FacadeFrame {
            item: Some(Some(FacadeStack {
                item: "minecraft:map".into(),
                count: 1,
            })),
            ..FacadeFrame::default()
        }),
        ..EventContext::default()
    };
    let firing = EventFiring::new(GameEvent::AttackEntity, facade.into(), context);
    with(|s| s.backend.host().set_game_event_firing(Some(firing)));
}

/// `frame.getItem()`, or `None` when it refused.
fn get(env: &mut JNIEnv, frame: &GlobalRef) -> Option<GlobalRef> {
    let read = env
        .call_method(
            frame.as_obj(),
            "getItem",
            "()Lnet/minecraft/world/item/ItemStack;",
            &[],
        )
        .and_then(|v| v.l());
    let Ok(stack) = read else {
        assert!(env.exception_check().unwrap());
        env.exception_clear().unwrap();
        return None;
    };
    let held = env.new_global_ref(&stack).unwrap();
    env.delete_local_ref(stack).unwrap();
    Some(held)
}

fn begin() {
    assert!(with(|s| s.begin_stack_window()));
}

fn end() {
    with(|s| s.end_stack_window(true));
}

#[test]
fn a_frame_is_hit_again_after_a_listener_that_kept_no_stack() {
    if in_child(
        "bridge::player_tests::frame_window::a_frame_is_hit_again_after_a_listener_that_kept_no_stack",
    ) {
        return;
    }
    with_vm("frame-window", |env| {
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let entity = Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/entity/{FRAME}/1"),
        ));
        attack();
        let frame = cross(env, &entity, ENTITY_TYPE).object;

        // Hide, show, hide: each listener reads one stack and drops it. Nothing is collected.
        for hit in 0..3 {
            let window = crate::bridge::stack_window::begin_if_verified(true).unwrap();
            let stack = get(env, &frame).unwrap_or_else(|| panic!("hit {hit} refused"));
            // A declined nested call must not drop the outer listener's window.
            for verified in [false, true] {
                assert!(crate::bridge::stack_window::begin_if_verified(verified).is_none());
                assert!(with(|s| s.stack_window.is_some()));
            }
            let again = get(env, &frame).unwrap();
            assert!(same(env, &stack, &again), "hit {hit}: a second stack");
            drop((stack, again));
            drop(window);
            attack();
        }

        // A listener that may keep its stack does. The next one, on the same hit, gets that very
        // object, and its window does not release it.
        let kept = get(env, &frame).expect("nothing is left of the hits before");
        begin();
        let shared = get(env, &frame).unwrap();
        assert!(same(env, &kept, &shared));
        drop(shared);
        end();
        let still = get(env, &frame).unwrap();
        assert!(same(env, &kept, &still));
        drop(still);
        attack();
        begin();
        assert!(
            get(env, &frame).is_none(),
            "a second stack beside a kept one"
        );
        end();
        assert!(get(env, &frame).is_none());

        drop((kept, frame));
        drop(session);
        Ok(())
    });
}

#[test]
fn a_window_other_code_ran_in_releases_nothing() {
    use crate::bridge::mod_call;
    use crate::bridge::stack_window::begin_if_verified;
    if in_child("bridge::player_tests::frame_window::a_window_other_code_ran_in_releases_nothing") {
        return;
    }
    with_vm("frame-window-nested", |env| {
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let entity = Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/entity/{FRAME}/1"),
        ));
        attack();
        let frame = cross(env, &entity, ENTITY_TYPE).object;

        // The listener alone, twice: the calls it makes itself leave its window open.
        for hit in 0..2 {
            mod_call(|| {
                let window = begin_if_verified(true).unwrap();
                let stack = get(env, &frame).unwrap_or_else(|| panic!("hit {hit} refused"));
                let again = get(env, &frame).unwrap();
                assert!(same(env, &stack, &again));
                drop(window);
            });
            attack();
        }

        // An unknown listener inside it is handed the same object, and keeps it.
        let kept = mod_call(|| {
            let window = begin_if_verified(true).unwrap();
            let own = get(env, &frame).unwrap();
            let kept = mod_call(|| {
                assert!(begin_if_verified(true).is_none());
                get(env, &frame).unwrap()
            });
            assert!(same(env, &own, &kept));
            assert!(begin_if_verified(true).is_none(), "shut, and still taken");
            drop(window);
            kept
        });
        attack();
        assert!(
            get(env, &frame).is_none(),
            "a second stack beside a kept one"
        );
        drop((kept, frame));
        drop(session);
        Ok(())
    });
}

#[test]
fn a_caught_panic_keeps_the_stack() {
    use crate::bridge::mod_call;
    use crate::bridge::stack_window::begin_if_verified;
    if in_child("bridge::player_tests::frame_window::a_caught_panic_keeps_the_stack") {
        return;
    }
    with_vm("frame-window-panic", |env| {
        let session = install(State::try_new(StdHost::with_counted_history(), facts())?);
        let entity = Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/entity/{FRAME}/1"),
        ));
        attack();
        let frame = cross(env, &entity, ENTITY_TYPE).object;

        // A panic that was caught before the listener returned.
        let kept = mod_call(|| {
            let window = begin_if_verified(true).unwrap();
            let own = get(env, &frame).unwrap();
            assert!(crate::native::catch::<()>(|| panic!("probe")).is_none());
            drop(window);
            own
        });
        attack();
        assert!(get(env, &frame).is_none(), "released after a panic");

        drop((kept, frame));
        drop(session);
        Ok(())
    });
}
