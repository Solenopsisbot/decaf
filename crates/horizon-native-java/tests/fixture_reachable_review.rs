//! Reachability and late-view observations, including Java 25 sequenced interfaces.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{Host, NativeError, StdHost};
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
        // #705 refuses the first dereference of a counted reference result.
        let refusal = match name {
            "entryView" => Some(("java/util/TreeMap", "entrySet", "()Ljava/util/Set;")),
            "keyView" => Some(("java/util/TreeMap", "keySet", "()Ljava/util/Set;")),
            "valuesView" => Some(("java/util/TreeMap", "values", "()Ljava/util/Collection;")),
            "streamView" => Some(("java/util/TreeMap", "values", "()Ljava/util/Collection;")),
            "entryValue" => Some(("java/util/TreeMap", "entrySet", "()Ljava/util/Set;")),
            "reversedView" => Some(("java/util/ArrayList", "reversed", "()Ljava/util/List;")),
            "subListView" => Some(("java/util/ArrayList", "subList", "(II)Ljava/util/List;")),
            "headView" => Some((
                "java/util/TreeMap",
                "headMap",
                "(Ljava/lang/Object;)Ljava/util/SortedMap;",
            )),
            "tailView" => Some((
                "java/util/TreeMap",
                "tailMap",
                "(Ljava/lang/Object;)Ljava/util/SortedMap;",
            )),
            "subMapView" => Some((
                "java/util/TreeMap",
                "subMap",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/SortedMap;",
            )),
            "descendingView" => Some((
                "java/util/TreeMap",
                "descendingMap",
                "()Ljava/util/NavigableMap;",
            )),
            "navigableKeys" => Some((
                "java/util/TreeMap",
                "navigableKeySet",
                "()Ljava/util/NavigableSet;",
            )),
            "descendingKeys" => Some((
                "java/util/TreeMap",
                "descendingKeySet",
                "()Ljava/util/NavigableSet;",
            )),
            "sequencedListView" => Some((
                "java/util/SequencedCollection",
                "reversed",
                "()Ljava/util/SequencedCollection;",
            )),
            "sequencedSetView" => Some((
                "java/util/SequencedSet",
                "reversed",
                "()Ljava/util/SequencedSet;",
            )),
            "sequencedMapView" => Some((
                "java/util/SequencedMap",
                "reversed",
                "()Ljava/util/SequencedMap;",
            )),
            "sequencedKeyView" => Some((
                "java/util/SequencedMap",
                "sequencedKeySet",
                "()Ljava/util/SequencedSet;",
            )),
            "sequencedValuesView" => Some((
                "java/util/SequencedMap",
                "sequencedValues",
                "()Ljava/util/SequencedCollection;",
            )),
            "sequencedEntryView" => Some((
                "java/util/SequencedMap",
                "sequencedEntrySet",
                "()Ljava/util/SequencedSet;",
            )),
            "unmodifiableSequencedList" => Some((
                "java/util/Collections",
                "unmodifiableSequencedCollection",
                "(Ljava/util/SequencedCollection;)Ljava/util/SequencedCollection;",
            )),
            "unmodifiableSequencedSet" => Some((
                "java/util/Collections",
                "unmodifiableSequencedSet",
                "(Ljava/util/SequencedSet;)Ljava/util/SequencedSet;",
            )),
            "unmodifiableSequencedMap" => Some((
                "java/util/Collections",
                "unmodifiableSequencedMap",
                "(Ljava/util/SequencedMap;)Ljava/util/SequencedMap;",
            )),
            "opaqueResultView" => Some(("lib/Mutator", "collection", "()Ljava/util/List;")),
            "opaqueResultText" => Some(("lib/Mutator", "collection", "()Ljava/util/List;")),
            _ => None,
        };
        if let Some((owner, member, descriptor)) = refusal {
            assert!(
                matches!(&answer, Err(NativeError::UnknownValueUsed { call })
                if call.owner == owner && call.name == member && call.descriptor == descriptor),
                "{name}: expected refusal at {owner}#{member}{descriptor}: {answer:?}"
            );
            assert_eq!(count, 0, "{name}: refusal must precede the later read");
            let origin = format!("{owner}#{member}{descriptor}");
            assert_eq!(
                calls
                    .iter()
                    .filter(|(call, _)| call == &origin)
                    .map(|(_, n)| n)
                    .sum::<usize>(),
                1,
                "{name}: the refused producer must count exactly once"
            );
        } else if answer.is_err() || count != 1 {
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
