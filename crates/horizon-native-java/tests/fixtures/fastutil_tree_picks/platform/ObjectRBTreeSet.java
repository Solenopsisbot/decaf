package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectRBTreeSet<K> extends java.util.TreeSet<K> {
    public ObjectRBTreeSet() {}

    public ObjectRBTreeSet(java.util.Comparator<? super K> order) {}

    public ObjectRBTreeSet(java.util.Collection<? extends K> source) {}
}
