//! JDK file streams the HotSpot sandbox now reaches through the interpreter's model
//! (decaf-hotspot `docs/hotspot/sandbox.md`, "File streams"): each answer is Java's, or the
//! call is counted, and a file a counted call may have written stays unknown.
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{StdHost, Value};

const PROBE: &str = include_str!("fixtures/file-streams-honesty/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25.txt");

/// An invocation's text, or `refused: <call>` when Decaf refused the use of a counted value
/// (review round 8, F3: a counted stream call's primitive result is refused, which ends the
/// invocation). Any other error is a test failure.
fn answer(result: Result<Value, horizon_native_java::NativeError>) -> String {
    match result {
        Ok(value) => text(value),
        Err(horizon_native_java::NativeError::UnknownValueUsed { call }) => {
            format!("refused: {}#{}{}", call.owner, call.name, call.descriptor)
        }
        Err(other) => panic!("{other:?}"),
    }
}

fn text(value: Value) -> String {
    match value {
        Value::Ref(Some(text)) => text,
        other => format!("{other:?}"),
    }
}

/// Round 4: run each `()String` section of `class` as its own invocation, with the model's
/// unknown marks reset before each (`StdHost::reset_file_marks_for_test`), and join their
/// texts with `|`. Under the epoch (docs/hotspot/sandbox.md, "Files") a section's first
/// counted file call makes every later file call count; the reset keeps each section's own
/// answers and counts what they were before the epoch, so no section hides another's.
fn sections(
    jar: &horizon_native_java::NativeJar,
    class: &str,
    names: &[&str],
    host: &mut StdHost,
) -> String {
    names
        .iter()
        .map(|name| {
            host.reset_file_marks_for_test();
            answer(jar.invoke_method_with_args(
                class,
                name,
                "()Ljava/lang/String;",
                None,
                &[],
                host,
            ))
        })
        .collect::<Vec<_>>()
        .join("|")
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

    let counted = sections(
        &f.jar,
        "demo/Probe",
        &[
            "countedOpens",
            "countedLatin",
            "countedSurrogate",
            "countedAppend",
        ],
        &mut host,
    );
    // Every counted call returns normally. Round 4: the replacing `FileWriter` over the
    // surrogate's unknown file is now counted (rule 3: no write onto an unknown target), where
    // it used to make the file known again (JDK 25: "known").
    assert_eq!(counted, "ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok|ok");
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
            // Round 4, rule 3: the replacing writer over the surrogate's unknown file is
            // counted (3, was 2), and so are its write and close (a counted constructor's
            // stream counts every call) and the read after it (readString 2, was 1).
            (
                calls("java/io/FileWriter", "<init>(Ljava/lang/String;)V"),
                3
            ),
            (
                calls("java/io/FileWriter", "<init>(Ljava/lang/String;Z)V"),
                1
            ),
            (calls("java/io/FileWriter", "close()V"), 1),
            (calls("java/io/FileWriter", "write(I)V"), 1),
            (calls("java/io/FileWriter", "write(Ljava/lang/String;)V"), 1),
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
                2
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

    // #9 opens the same file twice without writing. The first encoder has no
    // buffered text, so the second open can truncate and retire the first.
    // Closing the first descriptor must leave the new sink alone.
    let mut idle = f.jar.seed_host(StdHost::new());
    assert_eq!(run("counted9", &mut idle), "ok");
    assert_eq!(idle.unknown_host_calls(), vec![]);

    let counted = sections(
        &f.jar,
        "demo/Round2",
        &[
            "counted1",
            "counted2",
            "counted3",
            "counted4",
            "counted4b",
            "counted5",
            "counted7",
            "counted7b",
            "counted9b",
            "counted9c",
        ],
        &mut host,
    );
    // Every counted call returns normally (its placeholder), where JDK 25 answers or throws.
    // Review round 8 (F3): #2's counted `FileReader.read()` is refused, its `int` unknown.
    assert_eq!(
        counted,
        "ok,ok|refused: java/io/FileReader#read()I|ok,ok|ok,ok,ok,ok|ok,ok,ok|ok,ok|ok,ok,ok,ok\
         |ok,ok|ok|ok"
    );
    // Each counted call, and each later read of a file a counted call left unknown.
    let expected: Vec<(String, usize)> = [
        // #9: a null array to FileOutputStream.write.
        ("java/io/FileOutputStream#write([B)V", 1),
        // #3, round 4 (the epoch): the US-ASCII write is counted first, so the read of the
        // Latin-1 file after it is counted too (JDK 25 opens it).
        ("java/io/FileReader#<init>(Ljava/io/File;)V", 1),
        // #2: a supplementary character through FileReader.read().
        ("java/io/FileReader#read()I", 1),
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

    let counted = sections(
        &f.jar,
        "demo/Round3",
        &[
            "countedH2",
            "countedH6w",
            "countedH6r",
            "countedH3",
            "countedH5",
            "countedH5b",
        ],
        &mut host,
    );
    // Round 4: H5's truncating write onto the unknown file, and the read after it, are
    // counted (rule 3: no write onto an unknown target); JDK 25 reads back "known". H5's
    // `READ` option check (JDK 25: `IllegalArgumentException: READ not allowed`) is counted
    // too: the lone surrogate before it set the epoch, after which every file call counts.
    // Review round 8 (F3): H6r's counted `FileReader.read()` is refused, its `int` unknown.
    assert_eq!(
        counted,
        "ok,ok,ok,ok|ok,ok,ok|refused: java/io/FileReader#read()I|ok,ok,ok,ok,ok,ok\
         |ok,ok,ok,ok|ok,ok,ok,ok"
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
        // H6: the reader's read after a whole-file write under it (round 11b: the write
        // retired the reader).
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
        // throwing write, and (round 4, rule 3) H5's read after the replacing write.
        (
            "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
            5,
        ),
        // H2 under the counted stream; round 4: H5's `READ` option check (under the epoch)
        // and its replacing write (rule 3: an unknown target). Round 11b: H6's write under the
        // reader goes ahead and retires it (rule 4); the reader's read after it is counted.
        (
            "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
            3,
        ),
    ]
    .into_iter()
    .map(|(call, n)| (call.to_owned(), n))
    .collect();
    assert_eq!(host.unknown_host_calls(), expected);
}

const ROUND4: &str = include_str!("fixtures/file-streams-honesty/demo/Round4.java");
const ROUND4_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round4.txt");

/// Review round 4 (`Round4.java`, docs/hotspot/sandbox.md "Files"): each method runs on a
/// fresh host (`ticks` invocations of it in a row, as a tick boundary would), so one probe's
/// epoch cannot hide another's rule. Answers its text and the calls it counted.
fn round4(ticks: &[&str]) -> (Vec<String>, Vec<(String, usize)>) {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-4", &[("demo/Round4.java", ROUND4)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let texts = ticks
        .iter()
        .map(|name| {
            text(
                f.jar
                    .invoke_method_with_args(
                        "demo/Round4",
                        name,
                        "()Ljava/lang/String;",
                        None,
                        &[],
                        &mut host,
                    )
                    .unwrap(),
            )
        })
        .collect();
    (texts, host.unknown_host_calls())
}

fn calls(expected: &[(&str, usize)]) -> Vec<(String, usize)> {
    expected
        .iter()
        .map(|(call, n)| ((*call).to_owned(), *n))
        .collect()
}

/// What stays answered, exactly as JDK 25: a config saved through `newBufferedWriter` and
/// read back through `newBufferedReader` (try-with-resources), and `Scanner(String)`, which
/// scans its text and names no file (round 4: it was read as a path).
#[test]
fn round4_plain_config_round_trip_stays_exact() {
    let (texts, counted) = round4(&["exact"]);
    assert_eq!(texts, vec![ROUND4_ORACLE.trim_end()]);
    // The one count is the text scanner's token read, which the interpreter does not model;
    // a scanner over text names no file, so it sets no epoch and every file call after it
    // is answered.
    assert_eq!(
        counted,
        calls(&[("java/util/Scanner#next()Ljava/lang/String;", 1)]),
        "a plain config save and load answers every file call"
    );
}

/// Rule 1, the epoch: a counted call on the I/O family (`setPosixFilePermissions`) makes the
/// whole file system unknown, so reads of two files the model wrote, and a stat of their
/// directory, are counted after it.
#[test]
fn round4_epoch_counts_every_file_call_after_a_counted_io_call() {
    let (texts, counted) = round4(&["epoch"]);
    assert_eq!(texts, vec!["ok,ok,ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            (
                "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                1
            ),
            (
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                2
            ),
            (
                "java/nio/file/Files#setPosixFilePermissions(Ljava/nio/file/Path;Ljava/util/Set;)Ljava/nio/file/Path;",
                1
            ),
            // The probe's empty permission set: a counted call that names no file (its
            // operand is a `Class`), so it does not set the epoch itself.
            (
                "java/util/EnumSet#noneOf(Ljava/lang/Class;)Ljava/util/EnumSet;",
                1
            ),
        ])
    );
}

/// R3-H1: a counted appending stream held across invocations. JDK 25 answers "resetA"; the
/// model counts the appending open (and sets the epoch), so the next invocation's
/// whole-file write, the stream's own calls and the read are all counted.
#[test]
fn round4_counted_stream_held_across_ticks_counts() {
    let (texts, counted) = round4(&["heldTick1", "heldTick2"]);
    assert_eq!(texts, vec!["held", "ok,ok,ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            ("java/io/FileOutputStream#<init>(Ljava/lang/String;Z)V", 1),
            ("java/io/OutputStream#close()V", 1),
            ("java/io/OutputStream#write(I)V", 1),
            (
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                1
            ),
            (
                "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                1
            ),
        ])
    );
}

/// Rule 5: an answered writer still open when its invocation ends. Its file is unknown and
/// the stream poisoned, so the next invocation's reads and the stream's own calls count
/// (JDK 25: "" while the writer buffers, then "ab").
#[test]
fn round4_stream_open_at_the_end_of_an_invocation_is_poisoned() {
    let (texts, counted) = round4(&["openTick1", "openTick2"]);
    assert_eq!(texts, vec!["open", "ok,ok,ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            ("java/io/Writer#close()V", 1),
            ("java/io/Writer#write(Ljava/lang/String;)V", 1),
            (
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                2
            ),
        ])
    );
}

/// R3-H2: creates and writes below a missing parent. JDK 25 throws `NoSuchFileException`
/// (`File.mkdir` answers false, `createNewFile` "No such file or directory"); the strict path
/// rule counts each, before any model could create the file.
#[test]
fn round4_writes_below_a_missing_parent_count() {
    let (texts, counted) = round4(&["missingParents"]);
    assert_eq!(texts, vec!["ok,ok,ok,ok,ok,ok,ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            ("java/io/File#createNewFile()Z", 1),
            ("java/io/File#mkdir()Z", 1),
            (
                "java/nio/file/Files#copy(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;",
                1
            ),
            (
                "java/nio/file/Files#createDirectory(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
                1
            ),
            (
                "java/nio/file/Files#createFile(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
                1
            ),
            (
                "java/nio/file/Files#newBufferedWriter(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/BufferedWriter;",
                1
            ),
            (
                "java/nio/file/Files#write(Ljava/nio/file/Path;[B[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                1
            ),
            (
                "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                1
            ),
        ])
    );
}

/// R3-H3, rule 4: a stream of any kind (`newBufferedWriter`'s, `PrintWriter(File)`, a
/// reader) makes every other call on its file count, a read and a stat included.
#[test]
fn round4_any_open_stream_counts_other_calls_on_its_file() {
    let (texts, counted) = round4(&["anyStream"]);
    assert_eq!(texts, vec!["ok,ok|ok,ok|ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            (
                "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                2
            ),
            (
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                3
            ),
            ("java/nio/file/Files#size(Ljava/nio/file/Path;)J", 1),
        ])
    );
}

const SHARED_READERS: &str = r#"package demo;
import java.io.*;
import java.nio.file.*;
public class SharedReaders {
    static final Path HELD = Path.of("config", "held.json");
    public static String share() throws IOException {
        BufferedReader first = Files.newBufferedReader(HELD);
        String out = first.readLine();
        out += Files.exists(HELD) ? "|there|" : "|missing|";
        BufferedReader second = new BufferedReader(new FileReader(HELD.toFile()));
        out += second.readLine() + "|" + first.readLine() + "|";
        second.close();
        return out + Files.newBufferedReader(HELD).readLine();
    }
    public static String bytes() throws IOException {
        new FileInputStream(HELD.toFile());
        return Files.newBufferedReader(HELD).readLine();
    }
    public static String whole() throws IOException {
        Files.newBufferedReader(HELD);
        return Files.readString(HELD);
    }
}"#;

/// The interpreter's side of the text reader exception (rule 4): readers left open, in this
/// invocation or an earlier one, share a declared file, and nothing else does.
#[test]
fn text_readers_share_only_a_declared_config_file() {
    let f = javac_fixture::Fixture::build(
        "shared-text-readers",
        &[("demo/SharedReaders.java", SHARED_READERS)],
    );
    let run = |declared: bool, methods: &[&str]| {
        let mut host = f.jar.seed_host(StdHost::new());
        let files = [("held.json".to_owned(), "one\ntwo".to_owned())].into();
        let session = declared
            .then(|| "held.json".to_owned())
            .into_iter()
            .collect();
        host.seed_fabric_files(&files, &session).unwrap();
        let before = host.unknown_host_call_count();
        let texts: Vec<String> = methods
            .iter()
            .map(|name| {
                answer(f.jar.invoke_method_with_args(
                    "demo/SharedReaders",
                    name,
                    "()Ljava/lang/String;",
                    None,
                    &[],
                    &mut host,
                ))
            })
            .collect();
        (texts, host.unknown_host_call_count() - before)
    };
    let shared = "one|there|one|two|one".to_owned();
    assert_eq!(
        run(true, &["share", "share"]),
        (vec![shared.clone(), shared], 0)
    );
    for (declared, methods) in [
        (false, &["share"][..]),
        (true, &["bytes"][..]),
        (true, &["whole"][..]),
        // The byte reader is counted beside the text readers `share` left.
        (true, &["share", "bytes"][..]),
    ] {
        assert!(run(declared, methods).1 > 0, "{declared}, {methods:?}");
    }
}

/// R3-H5, R3-M2 and rule 2: a `..` after a missing name (JDK 25: no such file, though the
/// folded text names one), a 256-byte name (JDK 25: "File name too long") and a path over
/// 4095 bytes are counted, never answered lexically. `./hon4/s.txt` and `hon4/./s.txt` are
/// answered ("Dot segments"); the `./hon4/missing` reader is counted for the epoch the
/// counted write set.
#[test]
fn round4_strict_path_rule_counts_unproven_dots_and_long_names() {
    let (texts, counted) = round4(&["strictPaths"]);
    assert_eq!(texts, vec!["ok,ok,ok,ok,ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            ("java/io/File#exists()Z", 1),
            (
                "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
                1
            ),
            (
                "java/nio/file/Files#newBufferedReader(Ljava/nio/file/Path;)Ljava/io/BufferedReader;",
                1
            ),
            (
                "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                1
            ),
        ])
    );
}

/// R3-M3, rule 3: a write over a directory (JDK 25: "FileSystemException: hon4/dir: Is a
/// directory") and `Files.write(path, lines)` (which stored an empty file) are counted.
#[test]
fn round4_directory_targets_and_line_writes_count() {
    let (texts, counted) = round4(&["directoryTarget"]);
    assert_eq!(texts, vec!["ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            (
                "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                1
            ),
            (
                "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
                1
            ),
        ])
    );
}

/// R3-H4: `createSymbolicLink` (a relative target resolves against the link's folder, which
/// the model does not follow) is counted and sets the epoch: the read after it counts.
#[test]
fn round4_symbolic_link_sets_the_epoch() {
    let (texts, counted) = round4(&["symlink"]);
    assert_eq!(texts, vec!["ok,ok"]);
    assert_eq!(
        counted,
        calls(&[
            (
                "java/nio/file/Files#createSymbolicLink(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
                1
            ),
            (
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;",
                1
            ),
        ])
    );
}

const ROUND5: &str = include_str!("fixtures/file-streams-honesty/demo/Round5.java");
const ROUND5_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round5.txt");

/// Review round 5 (`Round5.java`): as [`round4`], one fresh host per probe.
fn round5(ticks: &[&str]) -> (Vec<String>, Vec<(String, usize)>) {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-5", &[("demo/Round5.java", ROUND5)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let texts = ticks
        .iter()
        .map(|name| {
            answer(f.jar.invoke_method_with_args(
                "demo/Round5",
                name,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            ))
        })
        .collect();
    (texts, host.unknown_host_calls())
}

/// How many times `counted` holds a call whose key starts with `prefix` (`owner#name(`).
fn times(counted: &[(String, usize)], prefix: &str) -> usize {
    counted
        .iter()
        .filter(|(call, _)| call.starts_with(prefix))
        .map(|(_, n)| n)
        .sum()
}

/// R4-H6, R4-M2, R4-M4, exactly as JDK 25: `createNewFile`, `mkdir` and `mkdirs` answer false
/// on a file or a directory that exists, `createFile` and `createDirectory` throw
/// `FileAlreadyExistsException`; `mkdirs` makes every directory on the way; and the
/// `NoSuchFileException` of an absolute path names it as written. Nothing is counted.
#[test]
fn round5_creates_on_existing_targets_answer_as_java25() {
    let (texts, counted) = round5(&["exact"]);
    assert_eq!(texts[0], ROUND5_ORACLE.lines().next().unwrap());
    assert_eq!(counted, vec![], "every create answers");
}

/// R4-M1: on a fresh host the loader's `config` folder exists for `Files.exists`,
/// `File.exists`, both `isDirectory`s, `notExists` and `isReadable` alike (JDK 25, in a game
/// folder). The sixth call, `Files.list`, is counted (R4-H4: lazy).
#[test]
fn round5_config_folder_is_consistent_on_a_fresh_host() {
    let (texts, counted) = round5(&["fresh"]);
    assert_eq!(texts[0], ROUND5_ORACLE.lines().nth(1).unwrap());
    assert_eq!(counted, vec![]);
    let (texts, counted) = round5(&["freshList"]);
    assert_eq!(texts, vec!["ok"]);
    assert_eq!(
        times(&counted, "java/nio/file/Files#list("),
        1,
        "{counted:?}"
    );
}

/// R4-H1, the allow-list: a counted call that is not on the file-inert list (a thread start,
/// a parallel fill with a callback) sets the epoch, so the read of the file the callback
/// would have written is counted (JDK 25: "from-thread", "from-parallel"; round 4: "old",
/// answered).
#[test]
fn round5_counted_callbacks_set_the_epoch() {
    for probe in ["thread", "parallel"] {
        let (texts, counted) = round5(&[probe]);
        assert_eq!(texts, vec!["ok,ok"], "{probe}: {counted:?}");
        assert_eq!(
            times(&counted, "java/nio/file/Files#readString("),
            1,
            "{probe}: {counted:?}"
        );
    }
}

/// R4-H2: an appending `FileWriter` left open across the invocation is a stream like every
/// other: its file is unknown in the next tick and the stream is poisoned (JDK 25: "init",
/// then "initmore"; round 4: "init", "init", answered).
#[test]
fn round5_appending_writer_left_open_poisons_its_file() {
    let (texts, counted) = round5(&["appendTick1", "appendTick2"]);
    assert_eq!(texts, vec!["held", "ok,ok,ok"]);
    assert_eq!(
        times(&counted, "java/nio/file/Files#readString("),
        2,
        "{counted:?}"
    );
    assert_eq!(times(&counted, "java/io/Writer#close("), 1, "{counted:?}");
}

/// R4-H4: `Files.lines`, `walk` and `list` are counted, never a snapshot.
#[test]
fn round5_lazy_file_streams_count() {
    let (texts, counted) = round5(&["lazy"]);
    assert_eq!(texts, vec!["ok,ok,ok"]);
    for member in ["lines(", "walk(", "list("] {
        assert_eq!(
            times(&counted, &format!("java/nio/file/Files#{member}")),
            1,
            "{counted:?}"
        );
    }
}

/// R4-H5: a chain is answered only from its outermost wrapper. A read of the stream under a
/// closed `BufferedReader` (JDK 25: `IOException: Stream Closed`; round 4: 108) and a `close`
/// of the `FileWriter` under an open `BufferedWriter` are counted, and poison the chain and
/// its file: the wrapper's write and close (JDK 25: close throws) and the read after are
/// counted too.
#[test]
fn round5_wrapper_chains_answer_only_from_the_outside() {
    // Review round 8 (F3): the counted read under the closed wrapper is refused (its `int`
    // is unknown), which ends the probe before the file's read.
    let (texts, counted) = round5(&["readerChain"]);
    assert_eq!(texts, vec!["refused: java/io/FileInputStream#read()I"]);
    assert_eq!(
        times(&counted, "java/io/FileInputStream#read("),
        1,
        "{counted:?}"
    );

    let (texts, counted) = round5(&["writerChain"]);
    assert_eq!(texts, vec!["ok,ok,ok,ok"]);
    assert_eq!(
        times(&counted, "java/io/FileWriter#close("),
        1,
        "{counted:?}"
    );
    assert_eq!(
        times(&counted, "java/io/BufferedWriter#write("),
        1,
        "{counted:?}"
    );
    assert_eq!(
        times(&counted, "java/io/BufferedWriter#close("),
        1,
        "{counted:?}"
    );
    assert_eq!(
        times(&counted, "java/nio/file/Files#readString("),
        1,
        "{counted:?}"
    );
}

/// R4-M3: a directory is never a move's source (deviation (d) is gone): an `ATOMIC_MOVE` of
/// one onto a file is counted (JDK 25: `FileSystemException: Not a directory`).
#[test]
fn round5_directory_and_atomic_moves_count() {
    let (texts, counted) = round5(&["atomicMove"]);
    assert_eq!(texts, vec!["ok"]);
    assert_eq!(
        times(&counted, "java/nio/file/Files#move("),
        1,
        "{counted:?}"
    );
    // Fileio round 11: a file's atomic replace of a file that exists in the same folder is
    // JDK 25's `rename(2)`, which replaces it: answered, and the read after it too (round 5
    // counted it; across folders it stays counted, `round11_retired_readers_and_other_holders_count`).
    let (texts, counted) = round5(&["atomicReplace"]);
    assert_eq!(texts, vec!["ok,ok"]);
    assert_eq!(counted, vec![]);
}

const ROUND6: &str = include_str!("fixtures/file-streams-honesty/demo/Round6.java");
const ROUND6_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round6.txt");

/// Review round 6 (`Round6.java`): as [`round5`], one fresh host per probe.
fn round6(ticks: &[&str]) -> (Vec<String>, Vec<(String, usize)>) {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-6", &[("demo/Round6.java", ROUND6)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let texts = ticks
        .iter()
        .map(|name| {
            answer(f.jar.invoke_method_with_args(
                "demo/Round6",
                name,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            ))
        })
        .collect();
    (texts, host.unknown_host_calls())
}

/// Assert `probe` ran to `expected` with each `(call prefix, times)` counted.
fn round6_counts(probe: &str, expected: &str, calls: &[(&str, usize)]) {
    let (texts, counted) = round6(&[probe]);
    assert_eq!(texts, vec![expected], "{probe}: {counted:?}");
    for (call, n) in calls {
        assert_eq!(times(&counted, call), *n, "{probe}, {call}: {counted:?}");
    }
}

/// R5-H1: `newInputStream(p, DELETE_ON_CLOSE)` is off `newInputStream`'s option list: counted,
/// and it sets the epoch, so the read after it counts (JDK 25: the file is gone, the read
/// throws `NoSuchFileException`; round 5: "secret", answered).
#[test]
fn round6_delete_on_close_counts_and_sets_the_epoch() {
    round6_counts(
        "deleteOnClose",
        "ok,ok",
        &[
            ("java/nio/file/Files#newInputStream(", 1),
            ("java/nio/file/Files#readString(", 1),
        ],
    );
}

/// R5-H3: a JDK filter over a file stream is counted outright, and so is every call after it,
/// the wrapped stream's included (JDK 25: "new" after the thread; 97, -1, 5; round 5: "old",
/// 97, 98, 100, answered).
#[test]
fn round6_filter_streams_over_files_count() {
    // Review round 8 (F3): the counted filter's read is refused, before the file's read.
    round6_counts(
        "filterEpoch",
        "refused: java/io/BufferedInputStream#read()I",
        &[
            ("java/io/BufferedInputStream#<init>(", 1),
            ("java/io/BufferedInputStream#read(", 1),
        ],
    );
    round6_counts(
        "dataFilter",
        "refused: java/io/DataInputStream#read()I",
        &[("java/io/DataInputStream#<init>(", 1)],
    );
    round6_counts(
        "filterInner",
        "refused: java/io/BufferedInputStream#read()I",
        &[
            ("java/io/BufferedInputStream#<init>(", 1),
            ("java/io/BufferedInputStream#read(", 1),
        ],
    );
}

/// R5-H3: a closed JDK filter answers with its own check ("Stream closed"): counted. Round 7:
/// the counted `read`'s `int` has no placeholder (a `0` would pass for a byte), so the read is
/// refused as a use of its unknown result.
#[test]
fn round6_closed_filter_counts() {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-6", &[("demo/Round6.java", ROUND6)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let result = f.jar.invoke_method_with_args(
        "demo/Round6",
        "filterClosed",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    let error = result
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        error.contains("java/io/BufferedInputStream#read()I was used"),
        "{error}"
    );
    assert_eq!(
        times(
            &host.unknown_host_calls(),
            "java/io/BufferedInputStream#read("
        ),
        1
    );
}

/// R5-H4: a mod's subclass of `FileInputStream` or `StringReader` is never a model stream:
/// its constructor and every call on it are counted and set the epoch, so the read of the file
/// its override wrote counts (JDK 25: "evil"; round 5: "old", answered).
#[test]
fn round6_stream_subclasses_count_and_set_the_epoch() {
    round6_counts(
        "evilSkip",
        "ok,ok",
        &[("java/nio/file/Files#readString(", 1)],
    );
    // Review round 8 (F3): a counted read's `int` through the mod's subclass is refused,
    // which ends the probe before the file's read.
    for (probe, refused) in [
        ("evilRead", "refused: demo/Round6$EvilRead#"),
        ("evilReader", "refused: demo/Round6$EvilReader#"),
    ] {
        let (texts, counted) = round6(&[probe]);
        assert!(
            texts[0].starts_with(refused),
            "{probe}: {texts:?} {counted:?}"
        );
    }
    let (_, counted) = round6(&["evilSkip"]);
    assert_eq!(
        times(&counted, "java/io/FileInputStream#<init>("),
        1,
        "{counted:?}"
    );
    let (_, counted) = round6(&["evilReader"]);
    assert_eq!(
        times(&counted, "java/io/StringReader#<init>("),
        1,
        "{counted:?}"
    );
}

/// R5-H5: a second wrapper over one stream, a wrapper over a closed stream, and a wrapper over
/// a stream already read are counted, and poison the chain and its file (JDK 25: 104 then -1;
/// "Stream closed" and "one"; "Stream Closed"; 'h' then 'e').
#[test]
fn round6_wrappers_need_an_open_untouched_unwrapped_stream() {
    // Review round 8 (F3): the first counted read is refused, its `int` unknown.
    round6_counts(
        "twoReaders",
        "refused: java/io/InputStreamReader#read()I",
        &[
            ("java/io/InputStreamReader#<init>(", 1),
            ("java/io/InputStreamReader#read(", 1),
        ],
    );
    round6_counts(
        "twoWriters",
        "ok,ok,ok,ok,ok",
        &[
            ("java/io/BufferedWriter#<init>(", 1),
            ("java/nio/file/Files#readString(", 1),
        ],
    );
    round6_counts(
        "wrapClosedReader",
        "refused: java/io/InputStreamReader#read()I",
        &[("java/io/InputStreamReader#<init>(", 1)],
    );
    round6_counts(
        "wrapClosedWriter",
        "ok,ok",
        &[
            ("java/io/BufferedWriter#<init>(", 1),
            ("java/nio/file/Files#readString(", 1),
        ],
    );
    round6_counts(
        "wrapRead",
        "refused: java/io/InputStreamReader#read()I",
        &[("java/io/InputStreamReader#<init>(", 1)],
    );
}

/// R5-H6: a mod's `File` subclass is counted wherever the model would have answered for it
/// (JDK 25 reads `File`'s own path in `exists`/`delete` but asks `getPath` in
/// `FileInputStream`), and it sets the epoch (round 5: true, true, and the fake file deleted).
/// Its `super(..)` call into `File`'s constructor is answered, as on HotSpot: it only
/// normalises the path and calls nothing the subclass can override.
#[test]
fn round6_file_subclasses_count_and_set_the_epoch() {
    round6_counts(
        "sneakyFile",
        "ok,ok,ok,ok",
        &[
            ("java/io/File#<init>(", 0),
            ("java/io/File#exists(", 1),
            ("java/io/File#delete(", 1),
            ("java/io/FileInputStream#<init>(", 1),
            ("java/nio/file/Files#readString(", 1),
        ],
    );
}

/// R5-M1: a whole-file read of a directory fails with the OS's words (JDK 25 on Linux:
/// `IOException: Is a directory`): counted, `config` on a fresh host included.
#[test]
fn round6_directory_reads_count() {
    round6_counts(
        "dirReads",
        "ok,ok,ok",
        &[
            ("java/nio/file/Files#readString(", 1),
            ("java/nio/file/Files#readAllBytes(", 1),
            ("java/nio/file/Files#readAllLines(", 1),
        ],
    );
}

/// R5-M1, exactly as JDK 25: `readAllLines` splits as `BufferedReader.readLine`, `isExecutable`
/// is true for folders and false for files the model created, and `NOFOLLOW_LINKS` on a stat
/// is answered (the option list's answered side). Nothing is counted.
#[test]
fn round6_lines_exec_and_nofollow_answer_as_java25() {
    let mut oracle = ROUND6_ORACLE.lines();
    for probe in ["lines", "exec", "noFollow"] {
        let (texts, counted) = round6(&[probe]);
        assert_eq!(texts[0], oracle.next().unwrap(), "{probe}");
        assert_eq!(counted, vec![], "{probe}");
    }
}

// ---- Review round 7 ----------------------------------------------------------------------

const ROUND7: &str = include_str!("fixtures/file-streams-honesty/demo/Round7.java");
const R7_DEFAULT: &str = include_str!("fixtures/file-streams-honesty/R7Default.java");
const ROUND7_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round7.txt");

/// Run `class.probe()` on a fresh host: its text ("refused: ..." when Decaf refuses at the use
/// of a counted value) and every counted call.
fn round7(class: &str, probe: &str) -> (String, Vec<(String, usize)>) {
    let f = javac_fixture::Fixture::build_every_package(
        "file-streams-honesty-7",
        &[("demo/Round7.java", ROUND7), ("R7Default.java", R7_DEFAULT)],
    );
    let mut host = f.jar.seed_host(StdHost::new());
    let text = match f.jar.invoke_method_with_args(
        class,
        probe,
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    ) {
        Ok(value) => text(value),
        Err(error) => format!("refused: {error}"),
    };
    (text, host.unknown_host_calls())
}

/// JDK 25's answer for `name` (java25-round7.txt).
fn round7_oracle(name: &str) -> &'static str {
    ROUND7_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {name}"))
}

/// Assert `probe` gave `expected` (a prefix, for a refusal) with each `(call prefix, times)`
/// counted.
fn round7_counts(class: &str, probe: &str, expected: &str, calls: &[(&str, usize)]) {
    let (text, counted) = round7(class, probe);
    assert!(text.starts_with(expected), "{probe}: {text} {counted:?}");
    for (call, n) in calls {
        assert_eq!(times(&counted, call), *n, "{probe}, {call}: {counted:?}");
    }
}

/// B1: a mod's subclass in the default package (`R7Default$EvilSkip`, no `/` in its name) is a
/// mod's class like any other: counted, and the read of what its override wrote is counted
/// (JDK 25: "evil", "evil", "fake"; round 6: answered "old", "old", the real file).
#[test]
fn round7_default_package_subclasses_count() {
    for probe in ["defaultEvilSkip", "defaultEvilReader", "defaultSneakyFile"] {
        assert_ne!(round7_oracle(probe), "old", "{probe}");
    }
    round7_counts(
        "R7Default",
        "evilSkip",
        "ok",
        &[
            ("java/io/FileInputStream#<init>(", 1),
            ("java/nio/file/Files#readString(", 1),
        ],
    );
    // Review round 8 (F3): the counted read's `int` is refused before the file's read.
    round7_counts(
        "R7Default",
        "evilReader",
        "refused: unknown value from counted host call R7Default$EvilReader#read([C)I",
        &[
            ("java/io/StringReader#<init>(", 1),
            ("java/io/StringReader#read(", 1),
        ],
    );
    round7_counts(
        "R7Default",
        "sneakyFile",
        "ok",
        &[("java/io/FileInputStream#<init>(Ljava/io/File;)V", 1)],
    );
}

/// B3 ("remove before refine"): a jar `FilterInputStream` subclass is counted from its
/// `super(..)` call on, an inner one under an outer one and one that reassigns `in` included
/// (JDK 25: "3:42,42,42" through the inner override, "1,9" from the new stream).
#[test]
fn round7_jar_filters_count() {
    assert_eq!(round7_oracle("stacked"), "3:42,42,42");
    assert_eq!(round7_oracle("reassigned"), "1,9");
    for probe in ["stacked", "reassigned"] {
        let (text, counted) = round7("demo/Round7", probe);
        assert!(
            times(&counted, "java/io/FilterInputStream#<init>(") >= 1,
            "{probe}: {text} {counted:?}"
        );
        assert!(
            !text.contains("42") && !text.starts_with("1,"),
            "{probe}: answered {text}"
        );
    }
}

/// B4: a JDK filter over `null` or with a size `<= 0` is counted at its constructor (JDK 25:
/// `IllegalArgumentException`, "Stream closed", or `DataInputStream`'s NPE at the read). The
/// read after it is counted and refused (review round 7, F3): its `int` has no placeholder.
#[test]
fn round7_jdk_filter_checks_count() {
    let refused = "refused: unknown value from counted host call";
    for (probe, ctor, answer) in [
        ("bufferedZero", "java/io/BufferedInputStream#<init>(", "ok"),
        ("pushbackZero", "java/io/PushbackInputStream#<init>(", "ok"),
        (
            "bufferedNull",
            "java/io/BufferedInputStream#<init>(",
            refused,
        ),
        (
            "pushbackNull",
            "java/io/PushbackInputStream#<init>(",
            refused,
        ),
        ("dataNull", "java/io/DataInputStream#<init>(", refused),
    ] {
        assert!(round7_oracle(probe).starts_with("java."), "{probe}");
        round7_counts("demo/Round7", probe, answer, &[(ctor, 1)]);
    }
}

/// B5: an `InputStreamReader` over a model stream decodes UTF-8 only: another `Charset`, or a
/// charset name, is counted (JDK 25: 233 for 0xE9 in ISO-8859-1; round 6: U+FFFD, answered).
#[test]
fn round7_input_stream_reader_charsets_count() {
    assert_eq!(round7_oracle("readerCharset"), "233");
    assert_eq!(round7_oracle("readerName"), "233");
    // Review round 8 (F3): the counted reader's read is refused, its `int` unknown.
    let refused = "refused: unknown value from counted host call java/io/InputStreamReader#read()I";
    round7_counts(
        "demo/Round7",
        "readerCharset",
        refused,
        &[(
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/Charset;)V",
            1,
        )],
    );
    round7_counts(
        "demo/Round7",
        "readerName",
        refused,
        &[(
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/lang/String;)V",
            1,
        )],
    );
}

/// B6: a `null` option array or element is counted (JDK 25's NPE comes from inside its own
/// code: "Cannot read the array length because \"<local2>\" is null", or no message).
#[test]
fn round7_null_options_count() {
    for (probe, call) in [
        ("existsNullArray", "java/nio/file/Files#exists("),
        ("existsNullOption", "java/nio/file/Files#exists("),
        ("isDirectoryNull", "java/nio/file/Files#isDirectory("),
        ("copyNullArray", "java/nio/file/Files#copy("),
        ("moveNullArray", "java/nio/file/Files#move("),
    ] {
        assert!(
            round7_oracle(probe).starts_with("java.lang.NullPointerException"),
            "{probe}"
        );
        round7_counts("demo/Round7", probe, "ok", &[(call, 1)]);
    }
}

/// B7, exactly as JDK 25: `File`'s constructors throw a bare NPE for a `null` path or child, a
/// mod's `super((String) null)` included; a `null` parent is no parent.
#[test]
fn round7_file_null_paths_answer_as_java25() {
    for probe in [
        "fileNull",
        "fileChildNull",
        "fileParentChildNull",
        "fileSuperNull",
        "fileParentNull",
    ] {
        let (text, counted) = round7("demo/Round7", probe);
        assert_eq!(text, round7_oracle(probe), "{probe}: {counted:?}");
        assert_eq!(counted, vec![], "{probe}");
    }
}

/// Non-blocking: `try (fis; isr; br)` closes `br`, then `isr` and `fis`, each already closed by
/// `br`'s `close`: answered, nothing counted (JDK 25: "line").
#[test]
fn round7_three_resource_try_answers() {
    let (text, counted) = round7("demo/Round7", "tryThree");
    assert_eq!(text, round7_oracle("tryThree"), "{counted:?}");
    assert_eq!(counted, vec![]);
}

/// Non-blocking: a `Files.newOutputStream` stream's class is counted (JDK 25:
/// `sun.nio.ch.ChannelOutputStream`; round 6: `java.io.FileOutputStream`, answered).
#[test]
fn round7_channel_stream_class_counts() {
    assert_eq!(
        round7_oracle("channelClass"),
        "sun.nio.ch.ChannelOutputStream"
    );
    let (text, counted) = round7("demo/Round7", "channelClass");
    assert!(
        times(&counted, "java/") >= 1 && !text.contains("FileOutputStream"),
        "{text} {counted:?}"
    );
    assert!(
        counted.iter().any(|(call, _)| call.contains("#getClass(")),
        "{counted:?}"
    );
}

const ROUND8: &str = include_str!("fixtures/file-streams-honesty/demo/Round8.java");
const ROUND8_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round8.txt");

/// Review round 7's findings (round 8): run `demo.Round8.probe()` on a fresh host, from a jar
/// holding `r8.txt` ("abc"). Its text ("refused: ..." when Decaf refuses a counted value's
/// use) and every counted call.
fn round8(probe: &str) -> (String, Vec<(String, usize)>) {
    let f = javac_fixture::Fixture::build_with_lib(
        "file-streams-honesty-8",
        &[("demo/Round8.java", ROUND8)],
        &[("r8.txt", b"abc")],
    );
    let mut host = f.jar.seed_host(StdHost::new());
    let text = match f.jar.invoke_method_with_args(
        "demo/Round8",
        probe,
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    ) {
        Ok(value) => text(value),
        Err(error) => format!("refused: {error}"),
    };
    (text, host.unknown_host_calls())
}

/// JDK 25's answer for `name` (java25-round8.txt).
fn round8_oracle(name: &str) -> &'static str {
    ROUND8_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {name}"))
}

/// Assert `probe` counted `call` (a prefix) and did not give JDK 25's answer silently.
fn round8_counts(probe: &str, call: &str) {
    let (text, counted) = round8(probe);
    assert!(times(&counted, call) >= 1, "{probe}: {text} {counted:?}");
}

/// F1: every Reader/Writer constructor shape outside the allow-list (`io_text.rs`) is counted:
/// a buffer size of 0, a `null` or mod's writer or stream, a charset name, an encoder, a `null`
/// charset (JDK 25: IAE "Buffer size <= 0", NPE, "hello" through the mod's own `write`, one
/// Latin-1 byte, NPE "charset"; round 7: answered "abc", a silent `mem:` sink, two UTF-8 bytes).
#[test]
fn round8_text_constructors_outside_the_allow_list_count() {
    for (probe, call) in [
        (
            "brZero",
            "java/io/BufferedReader#<init>(Ljava/io/Reader;I)V",
        ),
        (
            "bwZero",
            "java/io/BufferedWriter#<init>(Ljava/io/Writer;I)V",
        ),
        ("bwNull", "java/io/BufferedWriter#<init>(Ljava/io/Writer;)V"),
        (
            "oswNull",
            "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;)V",
        ),
        ("bwMod", "java/io/BufferedWriter#<init>(Ljava/io/Writer;)V"),
        ("pwMod", "java/io/PrintWriter#<init>(Ljava/io/Writer;)V"),
        (
            "oswMod",
            "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;)V",
        ),
        (
            "oswName",
            "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;Ljava/lang/String;)V",
        ),
        (
            "pwName",
            "java/io/PrintWriter#<init>(Ljava/lang/String;Ljava/lang/String;)V",
        ),
        (
            "oswEncoder",
            "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;Ljava/nio/charset/CharsetEncoder;)V",
        ),
        (
            "pwCharsetNull",
            "java/io/PrintWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V",
        ),
    ] {
        assert!(!round8_oracle(probe).is_empty());
        round8_counts(probe, call);
    }
}

/// F2: a reader over bytes that are not valid UTF-8 is counted (JDK 25's decoder replaces each
/// malformed *sequence*: "2:fffd,61", "1:fffd"; round 7 replaced each byte, "4:..." and
/// "3:...", answered). A strict decoder over them is counted too (JDK 25:
/// `MalformedInputException`).
#[test]
fn round8_malformed_utf8_readers_count() {
    for (probe, call) in [
        ("fileReaderMalformed", "java/io/FileReader#<init>("),
        ("readerUtf8Malformed", "java/io/InputStreamReader#<init>("),
        ("fileReaderSurrogate", "java/io/FileReader#<init>("),
        ("decoderMalformed", "java/io/InputStreamReader#<init>("),
    ] {
        assert!(!round8_oracle(probe).is_empty());
        round8_counts(probe, call);
    }
}

/// Non-blocking 1: valid UTF-8 holding a literal U+FFFD, through the model's strict UTF-8
/// decoder, is answered exactly (round 7 counted it on the U+FFFD).
#[test]
fn round8_strict_decoder_over_a_literal_replacement_character_answers() {
    let (text, counted) = round8("decoderLiteralFffd");
    assert_eq!(text, round8_oracle("decoderLiteralFffd"), "{counted:?}");
    assert_eq!(counted, vec![]);
}

/// F3: a counted stream read's `int` is refused, not answered `0`: a jar filter read through
/// `InputStream`, and a JDK filter whose constructor was counted (JDK 25: 8 and 2; round 7:
/// `0` forever, a loop that never ends).
#[test]
fn round8_counted_stream_reads_refuse_their_primitive() {
    for (probe, read) in [
        ("modFilterLoop", "java/io/InputStream#read([BII)I"),
        ("countedFilterLoop", "java/io/InputStream#read([B)I"),
    ] {
        assert!(!round8_oracle(probe).is_empty());
        let (text, counted) = round8(probe);
        assert!(
            text.starts_with(&format!(
                "refused: unknown value from counted host call {read} was used"
            )),
            "{probe}: {text} {counted:?}"
        );
        assert_eq!(times(&counted, read), 1, "{probe}: {counted:?}");
    }
}

/// Non-blocking 2: a counted reader leaves the jar resource it would have read undrained (JDK
/// 25: the next read is 'a', 97; round 7 drained it before counting, -1).
#[test]
fn round8_counted_reader_leaves_its_resource_undrained() {
    let (text, counted) = round8("resourceUndrained");
    assert_eq!(text, round8_oracle("resourceUndrained"), "{counted:?}");
    assert_eq!(times(&counted, "java/io/InputStreamReader#<init>("), 1);
}

/// Non-blocking 3 and 4: the bytes of a Latin-1 writer's byte array (counted already by the
/// wrapper-chain rule, round 5: the array stream is wrapped; `io_sink_not_utf8` is a second
/// guard), and a `Scanner` over a directory, are counted (JDK 25: 1, and `FileNotFoundException` with the OS's text; round
/// 7: two UTF-8 bytes, and an empty scanner).
#[test]
fn round8_latin1_byte_array_and_scanner_directory_count() {
    round8_counts("baosLatin", "java/io/ByteArrayOutputStream#toByteArray()[B");
    round8_counts("scannerDir", "java/util/Scanner#<init>(Ljava/io/File;)V");
}

const ROUND9: &str = include_str!("fixtures/file-streams-honesty/demo/Round9.java");
const ROUND9_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round9.txt");

/// Review round 8's findings (round 9): run `demo.Round9.probe()` on a fresh host. Its text
/// ("refused: ..." when Decaf refuses a counted value's use) and every counted call.
fn round9(probe: &str) -> (String, Vec<(String, usize)>) {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-9", &[("demo/Round9.java", ROUND9)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let text = match f.jar.invoke_method_with_args(
        "demo/Round9",
        probe,
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    ) {
        Ok(value) => text(value),
        Err(error) => format!("refused: {error}"),
    };
    (text, host.unknown_host_calls())
}

/// JDK 25's answer for `name` (java25-round9.txt).
fn round9_oracle(name: &str) -> &'static str {
    ROUND9_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {name}"))
}

/// Assert `probe` counted `call` (a prefix), and that whatever it answered is not JDK 25's
/// answer given silently: the finding was a clean run on a wrong answer.
fn round9_counts(probe: &str, call: &str) {
    let (text, counted) = round9(probe);
    assert!(times(&counted, call) >= 1, "{probe}: {text} {counted:?}");
}

/// Assert `probe` answers JDK 25's text with nothing counted (an allow-listed shape).
fn round9_exact(probe: &str) {
    let (text, counted) = round9(probe);
    assert_eq!(text, round9_oracle(probe), "{probe}: {counted:?}");
    assert_eq!(counted, vec![], "{probe}");
}

/// B1: a JDK constructor no model answers is counted (round 8: `StdHost`'s fallback answered
/// each with a clean `void` and no count). The counted constructor's effects follow: the
/// stream a counted `GZIPInputStream` wraps is poisoned (its `read` is counted), and a counted
/// `Formatter(File)` or `RandomAccessFile(File, "rw")` sets the epoch (the file call after it
/// is counted). JDK 25 answers each differently (java25-round9.txt).
#[test]
fn round9_jdk_constructors_no_model_answers_count() {
    for (probe, call) in [
        ("oosFile", "java/io/ObjectOutputStream#<init>("),
        ("oosBaos", "java/io/ObjectOutputStream#<init>("),
        ("gzipOutFile", "java/util/zip/GZIPOutputStream#<init>("),
        ("gzipInFis", "java/util/zip/GZIPInputStream#<init>("),
        (
            "formatterFile",
            "java/util/Formatter#<init>(Ljava/io/File;)V",
        ),
        ("rafCreate", "java/io/RandomAccessFile#<init>("),
        (
            "scannerBadCharset",
            "java/util/Scanner#<init>(Ljava/io/InputStream;Ljava/lang/String;)V",
        ),
        (
            "scannerPath",
            "java/util/Scanner#<init>(Ljava/nio/file/Path;)V",
        ),
        (
            "lnrNull",
            "java/io/LineNumberReader#<init>(Ljava/io/Reader;)V",
        ),
        (
            "lnrZero",
            "java/io/LineNumberReader#<init>(Ljava/io/Reader;I)V",
        ),
        (
            "pushbackZero",
            "java/io/PushbackReader#<init>(Ljava/io/Reader;I)V",
        ),
        (
            "bosZero",
            "java/io/BufferedOutputStream#<init>(Ljava/io/OutputStream;I)V",
        ),
        ("charArrayNeg", "java/io/CharArrayWriter#<init>(I)V"),
        (
            "fisFdNull",
            "java/io/FileInputStream#<init>(Ljava/io/FileDescriptor;)V",
        ),
        (
            "fosFdNull",
            "java/io/FileOutputStream#<init>(Ljava/io/FileDescriptor;)V",
        ),
    ] {
        assert!(!round9_oracle(probe).is_empty());
        round9_counts(probe, call);
    }
    round9_counts("gzipInFis", "java/io/FileInputStream#read()I");
    round9_counts("formatterFile", "java/nio/file/Files#readString(");
    round9_counts("rafCreate", "java/nio/file/Files#exists(");
}

/// B2: the allow-list (`io_text.rs`) takes no `null` file, and now gates the in-memory
/// constructors too: a negative size, a `null` string, a `ByteArrayInputStream` slice that
/// starts outside its array or has a negative length (JDK 25: NPE, IAE, AIOOBE, `available()`
/// -7 and -5; round 8: opened, "hi", 0, -1, 10, 0, 0, uncounted).
#[test]
fn round9_constructors_outside_the_allow_list_count() {
    for (probe, call) in [
        (
            "pwStringNull",
            "java/io/PrintWriter#<init>(Ljava/lang/String;)V",
        ),
        ("pwFileNull", "java/io/PrintWriter#<init>(Ljava/io/File;)V"),
        (
            "pwStringNullCs",
            "java/io/PrintWriter#<init>(Ljava/lang/String;Ljava/nio/charset/Charset;)V",
        ),
        ("swNeg", "java/io/StringWriter#<init>(I)V"),
        ("baosNeg", "java/io/ByteArrayOutputStream#<init>(I)V"),
        ("srNull", "java/io/StringReader#<init>(Ljava/lang/String;)V"),
        ("baisNegOff", "java/io/ByteArrayInputStream#<init>([BII)V"),
        ("baisPastEnd", "java/io/ByteArrayInputStream#<init>([BII)V"),
        ("baisNegLen", "java/io/ByteArrayInputStream#<init>([BII)V"),
    ] {
        assert!(!round9_oracle(probe).is_empty());
        round9_counts(probe, call);
    }
}

/// B2's allow-listed shapes still answer JDK 25's text, uncounted: a slice inside its array, a
/// sized `StringWriter`, a `StringReader` over a string.
#[test]
fn round9_allow_listed_memory_constructors_answer() {
    for probe in ["baisSlice", "swSized", "srRead"] {
        round9_exact(probe);
    }
}

/// B3: modelled arms that answered wrongly, uncounted, in round 8 now count: `writeString` of
/// a `StringBuilder` (wrote its marker) and an `APPEND` under UTF-16BE (re-encoded the lossy
/// text); `Files.newBufferedReader` over malformed UTF-8 (threw from every method, where JDK 25
/// answers `ready`, `skip(0)` and the lines before the bad byte); raw bytes into a
/// `ByteArrayOutputStream` or a `PrintStream` (dropped, or written as UTF-8 text); a `null`
/// string into a `BufferedWriter` or `StringWriter` (an empty write); `Properties.load` from a
/// closed or partly read stream (read the whole file again).
#[test]
fn round9_modelled_arms_with_wrong_answers_count() {
    for (probe, call) in [
        (
            "wsBuilder",
            "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[",
        ),
        (
            "wsAppendUtf16",
            "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;",
        ),
        ("nbrReady", "java/nio/file/Files#newBufferedReader("),
        ("nbrSkip0", "java/nio/file/Files#newBufferedReader("),
        ("nbrPrefix", "java/nio/file/Files#newBufferedReader("),
        ("baosWriteArr", "java/io/ByteArrayOutputStream#write([BII)V"),
        ("baosWrite80", "java/io/ByteArrayOutputStream#write(I)V"),
        ("psWrite80", "java/io/PrintStream#write(I)V"),
        ("psMix", "java/io/PrintStream#write([BII)V"),
        (
            "bwNullStr",
            "java/io/BufferedWriter#write(Ljava/lang/String;)V",
        ),
        (
            "swNullStr",
            "java/io/StringWriter#write(Ljava/lang/String;)V",
        ),
        (
            "propsClosed",
            "java/util/Properties#load(Ljava/io/InputStream;)V",
        ),
        (
            "propsPartial",
            "java/util/Properties#load(Ljava/io/InputStream;)V",
        ),
    ] {
        assert!(!round9_oracle(probe).is_empty());
        round9_counts(probe, call);
    }
}

/// B3's exact neighbours still answer JDK 25's text, uncounted: an ASCII byte into a
/// `ByteArrayOutputStream`, `Properties.load` from a fresh stream, a UTF-8 `APPEND`.
#[test]
fn round9_modelled_arms_keep_their_exact_answers() {
    for probe in ["baosWriteAscii", "propsFresh", "wsAppendUtf8"] {
        round9_exact(probe);
    }
}

/// B4: three counted primitives that still answered `0`/`false` are refused: a JDK filter's
/// forwarded `markSupported` (counted under `InputStream`, which the gate's own counter did
/// not see), a mod filter's `read` into an opaque buffer (the opaque-argument path), and
/// `StreamTokenizer.nextToken` (JDK 25: true, 3, 1; round 8: false, a loop to its cap, 0 ten
/// times). Each is counted once: no loop spins on it.
#[test]
fn round9_counted_stream_primitives_refuse() {
    for (probe, call) in [
        ("dataMarkSupported", "java/io/InputStream#markSupported()Z"),
        ("plainFilterOpaque", "demo/Round9$PlainFilter#read([B)I"),
        ("tokenizerLoop", "java/io/StreamTokenizer#nextToken()I"),
    ] {
        assert!(!round9_oracle(probe).is_empty());
        let (text, counted) = round9(probe);
        assert!(
            text.starts_with(&format!(
                "refused: unknown value from counted host call {call} was used"
            )),
            "{probe}: {text} {counted:?}"
        );
        assert_eq!(times(&counted, call), 1, "{probe}: {counted:?}");
    }
}

/// Non-blocking 1: an in-memory sink a counted wrapper writes into is poisoned: its `size`
/// is counted (JDK 25: 4; round 8: 0, answered).
#[test]
fn round9_in_memory_sink_under_a_counted_wrapper_counts() {
    round9_counts("dosBaos", "java/io/ByteArrayOutputStream#size()I");
}

const ROUND10: &str = include_str!("fixtures/file-streams-honesty/demo/Round10.java");
const ROUND10_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round10.txt");

/// Review round 9's follow-ups (round 10): run `demo.Round10.probe()` on a fresh host. Its text
/// ("refused: ..." when Decaf refuses a counted value's use) and every counted call.
fn round10(probe: &str) -> (String, Vec<(String, usize)>) {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-10", &[("demo/Round10.java", ROUND10)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let text = match f.jar.invoke_method_with_args(
        "demo/Round10",
        probe,
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    ) {
        Ok(value) => text(value),
        Err(error) => format!("refused: {error}"),
    };
    (text, host.unknown_host_calls())
}

/// JDK 25's answer for `name` (java25-round10.txt).
fn round10_oracle(name: &str) -> &'static str {
    ROUND10_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {name}"))
}

/// Assert `probe` answers JDK 25's text with nothing counted.
fn round10_exact(probe: &str) {
    let (text, counted) = round10(probe);
    assert_eq!(text, round10_oracle(probe), "{probe}: {counted:?}");
    assert_eq!(counted, vec![], "{probe}");
}

/// Assert `probe` counted `call` (a prefix) at least once.
fn round10_counts(probe: &str, call: &str) {
    let (text, counted) = round10(probe);
    assert!(times(&counted, call) >= 1, "{probe}: {text} {counted:?}");
}

/// NB2: `new ByteArrayInputStream(buf, 2, Integer.MAX_VALUE)`. JDK 25's `offset + length` is a
/// wrapping `iadd`, so `count` goes negative (`read()` -1, `available()` 2147483647). Round 9
/// saturated the sum and answered `30` with nothing counted; the constructor is counted now.
#[test]
fn round10_bais_overflowing_slice_counts() {
    for probe in [
        "baisOverflowRead",
        "baisOverflowAvailable",
        "baisOverflowSkip",
    ] {
        round10_counts(probe, "java/io/ByteArrayInputStream#<init>([BII)V");
    }
}

/// NB2's audit: a slice whose end fits an `int` still answers, and a zero-length
/// `read(b, off, 0)` at the end is JDK 25's -1 (`pos >= count` is checked before `len <= 0`;
/// round 9 answered 0), and 0 before the end.
#[test]
fn round10_bais_slices_and_zero_length_reads_are_exact() {
    for probe in [
        "baisNoOverflow",
        "baisZeroAtEnd",
        "baisZeroAfterDrain",
        "baisZeroMid",
    ] {
        round10_exact(probe);
    }
}

/// NB1: after a counted `Properties.load` (a closed stream), `getProperty` is counted too (it
/// answered a clean `null`: the `Properties` was no collection the taint could reach). A fresh
/// `load` still answers exactly.
#[test]
fn round10_get_property_after_a_counted_load_counts() {
    round10_counts(
        "propsGetAfterCounted",
        "java/util/Properties#getProperty(Ljava/lang/String;)Ljava/lang/String;",
    );
    round10_exact("propsGetFresh");
}

/// NB5: `Properties.load(fis)` reads the file to its end, so `fis.read()` after it is -1 and
/// `available()` 0 (round 9 read the file again from byte 0).
#[test]
fn round10_load_leaves_the_stream_at_its_end() {
    round10_exact("propsLoadThenRead");
}

/// NB3: the JDK's packages past `sun/` (`Policy.jdk`'s list): an unmodelled constructor of
/// `com.sun.net.httpserver` or `org.xml.sax` is counted (round 9 answered it `void`).
#[test]
fn round10_jdk_packages_past_sun_count_their_constructors() {
    round10_counts("comSunCtor", "com/sun/net/httpserver/HttpPrincipal#<init>");
    round10_counts("saxCtor", "org/xml/sax/InputSource#<init>");
}

const ROUND11: &str = include_str!("fixtures/file-streams-honesty/demo/Round11.java");
const ROUND11_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round11.txt");

/// Fileio round 11 (`Round11.java`, docs/hotspot/sandbox.md "Directory listings" and "Readers
/// and a later write-open"): the `ticks` methods of `demo.Round11` in a row on one fresh host
/// (an invocation boundary between each, as a tick would be). Their texts and every counted call.
fn round11(ticks: &[&str]) -> (Vec<String>, Vec<(String, usize)>) {
    let f =
        javac_fixture::Fixture::build("file-streams-honesty-11", &[("demo/Round11.java", ROUND11)]);
    let mut host = f.jar.seed_host(StdHost::new());
    let texts = ticks
        .iter()
        .map(|name| {
            match f.jar.invoke_method_with_args(
                "demo/Round11",
                name,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            ) {
                Ok(value) => text(value),
                Err(error) => format!("refused: {error}"),
            }
        })
        .collect();
    (texts, host.unknown_host_calls())
}

/// JDK 25's answer for `name` (java25-round11.txt).
fn round11_oracle(name: &str) -> &'static str {
    ROUND11_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {name}"))
}

/// Assert `probe` alone answers JDK 25's text with nothing counted.
fn round11_exact(probe: &str) {
    let (texts, counted) = round11(&[probe]);
    assert_eq!(texts, vec![round11_oracle(probe)], "{probe}: {counted:?}");
    assert_eq!(counted, vec![], "{probe}");
}

/// Assert `probe` alone counted `call` (a prefix) at least once.
fn round11_counts(probe: &str, call: &str) {
    let (texts, counted) = round11(&[probe]);
    assert!(times(&counted, call) >= 1, "{probe}: {texts:?} {counted:?}");
}

/// kiwi and Snow! Real Magic list a folder that is not there (`gameDir/kiwipacks`) from their
/// Mixin config plugins: JDK 25 answers `null` for a missing folder or a regular file, an empty
/// array for an empty folder (the filters are never called), and one entry without a filter,
/// whose order cannot matter. Round 10 counted every `list`/`listFiles`.
#[test]
fn round11_listings_without_an_order_to_choose_are_exact() {
    for probe in [
        "listMissing",
        "listMissingNames",
        "listRegularFile",
        "listEmpty",
        "listOne",
        "listOneDir",
    ] {
        round11_exact(probe);
    }
}

/// Two or more entries (`readdir` order is the file system's, which nothing specifies), any
/// entry under a filter (mod code decides), and the loader's own folders (the model knows them
/// only in part) stay counted.
#[test]
fn round11_listings_with_an_order_or_a_filter_count() {
    round11_counts("listTwo", "java/io/File#list");
    round11_counts("listOneFiltered", "java/io/File#listFiles");
    round11_counts("listConfig", "java/io/File#list");
}

/// Packet Fixer loads its `Properties` through a `Files.newInputStream` it never closes and
/// then saves through `Files.newOutputStream`. On JDK 25 an open reader changes nothing about a
/// later write-open, so the write is answered and the reader is retired (counted from then on).
/// So are the `FileInputStream`/`FileReader` shapes, `write(byte[])` through `OutputStream` on a
/// file stream (Packet Fixer's, counted before round 11), night-config's explicit
/// `WRITE, CREATE, TRUNCATE_EXISTING` options, and its same-folder `ATOMIC_MOVE` (a `rename`).
#[test]
fn round11_write_open_over_a_reader_and_atomic_saves_are_exact() {
    for probe in [
        "readerThenWriter",
        "readerThenStreams",
        "outputStreamWrite",
        "writerOptions",
        "atomicSibling",
        "readerThenWriteString",
    ] {
        round11_exact(probe);
    }
}

/// Still counted: the retired reader's own read (JDK 25 reads the new bytes from its old
/// position), a writer open over a writer, and an atomic move across folders (`EXDEV` is
/// possible there). Round 11b: a whole-file write under a reader (`readerThenWriteString`) is
/// answered, as a write-open is; see `round11b_whole_file_writes_over_a_leaked_reader_are_exact`.
#[test]
fn round11_retired_readers_and_other_holders_count() {
    round11_counts("readerAfterWriter", "java/io/FileInputStream#read");
    round11_counts("writerThenWriter", "java/io/FileOutputStream#<init>");
    round11_counts("atomicAcross", "java/nio/file/Files#move");
}

/// A reader left open at the end of an invocation (rule 5) holds its file as a reader only: a
/// later write-open is answered (round 10 had made the file unknown), and a later whole-file
/// read is still counted, since the reader is still open.
#[test]
fn round11_reader_left_open_across_invocations() {
    let (texts, counted) = round11(&["leaveReaderOpen", "writeAfterLeftOpen"]);
    assert_eq!(
        texts,
        vec![
            round11_oracle("leaveReaderOpen"),
            round11_oracle("writeAfterLeftOpen")
        ],
        "{counted:?}"
    );
    assert_eq!(counted, vec![]);
    let (texts, counted) = round11(&["leaveReaderOpen", "readAfterLeftOpen"]);
    assert!(
        times(&counted, "java/nio/file/Files#readString") >= 1,
        "{texts:?} {counted:?}"
    );
}

const ROUND11B: &str = include_str!("fixtures/file-streams-honesty/demo/Round11b.java");
const ROUND11B_ORACLE: &str = include_str!("fixtures/file-streams-honesty/java25-round11b.txt");
const ROUND11B_GSON: &str = include_str!("fixtures/file-streams-honesty/demo/Round11bGson.java");

/// Signature-only copies of the gson-2.14.0 members `Round11bGson` calls. Only `demo/` goes
/// into the fixture jar, so every Gson call reaches the runtime's model.
const ROUND11B_GSON_STUBS: &[(&str, &str)] = &[
    (
        "com/google/gson/Gson.java",
        r#"package com.google.gson;
public class Gson {
    public Gson() {}
    public <T> T fromJson(java.io.Reader reader, Class<T> type) { return null; }
    public <T> T fromJson(java.io.Reader reader, com.google.gson.reflect.TypeToken<T> type) { return null; }
}
"#,
    ),
    (
        "com/google/gson/JsonElement.java",
        "package com.google.gson; public abstract class JsonElement {}",
    ),
    (
        "com/google/gson/JsonParser.java",
        r#"package com.google.gson;
public final class JsonParser {
    @Deprecated public JsonParser() {}
    public static JsonElement parseReader(java.io.Reader reader) { return null; }
    @Deprecated public JsonElement parse(java.io.Reader reader) { return null; }
}
"#,
    ),
    (
        "com/google/gson/reflect/TypeToken.java",
        "package com.google.gson.reflect; public class TypeToken<T> { protected TypeToken() {} }",
    ),
];

/// Fileio round 11b (`Round11b.java`, `Round11bGson.java`): as [`round11`], for `class`.
fn round11b(class: &str, ticks: &[&str]) -> (Vec<String>, Vec<(String, usize)>) {
    let mut sources = vec![
        ("demo/Round11b.java", ROUND11B),
        ("demo/Round11bGson.java", ROUND11B_GSON),
    ];
    sources.extend_from_slice(ROUND11B_GSON_STUBS);
    let f = javac_fixture::Fixture::build("file-streams-honesty-11b", &sources);
    let mut host = f.jar.seed_host(StdHost::new());
    let texts = ticks
        .iter()
        .map(|name| {
            match f.jar.invoke_method_with_args(
                class,
                name,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            ) {
                Ok(value) => text(value),
                Err(error) => format!("refused: {error}"),
            }
        })
        .collect();
    (texts, host.unknown_host_calls())
}

/// JDK 25's answer for `name` (java25-round11b.txt).
fn round11b_oracle(name: &str) -> &'static str {
    ROUND11B_ORACLE
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no oracle line for {name}"))
}

/// Assert `demo.Round11b`'s `ticks`, in a row on one host, answer JDK 25's texts with nothing
/// counted.
fn round11b_exact(ticks: &[&str]) {
    let (texts, counted) = round11b("demo/Round11b", ticks);
    let oracle: Vec<&str> = ticks.iter().map(|tick| round11b_oracle(tick)).collect();
    assert_eq!(texts, oracle, "{ticks:?}: {counted:?}");
    assert_eq!(counted, vec![], "{ticks:?}");
}

/// Assert `probe` of `class` alone counted `call` (a prefix) at least once.
fn round11b_counts(class: &str, probe: &str, call: &str) {
    let (texts, counted) = round11b(class, &[probe]);
    assert!(times(&counted, call) >= 1, "{probe}: {texts:?} {counted:?}");
}

/// B1: a write-open over a `FileReader` retires the reader. Gson's `fromJson(Reader, ..)` (both
/// overloads) and `JsonParser`'s `parseReader`/`parse(Reader)` are no `java.io` members, so the
/// file gate never sees them: they ask `Runtime::io_reader_text`, which refuses a retired
/// reader, and count the read. Round 11 gave the pre-write `{"v":1}` with nothing counted where
/// JDK 25 reads `{"v":2}`. The control (no write-open) stays exact.
#[test]
fn round11b_gson_and_json_parser_count_a_retired_reader() {
    let (texts, counted) = round11b("demo/Round11bGson", &["open"]);
    assert_eq!(texts, vec!["1"], "{counted:?}");
    assert_eq!(counted, vec![]);
    for (probe, call) in [
        (
            "fromJsonClass",
            "com/google/gson/Gson#fromJson(Ljava/io/Reader;Ljava/lang/Class;)",
        ),
        (
            "fromJsonToken",
            "com/google/gson/Gson#fromJson(Ljava/io/Reader;Lcom/google/gson/reflect/TypeToken;)",
        ),
        (
            "parseReader",
            "com/google/gson/JsonParser#parseReader(Ljava/io/Reader;)",
        ),
        (
            "parseInstance",
            "com/google/gson/JsonParser#parse(Ljava/io/Reader;)",
        ),
    ] {
        let (texts, counted) = round11b("demo/Round11bGson", &[probe]);
        assert!(times(&counted, call) >= 1, "{probe}: {texts:?} {counted:?}");
        assert!(
            !["1", "{v=1}", "{\"v\":1}"].contains(&texts[0].as_str()),
            "{probe} read the retired reader's old text: {texts:?}"
        );
    }
}

/// B2 and NB5: a null array written to a raw file stream is counted. JDK 25's NPE is the JVM's
/// helpful one, naming the parameter (`"b"`, or `"bs"` for `ChannelOutputStream`'s range
/// write), which the model does not build; round 11 threw a bare NPE with nothing counted.
#[test]
fn round11b_null_array_writes_to_file_streams_count() {
    round11b_counts(
        "demo/Round11b",
        "nullWriteChannel",
        "java/io/OutputStream#write([B)V",
    );
    round11b_counts(
        "demo/Round11b",
        "nullWritePlain",
        "java/io/FileOutputStream#write([B)V",
    );
    round11b_counts(
        "demo/Round11b",
        "nullWriteRange",
        "java/io/OutputStream#write([BII)V",
    );
}

/// NB2: a write-open its options refuse (`READ`) retires nothing; the reader goes on reading
/// exactly. NB3: `close` of a retired reader (and of the wrapper over one) is answered and sets
/// no epoch, so the whole-file read after it is answered too.
#[test]
fn round11b_refused_open_and_retired_close_are_exact() {
    round11b_exact(&["refusedOpenKeepsReader"]);
    round11b_exact(&["closeRetiredReader"]);
}

/// NB4: an atomic move across folders is counted whatever its target is (`rename(2)` fails
/// with `EXDEV` across file systems before it looks at the target).
#[test]
fn round11b_atomic_move_across_folders_onto_a_missing_target_counts() {
    round11b_counts(
        "demo/Round11b",
        "atomicAcrossMissing",
        "java/nio/file/Files#move",
    );
}

/// NB1: a writer an earlier invocation opened and closed holds nothing in a later one. Its
/// `io_paths` row outlives the invocation; `io_closed` does not. The later invocation's
/// write-open over a file only its own reader holds is answered.
#[test]
fn round11b_closed_writer_from_an_earlier_invocation_holds_nothing() {
    round11b_exact(&["closedWriter", "readerThenWriterAfterClosedWriter"]);
}

/// ferrite-core saves its config with `Files.write(Path, Iterable, ..)`. JDK 25 writes each
/// element's `String.valueOf` and `\n` through a UTF-8 encoder, after the default
/// create-or-truncate open: exact, and the reads after it are answered (round 4 counted the
/// write, which set the epoch and refused every later plugin's config read).
#[test]
fn round11b_files_write_lines_is_exact() {
    for probe in ["writeLines", "writeLinesCharset", "writeLinesEmpty"] {
        round11b_exact(&[probe]);
    }
}

/// ferrite-core's config save: `props.load(Files.newInputStream(p))`, whose stream is never
/// closed, then `Files.write(p, lines)`. A whole-file write is an open, so the file gate's rule 4
/// lets it go ahead over a file only readers hold (`Runtime::io_write_open`), as `writeString`
/// too. A whole-file write JDK 25 refuses before it opens the file (`READ`) leaves the reader
/// exact. Before, both writes were counted and set the epoch, and every later config read of
/// the pack (lithium's) was counted.
#[test]
fn round11b_whole_file_writes_over_a_leaked_reader_are_exact() {
    for probe in [
        "writeLinesOverLeakedReader",
        "writeStringOverLeakedReader",
        "refusedWriteKeepsReader",
    ] {
        round11b_exact(&[probe]);
    }
}

/// The reader a whole-file write went past retires: its next read is counted, never its old
/// text's next byte (JDK 25 reads the new file).
#[test]
fn round11b_reader_after_a_whole_file_write_counts() {
    round11b_counts(
        "demo/Round11b",
        "readerAfterWholeWrite",
        "java/io/FileInputStream#read",
    );
}

/// Still counted: an element that is not a `String` (a `StringBuilder`, an enum constant in a
/// raw list: JDK 25 throws `ClassCastException`), another charset, an
/// `APPEND` (`open_options`: the write happens unseen).
#[test]
fn round11b_files_write_lines_off_the_model_count() {
    let write = "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;";
    for probe in [
        "writeLinesBuilder",
        "writeLinesEnum",
        "writeLinesLatin",
        "writeLinesAppend",
    ] {
        round11b_counts("demo/Round11b", probe, write);
    }
}

/// Round 11c: `Files.write(Path, Iterable, ..)` answers exactly every JDK list of
/// `FILES_WRITE_LINE_SOURCES` (`LinkedList`, `Arrays.asList`, `singletonList`, `List.of` with
/// three elements, `emptyList`), one after another over one file.
#[test]
fn round11c_files_write_listed_lists_are_exact() {
    round11b_exact(&["listKinds"]);
}

/// Round 11c (B1): any other `Iterable` is counted, never iterated. Round 11b wrote every
/// collection row with its own values: a wrapper over `Set.of` and `ConcurrentHashMap` key sets
/// in insertion order (JDK 25: the hash table's order), an `IdentityHashMap` key set in
/// insertion order (JDK 25: identity hashes, which differ run to run). A stale `subList` is counted too (JDK 25
/// refuses `READ` before it iterates).
#[test]
fn round11c_files_write_other_iterables_count() {
    let write = "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;";
    for probe in [
        "wrappedSetOf",
        "synchronizedSetOf",
        "newKeySet",
        "mapKeySet",
        "identitySet",
        "staleSubList",
    ] {
        round11b_counts("demo/Round11b", probe, write);
    }
}
