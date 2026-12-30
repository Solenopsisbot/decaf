//! Exercise the real generated Fabric Loader shim, including its erased bridge.
use super::{Facts, Host, HostKind, HostRef, MethodRef, State, StdHost, Value, with};
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::{
    JNIEnv,
    objects::{JObject, JValue},
};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

fn version(host: &mut StdHost) -> Value {
    let method = |owner: &str, name: &str, descriptor: &str| MethodRef {
        owner: format!("net/fabricmc/loader/api/{owner}"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let loader = host
        .invoke(
            &method(
                "FabricLoader",
                "getInstance",
                "()Lnet/fabricmc/loader/api/FabricLoader;",
            ),
            &[],
        )
        .unwrap();
    let container = host
        .invoke_instance(
            &method(
                "FabricLoader",
                "getModContainer",
                "(Ljava/lang/String;)Ljava/util/Optional;",
            ),
            &loader,
            &[Value::Ref(Some("fixture".into()))],
        )
        .unwrap();
    let metadata = host
        .invoke_instance(
            &method(
                "ModContainer",
                "getMetadata",
                "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
            ),
            &super::optional_present(&container).unwrap(),
            &[],
        )
        .unwrap();
    let v = host
        .invoke_instance(
            &method(
                "metadata/ModMetadata",
                "getVersion",
                "()Lnet/fabricmc/loader/api/Version;",
            ),
            &metadata,
            &[],
        )
        .unwrap();
    assert_eq!(host.unknown_host_call_count(), 0);
    v
}

fn run(env: &mut JNIEnv, name: &str, sig: &str, args: &[JValue]) {
    if let Err(e) = env.call_static_method("AnyPredicateBridge", name, sig, args) {
        let _ = env.exception_describe();
        panic!("{name}: {e}");
    }
}

fn counts(parses: usize, tests: usize, refusals: usize) {
    with(|s| {
        let host = s.backend.host();
        let mut expected = Vec::new();
        if parses > 0 {
            expected.push(("net/fabricmc/loader/api/metadata/version/VersionPredicate#parse(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;".to_string(),parses));
        }
        if tests > 0 {
            expected.push((
                format!("{}#test(Ljava/lang/Object;)Z", super::ANY_VERSION_PREDICATE),
                tests,
            ));
        }
        let mut calls = host.unknown_host_calls();
        calls.sort();
        assert_eq!(calls, expected);
        assert_eq!(host.unknown_host_call_count(), parses + tests);
        assert_eq!(s.refusals.len(), refusals);
        eprintln!("parse={parses} erased_test={tests} bridge_refusals={refusals}");
    });
}

fn negative(env: &mut JNIEnv, text: Option<&str>, lane: bool) {
    let arg = text
        .map(|t| JObject::from(env.new_string(t).unwrap()))
        .unwrap_or_else(|| JObject::null());
    run(
        env,
        "unsupported",
        "(Ljava/lang/String;Z)V",
        &[JValue::Object(&arg), JValue::Bool(lane.into())],
    );
    env.delete_local_ref(arg).unwrap();
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn fabric_any_predicate_on_hotspot() {
    let (Some(dir), Some(loader)) = (
        std::env::var_os("DECAF_MODMETA_SHIMS"),
        std::env::var_os("DECAF_FABRIC_LOADER_JAR"),
    ) else {
        crate::test_skip::skip_missing(
            "fabric_any_predicate_on_hotspot",
            "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_LOADER_JAR",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return;
    };
    if std::env::var_os("DECAF_PREDICATE_CHILD").is_none() {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "bridge::predicate_tests::fabric_any_predicate_on_hotspot",
                "--include-ignored",
                "--nocapture",
            ])
            .env("DECAF_PREDICATE_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        eprintln!("{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && stdout.contains("1 passed"));
        return;
    }
    let dir = PathBuf::from(dir);
    let facts = dir.join("facts.txt");
    let jar = dir.join("shims.jar");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let classes = tempfile::tempdir().unwrap();
    let mut sources = Vec::new();
    super::registry_tests::java_sources(&root.join("java/decaf/rt"), &mut sources);
    sources.push(root.join("tests/oracle/AnyPredicateBridge.java"));
    assert!(
        Command::new("javac")
            .args(["-proc:none", "--release", "25", "-cp"])
            .arg(&jar)
            .arg("-d")
            .arg(classes.path())
            .args(sources)
            .status()
            .unwrap()
            .success()
    );
    let cp = |path: &Path| std::env::join_paths([classes.path(), path]).unwrap();
    let expected = super::REAL_INHERITED_DEFAULTS
        .iter()
        .find(|(k, _)| *k == super::ANY_VERSION_PREDICATE)
        .unwrap()
        .1
        .join("\n");
    for path in [Path::new(&loader), jar.as_path()] {
        let out = Command::new("java")
            .arg("-cp")
            .arg(cp(path))
            .arg("AnyPredicateBridge")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let defaults = String::from_utf8(out.stdout).unwrap();
        eprintln!("{} defaults\n{defaults}", path.display());
        assert_eq!(defaults.trim_end(), expected);
    }
    let config = VmConfig::with_settings(
        VmConfig::from_env("").unwrap().java_home,
        cp(&jar).to_str().unwrap(),
        "",
        "-Xint -Xmx192m",
    )
    .unwrap();
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: all references die before detaching this thread.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        let mut host = StdHost::with_counted_history().with_mod("fixture", "22.1.7");
        let version = version(&mut host);
        let session =
            super::try_install(State::try_new(host, Facts::read(facts.to_str().unwrap())?)?)?;
        let v = super::java_for(env, version, "Lnet/fabricmc/loader/api/Version;").unwrap();
        run(
            env,
            "positive",
            "(Lnet/fabricmc/loader/api/Version;)V",
            &[JValue::Object(v.as_obj())],
        );
        drop(v);
        run(env, "retain", "()V", &[]);
        assert!(
            with(|s| s
                .handles
                .id(&Value::Host(HostRef::new(
                    HostKind::FabricAnyVersionPredicate,
                    ""
                )))
                .is_some_and(|id| s.session_pins.contains_key(&id))),
            "session pin missing"
        );
        counts(0, 0, 0);
        let mut parses = 0;
        for (tests, lane) in [(1, false), (2, true)] {
            run(env, "mismatch", "(Z)V", &[JValue::Bool(lane.into())]);
            counts(parses, tests, 0);
            for text in [
                Some(">=22"),
                Some(">"),
                Some("1.x"),
                Some("*\t*"),
                Some("\u{a0}*"),
                Some("* <23"),
                None,
            ] {
                negative(env, text, lane);
                parses += 1;
                counts(parses, tests, 0);
            }
        }
        drop(session);
        let session = super::try_install(State::try_new(
            StdHost::with_counted_history(),
            Facts::read(facts.to_str().unwrap())?,
        )?)?;
        run(env, "separate", "()V", &[]);
        run(env, "release", "()V", &[]);
        counts(0, 0, 1);
        drop(session);

        // Remove only the concrete class fact. Keep all member ordinals intact.
        let missing = classes.path().join("missing.txt");
        let input = std::fs::read_to_string(&facts).unwrap();
        std::fs::write(
            &missing,
            input
                .lines()
                .filter(|line| {
                    !(line.starts_with("C ")
                        && line.split_whitespace().nth(2) == Some(super::ANY_VERSION_PREDICATE))
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let facts = Facts::read(missing.to_str().unwrap())?;
        assert!(facts.class(super::ANY_VERSION_PREDICATE).is_none());
        let session = super::try_install(State::try_new(StdHost::with_counted_history(), facts)?)?;
        negative(env, Some("*"), false);
        counts(1, 0, 0);
        negative(env, Some("*"), true);
        counts(2, 0, 0);
        drop(session);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment has been detached.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}
