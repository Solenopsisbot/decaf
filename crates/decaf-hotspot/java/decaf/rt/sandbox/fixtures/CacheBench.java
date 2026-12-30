package decaf.rt;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.net.URI;
import java.net.URL;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.jar.JarFile;

/** Measures a single eager transform pass in a fresh JVM, with a fresh mod loader. */
public final class CacheBench {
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

    public static void main(String[] args) throws Throwable {
        var input = new ArrayList<byte[]>();
        var names = new ArrayList<URL>();
        String root = "jar:" + Path.of(args[0]).toUri() + "!/";
        try (var jar = new JarFile(args[0])) {
            for (var entry : jar.stream().filter(e -> e.getName().endsWith(".class")).toList()) {
                try (var stream = jar.getInputStream(entry)) { input.add(stream.readAllBytes()); }
                names.add(URI.create(root + entry.getName()).toURL());
            }
        }
        // Arguments: jar, facts, then optionally a probe jar and a number of loader rounds.
        int rounds = args.length < 4 ? 1 : Integer.parseInt(args[3]);
        for (int round = 0; round < rounds; round++) {
            long start = System.nanoTime();
            int hits;
            int rewritten;
            long loop;
            // The loader's construction (facts, logging, fingerprints) is reported on its own.
            try (var loader = new Loader(new String[] {args[0]}, args[1], CacheBench.class.getClassLoader())) {
                long built = System.nanoTime();
                // The same keyed lookup the loader's own findClass makes.
                for (int i = 0; i < input.size(); i++) loader.transform(input.get(i), names.get(i));
                loop = System.nanoTime() - built;
                hits = loader.cacheHits;
                rewritten = loader.transformed;
            }
            System.out.printf(java.util.Locale.ROOT, "classes=%d hits=%d rewritten=%d ms/mod=%.3f loader_ms=%.3f%n",
                    input.size(), hits, rewritten, loop / 1e6, (System.nanoTime() - start - loop) / 1e6);
        }

        if (args.length < 3 || args[2].isEmpty()) return;
        try (var loader = new Loader(new String[] {args[2]}, args[1], CacheBench.class.getClassLoader())) {
            var probe = loader.loadClass("sandboxprobe.Probe");
            for (String name : new String[] {"hot", "hotExecutor", "hotExecutorInterface", "hotExecutorMega",
                    "hotField", "hotMethod"}) {
                var method = MethodHandles.publicLookup().findStatic(probe, name, MethodType.methodType(int.class, int.class));
                int answer = 0;
                for (int round = 0; round < 5; round++) {
                    long start = System.nanoTime();
                    int seed = 31415926;
                    for (int i = 0; i < 12_000_000; i++) seed = (int) method.invokeExact(seed & Integer.MAX_VALUE);
                    if (round == 4) {
                        answer = seed;
                        System.out.printf(java.util.Locale.ROOT, "%s_ns=%.3f result=%d%n",
                                name, (System.nanoTime() - start) / 12e6, answer);
                    }
                }
                if (answer != 554202021) throw new AssertionError(name + ": " + answer);
            }
        }
    }
}
