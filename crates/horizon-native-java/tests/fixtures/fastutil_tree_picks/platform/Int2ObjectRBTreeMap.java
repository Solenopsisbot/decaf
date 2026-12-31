package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Int2ObjectRBTreeMap<V> extends java.util.TreeMap<Integer, V> {
    public int firstIntKey() {
        throw new AssertionError();
    }
    public int lastIntKey() {
        throw new AssertionError();
    }
    public IntSortedSet keySet() {
        throw new AssertionError();
    }
}
