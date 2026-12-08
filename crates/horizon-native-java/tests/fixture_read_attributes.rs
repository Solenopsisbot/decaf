//! `Files.readAttributes(path, BasicFileAttributes.class)`, `Files.isDirectory`
//! / `isRegularFile` and `File.isDirectory` / `isFile` over the file model
//! (`file_attributes.rs`).
//!
//! `fixtures/read_attributes/Probe.java`'s `run`, run in an empty directory on
//! JDK 25 (`jdk-25.0.5+8`, elysium), printed the string `run` asserts.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/read_attributes/Probe.java");

#[test]
fn file_kinds_and_read_attributes_answer_like_jdk_25() {
    let fixture = Fixture::build("read-attributes", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "run"),
        "false,true,false,false|false,true,false,false|true,false,false,false|\
         true,false,false,false|false/true,false/true,true/false,true/false,false/false|\
         true,false,false,true|NoSuchFileException:missing.toml|\
         NoSuchFileException:d/missing/x|NullPointerException:null|\
         UnsupportedOperationException:null|\
         NullPointerException:Cannot invoke \"java.nio.file.Path.getFileSystem()\" because \"path\" is null|\
         NullPointerException:Cannot invoke \"java.nio.file.Path.getFileSystem()\" because \"path\" is null|\
         false|false/false,NoSuchFileException:f|false/false,true/false|1"
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
    // Round 4, rule 2: `.` and the empty path, which `run` used to answer (JDK 25:
    // `true,false,false,false` and `true/false`), are counted. A fresh host: the first count
    // is a read, which sets no epoch, but the probes stay independent anyway.
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "dotPaths"), "counted");
    let calls = host.unknown_host_calls();
    assert_eq!(
        calls,
        vec![
            (
                "java/nio/file/Files#isDirectory(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z"
                    .to_owned(),
                1
            ),
            (
                "java/nio/file/Files#isRegularFile(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z"
                    .to_owned(),
                1
            ),
            (
                "java/nio/file/Files#readAttributes(Ljava/nio/file/Path;Ljava/lang/Class;[Ljava/nio/file/LinkOption;)Ljava/nio/file/attribute/BasicFileAttributes;"
                    .to_owned(),
                1
            ),
        ]
    );
}

/// `Path.toRealPath()` of absolute paths, and `Path.equals`/`hashCode`:
/// `realPaths` printed this on JDK 25
/// with `base` set to the JVM's working directory. In the runtime `base` stays
/// `/horizon/game/w`, an absolute directory the probe makes inside the game directory
/// (review round 3: it was `/w`, which the runtime now counts as outside its roots).
#[test]
fn real_paths_answer_like_jdk_25() {
    let fixture = Fixture::build("read-attributes-real", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(
        fixture.text_on(&mut host, "realPaths"),
        "true,true|NoSuchFileException:<base>/d/missing|true,false,false,94772,1554"
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}

/// Review round 3: a path below a regular file is counted (JDK 25 printed
/// `FileSystemException:<base>/d/x.toml/y: Not a directory`), and the probe's use of the
/// counted text is refused.
#[test]
fn real_path_under_a_file_is_counted() {
    let fixture = Fixture::build("read-attributes-under-file", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    let error = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "realPathUnderFile",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "unknown value from counted host call java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String; was used"
    );
    assert_eq!(
        host.unknown_host_calls(),
        vec![
            (
                "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;".to_owned(),
                1
            ),
            (
                "java/nio/file/Path#toRealPath([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;"
                    .to_owned(),
                1
            ),
        ]
    );
}

/// A file's size (the model keeps text, not bytes or a charset), its times and
/// its inode are not the model's to know: each is counted, never answered.
#[test]
fn sizes_times_and_file_keys_are_counted() {
    let fixture = Fixture::build("read-attributes-counted", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    assert_eq!(fixture.text_on(&mut host, "counted"), "true");
    let calls = host.unknown_host_calls();
    for member in [
        "java/nio/file/attribute/BasicFileAttributes#size()J",
        "java/nio/file/attribute/BasicFileAttributes#lastModifiedTime()Ljava/nio/file/attribute/FileTime;",
        "java/nio/file/attribute/BasicFileAttributes#fileKey()Ljava/lang/Object;",
    ] {
        assert!(
            calls
                .iter()
                .any(|(call, count)| call == member && *count == 1),
            "{member} not counted once: {calls:?}"
        );
    }
    assert_eq!(host.unknown_host_call_count(), 3, "{calls:?}");
}
