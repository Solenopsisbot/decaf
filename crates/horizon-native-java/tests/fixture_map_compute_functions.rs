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
const GUAVA_PROBE: &str = include_str!("fixtures/map_compute_functions/GuavaProbe.java");
const GUAVA_JAVA25: &str = include_str!("fixtures/map_compute_functions/guava_java25.txt");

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
            || sig.contains("#entrySet()Ljava/util/Set;")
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
            } else if !has_tainted_read(&unknown) {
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
