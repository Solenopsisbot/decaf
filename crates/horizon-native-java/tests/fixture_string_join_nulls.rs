//! `String.join` with null arguments, against OpenJDK 25.0.5 (#686 review 3).
//!
//! JDK 25 checks the delimiter before it reads any element:
//! `join(CharSequence, Iterable)` starts with `Objects.requireNonNull`
//! (a message-less NPE), and `join(CharSequence, CharSequence...)` calls
//! `delimiter.toString()`, then reads `elements.length` (helpful NPEs).
//! Decaf used to join with the text "null" as the separator, silently. Null
//! ELEMENTS are joined as "null" in both forms. A stale `subList` passed with
//! a null delimiter gets the NPE, never a CME: nothing reads it.
//!
//! Every case must match Java 25 with zero unknown host calls.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

#[test]
fn string_join_nulls_match_java25() {
    let fixture = javac_fixture::Fixture::build(
        "string-join-nulls",
        &[(
            "demo/Probe.java",
            include_str!("fixtures/string_join_nulls/demo/Probe.java"),
        )],
    );
    let mut failures = Vec::new();
    for (method, expected) in include_str!("fixtures/string_join_nulls/java25.txt")
        .lines()
        .filter_map(|line| line.split_once('='))
    {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let got = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let unknown = host.unknown_host_calls();
        match got {
            Ok(Value::Ref(Some(text))) if text == expected && unknown.is_empty() => {}
            other => failures.push(format!(
                "{method}\n  jdk 25: {expected}\n  native: {other:?}\n  unknown: {unknown:?}"
            )),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
