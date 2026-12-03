package decaf.rt.sandbox;

import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.net.URL;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HexFormat;
import java.util.LinkedHashSet;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Function;

/** Records class resources read for classification, shim resolution and frame computation. */
public final class ClassInputs {
    static final String PLATFORM = "platform";
    private final Function<String, URL> resource;
    private final ConcurrentHashMap<String, String> hashes = new ConcurrentHashMap<>();
    private final ThreadLocal<Set<String>> recording = new ThreadLocal<>();
    private RewriteCache cache;

    public ClassInputs(Function<String, URL> resource) {
        this.resource = resource;
    }

    public boolean tracking() { return recording.get() != null; }

    void localJars(RewriteCache cache) { this.cache = cache; }

    public Set<String> begin() {
        Set<String> previous = recording.get();
        recording.set(new LinkedHashSet<>());
        return previous;
    }

    public Set<String> end(Set<String> previous) {
        Set<String> result = recording.get();
        if (previous == null) recording.remove();
        else recording.set(previous);
        return result;
    }

    public void depend(String owner) {
        Set<String> names = recording.get();
        if (names != null) names.add(owner);
    }

    public void dependAll(Set<String> owners) {
        Set<String> names = recording.get();
        if (names != null) names.addAll(owners);
    }

    public void dependLocal(String owner) { depend("@" + owner); }

    static String platformKey(String owner) { return "^" + owner; }

    public byte[] bytes(String owner) {
        depend(owner);
        URL url = resource.apply(owner + ".class");
        if (url == null) return null;
        try (var in = open(url)) {
            byte[] bytes = in.readAllBytes();
            if (tracking()) hashes.putIfAbsent(owner, fingerprint(url, bytes));
            return bytes;
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    String hash(String key) {
        return hashes.computeIfAbsent(key, name -> {
            if (name.startsWith("^")) return PLATFORM;
            if (name.startsWith("@")) return "local";
            // Answer from memory first: a class of a local jar, or of the JDK build named in the version.
            // Each lookup would otherwise ask every loader and the jimage reader before JIT work.
            String local = cache == null ? null : cache.localFingerprint(name);
            if (local != null) return "mod:" + local;
            if (Policy.jdk(name)) return PLATFORM;
            URL url = resource.apply(name + ".class");
            if (url == null) return "-";
            return fingerprint(url, null);
        });
    }

    private String fingerprint(URL url, byte[] bytes) {
        if (url.getProtocol().equals("jrt")) return PLATFORM;
        String local = cache == null ? null : cache.localFingerprint(url);
        if (local != null) return "mod:" + local;
        String parent = RewriteCache.parentFingerprint(url);
        if (parent != null) return parent;
        return bytes == null ? hashResource(url) : digest(bytes);
    }

    private static String hashResource(URL url) {
        try (var in = open(url)) {
            return digest(in.readAllBytes());
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    /** The JDK's shared jar cache can serve bytes of a replaced jar. Class bytes are never cached. */
    public static InputStream open(URL url) throws IOException {
        var connection = url.openConnection();
        connection.setUseCaches(false);
        return connection.getInputStream();
    }

    public static String digest(byte[] bytes) {
        return HexFormat.of().formatHex(sha256().digest(bytes));
    }

    static MessageDigest sha256() {
        try {
            return MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e);
        }
    }
}
