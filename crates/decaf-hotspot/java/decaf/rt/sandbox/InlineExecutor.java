package decaf.rt.sandbox;

import java.util.List;
import java.util.Objects;
import java.util.concurrent.AbstractExecutorService;
import java.util.concurrent.Callable;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Future;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;

/** Executor subset that Decaf completes inline. No pool, clock or worker thread. */
class InlineExecutor extends AbstractExecutorService {
    private boolean shutdown;
    private static final ThreadLocal<ModThreads.WeakIdentityMap<ThreadPoolExecutor, InlineExecutor>> CONSTRUCTED =
            ThreadLocal.withInitial(ModThreads.WeakIdentityMap::new);
    private static final ThreadLocal<Boolean> IN_TASK = new ThreadLocal<>();

    static boolean inTask() {
        return IN_TASK.get() != null;
    }

    // There is no Java worker whose identity we could hand to mod code. In particular
    // returning the caller here would let a job rename it or install its own handler.
    static Thread currentThread() {
        if (!inTask()) return Thread.currentThread();
        return (Thread) Boundary.counted("java/lang/Thread", "currentThread",
                "()Ljava/lang/Thread;", Thread.class);
    }

    static void linkPool(ThreadPoolExecutor pool, InlineExecutor executor) {
        CONSTRUCTED.get().put(pool, executor);
    }

    static InlineExecutor forPool(ThreadPoolExecutor pool) {
        InlineExecutor executor = CONSTRUCTED.get().get(pool);
        if (executor == null) linkPool(pool, executor = new InlineExecutor());
        return executor;
    }

    static Object factory(String name, String desc, Object[] args) {
        return switch (name) {
            case "defaultThreadFactory", "privilegedThreadFactory" -> new Factory();
            case "newSingleThreadExecutor", "newCachedThreadPool", "newVirtualThreadPerTaskExecutor" ->
                new InlineExecutor();
            case "newSingleThreadScheduledExecutor" -> new Scheduled();
            case "newFixedThreadPool", "newWorkStealingPool" -> {
                if (args.length > 0 && (int) args[0] <= 0) {
                    throw new IllegalArgumentException("maximumPoolSize must be positive");
                }
                yield new InlineExecutor();
            }
            case "newScheduledThreadPool" -> {
                if ((int) args[0] < 0) throw new IllegalArgumentException();
                yield new Scheduled();
            }
            default -> Boundary.counted("java/util/concurrent/Executors", name, desc, Object.class);
        };
    }

    static final class Factory implements ThreadFactory {
        @Override public Thread newThread(Runnable task) { return new Thread(task); }
    }

    @Override public void execute(Runnable task) {
        Objects.requireNonNull(task);
        if (shutdown) throw new RejectedExecutionException();
        boolean nested = inTask();
        IN_TASK.set(Boolean.TRUE);
        try {
            task.run();
        } finally {
            if (!nested) IN_TASK.remove();
        }
    }

    @Override public <T> Future<T> submit(Callable<T> task) { return complete(task, new CompletableFuture<>()); }
    @Override public <T> Future<T> submit(Runnable task, T result) { return submit(java.util.concurrent.Executors.callable(task, result)); }
    @Override public Future<?> submit(Runnable task) { return submit(task, null); }

    final <T, F extends CompletableFuture<T>> F complete(Callable<T> task, F result) {
        Objects.requireNonNull(task);
        execute(() -> {
            try {
                result.complete(task.call());
            } catch (Throwable e) {
                result.completeExceptionally(e);
            }
        });
        return result;
    }

    @Override public void shutdown() { shutdown = true; }
    @Override public boolean isShutdown() { return shutdown; }
    @Override public boolean isTerminated() { return shutdown; }
    @Override public boolean awaitTermination(long timeout, TimeUnit unit) { return shutdown; }
    @Override public List<Runnable> shutdownNow() { shutdown(); return new java.util.ArrayList<>(); }
    @Override public <T> List<Future<T>> invokeAll(java.util.Collection<? extends Callable<T>> tasks) {
        return countedList("invokeAll", "(Ljava/util/Collection;)Ljava/util/List;");
    }
    @Override public <T> List<Future<T>> invokeAll(java.util.Collection<? extends Callable<T>> tasks, long t, TimeUnit unit) {
        return countedList("invokeAll", "(Ljava/util/Collection;JLjava/util/concurrent/TimeUnit;)Ljava/util/List;");
    }
    private static <T> List<Future<T>> countedList(String name, String desc) {
        Boundary.count("java/util/concurrent/ExecutorService", name, desc);
        return new java.util.ArrayList<>();
    }
    @Override public <T> T invokeAny(java.util.Collection<? extends Callable<T>> tasks) {
        Boundary.count("java/util/concurrent/ExecutorService", "invokeAny", "(Ljava/util/Collection;)Ljava/lang/Object;");
        return null;
    }
    @Override public <T> T invokeAny(java.util.Collection<? extends Callable<T>> tasks, long t, TimeUnit unit) {
        Boundary.count("java/util/concurrent/ExecutorService", "invokeAny",
                "(Ljava/util/Collection;JLjava/util/concurrent/TimeUnit;)Ljava/lang/Object;");
        return null;
    }

    private static final class Scheduled extends InlineExecutor implements ScheduledExecutorService {
        @Override public ScheduledFuture<?> schedule(Runnable task, long delay, TimeUnit unit) {
            return schedule(java.util.concurrent.Executors.callable(task), delay, unit);
        }

        @Override public <T> ScheduledFuture<T> schedule(Callable<T> task, long delay, TimeUnit unit) {
            Objects.requireNonNull(unit);
            return complete(task, new CompleteScheduled<>());
        }

        @Override public ScheduledFuture<?> scheduleAtFixedRate(Runnable task, long delay, long period, TimeUnit unit) {
            return periodic("scheduleAtFixedRate");
        }
        @Override public ScheduledFuture<?> scheduleWithFixedDelay(Runnable task, long delay, long period, TimeUnit unit) {
            return periodic("scheduleWithFixedDelay");
        }

        private ScheduledFuture<?> periodic(String name) {
            Boundary.count("java/util/concurrent/ScheduledExecutorService", name,
                    "(Ljava/lang/Runnable;JJLjava/util/concurrent/TimeUnit;)Ljava/util/concurrent/ScheduledFuture;");
            return null;
        }
    }

    private static final class CompleteScheduled<T> extends CompletableFuture<T> implements ScheduledFuture<T> {
        @Override public long getDelay(TimeUnit unit) {
            Boundary.count("java/util/concurrent/ScheduledFuture", "getDelay", "(Ljava/util/concurrent/TimeUnit;)J");
            return 0;
        }
        @Override public int compareTo(java.util.concurrent.Delayed other) {
            Boundary.count("java/util/concurrent/ScheduledFuture", "compareTo", "(Ljava/util/concurrent/Delayed;)I");
            return 0;
        }
    }
}
