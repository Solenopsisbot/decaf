package it.unimi.dsi.fastutil.floats;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class FloatAVLTreeSet extends java.util.TreeSet<Float> {
    public float firstFloat() {
        throw new AssertionError();
    }
    public float lastFloat() {
        throw new AssertionError();
    }
}
