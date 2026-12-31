package it.unimi.dsi.fastutil.doubles;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class DoubleRBTreeSet extends java.util.TreeSet<Double> {
    public double firstDouble() {
        throw new AssertionError();
    }
    public double lastDouble() {
        throw new AssertionError();
    }
}
