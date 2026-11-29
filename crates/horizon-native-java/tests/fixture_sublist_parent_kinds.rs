//! Differential oracle for `List.subList` across mutable parent kinds:
//!
//! - kind 0: `ArrayList`
//! - kind 1: `LinkedList`
//! - kind 2: `Vector`
//! - kind 3: `CopyOnWriteArrayList`
//! - kind 4: `Arrays.asList`
//! - kind 5: `Collections.synchronizedList(new ArrayList<>(...))`
//! - kind 6: `Stack`
//! - kind 7: `Collections.synchronizedList(new LinkedList<>(...))`
//! - kind 8: `Collections.synchronizedList(new CopyOnWriteArrayList<>(...))`
//!
//! Every case (`kind * 100 + op`, 270 total) must either match OpenJDK 25.0.5
//! with zero unknown host calls or appear in `COUNTED_CASES` with at least one
//! unknown host call counted. Zero silent mismatches are permitted.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

/// Cases whose operation relies on a JDK helper or iterator method that the
/// host deliberately counts rather than models:
///
/// - op 5 (`Iterator.remove()`): not modelled on fail-fast `ArrayList`,
///   `LinkedList`, `Vector`, `Stack`, `Arrays.asList`, or synchronized views
///   wrapping them (counted as `java/util/Iterator#remove()V`). Note that
///   `CopyOnWriteArrayList` (kind 3) and `synchronizedList(COW)` (kind 8) are
///   EXACT here because `COWSubListIterator.remove()` always throws
///   `UnsupportedOperationException`.
/// - ops 6, 7 (`Arrays.asList` sub-list `listIterator()` / `listIterator(int)`):
///   `host_list_iterator.rs` does not model `Arrays$ArrayList` sub-list
///   iterators (kind 4 only: counted as `java/util/List#listIterator`).
/// - ops 11, 12, 28, 29 (`Collections.swap`, `Collections.fill`,
///   `Collections.replaceAll`, `Collections.max`): unmodelled `Collections`
///   utility methods across all parent kinds.
const COUNTED_CASES: &[i32] = &[
    // kind 0: ArrayList
    5, 11, 12, 28, 29, // kind 1: LinkedList
    105, 111, 112, 128, 129, // kind 2: Vector
    205, 211, 212, 228, 229, // kind 3: CopyOnWriteArrayList (op 5 is exact: UOE)
    311, 312, 328, 329, // kind 4: Arrays.asList (ops 6, 7: listIterator unmodelled)
    405, 406, 407, 411, 412, 428, 429, // kind 5: Collections.synchronizedList(ArrayList)
    505, 511, 512, 528, 529, // kind 6: Stack
    605, 611, 612, 628, 629, // kind 7: Collections.synchronizedList(LinkedList)
    705, 711, 712, 728, 729,
    // kind 8: Collections.synchronizedList(CopyOnWriteArrayList) (op 5 is exact: UOE)
    811, 812, 828, 829,
];

#[test]
fn sublist_parent_kinds_match_java25() {
    let fixture = javac_fixture::Fixture::build(
        "sublist-parent-kinds",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/sublist_parent_kinds/demo/Probe.java"),
        )],
    );
    let mut exact = 0usize;
    let mut counted = 0usize;
    let mut silent = Vec::new();
    let mut unexpected_counted = Vec::new();
    let mut missing_counted = Vec::new();

    for (id, expected) in include_str!("fixtures/sublist_parent_kinds/java25.txt")
        .lines()
        .filter_map(|line| {
            line.split_once('=')
                .map(|(id, expected)| (id.parse::<i32>().unwrap(), expected))
        })
    {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let got = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "probe",
            "(I)Ljava/lang/String;",
            None,
            &[Value::Int(id)],
            &mut host,
        );
        let actual = match got {
            Ok(Value::Ref(Some(text))) => text,
            other => format!("ERR:{other:?}"),
        };
        let unknowns = host.unknown_host_calls();
        let is_expected_counted = COUNTED_CASES.contains(&id);
        if is_expected_counted {
            if unknowns.is_empty() {
                missing_counted.push((id, expected.to_owned(), actual));
            } else {
                counted += 1;
            }
        } else if !unknowns.is_empty() {
            unexpected_counted.push((id, unknowns));
        } else if actual != expected {
            silent.push((id, expected.to_owned(), actual));
        } else {
            exact += 1;
        }
    }

    assert!(
        silent.is_empty(),
        "silent mismatches ({}): {silent:#?}",
        silent.len()
    );
    assert!(
        unexpected_counted.is_empty(),
        "unexpected counted cases ({}): {unexpected_counted:#?}",
        unexpected_counted.len()
    );
    assert!(
        missing_counted.is_empty(),
        "listed in COUNTED_CASES but counted 0 calls ({}): {missing_counted:#?}",
        missing_counted.len()
    );
    assert_eq!(exact + counted, 270);
    assert_eq!(counted, COUNTED_CASES.len());
}

#[test]
fn sublist_view_classes_and_cow_edges_match_java25() {
    let fixture = javac_fixture::Fixture::build(
        "sublist-parent-kinds-edges",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/sublist_parent_kinds/demo/Probe.java"),
        )],
    );

    let mut host = fixture.jar.seed_host(StdHost::new());
    let got_classes = fixture.text_on(&mut host, "viewClasses");
    let expected_classes =
        include_str!("fixtures/sublist_parent_kinds/java25_classes.txt").trim_end();
    assert_eq!(got_classes, expected_classes);
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "viewClasses counted: {:?}",
        host.unknown_host_calls()
    );

    let mut host = fixture.jar.seed_host(StdHost::new());
    let got_edges = fixture.text_on(&mut host, "edges");
    let expected_edges = include_str!("fixtures/sublist_parent_kinds/java25_edges.txt").trim_end();
    assert_eq!(got_edges, expected_edges);
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "edges counted: {:?}",
        host.unknown_host_calls()
    );
}
