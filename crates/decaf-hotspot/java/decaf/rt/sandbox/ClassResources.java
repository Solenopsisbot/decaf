package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import decaf.rt.Refused;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.util.Locale;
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
 * jars (the loader, ASM, Mixin). The mods are every selected one, nested ones too, in the order
 * of their ids ({@code fabric.debug.loadLate} moves some to the end), and Loader's own nested
 * MixinExtras is one of them. Decaf has the other mods' jars and the same JDK. It does not have
 * the rest, so it keeps their names ({@code loader/launch_classpath.rs}), never their bytes.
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
    private static final int EARLY = 1, LATE = 2, APP = 4, CLIENT = 8, GAME = 16, GAME_AREA = 32,
            LOADER_MOD = 64;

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

    private record Found(Where where, List<URL> mods, List<URL> jdk) {
        static Found of(Where where) {
            return new Found(where, List.of(), List.of());
        }
    }

    /**
     * {@code java} reads {@code JDK_JAVA_OPTIONS} and an embedded JVM does not, so a module option
     * there would have the real launch resolve other modules than this JVM. Every other option of
     * the launch is this JVM's too, and without one both resolve the same set.
     */
    private static final boolean MODULES_UNPROVEN = moduleOptions(System.getenv("JDK_JAVA_OPTIONS"));

    static boolean moduleOptions(String options) {
        if (options == null) return false;
        String lower = options.toLowerCase(Locale.ROOT);
        return lower.contains("module") || lower.contains("@") || (" " + lower).contains(" -p");
    }

    /**
     * What the JDK's modules answer for {@code name}, in the application class loader's order, or
     * null when it cannot be told. The JDK itself is asked: it looks in the module of the name's
     * package, under that module's encapsulation rules, and for a name outside every package in
     * each module. What it finds on this JVM's class path is Decaf's, not the launch's.
     */
    private static List<URL> jdk(String name) {
        if (MODULES_UNPROVEN) return null;
        try {
            var found = ClassLoader.getSystemClassLoader().getResources(name);
            if (!found.hasMoreElements()) return List.of();
            var out = new ArrayList<URL>();
            for (URL url : Collections.list(found)) if (url.getProtocol().equals("jrt")) out.add(url);
            return out;
        } catch (IOException e) {
            return null;
        }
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
        // On a launch of neither side a mod's own entry is still served, unless a jar of the
        // indexed launches may be before it.
        int bits = Boundary.launchSources(name);
        if ((bits & EARLY) != 0) return Found.of(Where.UNKNOWN);
        boolean nested = (bits & LOADER_MOD) != 0;
        var mods = mods(mod, name);
        if (!mods.isEmpty()) {
            var sources = mod.fabricSources();
            // MixinExtras's copy comes first, or which jar's copy does is not known.
            if (nested && !sources.beforeLoaderMod(mods) || mods.size() > 1 && sources.linked())
                return Found.of(Where.THERE);
            return new Found(Where.MODS, mods, List.of());
        }
        if (nested) return Found.of(Where.THERE);
        // Another game, or another loader: what else its class path holds is not known.
        if (!server && !client) return Found.of(Where.UNKNOWN);
        if (server && (bits & GAME) != 0) return Found.of(Where.THERE);
        if (server && (bits & LATE) != 0 || client && (bits & (LATE | CLIENT | GAME_AREA)) != 0)
            return Found.of(Where.UNKNOWN);
        var jdk = jdk(name);
        if (jdk == null) return Found.of(Where.UNKNOWN);
        if (!jdk.isEmpty()) return new Found(Where.JDK, List.of(), jdk);
        if ((bits & APP) != 0) return Found.of(Where.UNKNOWN);
        return Found.of(Where.NOWHERE);
    }

    /** What Knot's {@code getResources} lists: its own class path's copies, or else the parent's. */
    private static Found all(ModClassLoader mod, String name) {
        var side = mod.referenceSide();
        boolean server = side == ModClassLoader.ReferenceSide.SERVER;
        boolean client = side == ModClassLoader.ReferenceSide.CLIENT;
        int bits = Boundary.launchSources(name);
        // The jars Knot lists from that Decaf lacks. Of neither side, those of both.
        int lacked = EARLY | LATE | LOADER_MOD
                | (server ? GAME : client ? CLIENT | GAME_AREA : GAME | CLIENT | GAME_AREA);
        if ((bits & lacked) != 0) return Found.of(Where.UNKNOWN);
        var mods = mods(mod, name);
        if (!mods.isEmpty()) {
            if (mods.size() > 1 && mod.fabricSources().linked()) return Found.of(Where.UNKNOWN);
            return new Found(Where.MODS, mods, List.of());
        }
        if (!server && !client || (bits & APP) != 0) return Found.of(Where.UNKNOWN);
        var jdk = jdk(name);
        if (jdk == null) return Found.of(Where.UNKNOWN);
        return jdk.isEmpty() ? Found.of(Where.NOWHERE) : new Found(Where.JDK, List.of(), jdk);
    }

    /** What the application class loader finds: the JDK and the launcher's jars, never a mod. */
    private static Found system(ModClassLoader mod, String name, boolean every) {
        boolean indexed = mod.referenceSide() != ModClassLoader.ReferenceSide.UNKNOWN;
        boolean launcher = !indexed || (Boundary.launchSources(name) & APP) != 0;
        var jdk = jdk(name);
        if (jdk == null) return Found.of(Where.UNKNOWN);
        if (!jdk.isEmpty() && !(every && launcher)) return new Found(Where.JDK, List.of(), jdk);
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
            if (asked == null) {
                // `Class.resolveName` is the first to read the name: the JDK's own exception,
                // with the message this launch's flags give it.
                if (stream) c.getResourceAsStream(asked);
                else c.getResource(asked);
            }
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
            case MODS -> stream ? modStream(mod, type, asked, path) : mod.fabricSources().resource(mod, path);
            case JDK -> stream ? ClassLoader.getSystemResourceAsStream(path) : found.jdk().get(0);
            // A URL has no placeholder, so a counted one refuses at the call.
            case THERE -> Boundary.countedInert(owner, name, desc, stream ? InputStream.class : URL.class);
            case UNKNOWN -> counted(window, owner, name, desc, "what the reference launch has at " + path);
        };
    }

    private static Object all(ModClassLoader mod, String owner, String name, String desc, String path, Found found) {
        return switch (found.where()) {
            case NOWHERE -> Collections.emptyEnumeration();
            case MODS -> Collections.enumeration(mod.fabricSources().resources(mod, path));
            case JDK -> Collections.enumeration(found.jdk());
            // The JDK never answers null here, so a placeholder says nothing untrue until used.
            case THERE, UNKNOWN -> Boundary.countedInert(owner, name, desc, Enumeration.class);
        };
    }

    /**
     * Knot's stream over a mod's entry: the JDK's own jar stream, as Knot opens it, so every member
     * behaves as there. A file that is not a class is read through the host first, which refuses a
     * jar changed on disk since resolve, and its stream is one the audited library readers and
     * {@code Files.copy} know ({@link Models#modEntry}).
     */
    private static InputStream modStream(ModClassLoader mod, Class<?> type, String asked, String path) {
        URL selected = mod.fabricSources().first(mod, path);
        boolean file = !path.endsWith(".class");
        if (file) Models.hostStream(mod, type, asked, path);
        try {
            InputStream stream = selected.openStream();
            if (file) Models.modEntry(stream, selected, mod, type, asked);
            return stream;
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
