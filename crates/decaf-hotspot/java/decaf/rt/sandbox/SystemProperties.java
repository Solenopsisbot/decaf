package decaf.rt.sandbox;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.Reader;
import java.nio.charset.Charset;
import java.util.AbstractCollection;
import java.util.AbstractSet;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Properties;
import java.util.Set;
import java.util.Spliterator;
import java.util.WeakHashMap;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Function;
import java.util.function.Predicate;

/**
 * Per-launch system property overlay ({@code docs/hotspot/sandbox.md}, "System properties").
 *
 * <p>Every property key falls into one of three disjoint classes:
 * <ol>
 * <li><b>(a) JVM- and machine-intrinsic ({@link #INTRINSIC_EXACT}):</b> reads answer exactly
 *     from a launch-start snapshot of the embedded HotSpot JVM's real {@code System} properties
 *     (unless tainted); writes stay counted and taint the key.
 * <li><b>(b) Launch-dependent and reserved ({@link #LAUNCH_EXACT}, {@link #RESERVED_PREFIXES}):</b>
 *     both reads and writes stay counted (and writes taint the key), because a real MC 26.3 /
 *     Fabric Loader 0.20.1 launch sets launcher-specific values that differ from Decaf's host JVM.
 * <li><b>(c) Mod-owned (everything else):</b> reads and writes execute against the per-launch
 *     overlay and write through to {@code java.lang.System.props} so parent-loaded libraries
 *     (Log4j {@code PropertiesUtil}, commons-lang3 {@code SystemProperties}, etc.) observe mod
 *     writes identically to a real JVM. Every host write is recorded in {@link #HOST_ORIGINALS}
 *     and restored on {@link #reset()} at session/launch boundaries and on untainted
 *     {@code System.setProperties(null)}. Decaf's own runtime reads only (a)/(b) keys, so
 *     mod writes can never affect Decaf itself.
 * </ol>
 *
 * <p>Whole-table views of an attached {@code System.getProperties()} ({@code size}, iteration,
 * {@code stringPropertyNames}, {@code toString}, {@code equals}/{@code hashCode}, {@code list},
 * {@code store}, {@code storeToXML}, {@code clone}, etc.) are always counted because the real
 * JVM's table includes (b) launch-dependent keys.
 */
public final class SystemProperties {
    private static final Map<ClassLoader, State> STATES = new WeakHashMap<>();
    /** Sentinel stored in {@link #HOST_ORIGINALS} when a key was absent before the launch wrote it. */
    private static final Object ABSENT = new Object();
    /**
     * Original host {@code java.lang.System.getProperties()} values for every mod-owned (c) key
     * mutated during the active launch, restored by {@link #reset()} (even if the launch's
     * {@code ModClassLoader} was already GC'd) and by untainted {@code System.setProperties(null)}.
     */
    private static final Map<String, Object> HOST_ORIGINALS = new HashMap<>();
    private static volatile boolean dirty;
    /**
     * calls-r4 re-read (stock-launch condition 4, "apply it per side"): whether this launch is
     * the one the (b1)/(b2) tables describe, a stock Fabric 0.20.1 <em>dedicated server</em>.
     * {@code Entrypoints.open} sets it from the launch's side and the NeoForge launcher clears it
     * ({@link #useLaunchModel}). Off, unspecified (b1)/(b2) keys count: a client launch's
     * launcher passes its own {@code -D}s (the vanilla launcher's Fabric profile sets
     * {@code FabricMcEmu}, and its working directory is the launcher's choice), and a NeoForge
     * launch runs FML's launcher, not Fabric's. {@link #reset()} restores the default, the
     * dedicated-server model, which plain-jar ({@code Driver.open}) runs keep.
     */
    private static volatile boolean stockFabricServer = true;
    /**
     * calls-r4 ruling 3: a NeoForge launch ({@link #useLaunchModel}{@code ("neoforge")}). FML's
     * server args file passes its own {@code -D}s ({@code libraryDirectory}, {@code ignoreList},
     * {@code mergeModules}, {@code fml.*}), which Decaf's JVM never holds: on a NeoForge launch
     * those keys count ({@link #NEOFORGE_COUNTED_EXACT}, {@link #NEOFORGE_COUNTED_PREFIXES})
     * instead of answering a mod-owned null. The rest of NeoForge's property table is a known gap
     * (docs/hotspot/sandbox.md, "System properties").
     */
    private static volatile boolean neoforgeLaunch;
    private static volatile boolean productionClient;
    private static volatile boolean playClient;
    /**
     * {@code --fabric-client-game-cwd}: the reference launcher starts this production client in
     * its game folder. Only {@code System.getProperty("user.dir")} asks this. Every other table
     * still has the key as launch-counted, so writes, {@code getProperties()} and library reads
     * keep their counts.
     */
    private static volatile boolean clientGameCwd;

    static boolean clientPlayLaunch() {
        return playClient;
    }
    private static final Set<String> PLAY_UNSET = Set.of(
            "fabric.development", "fabric.client.gametest", "fabric-api.datagen",
            "fabric-api.datagen.output-dir", "fabric.client.gametest.testModResourcesPath",
            "fabric.client.gametest.disableJoinAsyncStackTraces");

    /**
     * The game's worker pool size, which the client's {@code Util} reads. A play client launches
     * without it, and a mod may set it, so there it is an ordinary table entry that starts unset.
     */
    private static final String WORKER_THREADS = "max.bg.threads";

    // Explicit CLI input, independent of the embedded JVM's properties.
    // The play profile also specifies the data generator and test resource path inputs.
    private static boolean clientUnset(String key) {
        return productionClient && ("fabric.development".equals(key) || "fabric.client.gametest".equals(key)
                || playClient && PLAY_UNSET.contains(key));
    }

    /**
     * (a) JVM- and machine-intrinsic keys. Mods run inside Decaf's embedded HotSpot JVM on this
     * machine (same {@code JAVA_HOME} premise), so reads answer exactly from a launch-start
     * snapshot of real {@code System.props}; writes stay counted and taint the key.
     *
     * <p>Keys that depend on JVM launch flags ({@code java.vm.compressedOopsMode},
     * {@code java.vm.info}, {@code sun.management.compiler}), console/tty redirection
     * ({@code stdout.encoding}, {@code stderr.encoding}, {@code stdin.encoding}), or lazy
     * initialization/environment mutation ({@code user.timezone}) are NOT here and stay (b3)
     * launch-counted.
     *
     * <p>calls-r4 re-read (the coordinator's (a) test: does the value depend on anything but the
     * JDK build and the machine?): the default locale ({@code user.language}, {@code user.country},
     * {@code user.script}, {@code user.variant}) and {@code sun.jnu.encoding} /
     * {@code native.encoding} come from the process environment on Unix ({@code LC_ALL},
     * {@code LC_CTYPE}, {@code LANG}); {@code java.io.tmpdir} comes from {@code TMP}/{@code TEMP}
     * on Windows; {@code user.region} is only ever a {@code -D} input. The embedded JVM's
     * environment is the game process's, not the server's, and the parity board pins
     * {@code -Duser.language}/{@code -Duser.country} on it. All of them are (b3).
     */
    private static final Set<String> INTRINSIC_EXACT = Set.of(
            // OS / hardware / CPU / endianness (machine-intrinsic)
            "os.name",                              // Host OS name (e.g. Linux, Mac OS X, Windows 11)
            "os.arch",                              // Host CPU architecture (e.g. amd64, aarch64)
            "os.version",                           // Host OS kernel/version string
            "sun.arch.data.model",                  // Embedded JVM address width ("64")
            "sun.cpu.endian",                       // Host CPU byte order ("little" / "big")
            "sun.io.unicode.encoding",              // Platform UTF-16 endianness
            // Embedded HotSpot JVM identity, specification, and home (same JAVA_HOME premise)
            "java.version",                         // Embedded HotSpot feature/update version (e.g. 25.0.5)
            "java.version.date",                    // Release date of embedded HotSpot
            "java.runtime.name",                    // JRE product name
            "java.runtime.version",                 // JRE full build version (e.g. 25.0.5+8-LTS)
            "java.vendor",                          // JVM vendor name
            "java.vendor.url",                      // JVM vendor URL
            "java.vendor.url.bug",                  // JVM vendor bug tracker URL
            "java.vendor.version",                  // JVM vendor build string
            "java.specification.name",              // Java Platform API Specification name
            "java.specification.vendor",            // Java SE specification vendor
            "java.specification.version",           // Java SE specification version ("25", matches java builtin mod)
            "java.specification.maintenance.version", // Optional Java SE maintenance version
            "java.vm.name",                         // HotSpot VM name (e.g. OpenJDK 64-Bit Server VM)
            "java.vm.vendor",                       // HotSpot VM vendor
            "java.vm.version",                      // HotSpot VM version
            "java.vm.specification.name",           // JVMS name
            "java.vm.specification.vendor",         // JVMS vendor
            "java.vm.specification.version",        // JVMS version ("25")
            "java.class.version",                   // Supported class file format version ("69.0")
            "java.home",                            // Embedded JDK installation directory
            // Default encodings, temp dir, and platform separators
            "file.separator",                       // Platform path component separator ("/" or "\\")
            "path.separator",                       // Platform classpath entry separator (":" or ";")
            "line.separator",                       // Platform line terminator ("\n" or "\r\n")
            // Host user account (getpwuid on Unix, the account on Windows)
            "user.name",                            // Host OS user account name
            "user.home");                           // Host OS user home directory

    /**
     * (b1) Stock Fabric 0.20.1 dedicated-server fixed keys: unconditionally set to fixed
     * constants by {@code fabric-loader-0.20.1.jar} or Decaf's virtual launch root before any
     * Mixin plugin or mod entrypoint runs on {@code java -jar fabric-server-launch.jar}. Direct
     * reads answer the exact constant (unless tainted); writes count and taint; parent-library
     * reads stay counted because Decaf's host JVM does not hold Fabric's/Decaf's values for these
     * keys.
     *
     * <p>{@code mixin.service} and {@code mixin.bootstrapService} stay in {@link #LAUNCH_COUNTED_EXACT}
     * because they name Knot classes that Decaf does not run.
     */
    private static final Map<String, String> STOCK_FIXED = Map.of(
            // Stock dedicated server has no --gameDir, so MinecraftGameProvider#getLaunchDirectory
            // resolves "." == user.dir == FabricLoader#getGameDir() == host_path::SANDBOX_CWD.
            "user.dir", "/horizon/game",
            // calls-r4 ruling 4: JEP 400, a JDK 25 launch with no -Dfile.encoding always has
            // "UTF-8". The host's default charset is checked at open (checkHostCharset), so mod
            // code's new String(bytes) agrees with this answer.
            "file.encoding", "UTF-8",
            // fabric-loader-0.20.1.jar MinecraftGameProvider#setupLogHandler bc 0-7
            "log4j2.formatMsgNoLookups", "true");

    /** Fixed values for this launch, including any explicit Fabric JVM option on either side. */
    private static volatile Map<String, String> launchFixed = STOCK_FIXED;

    /**
     * (b3) Launch-/host-dependent exact keys (checked before {@link #STOCK_UNSET_PREFIXES}). Both
     * reads and writes stay counted.
     */
    private static final Set<String> LAUNCH_COUNTED_EXACT = Set.of(
            // fabric-loader-0.20.1.jar FabricServerLauncher#setup bc 14-20: host path to server-26.3.jar
            "fabric.gameJarPath",
            "fabric.gameJarPath.client",
            "fabric.gameJarPath.server",
            // fabric-loader-0.20.1.jar FabricMixinBootstrap#init: names Knot classes Decaf doesn't run
            "mixin.bootstrapService",
            "mixin.service",
            // Flag-/console-/lazy-init-dependent JVM properties (calls-r3 re-review M1)
            "java.vm.compressedOopsMode",
            "java.vm.info",
            "sun.management.compiler",
            "stdout.encoding",
            "stderr.encoding",
            "stdin.encoding",
            "user.timezone",
            // Environment-dependent (calls-r4 re-read); the prefixes would catch all but
            // native.encoding, listed together so the reason sits in one place.
            "user.language",
            "user.country",
            "user.region",
            "user.variant",
            "user.script",
            "sun.jnu.encoding",
            "native.encoding",
            "java.io.tmpdir",
            // MC 26.3 26.3.json / JNA natives (also covered by "jna.")
            "jna.tmpdir",
            // MC 26.3 26.3.json / LWJGL natives (also covered by "org.lwjgl.")
            "org.lwjgl.system.SharedLibraryExtractPath",
            // MC 26.3 26.3.json / Netty natives (also covered by "io.netty.")
            "io.netty.native.workdir",
            // MC 26.3 logging config path (also covered by "log4j.")
            "log4j.configurationFile",
            // Decaf Vm::create sets -Djava.awt.headless=true; client/server sides differ
            "java.awt.headless",
            // Launcher JVM invocation / classpath keys (differ between real server and Decaf)
            "java.class.path",
            "java.library.path",
            "jdk.module.path",
            "sun.java.command",
            "sun.boot.library.path");

    /**
     * (b3) Launch-/host-dependent, side-dependent, and once-per-JVM cached prefixes (for keys not
     * in {@link #INTRINSIC_EXACT} or {@link #STOCK_FIXED}). Both reads and writes stay counted.
     */
    private static final String[] LAUNCH_COUNTED_PREFIXES = {
            // Non-intrinsic JDK / JVM / OS / IO / net / AWT / XML / security / JDBC namespaces
            "java.", "jdk.", "sun.", "os.", "user.", "file.", "path.", "line.",
            "stdout.", "stderr.", "stdin.",
            "awt.", "swing.", "javax.", "com.sun.", "org.xml.", "org.w3c.",
            "org.ietf.", "org.jcp.", "org.openjdk.", "jdbc.",
            "http.", "https.", "ftp.", "socks", "networkaddress.",
            "apple.", "prism.", "glass.", "quantum.",
            // Minecraft client/server namespaces (e.g. minecraft.launcher.*, client-side differing)
            "com.mojang.", "net.minecraft.", "minecraft.",
            // Netty: PooledByteBufAllocator.<clinit> caches io.netty.allocator.* once per JVM in
            // parent-loaded AppClassLoader (Family.TAINT, methods PASS in LibraryMembers), so
            // per-launch isolation across launches in a shared JVM cannot be guaranteed.
            "io.netty.",
            // Log4j: log4j-core sets runtime properties and caches configuration once per JVM.
            "log4j.", "log4j2.", "Log4j", "LOG4J_", "org.apache.logging.",
            // LWJGL & JNA: runtime/native path properties and per-JVM static Configuration caches.
            "org.lwjgl.",
            "jna.", "jnidispatch.",
            // Parent-loaded third-party libraries (kept counted rather than flipping broad prefixes to null)
            "com.google.", "guava.", "org.objectweb.", "oshi.", "joml.",
            "com.ibm.icu.", "org.apache.commons.", "it.unimi.dsi.", "joptsimple.",
            "slf4j.", "org.slf4j.",
            // Decaf's own runtime properties (RewriteCache, ModClassLoader, JarIndex, Rewrite, Mixin Log)
            "decaf.rewrite.", "decaf.loader.", "decaf.spike.", "decaf.mixin.", "decaf.placeholders."
    };

    /**
     * (b2) Exact keys verified via {@code javap} to be unset ({@code null}) at mod entrypoint time
     * on a stock Fabric 0.20.1 dedicated-server launch ({@code java -jar fabric-server-launch.jar},
     * no {@code -D} flags). Direct reads answer {@code null} from the model (never Decaf's host
     * JVM props); writes stay counted and taint the key.
     */
    private static final Set<String> STOCK_UNSET_EXACT = Set.of(
            // server-26.3.jar net.minecraft.util.Util#getMaxThreads reads only; 0 setProperty calls
            "max.bg.threads",
            // fabric-loader-0.20.1.jar BundlerProcessor clears via System.clearProperty in finally
            "bundlerMainClass",
            // Set only by the vanilla launcher's Fabric client profile
            // (-DFabricMcEmu= net.minecraft.client.main.Main); fabric-server-mc.26.3-loader.0.20.1-
            // launcher.1.1.2.jar's ServerLauncher sets only fabric.gameJarPath. Client: counted.
            "FabricMcEmu");

    /**
     * (b2) Explicit Fabric &amp; Sponge Mixin namespaces verified via {@code javap} across
     * {@code fabric-loader-0.20.1}, {@code sponge-mixin-0.17.5}, and {@code fabric-api-0.168.0+26.3}
     * to be unset ({@code null}) when mods run on a stock Fabric 0.20.1 dedicated-server launch
     * (excluding {@link #LAUNCH_COUNTED_EXACT}: {@code fabric.gameJarPath*},
     * {@code mixin.bootstrapService}, {@code mixin.service}). Broad JDK and third-party library
     * prefixes are intentionally excluded so host- or side-dependent keys never flip to null.
     */
    private static final String[] STOCK_UNSET_PREFIXES = {
            // Fabric Loader / Fabric API (fabric.gameJarPath* is caught earlier by LAUNCH_COUNTED_EXACT)
            "fabric.", "fabric-api.", "fabricloader.",
            // Sponge Mixin (mixin.bootstrapService & mixin.service are caught earlier by LAUNCH_COUNTED_EXACT)
            "mixin.", "org.spongepowered."
    };

    /**
     * calls-r4 ruling 2: keys a parent library caches in a static initialiser at its first use
     * in the JVM, unset on every stock launch (no launcher, Minecraft, Fabric or NeoForge code
     * sets them) and in no counted namespace. Night-config 3.9.0
     * {@code IoUtils$OptionHolder.<clinit>} caches both into {@code RETRY_DELAY_MILLIS} and
     * {@code RETRY_MAX_TIMES}. Reads answer null from the model on every side (as (b2)), and a
     * write counts and taints the key: on a real launch the write lands before or after the
     * class initialises, and Decaf cannot say which. Every member that reads the cached fields
     * ({@code IoUtils#retryIfAccessDenied}, {@code ConfigWriter#write}, {@code AsyncFileConfig}
     * load/save) is already COUNT in {@link LibraryMembers}, so a stale cache never reaches a
     * clean answer; the host-side half of the rule is {@link #canLibraryRead}'s check that the
     * host JVM does not hold the key.
     */
    private static final Set<String> LIBRARY_CACHED_UNSET = Set.of(
            "nightconfig.accessDeniedRetryDelayMillis",
            "nightconfig.accessDeniedRetryMaxTimes");

    /** calls-r4 ruling 3: NeoForge server args-file keys, counted on a NeoForge launch. */
    private static final Set<String> NEOFORGE_COUNTED_EXACT = Set.of(
            "libraryDirectory", "ignoreList", "mergeModules", "legacyClassPath", "legacyClassPath.file");
    private static final String[] NEOFORGE_COUNTED_PREFIXES = {"fml.", "neoforge.", "forge.", "cpw."};

    private SystemProperties() {}

    /** (a) True iff {@code key} is a JVM- or machine-intrinsic property. */
    static boolean isIntrinsic(String key) {
        return key != null && INTRINSIC_EXACT.contains(key);
    }

    /**
     * Select the launch the (b1)/(b2) tables apply to: {@code "fabric-server"} (the default) or
     * another side, which counts unspecified keys. The production client specifies only
     * the two base keys. The play profile adds PLAY_UNSET. Called once per launch, after {@link #reset()}.
     */
    public static void useLaunchModel(String model) {
        useLaunchModel(model, false);
    }

    /** {@link #useLaunchModel(String)}, with {@link #clientGameCwd} for a production client. */
    public static void useLaunchModel(String model, boolean gameCwd) {
        stockFabricServer = "fabric-server".equals(model);
        neoforgeLaunch = "neoforge".equals(model);
        playClient = "fabric-play-client".equals(model);
        productionClient = playClient || "fabric-production-client".equals(model);
        clientGameCwd = gameCwd && productionClient;
        if (playClient) {
            for (String key : PLAY_UNSET) requirePlayUnset(key);
            requirePlayUnset(WORKER_THREADS);
        }
        setFabricLoadLate(null);
        checkHostCharset(java.nio.charset.Charset.defaultCharset());
    }

    private static void requirePlayUnset(String key) {
        if (System.getProperty(key) != null) {
            throw decaf.rt.Bridge.refuse("Fabric play client requires " + key + " to be absent");
        }
    }

    /**
     * Called by Fabric after selecting the side and before plugin selection. Preserve the raw
     * {@code -D} value (including an empty string) in the overlay only. Like other VM defaults,
     * it survives {@code System.setProperties(null)} within the launch.
     */
    public static void setFabricLoadLate(String value) {
        Map<String, String> defaults = stockFabricServer ? STOCK_FIXED : Map.of();
        var declared = stockFabricServer ? DeclaredLaunch.encodings() : Map.<String, String>of();
        if (!declared.isEmpty()) {
            declared.putAll(defaults);
            defaults = Map.copyOf(declared);
        }
        if (value == null || neoforgeLaunch) {
            launchFixed = defaults;
            return;
        }
        var fixed = new HashMap<>(defaults);
        fixed.put("fabric.debug.loadLate", value);
        launchFixed = Map.copyOf(fixed);
    }

    /**
     * calls-r4 ruling 4: {@code file.encoding} answers "UTF-8" (JEP 400), so the host JVM's
     * default charset must be UTF-8 too, or {@code new String(bytes)} in mod code would disagree
     * with the property just answered. A host started with {@code -Dfile.encoding=COMPAT} (or
     * any non-UTF-8 value) refuses the session at open. Package-private for the unit check.
     */
    static void checkHostCharset(java.nio.charset.Charset hostDefault) {
        if (!java.nio.charset.StandardCharsets.UTF_8.equals(hostDefault)) {
            throw decaf.rt.Bridge.refuse("host JVM default charset is " + hostDefault.name()
                    + ", not UTF-8 (started with -Dfile.encoding=COMPAT or another non-UTF-8"
                    + " -Dfile.encoding?): a stock JDK 25 launch has file.encoding=UTF-8");
        }
    }

    /** True for a (b1) fixed key or an explicit Fabric launch option. */
    static boolean isStockFixed(String key) {
        return key != null && launchFixed.containsKey(key);
    }

    /** Whether {@code System.getProperty(key)} answers the declared client working directory. */
    static boolean isClientGameCwd(String key) {
        return clientGameCwd && "user.dir".equals(key);
    }

    /** (b3) True iff {@code key} is launch-/host-dependent or JVM-cached (reads and writes both count). */
    static boolean isLaunchCounted(String key) {
        if (key == null || INTRINSIC_EXACT.contains(key) || isStockFixed(key)) return false;
        if (playClient && WORKER_THREADS.equals(key)) return false;
        if (STOCK_FIXED.containsKey(key)) return true;
        if (LAUNCH_COUNTED_EXACT.contains(key)) return true;
        for (String prefix : LAUNCH_COUNTED_PREFIXES) {
            if (key.startsWith(prefix)) return true;
        }
        if (neoforgeLaunch) {
            if (NEOFORGE_COUNTED_EXACT.contains(key)) return true;
            for (String prefix : NEOFORGE_COUNTED_PREFIXES) {
                if (key.startsWith(prefix)) return true;
            }
        }
        // Other sides count (b2) unless the launch specifies the key.
        return !stockFabricServer && !clientUnset(key) && stockUnsetShape(key);
    }

    /** (b2) True iff {@code key} is verified unset ({@code null}) on a stock Fabric 0.20.1 server launch. */
    static boolean isStockUnset(String key) {
        if (key == null || INTRINSIC_EXACT.contains(key) || isStockFixed(key)
                || isLaunchCounted(key)) {
            return false;
        }
        // Library static caches are unset on every side (LIBRARY_CACHED_UNSET).
        if (LIBRARY_CACHED_UNSET.contains(key)) return true;
        return clientUnset(key) || stockFabricServer && stockUnsetShape(key);
    }

    /** Whether {@code key} is on the (b2) lists, regardless of the launch model. */
    private static boolean stockUnsetShape(String key) {
        if (STOCK_UNSET_EXACT.contains(key)) return true;
        for (String prefix : STOCK_UNSET_PREFIXES) {
            if (key.startsWith(prefix)) return true;
        }
        return false;
    }

    /** True iff writes to {@code key} must be counted (all non-(c) keys: (a), (b1), (b2), (b3)). */
    static boolean isWriteProtected(String key) {
        return isIntrinsic(key) || isStockFixed(key) || isStockUnset(key) || isLaunchCounted(key);
    }

    /**
     * Whether a parent-loaded library reading {@code key} on the mod's behalf (Guava
     * {@code StandardSystemProperty}, commons-lang3 {@code SystemUtils}/{@code SystemProperties},
     * Log4j {@code PropertiesUtil}, Netty {@code SystemPropertyUtil}) may read real
     * {@code System.props} uncounted: allowed for untainted (a) intrinsic, (c) mod-owned, and
     * (b2) stock-unset keys that are also unset on Decaf's host JVM; counted for (b1) stock-fixed
     * (host JVM may not hold Fabric's value), (b3) launch-counted, or tainted keys.
     */
    static boolean canLibraryRead(ClassLoader loader, String key) {
        if (key == null) return true;
        if (isLaunchCounted(key) || isStockFixed(key)) return false;
        State state;
        boolean writtenByLaunch;
        synchronized (STATES) {
            state = STATES.get(loader);
            writtenByLaunch = HOST_ORIGINALS.containsKey(key);
        }
        if (isStockUnset(key)) {
            if (java.lang.System.getProperty(key) != null) return false;
        } else if (!isIntrinsic(key)) {
            // Condition 5: a (c) key that already existed on Decaf's host JVM before this launch
            // wrote it must never leak Decaf's ambient -D value to a parent library.
            if (!writtenByLaunch && java.lang.System.getProperty(key) != null) return false;
        }
        if (state == null) return true;
        synchronized (state) {
            return !state.taint.isTainted(key);
        }
    }

    /** Status of a side-effect-free host/runtime query against a launch's property overlay. */
    public enum OverlayStatus {
        /** Key has an intrinsic, fixed launch or mod-owned String value. */
        SET,
        /** Key is absent in this launch. A host property may still exist. */
        UNSET,
        /** Key is tainted, invalid or launch-dependent. */
        UNKNOWN
    }

    /** Result of {@link #lookup(ClassLoader, String)} / {@link #lookupActive(String)}. */
    public record OverlayLookup(OverlayStatus status, String value) {
        public boolean isSet() { return status == OverlayStatus.SET; }
        public boolean isUnset() { return status == OverlayStatus.UNSET; }
        public boolean isUnknown() { return status == OverlayStatus.UNKNOWN; }
    }

    /**
     * Read the current launch property state for {@code key} without mutating the overlay,
     * recording a count, or advancing the file epoch. Intended for Decaf runtime and host gates
     * (such as gating Fabric API file-inert entries on {@code fabric.event.dumpInvokers} being
     * unset in the launch's property state).
     */
    public static OverlayLookup lookup(ClassLoader loader, String key) {
        if (key == null || key.isEmpty()) {
            return new OverlayLookup(OverlayStatus.UNKNOWN, null);
        }
        ClassLoader effective = loader != null ? loader : decaf.rt.Driver.loader;
        State state = null;
        if (effective != null) {
            synchronized (STATES) {
                state = STATES.get(effective);
            }
        }
        if (state != null) {
            synchronized (state) {
                return lookupLocked(state, key);
            }
        }
        if (isLaunchCounted(key)) {
            return new OverlayLookup(OverlayStatus.UNKNOWN, null);
        }
        String fixed = launchFixed.get(key);
        if (fixed != null) {
            return new OverlayLookup(OverlayStatus.SET, fixed);
        }
        if (isStockUnset(key)) {
            // Condition 5: null/unset comes strictly from the stock-launch model, never host props.
            return new OverlayLookup(OverlayStatus.UNSET, null);
        }
        if (isIntrinsic(key)) {
            String hostVal = java.lang.System.getProperty(key);
            return hostVal == null
                    ? new OverlayLookup(OverlayStatus.UNSET, null)
                    : new OverlayLookup(OverlayStatus.SET, hostVal);
        }
        // Untainted (c) key with no active launch state: unset in the model.
        return new OverlayLookup(OverlayStatus.UNSET, null);
    }

    private static OverlayLookup lookupLocked(State state, String key) {
        if (state.taint.isTainted(key)) {
            return new OverlayLookup(OverlayStatus.UNKNOWN, null);
        }
        if (isLaunchCounted(key)) {
            return new OverlayLookup(OverlayStatus.UNKNOWN, null);
        }
        if (isIntrinsic(key)) {
            String val = state.intrinsicSnapshot.get(key);
            return val == null
                    ? new OverlayLookup(OverlayStatus.UNSET, null)
                    : new OverlayLookup(OverlayStatus.SET, val);
        }
        String fixed = state.fixedValue(key);
        if (fixed != null) {
            return new OverlayLookup(OverlayStatus.SET, fixed);
        }
        if (isStockUnset(key)) {
            // Condition 5: unset comes strictly from the stock-launch model, never host props.
            return new OverlayLookup(OverlayStatus.UNSET, null);
        }
        if (state.properties != null) {
            Object raw = state.properties.getInternal(key);
            if (raw instanceof String s) {
                return new OverlayLookup(OverlayStatus.SET, s);
            }
            if (raw != null) {
                return new OverlayLookup(OverlayStatus.UNKNOWN, null);
            }
            return new OverlayLookup(OverlayStatus.UNSET, null);
        }
        if (state.modInitialEntries != null) {
            for (int i = 0; i + 1 < state.modInitialEntries.length; i += 2) {
                if (key.equals(state.modInitialEntries[i])) {
                    String v = state.modInitialEntries[i + 1];
                    return v == null
                            ? new OverlayLookup(OverlayStatus.UNSET, null)
                            : new OverlayLookup(OverlayStatus.SET, v);
                }
            }
            return new OverlayLookup(OverlayStatus.UNSET, null);
        }
        // Condition 5: an untainted (c) key not yet initialized in the overlay is unset in the
        // model; never fall back to Decaf's host System.props.
        return new OverlayLookup(OverlayStatus.UNSET, null);
    }

    /** Convenience wrapper for {@link #lookup(ClassLoader, String)} on the active launch loader. */
    public static OverlayLookup lookupActive(String key) {
        return lookup(decaf.rt.Driver.loader, key);
    }

    /**
     * JNI-friendly encoding of {@link #lookupActive(String)}: {@code "U"} for
     * {@link OverlayStatus#UNSET}, {@code "?"} for {@link OverlayStatus#UNKNOWN}, or
     * {@code "S:" + value} for {@link OverlayStatus#SET}.
     */
    public static String lookupEncoded(String key) {
        OverlayLookup result = lookupActive(key);
        return switch (result.status()) {
            case UNSET -> "U";
            case UNKNOWN -> "?";
            case SET -> "S:" + result.value();
        };
    }

    /**
     * Restore every mod-owned (c) key written through to host {@code java.lang.System.props} and
     * discard all per-launch overlay state. Called at session/launch start and end
     * ({@code Entrypoints.resetLaunchState}, {@code Driver.open}, {@code Bridge.resetHandles},
     * {@code Bridge.shutdown}).
     */
    public static void reset() {
        stockFabricServer = true;
        neoforgeLaunch = false;
        productionClient = false;
        playClient = false;
        clientGameCwd = false;
        launchFixed = STOCK_FIXED;
        List<State> active;
        synchronized (STATES) {
            if (!dirty && STATES.isEmpty()) return;
            active = new ArrayList<>(STATES.values());
            restoreHostLocked();
            STATES.clear();
            dirty = false;
        }
        // Detach and taint any still-referenced OverlayProperties outside STATES lock
        // to preserve the state -> STATES lock order.
        for (State state : active) {
            synchronized (state) {
                state.properties = null;
                state.taint.taintAll();
            }
        }
    }

    private static void restoreHostLocked() {
        if (HOST_ORIGINALS.isEmpty()) return;
        try {
            Properties host = java.lang.System.getProperties();
            for (Map.Entry<String, Object> entry : HOST_ORIGINALS.entrySet()) {
                try {
                    if (entry.getValue() == ABSENT) host.remove(entry.getKey());
                    else host.put(entry.getKey(), entry.getValue());
                } catch (Throwable ignored) {
                    // Never allow a single restore failure to abort remaining restorations.
                }
            }
        } finally {
            HOST_ORIGINALS.clear();
        }
    }

    private static void writeThroughPut(String key, String value) {
        synchronized (STATES) {
            Properties host = java.lang.System.getProperties();
            if (!HOST_ORIGINALS.containsKey(key)) {
                Object prev = host.get(key);
                HOST_ORIGINALS.put(key, prev == null ? ABSENT : prev);
            }
            host.put(key, value);
            dirty = true;
        }
    }

    private static void writeThroughRemove(String key) {
        synchronized (STATES) {
            Properties host = java.lang.System.getProperties();
            if (!HOST_ORIGINALS.containsKey(key)) {
                Object prev = host.get(key);
                HOST_ORIGINALS.put(key, prev == null ? ABSENT : prev);
            }
            host.remove(key);
            dirty = true;
        }
    }

    private static void checkKey(String key) {
        if (key == null) throw new NullPointerException("key can't be null");
        if (key.isEmpty()) throw new IllegalArgumentException("key can't be empty");
    }

    // Fabric API can cache this flag before an alias removes it. History belongs to
    // the loader, independently of the current table, its allocation and its taint.
    static final String DUMP_KEY = "fabric.event.dumpInvokers";
    enum DumpHistory { CLEAN, WRITTEN, ESCAPED, NO_LOADER }

    public static final class PropertyHistory {
        private volatile DumpHistory status = DumpHistory.CLEAN;

        private void noteWriter(String key) {
            if (DUMP_KEY.equals(key) && status == DumpHistory.CLEAN) status = DumpHistory.WRITTEN;
        }
    }

    static DumpHistory dumpHistory() {
        var loader = decaf.rt.Driver.loader;
        return loader == null ? DumpHistory.NO_LOADER : loader.propertyHistory.status;
    }

    static final class State {
        final PropertyHistory history;
        /** (a) Snapshot of embedded JVM intrinsic properties taken at launch start. */
        final Map<String, String> intrinsicSnapshot = new HashMap<>();
        /** (c) Mod-owned initial seeds from the host model (e.g. sandbox.rs test seeds). */
        String[] modInitialEntries;
        OverlayProperties properties;
        Taint taint = new Taint();
        boolean launcherDefaults = true;

        String fixedValue(String key) {
            // System.setProperties(null) rebuilds the VM defaults, without running Fabric again.
            if (!launcherDefaults && key.equals("log4j2.formatMsgNoLookups")) return null;
            return launchFixed.get(key);
        }

        State(ClassLoader loader) {
            history = loader instanceof decaf.rt.ModClassLoader mod ? mod.propertyHistory : new PropertyHistory();
            for (String key : INTRINSIC_EXACT) {
                String val = java.lang.System.getProperty(key);
                if (val != null) intrinsicSnapshot.put(key, val);
            }
        }

    }

    // A clean reset swaps both the table and its uncertainty. Retained aliases keep their
    // own taint, including after a skipped mutation of an already detached table.
    private static final class Taint {
        boolean allTainted;
        final Set<String> taintedKeys = new HashSet<>();

        boolean isTainted(Object key) {
            return allTainted || (key instanceof String s && taintedKeys.contains(s));
        }

        boolean hasAnyTaint() {
            return allTainted || !taintedKeys.isEmpty();
        }

        void taintKey(Object key) {
            if (key instanceof String s) taintedKeys.add(s);
            else allTainted = true;
        }

        void taintAll() {
            allTainted = true;
        }
    }

    /**
     * The protected keys Netty's {@code PlatformDependent}, {@code PlatformDependent0}, the
     * cleaners and {@code NativeLibraryLoader} read (javap of the pinned netty-common), besides
     * {@code io.netty.*}. A write of an unprotected key they read ({@code sun.misc.unsafe.memory.access},
     * {@code com.ibm.vm.bitmode}, {@code jctools.*}) reaches the real table (writeThroughPut).
     */
    private static final Set<String> NETTY_READS = Set.of("os.name", "os.arch", "java.io.tmpdir",
            "java.vm.name", "java.specification.version", "sun.arch.data.model", "user.name",
            "sun.misc.unsafe.memory.access", "com.ibm.vm.bitmode", "org.jboss.netty.tryUnsafe",
            "org.graalvm.nativeimage.imagecode");

    // Protected key writes, including through an alias, taint the live table.
    // A successful wholesale reset drops the taint but also drops launcherDefaults.
    static boolean nettyInputsUnchanged(ClassLoader loader) {
        return unwritten(loader, NETTY_READS, "io.netty.");
    }

    /** What JNA's {@code Platform} initializer reads on x86-64 Linux ({@link JnaPlatform}). */
    static boolean jnaInputsUnchanged(ClassLoader loader) {
        return unwritten(loader, Set.of("os.name", "os.arch", "java.vm.name"), "jna.");
    }

    private static boolean unwritten(ClassLoader loader, Set<String> keys, String prefix) {
        State state;
        synchronized (STATES) {
            state = STATES.get(loader);
        }
        if (state == null) return true;
        synchronized (state) {
            return state.launcherDefaults && keys.stream().noneMatch(state.taint::isTainted)
                    && state.taint.taintedKeys.stream().noneMatch(key -> key.startsWith(prefix));
        }
    }

    static Object invoke(ClassLoader loader, String owner, String name, String desc, Object[] args) {
        State state;
        synchronized (STATES) {
            state = STATES.computeIfAbsent(loader, State::new);
        }
        synchronized (state) {
            return dispatch(state, owner, name, desc, args);
        }
    }

    private static Object dispatch(State state, String owner, String name, String desc, Object[] args) {
        return switch (owner) {
            case "java/lang/System" -> switch (name) {
                case "lineSeparator" -> {
                    // JDK 25 System.lineSeparator() returns the immutable initPhase1 constant
                    // regardless of subsequent System.setProperty("line.separator", ...) calls.
                    yield state.intrinsicSnapshot.getOrDefault("line.separator", java.lang.System.lineSeparator());
                }
                case "getProperties" -> {
                    if (state.taint.hasAnyTaint()) {
                        yield Boundary.counted(owner, name, desc, Properties.class);
                    }
                    OverlayProperties table = ensureProperties(state);
                    state.history.status = DumpHistory.ESCAPED;
                    yield table;
                }
                case "setProperties" -> {
                    if (args[0] == null && !state.taint.hasAnyTaint()) {
                        ensureModInitialEntries(state);
                        synchronized (STATES) {
                            restoreHostLocked();
                        }
                        state.launcherDefaults = false;
                        state.taint = new Taint();
                        state.properties = buildOverlay(state);
                        yield null;
                    }
                    state.taint.taintAll();
                    Boundary.count(owner, name, desc);
                    yield null;
                }
                case "setProperty" -> {
                    String key = (String) args[0];
                    String value = (String) args[1];
                    checkKey(key);
                    if (value == null) throw new NullPointerException();
                    state.history.noteWriter(key);
                    if (state.taint.isTainted(key) || isWriteProtected(key)) {
                        state.taint.taintKey(key);
                        yield Boundary.counted(owner, name, desc, String.class);
                    }
                    OverlayProperties props = ensureProperties(state);
                    Object prev = props.setPropertyInternal(key, value);
                    writeThroughPut(key, value);
                    yield (String) prev;
                }
                case "clearProperty" -> {
                    String key = (String) args[0];
                    checkKey(key);
                    state.history.noteWriter(key);
                    if (state.taint.isTainted(key) || isWriteProtected(key)) {
                        state.taint.taintKey(key);
                        yield Boundary.counted(owner, name, desc, String.class);
                    }
                    OverlayProperties props = ensureProperties(state);
                    Object prev = props.removeInternal(key);
                    writeThroughRemove(key);
                    yield (String) prev;
                }
                case "getProperty" -> {
                    String key = (String) args[0];
                    checkKey(key);
                    if (!state.taint.isTainted(key) && isClientGameCwd(key)) {
                        // The virtual game folder, never the host's directory.
                        yield STOCK_FIXED.get(key);
                    }
                    if (state.taint.isTainted(key) || isLaunchCounted(key)) {
                        yield Boundary.counted(owner, name, desc, String.class);
                    }
                    String value = readUntainted(state, key);
                    yield value == null && args.length > 1 ? (String) args[1] : value;
                }
                default -> throw new AssertionError(owner + "#" + name + desc);
            };
            case "java/lang/Boolean" -> {
                String key = (String) args[0];
                if (key == null || key.isEmpty()) yield Boolean.FALSE;
                if (state.taint.isTainted(key) || isLaunchCounted(key)) {
                    yield Boundary.counted(owner, name, desc, boolean.class);
                }
                yield "true".equalsIgnoreCase(readUntainted(state, key));
            }
            case "java/lang/Integer" -> {
                String nm = (String) args[0];
                Integer fallback = args.length == 1 ? null : (Integer) args[1];
                if (nm == null || nm.isEmpty()) yield fallback;
                if (state.taint.isTainted(nm) || isLaunchCounted(nm)) {
                    yield Boundary.counted(owner, name, desc, Integer.class);
                }
                String v = readUntainted(state, nm);
                if (v != null) {
                    try {
                        yield Integer.decode(v);
                    } catch (NumberFormatException ignored) {
                    }
                }
                yield fallback;
            }
            case "java/lang/Long" -> {
                String nm = (String) args[0];
                Long fallback = args.length == 1 ? null : (Long) args[1];
                if (nm == null || nm.isEmpty()) yield fallback;
                if (state.taint.isTainted(nm) || isLaunchCounted(nm)) {
                    yield Boundary.counted(owner, name, desc, Long.class);
                }
                String v = readUntainted(state, nm);
                if (v != null) {
                    try {
                        yield Long.decode(v);
                    } catch (NumberFormatException ignored) {
                    }
                }
                yield fallback;
            }
            default -> throw new AssertionError(owner + "#" + name + desc);
        };
    }

    private static String readUntainted(State state, String key) {
        if (isIntrinsic(key)) {
            return state.intrinsicSnapshot.get(key);
        }
        String fixed = state.fixedValue(key);
        if (fixed != null) {
            return fixed;
        }
        if (isStockUnset(key)) {
            return null;
        }
        return ensureProperties(state).getPropertyInternal(key);
    }

    private static void ensureModInitialEntries(State state) {
        if (state.modInitialEntries != null) return;
        String[] raw = (String[]) Boundary.model("java/lang/System", "getProperties",
                "()Ljava/util/Properties;", new String[0]);
        List<String> modOnly = new ArrayList<>();
        if (raw != null) {
            for (int i = 0; i + 1 < raw.length; i += 2) {
                if (!isWriteProtected(raw[i])) {
                    modOnly.add(raw[i]);
                    modOnly.add(raw[i + 1]);
                }
            }
        }
        state.modInitialEntries = modOnly.toArray(String[]::new);
    }

    private static OverlayProperties buildOverlay(State state) {
        OverlayProperties props = new OverlayProperties(state, state.intrinsicSnapshot, state.modInitialEntries);
        for (int i = 0; i + 1 < state.modInitialEntries.length; i += 2) {
            writeThroughPut(state.modInitialEntries[i], state.modInitialEntries[i + 1]);
        }
        return props;
    }

    private static OverlayProperties ensureProperties(State state) {
        if (state.properties == null) {
            ensureModInitialEntries(state);
            state.properties = buildOverlay(state);
        }
        return state.properties;
    }

    /**
     * Live {@link Properties} returned by {@code System.getProperties()} for one launch.
     *
     * <p>{@link FileStreams#jdkClass} maps this class to {@code java.util.Properties.class} and
     * counts {@code Object#getClass()} on all guarded view/entry/iterator inner classes.
     * Locking order is always {@code state} then {@code super}'s monitor, matching {@link #invoke}.
     */
    @SuppressWarnings("unchecked")
    static final class OverlayProperties extends Properties {
        private final State state;
        private final Taint taint;

        OverlayProperties(State state, Map<String, String> intrinsic, String[] modEntries) {
            this.state = state;
            this.taint = state.taint;
            for (Map.Entry<String, String> entry : intrinsic.entrySet()) {
                super.put(entry.getKey(), entry.getValue());
            }
            for (String key : launchFixed.keySet()) {
                String value = state.fixedValue(key);
                if (value != null) super.put(key, value);
            }
            for (int i = 0; i + 1 < modEntries.length; i += 2) {
                super.put(modEntries[i], modEntries[i + 1]);
            }
        }

        String getPropertyInternal(String key) {
            return super.getProperty(key);
        }

        Object getInternal(Object key) {
            return super.get(key);
        }

        Object setPropertyInternal(String key, String value) {
            return super.put(key, value);
        }

        Object removeInternal(String key) {
            return super.remove(key);
        }

        private boolean isDetached() {
            return state.properties != this;
        }

        private boolean blockedKeyWrite(Object key) {
            if (!(key instanceof String s)) {
                taint.taintAll();
                return true;
            }
            if (isLaunchCounted(s)) {
                taint.taintKey(s);
                return true;
            }
            if (taint.isTainted(s) || (!isDetached() && isWriteProtected(s))) {
                taint.taintKey(s);
                return true;
            }
            return false;
        }

        private boolean blockedWrite(Object key, Object value) {
            if (!(key instanceof String s) || !(value instanceof String)) {
                taint.taintAll();
                return true;
            }
            return blockedKeyWrite(s);
        }

        private boolean readBlocked(Object key) {
            // M4: non-String keys never match or touch super/host; M3: detached overlays still
            // omit (b3) launch-dependent keys (such as java.class.path) and must keep counting them.
            if (!(key instanceof String s)) return true;
            if (isLaunchCounted(s)) return true;
            return taint.isTainted(s);
        }

        private boolean wholeTableCounted() {
            // M3: even after setProperties(null) detaches an OverlayProperties handle, the real
            // JDK table still contains (b3) launch keys, so whole-table ops must stay counted.
            return true;
        }

        private boolean anyTainted() {
            return taint.hasAnyTaint();
        }

        @Override public Object setProperty(String key, String value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key, value)) {
                    return Boundary.counted("java/util/Properties", "setProperty",
                            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;", Object.class);
                }
                Object prev = super.put(key, value);
                if (!isDetached()) writeThroughPut(key, value);
                return prev;
            }
        }

        @Override public Object put(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key, value)) {
                    return Boundary.counted("java/util/Properties", "put",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                String v = (String) value;
                Object prev = super.put(k, v);
                if (!isDetached()) writeThroughPut(k, v);
                return prev;
            }
        }

        @Override public Object putIfAbsent(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key, value)) {
                    return Boundary.counted("java/util/Properties", "putIfAbsent",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                String v = (String) value;
                Object prev = super.putIfAbsent(k, v);
                if (prev == null && !isDetached()) writeThroughPut(k, v);
                return prev;
            }
        }

        @Override public void putAll(Map<?, ?> t) {
            Objects.requireNonNull(t);
            synchronized (state) {
                synchronized (this) {
                    // JDK 25 Properties delegates to a populated ConcurrentHashMap.
                    // Its presizing calls the source before traversal, and later entry
                    // callbacks can see each earlier mapping as soon as it is copied.
                    t.size();
                    boolean counted = false;
                    for (Map.Entry<?, ?> e : t.entrySet()) {
                        Object key = e.getKey();
                        Object value = e.getValue();
                        Objects.requireNonNull(key);
                        Objects.requireNonNull(value);
                        if (blockedWrite(key, value)) {
                            // Inspect every pair for taint, even after the first blocked one.
                            if (!counted) {
                                Boundary.count("java/util/Properties", "putAll", "(Ljava/util/Map;)V");
                                counted = true;
                            }
                            continue;
                        }
                        super.put(key, value);
                        if (!isDetached()) writeThroughPut((String) key, (String) value);
                    }
                }
            }
        }

        @Override public Object remove(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedKeyWrite(key)) {
                    return Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                Object prev = super.remove(k);
                if (!isDetached()) writeThroughRemove(k);
                return prev;
            }
        }

        @Override public boolean remove(Object key, Object value) {
            if (key == null) throw new NullPointerException();
            if (value == null) return false;
            synchronized (state) {
                if (blockedKeyWrite(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                if (!(value instanceof String v)) {
                    // ConcurrentHashMap#replaceNode tests `cv.equals(ev)` with the caller's value
                    // as the receiver, so the real JDK runs the mod's equals here and may answer
                    // true. Decaf never runs mod code under its lock: counted instead.
                    taint.taintKey(key);
                    return (boolean) Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                String k = (String) key;
                boolean removed = super.remove(k, v);
                if (removed && !isDetached()) writeThroughRemove(k);
                return removed;
            }
        }

        @Override public Object replace(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key, value)) {
                    return Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                String v = (String) value;
                Object prev = super.replace(k, v);
                if (prev != null && !isDetached()) writeThroughPut(k, v);
                return prev;
            }
        }

        @Override public boolean replace(Object key, Object oldValue, Object newValue) {
            if (key == null || oldValue == null || newValue == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key, newValue)) {
                    return (boolean) Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                if (!(oldValue instanceof String ov)) {
                    // As remove(Object, Object): CHM runs `oldValue.equals(current)`, mod code.
                    taint.taintKey(key);
                    return (boolean) Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                String k = (String) key;
                String nv = (String) newValue;
                boolean replaced = super.replace(k, ov, nv);
                if (replaced && !isDetached()) writeThroughPut(k, nv);
                return replaced;
            }
        }

        @Override public Object computeIfAbsent(Object key, Function<? super Object, ?> mappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(mappingFunction);
            synchronized (state) {
                if (blockedKeyWrite(key)) {
                    return Boundary.counted("java/util/Properties", "computeIfAbsent",
                            "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                Object existing = super.get(k);
                if (existing != null) return existing;
                Object value;
                synchronized (this) {
                    value = mappingFunction.apply(k);
                }
                if (value == null) return null;
                if (!(value instanceof String v)) {
                    taint.taintAll();
                    return Boundary.counted("java/util/Properties", "computeIfAbsent",
                            "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;", Object.class);
                }
                super.put(k, v);
                if (!isDetached()) writeThroughPut(k, v);
                return v;
            }
        }

        @Override public Object computeIfPresent(Object key, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedKeyWrite(key)) {
                    return Boundary.counted("java/util/Properties", "computeIfPresent",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                Object existing = super.get(k);
                if (existing == null) return null;
                Object value;
                synchronized (this) {
                    value = remappingFunction.apply(k, existing);
                }
                if (value == null) {
                    super.remove(k);
                    if (!isDetached()) writeThroughRemove(k);
                    return null;
                }
                if (!(value instanceof String v)) {
                    taint.taintAll();
                    return Boundary.counted("java/util/Properties", "computeIfPresent",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                super.put(k, v);
                if (!isDetached()) writeThroughPut(k, v);
                return v;
            }
        }

        @Override public Object compute(Object key, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedKeyWrite(key)) {
                    return Boundary.counted("java/util/Properties", "compute",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                String k = (String) key;
                Object existing = super.get(k);
                Object value;
                synchronized (this) {
                    value = remappingFunction.apply(k, existing);
                }
                if (value == null) {
                    if (existing != null) {
                        super.remove(k);
                        if (!isDetached()) writeThroughRemove(k);
                    }
                    return null;
                }
                if (!(value instanceof String v)) {
                    taint.taintAll();
                    return Boundary.counted("java/util/Properties", "compute",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                super.put(k, v);
                if (!isDetached()) writeThroughPut(k, v);
                return v;
            }
        }

        @Override public Object merge(Object key, Object value, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null || value == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key, value)) {
                    return Boundary.counted("java/util/Properties", "merge",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
                            Object.class);
                }
                String k = (String) key;
                String v = (String) value;
                Object existing = super.get(k);
                Object merged;
                synchronized (this) {
                    merged = existing == null ? v : remappingFunction.apply(existing, v);
                }
                if (merged == null) {
                    super.remove(k);
                    if (!isDetached()) writeThroughRemove(k);
                    return null;
                }
                if (!(merged instanceof String mv)) {
                    taint.taintAll();
                    return Boundary.counted("java/util/Properties", "merge",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
                            Object.class);
                }
                super.put(k, mv);
                if (!isDetached()) writeThroughPut(k, mv);
                return mv;
            }
        }

        void skippedMutation() {
            synchronized (state) {
                taint.taintAll();
            }
        }

        @Override public void clear() {
            synchronized (state) {
                taint.taintAll();
                Boundary.count("java/util/Properties", "clear", "()V");
            }
        }

        @Override public void replaceAll(BiFunction<? super Object, ? super Object, ?> function) {
            Objects.requireNonNull(function);
            synchronized (state) {
                taint.taintAll();
                Boundary.count("java/util/Properties", "replaceAll",
                        "(Ljava/util/function/BiFunction;)V");
            }
        }

        @Override public void load(Reader reader) throws IOException {
            Properties tmp = new Properties();
            tmp.load(reader);
            mergeLoaded(tmp, "(Ljava/io/Reader;)V");
        }

        @Override public void load(InputStream inStream) throws IOException {
            Properties tmp = new Properties();
            tmp.load(inStream);
            mergeLoaded(tmp, "(Ljava/io/InputStream;)V");
        }

        private void mergeLoaded(Properties tmp, String desc) {
            synchronized (state) {
                boolean detached = isDetached();
                boolean blocked = taint.allTainted;
                if (!blocked) {
                    for (String name : tmp.stringPropertyNames()) {
                        if (isLaunchCounted(name) || taint.isTainted(name) || (!detached && isWriteProtected(name))) {
                            blocked = true;
                            break;
                        }
                    }
                }
                if (blocked) {
                    for (String name : tmp.stringPropertyNames()) taint.taintKey(name);
                    Boundary.count("java/util/Properties", "load", desc);
                    return;
                }
                for (String name : tmp.stringPropertyNames()) {
                    String val = tmp.getProperty(name);
                    super.put(name, val);
                    if (!detached) writeThroughPut(name, val);
                }
            }
        }

        @Override public String getProperty(String key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readBlocked(key)) {
                    return (String) Boundary.counted("java/util/Properties", "getProperty",
                            "(Ljava/lang/String;)Ljava/lang/String;", String.class);
                }
                return super.getProperty(key);
            }
        }

        @Override public String getProperty(String key, String defaultValue) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readBlocked(key)) {
                    return (String) Boundary.counted("java/util/Properties", "getProperty",
                            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", String.class);
                }
                return super.getProperty(key, defaultValue);
            }
        }

        @Override public Object get(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readBlocked(key)) {
                    return Boundary.counted("java/util/Properties", "get",
                            "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.get(key);
            }
        }

        @Override public Object getOrDefault(Object key, Object defaultValue) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readBlocked(key)) {
                    return Boundary.counted("java/util/Properties", "getOrDefault",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.getOrDefault(key, defaultValue);
            }
        }

        @Override public boolean containsKey(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readBlocked(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "containsKey",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.containsKey(key);
            }
        }

        @Override public boolean contains(Object value) {
            if (value == null) throw new NullPointerException();
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "contains",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.contains(value);
            }
        }

        @Override public boolean containsValue(Object value) {
            if (value == null) throw new NullPointerException();
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "containsValue",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.containsValue(value);
            }
        }

        @Override public int size() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (int) Boundary.counted("java/util/Properties", "size", "()I", int.class);
                }
                return super.size();
            }
        }

        @Override public boolean isEmpty() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "isEmpty", "()Z", boolean.class);
                }
                return super.isEmpty();
            }
        }

        @Override public Enumeration<Object> keys() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (Enumeration<Object>) Boundary.counted("java/util/Properties", "keys",
                            "()Ljava/util/Enumeration;", Enumeration.class);
                }
                return super.keys();
            }
        }

        @Override public Enumeration<Object> elements() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (Enumeration<Object>) Boundary.counted("java/util/Properties", "elements",
                            "()Ljava/util/Enumeration;", Enumeration.class);
                }
                return super.elements();
            }
        }

        @Override public Enumeration<?> propertyNames() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (Enumeration<?>) Boundary.counted("java/util/Properties", "propertyNames",
                            "()Ljava/util/Enumeration;", Enumeration.class);
                }
                return super.propertyNames();
            }
        }

        @Override public Set<String> stringPropertyNames() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (Set<String>) Boundary.counted("java/util/Properties", "stringPropertyNames",
                            "()Ljava/util/Set;", Set.class);
                }
                return super.stringPropertyNames();
            }
        }

        @Override public String toString() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (String) Boundary.counted("java/util/Properties", "toString",
                            "()Ljava/lang/String;", String.class);
                }
                return super.toString();
            }
        }

        @Override public boolean equals(Object o) {
            if (o == this) return true;
            if (!(o instanceof Map)) return false;
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "equals",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.equals(o);
            }
        }

        @Override public int hashCode() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return (int) Boundary.counted("java/util/Properties", "hashCode", "()I", int.class);
                }
                return super.hashCode();
            }
        }

        @Override public void forEach(BiConsumer<? super Object, ? super Object> action) {
            Objects.requireNonNull(action);
            synchronized (state) {
                if (wholeTableCounted()) {
                    Boundary.count("java/util/Properties", "forEach",
                            "(Ljava/util/function/BiConsumer;)V");
                    return;
                }
                super.forEach(action);
            }
        }

        @Override public void list(PrintStream out) {
            synchronized (state) {
                if (wholeTableCounted()) {
                    Boundary.count("java/util/Properties", "list", "(Ljava/io/PrintStream;)V");
                    return;
                }
                super.list(out);
            }
        }

        @Override public void list(PrintWriter out) {
            synchronized (state) {
                if (wholeTableCounted()) {
                    Boundary.count("java/util/Properties", "list", "(Ljava/io/PrintWriter;)V");
                    return;
                }
                super.list(out);
            }
        }

        @Override public void storeToXML(OutputStream os, String comment) throws IOException {
            synchronized (state) {
                if (wholeTableCounted()) {
                    Boundary.count("java/util/Properties", "storeToXML",
                            "(Ljava/io/OutputStream;Ljava/lang/String;)V");
                    return;
                }
                super.storeToXML(os, comment);
            }
        }

        @Override public void storeToXML(OutputStream os, String comment, String encoding) throws IOException {
            synchronized (state) {
                if (wholeTableCounted()) {
                    Boundary.count("java/util/Properties", "storeToXML",
                            "(Ljava/io/OutputStream;Ljava/lang/String;Ljava/lang/String;)V");
                    return;
                }
                super.storeToXML(os, comment, encoding);
            }
        }

        @Override public void storeToXML(OutputStream os, String comment, Charset charset) throws IOException {
            synchronized (state) {
                if (wholeTableCounted()) {
                    Boundary.count("java/util/Properties", "storeToXML",
                            "(Ljava/io/OutputStream;Ljava/lang/String;Ljava/nio/charset/Charset;)V");
                    return;
                }
                super.storeToXML(os, comment, charset);
            }
        }

        @Override public Object clone() {
            synchronized (state) {
                if (wholeTableCounted()) {
                    return Boundary.counted("java/util/Properties", "clone",
                            "()Ljava/lang/Object;", Object.class);
                }
                Properties copy = new Properties();
                for (Map.Entry<Object, Object> entry : super.entrySet()) {
                    copy.put(entry.getKey(), entry.getValue());
                }
                return copy;
            }
        }

        @Override public Set<Object> keySet() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Set<Object>) Boundary.counted("java/util/Properties", "keySet",
                            "()Ljava/util/Set;", Set.class);
                }
            }
            return new SetView<>(new GuardedKeySet());
        }

        @Override public Set<Map.Entry<Object, Object>> entrySet() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Set<Map.Entry<Object, Object>>) Boundary.counted("java/util/Properties", "entrySet",
                            "()Ljava/util/Set;", Set.class);
                }
            }
            return new SetView<>(new GuardedEntrySet());
        }

        @Override public Collection<Object> values() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Collection<Object>) Boundary.counted("java/util/Properties", "values",
                            "()Ljava/util/Collection;", Collection.class);
                }
            }
            return new View<>(new GuardedValues());
        }

        private Set<Object> rawKeySet() { return super.keySet(); }
        private Set<Map.Entry<Object, Object>> rawEntrySet() { return super.entrySet(); }

        // Properties exposes fresh Serializable wrappers, never AbstractCollection.
        // Keep the guarded implementations private and run view callbacks under the
        // table monitor (the mutex of the JDK synchronized views).
        class View<E> implements Collection<E>, java.io.Serializable {
            final Collection<E> delegate;
            View(Collection<E> delegate) { this.delegate = delegate; }

            private <T> T locked(java.util.function.Supplier<T> operation) {
                synchronized (state) {
                    synchronized (OverlayProperties.this) {
                        return operation.get();
                    }
                }
            }

            @Override public int size() { return delegate.size(); }
            @Override public boolean isEmpty() { return delegate.isEmpty(); }
            @Override public boolean contains(Object o) { return locked(() -> delegate.contains(o)); }
            @Override public boolean remove(Object o) { return locked(() -> delegate.remove(o)); }
            @Override public Iterator<E> iterator() { return delegate.iterator(); }
            @Override public Spliterator<E> spliterator() { return delegate.spliterator(); }
            @Override public Object[] toArray() { return delegate.toArray(); }
            @Override public <T> T[] toArray(T[] a) { return delegate.toArray(a); }
            @Override public <T> T[] toArray(java.util.function.IntFunction<T[]> generator) {
                return locked(() -> delegate.toArray(generator));
            }
            @Override public String toString() { return delegate.toString(); }
            @Override public void clear() { delegate.clear(); }
            @Override public boolean add(E value) { throw new UnsupportedOperationException(); }
            @Override public boolean addAll(Collection<? extends E> c) { throw new UnsupportedOperationException(); }
            @Override public boolean removeIf(Predicate<? super E> f) { return locked(() -> delegate.removeIf(f)); }
            @Override public boolean retainAll(Collection<?> c) { return locked(() -> delegate.retainAll(c)); }
            @Override public boolean removeAll(Collection<?> c) { return locked(() -> delegate.removeAll(c)); }
            @Override public boolean containsAll(Collection<?> c) {
                return locked(() -> {
                    for (Object o : c) if (o == null || !delegate.contains(o)) return false;
                    return true;
                });
            }
        }

        private final class SetView<E> extends View<E> implements Set<E> {
            SetView(Set<E> delegate) { super(delegate); }
            @Override public boolean equals(Object o) { return this == o || delegate.equals(o); }
            @Override public int hashCode() { return delegate.hashCode(); }
        }

        private final class GuardedKeySet extends AbstractSet<Object> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean isEmpty() { return OverlayProperties.this.isEmpty(); }
            @Override public boolean contains(Object o) { return OverlayProperties.this.containsKey(o); }

            @Override public boolean remove(Object o) {
                if (o == null) throw new NullPointerException();
                synchronized (state) {
                    if (blockedKeyWrite(o)) {
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    String k = (String) o;
                    boolean removed = rawKeySet().remove(k);
                    if (removed && !isDetached()) writeThroughRemove(k);
                    return removed;
                }
            }

            @Override public void clear() {
                synchronized (state) {
                    taint.taintAll();
                    Boundary.count("java/util/Set", "clear", "()V");
                }
            }

            @Override public boolean removeAll(Collection<?> c) {
                Objects.requireNonNull(c);
                boolean modified = false;
                for (Object e : c) modified |= remove(e);
                return modified;
            }

            @Override public boolean retainAll(Collection<?> c) {
                Objects.requireNonNull(c);
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "retainAll",
                            "(Ljava/util/Collection;)Z", boolean.class);
                }
            }

            @Override public boolean removeIf(Predicate<? super Object> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "removeIf",
                            "(Ljava/util/function/Predicate;)Z", boolean.class);
                }
            }

            @Override public Spliterator<Object> spliterator() {
                synchronized (state) {
                    if (wholeTableCounted()) {
                        return (Spliterator<Object>) Boundary.counted("java/util/Set", "spliterator",
                                "()Ljava/util/Spliterator;", Spliterator.class);
                    }
                }
                return super.spliterator();
            }

            @Override public Iterator<Object> iterator() {
                synchronized (state) {
                    if (wholeTableCounted()) {
                        return (Iterator<Object>) Boundary.counted("java/util/Set", "iterator",
                                "()Ljava/util/Iterator;", Iterator.class);
                    }
                }
                return rawKeySet().iterator();
            }
        }

        private final class GuardedEntrySet extends AbstractSet<Map.Entry<Object, Object>> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean isEmpty() { return OverlayProperties.this.isEmpty(); }

            @Override public boolean contains(Object o) {
                if (!(o instanceof Map.Entry<?, ?> entry)) return false;
                Object k = entry.getKey();
                if (k == null) return false;
                synchronized (state) {
                    if (readBlocked(k)) {
                        return (boolean) Boundary.counted("java/util/Set", "contains",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    // The accessor may initialize a class or replace this mapping.
                    Object cur = OverlayProperties.super.get(k);
                    if (cur == null) return false;
                    Object v = entry.getValue();
                    if (v == null) return false;
                    // CHM EntrySetView#contains runs `v.equals(current)` (the entry's value,
                    // mod code) once the key is present: counted for a non-String value.
                    if (!(v instanceof String vs)) {
                        return (boolean) Boundary.counted("java/util/Set", "contains",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    return cur instanceof String cs && cs.equals(vs);
                }
            }

            @Override public boolean remove(Object o) {
                if (!(o instanceof Map.Entry<?, ?> entry)) return false;
                Object k = entry.getKey();
                if (k == null) return false;
                Object v = entry.getValue();
                if (v == null) return false;
                synchronized (state) {
                    if (blockedKeyWrite(k)) {
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    if (!(v instanceof String vs)) {
                        // CHM EntrySetView#remove is map.remove(k, v): mod equals, as above.
                        taint.taintKey(k);
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    String ks = (String) k;
                    boolean removed = OverlayProperties.super.remove(ks, vs);
                    if (removed && !isDetached()) writeThroughRemove(ks);
                    return removed;
                }
            }

            @Override public void clear() {
                synchronized (state) {
                    taint.taintAll();
                    Boundary.count("java/util/Set", "clear", "()V");
                }
            }

            @Override public boolean removeAll(Collection<?> c) {
                Objects.requireNonNull(c);
                boolean modified = false;
                for (Object e : c) modified |= remove(e);
                return modified;
            }

            @Override public boolean retainAll(Collection<?> c) {
                Objects.requireNonNull(c);
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "retainAll",
                            "(Ljava/util/Collection;)Z", boolean.class);
                }
            }

            @Override public boolean removeIf(Predicate<? super Map.Entry<Object, Object>> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "removeIf",
                            "(Ljava/util/function/Predicate;)Z", boolean.class);
                }
            }

            @Override public Spliterator<Map.Entry<Object, Object>> spliterator() {
                synchronized (state) {
                    if (wholeTableCounted()) {
                        return (Spliterator<Map.Entry<Object, Object>>) Boundary.counted("java/util/Set",
                                "spliterator", "()Ljava/util/Spliterator;", Spliterator.class);
                    }
                }
                return super.spliterator();
            }

            @Override public Iterator<Map.Entry<Object, Object>> iterator() {
                synchronized (state) {
                    if (wholeTableCounted()) {
                        return (Iterator<Map.Entry<Object, Object>>) Boundary.counted("java/util/Set", "iterator",
                                "()Ljava/util/Iterator;", Iterator.class);
                    }
                }
                return rawEntrySet().iterator();
            }
        }

        private final class GuardedValues extends AbstractCollection<Object> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean isEmpty() { return OverlayProperties.this.isEmpty(); }
            @Override public boolean contains(Object o) { return OverlayProperties.this.containsValue(o); }

            @Override public void clear() {
                synchronized (state) {
                    taint.taintAll();
                    Boundary.count("java/util/Collection", "clear", "()V");
                }
            }

            @Override public boolean remove(Object o) {
                if (o == null) return false;
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "remove",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
            }

            @Override public boolean removeAll(Collection<?> c) {
                Objects.requireNonNull(c);
                // CHM scans the backing table, removing every matching mapping.
                skippedMutation();
                return (boolean) Boundary.counted("java/util/Collection", "removeAll",
                        "(Ljava/util/Collection;)Z", boolean.class);
            }

            @Override public boolean retainAll(Collection<?> c) {
                Objects.requireNonNull(c);
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "retainAll",
                            "(Ljava/util/Collection;)Z", boolean.class);
                }
            }

            @Override public boolean removeIf(Predicate<? super Object> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    taint.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "removeIf",
                            "(Ljava/util/function/Predicate;)Z", boolean.class);
                }
            }

            @Override public Spliterator<Object> spliterator() {
                synchronized (state) {
                    if (wholeTableCounted()) {
                        return (Spliterator<Object>) Boundary.counted("java/util/Collection", "spliterator",
                                "()Ljava/util/Spliterator;", Spliterator.class);
                    }
                }
                return super.spliterator();
            }

            @Override public Iterator<Object> iterator() {
                synchronized (state) {
                    if (wholeTableCounted()) {
                        return (Iterator<Object>) Boundary.counted("java/util/Collection", "iterator",
                                "()Ljava/util/Iterator;", Iterator.class);
                    }
                }
                return OverlayProperties.super.values().iterator();
            }
        }
    }
}
