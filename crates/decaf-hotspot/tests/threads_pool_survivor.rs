//! A parked user callback is not a quiescent pool. The timeout and early error
//! cases run in separate processes because each permanently poisons its VM.
use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::time::{Duration, Instant};

const PROBE: &str = r#"package decaf.rt.sandbox;
import java.util.Collection;
import java.util.concurrent.*;

public final class PoolSurvivor {
    static final Semaphore release = new Semaphore(0);
    static final CountDownLatch entered = new CountDownLatch(1);
    static final CountDownLatch shutdownEntered = new CountDownLatch(1);
    static volatile Thread worker;
    static volatile boolean watchdog;
    static volatile long contested;
    public static long elapsedMillis() {
        return TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - contested);
    }

    public static void run(boolean blockShutdown) throws Exception {
        var queue = new LinkedBlockingQueue<Runnable>() {
            @Override public Runnable take() throws InterruptedException {
                entered.countDown();
                if (!blockShutdown) release.acquireUninterruptibly();
                return super.take();
            }
            @Override public int drainTo(Collection<? super Runnable> target) {
                synchronized (Thread.currentThread()) {
                    contested = System.nanoTime();
                    shutdownEntered.countDown();
                    if (blockShutdown) {
                        try { watchdog = !release.tryAcquire(3, TimeUnit.SECONDS); }
                        catch (InterruptedException e) { throw new AssertionError(e); }
                    }
                }
                return super.drainTo(target);
            }
        };
        ModThreads.pushDispatchOrigin("pool-owner", "main");
        try {
            var pool = ModThreads.newSupervisedPoolForTest(
                    1, 1, 1, TimeUnit.SECONDS, queue, null, null, "pool/Main");
            // Isolate teardown failure from quiescence failure. No worker exists
            // in this variant, so finish must succeed before drainTo blocks.
            if (blockShutdown) return;
            worker = ModThreads.getForTest(ModThreads.submitForTest(pool, Thread::currentThread, "pool/Main"));
            if (!entered.await(2, TimeUnit.SECONDS)) throw new AssertionError("no user park");
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }
    public static boolean release(boolean blockShutdown) throws Exception {
        boolean invoked = shutdownEntered.await(2, TimeUnit.SECONDS);
        release.release(2);
        if (worker != null) worker.join(2000);
        return invoked && !watchdog && (worker == null || !worker.isAlive());
    }
}"#;

#[test]
fn user_queue_and_shutdown_callbacks_cannot_escape_close() {
    if let Ok(mode) = std::env::var("DECAF_POOL_SURVIVOR_CASE") {
        exercise(&mode);
        return;
    }
    for mode in ["park", "early", "shutdown"] {
        let status = std::process::Command::new("timeout")
            .args(["30s"])
            .arg(std::env::current_exe().unwrap())
            .arg("--nocapture")
            .env("DECAF_POOL_SURVIVOR_CASE", mode)
            .status()
            .unwrap();
        assert!(status.success(), "{mode}: {status}");
    }
}

fn exercise(mode: &str) {
    let dir = tempfile::tempdir().unwrap();
    let classes =
        s1::compile_runtime_with_probe(dir.path(), "decaf/rt/sandbox/PoolSurvivor.java", PROBE);
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    let shutdown = mode == "shutdown";
    {
        let mut attachment = vm.attach().unwrap();
        // SAFETY: local references never outlive this attachment.
        let mut env = unsafe { attachment.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        let mut sid = 0;
        let class = "decaf/rt/sandbox/PoolSurvivor";
        let args = [JValue::Bool(u8::from(shutdown))];
        let before = Instant::now();
        let result = s1::scope(&mut env, |env| {
            let installation = s1::try_install_empty()?;
            sid = s1::active_session_id();
            env.call_static_method(class, "run", "(Z)V", &args)
                .map_err(|_| s1::java_error(env))?;
            installation.set_start_deadline(Instant::now() + Duration::from_millis(150));
            if shutdown {
                assert!(s1::finish_window(env)?.is_none());
                assert!(s1::jvm_poisoned().is_none());
                return Ok(());
            }
            if mode == "early" {
                // The wrapper must also supervise exits before explicit finish.
                return Err("body failed".to_owned());
            }
            let why = s1::finish_window(env)?.expect("custom queue cannot certify idle");
            assert!(why.contains("pool worker failed"), "{why}");
            Ok(())
        });
        if shutdown {
            let entered = env
                .get_static_field(
                    class,
                    "shutdownEntered",
                    "Ljava/util/concurrent/CountDownLatch;",
                )
                .unwrap()
                .l()
                .unwrap();
            assert_eq!(
                env.call_method(&entered, "getCount", "()J", &[])
                    .unwrap()
                    .j()
                    .unwrap(),
                0,
                "setup: shutdown callback never acquired its monitor"
            );
            assert!(
                !env.get_static_field(class, "watchdog", "Z")
                    .unwrap()
                    .z()
                    .unwrap(),
                "shutdown returned only after helper monitor watchdog fired"
            );
            let elapsed = env
                .call_static_method(class, "elapsedMillis", "()J", &[])
                .unwrap()
                .j()
                .unwrap();
            assert!(
                elapsed < 1000,
                "shutdown exceeded its 150ms deadline by too much: {elapsed}ms"
            );
            let error = result.unwrap_err();
            assert!(
                error.contains("teardown supervision")
                    && error.contains("worker shutdown or native drain not certified"),
                "{error}"
            );
            eprintln!("shutdown refused after {elapsed}ms while monitor held: {error}");
        } else {
            assert_eq!(
                result.err().as_deref(),
                (mode == "early").then_some("body failed")
            );
        }
        assert!(before.elapsed() < Duration::from_secs(5));
        let events = s1::off_thread_counts_for(sid);
        if shutdown {
            assert!(events.is_empty(), "{events:?}");
        } else {
            assert_eq!(events.len(), 1, "{events:?}");
            assert_eq!(events[0].0, ["pool-owner"]);
            assert!(events[0].1.contains("outlived session"));
            assert_eq!(events[0].2, 1);
        }
        assert!(s1::jvm_poisoned().is_some());
        assert!(s1::try_install_empty().is_err());
        assert!(
            env.call_static_method(class, "release", "(Z)Z", &args)
                .unwrap()
                .z()
                .unwrap()
        );
        assert!(s1::jvm_poisoned().is_some());
    }
    // SAFETY: the blocked callback was released and the worker exited.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
