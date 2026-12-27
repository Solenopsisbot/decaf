package decaf.rt;

import java.lang.management.ManagementFactory;
import java.lang.management.MemoryPoolMXBean;
import java.lang.management.MemoryType;
import java.util.concurrent.atomic.AtomicLongArray;

/**
 * H9 (docs/hotspot/scale.md): where a pack's class loading spends its time, split by phase,
 * and the JVM's memory pools, for the pack-scale harness ({@code tools/hotspot_pack_bench.py}).
 *
 * <p>Each phase is timed <b>exclusively</b>: a class load nested inside another phase (a
 * superclass resolved while a mod class is defined, a mixin class Mixin loads while it
 * selects) is charged to its own phase and subtracted from the enclosing one. So the phase
 * times add up to the wall time spent inside the hooks, with nothing counted twice.
 *
 * <p>The counters only observe. They never change which class loads, what bytes it gets or
 * what any call answers, so they are always on; two {@code nanoTime} reads per class load
 * are noise next to the milliseconds a class load costs. Mod code cannot reach this class:
 * H6's policy refuses every {@code decaf/rt/} member to mod bytecode.
 */
public final class Scale {
    private Scale() {}

    /** {@code ModClassLoader} construction: rewrite-cache jar scans and digests, facts parse. */
    public static final int LOADER = 0;
    /** {@code Weaving.open}: reading the selected Mixin configs (H7). */
    public static final int MIXIN_OPEN = 1;
    /** {@code startWeaving}: Mixin boot, config selection and preparation, plugin {@code onLoad}. */
    public static final int MIXIN_SELECT = 2;
    /** A class the parent supplied (shims, game libraries, the JDK, Mixin): delegation plus the parent's load. */
    public static final int PARENT = 3;
    /** A lookup nothing supplied ({@code ClassNotFoundException}), however long the search took. */
    public static final int MISSING = 4;
    /** The mod loader's own lookup work for a local class: resource search across the pack's jars, guards. */
    public static final int LOOKUP = 5;
    /** {@code findClass} itself: locating and reading the class bytes. */
    public static final int READ = 6;
    /** The Mixin transformation of one class (H7). */
    public static final int WEAVE = 7;
    /** H6's rewrite of one class, through the rewrite cache (a hit is a lookup, a miss a rewrite and a store). */
    public static final int REWRITE = 8;
    /** {@code defineClass}: parsing the final bytes into the VM. */
    public static final int DEFINE = 9;
    private static final int KINDS = 10;

    private static final AtomicLongArray NANOS = new AtomicLongArray(KINDS);
    private static final AtomicLongArray COUNTS = new AtomicLongArray(KINDS);

    /** One thread's open phases: start times and the nested time saved at each level. */
    private static final class Frames {
        long[] start = new long[32];
        long[] saved = new long[32];
        int depth;
        /** Time spent in completed phases nested inside the innermost open one. */
        long nested;
    }

    // No lambda: this runs inside the first class load, and a lambda would bootstrap
    // invokedynamic there.
    private static final ThreadLocal<Frames> FRAMES = new ThreadLocal<>() {
        @Override
        protected Frames initialValue() {
            return new Frames();
        }
    };

    /** Opens a phase on this thread. Pair every call with {@link #end} in a {@code finally}. */
    public static void begin() {
        Frames f = FRAMES.get();
        if (f.depth == f.start.length) {
            f.start = java.util.Arrays.copyOf(f.start, f.depth * 2);
            f.saved = java.util.Arrays.copyOf(f.saved, f.depth * 2);
        }
        f.saved[f.depth] = f.nested;
        f.nested = 0;
        f.start[f.depth++] = System.nanoTime();
    }

    /** Closes the innermost phase and charges its own time, nested phases excluded, to {@code kind}. */
    public static void end(int kind) {
        Frames f = FRAMES.get();
        int d = --f.depth;
        long total = System.nanoTime() - f.start[d];
        NANOS.addAndGet(kind, total - f.nested);
        COUNTS.incrementAndGet(kind);
        f.nested = f.saved[d] + total;
    }

    /**
     * Everything the harness reads, in one array: {@code [nanos × KINDS, counts × KINDS,}
     * heap used, heap committed, metaspace used, metaspace committed, compressed class space
     * used, code cache used, code cache committed, classes loaded now, classes loaded in
     * total, classes unloaded, heap peak used, heap peak committed{@code ]}. A pool the VM
     * does not have reads -1.
     */
    public static long[] report() {
        long[] out = new long[2 * KINDS + 12];
        for (int k = 0; k < KINDS; k++) {
            out[k] = NANOS.get(k);
            out[KINDS + k] = COUNTS.get(k);
        }
        int at = 2 * KINDS;
        var heap = ManagementFactory.getMemoryMXBean().getHeapMemoryUsage();
        out[at] = heap.getUsed();
        out[at + 1] = heap.getCommitted();
        long metaUsed = -1, metaCommitted = -1, classUsed = -1, codeUsed = 0, codeCommitted = 0;
        long heapPeakUsed = 0, heapPeakCommitted = 0;
        boolean code = false;
        boolean heapPeak = false;
        for (MemoryPoolMXBean pool : ManagementFactory.getMemoryPoolMXBeans()) {
            if (pool.getType() == MemoryType.HEAP) {
                var peak = pool.getPeakUsage();
                if (peak != null) {
                    heapPeak = true;
                    if (peak.getUsed() > 0) heapPeakUsed += peak.getUsed();
                    if (peak.getCommitted() > 0) heapPeakCommitted += peak.getCommitted();
                }
                continue;
            }
            if (pool.getType() != MemoryType.NON_HEAP) continue;
            var usage = pool.getUsage();
            switch (pool.getName()) {
                case "Metaspace" -> {
                    metaUsed = usage.getUsed();
                    metaCommitted = usage.getCommitted();
                }
                case "Compressed Class Space" -> classUsed = usage.getUsed();
                default -> {
                    // "CodeCache" with one heap, "CodeHeap '...'" with segmented code heaps.
                    if (pool.getName().startsWith("CodeHeap") || pool.getName().equals("CodeCache")) {
                        code = true;
                        codeUsed += usage.getUsed();
                        codeCommitted += usage.getCommitted();
                    }
                }
            }
        }
        out[at + 2] = metaUsed;
        out[at + 3] = metaCommitted;
        out[at + 4] = classUsed;
        out[at + 5] = code ? codeUsed : -1;
        out[at + 6] = code ? codeCommitted : -1;
        var classes = ManagementFactory.getClassLoadingMXBean();
        out[at + 7] = classes.getLoadedClassCount();
        out[at + 8] = classes.getTotalLoadedClassCount();
        out[at + 9] = classes.getUnloadedClassCount();
        out[at + 10] = heapPeak ? heapPeakUsed : -1;
        out[at + 11] = heapPeak ? heapPeakCommitted : -1;
        return out;
    }

    /** Heap in use after a full collection, bytes. Only the harness calls it, after the report is taken. */
    public static long heapAfterGc() {
        System.gc();
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }
}
