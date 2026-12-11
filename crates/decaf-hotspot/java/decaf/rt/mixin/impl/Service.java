package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.launch.platform.container.ContainerHandleVirtual;
import org.spongepowered.asm.launch.platform.container.IContainerHandle;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.mixin.MixinEnvironment.CompatibilityLevel;
import org.spongepowered.asm.mixin.MixinEnvironment.Phase;
import org.spongepowered.asm.mixin.transformer.IMixinTransformer;
import org.spongepowered.asm.mixin.transformer.IMixinTransformerFactory;
import org.spongepowered.asm.service.IAdviceProvider;
import org.spongepowered.asm.service.IClassBytecodeProvider;
import org.spongepowered.asm.service.IClassProvider;
import org.spongepowered.asm.service.IClassTracker;
import org.spongepowered.asm.service.IFeatureValidator;
import org.spongepowered.asm.service.IMixinAuditTrail;
import org.spongepowered.asm.service.IMixinInternal;
import org.spongepowered.asm.service.IMixinService;
import org.spongepowered.asm.service.ITransformer;
import org.spongepowered.asm.service.ITransformerProvider;
import org.spongepowered.asm.util.ReEntranceLock;

/**
 * Decaf's Mixin host service, modelled on Fabric Loader 0.20.1's {@code MixinServiceKnot}
 * (the same bytecode as 0.19.3's) so Mixin sees the environment it sees on real Fabric: initial phase PREINIT, Java 8 to
 * Java 25 compatibility, the default platform agent, one re-entrance level, no other class
 * transformers and no audit trail.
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
 * <p>Mixin instantiates this class reflectively ({@code mixin.service}); all state is static
 * and set by {@link MixinWeaver#open} before {@code MixinBootstrap.init()} runs.
 */
public final class Service implements IMixinService, IClassProvider, IClassBytecodeProvider, IClassTracker,
        ITransformerProvider {
    static volatile URLClassLoader loader;
    static volatile Weaving.Owners owners;
    static volatile String side;
    /** Filtered config documents by resource path. */
    static final Map<String, byte[]> configs = new ConcurrentHashMap<>();
    static volatile IMixinTransformer transformer;

    private final ReEntranceLock lock = new ReEntranceLock(1);

    public Service() {}

    // --- IMixinService ---

    // Review r19 B2: what a mod can read of the service matches Fabric Loader 0.20.1's
    // `MixinServiceKnot`, which `MixinService.getService()` answers on Knot: `getName` is
    // `launcher instanceof Knot ? "Knot/Fabric" : "Launchwrapper/Fabric"` (Decaf stands in for
    // Knot), `isValid` is `true`, `getSideName` is the `EnvType`'s name ("SERVER"/"CLIENT"),
    // `getBytecodeProvider` is the service itself, and `toString` is Object's. `getClass` is
    // counted (`FileStreams.jdkClass`).
    @Override public String getName() { return "Knot/Fabric"; }
    @Override public String toString() {
        return "net.fabricmc.loader.impl.launch.knot.MixinServiceKnot@" + Integer.toHexString(hashCode());
    }
    @Override public boolean isValid() { return loader != null; }
    @Override public void prepare() {}
    @Override public Phase getInitialPhase() { return Phase.PREINIT; }

    @Override
    public void offer(IMixinInternal internal) {
        if (internal instanceof IMixinTransformerFactory factory) transformer = factory.createTransformer();
    }

    @Override public void init() {}
    @Override public void beginPhase() {}
    @Override public void checkEnv(Object bootSource) {}
    @Override public ReEntranceLock getReEntranceLock() { return lock; }
    @Override public IClassProvider getClassProvider() { return this; }
    @Override public IClassBytecodeProvider getBytecodeProvider() { return this; }
    @Override public ITransformerProvider getTransformerProvider() { return this; }
    @Override public IClassTracker getClassTracker() { return this; }
    @Override public IMixinAuditTrail getAuditTrail() { return null; }
    @Override public IFeatureValidator getFeatureValidator() { return IFeatureValidator.ALLOW_ALL; }

    /** Knot names the loader version a mod needs; Decaf names the compatibility level. */
    @Override
    public IAdviceProvider getAdviceProvider() {
        return (level, feature) -> "The mod's fabricloader dependency selects Mixin compatibility "
                + level + " or lower (docs/hotspot/mixin.md)";
    }

    @Override
    public Collection<String> getPlatformAgents() {
        return List.of("org.spongepowered.asm.launch.platform.MixinPlatformAgentDefault");
    }

    @Override public IContainerHandle getPrimaryContainer() { return new ContainerHandleVirtual("decaf"); }
    @Override public Collection<IContainerHandle> getMixinContainers() { return List.of(); }

    /**
     * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): a config document,
     * else a resource of the mods' own jars (a refmap), else what Decaf's host answers for the
     * name, which is what a mod's own {@code getResourceAsStream} gets (H6's model): game
     * assets and data. Never the parent class path, which holds Decaf's runtime; a class file
     * is read as {@link #classBytes} reads it, and Decaf's own names are refused.
     */
    @Override
    public InputStream getResourceAsStream(String name) {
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
     * <p>Round 2: the check reads the name the way a class path does, so
     * {@code getClassNode("java/../decaf/rt/Bridge")}, {@code "./decaf/..."}, {@code "/decaf/..."}
     * and backslashes no longer slip past it. A directory entry on the class path resolves
     * {@code ..} through the file system.
     */
    static boolean isDecafName(String name) {
        // Fast path for normal class/resource names without path traversal or backslashes.
        if (!name.isEmpty() && name.charAt(0) != '/' && name.charAt(0) != '.'
                && name.indexOf('\\') < 0 && !name.contains("..") && !name.contains("/./")
                && !name.contains("//")) {
            return name.equals("decaf") || name.startsWith("decaf/") || name.startsWith("decaf.");
        }
        String path = normalized(name).replace('.', '/');
        return path.equals("decaf") || path.startsWith("decaf/");
    }

    static void refuseDecaf(String name, String what) {
        if (isDecafName(name)) {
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

    @Override public String getSideName() { return side; }
    @Override public CompatibilityLevel getMinCompatibilityLevel() { return CompatibilityLevel.JAVA_8; }
    @Override public CompatibilityLevel getMaxCompatibilityLevel() { return CompatibilityLevel.JAVA_25; }

    @Override
    public ILogger getLogger(String name) {
        return Log.get(name);
    }

    // --- IClassProvider ---

    @Override
    @Deprecated
    public URL[] getClassPath() {
        return new URL[0];
    }

    @Override
    public Class<?> findClass(String name) throws ClassNotFoundException {
        return findClass(name, false);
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
    @Override
    public Class<?> findClass(String name, boolean initialize) throws ClassNotFoundException {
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
        return Class.forName(binary, initialize, loader);
    }

    /** Mixin's own platform agents and profiler; Decaf's classes are refused (H7 adversarial round). */
    @Override
    public Class<?> findAgentClass(String name, boolean initialize) throws ClassNotFoundException {
        refuseDecaf(name, "findAgentClass");
        return Class.forName(name, initialize, Service.class.getClassLoader());
    }

    // --- IClassBytecodeProvider ---

    @Override
    public ClassNode getClassNode(String name) throws ClassNotFoundException, IOException {
        return getClassNode(name, true);
    }

    @Override
    public ClassNode getClassNode(String name, boolean runTransformers) throws ClassNotFoundException, IOException {
        return getClassNode(name, runTransformers, 0);
    }

    @Override
    public ClassNode getClassNode(String name, boolean runTransformers, int readerFlags)
            throws ClassNotFoundException, IOException {
        var node = new ClassNode();
        new ClassReader(classBytes(name)).accept(node, readerFlags);
        return node;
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

    // --- IClassTracker ---

    @Override public void registerInvalidClass(String name) {}
    @Override public boolean isClassLoaded(String name) { return owners.isLoaded(name); }
    @Override public String getClassRestrictions(String name) { return ""; }

    // --- ITransformerProvider ---

    @Override public Collection<ITransformer> getTransformers() { return List.of(); }
    @Override public Collection<ITransformer> getDelegatedTransformers() { return List.of(); }
    @Override public void addTransformerExclusion(String name) {}
}
