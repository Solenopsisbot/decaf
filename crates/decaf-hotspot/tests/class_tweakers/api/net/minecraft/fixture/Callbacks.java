package net.minecraft.fixture;

public class Callbacks {
    public interface Factory { void build(); }
    public Factory factory;
    public Callbacks(Factory f) {}
    public Callbacks(int n) {}
    public interface Callback { int run(); }
    public static void submit(Callback function) {}
    public static void submit(Callback function, int n) {}
}
