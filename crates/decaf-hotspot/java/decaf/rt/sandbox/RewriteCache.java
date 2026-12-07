package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.net.MalformedURLException;
import java.net.URI;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.FileTime;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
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
    /** Entries of a jar plus everything its manifest Class-Path names, in traversal order. */
    private static final int MAX_CLOSURE = 256;
    /** Payload layout of one cache file. A reader of another format falls back to rewriting. */
    private static final int FORMAT = 0x48433603;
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
    private final ConcurrentHashMap<String, Optional<JarCache>> resolved = new ConcurrentHashMap<>();
    private final ClassInputs inputs;

    /** Jar metadata already collected during {@code JarIndex.of}, avoiding a second full zip scan. */
    public record PreScan(String fingerprint, String rawClassPath) {}

    /**
     * @param context what else decides a rewrite and is not in the jars, the facts or the
     *     transformer: H7's weave context (side, Mixin build, selected configs), or empty
     */
    public RewriteCache(ClassInputs inputs, Path facts, URL[] sources, Class<?> loaderType, String context) {
        this(inputs, facts, sources, loaderType, context, Map.of());
    }

    public RewriteCache(ClassInputs inputs, Path facts, URL[] sources, Class<?> loaderType, String context,
            Map<Path, PreScan> preScanned) {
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
            // The classpath closure: each supplied jar, then the jars its manifest Class-Path names,
            // in resolution order. URLClassLoader follows those links, so their bytes decide rewrites.
            var closure = new ArrayList<Path>();
            var scans = new LinkedHashMap<Path, Scan>();
            var absent = new LinkedHashSet<Path>();
            for (URL source : sources) {
                if (!source.getProtocol().equals("file")) return;
                Path path = Path.of(source.toURI()).toAbsolutePath().normalize();
                if (!Files.isRegularFile(path)) return;
                if (!closure(path, new LinkedHashSet<>(), closure, scans, absent, preScanned)) return;
            }
            var pack = new StringBuilder();
            var fingerprints = new LinkedHashMap<Path, String>();
            for (Path path : closure) {
                String fingerprint = scans.get(path).fingerprint;
                fingerprints.put(path, fingerprint);
                pack.append('\n').append(fingerprint);
            }
            // H9: a Class-Path entry with no file supplies no classes, and the cache's name says
            // so: once that file exists the version, and so every file name, changes.
            for (Path missing : absent) pack.append("\nabsent ").append(missing);
            var version = JDK + "\n" + transformer + "\n" + loader + "\n" + loaderType.getName() + "\n" +
                    ClassInputs.digestFile(facts) + pack +
                    // H7: a weave changes the classes every rewrite reads, so a launch with another
                    // side, Mixin build or config selection writes another file.
                    (context.isEmpty() ? "" : "\nweave\n" + context) +
                    // H2: the placeholder guard can be switched off to measure it (Rewrite.GUARDED).
                    (Rewrite.GUARDED ? "" : "\nplaceholders unguarded");
            inputs.localJars(this);
            // Dependencies that this version string already names never need per-entry validation:
            // the cache file they belong to changes name with the JDK, the jars or the transformer.
            inputs.implied(implied(fingerprints.values()));
            for (var source : fingerprints.entrySet()) {
                String key = hash(version + "\n" + source.getValue());
                var cache = new JarCache(directory.resolve(key + ".jarcache"), inputs, source.getValue());
                jars.put(source.getKey(), cache);
            }
        } catch (Exception unavailable) {
            jars.clear();
        }
    }

    /** One jar pass: fingerprint and the manifest's Class-Path tokens. */
    private record Scan(String fingerprint, List<String> classPath) {}

    private static Scan scan(Path path) throws IOException {
        try (var jar = new JarFile(path.toFile(), false)) {
            var manifest = jar.getManifest();
            var classPath = manifest == null ? "" : manifest.getMainAttributes().getValue("Class-Path");
            var names = new CRC32();
            long hash = Files.size(path);
            for (var entries = jar.entries(); entries.hasMoreElements();) {
                var entry = entries.nextElement();
                String name = entry.getName();
                names.update(name.getBytes(StandardCharsets.UTF_8));
                hash = hash * 31 + entry.getCrc();
                hash = hash * 31 + entry.getSize();
            }
            return new Scan(hex(hash) + hex(names.getValue()),
                    classPath == null ? List.of() : tokens(classPath));
        }
    }

    /** Whitespace-separated Class-Path tokens, as {@code URLClassPath} splits them. */
    private static List<String> tokens(String text) {
        var out = new ArrayList<String>();
        int at = 0;
        while (at < text.length()) {
            while (at < text.length() && blank(text.charAt(at))) at++;
            int end = at;
            while (end < text.length() && !blank(text.charAt(end))) end++;
            if (end > at) out.add(text.substring(at, end));
            at = end;
        }
        return out;
    }

    private static boolean blank(char c) {
        return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\f';
    }

    /**
     * Append {@code path} and the jars its Class-Path names. A jar is followed the way
     * {@code URLClassLoader} follows it: relative to the jar's own URL, so only {@code file:} entries
     * that exist can be fingerprinted. Anything else makes the jar uncacheable, because its classes
     * would then be decided by bytes this cache cannot watch.
     *
     * <p>H9 (docs/hotspot/scale.md): an entry naming no file at all goes into {@code absent}
     * instead. {@code URLClassPath} skips a jar it cannot open, so the entry supplies nothing.
     * Two corpus mods (appleskin's {@code jankson-1.2.3.jar}, konkrete's {@code exp4j} and
     * {@code asm} jars) name such jars, and treating them as unwatched bytes turned the cache
     * off for every class of every pack that held either mod.
     */
    private static boolean closure(Path path, Set<Path> seen, List<Path> closure, Map<Path, Scan> scans,
            Set<Path> absent, Map<Path, PreScan> preScanned) {
        if (!seen.add(path)) return true;
        if (closure.size() == MAX_CLOSURE) return false;
        closure.add(path);
        Scan scan;
        PreScan pre = preScanned.get(path);
        if (pre != null) {
            scan = new Scan(pre.fingerprint(),
                    pre.rawClassPath().isEmpty() ? List.of() : tokens(pre.rawClassPath()));
        } else {
            try {
                scan = scan(path);
            } catch (IOException unreadable) {
                return false;
            }
        }
        scans.put(path, scan);
        List<String> classPath = scan.classPath();
        if (classPath.isEmpty()) return true;
        URL base;
        try {
            base = path.toUri().toURL();
        } catch (MalformedURLException impossible) {
            return false;
        }
        for (String entry : classPath) {
            URL resolved;
            try {
                resolved = resolve(base, entry);
            } catch (MalformedURLException malformed) {
                return false;
            }
            // URLClassPath ignores an entry that names another scheme; it cannot supply classes.
            if (resolved == null) continue;
            Path linked;
            try {
                linked = Path.of(resolved.toURI()).toAbsolutePath().normalize();
            } catch (Exception notAFile) {
                return false;
            }
            if (Files.notExists(linked)) {
                absent.add(linked);
                continue;
            }
            // A Class-Path entry may name a directory, whose classes this cache cannot fingerprint.
            if (!Files.isRegularFile(linked)) return false;
            if (!closure(linked, seen, closure, scans, absent, preScanned)) return false;
        }
        return true;
    }

    /** Exactly {@code URLClassPath}'s file resolution, so this cache follows the loader's links. */
    @SuppressWarnings("deprecation")
    private static URL resolve(URL base, String entry) throws MalformedURLException {
        URL resolved = new URL(base, entry);
        // A ':' may be a scheme or a Windows drive letter. Another scheme's URL is ignored.
        if (entry.indexOf(':') >= 0 && !resolved.getProtocol().equalsIgnoreCase("file")) return null;
        return resolved;
    }

    /** Dependency values that the cache file name already covers. */
    private static Set<String> implied(Iterable<String> fingerprints) {
        var implied = new java.util.HashSet<String>();
        implied.add(ClassInputs.PLATFORM);
        implied.add("local");
        for (String fingerprint : fingerprints) implied.add("mod:" + fingerprint);
        return implied;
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
        return resolved.computeIfAbsent(source, key -> {
            try {
                return Optional.ofNullable(jars.get(Path.of(URI.create(key)).toAbsolutePath().normalize()));
            } catch (Exception notAFile) {
                // A resource outside the loader's own jars is never cached.
                return Optional.empty();
            }
        }).orElse(null);
    }

    /** H7: the fingerprint of the parent jar or directory a resource comes from, for the weave context. */
    public static String libraryFingerprint(URL resource) {
        if (resource == null) return "absent";
        String jar = parentFingerprint(resource);
        return jar != null ? jar : resource.toExternalForm();
    }

    /** The fingerprint of a class in a parent jar: the jar's CRC32 and size; null for anything else. */
    static String parentFingerprint(URL resource) {
        if (!resource.getProtocol().equals("jar")) return null;
        return PARENT_JARS.computeIfAbsent(jarSource(resource), source -> {
            try {
                Path path = Path.of(URI.create(source)).toAbsolutePath().normalize();
                if (!Files.isRegularFile(path)) return Optional.empty();
                var checksum = new CRC32();
                byte[] buf = new byte[65_536];
                long size = 0;
                try (var in = Files.newInputStream(path)) {
                    for (int n; (n = in.read(buf)) >= 0; ) {
                        checksum.update(buf, 0, n);
                        size += n;
                    }
                }
                return Optional.of("jar:" + Long.toHexString(checksum.getValue()) + ":" + size);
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

    /** Flush dirty caches to disk and release all in-memory rewritten bytecode maps. */
    public void releaseMemory() {
        jars.values().forEach(JarCache::release);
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

    /** A change detector, not a security control: CRC32 has a native path in a fresh JVM. */
    private static byte[] checksum(byte[] bytes) {
        long value = ClassInputs.crc(bytes);
        return new byte[] {(byte) (value >>> 24), (byte) (value >>> 16), (byte) (value >>> 8), (byte) value};
    }

    /** Hash the shipped implementation, including nested classes and generated bridge code. */
    private static String artifactDigest(Path path) throws IOException {
        long digest = Files.size(path);
        var entries = new CRC32();
        if (Files.isDirectory(path)) {
            try (var files = Files.walk(path.resolve("decaf/rt"))) {
                for (Path file : files.filter(p -> p.toString().endsWith(".class")).sorted().toList()) {
                    entries.update(path.relativize(file).toString().getBytes(StandardCharsets.UTF_8));
                    digest = digest * 31 + ClassInputs.crc(Files.readAllBytes(file));
                }
            }
        } else {
            try (var jar = new JarFile(path.toFile(), false)) {
                for (var entry : jar.stream().filter(e ->
                        e.getName().startsWith("decaf/rt/") && e.getName().endsWith(".class"))
                        .sorted(Comparator.comparing(ZipEntry::getName)).toList()) {
                    entries.update(entry.getName().getBytes(StandardCharsets.UTF_8));
                    digest = digest * 31 + entry.getCrc();
                }
            }
        }
        return hex(digest) + hex(entries.getValue());
    }

    /** A 64-bit change detector as hex. */
    private static String hex(long value) {
        var text = new char[16];
        for (int i = 15; i >= 0; i--) {
            text[i] = "0123456789abcdef".charAt((int) (value & 0xF));
            value >>>= 4;
        }
        return new String(text);
    }

    private static void bytes(DataOutputStream out, String text) throws IOException {
        byte[] encoded = text.getBytes(StandardCharsets.UTF_8);
        out.writeShort(encoded.length);
        out.write(encoded);
    }

    private static int intAt(byte[] bytes, int at) {
        return (bytes[at] & 0xFF) << 24 | (bytes[at + 1] & 0xFF) << 16 | (bytes[at + 2] & 0xFF) << 8
                | (bytes[at + 3] & 0xFF);
    }

    private static int shortAt(byte[] bytes, int at) {
        return (bytes[at] & 0xFF) << 8 | (bytes[at + 1] & 0xFF);
    }

    private static long trailer(byte[] bytes, int at) {
        long value = 0;
        for (int i = at; i < at + 8; i++) value = (value << 8) | (bytes[i] & 0xFF);
        return value;
    }

    /** The cache file name: SHA-256 of a version string built from change-detecting (CRC) fingerprints. */
    private static String hash(String text) {
        return Sha256.hex(text);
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

        /**
         * Drop the leading jar URL prefix before storing or looking up inside one jar's own
         * cache file: the file is already keyed by this jar's content fingerprint and pack
         * version, whereas nested jars extracted to a per-launch PID temp directory change path
         * on every launch.
         */
        private static String entryKey(String key) {
            int split = key.indexOf('\n');
            return split >= 0 ? key.substring(split + 1) : key;
        }

        public synchronized byte[] lookup(String originalHash, byte[] original) {
            if (!loaded) {
                loaded = true;
                read();
            }
            byte[] bytes = entries.get(entryKey(originalHash));
            return bytes == UNCHANGED ? original : bytes;
        }

        private void read() {
            try {
                long size = Files.size(file);
                if (size < 12 || size > MAX_FILE_BYTES) return;
                byte[] bytes = Files.readAllBytes(file);
                int length = bytes.length - 8;
                if (length < 0 || bytes.length != size) return;
                var checksum = new CRC32();
                checksum.update(bytes, 0, length);
                if (checksum.getValue() != trailer(bytes, length)) return;
                // A flat payload read in place: DataInputStream.readUTF decodes a character at a
                // time, which costs milliseconds before the JIT has compiled it.
                int at = 0;
                if (intAt(bytes, at) != FORMAT) return;
                at += 4;
                int deps = intAt(bytes, at);
                at += 4;
                if (deps < 0 || deps > MAX_CLASSES) return;
                var validated = new HashMap<String, String>();
                for (int i = 0; i < deps; i++) {
                    int nameLength = shortAt(bytes, at);
                    at += 2;
                    if (nameLength < 0 || at + nameLength > length) return;
                    String name = new String(bytes, at, nameLength, StandardCharsets.UTF_8);
                    at += nameLength;
                    int valueLength = shortAt(bytes, at);
                    at += 2;
                    if (valueLength < 0 || at + valueLength > length) return;
                    String expected = new String(bytes, at, valueLength, StandardCharsets.UTF_8);
                    at += valueLength;
                    if (!expected.equals(inputs.hash(name))) return;
                    validated.put(name, expected);
                }
                int count = intAt(bytes, at);
                at += 4;
                if (count < 0 || count > MAX_CLASSES) return;
                // Decode into a local map: a file that fails any later check (including the
                // final length check) must contribute nothing, not the entries read so far.
                var decoded = new HashMap<String, byte[]>();
                for (int i = 0; i < count; i++) {
                    int keyLength = shortAt(bytes, at);
                    at += 2;
                    if (keyLength < 0 || at + keyLength > length) return;
                    String key = new String(bytes, at, keyLength, StandardCharsets.UTF_8);
                    at += keyLength;
                    int sizeOfClass = intAt(bytes, at);
                    at += 4;
                    if (sizeOfClass < 0 || sizeOfClass > MAX_CLASS_BYTES || at + sizeOfClass > length) return;
                    decoded.put(key, sizeOfClass == 0 ? UNCHANGED : Arrays.copyOfRange(bytes, at, at + sizeOfClass));
                    at += sizeOfClass;
                }
                if (at != length) return;
                entries.putAll(decoded);
                dependencies.putAll(validated);
                touch(file);
            } catch (IOException | UncheckedIOException ignored) {
                // Missing, damaged and unreadable entries fall back to rewriting.
            }
        }

        public synchronized void store(String key, Set<String> names, byte[] original, byte[] bytes) {
            if (bytes.length > MAX_CLASS_BYTES) return;
            if (!loaded) {
                loaded = true;
                read();
            }
            try {
                for (String name : names) {
                    String value = inputs.hash(name);
                    if (!inputs.impliedValue(value)) dependencies.putIfAbsent(name, value);
                }
                entries.put(entryKey(key), bytes == original ? UNCHANGED : bytes);
                dirty = true;
                Shutdown.register();
                DIRTY.add(this);
            } catch (UncheckedIOException ignored) {
                // A failed dependency read makes this class ineligible for reuse.
            }
        }

        private synchronized void release() {
            flush();
            if (!dirty) {
                entries.clear();
                dependencies.clear();
                loaded = false;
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
                        out.writeInt(FORMAT);
                        out.writeInt(dependencies.size());
                        for (var pair : dependencies.entrySet()) {
                            bytes(out, pair.getKey());
                            bytes(out, pair.getValue());
                        }
                        out.writeInt(entries.size());
                        for (var pair : entries.entrySet()) {
                            bytes(out, pair.getKey());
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