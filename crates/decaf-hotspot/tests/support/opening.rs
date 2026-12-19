//! Run a rewritten plugin in the actual Mixin selection window. No dispatch origin or test hooks.
mod mixin_libs;
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
import decaf.rt.fabric.Entrypoints;
public class Opening {
    public static void run(String jar, String facts, String id) throws Throwable {
        String[] jars = {jar}, empty = {};
        ModThreads.registerJarOwners(jars, new String[]{id});
        Entrypoints.open(jars, facts, empty, empty, empty, empty, empty, "SERVER",
                new String[]{id, "open.mixins.json", "0", "0"}, empty);
        if (Entrypoints.mixinFailure() != null) throw new AssertionError(Entrypoints.mixinFailure());
        Class<?> plugin = Driver.loader.loadClass("fixture.FabricMixinPlugin");
        if (!plugin.getField("selected").getBoolean(null)) throw new AssertionError("onLoad did not run");
    }
}"#;

const PLUGIN: &str = r#"package fixture;
import java.util.*;
import java.util.concurrent.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;

public class FabricMixinPlugin extends Base implements IMixinConfigPlugin {
    public static boolean selected;
    public void onLoad(String name) {
        try { ready.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
        if (new java.io.File("missing").listFiles(f -> true) != null) throw new AssertionError();
        selected = true;
    }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String target, ClassNode node, String mixin, IMixinInfo info) {}
    public void postApply(String target, ClassNode node, String mixin, IMixinInfo info) {}
}
"#;

pub fn run(id: &str, base: &str, outlived: usize, unjoined: usize) {
    let Some(mut libs) = mixin_libs::mixin_libs() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Opening.java", DRIVER);
    libs.insert(0, classes.clone());
    let cp = std::env::join_paths(libs).unwrap();
    let sources = fs::read_dir("java/decaf/rt/mixin/impl")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "java"));
    let javac = || {
        let mut cmd = Command::new("javac");
        cmd.args(["--release", "25", "-proc:none", "-cp"])
            .arg(&cp)
            .arg("-d");
        cmd
    };
    assert!(
        javac()
            .arg(&classes)
            .args(sources)
            .status()
            .unwrap()
            .success()
    );
    let plugin = root.join("FabricMixinPlugin.java");
    fs::write(&plugin, format!("{PLUGIN}{base}")).unwrap();
    let out = root.join("mod");
    assert!(javac().arg(&out).arg(plugin).status().unwrap().success());
    fs::write(out.join("open.mixins.json"), r#"{"required":true,"package":"fixture.mixins","compatibilityLevel":"JAVA_21","plugin":"fixture.FabricMixinPlugin","mixins":[]}"#).unwrap();
    fs::write(root.join("facts"), "").unwrap();
    assert!(
        Command::new("jar")
            .current_dir(root)
            .args(["cf", "mod.jar", "-C", "mod", "."])
            .status()
            .unwrap()
            .success()
    );
    let mut config = VmConfig::from_env(cp.to_str().unwrap()).unwrap();
    config.options.extend([
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Ddecaf.spike.facts=1".into(),
    ]);
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: scoped to this attachment.
        let mut env = unsafe { thread.raw_env() };
        rt::scope(&mut env, |env| {
            rt::register_sandbox(env)?;
            rt::register_mixin(env)?;
            let inst = rt::try_install_empty()?;
            let sid = rt::active_session_id();
            let jar = env
                .new_string(root.join("mod.jar").to_str().unwrap())
                .unwrap();
            let facts = env
                .new_string(root.join("facts").to_str().unwrap())
                .unwrap();
            let owner = env.new_string(id).unwrap();
            env.call_static_method(
                "decaf/rt/sandbox/Opening",
                "run",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(&jar),
                    JValue::Object(&facts),
                    JValue::Object(&owner),
                ],
            )
            .map_err(|_| rt::java_error(env))?;
            assert!(rt::finish_window(env)?.is_some());
            let mut rows = rt::off_thread_counts_for(sid);
            let (count, refused, outside, host) = rt::close_empty_session()?;
            let mut expected = vec![(
                vec![id.to_string()],
                "hotspot#mod thread outlived session()V".to_string(),
                outlived,
            )];
            if unjoined > 0 {
                expected.push((
                    vec![id.to_string()],
                    "hotspot#mod thread not joined()V".to_string(),
                    unjoined,
                ));
            }
            expected.sort();
            rows.sort();
            assert_eq!(rows, expected);
            assert_eq!(
                (count, refused, outside),
                (outlived + unjoined, 0, 0),
                "{:?}",
                host.unknown_host_calls()
            );
            assert!(rt::off_thread_refusals_for(sid).is_empty());
            rt::teardown_threads(env, sid, true)?;
            drop(inst);
            assert!(rt::try_install_empty().is_err());
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: all attachments dropped, only daemon workers remain.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
