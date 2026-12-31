package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Object2IntRBTreeMap<K> extends java.util.TreeMap<K, Integer> {
    public Object2IntRBTreeMap() {}

    public Object2IntRBTreeMap(java.util.Comparator<? super K> order) {}

    public Object2IntRBTreeMap(java.util.Map<? extends K, ? extends Integer> source) {}

    public int putIfAbsent(K key, int value) {
        throw new AssertionError();
    }
    public int getInt(Object key) {
        throw new AssertionError();
    }
    public int removeInt(Object key) {
        throw new AssertionError();
    }
    public int addTo(K key, int by) {
        throw new AssertionError();
    }
    public java.util.Set<java.util.Map.Entry<K, Integer>> object2IntEntrySet() {
        throw new AssertionError();
    }
}
