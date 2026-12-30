package decaf.rt;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.ArrayList;
import java.util.List;
import java.util.jar.JarFile;

/** Trusted measurement driver. Run in separate JVMs with the two loader builds. */
public final class Bench {
    /** A loader for {@code try}: the loader itself is not {@code AutoCloseable}, as Knot is not. */
    private static final class Loader extends ModClassLoader implements AutoCloseable {
        Loader(String[] jars, String facts, ClassLoader parent) throws java.io.IOException {
            super(jars, facts, parent);
        }
    }

    // Realpack-r13: this fixture's loaders read an empty, headerless facts file, which is
    // spike mode; it opts in (ModClassLoader.SPIKE_FACTS_PROPERTY).
    static {
        System.setProperty("decaf.spike.facts", "1");
    }

    private static volatile int result;

    public static void main(String[] args) throws Throwable {
        String jar = args[0];
        String facts = args[1];
        List<byte[]> classes = new ArrayList<>();
        try (JarFile mod = new JarFile(jar)) {
            for (var entry : mod.stream().filter(e -> e.getName().endsWith(".class")).toList()) {
                try (var in = mod.getInputStream(entry)) { classes.add(in.readAllBytes()); }
            }
        }
        long elapsed = 0;
        int transformed = 0;
        for (int round = 0; round < 7; round++) {
            try (var loader = new Loader(new String[] {jar}, facts, Bench.class.getClassLoader())) {
                long start = System.nanoTime();
                for (byte[] bytes : classes) loader.transform(bytes);
                if (round >= 2) elapsed += System.nanoTime() - start;
                transformed = loader.transformed;
            }
        }

        try (var loader = new Loader(new String[] {args[2]}, facts, Bench.class.getClassLoader())) {
            var probe = loader.loadClass("sandboxprobe.Probe");
            System.out.printf(java.util.Locale.ROOT, "classes=%d transformed=%d ms/mod=%.3f",
                    classes.size(), transformed, elapsed / 5e6);
            measure(probe, "hot");
            measure(probe, "hotExecutor");
            System.out.println();
        }
    }

    private static void measure(Class<?> probe, String method) throws Throwable {
        var hot = MethodHandles.publicLookup().findStatic(probe, method, MethodType.methodType(int.class, int.class));
        for (int round = 0; round < 5; round++) {
            int seed = 31415926;
            long start = System.nanoTime();
            for (int i = 0; i < 12_000_000; i++) {
                seed = (int) hot.invokeExact(seed & Integer.MAX_VALUE);
            }
            result = seed;
            if (round == 4) {
                System.out.printf(java.util.Locale.ROOT, " %s_ns=%.3f result=%d", method,
                        (System.nanoTime() - start) / 12e6, result);
            }
        }
    }
}
