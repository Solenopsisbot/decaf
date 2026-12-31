package it.unimi.dsi.fastutil.floats;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Float2IntRBTreeMap extends java.util.TreeMap<Float, Integer> {
    public float firstFloatKey() {
        throw new AssertionError();
    }
    public float lastFloatKey() {
        throw new AssertionError();
    }
}
