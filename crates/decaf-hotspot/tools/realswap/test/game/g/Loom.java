package g;

/** A state class whose constructor the test's stand-in for Mixin changes. */
public class Loom {
    public int turns;

    public void turn() {
        turns++;
    }

    /** The same through a subclass. */
    public static class Big extends Loom {
        public int size;

        public void grow() {
            size++;
        }
    }
}
