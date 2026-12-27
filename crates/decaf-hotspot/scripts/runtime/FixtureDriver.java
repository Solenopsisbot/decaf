package decaf.rt;

import java.util.concurrent.CountDownLatch;

/** Installed as Driver in an isolated CLI process by test_cli.py. */
class Driver {
    static boolean failMeasurement;

    static long[] loadCopies(String[] jars, String facts, int n) throws Exception {
        if (n == 1) {
            Runtime.getRuntime().addShutdownHook(new Thread(() -> {
                System.out.println("stdout from shutdown hook");
                try {
                    Bridge.getStatic(0);
                    throw new AssertionError("hook native returned a value");
                } catch (Refused expected) {
                    System.err.println("hook refusal received");
                }
            }));
        } else if (n == 2) {
            Thread.ofPlatform().daemon(false).start(() -> {
                try { new CountDownLatch(1).await(); }
                catch (InterruptedException e) { throw new AssertionError(e); }
            });
        }
        failMeasurement = n == 3;
        return new long[]{(int) Class.forName("Shim").getMethod("value").invoke(null), 0, 0};
    }
    static long metaspaceUsed() {
        if (failMeasurement) throw new IllegalStateException("measurement fixture failed");
        return 0;
    }
    static long heapUsedAfterGc() { return 0; }
}
