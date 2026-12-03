package sandboxprobe;

public final class TrustedShim {
    public static void caughtDirectRefusal() {
        decaf.rt.sandbox.Boundary.stageGuard(() -> {
            try {
                throw new decaf.rt.Refused("H5 loader refusal");
            } catch (decaf.rt.Refused ignored) {}
        });
    }

    public static String readOnAnotherThread(Class<?> probe) throws Exception {
        var read = probe.getMethod("readProperty");
        var result = new java.util.concurrent.FutureTask<>(() -> (String) read.invoke(null));
        Thread.ofPlatform().start(result).join();
        return result.get();
    }

    public static void access() {
        throw new AssertionError("sandboxed caller reached the shim by reflection");
    }
}
