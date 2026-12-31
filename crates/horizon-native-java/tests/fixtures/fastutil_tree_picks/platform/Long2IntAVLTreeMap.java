package it.unimi.dsi.fastutil.longs;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Long2IntAVLTreeMap extends java.util.TreeMap<Long, Integer> {
    public long firstLongKey() {
        throw new AssertionError();
    }
    public long lastLongKey() {
        throw new AssertionError();
    }
}
