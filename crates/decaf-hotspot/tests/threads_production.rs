//! Real rewritten sites (no Stage 1 hooks). Poisoning is last in this private VM.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
public class Production {
    public static void run(String jar, String facts, int mode) throws Throwable {
        Driver.open(new String[]{jar}, facts);
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            Class.forName("mod.Real", true, Driver.loader).getMethod("run", int.class).invoke(null, mode);
        } catch (java.lang.reflect.InvocationTargetException e) {
            throw e.getCause();
        } finally { ModThreads.popDispatchOrigin(); }
    }
}"#;

const MOD: &str = r#"package mod;
import java.io.File;
import java.nio.file.*;
import java.util.concurrent.*;

public class Real {
    static final Path FILE = Path.of("config/race");
    static volatile String result;
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    static class Reader extends Thread {
        final int mode;
        final CountDownLatch go;
        Reader(int mode, CountDownLatch go) { super("reader"); this.mode = mode; this.go = go; }
        public void run() {
            try {
                go.await();
                check(Thread.currentThread() == this && getPriority() == 4 && !isDaemon());
                if (mode == 3) Files.writeString(FILE, "worker");
                else result = Files.readString(Path.of("./config/race"));
            } catch (Throwable t) { result = t.toString(); }
        }
    }

    static void files(int mode) throws Exception {
        Files.createDirectories(FILE.getParent());
        Files.writeString(FILE, "old");
        CountDownLatch go = new CountDownLatch(1);
        Reader reader = new Reader(mode, go);
        reader.setPriority(4);
        reader.start();
        if (mode == 2) Files.writeString(FILE, "new");
        go.countDown();
        if (mode == 1) {
            while (reader.isAlive()) Thread.onSpinWait();
            Files.writeString(FILE, "new");
        }
        reader.join();
        if (mode == 0) Files.writeString(FILE, "new");
        if (mode == 3) check(result == null);
        else if (!(mode == 2 ? "new" : "old").equals(result)) throw new AssertionError(result);
        if (mode == 0) {
            check(new File("missing").listFiles(f -> true) == null);
            check("new".equals(Files.readString(FILE)));
        } else Files.exists(FILE);
    }

    static final CountDownLatch ready = new CountDownLatch(4);
    static class Worker extends Thread {
        final boolean monitor;
        Worker(boolean monitor) { this.monitor = monitor; }
        public void run() {
            Thread.onSpinWait();
            ready.countDown();
            if (!monitor) new Semaphore(0).acquireUninterruptibly();
            else synchronized (this) {
                try { wait(); } catch (InterruptedException e) { throw new AssertionError(); }
            }
        }
    }
    static void opening() throws Exception {
        for (int i = 0; i < 3; i++) new Worker(i == 2).start();
        ThreadFactory factory = r -> {
            var t = new Thread(r, "ticker");
            t.setPriority(5);
            t.setDaemon(true);
            return t;
        };
        var pool = new ThreadPoolExecutor(1, 1, 0, TimeUnit.SECONDS, new LinkedBlockingQueue<>(), factory);
        check(pool.getThreadFactory() == factory);
        pool.execute(() -> {
            check(Thread.currentThread().isDaemon());
            ready.countDown();
            try { for (;;) Thread.sleep(1000); } catch (InterruptedException e) { throw new AssertionError(); }
        });
        ready.await();
        check(new File("missing").listFiles(f -> true) == null);
    }
    public static void run(int mode) throws Exception {
        if (mode < 4) files(mode);
        else opening();
    }
}"#;

#[test]
fn rewritten_workers_order_files_and_poison_only_on_unjoined_work() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Production.java", DRIVER);
    fs::write(root.join("Real.java"), MOD).unwrap();
    fs::write(root.join("facts"), "").unwrap();
    for (exe, args) in [
        (
            "javac",
            &["--release", "25", "-d", "mod-classes", "Real.java"][..],
        ),
        ("jar", &["cf", "mod.jar", "-C", "mod-classes", "."][..]),
    ] {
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
            for mode in 0..=4 {
                let inst = rt::try_install_empty()?;
                let sid = rt::active_session_id();
                env.call_static_method(
                    "decaf/rt/sandbox/Production",
                    "run",
                    "(Ljava/lang/String;Ljava/lang/String;I)V",
                    &[
                        JValue::Object(&jar),
                        JValue::Object(&facts),
                        JValue::Int(mode),
                    ],
                )
                .map_err(|_| format!("mode {mode}: {}", rt::java_error(env)))?;
                let poison = rt::finish_window(env)?;
                let rows = rt::off_thread_counts_for(sid);
                let (count, refused, outside, host) = rt::close_empty_session()?;
                let keys = host.unknown_host_calls();
                assert_eq!((refused, outside), (0, 0), "mode {mode}: {keys:?}");
                assert_eq!(poison.is_some(), mode == 4, "mode {mode}: {poison:?}");
                match mode {
                    0 => assert_eq!(count, 0, "{keys:?}"),
                    1..=3 => {
                        let expected = if mode == 3 {
                            "worker file mutation"
                        } else {
                            "concurrent file access"
                        };
                        assert_eq!(count, 2, "mode {mode}: {keys:?}");
                        assert!(
                            keys.iter().any(|(k, _)| k.contains("Files#exists")),
                            "{keys:?}"
                        );
                        assert!(
                            rows.iter().any(|(mods, k, n)| mods == &["fixture"]
                                && k.contains(expected)
                                && *n == 1),
                            "{rows:?}"
                        );
                    }
                    _ => {
                        assert_eq!(count, 5, "{keys:?}");
                        assert!(
                            rows.iter().all(
                                |(mods, k, _)| mods == &["fixture"] && k.contains("mod thread")
                            ),
                            "{rows:?}"
                        );
                        assert!(
                            rows.iter()
                                .any(|(_, k, n)| k.contains("outlived") && *n == 4),
                            "{rows:?}"
                        );
                    }
                }
                rt::teardown_threads(env, sid, true)?;
                drop(inst);
            }
            assert!(rt::try_install_empty().is_err());
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain. Only daemon workers survive.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
