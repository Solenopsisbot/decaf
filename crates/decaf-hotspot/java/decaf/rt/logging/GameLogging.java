package decaf.rt.logging;

/**
 * The game's logging, bound the way the real launcher binds it, with every appender silent
 * (docs/hotspot/sandbox.md, "Game logging").
 *
 * <p>Minecraft binds slf4j to Log4j: {@code log4j-slf4j2-impl} and {@code log4j-core} sit on the
 * class path next to {@code slf4j-api} and {@code log4j-api}. Without a provider slf4j hands a mod
 * {@code NOPLogger} (name "NOP", every level off, never formats its arguments), {@code BasicMarker}
 * and an MDC that forgets every value, and log4j-api falls back to its {@code SimpleLogger}: a
 * mod ran clean on answers the game never gives. This class puts the real binding in place before
 * any mod loads, so every answer a mod reads comes from the real Log4j 2.26.0 code.
 *
 * <p><b>Which configuration.</b> The launcher decides, and it differs by loader and side:
 * <ul>
 * <li>{@link Config#SERVER}: a vanilla or Fabric dedicated server. Nothing sets
 *     {@code log4j.configurationFile}, so Log4j finds {@code log4j2.xml} on the class path, the
 *     one in Mojang's {@code com.mojang:logging:1.7.12} jar (SHA-256 {@code 3c7ac974…}). Fabric
 *     Loader 0.20.1 leaves it alone. Root level INFO with a {@code NETWORK_PACKETS} marker filter
 *     on the root logger; appenders SysOut, File, ServerGuiConsole (a queue for the server GUI)
 *     and Tracy.
 * <li>{@link Config#FML_SERVER}: a NeoForge 26.3.0.101 dedicated server. FML's
 *     {@code Entrypoint.overwriteLoggingConfiguration} (fancymodloader loader 12.0.12) sets
 *     {@code log4j2.disable.jmx} and reconfigures Log4j from its own
 *     {@code net/neoforged/fml/startup/log4j2.xml}: root level ALL, configuration-wide filters
 *     (WARN and above always pass; {@code NETWORK_PACKETS}, {@code CLASSLOADING} and ten more
 *     markers are denied, {@code FORGEMOD}, {@code LOADING} and {@code CORE} accepted), INFO for
 *     {@code com.mojang} and {@code net.minecraft}; appenders Console, ServerGuiConsole, File (each
 *     at INFO) and DebugFile (at DEBUG). The {@code ${sys:forge.logging.*}} lookups take their
 *     defaults, as on a launch without those flags.
 * <li>{@link Config#CLIENT}: a vanilla or Fabric client. The launcher passes
 *     {@code -Dlog4j.configurationFile=client-1.21.2.xml} (the 26.3 version JSON's
 *     {@code logging.client}, SHA-1 {@code 39384bd1…}). Root INFO with the same marker filter;
 *     appenders SysOut ({@code LegacyXMLLayout}), File and Tracy.
 * <li>{@link Config#FML_CLIENT}: a NeoForge client. FML's {@code Entrypoint.startup} calls
 *     {@code overwriteLoggingConfiguration} only when no {@code log4j2.configurationFile},
 *     {@code log4j.configurationFile} or {@code LOG4J_CONFIGURATION_FILE} is set
 *     ({@code hasCustomLoggingConfiguration}), so the launcher's client configuration stays, and
 *     neither its JMX property nor its XML applies. FML's markers are made and linked before
 *     mods as on the server ({@code impl.Log4jBinding#fmlMarkers}).
 * </ul>
 * The levels, filters and loggers are built here with Log4j's own builders, so Log4j itself
 * answers {@code isEnabled}, {@code getLevel} and every filter decision, as it does in the game.
 *
 * <p><b>Silent appenders.</b> Each real appender is replaced by a {@code impl.Log4jBinding.Silent} one with the
 * same name, level and layout pattern that formats each event as the real one does and writes the
 * text nowhere. Formatting is what a mod can observe: Log4j calls the mod's objects while it
 * formats ({@code toString} of a parameter it formats lazily, a mod {@code Message}'s
 * {@code getFormattedMessage} once per appender, a mod {@code Throwable}'s {@code getMessage},
 * {@code getLocalizedMessage} and {@code getStackTrace} once per appender that renders it). The
 * stand-ins differ from the real appenders only where a mod cannot look:
 * <ul>
 * <li>the bytes go nowhere (no console, no {@code logs/latest.log}, no queue for the GUI);
 * <li>Tracy is left out: on a server (and a client without {@code --tracy}) its target has no
 *     listener, and {@code LogListeners.Target.post} returns before formatting. The location its
 *     {@code %F:%L} would compute is seen only by appenders;
 * <li>FML's {@code %highlightForge} (colours) and terminalconsoleappender's
 *     {@code %minecraftFormatting} (strips {@code §} codes) only rewrite the text their inner
 *     pattern produced; their inner pattern is kept. FML's {@code %tEx} is
 *     {@code impl.Log4jBinding.FmlThrowable}: core's {@code ThrowableProxy} rendering, as FML's converter does it,
 *     with a plain text renderer for FML's {@code ExtraDataTextRenderer}, which only appends
 *     transformer audit text;
 * <li>Mojang's {@code LegacyXMLLayout} (client SysOut) is {@code impl.Log4jBinding.legacyXml}: the calls it makes on
 *     the event, with core's own {@code Throwables.toStringList};
 * <li>no shutdown hook and no JMX MBeans beyond what the real launcher registers.
 * </ul>
 *
 * <p><b>Nothing a mod supplies can change it.</b> {@link #install} runs on the parent before the
 * first mod loader exists, with the parent as the thread's context loader. The
 * {@code ConfigurationFactory} is set programmatically, so Log4j never looks for
 * {@code log4j2.xml}, {@code log4j2.component.properties} or a {@code log4j2.configurationFile}
 * through a mod's class loader: every context, including one a later call creates, gets this
 * configuration. Log4j's properties and plugin registry, slf4j's provider, the MDC adapter and the
 * marker factory are all bound here, once. Status output (Log4j's own warnings, such as a detached
 * marker) goes to a discarding stream at the real level, so a run prints nothing.
 */
public final class GameLogging {
    private GameLogging() {}

    /** The launcher configuration Decaf reproduces; see the class comment. */
    public enum Config { SERVER, FML_SERVER, CLIENT, FML_CLIENT }

    private static volatile Config installed;
    /** The thread that runs the binding in {@link #install}. */
    private static volatile Thread binder;

    /** The configuration in place, or null before {@link #install}. */
    public static Config installed() {
        return installed;
    }

    /**
     * Whether this thread starts the game's Log4j now, which looks this machine's own name up. No
     * mod loader exists yet, so no mod code can be in it.
     */
    public static boolean binding() {
        return binder == Thread.currentThread();
    }

    /**
     * Installs {@code name} ({@link Config}'s name): the launcher's choice, made before the first
     * mod loader opens. Installing again is a no-op for the same configuration and an error for
     * another (Log4j cannot be unbound from slf4j).
     */
    public static synchronized void install(String name) {
        Config config = Config.valueOf(name);
        if (installed != null) {
            if (installed != config) throw new IllegalStateException("game logging is " + installed + ", not " + config);
            return;
        }
        if (!bindable()) return;
        try {
            binder = Thread.currentThread();
            Class.forName("decaf.rt.logging.impl.Log4jBinding", true, GameLogging.class.getClassLoader())
                    .getMethod("bind", String.class).invoke(null, config.name());
        } catch (java.lang.reflect.InvocationTargetException e) {
            throw new IllegalStateException("binding the game's logging failed", e.getCause());
        } catch (ReflectiveOperationException | LinkageError e) {
            // The parent serves the logging libraries (bindable) but the runtime was built
            // without decaf.rt.logging.impl: mods would get the fallback loggers.
            throw new IllegalStateException("the runtime has no decaf.rt.logging.impl.Log4jBinding", e);
        } finally {
            binder = null;
        }
        installed = config;
    }

    /**
     * Whether the parent serves the game's logging libraries. A parent with neither API (a
     * bare test class path) has nothing a mod could call, so there is nothing to bind. A parent
     * with an API but not the binding would answer with slf4j's and Log4j's fallbacks, which the
     * game never gives: that is a broken launch, not a smaller one.
     */
    static boolean bindable() {
        ClassLoader parent = GameLogging.class.getClassLoader();
        boolean slf4j = parent.getResource("org/slf4j/LoggerFactory.class") != null;
        boolean log4j = parent.getResource("org/apache/logging/log4j/LogManager.class") != null;
        if (!slf4j && !log4j) return false;
        for (String binding : new String[] {"org/apache/logging/log4j/LogManager.class",
                "org/apache/logging/log4j/core/LoggerContext.class",
                "org/apache/logging/slf4j/SLF4JServiceProvider.class"}) {
            if (parent.getResource(binding) == null) {
                throw new IllegalStateException("the parent class path has slf4j or Log4j but not " + binding
                        + " (scripts/fetch_logging.sh): mods would get the fallback loggers");
            }
        }
        return true;
    }

    /**
     * The mod loader's hook ({@code Boundary.initializeLogging}): a launch that named no
     * configuration gets the dedicated server's of the loader whose shims the parent serves.
     */
    public static synchronized void ensure() {
        if (installed != null || !bindable()) return;
        install(detect().name());
    }

    /**
     * The loader whose shims the parent serves: Fabric's define {@code FabricLoader} (they also
     * stub NeoForge's {@code Mod} annotation, which Fabric mods name), NeoForge's never do.
     */
    static Config detect() {
        ClassLoader parent = GameLogging.class.getClassLoader();
        if (parent.getResource("net/fabricmc/loader/api/FabricLoader.class") != null) return Config.SERVER;
        return parent.getResource("net/neoforged/fml/common/Mod.class") != null ? Config.FML_SERVER : Config.SERVER;
    }
}
