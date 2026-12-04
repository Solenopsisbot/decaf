package decaf.rt.sandbox;

import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.net.URL;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Function;
import java.util.function.Predicate;
import java.util.zip.CRC32;
import java.util.zip.CRC32C;

/** Records class resources read for classification, shim resolution and frame computation. */
public final class ClassInputs {
    static final String PLATFORM = "platform";
    private final Function<String, URL> resource;
    private final ConcurrentHashMap<String, String> hashes = new ConcurrentHashMap<>();
    /**
     * H7 (docs/hotspot/mixin.md): the woven bytes of classes Mixin changed, by internal name.
     * Hierarchy queries must see the class the loader defines, including interfaces a mixin
     * adds, not its jar resource.
     */
    private final ConcurrentHashMap<String, byte[]> woven = new ConcurrentHashMap<>();
    /**
     * H7: classes a selected mixin targets (internal name), each with a digest of the mixins
     * that target it. Their fingerprint is never implied by the cache file name: it names the
     * weave too, and is the same before and after the class is woven, so a rewrite that read
     * it validates in any load order.
     */
    private volatile Map<String, String> kept = Map.of();
    private final ThreadLocal<Set<String>> recording = new ThreadLocal<>();
    private RewriteCache cache;
    /** Dependency values the cache file name already covers; see {@link RewriteCache}. */
    private Set<String> implied = Set.of();
    /**
     * Whether the loader searches its own jars before its parent for an internal name. A
     * parent-first loader must ask the parent even when a local jar also holds the class,
     * because the JVM loads the parent's copy. Defaults to parent-first.
     */
    private Predicate<String> childFirst = name -> false;

    public ClassInputs(Function<String, URL> resource) {
        this.resource = resource;
    }

    public boolean tracking() { return recording.get() != null; }

    void localJars(RewriteCache cache) { this.cache = cache; }

    /** The loader's delegation order: true where it finds {@code internalName} in its own jars first. */
    public void childFirst(Predicate<String> policy) { this.childFirst = policy; }

    void implied(Set<String> values) { this.implied = values; }

    boolean impliedValue(String value) { return implied.contains(value); }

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

    /**
     * A dependency on a class the loader resolved through its own jars. Only a child-first
     * name is answered by the jar set in the file name; a parent-first copy must be
     * fingerprinted, because the parent's bytes are what the rewrite read.
     */
    public void dependLocal(String owner) {
        // H7: a mixin target's bytes are not the jar's, so its dependency is always recorded.
        if (childFirst.test(owner) && !kept.containsKey(owner)) depend("@" + owner);
        else depend(owner);
    }

    static String platformKey(String owner) { return "^" + owner; }

    /**
     * H7: {@code owner} is defined from these woven bytes; later reads answer them. Its
     * fingerprint stays the {@link #kept} value. Call before the class's own rewrite.
     */
    public void woven(String owner, byte[] bytes) {
        woven.put(owner, bytes);
    }

    /** H7: the selected weave's targets (internal names), each with a digest of its mixins. */
    public void kept(Map<String, String> targets) {
        this.kept = Map.copyOf(targets);
    }

    /** H7: whether a selected mixin targets {@code owner}, an internal name. */
    public boolean keptTarget(String owner) {
        return kept.containsKey(owner);
    }

    /** {@code base} for most classes; for a mixin target, a value that also names its weave. */
    private String weaveValue(String owner, String base) {
        String weave = kept.get(owner);
        return weave == null ? base : "kept:" + base + ":" + weave;
    }

    public byte[] bytes(String owner) {
        depend(owner);
        byte[] wovenBytes = woven.get(owner);
        if (wovenBytes != null) return wovenBytes;
        URL url = resource.apply(owner + ".class");
        if (url == null) return null;
        try (var in = open(url)) {
            byte[] bytes = in.readAllBytes();
            if (tracking()) hashes.putIfAbsent(owner, weaveValue(owner, fingerprint(url, bytes)));
            return bytes;
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    String hash(String key) {
        return hashes.computeIfAbsent(key, name -> weaveValue(name, baseHash(name)));
    }

    private String baseHash(String name) {
        if (name.startsWith("^")) return PLATFORM;
        if (name.startsWith("@")) return "local";
        // Answer from memory only when the loader would load this name from a local jar:
        // a class the parent and a mod jar both hold is loaded from the parent's copy,
        // so a parent-first name must be resolved through the loader's real lookup.
        if (cache != null) {
            String local = cache.localFingerprint(name);
            if (local != null && childFirst.test(name)) return "mod:" + local;
        }
        if (Policy.jdk(name)) return PLATFORM;
        URL url = resource.apply(name + ".class");
        if (url == null) return "-";
        return fingerprint(url, null);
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

    /**
     * A change detector, not a security control: two class files that differ must fingerprint
     * differently, and a fresh JVM never loads {@code java.security} to answer that. Two independent
     * native CRCs and the length give 96 bits.
     */
    public static String digest(byte[] bytes) {
        var crc32 = new CRC32();
        crc32.update(bytes);
        var crc32c = new CRC32C();
        crc32c.update(bytes);
        return Long.toHexString(crc32.getValue()) + "-" + Long.toHexString(crc32c.getValue())
                + "-" + Integer.toHexString(bytes.length);
    }

    /** A change detector with a native path in a fresh JVM, for the same reason. */
    static long crc(byte[] bytes) {
        var checksum = new CRC32();
        checksum.update(bytes);
        return checksum.getValue();
    }
}