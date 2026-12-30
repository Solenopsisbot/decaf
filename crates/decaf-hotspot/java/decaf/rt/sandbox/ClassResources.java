package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import decaf.rt.Refused;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.List;
import java.util.Objects;
import java.util.Set;

/**
 * A mod's {@code getResource}, {@code getResourceAsStream} and {@code getResources}, of a class
 * loader or a {@code Class}, on a Fabric launch (docs/hotspot/sandbox.md, "Resources a mod asks
 * its loader for").
 *
 * <p>Knot searches its own class path first, in this order: the libraries Loader makes visible
 * before the mods, the mods, the server game jar, the other libraries. Only when none of them
 * has the name does it ask the application class loader: the JDK's modules, then the launcher's
 * jars (the loader, ASM, Mixin). Decaf has the mods' jars and the same JDK. It does not have the
 * others, so it keeps their names ({@code loader/launch_classpath.rs}), never their bytes.
 *
 * <p>So an answer is given only where it is the reference launch's: a mod's entry from that
 * mod's jar, a JDK class from the JDK, and null or an empty enumeration only where no jar of the
 * launch has the name. Every other request is counted: {@code null} would be a wrong answer that
 * a mod acts on. Where the name is surely there and only its bytes are missing, the caller gets
 * a placeholder, which compares as non-null, truly, and refuses every use. Where Decaf cannot tell
 * whether it is there, the call itself is refused, so that no branch is taken on it.
 *
 * <p>Inside a Mixin config plugin window neither happens: the call is left to the caller, which
 * counts it, as it already does there for a game class. That plugin's decisions are then
 * unknown, but the plugin itself sees the host's copy or null.
 */
final class ClassResources {
    private ClassResources() {}

    /** A request inside a plugin window that has no exact answer. */
    static final Object UNANSWERED = new Object();

    // What a jar Decaf does not have may hold (loader/launch_classpath.rs).
    private static final int EARLY = 1, LATE = 2, APP = 4, CLIENT = 8, GAME = 16, GAME_AREA = 32;

    private enum Where {
        /** No jar of the reference launch has the name. */
        NOWHERE,
        /** A mod's jar is the first, and for an enumeration the only kind of, place that has it. */
        MODS,
        /** The JDK's modules answer it. */
        JDK,
        /** A jar Decaf does not have answers it: surely there, its bytes unknown. */
        THERE,
        /** It cannot be told what answers it, or whether anything does. */
        UNKNOWN
    }

    private record Found(Where where, List<URL> mods, URL jdk) {
        static Found of(Where where) {
            return new Found(where, List.of(), null);
        }
    }

    private static final class Boot {
        static final Set<String> PACKAGES = packages();

        private static Set<String> packages() {
            var out = new HashSet<String>();
            for (var module : ModuleLayer.boot().modules()) out.addAll(module.getPackages());
            return out;
        }
    }

    /** The JDK's own answer for {@code name}, or null: it looks only in the module of its package. */
    private static URL jdk(String name) {
        int slash = name.lastIndexOf('/');
        if (slash < 0 || !Boot.PACKAGES.contains(name.substring(0, slash).replace('/', '.'))) return null;
        return ClassLoader.getSystemClassLoader().getResource(name);
    }

    private static List<URL> mods(ModClassLoader mod, String name) {
        try {
            var found = mod.findResources(name);
            return found.hasMoreElements() ? Collections.list(found) : List.of();
        } catch (IOException e) {
            throw decaf.rt.Bridge.refuse("unreadable Fabric resource " + name);
        }
    }

    /** What Knot's {@code getResource} and {@code getResourceAsStream} find. */
    private static Found first(ModClassLoader mod, String name) {
        var side = mod.referenceSide();
        boolean server = side == ModClassLoader.ReferenceSide.SERVER;
        boolean client = side == ModClassLoader.ReferenceSide.CLIENT;
        int bits = server || client ? Boundary.launchSources(name) : 0;
        if ((bits & EARLY) != 0) return Found.of(Where.UNKNOWN);
        var mods = mods(mod, name);
        if (!mods.isEmpty()) return new Found(Where.MODS, mods, null);
        if (server && (bits & GAME) != 0) return Found.of(Where.THERE);
        if (server && (bits & LATE) != 0 || client && (bits & (LATE | CLIENT | GAME_AREA)) != 0)
            return Found.of(Where.UNKNOWN);
        var jdk = jdk(name);
        if (jdk != null) return new Found(Where.JDK, List.of(), jdk);
        // Another game, or another loader: what else its class path holds is not known.
        if (!server && !client || (bits & APP) != 0) return Found.of(Where.UNKNOWN);
        return Found.of(Where.NOWHERE);
    }

    /** What Knot's {@code getResources} lists: its own class path's copies, or else the parent's. */
    private static Found all(ModClassLoader mod, String name) {
        var side = mod.referenceSide();
        boolean server = side == ModClassLoader.ReferenceSide.SERVER;
        boolean client = side == ModClassLoader.ReferenceSide.CLIENT;
        int bits = server || client ? Boundary.launchSources(name) : 0;
        if (server && (bits & (EARLY | GAME | LATE)) != 0
                || client && (bits & (EARLY | LATE | CLIENT | GAME_AREA)) != 0) return Found.of(Where.UNKNOWN);
        var mods = mods(mod, name);
        if (!mods.isEmpty()) return new Found(Where.MODS, mods, null);
        if (!server && !client || (bits & APP) != 0) return Found.of(Where.UNKNOWN);
        var jdk = jdk(name);
        return jdk == null ? Found.of(Where.NOWHERE) : new Found(Where.JDK, List.of(), jdk);
    }

    /** What the application class loader finds: the JDK and the launcher's jars, never a mod. */
    private static Found system(ModClassLoader mod, String name, boolean every) {
        boolean indexed = mod.referenceSide() != ModClassLoader.ReferenceSide.UNKNOWN;
        boolean launcher = !indexed || (Boundary.launchSources(name) & APP) != 0;
        var jdk = jdk(name);
        if (jdk != null && !(every && launcher)) return new Found(Where.JDK, List.of(), jdk);
        return Found.of(launcher ? Where.UNKNOWN : Where.NOWHERE);
    }

    /**
     * The answer to {@code owner#name desc} of {@code args}, made by a class of {@code caller}.
     * {@code name} is one of the resource methods of {@code ClassLoader} and {@code Class} other
     * than {@code resources}. In a plugin {@code window}, {@link #UNANSWERED} stands for a request
     * that would be counted.
     */
    static Object answer(ModClassLoader caller, String owner, String name, String desc, Object[] args,
            boolean window) {
        String asked = (String) args[args.length - 1];
        boolean system = name.startsWith("getSystemResource");
        boolean stream = name.endsWith("AsStream");
        boolean every = name.endsWith("Resources");
        ModClassLoader mod = caller;
        String path = asked;
        Class<?> type = null;
        if (!system && args[0] instanceof Class<?> c) {
            type = c;
            var element = DecafNames.element(c);
            // A class of a named module asks that module: the same JDK answers the same.
            if (element.getModule().isNamed()) {
                return stream ? c.getResourceAsStream(asked) : c.getResource(asked);
            }
            if (element.getClassLoader() instanceof ModClassLoader own && own.fabricSources() != null) {
                mod = own;
            } else if (launcherClass(element.getName())) {
                return counted(window, owner, name, desc, "a resource of " + element.getName() + "'s own loader");
            }
            Objects.requireNonNull(asked);
            path = resolved(element, asked);
        } else if (!system) {
            // Knot's loader is the mods'. Any other loader here is none that Fabric has.
            if (!(args[0] instanceof ModClassLoader own) || own.fabricSources() == null)
                return counted(window, owner, name, desc, "a resource of another class loader");
            mod = own;
        }
        Objects.requireNonNull(path);

        Found found = system ? system(mod, path, every) : every ? all(mod, path) : first(mod, path);
        // A class that asks for its own file: it is loaded, so some jar has it.
        if (type != null && found.where() == Where.NOWHERE
                && path.equals(type.getName().replace('.', '/') + ".class")) {
            return counted(window, owner, name, desc, "no exact Fabric class resource for " + type.getName());
        }
        if (window && (found.where() == Where.THERE || found.where() == Where.UNKNOWN)) return UNANSWERED;
        if (every) return all(mod, owner, name, desc, path, found);
        return switch (found.where()) {
            case NOWHERE -> null;
            case MODS -> stream ? modStream(mod, type, asked, path, found.mods()) : mod.fabricSources().resource(mod, path);
            case JDK -> stream ? ClassLoader.getSystemResourceAsStream(path) : found.jdk();
            // A URL has no placeholder, so a counted one refuses at the call.
            case THERE -> Boundary.countedInert(owner, name, desc, stream ? InputStream.class : URL.class);
            case UNKNOWN -> counted(window, owner, name, desc, "what the reference launch has at " + path);
        };
    }

    private static Object all(ModClassLoader mod, String owner, String name, String desc, String path, Found found) {
        return switch (found.where()) {
            case NOWHERE -> Collections.emptyEnumeration();
            case MODS -> Collections.enumeration(mod.fabricSources().resources(mod, path));
            case JDK -> Collections.enumeration(List.of(found.jdk()));
            // The JDK never answers null here, so a placeholder says nothing untrue until used.
            case THERE, UNKNOWN -> Boundary.countedInert(owner, name, desc, Enumeration.class);
        };
    }

    /**
     * Knot's stream over a mod's entry. A file that is not a class keeps the host's copy, which the
     * audited library readers know. Every other one, a class file or a directory, is the JDK's own
     * stream over the jar, as Knot opens it.
     */
    private static InputStream modStream(ModClassLoader mod, Class<?> type, String asked, String path, List<URL> mods) {
        if (!path.endsWith(".class")) {
            InputStream host = Models.hostStream(mod, type, asked, path);
            if (host != null) return host;
        }
        URL selected = mod.fabricSources().first(mod, path);
        try {
            return selected.openStream();
        } catch (IOException e) {
            throw decaf.rt.Bridge.refuse("unreadable Fabric resource " + path);
        }
    }

    private static boolean launcherClass(String name) {
        return name.startsWith("net.fabricmc.loader.") || name.startsWith("net.fabricmc.api.")
                || name.startsWith("org.objectweb.asm.") || name.startsWith("org.spongepowered.")
                || name.startsWith("decaf.");
    }

    /** {@code Class.resolveName}: strips one leading slash or prefixes the package. */
    private static String resolved(Class<?> element, String name) {
        if (name.startsWith("/")) return name.substring(1);
        String base = element.getPackageName();
        return base.isEmpty() ? name : base.replace('.', '/') + "/" + name;
    }

    /** Counts and refuses the call, or leaves it to the caller inside a plugin window. */
    private static Object counted(boolean window, String owner, String name, String desc, String what) {
        if (window) return UNANSWERED;
        Boundary.countInert(owner, name, desc);
        throw Refused.alreadyCounted("counted class loader resource " + owner + "#" + name + desc + ": " + what);
    }
}
