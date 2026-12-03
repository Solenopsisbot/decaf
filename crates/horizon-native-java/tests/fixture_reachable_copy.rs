//! Oracle probes for partial stores, lazy edges and narrowly pure JDK operations.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{NativeError, StdHost, Value};
#[test]
fn reachable_store_and_precision_review() {
    let fixture = javac_fixture::Fixture::build(
        "reachable-copy",
        &[
            (
                "lib/Initializing.java",
                include_str!("fixtures/reachable_copy/Initializing.java"),
            ),
            (
                "kotlin/Lazy.java",
                include_str!("fixtures/reachable_copy/kotlin/Lazy.java"),
            ),
            (
                "kotlin/LazyKt.java",
                include_str!("fixtures/reachable_copy/kotlin/LazyKt.java"),
            ),
            (
                "kotlin/jvm/functions/Function0.java",
                include_str!("fixtures/reachable_copy/kotlin/jvm/functions/Function0.java"),
            ),
            (
                "demo/Probe.java",
                include_str!("fixtures/reachable_copy/Probe.java"),
            ),
            (
                "lib/Mutator.java",
                include_str!("fixtures/reachable_copy/Mutator.java"),
            ),
        ],
    );
    let mut failures = Vec::new();
    for line in include_str!("fixtures/reachable_copy/java25.txt").lines() {
        let (name, expected) = line.split_once('=').unwrap();
        let mut host = fixture.jar.seed_host(StdHost::new());
        let actual =
            fixture
                .jar
                .invoke_method("demo/Probe", name, "()Ljava/lang/String;", None, &mut host);
        let reads: usize = host
            .unknown_host_calls()
            .iter()
            .filter(|(n, _)| n.contains("#size(") || n.contains("#containsKey("))
            .map(|(_, c)| c)
            .sum();
        eprintln!("{name}: Java={expected}, Decaf={actual:?}, later_reads={reads}");
        let counted = matches!(
            name,
            "arraycopyPartial"
                | "toArrayPartial"
                | "lazyOfReach"
                | "lazyCaptureReach"
                | "lazyStaticReach"
                | "hashMapTaintedKeyReach"
                | "newSetOverrideReach"
                | "reflectInitReach"
        );
        if matches!(
            name,
            "hashMapUnknownValueUnreachable" | "hashMapUnknownKeyReach"
        ) {
            // A counted factory no longer supplies a concrete collection. The
            // put's null/type checks refuse its unknown argument under #705.
            assert!(
                matches!(&actual, Err(NativeError::UnknownValueUsed { call })
                if call.owner == "java/util/Collections" && call.name == "newSetFromMap"
                    && call.descriptor == "(Ljava/util/Map;)Ljava/util/Set;"),
                "{name}: {actual:?}"
            );
            assert_eq!(reads, 0, "{name}: refusal precedes containsKey");
            assert_eq!(
                host.unknown_host_calls(),
                vec![(
                    "java/util/Collections#newSetFromMap(Ljava/util/Map;)Ljava/util/Set;".into(),
                    1
                )]
            );
            continue;
        }
        let correct = match actual {
            Ok(_) if counted => reads > 0,
            Ok(value) => reads == 0 && value == Value::Ref(Some(expected.into())),
            Err(_) => false,
        };
        if !correct {
            failures.push(name);
        }
    }
    assert!(failures.is_empty(), "incorrect reachability: {failures:?}");
}
