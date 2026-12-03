//! Reachability and late-view observations, including Java 25 sequenced interfaces.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{Host, StdHost};
const PROBE: &str = include_str!("fixtures/reachable_review/Probe.java");
const MUTATOR: &str = include_str!("fixtures/reachable_review/Mutator.java");
const METADATA: &str = include_str!("fixtures/reachable_review/ModMetadata.java");
const ORACLE: &str = include_str!("fixtures/reachable_review/java25.txt");
#[test]
fn escaped_and_derived_collections_count_every_later_read() {
    let fixture = javac_fixture::Fixture::build(
        "reachable-review",
        &[
            ("demo/Probe.java", PROBE),
            ("lib/Mutator.java", MUTATOR),
            (
                "net/fabricmc/loader/api/metadata/ModMetadata.java",
                METADATA,
            ),
        ],
    );
    let mut failures = Vec::new();
    for line in ORACLE.lines() {
        let (name, java) = line.split_once('=').unwrap();
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            name,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls = host.unknown_host_calls();
        let read = if name == "opaqueResultText" {
            "#toString("
        } else if name == "opaqueResultString" {
            "#valueOf("
        } else if name == "streamView" {
            "#count("
        } else if name == "entryValue" {
            "#getValue("
        } else {
            "#size("
        };
        let count: usize = calls
            .iter()
            .filter(|(call, _)| call.contains(read))
            .map(|(_, n)| n)
            .sum();
        eprintln!(
            "{name}: Java={java}, Decaf={answer:?}, later_read_counts={count}, calls={calls:?}"
        );
        if answer.is_err() || count == 0 {
            failures.push(name);
        }
    }
    assert!(
        failures.is_empty(),
        "uncounted or failed reads: {failures:?}"
    );
}
#[test]
fn saturation_cost_with_ten_thousand_retained_collections() {
    let mut host = StdHost::new();
    let retained: Vec<_> = (0..10_000)
        .map(|_| {
            host.make_collection("java/util/ArrayList", Vec::new())
                .unwrap()
        })
        .collect();
    let first = std::time::Instant::now();
    host.mark_all_host_collections_uncertain();
    let first_elapsed = first.elapsed();
    let start = std::time::Instant::now();
    for _ in 0..100 {
        host.mark_all_host_collections_uncertain();
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < first_elapsed * 20,
        "repeated saturation must not rescan the table: first={first_elapsed:?}, repeat100={elapsed:?}"
    );
    let fresh = host
        .make_collection("java/util/ArrayList", Vec::new())
        .unwrap();
    host.mark_all_host_collections_uncertain();
    if let horizon_native_java::Value::Host(handle) = fresh {
        assert!(host.is_host_collection_uncertain(handle.key()));
    }
    eprintln!(
        "SATURATION_US_PER_CALL={:.3}, retained={}",
        elapsed.as_secs_f64() * 1e4,
        retained.len()
    );
}
