//! Counted calls invalidate reachable collection snapshots (#603).
//! `lib.Mutator` runs in the JDK oracle but is omitted from the fixture jar.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/reachable_taint/Probe.java");
const MUTATOR: &str = include_str!("fixtures/reachable_taint/Mutator.java");
const OPAQUE: &str = include_str!("fixtures/reachable_taint/OpaqueCollection.java");
const JAVA25: &str = include_str!("fixtures/reachable_taint/java25.txt");
const COUNTED: &[&str] = &[
    "arrayReach",
    "reflectiveArrayReach",
    "nestedCollectionReach",
    "jarFieldReach",
    "receiverFieldReach",
    "opaqueGetReach",
    "builderAppendReach",
    "bufferAppendReach",
    "lambdaCaptureReach",
    "methodReferenceReach",
    "iteratorCaptureReach",
    "iteratorAfterReach",
    "directMethodReferenceReach",
    "inheritedMethodReferenceReach",
    "mapKeyReach",
    "mapValueReach",
    "immutableContainerReach",
    "optionalReach",
    "cycleReach",
    "deepReach",
    "boundedReach",
    "repeatedViewReach",
    "unrelatedBesideReachable",
    "builderNoChain",
    "bufferNoChain",
    "builderSizeOnly",
];

#[test]
fn reachable_collections_count_and_unreachable_collections_stay_exact() {
    let fixture = Fixture::build(
        "reachable-taint",
        &[
            ("demo/Probe.java", PROBE),
            ("lib/Mutator.java", MUTATOR),
            ("com/google/common/collect/OpaqueCollection.java", OPAQUE),
        ],
    );
    let mut failures = Vec::new();
    for line in JAVA25.lines() {
        let (method, java) = line.split_once('=').unwrap();
        let mut host = fixture.jar.seed_host(StdHost::new());
        let actual = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let unknown = host.unknown_host_calls();
        eprintln!("{method}: Java={java}, Decaf={actual:?}, counted={unknown:?}");
        assert!(
            unknown.iter().any(
                |(call, _)| (call.contains("#touch(") || call.contains("#run("))
                    || call.contains("Method#invoke")
                    || call.contains("identityHashCode")
                    || call.starts_with("com/google/common/collect/OpaqueCollection#get")
            ),
            "{method}: the opaque boundary must count: {unknown:?}"
        );
        let read = match method {
            "reflectiveArrayReach" => "ArrayList#get",
            "builderAppendReach" | "builderNoChain" => "java/lang/StringBuilder#toString()",
            "bufferAppendReach" | "bufferNoChain" => "java/lang/StringBuffer#toString()",
            "builderSizeOnly" => "java/lang/StringBuilder#length()I",
            "iteratorAfterReach" => "Iterator#hasNext",
            _ => "List#size",
        };
        let read_count: usize = unknown
            .iter()
            .filter(|(call, _)| call.contains(read))
            .map(|(_, count)| count)
            .sum();
        let refusal = match method {
            "reflectiveArrayReach" => {
                Some(("java/util/ArrayList", "get", "(I)Ljava/lang/Object;", 1))
            }
            "builderAppendReach" => Some((
                "java/lang/StringBuilder",
                "append",
                "(Ljava/lang/Object;)Ljava/lang/StringBuilder;",
                0,
            )),
            "bufferAppendReach" => Some((
                "java/lang/StringBuffer",
                "append",
                "(Ljava/lang/Object;)Ljava/lang/StringBuffer;",
                0,
            )),
            "iteratorAfterReach" => Some((
                "java/util/ArrayList",
                "iterator",
                "()Ljava/util/Iterator;",
                0,
            )),
            _ => None,
        };
        if let Some((owner, member, descriptor, reads_before_refusal)) = refusal {
            assert!(
                matches!(&actual, Err(NativeError::UnknownValueUsed { call })
                if call.owner == owner && call.name == member && call.descriptor == descriptor),
                "{method}: expected precise refusal: {actual:?}"
            );
            assert_eq!(read_count, reads_before_refusal, "{method}");
            let origin = format!("{owner}#{member}{descriptor}");
            assert_eq!(
                unknown
                    .iter()
                    .filter(|(call, _)| call == &origin)
                    .map(|(_, n)| n)
                    .sum::<usize>(),
                1,
                "{method}"
            );
        } else if COUNTED.contains(&method) {
            if read_count != 1 {
                failures.push(format!(
                    "{method}: later read counted {read_count} times, want 1"
                ));
            }
        } else if !matches!(&actual, Ok(Value::Ref(Some(text))) if text == java) || read_count != 0
        {
            failures.push(format!(
                "{method}: want exact {java}, got {actual:?}, {unknown:?}"
            ));
        }
        let unrelated_count: usize = unknown
            .iter()
            .filter(|(call, _)| call.contains("HashSet#size"))
            .map(|(_, count)| count)
            .sum();
        assert_eq!(
            unrelated_count,
            usize::from(method == "boundedReach"),
            "{method}: only the bound fallback may taint an unrelated collection: {unknown:?}"
        );
        if matches!(method, "unrelatedBesideReachable" | "repeatedViewReach") {
            assert!(
                matches!(&actual, Ok(Value::Ref(Some(text)))
                if text.rsplit_once(':').map(|(_, size)| size)
                    == java.rsplit_once(':').map(|(_, size)| size)),
                "unreachable collection's answer changed: {actual:?}"
            );
        }
        if refusal.is_none() && actual.is_err() {
            failures.push(format!("{method}: unexpected exception {actual:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
