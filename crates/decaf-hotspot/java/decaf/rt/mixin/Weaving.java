package decaf.rt.mixin;

import java.lang.reflect.InvocationTargetException;
import java.nio.charset.StandardCharsets;
import java.util.Map;

/**
 * H7: load-time Mixin weaving for mod classes on HotSpot (docs/hotspot/mixin.md).
 *
 * <p>This interface is the only part of {@code decaf.rt.mixin} the loaders compile against.
 * It references no Mixin type, so a runtime built without the Mixin libraries still
 * compiles and links. The implementation, {@code decaf.rt.mixin.impl.MixinWeaver}, runs the
 * real SpongePowered Mixin (sponge-mixin 0.17.5, the build a Fabric Loader 0.20.1 server runs)
 * inside the JVM.
 * {@link #open} finds it reflectively. When the libraries are not on the parent class path
 * it answers {@code null}, and the loader keeps H5a's guards: every class a selected weave
 * would change is counted or refused on load, never run unwoven silently.
 *
 * <p>Order with H6: the loader weaves a class first and runs the sandbox rewrite on the
 * woven bytes, so code merged from a mixin passes the same policy as the mod's own code.
 */
public interface Weaving {
    /** A class the mod loader defines itself. Mixin weaves these. */
    int MOD = 0;
    /** A class the parent supplies: a shim (game or loader API), a game library or the JDK. */
    int PARENT = 1;
    /** No path supplies the class. */
    int ABSENT = 2;

    /** What Mixin asks the mod loader that no public class loader method answers. */
    interface Owners {
        /** Where the loader takes {@code binaryName} from: {@link #MOD}, {@link #PARENT} or {@link #ABSENT}. */
        int owner(String binaryName);

        /** Whether the loader has already defined {@code binaryName}. */
        boolean isLoaded(String binaryName);

        /** A static accessor whose generated proxy this loader can route to a parent shim. */
        default boolean shimAccessor(String mod, String path, String name) { return false; }

        /**
         * Counted class loads the loader has made on this thread so far (a class H5a counts
         * and still defines). The weaver adds them to {@code Counted.total()}, which counts
         * calls, around selection.
         */
        default long countedLoads() {
            return 0;
        }

        /** A late selection can run plugin code before its targets are known. */
        default void reselecting() {}

        /**
         * Mixin selected a config a mod added late; {@code kept} replaces the kept targets
         * (as {@link Weaving#keptTargets} answers them), and no later rewrite may use the
         * rewrite cache.
         */
        default void reselected(Map<String, String> kept) {}
    }

    /**
     * The woven bytes of mod class {@code name}, or {@code bytes} itself (the same array)
     * when no selected mixin targets it. A class Mixin fails to transform is counted and
     * refused here ({@code decaf.rt.Refused}), as Knot fails that class's load.
     */
    byte[] weave(String name, byte[] bytes);

    /** A class Mixin generates (no resource supplies it), or null. */
    byte[] generate(String name);

    /**
     * Called by the mod loader after every {@code loadClass} that answered a class, the
     * parent's included. Counts the load if the class's weave is uncertain: a mod class a
     * left-out mixin also targets, a game library Knot would weave but Decaf cannot, or a
     * class whose weave followed a counted call.
     */
    void loaded(String name);

    /** True only if no selected, skipped or uncertain weave touched this binary package. */
    default boolean untouchedPackage(String prefix) {
        return false;
    }

    /**
     * Classes whose load Decaf counts as unknown, one entry per load: see {@link #loaded},
     * plus classes whose transformation failed or that loaded before selection where Fabric
     * fails. The launcher counts each as {@code Owner#<load>()V}.
     */
    String[] counts();

    /**
     * Every class a mixin given to Mixin targets (binary names), each with a digest of the
     * mixin classes that target it. The rewrite cache keys a rewrite that read such a class by
     * this value, which does not depend on whether the class was woven yet.
     */
    Map<String, String> keptTargets();

    /**
     * Realpack-r20 (docs/hotspot/fabric-api-audit.md): one row per mixin that applies on this
     * side, kept or not ({@code modId \t mixin \t targets \t names}), or null when they are not
     * known. The audited Fabric API entrypoints apply only when no row touches their closure.
     */
    default String[] auditRows() {
        return null;
    }

    /** Game-method transformation vetoes for the entire side-selected launch. */
    default String[] gameFileHooks() { return new String[]{"?"}; }

    /**
     * M1 (docs/hotspot/mixin.md, "Plugin decisions"): one row per mixin a config with a plugin
     * lists on this side, and per mixin the plugin's {@code getMixins} named ({@code mixin \t known \t targets}: binary names, {@code known} 1 when
     * Decaf trusts the plugin's decisions, the targets Mixin kept comma-separated, {@code -}
     * when it never prepared the mixin), or null before selection succeeded. The host's
     * runtime Mixin index follows these instead of its own plugin sessions
     * ({@link Counted#decided}).
     */
    default String[] pluginDecisions() {
        return null;
    }

    /**
     * What decides a weave besides the jars: the side, the Mixin and MixinExtras builds on
     * the parent class path, and the selected config rows. It names the rewrite cache file, so
     * a launch without Mixin, or on the other side, never reads a rewrite made against another
     * weave. Empty when no config is selected: nothing is woven, as without Mixin.
     */
    static String context(String side, String[] rows) {
        if (rows.length == 0) return "";
        ClassLoader parent = Weaving.class.getClassLoader();
        var text = new StringBuilder("mixin\n").append(side).append('\n')
                .append(decaf.rt.sandbox.RewriteCache.libraryFingerprint(
                        parent.getResource("org/spongepowered/asm/mixin/Mixins.class"))).append('\n')
                .append(decaf.rt.sandbox.RewriteCache.libraryFingerprint(
                        parent.getResource("com/llamalad7/mixinextras/MixinExtrasBootstrap.class"))).append('\n')
                .append(decaf.rt.sandbox.RewriteCache.libraryFingerprint(
                        parent.getResource("org/objectweb/asm/ClassVisitor.class"))).append('\n');
        for (String row : rows) text.append(row).append('\u0000');
        return decaf.rt.sandbox.ClassInputs.digest(text.toString().getBytes(StandardCharsets.UTF_8));
    }

    /**
     * M1 (docs/hotspot/mixin.md, "Asking about one class"): whether the set of mixins selected
     * for class {@code name} (binary name) may differ from the set real Fabric selects, because a
     * counted call or a refusal during selection may have changed what a config plugin decided.
     * False means the selection for this class is exact; whether applying those mixins is, is a
     * separate question ({@link #loaded}).
     *
     * <p>True for every class before {@link #start} returned, after a failure, and when a count
     * cannot be attributed to a plugin. The answer never changes once selection finished, except
     * that a config added later makes it true for every class. {@code name} is any class,
     * targeted or not: a class no known mixin targets answers false only when the tainted
     * plugins cannot have targeted it either.
     *
     * <p>The answer covers the targets Mixin was given and the ones Decaf left to H5a: ask it
     * before trusting an unwoven class to be unmixed.
     */
    default boolean selectionUncertain(String name) {
        return true;
    }

    /** A one-line JSON summary for the launcher's report. */
    String summary();

    // ---- I1 game-class island (docs/hotspot/island.md). Every default fails closed: a weaver
    // ---- that cannot answer these keeps the island CLOSED.

    /** Whether this weaver was opened with an island ({@link #open(ClassLoader, Owners, String, String[], java.util.function.Predicate, java.util.function.Function)}). */
    default boolean islandMode() {
        return false;
    }

    /**
     * I2: each selected Mixin (binary name) whose config names a plugin, with that plugin's
     * class name, or null when not known (which keeps the island CLOSED).
     */
    default Map<String, String> plugins() {
        return null;
    }

    /**
     * The mixins Mixin selected for every target {@code targets} accepts (binary names), or null
     * when unknown. Read after {@link #start}.
     */
    default Map<String, java.util.Set<String>> selectedOn(java.util.function.Predicate<String> targets) {
        return null;
    }

    /**
     * Mixins of a selected config that target a class {@code targets} accepts but were left out
     * of the weave (another of their targets is a game class outside the island), by mixin, with
     * those targets; null when unknown.
     */
    default Map<String, java.util.List<String>> leftOutOn(java.util.function.Predicate<String> targets) {
        return null;
    }

    /** The mixins Mixin applied to {@code binaryName} so far, or null when unknown. */
    default java.util.Set<String> appliedMixins(String binaryName) {
        return null;
    }

    /** Whether {@code binaryName} is in the weaver's uncertain set (its loads count). */
    default boolean uncertain(String binaryName) {
        return true;
    }

    /**
     * Every Mixin that applies on this side, woven or not, with its targets ({@link #auditRows}
     * without reading the Mixins' own classes), or null before selection succeeded.
     */
    default Map<String, java.util.List<String>> audited() {
        return null;
    }

    /** The Mixin, MixinExtras and ASM builds this weaver runs, for a launch key. */
    default String libraries() {
        return "?";
    }

    /** Fabric's {@code fabric-compat} level of the configs that list {@code mixins}, by config path; null when unknown. */
    default Map<String, Integer> compatOf(java.util.Set<String> mixins) {
        return null;
    }

    /**
     * Whether {@code name} is in a selected config's mixin package. Mixin enforces those
     * packages itself (a direct load fails its transformation), and lets the loads it makes
     * while selecting through, such as a plugin that lives in its own mixin package.
     */
    boolean mixinPackage(String name);

    /**
     * H7 adversarial rounds: whether the static state of {@code name} (binary name), which an
     * interpreted config plugin set, is the JVM's exact answer now that the JVM reran the
     * plugins. A mixin left to H5a is never offered to its plugin's {@code shouldApplyMixin},
     * and every plugin's {@code acceptTargets} sees fewer targets, so state a plugin builds in
     * those calls is not Fabric's: Collective's plugin initializes its {@code DuskConfig}
     * classes from {@code shouldApplyMixin}. Round 2: this is decided per plugin, not for the
     * whole weave (a left-out mixin in one mod counted every mod's plugin state, which moved
     * architectury and CPM off their parity rows). The loader stops counting the class's
     * loads only when this is true (docs/hotspot/mixin.md, "Plugin state").
     */
    boolean pluginExact(String name);

    /**
     * Select every config now, as Fabric does before the first mod class loads: Mixin runs
     * each config plugin's {@code onLoad} here, in the mod loader, so a static a plugin sets
     * is the one the mod's own code later reads. Call it once the loader can weave, after
     * {@link #open} returned and the loader holds the result.
     */
    void start();

    /**
     * Why opening or {@link #start} failed, or null; once set, every {@link #weave} refuses.
     * {@code loader::fabric::Plan::open} reports it as a bootstrap failure, so no entrypoint
     * runs (docs/hotspot/mixin.md, "Failure model").
     */
    String failure();

    /**
     * Start Mixin for this mod set, or return null when the Mixin libraries are absent. A
     * failure to open (see {@link FailedWeaving}) answers a weaving whose {@link #failure}
     * says why; this method does not throw.
     *
     * @param loader the mod class loader: Mixin reads class bytes and resources through it
     *     and loads config plugins with it
     * @param owners where {@code loader} takes each class from
     * @param side {@code CLIENT} or {@code SERVER}, the physical side Mixin selects lists for
     * @param rows four strings per selected config: the declaring mod id, the config's
     *     resource path, Fabric's {@code fabric-compat} level for that mod (or -1 when Decaf
     *     cannot compute it exactly), and the index of the declaring jar in the loader's URLs
     */
    static Weaving open(ClassLoader loader, Owners owners, String side, String[] rows) {
        Class<?> impl;
        try {
            Class.forName("org.spongepowered.asm.mixin.Mixins", false, Weaving.class.getClassLoader());
            impl = Class.forName("decaf.rt.mixin.impl.MixinWeaver", true, Weaving.class.getClassLoader());
        } catch (ClassNotFoundException | LinkageError absent) {
            return null;
        }
        try {
            return (Weaving) impl.getMethod("open", ClassLoader.class, Owners.class, String.class, String[].class)
                    .invoke(null, loader, owners, side, rows);
        } catch (InvocationTargetException e) {
            return new FailedWeaving(describe(e.getCause()));
        } catch (ReflectiveOperationException | RuntimeException | LinkageError e) {
            return new FailedWeaving(describe(e));
        }
    }

    /**
     * I1: {@link #open(ClassLoader, Owners, String, String[])} with a game-class island. Selected
     * mixins whose targets {@code island} accepts are woven like mod targets, and Mixin reads
     * {@code islandBytes} (the island's tweaked jar bytes) for those names instead of the shim's.
     * With an island that matches nothing this is exactly the four-argument open.
     */
    static Weaving open(ClassLoader loader, Owners owners, String side, String[] rows,
            java.util.function.Predicate<String> island, java.util.function.Function<String, byte[]> islandBytes) {
        Class<?> impl;
        try {
            Class.forName("org.spongepowered.asm.mixin.Mixins", false, Weaving.class.getClassLoader());
            impl = Class.forName("decaf.rt.mixin.impl.MixinWeaver", true, Weaving.class.getClassLoader());
        } catch (ClassNotFoundException | LinkageError absent) {
            return null;
        }
        try {
            return (Weaving) impl.getMethod("open", ClassLoader.class, Owners.class, String.class, String[].class,
                    java.util.function.Predicate.class, java.util.function.Function.class)
                    .invoke(null, loader, owners, side, rows, island, islandBytes);
        } catch (InvocationTargetException e) {
            return new FailedWeaving(describe(e.getCause()));
        } catch (ReflectiveOperationException | RuntimeException | LinkageError e) {
            return new FailedWeaving(describe(e));
        }
    }

    /** The exception chain in one line: Mixin wraps the reason in one or two errors. */
    static String describe(Throwable t) {
        var out = new StringBuilder();
        java.util.Set<Throwable> seen = java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<>());
        for (Throwable at = t; at != null && seen.add(at); at = at.getCause()) {
            if (out.length() > 0) out.append(" <- ");
            out.append(at.getClass().getName());
            if (at.getMessage() != null) out.append(": ").append(at.getMessage());
        }
        return out.length() > 2000 ? out.substring(0, 2000) : out.toString();
    }
}
