package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.BufferedOutputStream;
import java.io.DataOutputStream;
import java.io.FilterOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.io.UncheckedIOException;
import java.net.MalformedURLException;
import java.net.URI;
import java.net.URL;
import java.nio.ByteBuffer;
import java.nio.channels.Channels;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.nio.file.attribute.BasicFileAttributeView;
import java.nio.file.attribute.BasicFileAttributes;
import java.nio.file.attribute.FileTime;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.jar.JarFile;
import java.util.zip.CRC32;
import java.util.zip.CRC32C;
import java.util.zip.CheckedOutputStream;
import java.util.zip.ZipEntry;

/** One persistent file per source jar and ordered resolution context. */
public final class RewriteCache {
    private static final String JDK = System.getProperty("java.vendor") + "\n" +
            System.getProperty("java.runtime.version") + "\n" + System.getProperty("java.vm.version");
    private static final int MAX_CLASSES = 100_000;
    private static final int MAX_CLASS_BYTES = 16 * 1024 * 1024;
    /** Header (FORMAT + deps + count = 12) + CRC32 trailer (8) = 20 bytes minimum. */
    private static final long MIN_FILE_BYTES = 20L;
    private static final long MAX_FILE_BYTES = 64L * 1024 * 1024;
    private static final long MAX_CACHE_BYTES = 512L * 1024 * 1024;
    private static final long PART_LIFETIME_MS = 60 * 60 * 1000;
    /**
     * Entries of a jar plus everything its manifest Class-Path names, in traversal order.
     * Matches {@code JarIndex.MAX_JARS} and {@code LinkedClassTable::MAX_JARS} so 500+ jar
     * modpacks (nested jars included) stay cached while keeping crafted Class-Path graphs finite.
     */
    private static final int MAX_CLOSURE = 4096;
    /**
     * Payload layout of one cache file. A reader of another format falls back to rewriting.
     * Bumped to {@code 0x48433604} when each entry gained a 32-byte SHA-256 digest of the
     * original class bytes verified on every hit.
     */
    private static final int FORMAT = 0x48433604;
    private static final int ORIGINAL_HASH_BYTES = 32;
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
                    Boundary.class, ModThreads.class, ClassInputs.class }) {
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
            Runtime.getRuntime().addShutdownHook(new Thread(Shutdown::flushAll, "decaf-rewrite-cache"));
        }

        static void register() {}

        private static void flushAll() {
            var dirs = new HashSet<Path>();
            for (JarCache cache : DIRTY) {
                if (cache.flush(false)) {
                    Path parent = cache.file.getParent();
                    if (parent != null) dirs.add(parent);
                }
            }
            for (Path dir : dirs) {
                try {
                    evict(dir, Set.of());
                } catch (IOException ignored) {
                    // Best-effort eviction on JVM exit.
                }
            }
        }
    }

    private final Map<Path, JarCache> jars = new LinkedHashMap<>();
    private final List<JarCache> uniqueCaches = new ArrayList<>();
    private final ConcurrentHashMap<String, Optional<JarCache>> resolved = new ConcurrentHashMap<>();
    private final ClassInputs inputs;
    private Path cacheDirectory;
    /** First mid-launch cache mutation observed on any consulted file of this loader. */
    private volatile String tampered;

    /** Jar metadata already collected during {@code JarIndex.of}, avoiding a second full zip scan. */
    public record PreScan(String fingerprint, String rawClassPath) {}

    /** Content identity of an on-disk {@code .jarcache} file observed during this launch. */
    private record Snapshot(long size, long crc32, long crc32c) {
        static Snapshot ofBytes(byte[] bytes) {
            var c1 = new CRC32();
            c1.update(bytes);
            var c2 = new CRC32C();
            c2.update(bytes);
            return new Snapshot(bytes.length, c1.getValue(), c2.getValue());
        }
    }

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
            var absent = new LinkedHashSet<String>();
            if (!buildClosure(sources, closure, scans, absent, preScanned)) return;
            // Hierarchical two-level SHA-256 key: hash the ordered closure and absent entries once
            // into packDigest, then combine with JDK, transformer, loader, facts, weave context and
            // guard mode into versionDigest, so per-jar file names are O(N) instead of O(N^2).
            var closureHash = new Sha256();
            closureHash.update("closure-v2\n");
            var fingerprints = new LinkedHashMap<Path, String>(closure.size() * 2);
            for (Path path : closure) {
                String fingerprint = scans.get(path).fingerprint;
                fingerprints.put(path, fingerprint);
                closureHash.update("j:");
                closureHash.update(fingerprint);
                closureHash.update("\n");
            }
            // H9: a Class-Path entry with no file supplies no classes, and the cache's name says
            // so: once that file exists it moves from absent into closure, changing every file name.
            // Key by (declaring jar fingerprint, Class-Path entry) rather than the resolved absolute
            // path so nested jars extracted into per-PID temp directories still hit the warm cache.
            for (String missing : absent) {
                closureHash.update("a:");
                closureHash.update(missing);
                closureHash.update("\n");
            }
            closureHash.update("n:");
            closureHash.update(Integer.toString(closure.size()));
            closureHash.update(":");
            closureHash.update(Integer.toString(absent.size()));
            String packDigest = closureHash.hex();

            var versionHash = new Sha256();
            versionHash.update("rewrite-v2\n");
            versionHash.update(JDK);
            versionHash.update("\n");
            versionHash.update(transformer);
            versionHash.update("\n");
            versionHash.update(loader);
            versionHash.update("\n");
            versionHash.update(loaderType.getName());
            versionHash.update("\n");
            versionHash.update(ClassInputs.digestFile(facts));
            versionHash.update("\n");
            versionHash.update(packDigest);
            // H7: a weave changes the classes every rewrite reads, so a launch with another
            // side, Mixin build or config selection writes another file.
            if (!context.isEmpty()) {
                versionHash.update("\nweave\n");
                versionHash.update(context);
            }
            // H2: the placeholder guard can be switched off to measure it (Rewrite.GUARDED).
            if (!Rewrite.GUARDED) {
                versionHash.update("\nplaceholders unguarded");
            }
            String versionDigest = versionHash.hex();

            this.cacheDirectory = directory;
            inputs.localJars(this);
            // Dependencies that this version string already names never need per-entry validation:
            // the cache file they belong to changes name with the JDK, the jars or the transformer.
            inputs.implied(implied(fingerprints.values()));
            var byKey = new HashMap<String, JarCache>(fingerprints.size() * 2);
            for (var source : fingerprints.entrySet()) {
                String key = hash(versionDigest + "\n" + source.getValue());
                JarCache cache = byKey.get(key);
                if (cache == null) {
                    cache = new JarCache(this, directory.resolve(key + ".jarcache"), inputs, source.getValue());
                    byKey.put(key, cache);
                    uniqueCaches.add(cache);
                }
                jars.put(source.getKey(), cache);
            }
        } catch (Exception unavailable) {
            jars.clear();
            uniqueCaches.clear();
            cacheDirectory = null;
        }
    }

    private void noteTamper(String reason) {
        if (tampered == null) tampered = reason;
    }

    /**
     * Re-verify every {@code .jarcache} file read or written during this launch against its
     * recorded content snapshot.
     *
     * @return {@code null} when every consulted cache file is intact, or a description of the
     *     first mid-launch mutation so the launcher can poison the session
     */
    public String verify() {
        String existing = tampered;
        if (existing != null) return existing;
        byte[] buf = null;
        for (JarCache cache : uniqueCaches) {
            if (cache.snapshot() == null) continue;
            if (buf == null) buf = new byte[65_536];
            String mismatch = cache.verifyOnDisk(buf);
            if (mismatch != null) {
                noteTamper(mismatch);
                return tampered;
            }
        }
        return tampered;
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
     * Build the ordered closure of {@code sources} and the jars their manifest {@code Class-Path}
     * headers name, using an iterative stack in {@code URLClassPath}'s exact depth-first order.
     * Only existing {@code file:} regular jars can be fingerprinted; anything else disables
     * caching, except a missing {@code Class-Path} target which {@code URLClassPath} skips and
     * which is recorded in {@code absent} so the key changes if that file later appears.
     */
    private static boolean buildClosure(URL[] sources, List<Path> closure, Map<Path, Scan> scans,
            Set<String> absent, Map<Path, PreScan> preScanned) {
        var pending = new ArrayDeque<Path>(sources.length);
        for (URL source : sources) {
            if (!source.getProtocol().equals("file")) return false;
            Path path;
            try {
                path = Path.of(source.toURI()).toAbsolutePath().normalize();
            } catch (Exception notAFile) {
                return false;
            }
            if (!Files.isRegularFile(path)) return false;
            pending.addLast(path);
        }
        var seen = new HashSet<Path>(sources.length * 2);
        while (!pending.isEmpty()) {
            Path path = pending.removeFirst();
            if (!seen.add(path)) continue;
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
            if (classPath.isEmpty()) continue;
            URL base;
            try {
                base = path.toUri().toURL();
            } catch (MalformedURLException impossible) {
                return false;
            }
            var children = new ArrayList<Path>(classPath.size());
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
                    absent.add(scan.fingerprint() + "\t" + entry);
                    continue;
                }
                // A Class-Path entry may name a directory, whose classes this cache cannot fingerprint.
                if (!Files.isRegularFile(linked)) return false;
                children.add(linked);
            }
            // Prepend in reverse so the front of pending matches URLClassPath's DFS order.
            for (int i = children.size() - 1; i >= 0; i--) {
                pending.addFirst(children.get(i));
            }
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
        var implied = new HashSet<String>();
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
        boolean wrote = false;
        for (JarCache cache : uniqueCaches) {
            wrote |= cache.flush(false);
        }
        if (wrote) evictBatch();
    }

    /** Flush dirty caches to disk and release all in-memory rewritten bytecode maps. */
    public void releaseMemory() {
        boolean wrote = false;
        for (JarCache cache : uniqueCaches) {
            wrote |= cache.release();
        }
        if (wrote) evictBatch();
    }

    private void evictBatch() {
        Path dir = cacheDirectory;
        if (dir == null) return;
        var keep = new HashSet<Path>(uniqueCaches.size() * 2);
        for (JarCache cache : uniqueCaches) keep.add(cache.file);
        try {
            evict(dir, keep);
        } catch (IOException ignored) {
            // Cache eviction errors do not affect class definition.
        }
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
        if (encoded.length > 0xFFFF) throw new IOException("cache string exceeds 65535 bytes");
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

    /**
     * Open a cache file for reading only if it is a plain regular file, or return null.
     *
     * <p>A symlink at a {@code .jarcache} path would let bytes from outside the cache directory be
     * served as a warm hit, and the end-of-launch re-check would follow the same link and pass. A
     * FIFO (or a link to one) blocks {@code open(2)} forever. So the path is {@code lstat}ed first,
     * which never opens a FIFO, and then opened with {@code NOFOLLOW_LINKS}, so a symlink swapped in
     * after the {@code lstat} fails with {@code ELOOP} instead of being followed.
     *
     * <p>Residual: a regular file swapped for a FIFO in the gap between the two calls can still block
     * the open. Doing that needs a writer racing this process inside the cache directory, and it
     * produces a hang, never a served byte. Java exposes neither {@code O_NONBLOCK} nor {@code fstat}
     * on a {@code FileChannel} to close the gap.
     */
    private static FileChannel openRegular(Path file) throws IOException {
        var attrs = Files.readAttributes(file, BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS);
        if (!attrs.isRegularFile()) return null;
        return FileChannel.open(file, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS);
    }

    /**
     * Read one regular file through a single open channel so size and bytes share one inode.
     * Returns null for a file that is not a plain regular file (see {@link #openRegular}).
     */
    private static byte[] readFileBytes(Path file) throws IOException {
        try (var ch = openRegular(file)) {
            if (ch == null) return null;
            long size = ch.size();
            if (size < MIN_FILE_BYTES || size > MAX_FILE_BYTES) return null;
            byte[] bytes = new byte[(int) size];
            ByteBuffer buf = ByteBuffer.wrap(bytes);
            while (buf.hasRemaining()) {
                int n = ch.read(buf);
                if (n < 0) return null;
            }
            // Reject a file that grew after size() was sampled.
            if (ch.read(ByteBuffer.allocate(1)) != -1) return null;
            return bytes;
        }
    }

    /** The cache file name: SHA-256 of a version string built from change-detecting (CRC) fingerprints. */
    private static String hash(String text) {
        return Sha256.hex(text);
    }

    /** Stream wrapper computing exact byte length + CRC32 + CRC32C of the full file written. */
    private static final class SnapshotStream extends FilterOutputStream {
        private final CRC32 crc32 = new CRC32();
        private final CRC32C crc32c = new CRC32C();
        private long count;

        SnapshotStream(OutputStream out) {
            super(out);
        }

        @Override
        public void write(int b) throws IOException {
            out.write(b);
            crc32.update(b);
            crc32c.update(b);
            count++;
        }

        @Override
        public void write(byte[] b, int off, int len) throws IOException {
            out.write(b, off, len);
            crc32.update(b, off, len);
            crc32c.update(b, off, len);
            count += len;
        }

        Snapshot snapshot() {
            return new Snapshot(count, crc32.getValue(), crc32c.getValue());
        }
    }

    public static final class JarCache {
        private record CachedEntry(byte[] originalHash, byte[] bytes) {}

        private final RewriteCache owner;
        private final String fingerprint;
        private final Path file;
        private final ClassInputs inputs;
        private final Map<String, CachedEntry> entries = new HashMap<>();
        private final Map<String, String> dependencies = new HashMap<>();
        private final Sha256 hasher = new Sha256();
        private final byte[] lookupHash = new byte[ORIGINAL_HASH_BYTES];
        private boolean loaded;
        private boolean dirty;
        private volatile Snapshot snapshot;

        private JarCache(RewriteCache owner, Path file, ClassInputs inputs, String fingerprint) {
            this.owner = owner;
            this.file = file;
            this.fingerprint = fingerprint;
            this.inputs = inputs;
        }

        Snapshot snapshot() {
            return snapshot;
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
            if (original == null) return null;
            if (!loaded) {
                loaded = true;
                read();
            }
            CachedEntry entry = entries.get(entryKey(originalHash));
            if (entry == null) return null;
            // Verify the actual class bytes against the digest recorded at store time so a jar
            // that keeps a spoofed central-directory CRC/size cannot get a stale hit or bypass
            // sandbox rewriting on an UNCHANGED entry.
            hasher.digestInto(original, lookupHash);
            if (!Arrays.equals(entry.originalHash, lookupHash)) return null;
            return entry.bytes == UNCHANGED ? original : entry.bytes;
        }

        private void read() {
            Snapshot prior = this.snapshot;
            try {
                byte[] bytes = readFileBytes(file);
                if (bytes == null) {
                    if (prior != null) {
                        owner.noteTamper("rewrite cache became invalid or unreadable mid-launch: " + file);
                    }
                    return;
                }
                Snapshot observed = Snapshot.ofBytes(bytes);
                if (prior != null && !prior.equals(observed)) {
                    owner.noteTamper("rewrite cache changed mid-launch: " + file);
                    return;
                }
                int length = bytes.length - 8;
                var checksum = new CRC32();
                checksum.update(bytes, 0, length);
                if (checksum.getValue() != trailer(bytes, length)) {
                    if (prior != null) owner.noteTamper("rewrite cache checksum failed mid-launch: " + file);
                    return;
                }
                // A flat payload read in place: DataInputStream.readUTF decodes a character at a
                // time, which costs milliseconds before the JIT has compiled it.
                int at = 0;
                if (at + 8 > length) return;
                if (intAt(bytes, at) != FORMAT) return;
                at += 4;
                int deps = intAt(bytes, at);
                at += 4;
                if (deps < 0 || deps > MAX_CLASSES) return;
                var validated = new HashMap<String, String>();
                for (int i = 0; i < deps; i++) {
                    if (at + 2 > length) return;
                    int nameLength = shortAt(bytes, at);
                    at += 2;
                    if (nameLength < 0 || at + nameLength > length) return;
                    String name = new String(bytes, at, nameLength, StandardCharsets.UTF_8);
                    at += nameLength;
                    if (at + 2 > length) return;
                    int valueLength = shortAt(bytes, at);
                    at += 2;
                    if (valueLength < 0 || at + valueLength > length) return;
                    String expected = new String(bytes, at, valueLength, StandardCharsets.UTF_8);
                    at += valueLength;
                    if (!expected.equals(inputs.hash(name))) return;
                    validated.put(name, expected);
                }
                if (at + 4 > length) return;
                int count = intAt(bytes, at);
                at += 4;
                if (count < 0 || count > MAX_CLASSES) return;
                // Decode into a local map: a file that fails any later check (including the
                // final length check) must contribute nothing, not the entries read so far.
                var decoded = new HashMap<String, CachedEntry>();
                for (int i = 0; i < count; i++) {
                    if (at + 2 > length) return;
                    int keyLength = shortAt(bytes, at);
                    at += 2;
                    if (keyLength < 0 || at + keyLength > length) return;
                    String key = new String(bytes, at, keyLength, StandardCharsets.UTF_8);
                    at += keyLength;
                    if (at + ORIGINAL_HASH_BYTES > length) return;
                    byte[] origHash = Arrays.copyOfRange(bytes, at, at + ORIGINAL_HASH_BYTES);
                    at += ORIGINAL_HASH_BYTES;
                    if (at + 4 > length) return;
                    int sizeOfClass = intAt(bytes, at);
                    at += 4;
                    if (sizeOfClass < 0 || sizeOfClass > MAX_CLASS_BYTES || at + sizeOfClass > length) return;
                    decoded.put(key, new CachedEntry(origHash,
                            sizeOfClass == 0 ? UNCHANGED : Arrays.copyOfRange(bytes, at, at + sizeOfClass)));
                    at += sizeOfClass;
                }
                if (at != length) return;
                entries.putAll(decoded);
                dependencies.putAll(validated);
                this.snapshot = observed;
                touch(file);
            } catch (IOException | UncheckedIOException ignored) {
                if (prior != null) {
                    owner.noteTamper("rewrite cache unreadable mid-launch: " + file);
                }
                // Missing, damaged and unreadable pre-existing entries fall back to rewriting.
            }
        }

        private synchronized String verifyOnDisk(byte[] buf) {
            Snapshot expected = this.snapshot;
            if (expected == null) return null;
            try (var ch = openRegular(file)) {
                if (ch == null) {
                    return "rewrite cache is no longer a regular file mid-launch: " + file;
                }
                long size = ch.size();
                if (size != expected.size) {
                    return "rewrite cache size changed mid-launch: " + file
                            + " (" + expected.size + " -> " + size + ")";
                }
                var crc32 = new CRC32();
                var crc32c = new CRC32C();
                long total = 0;
                ByteBuffer bb = ByteBuffer.wrap(buf);
                while (true) {
                    bb.clear();
                    int n = ch.read(bb);
                    if (n < 0) break;
                    if (n > 0) {
                        crc32.update(buf, 0, n);
                        crc32c.update(buf, 0, n);
                        total += n;
                    }
                }
                if (total != expected.size
                        || crc32.getValue() != expected.crc32
                        || crc32c.getValue() != expected.crc32c) {
                    return "rewrite cache content changed mid-launch: " + file;
                }
                return null;
            } catch (IOException e) {
                return "rewrite cache unreadable mid-launch: " + file + " (" + e.getClass().getSimpleName() + ")";
            }
        }

        public synchronized void store(String key, Set<String> names, byte[] original, byte[] bytes) {
            if (original == null || bytes.length > MAX_CLASS_BYTES) return;
            if (!loaded) {
                loaded = true;
                read();
            }
            try {
                for (String name : names) {
                    String value = inputs.hash(name);
                    if (!inputs.impliedValue(value)) dependencies.putIfAbsent(name, value);
                }
                entries.put(entryKey(key),
                        new CachedEntry(hasher.digest(original), bytes == original ? UNCHANGED : bytes));
                dirty = true;
                Shutdown.register();
                DIRTY.add(this);
            } catch (UncheckedIOException ignored) {
                // A failed dependency read makes this class ineligible for reuse.
            }
        }

        private synchronized boolean release() {
            boolean wrote = flush(false);
            if (!dirty) {
                entries.clear();
                dependencies.clear();
                loaded = false;
            }
            return wrote;
        }

        private synchronized boolean flush(boolean runEvict) {
            if (!dirty) return false;
            // If this file was already consulted during this launch, verify it before replacing it
            // so a mid-launch mutation cannot be masked by a subsequent flush.
            if (snapshot != null) {
                String mismatch = verifyOnDisk(new byte[65_536]);
                if (mismatch != null) {
                    owner.noteTamper(mismatch);
                    dirty = false;
                    DIRTY.remove(this);
                    return false;
                }
            }
            boolean moved = false;
            try {
                Path directory = Files.createDirectories(file.getParent());
                if (runEvict) evict(directory, Set.of(file));
                Path temp = Files.createTempFile(directory, "decaf-rewrite-", ".part");
                try {
                    Snapshot written;
                    try (var ch = FileChannel.open(temp,
                            StandardOpenOption.WRITE, StandardOpenOption.TRUNCATE_EXISTING)) {
                        var snap = new SnapshotStream(new BufferedOutputStream(Channels.newOutputStream(ch)));
                        var payloadCrc = new CRC32();
                        var out = new DataOutputStream(new CheckedOutputStream(snap, payloadCrc));
                        out.writeInt(FORMAT);
                        out.writeInt(dependencies.size());
                        for (var pair : dependencies.entrySet()) {
                            bytes(out, pair.getKey());
                            bytes(out, pair.getValue());
                        }
                        out.writeInt(entries.size());
                        for (var pair : entries.entrySet()) {
                            bytes(out, pair.getKey());
                            CachedEntry entry = pair.getValue();
                            out.write(entry.originalHash);
                            out.writeInt(entry.bytes.length);
                            out.write(entry.bytes);
                        }
                        out.flush();
                        // Write the 8-byte payload CRC32 trailer outside CheckedOutputStream so
                        // payloadCrc covers 0..length while SnapshotStream covers the entire file.
                        var trailerOut = new DataOutputStream(snap);
                        trailerOut.writeLong(payloadCrc.getValue());
                        trailerOut.flush();
                        ch.force(true);
                        written = snap.snapshot();
                    }
                    if (written.size() <= MAX_FILE_BYTES) {
                        Files.move(temp, file, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
                        this.snapshot = written;
                        moved = true;
                        if (runEvict) evict(directory, Set.of(file));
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
            return moved;
        }
    }

    /** Mark an entry recently used for eviction. Never follows a symlink to touch its target. */
    private static void touch(Path file) {
        try {
            Files.getFileAttributeView(file, BasicFileAttributeView.class, LinkOption.NOFOLLOW_LINKS)
                    .setTimes(FileTime.fromMillis(System.currentTimeMillis()), null, null);
        } catch (IOException | UnsupportedOperationException ignored) {}
    }

    private record Entry(Path file, long size, FileTime used) {}

    private static synchronized void evict(Path directory, Set<Path> keep) throws IOException {
        long now = System.currentTimeMillis();
        long total = 0;
        var entries = new ArrayList<Entry>();
        try (var files = Files.newDirectoryStream(directory)) {
            for (Path file : files) {
                try {
                    String name = file.getFileName().toString();
                    // lstat only: a symlink's target is never sized, dated or deleted here, and
                    // anything that is not a plain regular file is left alone (reads refuse it).
                    var attrs = Files.readAttributes(file, BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS);
                    if (!attrs.isRegularFile()) continue;
                    if (name.startsWith("decaf-rewrite-") && name.endsWith(".part")) {
                        if (attrs.lastModifiedTime().toMillis() < now - PART_LIFETIME_MS) {
                            Files.deleteIfExists(file);
                        }
                    } else if (name.endsWith(".jarcache")) {
                        long size = attrs.size();
                        entries.add(new Entry(file, size, attrs.lastModifiedTime()));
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
            if (keep.contains(entry.file())) continue;
            Files.deleteIfExists(entry.file());
            total -= entry.size();
        }
    }
}
