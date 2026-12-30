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
     * The jars of the declared launch besides the mods' (its game, libraries and Loader), or null
     * when that launch's inputs are not known.
     */
    private static String[] jars;
    /** The entries of {@link #jars}, read at the first lookup that fails. */
    private static java.util.Set<String> entries;

    /** Whether the declared launch has a name. */
    private enum Declared { YES, NO, MAYBE }

    /** From {@code --fabric-server-jar}, or null without it. */
    public static synchronized void declare(String[] declared) {
        jars = declared == null ? null : declared.clone();
        entries = null;
    }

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
     * The declared launch's answer for the class {@code internal}. It has the JDK's, the mods', and
     * those of its own jars.
     */
    private static Declared declared(decaf.rt.ModClassLoader mods, String internal) {
        if (mods.isAbsentOnSide(internal.replace('/', '.'))) return Declared.NO;
        return declaresEntry(mods, internal + ".class");
    }

    private static Declared declaresEntry(decaf.rt.ModClassLoader mods, String path) {
        // The client's inputs are not known.
        if (mods.findResource(path) != null || jdk(path)) return Declared.YES;
        java.util.Set<String> all = mods.client() ? null : entries();
        if (all == null) return Declared.MAYBE;
        return all.contains(path) ? Declared.YES : Declared.NO;
    }

    /**
     * Whether the JDK's modules have {@code path}. Knot's parent chain ends at the application
     * class loader, which also finds the modules defined to it ({@code jdk.compiler} and its like).
     * Its class path here is Decaf's, not the launch's, so only the {@code jrt:} answers count.
     */
    private static boolean jdk(String path) {
        try {
            var found = ClassLoader.getSystemClassLoader().getResources(path);
            while (found.hasMoreElements()) {
                if (found.nextElement().getProtocol().equals("jrt")) return true;
            }
            return false;
        } catch (java.io.IOException unknown) {
            return true;
        }
    }

    private static synchronized java.util.Set<String> entries() {
        if (jars == null || entries != null) return entries;
        var names = new java.util.HashSet<String>();
        for (String jar : jars) {
            try (var zip = new java.util.zip.ZipFile(jar)) {
                for (var all = zip.entries(); all.hasMoreElements();) {
                    var entry = all.nextElement();
                    add(names, entry.getName());
                    // The Loader's own nested jars are on the class path with it.
                    if (entry.getName().startsWith("META-INF/jars/") && entry.getName().endsWith(".jar")) {
                        try (var nested = new java.util.zip.ZipInputStream(zip.getInputStream(entry))) {
                            for (var each = nested.getNextEntry(); each != null; each = nested.getNextEntry()) {
                                add(names, each.getName());
                            }
                        }
                    }
                }
            } catch (java.io.IOException unreadable) {
                // Not known after all.
                return null;
            }
        }
        entries = names;
        return names;
    }

    private static void add(java.util.Set<String> names, String entry) {
        names.add(entry);
        // A folder is found by its name without the slash too.
        if (entry.endsWith("/")) names.add(entry.substring(0, entry.length() - 1));
        // A multi-release jar answers its copy for this Java release under the plain name. A jar
        // that is not one holds the name only where it says so, and counting more is safe.
        if (entry.startsWith(VERSIONS)) {
            int end = entry.indexOf('/', VERSIONS.length());
            if (end > 0 && release(entry.substring(VERSIONS.length(), end)) <= Runtime.version().feature()) {
                add(names, entry.substring(end + 1));
            }
        }
    }

    private static final String VERSIONS = "META-INF/versions/";

    private static int release(String text) {
        try {
            return Integer.parseInt(text);
        } catch (NumberFormatException none) {
            return Integer.MAX_VALUE;
        }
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
     * the game and its libraries, so a class any of them has is counted.
     */
    static void failed(Class<?> caller, String name) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        // NoClassDefFoundError's and some loaders' messages say more than the name.
        int end = 0;
        while (end < name.length() && " :(;".indexOf(name.charAt(end)) < 0) end++;
        String internal = DecafNames.element(name.substring(0, end)).replace('.', '/');
        if (internal.isEmpty()) return;
        Declared there = declared(mods, internal);
        if (there == Declared.NO) return;
        sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        if (there == Declared.YES) Boundary.countInert(internal, "<load>", "()V");
    }

    /**
     * {@code mods} answered null, or nothing, for the resource {@code path}. Unless the declared
     * launch provably lacks it too, the call is counted: null would be a wrong answer there.
     */
    static void unanswered(ClassLoader loader, String owner, String name, String desc, String path) {
        if (path == null || !(loader instanceof decaf.rt.ModClassLoader mods)) return;
        if (declaresEntry(mods, path) == Declared.NO) return;
        sign(DIFFERS, "a lookup of the resource " + path + ", which Decaf lacks");
        count(owner, name, desc);
    }

    /**
     * {@code mods} answered {@code size} copies of the resource {@code path}. Knot lists every copy
     * its class path has, the mods' and then the game's and the libraries'. Unless the declared
     * launch provably holds no other copy, the list may be short, and the call is counted.
     */
    static void listed(ClassLoader loader, String owner, String name, String desc, String path, int size) {
        if (path == null || !(loader instanceof decaf.rt.ModClassLoader mods)) return;
        java.util.Set<String> all = mods.client() ? null : entries();
        if (all != null && !all.contains(path) && !jdk(path)) {
            try {
                if (java.util.Collections.list(mods.findResources(path)).size() == size) return;
            } catch (java.io.IOException unknown) {
                // Counted below.
            }
        }
        sign(DIFFERS, "a list of the resource " + path + ", which may be short");
        count(owner, name, desc);
    }

    /**
     * A system class loader's lookup answered something. Its loader has the JDK and the launcher's
     * jars, never a mod's file, and the files Decaf's lookup serves are the mods'.
     */
    static void system(ClassLoader loader, String owner, String name, String desc, String path) {
        if (path == null || !(loader instanceof decaf.rt.ModClassLoader)) return;
        sign(DIFFERS, "a system lookup of the resource " + path + ", which answers another file");
        count(owner, name, desc);
    }

    /** {@code ClassLoader#resources} is counted where it is answered. */
    private static void count(String owner, String name, String desc) {
        if (!name.equals("resources")) Boundary.countInert(owner, name, desc);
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
