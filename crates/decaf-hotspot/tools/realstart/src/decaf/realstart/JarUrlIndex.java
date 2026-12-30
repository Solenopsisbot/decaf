package decaf.realstart;

import java.io.File;
import java.io.IOException;
import java.net.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.jar.Attributes;
import java.util.jar.JarFile;
import java.util.jar.Manifest;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Exact O(1) resource-name -> first-URL index for a URLClassLoader holding many
 * local jar files, preserving exact URLClassPath insertion order and Java 25
 * Multi-Release Jar (MRJ) semantics.
 *
 * Non-jar / directory / non-file URLs are handled conservatively: any resource
 * lookup that does not hit a jar strictly BEFORE the first non-jar URL falls
 * back to super.findResource(name) so behaviour is always identical to
 * URLClassLoader.
 */
public final class JarUrlIndex {
    private static final int RUNTIME_FEATURE = Runtime.version().feature();
    private static final String MR_PREFIX = "META-INF/versions/";

    private final List<URL> urls = new ArrayList<>();
    private int indexedCount = 0;
    // Earliest URL index that is NOT a local regular jar file (or failed to index).
    // Any lookup that matches an entry at jarIdx < firstOpaqueIdx is guaranteed exact;
    // otherwise we fall back to super.findResource(name).
    private int firstOpaqueIdx = Integer.MAX_VALUE;
    // Maps normalized entry name -> first jar URL index containing it.
    private final HashMap<String, Integer> entryToJarIdx = new HashMap<>(65536);
    // Optional override for Multi-Release Jar entries: entry name -> actual entry path inside that jar
    // (Wait: URLClassPath.JarLoader returns jar:file:...!/<name> for MRJ entries when using JarURLConnection,
    // OR jar:file:...!/META-INF/versions/N/<name>? We track MRJ entries explicitly and mark only the
    // specific MRJ-overridden names as fallback so all non-MRJ names stay O(1)!)
    private final HashSet<String> mrjFallbackNames = new HashSet<>();
    private final ArrayList<String> jarUrlPrefix = new ArrayList<>();
    private volatile boolean dirty = false;

    public synchronized void addUrl(URL url) {
        if (url == null) return;
        urls.add(url);
        dirty = true;
    }

    public synchronized void addUrls(URL[] initialUrls) {
        if (initialUrls == null) return;
        for (URL u : initialUrls) {
            if (u != null) {
                urls.add(u);
                dirty = true;
            }
        }
    }

    /**
     * Resolves a resource name identically to URLClassLoader.findResource(name).
     * Returns:
     *   - a non-null URL when guaranteed to be the exact first match
     *   - ABSENT sentinel when guaranteed not to exist in any indexed URL (and no opaque URLs exist)
     *   - null when the caller MUST fall back to super.findResource(name)
     */
    public static final URL ABSENT;
    static {
        try {
            ABSENT = URI.create("file:///__decaf_realstart_absent__").toURL();
        } catch (MalformedURLException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    public URL findResource(String name) {
        if (name == null || name.isEmpty()) return null;
        // Delegate any unusual path syntax directly to URLClassLoader
        if (name.startsWith("/") || name.contains("..") || name.indexOf('#') >= 0
                || name.indexOf('?') >= 0 || name.indexOf('%') >= 0 || name.indexOf(' ') >= 0
                || name.indexOf('\\') >= 0) {
            return null;
        }
        if (dirty) {
            ensureIndexed();
        }
        Integer idx;
        String prefix;
        int opaque;
        synchronized (this) {
            if (mrjFallbackNames.contains(name)) {
                return null;
            }
            opaque = firstOpaqueIdx;
            idx = entryToJarIdx.get(name);
            if (idx == null) {
                return opaque == Integer.MAX_VALUE ? ABSENT : null;
            }
            if (idx >= opaque) {
                return null;
            }
            prefix = jarUrlPrefix.get(idx);
        }
        try {
            return URI.create(prefix + name).toURL();
        } catch (Throwable t) {
            return null;
        }
    }

    public synchronized int indexedUrlCount() {
        ensureIndexed();
        return indexedCount;
    }

    public synchronized int entryCount() {
        ensureIndexed();
        return entryToJarIdx.size();
    }

    private synchronized void ensureIndexed() {
        if (!dirty) return;
        int start = indexedCount;
        int end = urls.size();
        if (start >= end) {
            dirty = false;
            return;
        }
        int batch = end - start;
        List<List<String>> scanned = new ArrayList<>(Collections.nCopies(batch, null));
        List<List<String>> mrjNames = new ArrayList<>(Collections.nCopies(batch, null));
        String[] prefixes = new String[batch];
        boolean[] opaque = new boolean[batch];

        // Parallel scan of new jar central directories when batch is large enough
        if (batch >= 8) {
            int threads = Math.min(Math.max(2, Runtime.getRuntime().availableProcessors()), 4);
            ExecutorService pool = Executors.newFixedThreadPool(threads, r -> {
                Thread t = new Thread(r, "realstart-jarindex");
                t.setDaemon(true);
                return t;
            });
            List<Future<?>> futs = new ArrayList<>(batch);
            for (int i = 0; i < batch; i++) {
                final int slot = i;
                final URL u = urls.get(start + i);
                futs.add(pool.submit(() -> scanOne(u, slot, scanned, mrjNames, prefixes, opaque)));
            }
            for (Future<?> f : futs) {
                try { f.get(); } catch (Exception e) { /* handled via opaque flag */ }
            }
            pool.shutdown();
        } else {
            for (int i = 0; i < batch; i++) {
                scanOne(urls.get(start + i), i, scanned, mrjNames, prefixes, opaque);
            }
        }

        // Merge in exact URL insertion order so first jar always wins
        for (int i = 0; i < batch; i++) {
            int absIdx = start + i;
            jarUrlPrefix.add(prefixes[i]);
            if (opaque[i] || scanned.get(i) == null) {
                if (absIdx < firstOpaqueIdx) firstOpaqueIdx = absIdx;
                continue;
            }
            if (absIdx >= firstOpaqueIdx) continue;
            List<String> mrj = mrjNames.get(i);
            if (mrj != null) {
                mrjFallbackNames.addAll(mrj);
            }
            for (String entryName : scanned.get(i)) {
                entryToJarIdx.putIfAbsent(entryName, absIdx);
            }
        }
        indexedCount = end;
        dirty = false;
    }

    private static void scanOne(URL u, int slot, List<List<String>> scanned, List<List<String>> mrjNames,
                                String[] prefixes, boolean[] opaque) {
        if (!"file".equalsIgnoreCase(u.getProtocol())) {
            opaque[slot] = true;
            return;
        }
        Path p;
        try {
            p = Path.of(u.toURI());
        } catch (Throwable t) {
            opaque[slot] = true;
            return;
        }
        if (!Files.isRegularFile(p)) {
            opaque[slot] = true;
            return;
        }
        String ext = u.toExternalForm();
        if (ext.indexOf('!') >= 0 || ext.indexOf('#') >= 0 || ext.indexOf('?') >= 0) {
            opaque[slot] = true;
            return;
        }
        try (ZipFile zf = new ZipFile(p.toFile())) {
            boolean multiRelease = false;
            ZipEntry mfEntry = zf.getEntry(JarFile.MANIFEST_NAME);
            if (mfEntry != null) {
                try (var in = zf.getInputStream(mfEntry)) {
                    Manifest mf = new Manifest(in);
                    Attributes main = mf.getMainAttributes();
                    String cp = main.getValue(Attributes.Name.CLASS_PATH);
                    if (cp != null && !cp.isBlank()) {
                        // Only mark opaque if any Manifest Class-Path target actually exists on disk!
                        Path parent = p.getParent();
                        for (String tok : cp.trim().split("\\s+")) {
                            if (tok.isEmpty()) continue;
                            try {
                                Path resolved = parent != null ? parent.resolve(tok).normalize() : Path.of(tok);
                                if (Files.exists(resolved)) {
                                    opaque[slot] = true;
                                    return;
                                }
                            } catch (Throwable ignored) {
                                opaque[slot] = true;
                                return;
                            }
                        }
                    }
                    String mr = main.getValue("Multi-Release");
                    if ("true".equalsIgnoreCase(mr)) {
                        multiRelease = true;
                    }
                }
            }
            List<String> names = new ArrayList<>(Math.min(zf.size(), 4096));
            List<String> mrj = multiRelease ? new ArrayList<>() : null;
            Enumeration<? extends ZipEntry> en = zf.entries();
            while (en.hasMoreElements()) {
                ZipEntry ze = en.nextElement();
                String zn = ze.getName();
                if (ze.isDirectory()) continue;
                names.add(zn);
                if (multiRelease && zn.startsWith(MR_PREFIX)) {
                    int slash = zn.indexOf('/', MR_PREFIX.length());
                    if (slash > MR_PREFIX.length() && slash + 1 < zn.length()) {
                        String verStr = zn.substring(MR_PREFIX.length(), slash);
                        try {
                            int v = Integer.parseInt(verStr);
                            if (v >= 9 && v <= RUNTIME_FEATURE) {
                                mrj.add(zn.substring(slash + 1));
                            }
                        } catch (NumberFormatException ignored) {}
                    }
                }
            }
            prefixes[slot] = "jar:" + ext + "!/";
            scanned.set(slot, names);
            if (mrj != null && !mrj.isEmpty()) {
                mrjNames.set(slot, mrj);
            }
        } catch (Throwable t) {
            opaque[slot] = true;
        }
    }
}
