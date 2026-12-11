#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::StdHost;
use javac_fixture::Fixture;
const PROBE: &str = include_str!("fixtures/string_get_bytes/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/string_get_bytes/java25.txt");
const NAME: &str = include_str!("fixtures/string_get_bytes/name.txt");

/// Rows whose string holds a lone surrogate (`u*`) or a genuine U+FFFD (`g8`). Decaf keeps strings
/// as UTF-8, so both reach `getBytes` as U+FFFD and it can't tell them apart (#447): each call is
/// counted, and the probe prints `<name>=null`. Java's answers are the capture's lines; these
/// rows become exact when strings keep their surrogates.
const COUNTED_ROWS: &[&str] = &["u8", "ua", "ul", "ube", "ule", "g8"];

#[test]
fn string_get_bytes_rows_match_java25() {
    let fixture = Fixture::build("string_get_bytes", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    let got = fixture.text_on(&mut host, "knownRows");
    let expected = ORACLE
        .lines()
        .filter(|line| !COUNTED_ROWS.contains(&line.split('=').next().unwrap()))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_eq!(got, expected);
    assert!(host.unknown_host_calls().is_empty());
    for (method, rows) in [
        ("countedRow", COUNTED_ROWS.len()),
        ("nameRow", NAME.lines().count()),
    ] {
        for index in 0..rows {
            let mut host = fixture.jar.seed_host(StdHost::new());
            let result = fixture.jar.invoke_method_with_args(
                "demo/Probe",
                method,
                "(I)Ljava/lang/String;",
                None,
                &[horizon_native_java::Value::Int(index as i32)],
                &mut host,
            );
            assert!(
                matches!(result, Ok(horizon_native_java::Value::Host(ref handle)) if handle.kind() == horizon_native_java::HostKind::UnknownValue)
                    || matches!(
                        result,
                        Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
                    ),
                "{method} {index}: {result:?}"
            );
            assert!(host.unknown_host_call_count() > 0);
        }
    }
}
