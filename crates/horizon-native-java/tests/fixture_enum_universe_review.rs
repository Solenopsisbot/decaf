//! Real 26.3 / loader 12.0.12 oracle for universe completeness and sparse enum maps.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const ORACLE: &str = include_str!("fixtures/enum_universe_review/java25.txt");
fn fixture(name: &str) -> Fixture {
    Fixture::build(
        name,
        &[
            (
                "demo/Probe.java",
                include_str!("fixtures/enum_universe_review/demo/Probe.java"),
            ),
            (
                "net/minecraft/world/entity/EquipmentSlot.java",
                include_str!(
                    "fixtures/enum_universe_review/net/minecraft/world/entity/EquipmentSlot.java"
                ),
            ),
            (
                "net/neoforged/fml/loading/FMLPaths.java",
                include_str!(
                    "fixtures/enum_universe_review/net/neoforged/fml/loading/FMLPaths.java"
                ),
            ),
            (
                "net/minecraft/client/ParticleStatus.java",
                include_str!(
                    "fixtures/enum_universe_review/net/minecraft/client/ParticleStatus.java"
                ),
            ),
        ],
    )
}

fn exact_cases(fixture: &Fixture, methods: &[&str]) {
    let mut failures = Vec::new();
    for method in methods {
        let expected = ORACLE
            .lines()
            .find_map(|line| {
                line.strip_prefix(method)
                    .and_then(|rest| rest.strip_prefix('='))
            })
            .unwrap();
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let matches = matches!(&answer, Ok(Value::Ref(Some(text))) if text == expected);
        let calls = host.unknown_host_calls();
        if !matches || !calls.is_empty() {
            failures.push(format!(
                "{method}: Java={expected:?}, native={answer:?}, counted={calls:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn equipment_slot_factories_use_the_complete_real_game_universe() {
    let fixture = fixture("enum-universe-review-game");
    exact_cases(
        &fixture,
        &[
            "slotAll",
            "slotComplement",
            "slotRange",
            "slotMapOrder",
            "slotAddAll",
        ],
    );
}

#[test]
fn sparse_enum_maps_keep_known_contents_exact() {
    let fixture = fixture("enum-universe-review-fml");
    exact_cases(
        &fixture,
        &["fmlSingle", "fmlOrder", "fmlCopies", "fmlPutAllOrder"],
    );
}

/// Runs `method` on a fresh host and checks that it refuses on the opaque
/// answer of `call` (#705: a counted reference is opaque, and its first
/// observation refuses), and that exactly `expected` was counted.
fn refused_with_exact_counts(
    fixture: &Fixture,
    method: &str,
    call: &str,
    expected: &[(&str, usize)],
) {
    let mut host = fixture.jar.seed_host(StdHost::new());
    let answer = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        method,
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    match &answer {
        Err(NativeError::UnknownValueUsed { call: used }) => assert_eq!(
            format!("{}#{}{}", used.owner, used.name, used.descriptor),
            call,
            "{method}"
        ),
        other => panic!("{method}: expected a refusal on {call}, got {other:?}"),
    }
    let expected: Vec<(String, usize)> = expected
        .iter()
        .map(|(call, count)| ((*call).to_owned(), *count))
        .collect();
    assert_eq!(host.unknown_host_calls(), expected, "{method}");
}

/// `FMLPaths.FMLCONFIG` is a counted static read. Since #705 its answer is
/// opaque, and `EnumMap.put` refuses on that key before it can write (or
/// taint) the map, so neither the `put` nor the later `size()` is reached.
/// The known enum class's `EnumMap` constructor still runs uncounted.
#[test]
fn unknown_keys_taint_a_sparse_enum_map() {
    let fixture = fixture("enum-universe-review-unknown");
    let config = "net/neoforged/fml/loading/FMLPaths#FMLCONFIGLnet/neoforged/fml/loading/FMLPaths;";
    refused_with_exact_counts(&fixture, "fmlUnknownKey", config, &[(config, 1)]);
}

/// `net/minecraft/client/ParticleStatus` is a name 26.3 does not have (its class is
/// `net/minecraft/server/level/ParticleStatus`), used here on purpose; no model lists it.
/// The counted `allOf` answers an opaque set (#705); its `size()` refuses.
#[test]
fn a_historical_owner_without_real_263_class_files_is_not_a_trusted_universe() {
    let fixture = fixture("enum-universe-review-excluded");
    let all_of = "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;";
    refused_with_exact_counts(&fixture, "excludedOwner", all_of, &[(all_of, 1)]);
}

/// Each counted factory answers an opaque set (#705), and the later `size()`
/// read refuses on it rather than answering a neutral count.
#[test]
fn partial_models_count_full_universe_operations_and_later_reads() {
    let fixture = fixture("enum-universe-review-partial");
    for (method, factory) in [
        ("fmlAll", "allOf(Ljava/lang/Class;)Ljava/util/EnumSet;"),
        (
            "fmlComplement",
            "complementOf(Ljava/util/EnumSet;)Ljava/util/EnumSet;",
        ),
        (
            "fmlRange",
            "range(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
    ] {
        let factory = format!("java/util/EnumSet#{factory}");
        refused_with_exact_counts(&fixture, method, &factory, &[(&factory, 1)]);
    }
}
