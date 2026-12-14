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

    static <T> void force(CompletableFuture<T> stage, String kind, T value) {
        boolean won = switch (kind) {
            case "value" -> stage.complete(value);
            case "failure" -> stage.completeExceptionally(failure);
            case "cancel" -> stage.cancel(false);
            default -> throw new AssertionError(kind);
        };
        check(won && stage.isDone(), "external completion lost");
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

    public static String run(String scenario) throws Exception {
        ModThreads.pushDispatchOrigin("manual", "main");
        try {
            if (scenario.equals("controls")) {
                controls();
                return "controls";
            }
            String[] parts = scenario.split("-");
            return external(parts[0], parts[1], parts[2]);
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
    let mut cases = vec!["controls".to_string()];
    for shape in ["direct", "all"] {
        for kind in ["value", "failure", "cancel"] {
            for order in ["early", "late", "waiting"] {
                cases.push(format!("{shape}-{kind}-{order}"));
            }
        }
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
            let clean = case == "controls";
            let aggregate = case.starts_with("all-");
            assert_eq!(
                window,
                if clean {
                    "controls"
                } else if aggregate {
                    "0/0/1/false"
                } else {
                    "0/0/0/false"
                }
            );
            // Controls have two body counts, two registrations and one unobserved poll.
            // The missing-join cases charge the body, the missing join and any input poll.
            let expected = if clean { 5 } else { 2 + usize::from(aggregate) };
            assert_eq!((host, refusals, outside), (expected, 0, 0));
            assert_eq!(missing, usize::from(!clean), "{entries:?}");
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
