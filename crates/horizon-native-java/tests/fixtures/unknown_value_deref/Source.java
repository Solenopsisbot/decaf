package unknown;

import java.util.List;
import java.util.concurrent.locks.Lock;
import java.util.concurrent.locks.ReentrantLock;

// Compiled for the Java oracle, omitted from the Decaf jar by Fixture::build.
public final class Source {
    public int field;
    public static Source object() { return new Source(); }
    public static Object[] array() { return new Object[1]; }
    public static List<Object> list() { return List.of("real"); }
    public static RuntimeException exception() { return new RuntimeException("real"); }
    public static Lock lock() { return new ReentrantLock(); }
    public static void consume(Object value) {}
}
