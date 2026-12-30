package decaf.rt.real.swap;

/**
 * What stands behind the world after the stop. The Rust bridge implements this. The rig has a
 * Java stand-in.
 *
 * <p>Every method answers exactly or returns {@link #COUNT}. {@link Guard} records the count and
 * throws {@link Counted}. An answer that is an array, or a JDK or Guava container that can change,
 * is refused unless it is a {@link View}: what a mod wrote into it would reach nobody.
 */
public interface Host {
    /** No exact answer. */
    Object COUNT = new Object() {
        @Override public String toString() {
            return "COUNT";
        }
    };
    /** From {@link #call}: run the method's real body. Each field it touches is asked for in turn. */
    Object RUN = new Object() {
        @Override public String toString() {
            return "RUN";
        }
    };

    /** A container the host made: every change to it reaches the host or is counted there. */
    interface View {}

    /** The value of an instance field of a host-backed object. Primitives are boxed. */
    Object read(Object self, int handle, String field);

    /** Takes a write to an instance field of a host-backed object. False counts it. */
    boolean write(Object self, int handle, String field, Object value);

    /**
     * A method of a host-backed object: its answer, {@link #RUN} or {@link #COUNT}.
     *
     * @param woven the launch's Mixins changed this method, so an answer that knows only the
     *     game's own code is wrong. {@link Guard} counts an answer unless {@link #weaves} agrees.
     */
    Object call(Object self, int handle, String method, boolean woven, Object[] args);

    /** Whether the host's answer to a woven method includes what the Mixins do. */
    default boolean weaves(String method) {
        return false;
    }

    /**
     * Whether state the JVM owns is what the real game would have now. Asked for a static field,
     * or for a field of an object made before the stop, when game code can change that field
     * after startup. The host may say yes only after it has brought the value up to date.
     */
    boolean current(Object self, String field);
}
