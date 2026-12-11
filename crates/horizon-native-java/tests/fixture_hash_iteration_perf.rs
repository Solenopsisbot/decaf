//! Large map iteration stays linear while preserving Java 25's order and
//! iterator semantics.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{Host, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = r##"package demo;

import java.util.*;

public final class Probe {
    static final int N = 512;

    static int key(int i) { return i * 7919 + 17; }

    static Map<Integer, Integer> hash() {
        Map<Integer, Integer> m = new HashMap<>();
        for (int i = 0; i < N; i++) m.put(key(i), i);
        return m;
    }

    public static String hashOrder() {
        Map<Integer, Integer> m = hash();
        StringBuilder out = new StringBuilder();
        for (String view : new String[] {"keys", "values", "entries"}) {
            long digest = 0;
            if (view.equals("keys")) for (Integer value : m.keySet()) digest = digest * 31 + value;
            if (view.equals("values")) for (Integer value : m.values()) digest = digest * 31 + value;
            if (view.equals("entries")) for (Map.Entry<Integer, Integer> entry : m.entrySet()) digest = digest * 31 + entry.getKey();
            if (out.length() != 0) out.append('|');
            out.append(view).append(':').append(m.size()).append(':').append(digest);
        }
        return out.toString();
    }

    public static String linkedOrder() {
        Map<Integer, Integer> m = new LinkedHashMap<>();
        for (int i = 0; i < N; i++) m.put(key(i), i);
        long digest = 0;
        for (Map.Entry<Integer, Integer> entry : m.entrySet()) digest = digest * 31 + entry.getKey();
        return m.size() + ":" + digest;
    }

    public static String treeOrder() {
        Map<Integer, Integer> m = new TreeMap<>();
        for (int i = 0; i < N; i++) m.put(key(i), i);
        long digest = 0;
        for (Map.Entry<Integer, Integer> entry : m.entrySet()) digest = digest * 31 + entry.getKey();
        return m.size() + ":" + digest;
    }

    public static String cmeAfterPut() {
        Map<Integer, Integer> m = hash();
        Iterator<Map.Entry<Integer, Integer>> iterator = m.entrySet().iterator();
        int first = iterator.next().getKey();
        m.put(100000001, 100000001);
        try { iterator.next(); return first + ":no"; }
        catch (ConcurrentModificationException e) { return first + ":CME"; }
    }

    public static String iteratorRemove() {
        Map<Integer, Integer> m = hash();
        Iterator<Map.Entry<Integer, Integer>> iterator = m.entrySet().iterator();
        int first = iterator.next().getKey();
        iterator.remove();
        int second = iterator.next().getKey();
        return first + ":" + second + ":" + m.size();
    }

    public static String entrySetValue() {
        Map<Integer, Integer> m = hash();
        Map.Entry<Integer, Integer> entry = m.entrySet().iterator().next();
        int key = entry.getKey();
        int old = entry.setValue(-7);
        return key + ":" + old + ":" + m.get(key) + ":" + m.size();
    }

    public static String timedExisting(Map<Integer, Integer> m) {
        Iterator<Map.Entry<Integer, Integer>> iterator = m.entrySet().iterator();
        long started = System.nanoTime();
        int count = 0;
        int checksum = 0;
        while (iterator.hasNext()) { Map.Entry<Integer, Integer> entry = iterator.next(); count++; checksum = checksum * 31 + entry.getValue(); }
        return count + ":" + checksum + ":" + (System.nanoTime() - started);
    }
}
"##;

fn fixture(test: &str) -> Fixture {
    Fixture::build(test, &[("demo/Probe.java", PROBE)])
}

fn exact(fixture: &Fixture, method: &str) -> String {
    fixture.text(method)
}

fn timed_existing(fixture: &Fixture, n: i32, map_kind: i32) -> (i32, u64) {
    let mut host = fixture.jar.seed_host(StdHost::new());
    let class = ["HashMap", "LinkedHashMap", "TreeMap"][map_kind as usize];
    let marker = format!("java/util/{class}#scaling{n}");
    let map = Value::Ref(Some(marker));
    host.register_mutable_collection(&map, "map");
    let mut values = Vec::with_capacity(n as usize * 2);
    for index in 0..n {
        values.push(Value::Boxed(horizon_native_java::Boxed::Integer(index)));
        values.push(Value::Boxed(horizon_native_java::Boxed::Integer(index)));
    }
    host.replace_mutable_collection(&map, values);
    let value = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "timedExisting",
            "(Ljava/util/Map;)Ljava/lang/String;",
            None,
            &[map],
            &mut host,
        )
        .unwrap_or_else(|error| panic!("timedExisting({n}, {map_kind}) failed: {error}"));
    let Value::Ref(Some(text)) = value else {
        panic!("timedEntrySet did not return a string: {value:?}");
    };
    let mut parts = text.split(':');
    let count = parts.next().unwrap().parse().unwrap();
    let _checksum = parts.next().unwrap();
    let nanos = parts.next().unwrap().parse().unwrap();
    (count, nanos)
}

#[test]
fn big_map_order_and_mutation_semantics_match_java25() {
    let fixture = fixture("hash-iteration-order-and-semantics");
    assert_eq!(
        exact(&fixture, "hashOrder"),
        include_str!("fixtures/hash_iteration_perf/hash_order_java25.txt").trim_end()
    );
    assert_eq!(
        exact(&fixture, "linkedOrder"),
        include_str!("fixtures/hash_iteration_perf/linked_order_java25.txt").trim_end()
    );
    assert_eq!(
        exact(&fixture, "treeOrder"),
        include_str!("fixtures/hash_iteration_perf/tree_order_java25.txt").trim_end()
    );
    assert_eq!(
        exact(&fixture, "cmeAfterPut"),
        include_str!("fixtures/hash_iteration_perf/cme_java25.txt").trim_end()
    );
    assert_eq!(
        exact(&fixture, "iteratorRemove"),
        include_str!("fixtures/hash_iteration_perf/remove_java25.txt").trim_end()
    );
    assert_eq!(
        exact(&fixture, "entrySetValue"),
        include_str!("fixtures/hash_iteration_perf/set_value_java25.txt").trim_end()
    );
}

#[test]
fn map_entry_iteration_scales_linearly() {
    let fixture = fixture("hash-iteration-linear");
    let mut timings = Vec::new();
    for map_kind in 0..2 {
        let mut previous: Option<u64> = None;
        for n in [10_000, 20_000, 40_000] {
            let (count, nanos) = timed_existing(&fixture, n, map_kind);
            assert_eq!(count, n);
            if let Some(previous) = previous {
                assert!(
                    nanos < previous.saturating_mul(26) / 10,
                    "map kind {map_kind}, {n} entries scaled too far: {previous} -> {nanos} ns"
                );
            }
            timings.push((map_kind, n, nanos));
            previous = Some(nanos);
        }
    }
    eprintln!("entrySet scaling: {timings:?}");
}
