package decaf.rt.real.swap;

/**
 * What stands behind the world after the stop. The Rust bridge implements this. The rig has a
 * Java stand-in.
 *
 * <p>Every method answers exactly or returns {@link #COUNT}. {@link Guard} records the count and
 * throws {@link Counted}. An answer must be a game object whose fields are asked for, a value or
 * container that nobody can change, a {@link View}, or something {@link #fixed} speaks for.
 * Anything else is refused: what a mod changed in it would reach nobody. Arrays are always
 * refused.
 *
 * <p>An implementation tells objects apart by their handle. It must not call {@code equals},
 * {@code hashCode} or any other method of an object it answers for: that call comes back here.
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

    /**
     * From {@link #read}, for an object the host {@link Guard#adopt adopted}: the JVM's own field
     * is the truth. The host says so only if it holds no value of its own for the field, or is
     * told of every change through {@link #write}.
     */
    Object KEEP = new Object() {
        @Override public String toString() {
            return "KEEP";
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

    /**
     * Whether the host's answer to a woven method includes what the Mixins do. Asked with {@code
     * Class#<init>} before an object is {@link Guard#allocate allocated} whose constructor a
     * Mixin changed.
     */
    default boolean weaves(String method) {
        return false;
    }

    /**
     * Whether the host is done with something it was given, an argument of a call it answered or a
     * value written to a field: it read or copied what it needs, as the game would have, and will
     * neither change the object nor look at it again. If the game would keep the object, the host
     * must {@link Guard#adopt adopt} it instead. Asked for objects the JVM owns.
     */
    default boolean borrows(Object self, String member, Object given) {
        return false;
    }

    /**
     * Whether nobody can change this answer, or a change to it is seen by the host. Asked for an
     * object the JVM owns, and for one of a library or mod class that {@link Guard} knows nothing
     * about, such as an authlib profile.
     */
    default boolean fixed(Object answer) {
        return false;
    }

    /**
     * Whether state the JVM owns is what the real game would have now. Asked for a static field,
     * or for a field of an object made before the stop, when game code can change that field
     * after startup. The host may say yes only after it has brought the value up to date. Asked
     * also before a write to such a field, and to any static field of the game: yes means the host
     * takes note of the new value.
     */
    boolean current(Object self, String field);

    /**
     * Whether a mod may get hold of a container the game made before the stop and do with it what
     * it likes. Yes means that the host has no use for the container, or watches it.
     */
    default boolean lends(Object self, String field) {
        return false;
    }
}
