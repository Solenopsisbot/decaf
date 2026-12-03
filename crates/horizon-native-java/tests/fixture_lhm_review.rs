//! JDK 25 regressions for aliased putAll and counted removeEldestEntry writes.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{HostKind, NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/lhm_review/Probe.java");
const JAVA25: &str = include_str!("fixtures/lhm_review/java25.txt");

fn fixture() -> Fixture {
    Fixture::build("lhm-review", &[("demo/Probe.java", PROBE)])
}

fn expected(name: &str) -> &str {
    JAVA25
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("missing oracle row {name}"))
}

#[test]
fn put_all_self_and_wrapped_self_match_jdk25() {
    let fixture = fixture();
    let mut failures = Vec::new();
    for method in [
        "selfPutAll",
        "unmodifiableSelfPutAll",
        "synchronizedSelfPutAll",
        "nestedSelfPutAll",
        "independentCopyPutAll",
        "singleSelfPutAll",
        "insertionSelfPutAll",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let actual = fixture.text_on(&mut host, method);
        let count = host.unknown_host_call_count();
        eprintln!(
            "{method}: Java25={} Decaf={actual} unknown={count}",
            expected(method)
        );
        if actual != expected(method) || count != 0 {
            failures.push(format!(
                "{method}: expected {} with 0 unknown calls, got {actual} with {count}",
                expected(method)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn counted_eldest_callback_taints_reads_in_separate_invocations() {
    let fixture = fixture();
    for (factory, prefix) in [
        ("makeLru", "lru"),
        ("makeLruPutIfAbsent", "lruAbsent"),
        ("makeLruPutAll", "lruAll"),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let map = fixture
            .jar
            .invoke_method_with_args(
                "demo/Probe",
                factory,
                "()Ljava/util/Map;",
                None,
                &[],
                &mut host,
            )
            .unwrap();
        assert!(
            host.unknown_host_call_count() > 0,
            "{factory}: removeEldestEntry writes must count"
        );
        // Each later read counts exactly once. Since #705 the counted answers
        // are opaque references: `toString()` comes back as the opaque value
        // itself, `"size=" + size()` concatenates a counted int placeholder,
        // and `entrySet().toString()` refuses when it observes the opaque set.
        for (method, suffix, counted) in [
            (
                "readMap",
                "Read",
                "java/util/Map#toString()Ljava/lang/String;",
            ),
            ("readSize", "Size", "java/util/Map#size()I"),
            (
                "readEntries",
                "Entries",
                "java/util/Map#entrySet()Ljava/util/Set;",
            ),
        ] {
            let row = format!("{prefix}{suffix}");
            let before = host.unknown_host_calls();
            let before_count = host.unknown_host_call_count();
            let value = fixture.jar.invoke_method_with_args(
                "demo/Probe",
                method,
                "(Ljava/util/Map;)Ljava/lang/String;",
                None,
                std::slice::from_ref(&map),
                &mut host,
            );
            eprintln!(
                "{factory}/{method}: Java25={} Decaf={value:?}",
                expected(&row)
            );
            match (method, &value) {
                ("readMap", Ok(Value::Host(handle))) => {
                    assert_eq!(handle.kind(), HostKind::UnknownValue, "{factory}/{method}")
                }
                ("readSize", Ok(Value::Ref(Some(_)))) => {}
                ("readEntries", Err(NativeError::UnknownValueUsed { call })) => assert_eq!(
                    format!("{}#{}{}", call.owner, call.name, call.descriptor),
                    counted,
                    "{factory}/{method}"
                ),
                _ => panic!("{factory}/{method}: unexpected {value:?}"),
            }
            // Exactly one more counted call, and it is this read's.
            assert_eq!(
                host.unknown_host_call_count(),
                before_count + 1,
                "{factory}/{method}: counted eviction must taint later reads, Java25={}",
                expected(&row)
            );
            let count_of = |calls: &[(String, usize)]| {
                calls
                    .iter()
                    .find(|(call, _)| call == counted)
                    .map_or(0, |(_, count)| *count)
            };
            assert_eq!(
                count_of(&host.unknown_host_calls()),
                count_of(&before) + 1,
                "{factory}/{method}"
            );
        }
    }
}
