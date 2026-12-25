//! Reachability and late-view observations, including Java 25 sequenced interfaces.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{Host, NativeError, StdHost};
const PROBE: &str = include_str!("fixtures/reachable_review/Probe.java");
const MUTATOR: &str = include_str!("fixtures/reachable_review/Mutator.java");
const METADATA: &str = include_str!("fixtures/reachable_review/ModMetadata.java");
const ORACLE: &str = include_str!("fixtures/reachable_review/java25.txt");
const VIEWS_ORACLE: &str = include_str!("fixtures/reachable_review/views.txt");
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
/// #705 refuses the first use of a view a counted call returns, so the
/// `*View` rows above stop at the producer. These rows keep the taint itself
/// tested without touching a placeholder: the view exists before the opaque
/// call (`early*`), or it is what the opaque call is handed and the backing
/// collection is read after (`via*`). Each later read is pinned to its exact
/// member and must count once, beside the one opaque `lib/Mutator` call.
/// Two reads return a reference the row then uses (`getValue`, `next`), so
/// #705 refuses at that very read, which still proves it counted.
#[test]
fn views_made_early_or_passed_in_count_the_backing_reads() {
    let fixture = javac_fixture::Fixture::build(
        "reachable-review-views",
        &[
            ("demo/Probe.java", PROBE),
            ("lib/Mutator.java", MUTATOR),
            (
                "net/fabricmc/loader/api/metadata/ModMetadata.java",
                METADATA,
            ),
        ],
    );
    const TREE_SIZE: &str = "java/util/TreeMap#size()I";
    const LIST_SIZE: &str = "java/util/ArrayList#size()I";
    const CONTAINS: &str = "java/util/List#contains(Ljava/lang/Object;)Z";
    const ADD: &str = "lib/Mutator#add(Ljava/util/Map;)V";
    const SET: &str = "lib/Mutator#clearAndSet(Ljava/util/List;)V";
    const CLEAR: &str = "lib/Mutator#clearColl(Ljava/util/Collection;)V";
    const CLEAR_MAP: &str = "lib/Mutator#clearMap(Ljava/util/Map;)V";
    // (row, the later read, the opaque call, refused at that read)
    let rows: &[(&str, &str, &str, bool)] = &[
        ("earlyEntrySet", "java/util/Set#size()I", ADD, false),
        ("earlyKeySet", "java/util/Set#size()I", ADD, false),
        ("earlyValues", "java/util/Collection#size()I", ADD, false),
        (
            "earlyStream",
            "java/util/stream/Stream#count()J",
            ADD,
            false,
        ),
        (
            "earlyEntry",
            "java/util/Map$Entry#getValue()Ljava/lang/Object;",
            "lib/Mutator#put(Ljava/util/Map;)V",
            true,
        ),
        ("earlyReversed", CONTAINS, SET, false),
        ("earlySubList", CONTAINS, SET, false),
        (
            "earlyIterator",
            "java/util/Iterator#next()Ljava/lang/Object;",
            SET,
            true,
        ),
        ("earlyUnmodMap", "java/util/Map#size()I", ADD, false),
        ("earlySyncMap", "java/util/Map#size()I", ADD, false),
        ("viaKeySet", TREE_SIZE, CLEAR, false),
        ("viaValues", TREE_SIZE, CLEAR, false),
        ("viaEntrySet", TREE_SIZE, CLEAR, false),
        ("viaReversed", LIST_SIZE, CLEAR, false),
        ("viaHeadMap", TREE_SIZE, CLEAR_MAP, false),
        ("viaDescMap", TREE_SIZE, CLEAR_MAP, false),
        ("viaSeqKeys", TREE_SIZE, CLEAR, false),
        (
            "viaIterator",
            LIST_SIZE,
            "lib/Mutator#drain(Ljava/util/Iterator;)V",
            false,
        ),
        ("viaSyncList", LIST_SIZE, CLEAR, false),
        ("viaCheckedList", LIST_SIZE, CLEAR, false),
        // #603 F1: only the `subList` edge was missed, because the opaque call
        // was counted inside `mod_count_before`, before the call's baseline.
        ("viaSubList", LIST_SIZE, CLEAR, false),
    ];
    let oracle: std::collections::BTreeMap<&str, &str> = VIEWS_ORACLE
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .collect();
    assert_eq!(oracle.len(), rows.len(), "one oracle line per row");
    let mut failures = Vec::new();
    for &(name, read, opaque, refused) in rows {
        let java = oracle[name];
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
        let count = |member: &str| -> usize {
            calls
                .iter()
                .filter(|(call, _)| call == member)
                .map(|(_, n)| n)
                .sum()
        };
        eprintln!("{name}: Java={java}, Decaf={answer:?}, calls={calls:?}");
        let refused_here = matches!(&answer, Err(NativeError::UnknownValueUsed { call })
            if format!("{}#{}{}", call.owner, call.name, call.descriptor) == read);
        if count(opaque) != 1 || count(read) != 1 || refused != refused_here {
            failures.push(format!(
                "{name}: opaque={} read={} refused_here={refused_here}: {answer:?}",
                count(opaque),
                count(read)
            ));
        }
        if !refused && answer.is_err() {
            failures.push(format!("{name}: unexpected error {answer:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "uncounted backing reads:\n{}",
        failures.join("\n")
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

const CLINIT_PROBE: &str = include_str!("fixtures/reachable_review/ClinitProbe.java");
const INIT: &str = include_str!("fixtures/reachable_review/Init.java");
const CLINIT_ORACLE: &str = include_str!("fixtures/reachable_review/clinit.txt");
const GENERATED: &str = include_str!("fixtures/reachable_review/Generated.java");
const OTHER_BASE: &str = include_str!("fixtures/reachable_review/other/Base.java");
/// A modelled library's static, left out of the jar like a real one.
const ARRAY_UTILS: &str = "package org.apache.commons.lang3; \
     public class ArrayUtils { public static final String[] EMPTY_STRING_ARRAY = new String[0]; }";
/// The loader's own classes, left out of the jar like real ones.
const MOD_INITIALIZER: &str = "package net.fabricmc.api; \
     public interface ModInitializer { void onInitialize(); }";
const EVENTS: &str = "package net.fabricmc.api; \
     public class Events { public static final Object EVENT = new Object(); }";
const MIXIN: &str = "package org.spongepowered.asm.mixin; \
     public @interface Mixin { Class<?>[] value() default {}; }";
const ACCESSOR: &str = "package org.spongepowered.asm.mixin.gen; \
     import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) \
     public @interface Accessor { String value() default \"\"; }";
const INVOKER: &str = "package org.spongepowered.asm.mixin.gen; \
     import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) \
     public @interface Invoker { String value() default \"\"; }";

fn clinit_fixture(name: &str) -> javac_fixture::Fixture {
    javac_fixture::Fixture::build(
        name,
        &[
            ("demo/Probe.java", CLINIT_PROBE),
            ("demo/Generated.java", GENERATED),
            ("demo/other/Base.java", OTHER_BASE),
            ("lib/Init.java", INIT),
            ("org/apache/commons/lang3/ArrayUtils.java", ARRAY_UTILS),
            ("net/fabricmc/api/ModInitializer.java", MOD_INITIALIZER),
            ("net/fabricmc/api/Events.java", EVENTS),
            ("org/spongepowered/asm/mixin/Mixin.java", MIXIN),
            ("org/spongepowered/asm/mixin/gen/Accessor.java", ACCESSOR),
            ("org/spongepowered/asm/mixin/gen/Invoker.java", INVOKER),
        ],
    )
}

fn oracle_rows() -> std::collections::BTreeMap<&'static str, &'static str> {
    CLINIT_ORACLE
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .collect()
}

/// #716: an omitted class's `<clinit>` taints what it can reach, on its first
/// trigger only. `clinit.txt` is Java 25's answer for each row, one JVM per row
/// (`javac --release 25` over `ClinitProbe.java` as `demo/Probe.java`,
/// `other/Base.java`, `Init.java`, the `ArrayUtils`, `ModInitializer` and `Events`
/// stubs and a `Main` that prints `row=answer`, run with `LC_ALL=en_US.UTF-8`).
#[test]
fn an_omitted_class_initializer_taints_what_it_can_reach_once() {
    let fixture = clinit_fixture("reachable-review-clinit");
    const SIZE: &str = "java/util/List#size()I";
    // (row, whether its `size()` must count, the trigger and its count)
    let rows: &[(&str, bool, Option<(&str, usize)>)] = &[
        ("getStatic", true, Some(("lib/Init$Get#XI", 1))),
        ("putStatic", true, Some(("lib/Init$Put#YI", 1))),
        // The write and the read-back are counted: what the class's own code did
        // to the field since cannot be known.
        ("putThenGet", false, Some(("lib/Init$Read#YI", 2))),
        ("newObject", true, Some(("lib/Init$Make#<clinit>()V", 1))),
        ("superClass", true, Some(("lib/Init$Base#<clinit>()V", 1))),
        ("invokeStatic", true, Some(("lib/Init$Call#touch()V", 1))),
        ("secondGet", false, Some(("lib/Init$Once#XI", 2))),
        ("inheritedThenOwn", true, Some(("lib/Init$Child#CI", 1))),
        ("secondPut", false, Some(("lib/Init$Twice#YI", 2))),
        ("constant", false, None),
        ("jdkStatic", false, None),
        ("libraryStatic", false, None),
        ("ctorRef", true, Some(("lib/Init$Ref#<clinit>()V", 1))),
        (
            "ctorRefFunction",
            true,
            Some(("lib/Init$RefArg#<clinit>()V", 1)),
        ),
        (
            "ctorRefStream",
            true,
            Some(("lib/Init$RefMap#<clinit>()V", 1)),
        ),
        (
            "subCtorRef",
            true,
            Some(("lib/Init$RefBase#<clinit>()V", 1)),
        ),
        ("staticRef", true, Some(("lib/Init$CallRef#touch()V", 1))),
        // A superinterface is counted: that it has no default method is not known.
        (
            "interfaceNew",
            true,
            Some(("lib/Init$Defaulted#<clinit>()V", 1)),
        ),
        (
            "interfaceStaticCall",
            true,
            Some(("lib/Init$Defaulted#<clinit>()V", 1)),
        ),
        (
            "interfaceThroughInterface",
            true,
            Some(("lib/Init$Defaulted#<clinit>()V", 1)),
        ),
        (
            "interfaceField",
            true,
            Some(("demo/Probe$FieldImpl#FLjava/lang/Object;", 1)),
        ),
        (
            "interfaceFieldLater",
            true,
            Some(("demo/Probe$LaterImpl#FLjava/lang/Object;", 1)),
        ),
        (
            "interfaceFieldOfInterface",
            true,
            Some(("demo/Probe$FieldsChild#FLjava/lang/Object;", 1)),
        ),
        (
            "superInterfaceField",
            true,
            Some(("demo/Probe$HeldSub#FLjava/lang/Object;", 1)),
        ),
        // Counted though Java answers 1: whether the interface declares a default
        // method cannot be known.
        (
            "interfaceWithoutDefault",
            true,
            Some(("lib/Init$Fields#<clinit>()V", 1)),
        ),
        ("knownInterfaces", false, None),
        ("loaderStatic", false, None),
        ("inheritedPut", false, Some(("demo/Probe$PutSub#XI", 2))),
        (
            "inheritedPutTaints",
            true,
            Some(("demo/Probe$PutSub#XI", 1)),
        ),
    ];
    let oracle = oracle_rows();
    assert_eq!(
        oracle.len(),
        rows.len() + SUPERTYPE_ROWS.len(),
        "one oracle line per row"
    );
    let mut failures = Vec::new();
    for &(name, read_counts, trigger) in rows {
        let java = oracle[name];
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
        let count = |member: &str| -> usize {
            calls
                .iter()
                .filter(|(call, _)| call == member)
                .map(|(_, n)| n)
                .sum()
        };
        eprintln!("{name}: Java={java}, Decaf={answer:?}, calls={calls:?}");
        if count(SIZE) != usize::from(read_counts) {
            failures.push(format!("{name}: size() counted {}", count(SIZE)));
        }
        if let Some((member, times)) = trigger
            && count(member) != times
        {
            failures.push(format!("{name}: {member} counted {}", count(member)));
        }
        let exact =
            matches!(&answer, Ok(horizon_native_java::Value::Ref(Some(text))) if text == java);
        // These two read back a static of an omitted class, which is counted.
        let read_back = matches!(name, "putThenGet" | "inheritedPut");
        if answer.is_err() || (!read_counts && !read_back && !exact) {
            failures.push(format!("{name}: Java={java}, Decaf={answer:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The row is refused: it used the answer of the counted call.
const REFUSED: &str = "<refused>";
const ERRONEOUS_GET_CAUSE: (&str, usize) = (
    "java/lang/NoClassDefFoundError#getCause()Ljava/lang/Throwable;",
    1,
);
const SIZE_CALL: (&str, usize) = ("java/util/List#size()I", 1);
const GET_CAUSE: (&str, usize) = ("java/lang/Throwable#getCause()Ljava/lang/Throwable;", 1);

/// `(row, the answer when it is not Java's, every counted call)`.
type Row = (
    &'static str,
    Option<&'static str>,
    &'static [(&'static str, usize)],
);

/// The review of #760: superinterfaces (also of lambdas and proxies), the order of
/// `new` and a null argument, field resolution past an omitted superinterface,
/// statics of omitted classes read back, the cause chain of a failed lambda class and
/// the enums a reflective annotation read initializes (counted when their order between
/// two defaults can be seen) and a second proxy over interfaces that failed to initialize.
const SUPERTYPE_ROWS: &[Row] = &[
    // Java runs the initializer; what it stores or throws is only counted here.
    (
        "interfaceScalar",
        Some("0"),
        &[("lib/Init$Marks#<clinit>()V", 1)],
    ),
    (
        "interfaceThrows",
        Some("ok"),
        &[("lib/Init$Fails#<clinit>()V", 1)],
    ),
    (
        "interfaceOrder",
        None,
        &[SIZE_CALL, ("lib/Init$Ordered#<clinit>()V", 1)],
    ),
    ("jarOrder", None, &[]),
    ("jarLambdaOrder", None, &[]),
    ("jarLambdaFails", None, &[]),
    (
        "lambda",
        None,
        &[SIZE_CALL, ("lib/Init$Supplied#<clinit>()V", 1)],
    ),
    (
        "methodRefLambda",
        None,
        &[SIZE_CALL, ("lib/Init$Supplied#<clinit>()V", 1)],
    ),
    (
        "proxy",
        None,
        &[SIZE_CALL, ("lib/Init$Proxied#<clinit>()V", 1)],
    ),
    (
        "ctorRefNull",
        None,
        &[SIZE_CALL, ("lib/Init$NullRef#<clinit>()V", 1)],
    ),
    (
        "subCtorRefNull",
        None,
        &[SIZE_CALL, ("lib/Init$NullBase#<clinit>()V", 1)],
    ),
    ("jarCtorRefNull", None, &[]),
    ("staticRefNull", None, &[]),
    (
        "hiddenField",
        None,
        &[
            ("demo/Probe$Hiding#FLjava/lang/Object;", 1),
            SIZE_CALL,
            ("lib/Init$Hides#<clinit>()V", 1),
        ],
    ),
    (
        "hiddenThroughSuper",
        None,
        &[
            ("demo/Probe$Leaf#FLjava/lang/Object;", 1),
            SIZE_CALL,
            ("lib/Init$Hides#<clinit>()V", 1),
        ],
    ),
    (
        "hiddenThroughInterface",
        None,
        &[
            ("demo/Probe$Deep#FLjava/lang/Object;", 1),
            SIZE_CALL,
            ("lib/Init$Hides#<clinit>()V", 1),
        ],
    ),
    (
        "hiddenForeignPackage",
        None,
        &[
            ("demo/Probe$ForeignHiding#FLjava/lang/Object;", 1),
            SIZE_CALL,
            ("lib/Init$Hides#<clinit>()V", 1),
        ],
    ),
    ("inheritedFields", None, &[]),
    (
        "putAlias",
        Some("0"),
        &[
            ("demo/Probe$AliasSub#XI", 1),
            ("lib/Init$AliasBase#<clinit>()V", 1),
            ("lib/Init$AliasBase#XI", 2),
        ],
    ),
    (
        "putAliasOmitted",
        Some("0"),
        &[("lib/Init$AliasBase#XI", 2), ("lib/Init$AliasChild#XI", 1)],
    ),
    (
        "putMutated",
        Some("0"),
        &[("lib/Init$Mutated#YI", 2), ("lib/Init$Mutated#bump()V", 1)],
    ),
    (
        "putEscapes",
        None,
        &[
            SIZE_CALL,
            ("lib/Init$Keeper#empty()V", 1),
            ("lib/Init$Keeper#keptLjava/util/List;", 2),
        ],
    ),
    (
        "annotationValue",
        None,
        &[SIZE_CALL, ("lib/Init$Color#<clinit>()V", 1)],
    ),
    (
        "fieldRefGet",
        None,
        &[("lib/Init$FieldBase#<clinit>()V", 1)],
    ),
    (
        "fieldRefSet",
        None,
        &[("lib/Init$FieldBase#<clinit>()V", 1)],
    ),
    ("accessorGet", None, &[SIZE_CALL, ("lib/Init$AccGet#xI", 1)]),
    ("accessorSet", None, &[SIZE_CALL, ("lib/Init$AccSet#xI", 1)]),
    (
        "invoker",
        None,
        &[SIZE_CALL, ("lib/Init$AccCall#poke()V", 1)],
    ),
    (
        "invokerTwice",
        None,
        &[SIZE_CALL, ("lib/Init$AccTwice#poke()V", 2)],
    ),
    (
        "invokerInstance",
        None,
        &[
            SIZE_CALL,
            ("lib/Init$AccInstance#<clinit>()V", 1),
            ("lib/Init$AccInstance#poke()V", 1),
        ],
    ),
    ("lambdaCause", None, &[]),
    ("lambdaRootCause", Some(REFUSED), &[GET_CAUSE]),
    ("methodRefCause", None, &[]),
    ("lambdaErrorCause", None, &[]),
    ("lambdaWordedCause", None, &[]),
    ("lambdaAgain", None, &[]),
    ("lambdaAgainCause", Some(REFUSED), &[GET_CAUSE]),
    ("erroneousCause", Some(REFUSED), &[ERRONEOUS_GET_CAUSE]),
    (
        "annotationEager",
        None,
        &[SIZE_CALL, ("lib/Init$Level#<clinit>()V", 1)],
    ),
    (
        "annotationEagerAbsent",
        None,
        &[SIZE_CALL, ("lib/Init$Level#<clinit>()V", 1)],
    ),
    (
        "annotationEagerDefault",
        None,
        &[SIZE_CALL, ("lib/Init$Fallback#<clinit>()V", 1)],
    ),
    ("annotationEagerOrder", None, &[]),
    ("annotationEagerSuper", None, &[]),
    ("annotationEagerInherited", None, &[]),
    ("annotationEagerByType", None, &[]),
    ("annotationEagerField", None, &[]),
    ("annotationEagerMethod", None, &[]),
    ("annotationEagerThrows", None, &[]),
    ("annotationNotRead", None, &[]),
    // The order between two defaults of one interface is not fixed, so it is
    // counted when two initializers can be seen.
    (
        "annotationOrderPair",
        None,
        &[("demo/Probe$OrdPair#<defaults>()V", 1)],
    ),
    (
        "annotationOrderNested",
        None,
        &[("demo/Probe$OrdNesting#<defaults>()V", 1)],
    ),
    (
        "annotationOrderInterfaces",
        None,
        &[("demo/Probe$OrdInherited2#<defaults>()V", 1)],
    ),
    ("annotationOrderInert", None, &[]),
    ("annotationOrderOneLoud", None, &[]),
    ("annotationOrderSettled", None, &[]),
    // `$ProxyN` in the message of a second proxy's failure cannot be known.
    ("proxyAgain", None, &[]),
    (
        "proxyAgainMessage",
        Some(REFUSED),
        &[("java/lang/Error#getMessage()Ljava/lang/String;", 1)],
    ),
    (
        "proxyAgainText",
        Some(REFUSED),
        &[("java/lang/Error#toString()Ljava/lang/String;", 1)],
    ),
    (
        "proxyAgainWrapped",
        Some(REFUSED),
        &[(
            "java/lang/RuntimeException#getMessage()Ljava/lang/String;",
            1,
        )],
    ),
    (
        "proxyAgainConcat",
        Some(REFUSED),
        &[
            (
                "java/lang/NoClassDefFoundError#toString()Ljava/lang/String;",
                1,
            ),
            ("java/lang/Object#toString()Ljava/lang/String;", 1),
        ],
    ),
    (
        "proxyAgainValueOf",
        Some(REFUSED),
        &[
            (
                "java/lang/NoClassDefFoundError#toString()Ljava/lang/String;",
                1,
            ),
            ("java/lang/Object#toString()Ljava/lang/String;", 1),
        ],
    ),
];

/// The rows `Generated.java` also runs through generated accessors and invokers,
/// with the calls it counts beyond the direct access's.
const GENERATED_ROWS: &[(&str, &[(&str, usize)])] = &[
    ("accessorGet", &[]),
    ("accessorSet", &[]),
    ("invoker", &[]),
    ("invokerTwice", &[]),
    (
        "invokerInstance",
        &[(
            "demo/Generated$Instance#<checkcast>(Ljava/lang/Object;)Ldemo/Generated$Instance;",
            1,
        )],
    ),
];

#[test]
fn supertypes_references_and_omitted_statics_count_like_java() {
    let fixture = clinit_fixture("reachable-review-supertypes");
    let oracle = oracle_rows();
    let mut failures = Vec::new();
    let mut check = |class: &str, row: &str, other: Option<&str>, expected: &[(&str, usize)]| {
        let java = oracle[row];
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            class,
            row,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls: std::collections::BTreeMap<String, usize> =
            host.unknown_host_calls().into_iter().collect();
        let expected: std::collections::BTreeMap<String, usize> = expected
            .iter()
            .map(|&(call, times)| (call.to_owned(), times))
            .collect();
        let text = other.unwrap_or(java);
        let answered = if text == REFUSED {
            matches!(
                &answer,
                Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
            )
        } else {
            matches!(&answer, Ok(horizon_native_java::Value::Ref(Some(found))) if found == text)
        };
        if !answered || calls != expected {
            failures.push(format!(
                "{class} {row}: Java={java}, Decaf={answer:?}, calls={calls:?}"
            ));
        }
    };
    for &(row, other, calls) in SUPERTYPE_ROWS {
        check("demo/Probe", row, other, calls);
    }
    for &(row, extra) in GENERATED_ROWS {
        let &(_, other, calls) = SUPERTYPE_ROWS
            .iter()
            .find(|(name, ..)| *name == row)
            .unwrap();
        check("demo/Generated", row, other, &[calls, extra].concat());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A static access the host refuses to count never ran the initializer, so the next
/// run on a host that counts triggers it again. The second run makes its collection
/// before the access, so only a new trigger can count its `size()`.
#[test]
fn a_refused_static_access_records_no_initializer() {
    let fixture = clinit_fixture("reachable-review-refused");
    let mut failures = Vec::new();
    for (class, refused, row) in [
        ("demo/Probe", "getStatic", "freshThenGet"),
        ("demo/Probe", "putStatic", "freshThenPut"),
        ("demo/Generated", "accessorGet", "freshThenGet"),
        ("demo/Generated", "accessorSet", "freshThenSet"),
    ] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new().with_strict_unknown_host_calls());
        let run = |name: &str, host: &mut StdHost| {
            fixture.jar.invoke_method_with_args(
                class,
                name,
                "()Ljava/lang/String;",
                None,
                &[],
                host,
            )
        };
        let first = run(refused, &mut host);
        host.set_strict_unknown_host_calls(false);
        let second = run(row, &mut host);
        let size: usize = host
            .unknown_host_calls()
            .iter()
            .filter(|(call, _)| call == SIZE_CALL.0)
            .map(|(_, times)| times)
            .sum();
        if !matches!(first, Err(NativeError::UnknownHostCall(_))) || second.is_err() || size != 1 {
            failures.push(format!(
                "{class} {row}: first={first:?}, second={second:?}, size() counted {size}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
