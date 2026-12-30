//! General static `@Accessor` recognition and `siteOffset` enforcement for `BeaconAccessor`.
use decaf_hotspot::threads_test_support as rt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/mixin_libs.rs"]
mod mixin_libs;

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

#[test]
fn b1_configs_shim_static_accessor_rejects_plugin_refmap_parent() {
    let Some(libs) = mixin_libs::mixin_libs() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let src_dir = tmp.path().join("src");
    let classes_dir = tmp.path().join("classes");
    std::fs::create_dir_all(&classes_dir).unwrap();

    let probe_path = src_dir.join("decaf/rt/mixin/impl/ConfigsShimStaticAccessorProbe.java");
    std::fs::create_dir_all(probe_path.parent().unwrap()).unwrap();
    std::fs::write(
        &probe_path,
        include_str!("fixtures/gamemixins/ConfigsShimStaticAccessorProbe.java"),
    )
    .unwrap();
    let sample_path = src_dir.join("demo/SampleBeaconMixin.java");
    std::fs::create_dir_all(sample_path.parent().unwrap()).unwrap();
    std::fs::write(
        &sample_path,
        "package demo; public interface SampleBeaconMixin {}",
    )
    .unwrap();

    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources: Vec<PathBuf> = Vec::new();
    for dir in [
        "",
        "placeholder",
        "sandbox",
        "fabric",
        "mixin",
        "mixin/impl",
        "logging",
    ] {
        let full = if dir.is_empty() {
            crate_dir.join("java/decaf/rt")
        } else {
            crate_dir.join("java/decaf/rt").join(dir)
        };
        for entry in std::fs::read_dir(&full).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|s| s.to_str()) == Some("java") {
                sources.push(path);
            }
        }
    }
    sources.push(probe_path);
    sources.push(sample_path);

    let cp_compile = std::env::join_paths(&libs).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-cp"])
        .arg(&cp_compile)
        .arg("-d")
        .arg(&classes_dir)
        .args(&sources)
        .output()
        .expect("invoke javac");
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );

    let mut run_entries = vec![classes_dir];
    run_entries.extend(libs);
    let cp_run = std::env::join_paths(&run_entries).unwrap();
    let out = Command::new("java")
        .arg("-cp")
        .arg(&cp_run)
        .arg("decaf.rt.mixin.impl.ConfigsShimStaticAccessorProbe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "configs shimStaticAccessor checked"
    );
}
