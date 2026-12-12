//! Java 25 oracle for `Collections.newSetFromMap` and its live map-backed set.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;

const PROBE: &str = include_str!("fixtures/new_set_from_map/demo/Probe.java");

const JAVA25: &str = include_str!("fixtures/new_set_from_map/java25.txt");

fn fixture() -> javac_fixture::Fixture {
    javac_fixture::Fixture::build("new-set-from-map", &[("demo/Probe.java", PROBE)])
}

fn expected(name: &str) -> &str {
    JAVA25
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("missing oracle line {name}"))
}

#[test]
fn linked_map_view_is_live_and_matches_set_contracts() {
    let fixture = fixture();
    for method in [
        "basic",
        "duplicate",
        "nullMap",
        "hashMapDifferential",
        "linkedMapDifferential",
        "chmExact",
        "chmRemoveNull",
        "chmContainsNull",
        "chmBulk",
    ] {
        assert_eq!(fixture.text(method), expected(method), "{method}");
    }
}

#[test]
fn concurrent_hash_map_order_dependent_operations_are_counted() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "countedReads",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap_or_else(|error| panic!("countedReads failed: {error}"));
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            (
                "java/util/Set#forEach(Ljava/util/function/Consumer;)V".into(),
                1
            ),
            (
                "java/util/Set#parallelStream()Ljava/util/stream/Stream;".into(),
                1
            ),
            (
                "java/util/Set#removeIf(Ljava/util/function/Predicate;)Z".into(),
                1
            ),
            (
                "java/util/Set#spliterator()Ljava/util/Spliterator;".into(),
                1
            ),
            ("java/util/Set#stream()Ljava/util/stream/Stream;".into(), 1),
            ("java/util/Set#toArray()[Ljava/lang/Object;".into(), 1),
            (
                "java/util/Set#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;".into(),
                1
            ),
            ("java/util/Set#toString()Ljava/lang/String;".into(), 1),
        ]
    );
}

#[test]
fn identity_map_view_answers_membership_and_writes_through() {
    let fixture = fixture();
    for method in [
        "identityBasic",
        "identityStrings",
        "identityWriteThrough",
        "identityNulls",
        "identityNullValue",
        "identityNonEmpty",
        "identityEquals",
        "identitySyncMembership",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(
            fixture.text_on(&mut host, method),
            expected(method),
            "{method}"
        );
        assert_eq!(
            host.unknown_host_calls(),
            Vec::<(String, usize)>::new(),
            "{method} must be answered with no unknown host call"
        );
    }
}

#[test]
fn identity_map_view_order_and_bulk_calls_are_counted() {
    let fixture = fixture();
    let mut misses = Vec::new();
    for (method, call) in [
        (
            "identityIterator",
            "java/util/Set#iterator()Ljava/util/Iterator;",
        ),
        (
            "identityToString",
            "java/util/Set#toString()Ljava/lang/String;",
        ),
        ("identityHashCode", "java/util/Set#hashCode()I"),
        (
            "identityContainsAll",
            "java/util/Set#containsAll(Ljava/util/Collection;)Z",
        ),
        (
            "identityAddAll",
            "java/util/Set#addAll(Ljava/util/Collection;)Z",
        ),
        (
            "identityRemoveAll",
            "java/util/Set#removeAll(Ljava/util/Collection;)Z",
        ),
        (
            "identityRetainAll",
            "java/util/Set#retainAll(Ljava/util/Collection;)Z",
        ),
        (
            "identityStream",
            "java/util/Set#stream()Ljava/util/stream/Stream;",
        ),
        (
            "identityForEach",
            "java/util/Set#forEach(Ljava/util/function/Consumer;)V",
        ),
        (
            "identityToArray",
            "java/util/Set#toArray()[Ljava/lang/Object;",
        ),
        (
            "identityRemoveIf",
            "java/util/Set#removeIf(Ljava/util/function/Predicate;)Z",
        ),
        ("identityCopyMany", "java/util/ArrayList#<init>"),
        ("identityHashSetCopy", "java/util/HashSet#<init>"),
        ("identityAddAllInto", "java/util/List#addAll"),
        ("identityWrapped", "java/util/Collections#unmodifiableSet"),
        ("identityValueOf", "java/lang/String#valueOf"),
        ("identityConcat", "java/lang/String#valueOf"),
        // An identity set handed to a call that looks elements up in it is
        // asked `==`, which the host collection models do not run: counted,
        // for the set itself and for a view over it.
        ("identityArgRemoveAll", "java/util/List#removeAll"),
        ("identityArgRetainAll", "java/util/List#retainAll"),
        ("identityArgSetRemoveAll", "java/util/Set#removeAll"),
        ("identityArgSetRetainAll", "java/util/Set#retainAll"),
        ("identityArgDisjoint", "java/util/Collections#disjoint"),
        ("identityArgSyncRemoveAll", "java/util/List#removeAll"),
        // A live view made while the set held one key iterates in identity
        // hash order once it grew.
        ("identityViewGrown", "java/util/Collections#unmodifiableSet"),
        (
            "identityViewCollection",
            "java/util/Collections#unmodifiableCollection",
        ),
        ("identitySyncGrown", "java/util/ArrayList#<init>"),
        ("identitySyncIterator", "java/util/Set#iterator"),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let counted = host.unknown_host_calls();
        if !counted
            .iter()
            .any(|(name, count)| name.starts_with(call) && *count > 0)
        {
            misses.push(format!(
                "{method} ({result:?}) must be counted as {call}: {counted:?}"
            ));
        }
    }
    assert!(misses.is_empty(), "{misses:#?}");
}

#[test]
fn unsupported_map_implementations_are_counted() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    for method in [
        "identity",
        "weak",
        "concurrent",
        "skipList",
        "tree",
        "enumMap",
        "hashtable",
    ] {
        fixture.text_on(&mut host, method);
    }
    let factory = "java/util/Collections#newSetFromMap(Ljava/util/Map;)Ljava/util/Set;";
    assert_eq!(
        host.unknown_host_calls()
            .iter()
            .find_map(|(call, count)| (call == factory).then_some(*count)),
        Some(5),
        "unsupported map implementations must remain counted: {:?}",
        host.unknown_host_calls()
    );
}
