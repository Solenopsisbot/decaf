//! A jar enum constant stored or copied into an array of a type it is not
//! throws Java's exception (`array_store.rs`), as its cast already did. The
//! store used to pass silently into an array of a JDK type (`Runnable[]`,
//! `Number[]`), and was counted into one of a jar type.
//!
//! `fixtures/jar_enum_store/demo/Probe.java` runs unchanged on both sides (its
//! `main` on Java 25 is `java25.txt`).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::hotspot_api::{Access, HostSession, Routes};
use horizon_native_java::{
    GameMixins, HostKind, HostRef, LaunchMixinDecisions, MethodRef, StdHost, Value,
};
use javac_fixture::Fixture;
use std::sync::Arc;

/// Java 25.0.4.1, `javac --release 21`, the same on two runs.
const ORACLE: &str = include_str!("fixtures/jar_enum_store/java25.txt");

const PROBE: (&str, &str) = (
    "demo/Probe.java",
    include_str!("fixtures/jar_enum_store/demo/Probe.java"),
);

/// `Far`'s interface: compiled with the probe, but not in its jar (only `demo/`
/// is packed).
const UNHELD: (&str, &str) = (
    "missing/Runs.java",
    include_str!("fixtures/jar_enum_store/missing/Runs.java"),
);

/// The probe with a Mixin that adds `Marker` and `Runnable` to `Woven`.
fn mixin_fixture(test: &str) -> Fixture {
    Fixture::build_with_mod_json_and_extra(
        test,
        &[
            PROBE,
            UNHELD,
            (
                "demo/mixin/Edit.java",
                "package demo.mixin;
@org.spongepowered.asm.mixin.Mixin(demo.Probe.Woven.class)
public abstract class Edit implements demo.Probe.Marker, Runnable { public void run() {} }",
            ),
            (
                "org/spongepowered/asm/mixin/Mixin.java",
                "package org.spongepowered.asm.mixin;
import java.lang.annotation.*;
@Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE)
public @interface Mixin { Class<?>[] value() default {}; }",
            ),
        ],
        r#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
        &[(
            "demo.mixins.json",
            br#"{"package":"demo.mixin","mixins":["Edit"]}"#,
        )],
    )
}

/// The constant of `Probe.<name>`, handed in so that no test initializes a
/// class the Mixin targets.
fn constant(name: &str) -> Value {
    Value::Host(HostRef::new(
        HostKind::JarObject,
        format!("demo/Probe${name}#1"),
    ))
}

/// - `plain`: an enum with no interface, into 8 types it is not and 6 it is;
/// - `interfaces`: declared and inherited interfaces fit, a constant with a body
///   included;
/// - `bodies`: the exception names the constant's own class (`Probe$Op$1`);
/// - `arraycopies`: the elements before the first misfit are copied;
/// - `copies`: `Arrays.copyOf`, `ArrayList.toArray`, `Array.set`, `Arrays.fill`;
/// - `spelled`: a `String` spelled like a constant's marker is no constant, and
///   doesn't decide the constant's own store.
#[test]
fn jar_enum_stores_and_copies_answer_as_java_25() {
    let fixture = Fixture::build("jar-enum-store", &[PROBE, UNHELD]);
    let mut failures = Vec::new();
    for method in [
        "plain",
        "interfaces",
        "bodies",
        "arraycopies",
        "copies",
        "spelled",
    ] {
        let java = ORACLE
            .lines()
            .find_map(|line| line.strip_prefix(method)?.strip_prefix('='))
            .unwrap();
        let mut host = fixture.jar.seed_host(StdHost::new());
        let ours = fixture.text_on(&mut host, method);
        let unknown = host.unknown_host_calls();
        if ours != java || !unknown.is_empty() {
            failures.push(format!(
                "{method}\n  java: {java}\n  ours: {ours}\n  unknown: {unknown:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// An interface that nothing here describes, or that a Mixin may still add,
/// never makes a store throw. The superclass chain still rules a class out.
/// Java 25 gives the uncounted answers, with `Woven`'s two interfaces declared.
#[test]
fn an_unproved_interface_leaves_a_jar_enum_store_undecided() {
    let fixture = mixin_fixture("jar-enum-store-undecided");
    for (state, selection) in [
        ("absent", GameMixins::Absent),
        ("pending", GameMixins::Pending),
    ] {
        let pending = usize::from(state == "pending");
        for (name, method, stored, counted) in [
            ("Plain", "runnable", 0, 0),
            ("Plain", "marker", 0, 0),
            ("Plain", "number", 0, 0),
            // `missing.Runs` extends Runnable, which only its class file says.
            ("Far", "runnable", 1, 0),
            ("Far", "marker", 1, 1),
            ("Far", "number", 0, 0),
            ("Woven", "runnable", 1, 0),
            ("Woven", "marker", 1, pending),
            ("Woven", "number", 0, 0),
        ] {
            let mut host = fixture.jar.seed_host(StdHost::new());
            host.install_game_mixins(selection.clone());
            let result = fixture.jar.invoke_method_with_args(
                "demo/Probe",
                method,
                "(Ljava/lang/Object;)I",
                None,
                &[constant(name)],
                &mut host,
            );
            let calls = host.unknown_host_calls();
            let case = format!("{state}/{name}/{method}: {calls:?}");
            assert_eq!(result.unwrap(), Value::Int(stored), "{case}");
            assert_eq!(calls.len(), counted, "{case}");
        }
    }
}

/// One session asks the same question under each Mixin selection it is given:
/// the verdict kept for a store loop does not outlive its selection.
#[test]
fn a_new_mixin_selection_decides_the_next_store_again() {
    let fixture = mixin_fixture("jar-enum-store-session");
    let host = fixture.jar.seed_host(StdHost::new());
    let mut session = HostSession::new(fixture.jar.clone(), host, Arc::new(Routes::default()));
    let store = |session: &mut HostSession| {
        let mut context = session.enter();
        let before = context.host().unknown_host_call_count();
        let stored = context
            .call_member(
                Access::Static,
                MethodRef {
                    owner: "demo/Probe".into(),
                    name: "marker".into(),
                    descriptor: "(Ljava/lang/Object;)I".into(),
                },
                None,
                &[constant("Woven")],
            )
            .unwrap();
        let counted = context.host().unknown_host_call_count() - before;
        (stored, counted)
    };
    let decisions = |targets: &str| {
        LaunchMixinDecisions::parse(&[format!("demo.mixin.Edit\t1\t{targets}")]).unwrap()
    };

    assert_eq!(store(&mut session), (Value::Int(1), 0), "absent");
    session.host_mut().install_game_mixins(GameMixins::Pending);
    assert_eq!(store(&mut session), (Value::Int(1), 1), "pending");
    session.host_mut().install_game_mixins(GameMixins::Absent);
    assert_eq!(store(&mut session), (Value::Int(1), 0), "absent again");
    session.follow_launch_mixin_decisions(decisions(""));
    assert_eq!(store(&mut session), (Value::Int(0), 0), "declined");
    session.follow_launch_mixin_decisions(decisions("demo.Probe$Woven"));
    assert_eq!(store(&mut session), (Value::Int(1), 0), "selected");
}
