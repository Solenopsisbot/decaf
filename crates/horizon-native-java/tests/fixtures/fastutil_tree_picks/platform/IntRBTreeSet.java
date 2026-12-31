package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class IntRBTreeSet extends java.util.TreeSet<Integer> {
    public int firstInt() {
        throw new AssertionError();
    }
    public int lastInt() {
        throw new AssertionError();
    }
    public boolean rem(int key) {
        throw new AssertionError();
    }
    public boolean removeIf(java.util.function.IntPredicate filter) {
        throw new AssertionError();
    }
    public IntSortedSet headSet(int to) {
        throw new AssertionError();
    }
}
