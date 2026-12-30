package decaf.rt.real.swap;

/**
 * Thrown where real code asked a host-backed object for something the host cannot answer exactly.
 * {@link Guard} has recorded it before it is thrown, so a mod that catches it hides nothing.
 */
public final class Counted extends Error {
    private static final long serialVersionUID = 1L;

    Counted(String what) {
        super(what);
    }
}
