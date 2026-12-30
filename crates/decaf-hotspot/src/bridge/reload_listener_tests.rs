//! `ResourceManagerHelper.registerReloadListener` with a mod's own Java listener
//! ([`reload_listeners`]), on the production Fabric shims.
use super::*;
use crate::vm::{Vm, VmConfig};
use std::path::Path;
use std::process::Command;

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_reload_listeners_own_java_fields_answer_its_registration() {
    let (Ok(shims), Ok(cp)) = (
        std::env::var("DECAF_MODMETA_SHIMS"),
        std::env::var("DECAF_FABRIC_CP"),
    ) else {
        crate::test_skip::skip_missing(
            "a_reload_listeners_own_java_fields_answer_its_registration",
            "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return;
    };
    if std::env::var_os("DECAF_RELOAD_LISTENER_CHILD").is_none() {
        let name = format!(
            "{}::a_reload_listeners_own_java_fields_answer_its_registration",
            module_path!().split_once("::").unwrap().1
        );
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--include-ignored", "--nocapture"])
            .env("DECAF_RELOAD_LISTENER_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
    assert!(facts.pinned_fabric_surface());
    let cp = std::iter::once(format!("{shims}/shims.jar"))
        .chain(
            cp.split(':')
                .filter(|p| !p.is_empty() && !p.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
    let classes = tempfile::tempdir().unwrap();
    let javac = Command::new("javac")
        .args(["--release", "25", "-proc:none", "-cp", &cp, "-d"])
        .arg(classes.path())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ReloadListenerProbe.java"))
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let cp = format!("{}:{cp}", classes.path().display());
    let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference stays inside this test attachment.
    let mut env = unsafe { attachment.raw_env() };
    let result = scope(&mut env, |env| {
        crate::sandbox::register(env)?;
        let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
        let ran = env
            .call_static_method(
                "demo/ReloadListenerProbe",
                "run",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l());
        assert!(ran.is_ok(), "probe threw: {}", crate::java_error(env));
        let report: String = env.get_string(&JString::from(ran.unwrap())).unwrap().into();
        assert_eq!(
            report,
            "field=none\n\
             default=true\n\
             duplicate=IllegalStateException: Tried to register resource listener demo:one twice!\n\
             client=none\n\
             same=IllegalStateException: Resource listener with ID demo:two already in resource listener set with ID demo:one!\n\
             v1=IllegalStateException: Tried to register resource listener demo:one twice!\n\
             ordered=none [id, dependencies, id, id]\n\
             self=IllegalArgumentException: Tried to add a phase that depends on itself.\n\
             null-dependency=NullPointerException: The first listener identifier should not be null.\n\
             null-dependencies=NullPointerException: Cannot invoke \"java.util.Collection.forEach(java.util.function.Consumer)\" because the return value of \"net.fabricmc.fabric.api.resource.IdentifiableResourceReloadListener.getFabricDependencies()\" is null\n\
             null-id=NullPointerException: The listener identifier should not be null.\n\
             threw=true\n\
             models=true true false minecraft:models\n\
             models-dependency=none [id, dependencies, id]\n\
             models-self=IllegalArgumentException: Tried to add a phase that depends on itself.\n"
        );
        // Eight listeners were recorded: one, the client's one, and the six with dependencies
        // (Fabric records a listener before it reads them). None of them runs, and that is all
        // that is counted.
        assert_eq!(
            with(|s| s.backend.host().unknown_host_calls()),
            vec![(format!("bridge: {}", reload_listeners::NOT_RUN), 8)]
        );
        assert!(with(|s| s.raised.is_empty()));
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment is gone.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}
