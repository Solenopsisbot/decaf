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
