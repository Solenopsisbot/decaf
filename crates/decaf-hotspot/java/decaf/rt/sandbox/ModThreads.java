package decaf.rt.sandbox;

import decaf.rt.Refused;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.Deque;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.StringJoiner;
import java.util.TreeSet;
import java.util.HashMap;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.Callable;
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

    private static native void mergeOutcomeNative(
            long sessionId, long countedDelta, String[] refusals);

    private static native void recordAttributedCountNative(
            long sessionId, String[] modIds, String owner, String name, String desc,
            boolean fileInert);

    private static native void recordAttributedRefusalNative(
            long sessionId, String[] modIds, String stage, String threadName, String reason);

    private static native void setTeardownInProgressNative(long sessionId, boolean inProgress);

    private static native void markJvmPoisonedNative(String reason);

    private static native String jvmPoisonedReasonNative();

    private static native boolean isSessionActiveNative();

    private static native long currentExecContextIdNative();

    private static native boolean waitInFlightWorkerNatives(long timeoutMs);

    private static native int modelledProcessorsNative();

    // ---- Constants & budgets ----------------------------------------------------------------

    private static final int DEFAULT_MAX_MOD_THREADS = 64;
    private static final int HARD_SAFETY_FUSE_WORKERS = 512;
    private static final long START_BUDGET_NANOS = TimeUnit.MILLISECONDS.toNanos(1_000);
    private static final long DRAIN_POLL_MS = 2L;
    private static final long DEFAULT_NATIVE_DRAIN_MS = 250L;

    /** Shared lock guarding WeakIdentityMaps and per-session registries. Never held across JNI. */
    private static final Object STATE_LOCK = new Object();

    // ---- Session state ----------------------------------------------------------------------

    private static volatile long currentSessionId = 0L;
    private static volatile Thread dispatchThread;
    private static final AtomicLong NEXT_THREAD_KEY = new AtomicLong(1L);
    private static final AtomicLong NEXT_TASK_ID = new AtomicLong(1L);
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
        List<K> keys() {
            drain();
            List<K> live = new ArrayList<>();
            for (Key<K> key : entries.keySet()) {
                K k = key.get();
                if (k != null) live.add(k);
            }
            return live;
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
    private static final List<SupervisedPool> SESSION_POOLS = new ArrayList<>();
    private static final List<TrackedTask> SESSION_TASKS = new ArrayList<>();
    private static final List<TrackedScheduledTask> SESSION_SCHEDULED_TASKS = new ArrayList<>();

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
    /** Internal/binary class name -> sorted immutable set of owning root mod IDs. */
    private static final ConcurrentHashMap<String, Set<String>> CLASS_NAME_OWNER_MODS =
            new ConcurrentHashMap<>();
    /** Mixin plugin binary class name -> sorted immutable set of mod IDs declaring that plugin. */
    private static final ConcurrentHashMap<String, Set<String>> PLUGIN_CLASS_MODS =
            new ConcurrentHashMap<>();
    /** Define-time Class -> sorted immutable set of owning root mod IDs (no CodeSource, M13'). */
    private static final ClassValue<Set<String>> CLASS_OWNER_MODS = new ClassValue<>() {
        @Override
        protected Set<String> computeValue(Class<?> type) {
            Set<String> byName = CLASS_NAME_OWNER_MODS.get(type.getName().replace('.', '/'));
            if (byName != null) return byName;
            return Set.of();
        }
    };

    /** Per-thread dispatch-origin stack (entrypoints, listeners, Mixin plugin callbacks/loads). */
    private static final ThreadLocal<Deque<Origin>> DISPATCH_CONTEXT =
            ThreadLocal.withInitial(ArrayDeque::new);

    /** Per-thread Java mirror of active TaskWindow depth (fast-path for Bridge.requireAdmitted, B8(c)). */
    private static final ThreadLocal<Deque<TaskFrame>> JAVA_TASK_WINDOWS =
            ThreadLocal.withInitial(ArrayDeque::new);

    /** Per-ExecContext set of tracked future/task IDs observed via untimed blocking edges (B1''', B8). */
    private static final ConcurrentHashMap<Long, Set<Long>> CONTEXT_OBSERVED_FUTURES =
            new ConcurrentHashMap<>();

    /** Per-(taskId, observerContextId) dedup set for merging TaskOutcome (B8, M3). */
    private static final Set<String> MERGED_EDGES = ConcurrentHashMap.newKeySet();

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
        volatile boolean cleanPoolExit;
        volatile SupervisedPool ownerPool;

        ThreadTag(long sessionId, long threadKey, Origin origin) {
            this.sessionId = sessionId;
            this.threadKey = threadKey;
            this.origin = origin;
        }
    }

    static final class TaskFrame {
        final long sessionId;
        final long taskId;
        final Origin origin;

        TaskFrame(long sessionId, long taskId, Origin origin) {
            this.sessionId = sessionId;
            this.taskId = taskId;
            this.origin = origin;
        }
    }

    public static final class TaskOutcome {
        final long countedCalls;
        final String[] refusals;
        final Set<Long> observedFutures;

        TaskOutcome(long countedCalls, String[] refusals, Set<Long> observedFutures) {
            this.countedCalls = countedCalls;
            this.refusals = refusals == null ? new String[0] : refusals;
            this.observedFutures = observedFutures == null ? Set.of() : observedFutures;
        }
    }

    static final class TrackedTask {
        final long sessionId;
        final long taskId;
        final Origin origin;
        final List<TrackedTask> upstreams;
        final boolean observesUpstreams;
        /** Published in finally BEFORE returning to java.base (M8). */
        final AtomicReference<TaskOutcome> outcome = new AtomicReference<>();
        /** Latch tripped right after outcome is published (used for opaque FutureTask, M8). */
        final CountDownLatch epilogueDone = new CountDownLatch(1);
        /** Set of ExecContext IDs that have a HB edge from an untimed blocking wait on this task (B1''', B8). */
        final Set<Long> observedBy = ConcurrentHashMap.newKeySet();
        /** True once any session ExecContext has observed completion via an untimed blocking edge (B1'''). */
        final AtomicBoolean completedObserved = new AtomicBoolean(false);
        /** True if this task was ever started/submitted to a worker. */
        final AtomicBoolean started = new AtomicBoolean(false);
        /** Optional associated Thread (for raw supervised threads). */
        volatile Thread rawThread;
        /** Optional associated threadKey (for raw supervised threads). */
        volatile long rawThreadKey;

        TrackedTask(long sessionId, long taskId, Origin origin,
                    List<TrackedTask> upstreams, boolean observesUpstreams) {
            this.sessionId = sessionId;
            this.taskId = taskId;
            this.origin = origin;
            this.upstreams = upstreams == null ? List.of() : List.copyOf(upstreams);
            this.observesUpstreams = observesUpstreams;
        }

        void publishOutcome(TaskOutcome out) {
            outcome.compareAndSet(null, out);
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

    static final class SupervisedPool {
        final long sessionId;
        final ExecutorService pool;
        final Origin origin;
        final boolean isForkJoin;
        final boolean unbounded;
        final boolean saturable;
        final WeakIdentityMap<Thread, Boolean> workers = new WeakIdentityMap<>();
        final List<TrackedTask> submittedTasks = new ArrayList<>();
        volatile boolean shutdownCalled;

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
            SESSION_POOLS.clear();
            SESSION_TASKS.clear();
            SESSION_SCHEDULED_TASKS.clear();
            FUTURE_TASKS.clear();
            THREAD_RECORDS.clear();
            LATCH_TASKS.clear();
            POOL_RECORDS.clear();
        }
        CONTEXT_OBSERVED_FUTURES.clear();
        MERGED_EDGES.clear();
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
            currentSessionId = 0;
            sessionDefaultUeh = null;
        }
    }

    /** A client changes its thread name between preLaunch and game entrypoints.
     * A rename during Mixin selection no longer tells us its name after that point. */
    private static boolean clientBeforeGame;

    public static void setClientBeforeGame(boolean client) {
        synchronized (STATE_LOCK) { clientBeforeGame = client; }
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
        CLASS_NAME_OWNER_MODS.clear();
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

    /** Record define-time class -> owning root mod IDs from its jar URL/path (no CodeSource, M13'). */
    public static void recordClassOwner(Class<?> definedClass, String jarLocation) {
        if (definedClass == null || jarLocation == null) return;
        String key = normalizeJarKey(jarLocation);
        Set<String> mods = key == null ? null : JAR_OWNER_MODS.get(key);
        if (mods != null && !mods.isEmpty()) {
            CLASS_NAME_OWNER_MODS.put(definedClass.getName().replace('.', '/'), mods);
        }
    }

    /** Record an internal class name -> owning root mod IDs directly (used for mixin/test classes). */
    public static void registerClassOwners(String internalClassName, String[] modIds) {
        if (internalClassName == null || modIds == null) return;
        TreeSet<String> sorted = new TreeSet<>();
        for (String id : modIds) {
            if (id != null && !id.isEmpty()) sorted.add(id);
        }
        if (!sorted.isEmpty()) {
            CLASS_NAME_OWNER_MODS.put(internalClassName.replace('.', '/'),
                    Collections.unmodifiableSet(sorted));
        }
    }

    /** Register Mixin plugin class -> sorted set of mod IDs declaring that plugin (M12', m20). */
    public static void registerPluginMods(String pluginBinaryOrInternalName, Collection<String> modIds) {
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
    }

    public static Set<String> pluginModsFor(String pluginBinaryOrInternalName) {
        if (pluginBinaryOrInternalName == null) return Set.of();
        Set<String> mods = PLUGIN_CLASS_MODS.get(pluginBinaryOrInternalName.replace('.', '/'));
        return mods == null ? Set.of() : mods;
    }

    public static Set<String> ownerModsOf(Class<?> cls) {
        if (cls == null) return Set.of();
        Set<String> direct = CLASS_OWNER_MODS.get(cls);
        if (direct != null && !direct.isEmpty()) return direct;
        Set<String> byName = CLASS_NAME_OWNER_MODS.get(cls.getName().replace('.', '/'));
        return byName == null ? Set.of() : byName;
    }

    public static Set<String> ownerModsOfName(String internalOrBinaryName) {
        if (internalOrBinaryName == null) return Set.of();
        Set<String> mods = CLASS_NAME_OWNER_MODS.get(internalOrBinaryName.replace('.', '/'));
        if (mods != null && !mods.isEmpty()) return mods;
        Set<String> plugin = PLUGIN_CLASS_MODS.get(internalOrBinaryName.replace('.', '/'));
        return plugin == null ? Set.of() : plugin;
    }

    /** Push a dispatch-context origin onto the current thread (entrypoints, Mixin plugin load/callbacks). */
    public static void pushDispatchOrigin(Collection<String> modIds, String stage) {
        DISPATCH_CONTEXT.get().push(new Origin(
                modIds == null ? Set.of() : new TreeSet<>(modIds), stage));
    }

    /** Convenience overload for single-mod dispatch contexts (entrypoints). */
    public static void pushDispatchOrigin(String modId, String stage) {
        DISPATCH_CONTEXT.get().push(new Origin(
                (modId == null || modId.isEmpty()) ? Set.of() : Set.of(modId), stage));
    }

    /**
     * Push Mixin plugin origin resolved dynamically via {@code this.getClass()} so shared library
     * base classes attribute to the concrete subclass's mod(s) (m20).
     */
    public static void pushPluginOrigin(Class<?> concretePluginClass, String callbackName) {
        String key = concretePluginClass == null ? "" : concretePluginClass.getName().replace('.', '/');
        Set<String> mods = PLUGIN_CLASS_MODS.get(key);
        if (mods == null || mods.isEmpty()) {
            mods = ownerModsOf(concretePluginClass);
        }
        DISPATCH_CONTEXT.get().push(new Origin(mods, "mixin-plugin:" + callbackName));
    }

    public static void popDispatchOrigin() {
        Deque<Origin> stack = DISPATCH_CONTEXT.get();
        if (!stack.isEmpty()) {
            stack.pop();
        }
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
        Set<String> pluginMods = pluginModsFor(binaryName);
        boolean pushed = !pluginMods.isEmpty();
        if (pushed) {
            pushDispatchOrigin(pluginMods, "mixin-plugin:<clinit>");
        }
        try {
            return Class.forName(binaryName, initialize, loader);
        } finally {
            if (pushed) {
                popDispatchOrigin();
            }
        }
    }

    /**
     * Resolve the current attribution set {@code dispatching_mods ∪ constructing_class_mods}
     * (M2, M13', m10, m17).
     */
    public static Origin resolveOrigin(String constructingClassInternal) {
        Origin base = currentDispatchOrigin();
        Set<String> ctorMods = ownerModsOfName(constructingClassInternal);
        if (base != null && !base.modIds().isEmpty()) {
            return base.union(ctorMods);
        }
        // Fallback when DispatchContext was unset (m10): use constructing class owner mods,
        // else record under unknown-origin so a failure never drops attribution.
        String stage = base != null && !base.stage().isEmpty() ? base.stage() : "unknown-origin";
        if (!ctorMods.isEmpty()) {
            return new Origin(ctorMods, stage);
        }
        return new Origin(Set.of("<unknown-origin>"), stage);
    }

    private static Origin currentDispatchOrigin() {
        Deque<TaskFrame> taskStack = JAVA_TASK_WINDOWS.get();
        if (!taskStack.isEmpty()) {
            return taskStack.peek().origin;
        }
        Deque<Origin> dispatchStack = DISPATCH_CONTEXT.get();
        if (!dispatchStack.isEmpty()) {
            return dispatchStack.peek();
        }
        synchronized (STATE_LOCK) {
            ThreadTag tag = THREAD_TAGS.get(Thread.currentThread());
            if (tag != null) return tag.origin;
        }
        return null;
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
        onConstructInternal(created, false, constructingClass);
    }

    /**
     * Hook emitted immediately after every rewritten {@code new Thread(..., String name)} /
     * {@code super(..., String name)} constructor with an explicit name parameter.
     */
    public static void onConstructNamed(Thread created, String constructingClass) {
        onConstructInternal(created, true, constructingClass);
    }

    private static void onConstructInternal(
            Thread created, boolean explicitName, String constructingClass) {
        if (created == null) return;
        Origin origin = resolveOrigin(constructingClass);
        long sid = currentSessionId;
        synchronized (STATE_LOCK) {
            Boolean creatorDaemon = LOGICAL_DAEMON.get(Thread.currentThread());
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
     *   <li>Dispatch thread post-close, on a client or NeoForge launch, or in a session that never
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
        }
        return countStringPlaceholder("java/lang/Thread", "getName", "()Ljava/lang/String;");
    }

    /** {@code Thread#setName(String)} model (m18): exact on dispatch and current-session threads. */
    public static void setName(Thread t, String name) {
        if (t == null) throw new NullPointerException("Cannot invoke \"java.lang.Thread.setName(String)\" because \"this\" is null");
        if (name == null) throw new NullPointerException("name cannot be null");
        boolean active = isSessionActiveNative();
        boolean allowed;
        synchronized (STATE_LOCK) {
            ThreadTag tag = THREAD_TAGS.get(t);
            boolean isCommonWorker = Boolean.TRUE.equals(COMMON_POOL_WORKERS.get(t));
            allowed = active && currentSessionId != 0 && !isCommonWorker && (t == dispatchThread
                    || (tag != null && tag.sessionId == currentSessionId));
            if (allowed) {
                t.setName(name);
                EXPLICIT_NAME.put(t, Boolean.TRUE);
            }
        }
        if (!allowed) {
            countThreadProtocol("java/lang/Thread", "setName", "(Ljava/lang/String;)V");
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
            if (active && currentSessionId != 0) {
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
        return s;
    }

    /**
     * Convert only when the JDK would. In particular a Formatter may ignore an argument, use
     * it more than once, or apply precision and locale-specific case conversion before writing
     * to a mod's Appendable. Checking that destination afterwards would already be too late.
     */
    private record CheckedText(Object value) {
        @Override public String toString() { return checkString(value.toString()); }
        @Override public int hashCode() { return value.hashCode(); } // Formatter %h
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

    /**
     * Only the argument vector is inspected. Never visit a container, invoke an iterator or
     * pre-render an argument. Leave typed conversions (including Formattable) to Formatter.
     * Copy on the first substitution, widening covariant arrays such as Thread[] to Object[].
     */
    public static Object[] formatArguments(Object[] args) {
        if (args == null) return null;
        if (args.length > 64) {
            countStringPlaceholder("java/lang/Thread", "toString", "()Ljava/lang/String;");
            throw new AssertionError("String placeholder returned");
        }
        Object[] result = args;
        for (int i = 0; i < args.length; i++) {
            Object value = args[i];
            if (value == null || value instanceof String || value instanceof Boolean
                    || value instanceof Character || value instanceof Byte || value instanceof Short
                    || value instanceof Integer || value instanceof Long || value instanceof Float
                    || value instanceof Double || value instanceof java.math.BigInteger
                    || value instanceof java.math.BigDecimal || value instanceof java.util.Date
                    || value instanceof java.util.Calendar || value instanceof java.util.Formattable
                    || value instanceof java.time.temporal.TemporalAccessor && !(value instanceof Thread)) continue;
            if (result == args) result = java.util.Arrays.copyOf(args, args.length, Object[].class);
            result[i] = new CheckedText(value);
        }
        return result;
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

    public static Object[] printArguments(Object receiver, Object[] args, Class<?> special,
            String name, boolean locale) {
        if (!(receiver instanceof PrintStream || receiver instanceof PrintWriter)) return args;
        Class<?> target = special == null ? receiver.getClass() : special;
        Class<?>[] parameters = locale
                ? new Class<?>[] { java.util.Locale.class, String.class, Object[].class }
                : new Class<?>[] { String.class, Object[].class };
        if (!jdkPrinter(target, name, parameters)
                || name.equals("printf") && !jdkPrinter(receiver.getClass(), "format", parameters)) {
            return args;
        }
        return formatArguments(args);
    }

    /**
     * Both mutable MessageFormat entry points are final. Stage their output so even a later
     * argument's toString or a failure half way through cannot expose the earlier thread ID.
     * Preserve the caller's buffer and the absolute indices written to FieldPosition.
     */
    public static StringBuffer formatMessage(java.text.Format format, Object args, StringBuffer out,
            java.text.FieldPosition position) {
        if (!(format instanceof java.text.MessageFormat message) || out == null) {
            return format.format(args, out, position);
        }
        int offset = out.length();
        var shifted = position == null || offset == 0 ? position : new java.text.FieldPosition(0) {
            @Override public java.text.Format.Field getFieldAttribute() { return position.getFieldAttribute(); }
            @Override public void setBeginIndex(int index) { position.setBeginIndex(offset + index); }
            @Override public void setEndIndex(int index) { position.setEndIndex(offset + index); }
        };
        StringBuffer pending = new StringBuffer();
        try {
            message.format(args, pending, shifted);
        } finally {
            out.append(checkString(pending.toString()));
        }
        return out;
    }

    /** No compile-time dependency on Log4j. A custom formatTo must receive the real builder. */
    public static StringBuilder logDestination(Object receiver, StringBuilder out, Class<?> special) {
        if (receiver == null || out == null) return out;
        Class<?> target = special == null ? receiver.getClass() : special;
        try {
            Class<?> owner = target.getMethod("formatTo", StringBuilder.class).getDeclaringClass();
            if (owner.getName().equals("org.apache.logging.log4j.message.ParameterizedMessage")) {
                return new StringBuilder();
            }
        } catch (NoSuchMethodException missing) {
            // Let the original invocation report a linkage failure.
        }
        return out;
    }

    public static void finishLog(StringBuilder out, StringBuilder pending) {
        if (out != pending) out.append(checkString(pending.toString()));
    }

    // ---- File-inert count helpers (M19) -----------------------------------------------------

    private static void countThreadProtocol(String owner, String name, String desc) {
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
        Boundary.count(owner, name, desc, Boundary.OTHER);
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
        return (String) Boundary.counted(owner, name, desc, String.class);
    }

    // ---- Deterministic mod-requested thread cap (M21) ---------------------------------------

    private static void reserveModThreads(int delta, String what) {
        if (delta <= 0) return;
        while (true) {
            int cur = MOD_REQUESTED_STARTS.get();
            int next = cur + delta;
            if (next > maxModThreads) {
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

    private static Thread.UncaughtExceptionHandler makeWorkerUeh(ThreadTag tag) {
        return (t, e) -> {
            if (e instanceof Refused r) {
                recordAttributedRefusalNative(
                        tag.sessionId,
                        tag.origin.modIdsArray(),
                        tag.origin.stage(),
                        t.getName(),
                        r.getMessage() == null ? "Refused" : r.getMessage());
                return;
            }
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
                    recordAttributedRefusalNative(
                            tag.sessionId,
                            tag.origin.modIdsArray(),
                            tag.origin.stage(),
                            t.getName(),
                            r.getMessage() == null ? "Refused" : r.getMessage());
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

    private static void ensureWorkerBound(ThreadTag tag) {
        if (tag == null || tag.bound) return;
        bindWorkerNative(
                tag.sessionId,
                tag.threadKey,
                tag.origin.modIdsArray(),
                tag.origin.stage(),
                Thread.currentThread().getName());
        tag.bound = true;
    }

    // ---- Factory wrapping & commonPool substitute (B2'a, B2'b, B5, m8, m9, m19) -------------

    /**
     * Wrap a {@link ThreadFactory} so every worker it creates is tagged, gets its logical daemon
     * flag snapshotted without Guava reflection (m8), is forced JVM-daemon, binds to Rust on entry,
     * and records the {@code finally} clean pool-exit marker (m19).
     */
    public static ThreadFactory wrapFactory(
            ThreadFactory delegate, Origin poolOrigin, SupervisedPool ownerPool) {
        ThreadFactory actual = delegate == null ? Executors.defaultThreadFactory() : delegate;
        ThreadFactory wrapped = new ThreadFactory() {
            @Override
            public Thread newThread(Runnable r) {
                reserveHardSafetyFuse();
                Thread creator = Thread.currentThread();
                Boolean creatorLogical;
                synchronized (STATE_LOCK) {
                    creatorLogical = LOGICAL_DAEMON.get(creator);
                }
                boolean creatorJvmDaemon = creator.isDaemon();
                long sid = ownerPool != null ? ownerPool.sessionId : currentSessionId;
                Origin origin = poolOrigin != null ? poolOrigin : resolveOrigin(null);
                long threadKey = NEXT_THREAD_KEY.getAndIncrement();
                ThreadTag tag = new ThreadTag(sid, threadKey, origin);
                tag.poolWorker = true;
                tag.ownerPool = ownerPool;

                Runnable guarded = () -> {
                    ensureWorkerBound(tag);
                    try {
                        r.run();
                    } finally {
                        // Clean pool-exit marker for M16/m19 (TPE keepAliveTime == 0 workers that
                        // exit processWorkerExit without ever parking in getTask()).
                        tag.cleanPoolExit = true;
                    }
                };
                Thread t = actual.newThread(guarded);
                if (t == null) {
                    HARD_WORKER_COUNT.decrementAndGet();
                    return null;
                }
                synchronized (STATE_LOCK) {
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
                        ownerPool.workers.put(t, Boolean.TRUE);
                    }
                }
                t.setUncaughtExceptionHandler(makeWorkerUeh(tag));
                if (t.getState() == Thread.State.NEW) {
                    t.setDaemon(true);
                }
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
        ForkJoinPool pool = launchCommonPool;
        if (pool != null && !pool.isShutdown()) return pool;
        int procs = Math.max(1, modelledProcessorsNative());
        synchronized (STATE_LOCK) {
            if (launchCommonPool != null && !launchCommonPool.isShutdown()) {
                return launchCommonPool;
            }
            int parallelism = Math.max(1, procs - 1);
            long sid = currentSessionId;
            Origin origin = resolveOrigin(null);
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
                        holder[0].workers.put(w, Boolean.TRUE);
                    }
                }
                w.setUncaughtExceptionHandler(makeWorkerUeh(tag));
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

    private static TaskOutcome runInTaskWindow(TrackedTask task, Runnable body) {
        long sid = task.sessionId;
        long taskId = task.taskId;
        Origin origin = task.origin;
        Thread cur = Thread.currentThread();
        ThreadTag tag;
        synchronized (STATE_LOCK) {
            tag = THREAD_TAGS.get(cur);
        }
        if (tag != null) {
            ensureWorkerBound(tag);
        }
        TaskFrame frame = new TaskFrame(sid, taskId, origin);
        JAVA_TASK_WINDOWS.get().push(frame);
        enterTaskWindowNative(sid, taskId, origin.modIdsArray(), origin.stage(), cur.getName());
        try {
            body.run();
        } finally {
            Object[] raw = exitTaskWindowNative(sid, taskId);
            Deque<TaskFrame> stack = JAVA_TASK_WINDOWS.get();
            if (!stack.isEmpty()) stack.pop();
            long counted = raw != null && raw.length >= 1 && raw[0] instanceof Long l ? l : 0L;
            String[] refusals = raw != null && raw.length >= 2 && raw[1] instanceof String[] a
                    ? a : new String[0];
            long taskCtxId = taskContextId(taskId);
            Set<Long> obs = CONTEXT_OBSERVED_FUTURES.get(taskCtxId);
            Set<Long> obsCopy = obs == null ? Set.of() : Set.copyOf(obs);
            TaskOutcome out = new TaskOutcome(counted, refusals, obsCopy);
            // Publish TaskOutcome BEFORE returning to java.base / CompletableFuture (M8).
            task.publishOutcome(out);
        }
        return task.outcome.get();
    }

    private static <T> T callInTaskWindow(TrackedTask task, Callable<T> body) throws Exception {
        long sid = task.sessionId;
        long taskId = task.taskId;
        Origin origin = task.origin;
        Thread cur = Thread.currentThread();
        ThreadTag tag;
        synchronized (STATE_LOCK) {
            tag = THREAD_TAGS.get(cur);
        }
        if (tag != null) {
            ensureWorkerBound(tag);
        }
        TaskFrame frame = new TaskFrame(sid, taskId, origin);
        JAVA_TASK_WINDOWS.get().push(frame);
        enterTaskWindowNative(sid, taskId, origin.modIdsArray(), origin.stage(), cur.getName());
        try {
            return body.call();
        } finally {
            Object[] raw = exitTaskWindowNative(sid, taskId);
            Deque<TaskFrame> stack = JAVA_TASK_WINDOWS.get();
            if (!stack.isEmpty()) stack.pop();
            long counted = raw != null && raw.length >= 1 && raw[0] instanceof Long l ? l : 0L;
            String[] refusals = raw != null && raw.length >= 2 && raw[1] instanceof String[] a
                    ? a : new String[0];
            long taskCtxId = taskContextId(taskId);
            Set<Long> obs = CONTEXT_OBSERVED_FUTURES.get(taskCtxId);
            Set<Long> obsCopy = obs == null ? Set.of() : Set.copyOf(obs);
            TaskOutcome out = new TaskOutcome(counted, refusals, obsCopy);
            task.publishOutcome(out);
        }
    }

    private static <T> T supplyInTaskWindow(TrackedTask task, Supplier<T> body) {
        long sid = task.sessionId;
        long taskId = task.taskId;
        Origin origin = task.origin;
        Thread cur = Thread.currentThread();
        ThreadTag tag;
        synchronized (STATE_LOCK) {
            tag = THREAD_TAGS.get(cur);
        }
        if (tag != null) {
            ensureWorkerBound(tag);
        }
        TaskFrame frame = new TaskFrame(sid, taskId, origin);
        JAVA_TASK_WINDOWS.get().push(frame);
        enterTaskWindowNative(sid, taskId, origin.modIdsArray(), origin.stage(), cur.getName());
        try {
            return body.get();
        } finally {
            Object[] raw = exitTaskWindowNative(sid, taskId);
            Deque<TaskFrame> stack = JAVA_TASK_WINDOWS.get();
            if (!stack.isEmpty()) stack.pop();
            long counted = raw != null && raw.length >= 1 && raw[0] instanceof Long l ? l : 0L;
            String[] refusals = raw != null && raw.length >= 2 && raw[1] instanceof String[] a
                    ? a : new String[0];
            long taskCtxId = taskContextId(taskId);
            Set<Long> obs = CONTEXT_OBSERVED_FUTURES.get(taskCtxId);
            Set<Long> obsCopy = obs == null ? Set.of() : Set.copyOf(obs);
            TaskOutcome out = new TaskOutcome(counted, refusals, obsCopy);
            task.publishOutcome(out);
        }
    }

    private static long taskContextId(long taskId) {
        return taskId | (1L << 63);
    }

    private static TrackedTask newTrackedTask(
            Origin origin, List<TrackedTask> upstreams, boolean observesUpstreams) {
        long taskId = NEXT_TASK_ID.getAndIncrement();
        TrackedTask task = new TrackedTask(currentSessionId, taskId, origin, upstreams, observesUpstreams);
        synchronized (STATE_LOCK) {
            SESSION_TASKS.add(task);
        }
        return task;
    }

    private static void registerFutureTask(Object future, TrackedTask task) {
        if (future == null || task == null) return;
        synchronized (STATE_LOCK) {
            FUTURE_TASKS.put(future, task);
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
        if (task == null) return;
        // Ensure epilogue published TaskOutcome (guards opaque FutureTask races, M8).
        if (task.outcome.get() == null && task.rawThread == null) {
            boolean interrupted = false;
            try {
                while (task.outcome.get() == null) {
                    try {
                        if (task.epilogueDone.await(5, TimeUnit.MILLISECONDS)) break;
                        // If a combinator (allOf) has no body of its own, break once checked.
                        if (!task.started.get()) break;
                    } catch (InterruptedException ie) {
                        interrupted = true;
                    }
                }
            } finally {
                if (interrupted) Thread.currentThread().interrupt();
            }
        }

        long observerCtx = currentExecContextIdNative();
        task.completedObserved.set(true);
        task.observedBy.add(observerCtx);
        Set<Long> observerSet = CONTEXT_OBSERVED_FUTURES.computeIfAbsent(
                observerCtx, k -> ConcurrentHashMap.newKeySet());
        observerSet.add(task.taskId);

        // Merge TaskOutcome once per (taskId, observerCtx) (B8, M3).
        String edgeKey = task.taskId + "->" + observerCtx;
        if (MERGED_EDGES.add(edgeKey)) {
            TaskOutcome out = task.outcome.get();
            if (out == null && task.rawThread != null) {
                Object[] raw = readThreadOutcomeNative(task.sessionId, task.rawThreadKey);
                long counted = raw != null && raw.length >= 1 && raw[0] instanceof Long l ? l : 0L;
                String[] refusals = raw != null && raw.length >= 2 && raw[1] instanceof String[] a
                        ? a : new String[0];
                long rawCtxId = task.rawThreadKey & 0x7fff_ffff_ffff_ffffL;
                Set<Long> rawObs = CONTEXT_OBSERVED_FUTURES.get(rawCtxId);
                out = new TaskOutcome(counted, refusals, rawObs == null ? Set.of() : Set.copyOf(rawObs));
            }
            if (out != null) {
                if (out.countedCalls > 0 || out.refusals.length > 0) {
                    mergeOutcomeNative(task.sessionId, out.countedCalls, out.refusals);
                }
                // Propagate observed_futures transitively along the untimed blocking edge (B1''').
                for (Long upstreamId : out.observedFutures) {
                    observerSet.add(upstreamId);
                    markObservedById(upstreamId, observerCtx);
                }
            }
        }

        // For allOf / non-*Either dependents: observe all upstream stages transitively (m15, M22).
        if (task.observesUpstreams) {
            for (TrackedTask up : task.upstreams) {
                observeTaskUntimed(up);
            }
        }
    }

    private static void markObservedById(long taskId, long observerCtx) {
        List<TrackedTask> snapshot;
        synchronized (STATE_LOCK) {
            snapshot = new ArrayList<>(SESSION_TASKS);
        }
        for (TrackedTask t : snapshot) {
            if (t.taskId == taskId) {
                t.observedBy.add(observerCtx);
                break;
            }
        }
    }

    /** Check whether the calling ExecContext has an HB edge from an untimed wait on {@code future}. */
    private static boolean currentContextObserved(TrackedTask task) {
        if (task == null) return true; // Untracked completed future (e.g., completedFuture(v))
        long ctx = currentExecContextIdNative();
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
        if (task == null || currentContextObserved(task)) {
            return;
        }
        // Deduplicated per (polling ExecContext, future, call key) -- B8's one execution context:
        // a poll another context already counted went into THAT context's window, so it says
        // nothing about this one, which must count its own timing-dependent read.
        String key = currentExecContextIdNative() + ":" + task.taskId + ":" + owner + "#" + name + desc;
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
    public static String finishWindow() {
        long sid = currentSessionId;
        List<SupervisedThread> threads;
        List<SupervisedPool> pools;
        List<TrackedTask> tasks;
        List<TrackedScheduledTask> scheduled;
        synchronized (STATE_LOCK) {
            threads = new ArrayList<>(SESSION_THREADS);
            pools = new ArrayList<>(SESSION_POOLS);
            tasks = new ArrayList<>(SESSION_TASKS);
            scheduled = new ArrayList<>(SESSION_SCHEDULED_TASKS);
        }

        // 1. Identify whether there are any unjoined threads/tasks or non-quiescent pools that
        //    benefit from a bounded drain/park wait (never stalls if everything is already joined
        //    and all pool workers are parked/exited!).
        boolean needWait = false;
        for (SupervisedThread st : threads) {
            if (!st.task.completedObserved.get() && st.thread.isAlive()) {
                needWait = true;
                break;
            }
        }
        if (!needWait) {
            for (SupervisedPool sp : pools) {
                if (!poolWorkersSettled(sp)) {
                    needWait = true;
                    break;
                }
            }
        }
        if (needWait) {
            long deadline = System.nanoTime() + START_BUDGET_NANOS;
            while (System.nanoTime() < deadline) {
                boolean allSettled = true;
                for (SupervisedThread st : threads) {
                    if (!st.task.completedObserved.get() && st.thread.isAlive()) {
                        allSettled = false;
                        break;
                    }
                }
                if (allSettled) {
                    for (SupervisedPool sp : pools) {
                        if (!poolWorkersSettled(sp)) {
                            allSettled = false;
                            break;
                        }
                    }
                }
                if (allSettled) break;
                try {
                    Thread.sleep(DRAIN_POLL_MS);
                } catch (InterruptedException ie) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
        }

        // 2. Deterministic classification (strictly by untimed-blocking observed completion, B1''').
        StringBuilder poisonReasons = new StringBuilder();
        for (SupervisedThread st : threads) {
            if (!st.task.completedObserved.get()) {
                String key = st.thread.isAlive() ? "mod thread outlived session" : "mod thread not joined";
                recordAttributedCountNative(
                        sid, st.tag.origin.modIdsArray(), "hotspot", key, "()V", true);
                appendReason(poisonReasons, key + " (" + st.tag.origin.modIds() + ")");
            }
        }

        for (TrackedScheduledTask st : scheduled) {
            if (st.periodic || st.delayed) {
                recordAttributedCountNative(
                        sid, st.origin.modIdsArray(), "hotspot",
                        "scheduled delayed/periodic task", "()V", true);
                appendReason(poisonReasons, "scheduled delayed/periodic task (" + st.origin.modIds() + ")");
            }
        }

        for (SupervisedPool sp : pools) {
            boolean allTasksObserved = true;
            for (TrackedTask t : sp.submittedTasks) {
                if (!t.completedObserved.get()) {
                    allTasksObserved = false;
                    break;
                }
            }
            boolean settled = poolWorkersSettled(sp);
            if (!allTasksObserved) {
                recordAttributedCountNative(
                        sid, sp.origin.modIdsArray(), "hotspot",
                        "mod thread not joined", "()V", true);
                appendReason(poisonReasons, "pool task not joined (" + sp.origin.modIds() + ")");
            } else if (!settled) {
                // M9: pool workers did not park or exit cleanly within START_BUDGET.
                recordAttributedCountNative(
                        sid, sp.origin.modIdsArray(), "hotspot",
                        "mod thread outlived session", "()V", true);
                appendReason(poisonReasons, "pool worker failed to park/exit (" + sp.origin.modIds() + ")");
            }
            // M7 + M16: if allTasksObserved && settled, pool is QUIESCENT (NOT counted, NOT poisoned!).
        }

        // Any standalone tracked tasks (e.g. non-pool CompletableFuture tasks) not observed via untimed wait.
        for (TrackedTask t : tasks) {
            if (t.rawThread == null && t.started.get() && !t.completedObserved.get()) {
                // Avoid double-counting if already counted via SupervisedPool above.
                boolean inPool = false;
                for (SupervisedPool sp : pools) {
                    if (sp.submittedTasks.contains(t)) {
                        inPool = true;
                        break;
                    }
                }
                if (!inPool) {
                    recordAttributedCountNative(
                            sid, t.origin.modIdsArray(), "hotspot",
                            "mod thread not joined", "()V", true);
                    appendReason(poisonReasons, "async task not joined (" + t.origin.modIds() + ")");
                }
            }
        }

        if (poisonReasons.length() > 0) {
            String reason = poisonReasons.toString();
            markJvmPoisonedNative(reason);
            return reason;
        }
        return null;
    }

    /**
     * M9 + M16 + m19: a pool's workers are settled iff every worker created by the pool is either
     * parked (WAITING / TIMED_WAITING in getTask() / work-stealing park) OR TERMINATED cleanly
     * (via the wrapFactory finally marker for TPE/STPE, or TERMINATED for ForkJoinPool).
     */
    private static boolean poolWorkersSettled(SupervisedPool sp) {
        List<Thread> workers;
        synchronized (STATE_LOCK) {
            workers = sp.workers.keys();
        }
        for (Thread w : workers) {
            Thread.State state = w.getState();
            if (state == Thread.State.NEW) continue;
            if (state == Thread.State.WAITING || state == Thread.State.TIMED_WAITING) continue;
            if (state == Thread.State.TERMINATED) {
                if (sp.isForkJoin) continue;
                ThreadTag tag;
                synchronized (STATE_LOCK) {
                    tag = THREAD_TAGS.get(w);
                }
                if (tag != null && tag.cleanPoolExit) continue;
                return false;
            }
            // RUNNABLE or BLOCKED -> still actively executing.
            return false;
        }
        return true;
    }

    /**
     * Cooperative teardown AFTER {@code bridge::close_with_host} (m5, m6):
     * marks {@code teardown_in_progress = true} so interrupt fallout lands in
     * {@code teardown_diagnostics} rather than polluting {@code late_events}, shuts down quiescent
     * pools, and drains {@code IN_FLIGHT_WORKER_NATIVES}.
     */
    public static void teardown(long sessionId, boolean singleLaunch) {
        if (sessionId == 0L) return;
        setTeardownInProgressNative(sessionId, true);
        try {
            List<SupervisedPool> pools;
            synchronized (STATE_LOCK) {
                pools = new ArrayList<>(SESSION_POOLS);
            }
            for (SupervisedPool sp : pools) {
                try {
                    sp.pool.shutdownNow();
                } catch (Throwable ignored) {}
            }
            for (SupervisedPool sp : pools) {
                try {
                    sp.pool.awaitTermination(50, TimeUnit.MILLISECONDS);
                } catch (InterruptedException ie) {
                    Thread.currentThread().interrupt();
                }
            }
            waitInFlightWorkerNatives(DEFAULT_NATIVE_DRAIN_MS);
        } finally {
            setTeardownInProgressNative(sessionId, false);
        }
    }

    private static void appendReason(StringBuilder sb, String item) {
        if (sb.length() > 0) sb.append("; ");
        sb.append(item);
    }

    // ---- Test-only supervision hooks (Stage 1: gated behind -Ddecaf.threads.test.hooks=1) ---

    /** Start a real supervised thread for Stage 1 tests (B1''', B2'a, B4, M8, M13', M21). */
    public static Thread startForTest(Runnable body, String explicitName, String constructingClass) {
        requireTestHooks();
        reserveModThreads(1, "Thread#start");
        reserveHardSafetyFuse();
        Origin origin = resolveOrigin(constructingClass);
        long sid = currentSessionId;
        long threadKey = NEXT_THREAD_KEY.getAndIncrement();
        ThreadTag tag = new ThreadTag(sid, threadKey, origin);
        TrackedTask task = newTrackedTask(origin, List.of(), false);
        task.started.set(true);
        task.rawThreadKey = threadKey;

        Runnable runner = () -> {
            ensureWorkerBound(tag);
            try {
                body.run();
            } finally {
                Object[] raw = readThreadOutcomeNative(sid, threadKey);
                long counted = raw != null && raw.length >= 1 && raw[0] instanceof Long l ? l : 0L;
                String[] refusals = raw != null && raw.length >= 2 && raw[1] instanceof String[] a
                        ? a : new String[0];
                long rawCtxId = threadKey & 0x7fff_ffff_ffff_ffffL;
                Set<Long> obs = CONTEXT_OBSERVED_FUTURES.get(rawCtxId);
                task.publishOutcome(new TaskOutcome(counted, refusals,
                        obs == null ? Set.of() : Set.copyOf(obs)));
            }
        };

        Thread t = explicitName != null ? new Thread(runner, explicitName) : new Thread(runner);
        task.rawThread = t;
        synchronized (STATE_LOCK) {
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
        t.setUncaughtExceptionHandler(makeWorkerUeh(tag));
        t.setDaemon(true);
        t.start();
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
        Origin origin = resolveOrigin(constructingClass);
        boolean unbounded = maximumPoolSize == Integer.MAX_VALUE || maximumPoolSize > maxModThreads;
        boolean saturable = workQueue != null && workQueue.remainingCapacity() < Integer.MAX_VALUE
                && !(handler instanceof ThreadPoolExecutor.CallerRunsPolicy);
        if (unbounded) {
            countThreadProtocol("hotspot", "unbounded thread pool", "()V");
        } else {
            reserveModThreads(maximumPoolSize, "ThreadPoolExecutor(" + maximumPoolSize + ")");
        }
        long sid = currentSessionId;
        SupervisedPool[] holder = new SupervisedPool[1];
        ThreadFactory wrapped = wrapFactory(factory, origin, null);
        // Re-wrap once SupervisedPool is constructed so workers register in sp.workers.
        ThreadPoolExecutor tpe = handler == null
                ? new ThreadPoolExecutor(corePoolSize, maximumPoolSize, keepAliveTime, unit,
                        workQueue == null ? new LinkedBlockingQueue<>() : workQueue, wrapped)
                : new ThreadPoolExecutor(corePoolSize, maximumPoolSize, keepAliveTime, unit,
                        workQueue == null ? new LinkedBlockingQueue<>() : workQueue, wrapped, handler);
        SupervisedPool sp = new SupervisedPool(sid, tpe, origin, false, unbounded, saturable);
        holder[0] = sp;
        tpe.setThreadFactory(wrapFactory(factory, origin, sp));
        synchronized (STATE_LOCK) {
            SESSION_POOLS.add(sp);
            POOL_RECORDS.put(tpe, sp);
        }
        return tpe;
    }

    /** Submit a Runnable/Callable to a supervised ExecutorService for Stage 1 tests (B8, M8, M15, M17). */
    public static <T> Future<T> submitForTest(
            ExecutorService pool, Callable<T> callable, String constructingClass) {
        requireTestHooks();
        Origin origin = resolveOrigin(constructingClass);
        SupervisedPool sp;
        synchronized (STATE_LOCK) {
            sp = POOL_RECORDS.get(pool);
        }
        if (sp != null && sp.saturable) {
            countThreadProtocol("hotspot", "saturable pool submission", "()V");
        }
        TrackedTask task = newTrackedTask(origin, List.of(), false);
        task.started.set(true);
        if (sp != null) {
            synchronized (STATE_LOCK) {
                sp.submittedTasks.add(task);
            }
        }
        Future<T> future = pool.submit(() -> callInTaskWindow(task, callable));
        registerFutureTask(future, task);
        return future;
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
        Origin origin = resolveOrigin(constructingClass);
        Executor actual = executor == null ? launchCommonPool() : executor;
        SupervisedPool sp;
        synchronized (STATE_LOCK) {
            sp = POOL_RECORDS.get(actual);
        }
        if (sp != null && sp.saturable) {
            countThreadProtocol("hotspot", "saturable pool submission", "()V");
        }
        TrackedTask task = newTrackedTask(origin, List.of(), false);
        task.started.set(true);
        if (sp != null) {
            synchronized (STATE_LOCK) {
                sp.submittedTasks.add(task);
            }
        }
        CompletableFuture<T> cf = CompletableFuture.supplyAsync(
                () -> supplyInTaskWindow(task, supplier), actual);
        registerFutureTask(cf, task);
        return cf;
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
                origin, upTask == null ? List.of() : List.of(upTask), true);
        task.started.set(true);
        CompletableFuture<U> dep = upstream.thenApply(
                value -> supplyInTaskWindow(task, () -> fn.apply(value)));
        registerFutureTask(dep, task);
        return dep;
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
                origin, upTask == null ? List.of() : List.of(upTask), true);
        task.started.set(true);
        CompletableFuture<Void> dep = upstream.thenAccept(
                value -> runInTaskWindow(task, () -> action.accept(value)));
        registerFutureTask(dep, task);
        return dep;
    }

    /** {@code CompletableFuture.allOf(cfs)} for Stage 1 tests (m15: observes all upstreams). */
    public static CompletableFuture<Void> allOfForTest(CompletableFuture<?>... cfs) {
        requireTestHooks();
        List<TrackedTask> ups = new ArrayList<>();
        for (CompletableFuture<?> cf : cfs) {
            TrackedTask t = lookupFutureTask(cf);
            if (t != null) ups.add(t);
        }
        TrackedTask allTask = newTrackedTask(resolveOrigin(null), ups, true);
        CompletableFuture<Void> combined = CompletableFuture.allOf(cfs);
        registerFutureTask(combined, allTask);
        return combined;
    }

    /** {@code CompletableFuture.anyOf(cfs)} for Stage 1 tests (m15/M22: counts, does NOT observe upstreams). */
    public static CompletableFuture<Object> anyOfForTest(CompletableFuture<?>... cfs) {
        requireTestHooks();
        countThreadProtocol(
                "java/util/concurrent/CompletableFuture", "anyOf",
                "([Ljava/util/concurrent/CompletableFuture;)Ljava/util/concurrent/CompletableFuture;");
        TrackedTask anyTask = newTrackedTask(resolveOrigin(null), List.of(), false);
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
        TrackedTask task = lookupFutureTask(future);
        try {
            return future.get();
        } finally {
            observeTaskUntimed(task);
        }
    }

    /** Untimed {@code CompletableFuture#join()} for Stage 1 tests. */
    public static <T> T cfJoinForTest(CompletableFuture<T> cf) {
        requireTestHooks();
        TrackedTask task = lookupFutureTask(cf);
        try {
            return cf.join();
        } finally {
            observeTaskUntimed(task);
        }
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
