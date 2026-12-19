//! `new Scanner(File)` over Decaf's in-memory files, `hasNextLine`/`nextLine`/`close`
//! (issue #470): the probe's rows through Decaf equal its Java 25 capture, with no unknown
//! calls. The capture comes from `oracle/Capture.java` (README).
#[path = "support/javac_fixture.rs"]
mod javac_fixture;

const PROBE: &str = include_str!("fixtures/scanner_bigint/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/scanner_bigint/java25.txt");

#[test]
fn scanner_rows_match_java25() {
    let f = javac_fixture::Fixture::build("scanner_bigint", &[("demo/Probe.java", PROBE)]);
    let mut host = f
        .jar
        .seed_host(horizon_native_java::StdHost::new().with_sandbox_paths());
    let rows = f.text_on(&mut host, "rows");
    assert_eq!(rows, JAVA25.trim_end_matches('\n'));
    assert_eq!(host.unknown_host_calls(), vec![]);
}

#[test]
fn malformed_utf8_is_counted() {
    let f = javac_fixture::Fixture::build("scanner_bigint", &[("demo/Probe.java", PROBE)]);
    let mut host = f
        .jar
        .seed_host(horizon_native_java::StdHost::new().with_sandbox_paths());
    // Java answers `|bad:false:NoSuchElementException:No line found`; Decaf leaves the
    // strict decoder's malformed-input stop unknown, so the text is not Java's and only
    // the count is pinned: both reads after the malformed input are counted.
    let result = f.jar.invoke_method(
        "demo/Probe",
        "malformed",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    assert!(
        matches!(result, Ok(horizon_native_java::Value::Host(ref handle)) if handle.kind() == horizon_native_java::HostKind::UnknownValue)
            || matches!(
                result,
                Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
            ),
        "{result:?}"
    );
    for call in [
        "java/util/Scanner#hasNextLine()Z",
        "java/util/Scanner#nextLine()Ljava/lang/String;",
    ] {
        assert!(
            host.unknown_host_calls().contains(&(call.into(), 1)),
            "{:?}",
            host.unknown_host_calls()
        );
    }
}
