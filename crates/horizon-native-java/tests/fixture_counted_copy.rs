//! Java 25 oracle for lists built by a copy constructor over a source the model
//! does not know (issue #745): each row is Java's answer, a refusal naming the
//! producing call, or a counted call. None ends in an internal error.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost};

const PROBE: &str = include_str!("fixtures/counted_copy/demo/Probe.java");

const JAVA25: &str = include_str!("fixtures/counted_copy/java25.txt");

fn fixture() -> javac_fixture::Fixture {
    javac_fixture::Fixture::build("counted-copy", &[("demo/Probe.java", PROBE)])
}

fn expected(name: &str) -> &str {
    JAVA25
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("missing oracle line {name}"))
}

fn run(
    fixture: &javac_fixture::Fixture,
    host: &mut StdHost,
    method: &str,
) -> Result<horizon_native_java::Value, NativeError> {
    fixture.jar.invoke_method_with_args(
        "demo/Probe",
        method,
        "()Ljava/lang/String;",
        None,
        &[],
        host,
    )
}

/// Rows that read nothing unknown: never used, or emptied by `clear()`.
#[test]
fn an_unread_or_cleared_copy_answers_as_java() {
    let fixture = fixture();
    for method in [
        "listNotUsed",
        "identityNotUsed",
        "identityAndPassing",
        "otherListsNotUsed",
        "clearedIsEmpty",
        "clearedThenWritten",
        "clearedThroughView",
        "clearedLinkedList",
        "clearedVector",
        "appendedThenCleared",
        "clearedCopyOnWrite",
        "clearedSubclass",
        "overridingSubclass",
        "unmodifiableListMutators",
        "unmodifiableMapMutators",
        "unmodifiableKnownMutators",
        "searchArrayList",
        "searchLinkedList",
        "searchVector",
        "searchCopyOnWrite",
        "searchArrayDeque",
        "searchImmutable",
        "searchPastNull",
        "searchKnownList",
        "equalsItself",
        "refOverridingSize",
        "refClearThenSize",
        "refKnownList",
        "copyOfCopyCleared",
        "storedByReference",
        "comparedByIdentity",
        "answersWithoutContents",
        "addAllThroughView",
        "searchPastValues",
    ] {
        assert_eq!(fixture.text(method), expected(method), "{method}");
    }
}

#[test]
fn a_read_of_unknown_contents_refuses_naming_the_producing_call() {
    let fixture = fixture();
    for (method, producer) in [
        ("listSize", "synchronizedCollection"),
        ("listGet", "synchronizedCollection"),
        ("hashSetSource", "synchronizedCollection"),
        ("checkedSize", "checkedCollection"),
        ("identityKeySet", "keySet"),
        ("identityValues", "values"),
        ("identitySyncSize", "synchronizedCollection"),
        ("identitySyncToArray", "synchronizedCollection"),
        ("identitySyncAddAll", "synchronizedCollection"),
        ("linkedSize", "synchronizedCollection"),
        ("linkedPeek", "synchronizedCollection"),
        ("vectorElement", "synchronizedCollection"),
        ("vectorCapacity", "synchronizedCollection"),
        ("copyOnWriteSize", "synchronizedCollection"),
        ("subclassSize", "synchronizedCollection"),
        ("subclassOwnRead", "synchronizedCollection"),
        ("isEmpty", "synchronizedCollection"),
        ("forEachLoop", "synchronizedCollection"),
        ("forEachCall", "synchronizedCollection"),
        ("stream", "synchronizedCollection"),
        ("contains", "synchronizedCollection"),
        ("toStringOf", "synchronizedCollection"),
        ("hashCodeOf", "synchronizedCollection"),
        ("equalsOf", "synchronizedCollection"),
        ("removeElement", "synchronizedCollection"),
        ("setAt", "synchronizedCollection"),
        ("addAt", "synchronizedCollection"),
        ("subList", "synchronizedCollection"),
        ("catchesIndex", "synchronizedCollection"),
        ("addThenSize", "synchronizedCollection"),
        ("addThenGet", "synchronizedCollection"),
        ("viewOfCopy", "synchronizedCollection"),
        ("readByJarCode", "synchronizedCollection"),
        ("hashSetCopy", "synchronizedCollection"),
        ("treeSetCopy", "synchronizedCollection"),
        ("arrayDequeCopy", "synchronizedCollection"),
        ("priorityQueueCopy", "synchronizedCollection"),
        ("hashMapCopy", "checkedMap"),
        ("treeMapCopy", "checkedMap"),
        ("addAllInto", "synchronizedCollection"),
        ("putAllInto", "checkedMap"),
        ("refSize", "synchronizedCollection"),
        ("refContains", "synchronizedCollection"),
        ("refToString", "synchronizedCollection"),
        ("refForEach", "synchronizedCollection"),
        ("unboundRefSize", "synchronizedCollection"),
        ("unmodifiableViewSize", "synchronizedCollection"),
        ("copyOfCopy", "synchronizedCollection"),
        ("addCopyTo", "synchronizedCollection"),
        ("searchPastList", "synchronizedCollection"),
        ("otherListCompared", "synchronizedCollection"),
        ("containerText", "synchronizedCollection"),
        ("linkedCopyOfCopy", "synchronizedCollection"),
        ("vectorCopyOfCopy", "synchronizedCollection"),
        ("copyOnWriteCopyOfCopy", "synchronizedCollection"),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        match run(&fixture, &mut host, method) {
            Err(NativeError::UnknownValueUsed { call }) => {
                assert_eq!(call.name, producer, "{method}");
            }
            other => panic!("{method}: expected a refusal naming {producer}, got {other:?}"),
        }
    }
}

/// Storing, passing and identity comparisons read no contents: only the copy
/// constructor and the call that produced its source are counted.
#[test]
fn handling_an_unknown_list_is_not_counted() {
    let fixture = fixture();
    for method in [
        "storedByReference",
        "comparedByIdentity",
        "identityAndPassing",
        "equalsItself",
        "searchArrayList",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        run(&fixture, &mut host, method).unwrap_or_else(|error| panic!("{method}: {error}"));
        let calls = host.unknown_host_calls();
        let counted: usize = calls.iter().map(|(_, times)| *times).sum();
        assert_eq!(counted, 2, "{method}: {calls:?}");
    }
}

/// A set built from the unknown list is counted, on top of the calls that
/// produced it.
#[test]
fn a_set_of_unknown_contents_is_counted() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    run(&fixture, &mut host, "setOfCopy").unwrap_or_else(|error| panic!("setOfCopy: {error}"));
    let calls = host.unknown_host_calls();
    let counted = "java/util/HashSet#<init>(Ljava/util/Collection;)V";
    assert!(
        calls.iter().any(|(call, _)| call == counted),
        "{counted} not counted in {calls:?}"
    );
}
