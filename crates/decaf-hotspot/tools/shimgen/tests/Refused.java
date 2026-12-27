package decaf.rt;

/**
 * The recording fixture's `decaf.rt.Refused`. The bridge's own one logs through a native
 * (`sandbox.Boundary.logRefusal`), which the fixture has no JNI for; the fixture only needs
 * the same type, so it shadows the runtime class on the recording class path.
 */
public final class Refused extends Error {
    public Refused(String what) { super(what); }
    public static Refused of(String what) { return new Refused(what); }
}