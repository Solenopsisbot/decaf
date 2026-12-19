//! An untimed wait on an externally completed stage observes its result only.
//! The poison gate is sticky, so run each ordering in a bounded child JVM.
use decaf_hotspot::threads_test_support as s1;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::{JString, JValue};
use std::process::Command;
use std::time::Duration;

const PROBE: &str = r#"package decaf.rt.sandbox;

import decaf.rt.mixin.Counted;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

public final class ManualCompletion {
    static final RuntimeException failure = new IllegalStateException("manual");
    static final String owner = "manual/Main";

    static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    static void await(CountDownLatch latch) {
        try {
            check(latch.await(4, TimeUnit.SECONDS), "gate timeout");
        } catch (InterruptedException e) {
            throw new AssertionError(e);
        }
    }

    static int work() {
        Boundary.count("java/lang/Thread", "getId", "()J", Boundary.OTHER);
        Boundary.logRaised("body");
        return 7;
    }

    static <T> void completeOnce(CompletableFuture<T> stage, String kind, T value) {
        boolean won = switch (kind) {
            case "value" -> stage.complete(value);
            case "failure" -> stage.completeExceptionally(failure);
            case "cancel" -> stage.cancel(false);
            default -> throw new AssertionError(kind);
        };
        check(won && stage.isDone(), "external completion lost");
    }

    static <T> void force(CompletableFuture<T> stage, String kind, T value) {
        completeOnce(stage, kind, value);
        check(!stage.complete(value) && !stage.completeExceptionally(failure), "second winner");
        check(stage.cancel(false) == kind.equals("cancel"), "cancel result");
    }

    static void observe(CompletableFuture<?> stage, String kind, Object value) throws Exception {
        boolean getFirst = kind.equals("failure");
        for (boolean join : new boolean[] { !getFirst, getFirst }) {
            try {
                Object result = join ? ModThreads.cfJoinForTest(stage) : ModThreads.getForTest(stage);
                check(kind.equals("value") && java.util.Objects.equals(result, value), "wrong result");
            } catch (CompletionException | ExecutionException e) {
                check(kind.equals("failure") && e.getCause() == failure, "wrong failure");
            } catch (CancellationException e) {
                check(kind.equals("cancel"), "unexpected cancellation");
            }
        }
        long c = Counted.total();
        check(ModThreads.isDoneForTest(stage) && Counted.total() == c, "result poll must be free");
    }

    static boolean waiterQueued(CompletableFuture<?> stage) {
        // These stages have no dependents. JDK 25 queues a blocking waiter's Signaller here.
        long until = System.nanoTime() + TimeUnit.SECONDS.toNanos(4);
        while (stage.getNumberOfDependents() == 0 && System.nanoTime() < until) Thread.onSpinWait();
        return stage.getNumberOfDependents() != 0;
    }

    static String external(String shape, String kind, String order) throws Exception {
        boolean direct = shape.equals("direct");
        CountDownLatch entered = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        AtomicReference<Runnable> held = new AtomicReference<>();
        ThreadPoolExecutor pool = direct ? ModThreads.newSupervisedPoolForTest(
                1, 1, 60, TimeUnit.SECONDS, null, Executors.defaultThreadFactory(), null, owner) : null;
        CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> {
            if (direct) {
                entered.countDown();
                await(release);
            }
            return work();
        }, direct ? pool : held::set, owner);
        CompletableFuture<Void> all = direct ? null : ModThreads.allOfForTest(f);
        CompletableFuture<?> target = direct ? f : all;
        try {
            if (direct) await(entered);
            if (order.equals("waiting")) {
                AtomicBoolean queued = new AtomicBoolean();
                Thread writer = ModThreads.startForTest(() -> {
                    queued.set(waiterQueued(target));
                    if (direct) force(f, kind, 99);
                    else force(all, kind, null);
                }, "writer", owner);
                observe(target, kind, direct ? 99 : null);
                ModThreads.joinForTest(writer);
                check(queued.get(), "external completion did not wake a real waiter");
            } else {
                if (direct) force(f, kind, 99);
                else force(all, kind, null);
                if (order.equals("early")) observe(target, kind, direct ? 99 : null);
            }
        } finally {
            release.countDown();
        }
        // A raw harness barrier proves the losing command returned, without observing f.
        if (direct) pool.submit(() -> {}).get(4, TimeUnit.SECONDS);
        else held.get().run();
        if (order.equals("late")) observe(target, kind, direct ? 99 : null);
        long effects = Counted.total();
        int refusals = Boundary.refusalCount();
        ModThreads.stateForTest(f);
        var lookup = ModThreads.class.getDeclaredMethod("lookupFutureTask", Object.class);
        lookup.setAccessible(true);
        var task = (ModThreads.TrackedTask) lookup.invoke(null, f);
        check(task.outcome.get() != null, "body did not publish");
        return effects + "/" + refusals + "/" + (Counted.total() - effects) + "/" + task.completedObserved.get();
    }

    static void throwingCause() throws Exception {
        var signal = new CancellationException("accessor");
        var failure = new CompletionException("body", null) {
            @Override public Throwable getCause() { throw signal; }
        };
        AtomicReference<Runnable> held = new AtomicReference<>();
        CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> {
            work();
            throw failure;
        }, held::set, owner);
        held.get().run();
        check(!f.isCancelled(), "the supplier failed normally");
        try {
            ModThreads.getForTest(f);
            throw new AssertionError("get returned");
        } catch (CancellationException e) {
            check(e == signal, "accessor exception changed");
        }
        check(Counted.total() == 0 && Boundary.refusalCount() == 0, "get imported an unread failure");
        for (int i = 0; i < 2; ++i) {
            try {
                ModThreads.cfJoinForTest(f);
                throw new AssertionError("join returned");
            } catch (CompletionException e) {
                check(e == failure, "join changed exception identity");
            }
            check(Counted.total() == 1 && Boundary.refusalCount() == 1
                    && "body".equals(Boundary.refusalAt(0)), "join lost or duplicated failure effects");
        }
    }

    static void controls() throws Exception {
        for (boolean exceptional : new boolean[] { false, true }) {
            AtomicReference<Runnable> held = new AtomicReference<>();
            CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> {
                int result = work();
                if (exceptional) throw failure;
                return result;
            }, held::set, owner);
            CompletableFuture<Void> all = ModThreads.allOfForTest(f);
            AtomicBoolean waiting = new AtomicBoolean();
            Thread runner = ModThreads.startForTest(() -> {
                waiting.set(waiterQueued(all));
                held.get().run();
            }, "complete", owner);
            long c = Counted.total();
            int r = Boundary.refusalCount();
            observe(all, exceptional ? "failure" : "value", null);
            ModThreads.joinForTest(runner);
            check(waiting.get(), "join never waited");
            check(!all.complete(null) && !f.complete(99) && !f.completeExceptionally(failure)
                    && !f.cancel(false), "manual write replaced natural winner");
            observe(f, exceptional ? "failure" : "value", 7);
            check(Counted.total() == c + 1 && Boundary.refusalCount() == r + 1
                    && "body".equals(Boundary.refusalAt(r)), "natural edge lost or duplicated effects");
        }
        // A natural allOf reaches the manual winners, and must stop there.
        AtomicReference<Runnable> command = new AtomicReference<>();
        AtomicInteger callbacks = new AtomicInteger();
        CompletableFuture<Integer> input = ModThreads.supplyAsyncForTest(() -> 7, command::set, owner);
        CompletableFuture<Integer> apply = ModThreads.thenApplyForTest(input, v -> callbacks.incrementAndGet(), owner);
        CompletableFuture<Void> accept = ModThreads.thenAcceptForTest(input, v -> callbacks.incrementAndGet(), owner);
        force(apply, "value", 99);
        force(accept, "failure", null);
        command.get().run();
        observe(ModThreads.allOfForTest(apply, accept), "failure", null);
        long before = Counted.total();
        check(callbacks.get() == 0 && ModThreads.isDoneForTest(input) && Counted.total() == before + 1,
                "manual dependent observed its input");
        ModThreads.cfJoinForTest(input);

        for (String kind : new String[] { "value", "failure", "cancel" }) {
            AtomicReference<Runnable> held = new AtomicReference<>();
            AtomicInteger calls = new AtomicInteger();
            CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(calls::incrementAndGet, held::set, owner);
            force(f, kind, 99);
            held.get().run();
            observe(f, kind, 99);
            check(calls.get() == 0, "queued function ran after external completion");
        }
    }

    // The JDK 25 winner can be inside one synchronous callback while a losing
    // writer drains a sibling. Sample before releasing the callback to avoid a cycle.
    static void help(String kind) throws Exception {
        boolean manual = kind.equals("supplier");
        var pool = ModThreads.newSupervisedPoolForTest(
                1, 1, 60, TimeUnit.SECONDS, null, Executors.defaultThreadFactory(), null, owner);
        CountDownLatch started = new CountDownLatch(1);
        CountDownLatch run = new CountDownLatch(1);
        CountDownLatch entered = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        AtomicInteger callbacks = new AtomicInteger();
        CompletableFuture<Integer> f = ModThreads.supplyAsyncForTest(() -> {
            started.countDown();
            await(run);
            return work();
        }, pool, owner);
        await(started);
        CompletableFuture<Void> all = ModThreads.allOfForTest(f);
        CompletableFuture<Void> action = ModThreads.thenAcceptForTest(f, value -> {
            callbacks.incrementAndGet();
            entered.countDown();
            await(release);
            Boundary.logRaised("callback");
        }, owner);
        long c = Counted.total();
        int r = Boundary.refusalCount();
        boolean helped;
        Thread writer = null;
        AtomicBoolean won = new AtomicBoolean();
        try {
            if (manual) {
                writer = ModThreads.startForTest(() -> won.set(f.complete(99)), "writer", owner);
            } else {
                run.countDown();
            }
            await(entered);
            if (manual) {
                run.countDown();
                pool.submit(() -> {}).get(4, TimeUnit.SECONDS);
            } else {
                boolean replaced = switch (kind) {
                    case "value" -> f.complete(99);
                    case "failure" -> f.completeExceptionally(failure);
                    case "cancel" -> f.cancel(false);
                    default -> throw new AssertionError(kind);
                };
                check(!replaced, "loser replaced winner");
            }
            helped = all.isDone();
            if (helped) ModThreads.cfJoinForTest(all);
        } finally {
            run.countDown();
            release.countDown();
        }
        if (manual) {
            ModThreads.joinForTest(writer);
            check(won.get(), "manual writer lost");
        }
        ModThreads.cfJoinForTest(all);
        check(Counted.total() == c + (manual ? 0 : 1)
                && Boundary.refusalCount() == r + (manual ? 0 : 1), "aggregate imported wrong effects");
        if (!manual) check("body".equals(Boundary.refusalAt(r)), "body diagnostic");
        ModThreads.cfJoinForTest(action);
        observe(f, "value", manual ? 99 : 7);
        check(callbacks.get() == 1 && Counted.total() == c + (manual ? 0 : 1)
                && Boundary.refusalCount() == r + (manual ? 1 : 2)
                && "callback".equals(Boundary.refusalAt(r + (manual ? 0 : 1))), "callback effects");
        check(helped, "losing " + kind + " left aggregate pending");
    }

    static void formatting(String shape, String kind) throws Exception {
        AtomicReference<Runnable> held = new AtomicReference<>();
        AtomicInteger calls = new AtomicInteger();
        AtomicInteger formats = new AtomicInteger();
        AtomicBoolean armed = new AtomicBoolean(true);
        RuntimeException upstreamFailure = new RuntimeException() {
            @Override public String toString() {
                if (armed.get()) {
                    formats.incrementAndGet();
                    Boundary.logRaised("unexpected formatting");
                }
                return "upstream";
            }
        };
        CompletableFuture<Integer> input = ModThreads.supplyAsyncForTest(
                calls::incrementAndGet, held::set, owner);
        CompletableFuture<?> target;
        if (shape.equals("apply")) {
            var apply = ModThreads.thenApplyForTest(input, v -> calls.incrementAndGet(), owner);
            completeOnce(apply, kind, 99);
            target = apply;
        } else {
            CompletableFuture<Void> other = shape.equals("accept")
                    ? ModThreads.thenAcceptForTest(input, v -> calls.incrementAndGet(), owner)
                    : ModThreads.allOfForTest(input);
            completeOnce(other, kind, null);
            target = other;
        }
        long c = Counted.total();
        int r = Boundary.refusalCount();
        check(input.completeExceptionally(upstreamFailure), "upstream lost");
        // get/join themselves can call Throwable.toString. Sample before either.
        armed.set(false);
        int formatted = formats.get();
        held.get().run();
        observe(target, kind, shape.equals("apply") ? 99 : null);
        try {
            ModThreads.getForTest(input);
            throw new AssertionError("missing input exception");
        } catch (ExecutionException expected) {
            check(expected.getCause() == upstreamFailure, "input cause changed");
        }
        check(calls.get() == 0, "skipped body executed");
        check(formatted == 0 && Boundary.refusalCount() == r && Counted.total() == c,
                shape + "/" + kind + " formatted a late failure " + formatted + " times");
    }

    // JDK 25 pops the newer callback first. Its nested upstream completion
    // must drain the older reader even when the middle stage was skipped.
    static <T> void siblings(String shape, boolean plain, CompletableFuture<Integer> input,
            CompletableFuture<T> middle, T winner, Runnable command, AtomicInteger skipped) {
        AtomicInteger reads = new AtomicInteger();
        AtomicInteger callbacks = new AtomicInteger();
        AtomicBoolean helped = new AtomicBoolean();
        java.util.function.Function<T, Integer> read = v -> {
            reads.incrementAndGet();
            check(java.util.Objects.equals(v, winner), "reader saw wrong winner");
            if (!plain) Boundary.logRaised("reader");
            return v == null ? 1 : (Integer) v + 1;
        };
        CompletableFuture<Integer> reader = plain ? middle.thenApply(read)
                : ModThreads.thenApplyForTest(middle, read, owner);
        java.util.function.Consumer<T> callback = v -> {
            callbacks.incrementAndGet();
            check(java.util.Objects.equals(v, winner), "callback saw wrong winner");
            check(!reader.isDone(), "reader ran before callback");
            check(input.complete(7), "upstream lost");
            // Joining here would deadlock on a broken relay. Sample before returning.
            helped.set(reader.isDone());
            if (!plain) Boundary.logRaised("callback");
        };
        CompletableFuture<Void> action = plain ? middle.thenAccept(callback)
                : ModThreads.thenAcceptForTest(middle, callback, owner);
        long c = Counted.total();
        int r = Boundary.refusalCount();
        check(middle.complete(winner), "manual winner lost");
        command.run();
        check(action.isDone() && reader.isDone(), "outer completion did not drain");
        int expected = winner == null ? 1 : 100;
        if (plain) {
            action.join();
            check(reader.join() == expected && java.util.Objects.equals(middle.join(), winner)
                    && input.join() == 7, "plain result");
        } else {
            ModThreads.cfJoinForTest(action);
            check(ModThreads.cfJoinForTest(reader) == expected
                    && java.util.Objects.equals(ModThreads.cfJoinForTest(middle), winner), "result");
            check(Counted.total() == c && Boundary.refusalCount() == r + 2
                    && "callback".equals(Boundary.refusalAt(r))
                    && "reader".equals(Boundary.refusalAt(r + 1)), "sibling effects");
            check(ModThreads.isDoneForTest(input) && Counted.total() == c + 1,
                    "manual completion granted input observation");
            check(ModThreads.cfJoinForTest(input) == 7 && Counted.total() == c + 1
                    && Boundary.refusalCount() == r + 2, "input effects");
        }
        check(skipped.get() == 0 && reads.get() == 1 && callbacks.get() == 1, "body counts");
        check(helped.get(), shape + " upstream failed to drain reader");
    }

    static void skipped(String shape, boolean plain) {
        AtomicReference<Runnable> held = new AtomicReference<>();
        AtomicInteger calls = new AtomicInteger();
        CompletableFuture<Integer> f = plain
                ? CompletableFuture.supplyAsync(calls::incrementAndGet, held::set)
                : ModThreads.supplyAsyncForTest(calls::incrementAndGet, held::set, owner);
        if (shape.equals("apply")) {
            var d = plain ? f.thenApply(v -> calls.incrementAndGet())
                    : ModThreads.thenApplyForTest(f, v -> calls.incrementAndGet(), owner);
            siblings(shape, plain, f, d, 99, held.get(), calls);
        } else {
            CompletableFuture<Void> d = switch (shape) {
                case "accept" -> plain ? f.thenAccept(v -> calls.incrementAndGet())
                        : ModThreads.thenAcceptForTest(f, v -> calls.incrementAndGet(), owner);
                case "all" -> plain ? CompletableFuture.allOf(f) : ModThreads.allOfForTest(f);
                case "pair" -> plain ? CompletableFuture.allOf(f, CompletableFuture.completedFuture(0))
                        : ModThreads.allOfForTest(f, CompletableFuture.completedFuture(0));
                default -> throw new AssertionError(shape);
            };
            siblings(shape, plain, f, d, null, held.get(), calls);
        }
    }

    static void pendingChain() {
        AtomicReference<Runnable> held = new AtomicReference<>();
        CompletableFuture<Integer> first = ModThreads.supplyAsyncForTest(
                ManualCompletion::work, held::set, owner);
        CompletableFuture<?> last = first;
        for (int i = 0; i < 4096; i++) last = ModThreads.allOfForTest(last);
        held.get().run();
        check(last.isDone(), "pending chain stopped before the last relay");
        ModThreads.cfJoinForTest(last);
        check(ModThreads.resultNowForTest(first) == 7 && Counted.total() == 1
                && Boundary.refusalCount() == 1 && "body".equals(Boundary.refusalAt(0)),
                "pending chain lost or duplicated leaf");
    }

    public static String run(String scenario) throws Exception {
        ModThreads.pushDispatchOrigin("manual", "main");
        try {
            if (scenario.equals("accessor")) {
                throwingCause();
                return scenario;
            }
            if (scenario.equals("controls")) {
                controls();
                return "controls";
            }
            String[] parts = scenario.split("-");
            switch (parts[0]) {
                case "help" -> help(parts[1]);
                case "format" -> formatting(parts[1], parts[2]);
                case "chain" -> pendingChain();
                case "plain", "skipped" -> skipped(parts[1], parts[0].equals("plain"));
                default -> { return external(parts[0], parts[1], parts[2]); }
            }
            return scenario;
        } finally {
            ModThreads.popDispatchOrigin();
        }
    }
}
"#;

#[test]
fn manual_completion_does_not_join_the_body_or_its_inputs() {
    if let Ok(case) = std::env::var("DECAF_MANUAL_CASE") {
        exercise(&case);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let classes =
        s1::compile_runtime_with_probe(dir.path(), "decaf/rt/sandbox/ManualCompletion.java", PROBE);
    let mut cases = vec!["controls".to_string(), "accessor".to_string()];
    for shape in ["direct", "all"] {
        for kind in ["value", "failure", "cancel"] {
            for order in ["early", "late", "waiting"] {
                cases.push(format!("{shape}-{kind}-{order}"));
            }
        }
    }
    for kind in ["value", "failure", "cancel"] {
        cases.push(format!("help-{kind}"));
        for shape in ["apply", "accept", "all"] {
            cases.push(format!("format-{shape}-{kind}"));
        }
    }
    cases.push("help-supplier".into());
    cases.push("chain".into());
    for shape in ["apply", "accept", "all", "pair"] {
        cases.push(format!("plain-{shape}"));
        cases.push(format!("skipped-{shape}"));
    }
    let mut failures = Vec::new();
    for case in cases {
        let status = Command::new("timeout")
            .args(["-k", "2s", "20s"])
            .arg(std::env::current_exe().unwrap())
            .arg("--nocapture")
            .env("DECAF_MANUAL_CASE", &case)
            .env("DECAF_MANUAL_CLASSES", &classes)
            .status()
            .unwrap();
        if !status.success() {
            eprintln!("{case} child {status}");
            failures.push(case);
        }
    }
    assert!(failures.is_empty(), "failed cases {failures:?}");
}

fn exercise(case: &str) {
    let mut config = VmConfig::from_env(&std::env::var("DECAF_MANUAL_CLASSES").unwrap()).unwrap();
    config.options.push("-Ddecaf.threads.test.hooks=1".into());
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: no local reference escapes this attachment.
        let mut env = unsafe { thread.raw_env() };
        s1::register_sandbox(&mut env).unwrap();
        s1::register_mixin(&mut env).unwrap();
        s1::scope(&mut env, |env| {
            let first = s1::try_install_empty()?;
            let sid = s1::active_session_id();
            let name = env.new_string(case).unwrap();
            let result = env
                .call_static_method(
                    "decaf/rt/sandbox/ManualCompletion",
                    "run",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&name)],
                )
                .and_then(|v| v.l())
                .map_err(|_| s1::java_error(env))?;
            let window: String = env.get_string(&JString::from(result)).unwrap().into();
            let reason = s1::finish_window(env)?;
            let entries = s1::off_thread_counts_for(sid);
            let missing: usize = entries
                .iter()
                .filter(|(_, key, _)| key.contains("mod thread not joined"))
                .map(|(_, _, n)| *n)
                .sum();
            let (host, refusals, outside, _) = s1::close_empty_session()?;
            s1::teardown_threads(env, sid, false)?;
            drop(first);
            let reuse = s1::try_install_empty();
            eprintln!(
                "{case} window={window} host={host} missing={missing} reason={reason:?} reuse={}",
                reuse.is_ok()
            );
            // Clean cases also prove immediate same-attachment reuse. A losing
            // running supplier still incurs its body count and missing join.
            // Direct and helped suppliers also leave a supervised pool unjoined.
            // The manually held allOf input has no corresponding worker pool.
            let (clean, expected, expected_window) = match case {
                "controls" => (true, 5, case),
                "accessor" => (true, 1, case),
                "chain" => (true, 1, case),
                _ if case.starts_with("plain-") => (true, 0, case),
                "skipped-all" | "skipped-pair" => (true, 3, case),
                _ if case.starts_with("skipped-") => (true, 4, case),
                "help-supplier" => (false, 4, case),
                _ if case.starts_with("help-") => (true, 2, case),
                _ if case.starts_with("format-all-") => (true, 0, case),
                _ if case.starts_with("format-") => (true, 1, case),
                _ if case.starts_with("all-") => (false, 3, "0/0/1/false"),
                _ => (false, 3, "0/0/0/false"),
            };
            assert_eq!(window, expected_window);
            assert_eq!((host, refusals, outside), (expected, 0, 0));
            assert_eq!(missing, usize::from(!clean), "{entries:?}");
            let outlived: Vec<_> = entries
                .iter()
                .filter(|(_, key, _)| key == "hotspot#mod thread outlived session()V")
                .collect();
            if case.starts_with("direct-") || case == "help-supplier" {
                assert_eq!(outlived.len(), 1, "{entries:?}");
                assert_eq!(outlived[0].0, ["manual"]);
                assert_eq!(outlived[0].2, 1);
            } else {
                assert!(outlived.is_empty(), "{entries:?}");
            }
            assert_eq!(reason.is_none(), clean);
            assert_eq!(s1::jvm_poisoned().is_none(), clean);
            if clean {
                let _second = reuse?;
                assert!(s1::finish_window(env)?.is_none());
                assert_eq!(s1::close_empty_session()?.0, 0);
            } else {
                assert!(reuse.err().unwrap().contains("JVM poisoned"));
            }
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: every worker exited before the attachment was dropped.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
