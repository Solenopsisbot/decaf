package decaf.rt;

import java.io.IOException;
import java.net.MalformedURLException;
import java.net.URISyntaxException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.StringTokenizer;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReferenceArray;
import java.util.jar.Attributes;
import java.util.jar.JarFile;
import java.util.jar.Manifest;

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

    /** Package (internal, with its trailing {@code /}; {@code ""} for the root) to jar positions. */
    private final Map<String, int[]> packages;
    /** One loader per jar of {@link #order}, made on first use. */
    private final AtomicReferenceArray<URLClassLoader> single;
    private final URL[] order;
    private final String[] prefixes;
    private volatile boolean closed;
    /** {@link #find} answers given; in check mode, those compared, and the differences. */
    private final AtomicLong finds = new AtomicLong();
    private final AtomicLong lookups = new AtomicLong();
    private final AtomicLong mismatches = new AtomicLong();

    private JarIndex(List<URL> order, Map<String, int[]> packages) {
        this.order = order.toArray(URL[]::new);
        this.packages = packages;
        this.single = new AtomicReferenceArray<>(this.order.length);
        this.prefixes = new String[this.order.length];
        for (int i = 0; i < prefixes.length; i++) prefixes[i] = "jar:" + this.order[i] + "!/";
    }

    /** The index for these URLs, or null when it is off or cannot follow them exactly. */
    static JarIndex of(URL[] urls) {
        if (MODE.equals("off")) return null;
        try {
            var order = new ArrayList<URL>();
            var packages = new HashMap<String, List<Integer>>();
            var opened = new HashSet<String>();
            var pending = new ArrayList<URL>(Arrays.asList(urls));
            // URLClassPath keeps its unopened URLs in a stack: a jar's Class-Path URLs are pushed
            // in front of what was there, in their own order.
            while (!pending.isEmpty()) {
                URL url = pending.remove(0);
                if (!opened.add(noFragment(url))) continue;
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
                    opened.remove(noFragment(url));
                    continue;
                }
                if (order.size() == MAX_JARS) return null;
                int position = order.size();
                order.add(url);
                List<URL> classPath;
                try (var jar = new JarFile(path.toFile(), false)) {
                    for (var entries = jar.entries(); entries.hasMoreElements();) {
                        String name = entries.nextElement().getName();
                        add(packages, name, position);
                        if (name.startsWith(VERSIONS)) {
                            int slash = name.indexOf('/', VERSIONS.length());
                            if (slash > 0) add(packages, name.substring(slash + 1), position);
                        }
                    }
                    classPath = classPath(url, jar);
                }
                if (classPath == null) return null;
                pending.addAll(0, classPath);
            }
            var frozen = new HashMap<String, int[]>(packages.size() * 2);
            packages.forEach((pkg, list) -> frozen.put(pkg, list.stream().mapToInt(Integer::intValue).toArray()));
            return new JarIndex(order, frozen);
        } catch (IOException | RuntimeException unreadable) {
            return null;
        }
    }

    private static void add(Map<String, List<Integer>> packages, String entry, int position) {
        addPackage(packages, packageOf(entry), position);
        // A directory entry also answers its name without the slash (ZipFile.getEntry).
        if (entry.endsWith("/")) addPackage(packages, packageOf(entry.substring(0, entry.length() - 1)), position);
    }

    private static void addPackage(Map<String, List<Integer>> packages, String pkg, int position) {
        List<Integer> jars = packages.computeIfAbsent(pkg, k -> new ArrayList<>(1));
        if (jars.isEmpty() || jars.get(jars.size() - 1) != position) jars.add(position);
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
    private static List<URL> classPath(URL base, JarFile jar) throws IOException {
        Manifest manifest = jar.getManifest();
        String value = manifest == null ? null : manifest.getMainAttributes().getValue(Attributes.Name.CLASS_PATH);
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
        for (int position : jars) {
            URL url = loader(position).findResource(name);
            if (url != null && url.toExternalForm().startsWith(prefixes[position])) return url;
        }
        return null;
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

    /** From now on every lookup goes to {@code URLClassLoader} ({@link #UNKNOWN}). */
    void close() throws IOException {
        closed = true;
        IOException first = null;
        synchronized (single) {
            for (int i = 0; i < single.length(); i++) {
                URLClassLoader loader = single.get(i);
                if (loader == null) continue;
                try {
                    loader.close();
                } catch (IOException e) {
                    if (first == null) first = e;
                }
            }
        }
        if (first != null) throw first;
    }
}
