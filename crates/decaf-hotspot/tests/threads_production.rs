//! Real rewritten sites (no Stage 1 hooks). Poisoning is last in this private VM.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
public class Production {
    public static void target() {}
    static void links() {
        try {
            // The first native on this raw thread must reject as a bound
            // mod worker, even before any admitted file or counter calls.
            try { decaf.rt.Bridge.nop(); throw new AssertionError("nop ran"); }
            catch (decaf.rt.Refused e) {
                if (!"bridge call from mod thread".equals(e.getMessage())) throw e;
            }
            var lookup = java.lang.invoke.MethodHandles.lookup();
            var type = java.lang.invoke.MethodType.methodType(void.class);
            decaf.rt.SymbolicCall.bootstrap(lookup, "target", type,
                    lookup.findStatic(Production.class, "target", type), "fixture/Inherited");
            // The bootstrap may install the fallback. The failed native link
            // still belongs to this thread's refusal window.
            if (Boundary.refusalCount() != 2 || decaf.rt.mixin.Counted.total() != 0)
                throw new AssertionError("wrong worker window");
        } catch (Throwable error) { throw new AssertionError(error); }
    }
    static Thread pending;
    public static void checkTeardown() throws InterruptedException {
        pending.join(3000);
        if (pending.isAlive()) throw new AssertionError("pending Timer survived teardown");
    }
    public static void run(String jar, String facts, int mode) throws Throwable {
        Driver.open(new String[]{jar}, facts);
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            Object file = JarRoots.answer("getPath", "fixture", jar, "/mods/fixture.jar", "worker.txt");
            Class<?> mod = Class.forName("mod.Real", true, Driver.loader);
            mod.getMethod("run", int.class, java.nio.file.Path.class, Runnable.class)
                    .invoke(null, mode, file, (Runnable) Production::links);
            if (mode == 12) {
                // Also exercise the guarded virtual handle directly. An ordinary
                // virtual site may link straight to a rewritten mod override.
                Thread target = (Thread) mod.getMethod("override").invoke(null);
                var start = java.lang.invoke.MethodHandles.lookup()
                        .findVirtual(Thread.class, "start", java.lang.invoke.MethodType.methodType(void.class))
                        .asSpreader(Object[].class, 1)
                        .asType(java.lang.invoke.MethodType.methodType(Object.class, Object[].class));
                ModThreads.start(target, start, new Object[]{target});
                mod.getMethod("verify", Thread.class).invoke(null, target);
                Thread retry = (Thread) mod.getMethod("retry").invoke(null);
                try {
                    ModThreads.start(retry, start, new Object[]{retry});
                    throw new AssertionError("missing failure");
                } catch (IllegalArgumentException expected) {
                    if (!"first".equals(expected.getMessage())) throw expected;
                }
                mod.getMethod("unstarted", Thread.class).invoke(null, retry);
                ModThreads.start(retry, start, new Object[]{retry});
                mod.getMethod("unstarted", Thread.class).invoke(null, retry);
                ModThreads.start(retry, start, new Object[]{retry});
                mod.getMethod("verify", Thread.class).invoke(null, retry);
            }
            if (mode == 10) {
                Thread foreign = new Thread();
                int priority = foreign.getPriority();
                mod.getMethod("foreign", Thread.class).invoke(null, foreign);
                if (foreign.getPriority() != priority) throw new AssertionError("foreign mutation");
            }
            if (mode == 8) {
                ModThreads.pushDispatchOrigin("other", "main");
                try { mod.getMethod("foreignTimer").invoke(null); }
                finally { ModThreads.popDispatchOrigin(); }
            }
            if (mode == 5) {
                pending = Thread.getAllStackTraces().keySet().stream()
                        .filter(t -> t.getName().equals("WorldEdit Session Manager"))
                        .findFirst().orElseThrow();
            }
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
    static Path archive;
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    static class Reader extends Thread {
        final int mode;
        final CountDownLatch go;
        Reader(int mode, CountDownLatch go) { super("reader"); this.mode = mode; this.go = go; }
        public void run() {
            try {
                go.await();
                check(Thread.currentThread() == this && getPriority() == 4 && !isDaemon());
                if (mode == 0) {
                    check("A".equals(Files.readString(archive)));
                }
                if (mode == 3) {
                    Files.writeString(FILE, "worker");
                    try { Files.newInputStream(FILE).read(); } catch (Throwable expected) { return; }
                    throw new AssertionError("placeholder escaped");
                }
                else result = Files.readString(FILE);
            } catch (Throwable t) { result = t.toString(); }
        }
    }

    static void files(int mode) throws Exception {
        Files.createDirectories(Path.of("config"));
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

    /** Resource copy and atomic move while a worker is alive: exact, unless the worker reads the target. */
    static void moves(int mode) throws Exception {
        Files.createDirectories(Path.of("config"));
        Path next = Path.of("config/next");
        Files.writeString(FILE, "old");
        CountDownLatch go = new CountDownLatch(1);
        Thread worker = new Thread(() -> {
            try {
                go.await();
                result = mode == 14 ? Files.readString(FILE) : "idle";
            } catch (Throwable t) { result = t.toString(); }
        });
        worker.start();
        if (mode == 13) try (var in = Real.class.getResourceAsStream("/worker.txt")) {
            Path copied = Path.of("config/copied");
            check(Files.copy(in, copied) == 1 && "A".equals(Files.readString(copied)) && in.read() == -1);
        }
        Files.writeString(next, "new");
        check(Files.move(next, FILE, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING) == FILE);
        go.countDown();
        worker.join();
        check((mode == 14 ? "new" : "idle").equals(result));
        if (mode == 13) check("new".equals(Files.readString(FILE)) && !Files.exists(next));
        else Files.exists(FILE);
    }
    /** nightconfig's FileWatcher: a daemon thread of a named group, looping on a timed poll. */
    static void watches() throws Exception {
        Path dir = Files.createDirectories(Path.of("config"));
        var service = dir.getFileSystem().newWatchService();
        var looped = new CountDownLatch(3);
        var group = new ThreadGroup("watchers-0");
        Thread worker = new Thread(group, () -> {
            try {
                var key = dir.register(service, StandardWatchEventKinds.ENTRY_MODIFY,
                        StandardWatchEventKinds.ENTRY_CREATE);
                check(key.isValid() && key.watchable() == dir);
                for (;;) {
                    if (service.poll(2_000_000, TimeUnit.NANOSECONDS) != null) throw new AssertionError("event");
                    looped.countDown();
                }
            } catch (ClosedWatchServiceException closed) { result = "closed"; }
            catch (Throwable t) { result = t.toString(); }
        }, "watchers-0 thread-0");
        worker.setDaemon(true);
        worker.start();
        looped.await();
        Files.writeString(FILE, "changed");
        service.close();
        worker.join();
        check("closed".equals(result));
        // `take` waits too, and an interrupt ends the wait as the JDK's does.
        var idle = FileSystems.getDefault().newWatchService();
        Thread taker = new Thread(() -> {
            try { idle.take(); result = "event"; }
            catch (InterruptedException e) { result = "interrupted"; }
        });
        taker.start();
        taker.interrupt();
        taker.join();
        check("interrupted".equals(result));
        // The watcher's look at the folder makes nothing in it unknown.
        check("changed".equals(Files.readString(FILE)));
    }
    static class Group extends ThreadGroup { Group() { super("own"); } }
    static void groups() {
        try { new Group(); throw new AssertionError(); }
        catch (Error e) { check("java/lang/ThreadGroup#<init>(Ljava/lang/String;)V".equals(e.getMessage())); }
        try { new ThreadGroup("held").interrupt(); throw new AssertionError(); }
        catch (Error e) { check("java/lang/ThreadGroup#interrupt()V".equals(e.getMessage())); }
    }

    static class Both implements Runnable, Callable<Integer> {
        boolean ran;
        public void run() { ran = true; }
        public Integer call() { return 7; }
    }
    static void futures() throws Exception {
        try { Thread.sleep(-1); throw new AssertionError(); } catch (IllegalArgumentException ok) {}
        try { new Object().wait(); throw new AssertionError(); } catch (IllegalMonitorStateException ok) {}
        var timer = new ScheduledThreadPoolExecutor(1);
        var replacement = Executors.defaultThreadFactory();
        timer.setThreadFactory(replacement);
        check(timer.getThreadFactory() == replacement);
        timer.setRemoveOnCancelPolicy(true);
        check(timer.getRemoveOnCancelPolicy());
        check(timer.schedule(() -> 42, 0, TimeUnit.SECONDS).get() == 42);
        timer.shutdown();
        var local = new ThreadLocal<String>();
        local.set("dispatch");
        var main = Thread.currentThread();
        var loader = main.getContextClassLoader();
        var pool = Executors.newSingleThreadExecutor();
        var ran = new java.util.concurrent.atomic.AtomicBoolean();
        CompletableFuture.runAsync(() -> {
            check(main != Thread.currentThread() && local.get() == null);
            check(Thread.currentThread().getContextClassLoader() == loader);
            check(!Thread.currentThread().isDaemon());
            ran.set(true);
        }, pool).get();
        check(ran.get());
        Both both = new Both();
        check(pool.submit((Runnable) both).get() == null && both.ran);
        check(pool.submit((Callable<Integer>) both).get() == 7);
        Future<Integer> submitted = pool.submit(() -> 42);
        check(submitted.get() == 42 && submitted.resultNow() == 42);
        for (int i = 0; i < 200; i++) {
            var f = CompletableFuture.supplyAsync(() -> Thread.currentThread() instanceof ForkJoinWorkerThread);
            check(f.join() && f.state() == Future.State.SUCCESS && f.resultNow());
        }
        var other = CompletableFuture.runAsync(() -> check(Thread.currentThread() != main));
        var f = CompletableFuture.supplyAsync(() -> 17, pool);
        CompletableFuture.allOf(other, f).join();
        check(f.getNow(-1) == 17 && other.isDone());
        var polled = CompletableFuture.supplyAsync(() -> 22, pool);
        polled.state();
        polled.state();
        check(polled.get(10, TimeUnit.SECONDS) == 22);
        check(polled.isDone());
        check(polled.join() == 22 && polled.resultNow() == 22);
        try { ("" + java.util.List.of(polled)).length(); throw new AssertionError(); }
        catch (Error refused) { if (refused instanceof AssertionError) throw refused; }
        check(new File("missing").listFiles(f1 -> true) == null);
        pool.shutdown();
    }

    static class SubTimer extends java.util.Timer {
        SubTimer() { super("subclass", true); }
    }
    static void timerGuards() {
        java.util.function.BiFunction<String,Boolean,java.util.Timer> make = java.util.Timer::new;
        try { make.apply("unsafe", false).cancel(); throw new AssertionError(); }
        catch (Error e) { check("unsupported non-daemon or subclass Timer".equals(e.getMessage())); }
        try { new SubTimer().cancel(); throw new AssertionError(); }
        catch (Error e) { check("unsupported non-daemon or subclass Timer".equals(e.getMessage())); }
    }
    static java.util.Timer saved;
    public static void foreignTimer() {
        // A different provider cannot submit even to a previously cancelled timer.
        try {
            saved.schedule(new java.util.TimerTask() { public void run() {} }, 1, 1);
            throw new AssertionError();
        } catch (Error e) { check("cross-origin Timer submission".equals(e.getMessage())); }
    }
    static volatile Thread ticker;
    static volatile int ticks;
    static void timer() throws Exception {
        var done = new CountDownLatch(1);
        var timer = saved = new java.util.Timer("WorldEdit Session Manager", true);
        var task = new java.util.TimerTask() {
            public void run() {
                ticker = Thread.currentThread();
                if (++ticks == 2) {
                    try {
                        check(ticker.isDaemon() && ticker.getName().equals("WorldEdit Session Manager"));
                        check(scheduledExecutionTime() > 0 && cancel());
                        ticker.threadId(); // Must count against the worker's origin.
                        result = Files.readString(archive);
                    } catch (Throwable error) { result = error.toString(); }
                    finally { done.countDown(); }
                }
            }
        };
        try { timer.schedule(task, -1, 100); throw new AssertionError(); }
        catch (IllegalArgumentException e) { check(e.getMessage().equals("Negative delay.")); }
        var pending = new java.util.TimerTask() { public void run() { throw new AssertionError(); } };
        timer.scheduleAtFixedRate(pending, 30000, 30000);
        check(pending.cancel() && timer.purge() == 1);
        timer.schedule(task, 0, 5);
        done.await();
        timer.cancel();
        ticker.join();
        if (ticks != 2 || !"A".equals(result)) throw new AssertionError(result);
        check(!task.cancel() && timer.purge() == 0);
        try { timer.schedule(task, 10, 5); throw new AssertionError(); }
        catch (IllegalStateException e) { check(e.getMessage().equals("Timer already cancelled.")); }
        check(new File("missing").listFiles(f -> true) == null);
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
    public static void foreign(Thread t) {
        try { t.setPriority(4); throw new AssertionError(); }
        catch (Error e) { check("thread outside mod session".equals(e.getMessage())); }
    }
    static final class OverrideStart extends Thread {
        final CountDownLatch entered = new CountDownLatch(1);
        public void start() {
            check(!Thread.holdsLock(this));
            super.start();
            try { entered.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
        }
        public void run() { synchronized (this) { entered.countDown(); } }
    }
    public static Thread override() { return new OverrideStart(); }
    public static Thread retry() {
        return new Thread() {
            int attempts;
            public void start() {
                if (++attempts == 1) throw new IllegalArgumentException("first");
                if (attempts == 2) return;
                super.start();
            }
        };
    }
    public static void unstarted(Thread t) { check(t.getState() == Thread.State.NEW); }
    public static void verify(Thread t) throws InterruptedException {
        t.join();
        check(t.getState() == Thread.State.TERMINATED);
    }
    static void starts() throws Exception {
        Thread t = override();
        t.start();
        verify(t);
        // Both callers must reach the JDK. Exactly one can enter start0.
        for (int i = 0; i < 12; i++) {
            Thread child = new Thread(() -> {});
            CountDownLatch go = new CountDownLatch(1);
            var wins = new java.util.concurrent.atomic.AtomicInteger();
            var losses = new java.util.concurrent.atomic.AtomicInteger();
            Runnable attempt = () -> {
                try { go.await(); child.start(); wins.incrementAndGet(); }
                catch (IllegalThreadStateException expected) { losses.incrementAndGet(); }
                catch (InterruptedException e) { throw new AssertionError(e); }
            };
            Thread a = new Thread(attempt), b = new Thread(attempt);
            a.start();
            b.start();
            go.countDown();
            a.join();
            b.join();
            child.join();
            check(wins.get() == 1 && losses.get() == 1);
        }
    }
    static void poolPolls() throws Exception {
        var pool = Executors.newFixedThreadPool(2);
        Thread first = pool.submit(() -> Thread.currentThread()).get();
        Thread second = pool.submit(() -> Thread.currentThread()).get();
        check(first != second && first.isAlive() && first.isAlive());
        check(first.getState() != Thread.State.TERMINATED);
        pool.shutdown();
        first.join();
        second.join();
        check(!second.isAlive() && second.getState() == Thread.State.TERMINATED);
        check(new File("missing").listFiles(f -> true) == null);
    }
    static void protocol() throws Exception {
        Object lock = new Object();
        synchronized (lock) { lock.wait(1); lock.wait(1, 1); }
        var release = new CountDownLatch(1);
        Thread held = new Thread(() -> {
            try { release.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
        });
        held.start();
        try {
            held.join(1);
            check(held.isAlive() && held.isAlive());
            check(held.getState() != Thread.State.TERMINATED && held.getState() != Thread.State.NEW);
        } finally { release.countDown(); held.join(); }
        check(!held.isAlive() && held.getState() == Thread.State.TERMINATED);
        // A separate thread first polled AFTER its untimed join must add nothing.
        Thread joined = new Thread(() -> {});
        joined.start();
        joined.join();
        check(!joined.isAlive() && joined.getState() == Thread.State.TERMINATED);
        new ThreadPoolExecutor(0, Integer.MAX_VALUE, 1L, TimeUnit.SECONDS,
                new SynchronousQueue<>()).shutdown();
        var bounded = new ThreadPoolExecutor(1, 1, 0L, TimeUnit.SECONDS, new ArrayBlockingQueue<>(1));
        bounded.shutdown();
        for (int i = 0; i < 2; i++) {
            try { bounded.execute(() -> {}); throw new AssertionError(); }
            catch (RejectedExecutionException expected) {}
        }
        check(new File("missing").listFiles(f -> true) == null);
        var discard = new ThreadPoolExecutor(1, 1, 0L, TimeUnit.SECONDS,
                new LinkedBlockingQueue<>(), new ThreadPoolExecutor.DiscardPolicy());
        try { discard.submit(() -> {}); throw new AssertionError(); }
        catch (Error e) { check("unsupported rejection handler".equals(e.getMessage())); }
        finally { discard.shutdown(); }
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
        new java.util.Timer("WorldEdit Session Manager", true).schedule(new java.util.TimerTask() {
            public void run() { throw new AssertionError("early tick"); }
        }, 30000, 30000);
        var timer = Executors.newSingleThreadScheduledExecutor();
        var ticks = new CountDownLatch(2);
        var repeating = timer.scheduleWithFixedDelay(ticks::countDown, 0, 1, TimeUnit.MILLISECONDS);
        ticks.await();
        check(repeating.cancel(false));
        timer.shutdown();
        check(timer.awaitTermination(10, TimeUnit.SECONDS));
        check(new File("missing").listFiles(f -> true) == null);
    }
    // The JDK's own factory inside a mod's factory, as night-config's lazy save pool has it.
    static void factories(int mode) throws Exception {
        if (mode == 18) {
            // The name counts the JVM's factories, which are not only this launch's.
            Thread named = Executors.defaultThreadFactory().newThread(() -> {});
            Throwable caught = null;
            try { named.getName(); } catch (Throwable e) { caught = e; }
            check(caught != null && caught.getClass().getName().equals("decaf.rt.Refused"));
            return;
        }
        var made = new java.util.concurrent.atomic.AtomicInteger();
        ScheduledExecutorService pool = Executors.newScheduledThreadPool(4, body -> {
            Thread t = Executors.defaultThreadFactory().newThread(body);
            made.incrementAndGet();
            check(!t.isDaemon());
            t.setDaemon(true);
            return t;
        });
        check(made.get() == 0);
        check("ran".equals(pool.schedule(() -> {
            check(Thread.currentThread().isDaemon());
            return "ran";
        }, 0, TimeUnit.MILLISECONDS).get()) && made.get() >= 1);
        pool.shutdown();
        Thread raw = Executors.defaultThreadFactory().newThread(() -> result = "raw");
        check(raw.getState() == Thread.State.NEW);
        raw.start();
        raw.join();
        check("raw".equals(result));
    }
    public static void run(int mode, Path jarEntry, Runnable links) throws Exception {
        archive = jarEntry;
        if (mode < 4) files(mode);
        else if (mode == 4) futures();
        else if (mode == 6) {
            Thread t = new Thread(() -> {
                links.run();
                result = "rejected";
            });
            t.start();
            t.join();
            check("rejected".equals(result));
        } else if (mode == 7) {
            Thread t = new Thread(() -> Thread.activeCount());
            t.start();
            t.join();
            Files.exists(FILE);
        } else if (mode == 8) timer();
        else if (mode == 9) timerGuards();
        else if (mode == 10) protocol();
        else if (mode == 11) poolPolls();
        else if (mode == 12) starts();
        else if (mode == 13 || mode == 14) moves(mode);
        else if (mode == 15) watches();
        else if (mode == 16) groups();
        else if (mode == 17 || mode == 18) factories(mode);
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
            for mode in [0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 5] {
                let inst = rt::try_install_with_resource("worker.txt", b"A")?;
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
                .map_err(|_| {
                    let error = rt::java_error(env);
                    let rows = rt::off_thread_counts_for(sid);
                    let detail =
                        rt::close_empty_session().map(|(_, _, _, host)| host.unknown_host_calls());
                    format!("mode {mode}: {error}, {rows:?}, {detail:?}")
                })?;
                let poison = rt::finish_window(env)?;
                let rows = rt::off_thread_counts_for(sid);
                let (count, refused, outside, host) = rt::close_empty_session()?;
                let keys = host.unknown_host_calls();
                assert_eq!(
                    (refused, outside),
                    (
                        match mode {
                            4 | 8 | 18 => 1,
                            9 | 10 | 16 => 2,
                            _ => 0,
                        },
                        if mode == 6 { 2 } else { 0 }
                    ),
                    "mode {mode}: {keys:?}"
                );
                assert_eq!(poison.is_some(), mode == 5, "mode {mode}: {poison:?}");
                match mode {
                    0 | 12 | 13 | 16 | 17 => assert_eq!(count, 0, "{keys:?}"),
                    18 => {
                        assert_eq!(count, 1, "{keys:?}");
                        assert!(keys[0].0.contains("Thread#getName"), "{keys:?}");
                    }
                    14 => {
                        assert_eq!(count, 2, "{keys:?}");
                        for key in ["concurrent file access", "Files#exists"] {
                            assert!(keys.iter().any(|(k, _)| k.contains(key)), "{keys:?}");
                        }
                    }
                    15 => {
                        let key = "java/nio/file/FileSystem#newWatchService()Ljava/nio/file/WatchService;";
                        assert_eq!((count, keys[0].0.as_str()), (2, key), "{keys:?}");
                    }
                    1..=3 => {
                        let expected = if mode == 3 {
                            "worker file mutation"
                        } else {
                            "concurrent file access"
                        };
                        if mode == 3 {
                            let events = rt::off_thread_refusals_for(sid);
                            assert!(
                                events.iter().any(|e| e.mod_ids == ["fixture"]
                                    && e.stage == "main"
                                    && e.reason.contains("Files#newInputStream")),
                                "{events:?}"
                            );
                        }
                        assert_eq!(
                            count,
                            if mode == 2 { 2 } else { 3 },
                            "mode {mode}: {keys:?}"
                        );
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
                    4 => {
                        assert_eq!(count, 4, "{keys:?}");
                        for key in ["#state(", "#isDone(", "#get(J", "concurrency toString"] {
                            assert!(
                                keys.iter().any(|(k, n)| k.contains(key) && *n == 1),
                                "{keys:?}"
                            );
                        }
                    }
                    6 => {
                        let events = rt::bridge_events_for(sid);
                        assert_eq!(count, 0);
                        assert_eq!(events.len(), 2, "{events:?}");
                        assert!(events.iter().all(|e| e.mod_ids == ["fixture"]
                            && e.stage == "main"
                            && e.reason == "bridge call from mod thread"));
                    }
                    7 => {
                        assert_eq!(count, 2, "{keys:?}");
                        assert!(rows.iter().any(|(m, k, n)| m == &["fixture"]
                            && k.contains("#activeCount")
                            && *n == 1));
                        assert!(
                            keys.iter().any(|(k, _)| k.contains("Files#exists")),
                            "{keys:?}"
                        );
                    }
                    11 => {
                        assert_eq!(count, 2, "{keys:?}");
                        for key in [
                            "Thread#isAlive()Z",
                            "Thread#getState()Ljava/lang/Thread$State;",
                        ] {
                            assert!(
                                keys.iter().any(|(k, n)| k.contains(key) && *n == 1),
                                "{key}: {keys:?}"
                            );
                        }
                    }
                    10 => {
                        assert_eq!(count, 7, "{keys:?}");
                        for key in [
                            "Thread#join(J)V",
                            "Thread#isAlive()Z",
                            "Thread#getState()Ljava/lang/Thread$State;",
                            "Object#wait(J)V",
                            "Object#wait(JI)V",
                            "unbounded thread pool",
                            "saturable pool submission execute",
                        ] {
                            assert!(
                                keys.iter().any(|(k, n)| k.contains(key) && *n == 1),
                                "{key}: {keys:?}"
                            );
                        }
                    }
                    9 => assert_eq!(count, 0, "{keys:?}"),
                    8 => {
                        assert_eq!(count, 4, "{keys:?}");
                        assert!(
                            rows.iter().any(|(m, k, n)| m == &["other"]
                                && k == "hotspot#cross-origin Timer submission()V"
                                && *n == 1),
                            "{rows:?}"
                        );
                        assert!(
                            rows.iter().any(|(m, k, n)| m == &["fixture"]
                                && k == "java/lang/Thread#threadId()J"
                                && *n == 1),
                            "{rows:?}"
                        );
                        assert!(
                            rows.iter().any(|(m, k, n)| m == &["fixture"]
                                && k.contains("scheduled delayed/periodic")
                                && *n == 2),
                            "{rows:?}"
                        );
                    }
                    _ => {
                        assert_eq!(count, 11, "{keys:?}");
                        assert!(
                            rows.iter().any(
                                |(_, k, n)| k.contains("scheduled delayed/periodic") && *n == 2
                            ),
                            "{rows:?}"
                        );
                        assert!(
                            rows.iter().all(|(mods, k, _)| mods == &["fixture"]
                                && (k.contains("mod thread")
                                    || k.contains("scheduled delayed/periodic"))),
                            "{rows:?}"
                        );
                        assert!(
                            rows.iter()
                                .any(|(_, k, n)| k.contains("outlived") && *n == 6),
                            "{rows:?}"
                        );
                    }
                }
                rt::teardown_threads(env, sid, true)?;
                if mode == 5 {
                    env.call_static_method(
                        "decaf/rt/sandbox/Production",
                        "checkTeardown",
                        "()V",
                        &[],
                    )
                    .map_err(|_| rt::java_error(env))?;
                }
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
