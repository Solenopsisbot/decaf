//! Every `net/minecraft/...` class the runtime names in its source is a class 26.3 has.
//!
//! A gate that asks about a class the game does not have never closes, and nothing else fails: the
//! voxel shape gate watched `net/minecraft/Util` (26.3's is `net/minecraft/util/Util`), so a Mixin
//! on the real `Util.make` left Decaf's shape answers uncounted, and its tests used the same wrong
//! name. This checks the names against the server game jar's committed entry-name index
//! (`crates/decaf-hotspot/data/server-26.3-entries.txt`: names only, no game contents).
//!
//! What it reads: a name that is a whole string literal (`"net/minecraft/x/Y"`) or a class
//! descriptor inside one (`Lnet/minecraft/x/Y;`), outside comments and test modules (whose fixtures
//! invent classes). A name ending in `/` or `$` is a prefix, and something must start with it.
//!
//! What it cannot check: `net/minecraft/client/...`. The index is the server jar's, which has no
//! such class, so those names are skipped.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Names 26.3 does not have, on purpose: `Identifier` and its exception before their rename, which
/// `java_identifier` answers for older jars.
const OLDER_VERSIONS: &[&str] = &[
    "net/minecraft/ResourceLocationException",
    "net/minecraft/resources/ResourceLocation",
];

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The index's classes (without `.class`) and packages (without the closing `/`).
fn pinned_names() -> BTreeSet<String> {
    let path = crate_dir().join("../decaf-hotspot/data/server-26.3-entries.txt");
    let index = std::fs::read_to_string(&path).unwrap();
    let names: BTreeSet<String> = index
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_suffix(".class").or(line.strip_suffix('/')))
        .map(str::to_owned)
        .collect();
    assert!(names.contains("net/minecraft/util/Util"), "{path:?}");
    assert!(!names.contains("net/minecraft/Util"), "{path:?}");
    names
}

fn known(names: &BTreeSet<String>, name: &str) -> bool {
    if name.ends_with(['/', '$']) {
        return names
            .range(name.to_owned()..)
            .next()
            .is_some_and(|next| next.starts_with(name));
    }
    names.contains(name)
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '/')
}

/// The class names `line` holds as a whole literal or a class descriptor (module docs).
fn names_in(line: &str) -> Vec<&str> {
    line.match_indices("net/minecraft/")
        .filter_map(|(at, _)| {
            let rest = &line[at..];
            let end = rest.find(|c| !is_name_char(c))?;
            let opened = line[..at].ends_with(['"', 'L']);
            (opened && rest[end..].starts_with(['"', ';'])).then_some(&rest[..end])
        })
        .collect()
}

/// `source` up to its first `#[cfg(test)]` module with a body (they close the crate's files).
fn product_lines(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let lines: Vec<&str> = source.lines().collect();
    let end = (0..lines.len())
        .find(|&at| {
            lines[at] == "#[cfg(test)]"
                && lines[at + 1..]
                    .iter()
                    .find(|line| !line.starts_with("#["))
                    .is_some_and(|line| line.contains("mod ") && line.ends_with('{'))
        })
        .unwrap_or(lines.len());
    lines
        .into_iter()
        .take(end)
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
        .map(|(at, line)| (at + 1, line))
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            sources(&path, out);
        } else if file.ends_with(".rs") && !file.ends_with("tests.rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_game_class_the_runtime_names_is_in_26_3() {
    let names = pinned_names();
    let mut files = Vec::new();
    sources(&crate_dir().join("src"), &mut files);
    files.sort();
    let (mut checked, mut missing) = (0, Vec::new());
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap();
        for (line, text) in product_lines(&source) {
            for name in names_in(text) {
                if name.starts_with("net/minecraft/client/") || OLDER_VERSIONS.contains(&name) {
                    continue;
                }
                checked += 1;
                if !known(&names, name) {
                    missing.push(format!("{}:{line}: {name}", path.display()));
                }
            }
        }
    }
    // The scan really read the crate (about 5,300 names when this was written).
    assert!(checked > 4_000, "only {checked} names found");
    assert!(
        missing.is_empty(),
        "classes 26.3 does not have:\n{}",
        missing.join("\n")
    );
}

/// The shape gate's tests select Mixins by `targets = "net.minecraft..."`: a wrong name there
/// would agree with a wrong name in the gate, as `net.minecraft.Util` did.
#[test]
fn the_shape_gate_tests_target_classes_26_3_has() {
    let names = pinned_names();
    let source = std::fs::read_to_string(crate_dir().join("src/voxel_shape_gate.rs")).unwrap();
    let targets: Vec<String> = source
        .split("targets = \\\"")
        .skip(1)
        .map(|rest| rest.split('\\').next().unwrap().replace('.', "/"))
        .collect();
    assert!(targets.len() > 10, "only {} targets found", targets.len());
    for target in targets {
        assert!(known(&names, &target), "26.3 has no {target}");
    }
}
