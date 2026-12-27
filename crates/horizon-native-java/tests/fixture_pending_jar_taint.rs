//! A resolved jar method must retain the call site's counted-mutation policy.
//! The Guava API below is compile-only, like the real-Guava fixture's classpath:
//! it is excluded from the probe jar so calls reach the multimap model. The
//! provider in Guava's package is real javac bytecode linked as a separate jar.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{LinkedClassTable, StdHost};
use javac_fixture::Fixture;
use std::sync::Arc;

const GETTER: &str = r#"package demo;
public interface Getter {
    java.util.Collection<?> get(Object entry);
}
"#;

const PROVIDER: &str = r#"package com.google.common.collect;
public class Provider implements demo.Getter {
    public static Object escaped;
    private static native void opaque();
    public java.util.Collection<?> get(Object entry) {
        escaped = entry;
        opaque();
        return null;
    }
}
"#;

const MULTIMAP: &str = r#"package com.google.common.collect;
public final class ArrayListMultimap<K,V> {
    public static <K,V> ArrayListMultimap<K,V> create() { throw new AssertionError(); }
    public boolean put(K key, V value) { throw new AssertionError(); }
    public java.util.Map<K,java.util.Collection<V>> asMap() { throw new AssertionError(); }
    public int size() { throw new AssertionError(); }
}
"#;

const PROBE: &str = r#"package demo;
import com.google.common.collect.ArrayListMultimap;
public class Probe {
    public static String guavaProvider() {
        ArrayListMultimap<String,String> m = ArrayListMultimap.create();
        m.put("key", "value");
        Object entry = m.asMap().entrySet().iterator().next();
        Getter getter = new com.google.common.collect.Provider();
        getter.get(entry);
        m.size();
        return "done";
    }
    public static String demoProvider() {
        ArrayListMultimap<String,String> m = ArrayListMultimap.create();
        m.put("key", "value");
        Object entry = m.asMap().entrySet().iterator().next();
        Getter getter = new Provider();
        getter.get(entry);
        m.size();
        return "done";
    }
}
"#;

#[test]
fn resolved_jar_owner_does_not_change_call_site_taint() {
    let demo_provider = PROVIDER.replace("package com.google.common.collect;", "package demo;");
    let fixture = Fixture::build(
        "pending-jar-taint",
        &[
            ("demo/Probe.java", PROBE),
            ("demo/Getter.java", GETTER),
            ("demo/Provider.java", &demo_provider),
            ("com/google/common/collect/Provider.java", PROVIDER),
            ("com/google/common/collect/ArrayListMultimap.java", MULTIMAP),
        ],
    );
    let provider = Fixture::build_every_package(
        "pending-jar-taint-provider",
        &[
            ("demo/Getter.java", GETTER),
            ("com/google/common/collect/Provider.java", PROVIDER),
        ],
    );
    let mut linked = LinkedClassTable::default();
    linked.link_jar("provider", &provider.jar).unwrap();
    let linked = Arc::new(linked);
    for (method, owner) in [
        ("demoProvider", "demo/Provider"),
        ("guavaProvider", "com/google/common/collect/Provider"),
    ] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new().with_linked_class_table(Arc::clone(&linked)));
        let before = host.unknown_host_call_count();
        assert_eq!(fixture.text_on(&mut host, method), "done");
        let calls = host.unknown_host_calls();
        // opaque can mutate the entry stored in Provider.escaped; both it and
        // the later size observation must be counted, regardless of package.
        assert!(
            host.unknown_host_call_count() > before,
            "{method}: {calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|(call, count)| call == &format!("{owner}#opaque()V") && *count == 1),
            "opaque was not counted: {method}: {calls:?}"
        );
        assert!(
            calls.iter().any(|(call, count)| call
                == "com/google/common/collect/ArrayListMultimap#size()I"
                && *count == 1),
            "later multimap size was not counted: {method}: {calls:?}"
        );
        assert_eq!(
            host.unknown_host_call_count() - before,
            2,
            "{method}: {calls:?}"
        );
    }
}
