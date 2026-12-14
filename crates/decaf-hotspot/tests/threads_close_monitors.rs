//! Each poisoned JVM lives in its own bounded subprocess. The in-JVM watchdog
//! releases a contested monitor only after the launch deadline has expired.
use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::time::{Duration, Instant};

const CLASS: &str = "decaf/rt/sandbox/CloseMonitor";
const PROBE: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Refused;
import java.util.concurrent.*;

public final class CloseMonitor {
    static final CountDownLatch held = new CountDownLatch(1);
    static final CountDownLatch release = new CountDownLatch(1);
    static volatile boolean watchdog;
    static Thread holder, renamer, poolWorker;
    static boolean heldDispatch;

    static void waitForClose() {
        held.countDown();
        try { watchdog = !release.await(4, TimeUnit.SECONDS); }
        catch (InterruptedException e) { throw new AssertionError(e); }
    }

    public static void setup(String mode) throws Exception {
        ModThreads.pushDispatchOrigin("pool-owner", "main");
        try {
            if (mode.equals("clean") || mode.equals("trailing") || mode.equals("count") || mode.equals("raw")) {
                ThreadFactory factory = mode.equals("raw") ? null : r -> new Thread(() -> {
                    r.run();
                    if (mode.equals("trailing")) new Refused("post-wrapper");
                    if (mode.equals("count")) ModThreads.countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
                });
                var pool = ModThreads.newSupervisedPoolForTest(1, 1, 1, TimeUnit.SECONDS,
                        null, factory, null, "pool/Main");
                ModThreads.pushDispatchOrigin("submitter", "main");
                try {
                    poolWorker = ModThreads.getForTest(ModThreads.submitForTest(pool, Thread::currentThread, "task/Main"));
                } finally { ModThreads.popDispatchOrigin(); }
                if (!mode.equals("raw")) {
                    pool.shutdown();
                    if (!poolWorker.join(java.time.Duration.ofSeconds(2))) throw new AssertionError("setup: still live");
                    return;
                }
            }
        } finally { ModThreads.popDispatchOrigin(); }

        Thread dispatch = Thread.currentThread();
        heldDispatch = mode.equals("dispatch");
        ModThreads.setName(dispatch, "named-dispatch");
        ModThreads.pushDispatchOrigin("raw-owner", "main");
        try {
            holder = ModThreads.startForTest(() -> {
                if (mode.equals("raw")) waitForClose();
                else synchronized (mode.equals("dispatch") ? dispatch : Thread.currentThread()) {
                    waitForClose();
                    if (heldDispatch) dispatch.setName("host-sentinel");
                }
            }, "holder", "raw/Main");
            if (!held.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: holder never entered");
            if (mode.equals("rename")) {
                renamer = ModThreads.startForTest(() -> ModThreads.setName(holder, "stale"), "renamer", "raw/Main");
                long until = System.nanoTime() + TimeUnit.SECONDS.toNanos(2);
                while (renamer.getState() != Thread.State.BLOCKED) {
                    if (System.nanoTime() >= until) throw new AssertionError("setup: rename never blocked");
                    Thread.sleep(1);
                }
            }
        } finally { ModThreads.popDispatchOrigin(); }
    }

    public static boolean releaseAndCheck() throws Exception {
        Thread restore = null;
        if (heldDispatch) {
            for (Thread t : Thread.getAllStackTraces().keySet()) {
                if (t.getName().equals("decaf-restore-name")) restore = t;
            }
            if (restore == null) throw new AssertionError("setup: no pending restoration");
        }
        release.countDown();
        if (holder != null) holder.join(2000);
        if (renamer != null) renamer.join(2000);
        if (restore != null && !restore.join(java.time.Duration.ofSeconds(2))) return false;
        String name = Thread.currentThread().getName();
        if (heldDispatch ? !name.equals("host-sentinel") : name.equals("named-dispatch")) return false;
        return (holder == null || (!holder.isAlive() && holder.getName().equals("holder")))
            && (renamer == null || !renamer.isAlive()) && (poolWorker == null || !poolWorker.isAlive());
    }
}"#;

#[test]
fn close_is_independent_of_public_monitors_and_raw_thread_lifetimes() {
    if let Ok(mode) = std::env::var("DECAF_THREAD_CLOSE_CASE") {
        exercise(&mode);
        return;
    }
    let mut failed = Vec::new();
    for mode in ["rename", "dispatch", "raw", "trailing", "count", "clean"] {
        let status = std::process::Command::new("timeout")
            .arg("20s")
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "close_is_independent_of_public_monitors_and_raw_thread_lifetimes",
                "--nocapture",
            ])
            .env("DECAF_THREAD_CLOSE_CASE", mode)
            .status()
            .unwrap();
        if !status.success() {
            failed.push((mode, status));
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

fn exercise(mode: &str) {
    let dir = tempfile::tempdir().unwrap();
    let classes =
        s1::compile_runtime_with_probe(dir.path(), "decaf/rt/sandbox/CloseMonitor.java", PROBE);
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    {
        let mut attachment = vm.attach().unwrap();
        // SAFETY: local references stay on this attachment.
        let mut env = unsafe { attachment.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        s1::scope(&mut env, |env| {
            let installation = s1::try_install_empty()?;
            let sid = s1::active_session_id();
            let arg = env.new_string(mode).unwrap();
            env.call_static_method(
                CLASS,
                "setup",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&arg)],
            )
            .map_err(|_| format!("setup {mode}: {}", s1::java_error(env)))?;
            eprintln!("setup {mode} ready");
            let deadline = Instant::now() + Duration::from_millis(900);
            installation.set_start_deadline(deadline);
            let reason = s1::finish_window(env)?;
            let (unknown, refusals, _, _) = s1::close_empty_session()?;
            let teardown = s1::teardown_threads(env, sid, false);
            let timely = Instant::now() < deadline;
            let watchdog = env
                .get_static_field(CLASS, "watchdog", "Z")
                .unwrap()
                .z()
                .unwrap();
            let events = s1::off_thread_counts_for(sid);
            let poisoned = s1::jvm_poisoned().is_some();
            let released = env
                .call_static_method(CLASS, "releaseAndCheck", "()Z", &[])
                .map_err(|_| s1::java_error(env))?
                .z()
                .unwrap();
            assert!(!watchdog, "{mode}: close waited for monitor watchdog");
            assert!(released, "{mode}: worker survived release or stale rename");
            assert_eq!(reason.is_some(), mode != "clean", "{mode}: {reason:?}");
            assert_eq!(poisoned, mode != "clean");
            assert!(timely, "{mode}: deadline exhausted, teardown={teardown:?}");
            let charge = |owner: &str, key: &str, n: usize| {
                assert!(
                    events.contains(&(vec![owner.to_string()], key.to_string(), n)),
                    "{mode}: {events:?}"
                );
            };
            if matches!(mode, "clean" | "trailing" | "count") {
                let dirty = usize::from(mode != "clean");
                let counted = dirty + usize::from(mode == "count");
                assert_eq!(
                    (unknown, refusals),
                    (counted, usize::from(mode == "trailing")),
                    "{mode}: {events:?}"
                );
                assert_eq!(events.len(), counted);
                if dirty != 0 {
                    charge("pool-owner", "hotspot#mod thread outlived session()V", 1);
                }
                if mode == "trailing" {
                    let refused = s1::off_thread_refusals_for(sid);
                    assert_eq!(refused.len(), 1);
                    assert_eq!(refused[0].mod_ids, ["pool-owner"]);
                    assert_eq!(refused[0].reason, "post-wrapper");
                } else if mode == "count" {
                    charge("pool-owner", "java/lang/Thread#isDaemon()Z", 1);
                }
            } else {
                assert_eq!(events.len(), 1, "{events:?}");
                let survivors = if mode == "rename" { 2 } else { 1 };
                charge(
                    "raw-owner",
                    "hotspot#mod thread outlived session()V",
                    survivors,
                );
                assert_eq!((unknown, refusals), (survivors, 0));
            }
            let late = s1::late_events_for(sid);
            assert_eq!(late.len(), usize::from(mode == "rename"), "{late:?}");
            if mode == "rename" {
                assert_eq!(late[0].mod_ids, ["raw-owner"]);
                assert_eq!(
                    late[0].reason,
                    "count: java/lang/Thread#setName(Ljava/lang/String;)V"
                );
            }
            teardown?;
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: releaseAndCheck verified termination before detach.
    unsafe { vm.destroy_bounded(Duration::from_secs(4)) }.unwrap();
}

// Keep only a weak reference reachable after a task returning an integer.
// All cases use distinct submitter and pool owners.
const EXIT_PROBE: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Refused;
import java.lang.ref.WeakReference;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicReference;

public final class WorkerExitProbe {
    static final CountDownLatch held = new CountDownLatch(1), release = new CountDownLatch(1);
    static Thread raw;
    static boolean delayBinding;
    static volatile boolean ran, imported, queueChecked;
    static volatile Future<Integer> observed;

    public static void beforeBind() {
        if (!delayBinding) return;
        pause();
    }

    static void pause() {
        held.countDown();
        try {
            if (!release.await(4, TimeUnit.SECONDS)) throw new AssertionError("release timed out");
        } catch (InterruptedException e) { throw new AssertionError(e); }
    }

    static WeakReference<Thread> runPool(String mode) throws Exception {
        AtomicReference<Thread> worker = new AtomicReference<>();
        ThreadFactory factory = r -> {
            if (mode.equals("queued")) return null;
            Thread t = new Thread(() -> {
                r.run();
                if (mode.equals("gc-refusal")) new Refused("factory-tail");
                if (mode.equals("gc-count")) ModThreads.countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
                if (mode.startsWith("import")) {
                    try { imported = ModThreads.getForTest(observed) == 42; }
                    catch (Exception e) { throw new AssertionError(e); }
                }
            });
            worker.set(t);
            return t;
        };
        var pool = ModThreads.newSupervisedPoolForTest(0, 1, 20, TimeUnit.SECONDS,
                null, factory, null, "pool/Main");
        ModThreads.pushDispatchOrigin("submitter", "main");
        try {
            observed = ModThreads.submitForTest(pool, () -> {
                if (mode.equals("import-count")) ModThreads.countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
                return 42;
            }, "task/Main");
            if (mode.equals("queued")) {
                if (!observed.cancel(false)) throw new AssertionError("setup: cancel lost");
                try { ModThreads.getForTest(observed); throw new AssertionError("expected cancellation"); }
                catch (CancellationException expected) {}
                if (pool.getQueue().size()!=1) throw new AssertionError("setup: cancelled task left queue");
                return null;
            }
            if (ModThreads.getForTest(observed)!=42) throw new AssertionError("setup: bad answer");
        } finally { ModThreads.popDispatchOrigin(); }
        pool.shutdown();
        Thread t = worker.getAndSet(null);
        if (!t.join(java.time.Duration.ofSeconds(2))) throw new AssertionError("setup: worker live");
        if (mode.startsWith("import") && !imported) throw new AssertionError("setup: get failed");
        return new WeakReference<>(t);
    }

    public static void setup(String mode) throws Exception {
        ModThreads.pushDispatchOrigin("pool-owner", "main");
        try {
            if (mode.equals("queue-check")) {
                Thread dispatch = Thread.currentThread();
                var queue = new LinkedBlockingQueue<Runnable>() {
                    @Override public boolean isEmpty() {
                        if (Thread.currentThread() == dispatch) throw new AssertionError("queue on dispatch");
                        queueChecked = true;
                        return super.isEmpty();
                    }
                };
                ModThreads.newSupervisedPoolForTest(0, 1, 20, TimeUnit.SECONDS,
                        queue, null, null, "pool/Main");
                return;
            }
            if (mode.equals("late-bind") || mode.equals("sealed")) {
                delayBinding = mode.equals("late-bind");
                raw = ModThreads.startForTest(() -> {
                    if (!delayBinding) pause();
                    ran = true;
                    if (delayBinding) new Refused("late-bind-body");
                    else ModThreads.countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
                }, "delayed-worker", "pool/Main");
                if (!held.await(2,TimeUnit.SECONDS)) throw new AssertionError("setup: no worker signal");
                return;
            }
            WeakReference<Thread> worker = runPool(mode);
            if (mode.startsWith("gc-")) {
                long end=System.nanoTime()+TimeUnit.SECONDS.toNanos(3);
                while (!worker.refersTo(null) && System.nanoTime()<end) {
                    System.gc();
                    Thread.sleep(10);
                }
                if (!worker.refersTo(null)) throw new AssertionError("setup: worker retained");
            }
        } finally { ModThreads.popDispatchOrigin(); }
    }

    public static boolean resume() throws Exception {
        release.countDown();
        return raw.join(java.time.Duration.ofSeconds(2)) && ran;
    }
}"#;

#[test]
fn worker_evidence_and_late_attribution() {
    if let Ok(mode) = std::env::var("DECAF_WORKER_EXIT_MODE") {
        worker_evidence(&mode);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let classes = s1::compile_runtime_with_probe(
        dir.path(),
        "decaf/rt/sandbox/WorkerExitProbe.java",
        EXIT_PROBE,
    );
    // Instrument only this fixture's trusted copy to pause the raw runner
    // immediately before its first native binding.
    let threads = include_str!("../java/decaf/rt/sandbox/ModThreads.java").replacen(
        "Runnable runner = () -> {\n            ensureWorkerBound(tag);",
        "Runnable runner = () -> {\n            WorkerExitProbe.beforeBind();\n            ensureWorkerBound(tag);",
        1,
    );
    assert!(threads.contains("WorkerExitProbe.beforeBind();"));
    let java = dir.path().join("ModThreads.java");
    std::fs::write(&java, threads).unwrap();
    assert!(
        std::process::Command::new("javac")
            .args(["--release", "25", "-cp"])
            .arg(&classes)
            .arg("-d")
            .arg(&classes)
            .arg(java)
            .status()
            .unwrap()
            .success()
    );
    let mut failures = vec![];
    for mode in [
        "gc-refusal",
        "gc-count",
        "gc-clean",
        "import-count",
        "import-clean",
        "queued",
        "queue-check",
        "late-bind",
        "sealed",
    ] {
        let result = std::process::Command::new("timeout")
            .args(["-k", "2s", "14s"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker_evidence_and_late_attribution",
                "--nocapture",
            ])
            .env("DECAF_WORKER_EXIT_MODE", mode)
            .env("DECAF_WORKER_EXIT_CLASSES", &classes)
            .status()
            .unwrap();
        if !result.success() {
            failures.push((mode, result));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

fn worker_evidence(mode: &str) {
    let mut config =
        VmConfig::from_env(&std::env::var("DECAF_WORKER_EXIT_CLASSES").unwrap()).unwrap();
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    const PROBE_CLASS: &str = "decaf/rt/sandbox/WorkerExitProbe";
    {
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all locals stay on this attachment.
        let mut env = unsafe { attachment.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        s1::scope(&mut env, |env| {
            let installation = s1::try_install_empty()?;
            let sid = s1::active_session_id();
            let arg = env.new_string(mode).unwrap();
            env.call_static_method(
                PROBE_CLASS,
                "setup",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&arg)],
            )
            .map_err(|_| format!("setup {mode}: {}", s1::java_error(env)))?;
            eprintln!("setup {mode} ready");
            installation.set_start_deadline(Instant::now() + Duration::from_secs(1));
            let reason = s1::finish_window(env)?;
            if mode == "queue-check" {
                assert!(
                    env.get_static_field(PROBE_CLASS, "queueChecked", "Z")
                        .unwrap()
                        .z()
                        .unwrap()
                );
            }
            let raw = matches!(mode, "late-bind" | "sealed");
            let resume = |env: &mut jni::JNIEnv| {
                env.call_static_method(PROBE_CLASS, "resume", "()Z", &[])
                    .and_then(|v| v.z())
                    .map_err(|_| s1::java_error(env))
            };
            if mode == "sealed" {
                s1::seal_empty_report()?;
                assert!(resume(env)?);
            }
            let (counts, refusals, outside, _) = s1::close_empty_session()?;
            let ran = mode != "late-bind" || resume(env)?;
            let late = s1::late_events_for(sid);
            let charges = s1::off_thread_counts_for(sid);
            s1::teardown_threads(env, sid, false)?;
            drop(installation);
            let reuse = s1::try_install_empty();
            eprintln!(
                "{mode} ran={ran} counts={counts} refusals={refusals} outside={outside} \
                charges={charges:?} late={late:?} reuse={}",
                reuse.is_ok()
            );
            let dirty = raw || matches!(mode, "gc-refusal" | "gc-count" | "queued");
            assert_eq!(reason.is_some(), dirty, "{mode}: {reason:?}");
            assert_eq!(s1::jvm_poisoned().is_some(), dirty);
            assert_eq!(reuse.is_err(), dirty);
            if let Err(why) = reuse {
                assert!(why.contains("JVM poisoned"), "{why}");
            }
            let expected_count = usize::from(dirty) + usize::from(mode.ends_with("-count"));
            assert_eq!(
                (counts, refusals, outside),
                (expected_count, usize::from(mode == "gc-refusal"), 0)
            );
            let mut expected = vec![];
            if dirty {
                expected.push((
                    vec!["pool-owner".to_string()],
                    "hotspot#mod thread outlived session()V".to_string(),
                    1,
                ));
            }
            if mode.ends_with("-count") || mode == "sealed" {
                let owner = if mode == "import-count" {
                    "submitter"
                } else {
                    "pool-owner"
                };
                expected.push((
                    vec![owner.to_string()],
                    "java/lang/Thread#isDaemon()Z".to_string(),
                    1,
                ));
            }
            expected.sort();
            assert_eq!(charges, expected);
            assert!(ran);
            assert_eq!(late.len(), usize::from(raw));
            if raw {
                assert_eq!(late[0].mod_ids, ["pool-owner"]);
                let key = if mode == "late-bind" {
                    "late-bind-body"
                } else {
                    "count: java/lang/Thread#isDaemon()Z"
                };
                assert_eq!(late[0].reason, key);
            }
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: joined workers and no active bridge attachment.
    unsafe { vm.destroy_bounded(Duration::from_secs(4)) }.unwrap();
}
