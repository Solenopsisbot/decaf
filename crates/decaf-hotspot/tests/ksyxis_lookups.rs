//! The class-file lookups of Ksyxis' config plugin and the Rust latch of
//! `--fabric-hold-bootstrap-effects` (docs/hotspot/fabric.md, "Holding bootstrap effects"). The
//! plugin's own rules are in `KsyxisLookupsProbe.java`.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::{fs, path::Path, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
public class Lookups {
    private static final String OWNER = "org/spongepowered/asm/service/IClassBytecodeProvider";
    private static final String DESC = "(Ljava/lang/String;ZI)Lorg/objectweb/asm/tree/ClassNode;";
    public static void run(int mode) {
        if (mode == 5) {
            Boundary.countLookup(OWNER, "getClassBytes", DESC);
            Boundary.settleLookupNative(true);
            return;
        }
        Boundary.countLookup(OWNER, "getClassNode", DESC);
        switch (mode) {
            case 1 -> Boundary.settleLookupNative(false);
            case 2 -> {}
            case 3 -> {
                Boundary.countLookup(OWNER, "getClassNode", DESC);
                Boundary.settleLookupNative(true);
            }
            default -> Boundary.settleLookupNative(true);
        }
    }
}"#;

/// 0 ends as reviewed, 1 otherwise, 2 never, 3 is overtaken by another, 4 is a launch without the
/// option, 5 is another member and 6 is an undeclared server.
#[test]
fn only_a_lookup_that_ended_as_reviewed_leaves_the_latch_clear() {
    if let Some(root) = std::env::var_os("DECAF_LOOKUPS_FIXTURE") {
        let mode = std::env::var("DECAF_LOOKUPS_MODE").unwrap();
        run(Path::new(&root), mode.parse().unwrap());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    rt::compile_runtime_with_probe(tmp.path(), "decaf/rt/sandbox/Lookups.java", DRIVER);
    let failed: Vec<_> = (0..=6)
        .filter(|mode| {
            !Command::new(std::env::current_exe().unwrap())
                .env("DECAF_LOOKUPS_FIXTURE", tmp.path())
                .env("DECAF_LOOKUPS_MODE", mode.to_string())
                .args([
                    "only_a_lookup_that_ended_as_reviewed_leaves_the_latch_clear",
                    "--exact",
                    "--nocapture",
                ])
                .status()
                .unwrap()
                .success()
        })
        .collect();
    assert!(failed.is_empty(), "failed modes {failed:?}");
}

fn run(root: &Path, mode: i32) {
    let mut config = VmConfig::from_env(root.join("classes").to_str().unwrap()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: scoped to this attachment.
        let mut env = unsafe { thread.raw_env() };
        rt::scope(&mut env, |env| {
            rt::register_sandbox(env)?;
            let installed = rt::try_install_empty()?;
            let sid = rt::active_session_id();
            assert_eq!(rt::hold_state(), (false, None), "mode {mode}");
            if matches!(mode, 4 | 6) {
                rt::ask_hold(mode != 4);
            } else {
                rt::ask_declared_server_hold();
            }
            let class = "decaf/rt/sandbox/Lookups";
            env.call_static_method(class, "run", "(I)V", &[JValue::Int(mode)])
                .map_err(|_| format!("mode {mode}: {}", rt::java_error(env)))?;
            let (waiting, first) = rt::hold_state();
            // One that never ended still waits, which the hold takes for a game use.
            assert_eq!(waiting, mode == 2, "mode {mode}: {first:?}");
            let member = if mode == 5 {
                "getClassBytes"
            } else {
                "getClassNode"
            };
            let count =
                format!("count of org/spongepowered/asm/service/IClassBytecodeProvider#{member}");
            let expected = (!matches!(mode, 0 | 2)).then_some(count);
            assert_eq!(first, expected, "mode {mode}");
            assert_eq!(rt::finish_window(env)?, None, "mode {mode}");
            // Every lookup is counted, whatever it says about the game.
            let (unknown, ..) = rt::close_empty_session()?;
            assert_eq!(unknown, if mode == 3 { 2 } else { 1 }, "mode {mode}");
            rt::teardown_threads(env, sid, true)?;
            drop(installed);
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}

const KSYXIS_SHA256: &str = "e044b1b25227ceb49e3fa592543af602034a0a6a85b57edfeb41668f3bedf111";

/// A mod whose jar names another one that nothing shows absent.
fn linked_jar(path: &Path) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (name, text) in [
        (
            "META-INF/MANIFEST.MF",
            "Manifest-Version: 1.0\r\nClass-Path: elsewhere.jar\r\n\r\n".to_owned(),
        ),
        (
            "fabric.mod.json",
            json!({"schemaVersion":1,"id":"linked","version":"1"}).to_string(),
        ),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

/// Change only the plugin's class-file version from 52 to 53. Its calls, name,
/// target list and code are the same, but its class digest must no longer match.
fn changed_plugin(jar: &str, output: &Path) {
    let mut input = zip::ZipArchive::new(fs::File::open(jar).unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(output).unwrap());
    let mut changed = 0;
    for index in 0..input.len() {
        let mut file = input.by_index(index).unwrap();
        if file.name().unwrap() == "ru/vidtu/ksyxis/platform/KPlugin.class" {
            let mut bytes = vec![];
            file.read_to_end(&mut bytes).unwrap();
            assert_eq!(&bytes[4..8], &[0, 0, 0, 52]);
            bytes[7] = 53;
            zip.start_file(
                file.name().unwrap(),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(&bytes).unwrap();
            changed += 1;
        } else {
            zip.raw_copy_file(file).unwrap();
        }
    }
    assert_eq!(changed, 1);
    zip.finish().unwrap();
}

/// The released plugin on the pinned dedicated server: its 21 lookups close nothing, unless a jar's
/// `Class-Path` leaves the search open. Neither changes a count or a decision.
#[test]
#[ignore = "requires DECAF_KSYXIS_JAR (1.4.6), DECAF_FABRIC_CP and the pinned fdcd7c055 DECAF_FABRIC_FACTS"]
fn the_released_plugins_lookups_close_nothing_while_the_search_is_known() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (jar, cp) = (var("DECAF_KSYXIS_JAR"), var("DECAF_FABRIC_CP"));
    let facts = var("DECAF_FABRIC_FACTS");
    let sum = Command::new("sha256sum").arg(&jar).output().unwrap();
    assert!(
        String::from_utf8_lossy(&sum.stdout).starts_with(KSYXIS_SHA256),
        "not Ksyxis 1.4.6: {jar}"
    );
    let tmp = tempfile::tempdir().unwrap();
    let linked = tmp.path().join("linked.jar");
    linked_jar(&linked);
    let changed = tmp.path().join("changed.jar");
    changed_plugin(&jar, &changed);
    let launch =
        |hold: bool, link: bool, declared: bool, plugin: &Path, override_path: bool| -> Value {
            let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
            command
                .current_dir(tmp.path())
                .env_remove("TMPDIR")
                .args(["run", "--fabric-epoch-ladder"])
                .args(hold.then_some("--fabric-hold-bootstrap-effects"))
                .args((!declared).then_some("--fabric-undeclared"))
                .args(["--kind", "preLaunch,main,server", "--facts", &facts])
                .args(["--cp", &cp])
                .arg(plugin)
                .args(link.then_some(&linked));
            if override_path {
                command.env("JDK_JAVA_OPTIONS", "-Dfabric.gameJarPath=other.jar");
            } else {
                command.env_remove("JDK_JAVA_OPTIONS");
            }
            let out = command.output().unwrap();
            out.stdout
                .split(|&b| b == b'\n')
                .rev()
                .find_map(|line| serde_json::from_slice(line).ok())
                .unwrap_or_else(|| panic!("no report: {}", String::from_utf8_lossy(&out.stderr)))
        };
    let causes = |report: &Value| -> u64 {
        let rows = report["fabric_hold_causes"]["rust"].as_array().unwrap();
        rows.iter()
            .filter(|row| {
                let member = row["member"].as_str().unwrap_or_default();
                row["door"] == "count" && member.contains("IClassBytecodeProvider#getClassNode(")
            })
            .map(|row| row["count"].as_u64().unwrap())
            .sum()
    };
    let same = |a: &Value, b: &Value| {
        assert_eq!(a["unknown_host_calls"], b["unknown_host_calls"]);
        assert_eq!(
            a["mixin"]["plugin_decisions"],
            b["mixin"]["plugin_decisions"]
        );
        assert_eq!(a["mixin"]["host_index"], b["mixin"]["host_index"]);
        let signals = |r: &Value| r["fabric_game_initialization"]["count_signals"].clone();
        assert_eq!(signals(a), signals(b));
    };
    let (plain, held) = (
        launch(false, false, true, Path::new(&jar), false),
        launch(true, false, true, Path::new(&jar), false),
    );
    let counted = &plain["mixin"]["plugin_decisions"]["counted"];
    assert_eq!(counted["ru.vidtu.ksyxis.platform.KPlugin"], 21, "{plain}");
    assert_eq!(causes(&plain), 21, "{plain}");
    assert_eq!(causes(&held), 0, "{held}");
    same(&held, &plain);
    let undeclared = launch(true, false, false, Path::new(&jar), false);
    assert_eq!(causes(&undeclared), 21);
    let altered = launch(true, false, true, &changed, false);
    assert_eq!(causes(&altered), 21);
    let overridden = launch(true, false, true, Path::new(&jar), true);
    assert_eq!(causes(&overridden), 21);
    let (plain, open) = (
        launch(false, true, true, Path::new(&jar), false),
        launch(true, true, true, Path::new(&jar), false),
    );
    assert_eq!(causes(&open), 21, "{open}");
    same(&open, &plain);
}

#[test]
fn server_install_view_requires_declared_run_and_does_not_admit_session_folders() {
    let temp = tempfile::tempdir().unwrap();
    let view = temp.path().join("install.txt");
    fs::write(&view, "decaf-fabric-install 1\ndir .\ndir mods\n").unwrap();
    for (cmd, kind, extra, tmpdir, expected) in [
        ("ticks", "fabric", vec![], false, "--fabric-install-view"),
        ("run", "main", vec![], false, "--fabric-install-view"),
        (
            "run",
            "fabric",
            vec!["--fabric-undeclared"],
            false,
            "--fabric-install-view",
        ),
        ("run", "fabric", vec![], true, "--fabric-install-view"),
        (
            "run",
            "preLaunch,main,server",
            vec!["--fabric-session-folder", "emotes"],
            false,
            "--fabric-session-folder",
        ),
    ] {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
        cli.env_remove("TMPDIR")
            .env_remove("DECAF_RESOLVE_ONLY")
            .args([cmd, "--kind", kind, "--fabric-install-view"])
            .arg(&view)
            .args(extra);
        if tmpdir {
            cli.env("TMPDIR", temp.path());
        }
        let out = cli.output().unwrap();
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(!out.status.success());
        assert!(
            report["error"].as_str().unwrap().starts_with(expected),
            "{report}"
        );
    }
}
