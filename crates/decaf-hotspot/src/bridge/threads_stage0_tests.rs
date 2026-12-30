//! Stage 0 concurrency hardening tests (`docs/hotspot/threads.md`, Stage 0):
//!
//! 1. `Counted.total()` on an un-admitted thread produces a counted `Refused` (never an
//!    uncounted `InternalError` panic) and increments `SessionLedger.outside_context_refusals`.
//! 2. `Counted.total()` is strictly per-thread (a counted call on admitted thread B never
//!    mutates thread A's `Counted.total()`, preserving `MixinWeaver.java:435-440`).
//! 3. `Boundary.refusalCount()` / `refusalAt(int)` / `stageGuard` are strictly per-thread
//!    (a refusal logged on thread B never trips thread A's `stageGuard`).
//! 4. `Bridge.linkHandle` / `linkReceiver` / `callNamed` refuse un-admitted threads *before*
//!    mutating `Bridge.IDS`/`OBJECTS`/`FREE` or `NAMED`.
//! 5. Shared `Boundary.console(...)` streams are thread-safe and unbuffered (S0-m2): a refused
//!    write from an un-admitted thread never leaves buffered bytes for the next writer.
//! 6. `ModClassLoader` counters (`cacheHits`, `transformed`, `transformNanos`) are atomic under
//!    high 8-thread contention (1.6M increments each), and concurrent cold/warm `RewriteCache`
//!    transforms stay byte-identical.
//! 7. `Driver.open` resets dispatch-thread ambient state (interrupt flag, priority, UEH) across
//!    distinct sessions (Session 1 -> Session 2) in the same JVM.
//! 8. A lost model session (`backend.session = None`, e.g. `ensure_models_bound` returning `Err`,
//!    S0-M1) produces counted `decaf.rt.Refused`s on `Counted.total()`, `Boundary.refusalCount()`,
//!    and subsequent model/count calls, never an uncounted `java.lang.InternalError`.
//! 9. Dispatch-thread Java name (M23): `Vm::attach()` reattaches the thread as `"Thread-N"`,
//!    session open sets it to `"main"`, and session close restores the thread's actual previous
//!    Java name (never hard-coding `"decaf-jvm"`). A rewritten mod's `getName()` on the dispatch
//!    thread counts until the launch says it is a Fabric server-role launch (B1/M1 of the Stage 0
//!    follow-up review: a session that never says, as NeoForge, and a client-role one both count),
//!    and is exact `"main"` with 0 counts after `Bridge.setDispatchSide("SERVER")`. The four reads
//!    are four calls on the dispatch thread through `Driver.fabric`, not real launch phases (m2);
//!    `tests/fabric_entrypoints.rs` reads the name from real server and client launches.
//!
//! One HotSpot VM per process, so the test runs itself in a child process.

use super::{Facts, State, install, outside_context_refusals, with, with_thread};
use horizon_native_java::StdHost;
use jni::objects::{JObject, JString, JValue};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.ends_with("mixin/impl")
                || path.ends_with("logging/impl")
                || path.ends_with("fixtures")
            {
                continue;
            }
            java_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "java") {
            out.push(path);
        }
    }
}

fn write_java(base: &Path, rel: &str, content: &str) -> PathBuf {
    let path = base.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, content).unwrap();
    path
}

const PROBE: &str = r#"package decaf.rt;

import decaf.rt.mixin.Counted;
import decaf.rt.sandbox.Boundary;
import java.io.PrintStream;
import java.net.URL;
import java.util.Arrays;
import java.util.concurrent.Callable;
import java.util.concurrent.CyclicBarrier;
import java.util.concurrent.atomic.AtomicReference;

public final class Stage0Probe {
    /** A loader for {@code try}: the loader itself is not {@code AutoCloseable}, as Knot is not. */
    private static final class Loader extends ModClassLoader implements AutoCloseable {
        Loader(String[] jars, String facts, ClassLoader parent) throws java.io.IOException {
            super(jars, facts, parent);
        }
    }

    private static final HostCarrier RETAINED = new HostCarrier() {};

    // This fixture does not install Fabric. Admission must fail before trying
    // any receiver, surface or fallback dispatch, even a retained carrier.
    public static String argumentAdmission() throws Throwable {
        try {
            decaf.rt.fabric.Entrypoints.getLaunchArguments(RETAINED, false);
            throw new AssertionError("answered outside dispatch");
        } catch (Refused refusal) {
            return refusal.getMessage();
        }
    }

    public static void nestedRefusals() {
        new Refused("nested ordinary");
        Refused.alreadyCounted("nested placeholder");
        try {
            Counted.total();
            throw new AssertionError("reentered a borrowed bridge");
        } catch (Refused expected) {
            if (!"reentrant bridge call".equals(expected.getMessage())) throw expected;
        }
    }

    public static void uncaughtRefusal() {
        throw new Refused("nested uncaught");
    }

    /** 1. Un-admitted Java thread calling Counted.total() must throw Refused, never InternalError. */
    public static String countedTotalOffThread() throws Exception {
        AtomicReference<String> outcome = new AtomicReference<>();
        Thread t = new Thread(() -> {
            try {
                long v = Counted.total();
                outcome.set("returned:" + v);
            } catch (Throwable ex) {
                outcome.set(ex.getClass().getName() + ":" + ex.getMessage());
            }
        }, "stage0-counted-offthread");
        t.start();
        t.join();
        return outcome.get();
    }

    /** 2. Read Counted.total() on the current admitted thread. */
    public static long readCountedTotal() {
        return Counted.total();
    }

    /** 2b. Trigger one counted call on the current admitted thread. */
    public static void countOneOnCurrentThread(String name) {
        Boundary.countTrusted("java/lang/Thread", name, "()V");
    }

    /**
     * 3. A refusal logged on thread B must NOT appear in thread A's refusalCount/refusalAt or
     * trip thread A's stageGuard; thread A's own refusal MUST still trip thread A's stageGuard.
     */
    public static String perThreadRefusalWindows() throws Exception {
        int before = Boundary.refusalCount();
        AtomicReference<Throwable> workerErr = new AtomicReference<>();
        Thread other = new Thread(() -> {
            try {
                Boundary.logRaised("thread-b-raised");
                Boundary.logRefusal("thread-b-refused");
            } catch (Throwable ex) {
                workerErr.set(ex);
            }
        }, "stage0-refusal-other");
        other.start();
        other.join();
        if (workerErr.get() != null) {
            return "worker-failed:" + workerErr.get();
        }
        int afterOther = Boundary.refusalCount();
        String atBefore = Boundary.refusalAt(before);
        if (afterOther != before || atBefore != null) {
            return "bleed:before=" + before + ",after=" + afterOther + ",at=" + atBefore;
        }
        // stageGuard on thread A must pass cleanly despite thread B's logged refusals.
        Boundary.stageGuard(() -> {});
        // Thread A's own refusal must still be observed and trip stageGuard.
        String ownCaught = "none";
        try {
            Boundary.stageGuard(() -> Boundary.logRaised("thread-a-own"));
        } catch (IllegalStateException expected) {
            ownCaught = expected.getMessage();
        }
        int afterOwn = Boundary.refusalCount();
        String atOwn = Boundary.refusalAt(before);
        return "ok:before=" + before + ",afterOwn=" + afterOwn + ",atOwn=" + atOwn + ",guard=" + ownCaught;
    }

    /**
     * 4. Un-admitted thread calling Bridge.linkHandle / linkReceiver / callNamed must refuse
     * before mutating Bridge.IDS / OBJECTS / FREE.
     */
    public static String bridgeOffThreadGate() throws Exception {
        int entriesBefore = Bridge.identityEntries();
        AtomicReference<String> outcome = new AtomicReference<>();
        Thread t = new Thread(() -> {
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < 3; i++) {
                try {
                    if (i == 0) Bridge.linkHandle(new Object());
                    else if (i == 1) Bridge.linkReceiver(new Object());
                    else Bridge.callNamed("demo/Foo", "bar", "()V", null, new Object[0]);
                    sb.append("passed;");
                } catch (Throwable ex) {
                    sb.append(ex.getClass().getName()).append(':').append(ex.getMessage()).append(';');
                }
            }
            outcome.set(sb.toString());
        }, "stage0-bridge-gate");
        t.start();
        t.join();
        int entriesAfter = Bridge.identityEntries();
        return "entries=" + entriesBefore + "->" + entriesAfter + "|" + outcome.get();
    }

    /** 5. Pollute dispatch-thread ambient state at the end of Session 1. */
    public static void polluteDispatchThread() {
        Thread cur = Thread.currentThread();
        cur.setPriority(Thread.MIN_PRIORITY);
        cur.setUncaughtExceptionHandler((th, ex) -> {});
        cur.interrupt();
    }

    /** 5b. Open Session 2's loader and verify dispatch-thread ambient state was reset. */
    public static String openAndInspectDispatchThread(String factsPath) throws Exception {
        Thread cur = Thread.currentThread();
        Driver.open(new String[0], factsPath);
        boolean interrupted = cur.isInterrupted();
        int prio = cur.getPriority();
        boolean uehIsGroup = cur.getUncaughtExceptionHandler() == cur.getThreadGroup();
        return "interrupted=" + interrupted + ",prio=" + prio + ",uehIsGroup=" + uehIsGroup;
    }

    /**
     * 6a (S0-m2). Foreign thread calling Boundary.console(false).println("leaked") must refuse
     * without leaving buffered text for the dispatch thread's subsequent write.
     */
    public static String consoleRefusalLeavesNoBuffer() throws Exception {
        AtomicReference<String> foreignOutcome = new AtomicReference<>();
        Thread t = new Thread(() -> {
            try {
                Boundary.console(false).println("leaked-from-foreign");
                foreignOutcome.set("passed");
            } catch (Throwable ex) {
                foreignOutcome.set(ex.getClass().getName() + ":" + ex.getMessage());
            }
        }, "stage0-console-refuse");
        t.start();
        t.join();
        Boundary.console(false).println("ok-from-dispatch");
        return foreignOutcome.get();
    }

    /** 6c. {@code FileStreams}' stream over the process's own output writes the same console. */
    public static void consoleFileStream() throws Exception {
        var out = new decaf.rt.sandbox.FileStreams.Output(java.io.FileDescriptor.out);
        var err = new decaf.rt.sandbox.FileStreams.Output(java.io.FileDescriptor.err);
        new PrintStream(out, true, "UTF-8").println("printed \u00e9");
        out.write("xbytesx".getBytes("UTF-8"), 1, 5);
        out.write('!');
        out.write(new byte[0]);
        out.flush();
        err.write("err".getBytes("UTF-8"));
    }

    /** 6d. Once standard output is closed nothing reaches it, until the next launch. */
    public static void consoleClosed() throws Exception {
        var out = new decaf.rt.sandbox.FileStreams.Output(java.io.FileDescriptor.out);
        PrintStream system = Boundary.console(false);
        out.close();
        try {
            out.write('x');
            throw new AssertionError("wrote to a closed descriptor");
        } catch (java.io.IOException expected) {
            if (!"Stream Closed".equals(expected.getMessage())) throw expected;
        }
        system.println("lost");
        if (!system.checkError()) throw new AssertionError("no trouble");
        Boundary.console(true).print("err,");
        Boundary.reopenConsole();
        if (system.checkError()) throw new AssertionError("trouble in the next launch");
        out.write('o');
        system.print("ut");
    }

    /**
     * 6b. High-contention 8-thread atomic counter hammer on ModClassLoader's updaters (1.6M bumps
     * each). Reverting the Atomic*FieldUpdaters to plain ++ reliably loses thousands of updates.
     */
    public static String modClassLoaderAtomicCounters(String factsPath) throws Exception {
        int threads = 8;
        int iters = 200_000;
        try (Loader loader = new Loader(new String[0], factsPath,
                Stage0Probe.class.getClassLoader())) {
            CyclicBarrier barrier = new CyclicBarrier(threads);
            AtomicReference<Throwable> failure = new AtomicReference<>();
            Thread[] workers = new Thread[threads];
            for (int t = 0; t < threads; t++) {
                workers[t] = new Thread(() -> {
                    try {
                        barrier.await();
                        for (int i = 0; i < iters; i++) {
                            loader.recordCacheHit();
                            loader.recordTransformed();
                            loader.recordTransformNanos(3L);
                        }
                    } catch (Throwable ex) {
                        failure.compareAndSet(null, ex);
                    }
                }, "stage0-atomics-" + t);
                workers[t].start();
            }
            for (Thread w : workers) w.join();
            if (failure.get() != null) {
                throw new AssertionError("atomic counter hammer failed", failure.get());
            }
            return "hits=" + loader.cacheHits + ",transformed=" + loader.transformed
                    + ",nanos=" + loader.transformNanos;
        }
    }

    /** 9 (M23). Current Java thread name (before/during/after session). */
    public static String currentThreadName() {
        return Thread.currentThread().getName();
    }

    /** 9b (M23). Set Java thread name outside a session to test actual previous-name restoration. */
    public static void setCurrentThreadName(String name) {
        Thread.currentThread().setName(name);
    }

    /**
     * 9c (M23, B1, M1). Load a rewritten mod jar. Read the dispatch thread's name through it
     * before any side is set (NeoForge never sets one) and on a client-role session: each read
     * must refuse as a counted call. Then, on a server-role session, four calls through
     * Driver.fabric must each see {@code "main"} exactly.
     */
    public static String modPhaseThreadNames(String modJarPath, String factsPath) throws Exception {
        Driver.open(new String[] { modJarPath }, factsPath);
        StringBuilder sb = new StringBuilder();
        Class<?> mod = Driver.loader.loadClass("nameprobe.PhaseMod");
        for (String side : new String[] { null, "CLIENT" }) {
            if (side != null) Bridge.setDispatchSide(side);
            String label = side == null ? "unset" : "client";
            try {
                Object name = mod.getMethod("readName").invoke(null);
                sb.append(label).append("=exact:").append(name).append(',');
            } catch (java.lang.reflect.InvocationTargetException e) {
                sb.append(label).append('=')
                        .append(e.getCause() instanceof Refused ? "counted" : String.valueOf(e.getCause()))
                        .append(',');
            }
        }
        Bridge.setDispatchSide("SERVER");
        String[] methods = { "call1", "call2", "call3", "call4" };
        for (String m : methods) {
            String err = Driver.fabric("nameprobe.PhaseMod", m);
            if (err != null) return "err:" + m + ":" + err;
        }
        return sb.append(mod.getField("seen").get(null)).toString();
    }

    /**
     * 8 (S0-M1). After the model session is lost (e.g. ensure_models_bound returns Err),
     * Counted.total(), Boundary.refusalCount(), and counted calls must throw counted Refused,
     * never an uncounted java.lang.InternalError.
     */
    public static String lostSessionCalls() {
        StringBuilder sb = new StringBuilder();
        try {
            sb.append("counted=").append(Counted.total()).append(';');
        } catch (Throwable ex) {
            sb.append("counted=").append(ex.getClass().getName()).append(':').append(ex.getMessage()).append(';');
        }
        try {
            sb.append("refusals=").append(Boundary.refusalCount()).append(';');
        } catch (Throwable ex) {
            sb.append("refusals=").append(ex.getClass().getName()).append(':').append(ex.getMessage()).append(';');
        }
        try {
            Boundary.countTrusted("java/lang/Thread", "sleep", "()V");
            sb.append("count=passed;");
        } catch (Throwable ex) {
            sb.append("count=").append(ex.getClass().getName()).append(':').append(ex.getMessage()).append(';');
        }
        return sb.toString();
    }

    /**
     * 6. 8-thread concurrent ModClassLoader cold & warm stress test + shared console check.
     */
    public static String modClassLoaderStress(String jarPath, String factsPath, String cacheDir, int count)
            throws Exception {
        // Shared thread-safe PrintStream pair (no ThreadLocal consoles).
        PrintStream mainOut = Boundary.console(false);
        PrintStream mainErr = Boundary.console(true);
        AtomicReference<Boolean> sameConsoles = new AtomicReference<>(false);
        Thread consoleCheck = new Thread(() -> {
            sameConsoles.set(Boundary.console(false) == mainOut && Boundary.console(true) == mainErr);
        }, "stage0-console-check");
        consoleCheck.start();
        consoleCheck.join();
        if (!Boolean.TRUE.equals(sameConsoles.get())) {
            return "consoles-not-shared";
        }

        System.setProperty("decaf.rewrite.cache", cacheDir);
        try {
            byte[][] coldBytes = new byte[count][];
            int coldHits, coldTransformed;
            long coldNanos;
            try (Loader cold = new Loader(new String[] { jarPath }, factsPath,
                    Stage0Probe.class.getClassLoader())) {
                runConcurrentTransforms(cold, count, coldBytes);
                coldHits = cold.cacheHits;
                coldTransformed = cold.transformed;
                coldNanos = cold.transformNanos;
            }
            byte[][] warmBytes = new byte[count][];
            int warmHits, warmTransformed;
            try (Loader warm = new Loader(new String[] { jarPath }, factsPath,
                    Stage0Probe.class.getClassLoader())) {
                runConcurrentTransforms(warm, count, warmBytes);
                warmHits = warm.cacheHits;
                warmTransformed = warm.transformed;
            }
            for (int i = 0; i < count; i++) {
                if (coldBytes[i] == null || !Arrays.equals(coldBytes[i], warmBytes[i])) {
                    return "byte-mismatch-at-" + i;
                }
            }
            return "coldHits=" + coldHits + ",coldTransformed=" + coldTransformed
                    + ",coldNanosPositive=" + (coldNanos > 0)
                    + ",warmHits=" + warmHits + ",warmTransformed=" + warmTransformed;
        } finally {
            System.clearProperty("decaf.rewrite.cache");
        }
    }

    private static void runConcurrentTransforms(ModClassLoader loader, int count, byte[][] out)
            throws Exception {
        int threads = 8;
        CyclicBarrier barrier = new CyclicBarrier(threads);
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread[] workers = new Thread[threads];
        for (int t = 0; t < threads; t++) {
            final int tid = t;
            workers[t] = new Thread(() -> {
                try {
                    barrier.await();
                    for (int i = tid; i < count; i += threads) {
                        String entry = "stress/C" + i + ".class";
                        URL url = loader.findResource(entry);
                        if (url == null) throw new AssertionError("missing " + entry);
                        byte[] raw;
                        try (var in = url.openStream()) {
                            raw = in.readAllBytes();
                        }
                        byte[] rewritten = loader.transform(raw, url);
                        out[i] = rewritten;
                        // Also load via loadClass to exercise parallel-capable defineClass + transformNanos.
                        Class<?> cls = loader.loadClass("stress.C" + i);
                        if (cls == null) throw new AssertionError("null class " + i);
                    }
                } catch (Throwable ex) {
                    failure.compareAndSet(null, ex);
                }
            }, "stage0-loader-" + t);
            workers[t].start();
        }
        for (Thread w : workers) w.join();
        if (failure.get() != null) {
            throw new AssertionError("concurrent load failed", failure.get());
        }
    }
}
"#;

fn build_name_probe_jar(work: &Path) -> PathBuf {
    let src = work.join("nameprobe_src/nameprobe");
    let cls = work.join("nameprobe_classes");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&cls).unwrap();
    let p = src.join("PhaseMod.java");
    std::fs::write(
        &p,
        "package nameprobe;\n\
         public class PhaseMod {\n\
             public static String seen = \"\";\n\
             private static void record(String phase) {\n\
                 String name = Thread.currentThread().getName();\n\
                 if (!seen.isEmpty()) seen += \",\";\n\
                 seen += phase + \"=\" + name;\n\
                 if (!\"main\".equals(name)) {\n\
                     throw new AssertionError(phase + \" saw thread name: \" + name);\n\
                 }\n\
             }\n\
             public static String readName() { return Thread.currentThread().getName(); }\n\
             public void call1() { record(\"call1\"); }\n\
             public void call2() { record(\"call2\"); }\n\
             public void call3() { record(\"call3\"); }\n\
             public void call4() { record(\"call4\"); }\n\
         }\n",
    )
    .unwrap();
    let javac = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-d"])
        .arg(&cls)
        .arg(&p)
        .output()
        .expect("javac nameprobe jar");
    assert!(
        javac.status.success(),
        "javac nameprobe jar failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let jar_path = work.join("nameprobe.jar");
    let file = std::fs::File::create(&jar_path).unwrap();
    let mut zip = ZipWriter::new(file);
    let rel = "nameprobe/PhaseMod.class";
    zip.start_file(rel, SimpleFileOptions::default()).unwrap();
    zip.write_all(&std::fs::read(cls.join(rel)).unwrap())
        .unwrap();
    zip.finish().unwrap();
    jar_path
}

fn build_stress_jar(work: &Path, count: usize) -> PathBuf {
    let src = work.join("stress_src/stress");
    let cls = work.join("stress_classes");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&cls).unwrap();
    let mut files = Vec::with_capacity(count);
    for i in 0..count {
        let p = src.join(format!("C{i}.java"));
        std::fs::write(
            &p,
            format!(
                "package stress;\n\
                 import java.io.File;\n\
                 public class C{i} {{\n\
                     public static String run() {{\n\
                         long now = System.currentTimeMillis();\n\
                         String name = Thread.currentThread().getName();\n\
                         return name + ':' + now + ':' + new File(\"a{i}\").getName();\n\
                     }}\n\
                 }}\n"
            ),
        )
        .unwrap();
        files.push(p);
    }
    let javac = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-d"])
        .arg(&cls)
        .args(&files)
        .output()
        .expect("javac stress jar");
    assert!(
        javac.status.success(),
        "javac stress jar failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let jar_path = work.join("stress.jar");
    let file = std::fs::File::create(&jar_path).unwrap();
    let mut zip = ZipWriter::new(file);
    for i in 0..count {
        let rel = format!("stress/C{i}.class");
        zip.start_file(&rel, SimpleFileOptions::default()).unwrap();
        zip.write_all(&std::fs::read(cls.join(&rel)).unwrap())
            .unwrap();
    }
    zip.finish().unwrap();
    jar_path
}

#[test]
fn threads_stage0_concurrency_hardening() {
    if std::env::var_os("DECAF_THREADS_STAGE0_CHILD").is_none() {
        let name = "bridge::threads_stage0_tests::threads_stage0_concurrency_hardening";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_THREADS_STAGE0_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = crate_dir.join(format!(
        "../../scratch/threads-stage0-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    let cache_dir = out.join("rewrite-cache");
    std::fs::create_dir_all(&classes).unwrap();
    std::fs::create_dir_all(&cache_dir).unwrap();

    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    sources.push(write_java(&src, "decaf/rt/Stage0Probe.java", PROBE));
    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-d"])
        .arg(&classes)
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );

    let stress_count = 64;
    let stress_jar = build_stress_jar(&out, stress_count);
    let name_probe_jar = build_name_probe_jar(&out);
    let empty_facts = out.join("empty.facts");
    std::fs::write(&empty_facts, "").unwrap();

    use decaf_hotspot::vm::{Vm, VmConfig};
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    config.options.push("-Ddecaf.spike.facts=1".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference the test makes is released before detaching.
    let mut env = unsafe { attachment.raw_env() };
    let vm_ref = &vm;

    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        crate::mixin::register(env)?;

        // M23 probe: confirm Vm::attach() reattaches without a name ("Thread-N") before open.
        let pre_session_name = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "currentThreadName",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let pre_session_name: String = env
            .get_string(&JString::from(pre_session_name))
            .unwrap()
            .into();
        assert!(
            pre_session_name.starts_with("Thread-"),
            "expected Vm::attach() unnamed Thread-N before session open, got: {pre_session_name:?}"
        );

        let state = State::try_new(StdHost::with_counted_history(), Facts::default())?;
        // m1/m4 (Stage 0 follow-up review): a Java exception the caller left pending at session
        // open neither skips the bind (the "main" check below) nor is lost: it is still pending,
        // the same object, after install.
        env.throw_new("java/lang/IllegalStateException", "m1-pending")
            .map_err(|e| e.to_string())?;
        let original = env.exception_occurred().map_err(|e| e.to_string())?;
        let session = install(state);
        let pending = env.exception_occurred().map_err(|e| e.to_string())?;
        env.exception_clear().map_err(|e| e.to_string())?;
        assert!(
            !pending.is_null(),
            "install must rethrow the caller's pending exception"
        );
        assert!(env.is_same_object(&original, &pending).unwrap());
        let pending_message = env
            .call_method(&pending, "getMessage", "()Ljava/lang/String;", &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let pending_message: String = env
            .get_string(&JString::from(pending_message))
            .unwrap()
            .into();
        assert_eq!(pending_message, "m1-pending", "the caller's own exception");
        // Every registered JNI callback, including logging before worker binding,
        // participates in the destroy drain.
        let guarded = crate::native::boundary(env, false, |_| {
            crate::vm::wait_in_flight_worker_natives(std::time::Duration::ZERO, 0).is_err()
        });
        assert!(guarded);

        // M23: immediately at session open the dispatch thread is named "main". A rewritten
        // mod's read counts until the side is SERVER (B1/M1), then is exact with 0 counts.
        let active_name = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "currentThreadName",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let active_name: String = env.get_string(&JString::from(active_name)).unwrap().into();
        assert_eq!(
            active_name, "main",
            "dispatch thread must be named \"main\" during active session, got: {active_name:?}"
        );
        let counts_before_name_probe = with(|s| s.unknown_count());
        let name_jar_j = env.new_string(name_probe_jar.to_string_lossy()).unwrap();
        let name_facts_j = env.new_string(empty_facts.to_string_lossy()).unwrap();
        let phases = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "modPhaseThreadNames",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[
                    JValue::Object(&JObject::from(name_jar_j)),
                    JValue::Object(&JObject::from(name_facts_j)),
                ],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let phases_str: String = env.get_string(&JString::from(phases)).unwrap().into();
        assert_eq!(
            phases_str, "unset=counted,client=counted,call1=main,call2=main,call3=main,call4=main",
            "dispatch getName(): counted with no side and on a client, \"main\" on a server: {phases_str}"
        );
        assert_eq!(
            with(|s| s.unknown_count()),
            counts_before_name_probe + 2,
            "exactly the unset and client getName() reads count; the server-role reads are exact"
        );

        // 1. Counted.total() from an un-admitted thread must be a counted Refused, never InternalError.
        let (outside_before, refusals_before) =
            with(|s| (outside_context_refusals(), s.refusals.len()));
        let off = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "countedTotalOffThread",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let off_str: String = env.get_string(&JString::from(off)).unwrap().into();
        assert!(
            off_str.starts_with("decaf.rt.Refused:")
                && off_str.contains("no active bridge context on this thread"),
            "Counted.total() off-thread must throw counted Refused, got: {off_str}"
        );
        with(|s| {
            assert_eq!(
                outside_context_refusals(),
                outside_before + 1,
                "Counted.total() off-thread must increment ledger outside_context_refusals once"
            );
            assert_eq!(
                s.refusals.len(),
                refusals_before,
                "Counted.total() off-thread must not double-count into state.refusals"
            );
        });

        // 2. Per-thread Counted.total() isolation: a counted call on admitted thread B must NOT
        // mutate thread A's Counted.total().
        let a_before = env
            .call_static_method("decaf/rt/Stage0Probe", "readCountedTotal", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|_| crate::java_error(env))?;
        // Thread A already holds the name probe's two counted getName() reads (above); B must
        // add nothing to that, and A's own counted call exactly one.
        assert_eq!(
            a_before, 2,
            "thread A starts with the name probe's two counted reads"
        );

        let b_total = std::thread::scope(|threads| {
            threads
                .spawn(|| {
                    with_thread(|| {
                        let mut worker = vm_ref.attach().unwrap();
                        // SAFETY: references dropped before detach.
                        let mut wenv = unsafe { worker.raw_env() };
                        let name = wenv.new_string("sleep").unwrap();
                        wenv.call_static_method(
                            "decaf/rt/Stage0Probe",
                            "countOneOnCurrentThread",
                            "(Ljava/lang/String;)V",
                            &[JValue::Object(&JObject::from(name))],
                        )
                        .unwrap();
                        let total = wenv
                            .call_static_method(
                                "decaf/rt/Stage0Probe",
                                "readCountedTotal",
                                "()J",
                                &[],
                            )
                            .and_then(|v| v.j())
                            .unwrap();
                        worker.detach().unwrap();
                        total
                    })
                })
                .join()
                .unwrap()
        });
        assert_eq!(b_total, 1, "thread B should see its own 1 counted call");

        let a_after_b = env
            .call_static_method("decaf/rt/Stage0Probe", "readCountedTotal", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|_| crate::java_error(env))?;
        assert_eq!(
            a_after_b, a_before,
            "thread B's counted call must not mutate thread A's Counted.total()"
        );

        let yname = env.new_string("yield").unwrap();
        env.call_static_method(
            "decaf/rt/Stage0Probe",
            "countOneOnCurrentThread",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&JObject::from(yname))],
        )
        .map_err(|_| crate::java_error(env))?;
        let a_after_own = env
            .call_static_method("decaf/rt/Stage0Probe", "readCountedTotal", "()J", &[])
            .and_then(|v| v.j())
            .map_err(|_| crate::java_error(env))?;
        assert_eq!(
            a_after_own,
            a_before + 1,
            "thread A should see only its own 1 counted call (not thread B's)"
        );

        // 3. Per-thread refusal windows: thread B's refusals do not trip thread A's stageGuard.
        let win = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "perThreadRefusalWindows",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let win_str: String = env.get_string(&JString::from(win)).unwrap().into();
        // before=2: the name probe's two counted getName() reads refused on this thread (a
        // counted String has no placeholder); B's refusal adds none, A's own exactly one.
        assert_eq!(
            win_str,
            "ok:before=2,afterOwn=3,atOwn=thread-a-own,guard=sandbox refusal: thread-a-own",
            "per-thread refusal windows failed: {win_str}"
        );

        // 4. Bridge off-thread gate: refuses without mutating Bridge.IDS/OBJECTS/FREE.
        let outside_before_bridge = outside_context_refusals();
        let gate = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "bridgeOffThreadGate",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let gate_str: String = env.get_string(&JString::from(gate)).unwrap().into();
        assert!(
            gate_str.starts_with("entries=0->0|"),
            "off-thread Bridge calls must not leak handle-table entries: {gate_str}"
        );
        assert_eq!(
            gate_str
                .matches("decaf.rt.Refused:no active bridge context on this thread;")
                .count(),
            3,
            "all 3 off-thread Bridge calls must refuse cleanly: {gate_str}"
        );
        assert_eq!(
            outside_context_refusals(),
            outside_before_bridge + 3,
            "all 3 off-thread Bridge calls must increment outside_context_refusals"
        );

        // 5 (S0-m2). Foreign-thread refused console write must leave zero buffered bytes for the
        // dispatch thread's subsequent write.
        let _ = with(|s| s.host().take_stdout());
        let console_refuse = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "consoleRefusalLeavesNoBuffer",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let console_refuse_str: String = env
            .get_string(&JString::from(console_refuse))
            .unwrap()
            .into();
        assert!(
            console_refuse_str.starts_with("decaf.rt.Refused:")
                && console_refuse_str.contains("no active bridge context on this thread"),
            "foreign console write must throw counted Refused, got: {console_refuse_str}"
        );
        let captured_stdout = with(|s| s.host().take_stdout());
        assert_eq!(
            captured_stdout, "ok-from-dispatch\n",
            "refused foreign console write leaked into dispatch stdout: {captured_stdout:?}"
        );

        env.call_static_method("decaf/rt/Stage0Probe", "consoleFileStream", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        assert_eq!(
            with(|s| s.host().take_stdout()),
            "printed \u{e9}\nbytes!err"
        );
        env.call_static_method("decaf/rt/Stage0Probe", "consoleClosed", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        assert_eq!(with(|s| s.host().take_stdout()), "err,out");

        // 6a. High-contention 8-thread ModClassLoader atomic counter hammer (1.6M bumps each).
        let facts_j_atomics = env.new_string(empty_facts.to_string_lossy()).unwrap();
        let atomics = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "modClassLoaderAtomicCounters",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&JObject::from(facts_j_atomics))],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let atomics_str: String = env.get_string(&JString::from(atomics)).unwrap().into();
        assert_eq!(
            atomics_str, "hits=1600000,transformed=1600000,nanos=4800000",
            "8-thread ModClassLoader atomic counter hammer lost updates: {atomics_str}"
        );

        // 6b. 8-thread concurrent ModClassLoader stress test (cold & warm RewriteCache + shared consoles).
        let jar_j = env.new_string(stress_jar.to_string_lossy()).unwrap();
        let facts_j2 = env.new_string(empty_facts.to_string_lossy()).unwrap();
        let cache_j = env.new_string(cache_dir.to_string_lossy()).unwrap();
        let stress = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "modClassLoaderStress",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)Ljava/lang/String;",
                &[
                    JValue::Object(&JObject::from(jar_j)),
                    JValue::Object(&JObject::from(facts_j2)),
                    JValue::Object(&JObject::from(cache_j)),
                    JValue::Int(stress_count as i32),
                ],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let stress_str: String = env.get_string(&JString::from(stress)).unwrap().into();
        // Each class runs transform(raw, url) and then loadClass() (whose findClass hits the
        // in-memory RewriteCache entry populated by transform): cold sees 64 transforms + 64 hits;
        // warm sees 128 hits + 0 transforms, with byte-identical rewritten output.
        assert_eq!(
            stress_str,
            format!(
                "coldHits={stress_count},coldTransformed={stress_count},coldNanosPositive=true,warmHits={},warmTransformed=0",
                stress_count * 2
            ),
            "8-thread ModClassLoader stress test failed: {stress_str}"
        );

        // The launch-argument helper rechecks bridge admission even on an
        // inline task, and again for the same object after installation ends.
        let argument_admission = |env: &mut jni::JNIEnv| -> Result<String, String> {
            let result = env
                .call_static_method(
                    "decaf/rt/Stage0Probe",
                    "argumentAdmission",
                    "()Ljava/lang/String;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let result = JString::from(result);
            let message: String = env.get_string(&result).map_err(|e| e.to_string())?.into();
            Ok(message)
        };
        let sid = super::active_session_id();
        assert!(super::enter_task_window(
            sid,
            81,
            vec!["argument-probe".into()],
            "load".into(),
            "main".into()
        ));
        let outcome = argument_admission(env);
        super::exit_task_window(sid, 81).unwrap();
        assert_eq!(outcome?, "bridge call from mod thread");

        // 7 (S0-m5 + M23). Pollute dispatch-thread ambient state at the end of Session 1, close
        // Session 1 (asserting M23 restores the thread's actual previous name, not "decaf-jvm"),
        // then test a custom caller thread name across Session 2 open/close, and assert
        // Driver.open resets interrupt flag, priority, UEH, and name to "main".
        env.call_static_method("decaf/rt/Stage0Probe", "polluteDispatchThread", "()V", &[])
            .map_err(|_| crate::java_error(env))?;
        env.throw(&original).map_err(|e| e.to_string())?;
        drop(session);
        let restored = env.exception_occurred().map_err(|e| e.to_string())?;
        env.exception_clear().map_err(|e| e.to_string())?;
        assert!(env.is_same_object(&original, &restored).unwrap());
        assert_eq!(argument_admission(env)?, "no active bridge context");

        let restored_after_s1 = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "currentThreadName",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let restored_after_s1: String = env
            .get_string(&JString::from(restored_after_s1))
            .unwrap()
            .into();
        assert_eq!(
            restored_after_s1, pre_session_name,
            "closing Session 1 must restore actual previous thread name {pre_session_name:?}, got {restored_after_s1:?}"
        );

        let custom_name = env.new_string("caller-owned-thread").unwrap();
        env.call_static_method(
            "decaf/rt/Stage0Probe",
            "setCurrentThreadName",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&JObject::from(custom_name))],
        )
        .map_err(|_| crate::java_error(env))?;

        let state2 = State::try_new(StdHost::with_counted_history(), Facts::default())?;
        let session2 = install(state2);
        let facts_j = env.new_string(empty_facts.to_string_lossy()).unwrap();
        let reset = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "openAndInspectDispatchThread",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&JObject::from(facts_j))],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let reset_str: String = env.get_string(&JString::from(reset)).unwrap().into();
        assert_eq!(
            reset_str, "interrupted=false,prio=5,uehIsGroup=true",
            "Driver.open must reset interrupt flag, priority, and UEH across sessions: {reset_str}"
        );
        let s2_name = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "currentThreadName",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let s2_name: String = env.get_string(&JString::from(s2_name)).unwrap().into();
        assert_eq!(
            s2_name, "main",
            "Session 2 must set dispatch name to \"main\""
        );

        // A Java callback under STATE can construct Refused directly or trigger a
        // native rejection. Both log through JNI. Bound a self-deadlock in this child.
        let (done, wait) = std::sync::mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            if matches!(
                wait.recv_timeout(std::time::Duration::from_secs(10)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                eprintln!("nested refusal logging blocked on bridge state");
                std::process::exit(1);
            }
        });
        let dispatch = super::ExecContextId::Thread(0);
        let before = super::reentrant_refusals();
        let (raised, refused, window) = with(|s| {
            let lengths = (
                s.raised.len(),
                s.refusals.len(),
                s.context_refusal_count(dispatch),
            );
            env.call_static_method("decaf/rt/Stage0Probe", "nestedRefusals", "()V", &[])
                .unwrap();
            lengths
        });
        let uncaught = super::access(|_| {
            env.call_static_method("decaf/rt/Stage0Probe", "uncaughtRefusal", "()V", &[])?;
            Ok(())
        });
        assert!(matches!(uncaught, Err(super::Fail::Jni)));
        assert_eq!(crate::java_error(env), "decaf.rt.Refused: nested uncaught");
        let expected = [
            "nested ordinary",
            "nested placeholder",
            "reentrant bridge call",
            "nested uncaught",
        ];
        with(|s| {
            assert_eq!(&s.raised[raised..], expected);
            assert_eq!(
                &s.refusals[refused..],
                ["nested ordinary", "nested uncaught"]
            );
            assert_eq!(s.context_refusal_count(dispatch), window + expected.len());
            for (i, text) in expected.iter().enumerate() {
                assert_eq!(
                    s.context_refusal_at(dispatch, window + i).as_deref(),
                    Some(*text)
                );
            }
        });
        assert_eq!(super::reentrant_refusals(), before + 1);

        // Stage 1: the task can finish before the borrow ends. Its window must
        // already contain the Java diagnostics; subsequent ones belong to the worker.
        let sid = super::active_session_id();
        std::thread::scope(|threads| {
            threads
                .spawn(|| {
                    let mut worker = vm_ref.attach().unwrap();
                    // SAFETY: worker-local references expire before detach.
                    let mut wenv = unsafe { worker.raw_env() };
                    assert!(super::bind_worker(
                        sid,
                        71,
                        vec!["worker".into()],
                        "init".into(),
                        "pool".into()
                    ));
                    assert!(super::enter_task_window(
                        sid,
                        72,
                        vec!["task".into()],
                        "load".into(),
                        "pool".into()
                    ));
                    let outcome = super::access_context(|_| {
                        wenv.call_static_method(
                            "decaf/rt/Stage0Probe",
                            "nestedRefusals",
                            "()V",
                            &[],
                        )?;
                        let outcome = super::exit_task_window(sid, 72).unwrap();
                        super::log_refusal("worker only".into());
                        Ok(outcome)
                    })
                    .unwrap();
                    assert_eq!(outcome.0, 0);
                    assert_eq!(outcome.1, &expected[..3]);
                    assert!(matches!(
                        super::check_thread(),
                        Err(super::Fail::OffThreadBridge)
                    ));
                    worker.detach().unwrap();
                })
                .join()
                .unwrap();
        });
        done.send(()).unwrap();
        watchdog.join().unwrap();
        assert_eq!(
            super::read_thread_outcome(sid, 71).unwrap(),
            (0, vec!["worker only".to_owned()])
        );
        let raised_after_nested = with(|s| {
            assert_eq!(
                &s.raised[raised + expected.len()..],
                [
                    "nested ordinary",
                    "nested placeholder",
                    "reentrant bridge call",
                    "worker only"
                ]
            );
            assert_eq!(
                &s.refusals[refused + 2..],
                ["nested ordinary", "worker only"]
            );
            assert_eq!(s.context_refusal_count(dispatch), window + expected.len());
            assert_eq!(s.context_refusal_count(super::ExecContextId::Task(72)), 0);
            let ledger = s.ledger.lock().unwrap();
            assert_eq!(ledger.reentrant_refusals, before + 2);
            let events = &ledger.off_thread_refusals;
            // Include the caught placeholder as a stage failure, keeping
            // the two ordinary host refusals asserted above unchanged.
            assert_eq!(events.len(), 4);
            for (ev, (owner, stage, reason)) in events.iter().zip([
                ("task", "load", "nested ordinary"),
                ("task", "load", "nested placeholder"),
                ("task", "load", "reentrant bridge call"),
                ("worker", "init", "worker only"),
            ]) {
                assert_eq!(ev.mod_ids, [owner]);
                assert_eq!(ev.stage, stage);
                assert_eq!(ev.thread_name, "pool");
                assert_eq!(ev.reason, reason);
                assert!(!ev.post_close);
            }
            s.raised.len()
        });

        // 8 (S0-M1). Simulate ensure_models_bound failing after taking backend.session (leaving
        // backend.session == None) and assert Counted.total(), Boundary.refusalCount(), and
        // subsequent counted calls throw counted decaf.rt.Refused, never java.lang.InternalError.
        {
            let mut guard = super::STATE.lock();
            let s = guard.as_mut().as_mut().expect("active Session 2");
            s.backend.session = None;
        }
        let lost = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "lostSessionCalls",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let lost_str: String = env.get_string(&JString::from(lost)).unwrap().into();
        assert!(
            !lost_str.contains("InternalError"),
            "lost model session must never throw uncounted InternalError, got: {lost_str}"
        );
        assert!(
            lost_str.contains("counted=decaf.rt.Refused:")
                && lost_str.contains("refusals=decaf.rt.Refused:")
                && lost_str.contains("count=decaf.rt.Refused:"),
            "lost model session must throw counted Refused on all three calls, got: {lost_str}"
        );
        {
            let guard = super::STATE.lock();
            let s = guard.as_ref().as_ref().expect("active Session 2");
            assert!(
                s.poisoned().is_some(),
                "lost model session must poison the session"
            );
            // m5 (Stage 0 follow-up review): refused up front under its own reason, not as a
            // panic inside the guard (which poisoned with the panic's payload instead).
            assert!(
                s.poisoned()
                    .is_some_and(|why| why.contains("model session lost")),
                "m5: a lost model session refuses under MODEL_SESSION_LOST, got {:?}",
                s.poisoned()
            );
            assert!(
                s.poison_count() >= 3,
                "each refused call after lost session must be counted, got {}",
                s.poison_count()
            );
            assert!(
                s.raised.len() > raised_after_nested,
                "Refused.<init> logRefusal must still record raised refusals after lost session"
            );
        }

        let closed = super::close_with_host(|_| panic!("cannot read an absent model session"));
        assert!(closed.err().unwrap().contains("model session lost"));
        drop(session2);

        let restored_after_s2 = env
            .call_static_method(
                "decaf/rt/Stage0Probe",
                "currentThreadName",
                "()Ljava/lang/String;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))?;
        let restored_after_s2: String = env
            .get_string(&JString::from(restored_after_s2))
            .unwrap()
            .into();
        assert_eq!(
            restored_after_s2, "caller-owned-thread",
            "closing Session 2 must restore actual previous thread name \"caller-owned-thread\", got {restored_after_s2:?}"
        );
        Ok(())
    });
    assert!(result.is_ok(), "{result:?}");
    attachment.detach().unwrap();
    // SAFETY: all JNI references released and worker threads joined.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
}
