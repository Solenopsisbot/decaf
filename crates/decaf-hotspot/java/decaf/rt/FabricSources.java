package decaf.rt;

import java.io.IOException;
import java.io.InputStream;
import java.net.JarURLConnection;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.net.URLConnection;
import java.nio.file.Path;
import java.security.CodeSource;
import java.security.ProtectionDomain;
import java.security.cert.Certificate;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.jar.Attributes;
import java.util.jar.JarFile;
import java.util.jar.Manifest;

/** The selected Fabric jars of one loader. Never publish a resolver or extraction path. */
public final class FabricSources {
    private record Source(int rank, CodeSource code) {}
    private final Map<String, Source> sources = new HashMap<>();
    private final Map<String, URL> manifests = new HashMap<>();
    /** The declared game folder, or null: then no unselected link is known to be absent. */
    private final FabricInstall install;

    /**
     * How many of the jars come before Loader's own nested MixinExtras in Knot's order (the mods'
     * ids, with {@code fabric.debug.loadLate}'s moves), or -1 when the launch did not say.
     */
    private int loaderModAt = -1;

    public void loaderModAt(int jars) { loaderModAt = jars; }

    /**
     * Whether Knot reaches one of these copies, the loader's own URLs, before Loader's nested mod.
     * A {@code Class-Path} link only moves a jar earlier, so a copy before it stays before.
     */
    public boolean beforeLoaderMod(List<URL> copies) {
        for (URL copy : copies) {
            Source source = source(copy);
            if (source != null && source.rank < 2L * loaderModAt) return true;
        }
        return false;
    }

    /** How many of the jars are mods': the rest, after them, are the server's libraries. */
    private int modJars = Integer.MAX_VALUE;

    public void modJars(int jars) { modJars = jars; }

    /** Whether one of these copies, the loader's own URLs, is a mod's. */
    public boolean anyMod(List<URL> copies) {
        for (URL copy : copies) {
            Source source = source(copy);
            if (source != null && source.rank < 2L * modJars) return true;
        }
        return false;
    }

    private Boolean linked;

    /**
     * Whether some jar's {@code Class-Path} names another of these jars. {@code URLClassPath} then
     * searches that one right after it, out of the order the ranks keep.
     */
    public boolean linked() {
        if (linked == null) linked = findLinks();
        return linked;
    }

    private boolean findLinks() {
        var locations = new HashSet<String>();
        for (Source source : sources.values()) {
            if (source.code != null) locations.add(source.code.getLocation().toExternalForm());
        }
        for (var entry : sources.entrySet()) {
            try {
                URL url = URI.create(entry.getKey()).toURL();
                String value;
                try (var jar = new JarFile(Path.of(url.toURI()).toFile(), false)) {
                    var manifest = jar.getManifest();
                    value = manifest == null ? null : manifest.getMainAttributes().getValue(Attributes.Name.CLASS_PATH);
                }
                if (value == null) continue;
                var actual = JarIndex.classPath(url, value);
                CodeSource code = entry.getValue().code;
                var shown = code == null ? null : JarIndex.classPath(code.getLocation(), value);
                if (actual == null || shown == null) return true;
                for (URL target : actual) {
                    if (sources.containsKey(target.toExternalForm())) return true;
                }
                for (URL target : shown) {
                    if (locations.contains(target.toExternalForm())) return true;
                }
            } catch (IOException | URISyntaxException | RuntimeException unavailable) {
                return true;
            }
        }
        return false;
    }

    /** A complete game folder was checked against this launch's jar list. */
    public boolean declaredInstall() { return install != null; }

    FabricSources(String[] pairs) throws IOException { this(pairs, null, null); }

    FabricSources(String[] pairs, String[] launch, byte[] view) throws IOException {
        install = view == null ? null : new FabricInstall(view, launch, pairs);
        for (int i = 0; i < pairs.length; i += 2) {
            String key = Path.of(pairs[i]).toUri().toURL().toExternalForm();
            URL location = location(pairs[i + 1]);
            // KnotClassDelegate caches Metadata per normalized archive. Its
            // JarURLConnection is for the jar root, so it has no entry certificates.
            CodeSource code = location == null ? null : new CodeSource(location, (Certificate[]) null);
            if (sources.putIfAbsent(key, new Source(i, code)) != null) {
                sources.put(key, new Source(i, null));
            }
        }
        for (var entry : sources.entrySet()) {
            CodeSource code = entry.getValue().code;
            if (code == null || entry.getKey().contains("!/")) continue;
            String suffix = "!/META-INF/MANIFEST.MF";
            String presented = "jar:" + code.getLocation() + suffix;
            URL privateUrl = URI.create("jar:" + entry.getKey() + suffix).toURL();
            manifests.put(presented, privateUrl);
        }
    }

    public boolean isManifest(String spec) { return manifests.containsKey(spec); }

    /** Only the exact, selected archive and literal manifest entry can be opened.
     * Never resolve a path supplied by the mod. Use the real JarURLInputStream
     * so Manifest parsing, stream identity, mark/reset and close are JDK 25's. */
    public InputStream openManifest(URL url) {
        if (!url.getProtocol().equals("jar") || url.getRef() != null) return null;
        URL selected = manifests.get("jar:" + url.getFile());
        if (selected == null) return null;
        try {
            return selected.openStream();
        } catch (IOException | SecurityException failure) {
            // Even the message of an IOException can contain the private path.
            throw Bridge.refuse("unavailable Fabric jar manifest");
        }
    }

    /** The private twin of each connection {@link #openJar} made. Identity keys: no URLConnection overrides equals. */
    private final Map<URLConnection, URL> connections = java.util.Collections.synchronizedMap(new WeakHashMap<>());

    /**
     * {@code url.openConnection()} for an entry (or the root) of a selected jar, else null. It is
     * the JDK's own connection to the presented URL, which reads nothing until it connects. The
     * presented path is not on this host, so nothing may connect it: the policy counts every
     * member but {@code getManifest}, which {@link #readManifest} answers from the selected jar.
     */
    public URLConnection openJar(URL url) {
        if (!url.getProtocol().equals("jar") || url.getRef() != null) return null;
        String file = url.getFile();
        int end = file.indexOf("!/");
        if (end < 0) return null;
        URL manifest = manifests.get("jar:" + file.substring(0, end) + "!/META-INF/MANIFEST.MF");
        if (manifest == null) return null;
        try {
            String selected = manifest.getFile();
            // Compose first: a spec that is no URI makes no connection.
            URL real = URI.create("jar:" + selected.substring(0, selected.indexOf("!/")) + file.substring(end)).toURL();
            URLConnection connection = URI.create("jar:" + file).toURL().openConnection();
            if (!(connection instanceof JarURLConnection)) return null;
            connections.put(connection, real);
            return connection;
        } catch (IOException | IllegalArgumentException unavailable) {
            return null;
        }
    }

    /** A manifest read to the end. {@code manifest} is null for a jar without one, as the JDK answers. */
    public record Opened(Manifest manifest) {}

    /**
     * {@code JarURLConnection.getManifest()} on a connection {@link #openJar} made, or null when it
     * cannot be answered. The JDK's own connection to the selected jar reads it: it checks that
     * the entry exists, and builds the fresh copy a caller may change. A missing entry throws in
     * the game with the presented path in its message, so it is left to be counted.
     */
    public Opened readManifest(URLConnection connection) {
        URL real = connections.get(connection);
        if (real == null) return null;
        try {
            JarURLConnection selected = (JarURLConnection) real.openConnection();
            selected.setUseCaches(false);
            try (JarFile jar = selected.getJarFile()) {
                return new Opened(jar.getManifest());
            }
        } catch (IOException | SecurityException unavailable) {
            return null;
        }
    }

    private static URL location(String shown) throws IOException {
        if (shown.isEmpty()) return null;
        // The presented path is a regular Unix file. Path.toUri would stat a
        // potentially unrelated host path to decide whether to add a slash.
        try {
            URI uri = URI.create(new URI("file", "", shown, null).toASCIIString());
            // URI.toASCIIString can normalize decomposed Unicode. Never substitute it.
            return shown.equals(uri.getPath()) ? uri.toURL() : null;
        } catch (URISyntaxException e) {
            return null;
        }
    }

    private Source source(URL resource) {
        if (resource == null || !resource.getProtocol().equals("jar")) return null;
        String file = resource.getFile();
        int end = file.indexOf("!/");
        return end < 0 ? null : sources.get(file.substring(0, end));
    }

    CodeSource codeSource(URL resource) {
        Source selected = source(resource);
        return selected == null ? null : selected.code;
    }

    /** A direct selected archive, excluding manifest-only additions and ambiguous sources. */
    public boolean selectedResource(URL resource) {
        return codeSource(resource) != null;
    }

    /**
     * Why Fabric's search order over the presented jars is not shown to be this loader's, or null
     * when it is. The private numbered copies of nested jars have different neighbours from
     * Fabric's processedMods, so check the ordered roots and every manifest link, including links
     * to other selected jars. Each link must name the same selected jar in both places, or
     * nothing in either. Resolve names as URLs only. Never open a manifest-supplied or presented path.
     * {@code mixinRows} are the launch's selected configs ({@code Weaving.open}).
     */
    public String classPathGap(ModClassLoader loader, String[] mixinRows) {
        URL[] urls = loader.getURLs();
        if (urls.length != sources.size()) return "unmapped jar";
        var locations = new HashSet<String>();
        for (int i = 0; i < urls.length; i++) {
            Source source = sources.get(urls[i].toExternalForm());
            if (source == null || source.rank != 2 * i || source.code == null
                    || !locations.add(source.code.getLocation().toExternalForm())) return "ambiguous jar";
        }
        // The jars with links to nothing, and where Fabric has them.
        var open = new HashMap<String, String>();
        for (URL url : urls) {
            URL shown = sources.get(url.toExternalForm()).code.getLocation();
            String value;
            try (var jar = new JarFile(Path.of(url.toURI()).toFile(), false)) {
                var manifest = jar.getManifest();
                value = manifest == null ? null : manifest.getMainAttributes().getValue(Attributes.Name.CLASS_PATH);
            } catch (IOException | URISyntaxException | RuntimeException unavailable) {
                return "unreadable " + shown.getPath();
            }
            if (value == null) continue;
            var actual = JarIndex.classPath(url, value);
            var presented = JarIndex.classPath(shown, value);
            if (actual == null || presented == null || actual.size() != presented.size()) {
                return "malformed Class-Path in " + shown.getPath();
            }
            int absent = 0;
            for (int i = 0; i < actual.size(); i++) {
                Source target = sources.get(actual.get(i).toExternalForm());
                String there = presented.get(i).toExternalForm();
                if (target == null ? locations.contains(there)
                        : target.code == null || !target.code.getLocation().toExternalForm().equals(there)) {
                    return "relocated link in " + shown.getPath();
                }
                if (target != null) continue;
                if (install == null || !install.absent(presented.get(i))) return "unproven link in " + shown.getPath();
                absent++;
            }
            if (absent == 0) continue;
            // A selected target's jars open between the links, which the check below does not follow.
            if (absent != actual.size()) return "links to both a jar and nothing in " + shown.getPath();
            open.put(url.toExternalForm(), shown.getPath());
        }
        return open.isEmpty() ? null : absenceGap(loader, mixinRows, open);
    }

    /** The listing speaks for the start of the launch. Nothing may be found at a link later either. */
    private String absenceGap(ModClassLoader loader, String[] mixinRows, Map<String, String> open) {
        // Here: the index holds what was there when the loader opened, and never looks again.
        URL[] order = loader.searchOrder();
        if (order == null) return "no fixed search order";
        var position = new HashMap<String, Integer>();
        for (URL url : order) {
            if (!sources.containsKey(url.toExternalForm())) return "unselected jar beside a private copy";
            position.put(url.toExternalForm(), position.size());
        }
        // In Fabric: URLClassPath opens jars in order as lookups need them, and drops a link for
        // good when it fails to open. Loader 0.20.1's first mod code is a language adapter's
        // (setupLanguageAdapters). Knot asks every mod URL for its interface first
        // (KnotClassDelegate.getRawClassByteArray), and a miss opens them all.
        if (loader.findResource("net/fabricmc/loader/api/LanguageAdapter.class") != null) {
            return "a mod provides LanguageAdapter";
        }
        // Without an adapter it is a config plugin's. FabricMixinBootstrap.init has looked up every
        // config by then, which opens each jar before the one that has it, and that jar's links.
        int opened = -1;
        for (int i = 0; i < mixinRows.length; i += 4) {
            URL config = loader.findResource(mixinRows[i + 1]);
            if (config == null || source(config) == null) continue;
            String file = config.getFile();
            opened = Math.max(opened, position.getOrDefault(file.substring(0, file.indexOf("!/")), -1));
        }
        for (var jar : open.entrySet()) {
            if (position.getOrDefault(jar.getKey(), opened) >= opened) return "link can open late in " + jar.getValue();
        }
        return null;
    }

    public ProtectionDomain domain(Class<?> type) {
        ProtectionDomain domain = type.getProtectionDomain();
        CodeSource code = domain.getCodeSource();
        if (code != null) {
            for (Source source : sources.values()) if (source.code == code) return domain;
        }
        throw Bridge.refuse("no exact Fabric code source for " + type.getName());
    }

    /** Knot's DynamicURLClassLoader is tried before its original launcher loader.
     * Use the JDK-selected entry suffix, including multi-release names and escaping.
     * Only the outer archive URL changes. Each lookup produces a fresh URL. */
    public URL resource(ModClassLoader loader, String path) {
        try {
            URL selected = selected(loader, path);
            return selected == null ? null : presented(source(selected), selected);
        } catch (IOException | IllegalArgumentException e) {
            throw Bridge.refuse("unrepresentable Fabric resource URL for " + path);
        }
    }

    /** The loader's own URL of the copy {@link #resource} names, or null. */
    public URL first(ModClassLoader loader, String path) {
        try {
            return selected(loader, path);
        } catch (IOException e) {
            throw Bridge.refuse("unreadable Fabric resource " + path);
        }
    }

    /** Every mod jar's copy, in Knot's class path order, as {@link #resource} names it. */
    public List<URL> resources(ModClassLoader loader, String path) {
        try {
            var found = new ArrayList<Map.Entry<Source, URL>>();
            var matches = loader.findResources(path);
            while (matches.hasMoreElements()) {
                URL candidate = matches.nextElement();
                found.add(Map.entry(mapped(candidate, path), candidate));
            }
            found.sort(java.util.Comparator.comparingInt(match -> match.getKey().rank));
            var out = new ArrayList<URL>();
            for (var match : found) out.add(presented(match.getKey(), match.getValue()));
            return out;
        } catch (IOException | IllegalArgumentException e) {
            throw Bridge.refuse("unrepresentable Fabric resource URL for " + path);
        }
    }

    private Source mapped(URL candidate, String path) {
        Source source = source(candidate);
        if (source == null || source.code == null) throw Bridge.refuse("unmapped Fabric resource " + path);
        return source;
    }

    private static URL presented(Source source, URL selected) throws IOException {
        String file = selected.getFile();
        return URI.create("jar:" + source.code.getLocation() + file.substring(file.indexOf("!/"))).toURL();
    }

    private URL selected(ModClassLoader loader, String path) throws IOException {
        var matches = loader.findResources(path);
        Source winner = null;
        URL selected = null;
        while (matches.hasMoreElements()) {
            URL candidate = matches.nextElement();
            Source source = mapped(candidate, path);
            if (winner == null || source.rank < winner.rank) {
                winner = source;
                selected = candidate;
            }
        }
        return selected;
    }
}
