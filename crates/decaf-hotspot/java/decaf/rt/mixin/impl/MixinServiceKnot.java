// Realpack-r20: this source lives with the rest of the Mixin service (decaf/rt/mixin/impl/), not
// under net/fabricmc/, so every compile that leaves out Mixin's half of the runtime (the sandbox
// harnesses skip `/mixin/impl/`) leaves it out too. javac places the class by its package.
package net.fabricmc.loader.impl.launch.knot;

import decaf.rt.mixin.impl.Service;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.util.Collection;
import java.util.Collections;

import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.launch.platform.container.IContainerHandle;
import org.spongepowered.asm.logging.ILogger;
import org.spongepowered.asm.mixin.MixinEnvironment;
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
 * Decaf's Mixin host service, under the name and shape of Fabric Loader 0.20.1's own
 * ({@code net.fabricmc.loader.impl.launch.knot.MixinServiceKnot}, which
 * {@code MixinService.getService()} answers on Knot). Realpack-r20: a mod's config plugin that
 * looks at the service's class (Ksyxis' {@code KPlugin}:
 * {@code getService().getBytecodeProvider().getClass().getName()}) or switches on its name
 * (Controlify's {@code CompatMixinPlugin}: {@code getName()}, then
 * {@code getClassProvider().findClass(...)}) sees what it sees on real Fabric.
 *
 * <p>The shape is the real class's, checked against {@code javap -p -v} of the 0.20.1 jar
 * (docs/hotspot/mixin.md, "The service's class"): {@code public} and not {@code final}
 * ({@code ACC_PUBLIC | ACC_SUPER}); superclass {@code Object}; the interfaces in the real
 * order ({@code IClassBytecodeProvider, IClassProvider, IClassTracker, IMixinService,
 * ITransformerProvider}); the fields {@code static IMixinTransformer transformer} and
 * {@code private final ReEntranceLock lock}; one public no-argument constructor; the same 39
 * public instance methods and the package-private {@code static getTransformer()}, and nothing
 * else. So no lambda, no inner class and no helper here: Decaf's work is done by the static
 * helpers of {@link Service} (a {@code decaf.rt} class mods cannot reach). What reflection
 * would still see differently (the declared-member arrays, whose order is the JVM's, the
 * real class's anonymous {@code MixinServiceKnot$1}, the class loader, protection domain,
 * package and module) is counted at the boundary when the receiver is this class
 * ({@code Policy.SERVICE_CLASS_EXACT}).
 *
 * <p>Each member is the real one's answer where Decaf can give it exactly, which is the
 * answer the boundary lets through to mods (LibraryPolicy, "IMixinService"); the rest keep
 * Decaf's documented differences for Mixin itself and are counted for mods.
 */
public class MixinServiceKnot implements IClassBytecodeProvider, IClassProvider, IClassTracker, IMixinService,
        ITransformerProvider {
    /** As Knot: the transformer Mixin offers ({@link #offer}). Decaf's weaver reads {@link Service#transformer}. */
    static IMixinTransformer transformer;

    private final ReEntranceLock lock = new ReEntranceLock(1);

    public MixinServiceKnot() {}

    // --- Fabric's own (not an interface member) ---

    /**
     * Knot: {@code getLauncher().getClassByteArray(name, true)}. Decaf reads the mod loader's
     * bytes ({@link Service#classBytes}); there is no pre-Mixin transformer chain on HotSpot.
     * Counted for mods (a direct call on this class, Policy).
     */
    public byte[] getClassBytes(String name, String transformedName) throws IOException {
        try {
            return Service.classBytes(name);
        } catch (ClassNotFoundException e) {
            return null;
        }
    }

    /** Knot: the bytes, else {@code ClassNotFoundException(name)}. Counted for mods. */
    public byte[] getClassBytes(String name, boolean runTransformers) throws ClassNotFoundException, IOException {
        return Service.classBytes(name);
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
        return Service.classNode(name, readerFlags);
    }

    // --- IClassProvider ---

    /** Knot's is not annotated {@code @Deprecated} (only the interface's is), so neither is this. */
    @Override
    @SuppressWarnings("deprecation")
    public URL[] getClassPath() {
        return new URL[0];
    }

    /**
     * Mixin's own calls (trusted code): {@link Service#findClass}, which loads only the mods'
     * and the weaver's classes (H7). A mod's call is answered by the boundary's model instead
     * ({@code Models.mixinFindClass}), Knot's {@code getTargetClassLoader().loadClass(name)}.
     */
    @Override
    public Class<?> findClass(String name) throws ClassNotFoundException {
        return Service.findClass(name, false);
    }

    @Override
    public Class<?> findClass(String name, boolean initialize) throws ClassNotFoundException {
        return Service.findClass(name, initialize);
    }

    @Override
    public Class<?> findAgentClass(String name, boolean initialize) throws ClassNotFoundException {
        return Service.findAgentClass(name, initialize);
    }

    // --- IMixinService ---

    /** Knot: {@code launcher instanceof Knot ? "Knot/Fabric" : "Launchwrapper/Fabric"}; Decaf stands in for Knot. */
    @Override
    public String getName() {
        return "Knot/Fabric";
    }

    @Override
    public boolean isValid() {
        return true;
    }

    @Override
    public void prepare() {}

    @Override
    public MixinEnvironment.Phase getInitialPhase() {
        return MixinEnvironment.Phase.PREINIT;
    }

    @Override
    public void offer(IMixinInternal internal) {
        if (internal instanceof IMixinTransformerFactory) {
            transformer = ((IMixinTransformerFactory) internal).createTransformer();
            Service.transformer = transformer;
        }
    }

    @Override
    public void init() {}

    @Override
    public void beginPhase() {}

    @Override
    public void checkEnv(Object bootSource) {}

    @Override
    public ReEntranceLock getReEntranceLock() {
        return lock;
    }

    @Override
    public IClassProvider getClassProvider() {
        return this;
    }

    @Override
    public IClassBytecodeProvider getBytecodeProvider() {
        return this;
    }

    @Override
    public ITransformerProvider getTransformerProvider() {
        return this;
    }

    @Override
    public IClassTracker getClassTracker() {
        return this;
    }

    @Override
    public IMixinAuditTrail getAuditTrail() {
        return null;
    }

    @Override
    public IFeatureValidator getFeatureValidator() {
        return IFeatureValidator.ALLOW_ALL;
    }

    /** Knot: an anonymous {@code MixinServiceKnot$1} naming the loader version; Decaf's names the level. Counted for mods. */
    @Override
    public IAdviceProvider getAdviceProvider() {
        return Service.adviceProvider();
    }

    @Override
    public Collection<String> getPlatformAgents() {
        return Collections.singletonList("org.spongepowered.asm.launch.platform.MixinPlatformAgentDefault");
    }

    /** Knot: a {@code ContainerHandleURI} of the loader's jar; Decaf has none on disk (virtual). Counted for mods. */
    @Override
    public IContainerHandle getPrimaryContainer() {
        return Service.primaryContainer();
    }

    @Override
    public Collection<IContainerHandle> getMixinContainers() {
        return Collections.emptyList();
    }

    @Override
    public InputStream getResourceAsStream(String name) {
        return Service.getResourceAsStream(name);
    }

    // --- IClassTracker ---

    @Override
    public void registerInvalidClass(String name) {}

    @Override
    public boolean isClassLoaded(String name) {
        return Service.isClassLoaded(name);
    }

    @Override
    public String getClassRestrictions(String name) {
        return "";
    }

    // --- ITransformerProvider ---

    @Override
    public Collection<ITransformer> getTransformers() {
        return Collections.emptyList();
    }

    @Override
    public Collection<ITransformer> getDelegatedTransformers() {
        return Collections.emptyList();
    }

    @Override
    public void addTransformerExclusion(String name) {}

    // --- IMixinService (cont.) ---

    @Override
    public String getSideName() {
        return Service.side;
    }

    @Override
    public MixinEnvironment.CompatibilityLevel getMinCompatibilityLevel() {
        return MixinEnvironment.CompatibilityLevel.JAVA_8;
    }

    @Override
    public MixinEnvironment.CompatibilityLevel getMaxCompatibilityLevel() {
        return MixinEnvironment.CompatibilityLevel.JAVA_25;
    }

    /** Knot: {@code MixinLogger.get(name)}; Decaf's {@code Log} is that class's model (review r19 B2). */
    @Override
    public ILogger getLogger(String name) {
        return Service.logger(name);
    }

    static IMixinTransformer getTransformer() {
        return transformer;
    }
}
