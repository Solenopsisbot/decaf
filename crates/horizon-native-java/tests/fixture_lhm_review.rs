//! JDK 25 regressions for aliased putAll and counted removeEldestEntry writes.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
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
