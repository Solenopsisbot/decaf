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
        org.apache.logging.log4j.status.StatusLogger.getLogger().getStatusData();
        ((org.apache.logging.slf4j.Log4jLoggerFactory) org.slf4j.LoggerFactory.getILoggerFactory()).getLoggerContexts();
        org.apache.logging.log4j.core.config.Configurator.setRootLevel(org.apache.logging.log4j.Level.ALL);
        org.slf4j.Logger after = org.slf4j.LoggerFactory.getLogger("probe.after");
        out("after=" + after.isDebugEnabled() + "/"
                + (kept == org.apache.logging.log4j.MarkerManager.getMarker("probe.kept")));
    }
}
