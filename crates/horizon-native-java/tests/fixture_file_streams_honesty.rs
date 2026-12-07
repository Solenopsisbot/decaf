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
            // Review round 3: the counted reader over `s.txt` is closed before the replacing
            // write (a counted stream holds its file until it closes).
            (calls("java/io/FileReader", "close()V"), 1),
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

const ROUND2: &str = include_str!("fixtures/file-streams-honesty/demo/Round2.java");
const ROUND2_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round2.txt");

/// Review round 2 (`Round2.java`): `exact()` is JDK 25.0.5's text; `counted()` lists the
/// calls the model cannot answer exactly and the later reads their unknown files count.
#[test]
fn round2_answers_as_java25_or_counts() {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-2", &[("demo/Round2.java", ROUND2)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let run = |name: &str, host: &mut StdHost| {
        text(
            f.jar
                .invoke_method_with_args(
                    "demo/Round2",
                    name,
                    "()Ljava/lang/String;",
                    None,
                    &[],
                    host,
                )
                .unwrap(),
        )
    };
    assert_eq!(run("exact", &mut host), ROUND2_ORACLE.trim_end());
    assert_eq!(
        host.unknown_host_calls(),
        vec![],
        "exact answers everything"
    );

    let counted = run("counted", &mut host);
    // Every counted call returns normally (its placeholder), where JDK 25 answers or throws.
    assert_eq!(
        counted,
        "ok,ok|ok|ok,ok|ok,ok,ok,ok|ok,ok,ok|ok,ok|ok,ok,ok,ok|ok,ok|ok|ok|ok"
    );
    // Each counted call, and each later read of a file a counted call left unknown.
    let expected: Vec<(String, usize)> = [
        // #9: a null array to FileOutputStream.write.
        ("java/io/FileOutputStream#write([B)V", 1),
        // #2: a supplementary character through FileReader.read().
        ("java/io/FileReader#read()I", 1),
        // #9: a second FileWriter on an open file.
        ("java/io/FileWriter#<init>(Ljava/io/File;)V", 1),
        // #5: a null charset.
        (
            "java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V",
            1,
        ),
        // #1: an append in ISO-8859-1.
        (
            "java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;Z)V",
            1,
        ),
        // #5: a null name.
        ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
        // #7: a lone surrogate, whose file is then unknown.
        ("java/io/FileWriter#write(I)V", 1),
        // #9: half a surrogate pair through write(String, int, int).
        ("java/io/FileWriter#write(Ljava/lang/String;II)V", 1),
        // #3: US-ASCII cannot encode é (Java writes `?`): counted at the commit.
        ("java/io/Writer#write(Ljava/lang/String;)V", 1),
        // #7: a copy from a stream the model holds no bytes for.
        (
            "java/nio/file/Files#copy(Ljava/io/InputStream;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)J",
            1,
        ),
        // #7: delete, then exists, of the unknown file: the mark stays.
        ("java/nio/file/Files#delete(Ljava/nio/file/Path;)V", 1),
        (
            "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            1,
        ),
        (
            "java/nio/file/Files#isRegularFile(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            1,
        ),
        // #4: newInputStream with WRITE, and on a directory.
        (
            "java/nio/file/Files#newInputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;",
            2,
        ),
        // #4: newOutputStream under a missing parent, and on a directory.
        (
            "java/nio/file/Files#newOutputStream(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/OutputStream;",
            2,
        ),
        // #3: the US-ASCII file read back.
        ("java/nio/file/Files#readAllBytes(Ljava/nio/file/Path;)[B", 1),
        // The ISO append's file, the file written under an open stream, the copied file.
        (
            "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
            3,
        ),
        // #4: writeString under an open stream; #7: TRUNCATE_EXISTING over the unknown file.
        (
            "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
            2,
        ),
    ]
    .into_iter()
    .map(|(call, n)| (call.to_owned(), n))
    .collect();
    assert_eq!(host.unknown_host_calls(), expected);
}

const ROUND3: &str = include_str!("fixtures/file-streams-honesty/demo/Round3.java");
const ROUND3_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round3.txt");

/// Review round 3 (`Round3.java`): `exact()` is JDK 25's text; `counted()` lists the calls the
/// model now counts rather than answers, with JDK 25's own answer for the two it answers (the
/// `READ` option's `IllegalArgumentException`, and the file a truncating write made known).
#[test]
fn round3_answers_as_java25_or_counts() {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-3", &[("demo/Round3.java", ROUND3)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let run = |name: &str, host: &mut StdHost| {
        text(
            f.jar
                .invoke_method_with_args(
                    "demo/Round3",
                    name,
                    "()Ljava/lang/String;",
                    None,
                    &[],
                    host,
                )
                .unwrap(),
        )
    };
    assert_eq!(run("exact", &mut host), ROUND3_ORACLE.trim_end());
    assert_eq!(
        host.unknown_host_calls(),
        vec![],
        "exact answers everything"
    );

    let counted = run("counted", &mut host);
    assert_eq!(
        counted,
        "ok,ok,ok,ok|ok,ok,ok|ok,ok|ok,ok,ok,ok,ok,ok\
         |java.lang.IllegalArgumentException:READ not allowed,ok,ok,known|ok,ok,ok,ok"
    );
    let expected: Vec<(String, usize)> = [
        // H6: a stat under an open writer.
        ("java/io/File#length()J", 1),
        // H3: a NUL, and a path outside the modelled roots (`/etc`); H5: a truncating open
        // of a path a counted move may have made a directory.
        ("java/io/FileInputStream#<init>(Ljava/lang/String;)V", 1),
        ("java/io/FileOutputStream#<init>(Ljava/io/File;)V", 1),
        // H2: an appending FileOutputStream.
        ("java/io/FileOutputStream#<init>(Ljava/io/File;Z)V", 1),
        ("java/io/FileOutputStream#<init>(Ljava/lang/String;)V", 2),
        // H6: the reader's read after a whole-file write under it.
        ("java/io/FileReader#read()I", 1),
        // H3: a regular file as a directory.
        ("java/io/FileWriter#<init>(Ljava/lang/String;)V", 1),
        // Two lone surrogates (the files of H5's two cases).
        ("java/io/FileWriter#write(I)V", 2),
        // H2: the counted stream's own write and close (the probe holds it as an
        // `OutputStream`, so the calls name that class).
        ("java/io/OutputStream#close()V", 1),
        ("java/io/OutputStream#write(I)V", 1),
        // H6 under the writer, H3 `/horizon/x.txt`, H5 the moved source.
        (
            "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
            3,
        ),
        // H5: the listing of a directory below which a path is unknown.
        (
            "java/nio/file/Files#list(Ljava/nio/file/Path;)Ljava/util/stream/Stream;",
            1,
        ),
        // H5: a move from a file whose contents are unknown.
        (
            "java/nio/file/Files#move(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
            1,
        ),
        // H2 after the counted stream, H6 under the writer, H3 the inner `.`, H5 after the
        // throwing write.
        (
            "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
            4,
        ),
        // H2 under the counted stream, H6 under the reader.
        (
            "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
            2,
        ),
    ]
    .into_iter()
    .map(|(call, n)| (call.to_owned(), n))
    .collect();
    assert_eq!(host.unknown_host_calls(), expected);
}
