//! Stage 1 dedicated test binary (`docs/hotspot/threads.md`, M5, B2'a, B4, m8):
//!
//! Spawns a logically non-daemon supervised worker, verifies inside that forced-daemon worker that:
//! 1. A child thread constructed via `ModThreads.onConstruct` inherits logical `isDaemon() == false`
//!    (even though its JVM parent is forced daemon);
//! 2. A worker created via `ModThreads.wrapFactory(Executors.defaultThreadFactory(), ...)` gets
//!    logical `isDaemon() == false` (before JVM daemonization) and JVM `isDaemon() == true`;
//! 3. Blocking the worker forever in `Semaphore.acquireUninterruptibly()` still lets
//!    `Vm::destroy_bounded(5s)` return `Ok(())` well within its deadline.
//!
//! Revert proof: reverting forced JVM daemonization causes `Vm::destroy_bounded` to fail with
//! `VmError::ShutdownTimeout`; reverting `Thread.<init>` / `wrapFactory` logical-daemon hooks
//! causes the child or `defaultThreadFactory` `isDaemon() == false` assertion to fail.

use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JString;
use std::time::{Duration, Instant};

const PROBE: &str = r#"package decaf.rt.sandbox;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.Semaphore;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

public final class DestroyBoundedProbe {
    public static String run() throws Exception {
        ModThreads.pushDispatchOrigin("mod-a", "main");
        CountDownLatch ready = new CountDownLatch(1);
        Semaphore forever = new Semaphore(0);
        AtomicReference<String> error = new AtomicReference<>();
        try {
            Thread worker = ModThreads.startForTest(() -> {
                try {
                    // Worker itself must be JVM-daemon so DestroyJavaVM never hangs,
                    // while logical isDaemon() matches creator (dispatch = false).
                    boolean workerLogical = ModThreads.isDaemon(Thread.currentThread());
                    boolean workerJvm = Thread.currentThread().isDaemon();
                    if (workerLogical) {
                        error.set("worker logical isDaemon was true");
                        return;
                    }
                    if (!workerJvm) {
                        error.set("worker JVM isDaemon was false");
                        return;
                    }
                    // 1. Child constructed inside forced-daemon worker inherits logical false (B4).
                    Thread child = new Thread(() -> {});
                    ModThreads.onConstruct(child, "mod/a/Worker");
                    boolean childLogical = ModThreads.isDaemon(child);
                    if (childLogical) {
                        error.set("child of forced-daemon worker had logical isDaemon == true");
                        return;
                    }
                    // 2. wrapFactory(Executors.defaultThreadFactory()) snapshots logical false (B2'a, m8).
                    ThreadFactory wrapped = ModThreads.wrapFactory(
                            Executors.defaultThreadFactory(),
                            ModThreads.resolveOrigin("mod/a/Worker"),
                            null);
                    Thread factoryWorker = wrapped.newThread(() -> {});
                    boolean factoryLogical = ModThreads.isDaemon(factoryWorker);
                    boolean factoryJvm = factoryWorker.isDaemon();
                    if (factoryLogical) {
                        error.set("defaultThreadFactory worker had logical isDaemon == true");
                        return;
                    }
                    if (!factoryJvm) {
                        error.set("defaultThreadFactory worker had JVM isDaemon == false");
                        return;
                    }
                } catch (Throwable t) {
                    error.set("probe failed: " + t);
                } finally {
                    ready.countDown();
                }
                // 3. Block uninterruptibly forever; DestroyJavaVM must still return quickly.
                forever.acquireUninterruptibly();
            }, "stuck-worker", "mod/a/Main");

            if (!ready.await(5, TimeUnit.SECONDS)) {
                return "timed out waiting for worker checks";
            }
            if (!worker.isAlive()) {
                return "worker exited before blocking";
            }
            return error.get() == null ? "OK" : error.get();
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }
}
"#;

#[test]
fn forced_daemon_workers_destroy_bounded_quickly_with_exact_logical_daemon() {
    let tmp = tempfile::tempdir().unwrap();
    let classes = s1::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/sandbox/DestroyBoundedProbe.java",
        PROBE,
    );
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    let vm = Vm::create(&config).unwrap();

    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: all local JNI references are released before detaching.
        let mut env = unsafe { thread.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        let outcome = s1::scope(&mut env, |env| {
            let _inst = s1::try_install_empty()?;
            let res = env
                .call_static_method(
                    "decaf/rt/sandbox/DestroyBoundedProbe",
                    "run",
                    "()Ljava/lang/String;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| s1::java_error(env))?;
            let text: String = env
                .get_string(&JString::from(res))
                .map_err(|e| e.to_string())?
                .into();
            Ok(text)
        })
        .unwrap();
        assert_eq!(outcome, "OK");
    }

    let t0 = Instant::now();
    // SAFETY: attachment dropped; stuck worker is forced JVM-daemon and holds no JNI natives.
    let destroyed = unsafe { vm.destroy_bounded(Duration::from_secs(5)) };
    let elapsed = t0.elapsed();
    assert!(
        destroyed.is_ok(),
        "Vm::destroy_bounded must succeed with forced-daemon worker blocked in Semaphore: {destroyed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "Vm::destroy_bounded should finish quickly, took {elapsed:?}"
    );
}
