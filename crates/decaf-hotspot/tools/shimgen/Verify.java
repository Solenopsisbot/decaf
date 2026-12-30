package decaf.rt;

import java.lang.management.ManagementFactory;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.*;
import java.util.*;
import java.util.jar.JarFile;

/** Load without initialization, force verification and resolve field and method descriptors. */
public final class Verify {
    private static final class Loader extends URLClassLoader {
        int defined;
        Loader(Path shim) throws Exception { super(new URL[]{shim.toUri().toURL()}, Verify.class.getClassLoader()); }
        @Override protected Class<?> findClass(String name) throws ClassNotFoundException {
            var c = super.findClass(name);
            defined++;
            return c;
        }
    }

    static List<String> names(Path jar) throws Exception {
        try (var f = new JarFile(jar.toFile(), false, JarFile.OPEN_READ, Runtime.version())) {
            return f.versionedStream().map(e -> e.getName()).filter(n -> n.endsWith(".class")
                    && !n.startsWith("META-INF/") && !n.equals("module-info.class"))
                    .map(n -> n.substring(0, n.length()-6).replace('/', '.')).sorted().toList();
        }
    }

    static int link(String label, Collection<String> names, ClassLoader loader) {
        int failed = 0;
        for (String name : names) {
            try {
                var c = Class.forName(name, false, loader);
                c.getDeclaredConstructors();
                c.getDeclaredFields();
                c.getDeclaredMethods();
            } catch (ClassNotFoundException | LinkageError | TypeNotPresentException e) {
                failed++;
                System.out.println("ERROR\t" + label + "\t" + name + "\t" + e.getClass().getSimpleName()
                        + "\t" + String.valueOf(e.getMessage()).replace('\n', ' '));
            }
        }
        System.out.printf("LINK\t%s\t%d\t%d%n", label, names.size(), failed);
        return failed;
    }

    static long metaspace() {
        return ManagementFactory.getMemoryPoolMXBeans().stream().filter(b -> b.getName().equals("Metaspace"))
                .findFirst().orElseThrow().getUsage().getUsed();
    }

    public static void main(String[] args) throws Exception {
        Path out = Path.of(args[1]);
        Path shim = out.resolve("shims.jar");
        try (var loader = new Loader(shim)) {
            if (args[0].equals("enums")) {
                int enums = 0, constants = 0;
                Map<String,List<String>> expected = new TreeMap<>();
                try (var rows = Files.lines(out.resolve("facts.txt"))) {
                    rows.filter(r -> r.startsWith("C ") || r.startsWith("E ")).forEach(r -> {
                        String[] p = r.split(" ");
                        if (p[0].equals("C") && p[3].equals("java/lang/Enum")) expected.put(p[2], new ArrayList<>());
                        if (p[0].equals("E")) expected.get(p[1]).add(p[2]);
                    });
                }
                for (var entry : expected.entrySet()) {
                    Class<?> k = Class.forName(entry.getKey().replace('/', '.'), true, loader);
                    Object[] values = k.getEnumConstants();
                    if (values.length != entry.getValue().size()) throw new AssertionError(k);
                    for (int i = 0; i < values.length; i++) {
                        Enum<?> v = (Enum<?>) values[i];
                        if (!v.name().equals(entry.getValue().get(i)) || v.ordinal() != i || v.getDeclaringClass() != k)
                            throw new AssertionError(k + " ordinal " + i);
                    }
                    enums++;
                    constants += values.length;
                }
                System.out.printf("ENUMS\t%d\t%d%n", enums, constants);
            } else if (args[0].equals("corpus")) {
                // Each row names one mod followed by its extracted JiJ class path.
                var api = new HashSet<String>();
                names(shim).forEach(n -> api.add(n.replace('.', '/')));
                for (String line : Files.readAllLines(Path.of(args[2]))) {
                    var jars = line.split("\t");
                    var mod = new ModClassLoader(jars, out.resolve("facts.txt").toString(), loader);
                    try (java.io.Closeable closing = mod::close) {
                        var classes = new TreeSet<String>();
                        for (String file : jars) classes.addAll(names(Path.of(file)));
                        String label = Path.of(jars[0]).getFileName().toString();
                        link(label, classes, mod);
                        var missing = new LinkRefs(mod, api).missing(classes);
                        for (String target : missing) System.out.println("MISSING\t" + label + "\t" + target);
                        System.out.println("REFS\t" + label + "\t" + missing.size());
                    }
                }
            } else {
                // Enumerate the same index before either sample. Measure only API and dependencies touched.
                var all = names(shim);
                long before = metaspace();
                var selected = args[0].equals("eager") ? all : List.of(args[2]);
                int failed = link(args[0], selected, loader);
                long after = metaspace();
                System.out.printf("MEM\t%s\t%d\t%d\t%d\t%d\t%d%n",
                        args[0], Files.size(shim), all.size(), loader.defined, before, after);
                if (args[0].equals("eager") && loader.defined != all.size())
                    throw new AssertionError("eager verifier did not define the complete shim jar");
                if (failed != 0) System.exit(1);
            }
        }
    }
}
