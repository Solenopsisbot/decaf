package it.unimi.dsi.fastutil.bytes;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class ByteRBTreeSet extends java.util.TreeSet<Byte> {
    public byte firstByte() {
        throw new AssertionError();
    }
    public byte lastByte() {
        throw new AssertionError();
    }
}
