package probe;

import org.apache.logging.log4j.Level;
import org.apache.logging.log4j.status.StatusConsoleListener;
import org.apache.logging.log4j.status.StatusLogger;
import org.apache.logging.log4j.util.PropertiesUtil;
import org.apache.logging.log4j.util.PropertySource;
import org.slf4j.LoggerFactory;
import org.slf4j.MarkerFactory;

/**
 * The second review's attacks on the game's logging (tests/mixin.rs,
 * {@code a_mod_cannot_reach_the_games_logging_state}), one entrypoint each. Each attack runs as
 * the review ran it; the entrypoint after it ({@link #live}) reports what the game's logging
 * still answers. Every one printed to Decaf's real stdout or stderr, or changed the game's
 * logging, with nothing counted, before the fix.
 */
public class Holes {
    static void out(String s) {
        throw new AssertionError("OBSERVED " + s);
    }

    static final String TOKEN = "decaf-hole-token";

    /** The game's logging after an attack: a logger the game made keeps answering. */
    public static void live() {
        org.slf4j.Logger logger = LoggerFactory.getLogger("audit.live");
        out("live=" + logger.isInfoEnabled() + "/" + logger.getClass().getName());
    }

    /**
     * Finding 1: a subclass of the binding's factory is handed the game's LoggerContext by
     * {@code AbstractLoggerAdapter#getLogger}, and terminating it turned every logger off.
     */
    public static void steal() {
        StealFactory factory = new StealFactory();
        factory.getLogger("audit.steal");
        ((org.apache.logging.log4j.spi.Terminable) factory.stolen).terminate();
    }

    static class StealFactory extends org.apache.logging.slf4j.Log4jLoggerFactory {
        Object stolen;

        StealFactory() {
            super(new org.apache.logging.slf4j.Log4jMarkerFactory());
        }

        @Override
        protected org.slf4j.Logger newLogger(String name, org.apache.logging.log4j.spi.LoggerContext context) {
            stolen = context;
            return super.newLogger(name, context);
        }
    }

    /**
     * Finding 2: a console status listener printed to Decaf's real stdout, ahead of its report.
     * Now the status logger counts, and its answer (a class, not an interface) refuses where it
     * returns.
     */
    public static void status() {
        StatusLogger.getLogger().registerListener(new StatusConsoleListener(Level.ALL));
        StatusLogger.getLogger().error(TOKEN + " status");
    }

    /** Finding 2: the listener alone, whose constructor binds the host's System.out. */
    public static void listener() {
        new StatusConsoleListener(Level.ALL).log(null);
    }

    /**
     * Finding 3: a detached marker by a name the game links is the global one; one by a mod's own
     * name is the library's own answer.
     */
    public static void detached() {
        MarkerFactory.getDetachedMarker("PACKET_SENT");
        MarkerFactory.getIMarkerFactory().getDetachedMarker("NETWORK_PACKETS");
        out("own=" + MarkerFactory.getDetachedMarker("probe.detached").getName());
    }

    /** Finding 4: slf4j's test hooks unbind the game's provider and print to the host's stderr. */
    public static void friend() {
        org.slf4j.ILoggerFactory before = LoggerFactory.getILoggerFactory();
        org.slf4j.LoggerFactoryFriend.setDetectLoggerNameMismatch(true);
        LoggerFactory.getLogger(String.class);
        org.slf4j.LoggerFactoryFriend.reset();
        out("same=" + (LoggerFactory.getILoggerFactory() == before));
    }

    /** Finding 5: slf4j's own reporting reads System.err itself. */
    public static void report() {
        org.slf4j.helpers.Reporter.error(TOKEN + " reporter");
        org.slf4j.helpers.Util.report(TOKEN + " util");
        out("reported");
    }

    /** Finding 5: a property source a mod adds answers Log4j's reads for the whole JVM. */
    public static void props() {
        PropertiesUtil properties = PropertiesUtil.getProperties();
        properties.addPropertySource(new ModSource());
        properties.reload();
        out("injected=" + properties.getStringProperty("audit.injected"));
    }

    static final class ModSource implements PropertySource {
        @Override
        public int getPriority() {
            return -1000;
        }

        @Override
        public String getProperty(String key) {
            return key.equals("audit.injected") ? "yes" : null;
        }

        @Override
        public boolean containsProperty(String key) {
            return key.equals("audit.injected");
        }
    }

    /** The class of bug behind finding 5: a library field holding the host's System.err. */
    public static void stream() {
        org.apache.logging.log4j.simple.internal.SimpleProvider.Config.INSTANCE.stream.println(TOKEN + " stream");
    }
}
