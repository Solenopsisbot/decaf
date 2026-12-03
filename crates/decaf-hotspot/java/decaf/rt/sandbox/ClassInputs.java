package decaf.rt.sandbox;

import java.io.IOException;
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
    private static final ConcurrentHashMap<String, String> JDK_HASHES = new ConcurrentHashMap<>();
    private final Function<String, URL> resource;
    private final Function<String, URL> local;
    private final ConcurrentHashMap<String, String> hashes = new ConcurrentHashMap<>();
    private final ThreadLocal<Set<String>> recording = new ThreadLocal<>();

    public ClassInputs(Function<String, URL> resource, Function<String, URL> local) {
        this.resource = resource;
        this.local = local;
    }

    public boolean tracking() { return recording.get() != null; }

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
        try (var in = url.openStream()) {
            byte[] bytes = in.readAllBytes();
            if (tracking()) hashes.putIfAbsent(owner, digest(bytes));
            return bytes;
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    String hash(String key) {
        return hashes.computeIfAbsent(key, name -> {
            boolean own = name.startsWith("@");
            boolean platform = name.startsWith("^");
            String owner = own || platform ? name.substring(1) : name;
            String path = owner + ".class";
            URL url = platform ? ClassLoader.getPlatformClassLoader().getResource(path)
                    : (own ? local : resource).apply(path);
            if (url == null) return "-";
            if (url.getProtocol().equals("jrt")) {
                return JDK_HASHES.computeIfAbsent(url.toExternalForm(), unused -> hashResource(url));
            }
            return hashResource(url);
        });
    }

    private static String hashResource(URL url) {
        try (var in = url.openStream()) {
            return digest(in.readAllBytes());
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    public static String digest(byte[] bytes) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(bytes));
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e);
        }
    }
}
