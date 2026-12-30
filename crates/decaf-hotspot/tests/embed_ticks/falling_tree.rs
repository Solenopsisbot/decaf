//! `decaf.rt.StackCallbacks` against FallingTree's own break listener: an instance of its class is
//! admitted while every class that handles a stack is the one inspected, and nothing else is.
//!
//! `DECAF_FALLINGTREE_JAR` names FallingTree-26.3-25.jar. Its common and Fabric classes are packed
//! unchanged beside a mod that does nothing. The listener is allocated without its constructor,
//! which needs all of FallingTree, so this shows who is admitted, not a break.
//!
//! Skipped without the jar, failed with `DECAF_REQUIRE_FALLINGTREE=1`; the other inputs are the
//! parent's.
use super::kiwi_attack::{sha256, with_a_spare_constant};
use super::lifecycle::mod_class;
use super::{Work, fixture, inputs};
use decaf_hotspot::embed;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const JAR_SHA256: &str = "5b72a390877840dbb7fdda9e43181e25278d53e47968c588e64a62e6b73a7406";
const ROOT: &str = "fr/rakambda/fallingtree/";
const LISTENER: &str = "fr.rakambda.fallingtree.fabric.event.BlockBreakListener";
/// A pinned class that is not the listener's own.
const CHANGED: &str = "fr/rakambda/fallingtree/fabric/common/wrapper/ItemStackWrapper.class";

const MOD: &[(&str, &str)] = &[(
    "fta/X",
    "package fta; public class X implements net.fabricmc.api.ModInitializer { \
     @Override public void onInitialize() {} }",
)];

/// `out`: the fixture's entries and FallingTree's classes, [`CHANGED`] with other bytes when
/// `changed`.
fn with_falling_tree(fixture: &Path, tree: &Path, out: &Path, changed: bool) {
    let mut jar = ZipWriter::new(fs::File::create(out).unwrap());
    let mut seen = false;
    for (path, all) in [(fixture, true), (tree, false)] {
        let mut archive = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let ours = name.strip_prefix(ROOT).is_some_and(|rest| {
                rest.ends_with(".class")
                    && (rest.starts_with("common/") || rest.starts_with("fabric/"))
            });
            if !all && !ours {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == CHANGED {
                seen = true;
                if changed {
                    bytes = with_a_spare_constant(&bytes);
                }
            }
            jar.start_file(name, SimpleFileOptions::default()).unwrap();
            jar.write_all(&bytes).unwrap();
        }
    }
    jar.finish().unwrap();
    assert!(seen, "{CHANGED} in {}", tree.display());
}

/// What the bridge asks before it runs a break listener (`bridge/stack_window.rs`).
fn keeps_no_stack(env: &mut JNIEnv<'_>, callback: &JObject<'_>) -> bool {
    env.call_static_method(
        "decaf/rt/StackCallbacks",
        "breakKeepsNoStack",
        "(Ljava/lang/Object;)Z",
        &[JValue::Object(callback)],
    )
    .unwrap()
    .z()
    .unwrap()
}

fn launch(cp: &str, facts: &Path, jar: &Path, known: bool) {
    let vm = Vm::create(&VmConfig::from_env(cp).unwrap()).unwrap();
    let mut att = vm.attach().unwrap();
    // SAFETY: the environment and all local references stay on this attachment.
    let mut env = unsafe { att.raw_env() };
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    let jars = [jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: facts.to_str().unwrap(),
        resolver: &resolver,
        game_version: Some("26.3"),
    };
    let (start, mut session) = embed::start_fabric(&mut env, &launch).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);

    for (class, expected) in [(LISTENER, known), ("fta.X", false)] {
        let class_object = mod_class(&mut env, class);
        let object = env.alloc_object(&class_object).unwrap();
        // Twice: the first call loads the classes, the second finds them loaded.
        for _ in 0..2 {
            assert_eq!(keeps_no_stack(&mut env, &object), expected, "{class}");
        }
    }
    assert!(!keeps_no_stack(&mut env, &JObject::null()));

    session.close(&mut env);
    att.detach().unwrap();
    // SAFETY: the session has closed and the thread has detached.
    let _ = unsafe { vm.destroy() };
}

/// HotSpot permits one VM per process, so each launch is a child of its own.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) and pinned pack mod jar (DECAF_FALLINGTREE_JAR)"]
fn only_falling_trees_own_break_listener_keeps_no_stack() {
    const TEST: &str = "falling_tree::only_falling_trees_own_break_listener_keeps_no_stack";
    const CASE: &str = "DECAF_TEST_FALLINGTREE_CASE";
    const JAR: &str = "DECAF_TEST_FALLINGTREE_JAR";
    let Some(inputs) = inputs() else { return };
    if let Ok(case) = std::env::var(CASE) {
        let jar = PathBuf::from(std::env::var_os(JAR).unwrap());
        launch(&inputs.cp, &inputs.facts, &jar, case == "pinned");
        return;
    }
    let Some(tree) = std::env::var_os("DECAF_FALLINGTREE_JAR").map(PathBuf::from) else {
        decaf_hotspot::test_skip::skip_missing(
            "only_falling_trees_own_break_listener_keeps_no_stack",
            "needs DECAF_FALLINGTREE_JAR (pinned pack mod jar)",
            &["DECAF_REQUIRE_FALLINGTREE"],
        );
        return;
    };
    assert_eq!(sha256(&fs::read(&tree).unwrap()), JAR_SHA256);
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-fta-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let fixture = fixture(&work.0, MOD, "fta", "X");
    for case in ["pinned", "changed"] {
        let jar = work.0.join(format!("fta-{case}.jar"));
        with_falling_tree(&fixture, &tree, &jar, case == "changed");
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--include-ignored"])
            .env(CASE, case)
            .env(JAR, &jar)
            .output()
            .unwrap();
        // An obsolete --exact name exits successfully having run zero tests.
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{case}: {stdout}\n{stderr}"
        );
    }
}
