#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::StdHost;
use javac_fixture::Fixture;
const PROBE: &str = include_str!("fixtures/non_utf8_readers/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/non_utf8_readers/java25.txt");
/// The Java 25 capture with the malformed `buffered` / `fileReader` / `inputReader` cells
/// taken out: every other row whole, then the valid case (the last column) of the three
/// reader rows.
fn answered_capture() -> String {
    let mut out = String::new();
    let mut readers = String::new();
    for line in JAVA25.lines() {
        match line.split_once('=') {
            Some((kind @ ("buffered" | "fileReader" | "inputReader"), cells)) => {
                let valid = cells.rsplit(',').next().unwrap();
                readers.push_str(&format!("{kind}={valid}\n"));
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out + &readers
}

#[test]
fn readers_match_java_25_capture() {
    let fixture = Fixture::build("non-utf8-readers", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "answered"), answered_capture());
    assert_eq!(host.unknown_host_calls(), &[]);
}

/// Review round 8 (F2): Java decodes malformed bytes in a FileReader / InputStreamReader to
/// U+FFFD; the model only proves valid UTF-8, so each of those readers is counted at its
/// constructor instead of answering a guessed replacement text. Fails on revert: without
/// the valid-UTF-8 rule the constructors answer and nothing is counted. Review round 9 (B3):
/// `Files.newBufferedReader(Path)` is counted at open the same way (it used to answer by
/// recording the decode error for the first read).
#[test]
fn malformed_readers_are_counted() {
    let fixture = Fixture::build("non-utf8-readers-malformed", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "malformedReaders"), "ok");
    for ctor in [
        "java/nio/file/Files#newBufferedReader(Ljava/nio/file/Path;)Ljava/io/BufferedReader;",
        "java/io/FileReader#<init>(Ljava/io/File;)V",
        "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/Charset;)V",
    ] {
        assert!(
            host.unknown_host_calls().contains(&(ctor.into(), 8)),
            "{ctor}: {:?}",
            host.unknown_host_calls()
        );
    }
}
#[test]
fn counted_calls_are_explicit() {
    let fixture = Fixture::build("non-utf8-readers-counted", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "counted"), "ok");
    assert_eq!(
        host.unknown_host_calls(),
        [
            ("java/nio/file/Files#newBufferedReader(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/io/BufferedReader;".into(), 1),
            ("java/nio/file/Files#readAllLines(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/util/List;".into(), 1),
            ("java/nio/file/Files#readString(Ljava/nio/file/Path;Ljava/nio/charset/Charset;)Ljava/lang/String;".into(), 1),
        ]
    );
}
