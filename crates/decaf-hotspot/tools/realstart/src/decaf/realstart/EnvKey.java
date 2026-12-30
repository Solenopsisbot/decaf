package decaf.realstart;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.*;

/**
 * Deterministic SHA-256 environment key covering all inputs that can influence
 * Mixin transformation output: format version, JVM build/arch/os, launch side,
 * relevant system properties, and full SHA-256 digests of every classpath, game,
 * and mod jar in canonical order.
 */
public final class EnvKey {
    public static final String FORMAT_VERSION = "DECAF_WOVEN_CACHE_V1";

    private EnvKey() {}

    public static byte[] compute(
            String jvmVmVersion,
            String jvmRuntimeVersion,
            String osName,
            String osArch,
            String launchSide,
            Map<String, String> relevantProps,
            List<Path> orderedClasspathJars,
            Path gameJar,
            List<Path> orderedModJars) throws IOException {
        MessageDigest md = sha256();
        feedString(md, "format", FORMAT_VERSION);
        feedString(md, "vm.version", jvmVmVersion);
        feedString(md, "runtime.version", jvmRuntimeVersion);
        feedString(md, "os.name", osName);
        feedString(md, "os.arch", osArch);
        feedString(md, "side", launchSide);

        TreeMap<String, String> sortedProps = new TreeMap<>(relevantProps);
        feedInt(md, sortedProps.size());
        for (Map.Entry<String, String> e : sortedProps.entrySet()) {
            feedString(md, e.getKey(), e.getValue());
        }

        feedJarList(md, "classpath", orderedClasspathJars);
        feedString(md, "gameJar.present", gameJar != null ? "1" : "0");
        if (gameJar != null) {
            feedJar(md, gameJar);
        }
        feedJarList(md, "mods", orderedModJars);
        return md.digest();
    }

    public static Map<String, String> collectSystemProperties() {
        TreeMap<String, String> out = new TreeMap<>();
        Properties props = System.getProperties();
        for (String name : props.stringPropertyNames()) {
            if (isRelevantProperty(name)) {
                out.put(name, props.getProperty(name, ""));
            }
        }
        return out;
    }

    public static boolean isRelevantProperty(String name) {
        if (name == null) return false;
        // Exclude cache/tool path properties that do not affect Mixin output
        if (name.startsWith("decaf.realstart.")) return false;
        return name.startsWith("fabric.")
                || name.startsWith("mixin.")
                || name.equals("java.version")
                || name.equals("java.vm.version");
    }

    public static List<Path> collectClasspathJars() {
        String cp = System.getProperty("java.class.path", "");
        List<Path> out = new ArrayList<>();
        for (String entry : cp.split(File.pathSeparator)) {
            if (entry.isEmpty()) continue;
            Path p = Path.of(entry).toAbsolutePath().normalize();
            if (Files.isRegularFile(p)) {
                out.add(p);
            }
        }
        return out;
    }

    public static List<Path> collectModJars(Path modsDir) throws IOException {
        if (modsDir == null || !Files.isDirectory(modsDir)) return List.of();
        List<Path> out = new ArrayList<>();
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(modsDir, "*.jar")) {
            for (Path p : ds) {
                if (Files.isRegularFile(p)) {
                    out.add(p.toAbsolutePath().normalize());
                }
            }
        }
        out.sort(Comparator.comparing(p -> p.getFileName().toString()));
        return out;
    }

    public static byte[] computeCurrentEnvironmentKey(String launchSide, Path gameDir) throws IOException {
        List<Path> cpJars = collectClasspathJars();
        String gameJarProp = System.getProperty("fabric.gameJarPath");
        Path gameJar = (gameJarProp != null && !gameJarProp.isEmpty())
                ? Path.of(gameJarProp).toAbsolutePath().normalize()
                : null;
        if (gameJar != null && !Files.isRegularFile(gameJar)) {
            throw new IOException("fabric.gameJarPath is not a regular file: " + gameJar);
        }
        Path modsDir = gameDir != null ? gameDir.resolve("mods") : Path.of("mods");
        List<Path> modJars = collectModJars(modsDir);
        return compute(
                System.getProperty("java.vm.version", ""),
                System.getProperty("java.runtime.version", ""),
                System.getProperty("os.name", ""),
                System.getProperty("os.arch", ""),
                launchSide == null ? "" : launchSide,
                collectSystemProperties(),
                cpJars,
                gameJar,
                modJars);
    }

    public static byte[] hashBytes(byte[] data) {
        return sha256().digest(data);
    }

    public static byte[] hashFile(Path p) throws IOException {
        MessageDigest md = sha256();
        byte[] buf = new byte[65536];
        try (InputStream in = Files.newInputStream(p)) {
            int n;
            while ((n = in.read(buf)) > 0) {
                md.update(buf, 0, n);
            }
        }
        return md.digest();
    }

    public static String toHex(byte[] bytes) {
        char[] hex = new char[bytes.length * 2];
        final char[] digits = "0123456789abcdef".toCharArray();
        for (int i = 0; i < bytes.length; i++) {
            int v = bytes[i] & 0xFF;
            hex[i * 2] = digits[v >>> 4];
            hex[i * 2 + 1] = digits[v & 0x0F];
        }
        return new String(hex);
    }

    private static void feedJarList(MessageDigest md, String tag, List<Path> jars) throws IOException {
        feedString(md, tag + ".count", Integer.toString(jars.size()));
        int n = jars.size();
        if (n == 0) return;
        long[] sizes = new long[n];
        byte[][] hashes = new byte[n][];
        if (n >= 4) {
            int threads = Math.min(Math.max(2, Runtime.getRuntime().availableProcessors()), 4);
            var pool = java.util.concurrent.Executors.newFixedThreadPool(threads, r -> {
                Thread t = new Thread(r, "realstart-hash");
                t.setDaemon(true);
                return t;
            });
            List<java.util.concurrent.Future<?>> futs = new ArrayList<>(n);
            java.util.concurrent.atomic.AtomicReference<IOException> err = new java.util.concurrent.atomic.AtomicReference<>();
            for (int i = 0; i < n; i++) {
                final int idx = i;
                final Path p = jars.get(i);
                futs.add(pool.submit(() -> {
                    try {
                        sizes[idx] = Files.size(p);
                        hashes[idx] = hashFile(p);
                    } catch (IOException e) {
                        err.compareAndSet(null, e);
                    }
                }));
            }
            for (var f : futs) {
                try { f.get(); } catch (Exception e) {
                    pool.shutdownNow();
                    throw new IOException("parallel jar hash interrupted", e);
                }
            }
            pool.shutdown();
            if (err.get() != null) throw err.get();
        } else {
            for (int i = 0; i < n; i++) {
                sizes[i] = Files.size(jars.get(i));
                hashes[i] = hashFile(jars.get(i));
            }
        }
        for (int i = 0; i < n; i++) {
            feedString(md, "jar.name", jars.get(i).getFileName().toString());
            feedLong(md, sizes[i]);
            md.update(hashes[i]);
        }
    }

    private static void feedJar(MessageDigest md, Path p) throws IOException {
        feedString(md, "jar.name", p.getFileName().toString());
        long size = Files.size(p);
        feedLong(md, size);
        md.update(hashFile(p));
    }

    private static void feedString(MessageDigest md, String k, String v) {
        byte[] kb = (k == null ? "" : k).getBytes(StandardCharsets.UTF_8);
        byte[] vb = (v == null ? "" : v).getBytes(StandardCharsets.UTF_8);
        feedInt(md, kb.length);
        md.update(kb);
        feedInt(md, vb.length);
        md.update(vb);
    }

    private static void feedInt(MessageDigest md, int v) {
        md.update((byte) (v >>> 24));
        md.update((byte) (v >>> 16));
        md.update((byte) (v >>> 8));
        md.update((byte) v);
    }

    private static void feedLong(MessageDigest md, long v) {
        feedInt(md, (int) (v >>> 32));
        feedInt(md, (int) v);
    }

    static MessageDigest sha256() {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException("SHA-256 unavailable", e);
        }
    }
}
