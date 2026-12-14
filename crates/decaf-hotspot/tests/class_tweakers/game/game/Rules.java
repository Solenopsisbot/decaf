package game;

/** The game's own class, as Decaf's surface keeps it: vanilla access. */
public class Rules {
    private static Object payload;
    private static int[] numbers;
    public static final Object SLOT = new Object();
    private String label = "rules";

    public Rules() {}

    private static int registerInteger(String name, int value) { return value; }

    private static int hidden() { return 1; }
}
