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
import org.spongepowered.asm.mixin.refmap.ReferenceMapper;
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
 *   <li>when selection ran a counted call, refused an ask-only query, or had a plugin whose
 *       {@code acceptTargets} saw shrunk target sets ({@code configs.excluded > 0}), the targets
 *       of the tainted plugins' mixins (and plugins sharing their jars); or every class when the
 *       taint cannot be attributed (unattributed count, counted Mixin state mutator, late config
 *       added via {@code Mixins.addConfiguration}, or a tainted plugin whose {@code getMixins} is
 *       not constantly null).</li>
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
    /** The configs of the mixins that set {@link #selectedNonModTarget}. */
    private final Set<String> nonModCompanions = new java.util.HashSet<>();
    /** {@link #applicationCode}, read when selection ended. */
    private volatile String[] applicationCode = {"?"};
    /** Whether {@link #counts} has the rows of {@link #applicationCode}. */
    private boolean applicationCounted;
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
        configs.read(rows);
        Decisions.routing = configs;
        decaf.rt.GameMixins.install(configs.missing);

        requireOwnService();
        System.setProperty("mixin.service", net.fabricmc.loader.impl.launch.knot.MixinServiceKnot.class.getName());
        System.setProperty("mixin.bootstrapService", ServiceBootstrap.class.getName());
        installPropertyService();
        MixinBootstrap.init();

        Map<String, Configs.Selected> byName = new HashMap<>();
        for (var parent : configs.parentDocuments) Service.configs.put(parent.path(), parent.document());
        for (var config : configs.selected) {
            Service.configs.put(config.path(), config.document());
            byName.put(config.path(), config);
            Mixins.addConfiguration(config.path());
        }
        for (Config config : Mixins.getConfigs()) {
            var selected = byName.get(config.getName());
            if (selected != null) {
                config.getConfig().decorate(FabricUtil.KEY_MOD_ID, selected.modId());
                config.getConfig().decorate(FabricUtil.KEY_COMPATIBILITY, selected.compat());
            }
            // P1-C / R4 P2-3 belt-and-suspenders: ensure every registered config (including any
            // parent config Mixin resolved directly) has its declared plugin registered before start().
            String normName = Configs.normalizePath(config.getName());
            if (!Configs.MIXINEXTRAS_CONFIG.equals(normName)) {
                String declaredPlugin = readPluginClassName(config.getConfig());
                if (declaredPlugin != null) {
                    configs.configPlugin.putIfAbsent(normName, declaredPlugin);
                    if (selected != null) {
                        decaf.rt.sandbox.ModThreads.registerPluginMods(loader, declaredPlugin, List.of(selected.modId()));
                    }
                }
            }
        }
        Method gotoPhase = MixinEnvironment.class.getDeclaredMethod("gotoPhase", MixinEnvironment.Phase.class);
        gotoPhase.setAccessible(true);
        gotoPhase.invoke(null, MixinEnvironment.Phase.INIT);
        gotoPhase.invoke(null, MixinEnvironment.Phase.DEFAULT);
        if (Service.transformer == null) throw new IllegalStateException("Mixin offered no transformer");
        return new MixinWeaver(configs, pinSession(side, rows));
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
        // P2-1: when Decaf left mixins out of the weave (configs.excluded > 0), acceptTargets sees
        // shrunk target sets, so any plugin whose acceptTargets is not provably empty ([RETURN])
        // has unknown decisions (and global uncertainty if its getMixins() is not constantly null).
        Set<String> shrunkTargetsPlugins = new java.util.TreeSet<>();
        Set<String> failedPlugins = new java.util.TreeSet<>();
        long exact = 0;
        try {
            // M1: the plugins' decisions Decaf may trust replace the listed targets. Include
            // mod plugins of configs with empty mixin lists or added during selection, while
            // skipping the bundled MixinExtras bootstrap plugin (parent-loaded, no mixins).
            Set<String> allPlugins = new java.util.TreeSet<>(configs.pluginOf.values());
            configs.pluginsOf.values().forEach(allPlugins::addAll);
            allPlugins.addAll(configs.configPlugin.values());
            allPlugins.addAll(Decisions.failedCallbacks);
            failedPlugins.addAll(Decisions.failedCallbacks);
            Set<String> healthyConfigs = new java.util.HashSet<>();
            Set<Object> validated = java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<>());
            for (Object mixinConfig : selectedConfigs()) {
                var config = (IMixinConfig) mixinConfig;
                String configName = Configs.normalizePath(config.getName());
                if (Configs.MIXINEXTRAS_CONFIG.equals(configName)) continue;
                Object plugin = config.getPlugin();
                // R4 P1-1: MixinConfig.prepared flips true before prepareMixins(); also require
                // normal completion of both prepare() and postInitialise() when Decisions is active.
                boolean prepared = isPrepared(mixinConfig)
                        && (!Decisions.installed() || Decisions.isHealthyConfig(mixinConfig));
                if (prepared && Decisions.installed()) {
                    Field members = mixinConfig.getClass().getDeclaredField("mixins");
                    members.setAccessible(true);
                    validated.addAll((List<?>) members.get(mixinConfig));
                }
                if (plugin != null && prepared) {
                    allPlugins.add(plugin.getClass().getName());
                    healthyConfigs.add(configName);
                } else {
                    // P1-2 / P1-A / R4 P1-1: PluginHandle.<init> dropped plugin = null, or
                    // prepare()/postInitialise() did not complete cleanly.
                    String declared = plugin != null ? plugin.getClass().getName()
                            : declaredPluginName(mixinConfig);
                    if (declared != null) {
                        allPlugins.add(declared);
                        failedPlugins.add(declared);
                    }
                }
            }
            // P1-A: any declared plugin config that did not survive selection + prepare
            // (e.g. MixinProcessor.selectConfigs caught Exception from onLoad/getRefMapperConfig
            // and dropped the config from Mixins.getConfigs()/selectedConfigs()) is untrusted.
            for (var entry : configs.configPlugin.entrySet()) {
                if (!healthyConfigs.contains(entry.getKey())) {
                    allPlugins.add(entry.getValue());
                    failedPlugins.add(entry.getValue());
                }
            }
            if (configs.excluded > 0) {
                for (String plugin : allPlugins) {
                    if (!ignoresTargets(plugin)) shrunkTargetsPlugins.add(plugin);
                }
            }
            exact = Decisions.settleExact(configs);
            decisions = Decisions.verdicts(allPlugins, shrunkTargetsPlugins, failedPlugins);
            Map<String, Boolean> known = new HashMap<>();
            decisions.forEach((plugin, why) -> known.put(plugin, why == null));
            invalidMixins = Decisions.failedPreparation(validated);
            configs.settle(known, invalidMixins);
            // Discard provisional guards for raw targets that were declined or remapped.
            uncertain.retainAll(configs.unwoven);
            configs.promotedTargets.clear();
            for (String target : configs.unwoven) {
                if (uncertain.add(target) && Service.owners.isLoaded(target)) count(target);
            }
            // The listed mixins' mod targets before Mixin answered (M1 selection taint).
            listedKept = new HashMap<>();
            configs.keptBy.forEach((target, mixins) -> listedKept.put(target, Set.copyOf(mixins)));
            readSelection(validated);
            decaf.rt.GameMixins.settle(configs.targetedMarks(), configs.syncedMarks());
        } catch (ReflectiveOperationException | RuntimeException e) {
            failure = "reading Mixin's selection: " + Weaving.describe(e);
            throw new IllegalStateException(failure, e);
        }
        // P1-1 / P2-5: a config added in code (Mixins.addConfiguration) not registered before
        // selection — or any call to Mixins.addConfiguration during start() — makes every class
        // uncertain, whether or not anything was counted.
        try {
            for (Object mixinConfig : selectedConfigs()) {
                String configName = ((IMixinConfig) mixinConfig).getName();
                if (selectionGlobal == null && !registeredBefore.contains(configName)) {
                    selectionGlobal = "config " + configName + " was added during selection";
                    break;
                }
            }
        } catch (ReflectiveOperationException | RuntimeException e) {
            selectionGlobal = "reading the selection's configs: " + Weaving.describe(e);
        }
        synchronized (this) {
            if (lateAddedDuringSelection && selectionGlobal == null) {
                selectionGlobal = "Mixins.addConfiguration was called during selection";
            }
        }
        // A refused ask (M1), a failed plugin init (P1-2), a plugin whose acceptTargets saw shrunk
        // target sets (P2-1), an unbalanced window / unreadable hierarchy / uninstalled Decisions
        // (P2-4) leaves decisions untrusted even if no host call was counted.
        boolean countedDuringSelection = countedHere() - exact != counted || !Decisions.refusedAsks.isEmpty();
        if (countedDuringSelection) selectionCounted = true;
        boolean hasUntrustedPlugin = decisions.values().stream().anyMatch(java.util.Objects::nonNull);
        if (countedDuringSelection || !shrunkTargetsPlugins.isEmpty() || !failedPlugins.isEmpty()
                || selectionGlobal != null || Decisions.globalTaint() != null || !Decisions.installed()
                || hasUntrustedPlugin) {
            // A plugin decided after a counted call, load, failed init, or shrunk acceptTargets:
            // which mixins it selected is unknown, so every class they may target is. M1: only the
            // mixins of the plugins the taint is attributed to (and plugins sharing their jars);
            // every candidate when taint cannot be attributed or a tainted plugin may add getMixins().
            try {
                selectionTainted.addAll(selectionTaint(shrunkTargetsPlugins, failedPlugins));
            } catch (ReflectiveOperationException | RuntimeException e) {
                selectionGlobal = "reading the selection's plugins: " + Weaving.describe(e);
                selectionTainted.addAll(candidates);
            }
        }
        checkH5aExtension();
        synchronized (this) {
            if (selectionGlobal == null && (lateAddedDuringSelection || Mixins.getUnvisitedCount() > 0)) {
                selectionGlobal = "Mixins.addConfiguration was called during selection";
            }
            if (selectionGlobal == null && !Decisions.installed()
                    && (referenceMappers == null || hasNonDefaultRefmap)) {
                selectionGlobal = "cannot verify remapped targets without the audited Mixin build";
            }
            // Discover unreadable rows before enabling any fast path. The very same snapshot
            // drives the Java guards and the host handover, even if no plugin ran.
            decisionRows = decisionSnapshot();
            if (selectionGlobal != null) selectionTainted.addAll(candidates);
            for (String target : selectionTainted) {
                if (uncertain.add(target) && !configs.unwovenParents.contains(target)
                        && (Service.owners.isLoaded(target) || isKnotParentTarget(target))) {
                    count(target);
                }
            }
            // A parent library can use the class without going through the mod loader.
            for (String target : configs.unwovenParents) {
                count(target);
                decaf.rt.sandbox.RealLoads.library(target);
            }
            started = true;
            applicationCode = readApplicationCode();
        }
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

    @Override
    public String[] applicationCode() {
        return applicationCode.clone();
    }

    /** What was registered with Mixin when selection ended, whether or not a game Mixin can use it. */
    private volatile Set<String> registeredCode;

    @Override
    public boolean lateApplicationCode() {
        Set<String> before = registeredCode;
        // During selection the list is still to be read. A failed one supplies no class.
        if (!started) return false;
        if (before == null || selectedLate) return true;
        try {
            var now = new java.util.HashSet<String>();
            List<Object> live = liveExtensions(false);
            if (live == null) return true;
            ApplicationCode.registered(live, true, now);
            return !before.containsAll(now);
        } catch (ReflectiveOperationException | RuntimeException unknown) {
            return true;
        }
    }

    private String[] readApplicationCode() {
        List<Object> live = liveExtensions(false);
        if (live == null || !configs.misread.isEmpty()) return new String[]{"?"};
        try {
            var registered = new java.util.HashSet<String>();
            ApplicationCode.registered(live, true, registered);
            registeredCode = registered;
            var rows = new java.util.LinkedHashSet<String>();
            Set<String> game = new java.util.HashSet<>(nonModCompanions);
            for (var row : configs.leftOut) game.add(row.config());
            for (Object selected : selectedConfigs()) {
                var config = (IMixinConfig) selected;
                if (config.getPlugin() == null || !game.contains(Configs.normalizePath(config.getName()))) continue;
                ApplicationCode.plugin(config.getPlugin().getClass(), rows);
            }
            ApplicationCode.registered(live, !game.isEmpty(), rows);
            rows.addAll(configs.applicationCode);
            return rows.toArray(String[]::new);
        } catch (ReflectiveOperationException | RuntimeException unknown) {
            return new String[]{"?"};
        }
    }

    private boolean hasNonBuiltinExtension() {
        List<Object> live = liveExtensions(false);
        return live == null || !live.isEmpty();
    }

    // setAccessible needs a Java caller. The bridge supplies only the two
    // audited MixinSquared registrars and verifies the returned instances.
    private static java.util.Collection<?> registered(String registrar, String field)
            throws ReflectiveOperationException {
        Field set = Class.forName(registrar, true, Service.loader).getDeclaredField(field);
        set.setAccessible(true);
        return new ArrayList<>((java.util.Collection<?>) set.get(null));
    }

    // Also read by the entity bridge. An unreadable list cannot justify
    // pinned initializer or builder behavior.
    private static List<Object> liveExtensions() {
        return liveExtensions(true);
    }

    private static List<Object> liveExtensions(boolean requireRegistry) {
        List<Object> out = new ArrayList<>();
        if (!(Service.transformer instanceof org.spongepowered.asm.mixin.transformer.IMixinTransformer mt)) {
            return requireRegistry ? null : out;
        }
        Object extRegistry = mt.getExtensions();
        if (extRegistry == null) return requireRegistry ? null : out;
        ClassLoader builtinLoader = MixinBootstrap.class.getClassLoader();
        for (String fieldName : new String[] {"extensions", "activeExtensions"}) {
            try {
                Field f = extRegistry.getClass().getDeclaredField(fieldName);
                f.setAccessible(true);
                Object raw = f.get(extRegistry);
                if (!(raw instanceof List<?> list)) {
                    if (requireRegistry) return null;
                    continue;
                }
                for (Object ext : list) {
                    if (ext == null) {
                        if (requireRegistry) return null;
                        continue;
                    }
                    Class<?> cls = ext.getClass();
                    String name = cls.getName();
                    boolean builtin = cls.getClassLoader() == builtinLoader
                            && (name.startsWith("org.spongepowered.asm.mixin.")
                                    || name.startsWith("com.llamalad7.mixinextras."));
                    if (!builtin) out.add(ext);
                }
            } catch (ReflectiveOperationException e) {
                // Fail closed: if we cannot inspect Extensions, assume non-builtin may be active.
                return null;
            }
        }
        return out;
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
    private void readSelection(Set<Object> validated) throws ReflectiveOperationException {
        Map<String, java.util.TreeSet<String>> kept = new java.util.LinkedHashMap<>();
        List<Object> selected = selectedConfigs();
        selectedRead = selected.size();
        Map<String, IReferenceMapper> mappers = new HashMap<>();
        boolean nonDefaultRefmap = false;
        boolean mappersOk = true;
        selectedOther.clear();
        selectedTargets.clear();
        removedByAcceptTargets.clear();
        for (Object mixinConfig : selected) {
            // M1 (P1-1): record every mixin Mixin selected in every selected config — plugin
            // companions (getMixins), plugin-less configs, and late-added configs alike. Read from
            // what Mixin declared (Decisions.declaredBy) so a mixin whose target Decaf has no shim
            // for is still captured, and fall back to pendingMixins/mixins when Decisions is off.
            var config = (IMixinConfig) mixinConfig;
            Object pluginObj = config.getPlugin();
            String pluginName = pluginObj != null ? pluginObj.getClass().getName()
                    : java.util.Objects.requireNonNullElse(declaredPluginName(mixinConfig), "");
            if (mappersOk) {
                try {
                    Method getter = mixinConfig.getClass().getDeclaredMethod("getReferenceMapper");
                    getter.setAccessible(true);
                    IReferenceMapper mapper = (IReferenceMapper) getter.invoke(mixinConfig);
                    if (mapper != null) {
                        mappers.put(Configs.normalizePath(config.getName()), mapper);
                        if (!mapper.isDefault()) nonDefaultRefmap = true;
                    } else {
                        mappersOk = false;
                    }
                } catch (ReflectiveOperationException | RuntimeException e) {
                    mappersOk = false;
                }
            }
            for (String companion : Decisions.companions(config.getPlugin())) {
                String mixin = config.getMixinPackage() + companion;
                if (!configs.declaringConfigs.containsKey(mixin)) {
                    selectedOther.putIfAbsent(mixin, pluginName);
                    configs.declaringConfigs.computeIfAbsent(mixin, k -> new java.util.LinkedHashSet<>())
                            .add(Configs.normalizePath(config.getName()));
                }
            }
            for (String mixin : Decisions.declaredBy(config.getName())) {
                if (!configs.pluginOf.containsKey(mixin)) {
                    selectedOther.putIfAbsent(mixin, pluginName);
                }
            }
            // P2-3: inspect prepared + mixinMapping so targets removed from myTargets by
            // acceptTargets are excluded from kept/selectedTargets and effectiveDecided() while
            // preserving unshimmed companion targets not present in getTargetClasses().
            Field preparedField = mixinConfig.getClass().getDeclaredField("prepared");
            preparedField.setAccessible(true);
            boolean prepared = preparedField.getBoolean(mixinConfig);
            Map<Object, Set<String>> mappedByInfo = null;
            if (prepared) {
                Field mappingField = mixinConfig.getClass().getDeclaredField("mixinMapping");
                mappingField.setAccessible(true);
                Map<String, List<Object>> mixinMapping = (Map<String, List<Object>>) mappingField.get(mixinConfig);
                mappedByInfo = new java.util.IdentityHashMap<>();
                for (var mapEntry : mixinMapping.entrySet()) {
                    String targetBinary = mapEntry.getKey().replace('/', '.');
                    List<Object> list = mapEntry.getValue();
                    if (list == null) continue;
                    for (Object mappedInfo : list) {
                        mappedByInfo.computeIfAbsent(mappedInfo, k -> new java.util.LinkedHashSet<>()).add(targetBinary);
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
                if (!configs.pluginOf.containsKey(mixin.getClassName())) {
                    selectedOther.putIfAbsent(mixin.getClassName(), pluginName);
                }
                Set<String> mapped = mappedByInfo == null ? null : mappedByInfo.getOrDefault(info, Set.of());
                var infoTargets = selectedTargets.computeIfAbsent(mixin.getClassName(), k -> new java.util.TreeSet<>());
                List<String> activeTargetClasses = new ArrayList<>();
                for (String target : mixin.getTargetClasses()) {
                    String binary = target.replace('/', '.');
                    if (mapped != null && !mapped.contains(binary)) {
                        removedByAcceptTargets
                                .computeIfAbsent(mixin.getClassName(), k -> new java.util.LinkedHashSet<>())
                                .add(binary);
                        continue;
                    }
                    // Only a validated mapping that survived acceptTargets can miss its weave.
                    // A load after removal says nothing about this mixin's remaining targets.
                    if (validated.contains(info) && Service.owners.isLoaded(binary)
                            && Service.owners.owner(binary) == Weaving.MOD) {
                        earlyTargets.computeIfAbsent(mixin.getClassName(), k -> new java.util.TreeSet<>()).add(binary);
                    }
                    infoTargets.add(binary);
                    activeTargetClasses.add(target);
                }
                // Realpack-r20: a plugin's mixin is one Fabric applies too (Configs.auditMixins).
                if (!configs.auditMixins.containsKey(mixin.getClassName())) {
                    Object id = ((org.spongepowered.asm.mixin.extensibility.IMixinConfig) mixinConfig)
                            .getDecoration(FabricUtil.KEY_MOD_ID);
                    configs.opaqueMixins.add(mixin.getClassName());
                    configs.auditMixins.put(mixin.getClassName(), Map.entry(
                            id == null ? "?" : id.toString(), List.copyOf(activeTargetClasses)));
                }
                List<String> modTargets = new ArrayList<>();
                boolean partial = false;
                for (String target : activeTargetClasses) {
                    String name = target.replace('/', '.');
                    // Ownership first, as in Configs.weaves: a mod's class in a game package
                    // is the mod's.
                    int owner = Service.owners.owner(name);
                    if (owner != Weaving.MOD && (Configs.isGame(name) || owner == Weaving.PARENT)) {
                        partial = true;
                        selectedNonModTarget = true;
                        nonModCompanions.add(Configs.normalizePath(config.getName()));
                        if (Configs.isGame(name)) {
                            configs.gameTarget(configs.auditMixins.get(mixin.getClassName()).getKey(),
                                    mixin.getClassName(), name);
                        }
                        if (owner == Weaving.PARENT && !Configs.isGame(name) && Configs.knotTransforms(name)) {
                            configs.unwovenParents.add(name);
                        }
                    } else {
                        modTargets.add(name);
                    }
                }
                for (String target : modTargets) {
                    kept.computeIfAbsent(target, t -> new java.util.TreeSet<>()).add(mixin.getClassName());
                    if (partial && uncertain.add(target) && Service.owners.isLoaded(target)) count(target);
                }
            }
        }
        this.referenceMappers = mappersOk ? mappers : null;
        this.hasNonDefaultRefmap = nonDefaultRefmap;
        decaf.rt.GameMixins.install(configs.missing);
        candidates.addAll(configs.keptBy.keySet());
        candidates.addAll(kept.keySet());
        configs.keptBy.clear();
        configs.keptBy.putAll(kept);
        uncertain.addAll(configs.unwovenParents);
    }

    /** P1-1 / P2-2: reference mappers of selected configs read in {@link #readSelection}, or null if unreadable. */
    private Map<String, IReferenceMapper> referenceMappers;
    /** P2-2: whether any selected config has a non-default reference mapper. */
    private boolean hasNonDefaultRefmap;
    /** P2-3: per mixin class, resolved targets removed from {@code MixinConfig.mixinMapping} by {@code acceptTargets}. */
    private final Map<String, Set<String>> removedByAcceptTargets = new java.util.LinkedHashMap<>();

    /** P1-2 / P1-C: read {@code MixinConfig.pluginClassName} reflectively (null if absent or unreadable). */
    private static String readPluginClassName(Object mixinConfig) {
        try {
            Field f = mixinConfig.getClass().getDeclaredField("pluginClassName");
            f.setAccessible(true);
            Object raw = f.get(mixinConfig);
            if (raw instanceof String s && !s.isEmpty()) return s;
        } catch (ReflectiveOperationException | RuntimeException ignored) {
            // Fall through when MixinConfig shape differs.
        }
        return null;
    }

    /** P1-A: read {@code MixinConfig.prepared} reflectively (false if unreadable, failing closed). */
    private static boolean isPrepared(Object mixinConfig) {
        try {
            Field f = mixinConfig.getClass().getDeclaredField("prepared");
            f.setAccessible(true);
            return f.getBoolean(mixinConfig);
        } catch (ReflectiveOperationException | RuntimeException ignored) {
            return false;
        }
    }

    /** P1-2: declared plugin class name for a selected config (direct or inherited via parent). */
    private String declaredPluginName(Object mixinConfig) {
        String name = Configs.normalizePath(((IMixinConfig) mixinConfig).getName());
        if (Configs.MIXINEXTRAS_CONFIG.equals(name)) return null;
        String declared = configs.configPlugin.get(name);
        if (declared != null) return declared;
        return readPluginClassName(mixinConfig);
    }

    /** R4 P3-2: whether {@code binary} is a parent library class Knot would transform. */
    private static boolean isKnotParentTarget(String binary) {
        return Service.owners.owner(binary) == Weaving.PARENT
                && !Configs.isGame(binary) && Configs.knotTransforms(binary);
    }

    /** P1-B: record a tainted non-game / mod / Knot-transformed parent target in both candidates and out. */
    private void addTaintedCandidate(String binary, Set<String> out) {
        int owner = Service.owners.owner(binary);
        if (owner == Weaving.MOD || (!Configs.isGame(binary) && owner != Weaving.PARENT)
                || (owner == Weaving.PARENT && !Configs.isGame(binary) && Configs.knotTransforms(binary))) {
            candidates.add(binary);
            out.add(binary);
        }
    }

    /** P2-3: {@link Decisions#decided} with targets removed by {@code acceptTargets} subtracted. */
    private List<String> effectiveDecided(String mixin) {
        List<String> targets = Decisions.decided(mixin);
        if (targets == null) return null;
        Set<String> removed = removedByAcceptTargets.get(mixin);
        if (removed == null || removed.isEmpty()) return targets;
        List<String> out = new ArrayList<>(targets.size());
        for (String target : targets) {
            if (!removed.contains(target.replace('/', '.'))) out.add(target);
        }
        return out;
    }

    /**
     * M1 (P1-1): each selected mixin outside {@link Configs#pluginOf} — a config plugin's
     * {@code getMixins} companion (mapped to that plugin's class), a plugin-less config's mixin
     * (mapped to {@code ""}), or a late-added config's mixin.
     */
    private final Map<String, String> selectedOther = new java.util.LinkedHashMap<>();

    /** M1 (P1-1): target classes Mixin's {@code IMixinInfo} kept, fallback when Decisions is off. */
    private final Map<String, Set<String>> selectedTargets = new java.util.LinkedHashMap<>();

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
    private Set<String> selectionTaint(Set<String> shrunkTargetsPlugins, Set<String> failedPlugins)
            throws ReflectiveOperationException {
        Set<String> served = registeredBefore;
        List<Object> selected = selectedConfigs();
        String global = selectionGlobal != null ? selectionGlobal : Decisions.globalTaint();
        Map<String, Object> pluginOfConfig = new HashMap<>();
        Set<String> plugins = new java.util.TreeSet<>(configs.pluginOf.values());
        configs.pluginsOf.values().forEach(plugins::addAll);
        plugins.addAll(configs.configPlugin.values());
        plugins.addAll(failedPlugins);
        for (Object mixinConfig : selected) {
            var config = (IMixinConfig) mixinConfig;
            if (global == null && !served.contains(config.getName())) {
                global = "config " + config.getName() + " was added during selection";
            }
            if (Configs.MIXINEXTRAS_CONFIG.equals(Configs.normalizePath(config.getName()))) continue;
            Object plugin = config.getPlugin();
            String pluginName = plugin != null ? plugin.getClass().getName()
                    : declaredPluginName(mixinConfig);
            if (pluginName != null) {
                plugins.add(pluginName);
                pluginOfConfig.put(config.getName(), pluginName);
            }
        }
        // Even when all classes are uncertain, collect known remapped targets. A declined
        // parent library target may never pass through this loader to be counted by loaded().
        if (global != null) {
            selectionGlobal = global;
        } else {
            taintedPlugins = Decisions.tainted(plugins, shrunkTargetsPlugins, failedPlugins);
        }
        if (global == null && !Decisions.installed()) {
            for (String plugin : plugins) {
                taintedPlugins.putIfAbsent(plugin, "not asked (sponge-mixin build is not the audited one)");
            }
        }
        // The mixins Decaf knows of a tainted plugin are its configs' listed ones and the
        // companions it named in this run. On Fabric it may name others, whose targets no one
        // here has seen, so only a plugin that never names any keeps the taint to its targets.
        for (String plugin : taintedPlugins.keySet()) {
            if (listsEveryMixin(plugin)) continue;
            String why = taintedPlugins.get(plugin);
            selectionGlobal = Decisions.window.counted.containsKey(plugin)
                    ? plugin + " counted, and its getMixins may name mixins Decaf did not see"
                    : plugin + " (" + why + "), and its getMixins may name mixins Decaf did not see";
            break;
        }
        Set<String> mixins = new java.util.LinkedHashSet<>();
        if (global != null) mixins.addAll(configs.declaringConfigs.keySet());
        Map<String, Set<String>> taintedPluginMixins = new java.util.LinkedHashMap<>();
        configs.pluginsOf.forEach((mixin, mixinPlugins) -> {
            for (String plugin : mixinPlugins) {
                if (taintedPlugins.containsKey(plugin)) {
                    mixins.add(mixin);
                    taintedPluginMixins.computeIfAbsent(plugin, k -> new java.util.HashSet<>()).add(mixin);
                }
            }
        });
        configs.declaringConfigs.forEach((mixin, cfgPaths) -> {
            for (String cfgPath : cfgPaths) {
                String plugin = configs.configPlugin.get(cfgPath);
                if (plugin != null && taintedPlugins.containsKey(plugin)) {
                    mixins.add(mixin);
                    taintedPluginMixins.computeIfAbsent(plugin, k -> new java.util.HashSet<>()).add(mixin);
                }
            }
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
                    taintedPluginMixins.computeIfAbsent(plugin, k -> new java.util.HashSet<>()).add(mixin.getClassName());
                    for (String target : mixin.getTargetClasses()) {
                        String binary = target.replace('/', '.');
                        selectionTargets.add(binary);
                        addTaintedCandidate(binary, out);
                    }
                }
            }
        }
        // P2-A: a tainted plugin whose getRefMapperConfig() is not provably constant may choose a
        // different refmap on Fabric, remapping its soft string targets to classes Decaf did not see.
        // A pure constant String literal (e.g. ModernFix's `return "modernfix.refmap.json";`) is
        // safe only when the plugin completed onSelect() cleanly so Mixin already attached that
        // exact refmap; a failed plugin (never reached getRefMapperConfig()) must be constantly null.
        for (var entry : taintedPluginMixins.entrySet()) {
            if (selectionGlobal != null) break;
            String plugin = entry.getKey();
            boolean safeRefMapper = failedPlugins.contains(plugin)
                    ? alwaysNullRefMapper(plugin)
                    : staticRefMapper(plugin);
            if (safeRefMapper) continue;
            boolean anySoft = false;
            for (String mixin : entry.getValue()) {
                if (configs.hasSoftTargets(mixin)) {
                    anySoft = true;
                    break;
                }
            }
            if (!anySoft) continue;
            String why = taintedPlugins.get(plugin);
            selectionGlobal = Decisions.window.counted.containsKey(plugin)
                    ? plugin + " counted, and its getRefMapperConfig may remap soft targets differently"
                    : plugin + " (" + why + "), and its getRefMapperConfig may remap soft targets differently";
            break;
        }
        for (String mixin : mixins) {
            // P1-1 / P1-B / R4 P1-3: remap soft string targets through each declaring config's
            // IReferenceMapper and include every remapped target Mixin passed to shouldApplyMixin,
            // updating both selectionTargets and out/candidates. On an unreadable target/mapper,
            // set selectionGlobal but keep iterating remaining mixins so out/candidates are complete.
            List<String> listed = configs.remappedTargets(mixin, referenceMappers);
            if (listed == null) {
                selectionTargets.add("?");
                if (selectionGlobal == null) {
                    selectionGlobal = "reading remapped targets of " + mixin;
                }
            } else {
                for (String target : listed) {
                    String binary = target.replace('/', '.');
                    selectionTargets.add(binary);
                    addTaintedCandidate(binary, out);
                }
            }
            for (String target : Decisions.asked(mixin)) {
                String binary = target.replace('/', '.');
                selectionTargets.add(binary);
                addTaintedCandidate(binary, out);
            }
            List<String> decided = effectiveDecided(mixin);
            if (decided != null) {
                for (String target : decided) {
                    String binary = target.replace('/', '.');
                    selectionTargets.add(binary);
                    addTaintedCandidate(binary, out);
                }
            }
        }
        listedKept.forEach((target, listed) -> {
            for (String mixin : listed) if (mixins.contains(mixin)) out.add(target);
        });
        configs.keptBy.forEach((target, kept) -> {
            for (String mixin : kept) if (mixins.contains(mixin)) out.add(target);
        });
        if (selectionGlobal != null) {
            out.addAll(candidates);
        }
        return out;
    }

    /** Whether a count during {@link #start} made {@code name} (a candidate) uncertain. */
    private boolean tainted(String name) {
        return selectionGlobal != null || selectionTainted.contains(name);
    }

    @Override
    public boolean selectionUncertain(String name) {
        String binary = name.replace('/', '.');
        return !started || failure != null || selectedLate || Mixins.getUnvisitedCount() > 0
                || tainted(binary) || selectionTargets.contains(binary)
                || selectionTargets.contains("?");
    }

    @Override
    public boolean selectionBounded() {
        return started && failure == null && !selectedLate && Mixins.getUnvisitedCount() == 0
                && selectionGlobal == null && !selectionTargets.contains("?");
    }

    @Override
    public synchronized void noteLateConfig() {
        if (!started) {
            lateAddedDuringSelection = true;
            return;
        }
        boolean first = !selectedLate;
        selectedLate = true;
        if (first) publishDecisions();
    }

    @Override
    public boolean hasExcludedMixins() {
        return configs.excluded > 0;
    }

    /** P2-5: push the current selection handover to the Rust host (`Counted.decided`), serialized. */
    @Override
    public synchronized void publishDecisions() {
        if (!decaf.rt.mixin.Counted.isBound()) return;
        String[] rows = pluginDecisions();
        if (rows != null) decaf.rt.mixin.Counted.decided(rows);
    }

    /** P2-5: mod code called {@code Mixins.addConfiguration} while {@link #start} was running. */
    private boolean lateAddedDuringSelection;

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
                readSelection(Set.of());
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
            for (String target : configs.keptBy.keySet()) {
                if (!keptBefore.contains(target) && uncertain.add(target) && Service.owners.isLoaded(target)) {
                    count(target);
                }
            }
            for (String target : configs.unwovenParents) {
                if (!parentsBefore.contains(target)) count(target);
            }
            Service.owners.reselected(keptTargets());
            // P1-1: hand over the updated (now globally uncertain) selection to the host.
            publishDecisions();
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
        // The weave ran a counted call, or selection was tainted and this class is woven: the
        // bytes may differ from Fabric's. loaded() counts this load and every later one.
        if (changed || ((selectionCounted || !taintedPlugins.isEmpty() || selectionGlobal != null)
                && out != bytes && tainted(name))) uncertain.add(name);
        return out;
    }

    @Override
    public synchronized String[] gameFileHooks() {
        if (!started || failure != null) return new String[]{"?"};
        try {
            return configs.gameFileHooks(h5aExtensionCounted, Configs.mappers(selectedConfigs()));
        } catch (ReflectiveOperationException | RuntimeException unknown) {
            return new String[]{"?"};
        }
    }

    // The entity bridge pins the live plugin separately. A failed plugin
    // construction or unreadable/defaulted refmap must not look plugin-free.
    private boolean entityConfigKnown(IMixinConfig config) throws ReflectiveOperationException {
        return entityConfigRead(config) && mapping(config) == null;
    }

    // The bridge pins the file, so the names it maps are the ones a proof has read.
    private boolean entityConfigMaps(IMixinConfig config, String refmap) throws ReflectiveOperationException {
        return entityConfigRead(config) && refmap.equals(configField(config, "refMapperConfig"))
                && configField(config, "refMapperWrapper") == null
                && configField(config, "refMapper") instanceof ReferenceMapper mapper
                && mapper.getClass() == ReferenceMapper.class && !mapper.isDefault();
    }

    private boolean entityConfigRead(IMixinConfig config) throws ReflectiveOperationException {
        String name = Configs.normalizePath(config.getName());
        String declared = (String) configField(config, "pluginClassName");
        String actual = config.getPlugin() == null ? null : config.getPlugin().getClass().getName();
        return !configs.misread.containsKey(name)
                && java.util.Objects.equals(actual, declared == null || declared.isEmpty() ? null : declared);
    }

    // Two ModernFix Mixins that a proof takes as one vote. The bridge pins the config, the plugin and the
    // classes that decide. Left are how Mixin read that config and what the plugin's own list has now.
    // A false isRequired also covers -Dmixin.ignoreRequired=true. An exception refuses.
    private synchronized boolean entityVoteShared(String config, String first, String second)
            throws ReflectiveOperationException {
        if (!started || failure != null || selectedLate) return false;
        IMixinConfig voted = null;
        for (Object selected : selectedConfigs()) {
            var candidate = (IMixinConfig) selected;
            if (!config.equals(Configs.normalizePath(candidate.getName()))) continue;
            if (voted != null) return false;
            voted = candidate;
        }
        if (voted == null || !entityConfigKnown(voted) || !voted.isRequired() || voted.getPlugin() == null) {
            return false;
        }
        // Two configs name this plugin. The first instance has the options, and both ask it.
        Class<?> plugin = voted.getPlugin().getClass();
        Object voting = plugin.getField("instance").get(null);
        if (voting == null || voting.getClass() != plugin) return false;
        Object options = plugin.getField("config").get(voting);
        if (options == null || !(configField(options, "mixinsMissingMods") instanceof Map<?, ?> refused)) return false;
        // Mixin ends the package with a dot. The plugin's list has the rest of the name.
        String root = voted.getMixinPackage();
        for (String mixin : List.of(first, second)) {
            if (!configs.declaring(mixin).equals(Set.of(config)) || invalidMixins.contains(mixin)
                    || earlyTargets.containsKey(mixin) || !root.endsWith(".") || !mixin.startsWith(root)
                    || refused.containsKey(mixin.substring(root.length()))) return false;
        }
        // What the plugin answered here may rest on a counted call, but it answered alike.
        List<String> kept = Decisions.decided(first);
        return kept != null && kept.equals(Decisions.decided(second));
    }

    // sponge-mixin 0.17.5, EnumExtension.validate: an enum Mixin of a config below 0.17.1 throws.
    @Override
    public synchronized boolean appliesEnumExtension(String mixin) {
        Set<String> declaring = configs.declaring(mixin);
        if (!started || failure != null || declaring.isEmpty()) return false;
        try {
            int found = 0;
            for (Object selected : selectedConfigs()) {
                var config = (IMixinConfig) selected;
                if (!declaring.contains(Configs.normalizePath(config.getName()))) continue;
                if (FabricUtil.getCompatibility(config) < FabricUtil.COMPATIBILITY_0_17_1) return false;
                found++;
            }
            return found == declaring.size();
        } catch (ReflectiveOperationException | RuntimeException unknown) {
            return false;
        }
    }

    /**
     * E1 (docs/hotspot/mixin.md, "State graph Mixins that change no answer"): what governs a
     * Mixin's application besides its own class, for every config Mixin holds: the ones Decaf
     * served, their {@code parent} configs and any a mod added with
     * {@code Mixins.addConfiguration}. Read from Mixin's prepared configs, not from files: a JSON
     * array of {@code {name, package, plugin, refmap}}, where {@code plugin} is the declared
     * plugin class (null: none; Mixin may have failed to construct it) and {@code refmap} is null
     * only when Mixin maps no name. {@code refmap_sha256} is added when that file's text is known to
     * be all it maps by ({@link #mappingDigest}). A config that is not known has {@code unknown}
     * (why) instead.
     * {@code null} when selection did not finish or Mixin's configs cannot be read.
     */
    private String governance() {
        if (!started || failure != null) return "null";
        try {
            var out = new StringBuilder("[");
            for (Object config : selectedConfigs()) {
                if (out.length() > 1) out.append(',');
                String name = ((IMixinConfig) config).getName();
                out.append("{\"name\":").append(quoted(name));
                String unknown = configs.misread.get(name);
                if (unknown != null) {
                    out.append(",\"unknown\":").append(quoted(unknown)).append('}');
                    continue;
                }
                String plugin = (String) configField(config, "pluginClassName");
                if (plugin != null && plugin.isEmpty()) plugin = null;
                var instance = ((IMixinConfig) config).getPlugin();
                if (instance != null && !instance.getClass().getName().equals(plugin)) {
                    out.append(",\"unknown\":\"it runs another plugin than it names\"}");
                    continue;
                }
                String pkg = (String) configField(config, "mixinPackage");
                pkg = pkg == null ? "" : pkg.replace('/', '.');
                while (pkg.endsWith(".")) pkg = pkg.substring(0, pkg.length() - 1);
                // Mixin prepares no mixin of a config without a package, and gives it no mapper.
                out.append(",\"package\":").append(pkg.isEmpty() ? "null" : quoted(pkg));
                out.append(",\"plugin\":").append(plugin == null ? "null" : quoted(plugin));
                String refmap = pkg.isEmpty() ? null : mapping(config);
                out.append(",\"refmap\":").append(refmap == null ? "null" : quoted(refmap));
                String digest = refmap == null ? null : mappingDigest(config);
                if (digest != null) out.append(",\"refmap_sha256\":").append(quoted(digest));
                out.append('}');
            }
            return out.append(']').toString();
        } catch (ReflectiveOperationException | RuntimeException unknown) {
            return "null";
        }
    }

    /**
     * The refmap {@code config}'s mapper came from, or null when it maps nothing. The name is the
     * config's own, else its plugin's ({@code getRefMapperConfig}), else
     * {@code mixin.refmap.json}, and Mixin answers its empty mapper both for a refmap that is not
     * there and for one it failed to read. Only the first maps nothing on real Fabric too.
     */
    private static String mapping(Object config) throws ReflectiveOperationException {
        Object mapper = configField(config, "refMapper");
        String name = (String) configField(config, "refMapperConfig");
        if (mapper == null || mapper.getClass() != ReferenceMapper.class || name == null
                || configField(config, "refMapperWrapper") != null) {
            return name == null ? "?" : name;
        }
        return ((ReferenceMapper) mapper).isDefault() && !Service.holds(name) ? null : name;
    }

    /**
     * The SHA-256 of the refmap {@code config} maps by, or null unless Mixin's plain mapper read it
     * from the mods' jars and nothing wraps or replaces that mapper.
     */
    private static String mappingDigest(Object config) throws ReflectiveOperationException {
        Object mapper = configField(config, "refMapper");
        String name = (String) configField(config, "refMapperConfig");
        if (mapper == null || mapper.getClass() != ReferenceMapper.class || name == null
                || ((ReferenceMapper) mapper).isDefault() || configField(config, "refMapperWrapper") != null) {
            return null;
        }
        return Service.modDigest(name);
    }

    private static Object configField(Object config, String name) throws ReflectiveOperationException {
        Field field = config.getClass().getDeclaredField(name);
        field.setAccessible(true);
        return field.get(config);
    }

    private static String quoted(String text) {
        return '"' + json(text) + '"';
    }

    private String[] auditRows;
    private Set<String> invalidMixins = Set.of();
    private final Map<String, Set<String>> earlyTargets = new HashMap<>();
    private String[] decisionRows;

    @Override
    public synchronized String[] pluginDecisions() {
        if (!started || failure != null) return null;
        if (selectedLate || Mixins.getUnvisitedCount() > 0) return decisionSnapshot();
        return decisionRows.clone();
    }

    private String[] decisionSnapshot() {
        boolean global = selectionGlobal != null || selectedLate || Mixins.getUnvisitedCount() > 0;
        Set<String> covered = new java.util.TreeSet<>();
        List<String> rows = buildDecisionRows(global, covered);
        if (!global && selectionGlobal != null) {
            // An unreadable declaration invalidates earlier known rows too.
            rows = buildDecisionRows(true, covered);
        }
        if (!started) {
            for (String target : covered) {
                selectionTargets.add(target);
                addTaintedCandidate(target, selectionTainted);
            }
        }
        return rows.toArray(String[]::new);
    }

    private List<String> buildDecisionRows(boolean allUncertain, Set<String> coveredUncertain) {
        List<String> rows = new ArrayList<>(configs.pluginOf.size() + selectedOther.size() + 8);
        if (allUncertain) {
            rows.add("*\tglobal");
        }
        Set<String> emitted = new java.util.HashSet<>();
        // 1. Every listed mixin of a plugin config.
        for (String mixin : configs.pluginOf.keySet()) {
            emitted.add(mixin);
            boolean known = !allUncertain && configs.settled.contains(mixin);
            rows.add(decisionRow(mixin, known, coveredUncertain));
        }
        // 2. Every other mixin Mixin selected (companions, plugin-less configs, late configs).
        for (var entry : selectedOther.entrySet()) {
            String mixin = entry.getKey();
            if (!emitted.add(mixin)) continue;
            String plugin = entry.getValue();
            boolean known = !allUncertain && (plugin.isEmpty()
                    || (decisions.containsKey(plugin) && decisions.get(plugin) == null));
            rows.add(decisionRow(mixin, known, coveredUncertain));
        }
        // 3. P2-2: declared mixins Mixin never prepared/selected (e.g. wrong @env, rejected, or
        // uninstalled Decisions) are never certain: always emit known = false (and fail closed
        // globally if their remapped targets cannot be read).
        for (String mixin : configs.declaringConfigs.keySet()) {
            if (!emitted.add(mixin)) continue;
            rows.add(decisionRow(mixin, false, coveredUncertain));
        }
        // 4. Target-level uncertainty for targets not already covered by an uncertain mixin row
        // (including targets with no mixin rows at all).
        if (!allUncertain) {
            var extraUncertain = new java.util.TreeSet<String>(selectionTargets);
            extraUncertain.addAll(selectionTainted);
            extraUncertain.remove("?");
            for (String target : extraUncertain) {
                if (!coveredUncertain.contains(target)) {
                    rows.add("?\t" + target);
                }
            }
        }
        return rows;
    }

    /**
     * One {@link #pluginDecisions} row: when {@code known}, exact targets from Mixin (with any
     * {@code acceptTargets} removals subtracted, never raw unremapped config targets); when
     * uncertain, the union of all remapped/observed targets so no target is lost, recorded in
     * {@code coveredUncertain}. Sets {@link #selectionGlobal} if an uncertain declared mixin's
     * targets or refmap cannot be read.
     */
    private String decisionRow(String mixin, boolean known, Set<String> coveredUncertain) {
        if (known && !invalidMixins.contains(mixin)) {
            List<String> targets = effectiveDecided(mixin);
            if (targets == null && !Decisions.installed()) {
                Set<String> kept = selectedTargets.get(mixin);
                if (kept != null) targets = new ArrayList<>(kept);
            }
            if (targets != null) {
                // The selection is exact, but these mappings missed their weave. A whole-mixin
                // fallback would restore removed targets and taint siblings that can still weave.
                Set<String> early = earlyTargets.get(mixin);
                if (early != null) {
                    coveredUncertain.addAll(early);
                    return mixin + "\tearly\t" + String.join(",", targets) + "\t" + String.join(",", early);
                }
                return mixin + "\t1\t" + String.join(",", targets);
            }
        }
        var union = new java.util.TreeSet<String>();
        List<String> listed = configs.remappedTargets(mixin, referenceMappers);
        if (listed == null) {
            if (selectionGlobal == null && !selectedLate && configs.declaringConfigs.containsKey(mixin)) {
                selectionGlobal = "reading remapped targets of " + mixin;
            }
        } else {
            for (String t : listed) union.add(t.replace('/', '.'));
        }
        union.addAll(Decisions.asked(mixin));
        List<String> decided = effectiveDecided(mixin);
        if (decided != null) for (String t : decided) union.add(t.replace('/', '.'));
        Set<String> kept = selectedTargets.get(mixin);
        if (kept != null) union.addAll(kept);
        coveredUncertain.addAll(union);
        return mixin + "\t0\t" + (union.isEmpty() ? "-" : String.join(",", union));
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
        configs.keptBy.forEach((target, mixins) -> out.put(target,
                decaf.rt.sandbox.ClassInputs.digest(String.join("\n", mixins)
                        .getBytes(java.nio.charset.StandardCharsets.UTF_8))));
        return out;
    }

    @Override
    public synchronized List<Weaving.LaunchHook> launchMain(String target) {
        return launchHooks(plugins -> LaunchMain.plan(target, pluginDecisions(), configs, referenceMappers, plugins));
    }

    @Override
    public synchronized List<Weaving.LaunchHook> bootstrapTail() {
        return launchHooks(plugins -> BootstrapTail.plan(pluginDecisions(), configs, referenceMappers, plugins));
    }

    @Override
    public synchronized List<Weaving.BootstrapCallback> bootstrapCallbacks(String[] asked) {
        Map<String, List<Weaving.LaunchHook>> points = new HashMap<>();
        String[] rows = pluginDecisions();
        List<Weaving.BootstrapCallback> out = new ArrayList<>();
        for (int at = 0; at + 4 < asked.length; at += 5) {
            String target = asked[at], method = asked[at + 1], mixin = asked[at + 2], handler = asked[at + 3];
            String descriptor = asked[at + 4];
            List<Weaving.LaunchHook> hooks = points.computeIfAbsent(target + "#" + method, point ->
                    launchHooks(plugins -> BootstrapTail.plan(target, method, rows, configs, referenceMappers, plugins)));
            boolean unknown = hooks.size() == 1 && hooks.getFirst().mixin().equals("*");
            Weaving.Applies applies = Weaving.Applies.MAY;
            if (!unknown && rows != null) {
                Set<String> considered = new java.util.HashSet<>(Decisions.asked(mixin));
                List<String> kept = Decisions.decided(mixin);
                if (kept != null) for (String name : kept) considered.add(name.replace('/', '.'));
                applies = BootstrapTail.applies(rows, mixin, target, considered);
            }
            int order = 0;
            while (order < hooks.size() && !(hooks.get(order).mixin().equals(mixin)
                    && hooks.get(order).handler().equals(handler)
                    && hooks.get(order).descriptor().equals(descriptor))) order++;
            Weaving.LaunchHook hook = order < hooks.size() ? hooks.get(order)
                    : new Weaving.LaunchHook("", mixin, handler, descriptor, "", null,
                            unknown ? hooks.getFirst().left()
                                    : applies == Weaving.Applies.MISREAD ? "Mixin reads another target than " + target
                                    : "it is not at the end of " + method);
            out.add(new Weaving.BootstrapCallback(applies, order, hook));
        }
        return out;
    }

    /** {@link #selectedCallbacks} for {@link #listedRows}. */
    private List<Weaving.SelectedCallback> listedCallbacks;
    private String[] listedRows;
    private String listedUnread;

    @Override
    public synchronized List<Weaving.SelectedCallback> selectedCallbacks(Set<String> methods) {
        String[] rows = pluginDecisions();
        if (rows == null || referenceMappers == null) return List.of();
        if (listedCallbacks == null || !java.util.Arrays.equals(rows, listedRows)) {
            List<String> unread = new ArrayList<>();
            listedCallbacks = BootstrapTail.selected(rows, configs, referenceMappers, methods, unread);
            listedRows = rows;
            listedUnread = unread.isEmpty() ? null : unread.getFirst();
        }
        return listedCallbacks;
    }

    @Override
    public synchronized String selectedCallbacksUnknown() {
        if (!started || failure != null || referenceMappers == null || !Decisions.installed()) {
            return "the Mixin selection is not certain";
        }
        if (configs.incomplete()) return "a Mixin config cannot be read";
        try {
            if (selectedLate || Mixins.getUnvisitedCount() > 0 || selectedConfigCount() != selectedRead) {
                return "a Mixin config was added after the selection";
            }
        } catch (ReflectiveOperationException e) {
            return "Mixin's configs cannot be read";
        }
        return listedUnread;
    }

    /**
     * {@code plan}'s hooks, or the one unknown hook when this selection is not certain. It gets
     * each config's plugin class ({@code ""}: none, null: not known).
     */
    private List<Weaving.LaunchHook> launchHooks(java.util.function.Function<
            java.util.function.Function<String, String>, List<Weaving.LaunchHook>> plan) {
        String unknown = null;
        Map<String, Object> selected = new HashMap<>();
        try {
            if (!started || failure != null || selectedLate || Mixins.getUnvisitedCount() > 0
                    || selectedConfigCount() != selectedRead || configs.incomplete()
                    || !Decisions.installed() || referenceMappers == null) {
                unknown = "the Mixin selection is not certain";
            } else {
                for (Object config : selectedConfigs()) {
                    if (selected.put(Configs.normalizePath(((IMixinConfig) config).getName()), config) != null) {
                        unknown = "two Mixin configs have one name";
                    }
                }
            }
        } catch (ReflectiveOperationException e) {
            unknown = "Mixin's configs cannot be read";
        }
        if (unknown != null) {
            return List.of(new Weaving.LaunchHook("", "*", "*", "", "", null, unknown));
        }
        return plan.apply(path -> {
            Object config = selected.get(path);
            if (config == null || configs.misread.containsKey(path)) return null;
            try {
                String declared = java.util.Objects.requireNonNullElse((String) configField(config, "pluginClassName"), "");
                var plugin = ((IMixinConfig) config).getPlugin();
                return declared.equals(plugin == null ? "" : plugin.getClass().getName()) ? declared : null;
            } catch (ReflectiveOperationException e) {
                return null;
            }
        });
    }

    @Override
    public synchronized boolean untargeted(java.util.Collection<String> names) {
        if (!started || failure != null || referenceMappers == null) return false;
        for (String mixin : configs.auditMixins.keySet()) {
            Set<String> possible = configs.possibleTargets(mixin, referenceMappers);
            if (possible == null) return false;
            for (String target : possible) if (names.contains(target.replace('/', '.'))) return false;
        }
        return true;
    }

    @Override
    public synchronized boolean untouchedPackage(String prefix) {
        if (!started || failure != null || selectionGlobal != null || selectedLate
                || Mixins.getUnvisitedCount() > 0) {
            return false;
        }
        for (var name : candidates) if (name.startsWith(prefix)) return false;
        for (var name : uncertain) if (name.startsWith(prefix)) return false;
        for (var pkg : configs.packagePrefixes) {
            if ((pkg + ".").startsWith(prefix) || prefix.startsWith(pkg + ".")) return false;
        }
        return true;
    }

    /** R4 P1-3: cache for mod / Knot-transformed class classification under global uncertainty. */
    private final ConcurrentHashMap<String, Boolean> globalCountedCache = new ConcurrentHashMap<>();

    private boolean isGlobalCountedTarget(String name) {
        if (name.startsWith("decaf.")) return false;
        return globalCountedCache.computeIfAbsent(name, n -> {
            int owner = Service.owners.owner(n);
            return owner == Weaving.MOD
                    || (owner == Weaving.PARENT && !Configs.isGame(n) && Configs.knotTransforms(n));
        });
    }

    @Override
    public void loaded(String name) {
        if ((uncertain.contains(name) && (started || !configs.promotedTargets.contains(name)))
                || (started && (selectionGlobal != null || selectedLate) && isGlobalCountedTarget(name))) {
            count(name);
        }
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
        // The code of these never ran for a game class. The extensions among them, and a list
        // that cannot be read, have the count above.
        if (!applicationCounted && started && (configs.excluded > 0 || selectedNonModTarget)) {
            applicationCounted = true;
            for (String row : applicationCode) {
                if (!row.equals("?")) {
                    if (!row.endsWith(ApplicationCode.EXTENSION)) counts.add(row);
                } else if (!h5aExtensionCounted) {
                    h5aExtensionCounted = true;
                    counts.add(H5A_EXTENSION_COUNT);
                }
            }
        }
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
            recordPluginJar(result, config);
        }
        for (Configs.Selected config : configs.parentDocuments) {
            recordPluginJar(result, config);
        }
        return result;
    }

    private void recordPluginJar(Map<String, Boolean> result, Configs.Selected config) {
        String plugin = plugin(config.document());
        if (plugin == null) return;
        // M1: with Decisions installed, every left-out mixin of a plugin's config is asked
        // too (askedAll); acceptTargets still sees only the woven mixins' targets.
        boolean exact = config.askedAll() && (configs.excluded == 0 || ignoresTargets(plugin));
        result.merge(jar(plugin.replace('.', '/') + ".class"), exact, Boolean::logicalAnd);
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

    /** P2-A: whether the plugin's {@code getRefMapperConfig} only answers null. */
    private static boolean alwaysNullRefMapper(String plugin) {
        return PluginMethods.always(plugin, "getRefMapperConfig", "()Ljava/lang/String;",
                List.of(java.lang.classfile.Opcode.ACONST_NULL, java.lang.classfile.Opcode.ARETURN));
    }

    /**
     * P2-A: whether the plugin's {@code getRefMapperConfig} always answers a compile-time
     * constant string literal or null (safe when the plugin completed {@code onSelect} cleanly).
     */
    private static boolean staticRefMapper(String plugin) {
        return PluginMethods.alwaysConstantStringOrNull(plugin, "getRefMapperConfig", "()Ljava/lang/String;");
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
        out.append(",\"governance\":").append(governance());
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
        // Counts that gave Fabric's answer (Decisions.settleExact). The launch still reports them.
        out.append("},\"exact\":{");
        first = true;
        for (var entry : Decisions.window.settled.entrySet()) {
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
            List<String> targets = effectiveDecided(entry.getKey());
            out.append('"').append(json(entry.getKey())).append("\":[\"").append(json(entry.getValue()))
                    .append("\",").append(configs.settled.contains(entry.getKey()) && !earlyTargets.containsKey(entry.getKey()))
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
