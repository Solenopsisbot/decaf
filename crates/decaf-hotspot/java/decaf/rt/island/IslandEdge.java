package decaf.rt.island;

import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/**
 * A woven island body reached an EDGE: a mod class whose static initializer leaves the island
 * (docs/hotspot/island.md, "Edges"; on the 198 pack, CreativeCore, whose initializer builds its
 * network, config and registries). The island defines the edge with its real signatures, but its
 * static initializer and every body throw this, so the call aborts before the mod's code runs.
 *
 * <p>The JVM rethrows an {@code Error} from a static initializer as it is, and every later use of
 * the class fails with {@code NoClassDefFoundError} whose cause names this error; the first reach
 * is recorded here, later ones by I2's boundary, which counts any call that ends in either.
 */
public final class IslandEdge extends Error {
    private static final Map<String, AtomicLong> HITS = new ConcurrentHashMap<>();

    private IslandEdge(String edge) {
        super("island edge: " + edge, null, false, false);
    }

    /** Record one reach of edge class {@code edge} (binary name) and return the error to throw. */
    public static Error reached(String edge) {
        IslandHits.hit();
        HITS.computeIfAbsent(edge, k -> new AtomicLong()).incrementAndGet();
        return new IslandEdge(edge);
    }

    /** Recorded reaches so far, by edge class. */
    public static Map<String, Long> hits() {
        var out = new java.util.TreeMap<String, Long>();
        HITS.forEach((k, v) -> out.put(k, v.get()));
        return out;
    }
}
