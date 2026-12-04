package decaf.rt.mixin;

/**
 * H7: the bridge's running total of counted calls (docs/hotspot/mixin.md, "Failure model").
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
}
