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
        "identityNullHash",
        "identityNestedSingle",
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
        (
            "identityArgSyncRemoveAll",
            "java/util/Collections#synchronizedSet",
        ),
        // A live view made while the set held one key iterates in identity
        // hash order once it grew.
        ("identityViewGrown", "java/util/Collections#unmodifiableSet"),
        (
            "identityViewCollection",
            "java/util/Collections#unmodifiableCollection",
        ),
        ("identitySyncGrown", "java/util/ArrayList#<init>"),
        (
            "identitySyncIterator",
            "java/util/Collections#synchronizedSet",
        ),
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

/// #752: `contains`/`containsAll` on an `IdentityHashMap`'s own `keySet`,
/// `values` and `entrySet`, and through the synchronized and unmodifiable views
/// over them, compare with `==`, never the elements' `equals`.
#[test]
fn identity_map_views_look_up_by_identity() {
    let fixture = fixture();
    for method in [
        "identityViewKeys",
        "identityViewValues",
        "identityViewEntries",
        "identityViewEqualsAndRefused",
        "identityViewForeignElements",
        "identityViewContainsAllNull",
        "identityUnmodifiableLookups",
        "identityUnmodifiableString",
        "identityReferenceLookups",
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
    for (method, call) in [
        ("identityViewSyncRemove", "java/util/Set#remove"),
        ("identityViewSyncAdd", "java/util/Set#add"),
        (
            "identityViewSyncCollection",
            "java/util/Collections#synchronizedCollection",
        ),
        (
            "identityViewUnmodifiableCollection",
            "java/util/Collections#unmodifiableCollection",
        ),
        ("identityViewUnknownString", "java/util/Set#contains"),
        ("identityViewEntryFirst", "java/util/Set#containsAll"),
        ("identityViewEntryThenOther", "java/util/Set#containsAll"),
        ("identityViewEntryThenNull", "java/util/Set#containsAll"),
        ("identityViewEntryInSetOf", "java/util/Set#containsAll"),
        ("identityViewEntryInHashSet", "java/util/Set#containsAll"),
        ("identityReferenceString", "java/util/IdentityHashMap#get"),
        ("identityReferenceStringKeySet", "java/util/Set#contains"),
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
        assert!(
            counted.iter().any(|(name, _)| name.starts_with(call)),
            "{method} ({result:?}) must be counted as {call}: {counted:?}"
        );
    }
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

/// Run each `(row, call)` and assert the run counted a host call named `call`.
fn assert_rows_counted(fixture: &javac_fixture::Fixture, rows: &[(&str, &str)]) {
    let mut misses = Vec::new();
    for (method, call) in rows {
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

// An identity set hashes by its keys' identity hashes: the value formula the
// host runs for every other set is wrong for it (`Set.of(a)` is not a key
// equal to it, a list holding it hashes differently), so every host path that
// hashes it counts, whether the set is the argument or nested in one.
#[test]
fn identity_set_hashed_by_host_paths_is_counted() {
    let fixture = fixture();
    assert_rows_counted(
        &fixture,
        &[
            ("identityHashKey", "java/util/Map#get"),
            (
                "identityHashKeySync",
                "java/util/Collections#synchronizedSet",
            ),
            ("identityHashEqualsKeyOrder", "java/util/Map#containsKey"),
            ("identityHashMapOfKeys", "java/util/Map#get"),
            ("identityListHashCode", "java/util/List#hashCode"),
            ("identityObjectsHash", "java/util/Objects#hash"),
            ("identityObjectsHashCode", "java/util/Objects#hashCode"),
            ("identityHashSetOfSets", "java/util/HashSet#contains"),
            ("identityHashArrays", "java/util/Arrays#hashCode"),
            ("identityHashDeepArrays", "java/util/Arrays#deepHashCode"),
            ("identityHashMapOfValue", "java/util/Map#hashCode"),
            ("identityHashOptional", "java/util/Optional#hashCode"),
            ("identityHashEntry", "java/util/Map$Entry#hashCode"),
            ("identityHashRecord", "java/lang/Object#hashCode"),
            ("identityHashSingletonList", "java/util/List#hashCode"),
            ("identityHashArrayList", "java/util/ArrayList#hashCode"),
            ("identityHashHashSet", "java/util/Set#hashCode"),
            ("identityHashHashMapValue", "java/util/Map#hashCode"),
            ("identityHashSync", "java/util/Collections#synchronizedSet"),
        ],
    );
}

// A set of two or more identity keys prints in identity-hash order. A copy,
// a string concatenation or a stream of it counts, and so does every path
// that prints a collection holding it: a factory's, an optional's, a record's.
#[test]
fn identity_set_printed_inside_another_value_is_counted() {
    let fixture = fixture();
    assert_rows_counted(
        &fixture,
        &[
            ("identityNestedMapOf", "java/lang/Object#toString"),
            ("identityNestedOptional", "java/lang/Object#toString"),
            (
                "identityNestedOptionalOfNullable",
                "java/lang/Object#toString",
            ),
            ("identityNestedList", "java/util/List#of"),
            ("identityNestedArrayList", "java/lang/Object#toString"),
            ("identityNestedListAdd", "java/lang/Object#toString"),
            ("identityNestedAsList", "java/lang/Object#toString"),
            ("identityNestedStreamList", "java/lang/Object#toString"),
            ("identityNestedDeque", "java/lang/Object#toString"),
            ("identityNestedDeepToString", "java/lang/Object#toString"),
            ("identityNestedFormat", "java/lang/Object#toString"),
            ("identityNestedRecord", "java/lang/Object#toString"),
            ("identityNestedHashSetAdd", "java/lang/Object#toString"),
            ("identityUnmodListAdd", "java/lang/Object#toString"),
            ("identityNestedSimpleEntry", "java/lang/Object#toString"),
            ("identityNestedMapOfTwo", "java/lang/Object#toString"),
            ("identityNestedBuilder", "java/lang/Object#toString"),
            ("identityNestedObjectsToString", "java/lang/Object#toString"),
            ("identityNestedMapOfEntries", "java/util/Map#entry"),
            ("identityNestedHashMap", "java/util/Map#put"),
            ("identityNestedConcat", "java/lang/String#valueOf"),
            ("identityNestedArraysToString", "java/util/Arrays#toString"),
            ("identitySyncToString", "java/lang/String#valueOf"),
            ("identityStringJoin", "java/lang/String#join"),
            ("identityListCopyOf", "java/util/List#copyOf"),
            ("identitySetCopyOf", "java/util/Set#copyOf"),
            ("identityCollectionsMax", "java/util/Collections#max"),
            ("identityFrequency", "java/util/Collections#frequency"),
            ("identityMapKeyStringify", "java/util/Map#put"),
            ("identityNestedEntry", "java/util/Map#entry"),
            (
                "identityNestedSync",
                "java/util/Collections#synchronizedSet",
            ),
            ("identityNestedListSet", "java/util/List#set"),
            (
                "identityNestedSingletonList",
                "java/util/Collections#singletonList",
            ),
            ("identityNestedSingleton", "java/util/Collections#singleton"),
            (
                "identityNestedSingletonMap",
                "java/util/Collections#singletonMap",
            ),
            (
                "identityNestedAtomic",
                "java/util/concurrent/atomic/AtomicReference#",
            ),
            ("identityNestedIter", "java/lang/String#valueOf"),
            ("identityNestedOptionalGet", "java/lang/String#valueOf"),
        ],
    );
}

// Walking an identity set in its own order shows the order through the
// elements' `hashCode` and `equals` calls (`h.containsAll(s)` logged `h2h1`
// or `h1` as the identity hashes fell), so every collection that asks its own
// `contains` of the set's elements counts.
#[test]
fn identity_set_walked_by_a_bulk_call_on_a_value_collection_is_counted() {
    let fixture = fixture();
    assert_rows_counted(
        &fixture,
        &[
            ("identityContainsAllHashSet", "java/util/Set#containsAll"),
            ("identityContainsAllList", "java/util/ArrayList#containsAll"),
            ("identityContainsAllImmutable", "java/util/Set#containsAll"),
            ("identityHashSetEquals", "java/util/HashSet#equals"),
            (
                "identityLinkedHashSetEquals",
                "java/util/LinkedHashSet#equals",
            ),
            ("identityImmutableSetEquals", "java/util/Set#equals"),
            ("identityHashSetAddAll", "java/util/HashSet#addAll"),
            ("identityTreeSetAddAll", "java/util/TreeSet#addAll"),
        ],
    );
}

// `Set.of`/`Map.of` over an identity set (review of #738). A stored key keeps
// the hash it had when the table was laid out: a lookup hashes its argument
// once and never runs the stored key's `hashCode` again (Java `1|1`, the
// guard once made it `1|2`). The lookup is counted, though: the identity set
// sits at a slot no run can name, and Java's probe runs the argument's
// `equals` against it only if it is on the way. So the row has an oracle line
// but no exact answer; the `k.calls` half of its text is still Java's.
#[test]
fn immutable_table_lookup_never_hashes_a_stored_key_again() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    let text = fixture.text_on(&mut host, "immStoredKeyHashOnce");
    let oracle = expected("immStoredKeyHashOnce");
    assert_eq!(oracle, "1|1");
    assert!(
        text.ends_with("|1"),
        "the stored key was hashed again: {text} (Java {oracle})"
    );
    assert!(
        host.unknown_host_calls()
            .iter()
            .any(|(name, count)| name.starts_with("java/lang/Object#equals") && *count > 0),
        "the lookup is counted: {:?}",
        host.unknown_host_calls()
    );
}

// An identity set equals a value set by `equals` and hashes by its keys'
// identity hashes, so whether `Set.of`/`Map.of` throws a duplicate, or a
// lookup hits it, depends on slots no run can name (Java throws once over
// four `code`s, the model used to throw four times; its lookups hit every
// time). Equal keys not proved to hash alike are counted, at construction and
// at lookup.
#[test]
fn immutable_table_over_an_identity_set_counts_what_the_hash_cannot_place() {
    let fixture = fixture();
    assert_rows_counted(
        &fixture,
        &[
            ("immDuplicateMapOf", "java/lang/Object#equals"),
            ("immDuplicateMapOfReversed", "java/lang/Object#equals"),
            ("immDuplicateSetOf", "java/lang/Object#equals"),
            ("immLookupHitsUnknownHashes", "java/util/Map#get"),
            ("immLookupContainsUnknownHashes", "java/util/Set#contains"),
        ],
    );
}

// Java compares at the slots its probe visits and `List.hashCode` hashes every
// element (`immConstructExtraEquals` and `immLookupExtraEquals` print `1/0|1/0`
// and `0/0|1/0`, `immListHashSkippedMapOf`/`SetOf` print `1`, on every identity
// hash). Horizon cannot place an identity hash, so a hash it cannot know is
// counted where it is met, before any further user `equals` or `hashCode`
// runs: it used to scan every stored key (extra `equals` calls, run again by
// `lay_out`) and to stop hashing a list at its identity set (a missed
// `hashCode`). The two `equals` rows still print Java's counters, with no extra
// call; the two `hashCode` rows are counted, not answered (the call that never
// ran is the one counted, so their own counter reads `0`).
#[test]
fn immutable_table_counts_an_unknown_hash_before_running_more_user_code() {
    let fixture = fixture();
    let rows = [
        ("immConstructExtraEquals", "java/lang/Object#equals"),
        ("immLookupExtraEquals", "java/lang/Object#equals"),
        ("immListHashSkippedMapOf", "java/lang/Object#hashCode"),
        ("immListHashSkippedSetOf", "java/lang/Object#hashCode"),
    ];
    assert_rows_counted(&fixture, &rows);
    for (row, _) in &rows[..2] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(
            fixture.text_on(&mut host, row),
            expected(row),
            "{row}: user code ran where Java's probe does not"
        );
    }
}

// A synchronized view of an identity set is counted when it is made: the model
// stands a `LinkedHashSet` in for `Collections$SynchronizedSet`, so the
// membership and hash rows (`identitySyncMembership`, `identityEmptyHash`, both
// answered before, their oracle lines unchanged) and the sync rows that counted
// a later call (`identityArgSyncRemoveAll`, `identitySyncIterator`,
// `identityHashKeySync`, `identityHashSync`) stop at the wrapper.
#[test]
fn synchronized_view_of_an_identity_set_is_counted_when_made() {
    let fixture = fixture();
    let rows: Vec<(&str, &str)> = [
        "identitySyncMembership",
        "identityEmptyHash",
        "identityArgSyncRemoveAll",
        "identitySyncIterator",
        "identityHashKeySync",
        "identityHashSync",
    ]
    .iter()
    .map(|row| (*row, "java/util/Collections#synchronizedSet"))
    .collect();
    assert_rows_counted(&fixture, &rows);
}

// A `Collections.synchronizedMap` wrapper is a stand-in for the map it wraps,
// so a set over it (empty or not, whatever it wraps) is counted, and so is a
// synchronized view of an identity set (its class is `SynchronizedSet`).
#[test]
fn synchronized_wrappers_around_identity_sets_are_counted() {
    let fixture = fixture();
    assert_rows_counted(
        &fixture,
        &[
            (
                "syncMapIdentitySet",
                "java/util/Collections#newSetFromMap(Ljava/util/Map;)Ljava/util/Set;",
            ),
            (
                "syncMapHashSet",
                "java/util/Collections#newSetFromMap(Ljava/util/Map;)Ljava/util/Set;",
            ),
            (
                "syncMapNonEmpty",
                "java/util/Collections#newSetFromMap(Ljava/util/Map;)Ljava/util/Set;",
            ),
            (
                "syncMapNonEmptyHash",
                "java/util/Collections#newSetFromMap(Ljava/util/Map;)Ljava/util/Set;",
            ),
            (
                "syncSetOverIdentitySet",
                "java/util/Collections#synchronizedSet(Ljava/util/Set;)Ljava/util/Set;",
            ),
        ],
    );
}
