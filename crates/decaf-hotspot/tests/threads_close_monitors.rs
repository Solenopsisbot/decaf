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
        ModThreads.setName(dispatch, "named-dispatch");
        ModThreads.pushDispatchOrigin("raw-owner", "main");
        try {
            holder = ModThreads.startForTest(() -> {
                if (mode.equals("raw")) waitForClose();
                else synchronized (mode.equals("dispatch") ? dispatch : Thread.currentThread()) {
                    waitForClose();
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
        release.countDown();
        if (holder != null) holder.join(2000);
        if (renamer != null) renamer.join(2000);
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
            .arg("--nocapture")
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
