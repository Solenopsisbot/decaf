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

    /** Whether the declared launch has a name. */
    private enum Declared { YES, NO, MAYBE }

    /**
     * A mod asked for {@code internal}, which Decaf's own loader answered from a shim. Knot defines
     * the real class. The Loader's classes come from its parent, without Mixin. Whether mods have
     * code that runs then was asked when the selection ended, so later code is asked for here.
     */
    public static void shim(decaf.rt.ModClassLoader mods, String internal) {
        if (internal.startsWith("net/fabricmc/loader/") || internal.startsWith("net/fabricmc/api/")) return;
        sign(mods.lateApplicationCode() ? DIFFERS : LOAD, "a load of " + internal);
    }

    /**
     * The mod loader found no {@code internal}. Unless the declared launch provably lacks it too,
     * the mod goes another way there. {@code ModClassLoader.missingLoads} counts the load.
     */
    public static void absent(decaf.rt.ModClassLoader mods, String internal) {
        if (declared(mods, internal) != Declared.NO) {
            sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        }
    }

    /**
     * The declared launch's answer for the class {@code internal}, from {@link
     * ClassResources#holders}: the one judge of which of its sources hold a name.
     */
    private static Declared declared(decaf.rt.ModClassLoader mods, String internal) {
        // Knot strips these by side, as this loader does.
        if (mods.isAbsentOnSide(internal.replace('/', '.'))) return Declared.NO;
        ClassResources.Holders held;
        try {
            held = ClassResources.holders(mods, internal + ".class");
        } catch (UnsatisfiedLinkError alone) {
            // A probe of the loader without the bridge, as in sign().
            return Declared.MAYBE;
        }
        // A jar surely holds it: a mod's, a server library's, the JDK's, the game's or MixinExtras.
        if (!held.copies().isEmpty() || held.jdk() != null && !held.jdk().isEmpty()
                || held.server() && held.has(ClassResources.GAME) || held.has(ClassResources.LOADER_MOD)) {
            return Declared.YES;
        }
        return held.nowhere() ? Declared.NO : Declared.MAYBE;
    }

    /**
     * {@code caller}'s call names a class: a binary or internal name, or an array's. It may ask
     * another loader than the mod loader, where Knot would have answered.
     */
    static void named(Class<?> caller, String name) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        String internal = DecafNames.element(name).replace('.', '/');
        if (mods.isShim(internal)) shim(mods, internal);
        else if (mods.getResource(internal + ".class") == null) absent(mods, internal);
    }

    /**
     * A lookup of {@code caller}'s found no class. Whichever loader it asked, Knot holds the mods,
     * the game and its libraries, so any class that is not proven absent is signed and counted once
     * (mod loader misses are already counted via {@code ModClassLoader.missingLoads}).
     */
    static void failed(Class<?> caller, String name, long missesBefore) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        // NoClassDefFoundError's and some loaders' messages say more than the name.
        int end = 0;
        while (end < name.length() && " :(;".indexOf(name.charAt(end)) < 0) end++;
        String internal = DecafNames.element(name.substring(0, end)).replace('.', '/');
        if (internal.isEmpty()) return;
        Declared there = declared(mods, internal);
        if (there == Declared.NO) return;
        sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        if (!mods.recordedMissingLoad(missesBefore, internal)) {
            Boundary.countInert(internal, "<load>", "()V");
        }
    }

    /**
     * Whether a lookup through a non-mod loader ({@code requested}, not under {@code caller}'s
     * {@link decaf.rt.ModClassLoader}) resolved {@code answer} from Decaf's application class path
     * where the reference launch's application class loader does not hold it.
     */
    static boolean foreignAppClass(ClassLoader caller, ClassLoader requested, Class<?> answer) {
        if (requested == null || answer == null
                || !(caller instanceof decaf.rt.ModClassLoader mods) || mods.fabricSources() == null
                || underModLoader(requested, mods)) {
            return false;
        }
        // Without a proven side, Decaf does not know whether the application loader is a server's
        // or a client's; a mod's own ClassLoader subclass is still checked, while direct lookups
        // through the parent loader are left to RealLoads.named.
        if (requested == Boundary.class.getClassLoader()
                && mods.referenceSide() == decaf.rt.ModClassLoader.ReferenceSide.UNKNOWN) {
            return false;
        }
        Class<?> element = DecafNames.element(answer);
        if (element.isPrimitive() || element.getClassLoader() != Boundary.class.getClassLoader()) {
            return false;
        }
        String internal = element.getName().replace('.', '/');
        if (ClassResources.onAppClassLoader(mods, internal + ".class")) return false;
        sign(DIFFERS, "a lookup of " + internal + " on a non-mod class loader");
        return true;
    }

    private static boolean underModLoader(ClassLoader loader, decaf.rt.ModClassLoader mods) {
        for (ClassLoader cur = loader; cur != null; cur = cur.getParent()) {
            if (cur == mods) return true;
        }
        return false;
    }

    /**
     * A resource lookup was answered by the host's model, not by {@link ClassResources}: a plugin
     * window's request without an exact answer. The mod may go another way than in the real
     * launch. The call is counted where it is answered.
     */
    static void unexact(String path) {
        sign(DIFFERS, "a lookup of the resource " + path + ", answered by the host");
    }

    /**
     * {@code mods} is not a Fabric launch's loader, so nothing here knows its class path. A null,
     * an empty or a listed answer, or a system loader's, is counted.
     */
    static void unknownClassPath(ClassLoader loader, String owner, String name, String desc, String path,
            Object answer, int size) {
        if (path == null || !(loader instanceof decaf.rt.ModClassLoader)) return;
        if (answer != null && size != 0 && !name.equals("getResources")
                && !name.startsWith("getSystemResource")) {
            return;
        }
        sign(DIFFERS, "a lookup of the resource " + path + ", on a class path that is not known");
        Boundary.countInert(owner, name, desc);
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
