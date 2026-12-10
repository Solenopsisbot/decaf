//! End-to-end rewrite cache (`.jarcache`) scale and mid-launch mutation checks.
//!
//! 1. A 520-jar Fabric pack (exceeding the old 256-jar caps in both `LinkedClassTable::MAX_JARS`
//!    and `RewriteCache.MAX_CLOSURE`) boots cleanly, fills the rewrite cache on cold start, and
//!    gets warm cache hits on the second launch with identical verdict and counts.
//! 2. Mutating a consulted `.jarcache` file on disk in place mid-launch is caught by end-of-launch
//!    re-verification (`Driver.verifyRewriteCache` -> `bridge::verify_rewrite_cache`): both `run`
//!    and `--facts-json` exit 0 with valid JSON whose `verdict` is `refused`, with
//!    `POISONED_BY_REWRITE_CACHE` counted once.
//!
//! Needs the real Fabric shims (`DECAF_FABRIC_CP`, optionally `DECAF_FABRIC_FACTS`), enforced
//! when `DECAF_REQUIRE_MIXIN=1` is set (same contract as `tests/facts_mutation.rs`).

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use zip::{ZipWriter, write::SimpleFileOptions};

const POISONED_BY_REWRITE_CACHE: &str =
    "decaf: rewrite cache changed on disk during launch; bridge session poisoned";

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work(name: &str) -> Work {
    let dir = std::env::temp_dir().join(format!("decaf-rwcache-{name}-{}", std::process::id()));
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

fn compile_main_jar(work: &Path, id: &str, spin_iters: u64) -> PathBuf {
    let src = work.join("src/rwmut");
    fs::create_dir_all(&src).unwrap();
    // Pure integer arithmetic loop so no sandboxed JDK call runs while we wait for the
    // warm `.jarcache` touch handshake and mutate the file in place mid-launch.
    let body = if spin_iters > 0 {
        format!(
            "package rwmut;\npublic class Main {{\n  public static volatile long sink;\n  \
             public static void init() {{\n    long acc = 1;\n    \
             for (long i = 0; i < {spin_iters}L; i++) acc = (acc * 31) ^ i;\n    \
             sink = acc;\n  }}\n}}\n"
        )
    } else {
        "package rwmut;\npublic class Main {\n  public static int sink;\n  \
         public static void init() { sink = 42; }\n}\n"
            .to_owned()
    };
    fs::write(src.join("Main.java"), body).unwrap();
    let out = work.join("classes");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).unwrap();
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
        json!({"schemaVersion": 1, "id": id, "version": "1.0.0",
               "entrypoints": {"main": ["rwmut.Main::init"]}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    zip.start_file("rwmut/Main.class", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fs::read(out.join("rwmut/Main.class")).unwrap())
        .unwrap();
    let jar_path = work.join(format!("{id}.jar"));
    fs::write(&jar_path, zip.finish().unwrap().into_inner()).unwrap();
    jar_path
}

fn make_empty_mod_jar(path: &Path, id: &str) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(
        json!({"schemaVersion": 1, "id": id, "version": "1.0.0"})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    fs::write(path, zip.finish().unwrap().into_inner()).unwrap();
}

fn counted(report: &Value, census: bool) -> BTreeMap<String, u64> {
    if census {
        report["counted_calls"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0)))
            .collect()
    } else {
        report["unknown_host_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row[0].as_str()?.to_owned(), row[1].as_u64()?)))
            .collect()
    }
}

#[test]
fn five_hundred_plus_jar_pack_boots_and_hits_rewrite_cache() {
    let Some(inputs) = inputs() else {
        return;
    };
    let dir = work("520jars");
    let cache_dir = dir.0.join("cache");
    let rw_cache = dir.0.join("rewrites");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&rw_cache).unwrap();

    let mut jars = Vec::with_capacity(520);
    jars.push(compile_main_jar(&dir.0, "bigmain", 0));
    for i in 1..520 {
        let p = dir.0.join(format!("dep-{i:03}.jar"));
        make_empty_mod_jar(&p, &format!("dep_{i:03}"));
        jars.push(p);
    }

    let run_once = || {
        let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .env("DECAF_CACHE_DIR", &cache_dir)
            .env(
                "DECAF_JVM_OPTS",
                format!("-Ddecaf.rewrite.cache={}", rw_cache.display()),
            )
            .args(["run", "--kind", "fabric", "--facts"])
            .arg(&inputs.facts)
            .env("DECAF_SPIKE_FACTS", "1")
            .arg("--cp")
            .arg(&inputs.cp)
            .args(&jars)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "exit={:?} stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let line = out
            .stdout
            .split(|&b| b == b'\n')
            .rev()
            .find(|l| !l.is_empty())
            .expect("json report");
        serde_json::from_slice::<Value>(line).expect("valid json")
    };

    let cold = run_once();
    assert_eq!(cold["status"], "ok", "{cold}");
    assert_eq!(cold["booted"], true, "{cold}");
    assert_eq!(cold["scale"]["rewrite_cache_hits"], 0, "{cold}");

    let warm = run_once();
    assert_eq!(warm["status"], "ok", "{warm}");
    assert_eq!(warm["booted"], true, "{warm}");
    assert_eq!(warm["verdict"], cold["verdict"], "{warm}");
    assert!(
        warm["scale"]["rewrite_cache_hits"].as_u64().unwrap_or(0) >= 1,
        "expected warm rewrite cache hits on 520-jar pack: {warm}"
    );
}

#[test]
fn rewrite_cache_mutation_mid_launch_poisons_session() {
    let Some(inputs) = inputs() else {
        return;
    };
    let dir = work("mutate");
    let cache_dir = dir.0.join("cache");
    let rw_cache = dir.0.join("rewrites");
    let tmp = dir.0.join("tmp");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::create_dir_all(&rw_cache).unwrap();
    fs::create_dir_all(&tmp).unwrap();

    // Pure arithmetic loop (~500-900 ms) inside Main.init gives our harness a clean window
    // right after JarCache.read() touches the `.jarcache` file to mutate it before launch end.
    let jar = compile_main_jar(&dir.0, "rwmut", 400_000_000);

    // 1. Prime the rewrite cache cleanly.
    let prime = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .env("TMPDIR", &tmp)
        .env("DECAF_CACHE_DIR", &cache_dir)
        .env(
            "DECAF_JVM_OPTS",
            format!("-Ddecaf.rewrite.cache={}", rw_cache.display()),
        )
        .args(["run", "--kind", "fabric", "--facts"])
        .arg(&inputs.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(&jar)
        .output()
        .unwrap();
    assert!(
        prime.status.success(),
        "prime failed: {}",
        String::from_utf8_lossy(&prime.stderr)
    );
    let cache_file = fs::read_dir(&rw_cache)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "jarcache"))
        .expect("primed .jarcache file");
    let original_bytes = fs::read(&cache_file).unwrap();
    let old_mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);

    // 2. On warm launches (both normal report and --facts-json), wait for JarCache.read() to
    //    touch the cache file, mutate it in place, and assert the run is poisoned as `refused`.
    for census in [false, true] {
        fs::write(&cache_file, &original_bytes).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&cache_file)
            .unwrap()
            .set_modified(old_mtime)
            .unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
        cmd.env("TMPDIR", &tmp)
            .env("DECAF_CACHE_DIR", &cache_dir)
            .env(
                "DECAF_JVM_OPTS",
                format!("-Ddecaf.rewrite.cache={}", rw_cache.display()),
            )
            .args(["run", "--kind", "fabric", "--facts"])
            .arg(&inputs.facts)
            .env("DECAF_SPIKE_FACTS", "1")
            .arg("--cp")
            .arg(&inputs.cp)
            .arg(&jar)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if census {
            cmd.arg("--facts-json");
        }
        let mut child = cmd.spawn().unwrap();
        let started = std::time::Instant::now();
        loop {
            let mtime = fs::metadata(&cache_file).unwrap().modified().unwrap();
            if mtime > old_mtime {
                break;
            }
            assert!(
                child.try_wait().unwrap().is_none(),
                "child exited before reading/touching warm .jarcache"
            );
            assert!(
                started.elapsed().as_secs() < 120,
                "warm cache read timed out"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "child exited before mid-launch cache mutation"
        );
        let mut mutated = original_bytes.clone();
        *mutated.last_mut().unwrap() ^= 0x5A;
        fs::write(&cache_file, &mutated).unwrap();

        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "census={census}: expected exit 0 with refused verdict, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let line = out
            .stdout
            .split(|&b| b == b'\n')
            .rev()
            .find(|l| !l.is_empty())
            .expect("json report");
        let report: Value = serde_json::from_slice(line).expect("valid json");
        assert_eq!(report["verdict"], "refused", "census={census}: {report}");
        let counts = counted(&report, census);
        assert_eq!(
            counts.get(POISONED_BY_REWRITE_CACHE),
            Some(&1),
            "census={census}: expected POISONED_BY_REWRITE_CACHE counted once: {report}"
        );
        if census {
            assert!(
                report["reason"]
                    .as_str()
                    .is_some_and(|r| r.starts_with(POISONED_BY_REWRITE_CACHE)),
                "census reason: {report}"
            );
        } else {
            assert!(
                report["report_refused"]
                    .as_str()
                    .is_some_and(|r| r.starts_with(POISONED_BY_REWRITE_CACHE)),
                "report_refused: {report}"
            );
            assert!(
                report["bridge_poisoned"]
                    .as_str()
                    .is_some_and(|r| r.starts_with(POISONED_BY_REWRITE_CACHE)),
                "bridge_poisoned: {report}"
            );
        }
    }
}
