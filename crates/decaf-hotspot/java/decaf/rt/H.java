package decaf.rt;

/**
 * How a Java object crosses into Rust when it is not a String or a box: an id from
 * {@link Bridge}'s identity table. {@code cls} (internal name) is set the first time an
 * object crosses, so Rust can mint the same value Decaf's interpreter would: a jar object
 * {@code class#n}, a lambda's callback key ({@code lambda}), or a shim enum constant
 * ({@code enumName}, read through the host's own static-field model).
 */
public final class H {
    public final long id;
    public final String cls;
    public final String enumName;
    public final String lambda;
    /** Set when the object is a {@code java.lang.Class}: the class it names (internal form). */
    public final String classLit;

    H(long id, String cls, String enumName, String lambda, String classLit) {
        this.id = id;
        this.cls = cls;
        this.enumName = enumName;
        this.lambda = lambda;
        this.classLit = classLit;
    }
}
