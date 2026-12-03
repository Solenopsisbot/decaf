package decaf.rt;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.ArrayList;
import java.util.jar.JarFile;

/** Measures a single eager transform pass in a fresh JVM, with a fresh mod loader. */
public final class CacheBench {
    public static void main(String[] args) throws Throwable {
        var input = new ArrayList<byte[]>();
        try (var jar = new JarFile(args[0])) {
            for (var entry : jar.stream().filter(e -> e.getName().endsWith(".class")).toList()) {
                try (var stream = jar.getInputStream(entry)) { input.add(stream.readAllBytes()); }
            }
        }
        try (var loader = new ModClassLoader(new String[] {args[0]}, args[1], CacheBench.class.getClassLoader())) {
            long start = System.nanoTime();
            for (var bytes : input) loader.transform(bytes);
            System.out.printf(java.util.Locale.ROOT, "classes=%d hits=%d rewritten=%d ms/mod=%.3f%n",
                    input.size(), loader.cacheHits, loader.transformed, (System.nanoTime() - start) / 1e6);
        }

        if (args.length < 3) return;
        try (var loader = new ModClassLoader(new String[] {args[2]}, args[1], CacheBench.class.getClassLoader())) {
            var probe = loader.loadClass("sandboxprobe.Probe");
            for (String name : new String[] {"hot", "hotExecutor", "hotExecutorInterface"}) {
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
