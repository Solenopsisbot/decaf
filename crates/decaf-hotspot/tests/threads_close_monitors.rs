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
    static boolean heldDispatch, expired;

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

    static Runnable queued;
    static CompletableFuture<Integer> pending;
    static ModThreads.TrackedTask tracked;
    static int calls;
    static volatile boolean counted;

    static ThreadPoolExecutor admissionPool;
    static Thread idleWorker;

    public static void embedded(String mode) throws Exception {
        if (mode.equals("admission")) {
            // Built during entrypoints, never used: quiescent at the boundary, nothing counted.
            ModThreads.pushDispatchOrigin("pool-owner", "main");
            try {
                admissionPool = ModThreads.newSupervisedPoolForTest(1, 1, 1, TimeUnit.SECONDS,
                        null, null, null, "pool/Main");
            } finally { ModThreads.popDispatchOrigin(); }
            return;
        }
        if (mode.equals("idle")) {
            // A default-factory pool whose task was joined and which is never shut down: its
            // idle core worker is non-daemon, so the real JVM would wait for it at exit.
            ModThreads.pushDispatchOrigin("idle-owner", "main");
            try {
                var pool = ModThreads.newSupervisedPoolForTest(1, 1, 1, TimeUnit.DAYS,
                        null, null, null, "pool/Main");
                idleWorker = ModThreads.getForTest(
                        ModThreads.submitForTest(pool, Thread::currentThread, "task/Main"));
            } finally { ModThreads.popDispatchOrigin(); }
            return;
        }
        if (mode.equals("ticker") || mode.equals("nondaemon")) {
            ticker(mode.equals("ticker"));
            return;
        }
        if (mode.equals("close") || mode.equals("drop") || mode.equals("expired")) {
            expired = mode.equals("expired");
            setup("dispatch");
            return;
        }
        if (mode.equals("clean")) {
            setup("clean");
            return;
        }
        ModThreads.pushDispatchOrigin(java.util.List.of("a", "b"), "main");
        try {
            if (mode.equals("late")) {
                holder = ModThreads.startForTest(() -> {
                    waitForClose();
                    ModThreads.isDaemon(new Thread());
                    counted = true;
                }, "late", "raw/Main");
                if (!held.await(2, TimeUnit.SECONDS)) throw new AssertionError("late worker not ready");
                return;
            }
            var early = ModThreads.supplyAsyncForTest(() -> ++calls, r -> queued = r, "task/Main");
            queued.run();
            if (ModThreads.cfJoinForTest(early) != 1) throw new AssertionError("open task did not run");
            pending = ModThreads.supplyAsyncForTest(() -> ++calls, r -> queued = r, "task/Main");
            var lookup = ModThreads.class.getDeclaredMethod("lookupFutureTask", Object.class);
            lookup.setAccessible(true);
            tracked = (ModThreads.TrackedTask) lookup.invoke(null, pending);
            if (tracked == null || pending.isDone()) throw new AssertionError("expected deferred task");
        } finally { ModThreads.popDispatchOrigin(); }
    }

    static volatile boolean tickerInterrupted, rawInterrupted;
    static volatile int ticks;
    static Thread rawTicker;

    // DhLogger.runTickerLoop's shape (integration-1220/dh-logger): sleep, catch Exception,
    // which includes InterruptedException, and loop. No interrupt can end it.
    static void tickerLoop(boolean raw) {
        while (true) {
            try {
                Thread.sleep(10);
                ticks++;
            } catch (Exception e) {
                if (raw) rawInterrupted = true;
                else tickerInterrupted = true;
            }
        }
    }

    static void ticker(boolean daemon) {
        ThreadFactory factory = r -> {
            Thread t = new Thread(r, "ticker-worker");
            t.setDaemon(daemon);
            return t;
        };
        ModThreads.pushDispatchOrigin("ticker-owner", "main");
        try {
            var pool = ModThreads.newSupervisedPoolForTest(1, 1, 1, TimeUnit.DAYS, null, factory, null, "pool/Main");
            ModThreads.execute(pool, () -> tickerLoop(false));
        } finally { ModThreads.popDispatchOrigin(); }
        if (daemon) return;
        ModThreads.pushDispatchOrigin("raw-owner", "main");
        try {
            rawTicker = ModThreads.startForTest(() -> tickerLoop(true), "raw-ticker", "raw/Main");
        } finally { ModThreads.popDispatchOrigin(); }
    }

    public static boolean ticking() throws InterruptedException {
        int before = ticks;
        Thread.sleep(200);
        return ticks > before;
    }

    public static String tickerState() {
        return "interrupted=" + tickerInterrupted + " raw=" + rawInterrupted
                + " rawAlive=" + (rawTicker != null && rawTicker.isAlive());
    }

    public static void publishLate() throws InterruptedException {
        release.countDown();
        if (!holder.join(java.time.Duration.ofSeconds(2)) || watchdog || !counted) {
            throw new AssertionError("late count did not return normally");
        }
    }

    public static void runDeferred() {
        queued.run();
        if (calls != 1) throw new AssertionError("sealed supplier executed: " + calls);
        try {
            pending.join();
            throw new AssertionError("sealed task completed normally");
        } catch (CompletionException e) {
            if (!(e.getCause() instanceof IllegalStateException)
                    || !"unadmitted task window".equals(e.getCause().getMessage())) throw e;
        }
        if (ModThreads.inTaskWindow() || tracked.outcome.get() != null
                || tracked.completedObserved.get() || !tracked.observedBy.isEmpty()
                || tracked.epilogueDone.getCount() != 0) throw new AssertionError("leaked task or observation");
    }

    public static void direct() {
        Boundary.count("java/lang/Thread", "getId", "()J");
    }

    // Review P1-1 (rev-w1220-p0p7's probe shape): what a listener sees when it starts a
    // thread, builds a pool, submits to a pool built before the boundary, or first uses the
    // common pool, on the dispatch thread while the session serves. Real Java accepts every
    // one; Decaf must refuse it with a counted Refused, never an uncounted
    // RejectedExecutionException. Answers what came back, how many refusals this dispatch
    // context recorded, and how many mod-thread cap slots the call kept (review P3-4).
    public static String admissionAfterBoundary(String op) {
        int caps = ModThreads.modRequestedStartsForTest();
        int before = Boundary.refusalCount();
        String answer;
        ModThreads.pushDispatchOrigin("late-owner", "main");
        try {
            switch (op) {
                case "start" -> ModThreads.startForTest(() -> {}, "after-boundary", "raw/Main");
                case "pool" -> ModThreads.newSupervisedPoolForTest(1, 1, 1, TimeUnit.SECONDS,
                        null, null, null, "pool/Main");
                case "submit" -> ModThreads.submitForTest(admissionPool, () -> 1, "task/Main");
                case "common" -> ModThreads.supplyAsyncForTest(() -> 1, null, "task/Main");
                default -> throw new AssertionError(op);
            }
            answer = "accepted";
        } catch (RejectedExecutionException e) {
            answer = "REE(" + e.getMessage() + ")";
        } catch (Refused r) {
            answer = "Refused";
        } finally { ModThreads.popDispatchOrigin(); }
        return answer + " refused=" + (Boundary.refusalCount() - before)
                + " caps=" + (ModThreads.modRequestedStartsForTest() - caps);
    }

    public static boolean retired() {
        return Thread.getAllStackTraces().keySet().stream()
                .noneMatch(t -> t.getName().equals("decaf-handle-reaper"));
    }

    public static boolean releaseAndCheck() throws Exception {
        Thread restore = null;
        if (heldDispatch) {
            for (Thread t : Thread.getAllStackTraces().keySet()) {
                if (t.getName().equals("decaf-restore-name")) restore = t;
            }
            if ((restore == null) != expired) throw new AssertionError("unexpected restoration state");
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
    static volatile boolean race, watchdog;
    static final CountDownLatch queryDone = new CountDownLatch(1), secondQuery = new CountDownLatch(1);
    static ThreadPoolExecutor retiring;
    static WeakReference<Thread> candidate;

    static void beforeCount() {
        if (race) pause();
    }

    static void retire(Thread t) {
        if (retiring == null) return;
        retiring.shutdown();
        try {
            if (!t.join(java.time.Duration.ofSeconds(2))) throw new AssertionError("setup: failed to retire");
        } catch (InterruptedException e) { throw new AssertionError(e); }
    }

    static boolean coldCorrect;
    static ThreadPoolExecutor teardownPool;
    static volatile boolean interrupted;

    static void cold(String mode) throws Exception {
        boolean poll = mode.endsWith("poll"), foreign = mode.startsWith("foreign-");
        boolean inherit = mode.equals("cold-inherit");
        var ready = new CountDownLatch(1);
        var sampled = new CountDownLatch(1);
        var failure = new AtomicReference<Throwable>();
        var sample = new AtomicReference<String>();
        ModThreads.pushDispatchOrigin("source", "main");
        Future<Integer> a;
        try {
            var source = ModThreads.newSupervisedPoolForTest(1, 1, 20, TimeUnit.SECONDS,
                    null, null, null, "source/Main");
            a = ModThreads.submitForTest(source, () -> {
                if (!poll && !inherit) new Refused("source-refusal");
                ready.countDown();
                if (poll && !release.await(5, TimeUnit.SECONDS)) throw new AssertionError("source timed out");
                return 42;
            }, "source/Main");
            source.shutdown();
            if (!ready.await(2, TimeUnit.SECONDS) || (!poll && !source.awaitTermination(2, TimeUnit.SECONDS)))
                throw new AssertionError("setup: source not ready");
        } finally { ModThreads.popDispatchOrigin(); }
        // Only dispatch has observed A. A fresh worker's first submission
        // must not pass that observation on to a child.
        if (inherit && ModThreads.getForTest(a) != 42) throw new AssertionError("setup: source answer");
        var child = inherit ? ModThreads.newSupervisedPoolForTest(1, 1, 20, TimeUnit.SECONDS,
                null, null, null, "child/Main") : null;
        Runnable first = () -> {
            try {
                // No window or count reads until after the first operation.
                if (foreign) {
                    if (poll) ModThreads.isDoneForTest(a);
                    else ModThreads.getForTest(a);
                    sample.set("unexpected return");
                } else if (poll) {
                    boolean one = ModThreads.isDoneForTest(a);
                    boolean two = ModThreads.isDoneForTest(a);
                    sample.set(one + "/" + two + "/" + decaf.rt.mixin.Counted.total());
                } else if (inherit) {
                    var f = ModThreads.submitForTest(child, () -> {
                        if (!ModThreads.isDoneForTest(a)) throw new AssertionError("source pending");
                        return decaf.rt.mixin.Counted.total();
                    }, "child/Main");
                    sample.set("child/" + ModThreads.getForTest(f));
                } else {
                    int value = ModThreads.getForTest(a);
                    int n = Boundary.refusalCount();
                    sample.set(value + "/" + n + "/" + (n == 0 ? "-" : Boundary.refusalAt(0)));
                }
            } catch (Refused denied) {
                if (foreign) sample.set("denied");
                else failure.set(denied);
            } catch (Throwable e) { failure.set(e); }
            finally { sampled.countDown(); }
        };
        ThreadPoolExecutor pool = null;
        Future<Integer> b = null;
        if (foreign) {
            raw = new Thread(first);
            raw.start();
        } else {
            pool = ModThreads.newSupervisedPoolForTest(1, 1, 20, TimeUnit.SECONDS, null, r -> {
                raw = new Thread(() -> { first.run(); r.run(); });
                return raw;
            }, null, "pool/Main");
            b = ModThreads.submitForTest(pool, () -> 7, "task/Main");
        }
        if (!sampled.await(3, TimeUnit.SECONDS)) throw new AssertionError("setup: no sample");
        int prior = Boundary.refusalCount();
        long before = decaf.rt.mixin.Counted.total();
        if (poll && ModThreads.isDoneForTest(a)) throw new AssertionError("setup: source already done");
        long delta = decaf.rt.mixin.Counted.total() - before;
        release.countDown();
        if (ModThreads.getForTest(a) != 42) throw new AssertionError("source answer");
        int after = Boundary.refusalCount();
        if (b != null && ModThreads.getForTest(b) != 7) throw new AssertionError("second answer");
        if (pool != null) pool.shutdown();
        if (child != null) child.shutdown();
        if (!raw.join(java.time.Duration.ofSeconds(2))) throw new AssertionError("worker live");
        if (failure.get() != null) throw new AssertionError(failure.get());
        String coldResult = sample.get() + " dispatch=" + prior + "/" + delta + "/" + after;
        System.err.println(mode + " first=" + coldResult);
        String expected = foreign ? "denied" : poll ? "false/false/1" : inherit ? "child/1" : "42/1/source-refusal";
        coldCorrect = coldResult.equals(expected + " dispatch=0/" + (poll ? 1 : 0) + "/" + (poll || inherit ? 0 : 1))
                && (after == 0 || Boundary.refusalAt(0).equals("source-refusal"));
    }

    static void productionTeardown() throws Exception {
        teardownPool = ModThreads.newSupervisedPoolForTest(1, 1, 20, TimeUnit.SECONDS,
                null, null, null, "pool/Main");
        if (!teardownPool.prestartCoreThread()) throw new AssertionError("setup: no worker");
        raw = ModThreads.startForTest(() -> {
            held.countDown();
            try { ran = release.await(5, TimeUnit.SECONDS); }
            catch (InterruptedException e) { interrupted = true; }
        }, "raw-survivor", "pool/Main");
        if (!held.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: raw not ready");
    }

    public static boolean verifyTeardown() throws Exception {
        boolean live = raw.isAlive();
        release.countDown();
        boolean joined = raw.join(java.time.Duration.ofSeconds(2));
        System.err.println("production teardown pool terminated=" + teardownPool.isTerminated()
                + " raw live=" + live + " interrupted=" + interrupted + " released=" + ran);
        return teardownPool.isTerminated() && live && joined && ran && !interrupted;
    }

    static void reject(String mode) throws Exception {
        boolean caller = mode.startsWith("caller-"), queued = mode.startsWith("drain-");
        var made = new CountDownLatch(1);
        var closed = new CountDownLatch(1);
        var drained = new AtomicReference<Runnable>();
        var pool = ModThreads.newSupervisedPoolForTest(queued ? 0 : 1, 1, 10, TimeUnit.SECONDS, null, r -> {
            Thread t = new Thread(r);
            candidate = new WeakReference<>(t);
            if (mode.endsWith("-held")) raw = t;
            made.countDown();
            try {
                if (!closed.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: shutdown missed");
            } catch (InterruptedException e) { throw new AssertionError(e); }
            return t;
        }, caller ? new ThreadPoolExecutor.CallerRunsPolicy() : null, "pool/Main");
        Thread closer = ModThreads.startForTest(() -> {
            try {
                if (!made.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: factory not reached");
                if (queued) {
                    var removed = pool.shutdownNow();
                    if (removed.size() == 1) drained.set(removed.getFirst());
                } else pool.shutdown();
            } catch (InterruptedException e) { throw new AssertionError(e); }
            finally { closed.countDown(); }
        }, "closer", "pool/Main");
        Future<Integer> pending = null;
        ModThreads.pushDispatchOrigin("submitter", "main");
        try {
            pending = ModThreads.submitForTest(pool, () -> { ran = true; return 42; }, "task/Main");
            if (!caller && !queued) throw new AssertionError("setup: expected rejection");
        } catch (RejectedExecutionException rejected) {
            if (caller || queued) throw new AssertionError("setup: expected normal return", rejected);
        } finally { ModThreads.popDispatchOrigin(); }
        ModThreads.joinForTest(closer);
        if (pending != null) {
            if (pending.isDone() || (queued && pending != drained.get()) || !pending.cancel(false))
                throw new AssertionError("setup: expected pending future");
            if (!mode.endsWith("-unobserved")) {
                try { ModThreads.getForTest(pending); throw new AssertionError("setup: expected cancellation"); }
                catch (CancellationException expected) {}
            }
        }
        if (ran || !pool.getQueue().isEmpty() || !pool.isTerminated()
                || (raw != null && raw.getState() != Thread.State.NEW)) throw new AssertionError("setup: active pool");
        System.err.println(mode + " returned=" + (pending != null) + " drained=" + (drained.get() != null)
                + " body=" + ran + " terminated=" + pool.isTerminated());
    }

    static WeakReference<Thread> rejectedAfterStart() throws Exception {
        // A broken factory returns a live foreign thread as shutdown wins.
        // It must not gain the pool identity. Rejection and collection must
        // not turn this worker without an exit marker into a clean exit.
        var pool = new AtomicReference<ThreadPoolExecutor>();
        ThreadFactory factory = command -> {
            Thread t = new Thread(() -> {
                pause();
                try { Boundary.refusalCount(); }
                catch (Refused expected) { ran = true; }
            });
            candidate = new WeakReference<>(t);
            t.start();
            try {
                if (!held.await(2, TimeUnit.SECONDS)) throw new AssertionError("setup: worker not running");
            } catch (InterruptedException e) { throw new AssertionError(e); }
            pool.get().shutdown();
            return t;
        };
        pool.set(ModThreads.newSupervisedPoolForTest(1, 1, 10, TimeUnit.SECONDS, null, factory, null, "pool/Main"));
        try {
            ModThreads.submitForTest(pool.get(), () -> 42, "task/Main");
            throw new AssertionError("setup: expected rejection");
        } catch (RejectedExecutionException expected) {
            Thread t = candidate.get();
            release.countDown();
            if (t == null || !t.join(java.time.Duration.ofSeconds(2)) || !pool.get().isTerminated())
                throw new AssertionError("setup: missing terminated worker");
        }
        return candidate;
    }

    static void checkQueue(String mode) {
        Thread dispatch = Thread.currentThread();
        for (int i=0; i<(mode.equals("query-held") ? 2 : 1); i++) {
            boolean second = i == 1;
            var q = new LinkedBlockingQueue<Runnable>() {
                @Override public boolean isEmpty() {
                    if (Thread.currentThread() == dispatch) throw new AssertionError("query on dispatch");
                    if (second) { secondQuery.countDown(); return true; }
                    if (mode.equals("query-throw")) {
                        queueChecked = true;
                        queryDone.countDown();
                        throw new IllegalStateException("queue query");
                    }
                    synchronized (Thread.currentThread()) {
                        queueChecked = true;
                        try { watchdog = !release.await(3, TimeUnit.SECONDS); }
                        catch (InterruptedException e) { throw new AssertionError(e); }
                        finally { queryDone.countDown(); }
                    }
                    return true;
                }
            };
            ModThreads.newSupervisedPoolForTest(0, 1, 20, TimeUnit.SECONDS, q, null, null, "pool/Main");
        }
    }

    static boolean releaseQueue() throws Exception {
        release.countDown();
        boolean done = queryDone.await(1, TimeUnit.SECONDS);
        boolean second = secondQuery.await(100, TimeUnit.MILLISECONDS);
        System.err.println("queue checked=" + queueChecked + " done=" + done
                + " watchdog=" + watchdog + " second=" + second);
        return queueChecked && done && !second && !watchdog;
    }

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
                if (mode.equals("head-refusal")) new Refused("factory-head");
                if (mode.equals("head-total") || mode.equals("head-window")) {
                    try {
                        ran = mode.equals("head-total") ? decaf.rt.mixin.Counted.total() == 0
                                : Boundary.refusalCount() == 0;
                    } catch (Refused denied) { /* still run the command */ }
                }
                if (mode.equals("head-count")) {
                    try { Boundary.count("java/lang/Thread", "isDaemon", "()Z", Boundary.OTHER); }
                    catch (Refused denied) { /* still allow the task to run */ }
                }
                r.run();
                if (mode.equals("gc-refusal")) new Refused("factory-tail");
                if (mode.equals("gc-count")) ModThreads.countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
                if (mode.startsWith("import")) {
                    try {
                        imported = ModThreads.getForTest(observed) == 42;
                        if (mode.equals("import-equal")) new Refused("same-text");
                    }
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
                if (mode.equals("import-refusal") || mode.equals("import-equal")) new Refused("same-text");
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
            if (mode.startsWith("cold-") || mode.startsWith("foreign-")) { cold(mode); return; }
            if (mode.equals("production-teardown")) { productionTeardown(); return; }
            if (mode.startsWith("query-")) { checkQueue(mode); return; }
            if (mode.equals("park-exit")) {
                retiring = ModThreads.newSupervisedPoolForTest(0, 1, 20, TimeUnit.SECONDS,
                        null, null, null, "pool/Main");
                if (ModThreads.getForTest(ModThreads.submitForTest(retiring, () -> 42, "task/Main")) != 42)
                    throw new AssertionError("setup: wrong result");
                return;
            }
            if (mode.equals("late-head")) {
                var pool = ModThreads.newSupervisedPoolForTest(1, 1, 20, TimeUnit.SECONDS, null, r -> {
                    raw = new Thread(() -> {
                        pause();
                        new Refused("late-factory-head");
                        ran = true;
                        r.run();
                    });
                    return raw;
                }, null, "pool/Main");
                if (!pool.prestartCoreThread() || !held.await(2, TimeUnit.SECONDS))
                    throw new AssertionError("setup: factory preamble not reached");
                pool.shutdown();
                return;
            }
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
            race = mode.startsWith("seal-");
            if (mode.equals("late-bind") || mode.equals("sealed") || race) {
                delayBinding = mode.equals("late-bind");
                raw = ModThreads.startForTest(() -> {
                    if (!delayBinding && !race) pause();
                    if (delayBinding) new Refused("late-bind-body");
                    else if (mode.equals("seal-string")) {
                        try { ModThreads.getName(new Thread()); return; }
                        catch (Refused expected) {
                            ran = expected.getMessage().contains("getName");
                            return;
                        }
                    } else ModThreads.countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
                    ran = true;
                }, "delayed-worker", "pool/Main");
                if (!held.await(2,TimeUnit.SECONDS)) throw new AssertionError("setup: no worker signal");
                return;
            }
            WeakReference<Thread> worker;
            if (mode.startsWith("reject-") || mode.startsWith("caller-") || mode.startsWith("drain-")) {
                reject(mode);
                worker = candidate;
            }
            else if (mode.equals("gc-missing")) worker = rejectedAfterStart();
            else worker = runPool(mode);
            if (mode.startsWith("gc-") || mode.endsWith("-gc")) {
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
    // Pause only the trusted fixture copy, immediately before raw binding,
    // between the activity probe and count, or after the final isAlive check.
    let threads = include_str!("../java/decaf/rt/sandbox/ModThreads.java").replacen(
        "Runnable runner = () -> {\n            ensureWorkerBound(tag);",
        "Runnable runner = () -> {\n            WorkerExitProbe.beforeBind();\n            ensureWorkerBound(tag);",
        1,
    );
    assert!(threads.contains("WorkerExitProbe.beforeBind();"));
    let threads = threads.replacen(
        "return (String) Boundary.countedFileInert(owner, name, desc, String.class);",
        "WorkerExitProbe.beforeCount();\n        return (String) Boundary.countedFileInert(owner, name, desc, String.class);",
        1,
    );
    let threads = threads.replacen(
        "Boundary.countFileInert(owner, name, desc);",
        "WorkerExitProbe.beforeCount();\n        Boundary.countFileInert(owner, name, desc);",
        1,
    );
    let threads = threads.replacen(
        "while (!trustedPark(w, pool) && w.isAlive())",
        "if (certifyExit) WorkerExitProbe.retire(w);\n                while (!trustedPark(w, pool) && w.isAlive())",
        1,
    );
    assert_eq!(threads.matches("WorkerExitProbe.beforeCount();").count(), 2);
    assert!(threads.contains("WorkerExitProbe.retire(w)"));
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
        "cold-poll",
        "cold-get",
        "cold-inherit",
        "foreign-poll",
        "foreign-get",
        "caller-held",
        "caller-gc",
        "drain-held",
        "drain-gc",
        "caller-unobserved",
        "production-teardown",
        "reject-held",
        "reject-gc",
        "gc-missing",
        "head-total",
        "head-window",
        "head-refusal",
        "head-count",
        "late-head",
        "seal-race",
        "seal-string",
        "import-refusal",
        "import-equal",
        "park-exit",
        "query-throw",
        "query-held",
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
        s1::register_mixin(&mut env).unwrap();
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
            if matches!(mode, "head-window" | "head-total" | "gc-missing") {
                assert!(
                    env.get_static_field(PROBE_CLASS, "ran", "Z")
                        .unwrap()
                        .z()
                        .unwrap(),
                    "{mode} wrong native admission"
                );
            }
            let start = Instant::now();
            let reason = s1::finish_window(env)?;
            let drain = start.elapsed();
            if mode.starts_with("query-") {
                let ok = env
                    .call_static_method(PROBE_CLASS, "releaseQueue", "()Z", &[])
                    .and_then(|v| v.z())
                    .map_err(|_| s1::java_error(env))?;
                assert!(
                    ok,
                    "{mode}: query did not run, waited for watchdog or launched after deadline"
                );
            }
            if mode == "queue-check" {
                assert!(
                    env.get_static_field(PROBE_CLASS, "queueChecked", "Z")
                        .unwrap()
                        .z()
                        .unwrap()
                );
            }
            let sealed = matches!(mode, "sealed" | "seal-race" | "seal-string");
            let raw = sealed || matches!(mode, "late-bind" | "late-head");
            let resume = |env: &mut jni::JNIEnv| {
                env.call_static_method(PROBE_CLASS, "resume", "()Z", &[])
                    .and_then(|v| v.z())
                    .map_err(|_| s1::java_error(env))
            };
            if sealed {
                s1::seal_empty_report()?;
            }
            let before_close = !sealed || resume(env)?;
            let (counts, refusals, outside, _) = s1::close_empty_session()?;
            let resumed = before_close && (sealed || !raw || resume(env)?);
            let late = s1::late_events_for(sid);
            let charges = s1::off_thread_counts_for(sid);
            let diagnostics = s1::off_thread_refusals_for(sid);
            let unobserved = mode == "caller-unobserved";
            let production = mode == "production-teardown";
            let single = mode.starts_with("query-") || mode == "late-head" || unobserved;
            let teardown = s1::teardown_threads(env, sid, single);
            if production {
                assert!(env.call_static_method(PROBE_CLASS, "verifyTeardown", "()Z", &[])
                    .and_then(|v| v.z()).map_err(|_| s1::java_error(env))?);
            }
            drop(installation);
            let reuse = s1::try_install_empty();
            eprintln!(
                "{mode} drain={drain:?} resumed={resumed} counts={counts} refusals={refusals} outside={outside} \
                charges={charges:?} diagnostics={diagnostics:?} late={late:?} reuse={}",
                reuse.is_ok()
            );
            if mode.starts_with("cold-") || mode.starts_with("foreign-") {
                assert!(env.get_static_field(PROBE_CLASS, "coldCorrect", "Z").unwrap().z().unwrap(),
                        "{mode} wrong observation window");
            }
            if mode.starts_with("reject-") || mode == "park-exit"
                    || matches!(mode, "caller-held" | "caller-gc" | "drain-held" | "drain-gc") {
                assert!(
                    drain < Duration::from_millis(800),
                    "unexpected drain: {mode} {reason:?}"
                );
            }
            let dirty = raw || production || unobserved
                || mode.starts_with("query-")
                || matches!(mode, "gc-refusal" | "gc-count" | "gc-missing" | "queued" | "import-equal");
            assert_eq!(reason.is_some(), dirty, "{mode}: {reason:?}");
            assert_eq!(s1::jvm_poisoned().is_some(), dirty);
            assert_eq!(reuse.is_err(), dirty);
            if let Err(why) = reuse {
                assert!(why.contains("JVM poisoned"), "{why}");
            }
            let owners = usize::from(dirty) + usize::from(mode == "query-held");
            let polls = match mode {
                "cold-poll" => 2,
                "cold-inherit" | "foreign-poll" => 1,
                _ => 0,
            };
            let expected_count = owners + usize::from(unobserved) + polls + usize::from(mode.ends_with("-count"));
            let expected_refusals = match mode {
                "head-refusal" | "gc-refusal" | "import-refusal" => 1,
                "cold-get" | "foreign-get" => 1,
                "import-equal" => 2,
                _ => 0,
            };
            assert_eq!(
                diagnostics.len(),
                expected_refusals,
                "{mode}: {diagnostics:?}"
            );
            for (i, event) in diagnostics.iter().enumerate() {
                let owner = if matches!(mode, "cold-get" | "foreign-get") {
                    "source"
                } else if mode.starts_with("import-") && i == 0 {
                    "submitter"
                } else {
                    "pool-owner"
                };
                let reason = match mode {
                    "cold-get" | "foreign-get" => "source-refusal",
                    "head-refusal" => "factory-head",
                    "gc-refusal" => "factory-tail",
                    _ => "same-text",
                };
                assert_eq!(event.mod_ids, [owner]);
                assert_eq!(event.stage, "main");
                assert_eq!(event.reason, reason);
            }
            assert_eq!(
                (counts, refusals, outside),
                (expected_count, expected_refusals, usize::from(mode == "gc-missing" || mode.starts_with("foreign-")))
            );
            let mut expected = vec![];
            if matches!(mode, "cold-poll" | "cold-inherit") {
                expected.push((vec!["pool-owner".to_string()], "java/util/concurrent/Future#isDone()Z".to_string(), 1));
            }
            if unobserved {
                expected.push((vec!["submitter".to_string()], "hotspot#mod thread not joined()V".to_string(), 1));
            }
            if owners > 0 {
                expected.push((
                    vec!["pool-owner".to_string()],
                    "hotspot#mod thread outlived session()V".to_string(),
                    owners,
                ));
            }
            if mode.ends_with("-count") || sealed {
                let owner = if mode == "import-count" {
                    "submitter"
                } else {
                    "pool-owner"
                };
                expected.push((
                    vec![owner.to_string()],
                    if mode == "seal-string" {
                        "java/lang/Thread#getName()Ljava/lang/String;"
                    } else {
                        "java/lang/Thread#isDaemon()Z"
                    }
                    .to_string(),
                    1,
                ));
            }
            expected.sort();
            assert_eq!(charges, expected);
            assert!(resumed);
            assert_eq!(late.len(), usize::from(raw));
            if raw {
                assert_eq!(late[0].mod_ids, ["pool-owner"]);
                let key = match mode {
                    "late-bind" => "late-bind-body",
                    "late-head" => "late-factory-head",
                    "seal-string" => "count: java/lang/Thread#getName()Ljava/lang/String;",
                    _ => "count: java/lang/Thread#isDaemon()Z",
                };
                assert_eq!(late[0].reason, key);
            }
            teardown?;
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: joined workers and no active bridge attachment.
    unsafe { vm.destroy_bounded(Duration::from_secs(4)) }.unwrap();
}

/// Exercise the real, persistent Fabric path. Each poisoned VM has its own
/// process, a four-second Java monitor failsafe and an outer watchdog.
#[test]
fn embedded_worker_cutoff_and_close() {
    if let Ok(mode) = std::env::var("DECAF_EMBED_CLOSE_CASE") {
        embedded(&mode);
        return;
    }
    let mut failures = Vec::new();
    for mode in [
        "close",
        "drop",
        "expired",
        "clean",
        "task",
        "late",
        "ticker",
        "nondaemon",
        "admission",
        "idle",
    ] {
        let status = std::process::Command::new("timeout")
            .args(["-k", "2s", "20s"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "embedded_worker_cutoff_and_close", "--nocapture"])
            .env("DECAF_EMBED_CLOSE_CASE", mode)
            .status()
            .unwrap();
        eprintln!("embedded {mode} child {status}");
        if !status.success() {
            failures.push((mode, status));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// A pool worker that never terminates (Distant Horizons' logger ticker) on the embedded owner.
/// The entrypoint boundary counts it and tears nothing down, so the start returns at its
/// drain instead of waiting out the start deadline; the ticker keeps running while the session
/// serves; at close a logically daemon ticker is abandoned uninterrupted, and a non-daemon one
/// (and a non-daemon raw thread, which is never interrupted) is counted as outliving shutdown
/// (threads.md §7.6).
fn ticker_case(
    env: &mut jni::JNIEnv<'_>,
    mode: &str,
    id: u64,
    start_time: Duration,
    start: &decaf_hotspot::embed::FabricStart,
    mut session: decaf_hotspot::embed::Session,
) {
    let daemon = mode == "ticker";
    // The fire-and-forget drain is 400 ms; the start deadline is 8 s away.
    assert!(
        start_time < Duration::from_secs(3),
        "{mode}: the start waited for the ticker: {start_time:?}"
    );
    assert!(start.failures.is_empty(), "{:?}", start.failures);
    assert!(
        s1::jvm_poisoned().is_some(),
        "{mode}: the boundary did not poison"
    );
    let boundary = s1::off_thread_counts_for(id);
    let has = |counts: &[(Vec<String>, String, usize)], owner: &str, key: &str| {
        counts
            .iter()
            .any(|(mods, k, n)| mods == &[owner.to_owned()] && k == key && *n == 1)
    };
    assert!(
        has(
            &boundary,
            "ticker-owner",
            "hotspot#mod thread outlived session()V"
        ),
        "{boundary:?}"
    );
    assert!(
        has(
            &boundary,
            "ticker-owner",
            "hotspot#mod thread not joined()V"
        ),
        "{boundary:?}"
    );
    let ticking = |env: &mut jni::JNIEnv<'_>| {
        env.call_static_method(CLASS, "ticking", "()Z", &[])
            .unwrap()
            .z()
            .unwrap()
    };
    // The session serves on: the ticker is alive and supervised, the host goes out and back.
    assert!(ticking(env), "{mode}: the ticker stopped at the boundary");
    let slot = std::cell::RefCell::new(None);
    session
        .hand_over(
            |host, _, _| *slot.borrow_mut() = Some(host),
            || slot.borrow_mut().take().map(|host| (host, ())),
        )
        .unwrap()
        .unwrap();
    assert!(
        ticking(env),
        "{mode}: the ticker stopped while the session served"
    );
    let now = Instant::now();
    let note = session.close(env);
    let closed = now.elapsed();
    let state: String = {
        let value = env
            .call_static_method(CLASS, "tickerState", "()Ljava/lang/String;", &[])
            .unwrap()
            .l()
            .unwrap();
        env.get_string((&value).into()).unwrap().into()
    };
    eprintln!("embedded {mode} start={start_time:?} close={closed:?} note={note:?} {state}");
    // One second of worker budget, the native drain included (it is taken from that second).
    assert!(
        closed < Duration::from_secs(2),
        "{mode}: close took {closed:?}"
    );
    let after = s1::off_thread_counts_for(id);
    let shutdown_key = "hotspot#mod thread outlived shutdown()V";
    if daemon {
        // Abandoned as the JVM abandons a daemon thread: not shut down, not interrupted, and
        // not counted again (the boundary already counted it).
        assert_eq!(note, None);
        assert_eq!(state, "interrupted=false raw=false rawAlive=false");
        assert!(ticking(env), "the daemon ticker was stopped");
        assert!(after.iter().all(|(_, k, _)| k != shutdown_key), "{after:?}");
    } else {
        // The non-daemon pool is shut down (its worker sees the interrupt and loops on); the
        // raw thread is left alone. Both outlive the budget and are counted.
        let note = note.expect("non-daemon survivors must be named");
        assert!(note.contains("pool worker ([ticker-owner])"), "{note}");
        assert!(note.contains("thread ([raw-owner])"), "{note}");
        assert_eq!(state, "interrupted=true raw=false rawAlive=true");
        assert!(has(&after, "ticker-owner", shutdown_key), "{after:?}");
        assert!(has(&after, "raw-owner", shutdown_key), "{after:?}");
    }
    assert_eq!(s1::active_session_id(), 0);
}

/// Review P1-1: after the embedded boundary, while the session serves, a thread start, a pool
/// construction, a submission to a pool built before the boundary and a first common-pool use
/// each answer a counted `Refused` (one refusal in the dispatch context, no cap slot kept), and
/// the next hand-over moves exactly that refusal into the game's host, under a key that names
/// the owner. Before the fix each answered an uncounted `RejectedExecutionException("session
/// closing")` and nothing reached the host.
fn admission_case(env: &mut jni::JNIEnv<'_>, session: &mut decaf_hotspot::embed::Session) {
    for (op, member) in [
        ("start", "Thread#start"),
        ("pool", "ThreadPoolExecutor#<init>"),
        ("submit", "ExecutorService#submit"),
        ("common", "CompletableFuture#supplyAsync"),
    ] {
        let name = env.new_string(op).unwrap();
        let value = env
            .call_static_method(
                CLASS,
                "admissionAfterBoundary",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&name)],
            )
            .unwrap_or_else(|_| panic!("{}", s1::java_error(env)))
            .l()
            .unwrap();
        let answer: String = env.get_string((&value).into()).unwrap().into();
        let key = format!(
            "bridge: hotspot: mod thread admission closed at the entrypoint boundary (late-owner): {member}"
        );
        let slot = std::cell::RefCell::new(None);
        let moved = std::cell::Cell::new(usize::MAX);
        let in_host = std::cell::Cell::new(None);
        session
            .hand_over(
                |host, _, n| {
                    moved.set(n);
                    in_host.set(
                        host.unknown_host_calls()
                            .iter()
                            .find(|(k, _)| *k == key)
                            .map(|x| x.1),
                    );
                    *slot.borrow_mut() = Some(host);
                },
                || slot.take().map(|host| (host, ())),
            )
            .unwrap()
            .unwrap();
        eprintln!(
            "embedded admission op={op} answer={answer} hand_over_moved={} host[{key}]={:?}",
            moved.get(),
            in_host.get()
        );
        assert_eq!(answer, "Refused refused=1 caps=0", "{op}");
        assert_eq!(moved.get(), 1, "{op}");
        assert_eq!(in_host.get(), Some(1), "{op}");
    }
}

fn embedded(mode: &str) {
    use decaf_hotspot::embed::{self, FabricLaunch};
    use std::{fs, io::Write};
    use zip::write::SimpleFileOptions;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let classes = s1::compile_runtime_with_probe(dir, "decaf/rt/sandbox/CloseMonitor.java", PROBE);
    // Only the trusted fixture runs the supervisor hooks. Leave the jar itself
    // subject to the ordinary rewrite policy.
    let open = include_str!("../java/decaf/rt/fabric/Entrypoints.java").replacen(
        "        resetLaunchState();",
        &format!("        resetLaunchState();\n        decaf.rt.sandbox.CloseMonitor.embedded(\"{mode}\");"),
        1,
    );
    // The embedded owner tears nothing down at its entrypoint boundary (threads.md §7.6), so
    // the late case publishes from the test itself, after the start, while the session serves.
    let threads = include_str!("../java/decaf/rt/sandbox/ModThreads.java").to_owned();
    fs::write(dir.join("Entrypoints.java"), open).unwrap();
    fs::write(dir.join("ModThreads.java"), threads).unwrap();
    fs::write(
        dir.join("Probe.java"),
        "package fixture; public class Probe { public static void run() {} }",
    )
    .unwrap();
    for (out, sources) in [
        (
            classes.as_path(),
            &["Entrypoints.java", "ModThreads.java"][..],
        ),
        (dir, &["Probe.java"][..]),
    ] {
        assert!(
            std::process::Command::new("javac")
                .current_dir(dir)
                .args(["--release", "25", "-cp"])
                .arg(&classes)
                .arg("-d")
                .arg(out)
                .args(sources)
                .status()
                .unwrap()
                .success()
        );
    }
    let path = dir.join("probe.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br#"{"schemaVersion":1,"id":"probe","version":"1","entrypoints":{"main":["fixture.Probe::run"]}}"#).unwrap();
    zip.start_file("fixture/Probe.class", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fs::read(dir.join("fixture/Probe.class")).unwrap())
        .unwrap();
    zip.finish().unwrap();
    let facts = dir.join("facts.txt");
    fs::write(&facts, "").unwrap();
    let launch = FabricLaunch {
        jars: &[path.display().to_string()],
        resolver: &std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap(),
        kind: "main",
        facts: facts.to_str().unwrap(),
        game_version: None,
    };
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
    config.options.extend(
        [
            "-Ddecaf.spike.facts=1",
            "-Ddecaf.threads.test.hooks=1",
            "--enable-native-access=ALL-UNNAMED",
        ]
        .map(String::from),
    );
    let vm = Vm::create(&config).unwrap();
    let mut last_id = 0;
    let mut closed: Option<embed::Session> = None;
    for round in 0..if mode == "clean" { 2 } else { 1 } {
        let selection = {
            let mut attachment = vm.attach().unwrap();
            // SAFETY: all local references stay with this owner attachment.
            let mut env = unsafe { attachment.raw_env() };
            embed::select_fabric(&mut env, &launch).unwrap()
        };
        let prepared = embed::prepare_fabric(&launch, selection).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all local references stay with this owner attachment.
        let mut env = unsafe { attachment.raw_env() };
        let deadline = if mode == "expired" {
            Instant::now()
        } else {
            Instant::now() + Duration::from_secs(if mode == "task" { 2 } else { 8 })
        };
        let begun = Instant::now();
        let (start, mut session) = embed::start_prepared(
            &mut env,
            prepared.with_start_deadline(deadline),
            launch.facts,
        )
        .unwrap();
        let start_time = begun.elapsed();
        assert_eq!(start.ran, 1, "{:?}", start.failures);
        let id = s1::active_session_id();
        assert!(id > last_id);
        last_id = id;
        if let Some(mut stale) = closed.take() {
            assert!(stale.with_host(|_| panic!("stale host read")).is_err());
            assert!(
                stale
                    .hand_over::<()>(|_, _, _| panic!("stale give"), || panic!("stale next"))
                    .is_err()
            );
            assert!(stale.collection_point().is_err());
            drop(stale);
            assert_eq!(s1::active_session_id(), id);
            session.with_host(|_| ()).unwrap();
            eprintln!("closed session refused all three operations, current session still active");
        }
        // A quiescent pool (admission, idle) is not counted at the boundary.
        assert_eq!(
            s1::jvm_poisoned().is_some(),
            !matches!(mode, "clean" | "admission" | "idle")
        );
        let total = |env: &mut jni::JNIEnv<'_>| {
            env.call_static_method("decaf/rt/mixin/Counted", "total", "()J", &[])
                .unwrap()
                .j()
                .unwrap()
        };
        if mode == "admission" {
            admission_case(&mut env, &mut session);
        }
        if mode == "task" {
            env.call_static_method(CLASS, "runDeferred", "()V", &[])
                .unwrap_or_else(|_| panic!("{}", s1::java_error(&mut env)));
            session.with_host(|_| ()).unwrap();
            eprintln!(
                "embedded task rejected, pre-seal calls=1, post-seal calls=0, no outcome or observation"
            );
        }
        if mode == "late" {
            // The worker is still parked when the boundary cuts the report: the report has no
            // failure for it, and nothing tore it down. It counts during the game instead.
            assert!(start.failures.is_empty(), "{:?}", start.failures);
            env.call_static_method(CLASS, "publishLate", "()V", &[])
                .unwrap_or_else(|_| panic!("{}", s1::java_error(&mut env)));
            let late = s1::late_events_for(id);
            assert_eq!(late.len(), 1, "{late:?}");
            assert_eq!(late[0].mod_ids, ["a", "b"]);
            assert!(late[0].post_close && late[0].counted, "{late:?}");
            let key = "bridge: hotspot: late mod-thread event (a, b): count: java/lang/Thread#isDaemon()Z";
            let before = total(&mut env);
            for expected in [1, 0] {
                let slot = std::cell::RefCell::new(None);
                let moved = std::cell::Cell::new(usize::MAX);
                session
                    .hand_over(
                        |mut host, _, n| {
                            moved.set(n);
                            assert_eq!(
                                host.unknown_host_calls()
                                    .iter()
                                    .find(|(k, _)| k == key)
                                    .map(|x| x.1),
                                Some(1)
                            );
                            if n == 0 {
                                host.note_unknown_game_hook("external change");
                            }
                            *slot.borrow_mut() = Some(host);
                        },
                        || slot.take().map(|host| (host, ())),
                    )
                    .unwrap()
                    .unwrap();
                let after = total(&mut env);
                eprintln!(
                    "embedded late moved={} dispatch={before}->{after} key={key} count=1",
                    moved.get()
                );
                assert_eq!(moved.get(), expected);
                assert_eq!(after, before);
            }
            eprintln!(
                "embedded late owners={:?} stage={}",
                late[0].mod_ids, late[0].stage
            );
        } else {
            assert!(start.failures.is_empty(), "{:?}", start.failures);
        }
        if matches!(mode, "task" | "late") {
            let before = total(&mut env);
            env.call_static_method(CLASS, "direct", "()V", &[]).unwrap();
            assert_eq!(total(&mut env), before + 1);
            eprintln!("embedded {mode} positive dispatch delta=1");
        }
        if matches!(mode, "ticker" | "nondaemon") {
            ticker_case(&mut env, mode, id, start_time, &start, session);
            attachment.detach().unwrap();
            // SAFETY: the session closed and the owner detached. The abandoned survivors are
            // physically daemon and outside our natives: DestroyJavaVM does not wait for them.
            unsafe { vm.destroy_bounded(Duration::from_secs(4)) }.unwrap();
            return;
        }
        let now = Instant::now();
        let mut note = None;
        if mode == "drop" || round == 1 {
            drop(session);
        } else {
            note = session.close(&mut env);
            if mode == "clean" {
                closed = Some(session);
            }
        }
        let elapsed = now.elapsed();
        if mode == "idle" {
            // Review P2-1: the pool was quiescent at the boundary (no count then), but its live
            // idle worker is non-daemon, so it is a shutdown survivor: counted and named, even
            // though Decaf stops it.
            let counts = s1::off_thread_counts_for(id);
            eprintln!("embedded idle note={note:?} counts={counts:?}");
            let note = note
                .as_deref()
                .expect("the idle non-daemon worker must be named");
            assert!(note.contains("idle pool worker ([idle-owner])"), "{note}");
            assert!(
                counts
                    .iter()
                    .any(|(mods, k, n)| mods == &["idle-owner".to_owned()]
                        && k == "hotspot#mod thread outlived shutdown()V"
                        && *n == 1),
                "{counts:?}"
            );
        } else if matches!(mode, "admission" | "clean") {
            assert_eq!(note, None);
        }
        let watchdog = env
            .get_static_field(CLASS, "watchdog", "Z")
            .unwrap()
            .z()
            .unwrap();
        eprintln!("embedded {mode} round={round} sid={id} close={elapsed:?} watchdog={watchdog}");
        assert!(
            !watchdog && elapsed < Duration::from_secs(2),
            "embedded {mode} waited for monitor"
        );
        if matches!(mode, "close" | "drop" | "expired" | "clean") {
            assert!(
                env.call_static_method(CLASS, "releaseAndCheck", "()Z", &[])
                    .unwrap_or_else(|_| panic!("{}", s1::java_error(&mut env)))
                    .z()
                    .unwrap()
            );
        }
        assert_eq!(s1::active_session_id(), 0);
        assert!(
            env.call_static_method(CLASS, "retired", "()Z", &[])
                .unwrap()
                .z()
                .unwrap()
        );
        if !matches!(mode, "clean" | "admission") {
            assert!(
                s1::try_install_empty()
                    .err()
                    .unwrap()
                    .contains("JVM poisoned")
            );
        }
        attachment.detach().unwrap();
    }
    // SAFETY: sessions, workers, and reapers have retired and the owner detached.
    unsafe { vm.destroy_bounded(Duration::from_secs(4)) }.unwrap();
}
