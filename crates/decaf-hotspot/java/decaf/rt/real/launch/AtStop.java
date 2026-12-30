package decaf.rt.real.launch;

import java.io.BufferedWriter;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.CodeSource;
import java.security.MessageDigest;
import java.security.ProtectionDomain;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

/** What Rust reads of the launch once the stop has the main thread (docs/hotspot/real-startup.md). */
public final class AtStop {
    private AtStop() {}

    /**
     * Every registry of the game, read from the registry objects themselves: the root's name, then
     * for each its name, size, the SHA-256 of its keys in the registry's own order (its iteration,
     * which is by raw id) and of the same keys sorted, each key followed by a newline. With
     * {@code keys}, every key also goes to that file.
     */
    public static String[] registries(ClassLoader game, String keys) throws Exception {
        Class<?> registry = Class.forName("net.minecraft.core.Registry", false, game);
        Method getKey = registry.getMethod("getKey", Object.class);
        Object root = Class.forName("net.minecraft.core.registries.BuiltInRegistries", false, game)
                .getField("REGISTRY").get(null);
        List<String> rows = new ArrayList<>();
        try (BufferedWriter out = keys == null ? null : Files.newBufferedWriter(Path.of(keys))) {
            rows.add(row("ROOT", root, getKey, out));
            for (Object one : (Iterable<?>) root) {
                rows.add(row(String.valueOf(getKey.invoke(root, one)), one, getKey, out));
            }
        }
        return rows.toArray(new String[0]);
    }

    private static String row(String name, Object registry, Method getKey, BufferedWriter out) throws Exception {
        List<String> found = new ArrayList<>();
        for (Object value : (Iterable<?>) registry) found.add(String.valueOf(getKey.invoke(registry, value)));
        if (out != null) {
            for (int i = 0; i < found.size(); i++) out.write("all\t" + name + "\t" + i + "\t" + found.get(i) + "\n");
        }
        String ordered = digest(found);
        found.sort(null);
        return name + "\t" + found.size() + "\t" + ordered + "\t" + digest(found);
    }

    private static String digest(List<String> keys) throws Exception {
        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        for (String key : keys) sha.update((key + "\n").getBytes(StandardCharsets.UTF_8));
        return HexFormat.of().formatHex(sha.digest());
    }

    /**
     * How many of {@code loaded} come from where, by defining loader and code source. A class Knot
     * defined from the game's jar is {@code game}, from {@code libraries/} {@code libraries}, any
     * other of its classes {@code mods}. Hidden classes and proxies have rows of their own.
     */
    public static String[] classes(Class<?>[] loaded) {
        Map<String, Integer> counts = new TreeMap<>();
        for (Class<?> c : loaded) counts.merge(source(c), 1, Integer::sum);
        List<String> rows = new ArrayList<>();
        counts.forEach((name, count) -> rows.add(name + "\t" + count));
        return rows.toArray(new String[0]);
    }

    private static String source(Class<?> c) {
        if (c.isArray()) return "arrays";
        if (c.getName().startsWith("decaf.rt.real.")) return "decaf";
        if (c.isHidden()) return "hidden";
        if (java.lang.reflect.Proxy.isProxyClass(c)) return "proxies";
        ClassLoader loader = c.getClassLoader();
        if (loader == null || loader == ClassLoader.getPlatformClassLoader()) return "jdk";
        if (loader == ClassLoader.getSystemClassLoader()) return "loader";
        ProtectionDomain domain = c.getProtectionDomain();
        CodeSource code = domain == null ? null : domain.getCodeSource();
        String place = code == null || code.getLocation() == null ? "" : code.getLocation().getPath();
        if (place.contains("/.fabric/processedMods/") || place.contains("/mods/")) return "mods";
        if (place.contains("/versions/") || place.contains("/.fabric/remappedJars/")) return "game";
        if (place.contains("/libraries/")) return "libraries";
        return place.isEmpty() ? "generated" : "other";
    }

    /** Which of the classes {@code names} are among {@code loaded}, whoever defined them. */
    public static String[] loaded(Class<?>[] loaded, String[] names) {
        java.util.Set<String> wanted = java.util.Set.of(names);
        List<String> rows = new ArrayList<>();
        for (Class<?> c : loaded) if (wanted.contains(c.getName())) rows.add(c.getName());
        return rows.toArray(new String[0]);
    }

    /** The live threads: name, whether it is a daemon, state. */
    public static String[] threads() {
        List<String> rows = new ArrayList<>();
        for (Thread one : Thread.getAllStackTraces().keySet()) {
            rows.add(one.getName().replaceAll("[\\t\\n]", " ") + "\t" + one.isDaemon() + "\t" + one.getState());
        }
        rows.sort(null);
        return rows.toArray(new String[0]);
    }

    /** What any other thread now reads of this one: its name and stack, without this class's own frames. */
    public static String[] stack() {
        List<String> rows = new ArrayList<>();
        rows.add(Thread.currentThread().getName());
        for (StackTraceElement frame : Thread.currentThread().getStackTrace()) {
            if (!frame.getClassName().equals(AtStop.class.getName()) && !frame.getClassName().equals("java.lang.Thread")) {
                rows.add(frame.toString());
            }
        }
        return rows.toArray(new String[0]);
    }
}
