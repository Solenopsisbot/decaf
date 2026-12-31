package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectArraySet<K> extends java.util.HashSet<K> implements ObjectSet<K> {
    public ObjectArraySet() {
    }

    @Override
    public ObjectIterator<K> iterator() {
        return null;
    }

    public ObjectArraySet(java.util.Collection<? extends K> source) {
    }

    public ObjectArraySet(Object[] array) {
    }

    public ObjectArraySet(Object[] array, int size) {
    }
}
