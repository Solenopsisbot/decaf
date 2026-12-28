//! The answers off the dispatch thread, over a stand-in `FabricLoader` shim.
use super::*;
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::FabricExactMod;
use std::process::Command;

const LOADER_SHIM: &str = r#"package net.fabricmc.loader.api;
import decaf.rt.Bridge;
public interface FabricLoader {
    static FabricLoader getInstance() {
        int route = decaf.rt.SymbolicCall.route(Integer.getInteger("fixture.route"));
        return (FabricLoader) Bridge.call(route, null, new Object[0]);
    }
    boolean isModLoaded(String id);
    boolean isDevelopmentEnvironment();
}
"#;

const PROBE: &str = r#"package decaf.rt;
import decaf.rt.sandbox.ModThreads;
import java.util.concurrent.CompletableFuture;
import java.util.function.Supplier;
import net.fabricmc.loader.api.FabricLoader;

public final class WorkerAnswersProbe {
    static Object onWorker(Supplier<Object> body, String stage) throws Exception {
        Object[] result = new Object[1];
        ModThreads.pushDispatchOrigin("fixture", stage);
        try {
            Thread t = ModThreads.startForTest(() -> {
                try { result[0] = body.get(); } catch (Throwable e) { result[0] = e; }
            }, "asker", null);
            ModThreads.joinForTest(t);
        } finally { ModThreads.popDispatchOrigin(); }
        return result[0];
    }
    static void refused(Object answer) {
        if (!(answer instanceof Refused e) || !"bridge call from mod thread".equals(e.getMessage()))
            throw new AssertionError("not refused: " + answer);
    }
    static void same(Object expected, Object answer) {
        if (answer instanceof Throwable t) throw new AssertionError("failed", t);
        if (expected instanceof Boolean ? !expected.equals(answer) : expected != answer)
            throw new AssertionError(expected + " != " + answer);
    }

    /** No answer without `readyLoader`, although dispatch has the object by now. */
    public static void notReady() throws Exception {
        if (FabricLoader.getInstance() == null) throw new AssertionError();
        refused(onWorker(FabricLoader::getInstance, "main"));
        FabricLoader loader = FabricLoader.getInstance();
        refused(onWorker(() -> loader.isModLoaded("fixture"), "main"));
    }

    public static void ready() throws Exception {
        WorkerAnswers.readyLoader();
        Object early = onWorker(FabricLoader::getInstance, "mixin-plugin:onLoad");
        FabricLoader loader = FabricLoader.getInstance();
        same(loader, early);
        same(loader, onWorker(FabricLoader::getInstance, "main"));
        same(true, onWorker(() -> FabricLoader.getInstance().isModLoaded("fixture"), "main"));
        same(false, onWorker(() -> FabricLoader.getInstance().isModLoaded("absent"), "main"));
        same(false, onWorker(() -> FabricLoader.getInstance().isModLoaded(null), "main"));
        same(true, loader.isModLoaded("fixture"));
        // A window on the dispatch thread is off dispatch too.
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            var window = ModThreads.thenApplyForTest(CompletableFuture.completedFuture(""),
                    x -> FabricLoader.getInstance().isModLoaded("fixture") ? FabricLoader.getInstance() : null, null);
            same(loader, ModThreads.cfJoinForTest(window));
        } finally { ModThreads.popDispatchOrigin(); }
    }

    /** What is not a launch constant, or not this launch's loader, keeps its refusal. */
    public static void others() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        refused(onWorker(loader::isDevelopmentEnvironment, "main"));
        String owner = "net/fabricmc/loader/api/FabricLoader", desc = "(Ljava/lang/String;)Z";
        refused(onWorker(() -> Bridge.callNamed(owner, "isModLoaded", desc, new Object(), new Object[]{"fixture"}), "main"));
        refused(onWorker(() -> Bridge.callNamed(owner, "isModLoaded", "()Z", loader, new Object[0]), "main"));
    }

    /**
     * The mod loader sends an interface call through `SymbolicCall`. A worker may be the first to
     * reach the site: naming the declaring class itself asks the bridge nothing.
     */
    public static void links() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        same(true, onWorker(() -> linked(loader, "net/fabricmc/loader/api/FabricLoader", "linked"), "main"));
    }

    /** Another owner needs an alias of the route table: the refused lookup stays an event. */
    public static void linksInherited() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        same(true, onWorker(() -> linked(loader, "fixture/Inherited", "legacy: "), "main"));
    }

    private static Object linked(FabricLoader loader, String owner, String adapter) {
        try {
            var lookup = java.lang.invoke.MethodHandles.lookup();
            var method = java.lang.invoke.MethodType.methodType(boolean.class, String.class);
            var site = SymbolicCall.bootstrap(lookup, "isModLoaded", method.insertParameterTypes(0, FabricLoader.class),
                    lookup.findVirtual(FabricLoader.class, "isModLoaded", method), owner);
            if (!SymbolicCall.lastLink.startsWith(adapter)) throw new AssertionError(SymbolicCall.lastLink);
            return (boolean) site.dynamicInvoker().invokeExact(loader, "fixture");
        } catch (Throwable e) { throw new AssertionError(e); }
    }

    /** The surface here is not the pinned release's, so its version name is not known. */
    public static void version() throws Exception {
        for (String stage : new String[]{"main", "mixin-plugin:onLoad"}) {
            Object answer = onWorker(() -> Carriers.detectedVersionName(Object.class, Object.class), stage);
            if (answer != null) throw new AssertionError(String.valueOf(answer));
        }
    }
}
"#;

fn exact_host() -> StdHost {
    let mut host = StdHost::new().with_mod("fixture", "1.0.0");
    let doc = br#"{"schemaVersion":1,"id":"fixture","version":"1.0.0"}"#;
    let fixture = FabricExactMod::from_bytes("fixture", doc, None).unwrap();
    host.set_exact_fabric_mods([("fixture".to_owned(), fixture)].into());
    host
}

#[test]
fn a_mod_thread_is_answered_only_from_what_the_launch_fixed() {
    const CHILD: &str = "DECAF_WORKER_ANSWERS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let name = "bridge::worker_answers_tests::a_mod_thread_is_answered_only_from_what_the_launch_fixed";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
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
    let tmp = tempfile::tempdir().unwrap();
    let classes = crate::threads_test_support::compile_runtime_with_probe(
        tmp.path(),
        "net/fabricmc/loader/api/FabricLoader.java",
        LOADER_SHIM,
    );
    let probe = tmp.path().join("WorkerAnswersProbe.java");
    std::fs::write(&probe, PROBE).unwrap();
    let compiled = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .arg("-cp")
        .arg(&classes)
        .arg(&probe)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let facts = || Facts::read("facts/fabric.txt").unwrap();
    let route = State::try_new(StdHost::new(), facts())
        .unwrap()
        .routes
        .declared(
            "net/fabricmc/loader/api/FabricLoader",
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        )
        .unwrap();
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
    config.options.extend([
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Ddecaf.threads.test.hooks=1".into(),
        format!("-Dfixture.route={route}"),
    ]);
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: all JNI references stay within this attachment.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        crate::mixin::register(env)?;
        for (exact, steps) in [
            (
                true,
                &[
                    "notReady",
                    "ready",
                    "others",
                    "links",
                    "linksInherited",
                    "version",
                ][..],
            ),
            // Without the loader's real selection `readyLoader` makes nothing.
            (false, &["inexact"]),
        ] {
            let host = if exact { exact_host() } else { StdHost::new() };
            let _session = try_install(State::try_new(host, facts())?)?;
            let sid = active_session_id();
            for step in steps {
                let before = crate::threads_test_support::bridge_events_for(sid).len();
                let (method, refusals) = match *step {
                    "notReady" => ("notReady", 2),
                    "ready" => ("ready", 0),
                    "others" => ("others", 3),
                    "links" => ("links", 0),
                    "linksInherited" => ("linksInherited", 1),
                    "version" => ("version", 0),
                    _ => {
                        env.call_static_method("decaf/rt/WorkerAnswers", "readyLoader", "()V", &[])
                            .map_err(|_| crate::java_error(env))?;
                        ("notReady", 2)
                    }
                };
                env.call_static_method("decaf/rt/WorkerAnswersProbe", method, "()V", &[])
                    .map_err(|_| format!("{step}: {}", crate::java_error(env)))?;
                // Every refusal is still an event of the mod's.
                let events = crate::threads_test_support::bridge_events_for(sid);
                assert_eq!(events.len() - before, refusals, "{step}: {events:?}");
                assert!(events.iter().all(|e| e.mod_ids == ["fixture"]));
            }
            with(|s| {
                let counted = s.backend.host().unknown_host_calls();
                assert_eq!(counted, [], "exact: {exact}");
            });
        }
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment has been detached.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}
