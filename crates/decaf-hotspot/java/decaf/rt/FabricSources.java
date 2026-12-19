package decaf.rt;

import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.nio.file.Path;
import java.security.CodeSource;
import java.security.ProtectionDomain;
import java.security.cert.Certificate;
import java.util.HashMap;
import java.util.Map;

/** The selected Fabric jars of one loader. Never publish a resolver or extraction path. */
public final class FabricSources {
    private record Source(int rank, CodeSource code) {}
    private final Map<String, Source> sources = new HashMap<>();
    private final Map<String, URL> manifests = new HashMap<>();

    FabricSources(String[] pairs) throws IOException {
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
            var matches = loader.findResources(path);
            Source winner = null;
            URL selected = null;
            while (matches.hasMoreElements()) {
                URL candidate = matches.nextElement();
                Source source = source(candidate);
                if (source == null || source.code == null)
                    throw Bridge.refuse("unmapped Fabric resource " + path);
                if (winner == null || source.rank < winner.rank) {
                    winner = source;
                    selected = candidate;
                }
            }
            if (winner == null) return null;
            String file = selected.getFile();
            String entry = file.substring(file.indexOf("!/"));
            return URI.create("jar:" + winner.code.getLocation() + entry).toURL();
        } catch (IOException | IllegalArgumentException e) {
            throw Bridge.refuse("unrepresentable Fabric resource URL for " + path);
        }
    }
}
