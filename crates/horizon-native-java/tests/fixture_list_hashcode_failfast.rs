//! Host list `hashCode` must preserve JDK 25's per-class fail-fast behavior
//! when an element's jar `hashCode` mutates the backing collection.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/list_hashcode_failfast/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/list_hashcode_failfast/java25.txt");

fn expected(method: &str) -> &'static str {
    ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(method)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {method}"))
}

#[test]
fn list_hashcode_matches_jdk_25_fail_fast_and_snapshot_rules() {
    let fixture = Fixture::build("list-hashcode-failfast", &[("demo/Probe.java", PROBE)]);
    let methods = [
        "plainArray",
        "plainLinked",
        "plainVector",
        "plainCow",
        "plainSync",
        "plainUnmod",
        "plainOf",
        "plainArrays",
        "plainCopies",
        "firstArray",
        "lastArray",
        "firstLinked",
        "lastLinked",
        "firstVector",
        "lastVector",
        "firstCow",
        "lastCow",
        "firstSync",
        "lastSync",
        "firstUnmod",
        "lastUnmod",
        "subArray",
        "subLinked",
        "subVector",
        "subCow",
        "subSync",
        "subUnmod",
        "immutableSub",
        "arraysSub",
    ];
    for method in methods {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let actual = fixture.text_on(&mut host, method);
        eprintln!(
            "{method}: actual={actual:?} expected={:?} unknown={:?}",
            expected(method),
            host.unknown_host_calls()
        );
        assert_eq!(actual, expected(method), "{method}");
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}
