//! `CharsetEncoder`, `CharsetDecoder` and the buffers they code through (`charset_coder.rs`):
//! every row of `fixtures/charset_encoder/demo/Probe.java` is equal to what Java 25 prints
//! (`java25.txt`, see the README there), with no unknown host call.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

const ORACLE: &str = include_str!("fixtures/charset_encoder/java25.txt");
const PROBE: &str = include_str!("fixtures/charset_encoder/demo/Probe.java");

#[test]
fn coders_and_buffers_match_java25() {
    let fixture = javac_fixture::Fixture::build("charset_encoder", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture
        .jar
        .seed_host(horizon_native_java::StdHost::new().with_sandbox_paths());
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "rows",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    let text = match answer {
        horizon_native_java::Value::Ref(Some(text)) => text,
        other => panic!("{other:?}"),
    };
    // Name the first row that differs, not the whole file.
    for (number, (got, want)) in text.lines().zip(ORACLE.lines()).enumerate() {
        assert_eq!(got, want, "row {number}");
    }
    assert_eq!(text.lines().count(), ORACLE.lines().count());
    assert_eq!(text, ORACLE);
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}
