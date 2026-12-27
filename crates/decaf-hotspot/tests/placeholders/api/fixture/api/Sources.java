package fixture.api;

public class Sources {
    public static Spec spec() { throw new AssertionError("compile-time API"); }
    public static Base base() { throw new AssertionError("compile-time API"); }
    public static Thing thing() { throw new AssertionError("compile-time API"); }
    public static Token token() { throw new AssertionError("compile-time API"); }
    public static int weigh(Thing thing) { throw new AssertionError("compile-time API"); }
    public static String label() { throw new AssertionError("compile-time API"); }
}
