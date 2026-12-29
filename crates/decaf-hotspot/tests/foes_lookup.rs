//! The resource request of Friends&Foes' config plugin and the Rust latch of
//! `--fabric-hold-bootstrap-effects` (docs/hotspot/fabric.md, "Holding bootstrap effects"). The
//! request's own rules are in `FoesLookupProbe.java`.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::{fs, path::Path, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
public class Requests {
    public static void run(int mode) {
        String[] path = {mode == 1 ? "demo/Other.class" : "me/earth/mc_runtime_test/McRuntimeTest.class"};
        String owner = "java/lang/ClassLoader", name = "getSystemResource";
        String desc = "(Ljava/lang/String;)Ljava/net/URL;";
        Object found = mode == 2 ? Boundary.model(owner, name, desc, path)
                : Boundary.modelMissing(owner, name, desc, path);
        if (found != null) throw new AssertionError(found);
    }
}"#;

/// 0 is the reviewed request, 1 another path, 2 the ordinary model, 3 a launch without the option
/// and 4 an undeclared server.
#[test]
fn only_the_reviewed_request_leaves_the_latch_clear() {
    if let Some(root) = std::env::var_os("DECAF_FOES_FIXTURE") {
        let mode = std::env::var("DECAF_FOES_MODE").unwrap();
        run(Path::new(&root), mode.parse().unwrap());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    rt::compile_runtime_with_probe(tmp.path(), "decaf/rt/sandbox/Requests.java", DRIVER);
    let failed: Vec<_> = (0..=4)
        .filter(|mode| {
            !Command::new(std::env::current_exe().unwrap())
                .env("DECAF_FOES_FIXTURE", tmp.path())
                .env("DECAF_FOES_MODE", mode.to_string())
                .args([
                    "only_the_reviewed_request_leaves_the_latch_clear",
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
            if matches!(mode, 3 | 4) {
                rt::ask_hold(mode == 4);
            } else {
                rt::ask_declared_server_hold();
            }
            env.call_static_method(
                "decaf/rt/sandbox/Requests",
                "run",
                "(I)V",
                &[JValue::Int(mode)],
            )
            .map_err(|_| format!("mode {mode}: {}", rt::java_error(env)))?;
            let cause = "model of java/lang/ClassLoader#getSystemResource".to_owned();
            let expected = (false, (mode != 0).then_some(cause));
            assert_eq!(rt::hold_state(), expected, "mode {mode}");
            assert_eq!(rt::finish_window(env)?, None, "mode {mode}");
            let (unknown, ..) = rt::close_empty_session()?;
            assert_eq!(unknown, 0, "mode {mode}");
            rt::teardown_threads(env, sid, true)?;
            drop(installed);
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}

const FOES_SHA256: &str = "ff2a9eb501e9bf7cd519a4c06abc20472cbe70b04e8685c73dc858aebaf7886f";
const PACKAGE: &str = "com/faboslav/friendsandfoes/common/mixin";
const WANTED: &str = "me/earth/mc_runtime_test/McRuntimeTest.class";

/// A jar with only the released plugin and one accessor of its config, so that no other mod is
/// needed. `altered` changes nothing but the plugin's class-file version, and so its digest.
fn plugin_jar(released: &str, output: &Path, main: &[u8], altered: bool, extra: &[(&str, &[u8])]) {
    let mut input = zip::ZipArchive::new(fs::File::open(released).unwrap()).unwrap();
    let mut entry = |name: String| {
        let mut bytes = vec![];
        let mut file = input.by_name(&name).unwrap();
        file.read_to_end(&mut bytes).unwrap();
        (name, bytes)
    };
    let mut plugin = entry(format!("{PACKAGE}/plugin/FriendsAndFoesMixinPlugin.class"));
    assert_eq!(&plugin.1[4..8], &[0, 0, 0, 69]);
    if altered {
        plugin.1[7] = 68;
    }
    let mut files = vec![
        plugin,
        entry(format!("{PACKAGE}/MobAccessor.class")),
        ("fx/Main.class".into(), main.to_vec()),
    ];
    let package = PACKAGE.replace('/', ".");
    let config = json!({"required":true,"package":package,"mixins":["MobAccessor"],
        "plugin":format!("{package}.plugin.FriendsAndFoesMixinPlugin")});
    let manifest = json!({"schemaVersion":1,"id":"plugged","version":"1","entrypoints":{"main":["fx.Main"]},"mixins":["plugged.mixins.json"]});
    files.push(("plugged.mixins.json".into(), config.to_string().into()));
    files.push(("fabric.mod.json".into(), manifest.to_string().into()));
    files.extend(extra.iter().map(|(n, b)| ((*n).to_owned(), b.to_vec())));
    let mut zip = zip::ZipWriter::new(fs::File::create(output).unwrap());
    for (name, bytes) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
}

/// The released plugin on the pinned dedicated server: its two requests close nothing, unless the
/// launch, the plugin or the search is another. None of that changes a count or a decision.
#[test]
#[ignore = "requires DECAF_FOES_JAR (5.0.6+mc26.3), DECAF_FABRIC_CP and the pinned fdcd7c055 DECAF_FABRIC_FACTS"]
fn the_released_plugins_requests_close_nothing_while_the_search_is_known() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (released, cp) = (var("DECAF_FOES_JAR"), var("DECAF_FABRIC_CP"));
    let facts = var("DECAF_FABRIC_FACTS");
    let sum = Command::new("sha256sum").arg(&released).output().unwrap();
    assert!(
        String::from_utf8_lossy(&sum.stdout).starts_with(FOES_SHA256),
        "not Friends&Foes 5.0.6: {released}"
    );
    let tmp = tempfile::tempdir().unwrap();
    // A plugin alone never reaches selection. Discovery needs an entrypoint
    // from the requested stages before there is a hold report to inspect.
    let source = tmp.path().join("Main.java");
    fs::write(&source, "package fx; public final class Main implements net.fabricmc.api.ModInitializer { public void onInitialize() {} }").unwrap();
    // The loader scans every class before the plugin runs. A zero-byte
    // resource with the right name is rejected as a truncated class.
    let found = tmp.path().join("McRuntimeTest.java");
    fs::write(
        &found,
        "package me.earth.mc_runtime_test; public final class McRuntimeTest {}",
    )
    .unwrap();
    let compile = Command::new("javac")
        .args([
            "--release",
            "25",
            "-proc:none",
            "-implicit:none",
            "-cp",
            &cp,
            "-d",
        ])
        .arg(tmp.path())
        .arg(source)
        .arg(found)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "javac: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let main = fs::read(tmp.path().join("fx/Main.class")).unwrap();
    let jar = |name: &str, altered: bool, extra: &[(&str, &[u8])]| {
        let path = tmp.path().join(name);
        plugin_jar(&released, &path, &main, altered, extra);
        path
    };
    let exact = jar("exact.jar", false, &[]);
    let altered = jar("altered.jar", true, &[]);
    let link: &[u8] = b"Manifest-Version: 1.0\r\nClass-Path: elsewhere.jar\r\n\r\n";
    let linked = jar("linked.jar", false, &[("META-INF/MANIFEST.MF", link)]);
    let launch = |jar: &Path, hold: bool, declared: bool| -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .current_dir(tmp.path())
            .env_remove("TMPDIR")
            .env_remove("JDK_JAVA_OPTIONS")
            .args(["run", "--fabric-epoch-ladder"])
            .args(hold.then_some("--fabric-hold-bootstrap-effects"))
            .args((!declared).then_some("--fabric-undeclared"))
            .args(["--kind", "preLaunch,main,server", "--facts", &facts])
            .args(["--cp", &cp])
            .arg(jar)
            .output()
            .unwrap();
        let report: Value = out
            .stdout
            .split(|&b| b == b'\n')
            .rev()
            .find_map(|line| serde_json::from_slice(line).ok())
            .unwrap_or_else(|| panic!("no report: {}", String::from_utf8_lossy(&out.stderr)));
        assert!(
            report["fabric_first_game_touch"]["outcomes"].is_array()
                && report["fabric_hold_causes"]["rust"].is_array(),
            "no selection trace for {jar:?}, hold={hold}, declared={declared}: {report}"
        );
        report
    };
    let sum = |rows: &Value, wanted: &dyn Fn(&Value) -> bool| -> u64 {
        let rows = rows.as_array().unwrap().iter().filter(|row| wanted(row));
        rows.map(|row| row["count"].as_u64().unwrap()).sum()
    };
    let causes = |report: &Value| {
        sum(&report["fabric_hold_causes"]["rust"], &|row| {
            let member = row["member"].as_str().unwrap_or_default();
            row["door"] == "model" && member.contains("ClassLoader#getSystemResource(")
        })
    };
    // The diagnostic row stays, proven or not.
    let asked = |report: &Value| {
        sum(&report["fabric_first_game_touch"]["outcomes"], &|row| {
            let what = row["what"].as_str().unwrap();
            what.contains(WANTED) && row["outcome"] == "missing"
        })
    };
    for (jar, declared, left) in [
        (&exact, true, 0),
        (&exact, false, 2),
        (&altered, true, 2),
        (&linked, true, 2),
    ] {
        let (plain, held) = (launch(jar, false, declared), launch(jar, true, declared));
        assert_eq!((asked(&plain), causes(&plain)), (2, 2), "{plain}");
        assert_eq!((asked(&held), causes(&held)), (2, left), "{held}");
        for field in ["unknown_host_calls", "unknown_host_call_count"] {
            assert_eq!(plain[field], held[field], "{field}");
        }
        for field in ["plugin_decisions", "host_index"] {
            assert_eq!(plain["mixin"][field], held["mixin"][field], "{field}");
        }
    }
    // A jar that has the class: Decaf answers from it, and the plugin goes on to ask for its two
    // optional mixins, which this jar lacks. Those requests are not the reviewed one.
    let class = fs::read(tmp.path().join(WANTED)).unwrap();
    let has = jar("has.jar", false, &[(WANTED, &class)]);
    let held = launch(&has, true, true);
    assert_eq!((asked(&held), causes(&held)), (0, 2), "{held}");
}
