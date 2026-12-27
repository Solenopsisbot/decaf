package demo;

import java.util.*;

/**
 * #603 F3/F4: a counted call on the shared pure-JDK allow-list
 * (`src/pure_jdk.rs`) cannot mutate what it cannot reach, so it must not taint
 * every static collection. Each row builds a static map AFTER any other opaque
 * call, so only the allow-listed call could have tainted it.
 */
public final class Probe {
    public static Map<String, String> statics;

    private static void fillStatics() {
        statics = new HashMap<>();
        statics.put("k", "v");
    }

    private static ArrayList<String> list() {
        ArrayList<String> values = new ArrayList<>();
        values.add("x");
        return values;
    }

    /** clientsort's `Math.clamp(FFF)F`: pure float arithmetic. */
    public static String clampKeepsStatics() {
        fillStatics();
        float clamped = Math.clamp(2.5f, 0f, 1f);
        return "" + statics.size();
    }

    /** `Math.clamp(JII)I`, then the `Map#values` read clientsort was refused at. */
    public static String clampLongKeepsStaticValues() {
        fillStatics();
        int clamped = Math.clamp(7L, 1, 5);
        return statics.values().iterator().next();
    }

    /** entityculling's `CullThread` setup: the setter is one `putfield`. */
    public static String handlerKeepsStatics() {
        Thread thread = new Thread(() -> {}, "worker");
        fillStatics();
        thread.setDaemon(true);
        thread.setUncaughtExceptionHandler((t, e) -> {});
        return "" + statics.size();
    }

    public static final class Worker extends Thread {
        public Worker() { super("worker"); }
    }

    /** A jar subclass of `Thread` is not on the list, even without an override. */
    public static String subclassHandlerStaysOpaque() {
        Thread thread = new Worker();
        fillStatics();
        thread.setUncaughtExceptionHandler((t, e) -> {});
        return "" + statics.size();
    }

    /**
     * The setter stores its handler in the thread. A later opaque `start()`
     * runs code that reaches it (the handler runs when the body throws), so the
     * stored edge must keep the handler's captured list reachable.
     */
    public static String startedThreadReachesItsHandler() throws InterruptedException {
        ArrayList<String> captured = list();
        Thread thread = new Thread(() -> { throw new IllegalStateException("body"); }, "worker");
        thread.setUncaughtExceptionHandler((t, e) -> captured.clear());
        thread.start();
        thread.join();
        return "" + captured.size();
    }

    public static void main(String[] names) throws Exception {
        for (String name : names) System.out.println(name + "=" + Probe.class.getMethod(name).invoke(null));
    }
}
