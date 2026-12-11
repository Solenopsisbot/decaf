// SPIKE CODE ONLY — validates JDK 25 thread invariants for docs/hotspot/threads.md.

import java.util.Collections;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Semaphore;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Validates JDK 25 thread mechanics relevant to Decaf's supervised mod-thread design:
 *
 * <ol>
 *   <li>Logical daemon flag vs JVM daemon enforcement ({@code setDaemon(true)} before {@code start()};
 *       {@code IllegalThreadStateException} after {@code start()}).</li>
 *   <li>{@code Thread} subclasses overriding {@code run()} (matching {@code c2me}'s
 *       {@code WorkerThread} / {@code UrgentWorkerThread} / {@code SingleThreadExecutor}).</li>
 *   <li>Context class loader ({@code TCCL}) inheritance at {@code Thread.<init>} vs
 *       {@code Thread.start()}.</li>
 *   <li>{@code UncaughtExceptionHandler} capture on a {@code Thread} subclass without modifying
 *       {@code run()}.</li>
 *   <li>{@code Semaphore.acquireUninterruptibly()} ignoring {@code Thread.interrupt()}.</li>
 * </ol>
 */
public final class ThreadSemanticsSpike {
    private static final Map<Thread, Boolean> LOGICAL_DAEMON =
            Collections.synchronizedMap(new WeakHashMap<>());

    static final class UninterruptibleWorker extends Thread {
        final Semaphore sem = new Semaphore(0);
        final CountDownLatch entered = new CountDownLatch(1);
        final AtomicReference<ClassLoader> seenTccl = new AtomicReference<>();

        @Override
        public void run() {
            seenTccl.set(Thread.currentThread().getContextClassLoader());
            entered.countDown();
            sem.acquireUninterruptibly();
        }
    }

    /** Helper entry point used by {@code destroy_vm_spike.c}. */
    public static void spawnParkedWorker(boolean forceDaemon) throws InterruptedException {
        UninterruptibleWorker w = new UninterruptibleWorker();
        w.setName(forceDaemon ? "spike-daemon-worker" : "spike-nondaemon-worker");
        if (forceDaemon) {
            w.setDaemon(true);
        }
        w.start();
        w.entered.await();
        // Prove interrupt() does not unblock acquireUninterruptibly():
        w.interrupt();
    }

    public static void main(String[] args) throws Exception {
        ClassLoader custom = new ClassLoader(ThreadSemanticsSpike.class.getClassLoader()) {};
        ClassLoader saved = Thread.currentThread().getContextClassLoader();
        Thread.currentThread().setContextClassLoader(custom);
        UninterruptibleWorker w = new UninterruptibleWorker();
        Thread.currentThread().setContextClassLoader(saved);

        boolean modRequestedDaemon = w.isDaemon();
        LOGICAL_DAEMON.put(w, modRequestedDaemon);
        w.setDaemon(true);
        w.start();
        w.entered.await();

        boolean threwAfterStart = false;
        try {
            w.setDaemon(false);
        } catch (IllegalThreadStateException expected) {
            threwAfterStart = true;
        }

        w.interrupt();
        w.join(100);
        boolean stillAliveAfterInterrupt = w.isAlive();

        AtomicReference<Throwable> caught = new AtomicReference<>();
        CountDownLatch uehDone = new CountDownLatch(1);
        Thread crashing = new Thread("spike-crash") {
            @Override
            public void run() {
                throw new RuntimeException("boom-from-subclass");
            }
        };
        crashing.setDaemon(true);
        crashing.setUncaughtExceptionHandler((t, e) -> {
            caught.set(e);
            uehDone.countDown();
        });
        crashing.start();
        uehDone.await();

        System.out.println("logicalDaemon=" + LOGICAL_DAEMON.get(w)
                + " jvmDaemon=" + w.isDaemon()
                + " threwSetDaemonAfterStart=" + threwAfterStart);
        System.out.println("tcclInheritedAtInit=" + (w.seenTccl.get() == custom));
        System.out.println("acquireUninterruptiblyStillAliveAfterInterrupt=" + stillAliveAfterInterrupt);
        System.out.println("uehCaptured=" + (caught.get() != null ? caught.get().getMessage() : "none"));
        System.out.println("SPIKE_OK");
    }
}
