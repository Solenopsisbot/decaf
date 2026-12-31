package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectAVLTreeSet<K> extends java.util.TreeSet<K> {
    public ObjectAVLTreeSet() {}

    public ObjectAVLTreeSet(java.util.Comparator<? super K> order) {}

    public ObjectAVLTreeSet(java.util.Collection<? extends K> source) {}
}
