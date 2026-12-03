//! JDK 25 regressions for aliased putAll and counted removeEldestEntry writes.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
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
        for (method, suffix) in [
            ("readMap", "Read"),
            ("readSize", "Size"),
            ("readEntries", "Entries"),
        ] {
            let row = format!("{prefix}{suffix}");
            let before = host.unknown_host_call_count();
            let value = fixture
                .jar
                .invoke_method_with_args(
                    "demo/Probe",
                    method,
                    "(Ljava/util/Map;)Ljava/lang/String;",
                    None,
                    std::slice::from_ref(&map),
                    &mut host,
                )
                .unwrap();
            let actual = match value {
                Value::Ref(Some(text)) => text,
                other => format!("{other:?}"),
            };
            let after = host.unknown_host_call_count();
            eprintln!(
                "{factory}/{method}: Java25={} Decaf={actual} unknown_delta={}",
                expected(&row),
                after - before
            );
            assert!(
                after > before,
                "{factory}/{method}: counted eviction must taint later reads, Java25={} Decaf={actual}, unknown_delta={}",
                expected(&row),
                after - before
            );
        }
    }
}
