package net.minecraft.shimtest;

import java.lang.annotation.*;
import java.util.List;

public class Surface<T extends Number> {
    @Retention(RetentionPolicy.RUNTIME)
    @Target({ElementType.METHOD, ElementType.TYPE_USE})
    public @interface Tag { String value() default "declared"; }

    public static class ExternalFailure extends RuntimeException {
        public ExternalFailure(String message) { super(message); }
    }
    public static class Data extends lib.LibraryData {
        public Data(String text) { super(text, true); }
    }
    public static class ExternalThread extends Thread {}

    // Constructor prologues the shim runs itself (ShimGen.prologue): a pure allow-listed static,
    // a constant string concatenation, a library constructor that forwards to a JDK throwable,
    // a shim superclass's own constructor, a JDK constructor that only fills its own fields, and
    // this(...) with a pure allocation.
    public static class EscapedFailure extends RuntimeException {
        public EscapedFailure(String message) { super(org.apache.commons.lang3.StringEscapeUtils.escapeJava(message)); }
    }
    public static class IndexFailure extends RuntimeException {
        public IndexFailure(int index) { super("Missing entry " + index + "."); }
    }
    public static class ForwardedFailure extends lib.LibraryFailure {
        public ForwardedFailure(String message) { super(message); }
    }
    public static class ChainedFailure extends ExternalFailure {
        public ChainedFailure(String message) { super(message); }
    }
    public static class Offers extends java.util.ArrayList<String> {
        public Offers() { super(); }
        public Offers(int capacity) { super(capacity); }
    }
    public static final class Tags extends java.util.AbstractList<String> {
        private final List<String> items;
        public Tags() { this(new java.util.ArrayList<>()); }
        Tags(List<String> items) { this.items = items; }
        @Override public String get(int index) { return items.get(index); }
        @Override public int size() { return items.size(); }
    }
    // Still refused: an operand whose own toString() would run, and a virtual call.
    public static class ObjectConcatFailure extends RuntimeException {
        public ObjectConcatFailure(Object value) { super("value " + value); }
    }
    public static class CallFailure extends RuntimeException {
        public CallFailure(String message) { super(message.trim()); }
    }
    public int inheritedNumber() { return 17; }
    public static class Overrides extends Middle {
        @Override public int inheritedNumber() { return 18; }
    }
    public static boolean isValidNamespace(String text) { return false; }

    public enum Order {
        THIRD { @Override public int rank() { return 3; } }, FIRST, SECOND;
        public int rank() { return 0; }
    }

    public interface Defaults { default int value() { return 7; } }
    public abstract static class Middle extends Surface<Integer> implements Defaults {}
    public record Pair(@Tag String text, long number) {}

    public static final long STABLE = 407L;
    protected int field = 871;
    public static int dynamic = 193;
    /** Modelled by the host: its accessor answers the value. */
    public static final List<String> MODELLED = List.of("shim");
    /** Not modelled: the host counts the read and answers the neutral null. */
    public static final Object UNMODELLED_OBJECT = new Object();
    public static final List<String> UNMODELLED_LIST = List.of();
    public static final Middle UNMODELLED_MIDDLE = null;
    @Tag public final List<@Tag T> generic() throws ReflectiveOperationException { return List.of(); }
    public static int absent(int value) { throw new AssertionError("BODY_SHOULD_NEVER_SURVIVE"); }
}
