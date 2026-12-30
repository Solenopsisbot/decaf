package decaf.rt.sandbox;

/**
 * M1 (docs/hotspot/mixin.md, "Plugin decisions"): the windows in which a Mixin config
 * plugin's own code runs on this thread, so the weaver can tell which plugin a counted call
 * belongs to.
 *
 * <p>{@code ModThreads} already brackets every plugin callback ({@code onLoad},
 * {@code getRefMapperConfig}, {@code shouldApplyMixin}, {@code acceptTargets},
 * {@code getMixins}, {@code preApply}, {@code postApply}; the rewrite wraps each one) and
 * every plugin class load Mixin's service makes ({@code loadPluginClass}, which runs the
 * static initializers). It calls {@link #enter} and {@link #exit} around each, with the
 * plugin's class name. This class is Mixin-free, so {@code ModThreads} can call it whether
 * or not sponge-mixin is on the class path; without a listener both calls do nothing.
 */
public final class PluginCalls {
    private PluginCalls() {}

    /** What the weaver does at each window's edges. Called on the plugin's own thread. */
    public interface Listener {
        void enter(String plugin);

        void exit();

        /**
         * A counted call or load on this thread ({@code member} is {@code owner#name+descriptor},
         * a load {@code owner#<load>()V}). A counted Mixin or MixinExtras member acts on the one
         * Mixin every config shares, so the weaver cannot attribute it to a plugin.
         */
        default void counted(String member) {}

        /** The counted calls this thread made so far, or 0 when nothing selects. */
        default long total() {
            return 0;
        }

        /** The call this thread just counted gave Fabric's answer (see {@link PluginCalls#exact}). */
        default void exact(String input) {}

        /** True only for the selector's verified client protocol query. */
        default boolean clientProtocolWindow() {
            return false;
        }

        /** True only for Lattice's own query of the client's world version. */
        default boolean worldVersionWindow() {
            return false;
        }
    }

    /** Counts on each thread that {@link #effectOnly} found no code can read. */
    private static final ThreadLocal<long[]> EFFECT_ONLY = ThreadLocal.withInitial(() -> new long[1]);

    /** Nesting depth of active plugin windows on this thread ({@link #inWindow}). */
    private static final ThreadLocal<int[]> DEPTH = ThreadLocal.withInitial(() -> new int[1]);

    /** Whether this thread is currently inside a Mixin config plugin window ({@link #enter}/{@link #exit}). */
    public static boolean inWindow() {
        return DEPTH.get()[0] > 0;
    }

    /**
     * Make a counted call that answers nothing and whose only unknown is a file it marked
     * unknown, such as {@code FileStreams.store}. No later code can tell the difference without
     * reading that file, and every such read counts in its own window. So this count is not an
     * input of the plugin that made it (it stays in the launch's report and verdict). Only a
     * count of exactly one is set aside: anything else {@code call} counted keeps its effect.
     */
    static void effectOnly(Runnable call) {
        Listener current = listener;
        if (current == null) {
            call.run();
            return;
        }
        long before = current.total();
        call.run();
        if (current.total() - before == 1) EFFECT_ONLY.get()[0]++;
    }

    /** This thread's {@link #effectOnly} counts so far. */
    public static long effectOnlyCounts() {
        return EFFECT_ONLY.get()[0];
    }

    /**
     * The one call just counted on this thread ran to a normal return with the answer Fabric's
     * launch gives. The count stays in the launch's report and verdict. The weaver may leave it out
     * of the plugin's decisions, and only as part of a complete set ({@code Decisions.settleExact}).
     */
    public static void exact(String input) {
        Listener current = listener;
        if (current != null) current.exact(input);
    }

    /** Launches without Mixin have no selector and cannot attest to a plugin input. */
    public static boolean clientProtocolWindow() {
        Listener current = listener;
        return current != null && current.clientProtocolWindow();
    }

    /** As {@link #clientProtocolWindow}, for Lattice's plugin. */
    public static boolean worldVersionWindow() {
        Listener current = listener;
        return current != null && current.worldVersionWindow();
    }

    private static volatile Listener listener;

    /** Installed once by the weaver while it opens; a second Mixin launch in the JVM fails before this. */
    public static void install(Listener value) {
        listener = value;
    }

    /** A plugin window of class {@code plugin} (binary name) starts on this thread. */
    public static void enter(String plugin) {
        DEPTH.get()[0]++;
        try {
            Boundary.pluginWindowEnter();
        } catch (UnsatisfiedLinkError | NoSuchMethodError alone) {
            // Standalone Java probe without native sandbox bindings.
        }
        GameTouch.enter("plugin", plugin);
        Listener current = listener;
        if (current != null) current.enter(plugin);
    }

    /** A counted call or load on this thread (see {@link Listener#counted}). */
    public static void counted(String member) {
        Listener current = listener;
        if (current != null) current.counted(member);
    }

    /** The window {@link #enter} last opened on this thread ends (normally or by a throw). */
    public static void exit() {
        int[] depth = DEPTH.get();
        if (depth[0] > 0) {
            depth[0]--;
            GameTouch.exit();
            try {
                Boundary.pluginWindowExit();
            } catch (UnsatisfiedLinkError | NoSuchMethodError alone) {
                // Standalone Java probe without native sandbox bindings.
            }
        }
        Listener current = listener;
        if (current != null) current.exit();
    }
}
