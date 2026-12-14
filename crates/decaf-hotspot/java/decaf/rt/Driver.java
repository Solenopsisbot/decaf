package decaf.rt;

import decaf.rt.sandbox.Boundary;
import java.lang.invoke.LambdaMetafactory;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Enumeration;
import java.util.List;
import java.util.function.Consumer;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * What the Rust harness asks the JVM to do, one static method per step. Rust owns the
 * sequence (the same order Decaf's probe runs a jar in); this class only does the Java half.
 */
public final class Driver {
    private Driver() {}

    public static ModClassLoader loader;

    /**
     * Stage 0 (`docs/hotspot/threads.md`, M23): reset ambient dispatch-thread state (interrupt
     * flag, priority and uncaught exception handler; the name is {@code Bridge}'s) at
     * session open so a prior session in the same JVM cannot leak thread state into Session N+1.
     */
    public static void resetDispatchThread() {
        Thread current = Thread.currentThread();
        Thread.interrupted();
        if (current.getPriority() != Thread.NORM_PRIORITY) {
            current.setPriority(Thread.NORM_PRIORITY);
        }
        if (current.getUncaughtExceptionHandler() != current.getThreadGroup()) {
            current.setUncaughtExceptionHandler(null);
        }
        // The name is not reset here: Bridge.bindDispatchThread names the thread at every
        // session open, and a mod's setName on the running dispatch thread is counted without
        // renaming it (Models), so a rename here could never fire (m3 of the follow-up review).
    }

    /**
     * One mod set's loader: the jar plus its extracted nested jars. The launch start of every
     * launch but Fabric's ({@code Entrypoints.open}, which resets the same way): a NeoForge launch
     * after a Fabric one in the same JVM closes that launch's jar file systems (realpack-r10, F6).
     */
    public static void open(String[] jars, String facts) throws Exception {
        resetDispatchThread();
        decaf.rt.sandbox.JarRoots.reset();
        DfuCodecs.resetSession();
        loader = new ModClassLoader(jars, facts, Driver.class.getClassLoader());
        // As Knot and FML do: ServiceLoader.load(Class) and friends read the context loader.
        Thread.currentThread().setContextClassLoader(loader);
    }

    /** Classes the mod set's loader was asked for and no path supplied; see {@link ModClassLoader#missingLoads()}. */
    public static String[] missingLoads() {
        return loader.missingLoads();
    }

    /** Release transient startup/rewrite caches on the current mod loader, if one is open. */
    public static void releaseStartupCaches() {
        ModClassLoader current = loader;
        if (current != null) current.releaseStartupCaches();
    }

    /** Re-verify every consulted on-disk rewrite cache file on the current loader; null if intact. */
    public static String verifyRewriteCache() {
        ModClassLoader current = loader;
        return current == null ? null : current.verifyRewriteCache();
    }

    /** A class of the mod set by internal name, loaded but not initialized; null if absent. */
    public static Class<?> classFor(String internal) {
        // The bridge's own lookup, not mod code: its miss is the bridge's refusal. An
        // array name has no class resource and resolves its element class as before.
        if (!internal.startsWith("[") && loader.getResource(internal + ".class") == null) return null;
        try {
            return Class.forName(internal.replace('/', '.'), false, loader);
        } catch (ClassNotFoundException | LinkageError e) {
            return null;
        }
    }

    /**
     * A Fabric entrypoint on the plain mod loader: no-arg constructor, then {@code method}.
     * Null, or why it failed. The Fabric launcher routes stages through
     * {@code decaf.rt.fabric.Entrypoints}; this entry point carries the same sandbox guard
     * for a single jar.
     */
    public static String fabric(String cls, String method) {
        int before = Boundary.refusalCount();
        String outcome = runFabric(cls, method);
        String refused = Boundary.refusalAt(before);
        return refused == null ? outcome : refused;
    }

    private static String runFabric(String cls, String method) {
        try {
            Class<?> c = Class.forName(cls, true, loader);
            Object o = c.getDeclaredConstructor().newInstance();
            Method m = c.getMethod(method);
            m.invoke(o);
            return null;
        } catch (Throwable t) {
            return describe(t);
        }
    }

    public static String describe(Throwable t) {
        while ((t instanceof InvocationTargetException || t instanceof ExceptionInInitializerError)
                && t.getCause() != null) {
            t = t.getCause();
        }
        String out = one(t);
        // A mod's own wrapper ("Failed to register rune pouches") hides the cause: name the root.
        Throwable root = t;
        while (root.getCause() != null && root.getCause() != root) root = root.getCause();
        return root == t ? out : out + " <- caused by " + one(root);
    }

    static String one(Throwable t) {
        StackTraceElement at = null;
        // H3 routes inherited invokes through a method handle. A null receiver
        // fails before the target method runs, inside this transparent adapter.
        boolean receiverFailure = t instanceof NullPointerException && t.getMessage() != null
                && t.getMessage().endsWith(" with null receiver");
        for (StackTraceElement frame : t.getStackTrace()) {
            if (!"java.base".equals(frame.getModuleName())
                    && !(receiverFailure && frame.getClassName().equals("decaf.rt.SymbolicCall"))) {
                at = frame;
                break;
            }
        }
        return t.getClass().getName() + ": " + t.getMessage() + (at == null ? "" : " (at " + at + ")");
    }

    // ---- many mods: load + link every class of N jars, each in its own loader --------------

    static final List<ClassLoader> KEEP = new ArrayList<>();

    /**
     * For i in 0..n: a new loader over jars[i % jars.length]; every class in it loaded and
     * linked (getDeclaredMethods links: HotSpot verifies there), none initialized.
     * Returns {classes loaded, classes that failed to load or link, bytes of class files}.
     */
    public static long[] loadCopies(String[] jars, String facts, int n) throws Exception {
        long loaded = 0, failed = 0, bytes = 0;
        for (int i = 0; i < n; i++) {
            String jar = jars[i % jars.length];
            ModClassLoader l = new ModClassLoader(new String[] {jar}, facts, Driver.class.getClassLoader());
            KEEP.add(l);
            try (ZipFile z = new ZipFile(jar)) {
                Enumeration<? extends ZipEntry> es = z.entries();
                while (es.hasMoreElements()) {
                    ZipEntry e = es.nextElement();
                    String name = e.getName();
                    if (!name.endsWith(".class") || name.startsWith("META-INF/") || name.endsWith("module-info.class")) {
                        continue;
                    }
                    try {
                        Class<?> c = Class.forName(name.substring(0, name.length() - 6).replace('/', '.'), false, l);
                        c.getDeclaredMethods();
                        loaded++;
                        bytes += e.getSize();
                    } catch (Throwable t) {
                        failed++;
                    }
                }
            }
        }
        return new long[] {loaded, failed, bytes};
    }

    // ---- per-tick: a mod listener called the way a loader's event invoker calls it ----------

    /**
     * A {@code Consumer} whose {@code accept(arg)} calls {@code listener}'s functional method
     * by {@code invokeinterface}, as Fabric's array-backed event invoker does: the JIT sees
     * one ordinary interface call.
     */
    public static Consumer<Object> invoker(Object listener) throws Throwable {
        Class<?> iface = null;
        Method sam = null;
        for (Class<?> i : listener.getClass().getInterfaces()) {
            for (Method m : i.getMethods()) {
                if (Modifier.isAbstract(m.getModifiers()) && m.getParameterCount() == 1) {
                    iface = i;
                    sam = m;
                }
            }
        }
        if (sam == null) throw new IllegalArgumentException("no one-argument functional method: " + listener);
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle impl = lookup.findVirtual(iface, sam.getName(), MethodType.methodType(void.class, sam.getParameterTypes()[0]));
        @SuppressWarnings("unchecked")
        Consumer<Object> c = (Consumer<Object>) LambdaMetafactory.metafactory(lookup, "accept",
                MethodType.methodType(Consumer.class, iface), MethodType.methodType(void.class, Object.class), impl,
                MethodType.methodType(void.class, sam.getParameterTypes()[0])).getTarget().invoke(listener);
        return c;
    }

    /** One call, for a Rust-driven tick loop. */
    public static void fire(Consumer<Object> c, Object arg) {
        c.accept(arg);
    }

    /**
     * {first 1000 calls ns, then `rounds` rounds of `per` calls after `warm` warm-up calls}:
     * returns [cold ns total, round ns...].
     */
    public static long[] bench(Consumer<Object> c, Object arg, int warm, int rounds, int per) {
        long[] out = new long[rounds + 1];
        long t0 = System.nanoTime();
        for (int i = 0; i < 1000; i++) c.accept(arg);
        out[0] = System.nanoTime() - t0;
        for (int i = 0; i < warm; i++) c.accept(arg);
        for (int r = 0; r < rounds; r++) {
            long s = System.nanoTime();
            for (int i = 0; i < per; i++) c.accept(arg);
            out[r + 1] = System.nanoTime() - s;
        }
        return out;
    }

    /** Java → Rust crossings: [empty native ns/call, long(long) native ns/call, Java static baseline]. */
    public static double[] crossings(int n) {
        for (int i = 0; i < n; i++) Bridge.nop();
        long t0 = System.nanoTime();
        for (int i = 0; i < n; i++) Bridge.nop();
        long a = System.nanoTime() - t0;
        long acc = 0;
        for (int i = 0; i < n; i++) acc += Bridge.hot(i);
        t0 = System.nanoTime();
        for (int i = 0; i < n; i++) acc += Bridge.hot(i);
        long b = System.nanoTime() - t0;
        for (int i = 0; i < n; i++) acc += javaHot(i);
        t0 = System.nanoTime();
        for (int i = 0; i < n; i++) acc += javaHot(i);
        long c = System.nanoTime() - t0;
        sink = acc;
        return new double[] {(double) a / n, (double) b / n, (double) c / n};
    }

    static volatile long sink;

    static long javaHot(long x) {
        return x * 31 + 7;
    }

    /** ns per shim call that reaches the host through the generic {@link Bridge#call}. */
    public static double shimCall(Consumer<Object> c, Object arg, int n) {
        for (int i = 0; i < n; i++) c.accept(arg);
        long t0 = System.nanoTime();
        for (int i = 0; i < n; i++) c.accept(arg);
        return (double) (System.nanoTime() - t0) / n;
    }

    /**
     * A Supplier that calls the static shim {@code owner.name(desc)} with {@code captured}
     * as its arguments: one full shim call (boxing, the native, the host) per {@code get()}.
     */
    public static java.util.function.Supplier<Object> shimSupplier(String owner, String name, String desc,
            Object[] captured) throws Throwable {
        Class<?> k = Class.forName(owner.replace('/', '.'), true, Driver.class.getClassLoader());
        MethodType mt = MethodType.fromMethodDescriptorString(desc, Driver.class.getClassLoader());
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodHandle impl = lookup.findStatic(k, name, mt);
        @SuppressWarnings("unchecked")
        java.util.function.Supplier<Object> s = (java.util.function.Supplier<Object>) LambdaMetafactory.metafactory(
                lookup, "get", MethodType.methodType(java.util.function.Supplier.class, mt.parameterArray()),
                MethodType.methodType(Object.class), impl, MethodType.methodType(mt.returnType()))
                .getTarget().invokeWithArguments(captured);
        return s;
    }

    /** ns per get(), after n warm-up calls. */
    public static double timeSupplier(java.util.function.Supplier<Object> s, int n) {
        Object last = null;
        for (int i = 0; i < n; i++) last = s.get();
        long t0 = System.nanoTime();
        for (int i = 0; i < n; i++) last = s.get();
        long t = System.nanoTime() - t0;
        sink = System.identityHashCode(last);
        return (double) t / n;
    }

    /** Metaspace used, bytes (for the many-mods slope). */
    public static long metaspaceUsed() {
        for (var pool : java.lang.management.ManagementFactory.getMemoryPoolMXBeans()) {
            if (pool.getName().equals("Metaspace")) return pool.getUsage().getUsed();
        }
        return -1;
    }

    /** Heap used after a full collection, bytes. */
    public static long heapUsedAfterGc() {
        System.gc();
        Runtime r = Runtime.getRuntime();
        return r.totalMemory() - r.freeMemory();
    }

    // ---- GC pauses on a tick-like loop ------------------------------------------------------

    /**
     * `ticks` ticks at most every 50 ms of wall time apart (no sleeping: it runs flat out and
     * reports each tick's length). Each tick calls the listener `calls` times and allocates
     * `garbageKb` KiB of short-lived objects, keeping every `retainEvery`-th one in a ring of
     * `ringSize` (a mod's caches). Returns each tick's ns.
     */
    public static long[] tickLoop(Consumer<Object> c, Object arg, int ticks, int calls, int garbageKb,
            int retainEvery, int ringSize) {
        Object[] ring = new Object[ringSize];
        int ringAt = 0;
        long[] out = new long[ticks];
        for (int t = 0; t < ticks; t++) {
            long s = System.nanoTime();
            for (int i = 0; i < calls; i++) c.accept(arg);
            int chunks = garbageKb * 1024 / 64;
            for (int i = 0; i < chunks; i++) {
                Object o = new long[6]; // 64 bytes with header
                if (retainEvery > 0 && i % retainEvery == 0) {
                    ring[ringAt] = o;
                    ringAt = (ringAt + 1) % ringSize;
                }
            }
            out[t] = System.nanoTime() - s;
        }
        sink = Arrays.hashCode(ring);
        return out;
    }
    /** Initialize a metadata-selected subscriber on its owning VM. */
    public static void initialize(String internal) throws ClassNotFoundException {
        Class.forName(internal.replace('/', '.'), true, loader);
    }
    /**
     * The listener's own host call on its receiver: {@code ServerLevel.getGameTime()},
     * reached three ways: through the inherited-call adapter, and through the native with a
     * cached handle on the declared route and on its alias. Nanoseconds per call.
     */
    public static double[] clock(Object level, int n) throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        long handle = Bridge.linkHandle(level);
        int declared = Bridge.declaredRoute("net/minecraft/world/level/LevelAccessor", "getGameTime", "()J");
        int alias = Bridge.alias(declared, "net/minecraft/server/level/ServerLevel");
        Class<?> receiver = level.getClass();
        MethodHandle original = lookup.findVirtual(receiver, "getGameTime", MethodType.methodType(long.class));
        MethodType type = MethodType.methodType(long.class, receiver);
        MethodHandle call = SymbolicCall.bootstrap(lookup, "getGameTime", type, original,
                "net/minecraft/server/level/ServerLevel").dynamicInvoker()
                .asType(MethodType.methodType(long.class, Object.class));
        MethodHandle direct = lookup.findVirtual(receiver, "getGameTime", MethodType.methodType(long.class))
                .asType(MethodType.methodType(long.class, Object.class));
        // Each variant has its own loop, so a call site sees one method handle.
        Object[] none = new Object[0];
        long[] out = new long[5];
        for (int i = 0; i < n / 4; i++) sink += (long) call.invokeExact(level);
        long t0 = System.nanoTime();
        for (int i = 0; i < n; i++) sink += (long) call.invokeExact(level);
        out[0] = System.nanoTime() - t0;
        for (int i = 0; i < n / 4; i++) sink += (long) direct.invokeExact(level);
        t0 = System.nanoTime();
        for (int i = 0; i < n; i++) sink += (long) direct.invokeExact(level);
        out[1] = System.nanoTime() - t0;
        for (int i = 0; i < n / 4; i++) sink += Bridge.invoke0(declared, handle);
        t0 = System.nanoTime();
        for (int i = 0; i < n; i++) sink += Bridge.invoke0(declared, handle);
        out[2] = System.nanoTime() - t0;
        for (int i = 0; i < n / 4; i++) sink += Bridge.invoke0(alias, handle);
        t0 = System.nanoTime();
        for (int i = 0; i < n; i++) sink += Bridge.invoke0(alias, handle);
        out[3] = System.nanoTime() - t0;
        for (int i = 0; i < n / 4; i++) sink += Bridge.unJ(Bridge.call(declared, level, none));
        t0 = System.nanoTime();
        for (int i = 0; i < n; i++) sink += Bridge.unJ(Bridge.call(declared, level, none));
        out[4] = System.nanoTime() - t0;
        return new double[] {(double) out[0] / n, (double) out[1] / n, (double) out[2] / n, (double) out[3] / n,
                (double) out[4] / n, declared, alias};
    }
    /** The adapter the most recent inherited call site linked to. */
    public static String lastLink() {
        return SymbolicCall.lastLink;
    }
    /** Bind one actual mod method for a callback benchmark independent of loader registration. */
    public static Consumer<Object> staticTickInvoker(String owner, String name, Object argument)
            throws ReflectiveOperationException {
        Class<?> type = Class.forName(owner.replace('/', '.'), false, loader);
        MethodHandle callback = MethodHandles.privateLookupIn(type, MethodHandles.lookup())
                .findStatic(type, name, MethodType.methodType(void.class, argument.getClass()))
                .asType(MethodType.methodType(void.class, Object.class));
        return value -> {
            try {
                callback.invokeExact(value);
            } catch (RuntimeException | Error e) {
                throw e;
            } catch (Throwable t) {
                throw new IllegalStateException("tick callback threw", t);
            }
        };
    }
}
