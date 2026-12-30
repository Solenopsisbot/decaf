//! Directories, missing files and unreadable text (docs/hotspot/sandbox.md, "Files"): what the
//! model answers it answers as JDK 25 and commons-io 2.20.0 do, and the rest is counted.
//! `fixtures/file-directory-answers/java-25.txt` is a real Java 25 run of the probe, against
//! `commons-io-2.20.0.jar`, the version the game ships.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;
use std::{fs, path::PathBuf, process::Command};

const PROBE: &str = include_str!("fixtures/file-directory-answers/demo/Probe.java");
const JAVA_25: &str = include_str!("fixtures/file-directory-answers/java-25.txt");

/// The commons-io members the probe names, for `javac` only: the probe must reach the model,
/// not a library class in its own jar.
const STUBS: [(&str, &str); 2] = [
    (
        "FileUtils.java",
        r#"package org.apache.commons.io;
import java.io.File;
import java.io.IOException;
import java.nio.charset.Charset;
public class FileUtils {
    public static void write(File file, CharSequence data, Charset charset) throws IOException {}
    public static String readFileToString(File file) throws IOException { return null; }
    public static String readFileToString(File file, Charset charset) throws IOException {
        return null;
    }
}
"#,
    ),
    (
        "IOUtils.java",
        r#"package org.apache.commons.io;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.Charset;
public class IOUtils {
    public static String toString(InputStream input, Charset charset) throws IOException {
        return null;
    }
    public static String toString(InputStream input, String charset) throws IOException {
        return null;
    }
}
"#,
    ),
];

fn stubs(root: &std::path::Path) -> PathBuf {
    let src = root.join("src/org/apache/commons/io");
    let classes = root.join("classes");
    fs::create_dir_all(&src).unwrap();
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let mut command = Command::new(javac);
    command.args(["--release", "21", "-d"]).arg(&classes);
    for (name, source) in STUBS {
        fs::write(src.join(name), source).unwrap();
        command.arg(src.join(name));
    }
    assert!(
        command.status().unwrap().success(),
        "javac failed for stubs"
    );
    classes
}

fn probe(test: &str) -> Fixture {
    let root = scratch::Scratch::new(test);
    let classes = stubs(&root);
    Fixture::build_with_classpath(test, &[("demo/Probe.java", PROBE)], &classes)
}

fn jdk(method: &str) -> String {
    JAVA_25
        .lines()
        .find_map(|line| line.strip_prefix(method)?.strip_prefix('\t'))
        .unwrap_or_else(|| panic!("no recorded answer for {method}"))
        .replace("$G", "/horizon/game")
}

/// A host whose `setup` ran, with nothing counted.
fn set_up(fixture: &Fixture) -> StdHost {
    let mut host = fixture.jar.seed_host(StdHost::new());
    fixture
        .jar
        .invoke_method_with_args("demo/Probe", "setup", "()V", None, &[], &mut host)
        .unwrap();
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "setup: {:?}",
        host.unknown_host_calls()
    );
    host
}

#[test]
fn lengths_missing_files_and_null_streams_answer_as_java_does() {
    let fixture = probe("file-directory-answers");
    let mut wrong = Vec::new();
    for method in ["lengths", "missingText", "knownText", "nullStream"] {
        let mut host = set_up(&fixture);
        let model = fixture
            .text_on(&mut host, method)
            .replace("$G", "/horizon/game");
        if model != jdk(method) || host.unknown_host_call_count() != 0 {
            wrong.push(format!(
                "{method}\n model {model}\n jdk   {}\n counted {:?}",
                jdk(method),
                host.unknown_host_calls()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each of these answers something the model cannot give: a directory's size and times are the
/// file system's, JDK 25 opens a directory for reading and fails only at the first read,
/// `toRealPath(NOFOLLOW_LINKS)` spells its failures itself, and commons-io's decoder replaces
/// malformed bytes its own way.
#[test]
fn what_the_model_cannot_answer_is_counted() {
    let fixture = probe("file-directory-counted");
    let mut wrong = Vec::new();
    let real_path = "java/nio/file/Path#toRealPath([Ljava/nio/file/LinkOption;)";
    let read_text = "org/apache/commons/io/FileUtils#readFileToString(";
    for (method, counted) in [
        ("lengthDirectory", "java/io/File#length()J"),
        ("lengthDottedDirectory", "java/io/File#length()J"),
        ("filesSize", "java/nio/file/Files#size("),
        ("attributesSize", "attribute/BasicFileAttributes#size()J"),
        ("namedSize", "java/nio/file/Files#getAttribute("),
        ("fileModified", "java/io/File#lastModified()J"),
        ("filesModified", "java/nio/file/Files#getLastModifiedTime("),
        ("randomAccess", "java/io/RandomAccessFile#<init>("),
        ("channelSize", "java/nio/channels/FileChannel#"),
        ("reader", "java/nio/file/Files#newBufferedReader("),
        ("dottedReader", "java/nio/file/Files#newBufferedReader("),
        ("inputStream", "java/nio/file/Files#newInputStream("),
        ("noFollowMissing", real_path),
        ("noFollowBelowFile", real_path),
        ("noFollowExisting", real_path),
        ("textDirectory", read_text),
        ("textBelowMissing", read_text),
        ("textBelowFile", read_text),
        ("textMalformed", read_text),
        ("textReplacement", "org/apache/commons/io/FileUtils#write("),
    ] {
        let mut host = set_up(&fixture);
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls = host.unknown_host_calls();
        if !calls.iter().any(|(call, _)| call.contains(counted)) {
            wrong.push(format!(
                "{method}: {counted} not counted (JDK: {}; model: {answer:?}; {calls:?})",
                jdk(method)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
