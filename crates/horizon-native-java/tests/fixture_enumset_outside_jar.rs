//! Java 25 factory rows and explicit counted rows for enum universes outside the jar.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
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

#[test]
fn unknown_universes_count_each_factory_and_each_later_read() {
    let fixture = fixture("enumset-outside-jar-counted");
    // Explicit counted rows: check every arity and both copy overloads separately.
    let rows = [
        (
            "jdkAll",
            "EnumSet",
            "allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        ),
        (
            "jdkNone",
            "EnumSet",
            "noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        ),
        (
            "jdkRange",
            "EnumSet",
            "range(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkOf1",
            "EnumSet",
            "of(Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkOf2",
            "EnumSet",
            "of(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkOf3",
            "EnumSet",
            "of(Ljava/lang/Enum;Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkOf4",
            "EnumSet",
            "of(Ljava/lang/Enum;Ljava/lang/Enum;Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkOf5",
            "EnumSet",
            "of(Ljava/lang/Enum;Ljava/lang/Enum;Ljava/lang/Enum;Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkVarargs",
            "EnumSet",
            "of(Ljava/lang/Enum;[Ljava/lang/Enum;)Ljava/util/EnumSet;",
        ),
        (
            "jdkComplement",
            "EnumSet",
            "complementOf(Ljava/util/EnumSet;)Ljava/util/EnumSet;",
        ),
        (
            "jdkCopyCollection",
            "EnumSet",
            "copyOf(Ljava/util/Collection;)Ljava/util/EnumSet;",
        ),
        (
            "jdkCopySet",
            "EnumSet",
            "copyOf(Ljava/util/EnumSet;)Ljava/util/EnumSet;",
        ),
        ("jdkMapClass", "EnumMap", "<init>(Ljava/lang/Class;)V"),
        ("jdkMapMap", "EnumMap", "<init>(Ljava/util/Map;)V"),
        ("jdkMapEnumMap", "EnumMap", "<init>(Ljava/util/EnumMap;)V"),
        (
            "libraryAll",
            "EnumSet",
            "allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        ),
        (
            "libraryNone",
            "EnumSet",
            "noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        ),
        ("libraryMap", "EnumMap", "<init>(Ljava/lang/Class;)V"),
        ("fmlMapClass", "EnumMap", "<init>(Ljava/lang/Class;)V"),
        (
            "unknownClassAll",
            "EnumSet",
            "allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        ),
        (
            "unknownClassNone",
            "EnumSet",
            "noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        ),
        ("unknownClassMap", "EnumMap", "<init>(Ljava/lang/Class;)V"),
    ];
    for (method, owner, factory) in rows {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let before = host.unknown_host_calls();
        let _neutral = fixture.text_on(&mut host, method);
        let calls = host.unknown_host_calls();
        assert_ne!(calls, before, "{method}");
        let factory = format!("java/util/{owner}#{factory}");
        let read = format!("java/util/{owner}#size()I");
        for expected in [factory, read] {
            assert!(
                calls
                    .iter()
                    .any(|(call, count)| call == &expected && *count > 0),
                "{method}: missing {expected}: {calls:?}"
            );
        }
    }
}
