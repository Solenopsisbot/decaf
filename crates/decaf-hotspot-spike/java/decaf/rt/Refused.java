package decaf.rt;

/**
 * Thrown when the bridge cannot translate a value exactly (an array argument, a host value
 * whose declared type has no shim). Every throw is counted on the Rust side
 * ({@code bridge_refusals}) and feeds the verdict, like a counted host call: never a guess.
 */
public final class Refused extends RuntimeException {
    public Refused(String what) {
        super(what);
    }
}
