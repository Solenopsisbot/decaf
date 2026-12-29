package decaf.rt;

import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.GameTouch;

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
        // Every refusal is made here, from Java or JNI. The skipped code might have used the game.
        GameTouch.refused(what);
        if (log) Boundary.logRefusal(what);
        else Boundary.logRaised(what);
    }

    /**
     * The refusal of a placeholder's use ({@link Placeholders}). The call that produced the
     * placeholder is already counted, so the verdict does not count this one again, as the
     * bridge does not count a native's refusal of the same use. It is still logged where
     * stage guards look ({@code Boundary.logRaised}), so a mod that catches it cannot run its
     * stage to completion (docs/hotspot/bridge.md, "Placeholders").
     */
    public static Refused alreadyCounted(String what) {
        return new Refused(what, false);
    }

    public static Refused of(String what) {
        return new Refused(what);
    }
}
