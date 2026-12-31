package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectOpenHashSet<K> extends java.util.HashSet<K> implements ObjectSet<K> {
    public ObjectOpenHashSet() {
    }

    public ObjectOpenHashSet(java.util.Collection<? extends K> source) {
    }

    public ObjectOpenHashSet(java.util.Collection<? extends K> source, float load) {
    }

    public ObjectOpenHashSet(ObjectCollection<? extends K> source) {
    }

    public ObjectOpenHashSet(java.util.Iterator<? extends K> source) {
    }

    public ObjectOpenHashSet(K[] array) {
    }

    public ObjectOpenHashSet(K[] array, int offset, int length) {
    }
}
