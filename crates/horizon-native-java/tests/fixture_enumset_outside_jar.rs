//! Java 25 factory rows and explicit counted rows for enum universes outside the jar.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/enumset_outside_jar/demo/Probe.java");
const DIRECTION: &str =
    include_str!("fixtures/enumset_outside_jar/net/minecraft/core/Direction.java");
const LIBRARY: &str = include_str!("fixtures/enumset_outside_jar/outside/LibraryEnum.java");
const FML_PATHS: &str =
    include_str!("fixtures/enumset_outside_jar/net/neoforged/fml/loading/FMLPaths.java");
const ORACLE: &str = include_str!("fixtures/enumset_outside_jar/java25.txt");

fn fixture(name: &str) -> Fixture {
    // Only demo ships. Direction uses the runtime's complete captured list;
    // the library enum intentionally has neither a class file nor a model.
    Fixture::build(
        name,
        &[
            ("demo/Probe.java", PROBE),
            ("net/minecraft/core/Direction.java", DIRECTION),
            ("outside/LibraryEnum.java", LIBRARY),
            ("net/neoforged/fml/loading/FMLPaths.java", FML_PATHS),
        ],
    )
}

#[test]
fn known_universes_match_java25_without_counting() {
    let fixture = fixture("enumset-outside-jar-exact");
    for row in ORACLE.lines() {
        let (method, expected) = row.split_once('=').unwrap();
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(fixture.text_on(&mut host, method), expected, "{method}");
        assert!(
            host.unknown_host_calls().is_empty(),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

/// What a counted row must do on the combined tree: the factory's (or an
/// earlier counted call's) answer is an opaque placeholder since #705, so the
/// first observation of it refuses, naming the counted call it came from.
/// `EnumMap` constructors return nothing to observe, so their rows still run to
/// a counted `size()` and answer its neutral placeholder.
enum Outcome {
    /// `NativeError::UnknownValueUsed` naming this counted call.
    Refused(&'static str),
    /// A neutral counted answer (not the JVM's, so its text is not asserted).
    Neutral,
}
use Outcome::{Neutral, Refused};

#[test]
fn unknown_universes_count_each_factory_and_each_later_read() {
    let fixture = fixture("enumset-outside-jar-counted");
    // Explicit counted rows: check every arity and both copy overloads separately,
    // each with the exact counted calls of a fresh host.
    //
    // Since #705 a counted reference is opaque. `Thread.State` constants are
    // themselves counted static reads, so the `EnumSet.of` rows refuse at the
    // first constant they pass (an array store, for the varargs row) before
    // the factory runs; every other `EnumSet` row refuses at the `size()` read
    // of the counted factory's set. The old "and its later read counts" check
    // is that refusal: no later read of the set can answer.
    let rows: &[(&str, Outcome, &[(&str, usize)])] = &[
        (
            "jdkAll",
            Refused("java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[(
                "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1,
            )],
        ),
        (
            "jdkNone",
            Refused("java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[(
                "java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1,
            )],
        ),
        (
            "jdkRange",
            Refused("java/util/EnumSet#range(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;"),
            &[
                ("java/time/DayOfWeek#MONDAYLjava/time/DayOfWeek;", 1),
                ("java/time/DayOfWeek#WEDNESDAYLjava/time/DayOfWeek;", 1),
                (
                    "java/util/EnumSet#range(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
                    1,
                ),
            ],
        ),
        (
            "jdkOf1",
            Refused("java/lang/Thread$State#NEWLjava/lang/Thread$State;"),
            &[("java/lang/Thread$State#NEWLjava/lang/Thread$State;", 1)],
        ),
        (
            "jdkOf2",
            Refused("java/lang/Thread$State#NEWLjava/lang/Thread$State;"),
            &[
                ("java/lang/Thread$State#NEWLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#RUNNABLELjava/lang/Thread$State;", 1),
            ],
        ),
        (
            "jdkOf3",
            Refused("java/lang/Thread$State#NEWLjava/lang/Thread$State;"),
            &[
                ("java/lang/Thread$State#BLOCKEDLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#NEWLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#RUNNABLELjava/lang/Thread$State;", 1),
            ],
        ),
        (
            "jdkOf4",
            Refused("java/lang/Thread$State#NEWLjava/lang/Thread$State;"),
            &[
                ("java/lang/Thread$State#BLOCKEDLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#NEWLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#RUNNABLELjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#WAITINGLjava/lang/Thread$State;", 1),
            ],
        ),
        (
            "jdkOf5",
            Refused("java/lang/Thread$State#NEWLjava/lang/Thread$State;"),
            &[
                ("java/lang/Thread$State#BLOCKEDLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#NEWLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#RUNNABLELjava/lang/Thread$State;", 1),
                (
                    "java/lang/Thread$State#TIMED_WAITINGLjava/lang/Thread$State;",
                    1,
                ),
                ("java/lang/Thread$State#WAITINGLjava/lang/Thread$State;", 1),
            ],
        ),
        (
            "jdkVarargs",
            Refused("java/lang/Thread$State#RUNNABLELjava/lang/Thread$State;"),
            &[
                ("java/lang/Thread$State#NEWLjava/lang/Thread$State;", 1),
                ("java/lang/Thread$State#RUNNABLELjava/lang/Thread$State;", 1),
            ],
        ),
        (
            "jdkComplement",
            Refused("java/util/EnumSet#complementOf(Ljava/util/EnumSet;)Ljava/util/EnumSet;"),
            &[
                (
                    "java/util/EnumSet#complementOf(Ljava/util/EnumSet;)Ljava/util/EnumSet;",
                    1,
                ),
                (
                    "java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                    1,
                ),
            ],
        ),
        (
            "jdkCopyCollection",
            Refused("java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[(
                "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1,
            )],
        ),
        (
            "jdkCopySet",
            Refused("java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[(
                "java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1,
            )],
        ),
        (
            "jdkMapClass",
            Neutral,
            &[
                ("java/util/EnumMap#<init>(Ljava/lang/Class;)V", 1),
                ("java/util/EnumMap#size()I", 1),
            ],
        ),
        (
            "jdkMapMap",
            Neutral,
            &[
                ("java/util/EnumMap#<init>(Ljava/lang/Class;)V", 1),
                ("java/util/EnumMap#<init>(Ljava/util/Map;)V", 1),
                ("java/util/EnumMap#size()I", 1),
            ],
        ),
        (
            "jdkMapEnumMap",
            Neutral,
            &[
                ("java/util/EnumMap#<init>(Ljava/lang/Class;)V", 1),
                ("java/util/EnumMap#<init>(Ljava/util/EnumMap;)V", 1),
                ("java/util/EnumMap#size()I", 1),
            ],
        ),
        (
            "libraryAll",
            Refused("java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[(
                "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1,
            )],
        ),
        (
            "libraryNone",
            Refused("java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[(
                "java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1,
            )],
        ),
        (
            "libraryMap",
            Neutral,
            &[
                ("java/util/EnumMap#<init>(Ljava/lang/Class;)V", 1),
                ("java/util/EnumMap#size()I", 1),
            ],
        ),
        (
            "unknownClassAll",
            Refused("java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[
                (
                    "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                    1,
                ),
                ("outside/LibraryEnum#type()Ljava/lang/Class;", 1),
            ],
        ),
        (
            "unknownClassNone",
            Refused("java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
            &[
                (
                    "java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                    1,
                ),
                ("outside/LibraryEnum#type()Ljava/lang/Class;", 1),
            ],
        ),
        (
            "unknownClassMap",
            Refused("outside/LibraryEnum#type()Ljava/lang/Class;"),
            &[("outside/LibraryEnum#type()Ljava/lang/Class;", 1)],
        ),
    ];
    for (method, outcome, expected) in rows {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        match (outcome, &answer) {
            (Refused(call), Err(NativeError::UnknownValueUsed { call: used })) => assert_eq!(
                format!("{}#{}{}", used.owner, used.name, used.descriptor),
                *call,
                "{method}"
            ),
            (Neutral, Ok(Value::Ref(Some(_)))) => {}
            _ => panic!("{method}: unexpected {answer:?}"),
        }
        let expected: Vec<(String, usize)> = expected
            .iter()
            .map(|(call, count)| ((*call).to_owned(), *count))
            .collect();
        assert_eq!(host.unknown_host_calls(), expected, "{method}");
    }
}
