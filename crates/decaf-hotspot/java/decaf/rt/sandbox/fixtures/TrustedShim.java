package sandboxprobe;

public final class TrustedShim {
    public static void access() {
        throw new AssertionError("sandboxed caller reached the shim by reflection");
    }
}
