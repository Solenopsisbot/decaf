//! A native caller's field instructions and calls, checked against Probe.main on JDK 25.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::events::{EventContext, EventFacade, EventFiring, FacadeLevel, GameEvent};
use horizon_native_java::hotspot_api::{Access, Routes, with_host_context};
use horizon_native_java::{GameObject, NativeJar};
use horizon_native_java::{MethodRef, StdHost, Value};
use javac_fixture::Fixture;
use std::sync::Arc;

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
    let fixture = Fixture::build(
        "hotspot_routes",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/hotspot_routes/Probe.java"),
        )],
    );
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
