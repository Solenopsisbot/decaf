package it.unimi.dsi.fastutil.chars;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class CharRBTreeSet extends java.util.TreeSet<Character> {
    public char firstChar() {
        throw new AssertionError();
    }
    public char lastChar() {
        throw new AssertionError();
    }
}
