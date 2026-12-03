//! JDK 25 oracle fixture for map `compute`, `computeIfAbsent`, `computeIfPresent`,
//! `merge`, `replaceAll`, and map view `removeIf` across JDK and Guava maps (#598).
//!
//! Every expected output in `java25.txt` and `guava_java25.txt` is captured verbatim
//! from OpenJDK 25.0.5 (`javac --release 21`, `java -cp ...`).
//!
//! Each case is either:
//! - Exact: matches JDK 25 output with zero unknown host calls; or
//! - On the explicit, commented `COUNTED` list: asserted to record unknown host calls
//!   AND asserted that a later read (`size`/`get`/`toString`/`entrySet`) of the same
//!   map is also counted (proving taint).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
use javac_fixture::Fixture;
use std::collections::BTreeMap;

const PROBE: &str = include_str!("fixtures/map_compute_functions/Probe.java");
const JAVA25: &str = include_str!("fixtures/map_compute_functions/java25.txt");
const NULL_ARG_PROBE: &str = include_str!("fixtures/map_compute_functions/NullArgProbe.java");
const NULL_ARGS_JAVA25: &str = include_str!("fixtures/map_compute_functions/null_args_java25.txt");
const REVIEW_PROBE: &str = include_str!("fixtures/map_compute_functions/review/Probe.java");
const REVIEW_JAVA25: &str = include_str!("fixtures/map_compute_functions/review/java25.txt");
const ROUND4_PROBE: &str = include_str!("fixtures/map_compute_functions/Round4Probe.java");
const ROUND4_JAVA25: &str = include_str!("fixtures/map_compute_functions/round4_java25.txt");
const ROUND5_PROBE: &str = include_str!("fixtures/map_compute_functions/Round5Probe.java");
const ROUND5_JAVA25: &str = include_str!("fixtures/map_compute_functions/round5_java25.txt");
const ROUND6_PROBE: &str = include_str!("fixtures/map_compute_functions/Round6Probe.java");
const ROUND6_JAVA25: &str = include_str!("fixtures/map_compute_functions/round6_java25.txt");
const GUAVA_PROBE: &str = include_str!("fixtures/map_compute_functions/GuavaProbe.java");
const GUAVA_JAVA25: &str = include_str!("fixtures/map_compute_functions/guava_java25.txt");

const GSON_STUB: &str = r#"package com.google.gson;
public final class Gson {
    public Gson() {}
    public String toJson(Object src) { return null; }
    public JsonElement toJsonTree(Object src) { return null; }
}"#;

const JSON_ELEMENT_STUB: &str = r#"package com.google.gson;
public abstract class JsonElement {}"#;

const GUAVA_BIMAP: &str = r#"package com.google.common.collect;
import java.util.*;
public interface BiMap<K, V> extends Map<K, V> {
    V forcePut(K key, V value);
    BiMap<V, K> inverse();
    @Override Set<V> values();
}"#;

const GUAVA_HASH_BIMAP: &str = r#"package com.google.common.collect;
import java.util.*;
public final class HashBiMap<K, V> extends AbstractMap<K, V> implements BiMap<K, V> {
    public static <K, V> HashBiMap<K, V> create() { throw new AssertionError(); }
    @Override public V put(K key, V value) { throw new AssertionError(); }
    @Override public V forcePut(K key, V value) { throw new AssertionError(); }
    @Override public BiMap<V, K> inverse() { throw new AssertionError(); }
    @Override public Set<V> values() { throw new AssertionError(); }
    @Override public Set<Entry<K, V>> entrySet() { throw new AssertionError(); }
}"#;

const GUAVA_IMMUTABLE_MAP: &str = r#"package com.google.common.collect;
import java.util.*;
public abstract class ImmutableMap<K, V> implements Map<K, V> {
    public static <K, V> ImmutableMap<K, V> of(K k1, V v1) { throw new AssertionError(); }
}"#;

const GUAVA_MAPS: &str = r#"package com.google.common.collect;
import java.util.concurrent.ConcurrentMap;
public final class Maps {
    public static <K, V> ConcurrentMap<K, V> newConcurrentMap() { throw new AssertionError(); }
}"#;

/// Cases that must be COUNTED (and must taint the map so later reads also count).
const COUNTED_JDK: &[(&str, &str)] = &[
    // Inner callback calls Runtime.freeMemory() (counted): op must count, skip mutation, and taint map.
    (
        "hashMapComputeInnerCounted",
        "inner counted call in HashMap.compute",
    ),
    (
        "hashMapComputeIfAbsentInnerCounted",
        "inner counted call in HashMap.computeIfAbsent",
    ),
    (
        "hashMapComputeIfPresentInnerCounted",
        "inner counted call in HashMap.computeIfPresent",
    ),
    (
        "hashMapMergeInnerCounted",
        "inner counted call in HashMap.merge",
    ),
    (
        "hashMapReplaceAllInnerCounted",
        "inner counted call in HashMap.replaceAll",
    ),
    (
        "hashMapViewRemoveIfInnerCounted",
        "inner counted call in HashMap.keySet().removeIf",
    ),
    (
        "linkedHashMapInnerCounted",
        "inner counted call in LinkedHashMap.merge",
    ),
    (
        "treeMapInnerCounted",
        "inner counted call in TreeMap.computeIfPresent",
    ),
    (
        "hashtableComputeInnerCounted",
        "inner counted call in Hashtable.compute",
    ),
    (
        "hashtableMergeInnerCounted",
        "inner counted call in Hashtable.merge",
    ),
    // Hashtable with >= 2 entries iterates its 11-bucket table in bucket order (unmodelled).
    (
        "hashtableReplaceAllMultiCounted",
        "multi-entry Hashtable.replaceAll depends on Hashtable bucket order",
    ),
    (
        "identityMapInnerCounted",
        "inner counted call in IdentityHashMap.compute",
    ),
    // IdentityHashMap with >= 2 entries iterates in identity-hash order (nondeterministic).
    (
        "identityMapReplaceAllMultiCounted",
        "multi-entry IdentityHashMap.replaceAll depends on identity hash order",
    ),
    (
        "weakHashMapInnerCounted",
        "inner counted call in WeakHashMap.computeIfPresent",
    ),
    // WeakHashMap with >= 2 entries iterates its internal hash table (unmodelled).
    (
        "weakHashMapReplaceAllMultiCounted",
        "multi-entry WeakHashMap.replaceAll depends on WeakHashMap table order",
    ),
    // ConcurrentHashMap recursive mutation during compute* depends on bin-lock / ReservationNode rules.
    (
        "chmMutateSameKey",
        "ConcurrentHashMap recursive update inside compute callback",
    ),
    (
        "chmMutateAbsentSameKey",
        "ConcurrentHashMap recursive update on absent key inside computeIfAbsent callback",
    ),
    (
        "chmInnerCounted",
        "inner counted call in ConcurrentHashMap.compute",
    ),
    // ConcurrentHashMap with >= 2 entries iterates its concurrent hash table (unmodelled).
    (
        "chmReplaceAllMultiCounted",
        "multi-entry ConcurrentHashMap.replaceAll depends on ConcurrentHashMap table order",
    ),
    (
        "enumMapInnerCounted",
        "inner counted call in EnumMap.compute",
    ),
];

const COUNTED_GUAVA: &[(&str, &str)] = &[
    (
        "hashBiMapComputeInnerCounted",
        "inner counted call in HashBiMap.compute",
    ),
    (
        "hashBiMapReplaceAllCounted",
        "multi-entry HashBiMap.replaceAll depends on BiMap hash table order",
    ),
    (
        "hashBiMapViewRemoveIfCounted",
        "multi-entry HashBiMap.keySet().removeIf depends on BiMap hash table order",
    ),
    (
        "mapsNewConcurrentMapInnerCounted",
        "inner counted call in Maps.newConcurrentMap().compute",
    ),
];

/// Coordinator's 22-case independent review probe: access-order `LinkedHashMap`
/// iteration order is unmodelled (`toString` counts).
const COUNTED_REVIEW: &[(&str, &str)] = &[
    (
        "lhmAccessOrderCompute",
        "access-order LinkedHashMap iteration order is unmodelled",
    ),
    (
        "lhmAccessOrderComputeIfAbsentPresent",
        "access-order LinkedHashMap iteration order is unmodelled",
    ),
    (
        "lhmAccessOrderMerge",
        "access-order LinkedHashMap iteration order is unmodelled",
    ),
];

/// Round 4 review cases that must be COUNTED (and must taint so the later read counts).
const COUNTED_ROUND4: &[(&str, &str)] = &[
    (
        "enclosingListToString",
        "tainted map read via enclosing ArrayList.toString()",
    ),
    (
        "enclosingListConcat",
        "tainted map read via StringConcatFactory on enclosing ArrayList",
    ),
    (
        "enclosingTreeMapValueToString",
        "tainted map read via enclosing TreeMap.toString()",
    ),
    (
        "enclosingListHashCode",
        "tainted map read via enclosing ArrayList.hashCode()",
    ),
    (
        "enclosingHashSetAddTainted",
        "tainted map inserted into HashSet holding an equal map",
    ),
    (
        "enclosingHashMapValueBeforeTaint",
        "map placed into outer HashMap before being tainted",
    ),
    (
        "enclosingNestedListToString",
        "tainted map nested two lists deep read via toString()",
    ),
    (
        "enclosingListCopyOf",
        "tainted map inside ArrayList copied via List.copyOf()",
    ),
    (
        "enclosingListEquals",
        "tainted map inside ArrayList compared via equals()",
    ),
    (
        "singleEntryHashtableRemoveIfMutateFalse",
        "single-entry Hashtable view removeIf with structural modification depends on bucket scan",
    ),
    (
        "singleEntryWeakHashMapRemoveIfMutateFalse",
        "single-entry WeakHashMap view removeIf with structural modification depends on bucket scan",
    ),
    (
        "singleEntryIdentityHashMapRemoveIfMutateFalse",
        "single-entry IdentityHashMap view removeIf with structural modification depends on identity hashes",
    ),
    (
        "weakPutOverrideMergeAbsent",
        "WeakHashMap subclass overriding put() is called virtually by Map.merge",
    ),
    (
        "weakPutOverrideMergePresentNullOld",
        "WeakHashMap subclass overriding put() is called virtually by Map.merge",
    ),
    (
        "weakGetOverrideCompute",
        "WeakHashMap subclass overriding get() is called virtually by Map.compute",
    ),
    (
        "weakRemoveOverrideCompute",
        "WeakHashMap subclass overriding remove() is called virtually by Map.compute",
    ),
    (
        "enumPutOverrideMergeAbsent",
        "EnumMap subclass overriding put() is called virtually by Map.merge",
    ),
    (
        "identityPutOverrideComputeAndMerge",
        "IdentityHashMap subclass overriding put() is called virtually by Map.merge/compute*",
    ),
    (
        "lruRemoveEldestCompute",
        "LinkedHashMap subclass overriding removeEldestEntry() is called by compute",
    ),
];

const COUNTED_ROUND5: &[(&str, &str)] = &[
    (
        "recordTaintedToString",
        "record ObjectMethods toString() reading tainted map component",
    ),
    (
        "recordTaintedMutatedAfterInit",
        "record ObjectMethods toString() reading map tainted after record construction",
    ),
    (
        "recordTaintedHashCode",
        "record ObjectMethods hashCode() reading tainted map component",
    ),
    (
        "recordTaintedEquals",
        "record ObjectMethods equals() reading tainted map component",
    ),
    (
        "recordTaintedEqualsReverse",
        "record ObjectMethods equals() comparing untainted record against tainted record",
    ),
    (
        "recordNestedListRecordToString",
        "nested record-in-list-in-record toString() reaching tainted map",
    ),
    (
        "recordNestedListRecordHashCode",
        "nested record-in-list-in-record hashCode() reaching tainted map",
    ),
    (
        "recordNestedListRecordEquals",
        "nested record-in-list-in-record equals() reaching tainted map",
    ),
    (
        "recordInArrayListToString",
        "ArrayList holding record holding tainted map read via toString()",
    ),
    (
        "plainToStringTainted",
        "plain jar class overridden toString() doing \"\" + this.map counts through map read",
    ),
    (
        "plainConcatToStringTainted",
        "plain jar class overridden toString() doing \"m=\" + this.map counts through map read",
    ),
    (
        "objectsHashRecordTainted",
        "Objects.hash() over record holding tainted map",
    ),
    (
        "arraysHashCodeRecordTainted",
        "Arrays.hashCode() over array containing record holding tainted map",
    ),
    (
        "arraysDeepToStringRecordTainted",
        "Arrays.deepToString() over array containing record holding tainted map",
    ),
    (
        "stringValueOfRecordTainted",
        "String.valueOf() on record holding tainted map",
    ),
    (
        "concatRecordTainted",
        "string concatenation with record holding tainted map",
    ),
    (
        "formatRecordTainted",
        "String.format(\"%s\", ...) with record holding tainted map",
    ),
    (
        "optionalRecordToStringTainted",
        "Optional.of(record).toString() reaching tainted map",
    ),
    (
        "hashSetAddRecordTainted",
        "HashSet.add(record) hashing record holding tainted map",
    ),
];

fn parse_oracle(text: &str) -> Vec<(&str, &str)> {
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.split_once('=')
                .unwrap_or_else(|| panic!("malformed oracle line: {line}"))
        })
        .collect()
}

fn has_tainted_read(unknown_calls: &[(String, usize)]) -> bool {
    unknown_calls.iter().any(|(sig, _)| {
        sig.contains("#size()I")
            || sig.contains("#get(Ljava/lang/Object;)Ljava/lang/Object;")
            || sig.contains("#toString()Ljava/lang/String;")
            || sig.contains("#deepToString([Ljava/lang/Object;)Ljava/lang/String;")
            || sig.contains("#valueOf(Ljava/lang/Object;)Ljava/lang/String;")
            || sig.contains("#format(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;")
            || sig.contains("#entrySet()Ljava/util/Set;")
            || sig.contains("#hashCode()I")
            || sig.contains("#hashCode([Ljava/lang/Object;)I")
            || sig.contains("#hash([Ljava/lang/Object;)I")
            || sig.contains("#equals(Ljava/lang/Object;)Z")
            || sig.contains("#add(Ljava/lang/Object;)Z")
            || sig.contains("#copyOf(Ljava/util/Collection;)Ljava/util/List;")
            || sig.contains("#toJson(")
            || sig.contains("#toJsonTree(")
    })
}

fn run_suite(
    fixture: &Fixture,
    class: &str,
    oracle: &[(&str, &str)],
    counted_list: &[(&str, &str)],
) {
    let counted_map: BTreeMap<&str, &str> = counted_list.iter().copied().collect();
    let mut exact = 0usize;
    let mut counted = 0usize;
    let mut silent = 0usize;
    let mut failures = Vec::new();

    for &(method, expected) in oracle {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let outcome = fixture.jar.invoke_method_with_args(
            class,
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let unknown = host.unknown_host_calls();
        let unknown_count = host.unknown_host_call_count();
        // An opaque callback result can stop at javac's checkcast before
        // the later read probes execute. Continued runs must still count them.
        let refused = matches!(
            &outcome,
            Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
        );
        if counted_list == COUNTED_JDK && counted_map.contains_key(method) {
            let before = host.unknown_host_call_count();
            let _later = fixture.jar.invoke_method(
                class,
                "readSavedMap",
                "()Ljava/lang/String;",
                None,
                &mut host,
            );
            let after = host.unknown_host_calls();
            let signature = "java/util/Map#size()I";
            let previous = unknown
                .iter()
                .find(|(call, _)| call == signature)
                .map_or(0, |(_, n)| *n);
            assert_eq!(
                host.unknown_host_call_count() - before,
                1,
                "{method}: {_later:?}; {after:?}"
            );
            assert_eq!(
                after
                    .iter()
                    .find(|(call, _)| call == signature)
                    .map_or(0, |(_, n)| *n)
                    - previous,
                1,
                "{method}"
            );
        }
        let actual = match outcome {
            Ok(Value::Ref(Some(text))) => Ok(text),
            Ok(other) => Err(format!("non-string result: {other:?}")),
            Err(err) => Err(format!("error: {err}")),
        };

        if let Some(reason) = counted_map.get(method) {
            if unknown_count == 0 {
                silent += 1;
                failures.push(format!(
                    "{method}: EXPECTED COUNTED ({reason}), got 0 unknown calls (actual={actual:?}, expected={expected:?})"
                ));
            } else if !refused && !has_tainted_read(&unknown) {
                counted += 1;
                failures.push(format!(
                    "{method}: COUNTED ({reason}) but NO later read (size/get/toString/entrySet) counted — map NOT tainted! unknown={unknown:?}"
                ));
            } else {
                counted += 1;
            }
        } else {
            match (&actual, unknown_count) {
                (Ok(text), 0) if text == expected => {
                    exact += 1;
                }
                (Ok(text), 0) => {
                    silent += 1;
                    failures.push(format!(
                        "{method}: SILENT WRONG (0 unknown calls)\n  expected: {expected}\n  actual:   {text}"
                    ));
                }
                (Err(err), 0) => {
                    silent += 1;
                    failures.push(format!(
                        "{method}: SILENT ERROR (0 unknown calls): {err} (expected: {expected})"
                    ));
                }
                (_, n) => {
                    counted += 1;
                    failures.push(format!(
                        "{method}: UNEXPECTED COUNTED ({n} unknown calls: {unknown:?}), actual={actual:?}, expected={expected:?}"
                    ));
                }
            }
        }
    }

    eprintln!(
        "[{class}] total={} exact={exact} counted={counted} silent={silent}",
        oracle.len()
    );
    assert!(
        failures.is_empty(),
        "[{class}] {} failure(s) (exact={exact}, counted={counted}, silent={silent}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn jdk_map_compute_merge_replace_all_and_view_remove_if_match_java25() {
    let fixture = Fixture::build("map-compute-functions-jdk", &[("demo/Probe.java", PROBE)]);
    let oracle = parse_oracle(JAVA25);
    run_suite(&fixture, "demo/Probe", &oracle, COUNTED_JDK);
}

#[test]
fn jdk_map_null_arguments_and_messages_match_java25() {
    let fixture = Fixture::build(
        "map-compute-functions-null-args",
        &[("demo/NullArgProbe.java", NULL_ARG_PROBE)],
    );
    let oracle = parse_oracle(NULL_ARGS_JAVA25);
    run_suite(&fixture, "demo/NullArgProbe", &oracle, &[]);
}

#[test]
fn review_probe_22_cases_match_java25_or_count() {
    let fixture = Fixture::build(
        "map-compute-functions-review",
        &[("demo/Probe.java", REVIEW_PROBE)],
    );
    let oracle = parse_oracle(REVIEW_JAVA25);
    run_suite(&fixture, "demo/Probe", &oracle, COUNTED_REVIEW);
}

#[test]
fn round4_enclosing_taint_subclasses_and_cme_match_java25_or_count() {
    let fixture = Fixture::build(
        "map-compute-functions-round4",
        &[("demo/Round4Probe.java", ROUND4_PROBE)],
    );
    let oracle = parse_oracle(ROUND4_JAVA25);
    run_suite(&fixture, "demo/Round4Probe", &oracle, COUNTED_ROUND4);
}

#[test]
fn round5_record_plain_and_host_field_reads_match_java25_or_count() {
    let fixture = Fixture::build(
        "map-compute-functions-round5",
        &[("demo/Round5Probe.java", ROUND5_PROBE)],
    );
    let oracle = parse_oracle(ROUND5_JAVA25);
    run_suite(&fixture, "demo/Round5Probe", &oracle, COUNTED_ROUND5);

    // Ensure jar constructors (`Holder#<init>`, `Outer#<init>`, `Plain#<init>`)
    // are never swallowed as unknown calls when passed a tainted map.
    for &(method, _) in COUNTED_ROUND5 {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Round5Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let unknown = host.unknown_host_calls();
        assert!(
            !unknown
                .iter()
                .any(|(sig, _)| sig.starts_with("demo/Round5Probe$")),
            "{method}: jar constructor or method was wrongly counted as unknown: {unknown:?}"
        );
    }
}

#[test]
fn round5_gson_tainted_jar_objects_count_and_untainted_match() {
    const GSON_TAINT_PROBE: &str = r#"package demo;
import com.google.gson.Gson;
import java.util.*;
public final class GsonTaintProbe {
    record Holder(Object x) {}
    static final class PlainBox {
        final Object x;
        PlainBox(Object x) { this.x = x; }
    }
    static int counted() { return Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0; }
    static Map<String, Integer> tainted() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        m.compute("a", (k, v) -> counted());
        return m;
    }
    static Map<String, Integer> untainted() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        return m;
    }
    public static String plainUntaintedToJson() {
        return new Gson().toJson(new PlainBox(untainted()));
    }
    public static String plainUntaintedToJsonTree() {
        return String.valueOf(new Gson().toJsonTree(new PlainBox(untainted())));
    }
    public static String recordTaintedToJson() {
        return String.valueOf(new Gson().toJson(new Holder(tainted())));
    }
    public static String plainTaintedToJson() {
        return String.valueOf(new Gson().toJson(new PlainBox(tainted())));
    }
    public static String plainTaintedToJsonTree() {
        return String.valueOf(new Gson().toJsonTree(new PlainBox(tainted())));
    }
}
"#;
    let fixture = Fixture::build(
        "map-compute-functions-round5-gson",
        &[
            ("com/google/gson/JsonElement.java", JSON_ELEMENT_STUB),
            ("com/google/gson/Gson.java", GSON_STUB),
            ("demo/GsonTaintProbe.java", GSON_TAINT_PROBE),
        ],
    );

    for (method, expected) in [
        ("plainUntaintedToJson", r#"{"x":{"a":1}}"#),
        ("plainUntaintedToJsonTree", r#"{"x":{"a":1}}"#),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let value = fixture
            .jar
            .invoke_method_with_args(
                "demo/GsonTaintProbe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            )
            .unwrap();
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{method}: {:?}",
            host.unknown_host_calls()
        );
        assert_eq!(value, Value::Ref(Some(expected.into())), "{method}");
    }

    for (method, expected_sig) in [
        (
            "recordTaintedToJson",
            "com/google/gson/Gson#toJson(Ljava/lang/Object;)Ljava/lang/String;",
        ),
        (
            "plainTaintedToJson",
            "com/google/gson/Gson#toJson(Ljava/lang/Object;)Ljava/lang/String;",
        ),
        (
            "plainTaintedToJsonTree",
            "com/google/gson/Gson#toJsonTree(Ljava/lang/Object;)Lcom/google/gson/JsonElement;",
        ),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture
            .jar
            .invoke_method_with_args(
                "demo/GsonTaintProbe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            )
            .unwrap();
        let unknown = host.unknown_host_calls();
        assert!(
            unknown.iter().any(|(sig, _)| sig == expected_sig),
            "{method}: expected {expected_sig} to be counted, got {unknown:?}"
        );
        assert!(
            !unknown
                .iter()
                .any(|(sig, _)| sig.starts_with("demo/GsonTaintProbe$")),
            "{method}: jar constructor was wrongly counted: {unknown:?}"
        );
    }
}

#[test]
fn guava_map_compute_merge_replace_all_and_view_remove_if_match_java25() {
    let fixture = Fixture::build(
        "map-compute-functions-guava",
        &[
            ("com/google/common/collect/BiMap.java", GUAVA_BIMAP),
            ("com/google/common/collect/HashBiMap.java", GUAVA_HASH_BIMAP),
            (
                "com/google/common/collect/ImmutableMap.java",
                GUAVA_IMMUTABLE_MAP,
            ),
            ("com/google/common/collect/Maps.java", GUAVA_MAPS),
            ("demo/GuavaProbe.java", GUAVA_PROBE),
        ],
    );
    let oracle = parse_oracle(GUAVA_JAVA25);
    run_suite(&fixture, "demo/GuavaProbe", &oracle, COUNTED_GUAVA);
}

#[test]
fn std_host_callback_fallbacks_count_and_taint_subsequent_reads() {
    use horizon_native_java::{Host, MethodRef};

    let make_ref = |owner: &str, name: &str, desc: &str| MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
    };
    let put_ref = make_ref(
        "java/util/WeakHashMap",
        "put",
        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
    );
    let get_ref = make_ref(
        "java/util/WeakHashMap",
        "get",
        "(Ljava/lang/Object;)Ljava/lang/Object;",
    );
    let callback = Value::Ref(Some("demo/Fn#0".into()));

    let map_cases: &[(&str, MethodRef, Vec<Value>)] = &[
        (
            "compute",
            make_ref(
                "java/util/WeakHashMap",
                "compute",
                "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            ),
            vec![Value::Ref(Some("a".into())), callback.clone()],
        ),
        (
            "computeIfAbsent",
            make_ref(
                "java/util/WeakHashMap",
                "computeIfAbsent",
                "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;",
            ),
            vec![Value::Ref(Some("b".into())), callback.clone()],
        ),
        (
            "computeIfPresent",
            make_ref(
                "java/util/WeakHashMap",
                "computeIfPresent",
                "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            ),
            vec![Value::Ref(Some("a".into())), callback.clone()],
        ),
        (
            "merge",
            make_ref(
                "java/util/WeakHashMap",
                "merge",
                "(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
            ),
            vec![
                Value::Ref(Some("a".into())),
                Value::Int(5),
                callback.clone(),
            ],
        ),
        (
            "replaceAll",
            make_ref(
                "java/util/WeakHashMap",
                "replaceAll",
                "(Ljava/util/function/BiFunction;)V",
            ),
            vec![callback.clone()],
        ),
    ];

    for (label, op_ref, op_args) in map_cases {
        let mut host = StdHost::new();
        let map = Value::Ref(Some("java/util/WeakHashMap".into()));
        host.invoke_instance(
            &make_ref("java/util/WeakHashMap", "<init>", "()V"),
            &map,
            &[],
        )
        .unwrap();
        host.invoke_instance(
            &put_ref,
            &map,
            &[Value::Ref(Some("a".into())), Value::Int(1)],
        )
        .unwrap();
        assert_eq!(host.unknown_host_call_count(), 0);
        host.invoke_instance(op_ref, &map, op_args).unwrap();
        assert_eq!(
            host.unknown_host_call_count(),
            1,
            "StdHost fallback for {label} should count"
        );
        let read = host
            .invoke_instance(&get_ref, &map, &[Value::Ref(Some("a".into()))])
            .unwrap();
        assert_eq!(
            host.unknown_host_call_count(),
            2,
            "StdHost fallback for {label} must taint subsequent get() (got {read:?})"
        );
    }

    // Collection.removeIf fallback
    let mut host = StdHost::new();
    let list = Value::Ref(Some("java/util/ArrayList".into()));
    host.invoke_instance(
        &make_ref("java/util/ArrayList", "<init>", "()V"),
        &list,
        &[],
    )
    .unwrap();
    host.invoke_instance(
        &make_ref("java/util/ArrayList", "add", "(Ljava/lang/Object;)Z"),
        &list,
        &[Value::Ref(Some("a".into()))],
    )
    .unwrap();
    host.invoke_instance(
        &make_ref(
            "java/util/ArrayList",
            "removeIf",
            "(Ljava/util/function/Predicate;)Z",
        ),
        &list,
        std::slice::from_ref(&callback),
    )
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 1);
    host.invoke_instance(&make_ref("java/util/ArrayList", "size", "()I"), &list, &[])
        .unwrap();
    assert_eq!(
        host.unknown_host_call_count(),
        2,
        "StdHost removeIf fallback must taint subsequent size()"
    );

    // Collections.newSetFromMap(...).removeIf fallback taints both set and backing map
    let mut host = StdHost::new();
    let map = Value::Ref(Some("java/util/HashMap".into()));
    host.invoke_instance(&make_ref("java/util/HashMap", "<init>", "()V"), &map, &[])
        .unwrap();
    let set = host
        .invoke(
            &make_ref(
                "java/util/Collections",
                "newSetFromMap",
                "(Ljava/util/Map;)Ljava/util/Set;",
            ),
            std::slice::from_ref(&map),
        )
        .unwrap();
    host.invoke_instance(
        &make_ref("java/util/Set", "add", "(Ljava/lang/Object;)Z"),
        &set,
        &[Value::Ref(Some("a".into()))],
    )
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 0);
    host.invoke_instance(
        &make_ref(
            "java/util/Set",
            "removeIf",
            "(Ljava/util/function/Predicate;)Z",
        ),
        &set,
        std::slice::from_ref(&callback),
    )
    .unwrap();
    assert_eq!(host.unknown_host_call_count(), 1);
    host.invoke_instance(
        &make_ref(
            "java/util/HashMap",
            "get",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
        ),
        &map,
        &[Value::Ref(Some("a".into()))],
    )
    .unwrap();
    assert_eq!(
        host.unknown_host_call_count(),
        2,
        "StdHost SetFromMap.removeIf fallback must taint backing map"
    );
}

/// #687 review 3: a jar object or enum whose field holds a tainted map, used
/// through an inherited `java.lang.Object`/`java.lang.Enum` member that reads
/// only identity, name or ordinal (`immutable_collections.rs::identity_only_member`).
/// These answer exactly: the only counted calls are the taint setup itself
/// (`Runtime#freeMemory` inside the remapping function, and `Map#compute`).
/// The guard rows override a member to read the map, so a read must count.
#[test]
fn round6_identity_only_members_stay_exact_and_overrides_still_count() {
    const GUARDS: &[&str] = &[
        "overriddenHashCodeReadsMap",
        "enumOverriddenToStringReadsMap",
    ];
    fn setup_only(sig: &str) -> bool {
        sig.starts_with("java/lang/Runtime#freeMemory")
            || sig.starts_with("java/util/Map#compute(")
            || sig.starts_with("java/util/HashMap#compute(")
    }
    let fixture = Fixture::build(
        "map-compute-functions-round6",
        &[("demo/Round6Probe.java", ROUND6_PROBE)],
    );
    let mut failures = Vec::new();
    for (method, expected) in parse_oracle(ROUND6_JAVA25) {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let outcome = fixture.jar.invoke_method_with_args(
            "demo/Round6Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let unknown = host.unknown_host_calls();
        let beyond_setup: Vec<_> = unknown.iter().filter(|(sig, _)| !setup_only(sig)).collect();
        if GUARDS.contains(&method) {
            if beyond_setup.is_empty() {
                failures.push(format!(
                    "{method}: GUARD NOT COUNTED (the override reads the tainted map): {outcome:?}, unknown={unknown:?}"
                ));
            }
        } else {
            match (&outcome, beyond_setup.is_empty()) {
                (Ok(Value::Ref(Some(text))), true) if text == expected => {}
                _ => failures.push(format!(
                    "{method}: expected exact {expected:?} with only setup counted; got {outcome:?}, beyond setup={beyond_setup:?}"
                )),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn counted_jdk_maps_remain_tainted_in_a_second_invocation() {
    let fixture = Fixture::build(
        "map-counted-later-invocation",
        &[("demo/Probe.java", PROBE)],
    );
    let later = parse_oracle(include_str!(
        "fixtures/map_compute_functions/later_read_java25.txt"
    ));
    assert_eq!(later.len(), COUNTED_JDK.len());
    for (method, _java_size) in later {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let result = fixture.jar.invoke_method(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        assert!(host.unknown_host_call_count() > 0, "{method}: {result:?}");
        let before = host.unknown_host_calls();
        let result = fixture.jar.invoke_method(
            "demo/Probe",
            "readSavedMap",
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        let signature = "java/util/Map#size()I";
        let previous = before
            .iter()
            .find(|(call, _)| call == signature)
            .map_or(0, |(_, n)| *n);
        let after = host.unknown_host_calls();
        assert_eq!(
            after.iter().map(|(_, n)| *n).sum::<usize>()
                - before.iter().map(|(_, n)| *n).sum::<usize>(),
            1,
            "{method}: {result:?}"
        );
        assert_eq!(
            after
                .iter()
                .find(|(call, _)| call == signature)
                .map_or(0, |(_, n)| *n)
                - previous,
            1,
            "{method}"
        );
    }
}
