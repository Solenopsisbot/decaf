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
    5, 11, 12, 28, 29, // kind 0: ArrayList
    105, 111, 112, 128, 129, // kind 1: LinkedList
    205, 211, 212, 228, 229, // kind 2: Vector
    311, 312, 328, 329, // kind 3: CopyOnWriteArrayList (op 5 exact: UOE)
    405, 406, 407, 411, 412, 428, 429, // kind 4: Arrays.asList
    505, 511, 512, 528, 529, // kind 5: synchronizedList(ArrayList)
    605, 611, 612, 628, 629, // kind 6: Stack
    705, 711, 712, 728, 729, // kind 7: synchronizedList(LinkedList)
    811, 812, 828, 829, // kind 8: synchronizedList(CopyOnWriteArrayList)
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

/// Callback-taking members (`forEach`, `removeIf`, `stream`, `iterator().forEachRemaining`,
/// `listIterator().forEachRemaining`) on linked sub-lists when the callback mutates the
/// parent or view, plus explicitly counted callback surfaces (`replaceAll`, `sort`,
/// `spliterator`, and COW same-value string `set`).
#[test]
fn sublist_callbacks_match_java25() {
    let fixture = javac_fixture::Fixture::build(
        "sublist-parent-kinds-callbacks",
        &[(
            "demo/CallbackProbe.java",
            include_str!("fixtures/sublist_parent_kinds/demo/CallbackProbe.java"),
        )],
    );

    // 1. Direct reproducers from review round 1 (`sol`, `asList`, `arrayListRemoveIf`).
    for (method, expected) in include_str!("fixtures/sublist_parent_kinds/java25_callbacks_sol.txt")
        .lines()
        .filter_map(|line| line.split_once('='))
    {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let got = fixture.jar.invoke_method_with_args(
            "demo/CallbackProbe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let actual = match got {
            Ok(Value::Ref(Some(text))) => text,
            other => format!("ERR:{other:?}"),
        };
        assert_eq!(actual, expected, "CallbackProbe.{method}");
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "CallbackProbe.{method} counted: {:?}",
            host.unknown_host_calls()
        );
    }

    // 2. 9 parent kinds x 10 callback ops (90 cases): every case must be exact with 0 counted calls.
    let mut matrix_exact = 0usize;
    let mut matrix_silent = Vec::new();
    let mut matrix_counted = Vec::new();
    for (id, expected) in include_str!("fixtures/sublist_parent_kinds/java25_callbacks_matrix.txt")
        .lines()
        .filter_map(|line| {
            line.split_once('=')
                .map(|(id, expected)| (id.parse::<i32>().unwrap(), expected))
        })
    {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let got = fixture.jar.invoke_method_with_args(
            "demo/CallbackProbe",
            "callbackMatrix",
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
        if !unknowns.is_empty() {
            matrix_counted.push((id, unknowns));
        } else if actual != expected {
            matrix_silent.push((id, expected.to_owned(), actual));
        } else {
            matrix_exact += 1;
        }
    }
    assert!(
        matrix_silent.is_empty(),
        "callback matrix silent mismatches ({}): {matrix_silent:#?}",
        matrix_silent.len()
    );
    assert!(
        matrix_counted.is_empty(),
        "callback matrix unexpected counted cases ({}): {matrix_counted:#?}",
        matrix_counted.len()
    );
    assert_eq!(matrix_exact, 90);

    // 3. Stream, iterator/listIterator forEachRemaining, removeIf view-set / throw, and COW same-value set.
    let mut extra_exact = 0usize;
    for (id, expected) in include_str!("fixtures/sublist_parent_kinds/java25_callbacks_extra.txt")
        .lines()
        .filter_map(|line| {
            line.split_once('=')
                .map(|(id, expected)| (id.parse::<i32>().unwrap(), expected))
        })
    {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let got = fixture.jar.invoke_method_with_args(
            "demo/CallbackProbe",
            "callbackExtra",
            "(I)Ljava/lang/String;",
            None,
            &[Value::Int(id)],
            &mut host,
        );
        let actual = match got {
            Ok(Value::Ref(Some(text))) => text,
            other => format!("ERR:{other:?}"),
        };
        assert_eq!(actual, expected, "callbackExtra({id})");
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "callbackExtra({id}) counted: {:?}",
            host.unknown_host_calls()
        );
        extra_exact += 1;
    }
    assert_eq!(extra_exact, 18);

    // 4. Explicitly counted callback surfaces on linked sub-lists:
    //    - 0, 1, 2: `List.replaceAll` on ArrayList/Vector/COW sub-lists (bulk mutation counted,
    //      marks root contents unknown so subsequent `p.get(0)` and `v.get(0)` also count).
    //    - 3, 4, 5: `List.sort(Comparator)` on ArrayList/Vector/COW sub-lists (likewise).
    //    - 6, 7: `List.spliterator()` on ArrayList/COW sub-lists (unmodelled direct spliterator).
    //    - 8: `COW.set(0, "a")` with same plain string value followed by `v.get(0)` (plain string
    //      reference identity is not tracked, so whether `set` cloned the backing array is uncertain).
    for id in 0..=8 {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/CallbackProbe",
            "callbackCounted",
            "(I)Ljava/lang/String;",
            None,
            &[Value::Int(id)],
            &mut host,
        );
        assert!(
            host.unknown_host_call_count() > 0,
            "callbackCounted({id}) must count at least one call"
        );
    }
}

/// Stale sub-lists passed to jar helpers, non-reading JDK wrappers, reading
/// JDK helpers/constructors, and wrapped in `Collections.unmodifiableList` /
/// `Collections.synchronizedList`.
#[test]
fn sublist_arguments_match_java25() {
    let fixture = javac_fixture::Fixture::build(
        "sublist-parent-kinds-arguments",
        &[(
            "demo/ArgumentProbe.java",
            include_str!("fixtures/sublist_parent_kinds/demo/ArgumentProbe.java"),
        )],
    );

    let run_table = |method: &str, oracle: &str, expected_len: usize| {
        let mut exact = 0usize;
        let mut silent = Vec::new();
        let mut counted = Vec::new();
        for (id, expected) in oracle.lines().filter_map(|line| {
            line.split_once('=')
                .map(|(id, expected)| (id.parse::<i32>().unwrap(), expected))
        }) {
            let mut host = fixture.jar.seed_host(StdHost::new());
            let got = fixture.jar.invoke_method_with_args(
                "demo/ArgumentProbe",
                method,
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
            if !unknowns.is_empty() {
                counted.push((id, unknowns));
            } else if actual != expected {
                silent.push((id, expected.to_owned(), actual));
            } else {
                exact += 1;
            }
        }
        assert!(
            silent.is_empty(),
            "{method} silent mismatches ({}): {silent:#?}",
            silent.len()
        );
        assert!(
            counted.is_empty(),
            "{method} unexpected counted cases ({}): {counted:#?}",
            counted.len()
        );
        assert_eq!(exact, expected_len, "{method} case count");
    };

    run_table(
        "directExact",
        include_str!("fixtures/sublist_parent_kinds/java25_arguments_direct.txt"),
        18,
    );
    run_table(
        "helperAndDiscriminate",
        include_str!("fixtures/sublist_parent_kinds/java25_arguments_helpers.txt"),
        10,
    );
    run_table(
        "argumentExtra",
        include_str!("fixtures/sublist_parent_kinds/java25_arguments_extra.txt"),
        82,
    );

    // Explicitly counted argument cases:
    // - 0, 1: `System.identityHashCode(v)` on stale ArrayList / COW views
    //   (identity hash is deliberately unmodelled).
    // - 2: `Collections.addAll(staleView(false))` with 0 varargs (unmodelled
    //   `Collections.addAll`, must count rather than throw CME).
    // - 3: `new LinkedTransferQueue<>(staleView(false))` (deliberately unlisted
    //   `Collection`-param constructor: pins the three-way `ArgCollectionUse::Count`
    //   default against silent stale reads).
    // - 4: `EnumSet.copyOf(staleEnumView)` (deliberately unlisted `Collection`-param
    //   static factory: pins `ArgCollectionUse::Count`).
    // - 5: `Collections.nCopies(2, "a").equals(staleView(false))` (unmodelled
    //   `CopiesList.equals`).
    for id in 0..=5 {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let got = fixture.jar.invoke_method_with_args(
            "demo/ArgumentProbe",
            "argumentCounted",
            "(I)Ljava/lang/String;",
            None,
            &[Value::Int(id)],
            &mut host,
        );
        assert!(
            host.unknown_host_call_count() > 0,
            "argumentCounted({id}) must count at least one call"
        );
        if id == 2 {
            assert_ne!(
                got.ok(),
                Some(Value::Ref(Some("ConcurrentModificationException".into()))),
                "Collections.addAll(stale) with 0 varargs must not throw CME"
            );
        }
        if id == 3 {
            let calls = host.unknown_host_calls();
            assert!(
                calls.iter().any(|(sig, _)| sig
                    == "java/util/concurrent/LinkedTransferQueue#<init>(Ljava/util/Collection;)V"),
                "expected LinkedTransferQueue.<init>(Collection) to be counted by default, got {calls:?}"
            );
        }
    }
}
