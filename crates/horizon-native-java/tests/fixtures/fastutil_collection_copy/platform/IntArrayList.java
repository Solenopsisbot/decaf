package it.unimi.dsi.fastutil.ints;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class IntArrayList extends java.util.ArrayList<Integer> implements IntList {
    public IntArrayList() {
    }

    public IntArrayList(java.util.Collection<? extends Integer> source) {
    }

    public IntArrayList(IntCollection source) {
    }

    public IntArrayList(IntList source) {
    }

    public IntArrayList(int[] array) {
    }

    public boolean add(int element) {
        return true;
    }

    public int getInt(int index) {
        return 0;
    }

    public int indexOf(int element) {
        return 0;
    }

    public boolean contains(int element) {
        return true;
    }
}
