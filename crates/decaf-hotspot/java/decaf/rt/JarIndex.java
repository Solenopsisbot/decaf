package decaf.rt;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.MalformedURLException;
import java.net.URISyntaxException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.StringTokenizer;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReferenceArray;
import java.util.concurrent.locks.ReentrantReadWriteLock;
import java.util.jar.Attributes;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.jar.Manifest;
import java.util.zip.CRC32;
import java.util.zip.ZipFile;

/**
 * Scale-2 (docs/hotspot/scale.md): {@link ModClassLoader#findResource} through an index from
 * package to the jars holding it, where {@code URLClassLoader} asks every jar of the pack in
 * turn. A 200-mod pack has 200-plus jars, so each lookup paid up to 200 zip lookups and
 * {@code URLClassPath.findResource} was 21% of Java samples.
 *
 * <p>The answer is the JDK's own, never recomputed:
 *
 * <ul>
 *   <li><b>Order.</b> {@link #order} lists the jars {@code URLClassPath} searches, in its order:
 *       each URL the loader was given, and right after a jar the jars its manifest
 *       {@code Class-Path} names (relative to the jar, the same tokens, the same rule for another
 *       scheme), skipping a URL already opened and a file that is not there.</li>
 *   <li><b>Candidates.</b> A jar is a candidate for a name when it holds an entry in the name's
 *       package. That covers every entry {@code JarFile.getEntry} can answer for the name: the
 *       name itself, the name plus {@code /} (a directory), and a multi-release jar's
 *       {@code META-INF/versions/N/} copy of it.</li>
 *   <li><b>URL.</b> For a candidate, a {@code URLClassLoader} over that one jar answers
 *       {@code findResource}: its first jar is that jar, so its URL is built by the same JDK code
 *       ({@code JarLoader}, multi-release and path encoding included). A URL from anywhere else
 *       (that loader's own Class-Path) means the jar lacks the entry, and the next candidate is
 *       asked.</li>
 * </ul>
 *
 * Anything this cannot follow exactly disables the index, and every lookup goes back to
 * {@code URLClassLoader}: a URL that is not {@code file:}, a directory, a jar that cannot be
 * read, a malformed {@code Class-Path}. {@code -Ddecaf.loader.index=off} turns it off;
 * {@code =check} asks both and prints any difference ({@code decaf-index MISMATCH}).
 */
final class JarIndex {
    /** {@link #find}: the index has no answer; ask {@code URLClassLoader}. */
    static final URL UNKNOWN;

    static {
        try {
            UNKNOWN = Path.of("/decaf-index-unknown").toUri().toURL();
        } catch (MalformedURLException impossible) {
            throw new ExceptionInInitializerError(impossible);
        }
    }

    private static final String MODE = System.getProperty("decaf.loader.index", "on");
    /** {@code URLClassPath}'s bound is the JVM's memory; this one keeps a crafted pack finite. */
    private static final int MAX_JARS = 4096;
    private static final String VERSIONS = "META-INF/versions/";

    /** Maximum simultaneously open {@link JarFile} handles in the read pool (bounds native libzip memory). */
    private static final int MAX_OPEN_JARS = 16;

    /** One jar's fingerprint and raw manifest Class-Path, captured during indexing. */
    record Scanned(String fingerprint, String rawClassPath) {}

    /** Package (internal, with its trailing {@code /}; {@code ""} for the root) to jar positions. */
    private final Map<String, int[]> packages;
    /** One loader per jar of {@link #order}, made on first use. */
    private final AtomicReferenceArray<URLClassLoader> single;
    /** Guards {@link #single} lookups (read lock) against {@link #releaseIdleLoaders}/{@link #close} (write lock). */
    private final ReentrantReadWriteLock loaderLock = new ReentrantReadWriteLock();
    /** Small LRU of open {@link JarFile}s for fast entry reads without retaining hundreds of CENs. */
    private final LinkedHashMap<Integer, JarFile> openJars = new LinkedHashMap<>(MAX_OPEN_JARS * 2, 0.75f, true);
    private final URL[] order;
    private final Path[] paths;
    private final String[] prefixes;
    private final Map<String, Integer> bySource;
    private Map<Path, Scanned> scanned;
    private volatile boolean closed;
    /** {@link #find} answers given; in check mode, those compared, and the differences. */
    private final AtomicLong finds = new AtomicLong();
    private final AtomicLong lookups = new AtomicLong();
    private final AtomicLong mismatches = new AtomicLong();

    private JarIndex(List<URL> order, List<Path> paths, Map<String, int[]> packages, Map<Path, Scanned> scanned) {
        this.order = order.toArray(URL[]::new);
        this.paths = paths.toArray(Path[]::new);
        this.packages = packages;
        this.scanned = scanned;
        this.single = new AtomicReferenceArray<>(this.order.length);
        this.prefixes = new String[this.order.length];
        this.bySource = new HashMap<>(this.order.length * 2);
        for (int i = 0; i < prefixes.length; i++) {
            String src = this.order[i].toExternalForm();
            prefixes[i] = "jar:" + src + "!/";
            bySource.putIfAbsent(src, i);
        }
    }

    /** Hand the scan metadata captured during indexing to {@code RewriteCache} and release our copy. */
    Map<Path, Scanned> takeScanned() {
        Map<Path, Scanned> out = scanned;
        scanned = null;
        return out == null ? Map.of() : out;
    }

    /** The index for these URLs, or null when it is off or cannot follow them exactly. */
    static JarIndex of(URL[] urls) {
        if (MODE.equals("off")) return null;
        try {
            var order = new ArrayList<URL>(urls.length);
            var paths = new ArrayList<Path>(urls.length);
            var packages = new HashMap<String, List<Integer>>(2048);
            var scanned = new HashMap<Path, Scanned>(urls.length * 2);
            var opened = new HashSet<String>(urls.length * 2);
            var pending = new java.util.ArrayDeque<URL>(urls.length);
            for (URL u : urls) pending.addLast(u);
            byte[] nameBuf = new byte[256];
            // URLClassPath keeps its unopened URLs in a stack: a jar's Class-Path URLs are pushed
            // in front of what was there, in their own order.
            while (!pending.isEmpty()) {
                URL url = pending.removeFirst();
                String key = noFragment(url);
                if (!opened.add(key)) continue;
                if (!url.getProtocol().equals("file")) return null;
                Path path;
                try {
                    path = Path.of(url.toURI());
                } catch (URISyntaxException | IllegalArgumentException notAFile) {
                    return null;
                }
                // A directory URL is a FileLoader's, not a jar's; a jar URL naming a directory
                // fails to open. Neither is indexed.
                if (url.getPath().endsWith("/") || Files.isDirectory(path)) return null;
                if (!Files.exists(path)) {
                    // URLClassPath skips a jar it cannot open (and opens it again if a later
                    // URL names it, which fails the same way).
                    opened.remove(key);
                    continue;
                }
                if (order.size() == MAX_JARS) return null;
                Path normalized = path.toAbsolutePath().normalize();
                int position = order.size();
                Integer boxedPos = position;
                order.add(url);
                paths.add(normalized);
                List<URL> classPath;
                try (var jar = new JarFile(path.toFile(), false)) {
                    var names = new CRC32();
                    long hash = Files.size(path);
                    String lastPkg = null;
                    for (var entries = jar.entries(); entries.hasMoreElements();) {
                        var entry = entries.nextElement();
                        String name = entry.getName();
                        int slash = name.lastIndexOf('/');
                        if (lastPkg == null || lastPkg.length() != slash + 1
                                || !name.regionMatches(0, lastPkg, 0, slash + 1)) {
                            lastPkg = slash < 0 ? "" : name.substring(0, slash + 1);
                            addPackage(packages, lastPkg, boxedPos);
                        }
                        if (slash == name.length() - 1 && slash >= 0) {
                            // A directory entry also answers its name without the slash (ZipFile.getEntry).
                            addPackage(packages, packageOf(name.substring(0, slash)), boxedPos);
                        }
                        if (name.startsWith(VERSIONS)) {
                            int vSlash = name.indexOf('/', VERSIONS.length());
                            if (vSlash > 0) add(packages, name.substring(vSlash + 1), boxedPos);
                        }
                        nameBuf = updateCrcUtf8(names, name, nameBuf);
                        hash = hash * 31 + entry.getCrc();
                        hash = hash * 31 + entry.getSize();
                    }
                    Manifest manifest = jar.getManifest();
                    String rawClassPath = manifest == null ? null
                            : manifest.getMainAttributes().getValue(Attributes.Name.CLASS_PATH);
                    scanned.put(normalized, new Scanned(hex(hash) + hex(names.getValue()),
                            rawClassPath == null ? "" : rawClassPath));
                    classPath = classPath(url, rawClassPath);
                }
                if (classPath == null) return null;
                for (int i = classPath.size() - 1; i >= 0; i--) {
                    pending.addFirst(classPath.get(i));
                }
            }
            var frozen = new HashMap<String, int[]>(packages.size() * 2);
            for (var entry : packages.entrySet()) {
                List<Integer> list = entry.getValue();
                int[] arr = new int[list.size()];
                for (int i = 0; i < arr.length; i++) arr[i] = list.get(i);
                frozen.put(entry.getKey(), arr);
            }
            return new JarIndex(order, paths, frozen, scanned);
        } catch (IOException | RuntimeException unreadable) {
            return null;
        }
    }

    private static String hex(long value) {
        var text = new char[16];
        for (int i = 15; i >= 0; i--) {
            text[i] = "0123456789abcdef".charAt((int) (value & 0xF));
            value >>>= 4;
        }
        return new String(text);
    }

    private static byte[] updateCrcUtf8(CRC32 crc, String name, byte[] buf) {
        int len = name.length();
        if (len > buf.length) buf = new byte[Math.max(len, buf.length * 2)];
        for (int i = 0; i < len; i++) {
            char c = name.charAt(i);
            if (c >= 0x80) {
                crc.update(name.getBytes(StandardCharsets.UTF_8));
                return buf;
            }
            buf[i] = (byte) c;
        }
        crc.update(buf, 0, len);
        return buf;
    }

    private static void add(Map<String, List<Integer>> packages, String entry, Integer position) {
        addPackage(packages, packageOf(entry), position);
        // A directory entry also answers its name without the slash (ZipFile.getEntry).
        if (entry.endsWith("/")) addPackage(packages, packageOf(entry.substring(0, entry.length() - 1)), position);
    }

    private static void addPackage(Map<String, List<Integer>> packages, String pkg, Integer position) {
        List<Integer> jars = packages.computeIfAbsent(pkg, k -> new ArrayList<>(1));
        if (jars.isEmpty() || !jars.get(jars.size() - 1).equals(position)) jars.add(position);
    }

    private static String packageOf(String name) {
        return name.substring(0, name.lastIndexOf('/') + 1);
    }

    /** {@code URLClassPath}'s key for a URL it has opened ({@code URLUtil.urlNoFragString}). */
    private static String noFragment(URL url) {
        var text = new StringBuilder();
        String protocol = url.getProtocol();
        if (protocol != null) text.append(protocol.toLowerCase(Locale.ROOT)).append("://");
        String host = url.getHost();
        if (host != null) {
            text.append(host.toLowerCase(Locale.ROOT));
            int port = url.getPort();
            if (port == -1) port = url.getDefaultPort();
            if (port != -1) text.append(':').append(port);
        }
        String file = url.getFile();
        if (file != null) text.append(file);
        return text.toString();
    }

    /**
     * The jars a jar's manifest {@code Class-Path} names, as {@code URLClassPath.JarLoader}
     * resolves them ({@code parseClassPath}, {@code tryResolveFile}); null when one is
     * malformed, which makes {@code URLClassPath} skip the whole jar.
     */
    @SuppressWarnings("deprecation")
    static List<URL> classPath(URL base, String value) {
        if (value == null) return List.of();
        var out = new ArrayList<URL>();
        var tokens = new StringTokenizer(value);
        while (tokens.hasMoreTokens()) {
            String entry = tokens.nextToken();
            URL resolved;
            try {
                resolved = new URL(base, entry);
            } catch (MalformedURLException malformed) {
                return null;
            }
            // A ':' may be a scheme or a drive letter; another scheme's URL is ignored.
            if (entry.indexOf(':') >= 0 && !resolved.getProtocol().equalsIgnoreCase("file")) continue;
            out.add(resolved);
        }
        return out;
    }

    /** {@code findResource(name)}'s answer, or {@link #UNKNOWN}. */
    URL find(String name) {
        if (closed) return UNKNOWN;
        finds.incrementAndGet();
        int[] jars = packages.get(packageOf(name));
        if (jars == null) return null;
        loaderLock.readLock().lock();
        try {
            if (closed) return UNKNOWN;
            for (int position : jars) {
                URL url = loader(position).findResource(name);
                if (url != null && url.toExternalForm().startsWith(prefixes[position])) return url;
            }
            return null;
        } finally {
            loaderLock.readLock().unlock();
        }
    }

    /** {@code findResources(name)}'s answer, or null to fall back to {@code URLClassLoader}. */
    Enumeration<URL> findAll(String name) {
        if (closed || name.isEmpty()) return null;
        int[] jars = packages.get(packageOf(name));
        if (jars == null) return Collections.emptyEnumeration();
        var found = new ArrayList<URL>(jars.length);
        loaderLock.readLock().lock();
        try {
            if (closed) return null;
            for (int position : jars) {
                URL url = loader(position).findResource(name);
                if (url != null && url.toExternalForm().startsWith(prefixes[position])) found.add(url);
            }
        } finally {
            loaderLock.readLock().unlock();
        }
        return Collections.enumeration(found);
    }

    /** {@link #find}, compared with what {@code URLClassLoader} answered ({@code check} mode). */
    URL check(String name, URL stock) {
        URL indexed = find(name);
        if (indexed == UNKNOWN) return stock;
        lookups.incrementAndGet();
        String a = indexed == null ? null : indexed.toExternalForm();
        String b = stock == null ? null : stock.toExternalForm();
        if (a == null ? b != null : !a.equals(b)) {
            mismatches.incrementAndGet();
            System.err.println("decaf-index MISMATCH " + name + " index=" + a + " stock=" + b);
        }
        return stock;
    }

    /** Every jar this index searches, in order; null once lookups go to {@code URLClassLoader}. */
    URL[] order() {
        return closed || checking() ? null : order.clone();
    }

    static boolean checking() {
        return MODE.equals("check");
    }

    long[] stats() {
        return new long[] {finds.get(), lookups.get(), mismatches.get(), order.length, packages.size()};
    }

    private URLClassLoader loader(int position) {
        URLClassLoader loader = single.get(position);
        if (loader != null) return loader;
        synchronized (single) {
            loader = single.get(position);
            if (loader == null) {
                loader = new URLClassLoader(new URL[] {order[position]}, null);
                single.set(position, loader);
            }
            return loader;
        }
    }

    /**
     * Read a resource from one of this loader's own jars through a small bounded LRU of
     * loader-scoped {@link JarFile}s (avoiding per-class {@code JarURLConnection} + {@code initCEN}
     * overhead while bounding native libzip memory and staying isolated from the JDK's shared jar
     * cache). Entry bytes are read before returning so LRU eviction never races with a reader.
     * Returns null when the URL is not a simple local jar entry so the caller falls back to
     * {@code ClassInputs.open}.
     */
    InputStream open(URL url) throws IOException {
        if (closed || !url.getProtocol().equals("jar")) return null;
        String text = url.toExternalForm();
        int bang = text.lastIndexOf("!/");
        if (bang < 0) return null;
        String entry = text.substring(bang + 2);
        if (entry.indexOf('%') >= 0) return null;
        Integer position = bySource.get(text.substring("jar:".length(), bang));
        if (position == null) return null;
        byte[] data;
        synchronized (openJars) {
            if (closed) return null;
            JarFile jf = openJars.get(position);
            if (jf == null) {
                jf = new JarFile(paths[position].toFile(), false, ZipFile.OPEN_READ, JarFile.runtimeVersion());
                openJars.put(position, jf);
                if (openJars.size() > MAX_OPEN_JARS) {
                    var eldest = openJars.entrySet().iterator();
                    JarFile evicted = eldest.next().getValue();
                    eldest.remove();
                    try {
                        evicted.close();
                    } catch (IOException ignored) {
                        // Evicted read-only jar handle.
                    }
                }
            }
            JarEntry je = jf.getJarEntry(entry);
            if (je == null) return null;
            try (InputStream in = jf.getInputStream(je)) {
                data = in.readAllBytes();
            }
        }
        return new ByteArrayInputStream(data);
    }

    int openJarCount() {
        synchronized (openJars) {
            return openJars.size();
        }
    }

    /** Close idle per-jar loaders and open JarFile handles so their ZIP CEN tables can be freed. */
    void releaseIdleLoaders() {
        synchronized (openJars) {
            for (JarFile jf : openJars.values()) {
                try {
                    jf.close();
                } catch (IOException ignored) {
                    // Read-only jar handle; reopened on demand.
                }
            }
            openJars.clear();
        }
        loaderLock.writeLock().lock();
        try {
            synchronized (single) {
                for (int i = 0; i < single.length(); i++) {
                    URLClassLoader loader = single.getAndSet(i, null);
                    if (loader == null) continue;
                    try {
                        loader.close();
                    } catch (IOException ignored) {
                        // Read-only single-jar loader; recreated on demand in loader(position).
                    }
                }
            }
        } finally {
            loaderLock.writeLock().unlock();
        }
    }

    /** From now on every lookup goes to {@code URLClassLoader} ({@link #UNKNOWN}). */
    void close() throws IOException {
        IOException first = null;
        loaderLock.writeLock().lock();
        try {
            closed = true;
            synchronized (single) {
                for (int i = 0; i < single.length(); i++) {
                    URLClassLoader loader = single.getAndSet(i, null);
                    if (loader == null) continue;
                    try {
                        loader.close();
                    } catch (IOException e) {
                        if (first == null) first = e;
                    }
                }
            }
        } finally {
            loaderLock.writeLock().unlock();
        }
        synchronized (openJars) {
            for (JarFile jf : openJars.values()) {
                try {
                    jf.close();
                } catch (IOException e) {
                    if (first == null) first = e;
                }
            }
            openJars.clear();
        }
        if (first != null) throw first;
    }
}
