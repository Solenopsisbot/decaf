package demo;

import unknown.Source;

public final class InitProbe {
    static {
        try { Source.lock().lock(); }
        catch (NullPointerException error) { InitState.caught = true; }
    }
    public static String run() { return "initialized"; }
}
