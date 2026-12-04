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
 * Decaf's Mixin host service, modelled on Fabric Loader 0.19.3's {@code MixinServiceKnot}
 * so Mixin sees the environment it sees on real Fabric: initial phase PREINIT, Java 8 to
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

    @Override public String getName() { return "Decaf/HotSpot"; }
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

    @Override
    public InputStream getResourceAsStream(String name) {
        byte[] filtered = configs.get(name);
        if (filtered != null) return new ByteArrayInputStream(filtered);
        URL url = loader.getResource(name);
        if (url == null) return null;
        try {
            return open(url);
        } catch (IOException e) {
            return null;
        }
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
        return loader.loadClass(name);
    }

    @Override
    public Class<?> findClass(String name, boolean initialize) throws ClassNotFoundException {
        return Class.forName(name, initialize, loader);
    }

    @Override
    public Class<?> findAgentClass(String name, boolean initialize) throws ClassNotFoundException {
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
        URL url = loader.getResource(name.replace('.', '/') + ".class");
        if (url == null) throw new ClassNotFoundException(name.replace('/', '.'));
        try (InputStream in = open(url)) {
            return in.readAllBytes();
        }
    }

    static InputStream open(URL url) throws IOException {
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
