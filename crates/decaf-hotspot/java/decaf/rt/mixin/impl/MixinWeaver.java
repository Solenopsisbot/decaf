package decaf.rt.mixin.impl;

import decaf.rt.Refused;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.MixinNodes;
import decaf.rt.mixin.Counted;
import decaf.rt.mixin.Weaving;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.URLClassLoader;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicBoolean;

import org.spongepowered.asm.launch.MixinBootstrap;
import org.spongepowered.asm.mixin.FabricUtil;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.Mixins;
import org.spongepowered.asm.mixin.extensibility.IMixinConfig;
import org.spongepowered.asm.mixin.refmap.IReferenceMapper;
import org.spongepowered.asm.mixin.transformer.Config;
import org.spongepowered.asm.mixin.transformer.ext.Extensions;
import org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext;
import org.spongepowered.asm.service.MixinService;

/**
 * The real SpongePowered Mixin, booted the way Fabric Loader 0.20.1 boots it
 * ({@code FabricMixinBootstrap.init}, then {@code FabricLauncherBase.finishMixinBootstrapping}):
 *
 * <ol>
 *   <li>{@code mixin.service} and {@code mixin.bootstrapService} name Decaf's service,
 *       {@code net.fabricmc.loader.impl.launch.knot.MixinServiceKnot} (realpack-r20: Fabric's
 *       name and shape), whose work {@link Service} does;</li>
 *   <li>{@code MixinBootstrap.init()};</li>
 *   <li>{@code Mixins.addConfiguration} for every selected config in mod-id order, the host's
 *       MixinExtras config at its own mod id's place ({@link Configs});</li>
 *   <li>each config decorated with {@code fabric-modId} and {@code fabric-compat}
 *       ({@link FabricUtil}), as Fabric's {@code MixinConfigDecorator} does;</li>
 *   <li>the environment moved to INIT, then DEFAULT;</li>
 *   <li>{@link #start}: one transformation of a class no config names, which makes Mixin select
 *       and prepare every config now, running plugin {@code onLoad}s before the first mod class
 *       loads, as on Fabric.</li>
 * </ol>
 *
 * <p>Mixin is a JVM-wide singleton, so one {@code MixinWeaver} serves one mod set per JVM. A
 * second {@link #open} in the same JVM fails, and {@link Weaving#open} turns that into a
 * recorded launch failure.
 *
 * <p><b>Uncertain classes.</b> Some classes cannot be woven exactly, and every load of one
 * through the mod loader is counted ({@link #loaded}):
 *
 * <ul>
 *   <li>a mod class a mixin left out of the weave also targets ({@link Configs#unwoven});</li>
 *   <li>a game library class a left-out mixin targets, which Knot would weave but the parent
 *       loader defines here ({@link Configs#unwovenParents}); each is also counted once when
 *       selection ends, since the game library may use the class without any mod loading
 *       it;</li>
 *   <li>every class whose weave ran a counted host call: a plugin's {@code preApply} or
 *       {@code postApply}, or a handler Mixin evaluates, answered from a counted placeholder,
 *       so the woven bytes may differ from Fabric's;</li>
 *   <li>when selection itself ran a counted call (a plugin's {@code onLoad} or
 *       {@code shouldApplyMixin}), every target of every mixin Mixin was given: which of them
 *       apply was decided from a placeholder.</li>
 * </ul>
 */
public final class MixinWeaver implements Weaving {
    private static final AtomicBoolean OPENED = new AtomicBoolean();
    private static final ClassFile CLASS_FILE = ClassFile.of();
    /** The class {@link #start} transforms to trigger selection; no config can name it. */
    private static final String PROBE = "decaf.rt.mixin.impl.SelectProbe";

    private final Configs configs;
    private volatile boolean started;
    /**
     * Why selection failed, or null. A plugin's {@code onLoad} can stop it, for example on a
     * refused host answer. Mixin's state is then unknown, so no class is woven or served
     * unwoven after it.
     */
    private volatile String failure;
    private final List<String> counts = new ArrayList<>();
    /** Classes whose every load counts (class docs). */
    private final Set<String> uncertain = ConcurrentHashMap.newKeySet();
    /** Whether selection ran a counted host call (class docs). */
    private volatile boolean selectionCounted;
    /**
     * M1: why a count during selection makes every candidate uncertain (the rule before M1),
     * or null: when every count fell in plugin windows ({@link Decisions#globalTaint}), only
     * the targets of mixins a tainted plugin controls are ({@link #selectionTainted}).
     */
    private volatile String selectionGlobal;
    /** M1: the candidate targets a count during selection made uncertain (all of them when global). */
    private final Set<String> selectionTainted = ConcurrentHashMap.newKeySet();
    /**
     * Every class a tainted plugin's mixins may target, game and library classes included
     * ({@code ?}: one of them could not be read), for {@link #selectionUncertain}.
     */
    private final Set<String> selectionTargets = ConcurrentHashMap.newKeySet();
    /** M1: the tainted plugins ({@link Decisions#tainted}) and why, for the report. */
    private Map<String, String> taintedPlugins = Map.of();
    /** M1: each config plugin's class, and why its decisions are not trusted (null: trusted). */
    private Map<String, String> decisions = Map.of();
    /** B1: whether a non-builtin IExtension + game/parent-target mixin was counted for this launch. */
    private boolean h5aExtensionCounted;
    /** N1: whether {@link #readSelection} saw any selected mixin with a game or parent target. */
    private boolean selectedNonModTarget;
    private int woven, generated, failed;

    /** Count key recorded once when a non-builtin IExtension is active alongside H5a mixins. */
    static final String H5A_EXTENSION_COUNT =
            "org/spongepowered/asm/mixin/transformer/ext/Extensions#preApply"
            + "(Mixin extension may cancel or adjust mixins H5a applies)V";

    /**
     * Mixin's processor. Its {@code configs} and {@code pendingConfigs} lists are Mixin's own
     * registry of the configs it selected: the ones Decaf gave it and any a mod added itself
     * with {@code Mixins.addConfiguration}. ({@code Mixins.getConfigs()} lists only configs
     * Mixin has not consumed yet.)
     */
    private final Object processor;
    private final Field configsField;
    private final Field pendingConfigsField;
    /** How many selected configs {@link #readSelection} last read (see {@link #reselect}). */
    private volatile int selectedRead = -1;
    /**
     * Every class a mixin may target: the listed mixins' targets before any plugin answered,
     * and the selected ones. A selection that ran after a count may have rejected a target
     * from a placeholder, so then all of these are uncertain.
     */
    private final Set<String> candidates = new java.util.LinkedHashSet<>();

    private MixinWeaver(Configs configs, Object processor) throws ReflectiveOperationException {
        this.configs = configs;
        this.processor = processor;
        this.configsField = processor.getClass().getDeclaredField("configs");
        this.configsField.setAccessible(true);
        this.pendingConfigsField = processor.getClass().getDeclaredField("pendingConfigs");
        this.pendingConfigsField.setAccessible(true);
        uncertain.addAll(configs.unwoven);
        uncertain.addAll(configs.unwovenParents);
    }

    /**
     * Realpack-r20: the service has Fabric's name, so the parent class path's first
     * {@code net.fabricmc.loader.impl.launch.knot.MixinServiceKnot} is what Mixin loads. The
     * parity shim jar has a stub of that name whose members are counted (Mixin then finds the
     * service "invalid"). Decaf's runtime classes must come before every shim jar; a class path
     * that puts a shim first fails here, by name, instead of weaving nothing.
     */
    static void requireOwnService() {
        Class<?> knot = net.fabricmc.loader.impl.launch.knot.MixinServiceKnot.class;
        var ours = MixinWeaver.class.getProtectionDomain().getCodeSource();
        var found = knot.getProtectionDomain().getCodeSource();
        if (ours == null || found == null || !ours.getLocation().equals(found.getLocation())) {
            throw new IllegalStateException(knot.getName() + " resolves to "
                    + (found == null ? "an unknown source" : found.getLocation())
                    + ", not Decaf's runtime; put Decaf's runtime classes before every shim jar on the class path");
        }
    }

    /** Called from the pinned TargetClassContext in place of its Extensions.preApply call. */
    public static void preApply(Extensions registry, ITargetClassContext context, java.util.SortedSet<?> mixins) {
        MixinNodes.preApply(mixins, () -> registry.preApply(context));
    }

    /** See {@link Weaving#open}. */
    public static Weaving open(ClassLoader loader, Owners owners, String side, String[] rows) throws Exception {
        return open(loader, owners, side, rows, null, null);
    }

    /**
     * I1: see {@link Weaving#open(ClassLoader, Owners, String, String[], java.util.function.Predicate,
     * java.util.function.Function)}. {@code island} null is the four-argument open.
     */
    public static Weaving open(ClassLoader loader, Owners owners, String side, String[] rows,
            java.util.function.Predicate<String> island, java.util.function.Function<String, byte[]> islandBytes)
            throws Exception {
        if (!OPENED.compareAndSet(false, true))
            throw new IllegalStateException("Mixin is already running for another mod set in this JVM");
        // Fail closed: without the counted-call native, a weave that followed a counted
        // placeholder could not be told apart from an exact one.
        Counted.total();
        var urls = ((URLClassLoader) loader).getURLs();
        Service.loader = (URLClassLoader) loader;
        Service.owners = owners;
        Service.side = side;
        // H7 adversarial round: before anything can load Mixin's exporter (docs/hotspot/mixin.md).
        MixinFiles.install(MixinBootstrap.class.getClassLoader());
        MixinNodes.install(loader, MixinBootstrap.class);
        // M1: before the configs are read (they serve a plugin's left-out mixins only when
        // the edits are in place), and after MixinNodes: defining the edited MixinInfo links
        // it, which loads MixinInfo$State, and MixinNodes must define its own State first.
        Decisions.install(MixinBootstrap.class);
        decaf.rt.sandbox.PluginCalls.install(Decisions.window);
        var configs = new Configs(loader, urls, owners, side);
        if (island != null) {
            if (islandBytes == null) throw new IllegalArgumentException("an island needs its class bytes");
            configs.island = island;
            Service.island = island;
            Service.islandBytes = islandBytes;
        }
        configs.read(rows);
        decaf.rt.GameMixins.install(configs.missing);

        requireOwnService();
        System.setProperty("mixin.service", net.fabricmc.loader.impl.launch.knot.MixinServiceKnot.class.getName());
        System.setProperty("mixin.bootstrapService", ServiceBootstrap.class.getName());
        installPropertyService();
        MixinBootstrap.init();

        Map<String, Configs.Selected> byName = new HashMap<>();
        for (var config : configs.selected) {
            Service.configs.put(config.path(), config.document());
            byName.put(config.path(), config);
            Mixins.addConfiguration(config.path());
        }
        for (Config config : Mixins.getConfigs()) {
            var selected = byName.get(config.getName());
            if (selected == null) continue;
            config.getConfig().decorate(FabricUtil.KEY_MOD_ID, selected.modId());
            config.getConfig().decorate(FabricUtil.KEY_COMPATIBILITY, selected.compat());
        }
        Method gotoPhase = MixinEnvironment.class.getDeclaredMethod("gotoPhase", MixinEnvironment.Phase.class);
        gotoPhase.setAccessible(true);
        gotoPhase.invoke(null, MixinEnvironment.Phase.INIT);
        gotoPhase.invoke(null, MixinEnvironment.Phase.DEFAULT);
        if (Service.transformer == null) throw new IllegalStateException("Mixin offered no transformer");
        MixinWeaver weaver = new MixinWeaver(configs, pinSession(side, rows));
        if (island != null) {
            // I1: before selection, which fixes Mixin's active extensions (Extensions#select).
            weaver.trail = new AppliedTrail();
            ((org.spongepowered.asm.mixin.transformer.ext.Extensions) Service.transformer.getExtensions()).add(weaver.trail);
        }
        return weaver;
    }

    /**
     * Mixin draws a random session id ({@code UUID.randomUUID()} in {@code MixinProcessor}'s
     * constructor) and writes it into every weave: the names it gives conflicting
     * {@code @Unique} members and mixin lambdas ({@code md<id>$...}) and every
     * {@code @MixinMerged(sessionId)}. So the same weave gives different bytes on every
     * launch, and H6's rewrite cache, which keys a woven class by its woven bytes, would
     * never hit for one. Replace the id with one derived from the side and the selected
     * config rows. One fixed draw of a random value is a draw Fabric could have made; nothing
     * outside Mixin can depend on its value. The processor hands the id to the accessor
     * coprocessor in its constructor, so that copy is replaced too.
     */
    private static Object pinSession(String side, String[] rows) throws ReflectiveOperationException {
        var named = java.util.UUID.nameUUIDFromBytes(
                ("decaf mixin session\n" + side + "\n" + String.join("\0", rows))
                        .getBytes(java.nio.charset.StandardCharsets.UTF_8));
        // nameUUIDFromBytes makes a version 3 UUID; randomUUID's are version 4. The variant
        // bits are already IETF's, so only the version nibble changes.
        String id = new java.util.UUID((named.getMostSignificantBits() & ~0xF000L) | 0x4000L,
                named.getLeastSignificantBits()).toString();
        Field processorField = Service.transformer.getClass().getDeclaredField("processor");
        processorField.setAccessible(true);
        Object processor = processorField.get(Service.transformer);
        Field session = processor.getClass().getDeclaredField("sessionId");
        session.setAccessible(true);
        session.set(processor, id);
        Field coprocessorsField = processor.getClass().getDeclaredField("coprocessors");
        coprocessorsField.setAccessible(true);
        int copies = 0;
        for (Object coprocessor : (List<?>) coprocessorsField.get(processor)) {
            for (Class<?> c = coprocessor.getClass(); c != null; c = c.getSuperclass()) {
                Field copy;
                try {
                    copy = c.getDeclaredField("sessionId");
                } catch (NoSuchFieldException e) {
                    continue;
                }
                copy.setAccessible(true);
                copy.set(coprocessor, id);
                copies++;
            }
        }
        // The accessor coprocessor is the one copy in this Mixin; a different Mixin that
        // keeps none, or more, would leave a random id behind, so stop rather than guess.
        if (copies != 1) throw new IllegalStateException("Mixin keeps " + copies + " copies of its session id, expected 1");
        return processor;
    }

    /**
     * Mixin looks its property service up with {@code ServiceLoader}, and the only
     * registrations on the parent class path are sponge-mixin's own LaunchWrapper and
     * ModLauncher blackboards. Set the field the lookup fills.
     */
    private static void installPropertyService() throws ReflectiveOperationException {
        Method instance = MixinService.class.getDeclaredMethod("getInstance");
        instance.setAccessible(true);
        Field field = MixinService.class.getDeclaredField("propertyService");
        field.setAccessible(true);
        field.set(instance.invoke(null), new Properties());
    }

    @Override
    public void start() {
        byte[] probe = CLASS_FILE.build(ClassDesc.of(PROBE), builder -> {});
        int before = Boundary.refusalCount();
        long counted = countedHere();
        // M1: every config Mixin holds before any plugin code runs. Decaf added the served
        // ones, and Mixins.registerConfiguration added each one's "parent" config with it
        // (c2me's configs all name c2me.mixins.json): data, not code, so not a late config.
        for (Config config : Mixins.getConfigs()) registeredBefore.add(config.getName());
        Decisions.window.begin();
        try {
            Service.transformer.transformClassBytes(PROBE, PROBE, probe);
            // A plugin's onLoad may add a config (Mixins.addConfiguration). Mixin selects it at
            // its next transformation while no mixin has applied, which on Fabric is the next
            // class load. Transform the probe again now: no class loads in between, and the
            // late config becomes part of this selection.
            for (int round = 0; Mixins.getUnvisitedCount() > 0 && round < 64; round++) {
                Service.transformer.transformClassBytes(PROBE, PROBE, probe);
            }
        } catch (Throwable t) {
            failure = Weaving.describe(t);
            throw t;
        } finally {
            Decisions.window.end();
        }
        // Mixin catches some failures itself: PluginHandle catches any Throwable while it
        // instantiates a plugin, logs it and runs the config without the plugin. A Decaf
        // refusal there would become a silent guess, so any refusal fails selection, except
        // one made while a plugin answered about a mixin served only to ask it (M1,
        // Decisions.ask): that answer is unknown, and the mixin keeps every listed target.
        String refusal = null;
        for (int index = before; ; index++) {
            String at = Boundary.refusalAt(index);
            if (at == null) break;
            if (!Decisions.askRefusal(index)) {
                refusal = at;
                break;
            }
        }
        if (refusal != null) {
            failure = "refused while selecting: " + refusal;
            throw new Refused("Mixin selection: " + refusal);
        }
        try {
            // M1: the plugins' decisions Decaf may trust replace the listed targets.
            decisions = Decisions.verdicts(new java.util.TreeSet<>(configs.pluginOf.values()));
            Map<String, Boolean> known = new HashMap<>();
            decisions.forEach((plugin, why) -> known.put(plugin, why == null));
            configs.settle(known);
            // The listed mixins' mod targets before Mixin answered (M1 selection taint).
            listedKept = new HashMap<>();
            configs.keptBy.forEach((target, mixins) -> listedKept.put(target, Set.copyOf(mixins)));
            readSelection();
            decaf.rt.GameMixins.settle(configs.targetedMarks(), configs.syncedMarks());
        } catch (ReflectiveOperationException | RuntimeException e) {
            failure = "reading Mixin's selection: " + Weaving.describe(e);
            throw new IllegalStateException(failure, e);
        }
        // A refused ask (M1) also leaves the plugin's state unlike Fabric's: like a count.
        if (countedHere() != counted || !Decisions.refusedAsks.isEmpty()) {
            // A plugin decided after a counted call or load: which mixins it selected is
            // unknown, so every class they may target is. M1: only the mixins of the plugins
            // the counts are attributed to (and plugins sharing their jars); every candidate
            // when a count cannot be attributed. Loads made before now are counted once.
            selectionCounted = true;
            try {
                selectionTainted.addAll(selectionTaint());
            } catch (ReflectiveOperationException | RuntimeException e) {
                selectionGlobal = "reading the selection's plugins: " + Weaving.describe(e);
                selectionTainted.addAll(candidates);
            }
            for (String target : selectionTainted) {
                if (uncertain.add(target) && !shimOfIsland(target) && Service.owners.isLoaded(target)) count(target);
            }
        }
        // A game library class a left-out mixin targets: the parent loader may use it
        // without any mod loading it, so its missing weave counts at least once.
        for (String target : configs.unwovenParents) count(target);
        checkH5aExtension();
        started = true;
    }

    /**
     * B1 / N1 (calls-r1 review & calls-r2 re-review, docs/hotspot/mixin.md): non-builtin
     * {@code IExtension}s (MixinSquared cancellers/adjusters, mixinconstraints method-level
     * constraints, or any mod extension) edit {@code TargetClassContext.mixins} and
     * {@code MixinInfo$State.classNode} inside real Mixin's {@code preApply}. Mixins left to H5a
     * ({@code configs.excluded > 0}) and plugin {@code getMixins()} companions targeting game or
     * parent classes ({@code selectedNonModTarget}) are applied by H5a without observing those
     * edits. Count once per launch so such a run never reports {@code ran-clean}.
     */
    private synchronized void checkH5aExtension() {
        if (h5aExtensionCounted || (configs.excluded <= 0 && !selectedNonModTarget)) return;
        if (hasNonBuiltinExtension()) {
            h5aExtensionCounted = true;
            counts.add(H5A_EXTENSION_COUNT);
        }
    }

    private boolean hasNonBuiltinExtension() {
        if (!(Service.transformer instanceof org.spongepowered.asm.mixin.transformer.IMixinTransformer mt)) {
            return false;
        }
        Object extRegistry = mt.getExtensions();
        if (extRegistry == null) return false;
        ClassLoader builtinLoader = MixinBootstrap.class.getClassLoader();
        for (String fieldName : new String[] {"extensions", "activeExtensions"}) {
            try {
                Field f = extRegistry.getClass().getDeclaredField(fieldName);
                f.setAccessible(true);
                Object raw = f.get(extRegistry);
                if (!(raw instanceof List<?> list)) continue;
                for (Object ext : list) {
                    if (ext == null) continue;
                    Class<?> cls = ext.getClass();
                    String name = cls.getName();
                    boolean builtin = cls.getClassLoader() == builtinLoader
                            && (name.startsWith("org.spongepowered.asm.mixin.")
                                    || name.startsWith("com.llamalad7.mixinextras."));
                    if (!builtin) return true;
                }
            } catch (ReflectiveOperationException e) {
                // Fail closed: if we cannot inspect Extensions, assume non-builtin may be active.
                return true;
            }
        }
        return false;
    }

    /**
     * Replace {@link Configs#keptBy} with the mixins Mixin will apply, read from its prepared
     * configs: the listed mixins Decaf kept, plus each plugin's {@code getMixins()}, with the
     * targets a plugin's {@code shouldApplyMixin} rejected left out (Mixin asks it while it
     * reads a mixin's targets). The rewrite cache keys every rewrite that read a target by
     * this, so a plugin that answers differently on the next launch gets fresh rewrites.
     *
     * <p>A plugin's mixin never passed {@link Configs}' ownership rule. When it also targets a
     * game class or a parent library class, Decaf weaves only its mod targets, which Fabric
     * would not do: those count on every load, as a left-out mixin's do, and a library target
     * Knot would weave counts once (see {@link #start}).
     */
    @SuppressWarnings("unchecked")
    private void readSelection() throws ReflectiveOperationException {
        Map<String, java.util.TreeSet<String>> kept = new java.util.LinkedHashMap<>();
        List<Object> selected = selectedConfigs();
        selectedRead = selected.size();
        for (Object mixinConfig : selected) {
            // M1: the mixins the plugin named itself (getMixins), which its config does not list.
            // Read from what Mixin declared, not from what it kept: it drops a mixin whose target
            // class Decaf has no shim for, and real Fabric applies that one.
            var config = (IMixinConfig) mixinConfig;
            if (config.getPlugin() != null) {
                for (String mixin : Decisions.declaredBy(config.getName())) {
                    if (!configs.pluginOf.containsKey(mixin)) {
                        companionOf.putIfAbsent(mixin, config.getPlugin().getClass().getName());
                    }
                }
            }
            var infos = new java.util.LinkedHashSet<Object>();
            for (String list : new String[] {"pendingMixins", "mixins"}) {
                Field field = mixinConfig.getClass().getDeclaredField(list);
                field.setAccessible(true);
                infos.addAll((List<Object>) field.get(mixinConfig));
            }
            for (Object info : infos) {
                var mixin = (org.spongepowered.asm.mixin.extensibility.IMixinInfo) info;
                // Realpack-r20: a plugin's mixin is one Fabric applies too (Configs.auditMixins).
                if (!configs.auditMixins.containsKey(mixin.getClassName())) {
                    Object id = ((org.spongepowered.asm.mixin.extensibility.IMixinConfig) mixinConfig)
                            .getDecoration(FabricUtil.KEY_MOD_ID);
                    configs.opaqueMixins.add(mixin.getClassName());
                    configs.auditMixins.put(mixin.getClassName(), Map.entry(
                            id == null ? "?" : id.toString(), List.copyOf(mixin.getTargetClasses())));
                }
                List<String> modTargets = new ArrayList<>();
                boolean partial = false;
                for (String target : mixin.getTargetClasses()) {
                    String name = target.replace('/', '.');
                    // Ownership first, as in Configs.weaves: a mod's class in a game package
                    // is the mod's.
                    // I1: an island class is woven like a mod class (Configs.isGameModClass).
                    int owner = configs.island.test(name) ? Weaving.MOD : Service.owners.owner(name);
                    if (owner != Weaving.MOD && (Configs.isGame(name) || owner == Weaving.PARENT)) {
                        partial = true;
                        selectedNonModTarget = true;
                        if (Configs.isGame(name)) {
                            configs.gameTarget(configs.auditMixins.get(mixin.getClassName()).getKey(),
                                    mixin.getClassName(), name);
                        }
                        if (owner == Weaving.PARENT && !Configs.isGame(name) && Configs.knotTransforms(name)) {
                            configs.unwovenParents.add(name);
                        }
                    } else {
                        modTargets.add(name);
                        // I1 review P2-1: the parent shim of an island class stays unwoven for
                        // mods; keep its shim-side bookkeeping (Configs.read does the same).
                        if (configs.island.test(name) && Configs.isGame(name)) {
                            configs.gameTarget(configs.auditMixins.get(mixin.getClassName()).getKey(),
                                    mixin.getClassName(), name);
                        }
                    }
                }
                for (String target : modTargets) {
                    kept.computeIfAbsent(target, t -> new java.util.TreeSet<>()).add(mixin.getClassName());
                    if (partial && uncertain.add(target) && !shimOfIsland(target) && Service.owners.isLoaded(target)) count(target);
                }
            }
        }
        decaf.rt.GameMixins.install(configs.missing);
        candidates.addAll(configs.keptBy.keySet());
        candidates.addAll(kept.keySet());
        configs.keptBy.clear();
        configs.keptBy.putAll(kept);
        uncertain.addAll(configs.unwovenParents);
    }

    /**
     * M1: each selected mixin a config plugin named itself ({@code getMixins}), with that plugin's
     * class. Mixin does not ask the plugin about it, so its targets are its own.
     */
    private final Map<String, String> companionOf = new java.util.LinkedHashMap<>();

    /** M1: the names of every config Mixin held when selection started (served ones and their parents). */
    private final Set<String> registeredBefore = new java.util.HashSet<>();

    /** M1: {@link Configs#keptBy} before {@link #readSelection} replaced it (listed mixins' mod targets). */
    private Map<String, Set<String>> listedKept = Map.of();

    /**
     * M1 (docs/hotspot/mixin.md, "Plugin decisions"): the candidate targets a count during
     * selection makes uncertain. With a {@link Decisions#globalTaint} (a count outside every
     * plugin window, a counted Mixin member) or a config Decaf did not serve (one a mod added
     * with {@code Mixins.addConfiguration} once selection began: whose code added it is not
     * known; a served config's {@code parent}, registered with it, is not one), every
     * candidate, as before M1. Otherwise the targets of every mixin a tainted plugin
     * ({@link Decisions#tainted}) controls: the mixins its configs list (their mod targets
     * before it answered, so a target it rejected after a count is uncertain too) and every
     * mixin Mixin selected in those configs (its {@code getMixins} companions included).
     */
    private Set<String> selectionTaint() throws ReflectiveOperationException {
        Set<String> served = registeredBefore;
        List<Object> selected = selectedConfigs();
        String global = Decisions.globalTaint();
        Map<String, Object> pluginOfConfig = new HashMap<>();
        Set<String> plugins = new java.util.TreeSet<>(configs.pluginOf.values());
        for (Object mixinConfig : selected) {
            var config = (IMixinConfig) mixinConfig;
            if (global == null && !served.contains(config.getName())) {
                global = "config " + config.getName() + " was added during selection";
            }
            Object plugin = config.getPlugin();
            if (plugin != null) {
                plugins.add(plugin.getClass().getName());
                pluginOfConfig.put(config.getName(), plugin.getClass().getName());
            }
        }
        if (global != null) {
            selectionGlobal = global;
            return Set.copyOf(candidates);
        }
        taintedPlugins = Decisions.tainted(plugins);
        // The mixins Decaf knows of a tainted plugin are its configs' listed ones and the
        // companions it named in this run. On Fabric it may name others, whose targets no one
        // here has seen, so only a plugin that never names any keeps the taint to its targets.
        for (String plugin : taintedPlugins.keySet()) {
            if (listsEveryMixin(plugin)) continue;
            selectionGlobal = plugin + " counted, and its getMixins may name mixins Decaf did not see";
            return Set.copyOf(candidates);
        }
        Set<String> mixins = new java.util.HashSet<>();
        configs.pluginOf.forEach((mixin, plugin) -> {
            if (taintedPlugins.containsKey(plugin)) mixins.add(mixin);
        });
        Set<String> out = new java.util.TreeSet<>();
        for (Object mixinConfig : selected) {
            String plugin = (String) pluginOfConfig.get(((IMixinConfig) mixinConfig).getName());
            if (plugin == null || !taintedPlugins.containsKey(plugin)) continue;
            for (String list : new String[] {"pendingMixins", "mixins"}) {
                Field field = mixinConfig.getClass().getDeclaredField(list);
                field.setAccessible(true);
                for (Object info : (List<?>) field.get(mixinConfig)) {
                    var mixin = (org.spongepowered.asm.mixin.extensibility.IMixinInfo) info;
                    mixins.add(mixin.getClassName());
                    for (String target : mixin.getTargetClasses()) selectionTargets.add(target.replace('/', '.'));
                }
            }
        }
        for (String mixin : mixins) {
            // The class's own targets, and the ones Mixin read from it (remapped by a refmap).
            List<String> listed = configs.targets(mixin);
            List<String> decided = Decisions.decided(mixin);
            if (listed == null) selectionTargets.add("?");
            else for (String target : listed) selectionTargets.add(target.replace('/', '.'));
            if (decided != null) for (String target : decided) selectionTargets.add(target.replace('/', '.'));
        }
        listedKept.forEach((target, listed) -> {
            for (String mixin : listed) if (mixins.contains(mixin)) out.add(target);
        });
        configs.keptBy.forEach((target, kept) -> {
            for (String mixin : kept) if (mixins.contains(mixin)) out.add(target);
        });
        return out;
    }

    /** Whether a count during {@link #start} made {@code name} (a candidate) uncertain. */
    private boolean tainted(String name) {
        return selectionGlobal != null || selectionTainted.contains(name);
    }

    @Override
    public boolean selectionUncertain(String name) {
        String binary = name.replace('/', '.');
        return !started || failure != null || selectedLate || tainted(binary) || selectionTargets.contains(binary)
                || selectionTargets.contains("?");
    }

    /** A config was selected after {@link #start} ({@link #reselect}): no plugin of it was judged. */
    private volatile boolean selectedLate;

    /** Mixin's selected configs, prepared or still pending (see {@link #processor}). */
    @SuppressWarnings("unchecked")
    private List<Object> selectedConfigs() throws ReflectiveOperationException {
        List<Object> active = (List<Object>) configsField.get(processor);
        List<Object> pending = (List<Object>) pendingConfigsField.get(processor);
        List<Object> out = new ArrayList<>(active.size() + pending.size());
        out.addAll(active);
        out.addAll(pending);
        return out;
    }

    /** Count of selected + pending configs without allocating or reflecting on each class load. */
    private int selectedConfigCount() throws ReflectiveOperationException {
        return ((List<?>) configsField.get(processor)).size()
                + ((List<?>) pendingConfigsField.get(processor)).size();
    }

    /**
     * After every transformation: Mixin selects a config a mod added late with
     * {@code Mixins.addConfiguration} at its next transformation, as long as no mixin has
     * applied yet ({@code MixinProcessor.checkSelect}), exactly as on Fabric. Read the new
     * selection before H6 rewrites the class just transformed, and hand the loader the new
     * kept targets. A class rewritten before the config existed may have been rewritten
     * against a target's raw hierarchy, so every newly kept target counts on every load, a
     * library target Knot would weave counts once, and the loader stops using the rewrite
     * cache for the rest of the launch: its entries were made for the first selection.
     */
    private void reselect() {
        int now;
        try {
            now = selectedConfigCount();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        if (now == selectedRead) return;
        synchronized (this) {
            try {
                if (selectedConfigCount() == selectedRead) return;
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
            Service.owners.reselecting();
            selectedLate = true;
            Set<String> keptBefore = Set.copyOf(configs.keptBy.keySet());
            Set<String> parentsBefore = Set.copyOf(configs.unwovenParents);
            try {
                readSelection();
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
            for (String target : configs.keptBy.keySet()) {
                if (!keptBefore.contains(target) && uncertain.add(target) && !shimOfIsland(target)
                        && Service.owners.isLoaded(target)) {
                    count(target);
                }
            }
            for (String target : configs.unwovenParents) {
                if (!parentsBefore.contains(target)) count(target);
            }
            Service.owners.reselected(keptTargets());
        }
    }

    private synchronized void count(String name) {
        counts.add(name);
        OWN_COUNTS.get()[0]++;
    }

    /** Loads this weaver counted on each thread (see {@link #countedHere}). */
    private static final ThreadLocal<long[]> OWN_COUNTS = ThreadLocal.withInitial(() -> new long[1]);

    /**
     * Every count made on this thread so far: counted calls, placeholder or count-and-run
     * ({@link Counted#total}), counted class loads ({@link Weaving.Owners#countedLoads}) and
     * this weaver's own load counts. Each is per thread, so another thread's counts do not
     * mark this thread's selection or weave. A count no code can read
     * ({@code PluginCalls.effectOnly}) cannot change a decision or a weave, so it is left out.
     */
    static long countedHere() {
        return Counted.total() - decaf.rt.sandbox.PluginCalls.effectOnlyCounts() + Service.owners.countedLoads() + OWN_COUNTS.get()[0];
    }

    @Override
    public String failure() {
        return failure;
    }

    @Override
    public byte[] weave(String name, byte[] bytes) {
        // Classes a plugin's onLoad loads while start() selects: Mixin has prepared no
        // config yet, so real Mixin applies nothing to them either. Its re-entrant call
        // below would answer the same bytes.
        if (failure != null) {
            count(name);
            throw new Refused("Mixin selection failed before " + name + " loaded: " + failure);
        }
        if (!started) {
            // M1: a mod class first loaded inside a plugin's window is that plugin's input.
            Decisions.window.loaded(name);
            // A target of a required config, loaded while a plugin runs: Fabric's Mixin fails
            // the launch (MixinTargetAlreadyLoadedException). Mixin itself does that for the
            // mixins it was given; this covers the ones Decaf left out of the weave.
            if (configs.unwovenRequired.contains(name)) {
                count(name);
                throw new Refused(name + " loaded before Mixin selection finished, and a required"
                        + " config targets it: Fabric fails with MixinTargetAlreadyLoadedException");
            }
            return bytes;
        }
        byte[] out;
        int before = Boundary.refusalCount();
        long counted = countedHere();
        MixinNodes.Trace edits = MixinNodes.begin();
        boolean changed = true;
        try {
            // Revoke before selection can run a plugin reentrantly.
            if (Mixins.getUnvisitedCount() > 0) Service.owners.reselecting();
            out = Service.transformer.transformClassBytes(name, name, bytes);
            reselect();
            // A refusal Mixin swallowed while weaving this class (see start()).
            String refusal = Boundary.refusalAt(before);
            if (refusal != null) throw new IllegalStateException("refused while weaving: " + refusal);
            changed = countedHere() != counted;
        } catch (Throwable t) {
            synchronized (this) {
                failed++;
                counts.add(name);
            }
            // fabric-loader's Knot: "Mixin transformation of <class> failed".
            throw new Refused("Mixin transformation of " + name + " failed: " + Weaving.describe(t));
        } finally {
            // A counted or failed weave may have left an edit that another target will use.
            if (edits != null && edits.finish(changed)) uncertain.add(name);
        }
        if (out != bytes) {
            synchronized (this) {
                woven++;
            }
        }
        // The weave ran a counted call, or selection did and this class is woven: the bytes
        // may differ from Fabric's. loaded() counts this load and every later one.
        if (changed || (selectionCounted && out != bytes && tainted(name))) uncertain.add(name);
        return out;
    }

    @Override
    public synchronized String[] gameFileHooks() {
        if (!started || failure != null) return new String[]{"?"};
        try {
            Map<String, IReferenceMapper> mappers = new HashMap<>();
            for (Object config : selectedConfigs()) {
                Method getter = config.getClass().getDeclaredMethod("getReferenceMapper");
                getter.setAccessible(true);
                mappers.put(((IMixinConfig) config).getName(), (IReferenceMapper) getter.invoke(config));
            }
            return configs.gameFileHooks(h5aExtensionCounted, mappers);
        } catch (ReflectiveOperationException | RuntimeException unknown) {
            return new String[]{"?"};
        }
    }

    private String[] auditRows;

    @Override
    public synchronized String[] pluginDecisions() {
        if (!started || failure != null) return null;
        List<String> rows = new ArrayList<>(configs.pluginOf.size() + companionOf.size());
        for (String mixin : configs.pluginOf.keySet()) {
            rows.add(decisionRow(mixin, configs.settled.contains(mixin)));
        }
        // A companion is decided when its plugin's decisions are trusted: they include its name.
        companionOf.forEach((mixin, plugin) -> rows.add(decisionRow(mixin,
                decisions.containsKey(plugin) && decisions.get(plugin) == null)));
        return rows.toArray(String[]::new);
    }

    /** One {@link #pluginDecisions} row: {@code known} with the targets Mixin kept, or neither. */
    private static String decisionRow(String mixin, boolean known) {
        List<String> targets = known ? Decisions.decided(mixin) : null;
        return mixin + "\t" + (targets != null ? "1\t" + String.join(",", targets) : "0\t-");
    }

    /**
     * Realpack-r20: {@link Configs#auditRow} for every mixin that applies on this side, listed
     * or a plugin's, or null before selection succeeded. Read when an audited Fabric API
     * entrypoint is counted; computed again only when a late selection added mixins.
     */
    @Override
    public synchronized String[] auditRows() {
        if (!started || failure != null) return null;
        if (auditRows == null || auditRows.length != configs.auditMixins.size()) {
            List<String> rows = new ArrayList<>(configs.auditMixins.size());
            configs.auditMixins.forEach((mixin, row) -> rows.add(Configs.auditRow(row.getKey(), mixin, row.getValue())));
            auditRows = rows.toArray(String[]::new);
        }
        return auditRows;
    }

    @Override
    public synchronized Map<String, String> keptTargets() {
        Map<String, String> out = new HashMap<>();
        configs.keptBy.forEach((target, mixins) -> {
            // I2: an island class's Mixins weave only the island's copy. The launch's class of
            // that name (the parent shim) is never woven (I1 review P2-1), so H6 reads its plain
            // bytes: it is no weave target for the launch's rewrite or its cache.
            if (shimOfIsland(target)) return;
            out.put(target, decaf.rt.sandbox.ClassInputs.digest(String.join("\n", mixins)
                    .getBytes(java.nio.charset.StandardCharsets.UTF_8)));
        });
        return out;
    }

    /**
     * I2: whether {@code name} is a game class the island weaves. Island mode keys {@link
     * #uncertain} and the kept targets by binary name, which the island's copy and the launch's
     * parent shim share. Everything the launch's own loader sees is about the shim, which no
     * Mixin weaves in either mode (I1 review P2-1; outside island mode those Mixins are filtered
     * and the shim is just as unwoven). So the shim's loads never count for the island copy's
     * uncertainty, and the shim is no weave target for H6. The island still reads
     * {@link #uncertain(String)} for its copy, and closes on it.
     */
    private boolean shimOfIsland(String name) {
        return configs.island.test(name) && Configs.isGame(name);
    }

    @Override
    public synchronized boolean untouchedPackage(String prefix) {
        if (!started || failure != null) return false;
        for (var name : candidates) if (name.startsWith(prefix)) return false;
        for (var name : uncertain) if (name.startsWith(prefix)) return false;
        for (var pkg : configs.packagePrefixes) {
            if ((pkg + ".").startsWith(prefix) || prefix.startsWith(pkg + ".")) return false;
        }
        return true;
    }

    @Override
    public void loaded(String name) {
        // Only the launch's loader calls this (FabricClassLoader): an island name here is the shim.
        if (uncertain.contains(name) && !shimOfIsland(name)) count(name);
    }

    @Override
    public byte[] generate(String name) {
        if (!started) return null;
        byte[] bytes = Service.transformer.generateClass(MixinEnvironment.getCurrentEnvironment(), name);
        reselect();
        if (bytes != null) {
            synchronized (this) {
                generated++;
            }
        }
        return bytes;
    }

    @Override
    public boolean mixinPackage(String name) {
        if (configs.packagePrefixes.isEmpty()) return false;
        for (int dot = name.indexOf('.'); dot >= 0; dot = name.indexOf('.', dot + 1)) {
            if (configs.packagePrefixes.contains(name.substring(0, dot))) return true;
        }
        return false;
    }

    @Override
    public synchronized String[] counts() {
        checkH5aExtension();
        return counts.toArray(String[]::new);
    }

    /** Each config plugin's jar, and whether its plugins got Fabric's calls; built once. */
    private volatile Map<String, Boolean> pluginJars;

    /**
     * H7 adversarial round 2 ({@link Weaving#pluginExact}). A config's plugin got exactly
     * Fabric's calls when none of the config's own applying mixins was left to H5a, and its
     * {@code acceptTargets} either does nothing or saw every target (no config anywhere left
     * one out). Plugin state is attributed by jar: a class is exact when every plugin in its
     * jar is. A class in a jar with no plugin was set by another jar's plugin, so it is exact
     * only when every plugin is. A plugin that sets state in another plugin's jar is the
     * residual (docs). {@link Configs#excluded} is fixed once the rows are read.
     *
     * <p>A class with no static state is exact whatever its plugin saw: there is nothing a
     * plugin call could have set (architectury's own {@code ArchitecturyMixinPlugin}, whose
     * jar leaves mixins to H5a).
     */
    @Override
    public boolean pluginExact(String name) {
        if (stateless(name)) return true;
        Map<String, Boolean> jars = pluginJars;
        if (jars == null) pluginJars = jars = pluginJars();
        Boolean exact = jars.get(jar(name.replace('.', '/') + ".class"));
        return exact != null ? exact : !jars.containsValue(false);
    }

    private Map<String, Boolean> pluginJars() {
        Map<String, Boolean> result = new HashMap<>();
        for (Configs.Selected config : configs.selected) {
            String plugin = plugin(config.document());
            if (plugin == null) continue;
            // M1: with Decisions installed, every left-out mixin of a plugin's config is asked
            // too (askedAll); acceptTargets still sees only the woven mixins' targets.
            boolean exact = config.askedAll() && (configs.excluded == 0 || ignoresTargets(plugin));
            result.merge(jar(plugin.replace('.', '/') + ".class"), exact, Boolean::logicalAnd);
        }
        return result;
    }

    private static String plugin(byte[] document) {
        try {
            var config = com.google.gson.JsonParser.parseString(new String(document, java.nio.charset.StandardCharsets.UTF_8));
            var plugin = config.isJsonObject() ? config.getAsJsonObject().get("plugin") : null;
            return plugin != null && plugin.isJsonPrimitive() && !plugin.getAsString().isEmpty() ? plugin.getAsString() : null;
        } catch (RuntimeException e) {
            return null;
        }
    }

    /** The class path root (jar or directory URL) the mod loader reads {@code path} from, or "". */
    static String jar(String path) {
        var url = Service.loader == null ? null : Service.loader.getResource(path);
        if (url == null) return "";
        String text = url.toString();
        return text.endsWith(path) ? text.substring(0, text.length() - path.length()) : text;
    }

    /**
     * Whether class {@code name} (binary name) has no static state: no static field and no
     * static initializer. Its load then means only that the class exists, which is the same
     * in the JVM as under Fabric. Unreadable classes are assumed to have state.
     */
    private static boolean stateless(String name) {
        // Decaf's own names are refused (and logged) by classBytes; none is plugin state.
        if (name.startsWith("decaf.") || name.startsWith("decaf/")) return false;
        try {
            var model = CLASS_FILE.parse(Service.classBytes(name));
            return model.fields().stream().noneMatch(f -> f.flags().has(java.lang.reflect.AccessFlag.STATIC))
                    && model.methods().stream().noneMatch(m -> m.methodName().equalsString("<clinit>"));
        } catch (Exception | LinkageError e) {
            return false;
        }
    }

    /** Whether the plugin's {@code acceptTargets} only returns, so it does not matter what it saw. */
    private static boolean ignoresTargets(String plugin) {
        return PluginMethods.always(plugin, "acceptTargets", "(Ljava/util/Set;Ljava/util/Set;)V",
                List.of(java.lang.classfile.Opcode.RETURN));
    }

    /** Whether the plugin's {@code getMixins} only answers null, so its configs list all its mixins. */
    private static boolean listsEveryMixin(String plugin) {
        return PluginMethods.always(plugin, "getMixins", "()Ljava/util/List;",
                List.of(java.lang.classfile.Opcode.ACONST_NULL, java.lang.classfile.Opcode.ARETURN));
    }

    // ---- I1 game-class island (docs/hotspot/island.md) ----

    /** Island mode only: the Mixins each transformation really applied ({@link AppliedTrail}). */
    private AppliedTrail trail;

    @Override
    public boolean islandMode() {
        return Service.island != null;
    }

    @Override
    public synchronized Map<String, String> plugins() {
        return Map.copyOf(configs.pluginOf);
    }

    @Override
    public synchronized Map<String, Set<String>> selectedOn(java.util.function.Predicate<String> targets) {
        if (!started || failure != null) return null;
        Map<String, Set<String>> out = new java.util.TreeMap<>();
        configs.keptBy.forEach((target, mixins) -> {
            if (targets.test(target)) out.put(target, new java.util.TreeSet<>(mixins));
        });
        return out;
    }

    @Override
    public synchronized Map<String, List<String>> leftOutOn(java.util.function.Predicate<String> targets) {
        if (!started || failure != null) return null;
        Map<String, List<String>> out = new java.util.TreeMap<>();
        configs.leftOutTargets.forEach((mixin, all) -> {
            List<String> hit = all.stream().filter(targets).toList();
            if (!hit.isEmpty()) out.put(mixin, hit);
        });
        return out;
    }

    @Override
    public Set<String> appliedMixins(String binaryName) {
        if (trail == null) return null;
        Set<String> applied = trail.applied(binaryName);
        // Mixin ran no pass on the class (no mixin selected for it, or never transformed).
        if (applied == null) return Set.of();
        return applied.contains("?") ? null : applied;
    }

    @Override
    public boolean uncertain(String binaryName) {
        return uncertain.contains(binaryName);
    }

    @Override
    public synchronized Map<String, List<String>> audited() {
        if (!started || failure != null) return null;
        Map<String, List<String>> out = new java.util.TreeMap<>();
        configs.auditMixins.forEach((mixin, row) -> out.put(mixin, row.getValue()));
        return out;
    }

    @Override
    public String libraries() {
        // The same three fingerprints Weaving.context puts in the rewrite cache's name.
        ClassLoader parent = Weaving.class.getClassLoader();
        return decaf.rt.sandbox.RewriteCache.libraryFingerprint(parent.getResource("org/spongepowered/asm/mixin/Mixins.class"))
                + "," + decaf.rt.sandbox.RewriteCache.libraryFingerprint(parent.getResource("com/llamalad7/mixinextras/MixinExtrasBootstrap.class"))
                + "," + decaf.rt.sandbox.RewriteCache.libraryFingerprint(parent.getResource("org/objectweb/asm/ClassVisitor.class"));
    }

    @Override
    public synchronized Map<String, Integer> compatOf(Set<String> mixins) {
        if (!started || failure != null) return null;
        Map<String, Integer> out = new java.util.TreeMap<>();
        try {
            for (Object config : selectedConfigs()) {
                var mixinConfig = (IMixinConfig) config;
                Object level = mixinConfig.getDecoration(FabricUtil.KEY_COMPATIBILITY);
                for (String list : new String[] {"pendingMixins", "mixins"}) {
                    Field field = config.getClass().getDeclaredField(list);
                    field.setAccessible(true);
                    for (Object info : (List<?>) field.get(config)) {
                        String name = ((org.spongepowered.asm.mixin.extensibility.IMixinInfo) info).getClassName();
                        if (mixins.contains(name)) out.put(mixinConfig.getName(), level instanceof Integer i ? i : -1);
                    }
                }
            }
        } catch (ReflectiveOperationException e) {
            return null;
        }
        return out;
    }

    @Override
    public synchronized String summary() {
        var out = new StringBuilder();
        out.append("{\"weaver\":\"sponge-mixin ").append(json(MixinBootstrap.VERSION)).append('"');
        out.append(",\"configs\":").append(configs.selected.size());
        List<String> order = new ArrayList<>();
        for (var config : configs.selected) order.add(config.modId());
        out.append(",\"config_order\":").append(list(order));
        out.append(",\"mixins\":").append(configs.woven);
        out.append(",\"left_to_h5a\":").append(configs.excluded);
        out.append(",\"filtered_game_mixins\":").append(configs.gameReport());
        out.append(",\"unwoven_targets\":").append(list(configs.unwoven));
        out.append(",\"unwoven_library_targets\":").append(list(configs.unwovenParents));
        out.append(",\"selection_counted\":").append(selectionCounted);
        // M1: whether that count made every candidate uncertain, and if not, which plugins'
        // mixins it did.
        out.append(",\"selection_global\":").append(selectionGlobal == null ? "null" : '"' + json(selectionGlobal) + '"');
        out.append(",\"selection_tainted\":{\"plugins\":{");
        boolean firstTaint = true;
        for (var entry : taintedPlugins.entrySet()) {
            if (!firstTaint) out.append(',');
            firstTaint = false;
            out.append('"').append(json(entry.getKey())).append("\":\"").append(json(entry.getValue())).append('"');
        }
        out.append("},\"targets\":").append(list(new java.util.TreeSet<>(selectionTainted)));
        // What selectionUncertain answers: the classes it is true for (game classes too), and its
        // answer for a class no mixin Decaf knows of targets.
        var asked = new java.util.TreeSet<>(selectionTargets);
        asked.addAll(candidates);
        asked.removeIf(name -> !selectionUncertain(name));
        out.append(",\"uncertain\":").append(list(asked));
        out.append(",\"untargeted\":").append(selectionUncertain("untargeted"));
        out.append(",\"mixin_counts\":").append(list(Decisions.window.mixinCounts));
        // The first counted members and loads in each plugin's windows ("" outside them).
        out.append(",\"keys\":{");
        firstTaint = true;
        for (var entry : Decisions.window.keys.entrySet()) {
            if (!firstTaint) out.append(',');
            firstTaint = false;
            out.append('"').append(json(entry.getKey())).append("\":").append(list(entry.getValue()));
        }
        out.append("}}");
        out.append(",\"plugin_decisions\":").append(decisionsJson());
        out.append(",\"woven_classes\":").append(woven);
        out.append(",\"generated_classes\":").append(generated);
        out.append(",\"failed_transformations\":").append(failed);
        out.append(",\"log\":").append(list(Log.recent()));
        return out.append('}').toString();
    }

    /**
     * M1: whether the edits are in place, each plugin's verdict ({@code null}: its decisions
     * are trusted, else why not), the counts each plugin window made during selection, the
     * counts outside every window, and the listed mixins known decisions removed or narrowed.
     */
    private String decisionsJson() {
        var out = new StringBuilder("{\"installed\":").append(Decisions.installed());
        out.append(",\"unattributed\":").append(Decisions.window.unattributed);
        out.append(",\"verdicts\":{");
        boolean first = true;
        for (var entry : decisions.entrySet()) {
            if (!first) out.append(',');
            first = false;
            out.append('"').append(json(entry.getKey())).append("\":");
            out.append(entry.getValue() == null ? "null" : '"' + json(entry.getValue()) + '"');
        }
        out.append("},\"counted\":{");
        first = true;
        for (var entry : Decisions.window.counted.entrySet()) {
            if (!first) out.append(',');
            first = false;
            out.append('"').append(json(entry.getKey())).append("\":").append(entry.getValue());
        }
        out.append("},\"removed\":").append(byMod(configs.removed));
        out.append(",\"narrowed\":").append(byMod(configs.narrowed));
        // Every listed mixin of a plugin's config on this side: its plugin, whether the
        // decision is known, and the targets Mixin declared after the plugin answered (null
        // when it never prepared the mixin), for the comparison with real Fabric's selection.
        out.append(",\"mixins\":{");
        first = true;
        for (var entry : configs.pluginOf.entrySet()) {
            if (!first) out.append(',');
            first = false;
            List<String> targets = Decisions.decided(entry.getKey());
            out.append('"').append(json(entry.getKey())).append("\":[\"").append(json(entry.getValue()))
                    .append("\",").append(configs.settled.contains(entry.getKey()))
                    .append(',').append(targets == null ? "null" : list(targets)).append(']');
        }
        out.append('}');
        return out.append('}').toString();
    }

    private static String byMod(Map<String, Set<String>> rows) {
        var out = new StringBuilder("{");
        for (var entry : rows.entrySet()) {
            if (out.length() > 1) out.append(',');
            out.append('"').append(json(entry.getKey())).append("\":").append(list(entry.getValue()));
        }
        return out.append('}').toString();
    }

    private static String list(java.util.Collection<String> values) {
        var out = new StringBuilder("[");
        for (String value : values) {
            if (out.length() > 1) out.append(',');
            out.append('"').append(json(value)).append('"');
        }
        return out.append(']').toString();
    }

    private static String json(String text) {
        var out = new StringBuilder();
        for (char c : text.toCharArray()) {
            if (c == '"' || c == '\\') out.append('\\').append(c);
            else if (c < 0x20) out.append(String.format("\\u%04x", (int) c));
            else out.append(c);
        }
        return out.toString();
    }
}
