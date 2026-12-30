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
        if (aboveKnot(internal)) {
            sign(DIFFERS, "a load of " + internal + ", which the mod loader is not here");
            Boundary.countInert(internal, "<load>", "()V");
        }
        if (internal.startsWith("net/fabricmc/loader/") || internal.startsWith("net/fabricmc/api/")) return;
        sign(mods.lateApplicationCode() ? DIFFERS : LOAD, "a load of " + internal);
    }

    /** Knot's superclass and interface: a shim of either is no type of Decaf's loader. */
    private static boolean aboveKnot(String internal) {
        return internal.equals("net/fabricmc/loader/impl/mrj/AbstractSecureClassLoader")
                || internal.equals("net/fabricmc/loader/impl/launch/knot/KnotClassDelegate$ClassLoaderAccess");
    }

    /** A mod asked for {@code internal}, which nothing here supplies. */
    public static void absent(String internal, boolean client) {
        // The client's list of libraries is not known.
        if (client || serverLibrary(internal)) sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        if (launcher(internal)) Boundary.countInert(internal, "<load>", "()V");
    }

    /** The Loader's classes that a look at the mod loader leads to: Knot's own, and its superclass's package. */
    private static boolean launcher(String internal) {
        return internal.startsWith("net/fabricmc/loader/impl/launch/")
                || internal.startsWith("net/fabricmc/loader/impl/mrj/");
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
     * Whether {@code Class#name} reads more of the mod loader's class than Decaf's has right. Its
     * names and modifiers are Knot's, it is defined by the launcher's loader as Knot's is, and a
     * type test against a JDK class answers as there. Its superclass, interface, members,
     * annotations, package and jar are not Knot's, nor are those of Decaf's classes above it. A mod
     * that finds Knot's fields can put its own transformer in front of every later load.
     *
     * <p>Asked where {@link Policy} does not pass the member. What it passes
     * ({@link Policy#serviceClassExact} less {@link Policy#pluginGameClassShape}) is exact here.
     */
    static boolean loaderShape(String name, Class<?> target) {
        return loaderClass(target) && !name.equals("getClassLoader") && !name.equals("newInstance");
    }

    private static boolean loaderClass(Class<?> type) {
        return ClassLoader.class.isAssignableFrom(type) && type.getClassLoader() == RealLoads.class.getClassLoader();
    }

    static void loaderRead(String name) {
        sign(DIFFERS, "Class#" + name + " on the mod loader");
    }

    /**
     * Whether a {@link Policy#loaderState} member answers from what Decaf's loader or its parent
     * defined. A mod's own loader keeps its own, except where the JDK asks its parents too.
     */
    static boolean loaderState(String name, Object receiver) {
        if (receiver instanceof Module module) return !module.isNamed() && !ownLoader(module.getClassLoader());
        return name.equals("getPackage") || name.equals("getPackages") || !ownLoader(receiver);
    }

    private static boolean ownLoader(Object loader) {
        return loader != null && loader.getClass().getClassLoader() instanceof decaf.rt.ModClassLoader;
    }

    static void loaderStateRead(String owner, String name) {
        sign(DIFFERS, owner + "#" + name + ", which the real loader answers otherwise");
    }

    /**
     * Whether {@code value} hands a library's reflection the mod loader or its class: itself, or in
     * an array. The library then reads what {@link #loaderShape} counts.
     */
    static boolean handsLoader(Object value) {
        if (value instanceof Object[] values) {
            for (Object each : values) if (!(each instanceof Object[]) && handsLoader(each)) return true;
            return false;
        }
        return value instanceof Class<?> type ? loaderClass(type) : value instanceof decaf.rt.ModClassLoader;
    }

    static void loaderHanded(String owner, String name) {
        sign(DIFFERS, owner + "#" + name + " on the mod loader");
    }

    /**
     * What {@code Class#name} answers for {@code target} in the real launch, when that is Knot's and
     * Decaf's parent loader defined the class here. Null: the call as written is exact. Fabric's
     * launch gives Knot the game, its libraries and every mod. Only the Loader's own jars stay with
     * the parent (Fabric Loader 0.20.1, {@code LoaderLibrary}): the Loader, Mixin and ASM.
     */
    static Object knotAnswer(String name, Class<?> target) {
        if (!(decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mods) || !mods.knot()) return null;
        return switch (name) {
            case "getClassLoader" -> knotDefines(DecafNames.element(target)) ? mods : null;
            case "getModule" -> !target.getModule().isNamed() && knotDefines(DecafNames.element(target)) ? mods.getUnnamedModule() : null;
            // Knot defines each package with no attribute, whatever the jar's manifest says.
            case "getPackage" -> !target.isArray() && knotDefines(target) ? mods.plainPackage(target.getPackageName()) : null;
            default -> null;
        };
    }

    private static boolean knotDefines(Class<?> type) {
        if (type.getClassLoader() != RealLoads.class.getClassLoader()) return false;
        // A proxy goes to its interface's loader, in a module of its own.
        if (java.lang.reflect.Proxy.isProxyClass(type)) {
            return type.getInterfaces().length != 0 && knotDefines(type.getInterfaces()[0]);
        }
        String name = type.getName();
        return !name.startsWith("decaf.") && !name.startsWith("net.fabricmc.loader.")
                && !name.startsWith("net.fabricmc.api.") && !name.startsWith("org.spongepowered.")
                && !name.startsWith("org.objectweb.asm.");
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
