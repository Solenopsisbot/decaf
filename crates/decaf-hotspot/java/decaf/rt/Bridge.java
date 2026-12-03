package decaf.rt;

import java.util.IdentityHashMap;

/**
 * The one door between shim classes and Decaf's Rust host.
 *
 * <p>Every generated shim method body boxes its arguments through {@link #arg}, calls
 * {@link #call} (a {@code native} bound with RegisterNatives to the Rust adapter, which
 * calls {@code StdHost}), and unboxes the answer. Objects keep their identity across the
 * boundary through one identity table here: Java hands out the ids, Rust keeps the value
 * each id stands for.
 */
public final class Bridge {
    private Bridge() {}

    // ---- natives (crates/decaf-hotspot/src/bridge.rs) -------------------------------

    /** A shim method or constructor: {@code member} indexes the facts file's M/F lines. */
    public static native Object call(int member, Object receiver, Object[] args);

    /** A call to an interface method no facts line names (a library interface's $$Impl). */
    public static native Object callNamed(String owner, String name, String desc, Object receiver,
            Object[] args);

    /** A shim static field read ({@code getstatic} rewritten to an accessor). */
    public static native Object getStatic(int member);

    /** A shim instance field read. */
    public static native Object getField(int member, Object receiver);

    /** Count an exact-translation refusal in Rust and return the exception to throw. */
    public static native RuntimeException refuse(String what);

    /** Bind the same member kind and descriptor under a mod instruction's symbolic owner. */
    public static native int alias(int declaration, String owner);

    public static native RuntimeException refuseConstructor(int member, String externalSuperclass);

    /** Crossing benchmarks: an empty native, and one that reads a long and returns one. */
    public static native void nop();

    public static native long hot(long x);

    // ---- identity table ---------------------------------------------------------------------

    private static final IdentityHashMap<Object, H> IDS = new IdentityHashMap<>();
    private static Object[] objects = new Object[1024];
    private static long next = 1;

    /** The handle for {@code o}, minting one on first sight. */
    static H handle(Object o) {
        H h = IDS.get(o);
        if (h != null) {
            return h;
        }
        long id = next++;
        if (id >= objects.length) {
            objects = java.util.Arrays.copyOf(objects, objects.length * 2);
        }
        objects[(int) id] = o;
        String enumName = (o instanceof Enum<?> e) ? e.name() : null;
        String classLit = (o instanceof Class<?> c) ? c.getName().replace('.', '/') : null;
        h = new H(id, o.getClass().getName().replace('.', '/'), enumName, Lambdas.keyOf(o), classLit);
        IDS.put(o, h);
        return h;
    }

    /** Called by Rust for an object it allocated for a host value: returns its id. */
    public static long adopt(Object o) {
        return handle(o).id;
    }

    /** Called by Rust: the object an id names. */
    public static Object object(long id) {
        return objects[(int) id];
    }

    /** One argument as it crosses: Strings and boxes as themselves, everything else by id. */
    public static Object arg(Object o) {
        if (o == null || o instanceof String || o instanceof Number || o instanceof Boolean
                || o instanceof Character) {
            if (o instanceof Number && !(o instanceof Integer || o instanceof Long
                    || o instanceof Float || o instanceof Double || o instanceof Short
                    || o instanceof Byte)) {
                return handle(o); // a jar's own Number subclass is an object, not a box
            }
            return o;
        }
        // An array crosses as a handle, as the interpreter hands one to the host: the host
        // never reads a jar array's elements.
        return handle(o);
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
