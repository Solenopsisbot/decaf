package it.unimi.dsi.fastutil.doubles;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Double2IntAVLTreeMap extends java.util.TreeMap<Double, Integer> {
    public double firstDoubleKey() {
        throw new AssertionError();
    }
    public double lastDoubleKey() {
        throw new AssertionError();
    }
}
