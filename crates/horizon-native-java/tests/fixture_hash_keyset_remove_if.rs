//! Java 25 oracle fixture for `removeIf` on a `HashMap`'s or `LinkedHashMap`'s `keySet()`.
//!
//! `fixtures/hash_keyset_remove_if/demo/Probe.java` is one source run two ways: on Java 25
//! (`java25.txt`, command in the README) and here. Only `demo/` ships, so every collection call
//! reaches the host's model. `rows()` must equal the capture byte for byte, and the run must
//! leave no call counted: every row has an exact answer.
//!
//! What is not shown exact stays counted (`counted_key_sets_stay_counted`).
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/hash_keyset_remove_if/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/hash_keyset_remove_if/java25.txt");

/// The probe nests jar frames (`rows` -> `run` -> a lambda -> `removeIf` -> the predicate). A debug
/// build's interpreter frame is large, and the runtime's frame bound (`frame_bound.rs`) throws
/// `StackOverflowError` once the native stack left runs low: the 2 MiB default test thread sits at
/// that bound, so the test runs on a roomy thread, as `fixture_callbacks_rc261` does.
#[test]
fn key_set_remove_if_matches_java25() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(every_row)
        .unwrap()
        .join()
        .unwrap();
}

fn every_row() {
    let fixture = Fixture::build("hash-keyset-remove-if", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    let rows = fixture.text_on(&mut host, "rows");
    // Both at once, so a failure shows which calls were counted beside the wrong rows.
    let unknown = format!("{:?}", host.unknown_host_calls());
    // Row by row first: the first row that differs is the one to read.
    for (got, want) in rows.split('\n').zip(ORACLE.split('\n')) {
        assert_eq!(got, want);
    }
    assert_eq!((rows.as_str(), unknown.as_str()), (ORACLE, "[]"));
}

/// Cases the oracle does not show: a hash map whose key order is unknown (identity hashes). The
/// run counts the `keySet()` itself, and the `removeIf` that uses it, and never returns Java's
/// answer. (A `TreeMap`'s and an access-ordered `LinkedHashMap`'s key sets are answered exactly:
/// `tree_map_key_set_remove_if_is_exact`, `access_order_key_set_remove_if_is_exact`.)
const COUNTED: &str = r#"package demo;
import java.util.*;
public class Probe {
  public static String identityKeys() {
    Map<Object, Integer> m = new HashMap<>();
    m.put(new Object(), 1); m.put(new Object(), 2);
    m.keySet().removeIf(k -> true);
    return "ran";
  }
}
"#;

#[test]
fn counted_key_sets_stay_counted() {
    let fixture = Fixture::build(
        "hash-keyset-remove-if-counted",
        &[("demo/Probe.java", COUNTED)],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    let error = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "identityKeys",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .expect_err("the removeIf used a counted key set")
        .to_string();
    assert!(
        error.contains("unknown value from counted host call java/util/Map#keySet()"),
        "{error}"
    );
    let counted = host.unknown_host_calls();
    assert!(
        counted
            .iter()
            .any(|(call, n)| call == "java/util/Map#keySet()Ljava/util/Set;" && *n == 1),
        "{counted:?}"
    );
}

/// A `TreeMap`'s key set is answered exactly (upstream's `map_view_remove_if`): the predicate runs
/// in key order, each removal is the map's, and a predicate that changes the map makes the next
/// step throw. Each row is what Java 25 prints.
const TREE: &str = r#"package demo;
import java.util.*;
public class Probe {
  public static String treeMap() {
    Map<String, Integer> m = new TreeMap<>();
    m.put("a", 1); m.put("b", 2);
    return String.valueOf(m.keySet().removeIf(k -> k.equals("a")));
  }
  public static String treeMapState() {
    Map<String, Integer> m = new TreeMap<>();
    for (int i = 5; i >= 0; i--) m.put("k" + i, i);
    StringBuilder seen = new StringBuilder();
    boolean r = m.keySet().removeIf(k -> { seen.append(k).append(' '); return m.get(k) % 2 == 1; });
    return r + "|" + m + "|" + seen;
  }
  public static String treeMapChanged() {
    Map<String, Integer> m = new TreeMap<>();
    for (int i = 0; i < 4; i++) m.put("k" + i, i);
    StringBuilder seen = new StringBuilder();
    try {
      m.keySet().removeIf(k -> { seen.append(k).append(' '); m.put("zz", 1); return false; });
      return "no throw";
    } catch (ConcurrentModificationException e) {
      return "CME|" + m + "|" + seen;
    }
  }
}
"#;

#[test]
fn tree_map_key_set_remove_if_is_exact() {
    let fixture = Fixture::build("hash-keyset-remove-if-tree", &[("demo/Probe.java", TREE)]);
    let cases = [
        ("treeMap", "true"),
        ("treeMapState", "true|{k0=0, k2=2, k4=4}|k0 k1 k2 k3 k4 k5 "),
        ("treeMapChanged", "CME|{k0=0, k1=1, k2=2, k3=3, zz=1}|k0 "),
    ];
    for (method, want) in cases {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(fixture.text_on(&mut host, method), want, "{method}");
        assert!(host.unknown_host_calls().is_empty(), "{method}");
    }
}

/// An access-ordered `LinkedHashMap`'s key set is answered exactly too: the walk is in access
/// order, a `get` inside the predicate moves its node and makes the next step throw. Each row is
/// what Java 25 prints.
const ACCESS: &str = r#"package demo;
import java.util.*;
public class Probe {
  static Map<String, Integer> lhm() {
    Map<String, Integer> m = new LinkedHashMap<>(16, 0.75f, true);
    for (int i = 0; i < 5; i++) m.put("k" + i, i);
    return m;
  }
  public static String accessOrder() {
    Map<String, Integer> m = new LinkedHashMap<>(16, 0.75f, true);
    m.put("a", 1); m.put("b", 2);
    return String.valueOf(m.keySet().removeIf(k -> k.equals("a")));
  }
  public static String plain() {
    Map<String, Integer> m = lhm();
    m.get("k1");
    StringBuilder seen = new StringBuilder();
    boolean r = m.keySet().removeIf(k -> { seen.append(k).append(' '); return k.equals("k2"); });
    return r + "|" + m + "|" + seen;
  }
  public static String getInPredicate() {
    Map<String, Integer> m = lhm();
    StringBuilder seen = new StringBuilder();
    try {
      boolean r = m.keySet().removeIf(k -> { seen.append(k).append(' '); m.get(k); return false; });
      return r + "|" + m + "|" + seen;
    } catch (ConcurrentModificationException e) { return "CME|" + m + "|" + seen; }
  }
  public static String containsInPredicate() {
    Map<String, Integer> m = lhm();
    StringBuilder seen = new StringBuilder();
    boolean r = m.keySet().removeIf(k -> { seen.append(k).append(m.containsKey(k)).append(' '); return k.equals("k3"); });
    return r + "|" + m + "|" + seen;
  }
  public static String getLastInPredicate() {
    Map<String, Integer> m = lhm();
    StringBuilder seen = new StringBuilder();
    try {
      boolean r = m.keySet().removeIf(k -> { seen.append(k).append(' '); if (k.equals("k4")) m.get("k0"); return false; });
      return r + "|" + m + "|" + seen;
    } catch (ConcurrentModificationException e) { return "CME|" + m + "|" + seen; }
  }
}
"#;

#[test]
fn access_order_key_set_remove_if_is_exact() {
    let fixture = Fixture::build(
        "hash-keyset-remove-if-access",
        &[("demo/Probe.java", ACCESS)],
    );
    let cases = [
        ("accessOrder", "true"),
        ("plain", "true|{k0=0, k3=3, k4=4, k1=1}|k0 k2 k3 k4 k1 "),
        ("getInPredicate", "CME|{k1=1, k2=2, k3=3, k4=4, k0=0}|k0 "),
        (
            "containsInPredicate",
            "true|{k0=0, k1=1, k2=2, k4=4}|k0true k1true k2true k3true k4true ",
        ),
        (
            "getLastInPredicate",
            "false|{k1=1, k2=2, k3=3, k4=4, k0=0}|k0 k1 k2 k3 k4 ",
        ),
    ];
    for (method, want) in cases {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(fixture.text_on(&mut host, method), want, "{method}");
        assert!(host.unknown_host_calls().is_empty(), "{method}");
    }
}

/// A `Predicate.test` the run cannot answer (its body calls `Thread.holdsLock`, which the host
/// counts and answers `false`) is not "false": Java may have removed that key and the later ones.
/// The whole `removeIf` is counted and the walk stops at the test: no later key is tested, and
/// what was removed before it stays removed (each of those tests was exact). The map is unknown to
/// the run after a counted `removeIf`, and so is its result (a run that uses either stops with
/// `UnknownValueUsed`), so the probes record what is still known: `trace` has each tested key
/// and the map's size at that test, so it shows the walk's last test and that the earlier
/// removal had been done. Java would run on and test every key.
const COUNTED_TESTS: &str = r#"package demo;
import java.util.*;
public class Probe {
  /// `holdsLock` is counted at the first key; the predicate is `true` for every key in Java.
  public static String firstTest() {
    Map<String, Integer> m = new HashMap<>();
    m.put("k0", 0); m.put("k1", 1); m.put("k2", 2);
    StringBuilder trace = new StringBuilder();
    m.keySet().removeIf(k -> { trace.append(k).append(':').append(m.size()).append(' '); return Thread.holdsLock(k) || true; });
    return trace.toString();
  }
  /// `k0` is selected exactly (removed), then `k1`'s test is counted: `k2` is never tested.
  public static String afterRemoval() {
    Map<String, Integer> m = new HashMap<>();
    m.put("k0", 0); m.put("k1", 1); m.put("k2", 2);
    StringBuilder trace = new StringBuilder();
    m.keySet().removeIf(k -> {
      trace.append(k).append(':').append(m.size()).append(' ');
      return k.equals("k0") || Thread.holdsLock(k) || true;
    });
    return trace.toString();
  }
  public static String linkedMap() {
    Map<String, Integer> m = new LinkedHashMap<>();
    m.put("k0", 0); m.put("k1", 1); m.put("k2", 2);
    StringBuilder trace = new StringBuilder();
    m.keySet().removeIf(k -> {
      trace.append(k).append(':').append(m.size()).append(' ');
      return k.equals("k0") || Thread.holdsLock(k) || true;
    });
    return trace.toString();
  }
  public static String hashSet() {
    Set<String> s = new HashSet<>();
    s.add("k0"); s.add("k1"); s.add("k2");
    StringBuilder trace = new StringBuilder();
    s.removeIf(k -> {
      trace.append(k).append(':').append(s.size()).append(' ');
      return k.equals("k0") || Thread.holdsLock(k) || true;
    });
    return trace.toString();
  }
  /// A predicate that never reaches a counted call is still exact.
  public static String answered() {
    Map<String, Integer> m = new HashMap<>();
    m.put("k0", 0); m.put("k1", 1); m.put("k2", 2);
    int[] calls = {0};
    boolean r = m.keySet().removeIf(k -> { calls[0]++; return k.equals("k1") || (calls[0] > 100 && Thread.holdsLock(k)); });
    return r + "|" + m + "|" + calls[0];
  }
  /// The map is unknown to the run after the counted `removeIf`: using it stops the run.
  public static String usesMap() {
    Map<String, Integer> m = new HashMap<>();
    m.put("k0", 0); m.put("k1", 1);
    m.keySet().removeIf(k -> Thread.holdsLock(k) || true);
    return String.valueOf(m);
  }
}
"#;

#[test]
fn counted_predicate_tests_count_the_remove_if() {
    let fixture = Fixture::build(
        "hash-keyset-remove-if-counted-tests",
        &[("demo/Probe.java", COUNTED_TESTS)],
    );
    let owner = "java/util/Set#removeIf(Ljava/util/function/Predicate;)Z";
    let cases = [
        ("firstTest", "k0:3 ", Some(owner)),
        ("afterRemoval", "k0:3 k1:2 ", Some(owner)),
        ("linkedMap", "k0:3 k1:2 ", Some(owner)),
        ("hashSet", "k0:3 k1:2 ", Some(owner)),
        ("answered", "true|{k0=0, k2=2}|3", None),
    ];
    for (method, rows, counted_removal) in cases {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(fixture.text_on(&mut host, method), rows, "{method}");
        let counted = host.unknown_host_calls();
        let holds = counted
            .iter()
            .any(|(call, n)| call.starts_with("java/lang/Thread#holdsLock") && *n == 1);
        match counted_removal {
            Some(removal) => assert!(
                holds && counted.iter().any(|(call, n)| call == removal && *n == 1),
                "{method}: {counted:?}"
            ),
            None => assert!(counted.is_empty(), "{method}: {counted:?}"),
        }
    }
}

#[test]
fn counted_remove_if_leaves_the_map_unknown() {
    let fixture = Fixture::build(
        "hash-keyset-remove-if-counted-result",
        &[("demo/Probe.java", COUNTED_TESTS)],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "usesMap",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .expect("the run ends with the unknown value");
    // Not the text `{k0=0, k1=1}` (or Java's `{}`): the host's marker for the counted call.
    let answer = format!("{answer:?}");
    assert!(
        answer.contains("UnknownValue") && answer.contains("valueOf"),
        "{answer}"
    );
}
