package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.launch.platform.container.ContainerHandleVirtual;
import org.spongepowered.asm.launch.platform.container.IContainerHandle;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.service.IAdviceProvider;

/**
 * The state and the work of Decaf's Mixin host service. The service Mixin instantiates
 * ({@code mixin.service}) and mods reach through {@code MixinService.getService()} is
 * {@link net.fabricmc.loader.impl.launch.knot.MixinServiceKnot}, under the name and shape of
 * Fabric Loader 0.20.1's (realpack-r20); it delegates here, so that class declares exactly the
 * real one's members. Modelled on Knot's service so Mixin sees the environment it sees on real
 * Fabric: initial phase PREINIT, Java 8 to Java 25 compatibility, the default platform agent,
 * one re-entrance level, no other class transformers and no audit trail.
 *
 * <p>Differences, all deliberate:
 * <ul>
 *   <li>Class bytes come from the mod loader's resources ({@link Weaving.Owners} decides
 *       which loader defines a class), so Mixin reads exactly the bytes the JVM would load.
 *       There is no pre-Mixin transformer chain on HotSpot (no access widener on mod classes).</li>
 *   <li>Config resources are the filtered documents {@link Configs} prepared: Mixin only
 *       sees mixins whose targets the mod loader defines. A config's other resources (its
 *       refmap) are read from the loader, as Knot reads them.</li>
 *   <li>The primary container is virtual: Decaf has no loader jar on disk to scan.</li>
 * </ul>
 *
 * <p>All state is static and set by {@link MixinWeaver#open} before {@code MixinBootstrap.init()} runs.
 */
public final class Service {
    static volatile URLClassLoader loader;
    static volatile Weaving.Owners owners;
    /** The {@code EnvType}'s name, which Knot's {@code getSideName} answers. */
    public static volatile String side;
    /** Filtered config documents by resource path. */
    static final Map<String, byte[]> configs = new ConcurrentHashMap<>();
    /** The transformer Mixin offered the service ({@code MixinServiceKnot#offer}). */
    public static volatile IMixinTransformer transformer;
    /**
     * I1 (docs/hotspot/island.md): the game-class island's names and their tweaked jar bytes,
     * read in place of the shim's bytes so Mixin's class metadata is the real class's. Null
     * outside island mode.
     */
    static volatile java.util.function.Predicate<String> island;
    static volatile java.util.function.Function<String, byte[]> islandBytes;

    private Service() {}

    /** Knot names the loader version a mod needs; Decaf names the compatibility level. */
    public static IAdviceProvider adviceProvider() {
        return (level, feature) -> "The mod's fabricloader dependency selects Mixin compatibility "
                + level + " or lower (docs/hotspot/mixin.md)";
    }

    public static IContainerHandle primaryContainer() {
        return new ContainerHandleVirtual("decaf");
    }

    /** Review r19 B2: Decaf's model of Fabric's {@code MixinLogger}. */
    public static ILogger logger(String name) {
        return Log.get(name);
    }

    public static boolean isClassLoaded(String name) {
        return owners.isLoaded(name);
    }

    /**
     * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): a config document,
     * else a resource of the mods' own jars (a refmap), else what Decaf's host answers for the
     * name, which is what a mod's own {@code getResourceAsStream} gets (H6's model): game
     * assets and data. Never the parent class path, which holds Decaf's runtime; a class file
     * is read as {@link #classBytes} reads it, and Decaf's own names are refused.
     */
    public static InputStream getResourceAsStream(String name) {
        String path = name.startsWith("/") ? name.substring(1) : name;
        refuseDecaf(path, "getResourceAsStream");
        byte[] filtered = configs.get(path);
        if (filtered != null) return new ByteArrayInputStream(filtered);
        try {
            if (path.endsWith(".class")) return new ByteArrayInputStream(classBytes(path.substring(0, path.length() - 6)));
            URL url = loader.findResource(path);
            if (url != null) return open(url);
        } catch (ClassNotFoundException | IOException e) {
            return null;
        }
        byte[] host = decaf.rt.sandbox.Boundary.hostResource(path);
        return host == null ? null : new ByteArrayInputStream(host);
    }

    /**
     * H7 adversarial round: Decaf's runtime shares the parent class path with Mixin, but a mod
     * reaching it through Mixin's service (a resource read, a class load) is refused, as H6
     * refuses a mod's direct use of {@code decaf.rt}.
     *
     * <p>The check is {@link decaf.rt.sandbox.DecafNames#isDecafName} (round 2: read as a class
     * path reads it).
     */
    static boolean isDecafName(String name) {
        return decaf.rt.sandbox.DecafNames.isDecafName(name);
    }

    public static void refuseDecaf(String name, String what) {
        if (isDecafName(name)) {
            throw decaf.rt.Bridge.refuse("Mixin service " + what + " " + name);
        }
    }

    /** {@link decaf.rt.sandbox.DecafNames#normalized}. */
    static String normalized(String name) {
        return decaf.rt.sandbox.DecafNames.normalized(name);
    }

    /**
     * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): every name Mixin
     * loads here comes from a mod (a config's plugin, injection points and dynamic selectors,
     * an {@code @At} class name, an error handler, a token provider), and Mixin's trusted code
     * then instantiates it. Only a class the mod loader defines itself, or one of the weaver's
     * own (Mixin's, MixinExtras'), is loaded: Knot would also find a JDK or library class, but
     * constructing one from trusted code would run it outside the sandbox (a
     * {@code java.util.logging.FileHandler} plugin opens a log file in the host's home
     * directory). Every other name is refused.
     */
    public static Class<?> findClass(String name, boolean initialize) throws ClassNotFoundException {
        refuseDecaf(name, "findClass");
        String binary = name.replace('/', '.');
        // The weaver's own classes are trusted to construct: Fabric's builtin MixinExtras config
        // names its plugin, com.llamalad7.mixinextras.platform.fabric.MixinExtrasConfigPlugin.
        boolean weaver = binary.startsWith("org.spongepowered.") || binary.startsWith("com.llamalad7.mixinextras.");
        if (!weaver && owners.owner(binary) != Weaving.MOD) {
            if (owners.owner(binary) == Weaving.ABSENT) throw new ClassNotFoundException(binary);
            throw decaf.rt.Bridge.refuse("Mixin service findClass " + binary
                    + ": a class outside the mods, which Mixin would construct as trusted code");
        }
        // Stage 1 (M12'): the plugin mod origin is pushed BEFORE Class.forName so a superclass
        // <clinit> (e.g. AbstractDhMixinPlugin.<clinit>) inherits the declaring mod's attribution.
        return decaf.rt.sandbox.ModThreads.loadPluginClass(binary, initialize, loader);
    }

    /** Mixin's own platform agents and profiler; Decaf's classes are refused (H7 adversarial round). */
    public static Class<?> findAgentClass(String name, boolean initialize) throws ClassNotFoundException {
        refuseDecaf(name, "findAgentClass");
        return Class.forName(name, initialize, Service.class.getClassLoader());
    }

    /** The class node of {@link #classBytes}, read with {@code readerFlags}. */
    public static ClassNode classNode(String name, int readerFlags) throws ClassNotFoundException, IOException {
        var node = new ClassNode();
        new ClassReader(classBytes(name)).accept(node, readerFlags);
        return node;
    }

    /** The bytes the mod loader would define for {@code name} (dotted or internal), before weaving. */
    public static byte[] classBytes(String name) throws ClassNotFoundException, IOException {
        // H7 adversarial round: Mixin never reads Decaf's runtime classes for a mod.
        refuseDecaf(name, "class bytes");
        if (decaf.rt.sandbox.DecafNames.unsupportedMixinBytes(name)) {
            throw decaf.rt.Bridge.refuse("Mixin service class bytes " + name);
        }
        var islandNames = island;
        if (islandNames != null && islandNames.test(name.replace('/', '.'))) {
            byte[] bytes = islandBytes.apply(name.replace('/', '.'));
            if (bytes != null) return bytes;
        }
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
