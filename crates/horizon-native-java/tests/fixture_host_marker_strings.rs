//! Java 25 oracle fixture: a jar `String` prints as itself whatever it contains (#330).
//!
//! `fixtures/host_marker_strings/demo/Probe.java` is one source run two ways: on Java 25
//! (`java25.txt`, command in the README) and here. Its Strings are spelled like the runtime's
//! own callback and collection keys (`abc/hcb:x`, `list/hobj:x`), and each goes through every
//! print path: `String.valueOf`, concatenation, `StringBuilder.append`, and the `toString` of a
//! list, a map and an `Optional` holding it. `strings()` must equal the capture byte for byte.
//!
//! Three `toUpperCase` calls on a text spelling a runtime key stay counted (`CASE_COUNTED_ROWS`).
//!
//! Four calls stay counted, with the right text: `Optional.toString` of the four Strings
//! shaped `word/rest`. A text of that shape may still be one of the runtime's remaining text
//! markers (`value_class::is_plain_string`), so the optional can't be sure it holds a `String`.
//! That goes away when those markers become handles (#156 P17), not here.
//!
//! `collections()` prints collections that hold a lambda. Java prints the lambda's identity,
//! which differs every run, so those four `toString` calls stay counted, and the text that
//! stands in must not show a runtime key.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{HostKind, NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/host_marker_strings/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/host_marker_strings/java25.txt");

/// The rows whose `x.toUpperCase()` is counted: a text that spells one of the runtime's own
/// keys (`foo/hopt:hcb:@indy:x`, `list/hobj:x`, `abc/hcb:literal`) may be a marker, not text, so
/// the case mapping is never answered (the row prints `null` where the oracle has the text).
const CASE_COUNTED_ROWS: [&str; 3] = ["methods2", "methods3", "methods5"];

/// Optional text that still resembles an internal marker is explicitly counted.
const OPTIONAL_COUNTED_ROWS: [&str; 4] = ["optional0", "optional1", "optional2", "optional5"];

#[test]
fn marker_spelled_strings_print_as_java25() {
    let fixture = Fixture::build("host-marker-strings", &[("demo/Probe.java", PROBE)]);
    for line in ORACLE.lines() {
        let (label, java) = line.split_once('=').unwrap();
        let (kind, index) = label.split_at(label.len() - 1);
        let mut host = fixture.jar.seed_host(StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "stringRow",
            "(ILjava/lang/String;)Ljava/lang/String;",
            None,
            &[
                Value::Int(index.parse().unwrap()),
                Value::Ref(Some(kind.into())),
            ],
            &mut host,
        );
        if CASE_COUNTED_ROWS.contains(&label) {
            assert!(
                matches!(result, Err(NativeError::UnknownValueUsed { .. })),
                "{label}: {result:?}"
            );
            assert!(host.unknown_host_call_count() > 0);
        } else if OPTIONAL_COUNTED_ROWS.contains(&label) {
            assert!(
                matches!(result, Ok(Value::Host(ref handle)) if handle.kind() == HostKind::UnknownValue)
                    || matches!(result, Err(NativeError::UnknownValueUsed { .. }))
                    || matches!(result, Ok(Value::Ref(Some(ref text))) if text == java),
                "{label}: {result:?}"
            );
            assert!(host.unknown_host_call_count() > 0);
        } else {
            assert_eq!(
                result.unwrap_or_else(|error| panic!("{label}: {error:?}")),
                Value::Ref(Some(java.into())),
                "{label}"
            );
            assert_eq!(host.unknown_host_call_count(), 0, "{label}");
        }
    }
}

#[test]
fn collections_holding_a_lambda_count_their_text_and_leak_no_key() {
    let fixture = Fixture::build("host-marker-lambdas", &[("demo/Probe.java", PROBE)]);
    for index in 0..4 {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "collection",
            "(I)Ljava/lang/String;",
            None,
            &[Value::Int(index)],
            &mut host,
        );
        assert!(
            matches!(result, Ok(Value::Host(ref handle)) if handle.kind() == HostKind::UnknownValue)
                || matches!(result, Err(NativeError::UnknownValueUsed { .. })),
            "case {index}: {result:?}"
        );
        assert!(host.unknown_host_call_count() > 0);
    }
}

#[test]
fn optional_plain_strings_remain_exact_with_zero_unknown_calls() {
    let fixture = Fixture::build(
        "optional-exact-marker-strings",
        &[("demo/Probe.java", PROBE)],
    );
    for index in [3, 4] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let result = fixture
            .jar
            .invoke_method_with_args(
                "demo/Probe",
                "stringRow",
                "(ILjava/lang/String;)Ljava/lang/String;",
                None,
                &[Value::Int(index), Value::Ref(Some("optional".into()))],
                &mut host,
            )
            .unwrap();
        let label = format!("optional{index}=");
        let expected = ORACLE
            .lines()
            .find_map(|row| row.strip_prefix(&label))
            .unwrap();
        assert_eq!(result, Value::Ref(Some(expected.into())));
        assert_eq!(host.unknown_host_call_count(), 0);
    }
}
