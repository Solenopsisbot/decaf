package decaf.rt.island;

import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/**
 * A call into a modelled neighbour member the island does not answer exactly: a static method of
 * a slice class that the declaration does not keep (docs/hotspot/island.md, "What is counted").
 * The island's generated stub throws this, so the call aborts; every throw is recorded, so the
 * count survives even if mod code catches the error. I2's boundary turns a call that ends here
 * into Decaf's counted-call record.
 */
public final class IslandCounted extends Error {
    private static final Map<String, AtomicLong> HITS = new ConcurrentHashMap<>();

    private IslandCounted(String member) {
        super("island counted: " + member, null, false, false);
    }

    /** Record one counted call of {@code member} ({@code owner#name descriptor}) and return the error to throw. */
    public static Error raise(String member) {
        IslandHits.hit();
        HITS.computeIfAbsent(member, k -> new AtomicLong()).incrementAndGet();
        return new IslandCounted(member);
    }

    /** Counted calls so far, by member. */
    public static Map<String, Long> hits() {
        var out = new java.util.TreeMap<String, Long>();
        HITS.forEach((k, v) -> out.put(k, v.get()));
        return out;
    }
}
