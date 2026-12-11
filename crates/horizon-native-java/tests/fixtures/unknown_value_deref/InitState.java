package demo;

public final class InitState {
    static boolean caught;
    public static String wasCaught() { return caught ? "caught" : "clean"; }
}
