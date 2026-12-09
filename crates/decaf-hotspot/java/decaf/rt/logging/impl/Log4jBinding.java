package decaf.rt.logging.impl;

import java.io.OutputStream;
import java.io.PrintStream;
import java.util.List;
import org.apache.logging.log4j.Level;
import org.apache.logging.log4j.LogManager;
import org.apache.logging.log4j.Marker;
import org.apache.logging.log4j.MarkerManager;
import org.apache.logging.log4j.core.Appender;
import org.apache.logging.log4j.core.Filter;
import org.apache.logging.log4j.core.Layout;
import org.apache.logging.log4j.core.LogEvent;
import org.apache.logging.log4j.core.LoggerContext;
import org.apache.logging.log4j.core.appender.AbstractAppender;
import org.apache.logging.log4j.core.config.AbstractConfiguration;
import org.apache.logging.log4j.core.config.Configuration;
import org.apache.logging.log4j.core.config.ConfigurationFactory;
import org.apache.logging.log4j.core.config.ConfigurationSource;
import org.apache.logging.log4j.core.config.LoggerConfig;
import org.apache.logging.log4j.core.config.Property;
import org.apache.logging.log4j.core.config.Reconfigurable;
import org.apache.logging.log4j.core.config.status.StatusConfiguration;
import org.apache.logging.log4j.core.filter.MarkerFilter;
import org.apache.logging.log4j.core.filter.RegexFilter;
import org.apache.logging.log4j.core.filter.ThresholdFilter;
import org.apache.logging.log4j.core.impl.ThrowableFormatOptions;
import org.apache.logging.log4j.core.impl.ThrowableProxy;
import org.apache.logging.log4j.core.layout.PatternLayout;
import org.apache.logging.log4j.core.pattern.ThrowablePatternConverter;
import org.apache.logging.log4j.core.util.Throwables;
import org.apache.logging.log4j.message.Message;
import org.apache.logging.log4j.message.MultiformatMessage;
import org.apache.logging.log4j.status.StatusLogger;

/**
 * The Log4j side of {@code decaf.rt.logging.GameLogging}, which documents it: everything that
 * names a log4j-core class. It compiles only against the logging jars, so it sits apart, as
 * {@code decaf.rt.mixin.impl} does, and {@code GameLogging} finds it reflectively: a runtime built
 * without it (a test's partial runtime, a shim build) still loads, and a parent that serves the
 * logging libraries without it fails loudly ({@code GameLogging.bindable}).
 */
public final class Log4jBinding {
    private Log4jBinding() {}

    /** The configuration names {@code GameLogging.Config} uses. */
    enum Config { SERVER, FML_SERVER, CLIENT, FML_CLIENT }

    private static final PrintStream DISCARD = new PrintStream(OutputStream.nullOutputStream());

    /** Binds Log4j and slf4j on the parent with the named launcher configuration. */
    public static void bind(String name) {
        bind(Config.valueOf(name));
    }

    private static void bind(Config config) {
        Thread thread = Thread.currentThread();
        ClassLoader context = thread.getContextClassLoader();
        // Log4j reads its properties and plugins through the context loader: the parent's.
        thread.setContextClassLoader(Log4jBinding.class.getClassLoader());
        try {
            if (config == Config.FML_SERVER && System.getProperty("log4j2.disable.jmx") == null
                    && System.getenv("LOG4J_DISABLE_JMX") == null) {
                // FML's Entrypoint.overwriteLoggingConfiguration, first thing.
                System.setProperty("log4j2.disable.jmx", "true");
            }
            StatusLogger.getLogger().getFallbackListener().setStream(DISCARD);
            if (config == Config.FML_SERVER || config == Config.FML_CLIENT) fmlMarkers();
            ConfigurationFactory.setConfigurationFactory(new Factory(config));
            // Creates and starts the context through Factory: the one every mod call reaches.
            LogManager.getContext(false);
            // slf4j binds its provider (log4j-slf4j2-impl's) on first use, as do the MDC adapter
            // and the marker factory.
            org.slf4j.LoggerFactory.getILoggerFactory();
            org.slf4j.MarkerFactory.getIMarkerFactory();
            org.slf4j.MDC.getMDCAdapter();
        } finally {
            thread.setContextClassLoader(context);
        }
    }

    /**
     * FML's {@code net.neoforged.fml.Logging} static initializer (fancymodloader loader 12.0.12):
     * it makes its markers and gives {@code FORGEMOD} the parent {@code LOADING}. It runs before
     * any other mod is constructed, on either side: {@code FMLModContainer.constructMod} calls
     * {@code AutomaticEventSubscriber.inject} right after constructing a mod, and {@code inject}
     * reads {@code Logging.LOADING} first thing; the neoforge mod is constructed first, since
     * every mod depends on it. Both classes are FML's, not a side's ({@code ServerModLoader} and
     * {@code ClientModLoader} read {@code Logging} only after loading, or on an error). A NeoForge mod reads
     * {@code FORGEMOD[ LOADING ]} (the real server's answer at mod construction), and Log4j's
     * marker filters see the link. Minecraft's own links ({@code Connection}) are made later
     * and at a time Decaf cannot know: a mod's lookup of those names counts
     * ({@code decaf.rt.sandbox.GameMarkers}).
     */
    private static void fmlMarkers() {
        Marker loading = null;
        for (String name : new String[] {"CORE", "LOADING", "SCAN", "SPLASH", "CAPABILITIES", "MODELLOADING"}) {
            Marker marker = MarkerManager.getMarker(name);
            if (name.equals("LOADING")) loading = marker;
        }
        MarkerManager.getMarker("FORGEMOD").addParents(loading);
    }

    /** Hands every context Decaf's configuration, whatever location or source it was asked for. */
    private static final class Factory extends ConfigurationFactory {
        private final Config config;

        Factory(Config config) {
            this.config = config;
        }

        @Override
        protected String[] getSupportedTypes() {
            return new String[] {"*"};
        }

        @Override
        public Configuration getConfiguration(LoggerContext context, ConfigurationSource source) {
            return new GameConfiguration(context, config);
        }

        @Override
        public Configuration getConfiguration(LoggerContext context, String name, java.net.URI location) {
            return new GameConfiguration(context, config);
        }

        @Override
        public Configuration getConfiguration(LoggerContext context, String name, java.net.URI location,
                ClassLoader loader) {
            return new GameConfiguration(context, config);
        }
    }

    /** One launcher's levels, filters and (silent) appenders. */
    static final class GameConfiguration extends AbstractConfiguration implements Reconfigurable {
        private final Config config;

        GameConfiguration(LoggerContext context, Config config) {
            super(context, ConfigurationSource.NULL_SOURCE);
            this.config = config;
            setName("Decaf " + config);
            // No JVM shutdown hook: Decaf owns the process's shutdown.
            isShutdownHookEnabled = false;
        }

        @Override
        public Configuration reconfigure() {
            return new GameConfiguration(getLoggerContext(), config);
        }

        @Override
        protected void doConfigure() {
            switch (config) {
                case SERVER -> server();
                case FML_SERVER -> fmlServer();
                // A NeoForge client keeps the launcher's configuration (below, fmlMarkers).
                case CLIENT, FML_CLIENT -> client();
            }
        }

        /** Mojang's {@code log4j2.xml} (com.mojang:logging:1.7.12). */
        private void server() {
            new StatusConfiguration().withStatus("WARN").initialize();
            LoggerConfig root = getRootLogger();
            root.setLevel(Level.INFO);
            root.addFilter(MarkerFilter.createFilter("NETWORK_PACKETS", Filter.Result.DENY, Filter.Result.NEUTRAL));
            String pattern = "[%d{HH:mm:ss}] [%t/%level]: %msg{nolookups}%n";
            appender(root, "SysOut", Silent.Kind.LAYOUT, pattern, true, null);
            appender(root, "File", Silent.Kind.LAYOUT, pattern, true, null);
            appender(root, "ServerGuiConsole", Silent.Kind.LAYOUT, "[%d{HH:mm:ss} %level]: %msg{nolookups}%n", true, null);
        }

        /** The launcher's {@code client-1.21.2.xml}. */
        private void client() {
            new StatusConfiguration().withStatus("WARN").initialize();
            LoggerConfig root = getRootLogger();
            root.setLevel(Level.INFO);
            root.addFilter(MarkerFilter.createFilter("NETWORK_PACKETS", Filter.Result.DENY, Filter.Result.NEUTRAL));
            appender(root, "SysOut", Silent.Kind.LEGACY_XML, null, true, null);
            appender(root, "File", Silent.Kind.LAYOUT, "[%d{HH:mm:ss}] [%t/%level]: %msg{nolookups}%n", true, null);
        }

        /** FML's {@code net/neoforged/fml/startup/log4j2.xml}, with its defaults. */
        private void fmlServer() {
            new StatusConfiguration().withStatus("warn").initialize();
            addFilter(ThresholdFilter.createFilter(Level.WARN, Filter.Result.ACCEPT, Filter.Result.NEUTRAL));
            for (String denied : List.of("NETWORK_PACKETS", "CLASSLOADING", "LAUNCHPLUGIN", "CLASSDUMP", "AXFORM",
                    "EVENTBUS", "DISTXFORM", "SCAN", "REGISTRIES", "REGISTRYDUMP", "SPLASH", "RESOURCE-CACHE")) {
                addFilter(MarkerFilter.createFilter(denied, Filter.Result.DENY, Filter.Result.NEUTRAL));
            }
            for (String accepted : List.of("FORGEMOD", "LOADING", "CORE")) {
                addFilter(MarkerFilter.createFilter(accepted, Filter.Result.ACCEPT, Filter.Result.NEUTRAL));
            }
            for (String name : List.of("com.mojang", "net.minecraft",
                    "net.neoforged.fml.classloading.transformation.ClassTransformer")) {
                addLogger(name, LoggerConfig.newBuilder().withConfig(this).withLoggerName(name)
                        .withLevel(Level.INFO).withAdditivity(true).build());
            }
            try {
                String netty = "io.netty.util.internal.PlatformDependent0";
                Filter regexes = org.apache.logging.log4j.core.filter.CompositeFilter.createFilters(new Filter[] {
                    RegexFilter.createFilter("^direct buffer constructor: unavailable$", null, false,
                            Filter.Result.DENY, Filter.Result.NEUTRAL),
                    RegexFilter.createFilter("^jdk\\.internal\\.misc\\.Unsafe\\.allocateUninitializedArray\\(int\\): unavailable$",
                            null, false, Filter.Result.DENY, Filter.Result.NEUTRAL),
                });
                addLogger(netty, LoggerConfig.newBuilder().withConfig(this).withLoggerName(netty)
                        .withAdditivity(true).withFilter(regexes).build());
            } catch (IllegalAccessException e) {
                throw new IllegalStateException(e);
            }
            LoggerConfig root = getRootLogger();
            root.setLevel(Level.ALL);
            appender(root, "Console", Silent.Kind.FML_CONSOLE,
                    "[%d{HH:mm:ss}] [%t/%level] [%c{2.}/%markerSimpleName]: %msg{nolookup}%n", false, Level.INFO);
            appender(root, "ServerGuiConsole", Silent.Kind.LAYOUT,
                    "[%d{HH:mm:ss}] [%t/%level] [%c{2.}/%markerSimpleName]: %msg{nolookup}%n", true, Level.INFO);
            String file = "[%d{ddMMMyyyy HH:mm:ss.SSS}] [%t/%level] [%logger/%markerSimpleName]: %msg{nolookup}%n%xEx";
            appender(root, "File", Silent.Kind.LAYOUT, file, true, Level.INFO);
            appender(root, "DebugFile", Silent.Kind.LAYOUT, file, true, Level.DEBUG);
        }

        private void appender(LoggerConfig root, String name, Silent.Kind kind, String pattern,
                boolean alwaysWriteExceptions, Level level) {
            Layout<?> layout = pattern == null ? null : PatternLayout.newBuilder().withConfiguration(this)
                    .withPattern(pattern).withAlwaysWriteExceptions(alwaysWriteExceptions).build();
            Silent appender = new Silent(name, kind, layout, this);
            addAppender(appender);
            root.addAppender(appender, level, null);
        }
    }

    /**
     * A real appender's formatting with nowhere to write. Exceptions propagate to Log4j's
     * {@code AppenderControl}, which handles them as it does a real appender's
     * ({@code ignoreExceptions}, the default of every real appender here).
     */
    static final class Silent extends AbstractAppender {
        enum Kind { LAYOUT, FML_CONSOLE, LEGACY_XML }

        private final Kind kind;
        private final FmlThrowable fmlThrowable;

        Silent(String name, Kind kind, Layout<?> layout, Configuration config) {
            super(name, null, layout, true, Property.EMPTY_ARRAY);
            this.kind = kind;
            this.fmlThrowable = kind == Kind.FML_CONSOLE ? new FmlThrowable(config) : null;
        }

        @Override
        public void append(LogEvent event) {
            switch (kind) {
                // Console, RollingRandomAccessFile and Queue all run the layout once per event.
                case LAYOUT -> getLayout().toSerializable(event);
                case FML_CONSOLE -> {
                    StringBuilder text = new StringBuilder((String) getLayout().toSerializable(event));
                    fmlThrowable.format(event, text);
                }
                case LEGACY_XML -> legacyXml(event);
            }
        }
    }

    /**
     * FML's {@code TransformingThrowablePatternConverter.format} ({@code %tEx}, the end of its
     * console pattern), whose mod-visible work is all core's: the event's {@code ThrowableProxy}
     * and its extended rendering. FML passes an {@code ExtraDataTextRenderer} that wraps the
     * options' renderer to append its transformer audit after a frame; this passes the wrapped
     * renderer itself.
     */
    static final class FmlThrowable extends ThrowablePatternConverter {
        private static final String SUFFIX_FLAG = "☃☃☃☃☃SUFFIXFLAG☃☃☃☃☃";

        FmlThrowable(Configuration config) {
            super("TransformingThrowable", "throwable", new String[0], config);
        }

        @Override
        public void format(LogEvent event, StringBuilder text) {
            ThrowableProxy proxy = event.getThrownProxy();
            Throwable thrown = event.getThrown();
            if ((thrown != null || proxy != null) && options.anyLines()) {
                if (proxy == null) {
                    super.format(event, text);
                    return;
                }
                int length = text.length();
                if (length > 0 && !Character.isWhitespace(text.charAt(length - 1))) text.append(' ');
                ThrowableFormatOptions o = options;
                proxy.formatExtendedStackTraceTo(text, o.getIgnorePackages(), o.getTextRenderer(), SUFFIX_FLAG,
                        o.getSeparator());
            }
        }
    }

    /**
     * What Mojang's {@code LegacyXMLLayout.toSerializable} (com.mojang:logging:1.7.12, the client's
     * console layout with its defaults: no location, no properties) asks of an event, in order.
     */
    static void legacyXml(LogEvent event) {
        Message message = event.getMessage();
        if (message != null) {
            boolean xml = false;
            if (message instanceof MultiformatMessage multi) {
                for (String format : multi.getFormats()) {
                    if (format.equalsIgnoreCase("XML")) {
                        xml = true;
                        break;
                    }
                }
            }
            if (xml) {
                ((MultiformatMessage) message).getFormattedMessage(new String[] {"xml"});
            } else {
                event.getMessage().getFormattedMessage();
            }
        }
        if (event.getContextStack().getDepth() > 0) event.getContextStack().toString();
        Throwable thrown = event.getThrown();
        if (thrown != null) Throwables.toStringList(thrown);
    }
}
