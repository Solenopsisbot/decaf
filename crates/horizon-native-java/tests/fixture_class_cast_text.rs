//! A failed `Class.cast` names the object's Java class, as Java 25 does, not
//! the internal key the runtime files the object under (`JarObject
//! "demo/Probe#0"`).
//!
//! `fixtures/class_cast_text/demo/Probe.java` runs unchanged on both sides
//! (its `main` on Java 25 is `java25.txt`).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{
    GameMixins, HostKind, HostRef, LaunchMixinDecisions, NativeError, StdHost, Value,
};

const ORACLE: &str = include_str!("fixtures/class_cast_text/java25.txt");

/// The enum is compiled against but left out of the jar (only `demo/` is
/// packed): its constants are the host's.
const SOURCES: &[(&str, &str)] = &[
    (
        "demo/Probe.java",
        include_str!("fixtures/class_cast_text/demo/Probe.java"),
    ),
    (
        "net/minecraft/world/entity/MobCategory.java",
        include_str!(
            "fixtures/entity_registration/stubs/net/minecraft/world/entity/MobCategory.java"
        ),
    ),
];

fn expected(method: &str) -> &'static str {
    ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(method)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {method}"))
}

/// Jar objects, a record, enum constants (one with a class body), a JDK
/// object the jar built, the host's `MobCategory` and text spelling a key:
/// each message is Java's, with nothing counted.
#[test]
fn a_failed_class_cast_names_the_java_class() {
    let fixture = javac_fixture::Fixture::build("class-cast-text", SOURCES);
    let mut failures = Vec::new();
    for method in [
        "object",
        "record",
        "constant",
        "constantWithBody",
        "list",
        "category",
        "categoryMarker",
        "text",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let text = fixture.text_on(&mut host, method);
        let unknown = host.unknown_host_calls();
        if text != expected(method) || !unknown.is_empty() {
            failures.push(format!(
                "{method}\n  java:   {}\n  native: {text}\n  unknown: {unknown:?}",
                expected(method)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Once a Mixin selection is installed, whether the host's enum has a jar
/// interface is not known here. That cast stays counted and is not turned
/// into a named failure.
#[test]
fn an_undecided_class_cast_stays_counted() {
    let fixture = javac_fixture::Fixture::build("class-cast-text-counted", SOURCES);
    let mut host = fixture.jar.seed_host(StdHost::new());
    host.set_launch_mixin_decisions(LaunchMixinDecisions::default());
    host.install_game_mixins(GameMixins::Selected(Default::default()));
    // The probe compares the result to the input. Using a counted
    // placeholder in that comparison must stop the interpreter.
    let answer = fixture.jar.invoke_method(
        "demo/Probe",
        "categoryMarker",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    assert!(
        matches!(
            &answer,
            Err(NativeError::UnknownValueUsed { call })
                if call.owner == "java/lang/Class" && call.name == "cast"
        ),
        "{answer:?}"
    );
    assert_eq!(
        host.unknown_host_calls(),
        [(
            "java/lang/Class#cast(Ljava/lang/Object;)Ljava/lang/Object;".to_owned(),
            1
        )]
    );
}

/// A model's stand-in, a class the runtime does not hold and text spelling an
/// enum constant have no known Java class, so the message claims none.
#[test]
fn a_class_cast_does_not_invent_a_java_class() {
    let fixture = javac_fixture::Fixture::build("class-cast-text-unnamed", SOURCES);
    let object = |key: &str| Value::Host(HostRef::new(HostKind::JarObject, key));
    for (value, name) in [
        (object("future#1"), "future"),
        (object("java/util/Map$Entry#1"), "java.util.Map$Entry"),
        (object("demo/Probe$Marker#1"), "demo.Probe$Marker"),
        (object("demo/Missing#1"), "demo.Missing"),
        (
            Value::Ref(Some("enum/demo/Probe$Local/PLAIN".into())),
            "demo.Probe$Local",
        ),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "toProbe",
            "(Ljava/lang/Object;)Ljava/lang/String;",
            None,
            std::slice::from_ref(&value),
            &mut host,
        );
        let text = match answer {
            Ok(Value::Ref(Some(text))) => text,
            other => panic!("{value:?}: {other:?}"),
        };
        assert!(
            !text.starts_with(&format!("Cannot cast {name} to")),
            "{value:?}: {text}"
        );
    }
}
