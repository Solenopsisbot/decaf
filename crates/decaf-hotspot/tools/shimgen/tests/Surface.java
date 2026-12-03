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
    @Tag public final List<@Tag T> generic() throws ReflectiveOperationException { return List.of(); }
    public static int absent(int value) { throw new AssertionError("BODY_SHOULD_NEVER_SURVIVE"); }
}
