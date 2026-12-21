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
    }

    private static volatile Listener listener;

    /** Installed once by the weaver while it opens; a second Mixin launch in the JVM fails before this. */
    public static void install(Listener value) {
        listener = value;
    }

    /** A plugin window of class {@code plugin} (binary name) starts on this thread. */
    public static void enter(String plugin) {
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
        Listener current = listener;
        if (current != null) current.exit();
    }
}
