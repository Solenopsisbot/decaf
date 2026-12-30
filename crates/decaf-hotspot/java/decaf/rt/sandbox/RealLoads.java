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
    /** A class whose load applies no Mixin ({@link RealLinks}). */
    private static final int QUIET = 2;
    /** A class that only reflection on a quiet one loads. */
    private static final int WATCH = 3;
    /** Mixin has code of a mod's to run that it did not have after its selection. */
    private static final int LATE = 4;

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
        if (mods.lateApplicationCode()) sign(DIFFERS, "a load of " + internal);
        else mods.realLoad(internal);
    }

    /** That load may apply a Mixin. {@code why} follows the name. */
    public static void load(String internal, String why) {
        sign(LOAD, "a load of " + internal + why);
    }

    /** Loads of {@code quiet} apply none, unless one of {@code watched} is loaded in the JVM. */
    static void watch(java.util.Set<String> quiet, java.util.Set<String> watched) {
        for (String internal : watched) sign(WATCH, internal);
        for (String internal : quiet) sign(QUIET, internal);
    }

    /**
     * A mod gave Mixin code to run from now on. A class loaded before may be linked only now, and
     * load others then: such a load counts from here, even if there was no code to run until now.
     */
    static void registered(decaf.rt.ModClassLoader mods, String what) {
        if (mods.lateApplicationCode()) sign(LATE, what);
    }

    /** A mod can put code of its own into Mixin through {@code what} without a call that tells. */
    static void reached(String what) {
        sign(LATE, what);
    }

    /**
     * A mod gave Mixin a config. Mixin selects it at the next load of any class, its plugin's code
     * runs then, and which classes have Mixins is not known.
     */
    static void config() {
        sign(DIFFERS, "a Mixin config that a mod added");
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
        sign(DIFFERS, "Mixins of the library class " + name.replace('.', '/'));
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
        } catch (UnsatisfiedLinkError alone) {
            // A probe of the loader without the bridge, which has no files. A launch binds the
            // sandbox's natives or fails.
        }
    }
}
