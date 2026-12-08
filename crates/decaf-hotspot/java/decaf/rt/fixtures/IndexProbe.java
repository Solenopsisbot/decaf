package decaf.rt;

import decaf.rt.sandbox.ClassInputs;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Enumeration;
import java.util.List;
import java.util.TreeSet;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.jar.Attributes;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.jar.JarOutputStream;
import java.util.jar.Manifest;
import java.util.stream.Stream;

import static java.lang.constant.ConstantDescs.CD_int;

/**
 * Scale-2: {@link JarIndex} answers exactly what {@code URLClassLoader.findResource} answers.
 *
 * <p>{@code IndexProbe DIR [CORPUS]} writes crafted jars under DIR (manifest Class-Path chains
 * with an absent jar, another scheme, a duplicate and a cycle; directory entries; a multi-release
 * jar with a versioned-only class; one name in several jars) and, for several class path orders,
 * asks both for every entry name of every jar, each name without its trailing slash, each
 * versioned name without its version prefix, and names no jar has. With CORPUS, every jar in that
 * directory is one more class path, in name order and reversed. It also checks the cases the index
 * must refuse to follow (a directory on the class path). Exit status 0 means no difference.
 */
public final class IndexProbe {
    private static int compared;

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        Files.createDirectories(dir.resolve("sub"));
        Path a = jar(dir.resolve("a.jar"), "c.jar missing.jar  sub/d.jar\thttp://example.invalid/x.jar", false,
                "a/A.class", "shared/S.class", "dir/", "dir/inner.txt", "root.txt", "space name/x.txt",
                "dollar/A$1.class", "unicode/café.txt");
        Path b = jar(dir.resolve("b.jar"), "a.jar", false, "shared/S.class", "b/B.class", "a/A.class", "root.txt");
        Path c = jar(dir.resolve("c.jar"), "b.jar ../" + dir.getFileName() + "/c.jar", false, "c/C.class",
                "shared/S.class");
        Path d = jar(dir.resolve("sub/d.jar"), null, false, "d/D.class", "root.txt", "dir/other.txt");
        Path mr = jar(dir.resolve("mr.jar"), null, true, "META-INF/versions/9/mr/Only.class", "mr/Both.class",
                "META-INF/versions/11/mr/Both.class", "META-INF/versions/99/mr/Future.class", "mr/");
        Path dirs = jar(dir.resolve("dirs.jar"), null, false, "x/y/", "x/y/z.txt", "x/w//");
        List<List<Path>> orders = new ArrayList<>(List.of(
                List.of(a, b), List.of(b, a), List.of(c), List.of(mr, a, dirs), List.of(dirs, mr, d, c),
                List.of(a, a, b), List.of(d, a)));
        if (args.length > 1) {
            try (Stream<Path> jars = Files.list(Path.of(args[1]))) {
                List<Path> corpus = jars.filter(p -> p.toString().endsWith(".jar")).sorted().toList();
                orders.add(corpus);
                orders.add(corpus.reversed());
            }
        }
        for (List<Path> order : orders) compare(order);
        checkMultiReleaseOpen(mr);
        checkLruAndPostRelease(dir);
        checkResourceStream(dir, a, b, c, d, mr, dirs);
        checkConcurrentReleaseRace(dir);
        // A directory on the class path is a FileLoader's: the index stays off.
        Files.createDirectories(dir.resolve("classes/a"));
        URL[] withDirectory = {a.toUri().toURL(), dir.resolve("classes").toUri().toURL()};
        if (JarIndex.of(withDirectory) != null) throw new AssertionError("index over a directory");
        System.out.println("index probe: " + orders.size() + " class paths, " + compared + " lookups, identical");
    }

    private static Path jar(Path path, String classPath, boolean multiRelease, String... entries) throws IOException {
        var manifest = new Manifest();
        manifest.getMainAttributes().put(Attributes.Name.MANIFEST_VERSION, "1.0");
        if (classPath != null) manifest.getMainAttributes().put(Attributes.Name.CLASS_PATH, classPath);
        if (multiRelease) manifest.getMainAttributes().put(Attributes.Name.MULTI_RELEASE, "true");
        try (OutputStream file = Files.newOutputStream(path); var out = new JarOutputStream(file, manifest)) {
            for (String entry : entries) {
                out.putNextEntry(new JarEntry(entry));
                if (!entry.endsWith("/")) out.write(entry.getBytes(java.nio.charset.StandardCharsets.UTF_8));
                out.closeEntry();
            }
        }
        return path;
    }

    private static void compare(List<Path> order) throws Exception {
        URL[] urls = new URL[order.size()];
        for (int i = 0; i < urls.length; i++) urls[i] = order.get(i).toUri().toURL();
        JarIndex index = JarIndex.of(urls);
        if (index == null) throw new AssertionError("no index for " + order);
        var names = new TreeSet<String>(List.of("", "/", "nope/X.class", "a", "a/", "dir", "dir/", "x", "x/y",
                "x/w", "x/w/", "mr/Only.class", "mr/Future.class", "META-INF/MANIFEST.MF", "META-INF/",
                "space name/x.txt", "dollar/A$1.class", "unicode/café.txt", "missing.jar"));
        for (Path path : order) {
            try (var jar = new JarFile(path.toFile())) {
                for (Enumeration<JarEntry> e = jar.entries(); e.hasMoreElements();) {
                    String name = e.nextElement().getName();
                    names.add(name);
                    if (name.endsWith("/")) names.add(name.substring(0, name.length() - 1));
                    if (name.startsWith("META-INF/versions/")) {
                        int slash = name.indexOf('/', "META-INF/versions/".length());
                        if (slash > 0) names.add(name.substring(slash + 1));
                    }
                    names.add(name + "x");
                }
            }
        }
        try (var stock = new URLClassLoader(urls, null)) {
            for (String name : names) {
                URL expected = stock.findResource(name);
                URL actual = index.find(name);
                String want = expected == null ? null : expected.toExternalForm();
                String got = actual == null ? null : actual.toExternalForm();
                compared++;
                if (actual == JarIndex.UNKNOWN || (want == null ? got != null : !want.equals(got))) {
                    throw new AssertionError(order + " " + name + ": index " + got + ", URLClassLoader " + want);
                }
                Enumeration<URL> actualAll = index.findAll(name);
                if (name.isEmpty()) {
                    if (actualAll != null) {
                        throw new AssertionError("findAll(\"\") must return null for URLClassLoader fallback");
                    }
                    continue;
                }
                if (actualAll == null) {
                    throw new AssertionError(order + " " + name + ": findAll returned null");
                }
                List<String> wantAll = urlsToStrings(stock.findResources(name));
                List<String> gotAll = urlsToStrings(actualAll);
                compared++;
                if (!wantAll.equals(gotAll)) {
                    throw new AssertionError(order + " findAll(" + name + "): index " + gotAll
                            + ", URLClassLoader " + wantAll);
                }
            }
        } finally {
            index.close();
        }
    }

    private static List<String> urlsToStrings(Enumeration<URL> urls) {
        var out = new ArrayList<String>();
        while (urls.hasMoreElements()) out.add(urls.nextElement().toExternalForm());
        return out;
    }

    /** Multi-release jar: open(URL) must serve the runtime version's entry, matching ClassInputs.open. */
    @SuppressWarnings("deprecation")
    private static void checkMultiReleaseOpen(Path mr) throws Exception {
        URL mrUrl = mr.toUri().toURL();
        JarIndex index = JarIndex.of(new URL[] {mrUrl});
        if (index == null) throw new AssertionError("no index for multi-release jar");
        try {
            for (String name : List.of("mr/Both.class", "mr/Only.class")) {
                URL found = index.find(name);
                if (found == null) throw new AssertionError("missing MR entry: " + name);
                byte[] viaIndex = readAll(index.open(found));
                byte[] viaStock = readAll(ClassInputs.open(found));
                if (!Arrays.equals(viaIndex, viaStock)) {
                    throw new AssertionError("MR open mismatch for " + name + ": "
                            + new String(viaIndex, StandardCharsets.UTF_8) + " vs "
                            + new String(viaStock, StandardCharsets.UTF_8));
                }
                String text = new String(viaIndex, StandardCharsets.UTF_8);
                String expected = name.equals("mr/Both.class")
                        ? "META-INF/versions/11/mr/Both.class"
                        : "META-INF/versions/9/mr/Only.class";
                if (!text.equals(expected)) {
                    throw new AssertionError("MR entry resolved wrong version for " + name + ": " + text);
                }
            }
            // Explicit unversioned jar URL must also resolve to the runtime version's entry.
            URL unversioned = new URL("jar:" + mrUrl.toExternalForm() + "!/mr/Both.class");
            String resolved = new String(readAll(index.open(unversioned)), StandardCharsets.UTF_8);
            if (!resolved.equals("META-INF/versions/11/mr/Both.class")) {
                throw new AssertionError("MR unversioned URL resolved wrong version: " + resolved);
            }
            if (index.find("mr/Future.class") != null) {
                throw new AssertionError("MR future version (99) should not be visible");
            }
        } finally {
            index.close();
        }
    }

    /** LRU eviction past 16 open JarFiles, plus class and resource loading after releaseIdleLoaders(). */
    private static void checkLruAndPostRelease(Path dir) throws Exception {
        Path lruDir = Files.createDirectories(dir.resolve("lru"));
        int total = 20;
        Path[] jarPaths = new Path[total];
        URL[] urls = new URL[total];
        String[] pathStrings = new String[total];
        var cf = ClassFile.of();
        for (int i = 0; i < total; i++) {
            jarPaths[i] = lruDir.resolve("lru-" + i + ".jar");
            int answer = 100 + i;
            byte[] cls = cf.build(ClassDesc.of("lru.P" + i + ".Loaded"), cb -> cb
                    .withFlags(ClassFile.ACC_PUBLIC)
                    .withMethodBody("answer", MethodTypeDesc.of(CD_int),
                            ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                            code -> code.sipush(answer).ireturn()));
            try (OutputStream out = Files.newOutputStream(jarPaths[i]);
                 var jar = new JarOutputStream(out)) {
                jar.putNextEntry(new JarEntry("p" + i + "/data.txt"));
                jar.write(("jar-" + i).getBytes(StandardCharsets.UTF_8));
                jar.closeEntry();
                jar.putNextEntry(new JarEntry("common/shared.txt"));
                jar.write(("shared-" + i).getBytes(StandardCharsets.UTF_8));
                jar.closeEntry();
                jar.putNextEntry(new JarEntry("lru/P" + i + "/Loaded.class"));
                jar.write(cls);
                jar.closeEntry();
            }
            urls[i] = jarPaths[i].toUri().toURL();
            pathStrings[i] = jarPaths[i].toString();
        }
        JarIndex index = JarIndex.of(urls);
        if (index == null) throw new AssertionError("no index for 20 LRU jars");
        try {
            // Read all 20 jars through open(URL), forcing LRU eviction past MAX_OPEN_JARS (16).
            for (int i = 0; i < total; i++) {
                URL u = index.find("p" + i + "/data.txt");
                if (u == null) throw new AssertionError("missing p" + i + "/data.txt");
                String body = new String(readAll(index.open(u)), StandardCharsets.UTF_8);
                if (!body.equals("jar-" + i)) throw new AssertionError("wrong body for jar " + i + ": " + body);
                if (index.openJarCount() > 16) {
                    throw new AssertionError("openJarCount exceeded 16: " + index.openJarCount());
                }
            }
            if (index.openJarCount() != 16) {
                throw new AssertionError("expected 16 cached open jars after 20 opens, got " + index.openJarCount());
            }
            // Re-read evicted earliest jars (0..5) to verify transparent reopen and bounded size.
            for (int i = 0; i < 6; i++) {
                URL u = index.find("p" + i + "/data.txt");
                String body = new String(readAll(index.open(u)), StandardCharsets.UTF_8);
                if (!body.equals("jar-" + i)) throw new AssertionError("reopen failed for jar " + i + ": " + body);
                if (index.openJarCount() > 16) {
                    throw new AssertionError("openJarCount exceeded 16 on reopen: " + index.openJarCount());
                }
            }
            // Release all idle loaders & JarFile handles, then verify find/findAll/open still work.
            index.releaseIdleLoaders();
            if (index.openJarCount() != 0) {
                throw new AssertionError("releaseIdleLoaders left open jars: " + index.openJarCount());
            }
            for (int i = 0; i < total; i++) {
                URL u = index.find("p" + i + "/data.txt");
                if (u == null) throw new AssertionError("post-release find null for jar " + i);
                String body = new String(readAll(index.open(u)), StandardCharsets.UTF_8);
                if (!body.equals("jar-" + i)) throw new AssertionError("post-release open mismatch for jar " + i);
            }
            List<String> allCommon = urlsToStrings(index.findAll("common/shared.txt"));
            if (allCommon.size() != total) {
                throw new AssertionError("post-release findAll count: " + allCommon.size());
            }
        } finally {
            index.close();
        }
        // End-to-end ModClassLoader class & resource loading after releaseStartupCaches().
        Path facts = Files.writeString(lruDir.resolve("facts"), "");
        String oldCache = System.setProperty("decaf.rewrite.cache", "off");
        try (var loader = new ModClassLoader(pathStrings, facts.toString(), IndexProbe.class.getClassLoader())) {
            Class<?> before = loader.loadClass("lru.P0.Loaded");
            if ((int) before.getMethod("answer").invoke(null) != 100) {
                throw new AssertionError("wrong answer before release");
            }
            loader.releaseStartupCaches();
            Class<?> after = loader.loadClass("lru.P19.Loaded");
            if ((int) after.getMethod("answer").invoke(null) != 119) {
                throw new AssertionError("wrong answer after release");
            }
            if (loader.openJarCount() == 0) {
                throw new AssertionError("expected class loading to open through JarIndex");
            }
            loader.releaseStartupCaches();
            if (loader.openJarCount() != 0) {
                throw new AssertionError("releaseStartupCaches left open jars: " + loader.openJarCount());
            }
            try (InputStream in = loader.getResourceAsStream("p7/data.txt")) {
                if (in == null || !new String(in.readAllBytes(), StandardCharsets.UTF_8).equals("jar-7")) {
                    throw new AssertionError("resource stream failed after releaseStartupCaches");
                }
            }
            if (loader.openJarCount() != 0) {
                throw new AssertionError("getResourceAsStream must not retain JarIndex handles: " + loader.openJarCount());
            }
            List<String> foundResources = urlsToStrings(loader.findResources("common/shared.txt"));
            if (foundResources.size() != total) {
                throw new AssertionError("ModClassLoader.findResources after release: " + foundResources.size());
            }
        } finally {
            if (oldCache == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", oldCache);
        }
    }

    /**
     * ModClassLoader.getResourceAsStream must stay JDK-exact: same stream implementation class
     * (e.g. JarURLConnection$JarURLInputStream), same markSupported(), same available(), same
     * bytes, and read-after-loader.close() throwing IOException: Stream closed just like a plain
     * URLClassLoader over the same jars.
     */
    private static void checkResourceStream(
            Path dir, Path a, Path b, Path c, Path d, Path mr, Path dirs) throws Exception {
        Path parDir = Files.createDirectories(dir.resolve("stream"));
        var pack = List.of(mr, dirs, a, b, c, d);
        Path facts = Files.writeString(parDir.resolve("facts"), "");
        String[] jarStrings = pack.stream().map(Path::toString).toArray(String[]::new);
        URL[] jarUrls = new URL[pack.size()];
        for (int i = 0; i < pack.size(); i++) jarUrls[i] = pack.get(i).toUri().toURL();
        ClassLoader parent = IndexProbe.class.getClassLoader();
        String oldCache = System.setProperty("decaf.rewrite.cache", "off");
        try {
            try (var loader = new ModClassLoader(jarStrings, facts.toString(), parent);
                 var stock = new URLClassLoader(jarUrls, parent)) {
                boolean modNpe = false;
                try {
                    loader.getResourceAsStream(null);
                } catch (NullPointerException expected) {
                    modNpe = true;
                }
                boolean stockNpe = false;
                try {
                    stock.getResourceAsStream(null);
                } catch (NullPointerException expected) {
                    stockNpe = true;
                }
                if (!modNpe || !stockNpe) throw new AssertionError("getResourceAsStream(null) must throw NPE");
                if (loader.getResourceAsStream("no/such/resource.txt") != null
                        || stock.getResourceAsStream("no/such/resource.txt") != null) {
                    throw new AssertionError("missing resource must return null");
                }
                // Compare stream class, markSupported(), available(), and bytes against plain URLClassLoader.
                assertStreamMatchesJdk(loader, stock, "a/A.class", "a/A.class");
                assertStreamMatchesJdk(loader, stock, "mr/Both.class", "META-INF/versions/11/mr/Both.class");
                assertStreamMatchesJdk(loader, stock, "space name/x.txt", "space name/x.txt");
                assertStreamMatchesJdk(loader, stock, "unicode/café.txt", "unicode/café.txt");
                assertStreamMatchesJdk(loader, stock, "dir/", "");
                // Parent resource stream (jrt:) also matches JDK class, markSupported, available, bytes.
                try (InputStream modIn = loader.getResourceAsStream("java/lang/Object.class");
                     InputStream stockIn = stock.getResourceAsStream("java/lang/Object.class")) {
                    if (modIn == null || stockIn == null) throw new AssertionError("parent resource stream null");
                    if (modIn.getClass() != stockIn.getClass()) {
                        throw new AssertionError("parent stream class mismatch: " + modIn.getClass() + " vs " + stockIn.getClass());
                    }
                    if (modIn.markSupported() != stockIn.markSupported()) {
                        throw new AssertionError("parent markSupported mismatch");
                    }
                    if (modIn.available() != stockIn.available()) {
                        throw new AssertionError("parent available mismatch: " + modIn.available() + " vs " + stockIn.available());
                    }
                    if (!Arrays.equals(modIn.readAllBytes(), stockIn.readAllBytes())) {
                        throw new AssertionError("parent resource bytes mismatch");
                    }
                }
                loader.releaseStartupCaches();
                if (loader.openJarCount() != 0) {
                    throw new AssertionError("openJarCount after release: " + loader.openJarCount());
                }
                assertStreamMatchesJdk(loader, stock, "d/D.class", "d/D.class");
            }

            // Read-after-loader.close(): open streams on both loaders, read 1 byte, close both
            // loaders, and assert subsequent reads fail identically with IOException (Stream closed).
            var modLoader = new ModClassLoader(jarStrings, facts.toString(), parent);
            var stockLoader = new URLClassLoader(jarUrls, parent);
            InputStream modHeld = modLoader.getResourceAsStream("a/A.class");
            InputStream stockHeld = stockLoader.getResourceAsStream("a/A.class");
            if (modHeld == null || stockHeld == null) {
                throw new AssertionError("expected non-null streams before close");
            }
            if (modHeld.getClass() != stockHeld.getClass()) {
                throw new AssertionError("held stream class mismatch: " + modHeld.getClass() + " vs " + stockHeld.getClass());
            }
            if (modHeld.markSupported() || stockHeld.markSupported()) {
                throw new AssertionError("jar resource stream must report markSupported() == false");
            }
            int b1 = modHeld.read();
            int b2 = stockHeld.read();
            if (b1 != b2 || b1 < 0) {
                throw new AssertionError("first byte mismatch before close: " + b1 + " vs " + b2);
            }
            modLoader.close();
            stockLoader.close();
            IOException modErr = expectIoException(modHeld);
            IOException stockErr = expectIoException(stockHeld);
            if (modErr.getClass() != stockErr.getClass()) {
                throw new AssertionError("read-after-close exception class mismatch: "
                        + modErr.getClass() + " vs " + stockErr.getClass());
            }
            if (!"Stream closed".equals(modErr.getMessage()) || !"Stream closed".equals(stockErr.getMessage())) {
                throw new AssertionError("read-after-close message mismatch: mod=" + modErr.getMessage()
                        + " stock=" + stockErr.getMessage());
            }
        } finally {
            if (oldCache == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", oldCache);
        }
    }

    private static IOException expectIoException(InputStream in) {
        try {
            int next = in.read();
            throw new AssertionError("expected IOException after loader.close(), read returned " + next);
        } catch (IOException expected) {
            return expected;
        }
    }

    private static void assertStreamMatchesJdk(
            ModClassLoader loader, URLClassLoader stock, String name, String expected) throws IOException {
        try (InputStream modIn = loader.getResourceAsStream(name);
             InputStream stockIn = stock.getResourceAsStream(name)) {
            if (modIn == null || stockIn == null) {
                throw new AssertionError("null stream for " + name + ": mod=" + modIn + " stock=" + stockIn);
            }
            if (modIn.getClass() != stockIn.getClass()) {
                throw new AssertionError("stream class mismatch for " + name + ": mod="
                        + modIn.getClass().getName() + " stock=" + stockIn.getClass().getName());
            }
            if (modIn.markSupported() != stockIn.markSupported()) {
                throw new AssertionError("markSupported mismatch for " + name + ": mod="
                        + modIn.markSupported() + " stock=" + stockIn.markSupported());
            }
            if (modIn.available() != stockIn.available()) {
                throw new AssertionError("available mismatch before read for " + name + ": mod="
                        + modIn.available() + " stock=" + stockIn.available());
            }
            byte[] modBytes = modIn.readAllBytes();
            byte[] stockBytes = stockIn.readAllBytes();
            if (!Arrays.equals(modBytes, stockBytes)) {
                throw new AssertionError("bytes mismatch for " + name);
            }
            if (modIn.available() != stockIn.available()) {
                throw new AssertionError("available mismatch after read for " + name + ": mod="
                        + modIn.available() + " stock=" + stockIn.available());
            }
            String actual = new String(modBytes, StandardCharsets.UTF_8);
            if (!actual.equals(expected)) {
                throw new AssertionError("getResourceAsStream(" + name + "): got=" + actual + " want=" + expected);
            }
        }
    }

    /**
     * Concurrent regression test: readers hammering find(), findAll(), and open() on two jars with a
     * shadowed resource while a writer repeatedly calls releaseIdleLoaders(). Must never return
     * null, the shadowed jar's URL, a truncated findAll(), or IllegalStateException: zip file closed.
     */
    private static void checkConcurrentReleaseRace(Path dir) throws Exception {
        Path raceDir = Files.createDirectories(dir.resolve("race"));
        Path first = jar(raceDir.resolve("first.jar"), null, false,
                "shared/Target.class", "onlyfirst/A.class", "shared/Res.txt");
        Path second = jar(raceDir.resolve("second.jar"), null, false,
                "shared/Target.class", "shared/Res.txt");
        URL firstUrl = first.toUri().toURL();
        URL secondUrl = second.toUri().toURL();
        String wantFirstTarget = "jar:" + firstUrl.toExternalForm() + "!/shared/Target.class";
        String wantSecondTarget = "jar:" + secondUrl.toExternalForm() + "!/shared/Target.class";
        String wantOnlyFirst = "jar:" + firstUrl.toExternalForm() + "!/onlyfirst/A.class";
        JarIndex index = JarIndex.of(new URL[] {firstUrl, secondUrl});
        if (index == null) throw new AssertionError("no index for race jars");
        try {
            var stop = new AtomicBoolean(false);
            var start = new CountDownLatch(1);
            var nulls = new AtomicInteger();
            var wrongJar = new AtomicInteger();
            var findAllShort = new AtomicInteger();
            var exceptions = new AtomicInteger();
            var firstError = new AtomicReference<Throwable>();
            int readers = 4;
            Thread[] threads = new Thread[readers + 1];
            for (int r = 0; r < readers; r++) {
                threads[r] = new Thread(() -> {
                    try {
                        start.await();
                        while (!stop.get()) {
                            URL u = index.find("shared/Target.class");
                            if (u == null || u == JarIndex.UNKNOWN) {
                                nulls.incrementAndGet();
                            } else if (!u.toExternalForm().equals(wantFirstTarget)) {
                                wrongJar.incrementAndGet();
                            } else {
                                byte[] bytes = readAll(index.open(u));
                                if (!new String(bytes, StandardCharsets.UTF_8).equals("shared/Target.class")) {
                                    wrongJar.incrementAndGet();
                                }
                            }
                            URL a = index.find("onlyfirst/A.class");
                            if (a == null || !a.toExternalForm().equals(wantOnlyFirst)) {
                                nulls.incrementAndGet();
                            }
                            List<String> all = urlsToStrings(index.findAll("shared/Target.class"));
                            if (all.size() != 2 || !all.get(0).equals(wantFirstTarget)
                                    || !all.get(1).equals(wantSecondTarget)) {
                                findAllShort.incrementAndGet();
                            }
                        }
                    } catch (Throwable t) {
                        exceptions.incrementAndGet();
                        firstError.compareAndSet(null, t);
                    }
                }, "jar-index-reader-" + r);
            }
            threads[readers] = new Thread(() -> {
                try {
                    start.await();
                    for (int i = 0; i < 250; i++) {
                        index.releaseIdleLoaders();
                        Thread.yield();
                    }
                } catch (Throwable t) {
                    exceptions.incrementAndGet();
                    firstError.compareAndSet(null, t);
                } finally {
                    stop.set(true);
                }
            }, "jar-index-releaser");
            for (Thread t : threads) t.start();
            start.countDown();
            for (Thread t : threads) t.join();
            if (nulls.get() != 0 || wrongJar.get() != 0 || findAllShort.get() != 0 || exceptions.get() != 0) {
                throw new AssertionError("JarIndex release race detected: nulls=" + nulls.get()
                        + ", wrongJar=" + wrongJar.get() + ", findAllShort=" + findAllShort.get()
                        + ", exceptions=" + exceptions.get(), firstError.get());
            }
        } finally {
            index.close();
        }
    }

    private static byte[] readAll(InputStream in) throws IOException {
        if (in == null) throw new AssertionError("expected non-null stream");
        try (in) {
            return in.readAllBytes();
        }
    }
}
