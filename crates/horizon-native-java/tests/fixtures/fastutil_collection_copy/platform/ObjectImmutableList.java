package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectImmutableList<K> extends java.util.ArrayList<K> implements ObjectList<K> {
    public ObjectImmutableList(java.util.Collection<? extends K> source) {
    }
}
