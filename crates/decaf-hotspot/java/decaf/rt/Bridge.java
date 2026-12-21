package decaf.rt;

import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.time.Duration;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.TimeUnit;

/** Entry points used by generated shim methods. Route IDs belong to the installed table. */
public final class Bridge {
    private Bridge() {}

    /** Compatibility entry point for boxed signatures. */
    public static native Object call(int route, Object receiver, Object[] args);

    /**
     * Boxed Optionull.mapOrDefault (see horizon-native-java's optionull.rs). Keep the
     * live receiver and callback together on HotSpot. The interpreter cannot invoke an
     * annotation method reference on a JVM proxy. Check all operands as the bridge does.
     */
    @SuppressWarnings("unchecked")
    private static Object mapOrDefault(Object value, Object mapper, Object fallback) {
        String site = "net/minecraft/Optionull#mapOrDefault"
                + "(Ljava/lang/Object;Ljava/util/function/Function;Ljava/lang/Object;)Ljava/lang/Object;";
        Placeholders.check(value, site);
        Placeholders.check(mapper, site);
        Placeholders.check(fallback, site);
        if (mapper != null && !(mapper instanceof java.util.function.Function<?, ?>)) throw new Refused(site);
        if (value == null) return fallback;
        if (mapper == null) {
            throw new NullPointerException("Cannot invoke \"java.util.function.Function.apply(Object)\" because \"map\" is null");
        }
        return Placeholders.checked(((java.util.function.Function<Object, Object>) mapper).apply(value), site);
    }

    /** Link an inherited library method once, and keep the resulting route ID. */
    public static native int linkVirtual(String owner, String name, String desc);

    private static final ConcurrentHashMap<String, ConcurrentHashMap<String,
            ConcurrentHashMap<String, Integer>>> NAMED = new ConcurrentHashMap<>();

    /** Compatibility for shims generated before library-method IDs were linked in the stub. */
    public static Object callNamed(String owner, String name, String desc, Object receiver,
            Object[] args) {
        requireAdmitted();
        var methods = NAMED.computeIfAbsent(owner, unused -> new ConcurrentHashMap<>());
        var signatures = methods.computeIfAbsent(name, unused -> new ConcurrentHashMap<>());
        Integer route = signatures.get(desc);
        if (route == null) {
            // Rust links idempotently. Do not hold a Java map lock while entering it.
            route = linkVirtual(owner, name, desc);
            signatures.putIfAbsent(desc, route);
        }
        return call(route, receiver, args);
    }

    private static final Object[] NO_ARGS = new Object[0];

    /** Route {@code Object#toString} on a host carrier to the host model. */
    public static String hostToString(Object self) {
        return (String) callNamed("java/lang/Object", "toString", "()Ljava/lang/String;", self, NO_ARGS);
    }

    /** Route {@code Object#equals} on a host carrier to the host model. */
    public static boolean hostEquals(Object self, Object other) {
        return unZ(callNamed("java/lang/Object", "equals", "(Ljava/lang/Object;)Z", self, new Object[] {other}));
    }

    /** Route {@code Object#hashCode} on a host carrier to the host model. */
    public static int hostHashCode(Object self) {
        return unI(callNamed("java/lang/Object", "hashCode", "()I", self, NO_ARGS));
    }

    /** Answer {@code operand instanceof targetInternal} for an {@link UnknownClassCarrier}. */
    public static native boolean carrierInstanceOf(Object operand, String targetInternal);

    /** Check {@code (targetInternal) operand} for an {@link UnknownClassCarrier}. */
    public static native void carrierCheckCast(Object operand, String targetInternal);

    /** The admitted, verified standalone server session, or zero without its argument source. */
    public static native long serverOptionSession();
    public static native void gameFileReselected();

    /** A verified provider query on the active session's own pinned loader. */
    public static native boolean queryFabricLaunchArguments(Object receiver);

    /** Handle {@code receiver.getClass()} for an {@link UnknownClassCarrier} (counts and refuses). */
    public static native void carrierGetClass(Object receiver);

    /**
     * Wave 1220 I2: the launch island's status ({@code OPEN}, {@code PARTIAL}, {@code CLOSED}),
     * key, classes and open entries, recorded in the host once ({@code decaf.rt.island.IslandCalls
     * #publish}); false when one was already recorded. Until it is, every shape call the host's
     * gate blocks counts.
     */
    public static native boolean islandReport(String status, String key, String[] classes, String[] openEntries);

    /**
     * I2: Decaf's own selected-Mixin computation for each island class (binary names), one row
     * per class: the class, a tab, then the Mixins (binary names) joined by commas. Null when the
     * host cannot answer ({@code decaf.rt.island.LaunchIsland}, {@code Island.Declared}).
     */
    public static native String[] islandSelection(String[] classes);

    /**
     * I2 round 3: SHA-256 (lowercase hex) of each file, in order, null where it cannot be read
     * ({@code decaf.rt.island.LaunchIsland}'s launch key). The host remembers large files' digests
     * with its own guards ({@code file_digest.rs}).
     */
    public static native String[] fileSha256s(String[] paths);

    // Lanes are described in docs/hotspot/bridge.md. The caller keeps every
    // object whose handle it passes strongly reachable across the native.
    public static native long invoke0(int route, long receiver);
    public static native long invoke1(int route, long receiver, long a);
    public static native long invoke2(int route, long receiver, long a, long b);
    public static native long invoke3(int route, long receiver, long a, long b, long c);
    public static native Object object0(int route, long receiver);
    public static native Object object1(int route, long receiver, long a);
    public static native Object object2(int route, long receiver, long a, long b);
    public static native Object object3(int route, long receiver, long a, long b, long c);

    /** Convenience entry point for a zero-argument scalar shim with no handle field. */
    public static long invoke0(int route, Object receiver) {
        try {
            return invoke0(route, linkHandle(receiver));
        } finally {
            Reference.reachabilityFence(receiver);
        }
    }

    /**
     * A field consumed immediately by a component builder never needs a Java Codec.
     * Initialize its declaring class before reading it, with the bridge lock released.
     * For a null, placeholder, mod subclass or unrelated loader keep the original pair.
     */
    public static boolean tryComponentCodec(Object builder, Class<?> owner, boolean network) {
        if (!(builder instanceof UnknownClassCarrier) || owner == null) return false;
        int source = Carriers.componentCodecSource(builder.getClass().getSuperclass(), owner);
        if (source < 0) return false;
        try {
            java.lang.invoke.MethodHandles.lookup().ensureInitialized(owner);
        } catch (IllegalAccessException unavailable) {
            return false;
        }
        return setComponentCodec(builder, source == 1 && !network ? 3 : source);
    }

    static native Object vanillaItemKey(Object registry, Object item);

    private static native boolean setComponentCodec(Object builder, int source);

    /** A shim static field read ({@code getstatic} rewritten to an accessor). */
    public static native Object getStatic(int member);

    /** A shim instance field read. */
    public static native Object getField(int member, Object receiver);

    /** Count an exact-translation refusal in Rust and return the exception to throw. */
    public static native Refused refuse(String what);

    /**
     * Record a counted host call for {@code owner#name desc} and return a {@link Refused}
     * carrying the #705 unknown-value text for {@code site}.
     */
    public static native Refused countAndRefuse(String owner, String name, String desc, String site);

    /**
     * Allocate a bare instance of an audited DFU codec shim class listed in Rust's
     * {@code EXACT_SHIM_DFU_CODEC} gate (never bypassing the bridge's single allow-list).
     */
    public static native Object allocateExactDfuShim(String internal);

    /** Bind the same member kind and descriptor under a mod instruction's symbolic owner. */
    public static native int alias(int declaration, String owner);

    /**
     * The route of a shim's declared method, by its declaring class, name and
     * descriptor. An inherited call's site resolves its alias from it once, when linked.
     */
    public static native int declaredRoute(String declaringClass, String name, String descriptor);

    /**
     * Check whether {@code internalName} is a shim class of surface {@code digest} using Rust's
     * mmap'd facts table: {@code 1} (shim), {@code 0} (not a shim), or {@code -1} if no bridge
     * session with matching {@code digest} is installed.
     */
    public static native int isShim(String digest, String internalName);

    private static volatile boolean isShimLinked;

    /** Called by Rust from {@code register_on} once {@link #isShim} is bound via JNI. */
    private static void nativesRegistered() {
        // Registration opens the Java side once per scope. Rust still gates admission
        // on an active installation, and may replace it without leaving the scope.
        synchronized (HANDLE_LOCK) {
            if (reaper == null) {
                Thread thread = Thread.ofPlatform().daemon().inheritInheritableThreadLocals(false)
                        .name("decaf-handle-reaper").unstarted(Bridge::reap);
                thread.setContextClassLoader(Bridge.class.getClassLoader());
                reaper = thread;
                try {
                    thread.start();
                } catch (RuntimeException | Error failure) {
                    // Standalone registration can retry without an intervening shutdown.
                    reaper = null;
                    throw failure;
                }
            }
        }
        isShimLinked = true;
    }

    static int tryIsShim(String digest, String internalName) {
        if (!isShimLinked || digest == null) return -1;
        try {
            return isShim(digest, internalName);
        } catch (UnsatisfiedLinkError e) {
            isShimLinked = false;
            return -1;
        }
    }

    public static native Refused refuseConstructor(int member, String externalSuperclass);

    /** Crossing benchmarks: an empty native, and one that reads a long and returns one. */
    public static native void nop();

    public static native long hot(long x);

    // ---- identity table ---------------------------------------------------------------------

    private static final Object HANDLE_LOCK = new Object();
    private static final ReferenceQueue<Object> COLLECTED = new ReferenceQueue<>();
    private static final HashMap<Identity, Entry> IDS = new HashMap<>();
    private static final ArrayList<Slot> OBJECTS = new ArrayList<>();
    private static final ArrayDeque<Integer> FREE = new ArrayDeque<>();
    private static final ThreadLocal<Lookup> LOOKUP = ThreadLocal.withInitial(Lookup::new);
    /** Null outside a registered scope. Only this thread may release native handles. */
    private static volatile Thread reaper;
    /** Active session's dispatch thread (Stage 0); null between sessions. */
    private static volatile Thread dispatchThread;
    /** Saved Java name of {@link #dispatchThread} before session open (M23), restored at close. */
    private static volatile String savedDispatchName;
    /**
     * Whether {@code "main"}, the name {@link #bindDispatchThread} gives the dispatch thread, is
     * what real Java answers for every phase of this launch (B1, M1 of the Stage 0 follow-up
     * review). Only a Fabric server-role launch earns it ({@link #setDispatchSide}): Fabric
     * Loader 0.20.1 keeps the primordial {@code "main"} thread through Mixin selection,
     * preLaunch, and the {@code main} and {@code server} entrypoints. Everything else answers a
     * different, phase-dependent name, so the dispatch thread's {@code getName()} counts there:
     * <ul>
     *   <li>a client-role launch: MC 26.3's {@code net.minecraft.client.main.Main.main} calls
     *       {@code setName("Render thread")} just before {@code new Minecraft(...)}, inside which
     *       Fabric runs the {@code main} and {@code client} entrypoints (Mixin selection and
     *       preLaunch still see {@code "main"});</li>
     *   <li>NeoForge: FML runs mod construction and the parallel lifecycle events on
     *       {@code modloading-worker-N} threads of a {@code ForkJoinPool}, so which name a mod
     *       sees depends on timing;</li>
     *   <li>anything that opens a session without saying its side (fail closed).</li>
     * </ul>
     * Reset to false at every bind and clear.
     */
    private static volatile boolean dispatchNameExact;
    /** Monotonic table epoch bumped by {@link #resetHandles} and {@link #shutdown}. */
    private static volatile long tableEpoch;

    /** A class defined in a prior installation must never answer a new launch. */
    public static long apiEpoch() { return tableEpoch; }

    /** Only the loader's checked API method-entry guard uses this. */
    public static native void checkApiOperand(Object operand);

    /**
     * Called by Rust on session open / register so the hot path avoids a JNI check, and
     * sets the dispatch thread's Java name to {@code "main"} (matching stock Fabric Loader 0.20.1
     * across Mixin selection, preLaunch, and pre-server entrypoints, M23) while saving its actual
     * previous Java name for restoration at session close.
     */
    static void bindDispatchThread() {
        Thread cur = Thread.currentThread();
        if (dispatchThread != cur) {
            savedDispatchName = cur.getName();
            dispatchThread = cur;
        }
        if (!"main".equals(cur.getName())) {
            cur.setName("main");
        }
        dispatchNameExact = false;
    }

    /**
     * Fabric launches say their side before any mod code runs ({@code Entrypoints.open}, ahead
     * of Mixin selection): {@code "SERVER"} makes the dispatch thread's {@code "main"} exact,
     * anything else leaves it counted. See {@link #dispatchNameExact}.
     */
    public static void setDispatchSide(String side) {
        decaf.rt.sandbox.ModThreads.setClientBeforeGame("CLIENT".equals(side));
        dispatchNameExact = "SERVER".equals(side) && Thread.currentThread() == dispatchThread;
    }

    /**
     * Whether {@code thread} is the active session's dispatch thread and its {@code "main"} is
     * exact for this launch (a Fabric server role, {@link #setDispatchSide}). Stage 1's
     * {@code ModThreads.getName} answers the dispatch thread's name only when this holds.
     */
    public static boolean dispatchNameIsExact(Thread thread) {
        return thread != null && thread == dispatchThread && dispatchNameExact;
    }

    /** Called by Rust on session close / drop; restores the dispatch thread's actual previous name. */
    static void clearDispatchThread() {
        Thread prev = dispatchThread;
        if (prev != null) decaf.rt.sandbox.ModThreads.clearDispatch(prev);
        String saved = savedDispatchName;
        dispatchThread = null;
        savedDispatchName = null;
        dispatchNameExact = false;
        if (prev != null) {
            try {
                if (saved != null && Thread.currentThread() == prev && !saved.equals(prev.getName())) {
                    decaf.rt.sandbox.ModThreads.restoreDispatchName(prev, saved);
                }
            } finally {
                decaf.rt.sandbox.ModThreads.releaseRetiredWindow();
            }
        }
    }

    static boolean isDispatchThread() {
        return Thread.currentThread() == dispatchThread;
    }

    private static native void checkAdmitted();

    /**
     * Stage 0 + Stage 1 B8(c) (`docs/hotspot/threads.md`): gate Bridge entry points before touching
     * {@link #LOOKUP}, {@link #HANDLE_LOCK} ({@link #IDS}/{@link #OBJECTS}/{@link #FREE}), or
     * {@link #NAMED} so an un-admitted thread or an inline {@code TaskWindow} running on the
     * dispatch thread refuses without mutating handle tables.
     */
    private static void requireAdmitted() {
        if (Thread.currentThread() != dispatchThread || decaf.rt.sandbox.ModThreads.inTaskWindow()) {
            checkAdmitted();
        }
    }

    static {
        OBJECTS.add(null); // Slot zero is reserved for null.
    }

    /**
     * Retire all entries on install, drop and scope exit. Keep slot zero and the generation
     * of each slot so an ID from an earlier scope can never name a new object.
     */
    static void resetHandles() {
        synchronized (HANDLE_LOCK) {
            tableEpoch++;
            IDS.clear();
            FREE.clear();
            boolean reuse = reaper != null;
            for (int i = 1; i < OBJECTS.size(); i++) {
                Slot slot = OBJECTS.get(i);
                slot.live = null;
                if (reuse && slot.generation != Integer.MAX_VALUE) {
                    slot.generation++;
                    if (slot.generation != Integer.MAX_VALUE) FREE.addLast(i);
                }
            }
            while (COLLECTED.poll() != null) {
                // Drain collected references from the retired session.
            }
        }
        NAMED.clear();
        decaf.rt.sandbox.SystemProperties.reset();
    }

    /** Called by Rust after closing native admission, while the owner is still attached. */
    private static void shutdown() {
        Thread retiring = reaper;
        reaper = null;
        clearDispatchThread();
        isShimLinked = false;
        if (retiring == null) return; // Registration failed before starting the reaper.
        retiring.interrupt();
        long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
        boolean interrupted = false;
        try {
            while (retiring.isAlive()) {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) throw new IllegalStateException("bridge reaper did not stop");
                try {
                    retiring.join(Duration.ofNanos(remaining));
                } catch (InterruptedException ignored) {
                    interrupted = true;
                }
            }
            resetHandles();
            LOOKUP.remove();
            decaf.rt.sandbox.SystemProperties.reset();
        } finally {
            if (interrupted) Thread.currentThread().interrupt();
        }
    }

    private interface Identity {
        Object get();

        default boolean refersToSameObject(Object other) {
            Object object = get();
            return object != null && other instanceof Identity key && object == key.get();
        }
    }

    /**
     * A thread's probe key, and the last few entries it linked. A call usually
     * crosses the same receiver and argument objects over and over; remembering
     * one entry made every second crossing take the table's lock.
     */
    private static final class Lookup implements Identity {
        Object object;
        Entry[] recent = new Entry[RECENT];
        int used;
        long epoch;

        public Object get() { return object; }
        public int hashCode() { return System.identityHashCode(object); }
        public boolean equals(Object other) { return refersToSameObject(other); }

        Entry remember(Entry entry) {
            int at = 0;
            while (at < used && recent[at] != entry) at++;
            System.arraycopy(recent, 0, recent, 1, Math.min(at, RECENT - 1));
            recent[0] = entry;
            used = Math.min(used + 1, RECENT);
            return entry;
        }
    }

    /** How many recently linked entries each thread keeps. */
    private static final int RECENT = 4;

    private static final class Entry extends WeakReference<Object> implements Identity {
        final int hash;
        final long id;
        final long epoch;
        private volatile H handle;
        volatile boolean linked;

        Entry(Object object, long id, long epoch) {
            super(object, COLLECTED);
            this.hash = System.identityHashCode(object);
            this.id = id;
            this.epoch = epoch;
        }

        /** Built lazily: {@link #adopt} never reads handle metadata, so host returns skip it. */
        H handle(Object object) {
            H h = handle;
            if (h != null) return h;
            synchronized (this) {
                if (handle == null) {
                    String enumName = object instanceof Enum<?> e ? e.name() : null;
                    String classLit = object instanceof Class<?> c ? c.getName().replace('.', '/') : null;
                    handle = new H(id, object.getClass().getName().replace('.', '/'), enumName,
                            Lambdas.keyOf(object), classLit);
                }
                return handle;
            }
        }

        public int hashCode() { return hash; }
        public boolean equals(Object other) { return this == other || refersToSameObject(other); }
    }

    private static final class Slot {
        int generation;
        Entry live;
    }

    private static Entry entry(Object object) {
        Lookup key = LOOKUP.get();
        long currentEpoch = tableEpoch;
        if (key.epoch != currentEpoch) {
            for (int i = 0; i < key.used; i++) key.recent[i] = null;
            key.used = 0;
            key.epoch = currentEpoch;
        }
        if (reaper != null) {
            for (int at = 0; at < key.used; at++) {
                Entry cached = key.recent[at];
                if (cached.get() == object) {
                    // A hit that is not the most recent entry moves to the front.
                    System.arraycopy(key.recent, 0, key.recent, 1, at);
                    key.recent[0] = cached;
                    return cached;
                }
            }
        }
        synchronized (HANDLE_LOCK) {
            if (reaper == null) throw new Refused("no active bridge context");
            long lockedEpoch = tableEpoch;
            if (key.epoch != lockedEpoch) {
                for (int i = 0; i < key.used; i++) key.recent[i] = null;
                key.used = 0;
                key.epoch = lockedEpoch;
            }
            key.object = object;
            Entry e;
            try {
                e = IDS.get(key);
            } finally {
                key.object = null;
            }
            if (e != null) {
                return key.remember(e);
            }

            int index = FREE.isEmpty() ? OBJECTS.size() : FREE.removeFirst();
            Slot slot;
            if (index == OBJECTS.size()) {
                slot = new Slot();
                OBJECTS.add(slot);
            } else {
                slot = OBJECTS.get(index);
                slot.generation++;
            }
            long id = ((long) slot.generation << 32) | index;
            e = new Entry(object, id, lockedEpoch);
            slot.live = e;
            IDS.put(e, e);
            return key.remember(e);
        }
    }

    private static void reap() {
        while (isReaper()) {
            Entry e;
            try {
                e = (Entry) COLLECTED.remove();
            } catch (InterruptedException ignored) {
                continue;
            }
            boolean stale;
            synchronized (HANDLE_LOCK) {
                stale = e.epoch != tableEpoch;
                if (!stale) IDS.remove(e);
            }
            if (stale) continue;
            // Native calls may themselves consult the identity table.
            try {
                release(e.id);
            } catch (Refused shutdown) {
                // Admission also closes between installations. Only scope exit retires us.
                continue;
            }
            synchronized (HANDLE_LOCK) {
                if (e.epoch != tableEpoch) continue;
                int index = (int) e.id;
                if (index > 0 && index < OBJECTS.size()) {
                    Slot slot = OBJECTS.get(index);
                    if (slot.live == e) {
                        slot.live = null;
                        // A slot whose generation reached Integer.MAX_VALUE is retired permanently
                        // so packed handle IDs ((long) generation << 32) | index never go negative.
                        if (slot.generation != Integer.MAX_VALUE) FREE.addLast(index);
                    }
                }
            }
        }
    }

    private static boolean isReaper() {
        return Thread.currentThread() == reaper;
    }

    /** How many objects the identity table still tracks, for a test that it stays bounded. */
    static int identityEntries() {
        synchronized (HANDLE_LOCK) {
            return IDS.size();
        }
    }

    private static native long bindHandle(H handle);
    private static native long bindReceiver(H handle);
    private static native void release(long id);

    /** Link a reference lane. Callers must fence the original object after using the ID. */
    public static long linkHandle(Object object) {
        if (object == null) return 0;
        requireAdmitted();
        Entry e = entry(object);
        try {
            if (!e.linked) {
                bindHandle(e.handle(object));
                e.linked = true;
            }
            return e.id;
        } finally {
            Reference.reachabilityFence(object);
        }
    }

    /**
     * Link a constructor's {@code this} receiver on the lane ABI. Mirrors the boxed path's
     * {@code decode_constructor_receiver}: admits a freshly allocated exact-shim instance while
     * keeping {@link #linkHandle} closed against stale cross-session exact shims.
     */
    public static long linkReceiver(Object object) {
        if (object == null) return 0;
        requireAdmitted();
        Entry e = entry(object);
        try {
            if (!e.linked) {
                bindReceiver(e.handle(object));
                e.linked = true;
            }
            return e.id;
        } finally {
            Reference.reachabilityFence(object);
        }
    }

    /**
     * Install the Java side of a handle whose Decaf value Rust is binding right now. The
     * identity entry is created linked, so nothing calls a native for it.
     *
     * <p>Public for loaders that run inside a Rust-initiated JNI call, such as a
     * lifecycle helper. The caller must be that call: Rust owns the bridge until its native
     * returns, and the returned ID is not usable until Rust has bound the value to it.
     */
    public static long adopt(Object object) {
        Entry e = entry(object);
        e.linked = true;
        return e.id;
    }

    /** Called by Rust after {@link #metadata} + mint succeeds on the boxed path. */
    static long markLinked(long id) {
        synchronized (HANDLE_LOCK) {
            int slot = (int) id;
            if (slot > 0 && slot < OBJECTS.size()) {
                Entry e = OBJECTS.get(slot).live;
                if (e != null && e.id == id) e.linked = true;
            }
        }
        return id;
    }

    /** Called by Rust. A collected or superseded handle has no Java referent. */
    static Object object(long id) {
        synchronized (HANDLE_LOCK) {
            int slot = (int) id;
            if (slot <= 0 || slot >= OBJECTS.size()) return null;
            Entry e = OBJECTS.get(slot).live;
            return e != null && e.id == id ? e.get() : null;
        }
    }

    /** Boxed shim compatibility path. Keep the original reference live in the JNI frame. */
    public static Object arg(Object object) {
        return object;
    }

    /** Get metadata while the JNI caller still holds the original object. */
    static H metadata(Object object) {
        return entry(object).handle(object);
    }

    /** The box classes, in the order a native decodes them. */
    private static final Map<Class<?>, Integer> BOXES = Map.of(
            Integer.class, 1, Long.class, 2, Double.class, 3, Float.class, 4,
            Boolean.class, 5, Short.class, 6, Byte.class, 7, Character.class, 8);
    /** {@link #describe} asks for a value to be minted. */
    static final int MINT = -16;

    /**
     * For a native that decodes an object, in one call: a linked handle's ID,
     * {@code -1} to {@code -8} for a box of the class at that position in
     * {@link #BOXES}, or {@link #MINT} when the object still needs a value.
     */
    static long describe(Object object) {
        Integer box = BOXES.get(object.getClass());
        if (box != null) return -box;
        Entry e = entry(object);
        return e.linked ? e.id : MINT;
    }

    // ---- answers back to primitives ----------------------------------------------------------

    public static int unI(Object o) {
        if (o instanceof Integer i) return i;
        if (o instanceof Boolean b) return b ? 1 : 0;
        if (o instanceof Character c) return c;
        if (o instanceof Short s) return s;
        if (o instanceof Byte b) return b;
        throw refuse("int answer " + o);
    }

    public static boolean unZ(Object o) {
        return unI(o) != 0;
    }

    public static long unJ(Object o) {
        if (o instanceof Long l) return l;
        if (o instanceof Integer i) return i;
        throw refuse("long answer " + o);
    }

    public static double unD(Object o) {
        if (o instanceof Double d) return d;
        if (o instanceof Float f) return f;
        throw refuse("double answer " + o);
    }

    public static float unF(Object o) {
        if (o instanceof Double d) return (float) (double) d;
        if (o instanceof Float f) return f;
        throw refuse("float answer " + o);
    }

    /** Put/static-put of a shim field: Decaf's host owns no writable model for these. */
    public static void putStatic(int member, Object value) {
        throw refuse("putstatic member " + member);
    }

    public static void putField(int member, Object receiver, Object value) {
        throw refuse("putfield member " + member);
    }
}
