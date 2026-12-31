package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Object2BooleanOpenHashMap<K> extends java.util.HashMap<K, Boolean> {
    public Object2BooleanOpenHashMap(java.util.Map<? extends K, ? extends Boolean> source) {
    }

    public boolean getBoolean(Object key) {
        throw new UnsupportedOperationException();
    }
}
