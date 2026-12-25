package decaf.rt.mixin;

/**
 * H7: what the weaver and the host tell each other. First, the bridge's running total of counted
 * calls (docs/hotspot/mixin.md, "Failure model").
 *
 * <p>A config plugin can decide what Mixin weaves from a counted call's placeholder: a
 * {@code shouldApplyMixin} that reads {@code Integer.getInteger} gets H6's neutral answer, not
 * the real one. The weaver reads this total around config selection and around each class's
 * weave; if it grew, the classes that weave touched count on every load. Registered by
 * {@code crate::mixin::register}, which {@code loader::fabric::Plan::open} calls.
 */
public final class Counted {
    private static volatile boolean bound;

    private Counted() {}

    /** Called by {@code crate::mixin::register} once native methods are bound in this JVM. */
    static void markBound() {
        bound = true;
    }

    /** Whether {@code crate::mixin::register} has bound the native methods in this JVM. */
    public static boolean isBound() {
        return bound;
    }

    /** Counted calls so far in this launch. */
    public static native long total();

    /**
     * M1: the counted members ({@code owner#name+descriptor}) that counted since the last call,
     * on any thread. {@link #total} says how much a window counted; this names the counts the
     * host model or the bridge made, which no Java call site reports. Dispatch thread only.
     */
    public static native String[] changed();

    /**
     * M1: hand the host the launch's Mixin selection ({@link Weaving#pluginDecisions} rows; an
     * empty array when the launch declares no Mixin configs; null to clear the host's selection),
     * so its runtime Mixin index follows them from now on. Called after selection succeeds, and
     * again if a late config is added or selected afterwards.
     */
    public static native void decided(String[] rows);
}
