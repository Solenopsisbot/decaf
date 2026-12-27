//! Exercise the actual rewritten entry points with independent dispatch, submitting
//! and callback owners. Pool creation remains separate from task ownership.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
import java.nio.file.Path;
public class Owners {
    public static void run(String root) throws Throwable {
        Path dir = Path.of(root);
        String[] jars = {dir.resolve("submitter.jar").toString(), dir.resolve("maker.jar").toString()};
        ModThreads.registerJarOwners(jars, new String[]{"submitter", "maker"});
        Driver.open(jars, dir.resolve("facts").toString());
        ModThreads.pushDispatchOrigin("dispatch", "main");
        try {
            Class.forName("submitter.Helper", true, Driver.loader).getMethod("run").invoke(null);
        } catch (java.lang.reflect.InvocationTargetException wrapper) {
            wrapper.getCause().printStackTrace();
            throw wrapper.getCause();
        } finally { ModThreads.popDispatchOrigin(); }
    }
}"#;

const CALLBACKS: &str = r#"package maker;
import java.util.concurrent.Callable;
import java.util.function.Supplier;
import submitter.Helper;
public class Tasks {
    public static class Work implements Runnable {
        public void run() { Helper.hit(); }
    }
    public static Callable<Integer> callable() {
        return new Callable<>() { public Integer call() { return Helper.hit(); } };
    }
    public static Supplier<Integer> supplier() { return Helper::hit; }
    public static Runnable capturing(int v) {
        return () -> { if (Helper.hit() != v) throw new AssertionError(); };
    }
    public static java.util.TimerTask timer() {
        return new java.util.TimerTask() { public void run() { Helper.hit(); } };
    }
}"#;

const SUBMITTER: &str = r#"package submitter;
import java.util.concurrent.*;
import maker.Tasks;
public class Helper {
    public static int hit() {
        Thread.currentThread().threadId();
        try { new java.util.Timer("unsafe", false).cancel(); throw new AssertionError(); }
        catch (Error e) {
            if (!"unsupported non-daemon or subclass Timer".equals(e.getMessage())) throw e;
        }
        return 42;
    }
    public static void run() throws Exception {
        var pool = Executors.newFixedThreadPool(2);
        pool.submit(new Tasks.Work()).get();
        if (pool.submit(Tasks.callable()).get() != 42) throw new AssertionError();
        var f = CompletableFuture.supplyAsync(Tasks.supplier(), pool);
        if (f.join() != 42) throw new AssertionError();
        CompletableFuture.runAsync(Tasks.capturing(42)).join();
        var clock = Executors.newScheduledThreadPool(1);
        if (clock.schedule(Tasks.callable(), 0, TimeUnit.SECONDS).get() != 42) throw new AssertionError();
        var go = new CountDownLatch(1);
        var pending = CompletableFuture.runAsync(() -> {
            try { go.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
        }, pool);
        var dependent = pending.thenRun(new Tasks.Work());
        go.countDown();
        dependent.join();
        pool.execute(new Tasks.Work());
        var timer = new java.util.Timer("distinct owner", true);
        try { timer.schedule(Tasks.timer(), 60000, 60000); throw new AssertionError(); }
        catch (Error e) {
            if (!"cross-origin Timer submission".equals(e.getMessage())) throw e;
        } finally { timer.cancel(); }
    }
}"#;

#[test]
fn callbacks_carry_both_owners() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Owners.java", DRIVER);
    fs::write(root.join("facts"), "").unwrap();
    fs::write(root.join("Helper.java"), SUBMITTER).unwrap();
    fs::write(root.join("Tasks.java"), CALLBACKS).unwrap();
    assert!(
        Command::new("javac")
            .current_dir(root)
            .args(["--release", "25", "-d", "mods", "Helper.java", "Tasks.java"])
            .status()
            .unwrap()
            .success()
    );
    for package in ["maker", "submitter"] {
        assert!(
            Command::new("jar")
                .current_dir(root)
                .args(["cf", &format!("{package}.jar"), "-C", "mods", package])
                .status()
                .unwrap()
                .success()
        );
    }
    let mut config = VmConfig::from_env(root.join("classes").to_str().unwrap()).unwrap();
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
            let path = env.new_string(root.to_str().unwrap()).unwrap();
            env.call_static_method(
                "decaf/rt/sandbox/Owners",
                "run",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&path)],
            )
            .map_err(|_| rt::java_error(env))?;
            assert!(rt::finish_window(env)?.is_some());
            let rows = rt::off_thread_counts_for(sid);
            let (count, refused, outside, host) = rt::close_empty_session()?;
            let events = rt::off_thread_refusals_for(sid);
            let owners = ["dispatch", "maker", "submitter"];
            assert_eq!(events.len(), 7, "{events:?} {rows:?}");
            assert!(
                events.iter().all(|e| e.mod_ids == owners
                    && e.stage == "main"
                    && e.reason == "unsupported non-daemon or subclass Timer"),
                "{events:?}"
            );
            for (key, expected) in [
                ("java/lang/Thread#threadId()J", 7),
                ("hotspot#mod thread not joined()V", 1),
                ("hotspot#cross-origin Timer submission()V", 1),
            ] {
                assert!(
                    rows.iter()
                        .any(|(mods, k, n)| mods == &owners && k == key && *n == expected),
                    "{rows:?}"
                );
            }
            assert!(
                rows.iter()
                    .any(|(mods, k, n)| mods == &["dispatch", "submitter"]
                        && k == "hotspot#mod thread outlived session()V"
                        && *n == 2),
                "{rows:?}"
            );
            assert_eq!(
                (count, refused, outside),
                (12, 8, 0),
                "{rows:?} {:?}",
                host.unknown_host_calls()
            );
            rt::teardown_threads(env, sid, true)?;
            assert!(rt::late_events_for(sid).is_empty());
            drop(inst);
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attached threads, only daemon workers survive.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
