//! Realpack-r13: a leading `./` on a path the model owns. lithium's and modernfix's Mixin config
//! plugins ask `new File("./config/<name>.properties").exists()` and `new File("./config").mkdirs()`
//! before any other mod's plugin runs. Rule 2 counted every `.` segment, so the counted `mkdirs`
//! set the file epoch for the rest of the launch: every later plugin's own config read was
//! counted, and three mods (distanthorizons, packet-fixer, zfastnoise) were refused at Mixin
//! selection.
//!
//! A leading `.` is the working directory, so for a member whose answer cannot carry the
//! path's spelling (`file_spelling_blind_member`: `File`'s `exists`, `isDirectory`, `isFile`,
//! `mkdir`, `mkdirs`, and `Files`' `exists`, `notExists`, `isDirectory`, `isRegularFile`) the
//! `./` form is answered as the path without it. The probe's answers are checked against a
//! real JVM run in a folder holding what the model's game folder holds (`config/`), and the
//! JDK 25 answer is pinned too. Since "Dot segments" (`fixture_file_dot_segments`) every member
//! answers a dot segment the model's tree proves; a `.` below a missing directory stays
//! counted.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;
use std::path::Path;
use std::process::Command;

const PROBE: &str = r##"package demo;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileReader;
import java.io.FileWriter;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

public final class Probe {
    /** Every spelling-blind member on `./` paths, over a fresh game folder with `config/`. */
    public static String blind() {
        return new File("./config").exists() + "|"
            + new File("./config").isDirectory() + "|"
            + new File("./config").isFile() + "|"
            + new File("./config/x.properties").exists() + "|"
            + new File("././config/x.properties").isFile() + "|"
            + new File("./config").mkdirs() + "|"
            + new File("./config/sub").mkdir() + "|"
            + new File("./config/a/b").mkdirs() + "|"
            + new File("config/a/b").isDirectory() + "|"
            + Files.exists(Path.of("./config/sub")) + "|"
            + Files.notExists(Path.of("./config/x.properties")) + "|"
            + Files.isDirectory(Path.of("./config/a")) + "|"
            + Files.isRegularFile(Path.of("./config/sub"));
    }

    /** lithium's default-config write through `./`, read back with and without it. */
    public static String writeRead() {
        try {
            try (FileWriter writer = new FileWriter(new File("./config/lithium.properties"))) {
                writer.write("a=b\n");
            }
            // The whole-file read first: one under an open stream is counted (rule 4).
            String whole = Files.readString(Path.of("config/lithium.properties"));
            try (BufferedReader reader = new BufferedReader(new FileReader("./config/lithium.properties"))) {
                return whole + "|" + reader.readLine();
            }
        } catch (IOException error) {
            return "failed";
        }
    }

    /** A `.` after a missing name: the kernel finds nothing to apply it to. Still counted. */
    public static String innerDot() {
        return "" + new File("config/x.properties/.").exists();
    }

    // Realpack-r13 review (B1): a `./` run that takes the text past PATH_MAX. Linux refuses a
    // path string of 4096 bytes or more (`ENAMETOOLONG`) before it resolves anything, so the
    // `./` cannot be read away: every call below must be counted. `rest` is 4044 bytes (16
    // directories of 251 bytes under `config/`), the dotted text 4104.
    static String rest() {
        String d = "d".repeat(250);
        StringBuilder dir = new StringBuilder("config");
        for (int i = 1; i <= 16; i++) dir.append('/').append(d).append(i % 10);
        return dir + "/f.txt";
    }

    static String dotted(String file) {
        return "./".repeat(30) + rest().replace("f.txt", file);
    }

    /** The folders and `f.txt` the long cases name, made through the plain spelling (answered). */
    public static String longSetup() throws IOException {
        String rest = rest();
        boolean made = new File(rest.substring(0, rest.length() - "/f.txt".length())).mkdirs();
        Files.writeString(Path.of(rest), "x");
        return rest.length() + "|" + dotted("f.txt").length() + "|" + made;
    }

    public static void longFileExists() { new File(dotted("f.txt")).exists(); }

    public static void longFilesExists() { Files.exists(Path.of(dotted("f.txt"))); }

    public static void longMkdirs() { new File(dotted("g")).mkdirs(); }

    public static void longReader() throws IOException { new FileReader(dotted("f.txt")); }

    public static void longWriter() throws IOException { new FileWriter(dotted("h.txt")); }

    /** The JDK's answers for the long cases, in one line. */
    public static String longJdk() throws IOException {
        StringBuilder out = new StringBuilder(longSetup());
        out.append('|').append(new File(dotted("f.txt")).exists());
        out.append('|').append(Files.exists(Path.of(dotted("f.txt"))));
        out.append('|').append(new File(dotted("g")).mkdirs());
        try (FileReader r = new FileReader(dotted("f.txt"))) {
            out.append("|read:").append((char) r.read());
        } catch (IOException e) {
            out.append("|").append(e.getMessage().endsWith("(File name too long)") ? "ENAMETOOLONG" : e.getMessage());
        }
        try (FileWriter w = new FileWriter(dotted("h.txt"))) {
            out.append("|wrote");
        } catch (IOException e) {
            out.append("|").append(e.getMessage().endsWith("(File name too long)") ? "ENAMETOOLONG" : e.getMessage());
        }
        return out.toString();
    }

    public static void main(String[] args) throws IOException {
        System.out.print(args.length > 0 ? longJdk() : blind() + "#" + writeRead());
    }
}
"##;

/// The JDK's answer in a folder holding only `config/` (Temurin 25.0.5 in the gate box; JDK 27
/// gives the same), which [`the_pinned_answer_is_the_jdks`] re-runs.
const JDK_ANSWER: &str =
    "true|true|false|false|false|false|true|true|true|true|true|true|false#a=b\n|a=b";

#[test]
fn a_leading_dot_is_the_working_directory_for_spelling_blind_members() {
    let fixture = Fixture::build("file-leading-dot", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    let answer = format!(
        "{}#{}",
        fixture.text_on(&mut host, "blind"),
        fixture.text_on(&mut host, "writeRead")
    );
    assert_eq!(answer, JDK_ANSWER);
    // Answered, not counted: nothing set the file epoch.
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );

    // A `.` the tree does not prove: counted.
    let mut host = fixture.jar.seed_host(StdHost::new());
    let _ = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "innerDot",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert_eq!(
        host.unknown_host_calls(),
        vec![("java/io/File#exists()Z".to_owned(), 1)]
    );
}

/// The JDK's answer for the long cases: every dotted call fails with "File name too long".
/// `File.mkdirs` canonicalises against the absolute path, so `longSetup` needs a short working
/// directory (`std::env::temp_dir()`, `/tmp` in the gate boxes): about 50 bytes at most.
const JDK_LONG_ANSWER: &str = "4044|4104|true|false|false|false|ENAMETOOLONG|ENAMETOOLONG";

/// Realpack-r13 review (B1): the `./` is read away only while the text Java hands the kernel
/// fits PATH_MAX. Each spelling-blind member over a 4104-byte dotted text is counted, never
/// answered from the 4044-byte rest (revert: the model answered true/true/true and opened the
/// reader and the writer, counting nothing).
#[test]
fn a_leading_dot_past_path_max_is_counted() {
    let fixture = Fixture::build("file-leading-dot-long", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "longSetup"), "4044|4104|true");
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
    for (method, counted) in [
        ("longFileExists", "java/io/File#exists()Z"),
        (
            "longFilesExists",
            "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z",
        ),
        ("longMkdirs", "java/io/File#mkdirs()Z"),
        (
            "longReader",
            "java/io/FileReader#<init>(Ljava/lang/String;)V",
        ),
        (
            "longWriter",
            "java/io/FileWriter#<init>(Ljava/lang/String;)V",
        ),
    ] {
        let before = host.unknown_host_calls();
        let _ =
            fixture
                .jar
                .invoke_method_with_args("demo/Probe", method, "()V", None, &[], &mut host);
        let after = host.unknown_host_calls();
        let added: Vec<_> = after.iter().filter(|call| !before.contains(call)).collect();
        assert!(
            added.iter().any(|(call, _)| call == counted),
            "{method}: {counted} not counted (new counts {added:?})"
        );
    }
}

/// The pinned answer is the JDK's: run the probe on a real JVM in a folder holding `config/`.
#[test]
fn the_pinned_answer_is_the_jdks() {
    let work = std::env::temp_dir().join(format!("hnj-leading-dot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let classes = work.join("classes");
    let game = work.join("game");
    std::fs::create_dir_all(game.join("config")).unwrap();
    std::fs::create_dir_all(classes.join("demo")).unwrap();
    let source = classes.join("demo/Probe.java");
    std::fs::write(&source, PROBE).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "21", "-d"])
        .arg(&classes)
        .arg(&source)
        .output()
        .expect("javac");
    assert!(
        javac.status.success(),
        "{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let java = Command::new("java")
        .current_dir(&game)
        .arg("-cp")
        .arg(&classes)
        .arg("demo.Probe")
        .output()
        .expect("java");
    assert!(
        java.status.success(),
        "{}",
        String::from_utf8_lossy(&java.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&java.stdout), JDK_ANSWER);
    let long = Command::new("java")
        .current_dir(&game)
        .arg("-cp")
        .arg(&classes)
        .args(["demo.Probe", "long"])
        .output()
        .expect("java");
    assert!(
        long.status.success(),
        "{}",
        String::from_utf8_lossy(&long.stderr)
    );
    let _ = std::fs::remove_dir_all(Path::new(&work));
    assert_eq!(String::from_utf8_lossy(&long.stdout), JDK_LONG_ANSWER);
}
