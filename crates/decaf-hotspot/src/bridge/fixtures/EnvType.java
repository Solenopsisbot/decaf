package net.fabricmc.api;

import decaf.rt.Bridge;

/** The enum fixture, and a re-entrancy fixture: its initializer calls a bridge native. */
public enum EnvType {
    CLIENT, SERVER;

    /** Route 8 of the Rust fixture's table: a static field no host model answers. */
    public static final int UNKNOWN_STATIC = 8;
    /** What the bridge answered to that native while this class initialized. */
    public static Object initializerAnswer;
    /** Whether the native in this initializer was admitted. */
    public static boolean initializerAdmitted;

    static {
        try {
            initializerAnswer = Bridge.getStatic(UNKNOWN_STATIC);
            initializerAdmitted = true;
        } catch (decaf.rt.Refused refusal) {
            initializerAnswer = refusal;
        }
    }
}
