//! The single-jar probe resolves `fabric.mod.json` `depends` before it
//! discovers or runs any entrypoint, as Fabric Loader's
//! `FabricLoaderImpl.load` -> `ModResolver.resolve` does. A set whose
//! `depends` no selected mod, `provides` alias, nested jar or host-provided id
//! answers is refused at the `resolve` stage and names the missing ids
//! (issue #727; HotSpot's `prepare_staged` gives the same stage and reason).
//!
//! The jars here have no classes: a refusal happens before any is read, and a
//! satisfied set gets as far as the next stage (`discover` or `execute`).
//! `HORIZON_FABRIC_CORPUS` additionally checks the ten corpus jars issue #727
//! lists; it is unset in CI because no mod jar is committed.

use std::{fs, io::Write, path::Path, process::Command};
use zip::write::SimpleFileOptions;

#[path = "support/scratch.rs"]
mod scratch;

fn jar(tag: &str, name: &str, metadata: &str) -> scratch::Scratch {
    let root = scratch::Scratch::new(&format!("resolve-{tag}"));
    let path = root.join(name);
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(metadata.as_bytes()).unwrap();
    zip.finish().unwrap();
    root.into_path(path)
}

fn probe(args: &[&Path], kind: &str, links: &[&Path]) -> serde_json::Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_horizon-native-java"));
    command.arg("--json");
    for link in links {
        command.arg("--link").arg(link);
    }
    let output = command.args(args).arg(kind).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with('{'))
        .unwrap_or_else(|| {
            panic!(
                "no report: {stdout} {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    serde_json::from_str(line).unwrap()
}

const DECLARES_MAIN: &str = r#""entrypoints":{"main":["demo.Main"],"client":["demo.Main"]}"#;

#[test]
fn an_unmet_depends_is_a_resolve_refusal_even_with_the_entrypoint_declared() {
    let path = jar(
        "missing",
        "a.jar",
        &format!(
            r#"{{"schemaVersion":1,"id":"a","version":"1",{DECLARES_MAIN},"depends":{{"cloth-config":"*","fabric-api":"*","minecraft":"*"}}}}"#
        ),
    );
    let report = probe(&[&*path], "main", &[]);
    assert_eq!(report["status"], "error", "{report}");
    assert_eq!(report["stage"], "resolve", "{report}");
    assert_eq!(report["error"], "a requires cloth-config", "{report}");
}

#[test]
fn a_linked_sibling_answers_the_depends() {
    let lib = jar(
        "lib",
        "lib.jar",
        r#"{"schemaVersion":1,"id":"cloth-config","version":"1"}"#,
    );
    let path = jar(
        "linked",
        "a.jar",
        &format!(
            r#"{{"schemaVersion":1,"id":"a","version":"1",{DECLARES_MAIN},"depends":{{"cloth-config":"*"}}}}"#
        ),
    );
    let report = probe(&[&*path], "main", &[&*lib]);
    assert_ne!(report["stage"], "resolve", "{report}");
}

#[test]
fn a_client_only_jar_needs_none_of_its_depends_on_the_server() {
    let path = jar(
        "client-only",
        "c.jar",
        &format!(
            r#"{{"schemaVersion":1,"id":"c","version":"1","environment":"client",{DECLARES_MAIN},"depends":{{"sodium":"*"}}}}"#
        ),
    );
    let server = probe(&[&*path], "main", &[]);
    assert_ne!(server["stage"], "resolve", "{server}");
    let client = probe(&[&*path], "client", &[]);
    assert_eq!(client["stage"], "resolve", "{client}");
    assert_eq!(client["error"], "c requires sodium", "{client}");
}

#[test]
fn a_host_version_range_and_an_unparseable_range_refuse_at_resolve() {
    let jar_with = |tag: &str, depends: &str| {
        jar(
            tag,
            "a.jar",
            &format!(
                r#"{{"schemaVersion":1,"id":"a","version":"1",{DECLARES_MAIN},"depends":{depends}}}"#
            ),
        )
    };
    let too_new = jar_with("mc-range", r#"{"minecraft":">=27"}"#);
    let report = probe(&[&*too_new], "main", &[]);
    assert_eq!(report["stage"], "resolve", "{report}");
    assert_eq!(
        report["error"], "a requires minecraft >=27 but minecraft is 26.3",
        "{report}"
    );
    // The seeded game version is what the range is held against.
    let output = Command::new(env!("CARGO_BIN_EXE_horizon-native-java"))
        .args(["--json", "--game-version", "27.1"])
        .arg(&*too_new)
        .arg("main")
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&output.stdout).contains(r#""stage":"resolve""#));
    let satisfied = jar_with("mc-ok", r#"{"minecraft":">=26.3","fabricloader":">=0.14"}"#);
    assert_ne!(probe(&[&*satisfied], "main", &[])["stage"], "resolve");
    let unparseable = jar_with("bad-range", r#"{"minecraft":">foo"}"#);
    let report = probe(&[&*unparseable], "main", &[]);
    assert_eq!(report["stage"], "resolve", "{report}");
    assert_eq!(
        report["error"], "a declares a version range Decaf cannot evaluate: minecraft >foo",
        "{report}"
    );
}

/// Issue #727's table: the corpus jar, the probe kind, and the ids HotSpot
/// names as missing. Run with `HORIZON_FABRIC_CORPUS=<dir holding the jars>`.
#[test]
fn issue_727_corpus_jars_refuse_at_resolve() {
    let Some(dir) = std::env::var_os("HORIZON_FABRIC_CORPUS") else {
        println!("skipped corpus check: HORIZON_FABRIC_CORPUS is unset");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let table: &[(&str, &str, &str)] = &[
        ("midnightlib-fabric-1.10.0+26.3.jar", "server", ""),
        (
            "moreculling-fabric-26.3-1.9.2.jar",
            "client",
            "cloth-config",
        ),
        ("combat-hitbox-1.0.11.jar", "main", "cloth-config"),
        (
            "InventoryProfilesNext-fabric-26.3-2.3.8.jar",
            "client",
            "fabric-language-kotlin, libipn",
        ),
        ("sodium-extra-fabric-0.9.6+mc26.3.jar", "client", "sodium"),
        ("bannerpoint-fabric-1.2.0+26.3.jar", "main", "fzzy_config"),
        (
            "entity_model_features-3.3.15-26.3-fabric.jar",
            "client",
            "entity_texture_features",
        ),
        (
            "fancymenu_fabric_3.11.0_MC_26.3.jar",
            "main",
            "konkrete, melody",
        ),
        ("lithium-fabric-0.26.4+mc26.3.jar", "main", "mixinextras"),
        ("iris-fabric-1.11.7+mc26.3.jar", "client", "sodium"),
    ];
    let mut checked = 0;
    for (name, kind, missing) in table {
        let path = dir.join(name);
        if !path.exists() {
            println!("skipped {name}: not in the corpus");
            continue;
        }
        let report = probe(&[&*path], kind, &[]);
        if missing.is_empty() {
            // #730 host-provides fabric-resource-loader-v0, so midnightlib resolves.
            assert_ne!(report["stage"], "resolve", "{name}: {report}");
        } else {
            assert_eq!(report["stage"], "resolve", "{name}: {report}");
            assert!(
                report["error"]
                    .as_str()
                    .unwrap()
                    .ends_with(&format!(" requires {missing}")),
                "{name}: {report}"
            );
        }
        checked += 1;
    }
    println!("checked {checked} corpus jars");
}
