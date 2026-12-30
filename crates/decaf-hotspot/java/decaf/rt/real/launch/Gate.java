package decaf.rt.real.launch;

import java.util.ArrayList;
import java.util.List;

/**
 * Where Fabric Loader's patched methods report to Rust, and where the launch stops
 * (docs/hotspot/real-startup.md). Rust defines this class in the boot loader through JNI, from the
 * runtime jar it reads itself, so nothing of Decaf is on the launch's class path. Every native is
 * bound in {@code src/real/record.rs}.
 */
public final class Gate {
    private Gate() {}

    /** {@code FabricLoaderImpl#invokeEntrypoints} was entered for a stage. */
    public static native void stage(String name);

    /** It is about to return. */
    public static native void stageEnd();

    /** It is about to throw what its entrypoints threw. */
    public static native void stageThrew();

    /** The next entrypoint of the stage this thread is in: its mod and definition. */
    public static native void enter(String mod, String definition);

    /** That entrypoint returned. */
    public static native void returned();

    /** That entrypoint, or making its instance, threw. The loader goes on with the next one. */
    public static void threw(Throwable thrown) {
        List<String> rows = new ArrayList<>();
        try {
            int links = 0;
            for (Throwable t = thrown; t != null && links < 16; t = t.getCause(), links++) {
                rows.add("class " + t.getClass().getName());
                String message = t.getMessage();
                rows.add("message " + (message == null ? "" : message));
                StackTraceElement[] frames = t.getStackTrace();
                for (int i = 0; i < frames.length && i < 8; i++) {
                    rows.add("frame " + frames[i]);
                }
            }
        } catch (Throwable unprintable) {
            rows.add("message (its text could not be read: " + unprintable.getClass().getName() + ")");
        }
        threwRows(rows.toArray(new String[0]));
    }

    private static native void threwRows(String[] rows);

    /**
     * The end of the launch. Rust reports and keeps the calling thread for good: this native never
     * returns, normally or by an exception.
     */
    public static native void stop();
}
