package it.unimi.dsi.fastutil.chars;

/** A compile-time stand-in for the fastutil class; it is not packed into the jar. */
public class Char2IntAVLTreeMap extends java.util.TreeMap<Character, Integer> {
    public char firstCharKey() {
        throw new AssertionError();
    }
    public char lastCharKey() {
        throw new AssertionError();
    }
}
