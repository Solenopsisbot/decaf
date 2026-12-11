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
import java.util.NoSuchElementException;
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
    private static final Map<Object, Object> HOST_ORIGINALS = new HashMap<>();
    private static volatile boolean dirty;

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
     */
    private static final Set<String> INTRINSIC_EXACT = Set.of(
            // OS / hardware / CPU / endianness (machine-intrinsic)
            "os.name",                              // Host OS name (e.g. Linux, Mac OS X, Windows 11)
            "os.arch",                              // Host CPU architecture (e.g. amd64, aarch64)
            "os.version",                           // Host OS kernel/version string
            "sun.arch.data.model",                  // Embedded JVM address width ("64")
            "sun.cpu.endian",                       // Host CPU byte order ("little" / "big")
            "sun.io.unicode.encoding",              // Platform UTF-16 endianness
            "sun.jnu.encoding",                     // Platform path/filename encoding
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
            "file.encoding",                        // Default charset name ("UTF-8" per JEP 400)
            "native.encoding",                      // Host OS native charset name
            "file.separator",                       // Platform path component separator ("/" or "\\")
            "path.separator",                       // Platform classpath entry separator (":" or ";")
            "line.separator",                       // Platform line terminator ("\n" or "\r\n")
            "java.io.tmpdir",                       // OS default temporary directory
            // Host user account and default locale (user.timezone and *.format/*.display stay b3)
            "user.name",                            // Host OS user account name
            "user.home",                            // Host OS user home directory
            "user.language",                        // Host default locale language
            "user.country",                         // Host default locale country
            "user.region",                          // Optional host default locale region
            "user.variant",                         // Optional host default locale variant
            "user.script");                         // Optional host default locale script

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
            // fabric-loader-0.20.1.jar MinecraftGameProvider#setupLogHandler bc 0-7
            "log4j2.formatMsgNoLookups", "true");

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
            "bundlerMainClass");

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

    private SystemProperties() {}

    /** (a) True iff {@code key} is a JVM- or machine-intrinsic property. */
    static boolean isIntrinsic(String key) {
        return key != null && INTRINSIC_EXACT.contains(key);
    }

    /** (b1) True iff {@code key} has a fixed constant value on a stock Fabric 0.20.1 server launch. */
    static boolean isStockFixed(String key) {
        return key != null && STOCK_FIXED.containsKey(key);
    }

    /** (b3) True iff {@code key} is launch-/host-dependent or JVM-cached (reads and writes both count). */
    static boolean isLaunchCounted(String key) {
        if (key == null || INTRINSIC_EXACT.contains(key) || STOCK_FIXED.containsKey(key)) return false;
        if (LAUNCH_COUNTED_EXACT.contains(key)) return true;
        for (String prefix : LAUNCH_COUNTED_PREFIXES) {
            if (key.startsWith(prefix)) return true;
        }
        return false;
    }

    /** (b2) True iff {@code key} is verified unset ({@code null}) on a stock Fabric 0.20.1 server launch. */
    static boolean isStockUnset(String key) {
        if (key == null || INTRINSIC_EXACT.contains(key) || STOCK_FIXED.containsKey(key) || isLaunchCounted(key)) {
            return false;
        }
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
            return !state.isTainted(key);
        }
    }

    /** Status of a side-effect-free host/runtime query against a launch's property overlay. */
    public enum OverlayStatus {
        /** Key has an exact non-null value in this launch's state ((a) intrinsic or (c) mod-owned). */
        SET,
        /** Key is untainted and absent in both this launch's overlay and the host JVM. */
        UNSET,
        /** Key is tainted (counted write/replacement), invalid, or a (b) launch-dependent key set on the host JVM. */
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
        String fixed = STOCK_FIXED.get(key);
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
        if (state.isTainted(key)) {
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
        String fixed = STOCK_FIXED.get(key);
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
        if (!dirty && STATES.isEmpty()) return;
        synchronized (STATES) {
            restoreHostLocked();
            STATES.clear();
            dirty = false;
        }
    }

    private static void restoreHostLocked() {
        if (HOST_ORIGINALS.isEmpty()) return;
        Properties host = java.lang.System.getProperties();
        for (Map.Entry<Object, Object> entry : HOST_ORIGINALS.entrySet()) {
            if (entry.getValue() == ABSENT) host.remove(entry.getKey());
            else host.put(entry.getKey(), entry.getValue());
        }
        HOST_ORIGINALS.clear();
    }

    private static void writeThroughPut(Object key, Object value) {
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

    private static void writeThroughRemove(Object key) {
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

    static final class State {
        /** (a) Snapshot of embedded JVM intrinsic properties taken at launch start. */
        final Map<String, String> intrinsicSnapshot = new HashMap<>();
        /** (c) Mod-owned initial seeds from the host model (e.g. sandbox.rs test seeds). */
        String[] modInitialEntries;
        OverlayProperties properties;
        boolean allTainted;
        final Set<String> taintedKeys = new HashSet<>();

        State() {
            for (String key : INTRINSIC_EXACT) {
                String val = java.lang.System.getProperty(key);
                if (val != null) intrinsicSnapshot.put(key, val);
            }
        }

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

    static Object invoke(ClassLoader loader, String owner, String name, String desc, Object[] args) {
        State state;
        synchronized (STATES) {
            state = STATES.computeIfAbsent(loader, unused -> new State());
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
                    if (state.hasAnyTaint()) {
                        yield Boundary.counted(owner, name, desc, Properties.class);
                    }
                    yield ensureProperties(state);
                }
                case "setProperties" -> {
                    if (args[0] == null && !state.hasAnyTaint()) {
                        ensureModInitialEntries(state);
                        synchronized (STATES) {
                            restoreHostLocked();
                        }
                        state.properties = buildOverlay(state);
                        yield null;
                    }
                    state.taintAll();
                    Boundary.count(owner, name, desc);
                    yield null;
                }
                case "setProperty" -> {
                    String key = (String) args[0];
                    String value = (String) args[1];
                    checkKey(key);
                    if (value == null) throw new NullPointerException();
                    if (state.isTainted(key) || isWriteProtected(key)) {
                        state.taintKey(key);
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
                    if (state.isTainted(key) || isWriteProtected(key)) {
                        state.taintKey(key);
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
                    if (state.isTainted(key) || isLaunchCounted(key)) {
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
                if (state.isTainted(key) || isLaunchCounted(key)) {
                    yield Boundary.counted(owner, name, desc, boolean.class);
                }
                yield "true".equalsIgnoreCase(readUntainted(state, key));
            }
            case "java/lang/Integer" -> {
                String nm = (String) args[0];
                Integer fallback = args.length == 1 ? null : (Integer) args[1];
                if (nm == null || nm.isEmpty()) yield fallback;
                if (state.isTainted(nm) || isLaunchCounted(nm)) {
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
                if (state.isTainted(nm) || isLaunchCounted(nm)) {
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
        String fixed = STOCK_FIXED.get(key);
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

        OverlayProperties(State state, Map<String, String> intrinsic, String[] modEntries) {
            this.state = state;
            for (Map.Entry<String, String> entry : intrinsic.entrySet()) {
                super.put(entry.getKey(), entry.getValue());
            }
            for (Map.Entry<String, String> entry : STOCK_FIXED.entrySet()) {
                super.put(entry.getKey(), entry.getValue());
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

        private boolean blockedWrite(Object key) {
            if (isDetached()) return false;
            if (state.isTainted(key) || (key instanceof String s && isWriteProtected(s))) {
                state.taintKey(key);
                return true;
            }
            return false;
        }

        private boolean readBlocked(Object key) {
            if (isDetached()) return false;
            return state.isTainted(key) || (key instanceof String s && isLaunchCounted(s));
        }

        private boolean wholeTableCounted() {
            return !isDetached();
        }

        private boolean anyTainted() {
            return !isDetached() && state.hasAnyTaint();
        }

        @Override public Object setProperty(String key, String value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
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
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "put",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                Object prev = super.put(key, value);
                if (!isDetached()) writeThroughPut(key, value);
                return prev;
            }
        }

        @Override public Object putIfAbsent(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "putIfAbsent",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                Object prev = super.putIfAbsent(key, value);
                if (prev == null && !isDetached()) writeThroughPut(key, value);
                return prev;
            }
        }

        @Override public void putAll(Map<?, ?> t) {
            Objects.requireNonNull(t);
            List<Map.Entry<?, ?>> snapshot = new ArrayList<>(t.entrySet());
            for (Map.Entry<?, ?> entry : snapshot) {
                if (entry.getKey() == null || entry.getValue() == null) throw new NullPointerException();
            }
            synchronized (state) {
                if (isDetached()) {
                    for (Map.Entry<?, ?> entry : snapshot) {
                        super.put(entry.getKey(), entry.getValue());
                    }
                    return;
                }
                boolean blocked = state.allTainted;
                if (!blocked) {
                    for (Map.Entry<?, ?> entry : snapshot) {
                        Object k = entry.getKey();
                        if (state.isTainted(k) || (k instanceof String s && isWriteProtected(s))) {
                            blocked = true;
                            break;
                        }
                    }
                }
                if (blocked) {
                    for (Map.Entry<?, ?> entry : snapshot) state.taintKey(entry.getKey());
                    Boundary.count("java/util/Properties", "putAll", "(Ljava/util/Map;)V");
                    return;
                }
                for (Map.Entry<?, ?> entry : snapshot) {
                    super.put(entry.getKey(), entry.getValue());
                    writeThroughPut(entry.getKey(), entry.getValue());
                }
            }
        }

        @Override public Object remove(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                Object prev = super.remove(key);
                if (!isDetached()) writeThroughRemove(key);
                return prev;
            }
        }

        @Override public boolean remove(Object key, Object value) {
            if (key == null) throw new NullPointerException();
            if (value == null) return false;
            synchronized (state) {
                if (blockedWrite(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                boolean removed = super.remove(key, value);
                if (removed && !isDetached()) writeThroughRemove(key);
                return removed;
            }
        }

        @Override public Object replace(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                Object prev = super.replace(key, value);
                if (prev != null && !isDetached()) writeThroughPut(key, value);
                return prev;
            }
        }

        @Override public boolean replace(Object key, Object oldValue, Object newValue) {
            if (key == null || oldValue == null || newValue == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                boolean replaced = super.replace(key, oldValue, newValue);
                if (replaced && !isDetached()) writeThroughPut(key, newValue);
                return replaced;
            }
        }

        @Override public Object computeIfAbsent(Object key, Function<? super Object, ?> mappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(mappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "computeIfAbsent",
                            "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;", Object.class);
                }
                Object value = super.computeIfAbsent(key, mappingFunction);
                if (value != null && !isDetached()) writeThroughPut(key, value);
                return value;
            }
        }

        @Override public Object computeIfPresent(Object key, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "computeIfPresent",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                Object value = super.computeIfPresent(key, remappingFunction);
                if (!isDetached()) {
                    if (value == null) writeThroughRemove(key);
                    else writeThroughPut(key, value);
                }
                return value;
            }
        }

        @Override public Object compute(Object key, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "compute",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                Object value = super.compute(key, remappingFunction);
                if (!isDetached()) {
                    if (value == null) writeThroughRemove(key);
                    else writeThroughPut(key, value);
                }
                return value;
            }
        }

        @Override public Object merge(Object key, Object value, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null || value == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "merge",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
                            Object.class);
                }
                Object merged = super.merge(key, value, remappingFunction);
                if (!isDetached()) {
                    if (merged == null) writeThroughRemove(key);
                    else writeThroughPut(key, merged);
                }
                return merged;
            }
        }

        @Override public void clear() {
            synchronized (state) {
                if (isDetached()) {
                    super.clear();
                    return;
                }
                state.taintAll();
                Boundary.count("java/util/Properties", "clear", "()V");
            }
        }

        @Override public void replaceAll(BiFunction<? super Object, ? super Object, ?> function) {
            Objects.requireNonNull(function);
            synchronized (state) {
                if (isDetached()) {
                    super.replaceAll(function);
                    return;
                }
                state.taintAll();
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
                if (isDetached()) {
                    for (String name : tmp.stringPropertyNames()) {
                        super.put(name, tmp.getProperty(name));
                    }
                    return;
                }
                boolean blocked = state.allTainted;
                if (!blocked) {
                    for (String name : tmp.stringPropertyNames()) {
                        if (state.isTainted(name) || isWriteProtected(name)) {
                            blocked = true;
                            break;
                        }
                    }
                }
                if (blocked) {
                    for (String name : tmp.stringPropertyNames()) state.taintKey(name);
                    Boundary.count("java/util/Properties", "load", desc);
                    return;
                }
                for (String name : tmp.stringPropertyNames()) {
                    String val = tmp.getProperty(name);
                    super.put(name, val);
                    writeThroughPut(name, val);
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
            return new GuardedKeySet();
        }

        @Override public Set<Map.Entry<Object, Object>> entrySet() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Set<Map.Entry<Object, Object>>) Boundary.counted("java/util/Properties", "entrySet",
                            "()Ljava/util/Set;", Set.class);
                }
            }
            return new GuardedEntrySet();
        }

        @Override public Collection<Object> values() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Collection<Object>) Boundary.counted("java/util/Properties", "values",
                            "()Ljava/util/Collection;", Collection.class);
                }
            }
            return new GuardedValues();
        }

        private Set<Object> rawKeySet() { return super.keySet(); }
        private Set<Map.Entry<Object, Object>> rawEntrySet() { return super.entrySet(); }

        private final class GuardedKeySet extends AbstractSet<Object> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean isEmpty() { return OverlayProperties.this.isEmpty(); }
            @Override public boolean contains(Object o) { return OverlayProperties.this.containsKey(o); }

            @Override public boolean remove(Object o) {
                if (o == null) throw new NullPointerException();
                synchronized (state) {
                    if (blockedWrite(o)) {
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    boolean removed = rawKeySet().remove(o);
                    if (removed && !isDetached()) writeThroughRemove(o);
                    return removed;
                }
            }

            @Override public void clear() {
                synchronized (state) {
                    if (isDetached()) {
                        rawKeySet().clear();
                        return;
                    }
                    state.taintAll();
                    Boundary.count("java/util/Set", "clear", "()V");
                }
            }

            @Override public boolean removeAll(Collection<?> c) {
                Objects.requireNonNull(c);
                if (isDetached()) return super.removeAll(c);
                boolean modified = false;
                for (Object e : c) modified |= remove(e);
                return modified;
            }

            @Override public boolean retainAll(Collection<?> c) {
                Objects.requireNonNull(c);
                synchronized (state) {
                    if (isDetached()) return super.retainAll(c);
                    state.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "retainAll",
                            "(Ljava/util/Collection;)Z", boolean.class);
                }
            }

            @Override public boolean removeIf(Predicate<? super Object> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    if (isDetached()) return rawKeySet().removeIf(filter);
                    state.taintAll();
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
                Iterator<Object> delegate = rawKeySet().iterator();
                return new Iterator<>() {
                    private Object lastKey;
                    private boolean hasLast;

                    @Override public boolean hasNext() { return delegate.hasNext(); }

                    @Override public Object next() {
                        lastKey = delegate.next();
                        hasLast = true;
                        return lastKey;
                    }

                    @Override public void remove() {
                        if (!hasLast) throw new IllegalStateException();
                        synchronized (state) {
                            if (blockedWrite(lastKey)) {
                                hasLast = false;
                                Boundary.count("java/util/Iterator", "remove", "()V");
                                return;
                            }
                            delegate.remove();
                            if (!isDetached()) writeThroughRemove(lastKey);
                            hasLast = false;
                        }
                    }
                };
            }
        }

        private final class GuardedEntrySet extends AbstractSet<Map.Entry<Object, Object>> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean isEmpty() { return OverlayProperties.this.isEmpty(); }

            @Override public boolean contains(Object o) {
                if (!(o instanceof Map.Entry<?, ?> entry)) return false;
                Object k = entry.getKey();
                Object v = entry.getValue();
                if (k == null || v == null) return false;
                synchronized (state) {
                    if (readBlocked(k)) {
                        return (boolean) Boundary.counted("java/util/Set", "contains",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    return rawEntrySet().contains(o);
                }
            }

            @Override public boolean remove(Object o) {
                if (!(o instanceof Map.Entry<?, ?> entry)) return false;
                Object k = entry.getKey();
                if (k == null || entry.getValue() == null) return false;
                synchronized (state) {
                    if (blockedWrite(k)) {
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    boolean removed = rawEntrySet().remove(o);
                    if (removed && !isDetached()) writeThroughRemove(k);
                    return removed;
                }
            }

            @Override public void clear() {
                synchronized (state) {
                    if (isDetached()) {
                        rawEntrySet().clear();
                        return;
                    }
                    state.taintAll();
                    Boundary.count("java/util/Set", "clear", "()V");
                }
            }

            @Override public boolean removeAll(Collection<?> c) {
                Objects.requireNonNull(c);
                if (isDetached()) return super.removeAll(c);
                boolean modified = false;
                for (Object e : c) modified |= remove(e);
                return modified;
            }

            @Override public boolean retainAll(Collection<?> c) {
                Objects.requireNonNull(c);
                synchronized (state) {
                    if (isDetached()) return super.retainAll(c);
                    state.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "retainAll",
                            "(Ljava/util/Collection;)Z", boolean.class);
                }
            }

            @Override public boolean removeIf(Predicate<? super Map.Entry<Object, Object>> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    if (isDetached()) return rawEntrySet().removeIf(filter);
                    state.taintAll();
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
                Iterator<Map.Entry<Object, Object>> delegate = rawEntrySet().iterator();
                return new Iterator<>() {
                    private Object lastKey;
                    private boolean hasLast;

                    @Override public boolean hasNext() { return delegate.hasNext(); }

                    @Override public Map.Entry<Object, Object> next() {
                        Map.Entry<Object, Object> raw = delegate.next();
                        lastKey = raw.getKey();
                        hasLast = true;
                        return new GuardedEntry(raw);
                    }

                    @Override public void remove() {
                        if (!hasLast) throw new IllegalStateException();
                        synchronized (state) {
                            if (blockedWrite(lastKey)) {
                                hasLast = false;
                                Boundary.count("java/util/Iterator", "remove", "()V");
                                return;
                            }
                            delegate.remove();
                            if (!isDetached()) writeThroughRemove(lastKey);
                            hasLast = false;
                        }
                    }
                };
            }
        }

        private final class GuardedEntry implements Map.Entry<Object, Object> {
            private final Map.Entry<Object, Object> raw;

            GuardedEntry(Map.Entry<Object, Object> raw) {
                this.raw = raw;
            }

            @Override public Object getKey() { return raw.getKey(); }
            @Override public Object getValue() { return raw.getValue(); }

            @Override public Object setValue(Object value) {
                if (value == null) throw new NullPointerException();
                synchronized (state) {
                    Object key = raw.getKey();
                    if (blockedWrite(key)) {
                        return Boundary.counted("java/util/Map$Entry", "setValue",
                                "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                    }
                    Object prev = raw.setValue(value);
                    if (!isDetached()) writeThroughPut(key, value);
                    return prev;
                }
            }

            @Override public boolean equals(Object o) { return raw.equals(o); }
            @Override public int hashCode() { return raw.hashCode(); }
            @Override public String toString() { return raw.toString(); }
        }

        private final class GuardedValues extends AbstractCollection<Object> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean isEmpty() { return OverlayProperties.this.isEmpty(); }
            @Override public boolean contains(Object o) { return OverlayProperties.this.containsValue(o); }

            @Override public void clear() {
                synchronized (state) {
                    if (isDetached()) {
                        rawEntrySet().clear();
                        return;
                    }
                    state.taintAll();
                    Boundary.count("java/util/Collection", "clear", "()V");
                }
            }

            @Override public boolean remove(Object o) {
                if (o == null) return false;
                synchronized (state) {
                    if (wholeTableCounted()) {
                        state.taintAll();
                        return (boolean) Boundary.counted("java/util/Collection", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    Object removableKey = null;
                    for (Map.Entry<Object, Object> entry : rawEntrySet()) {
                        if (Objects.equals(entry.getValue(), o)) {
                            removableKey = entry.getKey();
                            break;
                        }
                    }
                    return removableKey != null && rawKeySet().remove(removableKey);
                }
            }

            @Override public boolean removeAll(Collection<?> c) {
                Objects.requireNonNull(c);
                if (isDetached()) return super.removeAll(c);
                boolean modified = false;
                for (Object e : c) modified |= remove(e);
                return modified;
            }

            @Override public boolean retainAll(Collection<?> c) {
                Objects.requireNonNull(c);
                synchronized (state) {
                    if (isDetached()) return super.retainAll(c);
                    state.taintAll();
                    return (boolean) Boundary.counted("java/util/Collection", "retainAll",
                            "(Ljava/util/Collection;)Z", boolean.class);
                }
            }

            @Override public boolean removeIf(Predicate<? super Object> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    if (isDetached()) return super.removeIf(filter);
                    state.taintAll();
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
                Iterator<Map.Entry<Object, Object>> delegate = rawEntrySet().iterator();
                return new Iterator<>() {
                    private Object lastKey;
                    private boolean hasLast;

                    @Override public boolean hasNext() { return delegate.hasNext(); }

                    @Override public Object next() {
                        if (!delegate.hasNext()) throw new NoSuchElementException();
                        Map.Entry<Object, Object> entry = delegate.next();
                        lastKey = entry.getKey();
                        hasLast = true;
                        return entry.getValue();
                    }

                    @Override public void remove() {
                        if (!hasLast) throw new IllegalStateException();
                        synchronized (state) {
                            if (blockedWrite(lastKey)) {
                                hasLast = false;
                                Boundary.count("java/util/Iterator", "remove", "()V");
                                return;
                            }
                            delegate.remove();
                            if (!isDetached()) writeThroughRemove(lastKey);
                            hasLast = false;
                        }
                    }
                };
            }
        }
    }
}
