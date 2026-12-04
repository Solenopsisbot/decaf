package decaf.rt.mixin;

import java.lang.reflect.InvocationTargetException;

/**
 * H7: load-time Mixin weaving for mod classes on HotSpot (docs/hotspot/mixin.md).
 *
 * <p>This interface is the only part of {@code decaf.rt.mixin} the loaders compile against.
 * It references no Mixin type, so a runtime built without the Mixin libraries still
 * compiles and links. The implementation, {@code decaf.rt.mixin.impl.MixinWeaver}, runs the
 * real SpongePowered Mixin (the build Fabric Loader 0.19.3 ships) inside the JVM.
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
     * Classes whose load Decaf counts as unknown, one entry per load: mod classes a selected
     * mixin targets but this weave leaves out, and classes whose transformation failed.
     * The launcher counts each as {@code Owner#<load>()V}.
     */
    String[] counts();

    /** A one-line JSON summary for the launcher's report. */
    String summary();

    /**
     * Whether {@code name} is in a selected config's mixin package. Mixin enforces those
     * packages itself (a direct load fails its transformation), and lets the loads it makes
     * while selecting through, such as a plugin that lives in its own mixin package.
     */
    boolean mixinPackage(String name);

    /**
     * Select every config now, as Fabric does before the first mod class loads: Mixin runs
     * each config plugin's {@code onLoad} here, in the mod loader, so a static a plugin sets
     * is the one the mod's own code later reads. Call it once the loader can weave, after
     * {@link #open} returned and the loader holds the result.
     */
    void start();

    /** Why {@link #start} failed, or null; once set, every {@link #weave} refuses. */
    String failure();

    /**
     * Start Mixin for this mod set, or return null when the Mixin libraries are absent.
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
            if (e.getCause() instanceof RuntimeException runtime) throw runtime;
            if (e.getCause() instanceof Error error) throw error;
            throw new IllegalStateException(e.getCause());
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }
}
