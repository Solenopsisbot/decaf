package net.fabricmc.api;

import decaf.rt.Bridge;

/** The enum fixture, and a re-entrancy fixture: its initializer calls a bridge native. */
public enum EnvType {
    CLIENT, SERVER;

    /** Route 8 of the Rust fixture's table: a static field no host model answers. */
    public static final int UNKNOWN_STATIC = 8;
    /** What the bridge answered to that native while this class initialized: its value or its refusal. */
    public static Object initializerAnswer;

    static {
        try {
            initializerAnswer = Bridge.getStatic(UNKNOWN_STATIC);
        } catch (decaf.rt.Refused refusal) {
            initializerAnswer = refusal;
        }
    }
}
