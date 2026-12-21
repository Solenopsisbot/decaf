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
    private Counted() {}

    /** Counted calls so far in this launch. */
    public static native long total();

    /**
     * M1: the counted members ({@code owner#name+descriptor}) that counted since the last call,
     * on any thread. {@link #total} says how much a window counted; this names the counts the
     * host model or the bridge made, which no Java call site reports. Dispatch thread only.
     */
    public static native String[] changed();

    /**
     * M1: hand the host the launch's plugin decisions ({@link Weaving#pluginDecisions} rows; none
     * when no config has a plugin), so its runtime Mixin index follows them from now on. The
     * launch calls it once, as soon as selection succeeded and before anything asks the index
     * which mixins a class has. Dispatch thread only.
     */
    public static native void decided(String[] rows);
}
