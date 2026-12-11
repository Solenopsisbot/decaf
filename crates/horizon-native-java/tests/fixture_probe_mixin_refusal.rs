//! The probe CLI refuses a pack with Mixin before any of its Java runs (r20fix2,
//! `src/pack_mixins.rs`): the jar and every `--link`ed jar are checked, in `--json` and
//! `--parity-facts` mode alike, and the refusal is a `load` stop, which the census
//! (`tools/real_mod_corpus.py`) and the parity board (`tools/hotspot_parity.py`) read as a
//! refusal. The same jar with no Mixin beside it runs.

#[path = "support/scratch.rs"]
mod scratch;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use zip::write::SimpleFileOptions;

/// A Fabric jar whose `main` entrypoint prints `a ran`.
fn runnable_jar(root: &Path) -> PathBuf {
    let src = root.join("src/demo");
    let classes = root.join("classes");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&classes).unwrap();
    fs::write(
        src.join("Main.java"),
        "package demo;\npublic final class Main { public void onInitialize() { System.out.println(\"a ran\"); } }\n",
    )
    .unwrap();
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let status = Command::new(javac)
        .args(["--release", "17", "-d"])
        .arg(&classes)
        .arg(src.join("Main.java"))
        .status()
        .unwrap();
    assert!(status.success(), "javac failed");
    let jar = root.join("a.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
    let options = SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(
        br#"{"schemaVersion":1,"id":"a","version":"1.0","entrypoints":{"main":["demo.Main"]}}"#,
    )
    .unwrap();
    zip.start_file("demo/Main.class", options).unwrap();
    zip.write_all(&fs::read(classes.join("demo/Main.class")).unwrap())
        .unwrap();
    zip.finish().unwrap();
    jar
}

/// A jar that declares a Mixin config (rule (a)) and a `server` entrypoint (its class is absent:
/// nothing gets as far as loading it).
fn mixin_jar(root: &Path) -> PathBuf {
    let jar = root.join("b-mixin.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
    let options = SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(br#"{"schemaVersion":1,"id":"b","version":"1.0","entrypoints":{"server":["demo.BServer"]},"mixins":["b.mixins.json"]}"#)
        .unwrap();
    zip.finish().unwrap();
    jar
}

/// The probe's exit code and its last JSON line.
fn probe(args: &[&std::ffi::OsStr]) -> (Option<i32>, serde_json::Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_horizon-native-java"))
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .unwrap_or_else(|| panic!("no JSON line: {stdout}"));
    (output.status.code(), serde_json::from_str(line).unwrap())
}

const REFUSAL: &str = "the interpreter cannot apply Mixin, so it runs no pack with any: b-mixin.jar: fabric.mod.json declares Mixin configs (\"mixins\": [\"b.mixins.json\"])";

#[test]
fn a_linked_mixin_jar_refuses_the_run_at_load() {
    let root = scratch::Scratch::new("probe-mixin-refusal");
    let a = runnable_jar(&root);
    let b = mixin_jar(&root);

    // The control: the jar alone runs.
    let (code, report) = probe(&[a.as_os_str(), "main".as_ref(), "--json".as_ref()]);
    assert_eq!(
        (code, &report["status"]),
        (Some(0), &"ok".into()),
        "{report}"
    );
    assert_eq!(report["verdict"], "ran-clean", "{report}");

    for mode in ["--json", "--parity-facts"] {
        let (code, report) = probe(&[
            mode.as_ref(),
            a.as_os_str(),
            "main".as_ref(),
            "--link".as_ref(),
            b.as_os_str(),
        ]);
        assert_eq!(code, Some(1), "{mode}: {report}");
        assert_eq!(
            report,
            serde_json::json!({"status": "error", "stage": "load", "error": REFUSAL}),
            "{mode}"
        );
    }

    // The Mixin jar as the probed jar itself, for the kind it has an entrypoint for.
    let (code, report) = probe(&["--json".as_ref(), b.as_os_str(), "server".as_ref()]);
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(
        report,
        serde_json::json!({"status": "error", "stage": "load", "error": REFUSAL})
    );
    // A kind it has no entrypoint for still answers `no entrypoint`: discovery (metadata, no
    // Java) comes first, so the parity board's walk over a jar's kinds, which stops at the first
    // other answer and runs HotSpot under that kind, is the same with or without the rule.
    let (code, report) = probe(&["--json".as_ref(), b.as_os_str(), "main".as_ref()]);
    assert_eq!(code, Some(1), "{report}");
    assert_eq!(
        (&report["stage"], &report["error"]),
        (&"discover".into(), &"no entrypoint".into()),
        "{report}"
    );
}
