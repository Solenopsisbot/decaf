package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.ByteArrayInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.net.URI;
import java.net.URL;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.FileTime;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.jar.JarFile;
import java.util.zip.ZipEntry;
import java.util.zip.CRC32;
import java.util.zip.CheckedOutputStream;

/** One persistent file per source jar and ordered resolution context. */
public final class RewriteCache {
    private static final String JDK = System.getProperty("java.vendor") + "\n" +
            System.getProperty("java.runtime.version") + "\n" + System.getProperty("java.vm.version");
    private static final int MAX_CLASSES = 100_000;
    private static final int MAX_CLASS_BYTES = 16 * 1024 * 1024;
    private static final long MAX_FILE_BYTES = 64L * 1024 * 1024;
    private static final long MAX_CACHE_BYTES = 512L * 1024 * 1024;
    private static final long PART_LIFETIME_MS = 60 * 60 * 1000;
    private static final byte[] UNCHANGED = new byte[0];
    private static final Set<JarCache> DIRTY = ConcurrentHashMap.newKeySet();

    private static final Map<Path, String> ARTIFACTS = new ConcurrentHashMap<>();
    /** Trusted parent jars, by source text: one fingerprint per JVM, not per class. */
    private static final Map<String, Optional<String>> PARENT_JARS = new ConcurrentHashMap<>();

    private static final class Transformer {
        static final String DIGEST = transformerDigest();
    }

    private static String transformerDigest() {
        try {
            Class<?> fields = Class.forName("decaf.rt.ShimFields", false, ModClassLoader.class.getClassLoader());
            var digest = new StringBuilder();
            for (Class<?> type : new Class<?>[] { ModClassLoader.class, fields, decaf.rt.Lambdas.class,
                    RewriteCache.class, Rewrite.class, Audited.class, Policy.class, Policy.Action.class,
                    Boundary.class, ClassInputs.class }) {
                String artifact = artifact(type);
                if (artifact.isEmpty()) return "";
                digest.append(artifact);
            }
            return hash(digest.toString());
        } catch (ClassNotFoundException unavailable) {
            return "";
        }
    }

    private static String artifact(Class<?> type) {
        try {
            Path path = Path.of(type.getProtectionDomain().getCodeSource().getLocation().toURI());
            return ARTIFACTS.computeIfAbsent(path, key -> {
                try {
                    return artifactDigest(key);
                } catch (IOException e) {
                    throw new UncheckedIOException(e);
                }
            });
        } catch (Exception unavailable) {
            return "";
        }
    }

    private static final class Shutdown {
        static {
            Runtime.getRuntime().addShutdownHook(new Thread(
                    () -> DIRTY.forEach(JarCache::flush), "decaf-rewrite-cache"));
        }
        static void register() {}
    }

    private final Map<Path, JarCache> jars = new LinkedHashMap<>();
    private final Map<String, JarCache> resolved = new HashMap<>();
    /** Class entries of the loader's own jars: entry name without {@code .class}. */
    private final Map<String, JarCache> localClasses = new HashMap<>();
    private final ClassInputs inputs;

    public RewriteCache(ClassInputs inputs, Path facts, URL[] sources, Class<?> loaderType) {
        this.inputs = inputs;
        String root = System.getProperty("decaf.rewrite.cache");
        if (root != null && (root.isBlank() || root.equals("off")) || sources.length == 0) return;
        String transformer = Transformer.DIGEST;
        String loader = artifact(loaderType);
        if (transformer.isEmpty() || loader.isEmpty()) return;
        try {
            Path directory = root == null
                    ? Path.of(System.getProperty("user.home"), ".cache", "decaf", "hotspot", "rewrites")
                    : Path.of(root);
            var pack = new StringBuilder();
            var fingerprints = new LinkedHashMap<Path, String>();
            for (URL source : sources) {
                if (!source.getProtocol().equals("file")) return;
                Path path = Path.of(source.toURI()).toAbsolutePath().normalize();
                if (!Files.isRegularFile(path)) return;
                String fingerprint = jarDigest(path);
                if (fingerprint == null) return;
                fingerprints.put(path, fingerprint);
                pack.append('\n').append(fingerprint);
                for (String entry : classEntries(path)) localClasses.putIfAbsent(entry, null);
            }
            var factsHash = ClassInputs.digest(Files.readAllBytes(facts));
            var version = JDK + "\n" + transformer + "\n" + loader + "\n" +
                    loaderType.getName() + "\n" + factsHash + pack;
            inputs.localJars(this);
            for (var source : fingerprints.entrySet()) {
                String key = hash(version + "\n" + source.getValue());
                var cache = new JarCache(directory.resolve(key + ".jarcache"), inputs, source.getValue());
                jars.put(source.getKey(), cache);
                localClasses.replaceAll((entry, known) -> known == null ? cache : known);
            }
        } catch (Exception unavailable) {
            jars.clear();
        }
    }

    /**
     * Cache key: the jar source, then the entry name. A cache file belongs to one fingerprinted jar.
     * A resource outside every local jar, such as a classpath directory, names only itself:
     * nothing resolves that source, so the class is rewritten and never cached.
     */
    public static String key(URL resource, byte[] bytes) {
        if (resource == null) return "\n" + ClassInputs.digest(bytes);
        String entry = entryName(resource);
        return entry == null ? resource.toExternalForm() + "\n" : jarSource(resource) + "\n" + entry;
    }

    public JarCache forClass(String key) {
        if (jars.isEmpty()) return null;
        int split = key.indexOf('\n');
        // Callers without a resource, such as the benchmark, use the first jar.
        return split == 0 ? jars.values().iterator().next() : forSource(key.substring(0, split));
    }

    private JarCache forSource(String source) {
        if (resolved.containsKey(source)) return resolved.get(source);
        JarCache cache = null;
        try {
            cache = jars.get(Path.of(URI.create(source)).toAbsolutePath().normalize());
        } catch (Exception notAFile) {
            // A resource outside the loader's own jars is never cached.
        }
        resolved.put(source, cache);
        return cache;
    }

    /** The fingerprint of the local jar holding {@code owner}, an internal name; null for anything else. */
    String localFingerprint(String owner) {
        JarCache cache = localClasses.get(owner);
        return cache == null ? null : cache.fingerprint;
    }

    /** The fingerprint of a class in a parent jar: the jar's CRC32 and size; null for anything else. */
    static String parentFingerprint(URL resource) {
        if (!resource.getProtocol().equals("jar")) return null;
        return PARENT_JARS.computeIfAbsent(jarSource(resource), source -> {
            try {
                Path path = Path.of(URI.create(source)).toAbsolutePath().normalize();
                if (!Files.isRegularFile(path)) return Optional.empty();
                var checksum = new CRC32();
                checksum.update(Files.readAllBytes(path));
                return Optional.of("jar:" + Long.toHexString(checksum.getValue()) + ":" + Files.size(path));
            } catch (Exception unreadable) {
                return Optional.empty();
            }
        }).orElse(null);
    }

    /** The fingerprint of the local jar a {@code jar:} resource comes from; null for anything else. */
    String localFingerprint(URL resource) {
        if (resource == null || !resource.getProtocol().equals("jar")) return null;
        JarCache cache = forSource(jarSource(resource));
        return cache == null ? null : cache.fingerprint;
    }

    static String entryName(URL resource) {
        String text = resource.toExternalForm();
        int at = text.lastIndexOf("!/");
        return at < 0 ? null : text.substring(at + 2);
    }

    public void flush() {
        jars.values().forEach(JarCache::flush);
    }

    static String jarSource(URL resource) {
        if (resource == null) return "";
        // jar:file:/dir/mod.jar!/pkg/Type.class -> file:/dir/mod.jar. Text only: no connection, no jar cache.
        // file:///dir/mod.jar is the same jar as file:/dir/mod.jar; forSource compares Paths.
        String text = resource.toExternalForm();
        if (!resource.getProtocol().equals("jar")) return "";
        int end = text.lastIndexOf("!/");
        return end < 0 ? "" : text.substring("jar:".length(), end);
    }

    private static List<String> classEntries(Path path) throws IOException {
        try (var jar = new JarFile(path.toFile(), false)) {
            return jar.stream().map(ZipEntry::getName).filter(n -> n.endsWith(".class"))
                    .map(n -> n.substring(0, n.length() - ".class".length())).toList();
        }
    }

    /** Entry names, CRCs and sizes. A change detector for the jar, not a security control. */
    private static String jarDigest(Path path) throws IOException {
        try (var jar = new JarFile(path.toFile(), false)) {
            // URLClassLoader follows this path outside the explicit, fingerprinted jar set.
            var manifest = jar.getManifest();
            if (manifest != null && manifest.getMainAttributes().getValue("Class-Path") != null) return null;
            var names = new CRC32();
            long hash = Files.size(path);
            for (var entries = jar.entries(); entries.hasMoreElements();) {
                var entry = entries.nextElement();
                names.update(entry.getName().getBytes(StandardCharsets.UTF_8));
                hash = hash * 31 + entry.getCrc();
                hash = hash * 31 + entry.getSize();
            }
            return HexFormat.of().toHexDigits(hash) + HexFormat.of().toHexDigits(names.getValue());
        }
    }

    /** A change detector, not a security control: CRC32 has a native path in a fresh JVM, SHA-256 does not. */
    private static byte[] checksum(byte[] bytes) {
        long value = new CRC32() {{ update(bytes); }}.getValue();
        return new byte[] {(byte) (value >>> 24), (byte) (value >>> 16), (byte) (value >>> 8), (byte) value};
    }

    /** Hash the shipped implementation, including nested classes and generated bridge code. */
    private static String artifactDigest(Path path) throws IOException {
        var digest = ClassInputs.sha256();
        if (Files.isDirectory(path)) {
            try (var files = Files.walk(path.resolve("decaf/rt"))) {
                for (Path file : files.filter(p -> p.toString().endsWith(".class")).sorted().toList()) {
                    digest.update(path.relativize(file).toString().getBytes(StandardCharsets.UTF_8));
                    digest.update(checksum(Files.readAllBytes(file)));
                }
            }
        } else {
            try (var jar = new JarFile(path.toFile(), false)) {
                for (var entry : jar.stream().filter(e ->
                        e.getName().startsWith("decaf/rt/") && e.getName().endsWith(".class"))
                        .sorted(Comparator.comparing(e -> e.getName())).toList()) {
                    digest.update(entry.getName().getBytes(StandardCharsets.UTF_8));
                    try (var stream = jar.getInputStream(entry)) {
                        digest.update(checksum(stream.readAllBytes()));
                    }
                }
            }
        }
        return HexFormat.of().formatHex(digest.digest());
    }

    private static long trailer(byte[] bytes, int at) {
        long value = 0;
        for (int i = at; i < at + 8; i++) value = (value << 8) | (bytes[i] & 0xFF);
        return value;
    }

    private static String hash(String text) {
        return ClassInputs.digest(text.getBytes(StandardCharsets.UTF_8));
    }

    public static final class JarCache {
        private final String fingerprint;
        private final Path file;
        private final ClassInputs inputs;
        private final Map<String, byte[]> entries = new HashMap<>();
        private final Map<String, String> dependencies = new HashMap<>();
        private boolean loaded;
        private boolean dirty;

        private JarCache(Path file, ClassInputs inputs, String fingerprint) {
            this.file = file;
            this.fingerprint = fingerprint;
            this.inputs = inputs;
        }

        public synchronized byte[] lookup(String originalHash, byte[] original) {
            if (!loaded) {
                loaded = true;
                read();
            }
            byte[] bytes = entries.get(originalHash);
            return bytes == UNCHANGED ? original : bytes;
        }

        private void read() {
            try {
                long size = Files.size(file);
                if (size < 8 || size > MAX_FILE_BYTES) return;
                byte[] bytes = Files.readAllBytes(file);
                int length = bytes.length - 8;
                if (length < 0 || bytes.length != size) return;
                var checksum = new CRC32();
                checksum.update(bytes, 0, length);
                if (checksum.getValue() != trailer(bytes, length)) return;
                try (var in = new DataInputStream(new ByteArrayInputStream(bytes, 0, length))) {
                    int deps = in.readInt();
                    if (deps < 0 || deps > MAX_CLASSES) return;
                    var validated = new HashMap<String, String>();
                    for (int i = 0; i < deps; i++) {
                        String name = in.readUTF();
                        String expected = in.readUTF();
                        if (!expected.equals(inputs.hash(name))) return;
                        validated.put(name, expected);
                    }
                    int count = in.readInt();
                    if (count < 0 || count > MAX_CLASSES) return;
                    var decoded = new HashMap<String, byte[]>();
                    for (int i = 0; i < count; i++) {
                        String key = in.readUTF();
                        int sizeOfClass = in.readInt();
                        if (sizeOfClass < 0 || sizeOfClass > MAX_CLASS_BYTES || sizeOfClass > in.available()) return;
                        decoded.put(key, sizeOfClass == 0 ? UNCHANGED : in.readNBytes(sizeOfClass));
                    }
                    if (in.available() != 0) return;
                    entries.putAll(decoded);
                    dependencies.putAll(validated);
                }
                touch(file);
            } catch (IOException | UncheckedIOException ignored) {
                // Missing, damaged and unreadable entries fall back to rewriting.
            }
        }

        public synchronized void store(String key, Set<String> names, byte[] original, byte[] bytes) {
            if (bytes.length > MAX_CLASS_BYTES) return;
            try {
                for (String name : names) {
                    String value = inputs.hash(name);
                    if (!value.equals(ClassInputs.PLATFORM)) dependencies.putIfAbsent(name, value);
                }
                entries.put(key, bytes == original ? UNCHANGED : bytes);
                dirty = true;
                Shutdown.register();
                DIRTY.add(this);
            } catch (UncheckedIOException ignored) {
                // A failed dependency read makes this class ineligible for reuse.
            }
        }

        private synchronized void flush() {
            if (!dirty) return;
            try {
                Path directory = Files.createDirectories(file.getParent());
                evict(directory);
                Path temp = Files.createTempFile(directory, "decaf-rewrite-", ".part");
                try {
                    try (var stream = new BufferedOutputStream(Files.newOutputStream(temp))) {
                        var checksum = new CRC32();
                        var out = new DataOutputStream(new CheckedOutputStream(stream, checksum));
                        out.writeInt(dependencies.size());
                        for (var pair : dependencies.entrySet()) {
                            out.writeUTF(pair.getKey());
                            out.writeUTF(pair.getValue());
                        }
                        out.writeInt(entries.size());
                        for (var pair : entries.entrySet()) {
                            out.writeUTF(pair.getKey());
                            out.writeInt(pair.getValue().length);
                            out.write(pair.getValue());
                        }
                        // The CRC has a native path, so a fresh JVM checks the payload before any JIT work.
                        out.writeLong(checksum.getValue());
                    }
                    if (Files.size(temp) <= MAX_FILE_BYTES) {
                        Files.move(temp, file, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
                        evict(directory);
                    }
                } finally {
                    Files.deleteIfExists(temp);
                }
            } catch (IOException ignored) {
                // Cache errors do not affect class definition.
            } finally {
                dirty = false;
                DIRTY.remove(this);
            }
        }
    }

    private static void touch(Path file) {
        try {
            Files.setLastModifiedTime(file, FileTime.fromMillis(System.currentTimeMillis()));
        } catch (IOException ignored) {}
    }

    private record Entry(Path file, long size, FileTime used) {}

    private static synchronized void evict(Path directory) throws IOException {
        long now = System.currentTimeMillis();
        long total = 0;
        var entries = new ArrayList<Entry>();
        try (var files = Files.newDirectoryStream(directory)) {
            for (Path file : files) {
                try {
                    String name = file.getFileName().toString();
                    if (name.startsWith("decaf-rewrite-") && name.endsWith(".part")) {
                        if (Files.getLastModifiedTime(file).toMillis() < now - PART_LIFETIME_MS) {
                            Files.deleteIfExists(file);
                        }
                    } else if (name.endsWith(".jarcache")) {
                        long size = Files.size(file);
                        entries.add(new Entry(file, size, Files.getLastModifiedTime(file)));
                        total += size;
                    }
                } catch (java.nio.file.NoSuchFileException ignored) {
                    // Another process evicted this entry.
                }
            }
        }
        entries.sort(Comparator.comparing(Entry::used));
        for (Entry entry : entries) {
            if (total <= MAX_CACHE_BYTES) break;
            Files.deleteIfExists(entry.file());
            total -= entry.size();
        }
    }
}
