package decaf.rt.sandbox;

/**
 * w1220 P5 stage 1.1: the launch inputs of a declared Fabric launch, read from the running JVM
 * (docs/hotspot/README.md, "Declared launch"). The standalone launcher calls {@link #snapshot()}
 * through JNI right after it creates the JVM, before the real Fabric Loader selects any mod,
 * records the answer in the report and the rewrite cache key, and calls it again before and after
 * opening (Mixin selection): any difference refuses the launch.
 *
 * <p>{@link #snapshot()} is evidence only: it runs no mod code and changes no property. The one
 * answer a mod gets from here is {@link #heap()}.
 */
final class DeclaredLaunch {
    private DeclaredLaunch() {}

    /** The recorded {@code runtime:maxMemory} of a declared launch, or -1 on any other. */
    private static volatile long declaredHeap = -1;

    /**
     * The launcher, through JNI, once it checked that every input still equals the recorded one
     * ({@code loader/run.rs}, {@code verify_tmpdir}): before Mixin selection, so before any mod code.
     */
    private static void declareHeap(long recorded) {
        declaredHeap = recorded;
    }

    /**
     * M1: what {@code Runtime.maxMemory()} answers a mod on a declared launch, or -1 when the call
     * must stay counted. The reference is real Fabric in a JVM with this JVM's build and options, so
     * this JVM's own answer is that launch's, as long as it is still the value the report and the
     * cache key carry (a collector may resize its survivor spaces, which this query subtracts).
     */
    static long heap() {
        long now = Runtime.getRuntime().maxMemory();
        return now == declaredHeap ? now : -1;
    }

    /** The system properties a declared launch records, in report order. */
    private static final String[] PROPERTIES = {
        "java.vm.name", "java.vm.vendor", "java.vm.version",
        "java.runtime.version", "java.version", "java.specification.version", "java.home",
        "os.name", "os.arch", "os.version",
        "file.encoding", "native.encoding", "sun.jnu.encoding",
        "file.separator", "path.separator", "line.separator",
        "java.io.tmpdir", "io.netty.tmpdir", "io.netty.native.workdir",
        "user.dir", "user.home",
    };

    /** What a declared client records too: the properties that choose Netty's queue class. */
    private static final String[] NETTY_PROPERTIES = {
        "sun.misc.unsafe.memory.access", "io.netty.noUnsafe", "io.netty.tryUnsafe",
        "org.jboss.netty.tryUnsafe",
    };

    /** The environment variables a declared launch records (each absent on a declared launch). */
    private static final String[] ENVIRONMENT = {
        "TMPDIR", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS",
    };

    /**
     * Name/value pairs, flattened: {@code property:<name>}, {@code env:<name>} and the two runtime
     * self-queries {@code runtime:maxMemory} and {@code runtime:availableProcessors}. A value is
     * {@code null} when the property or variable is absent, so absence and the empty string stay
     * distinct.
     */
    private static String[] snapshot() {
        String[] out = new String[2 * (PROPERTIES.length + ENVIRONMENT.length + 2)];
        int i = 0;
        for (String name : PROPERTIES) {
            out[i++] = "property:" + name;
            out[i++] = System.getProperty(name);
        }
        for (String name : ENVIRONMENT) {
            out[i++] = "env:" + name;
            out[i++] = System.getenv(name);
        }
        Runtime runtime = Runtime.getRuntime();
        out[i++] = "runtime:maxMemory";
        out[i++] = Long.toString(runtime.maxMemory());
        out[i++] = "runtime:availableProcessors";
        out[i++] = Integer.toString(runtime.availableProcessors());
        return out;
    }

    /** {@link #snapshot()} followed by {@link #NETTY_PROPERTIES}, for an explicitly declared client. */
    private static String[] clientSnapshot() {
        String[] common = snapshot();
        String[] out = java.util.Arrays.copyOf(common, common.length + 2 * NETTY_PROPERTIES.length);
        int i = common.length;
        for (String name : NETTY_PROPERTIES) {
            out[i++] = "property:" + name;
            out[i++] = System.getProperty(name);
        }
        return out;
    }
}
