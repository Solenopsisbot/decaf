#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/jdk_calls/demo/Probe.java");
const LIB: &str = include_str!("fixtures/jdk_calls/lib/Calls.java");
const ORACLE: &str = include_str!("fixtures/jdk_calls/java25.txt");

fn guava_jar() -> std::path::PathBuf {
    javac_fixture::required_real_jar(&["GUAVA_26_JAR", "GUAVA_JAR"])
}

#[test]
#[ignore = "requires the real Guava jar in GUAVA_26_JAR or GUAVA_JAR"]
fn jdk_and_guava_calls_match_java25() {
    let guava = guava_jar();
    let fixture = Fixture::build_with_lib_classpath(
        "jdk-calls",
        &[("demo/Probe.java", PROBE), ("lib/Calls.java", LIB)],
        &guava,
    );
    for method in [
        "enumSet",
        "streamArray",
        "enumValuesStream",
        "arrayMap",
        "hashMap",
        "linkedMap",
        "enumContracts",
        "jarCollectionStream",
        "toCollectionJarOverride",
    ] {
        let expected = ORACLE
            .lines()
            .find_map(|line| line.strip_prefix(method)?.strip_prefix('='))
            .unwrap();
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        host.link_jar("calls", fixture.lib.as_ref().unwrap())
            .unwrap();
        // Keep Guava on the linked class path too: real packs may execute the
        // library's bytecode, while the runtime must still dispatch its
        // modelled collection contracts from a library caller.
        let guava_link = horizon_native_java::NativeJar::from_path(&guava).unwrap();
        host.link_jar("guava", &guava_link).unwrap();
        assert_eq!(fixture.text_on(&mut host, method), expected, "{method}");
        assert!(
            host.unknown_host_calls().is_empty(),
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

#[test]
#[ignore = "requires the real Guava jar in GUAVA_26_JAR or GUAVA_JAR"]
fn unknown_jdk_enum_classes_are_counted() {
    let guava = guava_jar();
    let fixture = Fixture::build_with_lib_classpath(
        "jdk-calls-outside-enum",
        &[("demo/Probe.java", PROBE), ("lib/Calls.java", LIB)],
        &guava,
    );
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    host.link_jar("calls", fixture.lib.as_ref().unwrap())
        .unwrap();
    let guava_link = horizon_native_java::NativeJar::from_path(&guava).unwrap();
    host.link_jar("guava", &guava_link).unwrap();
    // Neither a counted factory's placeholder nor its text is an exact Java answer.
    fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "enumOutsideClasses",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    let calls = host.unknown_host_calls();
    for expected in [
        "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
        "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
    ] {
        assert!(
            calls
                .iter()
                .any(|(call, count)| call == expected && *count >= 2),
            "{expected}: {calls:?}"
        );
    }
}
