//! The bytes a writer puts into a sink: `OutputStreamWriter`, `BufferedWriter`, `PrintWriter` and
//! `PrintStream` over a `ByteArrayOutputStream` or a file, `Files.newBufferedWriter`,
//! `String.getBytes`, for every charset the model encodes (`UTF-8`, `UTF-16` with its byte-order
//! mark, `UTF-16BE`, `UTF-16LE`, `US-ASCII`, `ISO-8859-1`), by `Charset` and by name.
//!
//! `fixtures/utf16_writer_bom/` holds the probe, its raw JDK 25 output (`java25.txt`, one line
//! per row) and its README. A row is one route, one charset and one text; its line is the hex of
//! the bytes the sink holds. The test runs every row in the runtime and holds it to this: a row
//! answers exactly the JDK's line or it is counted as an unknown host call, never anything else
//! (`answered.txt` lists the rows that are answered, so a row that stops being answered, or
//! starts to be, is a decision someone makes in this file's diff).
//!
//! Before the fix `new OutputStreamWriter(new ByteArrayOutputStream(), UTF_16)` wrote the one
//! byte `41` for "A" where Java writes `FE FF 00 41`, and 489 of its 1130 rows were silently
//! wrong: the charset name routes took every name for UTF-8, a `ByteArrayOutputStream` always
//! answered its text as UTF-8 whatever the writer's charset, a writer's unflushed text was read
//! as written, `append(char)` wrote the number, `write(int)` of a surrogate half wrote U+FFFD.

//! The second review of the writer family (the `FIX_*` blocks of the probe, 1078 rows from row 1643)
//! found what the first version of this test did not reach: at `d14f2795f`, with this oracle, 703
//! of those 1078 rows were answered silently wrong (an empty `Files.write(path, lines)`, raw bytes
//! lost around a writer over a file stream, readers decoding every file as UTF-8, a deleted file
//! come back, a missing parent directory created, a `null` stream accepted) and 48 more were
//! counted that are answered now. The tests at the end hold each shape to the JDK's line or to
//! being counted.
//!
//! The third review (1872 rows from row 2721, the `R3_ROUTES`, `LINE_ROUTES` and `CS_ROUTES` blocks
//! of the probe) was closed by narrowing. Measured on the 4592 rows of this oracle: the code of
//! `a8971390a` (before this round) answered 789 of the 1872 rows of that block silently wrong; now
//! none of the 4592 is silently wrong: 1785 rows are answered (535 of them in
//! this block) and 2807 are counted. The policy is in the README: a path with a `..` or last `.`
//! segment or a missing parent, a path another writer has open, reader constructors without an oracle row, and
//! mixed raw and reader reads are counted, not modelled.
//!
//! The fourth review (122 rows from row 4592, the probe's `R4_ROUTES`) found silent answers in what the
//! third round had left to the file-system model: a reader built over a stream already read, `Files.create*`,
//! `copy`, `move` and `delete` over files, directories, dot segments and paths below a file, the message of a
//! missing file, a write to a closed `Files.newOutputStream` stream, `Reader.skip`, `System.getProperty`, and a
//! counted read that made a `read() != -1` loop spin. It was closed by narrowing again. Measured on the 4714
//! rows of this oracle: none is answered silently wrong, 1833 are answered (48 of them in the new block) and
//! 2881 are counted. The same rows against the code of `8f767ec4c` (before this round) are in the README.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
use javac_fixture::Fixture;
use std::collections::HashSet;

const PROBE: &str = include_str!("fixtures/utf16_writer_bom/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/utf16_writer_bom/java25.txt");
const ANSWERED: &str = include_str!("fixtures/utf16_writer_bom/answered.txt");

struct Runner {
    fixture: Fixture,
    host: StdHost,
}

impl Runner {
    fn new(name: &str) -> Self {
        Self::with_host(name, oracle_launch())
    }

    fn with_host(name: &str, host: StdHost) -> Self {
        let fixture = Fixture::build(name, &[("demo/Probe.java", PROBE)]);
        let host = fixture.jar.seed_host(host);
        Self { fixture, host }
    }

    /// Row `index`: the runtime's line and how many unknown host calls it counted. A row that
    /// uses the opaque result of a counted call ends in an error (`ERR ...`) and is counted.
    fn row(&mut self, index: usize) -> (String, usize) {
        let before = self.host.unknown_host_call_count();
        let result = self.fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "row",
            "(I)Ljava/lang/String;",
            None,
            &[Value::Int(index as i32)],
            &mut self.host,
        );
        let line = match result {
            Ok(Value::Ref(Some(line))) => line,
            Ok(other) => panic!("row {index} did not return a string: {other:?}"),
            Err(error) => format!("ERR {error}"),
        };
        (line, self.host.unknown_host_call_count() - before)
    }

    fn key_row(&mut self, key: &str) -> (String, usize) {
        let index = ORACLE
            .lines()
            .position(|line| line.split_once('=').is_some_and(|(row, _)| row == key))
            .unwrap_or_else(|| panic!("no row {key}"));
        self.row(index)
    }
}

/// The launch the oracle rows were recorded under: the declared separators, the fixture file
/// system, and the values `Probe` reads that only a launch can give.
fn oracle_launch() -> StdHost {
    StdHost::new()
        .with_declared_launch()
        .with_sandbox_paths()
        .with_property("java.version", "25.0.5.1")
        .with_property("java.io.tmpdir", "/tmp")
        .with_property("file.encoding", "UTF-8")
        .with_property("os.name", "Linux")
}

fn answered() -> HashSet<&'static str> {
    ANSWERED.lines().collect()
}

/// Every `slices`-th row from `slice` is exactly the JDK's line or counted, and is counted
/// unless `answered.txt` lists it.
fn check_slice(slice: usize, slices: usize) {
    let answered = answered();
    let mut runner = Runner::new(&format!("utf16-writer-bom-{slice}"));
    let lines = ORACLE.lines().collect::<Vec<_>>();
    let mut wrong = Vec::new();
    for (index, oracle) in lines
        .iter()
        .enumerate()
        .filter(|(i, _)| i % slices == slice)
    {
        let key = oracle.split_once('=').unwrap().0;
        let (line, counted) = runner.row(index);
        if counted == 0 {
            if line != *oracle {
                wrong.push(format!(
                    "SILENTLY WRONG {key}\n   java: {oracle}\n  decaf: {line}"
                ));
            } else if !answered.contains(key) {
                wrong.push(format!("answered, but not in answered.txt: {key}"));
            }
        } else if answered.contains(key) {
            wrong.push(format!("in answered.txt, but counted {counted}: {key}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Not a check: `U1_DUMP=<file> cargo test -p horizon-native-java --test fixture_utf16_writer_bom
/// dump_rows -- --ignored` writes `key|counted|line` for every row, which is how `answered.txt` is
/// regenerated (the rows with no count whose line is the JDK's) and how a row is looked at;
/// `U1_ONLY=<text>` runs only the rows whose key contains the text.
#[test]
#[ignore = "writes the runtime's line and count for every row to $U1_DUMP"]
fn dump_rows() {
    let Ok(target) = std::env::var("U1_DUMP") else {
        return;
    };
    let mut runner = Runner::new("utf16-writer-bom-dump");
    let mut out = String::new();
    // `U1_ONLY=text` runs only the rows whose key contains it (rows share one runtime, so a row
    // can depend on the ones before it: run the pair together).
    let only = std::env::var("U1_ONLY").unwrap_or_default();
    for (index, oracle) in ORACLE.lines().enumerate() {
        let key = oracle.split_once('=').unwrap().0;
        if !key.contains(&only) {
            continue;
        }
        let before = runner.host.unknown_host_calls();
        let (line, counted) = runner.row(index);
        let exact = counted == 0 && line == oracle;
        // The calls this row counted, by name (the host keeps a running table).
        let after = runner.host.unknown_host_calls();
        let calls = after
            .iter()
            .filter(|call| !before.contains(call))
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!("{key}\t{counted}\t{exact}\t{line}\t{calls}\n"));
    }
    std::fs::write(target, out).unwrap();
}

#[test]
fn rows_slice_0_answer_the_jdk_line_or_are_counted() {
    check_slice(0, 4);
}

#[test]
fn rows_slice_1_answer_the_jdk_line_or_are_counted() {
    check_slice(1, 4);
}

#[test]
fn rows_slice_2_answer_the_jdk_line_or_are_counted() {
    check_slice(2, 4);
}

#[test]
fn rows_slice_3_answer_the_jdk_line_or_are_counted() {
    check_slice(3, 4);
}

#[test]
fn every_listed_row_exists_and_the_oracle_has_no_duplicates() {
    let keys = ORACLE
        .lines()
        .map(|line| line.split_once('=').unwrap().0)
        .collect::<Vec<_>>();
    let unique = keys.iter().collect::<HashSet<_>>();
    assert_eq!(unique.len(), keys.len());
    for key in answered() {
        assert!(unique.contains(&key), "answered.txt names no row: {key}");
    }
}

#[test]
fn a_utf16_writer_over_a_byte_array_writes_the_byte_order_mark_once() {
    let mut runner = Runner::new("utf16-writer-bom-headline");
    // The reported case: "A" through `OutputStreamWriter(ByteArrayOutputStream, UTF_16)`.
    assert_eq!(
        runner.key_row("bos.osw.cs|UTF-16|ascii"),
        ("bos.osw.cs|UTF-16|ascii=feff0041".to_owned(), 0)
    );
    // By charset name, through a `BufferedWriter`, a `PrintWriter` and a `PrintStream`.
    for (row, line) in [
        ("bos.osw.name|UTF-16|bmp", "feff00e94e2d"),
        ("bos.buf|UTF-16|emoji", "feffd83dde00"),
        ("bos.pw.cs|UTF-16|ascii", "feff0041"),
        ("bos.ps.name|UTF-16|bmp", "feff00e94e2d"),
        // The mark comes with the first unit written: once per writer, never for no text.
        ("bos.osw.multi|UTF-16|bmp", "feff00e94e2d00e94e2d005a"),
        ("bos.osw.cs|UTF-16|empty", "-"),
        ("str.getbytes.cs|UTF-16|empty", "-"),
        ("file.writestring|UTF-16|empty", "-"),
        // Big-endian without a mark, little-endian without a mark.
        ("bos.osw.cs|UTF-16BE|ascii", "0041"),
        ("bos.osw.name|UTF-16LE|ascii", "4100"),
    ] {
        let (result, counted) = runner.key_row(row);
        assert_eq!(result, format!("{row}={line}"));
        assert_eq!(counted, 0, "{row}");
    }
}

#[test]
fn the_same_writer_over_a_file_is_the_same_bytes() {
    let mut runner = Runner::new("utf16-writer-bom-file");
    for (row, line) in [
        ("file.osw.nio.cs|UTF-16|ascii", "feff0041"),
        ("file.osw.name|UTF-16|bmp", "feff00e94e2d"),
        ("file.ps.fos|UTF-16|emoji", "feffd83dde00"),
        ("file.pw.name|UTF-16LE|bmp", "e9002d4e"),
        ("file.bw.nio|UTF-16|ascii", "feff0041"),
    ] {
        let (result, counted) = runner.key_row(row);
        assert_eq!(result, format!("{row}={line}"));
        assert_eq!(counted, 0, "{row}");
    }
}

#[test]
fn rows_that_cannot_be_shown_exact_stay_counted() {
    let mut runner = Runner::new("utf16-writer-bom-counted");
    for row in [
        // A character the charset cannot encode: Java writes a replacement byte.
        "bos.osw.cs|US-ASCII|bmp",
        "bos.osw.cs|ISO-8859-1|emoji",
        // A lone surrogate is text the model cannot hold.
        "bos.osw.cs|UTF-16|lone",
        "bos.osw.int|UTF-8|emoji",
        "bos.osw.append|UTF-8|emoji",
        // Text a writer still holds back: nothing reaches the stream before a flush.
        "bos.osw.unflushed|UTF-8|bmp",
        "bos.osw.unflushed|UTF-16|ascii",
        "bos.size.unflushed|UTF-8|ascii",
        "bos.osw.innerflush|UTF-8|bmp",
        "bos.pw.noflush|UTF-16|bmp",
        // More text than the encoder is sure to hold back (512 bytes for a run of small writes).
        "bos.osw.big|UTF-8|bmp",
        "file.osw.big|UTF-16|bmp",
        // Two writers, each with its own buffer and byte-order mark, over one stream.
        "bos.osw.twowriters|UTF-8|bmp",
        "bos.osw.twowriters|UTF-16|bmp",
        // Raw bytes written around the writers.
        "bos.raw.int|UTF-8|bmp",
        "bos.raw.mixed|UTF-8|bmp",
        "bos.ps.writebytes|UTF-16|bmp",
        // The stream's other readers, and bytes that decode to other text.
        "bos.tostring.cs|UTF-8|ascii",
        "bos.tostring.name|UTF-16|bmp",
        "bos.tostring|UTF-16|ascii",
        "bos.osw.reuse|UTF-8|bmp",
        // A charset the model does not encode, and a name it does not know.
        "bos.osw.other.name|UTF-8|bmp",
        "bos.osw.utf32|UTF-16|bmp",
        // A closed PrintWriter and PrintStream swallow the error into checkError.
        "bos.pw.afterclose|UTF-8|bmp",
        "bos.ps.afterclose|UTF-16|bmp",
    ] {
        let (_, counted) = runner.key_row(row);
        assert!(counted > 0, "{row} was answered");
    }
}

#[test]
fn rows_that_were_silently_wrong_are_answered_now() {
    let mut runner = Runner::new("utf16-writer-bom-fixed");
    for (row, line) in [
        // `append(char)` wrote the number, `append(csq, start, end)` the whole sequence.
        ("bos.osw.append|UTF-8|bmp", "c3a9e4b8ad5ac3a9"),
        // `print(char[])` wrote nothing.
        (
            "bos.pw.kinds|UTF-8|bmp",
            "5a3635747275657172c3a9e4b8ad312e35370a",
        ),
        // `write(int)` takes the low 16 bits as one unit.
        ("bos.osw.intbig|UTF-8|bmp", "ef988041"),
        // Writes after close: the encoder's own message, and a `StringWriter` stays open.
        (
            "bos.osw.writeafterclose|UTF-8|bmp",
            "c3a9e4b8ad Stream closed",
        ),
        ("sw.close.write|UTF-8|bmp", "00e9 4e2d 005a"),
    ] {
        let (result, counted) = runner.key_row(row);
        assert_eq!(result, format!("{row}={line}"));
        assert_eq!(counted, 0, "{row}");
    }
}

impl Runner {
    /// Every row of `keys` answers exactly the JDK's line and counts nothing.
    fn assert_exact(&mut self, keys: &[&str]) {
        for key in keys {
            let oracle = ORACLE
                .lines()
                .find(|line| line.starts_with(&format!("{key}=")))
                .unwrap_or_else(|| panic!("no row {key}"));
            let (line, counted) = self.key_row(key);
            assert_eq!(line, oracle, "{key}");
            assert_eq!(counted, 0, "{key} counted");
        }
    }

    /// Every row of `keys` is counted as an unknown host call.
    fn assert_counted(&mut self, keys: &[&str]) {
        for key in keys {
            let (_, counted) = self.key_row(key);
            assert!(counted > 0, "{key} was answered");
        }
    }
}

#[test]
fn autoflush_and_check_error_over_a_file_are_counted_while_the_writer_is_open() {
    let mut runner = Runner::new("utf16-writer-bom-autoflush");
    // The oracle rows read the file back while the writer still holds it open. The runtime
    // keeps one text per file and Java one position per writer, so every call on a path with
    // a writer open on it is counted until the writer is closed (review 3, finding 2).
    runner.assert_counted(&[
        "file.pw.autoflush.fos|UTF-8|bmp",
        "file.pw.checkerror|UTF-16|bmp",
        "file.pw.autoflush.fos|UTF-16|emoji",
        "file.pw.autoflush.fw|UTF-8|bmp",
        "file.pw.autoflush.fw|UTF-16LE|emoji",
        "file.pw.printf.autoflush|UTF-16|bmp",
        "file.pw.checkerror|UTF-8|emoji",
        "file.pw.noautoflush|UTF-8|bmp",
        "file.pw.noautoflush|UTF-16|emoji",
    ]);
}

#[test]
fn an_append_writes_its_own_byte_order_mark_after_the_bytes_the_file_holds() {
    let mut runner = Runner::new("utf16-writer-bom-append");
    for (row, line) in [
        // One mark per open: `feff0061feff0062`, where the runtime wrote one.
        (
            "file.ws.append.twice|UTF-16|bmp",
            "12 feff00e94e2dfeff00e94e2d",
        ),
        (
            "file.fw.cs.append.twice|UTF-16|bmp",
            "12 feff00e94e2dfeff00e94e2d",
        ),
        // The bytes already in the file keep their charset: the new text is encoded alone.
        ("file.ws.append.u8|UTF-16|bmp", "feff00e94e2dc3a9"),
        ("file.ws.append.cs.after.u8|UTF-16|bmp", "c3a9feff00e94e2d"),
        ("file.fw.append.default|UTF-16|bmp", "feff00e94e2dc3a9"),
        // `FileWriter(file, charset, true)` appended nothing before: it truncated.
        (
            "file.fw.cs.append.twice|UTF-8|bmp",
            "10 c3a9e4b8adc3a9e4b8ad",
        ),
        ("file.fw.cs.append.pre|UTF-8|bmp", "6 41c3a9e4b8ad"),
        ("file.fw.cs.append.pre|UTF-16|bmp", "7 41feff00e94e2d"),
    ] {
        let (result, counted) = runner.key_row(row);
        assert_eq!(result, format!("{row}={line}"));
        assert_eq!(counted, 0, "{row}");
    }
    runner.assert_exact(&[
        "file.fw.cs.append.str|UTF-16LE|emoji",
        // `append = false` truncates, as the constructors without the flag do.
        "file.fw.cs.append.false|UTF-8|bmp",
        "file.fw.cs.append.false|UTF-16|emoji",
    ]);
    // Several `Files.newBufferedWriter` options, and an overwrite in place, stay counted.
    runner.assert_counted(&[
        "file.bw.nio.append.twice|UTF-8|bmp",
        "file.bw.nio.write.create|UTF-8|bmp",
    ]);
}

#[test]
fn a_writer_over_a_stream_the_runtime_does_not_model_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-unmodelled-streams");
    // `BufferedWriter(OutputStreamWriter(BufferedOutputStream(FileOutputStream)))` wrote
    // nothing into the file and counted nothing.
    runner.assert_counted(&[
        "file.bw.bos.fos|UTF-8|bmp",
        "file.bw.bos.close|UTF-16|bmp",
        "file.dos.osw|UTF-8|bmp",
        "file.pw.bos|UTF-8|bmp",
        "file.ps.bos|UTF-16|bmp",
        "bos.filter.osw|UTF-8|bmp",
        "bos.gzip.osw|UTF-8|bmp",
        "bos.anon.osw|UTF-16|bmp",
    ]);
}

#[test]
fn closing_a_writer_closes_what_it_wraps() {
    let mut runner = Runner::new("utf16-writer-bom-closed-chain");
    for (row, line) in [
        (
            "bos.osw.innerwrite|UTF-16|bmp",
            "feff00e94e2d Stream closed",
        ),
        ("file.osw.fosclose|UTF-8|bmp", "Stream Closed c3a9e4b8ad"),
        ("file.fw.innerwrite|UTF-8|bmp", "Stream closed c3a9e4b8ad"),
        ("file.pw.innerwrite|UTF-8|bmp", "Stream closed c3a9e4b8ad"),
    ] {
        let (result, counted) = runner.key_row(row);
        assert_eq!(result, format!("{row}={line}"));
        assert_eq!(counted, 0, "{row}");
    }
    runner.assert_exact(&[
        "bos.osw.innerflush.after|UTF-8|emoji",
        // A `StringWriter` is not closed by what wraps it.
        "sw.pw.innerwrite|UTF-8|bmp",
        // A `PrintWriter` over `Files.newOutputStream`'s stream, flushed before the stream closes.
        "file.nio.pw.flush.close|UTF-16|bmp",
    ]);
    // An inner writer closed on its own under an outer one that holds text (or is used again),
    // and an inner flush under an outer writer that holds text: the outer buffer is not the
    // inner one's.
    runner.assert_counted(&[
        "bos.osw.outerafterinner|UTF-8|bmp",
        "file.bw.fw.innerflush|UTF-8|bmp",
        // The stream closed under a `PrintWriter` that still holds its text: the file is empty.
        "file.nio.pw.noflush.close|UTF-8|bmp",
    ]);
}

#[test]
fn a_file_a_writer_has_spilled_into_is_counted_for_its_length() {
    let mut runner = Runner::new("utf16-writer-bom-spill");
    runner.assert_counted(&[
        "file.fw.length.big|UTF-8|bmp",
        "file.bw.length.big|UTF-8|bmp",
        "file.pw.length.big|UTF-16|bmp",
        // Read back while the writer is still open.
        "file.fw.lines.unflushed|UTF-8|bmp",
    ]);
    runner.assert_exact(&[
        "file.fw.length.small|UTF-8|bmp",
        "file.fw.length.small|UTF-16|emoji",
        // `Files.lines` and `readAllLines` end a line at its terminator and start no empty one.
        "file.empty.lines|UTF-8|bmp",
        "file.lines.shapes|UTF-8|bmp",
    ]);
}

#[test]
fn lone_surrogates_that_reach_a_writer_through_strings_are_counted() {
    let mut runner = Runner::new("utf16-writer-bom-lone");
    runner.assert_counted(&[
        "bos.osw.valueof.lone|UTF-8|lone",
        "bos.osw.substring.lone|UTF-8|lone",
        "bos.ps.printobj.lone|UTF-8|lone",
        "bos.ps.printf.lone|UTF-16|lone",
        "bos.pw.valueof.lone|ISO-8859-1|lone",
        "file.bw.valueof.lone|UTF-16LE|lone",
        "bos.osw.builder.lone|UTF-8|lone",
        "bos.osw.newstring.lone|UTF-16|lone",
        "bos.osw.chartostring.lone|US-ASCII|lone",
        "bos.osw.concat.lone|UTF-8|lone",
        "bos.osw.array.lone|UTF-16LE|lone",
        "file.pw.printobj.lone|UTF-8|lone",
    ]);
}

#[test]
fn null_and_unknown_charsets_and_a_null_text_throw_or_are_counted() {
    let mut runner = Runner::new("utf16-writer-bom-arguments");
    runner.assert_exact(&[
        "bos.osw.nullname|UTF-8|bmp",
        "bos.osw.nullcs|UTF-8|bmp",
        "bos.ps.nullname|UTF-16|emoji",
        "bos.ps.nullcs|UTF-16|emoji",
        "bos.osw.nullwrite|UTF-8|bmp",
        "bos.bw.nullwrite|UTF-16|bmp",
        "bos.pw.nullwrite|UTF-8|emoji",
        // A closed encoder has no name.
        "bos.osw.getencoding.closed|UTF-16|bmp",
    ]);
    // A name the runtime cannot say is supported or not, and `PrintStream(String)`, which
    // truncates the file it opens.
    runner.assert_counted(&[
        "file.pw.badname|UTF-8|bmp",
        "file.ps.badname|UTF-8|bmp",
        "bos.osw.badname|UTF-8|bmp",
        "file.ps.string.truncate|UTF-8|bmp",
        "bos.osw.getencoding|UTF-8|bmp",
    ]);
}

#[test]
fn a_print_stream_loop_over_a_file_is_counted_while_the_stream_is_open() {
    let mut runner = Runner::new("utf16-writer-bom-print-loop");
    // 700 `println`s, the file read back after the loop while the stream is still open: counted
    // (review 3).
    runner.assert_counted(&[
        "file.ps.loop|UTF-8|bmp",
        "file.ps.loop|UTF-16|bmp",
        "file.ps.loop|UTF-16LE|emoji",
    ]);
}

// What the third review found (rows `np.*`, `fo.*`, `rdc.*`, `mix.*`, `pso.*`, `u8.*`, `rl.*`,
// `cs.*`, `prop.*` of the probe): the runtime answers only the shapes whose rows it holds exact
// and counts the neighbours it does not model.

#[test]
fn paths_with_dot_segments_or_a_missing_parent_are_counted_not_created() {
    let mut runner = Runner::new("utf16-writer-bom-paths");
    runner.assert_counted(&[
        "np.fw.dotdot|UTF-8|bmp",
        "np.fos.dotdot|UTF-8|bmp",
        "np.nio.write.dotdot|UTF-8|bmp",
        "np.cnf.dotdot|UTF-8|bmp",
        "np.mkdir.root|UTF-8|bmp",
        "np.fw.missing.then.parent|UTF-8|bmp",
    ]);
    // A plain name under a directory that exists stays exact.
    runner.assert_exact(&[
        "np.mkdir.again|UTF-8|bmp",
        "np.mkdirs.again|UTF-8|bmp",
        "np.cnf.new|UTF-8|bmp",
        "np.cnf.dir|UTF-8|bmp",
    ]);
}

#[test]
fn a_path_touched_while_a_writer_is_open_on_it_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-open-path");
    runner.assert_counted(&[
        "fo.fw.ws|UTF-8|bmp",
        "fo.fw.wbytes|UTF-8|bmp",
        "fo.fw.copy|UTF-8|bmp",
        "pso.osw.file|UTF-8|bmp",
        "pso.ps.file|UTF-8|bmp",
    ]);
}

#[test]
fn reader_constructors_answer_only_shapes_with_an_oracle_row() {
    let mut runner = Runner::new("utf16-writer-bom-readers");
    runner.assert_counted(&[
        "rdc.isr.bais.nope|UTF-8|bmp",
        "rdc.isr.bais.nullcs|UTF-8|bmp",
        "rdc.fr.nullstring|UTF-8|bmp",
        "rdc.fis.nullstring|UTF-8|bmp",
        "rdc.br.afterclose|UTF-8|bmp",
        "rdc.fr.afterclose|UTF-8|bmp",
        "rdc.fis.dir|UTF-8|bmp",
        "rdc.readstring.dir|UTF-8|bmp",
        "rdc.fr.dir|UTF-8|bmp",
        "mix.isr.fis|UTF-8|bmp",
        "mix.bis|UTF-8|bmp",
        "mix.fr.rewrite|UTF-8|bmp",
    ]);
    runner.assert_exact(&[
        "rdc.fr.missing|UTF-8|bmp",
        "rdc.fis.missing|UTF-8|bmp",
        "rdc.br.doubleclose|UTF-8|bmp",
        "mix.isr.only|UTF-8|bmp",
        "mix.bis.only|UTF-8|bmp",
        "sc.missing|UTF-8|bmp",
    ]);
}

#[test]
fn read_line_ends_a_line_at_a_lone_carriage_return() {
    let mut runner = Runner::new("utf16-writer-bom-readline");
    runner.assert_exact(&[
        "rl.fr|UTF-8|crcr",
        "rl.fr|UTF-8|cr_end",
        "rl.fr|UTF-8|lfcr",
        "rl.isr|UTF-8|crcr",
    ]);
}

#[test]
fn charset_names_java_has_are_not_called_unsupported() {
    let mut runner = Runner::new("utf16-writer-bom-charset-names");
    runner.assert_exact(&[
        "cs.forname|nope|ascii",
        "cs.forname|utf8|ascii",
        "prop.fileencoding|UTF-8|bmp",
    ]);
}

// What the second review of the writer family found (rows from `FIX_*` in the probe): each test
// holds the shapes the runtime answers to the JDK's line, and the neighbouring shapes it cannot
// answer to being counted.

#[test]
fn files_write_of_lines_stores_the_encoded_lines_and_counts_what_it_cannot_encode() {
    let mut runner = Runner::new("utf16-writer-bom-lines");
    // `Files.write(path, lines[, charset])` stored an empty file, so a later read answered empty
    // or 0 and `readAllBytes` answered no bytes.
    runner.assert_exact(&[
        "lines.write.cs|UTF-8|bmp",
        "lines.write.cs|UTF-8|emoji",
        "lines.write.cs|UTF-8|empty",
        // One byte-order mark for the whole file, not one per line.
        "lines.write.cs|UTF-16|bmp",
        "lines.write.cs|UTF-16|empty",
        "lines.write.cs|UTF-16LE|emoji",
        "lines.write.cs|UTF-16BE|bmp",
        "lines.write.cs|US-ASCII|ascii",
        "lines.write.cs|ISO-8859-1|ascii",
        "lines.write.default|UTF-8|bmp",
        "lines.write.array|UTF-16|emoji",
        // The file an earlier write left is truncated, an empty line is one separator and no
        // line is no byte.
        "lines.write.truncate|UTF-8|bmp",
        "lines.write.emptyline|UTF-16|bmp",
        "lines.write.emptylist|UTF-8|bmp",
        // The file then reads back: `readAllLines`, `readString`, `readAllBytes`, the returned path.
        "lines.write.readback|UTF-8|bmp",
        "lines.write.readback|UTF-8|emoji",
    ]);
    // A character the charset cannot encode throws `UnmappableCharacterException` in Java, after
    // the lines before it reached the file; lines that are not a list of strings, a `null` line
    // (`NullPointerException`, the file half written) and the options that append are not modelled.
    runner.assert_counted(&[
        "lines.write.cs|US-ASCII|bmp",
        "lines.write.cs|US-ASCII|emoji",
        "lines.write.cs|ISO-8859-1|bmp",
        "lines.write.cs|ISO-8859-1|emoji",
        "lines.write.set|UTF-8|bmp",
        "lines.write.sb|UTF-8|bmp",
        "lines.write.null|UTF-8|bmp",
        "lines.write.append|UTF-8|bmp",
    ]);
}

#[test]
fn raw_bytes_around_a_writer_over_a_file_stream_are_counted() {
    let mut runner = Runner::new("utf16-writer-bom-raw");
    // The byte-order-mark idiom wrote `efbbbf` and lost it; `write(65)` before or after the
    // writer, a byte array, text held back while bytes went around it, a `PrintWriter` over the
    // stream: each landed at the wrong offset, silently.
    runner.assert_counted(&[
        "fos.bom.osw|UTF-8|bmp",
        "nio.bom.osw|UTF-8|bmp",
        "fos.byte.osw|UTF-8|bmp",
        "fos.bytes.osw|UTF-8|bmp",
        "fos.osw.then.byte|UTF-8|bmp",
        "nio.osw.then.byte|UTF-8|bmp",
        "fos.pw.then.byte|UTF-8|bmp",
        "fos.pw.osw.then.byte|UTF-16|bmp",
        "fos.osw.unflushed.bytes|UTF-8|bmp",
    ]);
    // A writer alone over the stream, and raw bytes alone, stay exact.
    runner.assert_exact(&[
        "fos.osw.single|UTF-8|bmp",
        "fos.osw.single|UTF-16|emoji",
        "fos.raw.only|UTF-8|bmp",
    ]);
}

#[test]
fn two_writers_over_one_file_stream_are_counted() {
    let mut runner = Runner::new("utf16-writer-bom-two");
    // Each writer has its own encoder and byte-order mark and flushes on its own: the second
    // `UTF-16` mark was missing, and writers that flushed in another order than they wrote landed
    // in the wrong order.
    runner.assert_counted(&[
        "fos.two.osw.bom|UTF-16|bmp",
        "fos.two.osw.bom|UTF-8|bmp",
        "fos.two.osw.order|UTF-8|bmp",
        "fos.two.osw.closeorder|UTF-8|bmp",
        "fos.two.ps|UTF-16|bmp",
        "nio.two.osw|UTF-16|bmp",
        "fos.two.pw|UTF-8|bmp",
        "fos.ps.osw.mix|UTF-8|bmp",
    ]);
    // Two writers on one file, each opened by its own constructor.
    runner.assert_counted(&[
        "fw.two.trunc|UTF-8|bmp",
        "fw.two.offset|UTF-8|bmp",
        "fw.two.pw|UTF-8|bmp",
    ]);
    // One after the other is two writers one at a time.
    runner.assert_exact(&["fw.one.ok|UTF-8|bmp", "fw.one.ok|UTF-16|emoji"]);
}

#[test]
fn readers_decode_the_bytes_of_a_file_in_their_charset() {
    let mut runner = Runner::new("utf16-writer-bom-readers");
    // `Files.write(path, bytes)` then `InputStreamReader(FileInputStream, UTF_16)` read U+FFFD and
    // NULs; the ISO-8859-1 read of bytes above 0x7f read U+FFFD.
    runner.assert_exact(&[
        "rd.isr.fis|UTF-16|bmp",
        "rd.isr.fis|UTF-16LE|bmp",
        "rd.isr.fis|UTF-16BE|ascii",
        "rd.isr.fis|ISO-8859-1|bmp",
        "rd.isr.fis|US-ASCII|bmp",
        "rd.isr.name|UTF-16|bmp",
        "rd.filereader|UTF-16|bmp",
        "rd.filereader|ISO-8859-1|empty",
        "rd.raw.even|UTF-16|raw",
        "rd.raw.even|UTF-16LE|raw",
        "rd.raw.even|ISO-8859-1|raw",
        "rd.raw.even|US-ASCII|raw",
        "rd.raw.even.fr|UTF-16BE|raw",
        // A byte-order mark is dropped by `UTF-16` and kept by the other two.
        "rd.raw.bebom|UTF-16|raw",
        "rd.raw.bebom|UTF-16BE|raw",
        "rd.raw.lebom|UTF-16|raw",
        "rd.raw.lebom|UTF-16LE|raw",
        "rd.raw.bomonly|UTF-16|raw",
        "rd.raw.pair|UTF-16LE|raw",
        "rd.raw.odd|ISO-8859-1|raw",
        "rd.raw.odd|US-ASCII|raw",
        "rd.raw.empty|UTF-16|raw",
    ]);
    // Input that Java's decoder replaces (an odd byte, a lone surrogate, a malformed UTF-8
    // sequence) is counted, as is a reader the model does not decode in that charset.
    runner.assert_counted(&[
        "rd.raw.odd|UTF-16|raw",
        "rd.raw.odd|UTF-16LE|raw",
        "rd.raw.odd|UTF-8|raw",
        "rd.raw.lonehigh|UTF-16|raw",
        "rd.raw.pair|UTF-8|raw",
        // `read()` of a supplementary character is two reads, and the text cannot be left holding
        // the low surrogate: it returned the high one and dropped the other.
        "rd.raw.pair|UTF-16|raw",
        "rd.isr.fis|UTF-16|emoji",
        "br.size1|UTF-8|emoji",
        // `Files.lines` and the `Files` readers take a charset of their own.
        "rd.lines.cs|UTF-16|bmp",
        "rd.readalllines.cs|UTF-16|bmp",
        "rd.readstring.cs|ISO-8859-1|bmp",
        "rd.newbr.cs|UTF-16|bmp",
    ]);
}

#[test]
fn a_file_deleted_or_moved_under_a_writer_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-delete");
    // The writer commits to its original path: the file came back after `File.delete` and the
    // moved file stayed empty.
    runner.assert_counted(&[
        "del.fw.flush|UTF-8|bmp",
        "del.fw.empty|UTF-8|bmp",
        "del.pw.nio|UTF-8|bmp",
        "del.fos|UTF-8|bmp",
        "move.fw|UTF-8|bmp",
        "del.bw.nio|UTF-8|bmp",
        "del.nio.is.open|UTF-8|bmp",
    ]);
    // A writer that was closed first leaves the file to the delete.
    runner.assert_exact(&["del.after.close|UTF-8|bmp", "del.after.close|UTF-16|emoji"]);
}

#[test]
fn a_file_java_may_refuse_to_open_for_writing_is_counted_not_created() {
    let mut runner = Runner::new("utf16-writer-bom-open");
    // A missing parent directory and a directory as the file: Java throws (with the operating
    // system's own words for the constructors), the model created the file.
    runner.assert_counted(&[
        "open.fw.noparent.string|UTF-8|bmp",
        "open.fw.noparent.file|UTF-8|bmp",
        "open.pw.noparent.string|UTF-8|bmp",
        "open.pw.noparent.file|UTF-8|bmp",
        "open.fos.noparent.file|UTF-8|bmp",
        "open.fos.noparent.string|UTF-8|bmp",
        "open.nio.bw.noparent|UTF-8|bmp",
        "open.nio.ws.noparent|UTF-8|bmp",
        "open.nio.wbytes.noparent|UTF-8|bmp",
        "open.nio.os.noparent|UTF-8|bmp",
        "open.nio.wlines.noparent|UTF-8|bmp",
        "open.fw.dir|UTF-8|bmp",
        "open.pw.dir|UTF-8|bmp",
        "open.fos.dir|UTF-8|bmp",
        "open.nio.bw.dir|UTF-8|bmp",
        "open.nio.ws.dir|UTF-8|bmp",
        // A path outside the model's directories: a directory Java knows (`/tmp`), a parent it
        // does not have, a file used as a directory, the root.
        "open.fw.abs.dir|UTF-8|bmp",
        "open.fos.abs.dir|UTF-8|bmp",
        "open.pw.abs.dir|UTF-8|bmp",
        "open.fw.abs.noparent|UTF-8|bmp",
        "open.fos.abs.noparent|UTF-8|bmp",
        "open.fos.abs.noparent.file|UTF-8|bmp",
        "open.pw.abs.noparent|UTF-8|bmp",
        "open.fw.fileparent|UTF-8|bmp",
        "open.fw.root|UTF-8|bmp",
    ]);
    // A directory made first is a directory the file can be opened in, and `/tmp` is a directory
    // the host has: a file in it is opened (the fixtures of other readers write there), a file
    // in a directory below it that nothing made is counted.
    runner.assert_exact(&[
        "open.fw.mkdirs.ok|UTF-8|bmp",
        "open.fw.mkdirs.ok|UTF-16|bmp",
        "tmp.ws.ok|UTF-8|bmp",
        "tmp.ws.ok|UTF-16|emoji",
        "tmp.write.ok|UTF-8|bmp",
        "tmp.fw.ok|UTF-16|bmp",
        "tmp.fos.ok|UTF-8|bmp",
    ]);
    runner.assert_counted(&["tmp.deep.noparent|UTF-8|bmp"]);
}

#[test]
fn null_operands_and_buffer_sizes_throw_as_java_does() {
    let mut runner = Runner::new("utf16-writer-bom-null");
    runner.assert_exact(&[
        "null.osw|UTF-8|bmp",
        "null.osw.cs|UTF-8|bmp",
        "null.osw.name|UTF-8|bmp",
        "null.pw.os|UTF-8|bmp",
        "null.pw.writer|UTF-8|bmp",
        "null.pw.os.flag|UTF-8|bmp",
        "null.pw.writer.flag|UTF-8|bmp",
        "null.ps|UTF-8|bmp",
        "null.ps.flag|UTF-8|bmp",
        "null.ps.name|UTF-8|bmp",
        "null.fw.string|UTF-8|bmp",
        "null.fw.file|UTF-8|bmp",
        "null.fw.string.append|UTF-8|bmp",
        "null.pw.string|UTF-8|bmp",
        "null.pw.file|UTF-8|bmp",
        "null.pw.string.cs|UTF-8|bmp",
        "null.fos.file|UTF-8|bmp",
        "null.fos.string|UTF-8|bmp",
        "null.bw|UTF-8|bmp",
        "null.bw.size|UTF-8|bmp",
        // The `null` is checked before the size, as `BufferedWriter` and `BufferedReader` do.
        "bw.null.size0|UTF-8|bmp",
        "br.null.size0|UTF-8|bmp",
        "bw.size0|UTF-8|bmp",
        "bw.sizeneg|UTF-8|bmp",
        "br.size0|UTF-8|bmp",
        "br.sizeneg|UTF-8|bmp",
        "bw.size1|UTF-8|bmp",
        "bw.size1|UTF-16|bmp",
        "br.size1|UTF-8|bmp",
    ]);
    // `PrintStream(out, flag, Charset)` does not throw for a `null` stream, and a `null` operand
    // of a shape the oracle does not show is counted.
    runner.assert_counted(&["null.ps.cs|UTF-8|bmp"]);
}

/// The fifth block of rows: one charset, one text.
const R4: &str = "|UTF-8|ascii";

impl Runner {
    fn r4_exact(&mut self, routes: &[&str]) {
        let keys = routes
            .iter()
            .map(|r| format!("{r}{R4}"))
            .collect::<Vec<_>>();
        self.assert_exact(&keys.iter().map(String::as_str).collect::<Vec<_>>());
    }

    fn r4_counted(&mut self, routes: &[&str]) {
        let keys = routes
            .iter()
            .map(|r| format!("{r}{R4}"))
            .collect::<Vec<_>>();
        self.assert_counted(&keys.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

#[test]
fn a_reader_over_a_stream_that_was_read_or_is_held_by_another_reader_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-r4-readers");
    // The model's reader starts at the first byte of the file, Java's at the stream's position, and
    // the second reader over one stream finds it at its end.
    runner.r4_counted(&[
        "r4.f1.fis.read1.isr",
        "r4.f1.fis.skip.br",
        "r4.f1.nio.read2.isr",
        "r4.f1.bis.read.isr",
        "r4.f1.fis.then.bis.isr",
        "r4.f1.fis.read1.br",
        "r4.f1.two.isr",
        "r4.f1.isr.noread.isr2",
    ]);
    runner.r4_exact(&[
        "r4.f1.avail.isr",
        "r4.f1.fresh.isr",
        "r4.f1.fresh.br",
        "r4.f1.nio.fresh.isr",
    ]);
}

#[test]
fn files_create_copy_move_and_delete_answer_only_what_the_model_can_tell() {
    let mut runner = Runner::new("utf16-writer-bom-r4-files");
    // A file turned into a directory, a directory entry moved without its children, a path below a
    // file, an existing target, a missing parent: Java's exceptions or its own moves, counted.
    runner.r4_counted(&[
        "r4.cd.ef",
        "r4.cd.under.ef",
        "r4.cd.missing",
        "r4.cf.ef",
        "r4.cd.nd",
        "r4.cf.nd.f",
        "r4.cds.under.ef",
        "r4.cf.under.ef",
        "r4.copy.ef.under",
        "r4.copy.ef.nd.replace",
        "r4.move.nd",
        "r4.copy.nd",
        "r4.copy.to.missingparent",
        "r4.move.to.missingparent",
    ]);
    runner.r4_exact(&[
        "r4.cds.nd",
        "r4.cds.new",
        "r4.cd.new",
        "r4.cf.new",
        "r4.copy.ok",
        "r4.move.ok",
        "r4.move.replace",
        "r4.copy.exists",
        "r4.move.missing",
        "r4.copy.missing",
    ]);
}

#[test]
fn a_path_with_a_dot_segment_a_nul_a_long_name_or_no_name_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-r4-paths");
    // The file system resolves `..` through the directories it passes: the model's lexical answer
    // deleted `ed` for `ed/x/..` and `ef` for `ef/.`.
    runner.r4_counted(&[
        "r4.dot.file.delete.dotdot",
        "r4.dot.file.delete.dot",
        "r4.dot.file.exists.dotdot",
        "r4.dot.file.exists.dot",
        "r4.dot.nio.exists",
        "r4.dot.nio.delete",
        "r4.dot.nio.deleteifexists",
        "r4.dot.nio.move",
        "r4.dot.nio.copy",
        "r4.dot.nio.isdir",
        "r4.dot.nio.isfile",
        "r4.nul.createfile",
        "r4.nul.createdir",
        "r4.nul.createdirs",
        "r4.nul.copyto",
        "r4.nul.moveto",
        "r4.nul.delete",
        "r4.nul.canonical",
        "r4.long.createdir",
        "r4.long.createfile",
        "r4.long.delete",
        "r4.long.copyto",
        "r4.empty.createdir",
        "r4.empty.createfile",
        "r4.empty.move",
        "r4.empty.copy",
        "r4.empty.exists",
        "r4.empty.file.exists",
    ]);
}

#[test]
fn a_missing_file_has_the_message_java_gives_and_a_path_below_a_file_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-r4-messages");
    runner.r4_exact(&[
        "r4.fnf.fis",
        "r4.fnf.fr",
        "r4.fnf.fis.file",
        "r4.nio.newbr.missing",
        "r4.nio.newis.missing",
        "r4.nio.ws.write.missing",
        "r4.file.delete.under",
        "r4.nio.exists.under",
    ]);
    // `Not a directory`, which the model's missing file is not.
    runner.r4_counted(&[
        "r4.fnf.under.fis",
        "r4.fnf.under.fr",
        "r4.nio.readstring.under",
        "r4.nio.newbr.under",
        "r4.nio.ws.write.under",
        "r4.nio.ws.append.under",
        "r4.nio.delete.under",
        "r4.nio.deleteifexists.under",
    ]);
}

#[test]
fn a_write_to_a_closed_nio_stream_throws_the_channel_exception() {
    let mut runner = Runner::new("utf16-writer-bom-r4-closed");
    runner.r4_exact(&[
        "r4.os.int",
        "r4.os.arr",
        "r4.os.range",
        "r4.os.zero",
        "r4.os.flush",
        "r4.os.close2",
        "r4.fos.int",
        "r4.fos.arr",
        "r4.fos.range",
        "r4.fos.zero",
        "r4.fos.flush",
        "r4.fos.close2",
        "r4.os.range.offset",
    ]);
}

#[test]
fn skip_over_every_reader_class_counts_characters() {
    let mut runner = Runner::new("utf16-writer-bom-r4-skip");
    runner.r4_exact(&[
        "r4.skip.fr",
        "r4.skip.br",
        "r4.skip.reader",
        "r4.skip.isr",
        "r4.skip.past",
        "r4.skip.sr",
        "r4.skip.then.read",
        "r4.skip.zero",
    ]);
    runner.r4_counted(&["r4.skip.neg.br", "r4.skip.neg.fr"]);
    // A skip that stops between the halves of a pair leaves Java at a lone low surrogate, which the
    // model's text cannot hold (it read back U+FFFD); skipping the whole pair or
    // sequence is exact.
    runner.r4_counted(&[
        "r4.skip.pair.split.fr",
        "r4.skip.pair.split.br",
        "r4.skip.pair.split.sr",
        "r4.skip.pair.split.readline",
    ]);
    // A `FileInputStream` or `ByteArrayInputStream` reads its own bytes, so it stops anywhere exactly.
    runner.r4_exact(&[
        "r4.skip.pair.whole.fr",
        "r4.skip.pair.whole.sr",
        "r4.skip.utf8.whole.fis",
        "r4.skip.utf8.split.fis",
        "r4.skip.utf8.whole.bais",
        "r4.skip.utf8.split.bais",
    ]);
}

#[test]
fn file_length_while_a_writer_holds_a_run_of_small_writes_is_counted() {
    let mut runner = Runner::new("utf16-writer-bom-r4-spill");
    // JDK 25 writes the first 512 bytes to the file once a run of small writes fills the encoder.
    runner.r4_counted(&["r4.spill.small.utf8", "r4.spill.small.utf16"]);
    // 170 units of at most 3 bytes stay held back: nothing reached the file yet.
    runner.r4_exact(&["r4.spill.under.utf8"]);
}

#[test]
fn system_properties_the_jvm_always_sets_are_answered_or_counted_never_null() {
    let mut runner = Runner::new("utf16-writer-bom-r4-properties");
    runner.r4_exact(&["r4.prop.exact"]);
    // A `null` or empty key is counted, as `fixture_launch_values` has it. A key the launch did
    // not give, and the machine's and the JDK build's values, are not known to be absent.
    runner.r4_counted(&[
        "r4.prop.null",
        "r4.prop.empty",
        "r4.prop.null2",
        "r4.prop.empty2",
        "r4.prop.default",
        "r4.prop.m.java.vendor",
        "r4.prop.m.java.home",
        "r4.prop.m.os.arch",
        "r4.prop.m.os.version",
        "r4.prop.m.user.name",
        "r4.prop.m.user.language",
        "r4.prop.m.java.vm.version",
        "r4.prop.m.java.runtime.version",
        "r4.prop.m.java.vm.vendor",
        "r4.prop.m.java.class.path",
    ]);
    // Only a complete launch snapshot shows that a key is absent.
    let snapshot = horizon_native_java::DECLARED_LAUNCH_SEPARATORS
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let mut complete = Runner::with_host(
        "utf16-writer-bom-r4-snapshot",
        StdHost::new()
            .with_system_properties(snapshot)
            .with_sandbox_paths(),
    );
    complete.r4_exact(&["r4.prop.default"]);
}

#[test]
fn a_counted_read_ends_the_loop_that_runs_until_minus_one() {
    let mut runner = Runner::new("utf16-writer-bom-r4-loops");
    // A counted read answered 0, so the loop ran to the probe's guard of 50 calls (51 counted
    // calls); it answers -1 now and the loop ends on the first.
    for route in [
        "r4.loop.fr.rewrite",
        "r4.loop.isr.bais",
        "r4.loop.br.rewrite",
    ] {
        let (line, counted) = runner.key_row(&format!("{route}{R4}"));
        assert!(
            counted > 0 && counted <= 3,
            "{route}: {counted} counted calls"
        );
        assert_eq!(line, format!("{route}{R4}=-"), "{route}");
    }
}

/// The shapes of the maintainer's review that no oracle row holds: most need another launch than
/// the rows were recorded under. The expected text is what JDK 25 returns.
const REVIEW: &str = r#"package demo;

import java.io.*;
import java.nio.*;
import java.nio.charset.*;
import java.nio.file.*;
import java.util.*;

public class Review {
    public static String version() {
        return System.getProperty("java.version");
    }

    public static String specification() {
        return System.getProperty("java.specification.version") + " " + System.getProperty("java.class.version");
    }

    public static String lines() throws IOException {
        Path file = Path.of("review-lines.txt");
        Files.write(file, List.of("a", "b"));
        return Files.readString(file);
    }

    public static String noLines() throws IOException {
        Path file = Path.of("review-none.txt");
        Files.write(file, List.of());
        return "[" + Files.readString(file) + "]";
    }

    /** An encoder of the program's own, which is not UTF-8's: two bytes a char. */
    static final class Wide extends CharsetEncoder {
        Wide() {
            super(StandardCharsets.UTF_16BE, 2f, 2f, new byte[] {0, '?'});
        }

        protected CoderResult encodeLoop(CharBuffer in, ByteBuffer out) {
            while (in.hasRemaining() && out.remaining() >= 2) {
                out.putChar(in.get());
            }
            return in.hasRemaining() ? CoderResult.OVERFLOW : CoderResult.UNDERFLOW;
        }
    }

    public static String ownEncoder() throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        Writer writer = new OutputStreamWriter(bytes, new Wide());
        writer.write("A");
        writer.close();
        return String.valueOf(bytes.size());
    }

    /** A decoder of the program's own, which is not UTF-8's. */
    static final class Latin extends CharsetDecoder {
        Latin() {
            super(StandardCharsets.ISO_8859_1, 1f, 1f);
        }

        protected CoderResult decodeLoop(ByteBuffer in, CharBuffer out) {
            while (in.hasRemaining() && out.hasRemaining()) {
                out.put((char) (in.get() & 0xff));
            }
            return in.hasRemaining() ? CoderResult.OVERFLOW : CoderResult.UNDERFLOW;
        }
    }

    private static String decode(CharsetDecoder decoder) throws IOException {
        Path file = Path.of("review-bytes.bin");
        Files.write(file, new byte[] {(byte) 0xc3, (byte) 0xa9});
        Reader reader = new InputStreamReader(new FileInputStream(file.toFile()), decoder);
        StringBuilder out = new StringBuilder();
        for (int c = reader.read(); c >= 0; c = reader.read()) {
            out.append(c).append(' ');
        }
        return out.toString();
    }

    public static String utf8Decoder() throws IOException {
        return decode(StandardCharsets.UTF_8.newDecoder());
    }

    public static String latinDecoder() throws IOException {
        return decode(StandardCharsets.ISO_8859_1.newDecoder());
    }

    public static String ownDecoder() throws IOException {
        return decode(new Latin());
    }

    public static String dotPaths() throws IOException {
        Files.createDirectories(Path.of("review-dir"));
        try (Writer writer = new FileWriter("./review-dir/./x.json")) {
            writer.write("Q");
        }
        File file = new File("./review-dir/x.json");
        return Files.readString(Path.of("review-dir/x.json"))
                + " " + Files.exists(Path.of("./review-dir"))
                + " " + new File("./review-dir").isDirectory()
                + " " + file.exists()
                + " " + file.length()
                + " " + file.getPath()
                + " " + Path.of("./review-dir/./x.json");
    }

    public static String dotMissing() throws IOException {
        try {
            return Files.readString(Path.of("./review-missing.txt"));
        } catch (NoSuchFileException e) {
            return e.getMessage();
        }
    }

    public static String lastDot() {
        return String.valueOf(new File("review-dir/x.json/.").exists());
    }

    public static String rootDot() {
        return String.valueOf(new File("/./tmp").isDirectory());
    }
}
"#;

struct Review {
    fixture: Fixture,
    host: StdHost,
}

impl Review {
    fn new(name: &str, host: StdHost) -> Self {
        let fixture = Fixture::build(name, &[("demo/Review.java", REVIEW)]);
        let host = fixture.jar.seed_host(host);
        Self { fixture, host }
    }

    /// What `demo.Review.method()` returns (`ERR ...` when it ends in an error) and the calls it
    /// counted, as `owner#name descriptor`.
    fn call(&mut self, method: &str) -> (String, Vec<String>) {
        let before = self.host.unknown_host_calls();
        let result = self.fixture.jar.invoke_method_with_args(
            "demo/Review",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut self.host,
        );
        let line = match result {
            Ok(Value::Ref(Some(line))) => line,
            Ok(other) => format!("{other:?}"),
            Err(error) => format!("ERR {error}"),
        };
        let counted = self
            .host
            .unknown_host_calls()
            .into_iter()
            .filter(|call| !before.contains(call))
            .map(|(name, _)| name)
            .collect();
        (line, counted)
    }

    #[track_caller]
    fn answers(&mut self, method: &str, line: &str) {
        let (result, counted) = self.call(method);
        assert_eq!((result.as_str(), counted), (line, Vec::new()), "{method}");
    }

    #[track_caller]
    fn counts(&mut self, method: &str, call: &str) {
        let (result, counted) = self.call(method);
        assert!(
            counted.iter().any(|name| name.starts_with(call)),
            "{method} = {result}: {call} not in {counted:?}"
        );
    }
}

fn declared_sandbox() -> StdHost {
    StdHost::new().with_declared_launch().with_sandbox_paths()
}

#[test]
fn the_jdk_build_version_is_known_only_from_the_launch() {
    let mut bare = Review::new("utf16-review-version", declared_sandbox());
    bare.answers("specification", "25 69.0");
    bare.counts("version", "java/lang/System#getProperty");
    let mut launched = Review::new(
        "utf16-review-version-given",
        declared_sandbox().with_property("java.version", "25.0.5"),
    );
    launched.answers("version", "25.0.5");
}

#[test]
fn files_write_of_lines_takes_the_launch_line_separator() {
    let mut declared = Review::new("utf16-review-lines", declared_sandbox());
    declared.answers("lines", "a\nb\n");
    let mut other = Review::new(
        "utf16-review-lines-xy",
        declared_sandbox().with_property("line.separator", "XY"),
    );
    other.answers("lines", "aXYbXY");
    let mut unknown = Review::new(
        "utf16-review-lines-unknown",
        StdHost::new().with_sandbox_paths(),
    );
    unknown.counts("lines", "java/nio/file/Files#write");
    // No line, no separator.
    unknown.answers("noLines", "[]");
}

#[test]
fn a_writer_given_an_encoder_is_counted() {
    let mut review = Review::new("utf16-review-encoder", declared_sandbox());
    let constructor = "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;Ljava/nio/charset/CharsetEncoder;)V";
    review.counts("ownEncoder", constructor);
    // Nor are the bytes of the stream under it answered: the writer's encoder is not known.
    review.counts("ownEncoder", "java/io/ByteArrayOutputStream#size");
}

#[test]
fn a_reader_given_a_decoder_that_is_not_modelled_is_counted() {
    let constructor =
        "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V";
    let mut review = Review::new("utf16-review-decoder", declared_sandbox());
    review.answers("utf8Decoder", "233 ");
    review.counts("latinDecoder", constructor);
    review.counts("ownDecoder", constructor);
}

#[test]
fn a_dot_segment_before_the_last_names_the_same_file() {
    let mut review = Review::new("utf16-review-dot", declared_sandbox());
    review.answers(
        "dotPaths",
        "Q true true true 1 ./review-dir/x.json ./review-dir/./x.json",
    );
    review.answers("dotMissing", "./review-missing.txt");
    // A last `.` asks for a directory (`x.json/.` is not one), and `/./tmp` is the host's `/tmp`.
    review.counts("lastDot", "java/io/File#exists");
    review.counts("rootDot", "java/io/File#isDirectory");
}

#[test]
fn a_program_subclass_of_a_writer_or_stream_is_the_class_it_extends() {
    let mut runner = Runner::new("utf16-writer-bom-subclass");
    let keys = |routes: &[&str]| {
        routes
            .iter()
            .map(|route| format!("r6.{route}|UTF-8|ascii"))
            .collect::<Vec<_>>()
    };
    // A `FileOutputStream` subclass writes, checks its operands and refuses a closed stream.
    for key in keys(&[
        "fos.named",
        "fos.anon",
        "fos.os",
        "fos.empty",
        "fos.null",
        "fos.closed.bytes",
        "fos.closed.anon",
        "fos.closed.empty",
        "fos.closed.null",
        "bw.named.flushed",
        "bw.anon.closed",
        "bw.closed.write",
    ]) {
        runner.assert_exact(&[key.as_str()]);
    }
    // A subclass holds text back, encodes and holds its file open as its JDK class does: what
    // the model cannot show is counted, never answered with other text.
    for key in keys(&[
        "bw.named.held",
        "bw.anon.held",
        "bw.named.interleave",
        "bw.anon.interleave",
        "bw.append.held",
        "bw.newline.held",
        "bw.pw.held",
        "bw.baos.interleave",
        "bw.override.held",
        "bw.override.closed",
        "osw.anon.held",
        "osw.anon.twice",
        "osw.anon.rawfile",
        "osw.anon.overps",
        "pw.anon.held",
        "ps.anon.file",
        "open.fos.deleted",
        "open.fw.deleted",
        "open.fis.reader",
        "sw.named.buffer",
        "sw.override.append",
    ]) {
        runner.assert_counted(&[key.as_str()]);
    }
    // A writer built over a subclass is not modelled: the later read of the subclass is the call
    // that is counted, not answered without the writer's text.
    let (line, _) = runner.key_row("r6.sw.anon.under|UTF-8|ascii");
    assert!(
        line.starts_with("ERR unknown value from counted host call"),
        "{line}"
    );
}
