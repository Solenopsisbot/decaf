//! JDK file streams the HotSpot sandbox now reaches through the interpreter's model
//! (decaf-hotspot `docs/hotspot/sandbox.md`, "File streams"): each answer is Java's, or the
//! call is counted, and a file a counted call may have written stays unknown.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{StdHost, Value};

const PROBE: &str = include_str!("fixtures/file-streams-honesty/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25.txt");

fn text(value: Value) -> String {
    match value {
        Value::Ref(Some(text)) => text,
        other => format!("{other:?}"),
    }
}

#[test]
fn file_streams_answer_as_java25_or_count() {
    let f = javac_fixture::Fixture::build("file-streams-honesty", &[("demo/Probe.java", PROBE)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let rows = f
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
    assert_eq!(text(rows), ORACLE.trim_end());
    assert_eq!(host.unknown_host_calls(), vec![], "rows answers everything");

    let counted = f
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "countedRows",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    // Every counted call returns normally; the last field is the file a truncating
    // `FileWriter` made known again.
    assert_eq!(
        text(counted),
        "ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|known"
    );
    let calls = |owner: &str, member: &str| format!("{owner}#{member}");
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            (calls("java/io/File", "length()J"), 1),
            (
                calls("java/io/FileInputStream", "<init>(Ljava/lang/String;)V"),
                2
            ),
            (
                calls("java/io/FileOutputStream", "<init>(Ljava/lang/String;)V"),
                1
            ),
            (
                calls("java/io/FileReader", "<init>(Ljava/lang/String;)V"),
                2
            ),
            (
                calls(
                    "java/io/FileReader",
                    "<init>(Ljava/lang/String;Ljava/nio/charset/Charset;)V"
                ),
                1
            ),
            (
                calls("java/io/FileWriter", "<init>(Ljava/lang/String;)V"),
                2
            ),
            (
                calls("java/io/FileWriter", "<init>(Ljava/lang/String;Z)V"),
                1
            ),
            (calls("java/io/FileWriter", "write(I)V"), 1),
            (
                calls(
                    "java/nio/file/Files",
                    "exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z"
                ),
                1
            ),
            (
                calls(
                    "java/nio/file/Files",
                    "readAllBytes(Ljava/nio/file/Path;)[B"
                ),
                1
            ),
            (
                calls(
                    "java/nio/file/Files",
                    "readString(Ljava/nio/file/Path;)Ljava/lang/String;"
                ),
                1
            ),
        ]
    );
}
