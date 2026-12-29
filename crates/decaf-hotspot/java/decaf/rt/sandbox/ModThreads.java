package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import decaf.rt.Refused;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.Deque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.StringJoiner;
import java.util.TreeSet;
import java.util.Timer;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.Callable;
import java.util.concurrent.CancellationException;
import java.util.concurrent.CompletionException;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionStage;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.ForkJoinWorkerThread;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.RejectedExecutionHandler;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.Supplier;

/**
 * Stage 1 supervised mod-thread runtime ({@code docs/hotspot/threads.md}).
 *
 * <p>Owns:
 * <ul>
 *   <li>Per-session thread identity ({@code LOGICAL_DAEMON}, {@code EXPLICIT_NAME}, real
 *       dispatch-thread name, wrapper UEH + launch-scoped default UEH, {@code commonPool}
 *       substitute, and {@code Thread#toString} + String fingerprint post-check).</li>
 *   <li>Unified {@code ExecContext} (innermost {@code TaskWindow}, else Java thread key) and
 *       function-level task wrapping publishing {@link TaskOutcome} before returning to
 *       {@code java.base} (B8, M8, M15).</li>
 *   <li>Dispatch-context + attribution-set tracking ({@code dispatching ∪ constructing},
 *       shared-JiJ root ancestors, {@code @MixinMerged}, and Mixin plugin superclass
 *       {@code <clinit>} hooks: M2, M12', M13', m17, m20).</li>
 *   <li>Untimed-blocking observed-completion protocol, per-context {@code observed_by} poll
 *       gating, non-merging timed waits, deterministic mod-requested start cap, window-end
 *       drain/park-or-exit quiescence, and grace-free JVM poison gate (B1''', M9, M14, M16,
 *       M18, M19, M21, m5, m6, m19).</li>
 * </ul>
 */
public final class ModThreads {
    private ModThreads() {}

    // ---- JNI natives (registered by crates/decaf-hotspot/src/sandbox.rs) --------------------

    private static native boolean bindWorkerNative(
            long sessionId, long threadKey, String[] modIds, String stage, String threadName);

    private static native void enterTaskWindowNative(
            long sessionId, long taskId, String[] modIds, String stage, String threadName);

    private static native Object[] exitTaskWindowNative(long sessionId, long taskId);

    private static native Object[] readThreadOutcomeNative(long sessionId, long threadKey);

    private static native int mergeOutcomeNative(
            long sessionId, long countedDelta, String[] refusals);

    private static native void recordAttributedCountNative(
            long sessionId, String[] modIds, String owner, String name, String desc,
            boolean fileInert);

    private static native void setTeardownInProgressNative(long sessionId, boolean inProgress, long[] targets);

    private static native void markJvmPoisonedNative(String reason);

    private static native String jvmPoisonedReasonNative();

    private static native boolean isSessionActiveNative();

    private static native long currentExecContextIdNative();

    private static native boolean waitInFlightWorkerNatives(long timeoutMs);

    private static native int modelledProcessorsNative();
    private static native Thread timerThreadNative(Timer timer);
    private static native void fileEdgeNative(long context, boolean observed);
    /** {@code task} is submitted to the single-thread executor {@code pool}, or starts on its one worker. */
    private static native void filePoolEdgeNative(long pool, long task, boolean started);
    /** Mixin's selection waits for {@code task}, or has ended (0). */
    private static native void fileAwaitedNative(long task);
    /** Whether this launch may hold its bootstrap effects, so that an awaited count's proof matters. */
    private static native boolean holdAsksAwaitedNative();
    static boolean holdAsked() { return holdAsksAwaitedNative(); }
    /** {@link #recordAttributedCountNative} for a delayed task whose proof {@link #closeSelection} brings. */
    private static native void recordAwaitedCountNative(long sessionId, String[] modIds, long taskId);
    /** The proof for {@code taskId}'s count. False means that there is none. */
    private static native void settleAwaitedCountNative(long taskId, boolean proven);

    // ---- Constants & budgets ----------------------------------------------------------------

    private static final int DEFAULT_MAX_MOD_THREADS = 64;
    private static final int HARD_SAFETY_FUSE_WORKERS = 512;
    private static final long DETACHED_DRAIN_NANOS = TimeUnit.MILLISECONDS.toNanos(400);
    private static final long DEFAULT_DRAIN_NANOS = TimeUnit.MILLISECONDS.toNanos(1_000);
    private static final long DRAIN_POLL_MS = 2L;
    private static final long DEFAULT_NATIVE_DRAIN_MS = 250L;

    /** Shared lock guarding WeakIdentityMaps and per-session registries. Never held across JNI. */
    private static final Object STATE_LOCK = new Object();

    // ---- Session state ----------------------------------------------------------------------

    private static volatile long currentSessionId = 0L;
    private static volatile Thread dispatchThread;
    // Written under STATE_LOCK; volatile so admit() can read it before any side effect.
    private static volatile boolean accepting;
    private static long closeDeadline;
    private static int admissions;
    // A ThreadPoolExecutor calls its factory before rechecking shutdown.
    // Keep candidates strong only until that particular execute() returns.
    private record Candidate(Thread thread, PoolWorker record) {}
    private record Submission(TrackedTask task, Submission previous, List<Candidate> candidates) {}
    private static final ThreadLocal<Submission> SUBMISSION = new ThreadLocal<>();
    private static final AtomicLong NEXT_THREAD_KEY = new AtomicLong(1L);
    private static final AtomicLong NEXT_TASK_ID = new AtomicLong(1L);
    private static final AtomicLong NEXT_ORDERED_POOL = new AtomicLong(1L);
    private static final AtomicInteger MOD_REQUESTED_STARTS = new AtomicInteger(0);
    private static final AtomicInteger HARD_WORKER_COUNT = new AtomicInteger(0);
    private static volatile int maxModThreads = readMaxModThreads();

    /** Launch-scoped default UEH (Stage 1: never mutates JVM-global Thread.setDefaultUncaughtExceptionHandler). */
    private static volatile Thread.UncaughtExceptionHandler sessionDefaultUeh;

    /** Per-launch substitute for {@code ForkJoinPool.commonPool()}. */
    private static volatile ForkJoinPool launchCommonPool;

    // ---- Identity & metadata tables (guarded by STATE_LOCK) ---------------------------------

    // Hooks run even between a subclass's super() and its field initializers. No map
    // operation may invoke a key's virtual hashCode or equals, including queue removal.
    static final class WeakIdentityMap<K, V> {
        private static final class Key<K> extends WeakReference<K> {
            final int hash;
            Key(K key, ReferenceQueue<K> queue) {
                super(key, queue);
                hash = System.identityHashCode(key);
            }
            @Override public int hashCode() { return hash; }
            @Override public boolean equals(Object other) {
                if (other == this) return true;
                K key = get();
                return key != null && other instanceof Key<?> k && key == k.get();
            }
        }

        private final HashMap<Key<K>, V> entries = new HashMap<>();
        private final ReferenceQueue<K> dead = new ReferenceQueue<>();

        private void drain() {
            for (var key = dead.poll(); key != null; key = dead.poll()) entries.remove(key);
        }
        V get(K key) {
            drain();
            return entries.get(new Key<>(key, null));
        }
        boolean containsKey(K key) { return get(key) != null; }
        void put(K key, V value) {
            drain();
            entries.put(new Key<>(key, dead), value);
        }
        void remove(K key) {
            drain();
            entries.remove(new Key<>(key, null));
        }
        void clear() {
            entries.clear();
            drain();
        }
    }

    private static final WeakIdentityMap<Thread, Boolean> LOGICAL_DAEMON = new WeakIdentityMap<>();
    private static final WeakIdentityMap<Thread, Boolean> EXPLICIT_NAME = new WeakIdentityMap<>();
    private static final WeakIdentityMap<Thread, ThreadTag> THREAD_TAGS = new WeakIdentityMap<>();
    private static final WeakIdentityMap<Thread, Thread.UncaughtExceptionHandler> MOD_UEH =
            new WeakIdentityMap<>();
    private static final WeakIdentityMap<ThreadFactory, ThreadFactory> UNWRAPPED_FACTORIES =
            new WeakIdentityMap<>();
    private static final WeakIdentityMap<Thread, Boolean> COMMON_POOL_WORKERS = new WeakIdentityMap<>();

    // ---- Active-session tracked threads, tasks, pools, and futures (guarded by STATE_LOCK) --

    private static final List<SupervisedThread> SESSION_THREADS = new ArrayList<>();
    private static final Map<Timer, SupervisedThread> TIMERS = new java.util.IdentityHashMap<>();
    private static final List<SupervisedPool> SESSION_POOLS = new ArrayList<>();
    private static final List<TrackedTask> SESSION_TASKS = new ArrayList<>();
    private static final List<TrackedScheduledTask> SESSION_SCHEDULED_TASKS = new ArrayList<>();
    /** The tasks {@link #closeSelection} waits for, or null outside Mixin's selection. */
    private static List<AwaitedTask> selectionTasks;
    /** Whether {@link #closeSelection} proves the counts of such tasks. Only then is any of it recorded. */
    private static volatile boolean selectionProves;
    /** A stage on a future Decaf does not track may still run: no proof holds in this session. */
    private static volatile boolean untrackedStage;

    /** Future/CompletableFuture -> TrackedTask metadata (identity-keyed). */
    private static final WeakIdentityMap<Object, TrackedTask> FUTURE_TASKS = new WeakIdentityMap<>();
    /** Thread -> SupervisedThread record for raw mod threads. */
    private static final WeakIdentityMap<Thread, SupervisedThread> THREAD_RECORDS = new WeakIdentityMap<>();
    /** Latch -> list of tasks/threads whose completion releases that latch (for await tracking). */
    private static final WeakIdentityMap<CountDownLatch, List<TrackedTask>> LATCH_TASKS =
            new WeakIdentityMap<>();
    /** Pool -> SupervisedPool metadata. */
    private static final WeakIdentityMap<Object, SupervisedPool> POOL_RECORDS = new WeakIdentityMap<>();

    // ---- Attribution tables (M2, M12', M13', m17, m20) --------------------------------------

    /** Jar URL / normalized path -> sorted immutable set of surviving root ancestor mod IDs. */
    private static final ConcurrentHashMap<String, Set<String>> JAR_OWNER_MODS =
            new ConcurrentHashMap<>();
    /** Explicit stand-ins used only by trusted Stage 1 probes without a defining jar. */
    private static final ConcurrentHashMap<String, Set<String>> TEST_CLASS_OWNERS =
            new ConcurrentHashMap<>();
    /** One Mixin selection per launch. Never retain its defining loader across sessions. */
    private static final ConcurrentHashMap<String, Set<String>> PLUGIN_CLASS_MODS =
            new ConcurrentHashMap<>();
    private static volatile java.lang.ref.WeakReference<ClassLoader> pluginLoader =
            new java.lang.ref.WeakReference<>(null);

    // Populated at definition, independent of the order in which same-named classes are queried.
    private static final class ClassOwners {
        volatile Set<String> roots = Set.of();
        volatile Map<String, String> merged = Map.of();
        volatile ModClassLoader.ConstructorCalls constructors;
    }
    private static final ClassValue<ClassOwners> CLASS_OWNER_MODS = new ClassValue<>() {
        @Override protected ClassOwners computeValue(Class<?> type) { return new ClassOwners(); }
    };

    private static final StackWalker STACK = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);
    private record Dispatch(Origin origin, long depth, boolean pluginLoad, ModClassLoader serverLoader) {
        // Skip capture and its caller (push... or TaskFrame.<init>). The remaining frames
        // include the boundary containing the callback, Class.forName or task body.
        static Dispatch capture(Origin origin, boolean pluginLoad) {
            long depth = PLUGIN_CLASS_MODS.isEmpty() ? 0 : STACK.walk(s -> s.skip(2).count());
            return new Dispatch(origin, depth, pluginLoad, null);
        }
    }
    private static final ThreadLocal<Deque<Dispatch>> DISPATCH_CONTEXT =
            ThreadLocal.withInitial(ArrayDeque::new);

    /** Per-thread Java mirror of active TaskWindow depth (fast-path for Bridge.requireAdmitted, B8(c)). */
    private static final ThreadLocal<Deque<TaskFrame>> JAVA_TASK_WINDOWS =
            ThreadLocal.withInitial(ArrayDeque::new);

    /** Per-ExecContext set of tracked future/task IDs observed via untimed blocking edges (B1''', B8). */
    private static final ConcurrentHashMap<Long, Set<Long>> CONTEXT_OBSERVED_FUTURES =
            new ConcurrentHashMap<>();

    /** Only the owning ExecContext writes these. A raw thread's joiner reads after termination. */
    private static final ConcurrentHashMap<Long, Merges> CONTEXT_MERGES = new ConcurrentHashMap<>();

    /** Per-future already-counted poll/non-async-registration keys (counted once per future, B1'''). */
    private static final Set<String> COUNTED_FUTURE_POLLS = ConcurrentHashMap.newKeySet();

    /** Reference class for Executors.defaultThreadFactory() detection without reflection (m8). */
    private static final Class<?> DEFAULT_THREAD_FACTORY_CLASS =
            Executors.defaultThreadFactory().getClass();

    // ---- Data types -------------------------------------------------------------------------

    public record Origin(Set<String> modIds, String stage) {
        public Origin {
            TreeSet<String> sorted = new TreeSet<>();
            if (modIds != null) {
                for (String id : modIds) {
                    if (id != null && !id.isEmpty()) sorted.add(id);
                }
            }
            modIds = Collections.unmodifiableSet(sorted);
            stage = stage == null ? "" : stage;
        }

        public String[] modIdsArray() {
            return modIds.toArray(String[]::new);
        }

        public Origin union(Set<String> extra) {
            if (extra == null || extra.isEmpty()) return this;
            TreeSet<String> merged = new TreeSet<>(modIds);
            merged.addAll(extra);
            return new Origin(merged, stage);
        }
    }

    static final class ThreadTag {
        final long sessionId;
        final long threadKey;
        final Origin origin;
        volatile boolean bound;
        volatile boolean poolWorker;
        volatile boolean rawStarted;
        int startCalls; // guarded by this tag, never by the mod-visible Thread
        /** Set only while {@link #selectionProves}: this pool worker runs nothing but its pool's own loop. */
        volatile boolean bare;
        volatile WorkerExit exit;

        ThreadTag(long sessionId, long threadKey, Origin origin) {
            this.sessionId = sessionId;
            this.threadKey = threadKey;
            this.origin = origin;
        }
    }

    // A custom factory can still run user code after the pool runnable returns.
    // Only the worker's own ledger is relevant here, not the tasks it executed.
    private record WorkerExit(long counted, int refusals) {
        static WorkerExit snapshot(ThreadTag tag) {
            Object[] raw = readThreadOutcomeNative(tag.sessionId, tag.threadKey);
            if (raw == null || raw.length != 2 || !(raw[0] instanceof Long count)
                    || !(raw[1] instanceof String[] messages)) return null;
            // A successful join imports the observed task's ledger into this
            // context. Only operations emitted by the worker dirty its exit.
            long own = count;
            int refusals = messages.length;
            Merges imports = CONTEXT_MERGES.get(tag.threadKey);
            if (imports != null) {
                for (long n : imports.counts.values()) own -= n;
                refusals -= imports.refusalSources.size();
            }
            return own < 0 || refusals < 0 ? null : new WorkerExit(own, refusals);
        }
    }

    static final class TaskFrame {
        final long sessionId;
        final long taskId;
        final Origin origin;

        final int dispatchDepth = DISPATCH_CONTEXT.get().size();
        final Dispatch dispatch;
        /** The task, if its count waits for {@link #provenComplete}. */
        TrackedTask proving;

        TaskFrame(long sessionId, long taskId, Origin origin) {
            this.dispatch = Dispatch.capture(origin, false);
            this.sessionId = sessionId;
            this.taskId = taskId;
            this.origin = origin;
        }
    }

    /** Native snapshots are inclusive. Preserve each imported count and each refusal's
     * source so overlapping joins filter by identity, never by text or by a poll permission. */
    private static final class Merges {
        final Set<Long> traversed = new HashSet<>();
        final Map<Long, Long> counts = new HashMap<>();
        final Map<Integer, Long> refusalSources = new HashMap<>();

        void merge(long sessionId, TaskOutcome out) {
            long delta = 0;
            for (var entry : out.counts.entrySet()) {
                if (!counts.containsKey(entry.getKey())) delta += entry.getValue();
            }
            List<String> fresh = new ArrayList<>();
            for (int i = 0; i < out.refusals.length; i++) {
                if (!counts.containsKey(out.refusalSources[i])) fresh.add(out.refusals[i]);
            }
            if (delta == 0 && fresh.isEmpty()) return;
            int offset = mergeOutcomeNative(sessionId, delta, fresh.toArray(String[]::new));
            if (offset < 0) throw new IllegalStateException("cannot merge task outcome");
            for (long id : out.refusalSources) {
                if (!counts.containsKey(id)) refusalSources.put(offset++, id);
            }
            counts.putAll(out.counts);
        }
    }

    public static final class TaskOutcome {
        final long countedCalls;
        final Map<Long, Long> counts;
        final String[] refusals;
        final long[] refusalSources;
        final Set<Long> observedFutures;

        TaskOutcome(long taskId, long ctx, Object[] raw) {
            if (raw == null || raw.length != 2 || !(raw[0] instanceof Long total)
                    || !(raw[1] instanceof String[] messages)) {
                throw new IllegalStateException("missing task window snapshot");
            }
            countedCalls = total;
            refusals = messages;
            refusalSources = new long[messages.length];
            java.util.Arrays.fill(refusalSources, taskId);
            Map<Long, Long> sources = new HashMap<>();
            long own = countedCalls;
            Merges merged = CONTEXT_MERGES.get(ctx);
            if (merged != null) {
                sources.putAll(merged.counts);
                for (long n : sources.values()) own -= n;
                merged.refusalSources.forEach((index, id) -> refusalSources[index] = id);
            }
            if (own < 0) throw new IllegalStateException("invalid task window count");
            if (own != 0 || messages.length != 0) sources.put(taskId, own);
            counts = Map.copyOf(sources);
            observedFutures = observations(ctx);
        }
    }

    private enum Body { REGISTERED, RUNNING, PUBLISHED, SKIPPED, FAILED }

    private record Upstream(CompletableFuture<?> future, TrackedTask task) {}

    static final class TrackedTask {
        final long sessionId;
        final long taskId;
        final Origin origin;
        final List<Upstream> upstreams;
        final boolean observesUpstreams;
        /** Published in finally BEFORE returning to java.base (M8). */
        final AtomicReference<TaskOutcome> outcome = new AtomicReference<>();
        final AtomicReference<Body> body = new AtomicReference<>(Body.REGISTERED);
        /** Published before the visible result. An external winner carries no body or parent edge. */
        volatile boolean externallyCompleted;
        /** Terminal signal for the drain. No Stage 1 hook submits an opaque FutureTask. */
        final CountDownLatch epilogueDone = new CountDownLatch(1);
        /** Direct observers. Transitive and inherited permissions also live in the context set. */
        final Set<Long> observedBy = ConcurrentHashMap.newKeySet();
        /** True once any session ExecContext has observed completion via an untimed blocking edge (B1'''). */
        final AtomicBoolean completedObserved = new AtomicBoolean(false);
        /** True if this task was ever started/submitted to a worker. */
        final AtomicBoolean started = new AtomicBoolean(false);
        /** Optional associated Thread (for raw supervised threads). */
        volatile SupervisedPool pool;
        volatile boolean rejected;
        volatile boolean fireAndForget;
        volatile Thread rawThread;
        /** Optional associated threadKey (for raw supervised threads). */
        volatile long rawThreadKey;
        /** Its count waits for {@link #provenComplete}. Set before the pool sees it. */
        volatile boolean proving;
        /** For a {@link #proving} task: the worker that ran the body, or null for any other thread. */
        volatile ThreadTag ranOn;
        /** For a {@link #proving} task: the body handed over work that its own end does not cover. */
        volatile boolean leftWork;

        TrackedTask(long sessionId, long taskId, Origin origin,
                    List<Upstream> upstreams, boolean observesUpstreams) {
            this.sessionId = sessionId;
            this.taskId = taskId;
            this.origin = origin;
            this.upstreams = upstreams == null ? List.of() : List.copyOf(upstreams);
            this.observesUpstreams = observesUpstreams;
        }

        void skipIfPending() {
            if (body.compareAndSet(Body.REGISTERED, Body.SKIPPED)) epilogueDone.countDown();
        }

        void publishOutcome(TaskOutcome out) {
            outcome.compareAndSet(null, out);
            body.set(Body.PUBLISHED);
            epilogueDone.countDown();
        }
    }

    static final class SupervisedThread {
        final Thread thread;
        final ThreadTag tag;
        final TrackedTask task;

        SupervisedThread(Thread thread, ThreadTag tag, TrackedTask task) {
            this.thread = thread;
            this.tag = tag;
            this.task = task;
        }
    }

    /**
     * A task {@link #closeSelection} waits for. {@code pool} is null unless its count waits for the proof.
     */
    private record AwaitedTask(Future<?> future, TrackedTask task, SupervisedPool pool) {}

    static final class TrackedScheduledTask {
        final long sessionId;
        final Origin origin;
        final ScheduledFuture<?> future;
        final boolean periodic;
        final boolean delayed;

        TrackedScheduledTask(long sessionId, Origin origin, ScheduledFuture<?> future,
                             boolean periodic, boolean delayed) {
            this.sessionId = sessionId;
            this.origin = origin;
            this.future = future;
            this.periodic = periodic;
            this.delayed = delayed;
        }
    }

    // Keep the evidence through classification, independently of collection
    // of terminated Thread objects. ThreadTag has no reference to the thread.
    private record PoolWorker(WeakReference<Thread> thread, ThreadTag tag) {
        PoolWorker(Thread thread, ThreadTag tag) { this(new WeakReference<>(thread), tag); }
    }

    static final class SupervisedPool {
        final long sessionId;
        ExecutorService pool;
        final Origin origin;
        final boolean isForkJoin;
        final boolean unbounded;
        final boolean saturable;
        final List<PoolWorker> workers = new ArrayList<>();
        boolean quiescent;
        volatile boolean trustedFactory = true;
        /** Nonzero for {@code Executors.newSingleThreadExecutor} alone. The mod holds only the
         * JDK's wrapper, so nothing can give the pool a second thread or another queue. */
        volatile long orderedId;
        /**
         * The JDK runs the submissions of such an executor in order only while it keeps its first
         * worker. When a command throws out of {@code execute}, that worker dies, and a submission
         * made before its replacement starts runs ahead of the queue. A factory that answers null
         * strands a command in the same way. Each needs a second factory call, made before any later
         * task can run, so every task after it sees the count.
         */
        final AtomicInteger factoryCalls = new AtomicInteger();
        final Set<String> saturationKeys = ConcurrentHashMap.newKeySet();
        void submission(String key) {
            if (saturable && saturationKeys.add(key))
                countThreadProtocol("hotspot", "saturable pool submission " + key, "()V");
        }

        SupervisedPool(long sessionId, ExecutorService pool, Origin origin,
                       boolean isForkJoin, boolean unbounded, boolean saturable) {
            this.sessionId = sessionId;
            this.pool = pool;
            this.origin = origin;
            this.isForkJoin = isForkJoin;
            this.unbounded = unbounded;
            this.saturable = saturable;
        }
    }

    /** CommonPoolWorker subclass without overriding run/onStart/onTermination (m9). */
    private static final class CommonPoolWorker extends ForkJoinWorkerThread {
        CommonPoolWorker(ForkJoinPool pool) {
            super(pool);
        }
    }

    // ---- Helpers ----------------------------------------------------------------------------

    private static int readMaxModThreads() {
        String env = System.getenv("DECAF_MAX_MOD_THREADS");
        if (env != null && !env.isEmpty()) {
            try {
                int v = Integer.parseInt(env.trim());
                if (v > 0) return v;
            } catch (NumberFormatException ignored) {}
        }
        String prop = System.getProperty("decaf.max.mod.threads");
        if (prop != null && !prop.isEmpty()) {
            try {
                int v = Integer.parseInt(prop.trim());
                if (v > 0) return v;
            } catch (NumberFormatException ignored) {}
        }
        return DEFAULT_MAX_MOD_THREADS;
    }

    private static boolean testHooksEnabled() {
        return "1".equals(System.getProperty("decaf.threads.test.hooks"))
                || Boolean.getBoolean("decaf.threads.test.hooks");
    }

    private static void requireTestHooks() {
        if (!testHooksEnabled()) {
            throw new Refused("ModThreads test hooks are disabled");
        }
    }

    /** The session's own thread, outside every task window. Other threads may be running. */
    static boolean onDispatch() {
        return Thread.currentThread() == dispatchThread && !inTaskWindow() && !InlineExecutor.inTask();
    }

    /** Leave counted operations on workers and inside task windows on their normal count path. */
    static boolean onDispatchOutsideTask() {
        if (!onDispatch()) return false;
        synchronized (STATE_LOCK) {
            return admissions == 0 && SESSION_THREADS.isEmpty() && SESSION_POOLS.isEmpty()
                    && SESSION_TASKS.isEmpty() && SESSION_SCHEDULED_TASKS.isEmpty();
        }
    }

    public static boolean inTaskWindow() {
        Deque<TaskFrame> stack = JAVA_TASK_WINDOWS.get();
        return stack != null && !stack.isEmpty();
    }

    public static boolean isCommonPoolWorkerClass(Class<?> type) {
        return type == CommonPoolWorker.class;
    }

    /** Check whether the JVM was poisoned by a previous session's unjoined/surviving threads (B1''', M5). */
    public static void checkJvmReusable() {
        String why = jvmPoisonedReasonNative();
        if (why != null) {
            throw new Refused("JVM poisoned by unjoined/surviving mod thread(s): " + why);
        }
    }

    // ---- Session lifecycle ------------------------------------------------------------------

    /** Called by Rust on bridge session open (after bindDispatchThread). */
    public static void onSessionOpen(long sessionId) {
        Thread cur = Thread.currentThread();
        synchronized (STATE_LOCK) {
            if (currentSessionId == sessionId && dispatchThread == cur) return;
            if (currentSessionId != 0 || !SESSION_THREADS.isEmpty() || !SESSION_POOLS.isEmpty()) {
                throw new IllegalStateException("previous supervision window not retired");
            }
            accepting = true;
            admissions = 0;
            closeDeadline = 0;
            currentSessionId = sessionId;
            dispatchThread = cur;
            maxModThreads = readMaxModThreads();
            MOD_REQUESTED_STARTS.set(0);
            HARD_WORKER_COUNT.set(0);
            sessionDefaultUeh = null;
            launchCommonPool = null;

            LOGICAL_DAEMON.clear();
            EXPLICIT_NAME.clear();
            THREAD_TAGS.clear();
            MOD_UEH.clear();
            COMMON_POOL_WORKERS.clear();
            UNWRAPPED_FACTORIES.clear();
            clientBeforeGame = false;
            // Register dispatch thread's logical daemon flag as false (m8).
            LOGICAL_DAEMON.put(cur, Boolean.FALSE);

            SESSION_THREADS.clear();
            TIMERS.clear();
            SESSION_POOLS.clear();
            SESSION_TASKS.clear();
            SESSION_SCHEDULED_TASKS.clear();
            selectionTasks = null;
            selectionProves = false;
            untrackedStage = false;
            FUTURE_TASKS.clear();
            THREAD_RECORDS.clear();
            LATCH_TASKS.clear();
            POOL_RECORDS.clear();
        }
        registerJarOwners(null, null);
        clearPluginMods();
        CONTEXT_OBSERVED_FUTURES.clear();
        CONTEXT_MERGES.clear();
        COUNTED_FUTURE_POLLS.clear();
        DISPATCH_CONTEXT.get().clear();
        JAVA_TASK_WINDOWS.get().clear();
    }

    /** Invalidate both explicit and inferred dispatch identity before Bridge restores the name.
     * Keep worker tags until their late diagnostics have been routed to the original ledger. */
    public static void clearDispatch(Thread thread) {
        synchronized (STATE_LOCK) {
            if (thread == null || dispatchThread != thread) return;
            EXPLICIT_NAME.remove(thread);
            MOD_UEH.remove(thread);
            LOGICAL_DAEMON.remove(thread);
            dispatchThread = null;
            clientEntry = false;
            currentSessionId = 0;
            sessionDefaultUeh = null;
        }
    }

    /** Only after restoreDispatchName has inspected the supervised workers.
     * A poisoned survivor may still own the dispatch Thread monitor. */
    public static void releaseRetiredWindow() {
        synchronized (STATE_LOCK) {
            if (releaseOnClose) {
                releaseOnClose = false;
                releaseSession();
            }
        }
    }

    /** A client changes its thread name between preLaunch and game entrypoints.
     * A rename during Mixin selection no longer tells us its name after that point. */
    private static boolean clientBeforeGame;
    private static boolean clientEntry;

    // Only the verified game entrypoint call owns this scope. Do not rename a shared
    // Java thread under STATE_LOCK or block on a monitor that a worker could hold.
    public static void clientEntrypoint(boolean verified) {
        synchronized (STATE_LOCK) {
            if (Thread.currentThread() == dispatchThread) {
                clientEntry = verified && !clientBeforeGame && SystemProperties.clientPlayLaunch();
            }
        }
    }

    public static void setClientBeforeGame(boolean client) {
        synchronized (STATE_LOCK) {
            clientBeforeGame = client;
            clientEntry = false;
        }
    }

    public static void enterFabricPhase(String kind) {
        synchronized (STATE_LOCK) {
            if (dispatchThread == Thread.currentThread() && clientBeforeGame
                    && ("main".equals(kind) || "client".equals(kind))) {
                clientBeforeGame = false;
                EXPLICIT_NAME.remove(dispatchThread);
            }
        }
    }

    // ---- Attribution registry & dispatch context (M2, M12', M13', m10, m17, m20) ------------

    /**
     * Register the sorted surviving root ancestor mod IDs for each jar path in {@code Plan.paths}
     * (M13'). {@code ownerLists[i]} is a comma-separated list of sorted root mod IDs for
     * {@code jarPaths[i]}.
     */
    public static void registerJarOwners(String[] jarPaths, String[] ownerLists) {
        JAR_OWNER_MODS.clear();
        TEST_CLASS_OWNERS.clear();
        if (jarPaths == null || ownerLists == null) return;
        int n = Math.min(jarPaths.length, ownerLists.length);
        for (int i = 0; i < n; i++) {
            String path = normalizeJarKey(jarPaths[i]);
            Set<String> mods = parseModList(ownerLists[i]);
            if (path != null && !mods.isEmpty()) {
                JAR_OWNER_MODS.put(path, mods);
            }
        }
    }

    public static Map<String, Set<String>> jarOwnerSnapshot() {
        return Map.copyOf(JAR_OWNER_MODS);
    }

    private static Set<String> jarOwners(ClassLoader loader, String location) {
        String key = normalizeJarKey(location);
        if (key == null) return Set.of();
        return loader instanceof ModClassLoader mod
                ? mod.ownersOfJar(key) : JAR_OWNER_MODS.getOrDefault(key, Set.of());
    }

    public static void recordClassOwner(Class<?> definedClass, String jarLocation) {
        CLASS_OWNER_MODS.get(definedClass).roots = jarOwners(definedClass.getClassLoader(), jarLocation);
    }

    public static void recordMergedOwners(Class<?> definedClass, Map<String, String> merged) {
        CLASS_OWNER_MODS.get(definedClass).merged = Map.copyOf(merged);
    }

    /** Service.classBytes uses this same resource lookup. Never try to define the mixin. */
    private static Set<String> resourceOwners(ClassLoader loader, String internalName) {
        if (internalName == null || internalName.isEmpty()) return Set.of();
        if (loader != null && !internalName.startsWith("/")
                && !internalName.contains("//") && internalName.indexOf('\\') < 0
                && internalName.indexOf('#') < 0 && internalName.indexOf('?') < 0
                && internalName.indexOf('%') < 0) {
            java.net.URL url = loader.getResource(internalName + ".class");
            if (url != null) return jarOwners(loader, url.toString());
        }
        return TEST_CLASS_OWNERS.getOrDefault(internalName, Set.of());
    }

    /** Synthetic names for the standalone trusted probes only. */
    public static void registerClassOwners(String internalClassName, String[] modIds) {
        requireTestHooks();
        if (internalClassName == null || modIds == null) return;
        TreeSet<String> sorted = new TreeSet<>();
        for (String id : modIds) {
            if (id != null && !id.isEmpty()) sorted.add(id);
        }
        if (!sorted.isEmpty()) {
            TEST_CLASS_OWNERS.put(internalClassName.replace('.', '/'),
                    Collections.unmodifiableSet(sorted));
        }
    }

    /** Register Mixin plugin class -> sorted set of mod IDs declaring that plugin (M12', m20). */
    public static void registerPluginMods(ClassLoader loader, String pluginBinaryOrInternalName,
            Collection<String> modIds) {
        if (loader != pluginLoader.get()) {
            PLUGIN_CLASS_MODS.clear();
            pluginLoader = new java.lang.ref.WeakReference<>(loader);
        }
        if (pluginBinaryOrInternalName == null || modIds == null) return;
        String key = pluginBinaryOrInternalName.replace('.', '/');
        PLUGIN_CLASS_MODS.compute(key, (k, existing) -> {
            TreeSet<String> merged = existing == null ? new TreeSet<>() : new TreeSet<>(existing);
            for (String id : modIds) {
                if (id != null && !id.isEmpty()) merged.add(id);
            }
            return Collections.unmodifiableSet(merged);
        });
    }

    public static void clearPluginMods() {
        PLUGIN_CLASS_MODS.clear();
        pluginLoader.clear();
    }

    private static Set<String> pluginModsFor(ClassLoader loader, String pluginBinaryOrInternalName) {
        if (loader == null || loader != pluginLoader.get()) return Set.of();
        if (pluginBinaryOrInternalName == null) return Set.of();
        Set<String> mods = PLUGIN_CLASS_MODS.get(pluginBinaryOrInternalName.replace('.', '/'));
        return mods == null ? Set.of() : mods;
    }

    // A non-plugin can sit between two registered constructors. Define-time superclass
    // loading ensures that such an intermediate class inherits this marker too.
    public static boolean inPluginHierarchy(Class<?> type) {
        if (type.getClassLoader() != pluginLoader.get()) return false;
        Class<?> parent = type.getSuperclass();
        return !pluginModsFor(type.getClassLoader(), type.getName()).isEmpty()
                || parent != null && CLASS_OWNER_MODS.get(parent).constructors != null;
    }

    public static void recordConstructorCalls(Class<?> type, ModClassLoader.ConstructorCalls calls) {
        CLASS_OWNER_MODS.get(type).constructors = calls;
    }

    public static Set<String> ownerModsOf(Class<?> cls) {
        return cls == null ? Set.of() : CLASS_OWNER_MODS.get(cls).roots;
    }

    /** Push a dispatch-context origin onto the current thread (entrypoints, Mixin plugin load/callbacks). */
    public static void pushDispatchOrigin(Collection<String> modIds, String stage) {
        DISPATCH_CONTEXT.get().push(Dispatch.capture(new Origin(
                modIds == null ? Set.of() : new TreeSet<>(modIds), stage), false));
    }

    /** Convenience overload for single-mod dispatch contexts (entrypoints). */
    public static void pushDispatchOrigin(String modId, String stage) {
        DISPATCH_CONTEXT.get().push(Dispatch.capture(new Origin(
                (modId == null || modId.isEmpty()) ? Set.of() : Set.of(modId), stage), false));
    }

    /** Only Entrypoints.invoke for an actual default-adapter server class, never a member or stage label. */
    public static void pushServerClassOrigin(String provider, ModClassLoader loader) {
        Dispatch d = Dispatch.capture(new Origin(Set.of(provider), "server"), false);
        DISPATCH_CONTEXT.get().push(new Dispatch(d.origin(), d.depth(), false, loader));
    }

    /** P1-C: tracks whether each nested {@link #pushPluginOrigin} also pushed a {@link #DISPATCH_CONTEXT} frame. */
    private static final ThreadLocal<Deque<Boolean>> PLUGIN_DISPATCH_PUSHED =
            ThreadLocal.withInitial(ArrayDeque::new);

    private static boolean isMixinConfigPlugin(Class<?> type) {
        for (Class<?> cur = type; cur != null; cur = cur.getSuperclass()) {
            for (Class<?> iface : cur.getInterfaces()) {
                if (iface.getName().equals("org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin")
                        || isMixinConfigPlugin(iface)) return true;
            }
        }
        return false;
    }

    /**
     * Push Mixin plugin origin resolved dynamically via {@code this.getClass()} so shared library
     * base classes attribute to the concrete subclass's mod(s) (m20). P1-C: always enters
     * {@link PluginCalls} for any {@code IMixinConfigPlugin} callback even when {@code mods} is
     * empty (e.g. a plugin declared in an unlisted parent or late config).
     */
    public static boolean pushPluginOrigin(Class<?> concrete, String callbackName) {
        Set<String> mods = pluginModsFor(concrete.getClassLoader(), concrete.getName());
        if (!mods.isEmpty()) {
            DISPATCH_CONTEXT.get().push(Dispatch.capture(new Origin(mods, "mixin-plugin:" + callbackName), false));
            PLUGIN_DISPATCH_PUSHED.get().push(Boolean.TRUE);
            // M1: the weaver attributes counts made in this window to the plugin (PluginCalls).
            PluginCalls.enter(concrete.getName());
            return true;
        }
        if (isMixinConfigPlugin(concrete)) {
            PLUGIN_DISPATCH_PUSHED.get().push(Boolean.FALSE);
            PluginCalls.enter(concrete.getName());
            return true;
        }
        return false;
    }

    public static void popPluginOrigin(boolean pushed) {
        if (pushed) {
            PluginCalls.exit();
            if (Boolean.TRUE.equals(PLUGIN_DISPATCH_PUSHED.get().poll())) {
                popDispatchOrigin();
            }
        }
    }

    public static void popDispatchOrigin() {
        Deque<Dispatch> stack = DISPATCH_CONTEXT.get();
        if (!stack.isEmpty()) {
            stack.pop();
        }
    }

    private static void pushPluginLoad(Set<String> mods) {
        // An arbitrary entrypoint can have this same stage name. Only this call
        // from loadPluginClass identifies a Mixin plugin initialization.
        DISPATCH_CONTEXT.get().push(Dispatch.capture(new Origin(mods, "mixin-plugin:<clinit>"), true));
    }

    /**
     * Load (and optionally initialize) a class Mixin's service asked for, with the declaring
     * mod(s)' plugin origin pushed BEFORE {@link Class#forName} runs (M12'). Initialization runs
     * every superclass {@code <clinit>} first, so a library base plugin class that starts a
     * worker in its static initializer (DH's {@code AbstractDhMixinPlugin}) is attributed to the
     * mod whose config named the plugin, not left unattributed. A class no config names as a
     * plugin loads with no push. {@code Service.findClass} is the only production caller; the
     * Stage 1 test calls it directly so its revert proof exercises this exact code.
     */
    public static Class<?> loadPluginClass(String binaryName, boolean initialize, ClassLoader loader)
            throws ClassNotFoundException {
        Set<String> pluginMods = pluginModsFor(loader, binaryName);
        boolean pushed = !pluginMods.isEmpty();
        // A late config may have no mod attribution. Check its plugin type without running
        // <clinit>, then bracket initialization just as for a pre-registered plugin.
        boolean plugin = pushed || (initialize && isMixinConfigPlugin(Class.forName(binaryName, false, loader)));
        if (pushed) pushPluginLoad(pluginMods);
        if (plugin) PluginCalls.enter(binaryName);
        try {
            return Class.forName(binaryName, initialize, loader);
        } finally {
            if (plugin) PluginCalls.exit();
            if (pushed) popDispatchOrigin();
        }
    }

    /**
     * Resolve the current attribution set {@code dispatching_mods ∪ constructing_class_mods}
     * (M2, M13', m10, m17).
     */
    public static Origin resolveOrigin(String constructingClassInternal) {
        Set<String> ctorMods = constructingClassInternal == null ? Set.of()
                : resourceOwners(decaf.rt.Driver.loader, constructingClassInternal.replace('.', '/'));
        return combineOrigin(ctorMods);
    }

    // Capture the original callback before Executors.callable or a window wrapper
    // hides its class. Hidden lambda classes have no class-file resource.
    private static Origin taskOrigin(Origin submitter, Object callback) {
        Class<?> type = callback.getClass();
        return submitter.union(type.isHidden() ? decaf.rt.Lambdas.ownerModsOf(type) : ownerModsOf(type));
    }

    private static Origin combineOrigin(Set<String> known) {
        Origin base = currentDispatchOrigin();
        Set<String> ctorMods = known.isEmpty() ? stackOwners() : known;
        if (base != null && !base.modIds().isEmpty()) {
            return base.union(ctorMods);
        }
        // Empty is valid metadata for an unstarted object, never a fabricated mod ID.
        return new Origin(ctorMods, base == null ? "construction" : base.stage());
    }

    private static Set<String> stackOwners() {
        return STACK.walk(frames -> {
            var it = frames.iterator();
            while (it.hasNext()) {
                var frame = it.next();
                Class<?> type = frame.getDeclaringClass();
                if (!(type.getClassLoader() instanceof ModClassLoader)) continue;
                ClassOwners owners = CLASS_OWNER_MODS.get(type);
                String mixin = owners.merged.isEmpty() ? null
                        : owners.merged.get(frame.getMethodName() + frame.getDescriptor());
                Set<String> roots = mixin == null ? owners.roots : resourceOwners(type.getClassLoader(), mixin);
                if (!roots.isEmpty()) return roots;
            }
            return Set.of();
        });
    }

    private static final StackWalker INITIALIZER_FRAMES = StackWalker.getInstance(Set.of(
            StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /**
     * Called only by the injected guard in {@link InitializerCaller}. The ordinary trace
     * starts at Thread.getStackTrace, skips two frames of the same class and stops at
     * the allocating initializer. Include even hidden and reflective frames in this
     * proof so an indirect invocation between those three frames always misses.
     */
    public static String initializerCaller(Thread receiver) {
        Dispatch dispatch = DISPATCH_CONTEXT.get().peek();
        if (receiver != Thread.currentThread() || receiver != dispatchThread || receiver.getClass() != Thread.class
                || InlineExecutor.inTask() || !JAVA_TASK_WINDOWS.get().isEmpty() || dispatch == null
                || (!dispatch.pluginLoad() && dispatch.serverLoader() == null)
                || new Throwable().getStackTrace().length < 4) return null;
        return INITIALIZER_FRAMES.walk(stream -> {
            var frames = stream.skip(1).limit(3).toList();
            if (frames.size() != 3) return null;
            var helper = frames.get(0);
            var ctor = frames.get(1);
            var init = frames.get(2);
            Class<?> self = helper.getDeclaringClass();
            Class<?> caller = init.getDeclaringClass();
            if (self.isHidden() || caller.isHidden() || caller == self
                    || !(self.getClassLoader() instanceof ModClassLoader loader)
                    || caller.getClassLoader() != loader
                    || !helper.getDescriptor().equals("()Ljava/lang/String;")
                    || helper.getMethodName().startsWith(Rewrite.FORWARDER_PREFIX)
                    || ctor.getDeclaringClass() != self || !ctor.getMethodName().equals("<init>")
                    || !ctor.getDescriptor().equals("()V") || !init.getMethodName().equals("<clinit>")
                    || !init.getDescriptor().equals("()V")) return null;
            if (dispatch.pluginLoad()) {
                if (loader != pluginLoader.get()) return null;
            } else {
                // Require both definitions to belong solely to this declaration's provider.
                // Shared, missing and foreign roots cannot establish a local computation.
                Set<String> provider = dispatch.origin().modIds();
                if (loader != dispatch.serverLoader() || provider.size() != 1
                        || !provider.equals(ownerModsOf(self)) || !provider.equals(ownerModsOf(caller))) return null;
            }
            for (Class<?> type : new Class<?>[] {self, caller}) {
                String name = type.getName();
                if (name.startsWith("decaf.") || name.startsWith("java.") || loader.isShim(name.replace('.', '/'))) {
                    return null;
                }
            }
            // Preserve the boundary's scheduling point. A queued NightConfig write
            // remains deferred while this initializer is on the stack.
            if (AsyncFiles.any()) AsyncFiles.drainIfFree();
            return caller.getName();
        });
    }

    private static Origin currentDispatchOrigin() {
        TaskFrame task = JAVA_TASK_WINDOWS.get().peek();
        Deque<Dispatch> stack = DISPATCH_CONTEXT.get();
        // A task hides dispatches outside its window. A plugin entered inside it in turn
        // hides the task. Restoring either stack automatically restores the enclosing origin.
        Dispatch active = task != null && stack.size() <= task.dispatchDepth ? task.dispatch : stack.peek();
        if (!PLUGIN_CLASS_MODS.isEmpty()) {
            Origin constructor = pluginConstructor(active == null ? 0 : active.depth());
            if (constructor != null) return constructor;
        }
        if (active != null) return active.origin();
        synchronized (STATE_LOCK) {
            ThreadTag tag = THREAD_TAGS.get(Thread.currentThread());
            return tag == null ? null : tag.origin;
        }
    }

    // Follow only calls that initialize the same object. The argument in
    // ChildPlugin() { super(new BasePlugin()); } has its own plugin dispatch, even though
    // both constructor stacks contain BasePlugin followed immediately by ChildPlugin.
    private static Origin pluginConstructor(long boundaryDepth) {
        return STACK.walk(stream -> {
            var frames = stream.toList();
            long limit = frames.size() - boundaryDepth;
            for (int i = 0; i < limit; i++) {
                var frame = frames.get(i);
                if (!frame.getMethodName().equals("<init>")) continue;
                Class<?> type = frame.getDeclaringClass();
                if (pluginModsFor(type.getClassLoader(), type.getName()).isEmpty()) continue;
                while (i + 1 < limit) {
                    var caller = frames.get(i + 1);
                    if (!caller.getMethodName().equals("<init>")) break;
                    Class<?> outer = caller.getDeclaringClass();
                    if (outer != type && outer.getSuperclass() != type) break;
                    var calls = CLASS_OWNER_MODS.get(outer).constructors;
                    if (calls == null) throw new Refused("missing plugin constructor metadata for " + outer);
                    if (!calls.delegates(caller)) break;
                    type = outer;
                    i++;
                }
                Set<String> mods = pluginModsFor(type.getClassLoader(), type.getName());
                if (!mods.isEmpty()) return new Origin(mods, "mixin-plugin:<init>");
            }
            return null;
        });
    }

    private static Origin requireOrigin(Origin origin) {
        if (origin.modIds().isEmpty()) throw new Refused("unattributable mod thread start");
        return origin;
    }

    private static String normalizeJarKey(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        String s = raw;
        if (s.startsWith("jar:")) s = s.substring(4);
        int bang = s.indexOf("!/");
        if (bang >= 0) s = s.substring(0, bang);
        if (s.startsWith("file:")) {
            try {
                s = java.nio.file.Path.of(java.net.URI.create(s)).toAbsolutePath().normalize().toString();
            } catch (Exception ignored) {
                s = s.substring(5);
            }
        } else {
            // A plain path (Plan.paths) normalizes the same way as a define-time file: URL, so a
            // relative or non-normalized launch path still finds its owners.
            try {
                s = java.nio.file.Path.of(s).toAbsolutePath().normalize().toString();
            } catch (Exception ignored) {
                // Not a path this platform can parse: keep it verbatim.
            }
        }
        return s;
    }

    private static Set<String> parseModList(String csv) {
        if (csv == null || csv.isEmpty()) return Set.of();
        TreeSet<String> set = new TreeSet<>();
        for (String part : csv.split(",")) {
            String trimmed = part.trim();
            if (!trimmed.isEmpty()) set.add(trimmed);
        }
        return Collections.unmodifiableSet(set);
    }

    // ---- Thread construction & identity models (B2'a, B4, M4, M11'/M20, M18, M23, m8, m18) --

    /**
     * Hook emitted immediately after every rewritten {@code new Thread(...)} / {@code super(...)}
     * constructor without an explicit name parameter.
     */
    public static void onConstruct(Thread created, String constructingClass) {
        onConstructInternal(created, false, STACK.getCallerClass(), constructingClass);
    }

    /**
     * Hook emitted immediately after every rewritten {@code new Thread(..., String name)} /
     * {@code super(..., String name)} constructor with an explicit name parameter.
     */
    public static void onConstructNamed(Thread created, String constructingClass) {
        onConstructInternal(created, true, STACK.getCallerClass(), constructingClass);
    }

    private static void onConstructInternal(
            Thread created, boolean explicitName, Class<?> caller, String constructingClass) {
        if (created == null) return;
        Origin origin = combineOrigin(caller.getName().replace('.', '/').equals(constructingClass)
                ? ownerModsOf(caller) : resourceOwners(caller.getClassLoader(), constructingClass));
        long sid = currentSessionId;
        synchronized (STATE_LOCK) {
            // A modeled executor has no worker from which to inherit daemon status.
            Boolean creatorDaemon = InlineExecutor.inTask() ? null : LOGICAL_DAEMON.get(Thread.currentThread());
            if (creatorDaemon != null) {
                LOGICAL_DAEMON.put(created, creatorDaemon);
            }
            // If creatorDaemon == null (unregistered creator, m8), leave created unregistered so
            // isDaemon() fails closed by counting.
            if (explicitName) {
                EXPLICIT_NAME.put(created, Boolean.TRUE);
            }
            if (!THREAD_TAGS.containsKey(created)) {
                long key = NEXT_THREAD_KEY.getAndIncrement();
                THREAD_TAGS.put(created, new ThreadTag(sid, key, origin));
            }
        }
    }

    /** Whether {@code factory} is one of {@code Executors.defaultThreadFactory()}. */
    static boolean defaultFactory(Object factory) {
        return factory != null && factory.getClass() == DEFAULT_THREAD_FACTORY_CLASS;
    }

    /**
     * {@code newThread} of the JDK's default factory: its own {@code new Thread(group, r, name, 0)},
     * made not daemon and of normal priority, tagged like a mod's {@code new Thread}. The name holds
     * the number of a factory counted over the whole JVM, so it stays unregistered and a read of it
     * is counted.
     */
    static Thread defaultFactoryThread(ThreadFactory factory, Runnable body) {
        Thread created = factory.newThread(body);
        Origin origin = resolveOrigin(null);
        synchronized (STATE_LOCK) {
            LOGICAL_DAEMON.put(created, Boolean.FALSE);
            THREAD_TAGS.put(created, new ThreadTag(currentSessionId, NEXT_THREAD_KEY.getAndIncrement(), origin));
        }
        return created;
    }

    /** {@code Thread#isDaemon()} model (B2'a, B4, m8): fail-closed, never falls back to JVM flag. */
    public static boolean isDaemon(Thread t) {
        if (t == null) throw new NullPointerException("Cannot invoke \"java.lang.Thread.isDaemon()\" because \"this\" is null");
        Boolean logical;
        synchronized (STATE_LOCK) {
            logical = LOGICAL_DAEMON.get(t);
        }
        if (logical != null) {
            return logical;
        }
        countThreadProtocol("java/lang/Thread", "isDaemon", "()Z");
        return false;
    }

    /** {@code Thread#setDaemon(boolean)} model (B4, JDK 25 exact isAlive() rule). */
    public static void setDaemon(Thread t, boolean on) {
        if (t == null) throw new NullPointerException("Cannot invoke \"java.lang.Thread.setDaemon(boolean)\" because \"this\" is null");
        // JDK 25 Thread#setDaemon order: the virtual-thread argument check comes before the
        // isAlive() check, and a virtual thread's daemon status never changes (always true).
        if (t.isVirtual() && !on) {
            throw new IllegalArgumentException("'false' not legal for virtual threads");
        }
        if (t.isAlive()) {
            throw new IllegalThreadStateException();
        }
        if (t.isVirtual()) {
            return;
        }
        synchronized (STATE_LOCK) {
            LOGICAL_DAEMON.put(t, on);
        }
    }

    /**
     * {@code Thread#getName()} model (B4, M23, m11, m13, m18):
     * <ul>
     *   <li>Explicit mod-set name: exact.</li>
     *   <li>Dispatch thread while {@code LIFECYCLE == ACTIVE} on a Fabric server-role launch
     *       ({@link decaf.rt.Bridge#dispatchNameIsExact}): exact
     *       ({@code "main"} in pre-server phases).</li>
     *   <li>Self during verified Fabric play-client entrypoints: the game thread's logical
     *       name, until the mod renames it. No inference for workers or inline tasks.</li>
     *   <li>Dispatch thread post-close, on other client or NeoForge phases, or in a session that never
     *       said its side; or default {@code Thread-N} /
     *       {@code pool-N-thread-M} / {@code commonPool-worker-N} / foreign thread: {@code COUNT}
     *       (file-inert) returning counted String placeholder.</li>
     * </ul>
     */
    public static String getName(Thread t) {
        if (t == null) throw new NullPointerException("Cannot invoke \"java.lang.Thread.getName()\" because \"this\" is null");
        boolean active = isSessionActiveNative();
        synchronized (STATE_LOCK) {
            // Read under the same lock as clearDispatch. A concurrent close cannot restore
            // the host's name between our check and the read, even after a mod rename.
            if (active && currentSessionId != 0 && !COMMON_POOL_WORKERS.containsKey(t)
                    && (EXPLICIT_NAME.containsKey(t)
                        || (t == dispatchThread && decaf.rt.Bridge.dispatchNameIsExact(t)))) {
                return t.getName();
            }
            if (active && currentSessionId != 0 && clientEntry && t == dispatchThread
                    && t == Thread.currentThread() && !InlineExecutor.inTask()) {
                return "Render thread";
            }
        }
        return countStringPlaceholder("java/lang/Thread", "getName", "()Ljava/lang/String;");
    }

    /** {@code Thread#setName(String)} model (m18): exact on dispatch and current-session threads. */
    public static void setName(Thread t, String name) {
        if (t == null) throw new NullPointerException("Cannot invoke \"java.lang.Thread.setName(String)\" because \"this\" is null");
        if (name == null) throw new NullPointerException("name cannot be null");
        long sid = currentSessionId;
        if (sid != 0 && mayRename(t, sid)) {
            // Thread.setName is final but synchronized. A mod may hold t while
            // requesting metadata. Never wait for that monitor under STATE_LOCK.
            synchronized (t) {
                if (isSessionActiveNative()) {
                    synchronized (STATE_LOCK) {
                        if (mayRename(t, sid)) {
                            t.setName(name);
                            EXPLICIT_NAME.put(t, Boolean.TRUE);
                            return;
                        }
                    }
                }
            }
        }
        countThreadProtocol("java/lang/Thread", "setName", "(Ljava/lang/String;)V");
    }

    private static boolean mayRename(Thread t, long sid) {
        synchronized (STATE_LOCK) {
            if (sid != currentSessionId || COMMON_POOL_WORKERS.containsKey(t)) return false;
            if (t == dispatchThread) return !InlineExecutor.inTask();
            ThreadTag tag = THREAD_TAGS.get(t);
            return tag != null && tag.sessionId == sid;
        }
    }

    /** {@code Thread#getContextClassLoader()} model (B5: COUNT on commonPool workers, exact otherwise). */
    public static ClassLoader getContextClassLoader(Thread t) {
        if (t == null) throw new NullPointerException();
        boolean isCommonWorker;
        synchronized (STATE_LOCK) {
            isCommonWorker = Boolean.TRUE.equals(COMMON_POOL_WORKERS.get(t));
        }
        if (isCommonWorker) {
            return (ClassLoader) Boundary.counted(
                    "java/lang/Thread", "getContextClassLoader", "()Ljava/lang/ClassLoader;",
                    ClassLoader.class);
        }
        return t.getContextClassLoader();
    }

    /** {@code Thread#getUncaughtExceptionHandler()} model (B2'b, M6). */
    public static Thread.UncaughtExceptionHandler getUncaughtExceptionHandler(Thread t) {
        if (t == null) throw new NullPointerException();
        Thread.UncaughtExceptionHandler explicit;
        boolean isCommonWorker;
        synchronized (STATE_LOCK) {
            explicit = MOD_UEH.get(t);
            isCommonWorker = Boolean.TRUE.equals(COMMON_POOL_WORKERS.get(t));
        }
        if (t.getThreadGroup() == null) return null; // terminated, even with a cached handler
        if (explicit != null) return explicit;
        if (isCommonWorker) {
            return (Thread.UncaughtExceptionHandler) Boundary.counted(
                    "java/lang/Thread", "getUncaughtExceptionHandler",
                    "()Ljava/lang/Thread$UncaughtExceptionHandler;",
                    Thread.UncaughtExceptionHandler.class);
        }
        return t.getThreadGroup();
    }

    /** {@code Thread#setUncaughtExceptionHandler(UEH)} model. */
    public static void setUncaughtExceptionHandler(Thread t, Thread.UncaughtExceptionHandler h) {
        if (t == null) throw new NullPointerException();
        // Dispatch exceptions return through JNI. Keep the mod handler in the session
        // model only, never on the persistent JVM attachment.
        boolean active = isSessionActiveNative();
        synchronized (STATE_LOCK) {
            if (active && currentSessionId != 0 && !(t == dispatchThread && InlineExecutor.inTask())) {
                if (h == null) MOD_UEH.remove(t);
                else MOD_UEH.put(t, h);
                return;
            }
        }
        countThreadProtocol("java/lang/Thread", "setUncaughtExceptionHandler",
                "(Ljava/lang/Thread$UncaughtExceptionHandler;)V");
    }

    /** Launch-scoped {@code Thread.setDefaultUncaughtExceptionHandler} (never mutates JVM global). */
    public static void setDefaultUncaughtExceptionHandler(Thread.UncaughtExceptionHandler h) {
        sessionDefaultUeh = h;
    }

    /** Launch-scoped {@code Thread.getDefaultUncaughtExceptionHandler}. */
    public static Thread.UncaughtExceptionHandler getDefaultUncaughtExceptionHandler() {
        return sessionDefaultUeh;
    }

    /** {@code ForkJoinWorkerThread#getPool()} model (B2'b, m9). */
    public static ForkJoinPool getForkJoinPool(ForkJoinWorkerThread t) {
        if (t == null) throw new NullPointerException();
        boolean isCommonWorker;
        synchronized (STATE_LOCK) {
            isCommonWorker = Boolean.TRUE.equals(COMMON_POOL_WORKERS.get(t));
        }
        if (isCommonWorker) {
            return (ForkJoinPool) Boundary.counted(
                    "java/util/concurrent/ForkJoinWorkerThread", "getPool",
                    "()Ljava/util/concurrent/ForkJoinPool;", ForkJoinPool.class);
        }
        return t.getPool();
    }

    /** {@code ForkJoinWorkerThread#getPoolIndex()} model (B2'b, m9). */
    public static int getForkJoinPoolIndex(ForkJoinWorkerThread t) {
        if (t == null) throw new NullPointerException();
        boolean isCommonWorker;
        synchronized (STATE_LOCK) {
            isCommonWorker = Boolean.TRUE.equals(COMMON_POOL_WORKERS.get(t));
        }
        if (isCommonWorker) {
            countThreadProtocol("java/util/concurrent/ForkJoinWorkerThread", "getPoolIndex", "()I");
            return 0;
        }
        return t.getPoolIndex();
    }

    // ---- toString & String fingerprint post-check (M4, M11'/M20, M19) -----------------------

    /**
     * Fast post-check on any {@code String} returned from {@code toString()},
     * {@code String.valueOf}, {@code Objects.toString}, {@code Arrays.toString},
     * {@code String.format}, {@code MessageFormat}, SLF4J/Log4j formatters, {@code makeConcat*},
     * or {@code record} {@code toString()} (M11'/M20).
     *
     * <p>Note: {@code "VirtualThread[#"} contains {@code "Thread[#"} as a substring, so a single
     * HotSpot-intrinsified {@link String#indexOf(String)} catches both platform and virtual
     * {@code Thread#toString()} outputs with zero allocation on the common fast path.
     */
    public static String checkString(String s) {
        if (s != null && s.length() >= 8 && s.indexOf("Thread[#") >= 0) {
            return countStringPlaceholder("java/lang/Thread", "toString", "()Ljava/lang/String;");
        }
        if (s != null && s.length() >= 8 && (s.contains("[Locked by thread ")
                || s.contains("[Not completed") || s.contains("[Completed ")
                || s.contains("[Count = ") || s.contains("[Permits = ")
                || s.contains("[Running, pool size") || s.contains("[Shutting down")
                || s.contains("[Terminated"))) {
            return countStringPlaceholder("hotspot", "concurrency toString", "()Ljava/lang/String;");
        }
        return s;
    }

    /**
     * Convert only when the JDK would. In particular a Formatter may ignore an argument, use
     * it more than once, or apply precision and locale-specific case conversion before writing
     * to a mod's Appendable. Checking that destination afterwards would already be too late.
     */
    private record CheckedText(Object value) {
        @Override public String toString() { return checkString(value.toString()); }
    }

    /** Object overloads of builder append/insert and the JDK print methods use String.valueOf. */
    public static Object checkedText(Object value) {
        return value == null ? null : new CheckedText(value);
    }

    public static StringJoiner join(StringJoiner joiner, CharSequence value) {
        if (joiner == null) throw new NullPointerException();
        // StringJoiner.add calls String.valueOf exactly once, even on an arbitrary CharSequence.
        String text = checkString(String.valueOf(value));
        if (text == null) throw new NullPointerException();
        return joiner.add(text);
    }

    /** A rewritten format and its private argument array, consumed together at the original call. */
    public record FormatCall(String pattern, Object[] arguments) {}

    // JDK 25 Formatter syntax. Only identify argument uses. Leave validation, exception order,
    // padding, precision, locale, Formattable dispatch and output to the original Formatter.
    private static final java.util.regex.Pattern SPECIFIER = java.util.regex.Pattern.compile(
            "%(?:([0-9]++)\\$)?([-#+ 0,(<]*+)[0-9]*+(?:\\.[0-9]++)?([tT]?[a-zA-Z%])");

    private static void unsupportedFormat() {
        countStringPlaceholder("java/lang/Thread", "toString", "()Ljava/lang/String;");
        throw new AssertionError("String placeholder returned");
    }

    /**
     * Prefix each conversion with an explicitly indexed, zero-output Formattable. It loads
     * exactly one live argument immediately before Formatter reads it, so prior toString,
     * hashCode, Formattable and Appendable callbacks can all change later arguments.
     * Explicit indices don't advance the ordinary index. For a relative conversion the
     * preceding argument is now our loader itself: replace that slot with the live value.
     */
    private interface FormatStep {
        void apply(java.util.Formatter formatter, Object[] original, Object[] privateArgs, int slot);
    }

    private record ArgumentLoad(int source, boolean relative, boolean text, String missing) implements FormatStep {
        @Override public void apply(java.util.Formatter formatter, Object[] original, Object[] privateArgs, int slot) {
            if (missing != null) {
                // The extra slots must not satisfy a missing argument. Let the JDK produce
                // its canonical MissingFormatArgumentException without any user operands.
                String.format(missing, new Object[0]);
                throw new AssertionError(missing);
            }
            Object value = original[source];
            privateArgs[relative ? slot : source] =
                    text && !(value instanceof java.util.Formattable) ? checkedText(value) : value;
        }
    }

    // Formatter.FixedString passes the entire original pattern and its exact slice to
    // Appendable.append. Never expose our synthetic specifiers, even to a PrintWriter override.
    private record Literal(String pattern, int start, int end) implements FormatStep {
        @Override public void apply(java.util.Formatter formatter, Object[] original, Object[] privateArgs, int slot) {
            try {
                formatter.out().append(pattern, start, end);
            } catch (java.io.IOException failure) {
                // Formattable has no throws clause. Let the enclosing Formatter catch and
                // record this exact IOException, then continue with the next conversion.
                Literal.<RuntimeException>propagate(failure);
            }
        }

        @SuppressWarnings("unchecked")
        private static <E extends Throwable> void propagate(Throwable failure) throws E {
            throw (E) failure;
        }
    }

    public static FormatCall formatArguments(String pattern, Object[] args) {
        if (pattern == null || args == null) return new FormatCall(pattern, args);
        if (args.length > 64) unsupportedFormat();
        if (pattern.indexOf('s') < 0 && pattern.indexOf('S') < 0) return new FormatCall(pattern, args);

        var matcher = SPECIFIER.matcher(pattern);
        var rewritten = new StringBuilder();
        var steps = new ArrayList<FormatStep>();
        int ordinary = 0, last = -1, copied = 0;
        boolean checksText = false;
        while (matcher.find()) {
            // An unmatched % is malformed. Leave it to the JDK parser, which validates
            // the entire pattern before calling any user conversion.
            if (pattern.indexOf('%', copied) != matcher.start()) return new FormatCall(pattern, args);
            if (matcher.start() != copied) {
                steps.add(new Literal(pattern, copied, matcher.start()));
                rewritten.append('%').append(args.length + steps.size()).append("$s");
            }
            copied = matcher.end();
            String conversion = matcher.group(3);
            if (conversion.equals("%") || conversion.equals("n")) {
                rewritten.append(matcher.group());
                continue;
            }
            boolean relative = matcher.group(2).indexOf('<') >= 0;
            if (!relative) {
                if (matcher.start(1) < 0) last = ordinary++;
                else {
                    try {
                        last = Integer.parseInt(pattern, matcher.start(1), matcher.end(1), 10) - 1;
                    } catch (NumberFormatException invalidIndex) {
                        // Formatter rejects the malformed pattern before any conversions.
                        return new FormatCall(pattern, args);
                    }
                }
            }
            boolean text = conversion.equals("s") || conversion.equals("S");
            checksText |= text;
            String missing = last < 0 || last >= args.length ? matcher.group() : null;
            steps.add(new ArgumentLoad(last, relative, text, missing));
            rewritten.append('%').append(args.length + steps.size()).append("$s").append(matcher.group());
        }
        if (!checksText || pattern.indexOf('%', copied) >= 0) return new FormatCall(pattern, args);
        if (copied < pattern.length()) {
            steps.add(new Literal(pattern, copied, pattern.length()));
            rewritten.append('%').append(args.length + steps.size()).append("$s");
        }
        Object[] privateArgs = new Object[args.length + steps.size()];
        for (int i = 0; i < steps.size(); i++) {
            FormatStep step = steps.get(i);
            int slot = args.length + i;
            privateArgs[slot] = (java.util.Formattable) (formatter, flags, width, precision) ->
                    step.apply(formatter, args, privateArgs, slot);
        }
        return new FormatCall(rewritten.toString(), privateArgs);
    }

    // A mod override must see the original arguments, even if it ignores them completely.
    // For invokespecial use the named superclass. An inherited JDK printf delegates virtually
    // to format, so in that case also check the actual receiver's format implementation.
    private static boolean jdkPrinter(Class<?> type, String name, Class<?>... parameters) {
        if (type == PrintStream.class || type == PrintWriter.class) return true;
        try {
            Class<?> owner = type.getMethod(name, parameters).getDeclaringClass();
            return owner == PrintStream.class || owner == PrintWriter.class;
        } catch (NoSuchMethodException missing) {
            return false;
        }
    }

    public static Object printArgument(Object receiver, Object value, Class<?> special, String name) {
        if (!(receiver instanceof PrintStream || receiver instanceof PrintWriter)) return value;
        Class<?> target = special == null ? receiver.getClass() : special;
        return jdkPrinter(target, name, Object.class) ? checkedText(value) : value;
    }

    public static FormatCall printArguments(Object receiver, Object[] args, String pattern, Class<?> special,
            String name, boolean locale) {
        if (!(receiver instanceof PrintStream || receiver instanceof PrintWriter)) return new FormatCall(pattern, args);
        Class<?> target = special == null ? receiver.getClass() : special;
        Class<?>[] parameters = locale
                ? new Class<?>[] { java.util.Locale.class, String.class, Object[].class }
                : new Class<?>[] { String.class, Object[].class };
        if (!jdkPrinter(target, name, parameters)
                || name.equals("printf") && !jdkPrinter(receiver.getClass(), "format", parameters)) {
            return new FormatCall(pattern, args);
        }
        return formatArguments(pattern, args);
    }

    /** A default MessageFormat conversion runs after the prefix is already in the real
     * destination. Read the live slot then, and let the JDK select its number/date defaults. */
    private record MessageArgument(java.text.MessageFormat message, Object[] args, int index) {
        @Override public String toString() {
            Object value = args[index];
            String text;
            if (value instanceof Number || value instanceof java.util.Date) {
                var single = new java.text.MessageFormat("{0}", message.getLocale());
                text = single.format(new Object[] { value });
            } else {
                text = String.valueOf(value);
            }
            // An earlier conversion can install a Format for a later argument. Stop before
            // DecimalFormat or a custom formatter gets one of our MessageArgument proxies.
            requireDefaultFormats(message);
            return checkString(text);
        }
    }

    private static void requireDefaultFormats(java.text.MessageFormat message) {
        java.text.Format[] formats = message.getFormats();
        if (formats.length > 64) unsupportedFormat();
        for (var subformat : formats) if (subformat != null) unsupportedFormat();
    }

    public static Object messageArguments(Object receiver, Object args, StringBuffer out,
            java.text.FieldPosition position) {
        if (!(receiver instanceof java.text.MessageFormat message) || out == null
                || !(args instanceof Object[] values) || values.length == 0) return args;
        // Never call an overridden inspector. A FieldPosition override can also change
        // the formats between conversions, after the check in MessageArgument.toString.
        if (message.getClass() != java.text.MessageFormat.class || values.length > 64
                || position != null && position.getClass() != java.text.FieldPosition.class) unsupportedFormat();
        requireDefaultFormats(message);
        Object[] guarded = new Object[values.length];
        for (int i = 0; i < values.length; i++) guarded[i] = new MessageArgument(message, values, i);
        return guarded;
    }

    private static final String PARAMETERIZED = "org.apache.logging.log4j.message.ParameterizedMessage";

    /**
     * Log4j shares its builder with StringBuilderFormattable arguments. A post-check alone
     * cannot protect a later observer, which can read and erase earlier text. Permit only
     * inert prefixes and never traverse a recursive container or invoke an argument here.
     */
    public static void checkLogArguments(Object[] values) {
        if (values == null) return;
        if (values.length > 64) unsupportedFormat();
        for (int i = 0; i < values.length; i++) {
            Object value = values[i];
            if (value instanceof String text) {
                checkString(text);
                continue;
            }
            if (value == null || value instanceof Character || value instanceof Boolean
                    || value instanceof Byte || value instanceof Short || value instanceof Integer
                    || value instanceof Long || value instanceof Float || value instanceof Double) continue;
            if (i != values.length - 1 || value instanceof Object[] || value instanceof Map<?, ?>
                    || value instanceof Collection<?>) unsupportedFormat();
            if (value instanceof Thread thread) {
                try {
                    if (thread.getClass().getMethod("toString").getDeclaringClass().getClassLoader() == null) {
                        unsupportedFormat();
                    }
                } catch (NoSuchMethodException missing) {
                    unsupportedFormat();
                }
            }
        }
    }

    /** Inspect only the trusted, exact Log4j implementation's plain argument-array getter.
     * Custom formatters must keep both their original dispatch and destination identity. */
    public static void checkLogMessage(Object receiver, Class<?> special, String name) {
        if (receiver == null) return;
        Class<?> type = receiver.getClass();
        Class<?> base = type;
        while (base != null && !base.getName().equals(PARAMETERIZED)) base = base.getSuperclass();
        if (base == null || base.getClassLoader() != ModThreads.class.getClassLoader()) return;
        try {
            if (type != base) {
                Class<?> target = special == null ? type : special;
                Class<?>[] parameters = name.equals("formatTo") ? new Class<?>[] { StringBuilder.class } : new Class<?>[0];
                if (target.getMethod(name, parameters).getDeclaringClass() != base) return;
                unsupportedFormat();
            }
            checkLogArguments((Object[]) base.getMethod("getParameters").invoke(receiver));
        } catch (ReflectiveOperationException inaccessible) {
            unsupportedFormat();
        }
    }

    public static int startLog(Object receiver, StringBuilder out, Class<?> special) {
        if (out == null) return -1;
        checkLogMessage(receiver, special, "formatTo");
        return out.length();
    }

    public static void finishLog(StringBuilder out, int start) {
        if (start >= 0 && out.indexOf("Thread[#", start) >= 0) {
            out.setLength(start);
            unsupportedFormat();
        }
    }

    // ---- File-inert count helpers (M19) -----------------------------------------------------

    static void countThreadProtocol(String owner, String name, String desc) {
        if (!isSessionActiveNative()) {
            TaskFrame frame = JAVA_TASK_WINDOWS.get().peek();
            if (frame != null) {
                recordAttributedCountNative(
                        frame.sessionId, frame.origin.modIdsArray(), owner, name, desc, true);
                return;
            }
            ThreadTag tag;
            synchronized (STATE_LOCK) {
                tag = THREAD_TAGS.get(Thread.currentThread());
            }
            if (tag != null) {
                recordAttributedCountNative(
                        tag.sessionId, tag.origin.modIdsArray(), owner, name, desc, true);
                return;
            }
        }
        // These same member keys can also mean InlineExecutor skipped callbacks.
        // Only this supervision path knows the callbacks were not omitted.
        if (owner.equals("java/util/concurrent/ExecutorService")
                && (name.equals("invokeAny") || name.equals("invokeAll"))) {
            recordAttributedCountNative(currentSessionId, resolveOrigin(null).modIdsArray(),
                    owner, name, desc, true);
            return;
        }
        Boundary.countFileInert(owner, name, desc);
    }

    private static String countStringPlaceholder(String owner, String name, String desc) {
        if (!isSessionActiveNative()) {
            TaskFrame frame = JAVA_TASK_WINDOWS.get().peek();
            if (frame != null) {
                recordAttributedCountNative(
                        frame.sessionId, frame.origin.modIdsArray(), owner, name, desc, true);
                throw Refused.alreadyCounted(owner + "#" + name + desc + ": post-close thread-protocol count");
            }
            ThreadTag tag;
            synchronized (STATE_LOCK) {
                tag = THREAD_TAGS.get(Thread.currentThread());
            }
            if (tag != null) {
                recordAttributedCountNative(
                        tag.sessionId, tag.origin.modIdsArray(), owner, name, desc, true);
                throw Refused.alreadyCounted(owner + "#" + name + desc + ": post-close thread-protocol count");
            }
        }
        return (String) Boundary.countedFileInert(owner, name, desc, String.class);
    }

    // ---- Deterministic mod-requested thread cap (M21) ---------------------------------------

    private static void reserveModThreads(int delta, String what) {
        if (delta <= 0) return;
        while (true) {
            int cur = MOD_REQUESTED_STARTS.get();
            int next = cur + delta;
            if (delta > maxModThreads - cur) {
                throw new Refused("mod thread start limit exceeded (" + maxModThreads + "): " + what);
            }
            if (MOD_REQUESTED_STARTS.compareAndSet(cur, next)) {
                return;
            }
        }
    }

    private static void reserveHardSafetyFuse() {
        int cur = HARD_WORKER_COUNT.incrementAndGet();
        if (cur > HARD_SAFETY_FUSE_WORKERS) {
            HARD_WORKER_COUNT.decrementAndGet();
            throw new Refused("hard worker safety fuse exceeded (" + HARD_SAFETY_FUSE_WORKERS + ")");
        }
    }

    // ---- Wrapper UEH & worker binding (m1, B2'b) --------------------------------------------

    private static Thread.UncaughtExceptionHandler makeWorkerUeh() {
        return (t, e) -> {
            // Refused logs at construction. Rethrowing it is not another event.
            if (e instanceof Refused) return;
            // Invoke mod's own handler or launch-scoped default UEH if set.
            Thread.UncaughtExceptionHandler modHandler;
            synchronized (STATE_LOCK) {
                modHandler = MOD_UEH.get(t);
            }
            if (modHandler == null) {
                modHandler = sessionDefaultUeh;
            }
            if (modHandler != null) {
                try {
                    modHandler.uncaughtException(t, e);
                    return;
                } catch (Refused r) {
                    return;
                } catch (Throwable secondary) {
                    e = secondary;
                }
            }
            // Log uncaught non-refusal exceptions to Decaf's captured console buffer, never host stderr.
            if (isSessionActiveNative()) {
                try {
                    Boundary.console(true).println(
                            "Uncaught exception on mod thread " + t.getName() + ": " + e);
                } catch (Throwable ignored) {
                    // Never leak a secondary refusal/error out of the UEH.
                }
            }
        };
    }

    // A factory can run user code before it invokes our wrapped runnable.
    // Called only from a worker-admissible native on an unbound JVM thread.
    // Never manufacture an identity for a foreign thread or an unstarted tag.
    private static void bindTaggedWorker() {
        ThreadTag tag;
        synchronized (STATE_LOCK) {
            tag = THREAD_TAGS.get(Thread.currentThread());
        }
        if (tag != null && (tag.poolWorker || tag.rawStarted)) tryBindWorker(tag);
    }

    private static boolean tryBindWorker(ThreadTag tag) {
        if (!tag.bound) {
            tag.bound = bindWorkerNative(tag.sessionId, tag.threadKey,
                    tag.origin.modIdsArray(), tag.origin.stage(), Thread.currentThread().getName());
        }
        return tag.bound;
    }

    private static void ensureWorkerBound(ThreadTag tag) {
        if (tag != null && !tryBindWorker(tag)) {
            throw new Refused("worker already belongs to a different execution context");
        }
    }

    // ---- Factory wrapping & commonPool substitute (B2'a, B2'b, B5, m8, m9, m19) -------------

    /**
     * Wrap a {@link ThreadFactory} so every worker it creates is tagged, gets its logical daemon
     * flag snapshotted without Guava reflection (m8), is forced JVM-daemon, binds to Rust on entry,
     * and records the worker ledger at normal pool exit (m19).
     */
    public static ThreadFactory wrapFactory(
            ThreadFactory delegate, Origin poolOrigin, SupervisedPool ownerPool) {
        ThreadFactory actual = delegate == null ? Executors.defaultThreadFactory() : delegate;
        ThreadFactory wrapped = new ThreadFactory() {
            @Override
            public Thread newThread(Runnable r) {
                if (ownerPool != null) ownerPool.factoryCalls.incrementAndGet();
                Origin origin = requireOrigin(poolOrigin != null ? poolOrigin : resolveOrigin(null));
                reserveHardSafetyFuse();
                Thread creator = Thread.currentThread();
                Boolean creatorLogical;
                synchronized (STATE_LOCK) {
                    creatorLogical = LOGICAL_DAEMON.get(creator);
                }
                boolean creatorJvmDaemon = creator.isDaemon();
                long sid = ownerPool != null ? ownerPool.sessionId : currentSessionId;
                long threadKey = NEXT_THREAD_KEY.getAndIncrement();
                ThreadTag tag = new ThreadTag(sid, threadKey, origin);
                tag.poolWorker = true;

                Runnable guarded = () -> {
                    ThreadTag actualTag;
                    synchronized (STATE_LOCK) {
                        actualTag = THREAD_TAGS.get(Thread.currentThread());
                    }
                    if (actualTag != tag) throw new Refused("pool command outside its factory worker");
                    if (selectionProves) tag.bare = bareWorker();
                    ensureWorkerBound(tag);
                    r.run();
                    tag.exit = WorkerExit.snapshot(tag);
                };
                Thread t = actual.newThread(guarded);
                fileEdgeNative(threadKey, false);
                if (t == null) {
                    HARD_WORKER_COUNT.decrementAndGet();
                    return null;
                }
                synchronized (STATE_LOCK) {
                    // Never enroll a foreign thread returned already running
                    // or terminated. Retain the missing marker for close and
                    // let the executor handle the malformed factory result.
                    if (t.isAlive() || t.getThreadGroup() == null) {
                        if (ownerPool != null) ownerPool.workers.add(new PoolWorker(t, tag));
                        return t;
                    }
                    // Logical daemon snapshot (m8 — generic, zero Guava reflection):
                    if (!LOGICAL_DAEMON.containsKey(t)) {
                        boolean jvmDaemon = t.isDaemon();
                        boolean isDefaultFactory = actual.getClass() == DEFAULT_THREAD_FACTORY_CLASS;
                        if (isDefaultFactory || !jvmDaemon
                                || (creatorLogical != null && creatorJvmDaemon == creatorLogical)) {
                            LOGICAL_DAEMON.put(t, jvmDaemon);
                        }
                        // Otherwise leave unregistered so isDaemon() fails closed (counts).
                    }
                    THREAD_TAGS.put(t, tag);
                    if (ownerPool != null) {
                        PoolWorker worker = new PoolWorker(t, tag);
                        ownerPool.workers.add(worker);
                        Submission pending = SUBMISSION.get();
                        if (pending != null && pending.task.pool == ownerPool) {
                            pending.candidates.add(new Candidate(t, worker));
                        }
                    }
                }
                t.setUncaughtExceptionHandler(makeWorkerUeh());
                t.setDaemon(true);
                return t;
            }
        };
        synchronized (STATE_LOCK) {
            UNWRAPPED_FACTORIES.put(wrapped, actual);
        }
        return wrapped;
    }

    /** {@code ThreadPoolExecutor#getThreadFactory()} unwrapper so identity holds. */
    public static ThreadFactory unwrapFactory(ThreadFactory f) {
        if (f == null) return null;
        synchronized (STATE_LOCK) {
            ThreadFactory delegate = UNWRAPPED_FACTORIES.get(f);
            return delegate == null ? f : delegate;
        }
    }

    /**
     * Per-launch substitute for {@code ForkJoinPool.commonPool()} (B2'b, B5, m9):
     * parallelism follows Decaf's modelled processor count {@code max(1, procs - 1)}.
     */
    public static ForkJoinPool launchCommonPool() {
        return launchCommonPool(null);
    }

    private static ForkJoinPool launchCommonPool(Origin submitter) {
        ForkJoinPool pool = launchCommonPool;
        if (pool != null && !pool.isShutdown()) return pool;
        Origin origin = submitter == null ? requireOrigin(resolveOrigin(null)) : submitter;
        int procs = Math.max(1, modelledProcessorsNative());
        try {
            return createLaunchCommonPool(origin, procs);
        } catch (AdmissionClosed closed) {
            throw admissionRefused("ForkJoinPool#commonPool");
        }
    }

    private static ForkJoinPool createLaunchCommonPool(Origin origin, int procs) {
        synchronized (STATE_LOCK) {
            if (launchCommonPool != null && !launchCommonPool.isShutdown()) {
                return launchCommonPool;
            }
            checkAccepting();
            int parallelism = Math.max(1, procs - 1);
            long sid = currentSessionId;
            SupervisedPool[] holder = new SupervisedPool[1];
            ForkJoinPool.ForkJoinWorkerThreadFactory factory = p -> {
                reserveHardSafetyFuse();
                CommonPoolWorker w = new CommonPoolWorker(p);
                long key = NEXT_THREAD_KEY.getAndIncrement();
                ThreadTag tag = new ThreadTag(sid, key, origin);
                tag.poolWorker = true;
                synchronized (STATE_LOCK) {
                    LOGICAL_DAEMON.put(w, Boolean.TRUE);
                    COMMON_POOL_WORKERS.put(w, Boolean.TRUE);
                    THREAD_TAGS.put(w, tag);
                    if (holder[0] != null) {
                        holder[0].workers.add(new PoolWorker(w, tag));
                    }
                }
                w.setUncaughtExceptionHandler(makeWorkerUeh());
                w.setDaemon(true);
                return w;
            };
            ForkJoinPool created = new ForkJoinPool(parallelism, factory, null, false);
            SupervisedPool rec = new SupervisedPool(sid, created, origin, true, false, false);
            holder[0] = rec;
            SESSION_POOLS.add(rec);
            POOL_RECORDS.put(created, rec);
            launchCommonPool = created;
            return created;
        }
    }

    // ---- Unified ExecContext & Function-Level Task Wrapping (B8, M8, M15) -------------------

    @FunctionalInterface
    private interface TaskBody<T, E extends Exception> {
        T call() throws E;
    }

    private static <T, E extends Exception> T inWindow(TrackedTask task, TaskBody<T, E> body) throws E {
        if (!task.body.compareAndSet(Body.REGISTERED, Body.RUNNING)) {
            throw new CancellationException("task already terminal");
        }
        try {
            Thread cur = Thread.currentThread();
            ThreadTag tag;
            synchronized (STATE_LOCK) {
                tag = THREAD_TAGS.get(cur);
            }
            if (tag != null) ensureWorkerBound(tag);
            Deque<TaskFrame> stack = JAVA_TASK_WINDOWS.get();
            TaskFrame frame = new TaskFrame(task.sessionId, task.taskId, task.origin);
            if (task.proving) {
                task.ranOn = tag;
                frame.proving = task;
            }
            stack.push(frame);
            try {
                enterTaskWindowNative(task.sessionId, task.taskId,
                        task.origin.modIdsArray(), task.origin.stage(), cur.getName());
                try {
                    SupervisedPool pool = task.pool;
                    if (pool != null && pool.orderedId != 0 && pool.factoryCalls.get() == 1)
                        filePoolEdgeNative(pool.orderedId, taskContextId(task.taskId), true);
                    return body.call();
                } finally {
                    // Such a handler is the mod's, and nothing says when it runs on this thread.
                    if (task.proving && AsyncFiles.queuedHere()) task.leftWork = true;
                    Object[] raw = exitTaskWindowNative(task.sessionId, task.taskId);
                    task.publishOutcome(new TaskOutcome(task.taskId, taskContextId(task.taskId), raw));
                }
            } finally {
                stack.pop();
            }
        } finally {
            // Admission, JNI entry/exit or snapshot allocation may fail. Never certify a
            // missing window as empty, and always release a drain waiting for the epilogue.
            if (task.body.compareAndSet(Body.RUNNING, Body.FAILED)) task.epilogueDone.countDown();
        }
    }

    private static void runInTaskWindow(TrackedTask task, Runnable body) {
        supplyInTaskWindow(task, () -> { body.run(); return null; });
    }

    private static <T> T callInTaskWindow(TrackedTask task, Callable<T> body) throws Exception {
        return inWindow(task, body::call);
    }

    private static <T> T supplyInTaskWindow(TrackedTask task, Supplier<T> body) {
        return inWindow(task, body::get);
    }

    private static Set<Long> observations(long ctx) {
        Set<Long> ids = CONTEXT_OBSERVED_FUTURES.get(ctx);
        return ids == null ? Set.of() : Set.copyOf(ids);
    }

    private static void inheritObservations(long ctx) {
        Set<Long> inherited = CONTEXT_OBSERVED_FUTURES.get(currentExecContextIdNative());
        if (inherited != null && !inherited.isEmpty()) {
            Set<Long> copy = ConcurrentHashMap.newKeySet();
            copy.addAll(inherited);
            CONTEXT_OBSERVED_FUTURES.put(ctx, copy);
        }
    }

    private static long taskContextId(long taskId) {
        return taskId | (1L << 63);
    }

    // Freeze every registration under STATE_LOCK. Never hold it across user code or
    // executor submission. A submission still in progress at the deadline fails closed.
    //
    // Closed admission is never answered with RejectedExecutionException (review P1-1,
    // threads.md §7.6): real JDK 25 cannot throw it from Thread#start, a pool or Timer
    // constructor, the common pool or a submission to a live pool, and a mod that catches it
    // would run on, uncounted. The in-lock decision throws the private AdmissionClosed
    // marker; the method that took STATE_LOCK catches it after the lock is released and
    // throws admissionRefused instead, a counted, attributed Refused (a Refused logs through
    // JNI, which STATE_LOCK never covers, §7.3).
    private static void checkAccepting() {
        if (!accepting) throw AdmissionClosed.INSTANCE;
    }

    /** checkAccepting's in-lock answer. It never leaves ModThreads (see checkAccepting). */
    private static final class AdmissionClosed extends RuntimeException {
        static final AdmissionClosed INSTANCE = new AdmissionClosed();

        private AdmissionClosed() {
            super("admission closed", null, false, false);
        }
    }

    /**
     * Lock-free admission check, made before any side effect (a cap reservation, a pool or
     * thread object). Once admission closes on a session it never reopens (only onSessionOpen
     * sets it, for the next session), so after the boundary this alone decides every call;
     * the in-lock checkAccepting covers only the race with finishWindow closing admission.
     * Must not be called under STATE_LOCK.
     */
    private static void admit(String member) {
        if (!accepting) throw admissionRefused(member);
    }

    /**
     * The refusal for {@code member} once admission closed: counted on the Rust side like
     * every Refused, recorded in the dispatch window's refusals or (on a bound worker) the
     * owner's late ledger, and moved into the game's host at the next hand-over. The owners
     * are in the text, so the host attributes it. Never under STATE_LOCK.
     */
    private static Refused admissionRefused(String member) {
        if (Thread.holdsLock(STATE_LOCK)) {
            throw new IllegalStateException("admission refusal under STATE_LOCK: " + member);
        }
        Set<String> owners = resolveOrigin(null).modIds();
        return new Refused("mod thread admission closed at the entrypoint boundary ("
                + String.join(", ", owners) + "): " + member);
    }

    private static TrackedTask newTrackedTask(
            Origin origin, List<Upstream> upstreams, boolean observesUpstreams, boolean hasBody) {
        requireOrigin(origin);
        // Every thread, timer, submission and dependent stage is registered here, on the thread that
        // makes it. The end of the task that made it says nothing about it.
        for (TaskFrame frame : JAVA_TASK_WINDOWS.get()) {
            if (frame.proving != null) frame.proving.leftWork = true;
        }
        long taskId = NEXT_TASK_ID.getAndIncrement();
        TrackedTask task = new TrackedTask(currentSessionId, taskId, origin, upstreams, observesUpstreams);
        inheritObservations(taskContextId(taskId));
        fileEdgeNative(taskContextId(taskId), false);
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                task.started.set(hasBody);
                SESSION_TASKS.add(task);
            }
        } catch (AdmissionClosed closed) {
            throw admissionRefused("task registration");
        }
        return task;
    }

    /**
     * JDK AsyncSupply writes the result internally. Overriding complete on its own
     * cannot distinguish its win from an external write, and whenComplete on the
     * visible future can run after a waiter wakes. Race both paths here instead.
     */
    private static final class SupervisedFuture<T> extends CompletableFuture<T> {
        private record Result<T>(T value, Throwable failure, boolean external) {}

        private final TrackedTask task;
        private final AtomicReference<Result<T>> winner = new AtomicReference<>();

        // Only a derived stage has a private JDK destination to retire.
        private volatile CompletableFuture<?> dependent;

        SupervisedFuture(TrackedTask task, CompletableFuture<?> dependent) {
            this.task = task;
            this.dependent = dependent;
        }

        private boolean publish(Result<T> offered) {
            Result<T> prior = winner.compareAndExchange(null, offered);
            publishWinner(prior == null ? offered : prior);
            return prior == null;
        }

        private void publishWinner(Result<T> result) {
            // Even a late loser must call through: JDK postComplete can drain
            // siblings while the winning thread runs a synchronous callback.
            // Never hold a lock across either completion.
            if (result.external) {
                task.externallyCompleted = true;
                task.skipIfPending();
                CompletableFuture<?> pending = dependent;
                if (pending != null && task.body.get() == Body.SKIPPED) {
                    // Retire the private destination before exposing the manual
                    // result. Otherwise exceptional propagation can still invoke
                    // Throwable.toString even though the user function is skipped.
                    pending.complete(null);
                }
            }
            if (result.failure == null) super.complete(result.value);
            else super.completeExceptionally(result.failure);
        }

        private Void helpSkipped(T ignored, Throwable failure) {
            // A result is already visible. This losing completion only runs
            // postComplete, without trying to claim a winner or observe an input.
            if (task.externallyCompleted && isDone()) super.complete(null);
            return null;
        }

        private T relay(T value, Throwable failure) {
            dependent = null; // the private destination has already completed
            Result<T> prior = winner.compareAndExchange(null, new Result<>(value, failure, false));
            if (prior != null) {
                // Includes re-entry from retiring a pending destination. Publish
                // the manual result first so the JDK relay cannot overwrite it.
                publishWinner(prior);
                return null;
            }
            if (failure == null) return value;
            if (failure instanceof CompletionException wrapped) throw wrapped;
            // Preserve a raw exception from an unusual CompletionStage without
            // asking handle to wrap it (which would call user formatting code).
            super.completeExceptionally(failure);
            return null;
        }

        @Override public boolean complete(T value) {
            return publish(new Result<>(value, null, true));
        }

        @Override public boolean completeExceptionally(Throwable failure) {
            return publish(new Result<>(null, java.util.Objects.requireNonNull(failure), true));
        }

        @Override public boolean cancel(boolean mayInterruptIfRunning) {
            return completeExceptionally(new CancellationException()) || isCancelled();
        }

        // These JDK mutators bypass complete/completeExceptionally or replace a
        // published winner. Neither operation is supported by the Stage 1 hooks.
        @Override public CompletableFuture<T> completeAsync(Supplier<? extends T> fn, Executor executor) {
            throw new UnsupportedOperationException("supervised completeAsync");
        }

        @Override public void obtrudeValue(T value) {
            throw new UnsupportedOperationException("supervised obtrusion");
        }

        @Override public void obtrudeException(Throwable failure) {
            throw new UnsupportedOperationException("supervised obtrusion");
        }
    }

    private static <T> CompletableFuture<T> exposeStage(CompletableFuture<T> source, TrackedTask task) {
        if (!task.observesUpstreams) {
            // A supplier is the root of its own drain. Its eventual return must
            // still help an earlier manual winner, even if the body lost.
            SupervisedFuture<T> visible = new SupervisedFuture<>(task, null);
            registerFutureTask(visible, task);
            source.whenComplete((value, failure) ->
                    visible.publish(new SupervisedFuture.Result<>(value, failure, false)));
            return visible;
        }

        // Use the JDK's iterative thenCompose relay for derived stages. Calling
        // complete from whenComplete once per link would recurse down a pending
        // chain. The one-shot factory supplies our visible destination and lets
        // us register it before attaching the private result, even if already done.
        var link = new CompletableFuture<SupervisedFuture<T>>() {
            @Override public <U> CompletableFuture<U> newIncompleteFuture() {
                return new SupervisedFuture<>(task, source);
            }
        };
        SupervisedFuture<T> visible = (SupervisedFuture<T>) link.<T>thenCompose(
                target -> source.handle(target::relay));
        registerFutureTask(visible, task);
        // JDK 25 pops the newest action first on direct completion. Register
        // this one below the relay so retiring a skipped destination leaves
        // a path for the input's postFire to drain visible siblings while
        // the manual writer runs a callback. handle consumes a late failure
        // without formatting it. A natural completion still relays iteratively.
        source.handle(visible::helpSkipped);
        link.complete(visible);
        return visible;
    }

    private static void registerFutureTask(Object future, TrackedTask task) {
        if (future == null || task == null) return;
        synchronized (STATE_LOCK) {
            if (task.sessionId == currentSessionId) FUTURE_TASKS.put(future, task);
        }
    }

    private static TrackedTask lookupFutureTask(Object future) {
        if (future == null) return null;
        synchronized (STATE_LOCK) {
            return FUTURE_TASKS.get(future);
        }
    }

    // ---- Observed-completion & HB propagation (B1''', B8, M3, M8, M14, M15, M18, M19, m15) --

    private static void observeTaskUntimed(TrackedTask task) {
        observeTaskUntimed(task, false);
    }

    private static void observeTaskUntimed(TrackedTask task, boolean cancelled) {
        if (task == null) return;
        long ctx = currentExecContextIdNative();
        Merges merged = CONTEXT_MERGES.computeIfAbsent(ctx, k -> new Merges());
        Set<Long> observed = CONTEXT_OBSERVED_FUTURES.computeIfAbsent(
                ctx, k -> ConcurrentHashMap.newKeySet());
        record Edge(TrackedTask task, boolean cancelled) {}
        Deque<Edge> pending = new ArrayDeque<>();
        pending.push(new Edge(task, cancelled));
        while (!pending.isEmpty()) {
            Edge edge = pending.pop();
            TrackedTask next = edge.task;
            if (!merged.traversed.add(next.taskId)) continue;
            next.observedBy.add(ctx);
            observed.add(next.taskId);
            if (next.rawThread != null && next.outcome.get() == null) {
                // Untimed Thread.join covers the uncaught-exception handler too.
                Object[] raw = readThreadOutcomeNative(next.sessionId, next.rawThreadKey);
                next.publishOutcome(new TaskOutcome(next.taskId, next.rawThreadKey, raw));
            }
            // A terminal result always permits polling this future. Only natural
            // completion joins a running function or observes its upstream stages.
            next.skipIfPending();
            Body state = next.body.get();
            boolean external = edge.cancelled || next.externallyCompleted;
            if (state == Body.SKIPPED || (!external && state == Body.PUBLISHED)) {
                TaskOutcome out = next.outcome.get();
                if (out != null) {
                    merged.merge(next.sessionId, out);
                    observed.addAll(out.observedFutures);
                }
                fileEdgeNative(next.rawThread == null ? taskContextId(next.taskId) : next.rawThreadKey, true);
                next.completedObserved.set(true);
            }
            if (external || !next.observesUpstreams) continue;
            for (int i = next.upstreams.size() - 1; i >= 0; i--) {
                Upstream up = next.upstreams.get(i);
                pending.push(new Edge(up.task, up.future.isCancelled()));
            }
        }
    }

    /** Check whether the calling ExecContext has an HB edge from an untimed wait on {@code future}. */
    private static boolean currentContextObserved(TrackedTask task, long ctx) {
        // observedBy caches direct waits. The context set also contains inherited and
        // transitive observations, which grant poll access without importing effects.
        if (task.observedBy.contains(ctx)) return true;
        Set<Long> obs = CONTEXT_OBSERVED_FUTURES.get(ctx);
        return obs != null && obs.contains(task.taskId);
    }

    /**
     * Count a non-blocking poll ({@code isDone}, {@code state}, {@code resultNow}, {@code getNow},
     * etc.) or unobserved non-async dependent registration once per future, call key and polling
     * {@code ExecContext} (file-inert, B1''', B8, M19).
     */
    private static void countUnobservedFutureAccess(
            TrackedTask task, String owner, String name, String desc) {
        if (task == null) return; // Untracked completed future (e.g., completedFuture(v))
        long ctx = currentExecContextIdNative();
        if (currentContextObserved(task, ctx)) return;
        // Deduplicated per (polling ExecContext, future, call key) -- B8's one execution context:
        // a poll another context already counted went into THAT context's window, so it says
        // nothing about this one, which must count its own timing-dependent read.
        String key = ctx + ":" + task.taskId + ":" + owner + "#" + name + desc;
        if (COUNTED_FUTURE_POLLS.add(key)) {
            countThreadProtocol(owner, name, desc);
        }
    }

    // ---- Window-end protocol, teardown, and grace-free poison gate (B1''', M5, M7, M9, M16, m5, m6, m19)

    /**
     * Run the Stage 1 window-end protocol BEFORE {@code bridge::close_with_host}:
     * <ol>
     *   <li>Bound attributed-refusal drain + quiescent-pool park/exit wait by {@code START_BUDGET}.</li>
     *   <li>Classify every supervised thread, task, pool, and scheduled task deterministically
     *       using untimed-blocking observed completion (never timing!).</li>
     *   <li>Record file-inert {@code hotspot: mod thread ...} counts for unjoined / outlived
     *       threads and delayed/periodic scheduled tasks.</li>
     *   <li>Set the grace-free JVM poison gate if any thread/pool failed quiescence or was unjoined.</li>
     * </ol>
     */
    public static String finishWindow(long remainingNanos) {
        long sid = currentSessionId;
        List<SupervisedThread> threads;
        List<SupervisedPool> pools;
        List<TrackedTask> tasks;
        List<TrackedScheduledTask> scheduled;
        // One budget across fencing, drain, dispatch restoration and teardown.
        long budget = remainingNanos < 0 ? DEFAULT_DRAIN_NANOS : remainingNanos;
        long now = System.nanoTime();
        long deadline = now + budget;
        long detachedDeadline = now + Math.min(DETACHED_DRAIN_NANOS, budget / 2);
        synchronized (STATE_LOCK) {
            accepting = false;
            closeDeadline = deadline;
            threads = List.copyOf(SESSION_THREADS);
            pools = List.copyOf(SESSION_POOLS);
            tasks = List.copyOf(SESSION_TASKS);
            scheduled = List.copyOf(SESSION_SCHEDULED_TASKS);
        }

        // A ticker shares one bounded grace interval with all raw workers,
        // execute submissions and first ticks. Never grant an observation here.
        // Ordinary one-shots retain their full drain even on a mixed pool.
        while (deadline - System.nanoTime() > 0
                && !settled(threads, pools, tasks, detachedDeadline - System.nanoTime() > 0)) {
            try {
                Thread.sleep(DRAIN_POLL_MS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
        }

        // 2. Deterministic classification (strictly by untimed-blocking observed completion, B1''').
        StringBuilder poisonReasons = new StringBuilder();
        for (SupervisedThread st : threads) {
            if (!st.task.completedObserved.get()) {
                String key = "mod thread outlived session";
                recordAttributedCountNative(
                        sid, st.tag.origin.modIdsArray(), "hotspot", key, "()V", true);
                appendReason(poisonReasons, key + " (" + st.tag.origin.modIds() + ")");
            }
        }

        for (TrackedScheduledTask st : scheduled) {
            if (st.periodic || st.delayed) {
                appendReason(poisonReasons, "scheduled delayed/periodic task (" + st.origin.modIds() + ")");
            }
        }

        Set<SupervisedPool> unjoined = new HashSet<>();
        for (TrackedTask task : tasks) {
            if (task.rawThread != null || task.rejected || !task.started.get()
                    || task.completedObserved.get()) continue;
            if (task.pool != null) unjoined.add(task.pool);
            // Charge the task owners for this missing join, independently of who created the pool.
            recordAttributedCountNative(sid, task.origin.modIdsArray(), "hotspot",
                    "mod thread not joined", "()V", true);
            appendReason(poisonReasons, "task not joined (" + task.origin.modIds() + ")");
        }
        for (SupervisedPool pool : pools) {
            // An unobserved submission always leaves its pool outlived.
            // A sample of the worker's park/exit state cannot discharge it.
            pool.quiescent = !unjoined.contains(pool) && poolWorkersSettled(pool, true, deadline)
                    && emptyQueue(pool, deadline);
            if (!pool.quiescent) {
                recordAttributedCountNative(sid, pool.origin.modIdsArray(), "hotspot",
                        "mod thread outlived session", "()V", true);
                String cause = unjoined.contains(pool) ? "pool has unjoined tasks" : "pool worker failed to park/exit";
                appendReason(poisonReasons, cause + " (" + pool.origin.modIds() + ")");
            }
        }
        synchronized (STATE_LOCK) {
            if (admissions != 0) appendReason(poisonReasons, "submission in progress at close");
        }
        if (poisonReasons.length() > 0) {
            String reason = poisonReasons.toString();
            markJvmPoisonedNative(reason);
            return reason;
        }
        return null;
    }

    private static boolean settled(List<SupervisedThread> threads, List<SupervisedPool> pools,
                                   List<TrackedTask> tasks, boolean drainDetached) {
        synchronized (STATE_LOCK) {
            if (admissions != 0) return false;
        }
        for (TrackedTask t : tasks) {
            if (t.rawThread == null && (drainDetached || !t.fireAndForget)
                    && t.started.get() && !t.rejected && !t.completedObserved.get()
                    && t.epilogueDone.getCount() != 0) return false;
        }
        if (drainDetached) {
            for (SupervisedThread st : threads) if (st.thread.isAlive()) return false;
            for (SupervisedPool pool : pools) if (!poolWorkersSettled(pool, false)) return false;
        }
        // Joined pools still require a certified park/exit before close.
        return true;
    }

    // WAITING alone includes user callbacks and custom queues. Require the JDK's
    // own park path with no intervening user frame, or the worker exit marker.
    private static boolean trustedPark(Thread worker, SupervisedPool pool) {
        if (!pool.trustedFactory || (worker.getClass() != Thread.class
                && worker.getClass() != CommonPoolWorker.class)) return false;
        if (pool.pool instanceof ThreadPoolExecutor tpe && !(tpe instanceof ScheduledThreadPoolExecutor)) {
            Class<?> queue = tpe.getQueue().getClass();
            if (queue != LinkedBlockingQueue.class && queue != java.util.concurrent.ArrayBlockingQueue.class
                    && queue != java.util.concurrent.SynchronousQueue.class) return false;
        }
        Thread.State state = worker.getState();
        if (state != Thread.State.WAITING && state != Thread.State.TIMED_WAITING) return false;
        for (StackTraceElement frame : worker.getStackTrace()) {
            if (!"java.base".equals(frame.getModuleName())) return false;
            if (pool.isForkJoin
                    ? frame.getClassName().equals("java.util.concurrent.ForkJoinPool")
                        && frame.getMethodName().equals("awaitWork")
                    : frame.getClassName().equals("java.util.concurrent.ThreadPoolExecutor")
                        && frame.getMethodName().equals("getTask")) return true;
        }
        return false;
    }

    private static List<PoolWorker> workers(SupervisedPool pool) {
        synchronized (STATE_LOCK) { return List.copyOf(pool.workers); }
    }

    private static boolean poolWorkersSettled(SupervisedPool pool, boolean certifyExit) {
        return poolWorkersSettled(pool, certifyExit, 0);
    }

    private static boolean poolWorkersSettled(SupervisedPool pool, boolean certifyExit, long deadline) {
        for (PoolWorker worker : workers(pool)) {
            Thread w = worker.thread.get();
            if (w != null && w.isAlive()) {
                // A timed park can expire between isAlive and getStackTrace.
                // Retry an unstable final sample within the original budget.
                while (!trustedPark(w, pool) && w.isAlive()) {
                    if (!certifyExit || deadline == 0 || deadline - System.nanoTime() <= 0) return false;
                    try {
                        Thread.sleep(DRAIN_POLL_MS);
                    } catch (InterruptedException interrupted) {
                        Thread.currentThread().interrupt();
                        return false;
                    }
                }
                if (w.isAlive()) continue;
            }
            if (w != null && w.getThreadGroup() != null) return false; // NEW
            if (certifyExit && !pool.isForkJoin) {
                ThreadTag tag = worker.tag;
                if (tag.exit == null || !tag.exit.equals(WorkerExit.snapshot(tag))) return false;
            }
        }
        return true;
    }

    // A cancelled FutureTask can remain queued even with no workers. Require
    // physical emptiness. A custom queue's callback (or a contended queue lock)
    // must never block the dispatcher.
    private static boolean emptyQueue(SupervisedPool pool, long deadline) {
        if (pool.isForkJoin) {
            ForkJoinPool fj = (ForkJoinPool) pool.pool;
            return !fj.hasQueuedSubmissions() && fj.getQueuedTaskCount() == 0;
        }
        // A JDK single-thread delegate has a private queue. No outside
        // submissions are admitted. Every tracked task must have been joined.
        if (!(pool.pool instanceof ThreadPoolExecutor tpe)) return true;
        BlockingQueue<Runnable> queue = tpe.getQueue();
        if (queue.getClass() == LinkedBlockingQueue.class
                || queue.getClass() == java.util.concurrent.SynchronousQueue.class) return queue.isEmpty();
        try {
            return deadline - System.nanoTime() > 0 && runUntil("decaf-queue-check", deadline,
                    () -> deadline - System.nanoTime() > 0 && queue.isEmpty());
        } catch (InterruptedException interrupted) {
            Thread.currentThread().interrupt();
            return false;
        }
    }

    // Even a timed Thread.join can wait indefinitely for the public Thread
    // monitor. Only signal completion on a private latch, including on failure.
    private static boolean runUntil(String name, long deadline, Callable<Boolean> action)
            throws InterruptedException {
        CountDownLatch done = new CountDownLatch(1);
        AtomicBoolean success = new AtomicBoolean();
        Thread.ofPlatform().daemon().inheritInheritableThreadLocals(false).name(name).start(() -> {
            try {
                success.set(action.call());
            } catch (Throwable failure) {
                // Leave success false. The supervisor cannot certify completion.
            } finally {
                done.countDown();
            }
        });
        return done.await(Math.max(0, deadline - System.nanoTime()), TimeUnit.NANOSECONDS) && success.get();
    }

    /** Called after clearDispatch fenced renames. A survivor can own the dispatch
     * monitor. On a poisoned VM only, restore best-effort without delaying close
     * beyond its budget or letting a blocked helper rename a later attachment. */
    public static void restoreDispatchName(Thread thread, String saved) {
        boolean supervised;
        synchronized (STATE_LOCK) {
            supervised = admissions != 0 || !SESSION_THREADS.isEmpty()
                    || !SESSION_TASKS.isEmpty() || !SESSION_POOLS.isEmpty();
        }
        // Bare bridge fixtures without supervised work need no sandbox JNI.
        if (!supervised || jvmPoisonedReasonNative() == null) {
            thread.setName(saved);
            return;
        }
        long now = System.nanoTime();
        long left = closeDeadline - now;
        if (left <= 0) return;
        boolean[] pending = {true};
        try {
            // Reserve at least half the remaining time for pool shutdown.
            runUntil("decaf-restore-name", now + Math.min(left / 2, TimeUnit.MILLISECONDS.toNanos(50)), () -> {
                synchronized (thread) {
                    // Cancel and write are mutually exclusive. The helper only
                    // takes this private lock once it owns the public monitor.
                    synchronized (pending) {
                        if (pending[0]) thread.setName(saved);
                    }
                }
                return true;
            });
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        } finally {
            synchronized (pending) { pending[0] = false; }
        }
    }

    private static boolean stopPools(List<SupervisedPool> pools, boolean singleLaunch, long deadline)
            throws InterruptedException {
        if (pools.isEmpty() || (singleLaunch && pools.stream().noneMatch(p -> p.quiescent))) return true;
        // shutdownNow itself can block (custom queue drain/interrupt callbacks).
        // Keep every such operation off the dispatch thread, under one deadline.
        return runUntil("decaf-pool-teardown", deadline, () -> {
            for (SupervisedPool pool : pools) {
                if (!singleLaunch || pool.quiescent) pool.pool.shutdownNow();
            }
            for (SupervisedPool pool : pools) {
                if (singleLaunch && !pool.quiescent) continue;
                if (!pool.pool.awaitTermination(Math.max(0, deadline - System.nanoTime()),
                        TimeUnit.NANOSECONDS)) return false;
                for (PoolWorker record : workers(pool)) {
                    Thread worker = record.thread.get();
                    if (worker != null && worker.isAlive() && !worker.join(java.time.Duration.ofNanos(
                            Math.max(0, deadline - System.nanoTime())))) return false;
                }
                // Already charged dirty exits need only terminate. Recheck newly
                // exited workers on pools we previously classified as clean.
                if (!poolWorkersSettled(pool, pool.quiescent)) return false;
            }
            return true;
        });
    }

    public static void teardown(long sessionId, boolean singleLaunch) throws InterruptedException {
        List<SupervisedPool> pools;
        List<Timer> timers;
        long deadline;
        synchronized (STATE_LOCK) {
            timers = List.copyOf(TIMERS.keySet());
            pools = List.copyOf(SESSION_POOLS);
            deadline = closeDeadline;
            if (pools.isEmpty() && SESSION_TASKS.isEmpty() && SESSION_THREADS.isEmpty()) {
                retireWindow();
                return;
            }
        }
        // Single launch leaves raw survivors and non-quiescent pools alone.
        // Only workers actually targeted by shutdown can produce interrupt noise.
        long[] targets = singleLaunch ? pools.stream().filter(p -> p.quiescent)
                .flatMap(p -> workers(p).stream()).mapToLong(w -> w.tag.threadKey).toArray() : null;
        setTeardownInProgressNative(sessionId, true, targets);
        try {
            // The real Timer owns a private queue. cancel() prevents later
            // ticks, without interrupting an already running mod callback.
            for (Timer timer : timers) timer.cancel();
            boolean clean = stopPools(pools, singleLaunch, deadline);
            long left = TimeUnit.NANOSECONDS.toMillis(Math.max(0, deadline - System.nanoTime()));
            if (!waitInFlightWorkerNatives(Math.min(DEFAULT_NATIVE_DRAIN_MS, left)) || !clean) {
                throw new IllegalStateException("worker shutdown or native drain not certified");
            }
        } finally {
            setTeardownInProgressNative(sessionId, false, null);
            synchronized (STATE_LOCK) { retireWindow(); }
        }
    }

    /**
     * Shutdown of an embedded (Sunrise) session, the one session its process opens
     * (threads.md §4.2 item 3, §7.6). Called once, when the session closes at game
     * shutdown, never at the end of the entrypoint phase: there is no later session
     * in this JVM, so nothing needs to quiesce for reuse, and Distant Horizons'
     * ticker (which catches InterruptedException and loops) simply keeps running
     * until here, as on real Fabric.
     *
     * <p>Real JVM semantics under the given budget:
     * <ul>
     *   <li>A logically daemon worker is abandoned, as System.exit and DestroyJavaVM
     *       abandon daemon threads. Its pool is not shut down or interrupted.</li>
     *   <li>A pool that was quiescent at the entrypoint boundary is shut down and must
     *       certify, as {@link #teardown} requires: it has had no task since (admission
     *       closed at the boundary), so its idle workers stop on the interrupt. If any of
     *       its live workers is not logically daemon, the real JVM would wait for it at
     *       exit (an idle core worker of a never-shut-down default-factory pool), so it is
     *       a survivor and counted too (review P2-1), even though Decaf stops it.</li>
     *   <li>A pool with a worker that is non-daemon, or whose daemon flag Decaf cannot
     *       prove, is shut down and awaited; a survivor is counted.</li>
     *   <li>A raw thread is never interrupted. A live one that is not logically daemon
     *       is counted.</li>
     * </ul>
     * Every non-daemon worker that survives is counted under
     * {@code hotspot#mod thread outlived shutdown()V}, attributed to its owners, and
     * named in the returned note (null when there is none). Each of them was already
     * counted at the boundary by {@link #finishWindow}, so the game's report, written
     * before shutdown, already holds it. Throws when a quiescent pool fails to certify
     * or worker natives do not drain, as {@link #teardown} does.
     */
    public static String shutdownSession(long sessionId, long budgetNanos) throws InterruptedException {
        List<SupervisedPool> pools;
        List<SupervisedThread> threads;
        List<Timer> timers;
        long deadline = System.nanoTime() + Math.max(0, budgetNanos);
        synchronized (STATE_LOCK) {
            timers = List.copyOf(TIMERS.keySet());
            pools = List.copyOf(SESSION_POOLS);
            threads = List.copyOf(SESSION_THREADS);
            if (pools.isEmpty() && SESSION_TASKS.isEmpty() && SESSION_THREADS.isEmpty()) {
                retireWindow();
                return null;
            }
        }
        List<SupervisedPool> stop = new ArrayList<>();
        // Sampled before the stop interrupts them: quiescent pools whose live workers
        // include a non-daemon one, which the real JVM would wait for at exit.
        Set<SupervisedPool> idleNonDaemon = new HashSet<>();
        for (SupervisedPool pool : pools) {
            if (pool.quiescent || !logicallyDaemon(pool)) stop.add(pool);
            if (pool.quiescent && hasLiveNonDaemonWorker(pool)) idleNonDaemon.add(pool);
        }
        // Only workers of pools actually being shut down can produce interrupt noise.
        long[] targets = stop.stream().flatMap(p -> workers(p).stream())
                .mapToLong(w -> w.tag.threadKey).toArray();
        StringBuilder outlived = new StringBuilder();
        setTeardownInProgressNative(sessionId, true, targets);
        try {
            for (Timer timer : timers) timer.cancel();
            Set<SupervisedPool> stopped = stopPoolsAtShutdown(stop, deadline);
            boolean certified = true;
            for (SupervisedPool pool : stop) {
                if (idleNonDaemon.contains(pool)) {
                    recordAttributedCountNative(sessionId, pool.origin.modIdsArray(), "hotspot",
                            "mod thread outlived shutdown", "()V", true);
                    appendReason(outlived, "idle pool worker (" + pool.origin.modIds() + ")");
                }
                if (stopped.contains(pool)) continue;
                if (pool.quiescent) {
                    certified = false;
                    continue;
                }
                recordAttributedCountNative(sessionId, pool.origin.modIdsArray(), "hotspot",
                        "mod thread outlived shutdown", "()V", true);
                appendReason(outlived, "pool worker (" + pool.origin.modIds() + ")");
            }
            for (SupervisedThread st : threads) {
                if (!st.thread.isAlive() || logicallyDaemon(st.thread)) continue;
                recordAttributedCountNative(sessionId, st.tag.origin.modIdsArray(), "hotspot",
                        "mod thread outlived shutdown", "()V", true);
                appendReason(outlived, "thread (" + st.tag.origin.modIds() + ")");
            }
            if (outlived.length() > 0) markJvmPoisonedNative("outlived shutdown: " + outlived);
            long left = TimeUnit.NANOSECONDS.toMillis(Math.max(0, deadline - System.nanoTime()));
            if (!waitInFlightWorkerNatives(Math.min(DEFAULT_NATIVE_DRAIN_MS, left)) || !certified) {
                throw new IllegalStateException("worker shutdown or native drain not certified");
            }
        } finally {
            setTeardownInProgressNative(sessionId, false, null);
            synchronized (STATE_LOCK) { retireWindow(); }
        }
        return outlived.length() == 0 ? null : "outlived shutdown: " + outlived;
    }

    /** Only an explicit logical {@code true} is daemon. An unregistered flag is unproven. */
    private static boolean logicallyDaemon(Thread t) {
        synchronized (STATE_LOCK) {
            return Boolean.TRUE.equals(LOGICAL_DAEMON.get(t));
        }
    }

    /** Whether any live worker of {@code pool} is not (provably) logically daemon. */
    private static boolean hasLiveNonDaemonWorker(SupervisedPool pool) {
        for (PoolWorker record : workers(pool)) {
            Thread worker = record.thread.get();
            if (worker != null && worker.isAlive() && !logicallyDaemon(worker)) return true;
        }
        return false;
    }

    /** A pool is daemon when it has a live worker and every live worker is logically daemon. */
    private static boolean logicallyDaemon(SupervisedPool pool) {
        boolean any = false;
        for (PoolWorker record : workers(pool)) {
            Thread worker = record.thread.get();
            if (worker == null || !worker.isAlive()) continue;
            if (!logicallyDaemon(worker)) return false;
            any = true;
        }
        return any;
    }

    /**
     * {@link #stopPools} for shutdown, per pool: answers the pools that terminated (and,
     * for a pool quiescent at the boundary, certified their workers' exit) before the
     * deadline. shutdownNow can run custom queue callbacks, so it stays off the
     * dispatch thread under one deadline, as in {@link #stopPools}.
     */
    private static Set<SupervisedPool> stopPoolsAtShutdown(List<SupervisedPool> pools, long deadline)
            throws InterruptedException {
        Set<SupervisedPool> stopped = ConcurrentHashMap.newKeySet();
        if (pools.isEmpty()) return stopped;
        runUntil("decaf-pool-shutdown", deadline, () -> {
            for (SupervisedPool pool : pools) pool.pool.shutdownNow();
            for (SupervisedPool pool : pools) {
                if (!pool.pool.awaitTermination(Math.max(0, deadline - System.nanoTime()),
                        TimeUnit.NANOSECONDS)) continue;
                boolean joined = true;
                for (PoolWorker record : workers(pool)) {
                    Thread worker = record.thread.get();
                    if (worker != null && worker.isAlive() && !worker.join(java.time.Duration.ofNanos(
                            Math.max(0, deadline - System.nanoTime())))) {
                        joined = false;
                        break;
                    }
                }
                if (joined && poolWorkersSettled(pool, pool.quiescent)) stopped.add(pool);
            }
            return true;
        });
        return Set.copyOf(stopped);
    }

    // An embedded launch retires its workers when its session closes. Keep
    // dispatch identity, logical daemon flags and jar owners for later callbacks.
    // The CLI and short scopes already cleared dispatch before teardown.
    private static boolean releaseOnClose;
    private static void retireWindow() {
        if (dispatchThread == null) releaseSession();
        else releaseOnClose = true;
    }

    private static void releaseSession() {
        // Surviving workers keep their weak tags for routing late events only.
        launchCommonPool = null;
        SESSION_POOLS.clear();
        SESSION_THREADS.clear();
        TIMERS.clear();
        SESSION_TASKS.clear();
        SESSION_SCHEDULED_TASKS.clear();
        POOL_RECORDS.clear();
        FUTURE_TASKS.clear();
        THREAD_RECORDS.clear();
        LATCH_TASKS.clear();
        COMMON_POOL_WORKERS.clear();
        registerJarOwners(null, null);
        clearPluginMods();
        MOD_UEH.clear();
        EXPLICIT_NAME.clear();
        LOGICAL_DAEMON.clear();
        UNWRAPPED_FACTORIES.clear();
        CONTEXT_OBSERVED_FUTURES.clear();
        CONTEXT_MERGES.clear();
        COUNTED_FUTURE_POLLS.clear();
    }

    private static void appendReason(StringBuilder sb, String item) {
        if (sb.length() > 0) sb.append("; ");
        sb.append(item);
    }

    static void requireOwned(Thread t) {
        if (t == Thread.currentThread()) return;
        synchronized (STATE_LOCK) {
            ThreadTag tag = THREAD_TAGS.get(t);
            if (tag != null && tag.sessionId == currentSessionId && accepting) return;
        }
        throw new Refused("thread outside mod session");
    }

    private static TrackedTask prepareRawWorker(Thread t, ThreadTag tag) {
        TrackedTask task = newTrackedTask(tag.origin, List.of(), false, false);
        task.rawThread = t;
        task.rawThreadKey = tag.threadKey;
        fileEdgeNative(tag.threadKey, false);
        Set<Long> inherited = CONTEXT_OBSERVED_FUTURES.remove(taskContextId(task.taskId));
        if (inherited != null) CONTEXT_OBSERVED_FUTURES.put(tag.threadKey, inherited);
        t.setUncaughtExceptionHandler(makeWorkerUeh());
        return task;
    }

    // JDK 25 takes the public monitor inside Thread.start, after virtual dispatch.
    // Serialize only enrollment. In particular, neither our private lock nor the
    // Thread monitor may surround a mod override or its call to super.start().
    static Object start(Thread t, java.lang.invoke.MethodHandle original, Object[] args) throws Throwable {
        admit("Thread#start");
        ThreadTag tag;
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                tag = THREAD_TAGS.get(t);
            }
        } catch (AdmissionClosed closed) {
            throw admissionRefused("Thread#start");
        }
        if (tag == null || tag.sessionId != currentSessionId || tag.poolWorker)
            throw new Refused("unregistered mod thread");
        // Admission closing in between is refused after both monitors are released.
        boolean closed = false;
        synchronized (tag) {
            if (!tag.rawStarted) {
                requireOrigin(tag.origin);
                reserveModThreads(1, "Thread#start");
                reserveHardSafetyFuse();
                TrackedTask task = prepareRawWorker(t, tag);
                t.setDaemon(true);
                SupervisedThread st = new SupervisedThread(t, tag, task);
                try {
                    synchronized (STATE_LOCK) {
                        checkAccepting();
                        tag.rawStarted = true;
                        SESSION_THREADS.add(st);
                        THREAD_RECORDS.put(t, st);
                    }
                } catch (AdmissionClosed c) {
                    closed = true;
                }
            }
            if (!closed) tag.startCalls++;
        }
        if (closed) throw admissionRefused("Thread#start");
        try {
            return (Object) original.invokeExact(args);
        } finally {
            synchronized (tag) {
                // A competing or nested start may still enter start0. Only the
                // last return can roll back a thread left NEW by an override.
                if (--tag.startCalls == 0 && !t.isAlive() && t.getThreadGroup() != null) {
                    synchronized (STATE_LOCK) {
                        tag.rawStarted = false;
                        SupervisedThread st = THREAD_RECORDS.get(t);
                        THREAD_RECORDS.remove(t);
                        if (st != null) {
                            SESSION_THREADS.remove(st);
                            SESSION_TASKS.remove(st.task);
                        }
                    }
                }
            }
        }
    }

    static void joined(Thread t) {
        SupervisedThread st;
        ThreadTag tag;
        synchronized (STATE_LOCK) {
            st = THREAD_RECORDS.get(t);
            tag = THREAD_TAGS.get(t);
        }
        if (tag == null || t.isAlive() || t.getThreadGroup() != null) return;
        if (st != null) observeTaskUntimed(st.task);
        else if (tag.poolWorker) {
            // A pool thread is not one particular task. A negative key grants
            // thread poll permission only and cannot observe a future's effects.
            CONTEXT_OBSERVED_FUTURES.computeIfAbsent(currentExecContextIdNative(),
                    ignored -> ConcurrentHashMap.newKeySet()).add(-tag.threadKey);
        }
    }

    static void pollThread(Thread t, String name, String desc) {
        if (t == Thread.currentThread()) return;
        SupervisedThread st;
        ThreadTag tag;
        synchronized (STATE_LOCK) {
            st = THREAD_RECORDS.get(t);
            tag = THREAD_TAGS.get(t);
        }
        if (st != null) {
            countUnobservedFutureAccess(st.task, "java/lang/Thread", name, desc);
        } else if (tag != null && tag.poolWorker) {
            long ctx = currentExecContextIdNative();
            Set<Long> observed = CONTEXT_OBSERVED_FUTURES.get(ctx);
            if (observed != null && observed.contains(-tag.threadKey)) return;
            if (COUNTED_FUTURE_POLLS.add("thread:" + ctx + ":" + tag.threadKey + ":" + name + desc))
                countThreadProtocol("java/lang/Thread", name, desc);
        }
    }

    public static void beforeTimer(boolean daemon) {
        if (!daemon) throw new Refused("unsupported non-daemon or subclass Timer");
        requireOrigin(resolveOrigin(null));
        admit("Timer#<init>");
        reserveModThreads(1, "Timer");
        reserveHardSafetyFuse();
    }

    // JDK 25 starts exactly one private thread in Timer(String, boolean).
    // The object is still on the constructor's operand stack, with an empty
    // queue. Bind that worker before any call can enqueue a mod TimerTask.
    // Keeping the actual TimerTask preserves its cancellation state, monitor,
    // scheduledExecutionTime and the JDK's fixed-delay clock semantics.
    public static void registerTimer(Timer timer) {
        try {
            Thread worker;
            try { worker = timerThreadNative(timer); }
            catch (NoSuchFieldError incompatibleJdk) { throw new Refused("unverified Timer layout"); }
            if (worker == null || !worker.isDaemon()) throw new Refused("unverified Timer worker");
            Origin origin = requireOrigin(resolveOrigin(null));
            ThreadTag tag = new ThreadTag(currentSessionId, NEXT_THREAD_KEY.getAndIncrement(), origin);
            tag.rawStarted = true;
            TrackedTask task = prepareRawWorker(worker, tag);
            SupervisedThread st = new SupervisedThread(worker, tag, task);
            try {
                synchronized (STATE_LOCK) {
                    checkAccepting();
                    LOGICAL_DAEMON.put(worker, Boolean.TRUE);
                    EXPLICIT_NAME.put(worker, Boolean.TRUE);
                    THREAD_TAGS.put(worker, tag);
                    THREAD_RECORDS.put(worker, st);
                    SESSION_THREADS.add(st);
                    TIMERS.put(timer, st);
                }
            } catch (AdmissionClosed closed) {
                throw admissionRefused("Timer#<init>");
            }
        } catch (RuntimeException | Error failure) {
            timer.cancel();
            throw failure;
        }
    }

    static Object timerCall(Timer timer, String name, java.lang.invoke.MethodHandle original, Object[] args)
            throws Throwable {
        SupervisedThread st;
        synchronized (STATE_LOCK) { st = TIMERS.get(timer); }
        if (st == null) throw new Refused("unregistered Timer");
        if (name.equals("cancel") || name.equals("purge")) return (Object) original.invokeExact(args);
        Origin submitter = resolveOrigin(null);
        // The real TimerTask must keep its JDK cancellation and clock state.
        // The Timer worker has a single immutable tag, so it cannot switch owners per tick.
        Origin origin = args[1] == null ? submitter : taskOrigin(submitter, args[1]);
        if (!st.tag.origin.equals(submitter) || !st.tag.origin.equals(origin)) {
            recordAttributedCountNative(st.tag.sessionId, origin.modIdsArray(), "hotspot",
                    "cross-origin Timer submission", "()V", true);
            throw new Refused("cross-origin Timer submission");
        }
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                admissions++;
            }
        } catch (AdmissionClosed closed) {
            throw admissionRefused("Timer#" + name);
        }
        try {
            Object result = (Object) original.invokeExact(args);
            recordAttributedCountNative(st.tag.sessionId, st.tag.origin.modIdsArray(), "hotspot",
                    "scheduled delayed/periodic task", "()V", true);
            GameTouch.outcome("scheduled task", args[1].getClass(), "timer");
            return result;
        } finally {
            synchronized (STATE_LOCK) { admissions--; }
        }
    }

    public static void onPoolConstruct(ThreadPoolExecutor pool) {
        // A subclass may override every accessor, including during super().
        boolean scheduled = pool.getClass() == ScheduledThreadPoolExecutor.class;
        if (pool.getClass() != ThreadPoolExecutor.class && !scheduled) return;
        Origin origin = resolveOrigin(null);
        if (origin.modIds().isEmpty()) return;
        admit(scheduled ? "ScheduledThreadPoolExecutor#<init>" : "ThreadPoolExecutor#<init>");
        // ScheduledThreadPoolExecutor always uses its core size and an
        // unbounded delay queue. Even core size zero can create one worker.
        int maximum = scheduled ? Math.max(1, pool.getCorePoolSize()) : pool.getMaximumPoolSize();
        boolean unbounded = maximum == Integer.MAX_VALUE;
        if (unbounded) countThreadProtocol("hotspot", "unbounded thread pool", "()V");
        else reserveModThreads(maximum, "ThreadPoolExecutor");
        BlockingQueue<Runnable> queue = pool.getQueue();
        boolean saturable = !scheduled && !unbounded && (queue.getClass() != LinkedBlockingQueue.class
                || queue.remainingCapacity() < Integer.MAX_VALUE);
        SupervisedPool sp = new SupervisedPool(currentSessionId, pool, origin, false, unbounded, saturable);
        ThreadFactory factory = pool.getThreadFactory();
        sp.trustedFactory = factory.getClass() == DEFAULT_THREAD_FACTORY_CLASS;
        pool.setThreadFactory(wrapFactory(factory, origin, sp));
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                SESSION_POOLS.add(sp);
                POOL_RECORDS.put(pool, sp);
            }
        } catch (AdmissionClosed closed) {
            throw admissionRefused(scheduled ? "ScheduledThreadPoolExecutor#<init>" : "ThreadPoolExecutor#<init>");
        }
    }

    static Object executor(String name, String desc, Object[] args) {
        if (name.equals("defaultThreadFactory")) return Executors.defaultThreadFactory();
        Origin origin = resolveOrigin(null);
        // Only the old identity regression probes request a simulated pool.
        if (origin.modIds().isEmpty() && testHooksEnabled()) return InlineExecutor.factory(name, desc, args);
        requireOrigin(origin);
        // Only the factories that build a supervised pool need admission; the rest are counted.
        if (name.startsWith("newFixed") || name.startsWith("newCached")
                || name.startsWith("newScheduled") || name.startsWith("newSingleThread"))
            admit("Executors#" + name);
        boolean custom = desc.contains("Ljava/util/concurrent/ThreadFactory;");
        ThreadFactory factory = custom ? (ThreadFactory) args[args.length - 1] : Executors.defaultThreadFactory();
        if (name.equals("newFixedThreadPool") || name.equals("newCachedThreadPool")) {
            ThreadPoolExecutor pool = (ThreadPoolExecutor) (name.equals("newFixedThreadPool")
                    ? Executors.newFixedThreadPool((int) args[0], factory) : Executors.newCachedThreadPool(factory));
            onPoolConstruct(pool);
            return pool;
        }
        if (name.equals("newScheduledThreadPool")) {
            var pool = (ScheduledThreadPoolExecutor) Executors.newScheduledThreadPool((int) args[0], factory);
            onPoolConstruct(pool);
            return pool;
        }
        if (name.equals("newSingleThreadExecutor") || name.equals("newSingleThreadScheduledExecutor")) {
            java.util.Objects.requireNonNull(factory);
            reserveModThreads(1, name);
            SupervisedPool sp = new SupervisedPool(currentSessionId, null, origin, false, false, false);
            sp.trustedFactory = factory.getClass() == DEFAULT_THREAD_FACTORY_CLASS;
            // A scheduled executor orders its queue by time, not by submission.
            if (name.equals("newSingleThreadExecutor")) sp.orderedId = NEXT_ORDERED_POOL.getAndIncrement();
            ThreadFactory wrapped = wrapFactory(factory, origin, sp);
            sp.pool = name.equals("newSingleThreadExecutor")
                    ? Executors.newSingleThreadExecutor(wrapped) : Executors.newSingleThreadScheduledExecutor(wrapped);
            try {
                synchronized (STATE_LOCK) {
                    checkAccepting();
                    SESSION_POOLS.add(sp);
                    POOL_RECORDS.put(sp.pool, sp);
                }
            } catch (AdmissionClosed closed) {
                throw admissionRefused("Executors#" + name);
            }
            return sp.pool;
        }
        return Boundary.counted("java/util/concurrent/Executors", name, desc,
                java.lang.invoke.MethodType.fromMethodDescriptorString(desc, null).returnType());
    }

    static boolean supervised(Executor pool) {
        synchronized (STATE_LOCK) { return POOL_RECORDS.containsKey(pool); }
    }

    static void setFactory(ThreadPoolExecutor pool, ThreadFactory factory) {
        java.util.Objects.requireNonNull(factory);
        SupervisedPool sp;
        synchronized (STATE_LOCK) { sp = POOL_RECORDS.get(pool); }
        // A custom factory may have left workers running its own code.
        if (factory.getClass() != DEFAULT_THREAD_FACTORY_CLASS) sp.trustedFactory = false;
        pool.setThreadFactory(wrapFactory(factory, sp.origin, sp));
    }

    /** A longer delay is no part of selection, and one task may not hold the launch for longer. */
    private static final long SELECTION_DELAY_NANOS = TimeUnit.SECONDS.toNanos(5);
    private static final long SELECTION_WAIT_NANOS = TimeUnit.SECONDS.toNanos(30);

    /** Mixin selects its configs from here on: {@link #closeSelection} waits for what it schedules. */
    public static void openSelection() {
        boolean proves = holdAsksAwaitedNative();
        synchronized (STATE_LOCK) {
            if (Thread.currentThread() != dispatchThread) return;
            selectionTasks = new ArrayList<>();
            selectionProves = proves;
        }
    }

    /**
     * Wait for the one-shot tasks the dispatch thread scheduled during selection, such as a config
     * plugin's delayed save. Nothing orders such a task with the entrypoints, so real Java may well
     * run it here: the main thread is only slow. Decaf always does, or the same launch would find
     * the file saved before or after the file epoch that ends selection. The wait observes no
     * result and orders nothing ({@code docs/hotspot/threads.md} §7.2). A task that is not done in
     * time falls back to rule E3.
     *
     * <p>If the launch may hold its bootstrap effects, this also says which delayed tasks ended for
     * certain ({@link #provenComplete}). The rest close the hold, as every delayed task's count does
     * without a proof.
     */
    public static void closeSelection() {
        long deadline = System.nanoTime() + SELECTION_WAIT_NANOS;
        boolean interrupted = false;
        var completed = new ArrayList<AwaitedTask>();
        List<AwaitedTask> waited;
        for (int next = 0;; next++) {
            AwaitedTask awaited;
            synchronized (STATE_LOCK) {
                if (selectionTasks == null || Thread.currentThread() != dispatchThread) return;
                if (next == selectionTasks.size()) {
                    waited = selectionTasks;
                    selectionTasks = null;
                    break;
                }
                awaited = selectionTasks.get(next);
            }
            String outcome = "completed";
            try {
                awaited.future.get(Math.max(0, deadline - System.nanoTime()), TimeUnit.NANOSECONDS);
                completed.add(awaited);
            } catch (InterruptedException e) {
                outcome = "interrupted";
                interrupted = true;
                deadline = System.nanoTime();
            } catch (java.util.concurrent.ExecutionException | CancellationException
                    | java.util.concurrent.TimeoutException e) {
                // Its owner's to see. The window's own refusals and counts are recorded already.
                outcome = e instanceof java.util.concurrent.TimeoutException ? "timed_out"
                        : e instanceof CancellationException ? "cancelled" : "failed";
            }
            GameTouch.outcome("task awaited by selection", null, outcome);
        }
        for (AwaitedTask awaited : waited) {
            if (awaited.pool == null) continue;
            boolean proven = completed.contains(awaited) && provenComplete(awaited);
            settleAwaitedCountNative(awaited.task.taskId, proven);
            GameTouch.outcome("delayed task's count", null, proven ? "proven_complete" : "not_proven");
        }
        selectionProves = false;
        fileAwaitedNative(0);
        GameTouch.stage("selection closed");
        if (interrupted) Thread.currentThread().interrupt();
    }

    /** Whether {@link #closeSelection} is to wait for {@code task}. Called before it can start. */
    private static boolean awaitedBySelection(TrackedTask task, long delayNanos) {
        synchronized (STATE_LOCK) {
            if (selectionTasks == null || Thread.currentThread() != dispatchThread
                    || delayNanos > SELECTION_DELAY_NANOS) return false;
        }
        fileAwaitedNative(taskContextId(task.taskId));
        return true;
    }

    /**
     * Whether {@code awaited}, whose future answered normally, left nothing that can still run. Its
     * count stands for nothing else: the body really ran, under the hooks that watch every body, so a
     * game use in it is on record already (docs/hotspot/fabric.md, "Holding bootstrap effects").
     *
     * <p>The body must have been published by one of the pool's own workers. Every worker of the pool
     * must be {@link #bareWorker bare}, as a factory's code around one is no part of any task. A
     * worker still on its way there is not known to be.
     */
    private static boolean provenComplete(AwaitedTask awaited) {
        TrackedTask task = awaited.task;
        ThreadTag ranOn = task.ranOn;
        if (ranOn == null || untrackedStage || task.leftWork || task.externallyCompleted
                || task.body.get() != Body.PUBLISHED || task.outcome.get() == null) return false;
        boolean own = false;
        synchronized (STATE_LOCK) {
            if (task.sessionId != currentSessionId) return false;
            for (PoolWorker worker : awaited.pool.workers) {
                if (!worker.tag.bare) return false;
                own |= worker.tag == ranOn;
            }
            // A stage registered elsewhere may be waiting for this body, or have been started by it.
            for (TrackedTask other : SESSION_TASKS) {
                if (!other.upstreams.isEmpty() && other.epilogueDone.getCount() != 0) return false;
            }
        }
        return own;
    }

    /**
     * Whether the current thread, at the start of its pool command, is a plain {@code Thread} with
     * nothing but {@code Thread#run} and Decaf's wrapper below. A factory can wrap the command or
     * override {@code run}. Hidden frames are asked for: a method reference leaves no other.
     */
    private static boolean bareWorker() {
        if (Thread.currentThread().getClass() != Thread.class) return false;
        String self = ModThreads.class.getName();
        return StackWalker.getInstance(Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE,
                StackWalker.Option.SHOW_HIDDEN_FRAMES)).walk(frames -> frames.allMatch(frame -> {
            Class<?> owner = frame.getDeclaringClass();
            return owner == Thread.class || owner.getClassLoader() == ModThreads.class.getClassLoader()
                    && (owner == ModThreads.class || owner.getName().startsWith(self + "$"));
        }));
    }

    static ScheduledFuture<?> schedule(ScheduledExecutorService pool, String name, String desc, Object[] args) {
        boolean periodic = !name.equals("schedule");
        boolean delayed = (long) args[2] != 0;
        TimeUnit unit = (TimeUnit) args[args.length - 1];
        java.util.Objects.requireNonNull(args[1]);
        java.util.Objects.requireNonNull(unit);
        SupervisedPool sp;
        synchronized (STATE_LOCK) { sp = POOL_RECORDS.get(pool); }
        TrackedTask task = beginSubmission(taskOrigin(resolveOrigin(null), args[1]), sp,
                "ScheduledExecutorService#" + name);
        task.fireAndForget = delayed || periodic;
        try {
            ScheduledFuture<?> future;
            boolean awaited = !periodic && awaitedBySelection(task, unit.toNanos((long) args[2]));
            // Exactly the JDK's pool: a subclass may replace the future or run code around the task.
            task.proving = awaited && delayed && selectionProves && onDispatch()
                    && sp != null && sp.pool == pool && pool.getClass() == ScheduledThreadPoolExecutor.class;
            if (periodic) {
                Runnable body = (Runnable) args[1];
                // JDK guarantees no overlap between iterations. A periodic
                // future has no successful terminal result. Use a fresh
                // window on every tick, with no implied completion edge.
                Runnable tick = () -> {
                    TrackedTask iteration = new TrackedTask(task.sessionId, NEXT_TASK_ID.getAndIncrement(),
                            task.origin, List.of(), false);
                    try { runInTaskWindow(iteration, body); }
                    finally {
                        // Drain through the first epilogue, even on refusal.
                        // Later iterations never publish a periodic completion.
                        task.epilogueDone.countDown();
                    }
                };
                future = name.equals("scheduleAtFixedRate")
                        ? pool.scheduleAtFixedRate(tick, (long) args[2], (long) args[3], unit)
                        : pool.scheduleWithFixedDelay(tick, (long) args[2], (long) args[3], unit);
            } else if (desc.startsWith("(Ljava/util/concurrent/Callable;")) {
                future = pool.schedule(() -> callInTaskWindow(task, (Callable<?>) args[1]), (long) args[2], unit);
            } else {
                future = pool.schedule(() -> runInTaskWindow(task, (Runnable) args[1]), (long) args[2], unit);
            }
            registerFutureTask(future, task);
            if (awaited) synchronized (STATE_LOCK) {
                if (selectionTasks != null) selectionTasks.add(new AwaitedTask(future, task, task.proving ? sp : null));
            }
            if (periodic || delayed) {
                if (task.proving) recordAwaitedCountNative(task.sessionId, task.origin.modIdsArray(), task.taskId);
                else recordAttributedCountNative(task.sessionId, task.origin.modIdsArray(), "hotspot",
                        "scheduled delayed/periodic task", "()V", true);
                synchronized (STATE_LOCK) {
                    SESSION_SCHEDULED_TASKS.add(new TrackedScheduledTask(
                            task.sessionId, task.origin, future, periodic, delayed));
                }
                String kind = periodic ? "periodic" : awaited ? "once_awaited" : "once_not_awaited";
                GameTouch.outcome("scheduled task", args[1].getClass(), kind);
                GameTouch.outcome("scheduled task's pool", pool.getClass(), kind);
            }
            return future;
        } catch (RuntimeException | Error failure) {
            rollbackSubmission(task);
            throw failure;
        } finally {
            endSubmission(task);
        }
    }

    static Future<?> submit(ExecutorService pool, String desc, Object[] args) {
        java.util.Objects.requireNonNull(args[1]);
        Callable<?> body = desc.startsWith("(Ljava/util/concurrent/Callable;")
                ? (Callable<?>) args[1] : Executors.callable((Runnable) args[1], args.length == 3 ? args[2] : null);
        return submitTask(pool, body, taskOrigin(resolveOrigin(null), args[1]));
    }

    static void execute(Executor pool, Runnable command) {
        SupervisedPool sp;
        synchronized (STATE_LOCK) { sp = POOL_RECORDS.get(pool); }
        if (sp == null) throw new Refused("unregistered executor");
        if (command == null) throw new NullPointerException();
        admit("Executor#execute");
        sp.submission("execute");
        TrackedTask task = beginSubmission(taskOrigin(resolveOrigin(null), command), sp, "Executor#execute");
        task.fireAndForget = true;
        try {
            pool.execute(() -> runInTaskWindow(task, command));
        } catch (RuntimeException | Error failure) {
            rollbackSubmission(task);
            throw failure;
        } finally {
            endSubmission(task);
        }
    }

    static boolean isStageClass(Class<?> type) { return type == SupervisedFuture.class; }

    static Object futureCall(String owner, String name, String desc, Class<?> result,
            java.lang.invoke.MethodHandle original, Object[] args) throws Throwable {
        if (name.equals("runAsync") || name.equals("supplyAsync")) {
            Executor executor = args.length == 1 ? null : (Executor) java.util.Objects.requireNonNull(args[1]);
            java.util.Objects.requireNonNull(args[0]);
            if (result == void.class && Rewrite.explicitRun(owner, name, desc)) {
                // Rewrite.discardRun consumed an adjacent POP: nobody holds the future.
                // On a real supervised pool the task is real work, owned and attributed,
                // and runs; the future is dropped as the mod drops it. Anything else
                // keeps the counted omission (and its refusal).
                if (executor != null && supervised(executor) && args[0] instanceof Runnable task
                        && !decaf.rt.Placeholders.isPlaceholder(task)
                        && !resolveOrigin(null).modIds().isEmpty()) {
                    discardedRun(task, executor);
                    return null;
                }
                return Boundary.discardedRunCount(owner, name, desc, args);
            }
            if ((executor != null && !supervised(executor)) || resolveOrigin(null).modIds().isEmpty())
                return Boundary.counted(owner, name, desc, result);
            return name.equals("runAsync") ? async(null, (Runnable) args[0], executor, null)
                    : async((Supplier<?>) args[0], null, executor, null);
        }
        if (name.equals("anyOf")) {
            countThreadProtocol(owner, name, desc);
            return (Object) original.invokeExact(args);
        }
        if (name.equals("allOf")) {
            var inputs = (CompletableFuture<?>[]) args[0];
            for (var cf : inputs) if (lookupFutureTask(cf) != null) return allOf(inputs);
            return (Object) original.invokeExact(args);
        }
        TrackedTask task = lookupFutureTask(args[0]);
        if (task == null) {
            noteUntrackedStage(name, args);
            return (Object) original.invokeExact(args);
        }
        switch (name) {
            case "get":
                if (args.length == 1) return awaitResult((Future<?>) args[0]);
                countThreadProtocol(owner, name, desc);
                break;
            case "join": return awaitStage((CompletableFuture<?>) args[0]);
            case "isDone", "state", "isCompletedExceptionally", "isCancelled", "resultNow",
                    "getNow", "exceptionNow":
                countUnobservedFutureAccess(task, owner, name, desc);
                break;
            case "obtrudeValue", "obtrudeException", "getNumberOfDependents":
                return Boundary.counted(owner, name, desc, result);
            default:
                if (currentContextObserved(task, currentExecContextIdNative()) && args.length == 2)
                    return (Object) original.invokeExact(args);
                return dependent(owner, name, desc, original, args, task);
        }
        return (Object) original.invokeExact(args);
    }

    /**
     * A dependent of an untracked future is not wrapped and has no task, so nothing shows when it
     * has run: whoever completes the future starts it, a task's body included. An async one is
     * handed to an executor even when the future is done.
     */
    private static void noteUntrackedStage(String name, Object[] args) {
        if (!(name.startsWith("then") || name.startsWith("whenComplete") || name.startsWith("handle")
                || name.startsWith("runAfter") || name.startsWith("applyToEither")
                || name.startsWith("acceptEither") || name.startsWith("exceptionally"))) return;
        boolean done = !name.endsWith("Async");
        // The second argument is another source for thenCombine and the like.
        for (int i = 0; done && i < Math.min(2, args.length); i++) {
            if (args[i] instanceof CompletionStage<?>) {
                // Exactly the JDK's class: another isDone could run mod code here.
                done = args[i].getClass() == CompletableFuture.class
                        && ((CompletableFuture<?>) args[i]).isDone();
            }
        }
        if (!done) untrackedStage = true;
    }

    // Wrap the user's function. The JDK can run it on the completer or
    // synchronously at registration, and publishes the returned value only
    // after the function's outcome has been recorded.
    @SuppressWarnings("unchecked")
    private static Object dependent(String owner, String name, String desc,
            java.lang.invoke.MethodHandle original, Object[] args, TrackedTask upstream) throws Throwable {
        int last = args.length - 1;
        Object fn = java.util.Objects.requireNonNull(args[last]);
        List<Upstream> parents = new ArrayList<>();
        parents.add(new Upstream((CompletableFuture<?>) args[0], upstream));
        TrackedTask other = last == 2 ? lookupFutureTask(args[1]) : null;
        if (other != null)
            parents.add(new Upstream((CompletableFuture<?>) args[1], other));
        admit("CompletableFuture#" + name);
        for (Upstream parent : parents) countUnobservedFutureAccess(parent.task, owner, name, desc);
        TrackedTask task = newTrackedTask(taskOrigin(resolveOrigin(null), fn), parents, true, true);
        try {
            args[last] = switch (name) {
                case "thenRun", "runAfterBoth" -> (Runnable) () -> runInTaskWindow(task, (Runnable) fn);
                case "thenAccept" -> (Consumer<Object>) a -> runInTaskWindow(task, () -> ((Consumer<Object>) fn).accept(a));
                case "whenComplete", "thenAcceptBoth" -> (BiConsumer<Object,Object>) (a,b) ->
                        runInTaskWindow(task, () -> ((BiConsumer<Object,Object>) fn).accept(a,b));
                case "handle", "thenCombine" -> (BiFunction<Object,Object,Object>) (a,b) ->
                        supplyInTaskWindow(task, () -> ((BiFunction<Object,Object,Object>) fn).apply(a,b));
                default -> (Function<Object,Object>) a ->
                        supplyInTaskWindow(task, () -> ((Function<Object,Object>) fn).apply(a));
            };
            var cf = (CompletableFuture<?>) (Object) original.invokeExact(args);
            return exposeStage(cf, task);
        } catch (Throwable failure) {
            rollbackSubmission(task);
            throw failure;
        }
    }

    // ---- Test-only supervision hooks (Stage 1: gated behind -Ddecaf.threads.test.hooks=1) ---

    /** Inspect an unstarted thread from a trusted Stage 1 harness. */
    public static Origin originForTest(Thread thread) {
        requireTestHooks();
        synchronized (STATE_LOCK) {
            ThreadTag tag = THREAD_TAGS.get(thread);
            return tag == null ? null : tag.origin;
        }
    }

    /** Start a real supervised thread for Stage 1 tests (B1''', B2'a, B4, M8, M13', M21). */
    public static Thread startForTest(Runnable body, String explicitName, String constructingClass) {
        requireTestHooks();
        Origin origin = requireOrigin(resolveOrigin(constructingClass));
        admit("Thread#start");
        reserveModThreads(1, "Thread#start");
        reserveHardSafetyFuse();
        // A refusal after the reservation gives the slot back (review P3-4).
        boolean registered = false;
        try {
            Thread t = startForTestRegistered(body, explicitName, origin);
            registered = true;
            t.setUncaughtExceptionHandler(makeWorkerUeh());
            t.setDaemon(true);
            t.start();
            return t;
        } finally {
            if (!registered) {
                MOD_REQUESTED_STARTS.decrementAndGet();
                HARD_WORKER_COUNT.decrementAndGet();
            }
        }
    }

    private static Thread startForTestRegistered(Runnable body, String explicitName, Origin origin) {
        long sid = currentSessionId;
        long threadKey = NEXT_THREAD_KEY.getAndIncrement();
        ThreadTag tag = new ThreadTag(sid, threadKey, origin);
        TrackedTask task = newTrackedTask(origin, List.of(), false, true);
        task.rawThreadKey = threadKey;
        fileEdgeNative(threadKey, false);
        Set<Long> inherited = CONTEXT_OBSERVED_FUTURES.remove(taskContextId(task.taskId));
        if (inherited != null) CONTEXT_OBSERVED_FUTURES.put(threadKey, inherited);

        // Join observes termination including the uncaught-exception handler. Read
        // the thread outcome there, never in the runnable's earlier finally block.
        Runnable runner = () -> {
            ensureWorkerBound(tag);
            body.run();
        };

        Thread t = explicitName != null ? new Thread(runner, explicitName) : new Thread(runner);
        task.rawThread = t;
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                Boolean creatorDaemon = LOGICAL_DAEMON.get(Thread.currentThread());
                if (creatorDaemon != null) {
                    LOGICAL_DAEMON.put(t, creatorDaemon);
                }
                if (explicitName != null) {
                    EXPLICIT_NAME.put(t, Boolean.TRUE);
                }
                THREAD_TAGS.put(t, tag);
                SupervisedThread st = new SupervisedThread(t, tag, task);
                SESSION_THREADS.add(st);
                THREAD_RECORDS.put(t, st);
            }
        } catch (AdmissionClosed closed) {
            throw admissionRefused("Thread#start");
        }
        return t;
    }

    /** Mod-requested thread-cap reservations so far this session (M21 exact-accounting tests). */
    public static int modRequestedStartsForTest() {
        requireTestHooks();
        return MOD_REQUESTED_STARTS.get();
    }

    /** Create a supervised ThreadPoolExecutor for Stage 1 tests (M9, M16, M17, M21, m8, m19). */
    public static ThreadPoolExecutor newSupervisedPoolForTest(
            int corePoolSize, int maximumPoolSize, long keepAliveTime, TimeUnit unit,
            BlockingQueue<Runnable> workQueue, ThreadFactory factory,
            RejectedExecutionHandler handler, String constructingClass) {
        requireTestHooks();
        Origin origin = requireOrigin(resolveOrigin(constructingClass));
        admit("ThreadPoolExecutor#<init>");
        if (handler != null && handler.getClass() != ThreadPoolExecutor.AbortPolicy.class
                && handler.getClass() != ThreadPoolExecutor.CallerRunsPolicy.class) {
            throw new Refused("unsupported rejection handler");
        }
        boolean unbounded = maximumPoolSize == Integer.MAX_VALUE;
        boolean saturable = workQueue != null && workQueue.remainingCapacity() < Integer.MAX_VALUE;
        if (unbounded) {
            countThreadProtocol("hotspot", "unbounded thread pool", "()V");
        } else {
            reserveModThreads(maximumPoolSize, "ThreadPoolExecutor(" + maximumPoolSize + ")");
        }
        long sid = currentSessionId;
        ThreadFactory wrapped = wrapFactory(factory, origin, null);
        // Re-wrap once SupervisedPool is constructed so workers register in sp.workers.
        ThreadPoolExecutor tpe = handler == null
                ? new ThreadPoolExecutor(corePoolSize, maximumPoolSize, keepAliveTime, unit,
                        workQueue == null ? new LinkedBlockingQueue<>() : workQueue, wrapped)
                : new ThreadPoolExecutor(corePoolSize, maximumPoolSize, keepAliveTime, unit,
                        workQueue == null ? new LinkedBlockingQueue<>() : workQueue, wrapped, handler);
        SupervisedPool sp = new SupervisedPool(sid, tpe, origin, false, unbounded, saturable);
        sp.trustedFactory = factory == null || factory.getClass() == DEFAULT_THREAD_FACTORY_CLASS;
        tpe.setThreadFactory(wrapFactory(factory, origin, sp));
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                SESSION_POOLS.add(sp);
                POOL_RECORDS.put(tpe, sp);
            }
        } catch (AdmissionClosed closed) {
            throw admissionRefused("ThreadPoolExecutor#<init>");
        }
        return tpe;
    }

    private static void rollbackSubmission(TrackedTask task) {
        // An unusual executor may run the command and then throw. Only rollback a
        // registration that has not entered its body. A retained command cannot
        // run the body after losing this CAS.
        if (task.body.compareAndSet(Body.REGISTERED, Body.SKIPPED)) {
            task.rejected = true;
            task.epilogueDone.countDown();
            synchronized (STATE_LOCK) { SESSION_TASKS.remove(task); }
            CONTEXT_OBSERVED_FUTURES.remove(taskContextId(task.taskId));
        }
    }

    private static TrackedTask beginSubmission(Origin origin, SupervisedPool pool, String member) {
        admit(member);
        if (pool != null && pool.pool instanceof ThreadPoolExecutor tpe) {
            // A custom handler can retain or inspect our internal command.
            // Discard policies can strand a future without running it.
            Class<?> handler = tpe.getRejectedExecutionHandler().getClass();
            if (handler != ThreadPoolExecutor.AbortPolicy.class && handler != ThreadPoolExecutor.CallerRunsPolicy.class)
                throw new Refused("unsupported rejection handler");
        }
        TrackedTask task = newTrackedTask(origin, List.of(), false, false);
        try {
            synchronized (STATE_LOCK) {
                checkAccepting();
                SUBMISSION.set(new Submission(task, SUBMISSION.get(), new ArrayList<>()));
                admissions++;
                task.pool = pool;
                task.started.set(true);
            }
        } catch (AdmissionClosed closed) {
            rollbackSubmission(task);
            throw admissionRefused(member);
        }
        if (pool != null && pool.orderedId != 0) {
            // Before the executor can start it, and never under STATE_LOCK.
            try {
                filePoolEdgeNative(pool.orderedId, taskContextId(task.taskId), false);
            } catch (RuntimeException | Error failure) {
                rollbackSubmission(task);
                endSubmission(task);
                throw failure;
            }
        }
        return task;
    }

    private static void endSubmission(TrackedTask task) {
        Submission pending = SUBMISSION.get();
        if (pending.previous == null) SUBMISSION.remove();
        else SUBMISSION.set(pending.previous);
        synchronized (STATE_LOCK) {
            admissions--;
            // Shutdown can abandon a factory result even when execute returns
            // normally (CallerRunsPolicy, or addWorker(null) after enqueue).
            // Only undo the NEW worker. Its future still needs its own join.
            if (pending.candidates.isEmpty() || !task.pool.pool.isShutdown()) return;
            for (Candidate candidate : pending.candidates) {
                Thread t = candidate.thread;
                // Both probes are final. Only roll back a definitively NEW
                // worker, never infer that a missing marker means no start.
                if (t.isAlive() || t.getThreadGroup() == null) continue;
                if (THREAD_TAGS.get(t) == candidate.record.tag && task.pool.workers.remove(candidate.record)) {
                    THREAD_TAGS.remove(t);
                    HARD_WORKER_COUNT.decrementAndGet();
                }
            }
        }
    }

    /** Submit a Runnable/Callable to a supervised ExecutorService for Stage 1 tests (B8, M8, M15, M17). */
    public static <T> Future<T> submitForTest(
            ExecutorService pool, Callable<T> callable, String constructingClass) {
        requireTestHooks();
        return submitTask(pool, callable, resolveOrigin(constructingClass));
    }

    private static <T> Future<T> submitTask(ExecutorService pool, Callable<T> callable, Origin origin) {
        SupervisedPool sp;
        synchronized (STATE_LOCK) {
            sp = POOL_RECORDS.get(pool);
        }
        admit("ExecutorService#submit");
        if (sp != null) sp.submission("submit");
        TrackedTask task = beginSubmission(origin, sp, "ExecutorService#submit");
        try {
            Future<T> future = pool.submit(() -> callInTaskWindow(task, callable));
            registerFutureTask(future, task);
            return future;
        } catch (RuntimeException | Error failure) {
            rollbackSubmission(task);
            throw failure;
        } finally {
            endSubmission(task);
        }
    }

    public static Future<?> submitRunnableForTest(
            ExecutorService pool, Runnable runnable, String constructingClass) {
        return submitForTest(pool, () -> {
            runnable.run();
            return null;
        }, constructingClass);
    }

    /** {@code CompletableFuture.supplyAsync(supplier, executor)} for Stage 1 tests (B8, M8, M15). */
    public static <T> CompletableFuture<T> supplyAsyncForTest(
            Supplier<T> supplier, Executor executor, String constructingClass) {
        requireTestHooks();
        return async(supplier, null, executor, constructingClass);
    }

    private static <T> CompletableFuture<T> async(Supplier<T> supplier, Runnable runnable,
            Executor executor, String constructingClass) {
        Origin origin = requireOrigin(resolveOrigin(constructingClass));
        String member = "CompletableFuture#" + (runnable == null ? "supplyAsync" : "runAsync");
        admit(member);
        Executor actual = executor == null ? launchCommonPool(origin) : executor;
        SupervisedPool sp;
        synchronized (STATE_LOCK) {
            sp = POOL_RECORDS.get(actual);
        }
        if (sp != null) sp.submission(runnable == null ? "supplyAsync" : "runAsync");
        TrackedTask task = beginSubmission(taskOrigin(origin, runnable != null ? runnable : supplier), sp, member);
        try {
            if (runnable != null) {
                @SuppressWarnings("unchecked")
                CompletableFuture<T> run = (CompletableFuture<T>) CompletableFuture.runAsync(
                        () -> runInTaskWindow(task, runnable), actual);
                return exposeStage(run, task);
            }
            CompletableFuture<T> cf = CompletableFuture.supplyAsync(
                    () -> supplyInTaskWindow(task, supplier), actual);
            return exposeStage(cf, task);
        } catch (RuntimeException | Error failure) {
            rollbackSubmission(task);
            throw failure;
        } finally {
            endSubmission(task);
        }
    }

    /**
     * {@code CompletableFuture.runAsync(runnable, executor)} whose future the caller discards
     * (Rewrite.discardRun), on a real supervised pool: the same submission as {@link #async},
     * marked fire-and-forget, because no join can ever observe it. It shares the bounded detached
     * drain with execute submissions, and the boundary counts it as not joined unless it is
     * observed some other way (finishWindow).
     */
    private static void discardedRun(Runnable runnable, Executor executor) {
        Origin origin = requireOrigin(resolveOrigin(null));
        SupervisedPool sp;
        synchronized (STATE_LOCK) {
            sp = POOL_RECORDS.get(executor);
        }
        admit("CompletableFuture#runAsync");
        if (sp != null) sp.submission("runAsync");
        TrackedTask task = beginSubmission(taskOrigin(origin, runnable), sp, "CompletableFuture#runAsync");
        task.fireAndForget = true;
        try {
            exposeStage(CompletableFuture.runAsync(() -> runInTaskWindow(task, runnable), executor), task);
        } catch (RuntimeException | Error failure) {
            rollbackSubmission(task);
            throw failure;
        } finally {
            endSubmission(task);
        }
    }

    /** {@code CompletableFuture.runAsync(runnable, executor)} for Stage 1 tests. */
    public static CompletableFuture<Void> runAsyncForTest(
            Runnable runnable, Executor executor, String constructingClass) {
        return supplyAsyncForTest(() -> {
            runnable.run();
            return null;
        }, executor, constructingClass);
    }

    /** {@code cf.thenApply(fn)} (non-async dependent) for Stage 1 tests (B8(c), M15). */
    public static <T, U> CompletableFuture<U> thenApplyForTest(
            CompletableFuture<T> upstream, Function<? super T, ? extends U> fn,
            String constructingClass) {
        requireTestHooks();
        TrackedTask upTask = lookupFutureTask(upstream);
        // B8(c): registering a non-async dependent counts as a poll if upstream is not observed!
        countUnobservedFutureAccess(
                upTask, "java/util/concurrent/CompletableFuture", "thenApply",
                "(Ljava/util/function/Function;)Ljava/util/concurrent/CompletableFuture;");
        Origin origin = resolveOrigin(constructingClass);
        TrackedTask task = newTrackedTask(
                origin, upTask == null ? List.of() : List.of(new Upstream(upstream, upTask)), true, true);
        CompletableFuture<U> dep = upstream.thenApply(
                value -> supplyInTaskWindow(task, () -> fn.apply(value)));
        return exposeStage(dep, task);
    }

    /** {@code cf.thenAccept(action)} (non-async dependent) for Stage 1 tests (B8(c), M15). */
    public static <T> CompletableFuture<Void> thenAcceptForTest(
            CompletableFuture<T> upstream, Consumer<? super T> action, String constructingClass) {
        requireTestHooks();
        TrackedTask upTask = lookupFutureTask(upstream);
        countUnobservedFutureAccess(
                upTask, "java/util/concurrent/CompletableFuture", "thenAccept",
                "(Ljava/util/function/Consumer;)Ljava/util/concurrent/CompletableFuture;");
        Origin origin = resolveOrigin(constructingClass);
        TrackedTask task = newTrackedTask(
                origin, upTask == null ? List.of() : List.of(new Upstream(upstream, upTask)), true, true);
        CompletableFuture<Void> dep = upstream.thenAccept(
                value -> runInTaskWindow(task, () -> action.accept(value)));
        return exposeStage(dep, task);
    }

    /** {@code CompletableFuture.allOf(cfs)} for Stage 1 tests (m15: observes all upstreams). */
    public static CompletableFuture<Void> allOfForTest(CompletableFuture<?>... cfs) {
        requireTestHooks();
        return allOf(cfs);
    }

    private static CompletableFuture<Void> allOf(CompletableFuture<?>[] cfs) {
        admit("CompletableFuture#allOf");
        List<Upstream> ups = new ArrayList<>();
        for (CompletableFuture<?> cf : cfs) {
            TrackedTask t = lookupFutureTask(cf);
            if (t != null) ups.add(new Upstream(cf, t));
        }
        TrackedTask allTask = newTrackedTask(resolveOrigin(null), ups, true, false);
        CompletableFuture<Void> combined = CompletableFuture.allOf(cfs);
        return exposeStage(combined, allTask);
    }

    /** {@code CompletableFuture.anyOf(cfs)} for Stage 1 tests (m15/M22: counts, does NOT observe upstreams). */
    public static CompletableFuture<Object> anyOfForTest(CompletableFuture<?>... cfs) {
        requireTestHooks();
        countThreadProtocol(
                "java/util/concurrent/CompletableFuture", "anyOf",
                "([Ljava/util/concurrent/CompletableFuture;)Ljava/util/concurrent/CompletableFuture;");
        TrackedTask anyTask = newTrackedTask(resolveOrigin(null), List.of(), false, false);
        CompletableFuture<Object> combined = CompletableFuture.anyOf(cfs);
        registerFutureTask(combined, anyTask);
        return combined;
    }

    // ---- Untimed vs timed blocking edges & polls (B1''', B8, M14, M18, M19) -----------------

    /** Untimed {@code Thread#join()} for Stage 1 tests. */
    public static void joinForTest(Thread t) throws InterruptedException {
        requireTestHooks();
        t.join();
        SupervisedThread st;
        synchronized (STATE_LOCK) {
            st = THREAD_RECORDS.get(t);
        }
        if (st != null) {
            observeTaskUntimed(st.task);
        }
    }

    /** Timed {@code Thread#join(long)} for Stage 1 tests (M14, M18, M19: ALWAYS counts, NEVER merges/finishes). */
    public static void joinTimedForTest(Thread t, long millis) throws InterruptedException {
        requireTestHooks();
        countThreadProtocol("java/lang/Thread", "join", "(J)V");
        t.join(millis);
    }

    /** Untimed {@code Future#get()} for Stage 1 tests. */
    public static <T> T getForTest(Future<T> future) throws Exception {
        requireTestHooks();
        return awaitResult(future);
    }

    private static <T> T awaitResult(Future<T> future) throws Exception {
        TrackedTask task = lookupFutureTask(future);
        T result;
        try {
            result = future.get();
        } catch (ExecutionException failure) {
            observeTaskUntimed(task);
            throw failure;
        } catch (CancellationException cancelled) {
            // CompletableFuture.get also calls CompletionException.getCause().
            // A user override can throw cancellation from a failed future. Leave
            // that outcome available to a later join in this same context.
            if (!(future instanceof SupervisedFuture<?>) || future.isCancelled()) {
                observeTaskUntimed(task, true);
            }
            throw cancelled;
        }
        observeTaskUntimed(task);
        return result;
    }

    /** Untimed {@code CompletableFuture#join()} for Stage 1 tests. */
    public static <T> T cfJoinForTest(CompletableFuture<T> cf) {
        requireTestHooks();
        return awaitStage(cf);
    }

    private static <T> T awaitStage(CompletableFuture<T> cf) {
        TrackedTask task = lookupFutureTask(cf);
        T result;
        try {
            result = cf.join();
        } catch (CompletionException failure) {
            observeTaskUntimed(task);
            throw failure;
        } catch (CancellationException cancelled) {
            observeTaskUntimed(task, true);
            throw cancelled;
        }
        observeTaskUntimed(task);
        return result;
    }

    /** Timed {@code Future#get(long, TimeUnit)} for Stage 1 tests (M14, M18, M19: ALWAYS counts, NEVER merges/finishes). */
    public static <T> T getTimedForTest(Future<T> future, long timeout, TimeUnit unit) throws Exception {
        requireTestHooks();
        countThreadProtocol(
                "java/util/concurrent/Future", "get",
                "(JLjava/util/concurrent/TimeUnit;)Ljava/lang/Object;");
        return future.get(timeout, unit);
    }

    /** Non-blocking {@code Future#isDone()} poll for Stage 1 tests (B1''', B8, M19). */
    public static boolean isDoneForTest(Future<?> future) {
        requireTestHooks();
        TrackedTask task = lookupFutureTask(future);
        countUnobservedFutureAccess(task, "java/util/concurrent/Future", "isDone", "()Z");
        return future.isDone();
    }

    /** Non-blocking {@code Future#state()} poll for Stage 1 tests (B1''', B8, M19). */
    public static Future.State stateForTest(Future<?> future) {
        requireTestHooks();
        TrackedTask task = lookupFutureTask(future);
        countUnobservedFutureAccess(
                task, "java/util/concurrent/Future", "state",
                "()Ljava/util/concurrent/Future$State;");
        return future.state();
    }

    /** Non-blocking {@code Future#resultNow()} poll for Stage 1 tests (B1''', B8, M19). */
    public static <T> T resultNowForTest(Future<T> future) {
        requireTestHooks();
        TrackedTask task = lookupFutureTask(future);
        countUnobservedFutureAccess(
                task, "java/util/concurrent/Future", "resultNow", "()Ljava/lang/Object;");
        return future.resultNow();
    }

    /** Non-blocking {@code CompletableFuture#getNow(T)} poll for Stage 1 tests (B1''', B8, M19). */
    public static <T> T getNowForTest(CompletableFuture<T> cf, T valueIfAbsent) {
        requireTestHooks();
        TrackedTask task = lookupFutureTask(cf);
        countUnobservedFutureAccess(
                task, "java/util/concurrent/CompletableFuture", "getNow",
                "(Ljava/lang/Object;)Ljava/lang/Object;");
        return cf.getNow(valueIfAbsent);
    }
}
