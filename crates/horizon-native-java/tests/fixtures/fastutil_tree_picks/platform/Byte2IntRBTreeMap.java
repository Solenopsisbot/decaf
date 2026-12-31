package it.unimi.dsi.fastutil.bytes;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Byte2IntRBTreeMap extends java.util.TreeMap<Byte, Integer> {
    public byte firstByteKey() {
        throw new AssertionError();
    }
    public byte lastByteKey() {
        throw new AssertionError();
    }
}
