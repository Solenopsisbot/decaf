//! lazyparse (docs/hotspot/scale.md): a jar read lazily keeps a summary of each class and
//! drops the parse; this checks, over every real jar the sandbox payloads fetch, that the
//! summary answers what the full parse answers and that the class parsed again is the class
//! the eager read parsed (`horizon_native_java::lazy_parse_equivalence`).
//!
//! The jars: `scratch/libs`, `scratch/gamelibs` and `scratch/jars` (fetched by
//! `scripts/fetch_inputs.sh`), plus every directory in `DECAF_LAZYPARSE_CORPUS` (a path list
//! of absolute directories, walked to any depth, since cargo runs tests from the crate
//! directory; the gates point it at the Fabric scale corpus). Without any jar the test is skipped, unless
//! `DECAF_REQUIRE_MIXIN=1` says the inputs were fetched.
use std::path::{Path, PathBuf};

fn jars() -> Vec<PathBuf> {
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch");
    let mut dirs: Vec<PathBuf> = ["libs", "gamelibs", "jars"]
        .iter()
        .map(|dir| scratch.join(dir))
        .collect();
    if let Some(extra) = std::env::var_os("DECAF_LAZYPARSE_CORPUS") {
        dirs.extend(std::env::split_paths(&extra));
    }
    let mut jars = Vec::new();
    for dir in dirs {
        collect(&dir, &mut jars);
    }
    jars.sort();
    jars
}

/// Every `.jar` under `dir`, at any depth (the scale corpus keeps its jars in
/// subdirectories). A directory that does not exist adds nothing.
fn collect(dir: &Path, jars: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, jars);
        } else if path.extension().is_some_and(|ext| ext == "jar") {
            jars.push(path);
        }
    }
}

#[test]
fn every_fetched_jar_reads_the_same_lazily_and_eagerly() {
    let jars = jars();
    if jars.is_empty() {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(),
            "DECAF_REQUIRE_MIXIN is set but no fetched jar was found; source fetch_inputs.sh"
        );
        eprintln!("no fetched jars; lazyparse corpus equivalence skipped");
        return;
    }
    let (mut classes, mut dropped, mut kept, mut errors) = (0, 0, 0, 0);
    let mut failures = Vec::new();
    for jar in &jars {
        match horizon_native_java::lazy_parse_equivalence(jar) {
            Ok(check) => {
                classes += check.classes;
                dropped += check.dropped;
                kept += check.kept_parsed;
                // A jar both reads refuse with the same error is equivalent too; count it so
                // a corpus that silently stopped reading shows up in the summary line.
                errors += usize::from(check.error.is_some());
            }
            Err(difference) => failures.push(format!("{}: {difference}", jar.display())),
        }
    }
    eprintln!(
        "lazyparse equivalence: {} jars, {classes} classes ({dropped} dropped and re-parsed, \
         {kept} kept parsed), {errors} jars refused identically by both reads",
        jars.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        dropped > 0,
        "no class was dropped: the lazy read did not run"
    );
}
