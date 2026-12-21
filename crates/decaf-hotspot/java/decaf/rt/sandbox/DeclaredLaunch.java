package decaf.rt.sandbox;

/**
 * w1220 P5 stage 1.1: the launch inputs of a declared Fabric launch, read from the running JVM
 * (docs/hotspot/README.md, "Declared launch"). The standalone launcher calls {@link #snapshot()}
 * through JNI right after it creates the JVM, before the real Fabric Loader selects any mod,
 * records the answer in the report and the rewrite cache key, and calls it again before and after
 * opening (Mixin selection): any difference refuses the launch.
 *
 * <p>Evidence only. It runs no mod code, changes no property and is never on a mod's path.
 */
final class DeclaredLaunch {
    private DeclaredLaunch() {}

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
}
