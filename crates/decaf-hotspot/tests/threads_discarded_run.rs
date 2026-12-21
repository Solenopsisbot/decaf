//! Wave 1220 P7: a discarded `CompletableFuture.runAsync(Runnable, Executor)` (the call
//! followed by `POP`, `Rewrite.discardRun`) under production rewriting, no Stage 1 hooks.
//!
//! On a real supervised pool the task is real work: it runs on the pool's worker, owned by
//! the submitting mod's window, and its effects are attributed to that mod. Nothing counts
//! the dropped future as omitted work. Nobody can join it either, so the window end counts
//! the task as unjoined and poisons the JVM, exactly as for any other unobserved task. That
//! is why this case has a private VM.
//!
//! Without a supervised pool behind the executor (an inline `Runnable::run` here) the
//! submission keeps the counted omission, and its declared `CompletableFuture` answer, which
//! has no placeholder, refuses. Production never builds `InlineExecutor` (test hooks only),
//! so there is no inline proof here.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
public class Discarded {
    public static void run(String jar, String facts) throws Throwable {
        Driver.open(new String[]{jar}, facts);
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            Object file = JarRoots.answer("getPath", "fixture", jar, "/mods/fixture.jar", "worker.txt");
            Class<?> mod = Class.forName("mod.Discards", true, Driver.loader);
            mod.getMethod("run", java.nio.file.Path.class).invoke(null, file);
        } catch (java.lang.reflect.InvocationTargetException e) {
            throw e.getCause();
        } finally { ModThreads.popDispatchOrigin(); }
    }
}"#;

const MOD: &str = r#"package mod;
import java.nio.file.*;
import java.util.concurrent.*;

public class Discards {
    static volatile Thread worker;
    static volatile String read;
    static int inlineRuns;
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    public static void run(Path archive) throws Exception {
        var main = Thread.currentThread();
        var pool = Executors.newSingleThreadExecutor();
        var done = new CountDownLatch(1);
        // javac emits invokestatic runAsync + pop: the future is dropped.
        CompletableFuture.runAsync(() -> {
            try {
                worker = Thread.currentThread();
                Thread.activeCount();
                read = Files.readString(archive);
            } catch (Throwable t) { read = t.toString(); }
            finally { done.countDown(); }
        }, pool);
        done.await();
        check(worker != null && worker != main);
        if (!"A".equals(read)) throw new AssertionError(read);
        try {
            CompletableFuture.runAsync(() -> inlineRuns++, Runnable::run);
            throw new AssertionError("inline discard answered");
        } catch (Error refused) {
            if (refused instanceof AssertionError) throw refused;
            check(inlineRuns == 0 && refused.getMessage().contains("CompletableFuture#runAsync"));
        } finally { pool.shutdown(); }
        // No trailing file probe: the omitted inline task may have written files, so the
        // file epoch is unknown from here on and a listing would count.
    }
}"#;

const RUN_ASYNC: &str = "java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;";

#[test]
fn discarded_run_async_on_a_supervised_pool_is_owned_work() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Discarded.java", DRIVER);
    fs::write(root.join("Discards.java"), MOD).unwrap();
    fs::write(root.join("facts"), "").unwrap();
    for (exe, args) in [
        (
            "javac",
            &["--release", "25", "-d", "mod-classes", "Discards.java"][..],
        ),
        ("jar", &["cf", "mod.jar", "-C", "mod-classes", "."][..]),
    ] {
        if exe == "jar" {
            fs::write(root.join("mod-classes/worker.txt"), "A").unwrap();
        }
        assert!(
            Command::new(exe)
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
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
            let inst = rt::try_install_empty()?;
            let sid = rt::active_session_id();
            env.call_static_method(
                "decaf/rt/sandbox/Discarded",
                "run",
                "(Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&jar), JValue::Object(&facts)],
            )
            .map_err(|_| {
                let error = rt::java_error(env);
                let rows = rt::off_thread_counts_for(sid);
                let detail =
                    rt::close_empty_session().map(|(_, _, _, host)| host.unknown_host_calls());
                format!("{error}, {rows:?}, {detail:?}")
            })?;
            let poison = rt::finish_window(env)?;
            let rows = rt::off_thread_counts_for(sid);
            let (count, refused, outside, host) = rt::close_empty_session()?;
            let keys = host.unknown_host_calls();
            // The inline submission's refusal is the only one.
            assert_eq!((refused, outside), (1, 0), "{keys:?}");
            // The pool task ran under the mod's window: its counted call is the mod's.
            assert!(
                rows.iter().any(|(m, k, n)| m == &["fixture"]
                    && k == "java/lang/Thread#activeCount()I"
                    && *n == 1),
                "{rows:?}"
            );
            // Exactly one runAsync count: the inline one. The supervised submission is not
            // counted as omitted work; its unobserved completion is counted at window end.
            let poison = poison.unwrap_or_default();
            assert!(poison.contains("task not joined ([fixture])"), "{poison}");
            let mut expected = vec![
                ("hotspot#mod thread not joined()V".to_owned(), 1),
                ("hotspot#mod thread outlived session()V".to_owned(), 1),
                ("java/lang/Thread#activeCount()I".to_owned(), 1),
                (RUN_ASYNC.to_owned(), 1),
            ];
            expected.sort();
            let mut actual = keys.clone();
            actual.sort();
            assert_eq!(actual, expected);
            assert_eq!(count, 4, "{keys:?}");
            rt::teardown_threads(env, sid, true)?;
            drop(inst);
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain. Only daemon workers survive.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
