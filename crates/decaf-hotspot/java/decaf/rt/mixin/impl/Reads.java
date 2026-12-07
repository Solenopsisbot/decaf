package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;

/**
 * What the weaver reads from the mod loader, with no Mixin type in sight.
 *
 * <p>{@link Service} (Mixin's host service) and {@link Configs} (which reads each mod's config
 * documents and mixin classes) both need the mod loader's bytes. They used to read them
 * through {@code Service}'s statics, which loads {@code Service} and so every Mixin interface
 * it implements. Keeping them here lets {@link Opener} read and classify every config, and
 * {@link DeferredWeaver} answer for a pack that weaves nothing, without loading Mixin at all
 * (docs/hotspot/mixin.md, "Skipping the bootstrap").
 *
 * <p>All state is static and set once by {@link Opener#open}: Mixin is a JVM-wide singleton,
 * so one weaver serves one mod set per JVM.
 */
final class Reads {
    static volatile URLClassLoader loader;
    static volatile Weaving.Owners owners;
    static volatile String side;

    private Reads() {}

    /**
     * H7 adversarial round: Decaf's runtime shares the parent class path with Mixin, but a mod
     * reaching it through Mixin's service (a resource read, a class load) is refused, as H6
     * refuses a mod's direct use of {@code decaf.rt}.
     *
     * <p>Round 2: the check reads the name the way a class path does, so
     * {@code getClassNode("java/../decaf/rt/Bridge")}, {@code "./decaf/..."}, {@code "/decaf/..."}
     * and backslashes no longer slip past it. A directory entry on the class path resolves
     * {@code ..} through the file system.
     */
    static void refuseDecaf(String name, String what) {
        String path = normalized(name).replace('.', '/');
        if (path.equals("decaf") || path.startsWith("decaf/")) {
            throw decaf.rt.Bridge.refuse("Mixin service " + what + " " + name);
        }
    }

    /** {@code name} with backslashes as slashes and its empty, {@code .} and {@code ..} segments resolved. */
    static String normalized(String name) {
        java.util.ArrayDeque<String> segments = new java.util.ArrayDeque<>();
        for (String segment : name.replace('\\', '/').split("/")) {
            if (segment.isEmpty() || segment.equals(".")) continue;
            if (segment.equals("..")) segments.pollLast();
            else segments.addLast(segment);
        }
        return String.join("/", segments) + (name.endsWith("/") ? "/" : "");
    }

    /** The bytes the mod loader would define for {@code name} (dotted or internal), before weaving. */
    static byte[] classBytes(String name) throws ClassNotFoundException, IOException {
        // H7 adversarial round: Mixin never reads Decaf's runtime classes for a mod.
        refuseDecaf(name, "class bytes");
        URL url = loader.getResource(name.replace('.', '/') + ".class");
        if (url == null) throw new ClassNotFoundException(name.replace('/', '.'));
        try (InputStream in = open(url)) {
            return in.readAllBytes();
        }
    }

    static InputStream open(URL url) throws IOException {
        if (loader instanceof decaf.rt.ModClassLoader mod) return mod.openResource(url);
        var connection = url.openConnection();
        connection.setUseCaches(false);
        return connection.getInputStream();
    }
}
