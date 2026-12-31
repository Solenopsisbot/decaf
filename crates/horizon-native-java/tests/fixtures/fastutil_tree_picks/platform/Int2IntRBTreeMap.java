package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Int2IntRBTreeMap extends java.util.TreeMap<Integer, Integer> {
    public int firstIntKey() {
        throw new AssertionError();
    }
    public int lastIntKey() {
        throw new AssertionError();
    }
    public int remove(int key) {
        throw new AssertionError();
    }
    public int addTo(int key, int by) {
        throw new AssertionError();
    }
    public int computeIfAbsent(int key, java.util.function.IntUnaryOperator make) {
        throw new AssertionError();
    }
    public int mergeInt(int key, int value, java.util.function.IntBinaryOperator combine) {
        throw new AssertionError();
    }
}
