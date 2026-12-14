use crate::runtime::events::{EventContext, EventFacade, EventFiring, GameEvent};
use crate::runtime::{Host, MethodRef, StdHost, Value};

fn call(host: &mut StdHost, receiver: &Value, owner: &str, name: &str, desc: &str) -> Value {
    let r = MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
    };
    host.invoke_instance(&r, receiver, &[]).unwrap()
}

fn size(host: &mut StdHost, view: &Value) -> Value {
    call(host, view, "java/util/Collection", "size", "()I")
}

fn firing(host: &mut StdHost, event: GameEvent) {
    host.set_game_event_firing(Some(EventFiring::new(
        event,
        EventFacade::default().into(),
        EventContext::default(),
    )));
}

#[test]
fn ma3_held_player_lists_cannot_answer_in_the_gap() {
    for (key, owner, name) in [
        (
            "game/player-list",
            "net/minecraft/server/players/PlayerList",
            "getPlayers",
        ),
        (
            "game/level/minecraft:overworld",
            "net/minecraft/server/level/ServerLevel",
            "players",
        ),
    ] {
        let mut host = StdHost::new();
        firing(&mut host, GameEvent::ServerStopping);
        let object = crate::runtime::game_object::server_value(key.into());
        let view = call(&mut host, &object, owner, name, "()Ljava/util/List;");
        assert_eq!(size(&mut host, &view), Value::Int(0));
        assert_eq!(host.unknown_host_call_count(), 0);
        host.end_server();
        let _ = size(&mut host, &view);
        assert_eq!(
            host.unknown_host_call_count(),
            1,
            "stale {name} read was clean"
        );
    }
}

use crate::runtime::events::{FacadeLevel, ServerLevels};

fn snapshot(epoch: u64, generation: u32) -> ServerLevels {
    ServerLevels {
        epoch,
        ordered: vec![
            ("demo:moon".into(), generation),
            ("minecraft:overworld".into(), 0),
        ],
    }
}
fn levels(host: &mut StdHost) -> Value {
    let server = crate::runtime::game_object::server_value("game/server".into());
    call(
        host,
        &server,
        "net/minecraft/server/MinecraftServer",
        "getAllLevels",
        "()Ljava/lang/Iterable;",
    )
}
fn iterator(host: &mut StdHost, view: &Value) -> Value {
    call(
        host,
        view,
        "java/lang/Iterable",
        "iterator",
        "()Ljava/util/Iterator;",
    )
}
fn next(host: &mut StdHost, cursor: &Value) -> Value {
    call(
        host,
        cursor,
        "java/util/Iterator",
        "next",
        "()Ljava/lang/Object;",
    )
}

fn counted(host: &mut StdHost, f: impl FnOnce(&mut StdHost) -> Value) {
    let before = host.unknown_host_call_count();
    let _ = f(host);
    assert_eq!(host.unknown_host_call_count(), before + 1);
}

#[test]
fn ma3_empty_is_proof_and_unknown_discards_the_ledger() {
    for empty in [true, false] {
        let mut host = StdHost::new();
        host.start_server_views();
        let mut facade = EventFacade::default();
        facade.levels.push(FacadeLevel {
            id: "stale:ledger".into(),
            ..Default::default()
        });
        host.set_game_event_firing(Some(EventFiring::new(
            GameEvent::ServerStopping,
            facade.into(),
            EventContext::default(),
        )));
        let zero = ServerLevels {
            epoch: 0,
            ordered: vec![],
        };
        host.set_server_levels(Some(&zero));
        let view = levels(&mut host);
        assert_eq!(size(&mut host, &view), Value::Int(0));
        host.set_server_levels(Some(&snapshot(5, 9)));
        assert_eq!(size(&mut host, &view), Value::Int(2));
        assert_eq!(host.unknown_host_call_count(), 0);
        let cursor = iterator(&mut host, &view);
        host.begin_server_stopped(empty.then_some(&zero));
        host.set_server_levels(Some(&snapshot(5, 9)));
        host.begin_server_stopped(Some(&zero));
        for _ in 0..2 {
            if empty {
                let before = host.unknown_host_call_count();
                let fresh = levels(&mut host);
                assert_eq!(fresh, view);
                assert_eq!(size(&mut host, &view), Value::Int(0));
                assert_eq!(host.unknown_host_call_count(), before);
            } else {
                counted(&mut host, levels);
                counted(&mut host, |h| size(h, &view));
            }
            counted(&mut host, |h| next(h, &cursor));
            host.end_server();
        }
    }
}

#[test]
fn ma3_a_verified_visit_never_accepts_reopened_or_ambiguous_identity() {
    for invalid in [
        snapshot(99, 3),
        snapshot(5, 4),
        ServerLevels {
            epoch: 5,
            ordered: vec![("demo:moon".into(), 3), ("demo:moon".into(), 3)],
        },
    ] {
        let mut host = StdHost::new();
        host.start_server_views();
        firing(&mut host, GameEvent::ServerStopping);
        host.set_server_levels(Some(&snapshot(5, 3)));
        let held = levels(&mut host);
        host.set_server_levels(Some(&ServerLevels {
            epoch: 900,
            ordered: vec![],
        }));
        assert_eq!(size(&mut host, &held), Value::Int(0));
        host.set_server_levels(Some(&snapshot(5, 3)));
        assert_eq!(size(&mut host, &held), Value::Int(2));
        assert_eq!(host.unknown_host_call_count(), 0);
        host.begin_server_stopped(Some(&invalid));
        counted(&mut host, |h| size(h, &held));
        host.end_server();
        counted(&mut host, |h| size(h, &held));
    }
}

#[test]
fn ma3_partial_iterator_preserves_order_but_no_stale_methods_cross() {
    let mut host = StdHost::new();
    host.start_server_views();
    firing(&mut host, GameEvent::ServerStopping);
    let proof = snapshot(11, 4);
    host.set_server_levels(Some(&proof));
    let view = levels(&mut host);
    let cursor = iterator(&mut host, &view);
    let first = next(&mut host, &cursor);
    assert_eq!(first, host.view_level("demo:moon"));
    let second = host.view_level("minecraft:overworld");
    host.begin_server_stopped(Some(&proof));
    firing(&mut host, GameEvent::ServerStopped);
    host.set_server_levels(Some(&ServerLevels {
        epoch: 0,
        ordered: vec![],
    }));
    let fresh = levels(&mut host);
    let fresh_iter = iterator(&mut host, &fresh);
    assert_eq!(next(&mut host, &fresh_iter), first);
    host.end_server();
    host.set_game_event_firing(None);
    assert_eq!(next(&mut host, &cursor), second);
    assert_eq!(host.unknown_host_call_count(), 0);
    let stale = |host: &mut StdHost| {
        call(
            host,
            &second,
            "net/minecraft/server/level/ServerLevel",
            "isClientSide",
            "()Z",
        )
    };
    counted(&mut host, stale);
    host.start_server_views();
    firing(&mut host, GameEvent::ServerStarted);
    host.set_server_levels(Some(&snapshot(12, 4)));
    let new = levels(&mut host);
    assert_ne!(view, new);
    assert_eq!(size(&mut host, &new), Value::Int(2));
    counted(&mut host, stale);
    counted(&mut host, |h| size(h, &view));
    counted(&mut host, |h| next(h, &fresh_iter));
    let (Value::Host(a), Value::Host(b)) = (second, host.view_level("minecraft:overworld")) else {
        panic!()
    };
    assert_eq!(a.same_object(&b), Some(false));
}

#[test]
fn ma3_player_derivatives_are_live_until_stopped_then_count_even_on_restart() {
    let mut host = StdHost::new();
    host.start_server_views();
    firing(&mut host, GameEvent::ServerStopping);
    let owner = crate::runtime::game_object::server_value("game/player-list".into());
    let players = |h: &mut StdHost| {
        call(
            h,
            &owner,
            "net/minecraft/server/players/PlayerList",
            "getPlayers",
            "()Ljava/util/List;",
        )
    };
    let view = players(&mut host);
    let sub = host
        .invoke_instance(
            &MethodRef {
                owner: "java/util/List".into(),
                name: "subList".into(),
                descriptor: "(II)Ljava/util/List;".into(),
            },
            &view,
            &[Value::Int(0), Value::Int(0)],
        )
        .unwrap();
    let iter = iterator(&mut host, &sub);
    let has = |h: &mut StdHost| call(h, &iter, "java/util/Iterator", "hasNext", "()Z");
    assert_eq!(has(&mut host), Value::Int(0));
    assert_eq!(host.unknown_host_call_count(), 0);
    host.begin_server_stopped(None);
    for _ in 0..2 {
        counted(&mut host, players);
        counted(&mut host, |h| size(h, &view));
        counted(&mut host, |h| size(h, &sub));
        counted(&mut host, has);
        host.end_server();
    }
    host.start_server_views();
    counted(&mut host, has);
    counted(&mut host, |h| size(h, &view));
}

#[test]
fn ma3_missing_start_or_missing_stopping_never_seals_the_ledger() {
    let mut host = StdHost::new();
    firing(&mut host, GameEvent::ServerStopped);
    host.begin_server_stopped(Some(&snapshot(11, 3)));
    counted(&mut host, levels);
    host.end_server();
    host.start_server_views();
    host.set_server_levels(Some(&snapshot(11, 3)));
    let view = levels(&mut host);
    host.end_server();
    counted(&mut host, |h| size(h, &view));
    host.start_server_views();
    host.set_server_levels(Some(&snapshot(11, 3)));
    counted(&mut host, levels);
}

fn players(host: &mut StdHost, local: bool) -> Value {
    let (marker, owner, name) = if local {
        (
            "game/level/demo:moon",
            "net/minecraft/server/level/ServerLevel",
            "players",
        )
    } else {
        (
            "game/player-list",
            "net/minecraft/server/players/PlayerList",
            "getPlayers",
        )
    };
    let target = if local {
        host.view_level("demo:moon")
    } else {
        crate::runtime::game_object::server_value(marker.into())
    };
    call(host, &target, owner, name, "()Ljava/util/List;")
}
fn player_firing(host: &mut StdHost, uuid: u128, id: &str) {
    let mut f = EventFacade::default();
    f.players.push(crate::runtime::events::FacadePlayer {
        uuid,
        level: Some(id.into()),
        ..Default::default()
    });
    host.set_game_event_firing(Some(EventFiring::new(
        GameEvent::ServerStopping,
        f.into(),
        EventContext::default(),
    )));
}
#[test]
fn ma3_cursors_track_their_player_source() {
    for local in [false, true] {
        let mut h = StdHost::new();
        h.start_server_views();
        player_firing(&mut h, 1, "demo:moon");
        let list = players(&mut h, local);
        let cursor = iterator(&mut h, &list);
        let sub = h
            .invoke_instance(
                &MethodRef {
                    owner: "java/util/List".into(),
                    name: "subList".into(),
                    descriptor: "(II)Ljava/util/List;".into(),
                },
                &list,
                &[Value::Int(0), Value::Int(1)],
            )
            .unwrap();
        player_firing(&mut h, 2, "demo:moon");
        counted(&mut h, |h| next(h, &cursor));
        counted(&mut h, |h| size(h, &sub));
        let cursor = iterator(&mut h, &list);
        h.set_server_levels(Some(&snapshot(10, 0)));
        let has = |h: &mut StdHost| call(h, &cursor, "java/util/Iterator", "hasNext", "()Z");
        assert_eq!(has(&mut h), Value::Int(1));
        assert_eq!(h.unknown_host_call_count(), 2);
        player_firing(&mut h, 2, "demo:away");
        if local {
            counted(&mut h, has)
        } else {
            assert_eq!(has(&mut h), Value::Int(1));
            assert_eq!(h.unknown_host_call_count(), 2);
        }
    }
}
#[test]
fn ma3_player_operands_copy_live_and_count_closed() {
    for local in [false, true] {
        let mut h = StdHost::new();
        h.start_server_views();
        player_firing(&mut h, 2, "demo:moon");
        let view = players(&mut h, local);
        for phase in 0..3 {
            if phase == 1 {
                h.begin_server_stopped(None);
            } else if phase == 2 {
                h.end_server();
            }
            let copy = Value::Ref(Some(format!("java/util/ArrayList#copy{phase}")));
            for (name, desc, len) in [
                ("<init>", "(Ljava/util/Collection;)V", 1),
                ("addAll", "(Ljava/util/Collection;)Z", 2),
            ] {
                let before = h.unknown_host_call_count();
                let result = h.invoke_instance(
                    &MethodRef {
                        owner: "java/util/ArrayList".into(),
                        name: name.into(),
                        descriptor: desc.into(),
                    },
                    &copy,
                    std::slice::from_ref(&view),
                );
                assert!(result.is_ok(), "{name} failed at phase {phase}: {result:?}");
                if phase == 0 {
                    assert_eq!(size(&mut h, &copy), Value::Int(len));
                }
                assert_eq!(
                    h.unknown_host_call_count(),
                    before + usize::from(phase != 0)
                );
            }
        }
    }
}
#[test]
fn ma3_cannot_reuse_an_earlier_epoch() {
    let mut h = StdHost::new();
    firing(&mut h, GameEvent::ServerStarting);
    for epoch in [11, 12] {
        h.start_server_views();
        h.set_server_levels(Some(&snapshot(epoch, 1)));
        assert!(h.server_level_members().is_some());
    }
    h.start_server_views();
    h.set_server_levels(Some(&snapshot(11, 1)));
    counted(&mut h, levels);
}

#[test]
fn ma3_a_new_failed_attempt_cannot_reuse_the_gap() {
    for empty in [true, false] {
        let mut host = StdHost::new();
        host.start_server_views();
        firing(&mut host, GameEvent::ServerStopping);
        let mut proof = snapshot(11, 1);
        if empty {
            proof.ordered.clear();
        }
        host.set_server_levels(Some(&proof));
        let held = levels(&mut host);
        host.begin_server_stopped(Some(&proof));
        host.end_server();
        assert_eq!(
            size(&mut host, &held),
            Value::Int(if empty { 0 } else { 2 })
        );
        host.begin_failed_server_stopped();
        host.begin_failed_server_stopped();
        firing(&mut host, GameEvent::ServerStopped);
        counted(&mut host, levels);
        counted(&mut host, |h| size(h, &held));
        host.end_server();
        host.start_server_views();
        host.set_server_levels(Some(&snapshot(12, 1)));
        let next = levels(&mut host);
        assert_eq!(size(&mut host, &next), Value::Int(2));
        assert_eq!(host.unknown_host_call_count(), 2);
    }
}

#[test]
fn ma3_clock_evidence_ends_at_a_real_start_even_without_end() {
    let mut h = StdHost::new();
    let id = "demo:moon";
    let visit = |h: &mut StdHost, time: Option<i64>, context: bool| {
        let mut facade = EventFacade::default();
        if let Some(game_time) = time {
            facade.levels.push(FacadeLevel {
                id: id.into(),
                game_time,
                day_time: game_time + 1,
                ..Default::default()
            });
        }
        h.set_game_event_firing(Some(EventFiring::new(
            GameEvent::LevelTickStart,
            facade.into(),
            EventContext {
                level: context.then(|| id.to_owned()),
                ..Default::default()
            },
        )));
    };
    let clock = |h: &mut StdHost, name: &str| {
        let level = h.view_level(id);
        let r = MethodRef {
            owner: "net/minecraft/server/level/ServerLevel".into(),
            name: name.into(),
            descriptor: "()J".into(),
        };
        h.invoke_instance(&r, &level, &[])
    };
    h.start_server_views();
    h.set_server_levels(Some(&snapshot(11, 1)));
    visit(&mut h, Some(41), true);
    assert_eq!(clock(&mut h, "getGameTime").unwrap(), Value::Long(41));
    h.start_server_views();
    h.set_server_levels(Some(&snapshot(12, 1)));
    let _ = clock(&mut h, "getGameTime");
    assert_eq!(
        h.unknown_host_call_count(),
        1,
        "a previous firing survived the next start"
    );
    for context in [false, true] {
        visit(&mut h, None, context);
        for name in ["getGameTime", "getDayTime"] {
            let before = h.unknown_host_call_count();
            let result = clock(&mut h, name);
            assert_eq!(
                h.unknown_host_call_count(),
                before + 1,
                "missing {name} context={context}: {result:?}"
            );
        }
    }
    visit(&mut h, Some(68), true);
    assert_eq!(clock(&mut h, "getGameTime").unwrap(), Value::Long(68));
    visit(&mut h, None, true);
    assert_eq!(clock(&mut h, "getDayTime").unwrap(), Value::Long(69));
    assert_eq!(h.unknown_host_call_count(), 5);
}

#[test]
fn ma3_direct_bulk_operands_are_observed_only_when_used() {
    let mut h = StdHost::new();
    h.start_server_views();
    player_firing(&mut h, 2, "demo:moon");
    let view = players(&mut h, false);
    let target = Value::Ref(Some("java/util/ArrayList#target".into()));
    let invoke = |h: &mut StdHost, name: &str, desc: &str, args: &[Value]| {
        let answer = h.invoke_instance(
            &MethodRef {
                owner: "java/util/ArrayList".into(),
                name: name.into(),
                descriptor: desc.into(),
            },
            &target,
            args,
        );
        assert!(answer.is_ok(), "bulk operand {name}: {answer:?}");
        answer.unwrap()
    };
    invoke(&mut h, "<init>", "()V", &[]);
    h.begin_server_stopped(None);
    for op in ["removeAll", "retainAll"] {
        assert_eq!(
            invoke(
                &mut h,
                op,
                "(Ljava/util/Collection;)Z",
                std::slice::from_ref(&view)
            ),
            Value::Int(0)
        );
    }
    assert_eq!(
        h.unknown_host_call_count(),
        0,
        "no destination entries read the source"
    );
    invoke(
        &mut h,
        "add",
        "(Ljava/lang/Object;)Z",
        std::slice::from_ref(&view),
    );
    assert_eq!(
        h.unknown_host_call_count(),
        0,
        "storing a view is not a read"
    );
    for op in ["removeAll", "retainAll", "containsAll"] {
        counted(&mut h, |h| {
            invoke(
                h,
                op,
                "(Ljava/util/Collection;)Z",
                std::slice::from_ref(&view),
            )
        });
    }
}
