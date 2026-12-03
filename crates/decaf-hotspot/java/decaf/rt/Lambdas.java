package decaf.rt;

import java.lang.invoke.CallSite;
import java.lang.invoke.LambdaConversionException;
import java.lang.invoke.LambdaMetafactory;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandleInfo;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;

/**
 * The bootstrap {@link ModClassLoader} puts on every mod {@code invokedynamic} that used
 * {@link LambdaMetafactory}. It links the real lambda (HotSpot's own spinning, so the object
 * is exactly what Java makes) and remembers, for each object the call site produces, the
 * key Decaf's interpreter gives that lambda ({@code callback_marker.rs}):
 * {@code <class#method>:<site>[~<n>]:<interfaces>:<owner#name(desc)>:<captures>}. When the
 * lambda crosses into the host (an event listener, a supplier) Rust hands the host that key,
 * so listener bookkeeping matches Decaf's.
 *
 * <p>Captured values are not rendered into the key (Decaf escapes them as value markers);
 * a capturing lambda's key carries its own evaluation number instead. The key's role is
 * identity, and that holds either way.
 */
public final class Lambdas {
    private Lambdas() {}

    /** Per lambda class (one per call site): the key's head and tail, and whether it captures. */
    private static final Map<Class<?>, Object[]> SITES = new java.util.concurrent.ConcurrentHashMap<>();
    /**
     * Keys already given to capturing lambda objects that crossed into the host.
     * The keys are weak: once the JVM collects a lambda, its key is dropped, so
     * a mod that crosses a lambda per tick does not grow this table for ever.
     */
    private static final Map<Key, String> FRESH = new HashMap<>();
    private static final ReferenceQueue<Object> COLLECTED = new ReferenceQueue<>();
    private static long evaluation;

    /** A lambda object as a map key, compared by identity whether or not it is still reachable. */
    private interface Key {
        Object get();

        default boolean is(Object other) {
            Object referent = get();
            return referent != null && other instanceof Key key && referent == key.get();
        }
    }

    /** The key of an entry: weak, so it never keeps its lambda alive. */
    private static final class WeakKey extends WeakReference<Object> implements Key {
        private final int hash;

        WeakKey(Object lambda) {
            super(lambda, COLLECTED);
            hash = System.identityHashCode(lambda);
        }

        @Override
        public int hashCode() {
            return hash;
        }

        @Override
        public boolean equals(Object other) {
            return this == other || is(other);
        }
    }

    /** A lookup's key: strong for the moment of the lookup, and never registered. */
    private static final class StrongKey implements Key {
        private final Object lambda;

        StrongKey(Object lambda) {
            this.lambda = lambda;
        }

        @Override
        public Object get() {
            return lambda;
        }

        @Override
        public int hashCode() {
            return System.identityHashCode(lambda);
        }

        @Override
        public boolean equals(Object other) {
            return is(other);
        }
    }

    /** Drop the keys whose lambda the JVM has collected. */
    private static void expunge() {
        for (Object stale; (stale = COLLECTED.poll()) != null; ) {
            FRESH.remove(stale);
        }
    }
    private static final MethodHandle NOTE;

    static {
        try {
            NOTE = MethodHandles.lookup().findStatic(Lambdas.class, "note",
                    MethodType.methodType(Object.class, Object.class, java.lang.invoke.MutableCallSite.class,
                            MethodHandle.class, String.class, String.class, boolean.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /** How many crossed capturing lambdas still have a key, for a test that it stays bounded. */
    static int freshKeys() {
        synchronized (FRESH) {
            expunge();
            return FRESH.size();
        }
    }

    /** The interpreter-compatible key of a lambda object, or null. */
    static String keyOf(Object o) {
        Object[] site = SITES.get(o.getClass());
        if (site == null) return null;
        if (!(Boolean) site[2]) return (String) site[0] + site[1];
        synchronized (FRESH) {
            String key = FRESH.get(new StrongKey(o));
            if (key == null) {
                expunge();
                key = site[0] + "~" + (++evaluation) + site[1];
                FRESH.put(new WeakKey(o), key);
            }
            return key;
        }
    }

    /**
     * The first object a call site makes: remember its class's key, then relink the site to
     * the plain target, so steady-state lambda creation costs exactly what it does in Java.
     */
    static Object note(Object lambda, java.lang.invoke.MutableCallSite cs, MethodHandle plain,
            String head, String tail, boolean fresh) {
        SITES.putIfAbsent(lambda.getClass(), new Object[] {head, tail, fresh});
        cs.setTarget(plain);
        return lambda;
    }

    /**
     * {@code args} contains the original bootstrap arguments followed by the original target
     * (empty for ordinary lambdas), source method, bytecode offset and kind ({@code "meta"} or {@code "alt"}).
     */
    public static CallSite metafactory(MethodHandles.Lookup caller, String name, MethodType factoryType,
            Object... args) throws LambdaConversionException {
        int n = args.length;
        String originalTarget = (String) args[n - 4];
        String source = (String) args[n - 3];
        int site = (Integer) args[n - 2];
        boolean alt = "alt".equals(args[n - 1]);
        Object[] original = Arrays.copyOf(args, n - 4);
        CallSite real = alt
                ? LambdaMetafactory.altMetafactory(caller, name, factoryType, original)
                : LambdaMetafactory.metafactory(caller, name, factoryType, (MethodType) original[0],
                        (MethodHandle) original[1], (MethodType) original[2]);
        MethodHandleInfo info = caller.revealDirect((MethodHandle) original[1]);
        String target = info.getDeclaringClass().getName().replace('.', '/') + "#" + info.getName()
                + info.getMethodType().toMethodDescriptorString();
        if (!originalTarget.isEmpty()) target = originalTarget;
        String iface = factoryType.returnType().getName().replace('.', '/');
        String head = source + ":" + site;
        String tail = ":" + iface + ":" + target + ":";
        boolean fresh = factoryType.parameterCount() > 0;
        java.lang.invoke.MutableCallSite cs = new java.lang.invoke.MutableCallSite(factoryType);
        MethodHandle note = MethodHandles.insertArguments(NOTE, 1, cs, real.getTarget(), head, tail, fresh)
                .asType(MethodType.methodType(factoryType.returnType(), factoryType.returnType()));
        cs.setTarget(MethodHandles.filterReturnValue(real.getTarget(), note));
        return cs;
    }
}
