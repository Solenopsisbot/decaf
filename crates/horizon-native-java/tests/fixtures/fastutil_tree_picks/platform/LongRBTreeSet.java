package it.unimi.dsi.fastutil.longs;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class LongRBTreeSet extends java.util.TreeSet<Long> {
    public long firstLong() {
        throw new AssertionError();
    }
    public long lastLong() {
        throw new AssertionError();
    }
}
