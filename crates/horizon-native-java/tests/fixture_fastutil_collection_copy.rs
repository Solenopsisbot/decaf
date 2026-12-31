//! A fastutil set or list made from another collection holds its elements.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const COPY: &str = include_str!("fixtures/fastutil_collection_copy/Copy.java");
const INIT: &str = include_str!("fixtures/fastutil_collection_copy/Init.java");
const JAVA25: &str = include_str!("fixtures/fastutil_collection_copy/java25.txt");

const STUBS: [(&str, &str); 30] = [
    (
        "it/unimi/dsi/fastutil/objects/Object2BooleanOpenHashMap.java",
        include_str!("fixtures/fastutil_collection_copy/platform/Object2BooleanOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2ByteOpenHashMap.java",
        include_str!("fixtures/fastutil_collection_copy/platform/Object2ByteOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2CharOpenHashMap.java",
        include_str!("fixtures/fastutil_collection_copy/platform/Object2CharOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2FloatOpenHashMap.java",
        include_str!("fixtures/fastutil_collection_copy/platform/Object2FloatOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2ShortOpenHashMap.java",
        include_str!("fixtures/fastutil_collection_copy/platform/Object2ShortOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/ints/Int2ObjectOpenHashMap.java",
        include_str!("fixtures/fastutil_map_copy/platform/Int2ObjectOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2IntOpenHashMap.java",
        include_str!("fixtures/fastutil_map_copy/platform/Object2IntOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectIterator.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectIterator.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectIterators.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectIterators.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectListIterator.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectListIterator.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2ObjectMap.java",
        include_str!("fixtures/fastutil_map_copy/platform/Object2ObjectMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/Object2ObjectOpenHashMap.java",
        include_str!("fixtures/fastutil_map_copy/platform/Object2ObjectOpenHashMap.java"),
    ),
    (
        "it/unimi/dsi/fastutil/ints/IntArrayList.java",
        include_str!("fixtures/fastutil_collection_copy/platform/IntArrayList.java"),
    ),
    (
        "it/unimi/dsi/fastutil/ints/IntCollection.java",
        include_str!("fixtures/fastutil_collection_copy/platform/IntCollection.java"),
    ),
    (
        "it/unimi/dsi/fastutil/ints/IntLinkedOpenHashSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/IntLinkedOpenHashSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/ints/IntList.java",
        include_str!("fixtures/fastutil_collection_copy/platform/IntList.java"),
    ),
    (
        "it/unimi/dsi/fastutil/ints/IntOpenHashSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/IntOpenHashSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectArrayList.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectArrayList.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectArraySet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectArraySet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectCollection.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectCollection.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectImmutableList.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectImmutableList.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectLinkedOpenHashSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectLinkedOpenHashSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectList.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectList.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectOpenCustomHashSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectOpenCustomHashSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectOpenHashSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectOpenHashSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectRBTreeSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectRBTreeSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ObjectSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ObjectSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ReferenceArrayList.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ReferenceArrayList.java"),
    ),
    (
        "it/unimi/dsi/fastutil/objects/ReferenceOpenHashSet.java",
        include_str!("fixtures/fastutil_collection_copy/platform/ReferenceOpenHashSet.java"),
    ),
    (
        "it/unimi/dsi/fastutil/Hash.java",
        include_str!("fixtures/fastutil_map_copy/platform/Hash.java"),
    ),
];

/// Rows the runtime does not answer: arrays that hold anything, iterators, a
/// `Reference` collection, a tree set, elements with their own `equals`, a hash strategy, a subclass whose own
/// `add` Java would call, a source an omitted class changed, a source that
/// fills itself as it is read, a `null` source, and elements a collection of
/// primitives cannot hold, a map with a key or value a primitive map cannot
/// hold, a source whose order no run repeats, and `Optional`s
/// of such records. An unordered fastutil source of two or more shows its order
/// to a list, a linked set or an array set.
const COUNTED: [&str; 41] = [
    "byteValuesFromShorts",
    "shortValuesFromWideInts",
    "floatValuesFromDoubles",
    "boolValuesFromStrings",
    "intKeysFromStrings",
    "intValuesFromStrings",
    "intValuesFromNull",
    "listArray",
    "listArrayRange",
    "setArray",
    "intArray",
    "setIterator",
    "listIterator",
    "referenceSet",
    "referenceList",
    "treeSet",
    "treeSetFromSorted",
    "listRecords",
    "setRecords",
    "strategySet",
    "subclassAdd",
    "changedSource",
    "lazySource",
    "fromNull",
    "intFromNull",
    "intFromStrings",
    "arraySetFromIdentitySet",
    "linkedSetFromSetOf",
    "arraySetFromObjects",
    "setOptionalRecords",
    "listOptionalRecords",
    "listNestedOptionalRecords",
    "arraySetFromKeySet",
    "listFromKeySetView",
    "arraySetFromCopyOf",
    "listFromCopyOf",
    "listFromOpenSet",
    "linkedSetFromOpenSet",
    "arraySetFromOpenSet",
    "intListFromOpenSet",
    "listRefFromOpenSet",
];

/// Rows whose copy keeps no insertion order: the constructor is not counted, the
/// later read of the order is.
const READ_COUNTED: [&str; 6] = [
    "openSetText",
    "openSetWalked",
    "subclassText",
    "subclassIterator",
    "subclassIteratorNested",
    "subclassSize",
];

#[test]
fn a_fastutil_collection_copy_holds_the_elements_of_its_source() {
    let mut sources = vec![("demo/Copy.java", COPY), ("lib/Init.java", INIT)];
    sources.extend(STUBS);
    let fixture = javac_fixture::Fixture::build("fastutil-collection-copy", &sources);
    let mut failures = Vec::new();
    for (name, expected) in JAVA25.lines().map(|line| line.split_once('=').unwrap()) {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Copy",
            name,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls = host.unknown_host_calls();
        let text = match answer {
            Ok(Value::Ref(Some(text))) => text,
            other => format!("{other:?}"),
        };
        if COUNTED.contains(&name) {
            // The constructor itself is counted, not only a later call.
            if !calls
                .iter()
                .any(|(call, _)| call.starts_with("it/unimi/") && call.contains("#<init>("))
            {
                failures.push(format!("{name}: constructor uncounted, {text} {calls:?}"));
            }
        } else if READ_COUNTED.contains(&name) {
            if calls.is_empty()
                || calls
                    .iter()
                    .any(|(call, _)| call.starts_with("it/unimi/") && call.contains("#<init>("))
            {
                failures.push(format!("{name}: read uncounted, {text} {calls:?}"));
            }
        } else if text != expected || !calls.is_empty() {
            failures.push(format!("{name}: Java={expected}, {text} {calls:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
