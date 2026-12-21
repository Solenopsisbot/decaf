package decaf.rt.island;

/**
 * Per-thread count of island aborts (I2, the I1 review's "swallowed aborts" risk). Every
 * {@link IslandEdge} and {@link IslandCounted} is recorded here when it is built, before anything
 * can catch it: a mod handler woven into an island class that does {@code catch (Throwable)}
 * would otherwise swallow the abort and let the call return an answer the island never computed.
 * The boundary ({@code IslandCalls}) reads {@link #mark()} before an island call and counts the
 * call whenever the number moved, whether or not the throwable reached it.
 *
 * <p><b>Spoiled.</b> An abort while an island class initializes leaves that class erroneous, or
 * initialized from a value an edge never computed. Later uses then throw the JVM's own error or
 * read that value, and neither moves the count. So such an abort spoils the island for the rest
 * of the launch: every later call counts ({@link #spoiled}). The build closes the island when an
 * initializer names an edge ({@code EdgeScan.initializerBlockers}); this covers what that check
 * leaves to run time, a class with an uncertain weave ({@code Island.excluded}).
 */
public final class IslandHits {
    private IslandHits() {}

    private static final ThreadLocal<long[]> COUNT = ThreadLocal.withInitial(() -> new long[1]);

    /** The initializer an abort interrupted, or null (class doc). */
    private static volatile String spoiled;
    private static final StackWalker WALKER = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    /** One abort on this thread. */
    static void hit() {
        COUNT.get()[0]++;
        if (spoiled == null) spoiled = WALKER.walk(frames -> frames
                .filter(f -> f.getMethodName().equals("<clinit>") && f.getDeclaringClass().getClassLoader() instanceof IslandClasses loader
                        && !loader.isStub(f.getDeclaringClass().getName()))
                .map(f -> f.getClassName()).findFirst().orElse(null));
    }

    /** The island class whose initializer an abort interrupted, or null while there is none. */
    static String spoiled() {
        return spoiled;
    }

    /** A new launch in this JVM ({@code IslandCalls.reset}): its island has new classes. */
    static void reset() {
        spoiled = null;
    }

    /** This thread's abort count so far (compare two marks around a call). */
    public static long mark() {
        return COUNT.get()[0];
    }
}
