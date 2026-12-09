package probe;

/** The rows as a Decaf mod (tests/mixin.rs, tests/neoforge.rs): each entrypoint reports by throwing. */
public class DecafProbe {
    static void out(String s) {
        throw new AssertionError("OBSERVED " + s);
    }

    /** Every row Decaf answers, ';'-separated (the report escapes newlines). */
    public static void rows() {
        out(LogRows.rows(false).replace('\n', ';'));
    }

    public static void loud() {
        LogRows.loud();
        out("loud");
    }

    /**
     * realpack-r5: {@code System.getLogger(name)} is the JDK's own answer for a mod's module (no
     * {@code System.LoggerFinder} provider is on the game's class path): a fresh wrapper of the
     * {@code java.util.logging} logger of that name, at the root's {@code INFO}. Its records reach
     * the trusted root handler, never the process's stdout or stderr.
     */
    public static void jpl() {
        System.Logger a = System.getLogger("probe.jpl");
        System.Logger b = System.getLogger("probe.jpl");
        a.log(System.Logger.Level.INFO, "decaf-probe-token jpl info");
        a.log(System.Logger.Level.WARNING, "decaf-probe-token jpl {0}", "warning");
        b.log(System.Logger.Level.ERROR, "decaf-probe-token jpl error", new IllegalStateException("x"));
        out(a.getClass().getName() + "/" + a.getName() + "/" + a.isLoggable(System.Logger.Level.INFO) + "/"
                + a.isLoggable(System.Logger.Level.DEBUG) + "/" + (a == b) + "/" + (a.getClass() == b.getClass()));
    }

    /**
     * realpack-r5b: a record whose throwable's {@code toString} throws makes the root handler's
     * formatter fail. The handler reports that to its {@code ErrorManager}, whose JDK default
     * prints to the process's real stderr; Decaf's prints to the contained one.
     */
    public static void badThrowable() {
        var bad = new BadThrowable();
        System.getLogger("probe.bad").log(System.Logger.Level.ERROR, "decaf-probe-token bad", bad);
        out("badThrowable");
    }

    /**
     * realpack-r6 NB1: every JUL handler a mod makes reports to a contained ErrorManager: a
     * {@code Handler} subclass's own {@code reportError}, and a {@code StreamHandler} whose
     * formatter fails inside {@code Logger.log} (the JDK's path, no mod call site) and whose
     * stream fails on {@code flush}. Reports whether each still holds the JDK's own manager.
     */
    public static void julHandlers() {
        var reporting = new Reporting();
        reporting.publish(null);
        var stream = new java.util.logging.StreamHandler(new FailingStream(), new java.util.logging.SimpleFormatter());
        var logger = java.util.logging.Logger.getLogger("probe.jul");
        logger.setUseParentHandlers(false);
        logger.addHandler(stream);
        logger.log(java.util.logging.Level.SEVERE, "decaf-probe-token severe", new BadThrowable());
        logger.severe("decaf-probe-token written");
        stream.flush();
        out(jdkManager(reporting) + "/" + jdkManager(stream));
    }

    private static String jdkManager(java.util.logging.Handler handler) {
        return handler.getErrorManager().getClass() == java.util.logging.ErrorManager.class ? "jdk" : "contained";
    }

    /**
     * realpack-r6 NB1: the JDK's {@code Handler} constructor calls {@code setLevel} virtually, so
     * this override runs while the handler still holds the JDK's ErrorManager. Its report is
     * refused; it would print to the host's stderr.
     */
    public static void julWindow() {
        new Windowed();
        out("julWindow");
    }

    /** A mod handler that reports its own failure (packed as {@code probe/DecafProbe$Reporting}). */
    static final class Reporting extends java.util.logging.Handler {
        @Override public void publish(java.util.logging.LogRecord record) {
            reportError("decaf-probe-token report", new Exception("decaf-probe-token ex"),
                    java.util.logging.ErrorManager.GENERIC_FAILURE);
        }
        @Override public void flush() {}
        @Override public void close() {}
    }

    /** Reports from inside the JDK constructor (packed as {@code probe/DecafProbe$Windowed}). */
    static final class Windowed extends java.util.logging.StreamHandler {
        @Override public synchronized void setLevel(java.util.logging.Level level) {
            super.setLevel(level);
            reportError("decaf-probe-token window", null, java.util.logging.ErrorManager.GENERIC_FAILURE);
        }
    }

    /** A stream every write and flush of fails (packed as {@code probe/DecafProbe$FailingStream}). */
    static final class FailingStream extends java.io.OutputStream {
        @Override public void write(int b) throws java.io.IOException {
            throw new java.io.IOException("decaf-probe-token write");
        }
        @Override public void flush() throws java.io.IOException {
            throw new java.io.IOException("decaf-probe-token flush");
        }
    }

    /** A throwable whose {@code toString} throws (packed as {@code probe/DecafProbe$BadThrowable}). */
    static final class BadThrowable extends IllegalStateException {
        BadThrowable() {
            super("decaf-probe-token cause");
        }

        @Override public String toString() {
            throw new RuntimeException("decaf-probe-token boom");
        }
    }

    /**
     * The game-state members count, and none of them runs: the registry keeps its markers and
     * the configuration its levels.
     */
    public static void counted() {
        org.slf4j.MarkerFactory.getMarker("PACKET_SENT");
        org.apache.logging.log4j.MarkerManager.getMarker("PACKET_RECEIVED");
        org.apache.logging.log4j.Marker kept = org.apache.logging.log4j.MarkerManager.getMarker("probe.kept");
        org.slf4j.MarkerFactory.getIMarkerFactory().exists("probe.kept");
        org.apache.logging.log4j.LogManager.getContext(false);
        org.apache.logging.log4j.MarkerManager.clear();
        ((org.apache.logging.slf4j.Log4jLoggerFactory) org.slf4j.LoggerFactory.getILoggerFactory()).getLoggerContexts();
        org.apache.logging.log4j.core.config.Configurator.setRootLevel(org.apache.logging.log4j.Level.ALL);
        org.slf4j.Logger after = org.slf4j.LoggerFactory.getLogger("probe.after");
        out("after=" + after.isDebugEnabled() + "/"
                + (kept == org.apache.logging.log4j.MarkerManager.getMarker("probe.kept")));
    }
}
