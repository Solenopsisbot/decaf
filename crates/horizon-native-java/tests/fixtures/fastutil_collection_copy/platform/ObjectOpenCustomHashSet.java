package it.unimi.dsi.fastutil.objects;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ObjectOpenCustomHashSet<K> extends java.util.HashSet<K> {
    public ObjectOpenCustomHashSet(java.util.Collection<? extends K> source,
            it.unimi.dsi.fastutil.Hash.Strategy<? super K> strategy) {
    }
}
