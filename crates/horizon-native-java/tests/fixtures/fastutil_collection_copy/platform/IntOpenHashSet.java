package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class IntOpenHashSet extends java.util.HashSet<Integer> implements IntCollection {
    public IntOpenHashSet(java.util.Collection<? extends Integer> source) {
    }

    public IntOpenHashSet(IntCollection source) {
    }

    public boolean contains(int element) {
        return true;
    }
}
