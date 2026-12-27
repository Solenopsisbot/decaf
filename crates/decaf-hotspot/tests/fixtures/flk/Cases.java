package k;

import java.util.concurrent.Callable;
import kotlin.Metadata;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;

/**
 * Classes as kotlinc writes them, with the class kind in {@code Metadata.d1}, and what a mod asks
 * of them. Only the flags of the shortened headers are meant: a zero marker, an empty string
 * table, then field 1 ({@code \b}), whose bits 6 to 8 are the kind.
 */
public final class Cases {
    private static final String OBJECT = "\0\0\b\306\2", COMPANION = "\0\0\b\206\3", CLASS = "\0\0";

    /** {@code object}, with the header of fzzy_config 0.7.7's ConfigModMenuCompat. */
    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {"\000\032\012\002\030\002\012\002\030\002\012\002\010\003\012\002\020%\012\002\020\016\012\002\030\002\012\000\010\307\002\030\0002\0020\001B\011\010\002\242\006\004\010\002\020\003J\030\020\004\032\022\022\004\022\0020\006"
            + "\022\010\022\006\022\002\010\0030\0070\005H\026\250\006\010"})
    public static final class Obj implements Runnable {
        static int made;
        public static final Obj INSTANCE = new Obj();
        private Obj() { made++; }
        @Override public void run() {}
    }

    public static final class Outer {
        public static final Companion Companion = new Companion();
        @Metadata(k = 1, mv = {2, 3, 0}, d1 = {COMPANION})
        public static final class Companion implements Runnable {
            private Companion() {}
            @Override public void run() {}
        }
    }

    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {CLASS})
    public static final class Plain implements Runnable {
        @Override public void run() {}
    }

    /** {@code class Decoy private constructor()}, its companion holding a {@code @JvmField val INSTANCE}. */
    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {CLASS})
    public static final class Decoy implements Runnable {
        public static final Decoy INSTANCE = new Decoy();
        private Decoy() {}
        @Override public void run() {}
    }

    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {CLASS})
    public static final class Defaults implements Runnable {
        public Defaults() {}
        public Defaults(int value) {}
        @Override public void run() {}
    }

    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {OBJECT})
    static final class Hidden implements Runnable {
        public static final Hidden INSTANCE = new Hidden();
        private Hidden() {}
        @Override public void run() {}
    }

    @Metadata(k = 2, mv = {2, 3, 0}, d1 = {OBJECT})
    public static final class Facade implements Runnable {
        public static final Facade INSTANCE = new Facade();
        @Override public void run() {}
    }

    @Metadata(k = 1, mv = {3, 0, 0}, d1 = {OBJECT})
    public static final class Newer implements Runnable {
        public static final Newer INSTANCE = new Newer();
        @Override public void run() {}
    }

    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {OBJECT})
    public static final class WrongStage {
        public static final WrongStage INSTANCE = new WrongStage();
        private WrongStage() {}
        public void onInitialize() { throw new AssertionError("wrong interface"); }
    }

    @Metadata(k = 1, mv = {3, 0, 0}, d1 = {OBJECT})
    public static final class FutureStage implements net.fabricmc.api.ClientModInitializer {
        public static final FutureStage INSTANCE = new FutureStage();
        private FutureStage() {}
        @Override public void onInitializeClient() { throw new AssertionError("unknown metadata"); }
    }

    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {OBJECT})
    public static final class Stage implements DedicatedServerModInitializer {
        static int made, ran;
        public static final Stage INSTANCE = new Stage();
        private Stage() { made++; }
        @Override public void onInitializeServer() {
            if (this != INSTANCE) throw new AssertionError("a second instance of an object");
            ran++;
        }
    }

    @Metadata(k = 1, mv = {2, 3, 0}, d1 = {OBJECT})
    public static final class Early implements PreLaunchEntrypoint {
        static int made, ran;
        public static final Early INSTANCE = new Early();
        private Early() { made++; }
        @Override public void onPreLaunch() {
            if (this != INSTANCE) throw new AssertionError("a second instance of an object");
            ran++;
        }
    }

    private static <T> T ask(String key, Class<T> type) {
        var first = FabricLoader.getInstance().getEntrypoints(key, type);
        var again = FabricLoader.getInstance().getEntrypoints(key, type);
        if (first.size() != 1 || first.get(0) != again.get(0)) throw new AssertionError(key + " " + first + again);
        return first.get(0);
    }

    public static void object() {
        if (ask("Obj", Runnable.class) != Obj.INSTANCE || ask("Obj", Object.class) != Obj.INSTANCE || Obj.made != 1) {
            throw new AssertionError("object");
        }
    }
    public static void companion() {
        if (ask("Companion", Runnable.class) != Outer.Companion) throw new AssertionError("companion");
    }
    public static void plain() {
        if (!(ask("Plain", Runnable.class) instanceof Plain)) throw new AssertionError("plain");
        // One instance per requested type.
        if (ask("Plain", Runnable.class) == ask("Plain", Object.class)) throw new AssertionError("shared");
    }
    /** Runs after the server stage. */
    public static void stage() {
        if (ask("server", DedicatedServerModInitializer.class) != Stage.INSTANCE || Stage.made != 1 || Stage.ran != 1) {
            throw new AssertionError("stage " + Stage.made + " " + Stage.ran);
        }
    }

    /** Runs after the preLaunch stage. */
    public static void early() {
        if (ask("preLaunch", PreLaunchEntrypoint.class) != Early.INSTANCE || Early.made != 1 || Early.ran != 1) {
            throw new AssertionError("early " + Early.made + " " + Early.ran);
        }
    }

    public static void cast() { ask("Obj", Callable.class); }
    public static void nullType() { ask("Obj", null); }
    public static void member() { ask("Member", Runnable.class); }
    public static void decoy() { ask("Decoy", Runnable.class); }
    public static void defaults() { ask("Defaults", Runnable.class); }
    public static void hidden() { ask("Hidden", Runnable.class); }
    public static void facade() { ask("Facade", Runnable.class); }
    public static void newer() { ask("Newer", Runnable.class); }
}
