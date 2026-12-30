package decaf.rt.sandbox;

/**
 * What a mod asks of its loader that has other code run in the real launch than here
 * ({@code bridge/bootstrap_hold.rs}). Nothing in Decaf can run that code, so it is only noted: the
 * files it may change are unknown from then on.
 */
public final class RealLoads {
    private RealLoads() {}

    /** Mixin applies the selected Mixins to the class, and runs the mods' code that belongs to it. */
    private static final int LOAD = 0;
    /** Any other code. */
    private static final int DIFFERS = 1;
    /** A selected Mixin targets a parent library class, which Decaf cannot weave. */
    private static final int LIBRARY = 2;
    /** Real Fabric loads a shim after mods registered late application code with Mixin. */
    private static final int LATE_LOAD = 3;
    /** A mod called {@code Mixins.addConfiguration}/{@code addConfigurations} after selection. */
    private static final int LATE_CONFIG = 4;

    /**
     * Libraries of the 26.3 server that Decaf's class path lacks, whole or in part. There a lookup
     * finds the class, and the mod goes on with it.
     */
    private static final String[] SERVER_LIBRARIES = {
        "com/sun/jna/", "oshi/", "joptsimple/", "net/jpountz/", "com/azure/json/",
        "com/microsoft/aad/msal4j/", "org/jspecify/", "com/mojang/authlib/", "com/mojang/util/",
        "com/mojang/jtracy/", "io/netty/",
        // The Loader's own classes without a shim.
        "net/fabricmc/loader/",
    };

    /**
     * A mod asked for {@code internal}, which Decaf's own loader answered from a shim. Knot defines
     * the real class. The Loader's classes come from its parent, without Mixin. Whether mods have
     * code that runs then was asked when the selection ended, so later code is asked for here.
     */
    public static void shim(decaf.rt.ModClassLoader mods, String internal) {
        if (internal.startsWith("net/fabricmc/loader/") || internal.startsWith("net/fabricmc/api/")) return;
        sign(mods.lateApplicationCode() ? LATE_LOAD : LOAD, "a load of " + internal);
    }

    /** A mod asked for {@code internal}, which nothing here supplies. */
    public static void absent(String internal, boolean client) {
        // The client's list of libraries is not known.
        if (client || serverLibrary(internal)) sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
    }

    static boolean serverLibrary(String internal) {
        for (String prefix : SERVER_LIBRARIES) if (internal.startsWith(prefix)) return true;
        return false;
    }

    /**
     * {@code caller}'s call names a class: a binary or internal name, or an array's. It may ask
     * another loader than the mod loader, where Knot would have answered.
     */
    static void named(Class<?> caller, String name) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        String internal = DecafNames.element(name).replace('.', '/');
        boolean client = mods.client();
        if (mods.isShim(internal)) shim(mods, internal);
        else if ((client || serverLibrary(internal)) && mods.getResource(internal + ".class") == null) {
            absent(internal, client);
        }
    }

    /** {@link #named} for each class a method or field descriptor names. */
    static void described(Class<?> caller, String descriptor) {
        if (descriptor == null) return;
        for (int i = descriptor.indexOf('L'); i >= 0; i = descriptor.indexOf('L', i + 1)) {
            int end = descriptor.indexOf(';', i);
            if (end < 0) return;
            named(caller, descriptor.substring(i + 1, end));
            i = end;
        }
    }

    /** A call names classes that cannot be read without running mod code. */
    static void unread() {
        sign(DIFFERS, "a lookup of classes whose names are not known");
    }

    /** A selected Mixin targets a library class, which Decaf cannot weave. */
    public static void library(String name) {
        sign(LIBRARY, "Mixins of the library class " + name.replace('.', '/'));
    }

    /** A mod added a Mixin configuration after selection (before or without {@code reselect()}). */
    public static void lateConfig(String what) {
        sign(LATE_CONFIG, what);
    }

    /**
     * Whether {@code Class#name} reads the members of Decaf's own class loader, which are not
     * Knot's. A mod that finds Knot's can put its own transformer in front of every later load.
     */
    static boolean loaderShape(String name, Class<?> target) {
        return Policy.hiddenClassShape(name) && ClassLoader.class.isAssignableFrom(target)
                && target.getClassLoader() == RealLoads.class.getClassLoader();
    }

    static void loaderRead(String name) {
        sign(DIFFERS, "Class#" + name + " on the mod loader");
    }

    private static void sign(int kind, String what) {
        try {
            Boundary.realLaunchSign(kind, what);
        } catch (UnsatisfiedLinkError | NoSuchMethodError alone) {
            // A probe of the loader without the bridge (or with a stub Boundary), which has no
            // files. A launch binds the sandbox's natives or fails.
        }
    }
}
