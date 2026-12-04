package decaf.rt;

import decaf.rt.sandbox.Boundary;

/**
 * Thrown when the bridge cannot translate a value exactly (an array argument, a host value
 * whose declared type has no shim). Every throw is counted on the Rust side
 * ({@code bridge_refusals}) and feeds the verdict, like a counted host call: never a guess.
 */
public final class Refused extends Error {
    public Refused(String what) {
        this(what, true);
    }

    private Refused(String what, boolean log) {
        super(what);
        if (log) Boundary.logRefusal(what);
    }

    /**
     * The refusal of a placeholder's use ({@link Placeholders}). The call that produced the
     * placeholder is already counted, so this one is not logged again, as the bridge does not
     * log a native's refusal of the same use (docs/hotspot/bridge.md, "Placeholders").
     */
    static Refused alreadyCounted(String what) {
        return new Refused(what, false);
    }

    public static Refused of(String what) {
        return new Refused(what);
    }
}
