//! General static `@Accessor` recognition and `siteOffset` enforcement for `BeaconAccessor`.
use decaf_hotspot::threads_test_support as rt;
use std::process::Command;

#[test]
fn beacon_accessor_accepts_any_matching_static_accessor_and_enforces_site_offset() {
    let tmp = tempfile::tempdir().unwrap();
    let classes = rt::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/fabric/BeaconAccessorProbe.java",
        include_str!("fixtures/gamemixins/BeaconAccessorProbe.java"),
    );
    let out = Command::new("java")
        .arg("-cp")
        .arg(&classes)
        .arg("decaf.rt.fabric.BeaconAccessorProbe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "beacon accessor checked"
    );
}
