//! Stage 1 dedicated test binary (`docs/hotspot/threads.md`, B1''', B2, M5, m18):
//!
//! 1. Session 1 spawns:
//!    - A poll-only `CompletableFuture` task whose completion is observed ONLY via `isDone()` and
//!      `state()` (never untimed `get()` / `join()`), proving polling never finishes a task;
//!    - A worker blocked on `postCloseLatch` that wakes up AFTER `close_with_host` to throw
//!      `new Refused("late-worker-refusal")` and read `dispatchThread.getName()` across close (m18).
//! 2. `finish_window()` deterministically records `not joined` / `outlived session` and sets the
//!    grace-free JVM poison gate immediately (no 50 ms grace).
//! 3. After `close_with_host`, releasing `postCloseLatch` lets the worker record BOTH its late
//!    `Refused` and its post-close `Thread#getName()` count into Session 1's durable
//!    `SessionLedger.late_events` (not dropped, never leaking into Session 2).
//! 4. Opening Session 2 in the same JVM is refused with `"JVM poisoned by unjoined/surviving mod thread(s)"`.

use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::{JString, JValue};
use std::process::Command;
use std::time::Duration;

const PROBE: &str = r#"package decaf.rt.sandbox;

import decaf.rt.Refused;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

public final class PoisonGateProbe {
    private static final CountDownLatch POST_CLOSE_RELEASE = new CountDownLatch(1);
    private static final CountDownLatch LATE_WORK_DONE = new CountDownLatch(1);
    private static volatile Thread savedDispatch;

    public static String startSession1(String jar, String facts) throws Exception {
        decaf.rt.Driver.open(new String[] {jar}, facts);
        Class<?> access = Class.forName("probe.Access", true, decaf.rt.Driver.loader);
        var read = access.getMethod("read", Thread.class);
        var write = access.getMethod("write", Thread.class, String.class);
        savedDispatch = Thread.currentThread();
        write.invoke(null, savedDispatch, "explicit-dispatch");
        if (!"explicit-dispatch".equals(read.invoke(null, savedDispatch))) return "rename lost";
        ModThreads.pushDispatchOrigin("poison-mod", "main");
        try {
            // 1. Poll-only future: runs and finishes immediately, but caller only calls isDone/state.
            ThreadPoolExecutor pool = ModThreads.newSupervisedPoolForTest(
                    1, 1, 60L, TimeUnit.SECONDS, null, Executors.defaultThreadFactory(), null,
                    "mod/poison/Main");
            ModThreads.registerClassOwners("mod/consumer/Library", new String[]{"lib"});
            ModThreads.pushDispatchOrigin("consumer", "main");
            CompletableFuture<String> cf = ModThreads.supplyAsyncForTest(
                    () -> "done", pool, "mod/consumer/Library");
            ModThreads.popDispatchOrigin();
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(2);
            while (!ModThreads.isDoneForTest(cf) && System.nanoTime() < deadline) {
                Thread.sleep(1);
            }
            Future.State st = ModThreads.stateForTest(cf);
            if (st != Future.State.SUCCESS) {
                return "poll-only future did not succeed: " + st;
            }

            // 2. Worker blocked past close_with_host; wakes up post-close to refuse + read dispatch getName.
            CountDownLatch workerStarted = new CountDownLatch(1);
            ModThreads.startForTest(() -> {
                workerStarted.countDown();
                try {
                    POST_CLOSE_RELEASE.await(5, TimeUnit.SECONDS);
                } catch (InterruptedException ie) {
                    Thread.currentThread().interrupt();
                }
                try {
                    // m18: reading dispatch thread's name across close MUST count into Session 1.
                    try {
                        read.invoke(null, savedDispatch);
                        throw new AssertionError("post-close read leaked the host name");
                    } catch (java.lang.reflect.InvocationTargetException e) {
                        if (!(e.getCause() instanceof Refused)) throw new AssertionError(e);
                    }
                    write.invoke(null, savedDispatch, "late-rename");
                    // Late refusal after close_with_host MUST land in Session 1 late_events.
                    throw new Refused("late-worker-refusal");
                } catch (ReflectiveOperationException e) {
                    throw new AssertionError(e);
                } catch (Refused ignored) {
                    // Caught to let worker exit cleanly after logging into Session 1's durable ledger.
                } finally {
                    LATE_WORK_DONE.countDown();
                }
            }, "late-worker", "mod/poison/Main");

            if (!workerStarted.await(5, TimeUnit.SECONDS)) {
                return "late worker did not start";
            }
            return "OK";
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }

    public static boolean releaseLateWorkerAndWait() throws Exception {
        String restored = savedDispatch.getName();
        POST_CLOSE_RELEASE.countDown();
        return LATE_WORK_DONE.await(5, TimeUnit.SECONDS) && restored.equals(savedDispatch.getName())
                && !restored.equals("explicit-dispatch");
    }
}
"#;

#[test]
fn unjoined_and_poll_only_threads_poison_jvm_and_route_late_events_to_session1() {
    let tmp = tempfile::tempdir().unwrap();
    // Exercise the production name rewrites on the late worker, not a direct model call.
    let src = tmp.path().join("Access.java");
    let jar = tmp.path().join("access.jar");
    let facts = tmp.path().join("empty.facts");
    std::fs::write(&facts, "").unwrap();
    std::fs::write(
        &src,
        r#"package probe;
public class Access {
    public static String read(Thread t) { return t.getName(); }
    public static void write(Thread t, String name) { t.setName(name); }
}"#,
    )
    .unwrap();
    let compile = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(tmp.path())
        .arg(src)
        .status()
        .unwrap();
    assert!(compile.success());
    let package = Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(tmp.path())
        .arg("probe")
        .status()
        .unwrap();
    assert!(package.success());
    let classes =
        s1::compile_runtime_with_probe(tmp.path(), "decaf/rt/sandbox/PoisonGateProbe.java", PROBE);
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    config.options.push("-Ddecaf.spike.facts=1".into());
    let vm = Vm::create(&config).unwrap();

    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: all local JNI references are released before detaching.
        let mut env = unsafe { thread.raw_env() };
        s1::register_sandbox(&mut env).unwrap();

        let (session1_id, poison_reason) = s1::scope(&mut env, |env| {
            let _inst = s1::try_install_empty()?;
            let sid = s1::active_session_id();
            let jar = env.new_string(jar.to_string_lossy()).unwrap();
            let facts = env.new_string(facts.to_string_lossy()).unwrap();
            let res = env
                .call_static_method(
                    "decaf/rt/sandbox/PoisonGateProbe",
                    "startSession1",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&jar), JValue::Object(&facts)],
                )
                .and_then(|v| v.l())
                .map_err(|_| s1::java_error(env))?;
            let text: String = env
                .get_string(&JString::from(res))
                .map_err(|e| e.to_string())?
                .into();
            assert_eq!(text, "OK");

            // Window-end protocol must deterministically poison JVM (poll-only + unjoined worker).
            let reason = s1::finish_window(env)?;
            assert!(
                reason.is_some(),
                "finish_window must poison JVM for poll-only and unjoined worker"
            );
            assert!(
                s1::jvm_poisoned().is_some(),
                "JVM poison gate must be set immediately without any grace window"
            );

            // Session 1 counts must include both poll counts and unjoined/outlived counts.
            let counts = s1::off_thread_counts_for(sid);
            for (cause, owners, expected) in [
                ("mod thread outlived session", vec!["poison-mod"], 2),
                ("mod thread not joined", vec!["consumer", "lib"], 1),
            ] {
                let matching: Vec<_> = counts
                    .iter()
                    .filter(|(_, key, _)| key.contains(cause))
                    .collect();
                assert_eq!(matching.len(), 1, "{cause}: {counts:?}");
                assert_eq!(matching[0].0, owners);
                assert_eq!(matching[0].2, expected);
            }

            // Close Session 1 while late-worker is still blocked on POST_CLOSE_RELEASE.
            let (unknown, _refusals, _outside, _host) = s1::close_empty_session()?;
            assert_eq!(unknown, 5, "isDone + state + each independent close cause");

            // Now release the blocked worker AFTER close_with_host!
            let done = env
                .call_static_method(
                    "decaf/rt/sandbox/PoisonGateProbe",
                    "releaseLateWorkerAndWait",
                    "()Z",
                    &[],
                )
                .and_then(|v| v.z())
                .map_err(|_| s1::java_error(env))?;
            assert!(done, "late worker must complete its post-close operations");

            s1::teardown_threads(env, sid, false)?;
            Ok((sid, reason.unwrap()))
        })
        .unwrap();

        // Post-teardown re-read of Session 1's durable ledger must contain BOTH late events.
        let late = s1::late_events_for(session1_id);
        assert!(
            late.iter()
                .any(|e| e.reason.contains("late-worker-refusal")),
            "Session 1 late_events must record post-close Refused, got: {late:?}"
        );
        assert!(
            late.iter().any(|e| e
                .reason
                .contains("java/lang/Thread#getName()Ljava/lang/String;")),
            "Session 1 late_events must record post-close dispatch getName() count (m18), got: {late:?}"
        );

        assert!(
            late.iter().any(|e| e.reason.contains("Thread#setName")),
            "late rename must be counted"
        );

        assert_eq!(
            late.len(),
            3,
            "one event each for getName, setName and Refused: {late:?}"
        );

        // Attempting to open Session 2 must be refused by the grace-free poison gate.
        let session2 = s1::try_install_empty();
        assert!(
            session2.is_err(),
            "Session 2 must be refused after JVM poisoning ({poison_reason})"
        );
        let err = session2.err().unwrap();
        assert!(
            err.contains("JVM poisoned"),
            "expected 'JVM poisoned' refusal message, got: {err}"
        );
    }

    // SAFETY: all attachments dropped; workers exited cleanly.
    let destroyed = unsafe { vm.destroy_bounded(Duration::from_secs(5)) };
    assert!(
        destroyed.is_ok(),
        "Vm::destroy_bounded failed: {destroyed:?}"
    );
}
