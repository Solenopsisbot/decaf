//! I1 (docs/hotspot/island.md): the game-class island's checks that need no game jar.
//!
//! The island's real test reads the player's game jar and runs the 198-mod pack's Mixins
//! (`tests/island/run.sh`, `ref.sh`, `controls.sh`, Java only, on the maintainer's machine:
//! the jar is never uploaded, see tests/island/README.md). What runs here, everywhere:
//!
//! * the committed declaration (`data/island/shapes-26.3.txt`) parses as the runtime parses it,
//!   names only classes the pinned jar holds (`data/server-26.3-entries.txt`), and pins the same
//!   jar the entry index was taken from;
//! * nothing under tests/island is game, JDK or mod code: no class or jar files, and the
//!   expected fingerprint is a hash, never the fingerprint text;
//! * the island package compiles with the runtime, and `IslandSelfTest` passes on synthetic
//!   classes (declaration errors, the class pass's fixed point, the handler pass, edge shapes).
//!
//! The compile and self-test need the Mixin runtime (`scripts/fetch_mixin.sh`, as tests/mixin.rs);
//! without it they say so and pass, and `DECAF_REQUIRE_MIXIN=1` fails instead.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/mixin_libs.rs"]
mod mixin_libs;
use mixin_libs::mixin_libs;

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The declaration's lines, split on whitespace, without comments and blank lines.
fn declaration() -> Vec<Vec<String>> {
    let text = fs::read_to_string(crate_dir().join("data/island/shapes-26.3.txt")).unwrap();
    assert_eq!(text.lines().next(), Some("# decaf island 1"), "header");
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().map(str::to_owned).collect())
        .collect()
}

#[test]
fn declaration_names_classes_of_the_pinned_jar() {
    let entries: BTreeSet<String> =
        fs::read_to_string(crate_dir().join("data/server-26.3-entries.txt"))
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(str::to_owned)
            .collect();
    let roots = fs::read_to_string(crate_dir().join("src/loader/builtin_roots.rs")).unwrap();
    let index_sha = roots
        .split("INDEX_GAME_JAR_SHA256: &str =")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .expect("INDEX_GAME_JAR_SHA256 in builtin_roots.rs");

    let mut classes = 0;
    let mut sha = None;
    for line in declaration() {
        match line[0].as_str() {
            "game-jar-sha256" => sha = Some(line[1].clone()),
            "bundler-entry" => assert_eq!(line[1], "META-INF/versions/26.3/server-26.3.jar"),
            "library" => {
                assert!(line[1].starts_with("META-INF/libraries/"), "{}", line[1]);
                assert_eq!(line[2].len(), 64, "{}", line[2]);
            }
            "class" | "slice" | "identity" | "edge" | "singleton" => {
                let entry = format!("{}.class", line[1].replace('.', "/"));
                assert!(
                    entries.contains(&entry),
                    "{} {}: not in the pinned jar",
                    line[0],
                    line[1]
                );
                if line[0] == "class" {
                    classes += 1;
                }
            }
            // I2: the members the host may route to the island (`entry`, every member of the
            // class) and the game statics an island rule reads (`guard`): both name pinned-jar
            // classes; neither is an island class by itself.
            "entry" | "guard" => {
                let entry = format!("{}.class", line[1].replace('.', "/"));
                assert!(
                    entries.contains(&entry),
                    "{} {}: not in the pinned jar",
                    line[0],
                    line[1]
                );
            }
            "island" | "version" => {}
            other => panic!("unknown line kind {other}"),
        }
    }
    assert_eq!(
        sha.as_deref(),
        Some(index_sha),
        "the island pins the index's jar"
    );
    assert_eq!(classes, 93, "island 1 is the shapes closure (S1)");
}

#[test]
fn no_game_or_mod_code_is_committed_under_tests_island() {
    let mut stack = vec![crate_dir().join("tests/island")];
    let mut fingerprints = 0;
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                !(name.ends_with(".class") || name.ends_with(".jar") || name.ends_with(".zip")),
                "binary under tests/island: {}",
                path.display()
            );
            // I1 review P3-1: renamed or encoded class and archive bytes too.
            if let Some(what) = binary_content(&fs::read(&path).unwrap()) {
                panic!("{what} under tests/island: {}", path.display());
            }
            if name.starts_with("fingerprint")
                && path
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .ends_with("expected")
            {
                // `<sha256> <line count>`: the fingerprint lists woven-class structure, so only
                // its hash is committed.
                let text = fs::read_to_string(&path).unwrap();
                let fields: Vec<&str> = text.split_whitespace().collect();
                assert!(
                    name == "fingerprint.sha256"
                        && fields.len() == 2
                        && fields[0].len() == 64
                        && fields[0].bytes().all(|b| b.is_ascii_hexdigit())
                        && fields[1].parse::<u32>().is_ok(),
                    "{} must hold only a hash and a line count",
                    path.display()
                );
                fingerprints += 1;
            }
        }
    }
    assert!(
        fingerprints >= 1,
        "an expected fingerprint hash is committed"
    );
}

/// What in `bytes` looks like class or archive bytes, raw or base64-encoded: the class magic
/// `CA FE BA BE`, a zip local header `PK\x03\x04`, `yv66vg` (the class magic in base64), `UEsDB`
/// (a zip header in base64), or a base64 run of 120 characters or more.
fn binary_content(bytes: &[u8]) -> Option<&'static str> {
    if bytes.windows(4).any(|w| w == [0xCA, 0xFE, 0xBA, 0xBE]) {
        return Some("class magic");
    }
    if bytes.windows(4).any(|w| w == b"PK\x03\x04") {
        return Some("zip header");
    }
    for (needle, what) in [
        (&b"yv66vg"[..], "base64 class magic"),
        (&b"UEsDB"[..], "base64 zip header"),
    ] {
        if bytes.windows(needle.len()).any(|w| w == needle) {
            return Some(what);
        }
    }
    let base64 = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    let mut run = 0;
    for b in bytes {
        run = if base64(b) { run + 1 } else { 0 };
        if run >= 120 {
            return Some("a long base64 run");
        }
    }
    None
}

#[test]
fn binary_content_scan_finds_encoded_bytes() {
    assert_eq!(binary_content(b"plain text 0123"), None);
    assert_eq!(
        binary_content(&[0, 0xCA, 0xFE, 0xBA, 0xBE]),
        Some("class magic")
    );
    assert_eq!(binary_content(b"xxPK\x03\x04"), Some("zip header"));
    assert_eq!(
        binary_content(b"a yv66vgAAAA b"),
        Some("base64 class magic")
    );
    assert_eq!(binary_content(&[b'A'; 120]), Some("a long base64 run"));
    assert_eq!(binary_content(&[b'A'; 119]), None);
}

fn javac(cp: &str, sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-cp", cp, "-d"])
        .arg(out)
        .args(sources)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

fn java_sources(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "java"))
        .collect()
}

#[test]
fn island_package_compiles_and_passes_its_self_test() {
    let Some(libs) = mixin_libs() else { return };
    let work = std::env::temp_dir().join(format!("decaf-island-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let (rt_out, test_out) = (work.join("rt"), work.join("selftest"));
    fs::create_dir_all(&rt_out).unwrap();
    fs::create_dir_all(&test_out).unwrap();

    let rt = crate_dir().join("java/decaf/rt");
    // The island needs Weaving and the Mixin weaver, which need the rest of the runtime core
    // (the dirs tests/mixin.rs compiles, without the logging binding).
    let sources: Vec<PathBuf> = [
        "",
        "sandbox",
        "fabric",
        "mixin",
        "mixin/impl",
        "logging",
        "island",
    ]
    .into_iter()
    .flat_map(|d| java_sources(&rt.join(d)))
    .collect();
    let libs_cp = std::env::join_paths(&libs).unwrap().into_string().unwrap();
    javac(&libs_cp, &sources, &rt_out);
    let rt_cp = format!("{}:{libs_cp}", rt_out.display());
    javac(
        &rt_cp,
        &[crate_dir().join("tests/island/selftest/decaf/rt/island/IslandSelfTest.java")],
        &test_out,
    );
    // Same package as the island, so the self-test is put first on one class path.
    let out = Command::new("java")
        .args(["-cp", &format!("{}:{rt_cp}", test_out.display())])
        .arg("decaf.rt.island.IslandSelfTest")
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&work);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("ISLAND-SELFTEST OK"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
