package probe;

import java.util.Map;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;
import org.slf4j.MDC;
import org.slf4j.Marker;
import org.slf4j.MarkerFactory;
import org.slf4j.spi.LocationAwareLogger;

/**
 * The logging answers a mod sees (docs/hotspot/sandbox.md, "Game logging"). Every row is
 * computed before anything is printed.
 *
 * <p>The oracle (tests/logging/oracle/oracle.sh) runs {@link #rows(boolean)} with {@code true}
 * as a mod of the real Fabric and NeoForge 26.3 dedicated servers, and under the launcher's
 * client configuration; the rows they printed are tests/logging/*.txt. Decaf's test runs it
 * with {@code false} as a Decaf mod, which leaves out the rows whose calls Decaf counts (a
 * counted call has no real answer to compare): the link state of the markers Minecraft's
 * {@code Connection} links, and {@code IMarkerFactory.exists}.
 */
public final class LogRows {
    /** Counts how often logging formats it. */
    static final class Counted {
        int n;

        @Override
        public String toString() {
            n++;
            return "c";
        }
    }

    /** Counts how often logging reads it as a throwable. */
    static final class Boom extends RuntimeException {
        int message;
        int localized;
        int trace;

        Boom() {
            super("boom");
        }

        @Override
        public String getMessage() {
            message++;
            return "boom";
        }

        @Override
        public String getLocalizedMessage() {
            localized++;
            return getMessage();
        }

        @Override
        public StackTraceElement[] getStackTrace() {
            trace++;
            return super.getStackTrace();
        }

        String counts() {
            return message + "/" + localized + "/" + trace;
        }
    }

    /** A mod's own log4j message: counts every call logging makes on it. */
    static class Msg implements org.apache.logging.log4j.message.Message {
        int formatted;
        int format;
        int parameters;
        int throwable;

        @Override
        public String getFormattedMessage() {
            formatted++;
            return "m";
        }

        @Override
        public String getFormat() {
            format++;
            return "m";
        }

        @Override
        public Object[] getParameters() {
            parameters++;
            return null;
        }

        @Override
        public Throwable getThrowable() {
            throwable++;
            return null;
        }

        String counts() {
            return formatted + "/" + format + "/" + parameters + "/" + throwable;
        }
    }

    /** The same, offering an XML format (Mojang's client console layout asks for one). */
    static final class MultiMsg extends Msg implements org.apache.logging.log4j.message.MultiformatMessage {
        int formats;
        int formattedAs;

        @Override
        public String getFormattedMessage(String[] wanted) {
            formattedAs++;
            return "x";
        }

        @Override
        public String[] getFormats() {
            formats++;
            return new String[] {"JSON", "xml"};
        }

        @Override
        String counts() {
            return super.counts() + "/" + formats + "/" + formattedAs;
        }
    }

    /** A throwable with a cause and a suppressed one, each counting what logging reads. */
    static Boom chained() {
        Boom top = new Boom();
        top.initCause(new Boom());
        top.addSuppressed(new Boom());
        return top;
    }

    static String chainCounts(Boom top) {
        return top.counts() + "+" + ((Boom) top.getCause()).counts() + "+" + ((Boom) top.getSuppressed()[0]).counts();
    }

    private final StringBuilder rows = new StringBuilder();
    private boolean oracle;

    /*
     * throwableRows: the rows that log a Boom are left out on Decaf. Logging renders a throwable
     * by reading its stack trace, which calls Boom's override, and the override's
     * super.getStackTrace() is the mod's own observation of a trace that ends in Decaf's launcher
     * frames: counted (docs/hotspot/bridge.md, M-stack), so it has no real answer to compare.
     */

    /** Whether a row looks up a marker Minecraft links: Decaf counts the lookup. */
    private boolean skip(String marker) {
        return !oracle && java.util.Set.of("NETWORK_PACKETS", "PACKET_RECEIVED", "PACKET_SENT").contains(marker);
    }

    private void row(String key, Object value) {
        rows.append(key).append('=').append(value).append('\n');
    }

    private static String levels(Logger l, Marker m) {
        if (m == null) {
            return "" + l.isTraceEnabled() + l.isDebugEnabled() + l.isInfoEnabled() + l.isWarnEnabled() + l.isErrorEnabled();
        }
        return "" + l.isTraceEnabled(m) + l.isDebugEnabled(m) + l.isInfoEnabled(m) + l.isWarnEnabled(m) + l.isErrorEnabled(m);
    }

    /** The rows, one {@code key=value} per line; {@code oracle} adds the counted ones. */
    public static String rows(boolean oracle) {
        LogRows r = new LogRows();
        r.oracle = oracle;
        r.links();
        r.slf4j();
        r.markers();
        r.mdc();
        r.log4j();
        return r.rows.toString();
    }

    private void slf4j() {
        Logger a = LoggerFactory.getLogger("probe.demo");
        Logger b = LoggerFactory.getLogger(LogRows.class);
        row("slf4j.name", a.getName());
        row("slf4j.classname", b.getName());
        row("slf4j.class", a.getClass().getName());
        row("slf4j.locationAware", a instanceof LocationAwareLogger);
        row("slf4j.same", a == LoggerFactory.getLogger("probe.demo"));
        row("slf4j.factory", LoggerFactory.getILoggerFactory().getClass().getName());
        row("slf4j.levels", levels(a, null));
        for (String name : new String[] {"NETWORK_PACKETS", "FORGEMOD", "CLASSLOADING", "probe.marker"}) {
            if (skip(name)) continue;
            row("slf4j.levels." + name, levels(a, MarkerFactory.getMarker(name)));
        }
        row("slf4j.levels.net.minecraft", levels(LoggerFactory.getLogger("net.minecraft.server.Probe"), null));
        row("slf4j.levels.com.mojang", levels(LoggerFactory.getLogger("com.mojang.Probe"), null));
        row("slf4j.levels.root", levels(LoggerFactory.getLogger(Logger.ROOT_LOGGER_NAME), null));

        Counted c = new Counted();
        a.trace("{}", c);
        row("format.trace", c.n);
        c = new Counted();
        a.debug("{}", c);
        row("format.debug", c.n);
        c = new Counted();
        a.info("{}", c);
        row("format.info", c.n);
        c = new Counted();
        a.warn("{}", c);
        row("format.warn", c.n);
        c = new Counted();
        a.error("{}", c);
        row("format.error", c.n);
        c = new Counted();
        Counted d = new Counted();
        a.info("{} {}", c, d);
        row("format.info2", c.n + "/" + d.n);
        c = new Counted();
        a.info("{} {} {}", c, c, c);
        row("format.info3", c.n);
        if (!skip("NETWORK_PACKETS")) {
            c = new Counted();
            a.info(MarkerFactory.getMarker("NETWORK_PACKETS"), "{}", c);
            row("format.info.NETWORK_PACKETS", c.n);
        }
        c = new Counted();
        a.debug(MarkerFactory.getMarker("FORGEMOD"), "{}", c);
        row("format.debug.FORGEMOD", c.n);
        if (!skip("NETWORK_PACKETS")) {
            c = new Counted();
            a.warn(MarkerFactory.getMarker("NETWORK_PACKETS"), "{}", c);
            row("format.warn.NETWORK_PACKETS", c.n);
        }
        c = new Counted();
        a.atInfo().addArgument(c).log("{}");
        row("format.atInfo", c.n);
        c = new Counted();
        a.atDebug().addArgument(c).log("{}");
        row("format.atDebug", c.n);
        row("slf4j.atInfo.class", a.atInfo().getClass().getName());
        row("slf4j.atDebug.class", a.atDebug().getClass().getName());
        row("slf4j.atTrace.class", a.atTrace().getClass().getName());
        if (!oracle) return; // the throwable rows below are counted on Decaf (see throwableRows)
        Boom boom = new Boom();
        a.info("x", boom);
        row("throwable.info", boom.counts());
        boom = new Boom();
        a.debug("x", boom);
        row("throwable.debug", boom.counts());
        boom = new Boom();
        a.error("x {}", "y", boom);
        row("throwable.error", boom.counts());
        boom = chained();
        a.warn("x", boom);
        row("throwable.chain.warn", chainCounts(boom));
        boom = chained();
        a.debug("x", boom);
        row("throwable.chain.debug", chainCounts(boom));
        if (!skip("NETWORK_PACKETS")) {
            // Log4j formats the message when it makes the event, before the root logger's filter:
            // only what the appenders render (here the throwable) shows the filter's decision.
            boom = new Boom();
            a.info(MarkerFactory.getMarker("NETWORK_PACKETS"), "x", boom);
            row("throwable.info.NETWORK_PACKETS", boom.counts());
        }
    }

    /** The game's own marker links, as a mod sees them when it starts. */
    private void links() {
        for (String name : new String[] {"NETWORK", "NETWORK_PACKETS", "PACKET_RECEIVED", "PACKET_SENT"}) {
            if (skip(name)) continue;
            Marker m = MarkerFactory.getMarker(name);
            row("link." + name, m.hasReferences() + "/" + m);
        }
        for (String name : new String[] {"FORGEMOD", "LOADING", "CORE"}) {
            row("link.log4j." + name, org.apache.logging.log4j.MarkerManager.getMarker(name));
        }
    }

    /** A token that must never reach the process's stdout or stderr. */
    public static final String TOKEN = "decaf-probe-token";

    /**
     * Logs {@link #TOKEN} at every level, through slf4j and Log4j, with throwables and markers:
     * whatever the game's appenders would print, Decaf's print nowhere.
     */
    public static void loud() {
        Logger a = LoggerFactory.getLogger("probe.loud");
        RuntimeException e = new IllegalStateException(TOKEN + "-throwable");
        e.addSuppressed(new IllegalArgumentException(TOKEN + "-suppressed"));
        a.error(TOKEN + " {}", "error", e);
        a.warn(TOKEN + " {}", "warn", e);
        a.info(TOKEN + " {}", "info", e);
        a.debug(TOKEN + " {}", "debug", e);
        a.trace(TOKEN + " {}", "trace", e);
        a.info(MarkerFactory.getMarker("FORGEMOD"), TOKEN + " forgemod");
        a.atError().setMessage(TOKEN + " builder").setCause(e).log();
        org.apache.logging.log4j.Logger l = org.apache.logging.log4j.LogManager.getLogger("probe.loud4j");
        l.fatal(TOKEN + " fatal", e);
        l.error(new MultiMsg(), e);
        l.info(TOKEN + " {} {}", "two", "args");
        org.apache.logging.log4j.LogManager.getLogger("net.minecraft.Probe").info(TOKEN + " game logger");
        // Asks Log4j for a format its message factory rejects: a status warning, at most.
        l.printf(org.apache.logging.log4j.Level.ERROR, "%d " + TOKEN, "not a number");
    }

    private void markers() {
        Marker m = MarkerFactory.getMarker("probe.m");
        Marker detached = MarkerFactory.getDetachedMarker("probe.d");
        row("marker.class", m.getClass().getName());
        row("marker.name", m.getName());
        row("marker.same", m == MarkerFactory.getMarker("probe.m"));
        row("marker.detached.class", detached.getClass().getName());
        row("marker.detached.same", detached == MarkerFactory.getDetachedMarker("probe.d"));
        row("marker.factory", MarkerFactory.getIMarkerFactory().getClass().getName());
        if (oracle) {
            row("marker.exists", MarkerFactory.getIMarkerFactory().exists("probe.m") + "/"
                    + MarkerFactory.getIMarkerFactory().exists("probe.never"));
        }
        m.add(detached);
        row("marker.contains", m.contains(detached) + "/" + m.contains("probe.d") + "/" + m.hasReferences());
        row("marker.global", MarkerFactory.getMarker("probe.m").contains("probe.d"));
        row("marker.equals", m.equals(MarkerFactory.getMarker("probe.m")) + "/" + m.toString());
    }

    private void mdc() {
        row("mdc.adapter", MDC.getMDCAdapter().getClass().getName());
        MDC.put("k", "v");
        row("mdc.get", MDC.get("k"));
        Map<String, String> copy = MDC.getCopyOfContextMap();
        row("mdc.copy", copy);
        MDC.remove("k");
        row("mdc.removed", MDC.get("k"));
        MDC.put("a", "1");
        MDC.clear();
        row("mdc.cleared", MDC.get("a") + "/" + MDC.getCopyOfContextMap());
        MDC.pushByKey("q", "x");
        MDC.pushByKey("q", "y");
        row("mdc.deque", MDC.popByKey("q") + "/" + MDC.getMDCAdapter().getCopyOfDequeByKey("q"));
    }

    private void log4j() {
        org.apache.logging.log4j.Logger l = org.apache.logging.log4j.LogManager.getLogger("probe.l4j");
        row("log4j.class", l.getClass().getName());
        row("log4j.levels", "" + l.isTraceEnabled() + l.isDebugEnabled() + l.isInfoEnabled() + l.isWarnEnabled()
                + l.isErrorEnabled());
        row("log4j.level", l.getLevel());
        row("log4j.messageFactory", l.getMessageFactory().getClass().getName());
        row("log4j.root", org.apache.logging.log4j.LogManager.getRootLogger().getName());
        row("log4j.classname", org.apache.logging.log4j.LogManager.getLogger(LogRows.class).getName());
        Counted c = new Counted();
        l.info("{}", c);
        row("log4j.format.info", c.n);
        c = new Counted();
        l.debug("{}", c);
        row("log4j.format.debug", c.n);
        c = new Counted();
        l.info(new org.apache.logging.log4j.message.ObjectMessage(c));
        row("log4j.format.object", c.n);
        if (!skip("NETWORK_PACKETS")) {
            c = new Counted();
            l.info(org.apache.logging.log4j.MarkerManager.getMarker("NETWORK_PACKETS"), "{}", c);
            row("log4j.format.NETWORK_PACKETS", c.n);
        }
        Msg msg = new Msg();
        l.info(msg);
        row("log4j.message.info", msg.counts());
        msg = new Msg();
        l.debug(msg);
        row("log4j.message.debug", msg.counts());
        msg = new Msg();
        l.trace(msg);
        row("log4j.message.trace", msg.counts());
        if (!skip("NETWORK_PACKETS")) {
            msg = new Msg();
            l.info(org.apache.logging.log4j.MarkerManager.getMarker("NETWORK_PACKETS"), msg);
            row("log4j.message.NETWORK_PACKETS", msg.counts());
        }
        MultiMsg multi = new MultiMsg();
        l.info(multi);
        row("log4j.multi.info", multi.counts());
        multi = new MultiMsg();
        l.debug(multi);
        row("log4j.multi.debug", multi.counts());
        if (oracle) {
            // Counted on Decaf, like the slf4j throwable rows (see throwableRows).
            Boom boom = chained();
            l.error(new Msg(), boom);
            row("log4j.throwable.error", chainCounts(boom));
        }
        org.apache.logging.log4j.ThreadContext.put("t", "1");
        row("log4j.threadContext", org.apache.logging.log4j.ThreadContext.get("t") + "/" + MDC.get("t"));
        org.apache.logging.log4j.ThreadContext.clearAll();
    }
}
