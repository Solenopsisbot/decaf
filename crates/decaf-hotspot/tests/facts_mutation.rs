//! End-to-end `facts.bin` cache mutation checks during a live Fabric launch.
//!
//! 1. Replacing the cached `.factsbin` file atomically (temp file in the same directory +
//!    `sync_all` + `rename`) while a launch is running leaves the live mapping bound to its
//!    original inode, so the launch finishes cleanly (not `refused`).
//! 2. Mutating the mapped `.factsbin` file in place while a launch is running is caught by
//!    end-of-launch `fstat` + XXH64 re-verification: both `run` and `--facts-json` exit 0
//!    with valid JSON whose `verdict` is `refused`, with `POISONED_BY_FACTS` counted once.
//!
//! Needs the real Fabric shims (`DECAF_FABRIC_CP`, optionally `DECAF_FABRIC_FACTS`), enforced
//! when `DECAF_REQUIRE_MIXIN=1` is set (same contract as `tests/lazy_parse_report.rs`).

use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

const POISONED_BY_FACTS: &str =
    "decaf: facts.bin changed on disk during launch; bridge session poisoned";

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work(name: &str) -> Work {
    let dir = std::env::temp_dir().join(format!("decaf-facts-mut-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Work(dir)
}

struct Inputs {
    cp: String,
    facts: PathBuf,
}

fn inputs() -> Option<Inputs> {
    let Some(cp) = std::env::var("DECAF_FABRIC_CP").ok() else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(),
            "DECAF_REQUIRE_MIXIN is set but DECAF_FABRIC_CP is not; source scripts/build.sh"
        );
        eprintln!("skipped: DECAF_FABRIC_CP is unset");
        return None;
    };
    let facts = std::env::var_os("DECAF_FABRIC_FACTS").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("facts/fabric.txt"),
        PathBuf::from,
    );
    Some(Inputs { cp, facts })
}

fn compile_mod_jar(work: &Path) -> PathBuf {
    let src = work.join("src/m");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("Main.java"),
        "package m;\npublic class Main { public static void init() {} }\n",
    )
    .unwrap();
    let out = work.join("classes");
    let compiled = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-d"])
        .arg(&out)
        .arg(src.join("Main.java"))
        .output()
        .expect("javac");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        json!({"schemaVersion": 1, "id": "factsmut", "version": "1",
               "entrypoints": {"main": ["m.Main::init"]}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    zip.start_file("m/Main.class", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fs::read(out.join("m/Main.class")).unwrap())
        .unwrap();
    let jar_path = work.join("main.jar");
    fs::write(&jar_path, zip.finish().unwrap().into_inner()).unwrap();
    jar_path
}

fn find_factsbin(cache_dir: &Path) -> PathBuf {
    fs::read_dir(cache_dir.join("facts"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "factsbin"))
        .expect("cached .factsbin file")
}

fn launch_with_hook(
    inputs: &Inputs,
    cache_dir: &Path,
    tmp: &Path,
    jar: &Path,
    census: bool,
    hook: impl FnOnce(),
) -> (std::process::ExitStatus, Value) {
    // Clear any leftover temp dir from a previous case so our poll observes this launch's resolve.
    for entry in fs::read_dir(tmp).unwrap().flatten() {
        let _ = fs::remove_dir_all(entry.path());
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .env("TMPDIR", tmp)
        .env("DECAF_CACHE_DIR", cache_dir)
        .env_remove("DECAF_FACTS_CACHE")
        .args(["run", "--kind", "fabric", "--facts"])
        .arg(&inputs.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(jar)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if census {
        command.arg("--facts-json");
    }
    let mut child = command.spawn().unwrap();
    let started = std::time::Instant::now();
    loop {
        let resolved = fs::read_dir(tmp)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("decaf-fabric-"));
        if resolved {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "launch ended before resolve was seen"
        );
        assert!(started.elapsed().as_secs() < 120, "resolve never finished");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    hook();
    assert!(
        child.try_wait().unwrap().is_none(),
        "hook ran after the launch already exited"
    );
    let out = child.wait_with_output().unwrap();
    let report = out
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice::<Value>(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "no JSON report (exit {}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            )
        });
    (out.status, report)
}

fn counted(report: &Value, census: bool) -> std::collections::BTreeMap<String, u64> {
    if census {
        serde_json::from_value(report["counted_calls"].clone()).unwrap()
    } else {
        report["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row[0].as_str().unwrap().to_owned(),
                    row[1].as_u64().unwrap(),
                )
            })
            .collect()
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn facts_bin_atomic_rename_stays_clean_and_in_place_mutation_refuses_report() {
    let Some(inputs) = inputs() else {
        return;
    };
    let work = work("e2e");
    let jar = compile_mod_jar(&work.0);
    let cache_dir = work.0.join("cache");
    let tmp = work.0.join("tmp");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&tmp).unwrap();

    // 1. Seed the cache with a normal control run.
    let (status, report) = launch_with_hook(&inputs, &cache_dir, &tmp, &jar, false, || {});
    assert!(status.success(), "{report}");
    assert_ne!(report["verdict"], "refused", "{report}");
    let bin_file = find_factsbin(&cache_dir);
    let good_bytes = fs::read(&bin_file).unwrap();

    // 2. Concurrent temp+fsync+rename replacement during launch: live mapping stays intact.
    let (status, report) = launch_with_hook(&inputs, &cache_dir, &tmp, &jar, false, || {
        let mut stage = tempfile::NamedTempFile::new_in(bin_file.parent().unwrap()).unwrap();
        stage.write_all(&good_bytes).unwrap();
        stage.as_file().sync_all().unwrap();
        stage.persist(&bin_file).unwrap();
    });
    assert!(status.success(), "{report}");
    assert_ne!(
        report["verdict"], "refused",
        "atomic rename replacement must leave live launch clean: {report}"
    );
    assert_eq!(
        counted(&report, false).get(POISONED_BY_FACTS),
        None,
        "{report}"
    );

    // 3. In-place mutation of the mapped .factsbin during launch: both `run` and `--facts-json`
    //    must report `verdict: "refused"` and count `POISONED_BY_FACTS` once.
    for census in [false, true] {
        // Restore a clean cache inode atomically before each run so the child maps valid bytes.
        let mut restore = tempfile::NamedTempFile::new_in(bin_file.parent().unwrap()).unwrap();
        restore.write_all(&good_bytes).unwrap();
        restore.as_file().sync_all().unwrap();
        restore.persist(&bin_file).unwrap();

        let (status, report) = launch_with_hook(&inputs, &cache_dir, &tmp, &jar, census, || {
            let mut mutated = good_bytes.clone();
            let off_strings = u32::from_le_bytes(mutated[60..64].try_into().unwrap()) as usize;
            mutated[off_strings] ^= 0x01;
            let mut f = fs::OpenOptions::new().write(true).open(&bin_file).unwrap();
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(&mutated).unwrap();
            f.sync_all().unwrap();
        });
        assert!(status.success(), "census={census}: exit {status}: {report}");
        assert_eq!(
            report["verdict"], "refused",
            "census={census}: in-place facts.bin mutation must refuse verdict: {report}"
        );
        let counts = counted(&report, census);
        assert_eq!(
            counts.get(POISONED_BY_FACTS),
            Some(&1),
            "census={census}: expected POISONED_BY_FACTS counted once: {report}"
        );
        if census {
            assert!(
                report["reason"]
                    .as_str()
                    .is_some_and(|why| why.starts_with(POISONED_BY_FACTS)),
                "census={census}: {report}"
            );
        } else {
            assert!(
                report["report_refused"]
                    .as_str()
                    .is_some_and(|why| why.starts_with(POISONED_BY_FACTS)),
                "{report}"
            );
            assert!(
                report["bridge_poisoned"]
                    .as_str()
                    .is_some_and(|why| why.starts_with(POISONED_BY_FACTS)),
                "{report}"
            );
        }
    }
}
