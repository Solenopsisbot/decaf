package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectLinkedOpenHashSet<K> extends java.util.LinkedHashSet<K> implements ObjectSet<K> {
    public ObjectLinkedOpenHashSet() {
    }

    public ObjectLinkedOpenHashSet(java.util.Collection<? extends K> source) {
    }

    public ObjectLinkedOpenHashSet(ObjectCollection<? extends K> source) {
    }
}
