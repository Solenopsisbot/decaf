//! Stage 1 dedicated test binary (`docs/hotspot/threads.md`, B1''', M5, M7, M9, M16, m19):
//!
//! 1. Session 1 runs:
//!    - A raw supervised worker observed via untimed `Thread#join()`;
//!    - A fixed supervised pool task observed via untimed `Future#get()` whose idle worker parks;
//!    - A `new ThreadPoolExecutor(0, 2, 0L, TimeUnit.MILLISECONDS, ...)` task observed via untimed
//!      `Future#get()` whose worker exits `TERMINATED` with the `finally` clean-exit marker without
//!      ever parking (M16, m19).
//! 2. `finish_window()` returns `Ok(None)` (zero poison, zero `START_BUDGET` stall, zero counts or
//!    refusals -> `ran-clean`), and `teardown_threads()` shuts down parked idle pool workers.
//! 3. Session 2 opens cleanly in the SAME JVM with zero counts/refusals carried over from Session 1.

use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JString;
use std::time::{Duration, Instant};

const PROBE: &str = r#"package decaf.rt.sandbox;

import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

public final class SessionReuseProbe {
    private static final Object RETAINED = new Object();
    private static long oldId;
    private static volatile Thread fixedWorker;
    private static volatile Thread ephemeralWorker;
    private static Thread dispatch;

    public static String runSession1() throws Exception {
        ModThreads.pushDispatchOrigin("clean-mod", "main");
        try {
            dispatch = Thread.currentThread();
            oldId = decaf.rt.Bridge.linkHandle(RETAINED);
            if (oldId == 0) return "null session 1 handle";
            AtomicInteger ran = new AtomicInteger();

            // 1. Raw thread observed via untimed Thread#join().
            Thread t = ModThreads.startForTest(ran::incrementAndGet, "clean-worker", "mod/clean/Main");
            ModThreads.joinForTest(t);

            // 2. Fixed pool whose idle worker parks in getTask() (M7, M9).
            ThreadPoolExecutor fixed = ModThreads.newSupervisedPoolForTest(
                    1, 1, 60L, TimeUnit.SECONDS, null, Executors.defaultThreadFactory(), null,
                    "mod/clean/Main");
            Future<Integer> f1 = ModThreads.submitForTest(
                    fixed, () -> { fixedWorker = Thread.currentThread(); return ran.incrementAndGet(); }, "mod/clean/Main");
            if (ModThreads.getForTest(f1) < 2) return "fixed pool task returned unexpected value";

            // 3. keepAliveTime == 0 pool whose worker exits TERMINATED via processWorkerExit (M16, m19).
            ThreadPoolExecutor ephemeral = ModThreads.newSupervisedPoolForTest(
                    0, 2, 0L, TimeUnit.MILLISECONDS, new LinkedBlockingQueue<>(),
                    Executors.defaultThreadFactory(), null, "mod/clean/Main");
            Future<Integer> f2 = ModThreads.submitForTest(
                    ephemeral, () -> { ephemeralWorker = Thread.currentThread(); return ran.incrementAndGet(); }, "mod/clean/Main");
            if (ModThreads.getForTest(f2) != 3) return "ephemeral pool task returned unexpected value";

            return "OK";
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }

    public static String runSession2() {
        ModThreads.checkJvmReusable();
        if (fixedWorker.isAlive() || ephemeralWorker.isAlive()) return "worker survived";
        if (dispatch != Thread.currentThread()) return "attachment changed";
        long newId = decaf.rt.Bridge.linkHandle(RETAINED);
        if (newId == 0 || newId == oldId) return "stale session 2 handle";
        // Session 2 as a Fabric server launch (B1/M1: the dispatch "main" is exact only then).
        decaf.rt.Bridge.setDispatchSide("SERVER");
        String name = ModThreads.getName(Thread.currentThread());
        boolean daemon = ModThreads.isDaemon(Thread.currentThread());
        if (!"main".equals(name)) return "Session 2 dispatch name was " + name;
        if (daemon) return "Session 2 dispatch isDaemon was true";
        return "OK";
    }
}
"#;

#[test]
fn quiescent_and_cleanly_exited_pools_stay_clean_and_allow_session2_reuse() {
    let tmp = tempfile::tempdir().unwrap();
    let classes = s1::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/sandbox/SessionReuseProbe.java",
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

        // Session 1: all tasks observed via untimed blocking edges -> ran-clean, zero poison.
        s1::scope(&mut env, |env| {
            let _inst = s1::try_install_empty()?;
            let sid1 = s1::active_session_id();
            let res = env
                .call_static_method(
                    "decaf/rt/sandbox/SessionReuseProbe",
                    "runSession1",
                    "()Ljava/lang/String;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| s1::java_error(env))?;
            let text: String = env
                .get_string(&JString::from(res))
                .map_err(|e| e.to_string())?
                .into();
            assert_eq!(text, "OK");

            let t0 = Instant::now();
            let poison = s1::finish_window(env)?;
            let finish_elapsed = t0.elapsed();
            assert!(
                poison.is_none(),
                "quiescent & cleanly-exited Session 1 must not poison JVM: {poison:?}"
            );
            assert!(
                finish_elapsed < Duration::from_millis(750),
                "M16/m19: keepAliveTime=0 worker exiting TERMINATED must not stall until START_BUDGET (took {finish_elapsed:?})"
            );

            let (unknown, refusals, outside, _host) = s1::close_empty_session()?;
            assert_eq!(unknown, 0, "Session 1 must be ran-clean (unknown={unknown})");
            assert_eq!(refusals, 0, "Session 1 must have 0 refusals");
            assert_eq!(outside, 0, "Session 1 must have 0 outside-context refusals");

            // Closing the host does not retire the installation. A premature
            // reinstall must leave the current ledger and JVM usable.
            assert!(s1::try_install_empty().is_err());
            assert!(s1::jvm_poisoned().is_none());
            s1::teardown_threads(env, sid1, false)?;
            assert!(
                s1::late_events_for(sid1).is_empty(),
                "Session 1 must have 0 late events"
            );
            assert!(
                s1::jvm_poisoned().is_none(),
                "JVM must remain unpoisoned for Session 2"
            );
            // Reinstall within one scope, keeping the same handle reaper.
            drop(_inst);
            let _inst = s1::try_install_empty()?;
            let sid2 = s1::active_session_id();
            let res = env
                .call_static_method(
                    "decaf/rt/sandbox/SessionReuseProbe",
                    "runSession2",
                    "()Ljava/lang/String;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| s1::java_error(env))?;
            let text: String = env
                .get_string(&JString::from(res))
                .map_err(|e| e.to_string())?
                .into();
            assert_eq!(text, "OK");

            assert!(s1::finish_window(env)?.is_none());
            let (unknown, refusals, outside, _host) = s1::close_empty_session()?;
            assert_eq!(unknown, 0);
            assert_eq!(refusals, 0);
            assert_eq!(outside, 0);
            s1::teardown_threads(env, sid2, false)?;
            Ok(())
        })
        .unwrap();
    }

    // SAFETY: all attachments dropped; all pools shut down cleanly.
    let destroyed = unsafe { vm.destroy_bounded(Duration::from_secs(5)) };
    assert!(
        destroyed.is_ok(),
        "Vm::destroy_bounded failed: {destroyed:?}"
    );
}

#[test]
fn retained_scoped_installation_cannot_close_twice() {
    if std::env::var_os("DECAF_RETAINED_INSTALLATION_CHILD").is_none() {
        let status = std::process::Command::new("timeout")
            .args(["-k", "2s", "20s"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "retained_scoped_installation_cannot_close_twice",
                "--nocapture",
            ])
            .env("DECAF_RETAINED_INSTALLATION_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success(), "retained installation child {status}");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let classes = s1::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/sandbox/SessionReuseProbe.java",
        PROBE,
    );
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: local references stay on this owner attachment.
        let mut env = unsafe { thread.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        let held = s1::scope(&mut env, |_| s1::try_install_empty()).unwrap();
        assert_eq!(s1::active_session_id(), 0);
        drop(held);
        let stale = s1::scope(&mut env, |_| s1::try_install_empty())
            .expect("scope must reopen after retained guard drop");
        s1::scope(&mut env, |env| {
            let _current = s1::try_install_empty()?;
            let id = s1::active_session_id();
            assert_ne!(id, 0);
            drop(stale);
            assert_eq!(s1::active_session_id(), id);
            assert!(s1::finish_window(env)?.is_none());
            let (unknown, refusals, outside, _) = s1::close_empty_session()?;
            assert_eq!((unknown, refusals, outside), (0, 0, 0));
            eprintln!(
                "retained guard released once, newer installation {id} stayed active and clean"
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(s1::active_session_id(), 0);
        assert!(s1::jvm_poisoned().is_none());
    }
    // SAFETY: all scopes have ended and the owner detached.
    unsafe { vm.destroy_bounded(Duration::from_secs(4)) }.unwrap();
}
