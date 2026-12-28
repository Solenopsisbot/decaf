package decaf.rt.sandbox;

/**
 * w1220 P5 stage 1.1: the launch inputs of a declared Fabric launch, read from the running JVM
 * (docs/hotspot/README.md, "Declared launch"). The standalone launcher calls {@link #snapshot()}
 * through JNI right after it creates the JVM, before the real Fabric Loader selects any mod,
 * records the answer in the report and the rewrite cache key, and calls it again before and after
 * opening (Mixin selection): any difference refuses the launch.
 *
 * <p>{@link #snapshot()} is evidence only: it runs no mod code and changes no property. The
 * answers a mod gets from here are {@link #heap()} and {@link #encodings()}.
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

    /**
     * What {@code System.getProperty} answers for the console's encodings on a declared server, or
     * none on any other launch, where they stay counted. The declared launch runs on Linux, records
     * both with the locale's encoding, and refuses when one changes. JDK 25 on Linux gives each the
     * locale's codeset when its descriptor is a terminal and {@code native.encoding}, the same
     * codeset, when it is not. So where the reference launch writes cannot change the answer. A
     * JVM option that sets one shows as a difference from {@code native.encoding}: counted.
     */
    static java.util.Map<String, String> encodings() {
        if (declaredHeap == -1) return java.util.Map.of();
        String locale = System.getProperty("native.encoding");
        var out = new java.util.HashMap<String, String>();
        for (String name : new String[] {"stdout.encoding", "stderr.encoding"}) {
            if (locale != null && locale.equals(System.getProperty(name))) out.put(name, locale);
        }
        return out;
    }

    /** The system properties a declared launch records, in report order. */
    private static final String[] PROPERTIES = {
        "java.vm.name", "java.vm.vendor", "java.vm.version",
        "java.runtime.version", "java.version", "java.specification.version", "java.home",
        "os.name", "os.arch", "os.version",
        "file.encoding", "native.encoding", "sun.jnu.encoding", "stdout.encoding", "stderr.encoding",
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
