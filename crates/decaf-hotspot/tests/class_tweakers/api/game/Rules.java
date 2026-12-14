package game;

/** The game as a mod compiles against it: every tweaker row below applied. */
public class Rules {
    public static Object payload;
    public static int[] numbers;
    public static Object SLOT = new Object();
    public String label = "rules";

    public Rules() {}

    public static int registerInteger(String name, int value) { return value; }

    /** Public here only so a mod compiles a call no tweaker widens. */
    public static int hidden() { return 1; }
}
