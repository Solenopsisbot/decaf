package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectArrayList<K> extends java.util.ArrayList<K> implements ObjectList<K> {
    public ObjectArrayList() {
    }

    public ObjectArrayList(java.util.Collection<? extends K> source) {
    }

    public ObjectArrayList(ObjectCollection<? extends K> source) {
    }

    public ObjectArrayList(ObjectList<? extends K> source) {
    }

    public ObjectArrayList(K[] array) {
    }

    public ObjectArrayList(K[] array, int offset, int length) {
    }

    public ObjectArrayList(java.util.Iterator<? extends K> source) {
    }
}
