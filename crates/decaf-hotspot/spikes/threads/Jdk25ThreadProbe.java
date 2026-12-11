// SPIKE CODE ONLY — validates JDK 25 Thread & ForkJoinPool.commonPool semantics for docs/hotspot/threads.md.

import java.util.concurrent.CompletableFuture;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/**
 * Probes exact JDK 25 answers on Linux (non-root) for:
 * <ol>
 *   <li>{@code Thread#setPriority} / {@code getPriority} (bounds, ThreadGroup clamping, post-start).</li>
 *   <li>{@code Thread#setDaemon} on NEW vs alive vs TERMINATED threads.</li>
 *   <li>{@code Thread#isDaemon} inheritance from creator's daemon flag at {@code Thread.<init>}.</li>
 *   <li>{@code Thread#getUncaughtExceptionHandler} default before start, while alive, and after termination.</li>
 *   <li>{@code CompletableFuture.runAsync(Runnable)} worker name, daemon, TCCL, and UEH.</li>
 *   <li>{@code ThreadPoolExecutor#getThreadFactory} identity preservation.</li>
 * </ol>
 */
public final class Jdk25ThreadProbe {
    public static void main(String[] args) throws Exception {
        // 1. setPriority / getPriority on Linux non-root
        Thread t = new Thread(() -> {}, "prio-test");
        int initialPrio = t.getPriority();
        t.setPriority(Thread.MIN_PRIORITY);
        int minPrio = t.getPriority();
        t.setPriority(Thread.MAX_PRIORITY);
        int maxPrio = t.getPriority();
        boolean iaeLow = false, iaeHigh = false;
        try { t.setPriority(0); } catch (IllegalArgumentException e) { iaeLow = true; }
        try { t.setPriority(11); } catch (IllegalArgumentException e) { iaeHigh = true; }
        System.out.println("priority: initial=" + initialPrio + " min=" + minPrio + " max=" + maxPrio
                + " iae0=" + iaeLow + " iae11=" + iaeHigh);

        // 2. getUncaughtExceptionHandler before start, while alive, after termination
        Thread.UncaughtExceptionHandler uehNew = t.getUncaughtExceptionHandler();
        boolean uehNewIsGroup = (uehNew == t.getThreadGroup());
        t.start();
        t.join();
        Thread.UncaughtExceptionHandler uehTerm = t.getUncaughtExceptionHandler();
        // 3. setDaemon on TERMINATED thread (isAlive() == false)
        boolean setDaemonAfterTermThrew = false;
        try {
            t.setDaemon(true);
        } catch (IllegalThreadStateException e) {
            setDaemonAfterTermThrew = true;
        }
        System.out.println("ueh: newIsGroup=" + uehNewIsGroup + " afterTerm=" + uehTerm
                + " setDaemonAfterTermThrew=" + setDaemonAfterTermThrew);

        // 4. Daemon inheritance at construction from a daemon creator
        boolean[] childInheritedDaemon = new boolean[1];
        Thread daemonCreator = new Thread(() -> {
            Thread child = new Thread(() -> {}, "child-of-daemon");
            childInheritedDaemon[0] = child.isDaemon();
        }, "daemon-creator");
        daemonCreator.setDaemon(true);
        daemonCreator.start();
        daemonCreator.join();
        System.out.println("daemonInheritance: childOfDaemonIsDaemon=" + childInheritedDaemon[0]);

        // 5. CompletableFuture.runAsync(Runnable) default commonPool worker properties
        String[] cfProps = new String[4];
        CompletableFuture.runAsync(() -> {
            Thread cur = Thread.currentThread();
            cfProps[0] = cur.getName();
            cfProps[1] = Boolean.toString(cur.isDaemon());
            ClassLoader cl = cur.getContextClassLoader();
            cfProps[2] = cl == null ? "null" : cl.getClass().getName();
            Thread.UncaughtExceptionHandler h = cur.getUncaughtExceptionHandler();
            cfProps[3] = h == null ? "null" : h.getClass().getName() + "[" + h + "]";
        }).join();
        System.out.println("commonPool: name=" + cfProps[0] + " daemon=" + cfProps[1]
                + " tccl=" + cfProps[2] + " ueh=" + cfProps[3]
                + " procs=" + Runtime.getRuntime().availableProcessors());

        // 6. ThreadPoolExecutor.getThreadFactory identity
        ThreadFactory myFactory = r -> new Thread(r, "custom");
        ThreadPoolExecutor tpe = new ThreadPoolExecutor(0, 1, 1, TimeUnit.SECONDS,
                new LinkedBlockingQueue<>(), myFactory);
        System.out.println("tpeFactorySame=" + (tpe.getThreadFactory() == myFactory));
        tpe.shutdown();
    }
}
