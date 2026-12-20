package decaf.rt.island;

/**
 * Per-thread count of island aborts (I2, the I1 review's "swallowed aborts" risk). Every
 * {@link IslandEdge} and {@link IslandCounted} is recorded here when it is built, before anything
 * can catch it: a mod handler woven into an island class that does {@code catch (Throwable)}
 * would otherwise swallow the abort and let the call return an answer the island never computed.
 * The boundary ({@code IslandCalls}) reads {@link #mark()} before an island call and counts the
 * call whenever the number moved, whether or not the throwable reached it.
 */
public final class IslandHits {
    private IslandHits() {}

    private static final ThreadLocal<long[]> COUNT = ThreadLocal.withInitial(() -> new long[1]);

    /** One abort on this thread. */
    static void hit() {
        COUNT.get()[0]++;
    }

    /** This thread's abort count so far (compare two marks around a call). */
    public static long mark() {
        return COUNT.get()[0];
    }
}
