package it.unimi.dsi.fastutil.shorts;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ShortAVLTreeSet extends java.util.TreeSet<Short> {
    public short firstShort() {
        throw new AssertionError();
    }
    public short lastShort() {
        throw new AssertionError();
    }
}
