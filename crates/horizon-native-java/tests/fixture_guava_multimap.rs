//! Guava 33.6.0 multimap fixture compiled against the real jar on arcweld.
//! Expected strings below come from Temurin Java 25.0.5 with `javac --release 21`
//! and `guava-33.6.0-jre.jar`, never from the native implementation.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use javac_fixture::Fixture;

const AS_MAP_ORACLE: &str = include_str!("fixtures/guava_multimap/java25.txt");
const PROBE: &str = include_str!("fixtures/guava_multimap/Probe.java");

fn guava_jar() -> std::path::PathBuf {
    javac_fixture::required_real_jar(&["GUAVA_26_JAR", "GUAVA_JAR"])
}

#[test]
#[ignore = "requires the real Guava jar in GUAVA_26_JAR or GUAVA_JAR"]
fn real_guava_multimaps_match_java25() {
    let guava = guava_jar();
    let fixture =
        Fixture::build_with_classpath("guava-multimap", &[("demo/Probe.java", PROBE)], &guava);
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let mut oracle = AS_MAP_ORACLE.lines();
    for (method, expected) in [
        ("array", "true|true|true|2|true|true|true|2|true|1|false"),
        ("hash", "true|true|true|2|true|true|true|2|true|1|false"),
        ("linked", "true|true|true|2|true|true|true|2|true|1|false"),
    ] {
        assert_eq!(fixture.text_on(&mut host, method), expected, "{method}");
    }
    for method in ["entryArray", "entryHash", "entryLinked"] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            oracle.next().unwrap(),
            "{method}"
        );
    }
    assert_eq!(fixture.text_on(&mut host, "sync"), "true");
    // Every excluded member is counted exactly once. (Since #705 the probe no
    // longer iterates their counted views: those answers are opaque and
    // observing one refuses; `excluded_views_refuse_on_their_counted_answer`
    // covers that.)
    assert_eq!(fixture.text_on(&mut host, "excluded"), "done");
    let multimap = |member: &str| (format!("com/google/common/collect/Multimap#{member}"), 1);
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            multimap("containsEntry(Ljava/lang/Object;Ljava/lang/Object;)Z"),
            multimap("containsKey(Ljava/lang/Object;)Z"),
            multimap("entries()Ljava/util/Collection;"),
            multimap("equals(Ljava/lang/Object;)Z"),
            multimap("get(Ljava/lang/Object;)Ljava/util/Collection;"),
            multimap("keySet()Ljava/util/Set;"),
            multimap("keys()Lcom/google/common/collect/Multiset;"),
            multimap("put(Ljava/lang/Object;Ljava/lang/Object;)Z"),
            multimap("remove(Ljava/lang/Object;Ljava/lang/Object;)Z"),
            multimap("removeAll(Ljava/lang/Object;)Ljava/util/Collection;"),
            multimap("replaceValues(Ljava/lang/Object;Ljava/lang/Iterable;)Ljava/util/Collection;"),
            multimap("toString()Ljava/lang/String;"),
            multimap("values()Ljava/util/Collection;"),
        ]
    );
    for method in [
        "asMapIdentity",
        "asMapRemoveArray",
        "asMapRemoveHash",
        "asMapRemoveLinked",
        "iteratorRemoveArray",
        "iteratorRemoveHash",
        "iteratorRemoveLinked",
    ] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            oracle.next().unwrap(),
            "{method}"
        );
    }
    for method in [
        "wrappersArray",
        "wrappersHash",
        "wrappersLinked",
        "entrySetHandlesArray",
        "entrySetHandlesHash",
        "entrySetHandlesLinked",
        "instanceofKinds",
        "freshGet",
    ] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            oracle.next().unwrap(),
            "{method}"
        );
    }
    for method in [
        "removeAllRefresh",
        "instanceofArrayAll",
        "instanceofHashAll",
        "instanceofLinkedAll",
    ] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            oracle.next().unwrap(),
            "{method}"
        );
    }
    for method in [
        "entries",
        "keys",
        "replaceValues",
        "removeAll",
        "equals",
        "toString",
        "containsKey",
        "containsEntry",
        "put",
        "remove",
    ] {
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(call, _)| call.contains(&format!("#{method}"))),
            "excluded method {method} was not counted: {:?}",
            host.unknown_host_calls()
        );
    }
    for method in [
        "countedWrappersArray",
        "countedWrappersHash",
        "countedWrappersLinked",
        "countedValues",
        "countedEntrySetToString",
        "taintedRead",
    ] {
        let _ = fixture.text_on(&mut host, method);
    }
    for call in [
        "#listIterator()Ljava/util/ListIterator;",
        "#subList(II)Ljava/util/List;",
        "#toString()Ljava/lang/String;",
        "#contains(Ljava/lang/Object;)Z",
        "#remove(Ljava/lang/Object;)Z",
    ] {
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(name, _)| name.contains(call)),
            "reviewer case was not counted: {call}; calls: {:?}",
            host.unknown_host_calls()
        );
    }
    for method in [
        "countedMutationEntries",
        "countedMutationKeys",
        "countedMutationReplaceValues",
        "countedMutationAsMapValuesRemove",
    ] {
        assert_eq!(fixture.text_on(&mut host, method), "done", "{method}");
        for call in [
            "#size()I",
            "#get(Ljava/lang/Object;)",
            "#containsKey(Ljava/lang/Object;)",
            "#asMap()Ljava/util/Map;",
            "#entries()Ljava/util/Collection;",
        ] {
            assert!(
                host.unknown_host_calls()
                    .iter()
                    .any(|(name, _)| name.contains(call)),
                "{method} did not count later read {call}: {:?}",
                host.unknown_host_calls()
            );
        }
    }
    let before = host.unknown_host_calls();
    let count = |calls: &[(String, usize)], needle: &str| {
        calls
            .iter()
            .filter(|(name, _)| name.contains(needle))
            .map(|(_, count)| *count)
            .sum::<usize>()
    };
    let before_identity_hash = count(&before, "java/lang/System#identityHashCode");
    let before_size = count(&before, "#size()I");
    assert_eq!(
        fixture.text_on(&mut host, "countedEntryTaintsMultimap"),
        "done"
    );
    let after = host.unknown_host_calls();
    assert!(
        count(&after, "java/lang/System#identityHashCode") > before_identity_hash,
        "entry counted call missing: {after:?}"
    );
    assert!(
        count(&after, "#size()I") > before_size,
        "entry-tainted size was not counted: {after:?}"
    );
    let before_entry_key = count(&after, "java/util/Map$Entry#getKey()Ljava/lang/Object;");
    assert_eq!(fixture.text_on(&mut host, "entryAfterTaintCounts"), "done");
    assert!(
        count(
            &host.unknown_host_calls(),
            "java/util/Map$Entry#getKey()Ljava/lang/Object;",
        ) > before_entry_key,
        "entry after taint was not counted: {:?}",
        host.unknown_host_calls()
    );
    let before_read_size = count(&host.unknown_host_calls(), "#size()I");
    assert_eq!(
        fixture.text_on(&mut host, "countedReadTaintsMultimap"),
        "done"
    );
    assert!(
        count(&host.unknown_host_calls(), "#size()I") > before_read_size,
        "read-only counted call did not taint later size: {:?}",
        host.unknown_host_calls()
    );
    let before_iterator = host.unknown_host_calls();
    let before_iterator_size = count(&before_iterator, "#size()I");
    assert_eq!(
        fixture.text_on(&mut host, "iteratorReadPreservesMultimap"),
        "done"
    );
    let after_iterator = host.unknown_host_calls();
    assert_eq!(
        count(&after_iterator, "#size()I"),
        before_iterator_size,
        "read-only iterator call tainted later size: {after_iterator:?}"
    );
    for method in [
        "iterationArray",
        "iterationHash",
        "iterationLinked",
        "cmePutArray",
        "cmePutHash",
        "cmePutLinked",
        "cmeReplaceArray",
        "cmeReplaceHash",
        "cmeReplaceLinked",
        "removeIteratorArray",
        "removeIteratorHash",
        "removeIteratorLinked",
        "puzzleLoop",
    ] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            oracle.next().unwrap(),
            "{method}"
        );
    }
}

/// Iterating or removing through an excluded member's counted view, each on a
/// fresh host. Since #705 a counted reference answer is opaque: observing it
/// refuses (`UnknownValueUsed`, naming the counted call) where it used to be a
/// null that threw a catchable `NullPointerException`. `keySet()` and
/// `removeAll` of an untainted multimap are modelled, so those two probes run
/// to the end (the key set's `iterator()` is counted; `removeAll`'s is not).
#[test]
#[ignore = "requires the real Guava jar in GUAVA_26_JAR or GUAVA_JAR"]
fn excluded_views_refuse_on_their_counted_answer() {
    let guava = guava_jar();
    let fixture = Fixture::build_with_classpath(
        "guava-multimap-excluded-views",
        &[("demo/Probe.java", PROBE)],
        &guava,
    );
    let replace_values = "com/google/common/collect/Multimap#replaceValues(Ljava/lang/Object;Ljava/lang/Iterable;)Ljava/util/Collection;";
    let entries = "com/google/common/collect/Multimap#entries()Ljava/util/Collection;";
    let as_map = "com/google/common/collect/Multimap#asMap()Ljava/util/Map;";
    let rows: [(&str, Option<&str>, &[(&str, usize)]); 4] = [
        ("excludedEntriesIterator", Some(entries), &[(entries, 1)]),
        (
            "excludedKeySetIterator",
            None,
            &[("java/util/Set#iterator()Ljava/util/Iterator;", 1)],
        ),
        (
            "excludedAsMapRemove",
            Some(as_map),
            &[(as_map, 1), (replace_values, 1)],
        ),
        ("excludedRemoveAllIterator", None, &[]),
    ];
    for (method, refused_on, expected) in rows {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        match (refused_on, &answer) {
            (
                Some(call),
                Err(horizon_native_java::NativeError::UnknownValueUsed { call: used }),
            ) => assert_eq!(
                format!("{}#{}{}", used.owner, used.name, used.descriptor),
                call,
                "{method}"
            ),
            (None, Ok(horizon_native_java::Value::Ref(Some(text)))) => {
                assert_eq!(text, "done", "{method}")
            }
            _ => panic!("{method}: unexpected {answer:?}"),
        }
        let expected: Vec<(String, usize)> = expected
            .iter()
            .map(|(call, count)| ((*call).to_owned(), *count))
            .collect();
        assert_eq!(host.unknown_host_calls(), expected, "{method}");
    }
}

/// Removing the first of two values through a wrapped iterator leaves the
/// second one next. Java 25 + Guava 33.6.0 print `1|true|2|1` for every kind
/// (`ArrayList$Itr.remove` sets `cursor = lastRet`; hash iterators advance).
#[test]
#[ignore = "requires the real Guava jar in GUAVA_26_JAR or GUAVA_JAR"]
fn wrapped_iterator_remove_keeps_the_next_value() {
    let guava = guava_jar();
    let fixture = Fixture::build_with_classpath(
        "guava-multimap-remove",
        &[("demo/Probe.java", PROBE)],
        &guava,
    );
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    for method in ["removeFirstArray", "removeFirstHash", "removeFirstLinked"] {
        assert_eq!(fixture.text_on(&mut host, method), "1|true|2|1", "{method}");
    }
}

/// The wrapped iterator walks its creation-time snapshot, so removing through
/// it never skips or repeats an element and an exhausted walk throws.
/// Java 25 + Guava 33.6.0: remove-all `123|NSEE|0|false`, remove-last
/// `false|NSEE|1`, for every kind.
#[test]
#[ignore = "requires the real Guava jar in GUAVA_26_JAR or GUAVA_JAR"]
fn wrapped_iterator_remove_walks_to_exhaustion() {
    let guava = guava_jar();
    let fixture = Fixture::build_with_classpath(
        "guava-multimap-exhaust",
        &[("demo/Probe.java", PROBE)],
        &guava,
    );
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    for method in ["removeAllArray", "removeAllHash", "removeAllLinked"] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            "123|NSEE|0|false",
            "{method}"
        );
    }
    for method in ["removeLastArray", "removeLastHash", "removeLastLinked"] {
        assert_eq!(
            fixture.text_on(&mut host, method),
            "false|NSEE|1",
            "{method}"
        );
    }
}
