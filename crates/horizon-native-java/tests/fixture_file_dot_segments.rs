//! File calls on paths with `.` and `..` segments (docs/hotspot/sandbox.md, "Dot segments").
//! `new File("./config/x.json")`, `Path.of(".")` and `Paths.get("config", "..", "x")` reach the
//! same file as their plain spellings, and the mod's own spelling stays in every text it can
//! read back: the path, its parent and name, the absolute path, listed children and exception
//! messages. The model answers them where its tree shows what the kernel does with each dot
//! segment, and a `..` only where the folder it leaves is shown to be no link. One probe
//! (`fixtures/file-dot-segments`) runs in the model, over a folder holding what the probe makes
//! itself below the empty `config/`; `java-25.txt` is what Java 25 printed for it.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/file-dot-segments/demo/Probe.java");
const JAVA_25: &str = include_str!("fixtures/file-dot-segments/java-25.txt");

const METHODS: [&str; 6] = [
    "spelling", "reads", "contents", "errors", "listing", "changes",
];

/// What Java 25 printed for `method` (`java-25.txt`).
fn jdk(method: &str) -> &'static str {
    JAVA_25
        .lines()
        .find_map(|line| line.strip_prefix(method)?.strip_prefix('\t'))
        .unwrap_or_else(|| panic!("no recorded answer for {method}"))
}

#[test]
fn dotted_paths_answer_as_the_jdk_does_and_keep_their_spelling() {
    let fixture = Fixture::build("file-dot-segments", &[("demo/Probe.java", PROBE)]);
    let mut wrong = Vec::new();
    for method in METHODS {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let model = fixture.text_on(&mut host, method);
        let real = jdk(method).replace("$G", "/horizon/game");
        let model = model.replace("$G", "/horizon/game");
        if model != real || host.unknown_host_call_count() != 0 {
            wrong.push(format!(
                "{method}\n model {model}\n jdk   {real}\n counted {:?}",
                host.unknown_host_calls()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_unproven_dot_segment_stays_counted() {
    let fixture = Fixture::build("file-dot-segments-counted", &[("demo/Probe.java", PROBE)]);
    let exists = "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z";
    for (method, counted) in [
        ("missingParent", "java/io/File#exists()Z"),
        ("missingDot", "java/io/File#exists()Z"),
        ("fileParent", exists),
        ("fileDot", "java/io/File#exists()Z"),
        ("outOfGame", "java/io/File#exists()Z"),
        ("aboveGame", exists),
        ("outsideRoots", "java/io/File#exists()Z"),
        ("rootDot", "java/io/File#exists()Z"),
        (
            "emptySegment",
            "java/io/FileReader#<init>(Ljava/lang/String;)V",
        ),
        ("modsAbsolute", "java/io/File#exists()Z"),
        ("mkdirsAcrossMissing", "java/io/File#mkdirs()Z"),
        (
            "createAcrossMissing",
            "java/nio/file/Files#createDirectories(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
        ),
        ("deleteDirectoryDot", "java/io/File#delete()Z"),
        (
            "filesDeleteDot",
            "java/nio/file/Files#delete(Ljava/nio/file/Path;)V",
        ),
        (
            "deleteDotDot",
            "java/nio/file/Files#deleteIfExists(Ljava/nio/file/Path;)Z",
        ),
        ("lengthDot", "java/io/File#length()J"),
        ("uri", "java/nio/file/Path#toUri()Ljava/net/URI;"),
        ("seededDotDot", "java/io/File#exists()Z"),
        ("modsRelative", exists),
        (
            "realPathNoFollow",
            "java/nio/file/Path#toRealPath([Ljava/nio/file/LinkOption;)Ljava/nio/file/Path;",
        ),
        (
            "readerDirectory",
            "java/nio/file/Files#newBufferedReader(Ljava/nio/file/Path;)Ljava/io/BufferedReader;",
        ),
        (
            "sameFile",
            "java/nio/file/Files#isSameFile(Ljava/nio/file/Path;Ljava/nio/file/Path;)Z",
        ),
        (
            "channel",
            "java/nio/channels/FileChannel#open(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/nio/channels/FileChannel;",
        ),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture.text_on(&mut host, "reads");
        assert_eq!(host.unknown_host_call_count(), 0, "setup");
        let _ =
            fixture
                .jar
                .invoke_method_with_args("demo/Probe", method, "()V", None, &[], &mut host);
        let calls = host.unknown_host_calls();
        assert!(
            calls.iter().any(|(call, _)| call == counted),
            "{method}: {counted} not counted ({calls:?})"
        );
    }
}

/// A `..` leaving a folder the launch's install view lists as `dir` is answered: the list's
/// script writes `dir config` only for a folder that is no link.
#[test]
fn a_listed_folder_answers_a_dot_dot_leaving_it() {
    let fixture = Fixture::build("file-dot-segments-listed", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(StdHost::new());
    host.declare_listed_folders(["config"]);
    let _ = fixture.text_on(&mut host, "reads");
    let _ = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "seededDotDot",
        "()V",
        None,
        &[],
        &mut host,
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
}
