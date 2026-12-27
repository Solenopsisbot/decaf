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
    let server = host.scope_server_level(crate::runtime::game_object::server_value("game/server".into()));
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
    let owner =
        host.scope_server_level(crate::runtime::game_object::server_value("game/player-list".into()));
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
        host.scope_server_level(crate::runtime::game_object::server_value(marker.into()))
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
fn a_ticks_player_array_is_the_whole_list_in_order_or_counted() {
    const TO_ARRAY: &str = "()[Ljava/lang/Object;";
    let tick = |h: &mut StdHost, event, uuids: &[u128], players_in_order| {
        let mut facade = EventFacade {
            players_in_order,
            ..EventFacade::default()
        };
        for &uuid in uuids {
            facade.players.push(crate::runtime::events::FacadePlayer {
                uuid,
                level: Some("demo:moon".into()),
                ..Default::default()
            });
        }
        h.set_game_event_firing(Some(EventFiring::new(
            event,
            facade.into(),
            EventContext::default(),
        )));
    };
    let array = |h: &mut StdHost, view: &Value| {
        let answer = call(h, view, "java/util/List", "toArray", TO_ARRAY);
        h.host_array_values(&answer)
    };
    let mut h = StdHost::new();
    h.start_server_views();
    for (uuids, in_order) in [
        (&[][..], false),
        (&[7][..], false),
        (&[9, 2, 5][..], true),
        (&[2, 5, 9][..], true),
    ] {
        for event in [GameEvent::ServerTickStart, GameEvent::ServerTickEnd] {
            tick(&mut h, event, uuids, in_order);
            let view = players(&mut h, false);
            let cursor = iterator(&mut h, &view);
            let listed: Vec<_> = uuids.iter().map(|_| next(&mut h, &cursor)).collect();
            assert_eq!(array(&mut h, &view), Some(("[Ljava/lang/Object;", listed)));
        }
    }
    assert_eq!(h.unknown_host_call_count(), 0);
    // Each call is a new array, and only the last hand-off is kept.
    let view = players(&mut h, false);
    let first = call(&mut h, &view, "java/util/List", "toArray", TO_ARRAY);
    let second = call(&mut h, &view, "java/util/List", "toArray", TO_ARRAY);
    assert_ne!(first, second);
    assert!(h.host_array_values(&first).is_none());
    assert_eq!(h.placement_array_count(), 1);
    assert_eq!(h.unknown_host_call_count(), 0);

    let refused = |h: &mut StdHost, view: &Value| {
        counted(h, |h| call(h, view, "java/util/List", "toArray", TO_ARRAY));
    };
    // An unproved order, another firing, a level's own list and a stopped server.
    tick(&mut h, GameEvent::ServerTickEnd, &[9, 2], false);
    refused(&mut h, &view);
    tick(&mut h, GameEvent::ServerStopping, &[9], true);
    refused(&mut h, &view);
    tick(&mut h, GameEvent::ServerTickEnd, &[9], true);
    let local = players(&mut h, true);
    refused(&mut h, &local);
    h.begin_server_stopped(None);
    refused(&mut h, &view);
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

#[test]
fn ma3_failed_open_rejects_supplied_old_facts_only_when_read() {
    use crate::runtime::events::FacadePlayer;
    for dedicated in [false, true] {
        let mut host = StdHost::new();
        let mut facts = EventFacade {
            dedicated,
            tick_count: 731,
            players: vec![FacadePlayer {
                uuid: 57,
                name: "A".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        std::sync::Arc::make_mut(&mut facts.server).world_dir = Some("/old-a/world".into());
        let server = || crate::runtime::game_object::server_value("game/server".into());
        let owner = "net/minecraft/server/MinecraftServer";
        let list_owner = "net/minecraft/server/players/PlayerList";
        let mut observations = vec![];
        for stage in ["A", "failed B", "C"] {
            let failed = stage == "failed B";
            if failed {
                host.begin_failed_server_stopped();
            } else {
                host.start_server_views();
            }
            if stage == "C" {
                std::sync::Arc::make_mut(&mut facts.server).world_dir =
                    Some("/fresh-c/world".into());
                facts.tick_count = 902;
                facts.players.clear();
            }
            let before = host.unknown_host_call_count();
            host.set_game_event_firing(Some(EventFiring::new(
                if failed {
                    GameEvent::ServerStopped
                } else {
                    GameEvent::ServerStopping
                },
                facts.clone().into(),
                EventContext::default(),
            )));
            let s = host.scope_server_level(server());
            assert_eq!(
                call(&mut host, &s, owner, "isDedicatedServer", "()Z"),
                Value::Int(dedicated as i32)
            );
            assert_eq!(
                call(&mut host, &s, owner, "isSingleplayer", "()Z"),
                Value::Int(!dedicated as i32)
            );
            assert_eq!(host.unknown_host_call_count(), before);
            let list = call(
                &mut host,
                &s,
                owner,
                "getPlayerList",
                "()Lnet/minecraft/server/players/PlayerList;",
            );
            let alias = MethodRef {
                owner: owner.into(),
                name: "getPlayerList".into(),
                descriptor: "()Lnet/minecraft/server/players/PlayerList;".into(),
            };
            assert_eq!(
                host.unknown_host_call_count(),
                before + usize::from(failed),
                "unverified player-list presence"
            );
            assert_eq!(
                host.counted_unknown_method_calls(&alias),
                usize::from(stage != "A")
            );
            let direct = host
                .scope_server_level(crate::runtime::game_object::server_value("game/player-list".into()));
            let (Value::Host(x), Value::Host(y)) = (&list, &direct) else {
                panic!("expected lenient scoped stand-in")
            };
            assert_eq!(x.same_object(y), Some(true));
            for (obj, o, n, d) in [
                (&direct, list_owner, "getPlayerCount", "()I"),
                (&s, owner, "getTickCount", "()I"),
                (&s, owner, "getPlayerCount", "()I"),
                (&list, list_owner, "getPlayerCount", "()I"),
                (&s, owner, "getServerDirectory", "()Ljava/nio/file/Path;"),
            ] {
                let r = MethodRef {
                    owner: o.into(),
                    name: n.into(),
                    descriptor: d.into(),
                };
                let old = host.unknown_host_call_count();
                let key = host.counted_unknown_method_calls(&r);
                let v = host.invoke_instance(&r, obj, &[]);
                let delta = host.unknown_host_call_count() - old;
                let named = host.counted_unknown_method_calls(&r) - key;
                if failed {
                    observations.push((delta, named));
                    assert_eq!(
                        v.unwrap(),
                        if d == "()I" {
                            Value::Int(0)
                        } else {
                            Value::Ref(None)
                        }
                    );
                } else {
                    assert_eq!(delta, 0);
                    let value = v.unwrap();
                    match n {
                        "getTickCount" => assert_eq!(value, Value::Int(facts.tick_count)),
                        "getPlayerCount" => {
                            assert_eq!(value, Value::Int(facts.players.len() as i32))
                        }
                        _ => assert_eq!(
                            crate::runtime::host_path::path_key(&value),
                            Some(if stage == "C" { "/fresh-c" } else { "/old-a" })
                        ),
                    }
                }
            }
            if failed {
                counted(&mut host, levels);
                counted(&mut host, |h| players(h, false));
            } else {
                host.begin_server_stopped(None);
            }
            host.end_server();
            if failed {
                for late in [false, true] {
                    if late {
                        host.set_game_event_firing(None);
                        host.set_game_event_firing(Some(EventFiring::new(
                            GameEvent::ServerStopped,
                            facts.clone().into(),
                            EventContext::default(),
                        )));
                    }
                    for (receiver, class, name, desc) in [
                        (&s, owner, "getTickCount", "()I"),
                        (&s, owner, "getPlayerCount", "()I"),
                        (&list, list_owner, "getPlayerCount", "()I"),
                        (&s, owner, "getServerDirectory", "()Ljava/nio/file/Path;"),
                    ] {
                        let r = MethodRef {
                            owner: class.into(),
                            name: name.into(),
                            descriptor: desc.into(),
                        };
                        let n = host.counted_unknown_method_calls(&r);
                        let before = host.unknown_host_call_count();
                        let result = host.invoke_instance(&r, receiver, &[]);
                        assert_eq!(
                            host.counted_unknown_method_calls(&r),
                            n + 1,
                            "failed gap late={late} {name}: {result:?}"
                        );
                        assert_eq!(host.unknown_host_call_count(), before + 1);
                        assert_eq!(
                            result.unwrap(),
                            if desc == "()I" {
                                Value::Int(0)
                            } else {
                                Value::Ref(None)
                            }
                        );
                    }
                }
            }
        }
        assert_eq!(
            observations,
            [(1, 1); 5],
            "failed B trusted a supplied A fact"
        );
    }
}

#[test]
fn ma3_direct_mutator_checks_its_destination_first() {
    use crate::runtime::NativeError;
    for immutable in [false, true] {
        let mut host = StdHost::new();
        host.start_server_views();
        player_firing(&mut host, 2, "demo:moon");
        let source = players(&mut host, false);
        let target = host
            .invoke(
                &MethodRef {
                    owner: if immutable {
                        "java/util/List"
                    } else {
                        "java/util/Collections"
                    }
                    .into(),
                    name: if immutable { "of" } else { "emptyList" }.into(),
                    descriptor: "()Ljava/util/List;".into(),
                },
                &[],
            )
            .unwrap();
        host.begin_server_stopped(None);
        for name in ["removeAll", "retainAll"] {
            let r = MethodRef {
                owner: "java/util/List".into(),
                name: name.into(),
                descriptor: "(Ljava/util/Collection;)Z".into(),
            };
            let result = host.invoke_instance(&r, &target, std::slice::from_ref(&source));
            assert_eq!(
                host.unknown_host_call_count(),
                0,
                "destination immutable={immutable} {name} {result:?}"
            );
            if immutable {
                assert!(
                    matches!(result,Err(NativeError::UncaughtException{class,..}) if class=="java/lang/UnsupportedOperationException")
                );
            } else {
                assert_eq!(result.unwrap(), Value::Int(0));
            }
        }
    }
}

#[test]
fn ma3_unmanaged_firing_cannot_survive_end_or_first_start() {
    let mut h = StdHost::new();
    firing(&mut h, GameEvent::ServerStarted);
    let _live = levels(&mut h);
    h.end_server();
    counted(&mut h, levels);
    let mut host = StdHost::new();
    firing(&mut host, GameEvent::ServerStarted);
    host.start_server_views();
    assert!(host.game_event.is_none(), "pre-start firing survived");
}

#[test]
fn ma3_server_aliases_carry_their_attempt_even_across_failed_opens() {
    let mut h = StdHost::new();
    let server = || crate::runtime::game_object::server_value("game/server".into());
    let get = |h: &mut StdHost, v: &Value| {
        call(
            h,
            v,
            "net/minecraft/server/MinecraftServer",
            "getAllLevels",
            "()Ljava/lang/Iterable;",
        )
    };
    let same = |a: &Value, b: &Value| {
        let (Value::Host(a), Value::Host(b)) = (a, b) else {
            panic!()
        };
        a.same_object(b)
    };
    h.start_server_views();
    h.set_server_levels(Some(&snapshot(8, 1)));
    firing(&mut h, GameEvent::ServerStarted);
    let a = h.scope_server_level(server());
    let level = h.view_level("demo:moon");
    let alias = call(
        &mut h,
        &level,
        "net/minecraft/server/level/ServerLevel",
        "getServer",
        "()Lnet/minecraft/server/MinecraftServer;",
    );
    assert_eq!(same(&a, &alias), Some(true), "event alias lost its attempt");
    assert_eq!(get(&mut h, &alias), levels(&mut h));
    assert_eq!(h.unknown_host_call_count(), 0);
    h.end_server();
    let mut prior = a;
    for _ in 0..2 {
        h.begin_failed_server_stopped();
        let failed = h.scope_server_level(server());
        h.begin_failed_server_stopped();
        assert_eq!(same(&failed, &h.scope_server_level(server())), Some(true));
        assert_eq!(
            same(&prior, &failed),
            Some(false),
            "distinct server attempts collapsed"
        );
        counted(&mut h, |h| get(h, &failed));
        prior = failed;
        h.end_server();
    }
    h.start_server_views();
    h.set_server_levels(Some(&snapshot(9, 1)));
    for old in [alias, prior] {
        let supplied = h.scope_server_level(old.clone());
        assert_eq!(same(&old, &supplied), Some(true));
        counted(&mut h, |h| get(h, &supplied));
    }
    let current = levels(&mut h);
    assert_eq!(size(&mut h, &current), Value::Int(2));
    assert_eq!(h.unknown_host_call_count(), 4);
}

#[test]
fn ma3_block_use_server_alias_preserves_client_null_and_retires_on_restart() {
    use crate::runtime::block_use::{ActiveBlockUse, BlockUseSide, PlayerContainer};
    let mut h = StdHost::new();
    h.start_server_views();
    for side in [BlockUseSide::Client, BlockUseSide::Server] {
        let level = match side {
            BlockUseSide::Server => h.view_level("demo:moon"),
            BlockUseSide::Client => crate::runtime::game_object::client_value("client/level".into()),
        };
        h.block_use.active_use = Some(ActiveBlockUse {
            side,
            level: level.clone(),
            dimension: "demo:moon".into(),
            block: None,
            player: Value::Ref(None),
            player_data: Default::default(),
            player_inventory: Value::Ref(None),
            container: PlayerContainer::Inventory,
            menu_effects: vec![],
            facts: None,
            live_effects: vec![],
            wrapped_click_cause: None,
        });
        let alias = call(
            &mut h,
            &level,
            "net/minecraft/world/level/Level",
            "getServer",
            "()Lnet/minecraft/server/MinecraftServer;",
        );
        h.block_use.active_use = None;
        if side == BlockUseSide::Client {
            assert_eq!(alias, Value::Ref(None));
            continue;
        }
        let server = h.scope_server_level(crate::runtime::game_object::server_value("game/server".into()));
        let recipe = MethodRef {
            owner: "net/minecraft/server/MinecraftServer".into(),
            name: "recipeAccess".into(),
            descriptor: "()Lnet/minecraft/world/item/crafting/RecipeAccess;".into(),
        };
        let value = h.invoke_instance(&recipe, &alias, &[]).unwrap();
        assert_eq!(
            h.unknown_host_call_count(),
            0,
            "fresh block-use alias counted"
        );
        assert_eq!(value, h.invoke_instance(&recipe, &server, &[]).unwrap());
        let (Value::Host(a), Value::Host(s)) = (&alias, &server) else {
            panic!()
        };
        assert_eq!(a.same_object(s), Some(true));
        h.start_server_views();
        let _ = h.invoke_instance(&recipe, &alias, &[]);
        assert_eq!(h.counted_unknown_method_calls(&recipe), 1);
        assert_eq!(h.unknown_host_call_count(), 1);
    }
}
