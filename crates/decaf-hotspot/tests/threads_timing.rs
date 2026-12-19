//! Vary execution on both sides of finishWindow entry. Each child gets a private,
//! disposable JVM. Identical full keys and attributed refusals are required in every run.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{
    env, fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
import java.util.concurrent.*;

public class Timing {
    public static void run(String jar, String facts, int delay) throws Throwable {
        Driver.open(new String[]{jar}, facts);
        var go = new CountDownLatch(1);
        var done = new CountDownLatch(4);
        ModThreads.pushDispatchOrigin("timing", "main");
        try {
            Class<?> mod = Class.forName("mod.Work", true, Driver.loader);
            mod.getMethod("start", CountDownLatch.class, CountDownLatch.class, boolean.class)
                    .invoke(null, go, done, delay != 0);
            if (delay == 0) {
                go.countDown();
                if (!done.await(5, TimeUnit.SECONDS)) throw new AssertionError("missing work");
                // The probe waits outside the sandbox. This is not a mod-observed join.
                ((Thread) mod.getField("raw").get(null)).join();
                var finite = (ExecutorService) mod.getField("finite").get(null);
                if (!finite.awaitTermination(5, TimeUnit.SECONDS)) throw new AssertionError();
            } else {
                // Wait for the actual admission fence. Avoid relying on how long
                // the JNI return and transition into finishWindow take.
                var lock = ModThreads.class.getDeclaredField("STATE_LOCK");
                var accepting = ModThreads.class.getDeclaredField("accepting");
                lock.setAccessible(true);
                accepting.setAccessible(true);
                Object state = lock.get(null);
                Thread.ofPlatform().daemon().start(() -> {
                    try {
                        while (true) {
                            synchronized (state) { if (!accepting.getBoolean(null)) break; }
                            Thread.sleep(1);
                        }
                        Thread.sleep(delay);
                        go.countDown();
                    } catch (Exception e) { throw new AssertionError(e); }
                });
            }
        } finally { ModThreads.popDispatchOrigin(); }
    }
}"#;

const MOD: &str = r#"package mod;
import java.util.concurrent.*;
public class Work {
    public static Thread raw;
    public static ExecutorService finite;
    public static void start(CountDownLatch go, CountDownLatch done, boolean hold) throws Exception {
        var ready = new CountDownLatch(6);
        Runnable failure = () -> {
            ready.countDown();
            try { go.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
            Thread.currentThread().threadId();
            try { new java.util.Timer("unsafe", false).cancel(); throw new AssertionError(); }
            catch (Error e) {
                if (!"unsupported non-daemon or subclass Timer".equals(e.getMessage())) throw e;
                done.countDown();
            }
        };
        raw = new Thread(() -> {
            ready.countDown();
            if (hold) new Semaphore(0).acquireUninterruptibly();
        });
        raw.start();
        var mixed = Executors.newFixedThreadPool(2);
        mixed.execute(() -> {
            ready.countDown();
            new Semaphore(0).acquireUninterruptibly();
        });
        mixed.execute(failure);
        finite = Executors.newSingleThreadExecutor();
        finite.execute(failure);
        finite.shutdown();
        var clock = Executors.newScheduledThreadPool(2);
        clock.schedule(failure, 1, TimeUnit.MILLISECONDS);
        clock.scheduleWithFixedDelay(failure, 0, 1, TimeUnit.DAYS);
        ready.await();
    }
}"#;

#[test]
fn perturb_detached_work() {
    if let Ok(path) = env::var("DECAF_TIMING_FIXTURE") {
        run(
            Path::new(&path),
            env::var("DECAF_TIMING_DELAY").unwrap().parse().unwrap(),
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Timing.java", DRIVER);
    fs::write(root.join("facts"), "").unwrap();
    fs::write(root.join("Work.java"), MOD).unwrap();
    assert!(
        Command::new("javac")
            .current_dir(root)
            .args(["--release", "25", "-d", "mod", "Work.java"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("jar")
            .current_dir(root)
            .args(["cf", "mod.jar", "-C", "mod", "."])
            .status()
            .unwrap()
            .success()
    );
    for delay in [0, 160, 30, 0, 95, 180] {
        let child = Command::new(env::current_exe().unwrap())
            .env("DECAF_TIMING_FIXTURE", root)
            .env("DECAF_TIMING_DELAY", delay.to_string())
            .arg("--nocapture")
            .status()
            .unwrap();
        assert!(child.success(), "release {delay} ms: {child}");
    }
}

fn run(root: &Path, delay: i32) {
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
            let jar = env
                .new_string(root.join("mod.jar").to_str().unwrap())
                .unwrap();
            let facts = env
                .new_string(root.join("facts").to_str().unwrap())
                .unwrap();
            env.call_static_method(
                "decaf/rt/sandbox/Timing",
                "run",
                "(Ljava/lang/String;Ljava/lang/String;I)V",
                &[
                    JValue::Object(&jar),
                    JValue::Object(&facts),
                    JValue::Int(delay),
                ],
            )
            .map_err(|_| rt::java_error(env))?;
            let start = Instant::now();
            assert!(rt::finish_window(env)?.is_some());
            assert!(
                start.elapsed() < Duration::from_millis(800),
                "ticker consumed close budget"
            );
            let mut rows = rt::off_thread_counts_for(sid);
            let (count, refused, outside, host) = rt::close_empty_session()?;
            let events = rt::off_thread_refusals_for(sid);
            rows.sort();
            let expected = [
                ("hotspot#mod thread not joined()V", 5),
                ("hotspot#mod thread outlived session()V", 4),
                ("hotspot#scheduled delayed/periodic task()V", 2),
                ("java/lang/Thread#threadId()J", 4),
            ];
            assert_eq!(
                rows,
                expected.map(|(k, n)| (vec!["timing".to_string()], k.to_string(), n)),
                "release {delay} ms"
            );
            assert_eq!(
                (count, refused, outside),
                (15, 4, 0),
                "{events:?} {:?}",
                host.unknown_host_calls()
            );
            assert_eq!(events.len(), 4, "{events:?}");
            assert!(
                events.iter().all(|e| e.mod_ids == ["timing"]
                    && e.stage == "main"
                    && e.reason == "unsupported non-daemon or subclass Timer"),
                "{events:?}"
            );
            rt::teardown_threads(env, sid, true)?;
            assert!(rt::late_events_for(sid).is_empty());
            drop(inst);
            assert!(rt::try_install_empty().is_err());
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attached threads, only daemon workers survive.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
