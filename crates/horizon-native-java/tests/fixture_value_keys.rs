//! Lookups by value on `ConcurrentHashMap`, `Hashtable`, `WeakHashMap`,
//! `CopyOnWriteArraySet` and `Collections.newSetFromMap` (`value_keys.rs`):
//! records, `new UUID(..)`, lists, entries and jar classes are found as the
//! JDK finds them, with `hashCode`/`equals` run in its order and direction.
//!
//! `fixtures/value_keys/expected.txt` is OpenJDK 25's output for
//! `Probe.java` (`javac --release 21`, one `name<TAB>result` line per method).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/value_keys/Probe.java");
const EXPECTED: &str = include_str!("fixtures/value_keys/expected.txt");

/// Methods whose answer is not known and must be counted: two same-hash keys
/// with jar `equals`, `BigInteger` keys, and a jar map overriding the `get`
/// that `containsKey` calls.
const COUNTED: [&str; 3] = ["sharedHash", "bigKeys", "subclassedGet"];

fn run(fixture: &Fixture, method: &str) -> (Result<Value, NativeError>, Vec<String>) {
    let mut host = fixture.jar.seed_host(StdHost::new());
    let answer = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        method,
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    let counted = host
        .unknown_host_calls()
        .iter()
        .map(|call| call.0.clone())
        .collect();
    (answer, counted)
}

#[test]
fn keys_are_found_by_value_as_jdk_25_finds_them() {
    let fixture = Fixture::build("value-keys", &[("demo/Probe.java", PROBE)]);
    let mut wrong = Vec::new();
    for line in EXPECTED.lines() {
        let (method, expected) = line.split_once('\t').expect("name and result");
        let (answer, counted) = run(&fixture, method);
        if COUNTED.contains(&method) {
            if counted.is_empty() {
                wrong.push(format!("{method}: not counted, {answer:?}"));
            }
            continue;
        }
        if !counted.is_empty() {
            wrong.push(format!("{method}: counted {counted:?}"));
        }
        match answer {
            Ok(Value::Ref(Some(text))) if *text == *expected => {}
            other => wrong.push(format!("{method}:\n  jdk  {expected}\n  here {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Inserting, computing and removing by value, with string keys in between,
/// each in constant time.
const CHURN: &str = r#"package demo;

import java.util.*;
import java.util.concurrent.*;

public final class Churn {
    record R(int a, String b) {}

    static R r(int i) {
        return new R(i, "x" + i);
    }

    static String churn(int n) {
        Map<Object, Integer> m = new ConcurrentHashMap<>();
        for (int i = 0; i < n; i++) m.computeIfAbsent(r(i), k -> 1);
        for (int i = 0; i < n; i++) m.merge(r(i), 1, Integer::sum);
        for (int i = 0; i < n; i++) {
            m.put("s" + i, i);
            m.get(r(i));
        }
        for (int i = 0; i < n; i += 2) {
            m.remove(r(i));
            m.get(r(i + 1));
        }
        return m.size() + " " + m.get(r(1)) + m.get(r(2)) + m.get("s3");
    }

    public static String small() {
        return churn(500);
    }

    public static String large() {
        return churn(4000);
    }
}
"#;

#[test]
fn changing_a_map_of_record_keys_stays_linear() {
    let fixture = Fixture::build("value-keys-churn", &[("demo/Churn.java", CHURN)]);
    let time = |method: &str, expected: &str| {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let started = std::time::Instant::now();
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Churn",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let took = started.elapsed();
        assert!(
            matches!(&answer, Ok(Value::Ref(Some(text))) if **text == *expected),
            "{method}: {answer:?}"
        );
        assert!(host.unknown_host_calls().is_empty(), "{method}");
        took
    };
    let small = time("small", "750 2null3");
    let large = time("large", "6000 2null3");
    // Eight times the keys: a linear map takes about eight times as long, one
    // that walks itself at every change sixty-four.
    assert!(
        large < small * 28,
        "500 keys {small:?}, 4000 keys {large:?}"
    );
}
