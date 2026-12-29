//! The count of a delayed task that Mixin's selection waits for, and the Rust latch of
//! `--fabric-hold-bootstrap-effects` (docs/hotspot/fabric.md, "Holding bootstrap effects"), through
//! real rewritten mod code. Every mode has its own session.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::{JString, JValue};
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
public class Awaited {
    public static void open(String jar, String facts) throws Throwable {
        Driver.open(new String[]{jar}, facts);
    }
    /** The report's outcome rows. */
    public static String run(int mode) throws Throwable {
        GameTouch.start("test");
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            Class<?> mod = Class.forName("mod.Delayed", true, Driver.loader);
            if (mode != 12) ModThreads.openSelection();
            mod.getMethod("run", int.class).invoke(null, mode);
            if (mode != 12) ModThreads.closeSelection();
            String rows = String.join("\n", GameTouch.outcomes());
            mod.getMethod("end").invoke(null);
            return rows;
        } catch (java.lang.reflect.InvocationTargetException e) {
            throw e.getCause();
        } finally {
            ModThreads.popDispatchOrigin();
            GameTouch.stop();
        }
    }
}"#;

const MOD: &str = r#"package mod;
import java.util.Timer;
import java.util.TimerTask;
import java.util.concurrent.*;

public class Delayed {
    static class Worker extends Thread {
        Worker(Runnable r) { super(r); }
        @Override public void run() { super.run(); }
    }
    static ScheduledExecutorService pool;
    static Future<?> pending;
    static Timer timer;
    static volatile int ran;

    static ThreadFactory factory(int mode) {
        return switch (mode) {
            case 1 -> r -> { Thread t = new Thread(r, "saver"); t.setDaemon(true); return t; };
            case 7 -> r -> new Thread(() -> { r.run(); ran++; });
            case 8 -> r -> new Thread(r::run);
            case 9 -> Worker::new;
            default -> Executors.defaultThreadFactory();
        };
    }
    static Future<?> later(Runnable body, long ms) { return pool.schedule(body, ms, TimeUnit.MILLISECONDS); }

    public static void run(int mode) {
        if (mode == 6) {
            timer = new Timer("selection timer", true);
            timer.schedule(new TimerTask() { @Override public void run() { ran++; } }, 20L, 1000L);
            return;
        }
        pool = mode == 10 ? Executors.newSingleThreadScheduledExecutor()
                : Executors.newScheduledThreadPool(1, factory(mode));
        switch (mode) {
            case 1 -> pool.schedule(() -> { ran++; return "x"; }, 20L, TimeUnit.MILLISECONDS);
            case 2 -> { later(() -> ran++, 20); later(() -> ran++, 40); }
            case 3 -> later(() -> { throw new IllegalStateException(); }, 20);
            case 4 -> later(() -> ran++, 1000).cancel(false);
            case 5 -> pending = pool.scheduleAtFixedRate(() -> ran++, 20L, 20L, TimeUnit.MILLISECONDS);
            case 11 -> later(() -> pool.execute(() -> ran++), 20);
            case 13 -> pending = later(() -> ran++, 6000);
            case 14 -> later(() -> CompletableFuture.anyOf(), 20);
            // One finished task says nothing about another.
            case 16 -> { later(() -> ran++, 20); later(() -> { throw new IllegalStateException(); }, 40); }
            // Nothing tracks this future or its dependent.
            case 17 -> {
                CompletableFuture<Void> own = new CompletableFuture<>();
                own.thenRun(() -> ran++);
                later(() -> own.complete(null), 20);
            }
            default -> later(() -> ran++, 20);
        }
    }
    public static void end() {
        if (pending != null) pending.cancel(false);
        if (timer != null) timer.cancel();
        if (pool != null) pool.shutdown();
    }
}"#;

#[test]
fn only_a_task_that_certainly_ended_leaves_the_latch_clear() {
    if let Some(root) = std::env::var_os("DECAF_AWAITED_FIXTURE") {
        let mode = std::env::var("DECAF_AWAITED_MODE")
            .unwrap()
            .parse()
            .unwrap();
        run(std::path::Path::new(&root), mode);
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Awaited.java", DRIVER);
    fs::write(root.join("Delayed.java"), MOD).unwrap();
    fs::write(root.join("facts"), "").unwrap();
    for (exe, args) in [
        (
            "javac",
            &["--release", "25", "-d", "mod-classes", "Delayed.java"][..],
        ),
        ("jar", &["cf", "mod.jar", "-C", "mod-classes", "."][..]),
    ] {
        let status = Command::new(exe).current_dir(root).args(args).status();
        assert!(status.unwrap().success());
    }
    // Waiting during selection does not count as a mod joining a task. The
    // ordinary end-of-session rules prevent JVM reuse for delayed tasks.
    let mut failed = Vec::new();
    for mode in 0..=17 {
        let child = Command::new(std::env::current_exe().unwrap())
            .env("DECAF_AWAITED_FIXTURE", root)
            .env("DECAF_AWAITED_MODE", mode.to_string())
            .arg("--nocapture")
            .status()
            .unwrap();
        if !child.success() {
            failed.push(mode);
        }
    }
    assert!(failed.is_empty(), "failed modes {failed:?}");
}

fn run(root: &std::path::Path, mode: i32) {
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
            let jar = env
                .new_string(root.join("mod.jar").to_str().unwrap())
                .unwrap();
            let facts = env
                .new_string(root.join("facts").to_str().unwrap())
                .unwrap();
            {
                let inst = rt::try_install_empty()?;
                let sid = rt::active_session_id();
                assert_eq!(rt::hold_state(), (false, None), "mode {mode}");
                // 15 is a default launch.
                rt::ask_hold(mode != 15);
                let class = "decaf/rt/sandbox/Awaited";
                env.call_static_method(
                    class,
                    "open",
                    "(Ljava/lang/String;Ljava/lang/String;)V",
                    &[JValue::Object(&jar), JValue::Object(&facts)],
                )
                .map_err(|_| rt::java_error(env))?;
                let rows = env
                    .call_static_method(class, "run", "(I)Ljava/lang/String;", &[JValue::Int(mode)])
                    .and_then(|rows| rows.l())
                    .map_err(|_| format!("mode {mode}: {}", rt::java_error(env)))?;
                let rows: String = env.get_string(&JString::from(rows)).unwrap().into();
                let (waiting, first) = rt::hold_state();
                let shown = format!("mode {mode}: {first:?}\n{rows}");
                assert!(!waiting, "{shown}");
                let proven = matches!(mode, 0 | 1 | 2 | 14 | 16);
                assert_eq!(rows.contains("proven_complete"), proven, "{shown}");
                // The other modes' counts never waited, and set the latch where they were made.
                let unproven = matches!(mode, 3 | 4 | 7 | 8 | 9 | 11 | 16 | 17);
                assert_eq!(rows.contains("not_proven"), unproven, "{shown}");
                match mode {
                    0..=2 => assert_eq!(first, None, "{shown}"),
                    // The task's own activity closes the hold, whatever its count says.
                    14 => assert!(first.is_some_and(|why| why.contains("anyOf")), "{shown}"),
                    _ => assert!(first.is_some(), "{shown}"),
                }
                // Every count is made, proven or not.
                let counts: usize = rt::off_thread_counts_for(sid)
                    .iter()
                    .filter(|(_, key, _)| key == "hotspot#scheduled delayed/periodic task()V")
                    .map(|(mods, _, n)| {
                        assert_eq!(mods, &["fixture"], "{shown}");
                        *n
                    })
                    .sum();
                let expected = if matches!(mode, 2 | 16) { 2 } else { 1 };
                assert_eq!(counts, expected, "{shown}");
                let poison = rt::finish_window(env)?;
                // Cancelling a Timer does not join its private thread. As with a
                // scheduled pool, selection cannot certify the JVM for reuse.
                let warning = if mode == 6 {
                    assert!(rows.contains("\ttimer\t1"), "{shown}");
                    "mod thread outlived session ([fixture])"
                } else {
                    "scheduled delayed/periodic task ([fixture])"
                };
                assert!(
                    poison
                        .as_deref()
                        .is_some_and(|reason| reason.contains(warning)),
                    "{shown} {poison:?}"
                );
                rt::close_empty_session()?;
                rt::teardown_threads(env, sid, true)?;
                drop(inst);
            }
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain. Only daemon workers survive.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
