//! Compare the complete reflected default set and all three traversal paths with Loader.
use super::{Facts, State, StdHost, with};
use crate::vm::{Vm, VmConfig};
use horizon_native_java::FabricExactMod;
use jni::objects::JString;
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn custom_value_defaults_match_loader() {
    let (Some(dir), Some(loader)) = (
        std::env::var_os("DECAF_MODMETA_SHIMS"),
        std::env::var_os("DECAF_FABRIC_LOADER_JAR"),
    ) else {
        crate::test_skip::skip_missing(
            "custom_value_defaults_match_loader",
            "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_LOADER_JAR",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return;
    };
    if std::env::var_os("DECAF_CUSTOM_VALUE_CHILD").is_none() {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "bridge::custom_value_tests::custom_value_defaults_match_loader",
                "--include-ignored",
                "--nocapture",
            ])
            .env("DECAF_CUSTOM_VALUE_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        eprintln!("{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && stdout.contains("1 passed"));
        return;
    }
    let dir = PathBuf::from(dir);
    let jar = dir.join("shims.jar");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let classes = tempfile::tempdir().unwrap();
    let mut sources = Vec::new();
    super::registry_tests::java_sources(&root.join("java/decaf/rt"), &mut sources);
    sources.push(root.join("tests/oracle/CustomValueDefaults.java"));
    assert!(
        Command::new("javac")
            .args(["-proc:none", "--release", "25", "-cp"])
            .arg(&loader)
            .arg("-d")
            .arg(classes.path())
            .args(sources)
            .status()
            .unwrap()
            .success()
    );
    let cp = |path: &Path| std::env::join_paths([classes.path(), path]).unwrap();
    let json = r#"{"z":"last","items":["second","first","second"],"a":"first"}"#;
    let out = Command::new("java")
        .arg("-cp")
        .arg(cp(Path::new(&loader)))
        .args(["CustomValueDefaults", json])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let real = String::from_utf8(out.stdout).unwrap();
    eprintln!("Loader\n{real}");
    let config = VmConfig::with_settings(
        VmConfig::from_env("").unwrap().java_home,
        cp(&jar).to_str().unwrap(),
        "",
        "-Xint -Xmx192m",
    )
    .unwrap();
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: all JNI references stay within this attachment.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<String, String> {
        crate::sandbox::register(env)?;
        let mut host = StdHost::with_counted_history().with_mod("fixture", "1.0.0");
        let doc = format!(
            r#"{{"schemaVersion":1,"id":"fixture","version":"1.0.0","custom":{{"probe":{json}}}}}"#
        );
        let fixture = FabricExactMod::from_bytes("fixture", doc.as_bytes(), None).unwrap();
        host.set_exact_fabric_mods([("fixture".to_owned(), fixture)].into());
        let facts = Facts::read(dir.join("facts.txt").to_str().unwrap())?;
        let _session = super::try_install(State::try_new(host, facts)?)?;
        let report = env
            .call_static_method("CustomValueDefaults", "shim", "()Ljava/lang/String;", &[])
            .and_then(|r| r.l())
            .map_err(|_| crate::java_error(env))?;
        let text: String = env.get_string(&JString::from(report)).unwrap().into();
        with(|s| {
            assert_eq!(s.backend.host().unknown_host_call_count(), 0);
            assert!(s.refusals.is_empty());
        });
        Ok(text)
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment has been detached.
    unsafe { vm.destroy() }.unwrap();
    let shim = result.unwrap();
    eprintln!("shim\n{shim}");
    assert_eq!(real, shim);
    for owner in [
        crate::loader::exact::CUSTOM_VALUE_OBJECT,
        crate::loader::exact::CUSTOM_VALUE_ARRAY,
    ] {
        let prefix = format!("{owner}|");
        let reflected: Vec<_> = real
            .lines()
            .filter_map(|s| s.strip_prefix(&prefix))
            .collect();
        let listed: Vec<_> = super::REAL_INHERITED_DEFAULTS
            .iter()
            .filter(|(class, _)| *class == owner)
            .flat_map(|(_, keys)| keys.iter().copied())
            .collect();
        assert_eq!(listed, reflected, "{owner}");
    }
}
