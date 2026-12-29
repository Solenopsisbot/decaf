package decaf.rt;

import java.lang.invoke.CallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Supplier;

/** Registers objects as a mod does whose code keeps none of them ({@code registry_pin_tests.rs}). */
public final class RegistryPins {
    static final int PLAIN = 0, LAMBDA = 1, ARRAY = 2, TEXT = 3, KINDS = 4;

    /** Every registered object, weakly: only the bridge may keep one. */
    private static final List<WeakReference<Object>> MADE = new ArrayList<>();
    private static MethodHandle supplier;
    private static volatile Object sink;

    private static Object get(int[] box) {
        return box[0];
    }

    /** A new object. The lambda is linked as the loader's rewrite links a mod's. */
    private static Object make(int kind) throws Throwable {
        int serial = MADE.size();
        return switch (kind) {
            case PLAIN -> new Object();
            case LAMBDA -> {
                if (supplier == null) {
                    MethodHandles.Lookup lookup = MethodHandles.lookup();
                    MethodType body = MethodType.methodType(Object.class);
                    CallSite site = (CallSite) Lambdas.metafactory(lookup, "get",
                            MethodType.methodType(Supplier.class, int[].class), body,
                            lookup.findStatic(RegistryPins.class, "get",
                                    MethodType.methodType(Object.class, int[].class)),
                            body, "", "decaf/rt/RegistryPins#make", 0, "meta");
                    supplier = site.dynamicInvoker();
                }
                yield (Supplier<?>) supplier.invokeExact(new int[] {serial});
            }
            case ARRAY -> new int[] {serial};
            // Equal to each other, and each its own object.
            case TEXT -> new String("twin");
            default -> throw new IllegalArgumentException();
        };
    }

    /**
     * Register one new object with {@code route}, by the boxed or the lane entry point. It is
     * operand {@code slot}; {@code first} and {@code other} are the two others, in order.
     *
     * @return its number, for {@link #is} and {@link #collected}
     */
    static int register(int route, boolean lanes, Object receiver, Object first, Object other,
            int slot, int kind, int times) throws Throwable {
        Object value = make(kind);
        Object[] args = slot == 2 ? new Object[] {first, other, value} : new Object[] {first, value, other};
        MADE.add(new WeakReference<>(value));
        for (int i = 0; i < times; i++) {
            Object answer = lanes
                    ? Bridge.object3(route, receiver == null ? 0 : Bridge.linkHandle(receiver),
                            Bridge.linkHandle(args[0]), Bridge.linkHandle(args[1]), Bridge.linkHandle(args[2]))
                    : Bridge.call(route, receiver, args);
            if (answer == null) throw new AssertionError("no answer");
        }
        Reference.reachabilityFence(args);
        Reference.reachabilityFence(receiver);
        return MADE.size() - 1;
    }

    /** The number of the newest object, also when its registration threw. */
    static int last() {
        return MADE.size() - 1;
    }

    /** Number an object the test made, holding it weakly. */
    static int remember(Object object) {
        MADE.add(new WeakReference<>(object));
        return MADE.size() - 1;
    }

    static boolean is(int number, Object object) {
        return object != null && MADE.get(number).refersTo(object);
    }

    static boolean collected(int number) {
        return MADE.get(number).refersTo(null);
    }

    /** Collect until an object made after every registered one is gone, and then once more. */
    static void collect() {
        WeakReference<Object> canary = new WeakReference<>(new Object());
        for (int round = 0; !canary.refersTo(null); round++) {
            if (round == 100) throw new AssertionError("the canary was never collected");
            System.gc();
            for (int i = 0; i < 1000; i++) sink = new byte[4096];
        }
        System.gc();
    }
}
