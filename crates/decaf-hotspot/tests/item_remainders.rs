//! BCLib's `ItemAccessor` (docs/hotspot/fabric.md, "BCLib's potion remainder"): the lowering takes
//! the two cast/invoke pairs of the shipped `BCLib.onInitialize`, from the shipped files alone.
//! The probe reads and rewrites class files only. The bridge's side has its own tests.
use decaf_hotspot::threads_test_support as rt;
use std::{ffi::OsStr, process::Command};

fn probe(args: &[&OsStr]) {
    let tmp = tempfile::tempdir().unwrap();
    let classes = rt::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/fabric/ItemRemaindersProbe.java",
        include_str!("fixtures/gamemixins/ItemRemaindersProbe.java"),
    );
    let out = Command::new("java")
        .arg("-cp")
        .arg(&classes)
        .arg("decaf.rt.fabric.ItemRemaindersProbe")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "item remainders checked"
    );
}

#[test]
fn only_the_callers_two_pairs_are_lowered() {
    probe(&[]);
}

#[test]
#[ignore = "requires DECAF_BCLIB_JAR, bclib-26.302.2.jar"]
fn the_shipped_files_are_the_pinned_ones() {
    let jar = std::env::var_os("DECAF_BCLIB_JAR").expect("set DECAF_BCLIB_JAR");
    probe(&[jar.as_os_str()]);
}
