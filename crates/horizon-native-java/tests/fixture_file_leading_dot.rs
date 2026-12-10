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
//! JDK 25 answer is pinned too. An inner `.` and the members that return the path stay counted.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{Host, StdHost};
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

    /** An inner `.` is not the working directory: `file/.` is ENOTDIR. Still counted. */
    public static String innerDot() {
        return "" + new File("config/./x.properties").exists();
    }

    public static void main(String[] args) {
        System.out.print(blind() + "#" + writeRead());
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

    // An inner `.` keeps rule 2: counted.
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
    let _ = std::fs::remove_dir_all(Path::new(&work));
    assert!(
        java.status.success(),
        "{}",
        String::from_utf8_lossy(&java.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&java.stdout), JDK_ANSWER);
}
