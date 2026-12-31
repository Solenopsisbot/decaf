package it.unimi.dsi.fastutil.shorts;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Short2IntRBTreeMap extends java.util.TreeMap<Short, Integer> {
    public short firstShortKey() {
        throw new AssertionError();
    }
    public short lastShortKey() {
        throw new AssertionError();
    }
}
