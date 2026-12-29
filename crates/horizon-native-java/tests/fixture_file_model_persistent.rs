//! The census file backend is per jar host state: a callback writes, a later
//! callback reads and stats, and a fresh host starts with an empty sandbox.
//!
//! Java 25 oracle values (Temurin 25.0.5+8, with the sandbox cwd represented
//! here as /horizon/game): write -> "/horizon/game/audit.txt|2",
//! readAndStat -> "alpha|5|2|/horizon/game/audit.txt", fresh -> "missing".

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{Host, StdHost};
use javac_fixture::Fixture;
use std::collections::{BTreeMap, BTreeSet};

const PROBE: &str = r#"package demo;

import java.io.File;
import java.io.FileWriter;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

public final class Probe {
    public static String write() {
        try {
            Files.writeString(Path.of("audit.txt"), "alpha");
            Files.writeString(Path.of("utf8.txt"), "é");
            return new File("audit.txt").getAbsolutePath() + "|" + new File("utf8.txt").length();
        } catch (IOException error) {
            return "write-failed";
        }
    }

    public static String readAndStat() {
        try {
            String text = Files.readString(Path.of("audit.txt"));
            File file = new File("audit.txt");
            File unicode = new File("utf8.txt");
            return text + "|" + file.length() + "|" + unicode.length() + "|"
                + file.getAbsolutePath();
        } catch (IOException error) {
            return "read-failed";
        }
    }

    public static String missing() {
        try {
            return Files.readString(Path.of("audit.txt"));
        } catch (IOException error) {
            return "missing";
        }
    }

    public static String canonical() {
        try {
            Files.writeString(Path.of("a/../b"), "x");
            Path path = Path.of("a/../b");
            return new File("a/../b").getAbsolutePath() + "|"
                + new File("a/../b").getCanonicalPath() + "|"
                + path.toAbsolutePath() + "|" + path.toRealPath() + "|"
                + new File("./a//../b").getCanonicalPath() + "|"
                + Files.readString(Path.of("b"));
        } catch (IOException error) {
            return "canonical-failed";
        }
    }

    /** {@link #canonical} on paths the model owns: no `..`, a leading `.` only. */
    public static String canonicalKnown() {
        try {
            Files.writeString(Path.of("b"), "x");
            Path path = Path.of("./b");
            // Round 4, rule 2: a `.` segment (a leading `./` included) is never answered by a
            // call that reads the file system, so the canonical and real paths are taken of
            // `b`; `canonicalDot` counts the `./` forms. The pure path arithmetic keeps `./`.
            return new File("./b").getAbsolutePath() + "|"
                + new File("b").getCanonicalPath() + "|"
                + path.toAbsolutePath() + "|" + Path.of("b").toRealPath() + "|"
                + new File("b//").getCanonicalPath() + "|"
                + Files.readString(Path.of("b"));
        } catch (IOException error) {
            return "canonical-failed";
        }
    }

    /** Round 4, rule 2: the `./` forms {@link #canonicalKnown} used to answer, counted. */
    public static String canonicalDot() {
        try {
            Files.writeString(Path.of("b"), "x");
            new File("./b").getCanonicalPath();
            Path.of("./b").toRealPath();
            new File(".//b").getCanonicalPath();
            return "counted";
        } catch (IOException error) {
            return "canonical-failed";
        }
    }

    public static String openNew() {
        try {
            FileWriter writer = new FileWriter("open.txt");
            writer.write("abc");
            return new File("open.txt").exists() + "|" + new File("open.txt").length();
        } catch (IOException error) {
            return "open-failed";
        }
    }

    public static String readOpen() {
        try {
            // Round 4, rule 5: the writer `openNew` left open made the file unknown when its
            // invocation ended, so both are counted; the values are not used.
            Files.readString(Path.of("open.txt"));
            new File("open.txt").length();
            return "read";
        } catch (IOException error) {
            return "read-open-failed";
        }
    }

    public static String seedExisting() {
        try {
            Files.writeString(Path.of("old.txt"), "old");
            return "seeded";
        } catch (IOException error) {
            return "seed-failed";
        }
    }

    public static String openExisting() {
        try {
            FileWriter writer = new FileWriter("old.txt");
            writer.write("new");
            return "opened";
        } catch (IOException error) {
            return "open-existing-failed";
        }
    }

    public static String readExisting() {
        try {
            // Round 4, rule 5: counted, as in `readOpen`.
            Files.readString(Path.of("old.txt"));
            return "read";
        } catch (IOException error) {
            return "read-existing-failed";
        }
    }
}
"#;

#[test]
fn virtual_files_persist_between_callbacks_but_not_fresh_hosts() {
    let fixture = Fixture::build("file-model-persistent", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "write"),
        "/horizon/game/audit.txt|2"
    );
    assert_eq!(
        fixture.text_on(&mut host, "readAndStat"),
        "alpha|5|2|/horizon/game/audit.txt"
    );

    assert_eq!(host.unknown_host_call_count(), 0);
    let mut fresh = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut fresh, "missing"), "missing");
}

const WORLD_PROBE: &str = r#"package demo;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

public final class Probe {
    private static String watch(String directory) {
        try {
            var service = java.nio.file.FileSystems.getDefault().newWatchService();
            Path.of(directory).register(service, java.nio.file.StandardWatchEventKinds.ENTRY_MODIFY);
            service.poll();
            service.close();
            return "asked";
        } catch (IOException error) {
            return "threw";
        }
    }

    public static String watchWorld() { return watch("/horizon/game/saves/B5/serverconfig"); }
    public static String watchDot() { return watch("/horizon/game/saves/B5/./serverconfig"); }
    public static String watchConfig() { return watch("/horizon/game/config"); }

    public static String watchModified() throws InterruptedException {
        try {
            var service = java.nio.file.FileSystems.getDefault().newWatchService();
            var modifier = new java.nio.file.WatchEvent.Modifier() {
                public String name() { return "probe"; }
            };
            Path.of("/horizon/game/saves/B5/serverconfig").register(service,
                new java.nio.file.WatchEvent.Kind<?>[] {java.nio.file.StandardWatchEventKinds.ENTRY_MODIFY},
                modifier);
            service.poll();
            service.poll(1, java.util.concurrent.TimeUnit.MILLISECONDS);
            service.take();
            service.close();
            return "asked";
        } catch (IOException error) {
            return "threw";
        }
    }

    public static String watchBeforeWrite() throws IOException {
        try (var service = java.nio.file.FileSystems.getDefault().newWatchService()) {
            var key = Path.of("/horizon/game/config").register(service,
                java.nio.file.StandardWatchEventKinds.ENTRY_CREATE);
            write();
            service.poll();
            key.pollEvents();
            return "asked";
        }
    }

    public static String stat() {
        Files.exists(Path.of("/horizon/game/saves/B5/serverconfig"));
        Files.exists(Path.of("/horizon/game/saves"));
        return "asked";
    }

    public static String list() {
        new File("/horizon/game/saves").list();
        return "asked";
    }

    public static String others() {
        try {
            return Files.exists(Path.of("/horizon/game/saves/B52")) + "|"
                + Files.readString(Path.of("/horizon/game/config/a.toml"));
        } catch (IOException error) {
            return "others-failed";
        }
    }

    public static String write() {
        try {
            Files.writeString(Path.of("/horizon/game/saves/B5/new.txt"), "x");
            return "asked";
        } catch (IOException error) {
            return "write-failed";
        }
    }
}
"#;

/// A reopened world's files are on the player's disk and were never given to the model: its
/// folder is not answered as missing, and other files keep their answers.
#[test]
fn a_withheld_world_folder_is_counted_and_other_files_still_answer() {
    const EXISTS: &str =
        "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z";
    const LIST: &str = "java/io/File#list()[Ljava/lang/String;";
    let fixture = Fixture::build(
        "file-model-withheld-world",
        &[("demo/Probe.java", WORLD_PROBE)],
    );
    let host = || {
        let mut host = fixture.jar.seed_host(StdHost::new());
        host.seed_fabric_files(
            &BTreeMap::from([("a.toml".to_owned(), "a=1".to_owned())]),
            &BTreeSet::new(),
        )
        .unwrap();
        host
    };
    // Without the statement the model answers for the folder, as for any other.
    let mut unaware = host();
    assert_eq!(fixture.text_on(&mut unaware, "stat"), "asked");
    assert_eq!(fixture.text_on(&mut unaware, "list"), "asked");
    assert_eq!(unaware.unknown_host_calls(), vec![]);

    assert_eq!(fixture.text_on(&mut unaware, "watchWorld"), "threw");
    assert_eq!(unaware.unknown_host_call_count(), 0);
    for method in ["watchWorld", "watchDot"] {
        let mut watching = host();
        watching.withhold_folder("/horizon/game/saves/B5");
        assert_eq!(fixture.text_on(&mut watching, "watchConfig"), "asked");
        assert_eq!(watching.unknown_host_call_count(), 0);
        assert_eq!(fixture.text_on(&mut watching, method), "asked");
        let calls = watching.unknown_host_calls();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(
            calls[0].0.starts_with("java/nio/file/Path#register("),
            "{calls:?}"
        );
        assert!(
            calls[1].0.starts_with("java/nio/file/WatchService#poll("),
            "{calls:?}"
        );
        assert_eq!(watching.unknown_host_call_count(), 2);
    }

    // Modifiers are not modelled, so what such a registration reports is unknown too.
    let mut modified = host();
    modified.withhold_folder("/horizon/game/saves/B5");
    assert_eq!(fixture.text_on(&mut modified, "watchModified"), "asked");
    let calls = modified.unknown_host_calls();
    for method in ["poll()", "poll(J", "take()"] {
        assert!(
            calls
                .iter()
                .any(|(call, _)| call.starts_with(&format!("java/nio/file/WatchService#{method}"))),
            "{calls:?}"
        );
    }

    // A counted write outside config marks the whole tree. Check services
    // created both before and after that mark.
    let mut epoch = host();
    epoch.withhold_folder("/horizon/game/saves/B5");
    assert_eq!(fixture.text_on(&mut epoch, "watchBeforeWrite"), "asked");
    assert_eq!(fixture.text_on(&mut epoch, "watchConfig"), "asked");
    let calls = epoch.unknown_host_calls();
    for (method, count) in [
        ("Path#register(", 1),
        ("WatchService#poll(", 2),
        ("WatchKey#pollEvents(", 1),
    ] {
        assert!(
            calls.iter().any(
                |(call, n)| call.starts_with(&format!("java/nio/file/{method}")) && *n == count
            ),
            "{calls:?}"
        );
    }

    let mut host = host();
    host.withhold_folder("/horizon/game/saves/B5");
    assert_eq!(fixture.text_on(&mut host, "stat"), "asked");
    assert_eq!(fixture.text_on(&mut host, "list"), "asked");
    let counted = vec![(LIST.to_owned(), 1), (EXISTS.to_owned(), 2)];
    assert_eq!(host.unknown_host_calls(), counted);
    assert_eq!(fixture.text_on(&mut host, "others"), "false|a=1");
    assert_eq!(host.unknown_host_calls(), counted);

    // A write there is not performed on a virtual copy.
    fixture.text_on(&mut host, "write");
    assert_eq!(host.unknown_host_call_count(), 4);
    assert!(
        !host
            .persistent_io_state()
            .1
            .contains_key("/horizon/game/saves/B5/new.txt")
    );
}

#[test]
fn canonical_paths_are_lexical_and_unclosed_writers_open_files() {
    let fixture = Fixture::build(
        "file-model-persistent-canonical",
        &[("demo/Probe.java", PROBE)],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    // Review round 3: a path with a `..` segment depends on what each segment names (JDK 25
    // throws `NoSuchFileException: a/../b` from the write, `a` being missing), so every file
    // call on one is counted; `getAbsolutePath` is string arithmetic and answers. The first
    // counted value the probe uses is the canonical path.
    let error = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "canonical",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "unknown value from counted host call java/io/File#getCanonicalPath()Ljava/lang/String; was used"
    );
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            ("java/io/File#getCanonicalPath()Ljava/lang/String;".to_owned(), 2),
            // The concatenation's `String.valueOf` of the counted `toRealPath` path.
            ("java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;".to_owned(), 1),
            ("java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;".to_owned(), 1),
            (
                "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;"
                    .to_owned(),
                1
            ),
            ("java/nio/file/Path#toRealPath([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;".to_owned(), 1),
        ]
    );
    // JDK 25 in a working directory C printed `C/./b|C/b|C/./b|C/b|C/b|x`.
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "canonicalKnown"),
        "/horizon/game/./b|/horizon/game/b|/horizon/game/./b|/horizon/game/b|/horizon/game/b|x"
    );
    assert_eq!(host.unknown_host_calls(), vec![]);
    // Review round 3 (H6): `exists` and `length` under the writer `openNew` leaves open are
    // counted (JDK 25: `true|0`, the encoder holding "abc"); the text is the counted
    // placeholders', so only the table is the answer.
    fixture.text_on(&mut host, "openNew");
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            ("java/io/File#exists()Z".to_owned(), 1),
            ("java/io/File#length()J".to_owned(), 1),
        ]
    );
    // Round 4, rule 5: a writer still open when its invocation ends leaves its file unknown
    // (it used to answer `|0` and `""`, the bytes the open writer had not flushed); every
    // later read of it is counted.
    assert_eq!(fixture.text_on(&mut host, "readOpen"), "read");
    assert_eq!(fixture.text_on(&mut host, "seedExisting"), "seeded");
    assert_eq!(fixture.text_on(&mut host, "openExisting"), "opened");
    assert_eq!(fixture.text_on(&mut host, "readExisting"), "read");
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            ("java/io/File#exists()Z".to_owned(), 1),
            ("java/io/File#length()J".to_owned(), 2),
            (
                "java/nio/file/Files#readString(Ljava/nio/file/Path;)Ljava/lang/String;".to_owned(),
                2
            ),
        ]
    );

    // Round 4, rule 2: `./b` and `.//b` (JDK 25: `C/b` each) are counted, not answered, by
    // the calls that read the file system. A fresh host: the first count sets the epoch.
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "canonicalDot"), "counted");
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            (
                "java/io/File#getCanonicalPath()Ljava/lang/String;".to_owned(),
                2
            ),
            (
                "java/nio/file/Path#toRealPath([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;"
                    .to_owned(),
                1
            ),
        ]
    );
}

#[test]
fn persistent_file_state_has_entry_and_byte_bounds() {
    let mut host = StdHost::new();
    let mut files = BTreeMap::new();
    for index in 0..4097 {
        files.insert(format!("file-{index}"), String::new());
    }
    let error = host
        .store_persistent_io_state(
            BTreeMap::new(),
            files.into(),
            BTreeMap::new().into(),
            BTreeSet::new().into(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("entries=4097"));

    let mut files = BTreeMap::new();
    files.insert("large".into(), "x".repeat(16 * 1024 * 1024 + 1));
    let error = host
        .store_persistent_io_state(
            BTreeMap::new(),
            files.into(),
            BTreeMap::new().into(),
            BTreeSet::new().into(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("bytes="));
}
