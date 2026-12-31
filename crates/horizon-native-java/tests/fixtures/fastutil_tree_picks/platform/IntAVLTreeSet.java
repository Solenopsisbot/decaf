package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class IntAVLTreeSet extends java.util.TreeSet<Integer> {
    public int firstInt() {
        throw new AssertionError();
    }
    public int lastInt() {
        throw new AssertionError();
    }
}
