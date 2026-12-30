package decaf.rt.sandbox;

import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Path;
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
    public interface Opener {
        InputStream open(URL url) throws IOException;
    }

    static final String PLATFORM = "platform";
    private final Function<String, URL> resource;
    private final Opener opener;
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
    /**
     * H7: true while Mixin selects its configs. Plugins decide then, from {@code getMixins}
     * and {@code shouldApplyMixin}, which mixins apply, so the kept targets are not known yet:
     * every local class may be one, and the loader bypasses the rewrite cache.
     */
    private volatile boolean selecting;
    /** H7: a digest of the whole selected weave, or null when Mixin does not run. */
    private volatile String selection;
    /**
     * H7: the dependency every rewrite records while Mixin runs, valued {@link #selection}. A
     * class no selected mixin targets is recorded as implied by its jar ({@code "@" + name}),
     * so this is what stops a cache file being served after a plugin chose another weave.
     */
    static final String SELECTION = "~mixin-selection";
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

    /** Whether the loader defines an internal name from a mod's jar. */
    private Predicate<String> modClass = name -> false;

    public void modClasses(Predicate<String> answer) { this.modClass = answer; }

    /** {@link #modClasses}, with the dependency the answer rests on. */
    boolean modClass(String internalName) {
        boolean mod = modClass.test(internalName);
        if (mod) dependLocal(internalName);
        else depend(internalName);
        return mod;
    }

    public ClassInputs(Function<String, URL> resource) {
        this(resource, ClassInputs::open);
    }

    public ClassInputs(Function<String, URL> resource, Opener opener) {
        this.resource = resource;
        this.opener = opener;
    }

    public boolean tracking() { return recording.get() != null; }

    /** Release memoized dependency hashes after startup; recomputed on demand if a class loads later. */
    public void clearTransientCaches() {
        hashes.clear();
    }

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
        if (result != null && selection != null) result.add(SELECTION);
        if (previous == null) recording.remove();
        else recording.set(previous);
        return result;
    }

    public void depend(String owner) {
        Set<String> names = recording.get();
        if (names != null) names.add(owner);
    }

    public void dependAll(Set<String> owners) {
        if (owners.isEmpty()) return;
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

    /** H7: Mixin is about to select; see {@link #selecting}. */
    public void selecting() {
        selecting = true;
    }

    /** H7: whether Mixin is still selecting. */
    public boolean isSelecting() {
        return selecting;
    }

    /** H7: Mixin selected a late config; see {@code ModClassLoader.weaveReselected}. */
    private volatile boolean bypass;

    /** H7: no later rewrite reads or writes the rewrite cache in this launch. */
    public void bypassCache() {
        bypass = true;
    }

    /** H7: whether a rewrite may use the rewrite cache now. */
    public boolean cacheable() {
        return !selecting && !bypass;
    }

    /**
     * H7: the selected weave's targets (internal names), each with a digest of the mixins
     * Mixin will apply to it. Ends {@link #selecting}.
     */
    public void kept(Map<String, String> targets) {
        kept(targets, null);
    }

    public void kept(Map<String, String> targets, String[] gameFileHooks) {
        Map<String, String> previous = kept;
        kept = Map.copyOf(targets);
        var lines = new java.util.TreeSet<String>();
        kept.forEach((name, mixins) -> lines.add(name + "=" + mixins));
        if (gameFileHooks != null) {
            lines.add("~game-file-effects-v2=" + digest(String.join("\n", gameFileHooks)
                    .getBytes(java.nio.charset.StandardCharsets.UTF_8)));
        }
        selection = digest(String.join("\n", lines).getBytes(java.nio.charset.StandardCharsets.UTF_8));
        // A value computed before now named the old weave.
        previous.keySet().forEach(hashes::remove);
        kept.keySet().forEach(hashes::remove);
        hashes.remove(SELECTION);
        selecting = false;
    }

    /**
     * The launch added constants to a game enum after the selection. {@code surface} names the
     * class it defines instead of the shared shim, so a rewrite made with it is not served to a
     * launch without it.
     */
    public void extended(String surface) {
        selection = digest((selection + "\n~game-enum=" + surface)
                .getBytes(java.nio.charset.StandardCharsets.UTF_8));
        hashes.remove(SELECTION);
    }

    /**
     * H7: whether a selected mixin targets {@code owner}, an internal name. While Mixin
     * selects, any local class may be one.
     */
    public boolean keptTarget(String owner) {
        if (selecting) return !owner.startsWith("^") && !Policy.jdk(owner) && childFirst.test(owner);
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
        try (var in = opener.open(url)) {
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
        if (name.equals(SELECTION)) return selection == null ? "-" : "mixin:" + selection;
        if (name.startsWith("^")) return PLATFORM;
        if (name.startsWith("@")) return "local";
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

    private String hashResource(URL url) {
        try (var in = opener.open(url)) {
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

    /** Same 96-bit digest as {@link #digest(byte[])}, streamed so large files never enter Old Gen. */
    public static String digestFile(Path path) throws IOException {
        var crc32 = new CRC32();
        var crc32c = new CRC32C();
        byte[] buf = new byte[65_536];
        long total = 0;
        try (InputStream in = Files.newInputStream(path)) {
            for (int n; (n = in.read(buf)) >= 0; ) {
                crc32.update(buf, 0, n);
                crc32c.update(buf, 0, n);
                total += n;
            }
        }
        return Long.toHexString(crc32.getValue()) + "-" + Long.toHexString(crc32c.getValue())
                + "-" + Integer.toHexString((int) total);
    }

    /** A change detector with a native path in a fresh JVM, for the same reason. */
    static long crc(byte[] bytes) {
        var checksum = new CRC32();
        checksum.update(bytes);
        return checksum.getValue();
    }
}