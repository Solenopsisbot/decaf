package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public interface IntSortedSet extends java.util.SortedSet<Integer> {
    int firstInt();

    int lastInt();
}
