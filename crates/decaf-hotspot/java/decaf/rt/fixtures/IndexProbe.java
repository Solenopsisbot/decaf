package decaf.rt;

import java.io.IOException;
import java.io.OutputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.List;
import java.util.Map;
import java.util.TreeSet;
import java.util.jar.Attributes;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.jar.JarOutputStream;
import java.util.jar.Manifest;
import java.util.stream.Stream;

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
            }
        } finally {
            index.close();
        }
    }
}
