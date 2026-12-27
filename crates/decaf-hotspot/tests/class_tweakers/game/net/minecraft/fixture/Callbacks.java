package net.minecraft.fixture;

public class Callbacks {
    public interface Factory { void build(); }
    private final Factory factory;
    private Callbacks(Factory f) { factory = f; }
    private Callbacks(int n) { factory = null; }
    private interface Callback { int run(); }
    private static void submit(Callback function) {}
    private static void submit(Callback function, int n) {}
}
