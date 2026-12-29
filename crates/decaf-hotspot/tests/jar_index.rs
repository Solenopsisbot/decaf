//! Scale-2 (docs/hotspot/scale.md): `ModClassLoader`'s jar index answers every
//! `findResource` exactly as `URLClassLoader` does. The probe (`java/decaf/rt/fixtures/
//! IndexProbe.java`) builds crafted jars (Class-Path chains, an absent jar, another scheme,
//! a cycle, a duplicate URL, directory entries, a multi-release jar) and compares both answers
//! for every entry name under several class path orders. With `DECAF_INDEX_CORPUS` set to a
//! directory of jars (the Fabric corpus), that directory is one more class path, both ways.
use std::path::Path;
use std::process::Command;

#[test]
fn jar_index_answers_what_url_class_loader_answers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let java = root.join("java");
    let scratch = root
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("scratch")
        .join(format!("jar-index-{}", std::process::id()));
    let classes = scratch.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-sourcepath"])
        .arg(&java)
        .arg("-d")
        .arg(&classes)
        .arg(java.join("decaf/rt/JarIndex.java"))
        .arg(java.join("decaf/rt/fixtures/IndexProbe.java"))
        .output()
        .expect("javac");
    assert!(
        javac.status.success(),
        "{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let mut probe = Command::new("java");
    probe
        .arg("-cp")
        .arg(&classes)
        .arg("decaf.rt.IndexProbe")
        .arg(scratch.join("jars"));
    let corpus = std::env::var_os("DECAF_INDEX_CORPUS");
    if let Some(corpus) = &corpus {
        probe.arg(corpus);
    }
    let out = probe.output().expect("java");
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    eprintln!("{stdout}");
    assert!(stdout.contains("identical"));
    // The crafted orders, plus the corpus in name order and reversed.
    let orders = if corpus.is_some() { 9 } else { 7 };
    assert!(
        stdout.contains(&format!("{orders} class paths")),
        "{stdout}"
    );
}

#[test]
fn fabric_parent_first_matches_reference() {
    run_probe("fabric", "ParentFirstProbe", "identical");
}

#[test]
fn first_game_requests_keep_their_stage_across_threads() {
    run_probe("sandbox", "GameTouchProbe", "passed");
}

#[test]
fn possible_game_use_is_sticky_and_needs_no_trace() {
    run_probe("sandbox", "GamePossibleProbe", "passed");
}

#[test]
fn only_the_reviewed_ksyxis_lookups_are_known() {
    run_probe("fabric", "KsyxisLookupsProbe", "passed");
}

#[test]
fn only_the_reviewed_friends_and_foes_request_is_known() {
    run_probe("fabric", "FoesLookupProbe", "passed");
}

fn run_probe(package: &str, probe: &str, expected: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let java = root.join("java");
    let scratch = root
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("scratch")
        .join(format!("{probe}-{}", std::process::id()));
    let classes = scratch.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-sourcepath"])
        .arg(&java)
        .arg("-d")
        .arg(&classes)
        .arg(java.join(format!("decaf/rt/{package}/fixtures/{probe}.java")))
        .output()
        .expect("javac");
    assert!(
        javac.status.success(),
        "{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let out = Command::new("java")
        .arg("-cp")
        .arg(&classes)
        .arg(format!("decaf.rt.{package}.{probe}"))
        .output()
        .expect("java");
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    eprintln!("{stdout}");
    assert!(stdout.contains(expected), "{stdout}");
}
