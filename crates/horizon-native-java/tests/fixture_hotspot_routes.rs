//! A native caller's field instructions and calls, checked against Probe.main on JDK 25.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::events::{EventContext, EventFacade, EventFiring, FacadeLevel, GameEvent};
use horizon_native_java::hotspot_api::{Access, Routes, with_host_context};
use horizon_native_java::{GameObject, NativeJar};
use horizon_native_java::{MethodRef, StdHost, Value};
use javac_fixture::Fixture;
use std::sync::Arc;

/// `Probe` and its oracle-only `unknown.Source`. Only `demo/` ships in the jar.
fn probe_fixture(name: &str) -> Fixture {
    Fixture::build(
        name,
        &[
            (
                "demo/Probe.java",
                include_str!("fixtures/hotspot_routes/Probe.java"),
            ),
            (
                "unknown/Source.java",
                include_str!("fixtures/hotspot_routes/Source.java"),
            ),
        ],
    )
}

#[test]
fn level_reads_the_clock_supplied_for_each_firing() {
    let mut routes = Routes::default();
    let time = routes
        .bind(
            Access::Virtual,
            MethodRef {
                owner: "net/minecraft/server/level/ServerLevel".into(),
                name: "getGameTime".into(),
                descriptor: "()J".into(),
            },
        )
        .unwrap();
    let mut host = StdHost::new().with_strict_unknown_host_calls();
    let jar = NativeJar::default();
    with_host_context(&jar, &mut host, &routes, |ctx| {
        let id = "minecraft:overworld";
        let level = GameObject::level(id).value();
        for clock in [314_159, 314_160] {
            let facade = EventFacade {
                levels: vec![FacadeLevel {
                    id: id.into(),
                    game_time: clock,
                    ..Default::default()
                }],
                ..Default::default()
            };
            ctx.set_game_event_firing(Some(EventFiring::new(
                GameEvent::ServerTickEnd,
                Arc::new(facade),
                EventContext::default(),
            )));
            assert_eq!(ctx.call(time, Some(&level), &[])?, Value::Long(clock));
        }
        ctx.set_game_event_firing(None);
        Ok(Value::Void)
    })
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 0);
}

#[test]
fn unrelated_tables_and_oversize_descriptors_refuse_at_the_boundary() {
    let mut routes = Routes::default();
    let mut method = MethodRef {
        owner: "example/Probe".into(),
        name: "test".into(),
        descriptor: "()I".into(),
    };
    let foreign = Routes::default()
        .bind(Access::Static, method.clone())
        .unwrap();
    routes.bind(Access::Static, method.clone()).unwrap();
    method.descriptor = format!("({})V", "J".repeat(128));
    assert!(routes.bind(Access::Static, method.clone()).is_err());
    method.descriptor = format!("(){}I", "[".repeat(256));
    assert!(routes.bind(Access::Static, method).is_err());
    let mut host = StdHost::new();
    assert!(
        with_host_context(&NativeJar::default(), &mut host, &routes, |ctx| ctx.call(
            foreign,
            None,
            &[]
        ))
        .is_err()
    );
    assert_eq!(host.unknown_host_call_count(), 0);
}

#[test]
fn prepared_members_resolve_inherited_fields_and_virtual_overrides() {
    let fixture = probe_fixture("hotspot_routes");
    let mut routes = Routes::default();
    let mut bind = |access, name: &str, descriptor: &str| {
        routes
            .bind(
                access,
                MethodRef {
                    owner: "demo/Probe".into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            )
            .unwrap()
    };
    let ctor = bind(Access::Constructor, "<init>", "(Ljava/lang/String;)V");
    let get_label = bind(Access::GetField, "label", "Ljava/lang/String;");
    let set_label = bind(Access::PutField, "label", "Ljava/lang/String;");
    let get_count = bind(Access::GetStatic, "counter", "J");
    let set_count = bind(Access::PutStatic, "counter", "J");
    let inspect = bind(
        Access::Static,
        "inspect",
        "(Ldemo/Parent;)Ljava/lang/String;",
    );
    let expected: Vec<_> = include_str!("fixtures/hotspot_routes/java25.txt")
        .lines()
        .collect();
    let mut host = StdHost::new();
    with_host_context(&fixture.jar, &mut host, &routes, |ctx| {
        let value = ctx.call(ctor, None, &[Value::Ref(Some("before".into()))])?;
        assert_eq!(
            ctx.call(get_count, None, &[])?,
            Value::Long(expected[0].parse().unwrap())
        );
        assert_eq!(
            ctx.call(get_label, Some(&value), &[])?,
            Value::Ref(Some(expected[1].into()))
        );
        ctx.call(set_label, Some(&value), &[Value::Ref(Some("after".into()))])?;
        ctx.call(set_count, None, &[Value::Long(-0x1_0000_0007)])?;
        assert_eq!(
            ctx.call(inspect, None, &[value])?,
            Value::Ref(Some(expected[2].into()))
        );
        Ok(Value::Void)
    })
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 0);
}

#[test]
fn refused_mixin_pool_entries_belong_to_their_route() {
    let fixture = Fixture::build_with_mod_json_and_extra(
        "hotspot_pool_identity",
        &[
            (
                "demo/Plain.java",
                "package demo; public class Plain { public static int answer() { return 42; } }",
            ),
            (
                "demo/mixin/Hidden.java",
                "package demo.mixin; public class Hidden { public static int answer() { return 17; } }",
            ),
        ],
        r#"{"schemaVersion":1,"id":"probe","version":"1","mixins":["probe.mixins.json"]}"#,
        &[(
            "probe.mixins.json",
            br#"{"package":"demo.mixin","mixins":[]}"#,
        )],
    );
    let mut host = fixture
        .jar
        .seed_host(StdHost::new().with_strict_unknown_host_calls());
    for refused_first in [false, true] {
        let mut routes = Routes::default();
        let mut bind = |owner: &str| {
            routes
                .bind(
                    Access::Static,
                    MethodRef {
                        owner: owner.into(),
                        name: "answer".into(),
                        descriptor: "()I".into(),
                    },
                )
                .unwrap()
        };
        let plain = bind("demo/Plain");
        let hidden = bind("demo/mixin/Hidden");
        with_host_context(&fixture.jar, &mut host, &routes, |ctx| {
            for id in if refused_first { [hidden, plain] } else { [plain, hidden] } {
                let result = ctx.call(id, None, &[]);
                if id == plain {
                    assert_eq!(result?, Value::Int(42));
                } else {
                    assert!(matches!(result, Err(horizon_native_java::NativeError::UnknownHostCall(ref call)) if call.owner == "demo/mixin/Hidden" && call.name == "<load>"), "{result:?}");
                }
            }
            Ok(Value::Void)
        }).unwrap();
    }
    assert_eq!(host.unknown_host_call_count(), 2);
}

#[test]
fn retained_builder_survives_ticks_and_reaped_builder_is_refused_after_collection() {
    use horizon_native_java::hotspot_api::HostSession;
    fn assert_send<T: Send>() {}
    assert_send::<HostSession>();
    let mut routes = Routes::default();
    let builder = "net/neoforged/neoforge/common/ModConfigSpec$Builder";
    let mut bind = |access, name: &str, desc: &str| {
        routes
            .bind(
                access,
                MethodRef {
                    owner: builder.into(),
                    name: name.into(),
                    descriptor: desc.into(),
                },
            )
            .unwrap()
    };
    let new = bind(Access::Constructor, "<init>", "()V");
    let comment = bind(
        Access::Virtual,
        "comment",
        &format!("(Ljava/lang/String;)L{builder};"),
    );
    assert_eq!(routes.get(new.index()), Some(new));
    assert_eq!(routes.get(comment.index()), Some(comment));
    assert!(routes.get(-1).is_none());
    assert!(routes.get(2).is_none());
    let routes = Arc::new(routes);
    let mut session = HostSession::new(NativeJar::default(), StdHost::new(), routes.clone());
    let object = session.enter().call(new, None, &[]).unwrap();
    session.enter().retain(&object);
    let args = [Value::Ref(Some("retained".into()))];
    for cycle in 1..=2 {
        // Exceed the interpreter's 1,024-entry slack with tiny dead arrays.
        for _ in 0..1100 {
            session.enter().array("[I", vec![]).unwrap();
        }
        session.collection_point().unwrap();
        assert_eq!(session.enter().host().collection_count(), cycle);
        let result =
            session
                .enter()
                .call(routes.get(comment.index()).unwrap(), Some(&object), &args);
        if cycle == 1 {
            assert_eq!(result.unwrap(), object);
            session.enter().release(&object);
        } else {
            assert!(
                matches!(result, Err(horizon_native_java::NativeError::Metadata(ref text)) if text.contains("was collected")),
                "{result:?}"
            );
            // Replaying the constructor would otherwise recreate the discarded rows.
            assert!(matches!(session.enter().call(new, Some(&object), &[]),
                Err(horizon_native_java::NativeError::Metadata(ref text)) if text.contains("was collected")));
        }
    }
    assert_eq!(session.finish().unwrap().retained_count(), 0);
}

/// #705 through the public API only. Jar code stores the result of a counted
/// call (`unknown.Source.value()`, oracle-only) in its own array. The bridge can
/// read that element and pass it back. Every route refuses it: as a receiver
/// (field read, virtual call), as an argument jar code dereferences, and as a
/// route's own result. Only the two `Source.value()` calls count. JDK 25 runs the
/// real `Source` and prints the array length on line 4, which Decaf answers.
#[test]
fn counted_placeholders_reach_routes_only_to_be_refused() {
    use horizon_native_java::NativeError;
    use horizon_native_java::hotspot_api::{Failure, classify};
    let fixture = probe_fixture("hotspot_routes_unknown");
    let mut routes = Routes::default();
    let mut bind = |access, owner: &str, name: &str, descriptor: &str| {
        routes
            .bind(
                access,
                MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            )
            .unwrap()
    };
    let stash = bind(
        Access::Static,
        "demo/Probe",
        "stash",
        "()[Ljava/lang/Object;",
    );
    let fetch = bind(
        Access::Static,
        "demo/Probe",
        "fetch",
        "()Ljava/lang/Object;",
    );
    let describe = bind(
        Access::Virtual,
        "demo/Parent",
        "describe",
        "()Ljava/lang/String;",
    );
    let label = bind(
        Access::GetField,
        "demo/Probe",
        "label",
        "Ljava/lang/String;",
    );
    let inspect = bind(
        Access::Static,
        "demo/Probe",
        "inspect",
        "(Ldemo/Parent;)Ljava/lang/String;",
    );
    let expected: Vec<_> = include_str!("fixtures/hotspot_routes/java25.txt")
        .lines()
        .collect();
    let refused = |result: Result<Value, NativeError>| match result {
        Err(error) => match classify(error) {
            Failure::Refuse(NativeError::UnknownValueUsed { call }) => {
                call.owner == "unknown/Source" && call.name == "value"
            }
            _ => false,
        },
        Ok(_) => false,
    };
    let mut host = StdHost::new();
    with_host_context(&fixture.jar, &mut host, &routes, |ctx| {
        let array = ctx.call(stash, None, &[])?;
        let elements = ctx.array_elements(&array).unwrap().into_owned();
        assert_eq!(elements.len().to_string(), expected[3]);
        assert_eq!(ctx.host().unknown_host_call_count(), 1);
        let unknown = &elements[0];
        assert!(refused(ctx.call(describe, Some(unknown), &[])));
        assert!(refused(ctx.call(label, Some(unknown), &[])));
        assert!(refused(ctx.call(
            inspect,
            None,
            std::slice::from_ref(unknown)
        )));
        assert_eq!(ctx.host().unknown_host_call_count(), 1);
        assert!(refused(ctx.call(fetch, None, &[])));
        Ok(Value::Void)
    })
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 2);
}

/// H6 (docs/hotspot/sandbox.md, "File streams") through the public API only: JDK
/// members by [`HostContext::call_member`], with no prebound route. A stream the embedder
/// allocates and constructs stays open across collection points, because the session stashes
/// its per-execution `java.io` tables. Its bytes reach a FileInputStream opened later and,
/// through `with_host_io`, the host's files, and the session adopts a directory the host
/// gains there. Nothing is counted. On JDK 25, `write(65)`,
/// `write(66)` and three `read()`s of the file give 65, 66, -1.
#[test]
fn file_streams_stay_open_across_collection_points() {
    use horizon_native_java::Host;
    use horizon_native_java::hotspot_api::HostSession;
    let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let output = "java/io/FileOutputStream";
    let input = "java/io/FileInputStream";
    let path = Value::Ref(Some("config/hotspot-stream.bin".into()));
    let mut session = HostSession::new(
        NativeJar::default(),
        StdHost::new(),
        Arc::new(Routes::default()),
    );
    // The game's config directory, which a seeded host has: a stream below a missing parent
    // is counted, not answered. Seeding it through `with_host_io` also checks that the
    // session adopts what the host holds after the closure.
    session
        .with_host_io(|host| {
            let (paths, files, bytes, mut dirs) = host.persistent_io_state();
            dirs.insert("/horizon/game/config".to_owned());
            host.store_persistent_io_state(paths, files, bytes, dirs)
        })
        .unwrap()
        .unwrap();
    let out = {
        let mut ctx = session.enter();
        let out = ctx.allocate(output).unwrap();
        ctx.retain(&out);
        let open = member(output, "<init>", "(Ljava/lang/String;)V");
        ctx.call_member(
            Access::Constructor,
            open,
            Some(&out),
            std::slice::from_ref(&path),
        )
        .unwrap();
        let write = member(output, "write", "(I)V");
        ctx.call_member(Access::Virtual, write, Some(&out), &[Value::Int(65)])
            .unwrap();
        out
    };
    session.collection_point().unwrap();
    {
        let mut ctx = session.enter();
        let write = member(output, "write", "(I)V");
        ctx.call_member(Access::Virtual, write, Some(&out), &[Value::Int(66)])
            .unwrap();
        ctx.call_member(
            Access::Virtual,
            member(output, "close", "()V"),
            Some(&out),
            &[],
        )
        .unwrap();
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        ctx.forget_stream(&out);
    }
    let before = session
        .with_host_io(|host| host.persistent_io_state())
        .unwrap();
    session.collection_point().unwrap();
    let after = session
        .with_host_io(|host| host.persistent_io_state())
        .unwrap();
    assert_eq!(
        before, after,
        "the session's files survive a collection point"
    );
    assert!(
        after.2.values().any(|bytes| bytes == &[65, 66]),
        "{after:?}"
    );
    let reads = {
        let mut ctx = session.enter();
        let stream = ctx.allocate(input).unwrap();
        ctx.retain(&stream);
        let open = member(input, "<init>", "(Ljava/lang/String;)V");
        ctx.call_member(
            Access::Constructor,
            open,
            Some(&stream),
            std::slice::from_ref(&path),
        )
        .unwrap();
        let reads = (0..3)
            .map(|_| {
                ctx.call_member(
                    Access::Virtual,
                    member(input, "read", "()I"),
                    Some(&stream),
                    &[],
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        reads
    };
    assert_eq!(reads, [Value::Int(65), Value::Int(66), Value::Int(-1)]);
    let published = session
        .with_host_io(|host| host.persistent_io_state().2)
        .unwrap();
    assert!(
        published.values().any(|bytes| bytes == &[65, 66]),
        "{published:?}"
    );
}

/// Realpack-r14 (docs/hotspot/scale.md, "Realpack r14"): an open model session holds the
/// resident heap, so a run made over the host inside it (the sandbox's whole-file calls,
/// `with_host_io`) adopts an empty heap. Before r14 that run numbered its objects from zero
/// and took the session's `java/util/ArrayList#0..n` keys and their host rows: its
/// `new ArrayList()` landed on a row the session had marked uncertain and was counted, and its
/// `add`s went into the session's lists. Every allocator now numbers past the host session's
/// allocation floor. The run's store also must not collect: its roots miss the session's
/// objects, and what it stored joins the session. On JDK 25 `Nested.fill()` gives 21,
/// `Nested.churn()` gives 1 and `Nested.box().value` is 42.
#[test]
fn a_run_inside_an_open_session_numbers_past_its_objects() {
    use horizon_native_java::Host;
    use horizon_native_java::hotspot_api::HostSession;
    let fixture = Fixture::build(
        "hotspot_nested_numbers",
        &[(
            "demo/Nested.java",
            include_str!("fixtures/hotspot_routes/Nested.java"),
        )],
    );
    let list = "java/util/ArrayList";
    let member = |name: &str, descriptor: &str| MethodRef {
        owner: list.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let key = |value: &Value| match value {
        Value::Host(handle) => handle.key().to_owned(),
        other => panic!("an ArrayList handle, not {other:?}"),
    };
    let mut session = HostSession::new(
        NativeJar::default(),
        StdHost::new(),
        Arc::new(Routes::default()),
    );
    // The session's lists: each holds one element, the first is marked uncertain (as a
    // counted call reaching it would), the others are certain.
    let lists = {
        let mut ctx = session.enter();
        (0..3)
            .map(|index| {
                let held = ctx.allocate(list).unwrap();
                ctx.retain(&held);
                ctx.call_member(
                    Access::Constructor,
                    member("<init>", "()V"),
                    Some(&held),
                    &[],
                )
                .unwrap();
                ctx.call_member(
                    Access::Virtual,
                    member("add", "(Ljava/lang/Object;)Z"),
                    Some(&held),
                    &[Value::Ref(Some(format!("outer-{index}")))],
                )
                .unwrap();
                held
            })
            .collect::<Vec<_>>()
    };
    let keys = lists.iter().map(key).collect::<Vec<_>>();
    assert!(
        keys.iter().any(|k| k == "java/util/ArrayList#0"),
        "{keys:?}"
    );
    <StdHost as Host>::mark_host_collection_uncertain(session.host_mut(), &keys[0]);
    let counted = session.host_mut().unknown_host_call_count();
    let collections = session.host_mut().collection_count();

    let (filled, churned, boxed) = session
        .with_host_io(|host| {
            let fill =
                fixture
                    .jar
                    .invoke_method_with_args("demo/Nested", "fill", "()I", None, &[], host);
            let churn =
                fixture
                    .jar
                    .invoke_method_with_args("demo/Nested", "churn", "()I", None, &[], host);
            let boxed = fixture.jar.invoke_method_with_args(
                "demo/Nested",
                "box",
                "()Ldemo/Nested$Box;",
                None,
                &[],
                host,
            );
            (fill, churn, boxed)
        })
        .unwrap();
    assert_eq!(filled.unwrap(), Value::Int(21));
    assert_eq!(churned.unwrap(), Value::Int(1));
    // What the nested run stored joins the session's heap: its object's field reads back.
    let boxed = boxed.unwrap();
    {
        let mut ctx = session.enter();
        ctx.retain(&boxed);
        let value = ctx
            .call_member(
                Access::GetField,
                MethodRef {
                    owner: "demo/Nested$Box".into(),
                    name: "value".into(),
                    descriptor: "I".into(),
                },
                Some(&boxed),
                &[],
            )
            .unwrap();
        assert_eq!(value, Value::Int(42), "{boxed:?}");
    }
    assert_eq!(
        session.host_mut().unknown_host_call_count(),
        counted,
        "the nested run took a row the session holds"
    );
    assert_eq!(
        session.host_mut().collection_count(),
        collections,
        "a run nested in the open session collected without the session's roots"
    );

    // The session's certain lists still hold exactly their own element.
    {
        let mut ctx = session.enter();
        for (index, held) in lists.iter().enumerate().skip(1) {
            let size = ctx
                .call_member(Access::Virtual, member("size", "()I"), Some(held), &[])
                .unwrap();
            assert_eq!(size, Value::Int(1), "{}", keys[index]);
            let first = ctx
                .call_member(
                    Access::Virtual,
                    member("get", "(I)Ljava/lang/Object;"),
                    Some(held),
                    &[Value::Int(0)],
                )
                .unwrap();
            assert_eq!(
                first,
                Value::Ref(Some(format!("outer-{index}"))),
                "{}",
                keys[index]
            );
        }
        assert_eq!(ctx.host().unknown_host_call_count(), counted);
    }
    session.collection_point().unwrap();
}

/// Review round 7 (F4, F5): a session seeded with the game's config directory and two files
/// written through the session's own `FileOutputStream`s (`p` holds `p`, `other` holds `o`).
mod round8_streams {
    use super::*;
    use horizon_native_java::Host;
    use horizon_native_java::hotspot_api::{HostContext, HostSession};

    pub(super) const P: &str = "config/r8-p.bin";
    pub(super) const OTHER: &str = "config/r8-other.bin";
    const OUTPUT: &str = "java/io/FileOutputStream";
    const INPUT: &str = "java/io/FileInputStream";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    pub(super) fn session() -> HostSession {
        let mut session = HostSession::new(
            NativeJar::default(),
            StdHost::new(),
            Arc::new(Routes::default()),
        );
        session
            .with_host_io(|host| {
                let (paths, files, bytes, mut dirs) = host.persistent_io_state();
                dirs.insert("/horizon/game/config".to_owned());
                host.store_persistent_io_state(paths, files, bytes, dirs)
            })
            .unwrap()
            .unwrap();
        {
            let mut ctx = session.enter();
            for (path, byte) in [(P, 112), (OTHER, 111)] {
                let out = ctx.allocate(OUTPUT).unwrap();
                ctx.retain(&out);
                ctx.call_member(
                    Access::Constructor,
                    member(OUTPUT, "<init>", "(Ljava/lang/String;)V"),
                    Some(&out),
                    &[Value::Ref(Some(path.into()))],
                )
                .unwrap();
                ctx.call_member(
                    Access::Virtual,
                    member(OUTPUT, "write", "(I)V"),
                    Some(&out),
                    &[Value::Int(byte)],
                )
                .unwrap();
                ctx.call_member(
                    Access::Virtual,
                    member(OUTPUT, "close", "()V"),
                    Some(&out),
                    &[],
                )
                .unwrap();
                ctx.forget_stream(&out);
            }
            assert_eq!(ctx.host().unknown_host_call_count(), 0);
        }
        session
    }

    /// A `FileInputStream` over `path`, constructed in `ctx`: `(stream, counts the open added)`.
    pub(super) fn open(ctx: &mut HostContext<'_, '_>, path: &str) -> (Value, usize) {
        let before = ctx.host().unknown_host_call_count();
        let stream = ctx.allocate(INPUT).unwrap();
        ctx.retain(&stream);
        let _ = ctx.call_member(
            Access::Constructor,
            member(INPUT, "<init>", "(Ljava/lang/String;)V"),
            Some(&stream),
            &[Value::Ref(Some(path.into()))],
        );
        let added = ctx.host().unknown_host_call_count() - before;
        (stream, added)
    }

    pub(super) fn read(ctx: &mut HostContext<'_, '_>, stream: &Value) -> Value {
        ctx.call_member(
            Access::Virtual,
            member(INPUT, "read", "()I"),
            Some(stream),
            &[],
        )
        .unwrap()
    }
}

/// Review round 7 (F4, B8): a reader Java collects before it was closed (`forget_stream`, as
/// the sandbox does when the stand-in's phantom reference is enqueued) leaves its file unknown:
/// a later open of it is counted, exactly as while the reader was open (rule 4), so the answer
/// does not depend on when the collector runs. Its sibling still answers. No epoch is involved.
/// Round 6 closed the collected reader and answered the reopen ("p" again).
#[test]
fn a_reader_collected_open_leaves_its_file_unknown_and_its_sibling_answered() {
    use round8_streams::*;
    let mut session = session();
    let mut ctx = session.enter();
    let (leaked, added) = open(&mut ctx, P);
    assert_eq!(added, 0);
    assert_eq!(read(&mut ctx, &leaked), Value::Int(112));
    ctx.forget_stream(&leaked);
    let (_, added) = open(&mut ctx, P);
    assert_eq!(
        added, 1,
        "the reopen of the collected reader's file is counted"
    );
    let (other, added) = open(&mut ctx, OTHER);
    assert_eq!(added, 0, "the sibling file still answers");
    assert_eq!(read(&mut ctx, &other), Value::Int(111));
}

/// Review round 7 (F4, B8): a stand-in whose constructor was counted registers no open file
/// (`register_counted_stream`), so whether a later call naming its file is counted does not
/// wait for Java to collect it: the sandbox marks the file unknown when it counts the open,
/// before and after the stand-in is collected. Round 6 registered the file as open, and
/// forgetting the stand-in closed it and answered the reopen.
#[test]
fn a_counted_stand_in_registers_no_open_file() {
    use round8_streams::*;
    let mut session = session();
    let mut ctx = session.enter();
    let stand_in = ctx.allocate("java/io/FileInputStream").unwrap();
    ctx.retain(&stand_in);
    ctx.register_counted_stream(&stand_in);
    let Value::Host(handle) = &stand_in else {
        panic!("{stand_in:?}")
    };
    assert_eq!(ctx.stream_file_of(handle.key()), None);
    let file = ctx.stream_file(Some(&Value::Ref(Some(P.into())))).unwrap();
    ctx.mark_file_unknown(&file);
    let (_, added) = open(&mut ctx, P);
    assert_eq!(added, 1, "open while the stand-in is live");
    ctx.forget_stream(&stand_in);
    let (_, added) = open(&mut ctx, P);
    assert_eq!(added, 1, "open after the stand-in was collected");
    let (other, added) = open(&mut ctx, OTHER);
    assert_eq!(added, 0);
    assert_eq!(read(&mut ctx, &other), Value::Int(111));
}

/// Review round 7 (F5): a call HotSpot counts on the model's behalf
/// (`record_unknown_host_call`, the bridge's metadata downgrade) sets the io epoch like any
/// counted call that is not file-inert: a later open of a known file is counted.
#[test]
fn a_recorded_unknown_host_call_sets_the_io_epoch() {
    use round8_streams::*;
    let mut session = session();
    let mut ctx = session.enter();
    ctx.record_unknown_host_call(&MethodRef {
        owner: "net/fabricmc/loader/api/ModContainer".into(),
        name: "getRootPaths".into(),
        descriptor: "()Ljava/util/List;".into(),
    })
    .unwrap();
    let (_, added) = open(&mut ctx, OTHER);
    assert_eq!(added, 1, "the epoch counts the open");
}

/// Realpack-r17 (`io_epoch.rs`, entry F): Mixin's `MixinService.getService()`, counted with no
/// operand (`Pure`), is file-inert: a later open of a known file is still answered. It is the
/// exact member only: Mixin's `getInstance()` (same class) and a `getService()` of another
/// class (a relocated copy) still set the epoch.
#[test]
fn mixin_get_service_counted_leaves_the_io_epoch_alone() {
    use horizon_native_java::OperandTier;
    use round8_streams::*;
    let get_service = MethodRef {
        owner: "org/spongepowered/asm/service/MixinService".into(),
        name: "getService".into(),
        descriptor: "()Lorg/spongepowered/asm/service/IMixinService;".into(),
    };
    let mut session = session();
    let mut ctx = session.enter();
    ctx.note_counted_call(&get_service, OperandTier::Pure);
    let (_, added) = open(&mut ctx, OTHER);
    assert_eq!(added, 0, "getService leaves the file model known");

    for near in [
        MethodRef {
            name: "getInstance".into(),
            descriptor: "()Lorg/spongepowered/asm/service/MixinService;".into(),
            ..get_service.clone()
        },
        MethodRef {
            owner: "com/example/shadow/org/spongepowered/asm/service/MixinService".into(),
            ..get_service.clone()
        },
    ] {
        let mut session = session();
        let mut ctx = session.enter();
        ctx.note_counted_call(&near, OperandTier::Pure);
        let (_, added) = open(&mut ctx, OTHER);
        assert_eq!(added, 1, "{}#{} sets the epoch", near.owner, near.name);
    }
}
