//! Real 26.3 / loader 12.0.12 oracle for universe completeness and sparse enum maps.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{StdHost, Value};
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

#[test]
fn unknown_keys_taint_a_sparse_enum_map() {
    let fixture = fixture("enum-universe-review-unknown");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let _neutral = fixture.text_on(&mut host, "fmlUnknownKey");
    let calls = host.unknown_host_calls();
    for expected in [
        "net/neoforged/fml/loading/FMLPaths#FMLCONFIGLnet/neoforged/fml/loading/FMLPaths;",
        "java/util/EnumMap#put(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;",
        "java/util/EnumMap#size()I",
    ] {
        assert!(
            calls
                .iter()
                .any(|(call, count)| call == expected && *count == 1),
            "{expected}: {calls:?}"
        );
    }
    assert!(
        !calls
            .iter()
            .any(|(call, _)| call.contains("EnumMap#<init>")),
        "known enum class constructor was counted: {calls:?}"
    );
}

#[test]
fn a_historical_owner_without_real_263_class_files_is_not_a_trusted_universe() {
    let fixture = fixture("enum-universe-review-excluded");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let _neutral = fixture.text_on(&mut host, "excludedOwner");
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            (
                "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;".into(),
                1
            ),
            ("java/util/EnumSet#size()I".into(), 1),
        ]
    );
}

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
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _neutral = fixture.text_on(&mut host, method);
        let mut expected = vec![
            (format!("java/util/EnumSet#{factory}"), 1),
            ("java/util/EnumSet#size()I".into(), 1),
        ];
        expected.sort();
        assert_eq!(host.unknown_host_calls(), expected, "{method}");
    }
}
