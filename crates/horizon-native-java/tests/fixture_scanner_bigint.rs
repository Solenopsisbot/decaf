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
    let mut host = f.jar.seed_host(horizon_native_java::StdHost::new());
    let rows = f.text_on(&mut host, "rows");
    assert_eq!(rows, JAVA25.trim_end_matches('\n'));
    assert_eq!(host.unknown_host_calls(), vec![]);
}

#[test]
fn malformed_utf8_is_counted() {
    let f = javac_fixture::Fixture::build("scanner_bigint", &[("demo/Probe.java", PROBE)]);
    let mut host = f.jar.seed_host(horizon_native_java::StdHost::new());
    // Java answers `|bad:false:NoSuchElementException:No line found`; Decaf leaves the
    // strict decoder's malformed-input stop unknown. Since review round 8 a counted
    // primitive on a stream or reader is refused at the gate rather than answered as a
    // made-up `false`, so `hasNextLine` is counted once and the call stops there:
    // `nextLine` is never reached.
    let result = f.jar.invoke_method(
        "demo/Probe",
        "malformed",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    assert!(
        matches!(
            result,
            Err(horizon_native_java::NativeError::UnknownValueUsed { ref call })
                if call.owner == "java/util/Scanner" && call.name == "hasNextLine"
        ),
        "{result:?}"
    );
    assert!(
        host.unknown_host_calls()
            .contains(&("java/util/Scanner#hasNextLine()Z".into(), 1)),
        "{:?}",
        host.unknown_host_calls()
    );
    assert!(
        !host
            .unknown_host_calls()
            .iter()
            .any(|(call, _)| call.starts_with("java/util/Scanner#nextLine")),
        "{:?}",
        host.unknown_host_calls()
    );
}
