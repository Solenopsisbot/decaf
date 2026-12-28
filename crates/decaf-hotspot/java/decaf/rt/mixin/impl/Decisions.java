package decaf.rt.mixin.impl;

import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_void;

import decaf.rt.fabric.IMBlockerVersion;
import decaf.rt.fabric.LatticeVersion;
import decaf.rt.sandbox.PluginCalls;
import decaf.rt.mixin.Weaving;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandles;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.util.AbstractList;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.function.Supplier;

import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;

/**
 * M1 (docs/hotspot/mixin.md, "Plugin decisions"): what each config plugin's
 * {@code shouldApplyMixin} decided, asked by the real Mixin in Fabric's order, and whether
 * Decaf may trust the answers.
 *
 * <p><b>Asking.</b> Before M1, {@link Configs} served Mixin only the mixins Decaf weaves, so a
 * mixin with a game target never reached its plugin and Decaf assumed every listed mixin
 * applies. Now every listed mixin of this side is served, and Mixin constructs a
 * {@code MixinInfo} for each exactly as on Fabric, which asks the plugin about every declared
 * target ({@code MixinInfo.readDeclaredTargets}). Three pinned edits to sponge-mixin 0.17.5
 * (defined before Mixin loads the classes, as {@code MixinNodes} defines its own):
 *
 * <ul>
 *   <li>{@code MixinInfo.parseTargets} hands the declared targets (the ones the plugin kept)
 *       to {@link #declared} before resolving them. {@link #declared} records them and, for a
 *       mixin Decaf leaves out of the weave ({@link #askOnly}), answers an empty list: Mixin
 *       resolves none of its targets (it never reads a shim as a game class), the mixin gets
 *       no target class and is never applied, exactly as when it was not served. Only normal
 *       return records {@link #targetsParsed} after target names have been published.</li>
 *   <li>{@code PluginHandle}'s constructor runs the plugin's constructor through
 *       {@link #construct}, so counts made there belong to the plugin's window too; and its
 *       {@code shouldApplyMixin} asks the plugin through {@link #ask}, so a Decaf refusal
 *       while the plugin answers about an ask-only mixin makes that answer unknown instead of
 *       failing the selection (before M1 the plugin was never asked about it).</li>
 *   <li>{@code MixinProcessor.prepareConfigs} records normal returns from each config's
 *       {@code prepare} and {@code postInitialise}, before the processor can swallow a failure.</li>
 * </ul>
 *
 * <p><b>Trusting.</b> A plugin decides from its code and its inputs. Every host answer
 * Decaf gives is exact under the declared launch or counted; so a decision is known when
 * nothing counted fed it. {@link PluginCalls} brackets every plugin callback and plugin
 * class load; {@link Window} attributes each count made during selection to the plugin whose
 * window it fell in. A count outside every window makes every decision unknown. A plugin's
 * decisions are unknown when a window of a plugin that shares its code or state counted, or
 * saw shrunk {@code acceptTargets} while Decaf left mixins out ({@link #verdicts}).
 */
public final class Decisions {
    private Decisions() {}

    private static final String TRANSFORMER = "org/spongepowered/asm/mixin/transformer/";
    private static final String INFO = TRANSFORMER + "MixinInfo";
    private static final String HANDLE = TRANSFORMER + "PluginHandle";
    private static final String PROCESSOR = TRANSFORMER + "MixinProcessor";
    /** sponge-mixin 0.17.5+mixin.0.8.7, as `scripts/fetch_mixin.sh` pins the jar. */
    private static final String INFO_SHA = "0651b78e8f7af347bf189778c9877fabffcb166cae84c067be9f73381ea94e48";
    private static final String HANDLE_SHA = "e537fd8388fbfb077a8f851d3bb783e65ca6424e27f2eb74329905732fbcdb43";
    private static final String PROCESSOR_SHA = "47baebf8ef42cc3dc4099eee55197b681445014fb7eb3c19c5f9f702e9d7b5a4";
    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.mixin.impl.Decisions");

    private static volatile boolean installed;

    /** What one listed or companion mixin's {@code MixinInfo} declared after its plugin answered. */
    record Decided(String config, List<String> targets, IMixinInfo info) {}

    /** The one launch's routing policy. Recheck soft targets before Mixin resolves them. */
    static Configs routing;

    /** Mixins served only so that Mixin asks their plugin; it resolves none of their targets. */
    static final Set<String> askOnly = Collections.synchronizedSet(new LinkedHashSet<>());
    /** Mixin class name -> its declared targets (binary names) after the plugin answered. */
    private static final Map<String, Decided> decided = Collections.synchronizedMap(new LinkedHashMap<>());
    /** P1-1: mixin class name -> remapped target binary names Mixin asked shouldApplyMixin about. */
    private static final Map<String, Set<String>> askedTargets = Collections.synchronizedMap(new LinkedHashMap<>());
    /** Mixins whose declared targets could not be read: their decision is unknown. */
    // Keep veto uncertainty separate from whether Mixin identified the target.
    private static final Set<String> refusedVotes = Collections.synchronizedSet(new LinkedHashSet<>());
    private static final Set<String> failedTargetReads = Collections.synchronizedSet(new LinkedHashSet<>());
    private static final Set<String> unreadable = Collections.synchronizedSet(new LinkedHashSet<>());
    /** Plugin class -> the first ask-only mixin Decaf refused something while it answered about. */
    static final Map<String, String> refusedAsks = Collections.synchronizedMap(new LinkedHashMap<>());
    /** P1-A / R4 P1-1: plugins whose callback ({@code onLoad}, {@code getRefMapperConfig}, {@code getMixins}, {@code shouldApplyMixin}) threw. */
    static final Set<String> failedCallbacks = Collections.synchronizedSet(new LinkedHashSet<>());
    // Optional configs can swallow a parse failure before MixinInfo publishes any target names.
    private static final Set<Object> parsedInfos =
            Collections.synchronizedSet(Collections.newSetFromMap(new IdentityHashMap<>()));
    // Mixin can load aliases of one document. Each instance must finish both phases itself.
    private static final Set<Object> preparedConfigs =
            Collections.synchronizedSet(Collections.newSetFromMap(new IdentityHashMap<>()));
    private static final Set<Object> postInitialisedConfigs =
            Collections.synchronizedSet(Collections.newSetFromMap(new IdentityHashMap<>()));
    /** Refusal indices ({@code Boundary.refusalAt}) made inside a refused ask: [from, to) ranges. */
    private static final List<int[]> askRefusals = Collections.synchronizedList(new ArrayList<>());

    /** Whether all three pinned edits are defined, so serving a left-out mixin is safe (see {@link Configs}). */
    static boolean installed() {
        return installed;
    }

    /**
     * Define the edited {@code MixinInfo}, {@code PluginHandle}, and {@code MixinProcessor} in
     * Mixin's own loader and package before anything loads them. Only the exact audited bodies
     * participate; on any other build, or if any class is already loaded, nothing is defined and
     * Decaf keeps serving only the mixins it weaves (every listed mixin stays selected, as before M1).
     */
    static void install(Class<?> bootstrap) {
        try {
            ClassLoader loader = bootstrap.getClassLoader();
            if (loader == null || loader != Decisions.class.getClassLoader()) return;
            byte[] info = pinned(loader, INFO, INFO_SHA);
            byte[] handle = pinned(loader, HANDLE, HANDLE_SHA);
            byte[] processor = pinned(loader, PROCESSOR, PROCESSOR_SHA);
            if (info == null || handle == null || processor == null) return;
            Class<?> transformer = Class.forName((TRANSFORMER + "IMixinTransformer").replace('/', '.'), false, loader);
            if (!sameSource(transformer, bootstrap)) return;
            var host = MethodHandles.privateLookupIn(transformer, MethodHandles.lookup());
            var files = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                    ClassHierarchyResolver.ofResourceParsing(loader).orElse(ClassHierarchyResolver.defaultResolver())));
            byte[] editedInfo = instrument(files, info);
            byte[] editedHandle = instrument(files, handle);
            byte[] editedProcessor = instrument(files, processor);
            host.defineClass(editedHandle);
            host.defineClass(editedInfo);
            host.defineClass(editedProcessor);
            installed = true;
        } catch (ReflectiveOperationException | LinkageError | IOException | IllegalArgumentException e) {
            // Already loaded, or not the audited build: stay uninstalled (fail closed).
        }
    }

    private static boolean sameSource(Class<?> a, Class<?> b) {
        var source = a.getProtectionDomain().getCodeSource();
        var expected = b.getProtectionDomain().getCodeSource();
        return a.getClassLoader() == b.getClassLoader() && source != null && expected != null
                && source.getLocation() != null && source.getLocation().equals(expected.getLocation());
    }

    private static byte[] pinned(ClassLoader loader, String name, String sha) throws IOException {
        try (var in = loader.getResourceAsStream(name + ".class")) {
            if (in == null) return null;
            byte[] bytes = in.readAllBytes();
            return java.util.HexFormat.of().formatHex(sha256(bytes)).equals(sha) ? bytes : null;
        }
    }

    static byte[] sha256(byte[] bytes) {
        try {
            return java.security.MessageDigest.getInstance("SHA-256").digest(bytes);
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    private static byte[] instrument(ClassFile files, byte[] bytes) {
        var model = files.parse(bytes);
        String owner = model.thisClass().asInternalName();
        int[] edits = {0};
        ClassTransform patch = (builder, element) -> {
            if (element instanceof MethodModel method) {
                CodeTransform changes = edits(owner, method.methodName().stringValue(), edits);
                if (changes != null) {
                    builder.transformMethod(method, MethodTransform.transformingCode(changes));
                    return;
                }
            }
            builder.with(element);
        };
        byte[] out = files.transformClass(model, patch);
        // Exactly the audited call sites (MixinInfo two, PluginHandle five, MixinProcessor two);
        // anything else is not the pinned build.
        int expected = owner.equals(HANDLE) ? 5 : 2;
        if (edits[0] != expected) throw new IllegalArgumentException(owner + ": " + edits[0] + " edit sites");
        return out;
    }

    private static CodeTransform edits(String owner, String method, int[] edits) {
        if (owner.equals(INFO) && method.equals("parseTargets")) {
            // [targetClasses, this, declaredTargets] -> [targetClasses, this, declared(this, declaredTargets)]
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("readTargetClasses")
                        && call.owner().asInternalName().equals(INFO)
                        && call.typeSymbol().descriptorString().equals("(Ljava/util/List;)Ljava/util/List;")) {
                    ClassDesc list = ClassDesc.of("java.util.List");
                    code.aload(0).swap().invokestatic(SELF, "declared", MethodTypeDesc.of(list, CD_Object, list));
                    edits[0]++;
                } else if (element instanceof ReturnInstruction) {
                    code.aload(0).invokestatic(SELF, "targetsParsed", MethodTypeDesc.of(CD_void, CD_Object));
                    edits[0]++;
                }
                code.with(element);
            };
        }
        if (owner.equals(HANDLE) && method.equals("<init>")) {
            // [constructor, args] -> construct(constructor, args, pluginClassName): local 3 is
            // the constructor's third parameter, the plugin's class name.
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("newInstance")
                        && call.owner().asInternalName().equals("java/lang/reflect/Constructor")) {
                    ClassDesc ctor = ClassDesc.of("java.lang.reflect.Constructor");
                    code.aload(3).invokestatic(SELF, "construct",
                            MethodTypeDesc.of(CD_Object, ctor, CD_Object.arrayType(), CD_String));
                    edits[0]++;
                } else code.with(element);
            };
        }
        if (owner.equals(HANDLE) && method.equals("shouldApplyMixin")) {
            // [plugin, target, mixin] -> ask(plugin, target, mixin): the same operands.
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("shouldApplyMixin")
                        && call.owner().asInternalName().equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")
                        && call.typeSymbol().descriptorString().equals("(Ljava/lang/String;Ljava/lang/String;)Z")) {
                    ClassDesc plugin = ClassDesc.of("org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin");
                    code.invokestatic(SELF, "ask", MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_boolean,
                            plugin, CD_String, CD_String));
                    edits[0]++;
                } else code.with(element);
            };
        }
        if (owner.equals(HANDLE) && method.equals("onLoad")) {
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("onLoad")
                        && call.owner().asInternalName().equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")
                        && call.typeSymbol().descriptorString().equals("(Ljava/lang/String;)V")) {
                    ClassDesc plugin = ClassDesc.of("org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin");
                    code.invokestatic(SELF, "onLoad", MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void,
                            plugin, CD_String));
                    edits[0]++;
                } else code.with(element);
            };
        }
        if (owner.equals(HANDLE) && method.equals("getRefMapperConfig")) {
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("getRefMapperConfig")
                        && call.owner().asInternalName().equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")
                        && call.typeSymbol().descriptorString().equals("()Ljava/lang/String;")) {
                    ClassDesc plugin = ClassDesc.of("org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin");
                    code.invokestatic(SELF, "getRefMapperConfig", MethodTypeDesc.of(CD_String, plugin));
                    edits[0]++;
                } else code.with(element);
            };
        }
        if (owner.equals(HANDLE) && method.equals("getMixins")) {
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("getMixins")
                        && call.owner().asInternalName().equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")
                        && call.typeSymbol().descriptorString().equals("()Ljava/util/List;")) {
                    ClassDesc plugin = ClassDesc.of("org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin");
                    ClassDesc list = ClassDesc.of("java.util.List");
                    code.invokestatic(SELF, "getMixins", MethodTypeDesc.of(list, plugin));
                    edits[0]++;
                } else code.with(element);
            };
        }
        if (owner.equals(PROCESSOR) && method.equals("prepareConfigs")) {
            // Local 6 is the loop's MixinConfig in both prepare() and postInitialise() loops.
            // Record completion only when each call returns normally without being caught/swallowed.
            return (code, element) -> {
                code.with(element);
                if (element instanceof InvokeInstruction call
                        && call.owner().asInternalName().equals(TRANSFORMER + "MixinConfig")
                        && call.typeSymbol().descriptorString().equals("(Lorg/spongepowered/asm/mixin/transformer/ext/Extensions;)V")) {
                    if (call.name().equalsString("prepare")) {
                        code.aload(6).invokestatic(SELF, "configPrepared", MethodTypeDesc.of(CD_void, CD_Object));
                        edits[0]++;
                    } else if (call.name().equalsString("postInitialise")) {
                        code.aload(6).invokestatic(SELF, "configPostInitialised", MethodTypeDesc.of(CD_void, CD_Object));
                        edits[0]++;
                    }
                }
            };
        }
        return null;
    }

    /**
     * {@code PluginHandle}'s {@code getDeclaredConstructor().newInstance()}, inside the
     * plugin's window. Access is checked against this caller instead of {@code PluginHandle};
     * both are outside the plugin's package and nest, so a public constructor is the only one
     * either may call, and the answer is the same.
     */
    public static Object construct(Constructor<?> constructor, Object[] args, String plugin) throws ReflectiveOperationException {
        PluginCalls.enter(plugin);
        try {
            Object made = constructor.newInstance(args);
            window.constructed(plugin, made);
            return made;
        } finally {
            PluginCalls.exit();
        }
    }

    // Remember the names actually consumed, even if Mixin swallows a missing companion
    // before constructing MixinInfo. Distinct configs can use the same plugin class.
    private static final Map<IMixinConfigPlugin, List<String>> companions =
            Collections.synchronizedMap(new IdentityHashMap<>());

    static List<String> companions(IMixinConfigPlugin plugin) {
        return companions.getOrDefault(plugin, List.of());
    }

    /** P1-A: record plugin failure when {@code onLoad} throws (swallowed by {@code MixinProcessor.selectConfigs}). */
    public static void onLoad(IMixinConfigPlugin plugin, String mixinPackage) {
        try {
            plugin.onLoad(mixinPackage);
        } catch (Throwable t) {
            failedCallbacks.add(plugin.getClass().getName());
            throw sneaky(t);
        }
    }

    /** P1-A: record plugin failure when {@code getRefMapperConfig} throws (swallowed by {@code selectConfigs}). */
    public static String getRefMapperConfig(IMixinConfigPlugin plugin) {
        try {
            return plugin.getRefMapperConfig();
        } catch (Throwable t) {
            failedCallbacks.add(plugin.getClass().getName());
            throw sneaky(t);
        }
    }

    /**
     * Mixin consumes the returned list lazily, interleaving iterator calls with MixinInfo
     * construction. Delegate to the original iterator (including its exceptions and null
     * elements) without a size probe, copy, or a window around Mixin's own preparation.
     */
    public static List<String> getMixins(IMixinConfigPlugin plugin) {
        String name = plugin.getClass().getName();
        List<String> list;
        try {
            list = plugin.getMixins();
        } catch (Throwable t) {
            failedCallbacks.add(name);
            throw sneaky(t);
        }
        if (list == null) return null;
        List<String> consumed = new ArrayList<>();
        companions.put(plugin, consumed);
        return new AbstractList<>() {
            @Override public int size() { return observe(name, list::size); }
            @Override public String get(int index) { return observe(name, () -> list.get(index)); }
            @Override public Iterator<String> iterator() {
                Iterator<String> iterator = observe(name, list::iterator);
                return new Iterator<>() {
                    @Override public boolean hasNext() { return observe(name, iterator::hasNext); }
                    @Override public String next() {
                        String value = observe(name, iterator::next);
                        if (value != null) consumed.add(value);
                        return value;
                    }
                };
            }
        };
    }

    private static <T> T observe(String plugin, Supplier<T> call) {
        PluginCalls.enter(plugin);
        try {
            return call.get();
        } catch (Throwable t) {
            failedCallbacks.add(plugin);
            throw sneaky(t);
        } finally {
            PluginCalls.exit();
        }
    }

    public static void configPrepared(Object config) {
        preparedConfigs.add(config);
    }

    public static void configPostInitialised(Object config) {
        postInitialisedConfigs.add(config);
    }

    static boolean isHealthyConfig(Object config) {
        return preparedConfigs.contains(config) && postInitialisedConfigs.contains(config);
    }

    /**
     * {@code PluginHandle.shouldApplyMixin}'s call of the plugin. For a mixin Decaf weaves it is
     * the plain call (recording any {@link Throwable} in {@link #failedCallbacks} before rethrowing,
     * since non-required configs swallow exceptions in {@code MixinConfig.prepareMixins}). For an
     * ask-only mixin ({@link #askOnly}) Mixin asks only so that Decaf learns the answer: if Decaf
     * refused anything while the plugin answered (a refusal thrown out of it, or one it caught
     * itself), the answer is unknown. The mixin keeps every listed target ({@link #decided} answers
     * null), the plugin's decisions are unknown ({@link #verdicts}), the selection ignores exactly
     * those refusals (they stay in the verdict: each was counted or refused on the Rust side) and
     * Mixin is told "apply", which for an ask-only mixin resolves no target ({@link #declared}).
     * Any other throw is recorded in {@link #failedCallbacks} and rethrown, as on Fabric.
     */
    public static boolean ask(IMixinConfigPlugin plugin, String target, String mixin) {
        if (target != null && mixin != null) {
            askedTargets.computeIfAbsent(mixin, k -> Collections.synchronizedSet(new LinkedHashSet<>()))
                    .add(target.replace('/', '.'));
        }
        if (!askOnly.contains(mixin)) {
            try {
                return plugin.shouldApplyMixin(target, mixin);
            } catch (Throwable t) {
                failedCallbacks.add(plugin.getClass().getName());
                throw sneaky(t);
            }
        }
        int before = decaf.rt.sandbox.Boundary.refusalCount();
        Throwable thrown = null;
        boolean answer = true;
        try {
            answer = plugin.shouldApplyMixin(target, mixin);
        } catch (Throwable t) {
            failedCallbacks.add(plugin.getClass().getName());
            thrown = t;
        }
        int after = decaf.rt.sandbox.Boundary.refusalCount();
        if (after == before) {
            if (thrown == null) return answer;
            throw sneaky(thrown);
        }
        askRefusals.add(new int[] {before, after});
        refusedAsks.putIfAbsent(plugin.getClass().getName(), mixin);
        refusedVotes.add(mixin);
        unreadable.add(mixin);
        return true;
    }

    @SuppressWarnings("unchecked")
    private static <T extends Throwable> RuntimeException sneaky(Throwable t) throws T {
        throw (T) t;
    }

    /** Whether refusal {@code index} was made inside a refused ask ({@link #ask}). */
    static boolean askRefusal(int index) {
        synchronized (askRefusals) {
            for (int[] range : askRefusals) if (index >= range[0] && index < range[1]) return true;
        }
        return false;
    }

    private static volatile Field targetName;

    /**
     * Called by the edited {@code MixinInfo.parseTargets} with the mixin and its declared
     * targets (Mixin's {@code DeclaredTarget}s, after the plugin's {@code shouldApplyMixin}).
     * Records them; answers an empty list for a mixin Decaf leaves out of the weave. Never
     * throws: a failure would surface as an invalid mixin.
     */
    public static List<?> declared(Object info, List<?> targets) {
        String mixin = null;
        try {
            var mixinInfo = (IMixinInfo) info;
            mixin = mixinInfo.getClassName();
            List<String> names = new ArrayList<>(targets.size());
            for (Object target : targets) names.add(name(target).replace('/', '.'));
            String config = Configs.normalizePath(mixinInfo.getConfig().getName());
            routing.route(config, mixin, names);
            decided.putIfAbsent(mixin, new Decided(config, List.copyOf(names), mixinInfo));
        } catch (Throwable t) {
            if (mixin != null) {
                failedTargetReads.add(mixin);
                unreadable.add(mixin);
            }
        }
        return mixin != null && askOnly.contains(mixin) ? new ArrayList<>() : targets;
    }

    private static String name(Object target) throws ReflectiveOperationException {
        Field field = targetName;
        if (field == null) {
            field = target.getClass().getDeclaredField("name");
            field.setAccessible(true);
            targetName = field;
        }
        return (String) field.get(target);
    }

    public static void targetsParsed(Object info) {
        parsedInfos.add(info);
    }

    /**
     * A successful parse can resolve no classes (veto, ask-only or absent optional
     * target). Only a nonempty result must also survive postInitialise validation.
     * A throw before publication invalidates the whole declaration, even earlier targets.
     */
    static Set<String> failedPreparation(Set<Object> validated) {
        Set<String> failed = new LinkedHashSet<>();
        synchronized (decided) {
            decided.forEach((name, d) -> {
                if (!parsedInfos.contains(d.info())
                        || (!validated.contains(d.info()) && !d.info().getTargetClasses().isEmpty())) {
                    failed.add(name);
                }
            });
        }
        return failed;
    }

    /** The recorded declared targets of {@code mixin}, or null when Mixin never prepared it (or unreadably). */
    static List<String> decided(String mixin) {
        if (unreadable.contains(mixin)) return null;
        Decided d = decided.get(mixin);
        return d == null ? null : d.targets();
    }

    /** Mixin's own object for {@code mixin}, or null when it did not read its targets. */
    static IMixinInfo info(String mixin) {
        if (unreadable.contains(mixin)) return null;
        Decided d = decided.get(mixin);
        return d == null ? null : d.info();
    }

    /** P3-C: the config name that prepared {@code mixin} in {@link #declared}, or null when unknown. */
    static String decidedConfig(String mixin) {
        if (unreadable.contains(mixin)) return null;
        Decided d = decided.get(mixin);
        return d == null ? null : d.config();
    }

    /** P1-1: the remapped target binary names Mixin passed to {@code shouldApplyMixin} for {@code mixin}. */
    static Set<String> asked(String mixin) {
        Set<String> targets = askedTargets.get(mixin);
        if (targets == null) return Set.of();
        synchronized (targets) {
            return Set.copyOf(targets);
        }
    }

    /** The mixins of config {@code config} whose declared targets Mixin read, companions included. */
    static List<String> declaredBy(String config) {
        String norm = Configs.normalizePath(config);
        List<String> out = new ArrayList<>();
        synchronized (decided) {
            decided.forEach((mixin, d) -> {
                if (d.config().equals(norm)) out.add(mixin);
            });
        }
        return out;
    }

    // ---------------------------------------------------------------- counts per plugin window

    /**
     * Counts during selection, by plugin window. Only the thread running {@code start()}
     * records, and only while it selects; windows elsewhere (a plugin's {@code preApply} during
     * a weave) are not selection.
     */
    static final class Window implements PluginCalls.Listener {
        /** The pinned protocol lookup runs on the selector in the plugin's own top-level initializer. */
        @Override
        public boolean clientProtocolWindow() {
            return ownWindow(IMBlockerVersion.PLUGIN);
        }

        /** Lattice's plugin asks on the selector, in its own top-level {@code shouldApplyMixin}. */
        @Override
        public boolean worldVersionWindow() {
            return ownWindow(LatticeVersion.PLUGIN);
        }

        /** Only {@code plugin}'s window is open, on the selector, and Mixin exports no class it loads. */
        private boolean ownWindow(String plugin) {
            return selecting() && plugins.size() == 1
                    && plugin.equals(plugins.peek())
                    && !decaf.rt.sandbox.ModThreads.inTaskWindow()
                    && !org.spongepowered.asm.mixin.MixinEnvironment.getCurrentEnvironment()
                            .getOption(org.spongepowered.asm.mixin.MixinEnvironment.Option.DEBUG_EXPORT);
        }

        private final ArrayDeque<String> plugins = new ArrayDeque<>();
        private final ArrayDeque<long[]> starts = new ArrayDeque<>();
        private volatile Thread selector;
        private long selectionStart;
        /** Counts made in top-level windows; the rest of the selection's counts are unattributed. */
        private long attributed;
        /** Plugin class -> counts made in its windows (nested windows count for each). */
        final Map<String, Long> counted = new LinkedHashMap<>();
        /** Plugin class -> mod classes whose first load through the mod loader fell in its windows. */
        final Map<String, Set<String>> loadedIn = new LinkedHashMap<>();
        /**
         * Counted Mixin library members during selection, each with the innermost plugin window
         * it fell in ("" outside every window). Mixin is shared by every config, so any of them
         * makes the selection's taint global ({@link #globalTaint}).
         */
        final List<String> mixinCounts = new ArrayList<>();
        long unattributed = -1;

        /** {@link decaf.rt.mixin.Counted#total} when {@link #named} last asked for the counts' names. */
        private long namedAt;

        /**
         * Name the counts made since the last window edge, which belong to the innermost open
         * window. The host model and the bridge count without a Java call site, so
         * {@link #counted(String)} never sees those; the totals already include them.
         */
        private void named() {
            long total = decaf.rt.mixin.Counted.total();
            if (total == namedAt) return;
            namedAt = total;
            for (String member : decaf.rt.mixin.Counted.changed()) counted(member);
        }

        void begin() {
            // The names of the counts before selection belong to no window.
            decaf.rt.mixin.Counted.changed();
            namedAt = decaf.rt.mixin.Counted.total();
            selectionStart = MixinWeaver.countedHere();
            attributed = 0;
            selector = Thread.currentThread();
        }

        void end() {
            if (selector != Thread.currentThread()) return;
            named();
            selector = null;
            unattributed = MixinWeaver.countedHere() - selectionStart - attributed;
            // A window still open here (an exit a throw skipped) is unbalanced: unknown.
            if (!plugins.isEmpty()) unattributed = Math.max(unattributed, 1);
        }

        boolean selecting() {
            return selector == Thread.currentThread();
        }

        @Override
        public void enter(String plugin) {
            if (!selecting()) return;
            named();
            plugins.push(plugin);
            starts.push(new long[] {MixinWeaver.countedHere()});
        }

        @Override
        public void exit() {
            if (!selecting() || plugins.isEmpty()) return;
            named();
            String plugin = plugins.pop();
            long delta = MixinWeaver.countedHere() - starts.pop()[0];
            if (delta > 0) counted.merge(plugin, delta, Long::sum);
            if (plugins.isEmpty()) attributed += delta;
        }

        /** Plugin class -> the first counted members and loads in its windows (for the report). */
        final Map<String, List<String>> keys = new LinkedHashMap<>();

        @Override
        public long total() {
            return decaf.rt.mixin.Counted.total();
        }

        /**
         * Read-only Mixin queries that observe Decaf-only approximations (shrunk targets, shim
         * bytes, game-class lookups) without mutating Mixin's shared state: counting one taints
         * only the calling plugin's window (and plugins sharing its jars), never all mods globally.
         */
        private static boolean readOnlyMixinQuery(String member) {
            return member.startsWith("org/spongepowered/asm/mixin/extensibility/IMixinConfig#getTargets(")
                    || member.startsWith("org/spongepowered/asm/mixin/transformer/MixinConfig#getTargets(")
                    || member.startsWith("org/spongepowered/asm/service/IClassBytecodeProvider#getClassNode(")
                    || member.startsWith("org/spongepowered/asm/service/IClassProvider#findClass(")
                    || member.startsWith("net/fabricmc/loader/impl/launch/knot/MixinServiceKnot#getClassNode(")
                    || member.startsWith("net/fabricmc/loader/impl/launch/knot/MixinServiceKnot#findClass(");
        }

        @Override
        public void counted(String member) {
            if (!selecting()) return;
            String plugin = plugins.isEmpty() ? "" : plugins.peek();
            if ((member.startsWith("org/spongepowered/") || member.startsWith("com/llamalad7/mixinextras/"))
                    && !readOnlyMixinQuery(member)) {
                String row = member + (plugin.isEmpty() ? "" : " in " + plugin);
                if (!mixinCounts.contains(row)) mixinCounts.add(row);
            }
            List<String> mine = keys.computeIfAbsent(plugin, k -> new ArrayList<>());
            if (mine.size() < 16 && !mine.contains(member)) mine.add(member);
        }

        /** Plugin class -> what {@link PluginCalls#exact} reported in its own outermost windows. */
        private final Map<String, List<String>> exact = new LinkedHashMap<>();
        /** Plugin class -> how many counts {@link #settleExact} left out of its decisions (for the report). */
        final Map<String, Long> settled = new LinkedHashMap<>();
        /** Each IMBlocker plugin -> its companion list as its initializer left it. */
        private final Map<IMixinConfigPlugin, List<String>> initial = new IdentityHashMap<>();

        @Override
        public void exact(String input) {
            if (!selecting() || plugins.size() != 1) return;
            exact.computeIfAbsent(plugins.peek(), k -> new ArrayList<>()).add(input);
        }

        /** The pinned getter only reads the field, so this extra call has no effect of its own. */
        private void constructed(String plugin, Object made) {
            if (!selecting() || !plugin.equals(IMBlockerVersion.PLUGIN) || !exact.containsKey(plugin)
                    || !(made instanceof IMixinConfigPlugin instance)) return;
            List<String> names = instance.getMixins();
            if (names != null) initial.put(instance, new ArrayList<>(names));
        }

        /** A class the mod loader answered for the first time: note the window it fell in. */
        void loaded(String name) {
            if (!selecting() || plugins.isEmpty()) return;
            loadedIn.computeIfAbsent(plugins.peek(), k -> new TreeSet<>()).add(name);
        }
    }

    static final Window window = new Window();

    /**
     * M1 (docs/hotspot/mixin.md, "IMBlocker's exact initializer"): leave IMBlocker's counts out of
     * its decisions when every one of them gave Fabric's answer, and answer how many. They stay in
     * the launch's report and verdict. Everything here must hold, else nothing is left out:
     * <ul>
     *   <li>the plugin's windows counted exactly the reported answers, so no other call or load, and
     *       they include one whole read of the pinned client's own {@code version.json}. A missing,
     *       changed or mod-supplied file, a failed parse or a refused check never reports one;</li>
     *   <li>Mixin consumed the companion list the initializer left, so no other code changed it;</li>
     *   <li>no Mixin of this launch may target a game class that read loads early on Fabric
     *       ({@link IMBlockerVersion#EARLY}), where the target would already be loaded.</li>
     * </ul>
     * A failed plugin, a shared jar and every other reason in {@link #tainted} still apply.
     */
    static long settleExact(Configs configs) {
        String plugin = IMBlockerVersion.PLUGIN;
        List<String> inputs = window.exact.get(plugin);
        Long counted = window.counted.get(plugin);
        if (!installed || inputs == null || counted == null || counted != inputs.size()) return 0;
        for (String once : List.of("version", "parse", "protocol")) {
            if (Collections.frequency(inputs, once) != 1) return 0;
        }
        if (window.initial.isEmpty()) return 0;
        for (var entry : window.initial.entrySet()) {
            if (!companions(entry.getKey()).equals(entry.getValue())) return 0;
        }
        if (mayTarget(configs, IMBlockerVersion.EARLY)) return 0;
        window.counted.remove(plugin);
        window.settled.put(plugin, counted);
        return counted;
    }

    /** Whether a listed or companion mixin names one of {@code classes}, or cannot be read. */
    private static boolean mayTarget(Configs configs, Set<String> classes) {
        // A refused vote on a single unrelated hard target cannot affect this
        // early load. The plugin's own decision stays unknown throughout.
        synchronized (unreadable) {
            for (String name : unreadable) {
                if (!refusedVotes.contains(name) || failedTargetReads.contains(name)
                        || !askOnly.contains(name) || configs.declaringConfigs.getOrDefault(name, Set.of()).size() != 1
                        || configs.hasSoftTargets(name)) return true;
                List<String> raw = configs.targets(name);
                Decided observed = decided.get(name);
                if (raw == null || raw.size() != 1 || classes.contains(raw.get(0))
                        || !asked(name).equals(Set.of(raw.get(0))) || observed == null
                        || !observed.targets().equals(raw)) return true;
            }
        }
        for (String mixin : configs.declaringConfigs.keySet()) {
            List<String> listed = configs.targets(mixin);
            if (listed == null || !Collections.disjoint(listed, classes)) return true;
        }
        synchronized (decided) {
            for (Decided d : decided.values()) if (!Collections.disjoint(d.targets(), classes)) return true;
        }
        synchronized (askedTargets) {
            for (String mixin : askedTargets.keySet()) if (!Collections.disjoint(asked(mixin), classes)) return true;
        }
        return false;
    }

    /**
     * The jars whose code or state a plugin's decisions may depend on: the plugin class's own
     * jar, its superclasses' jars (a library base plugin's statics are shared by every
     * subclass), and the jars of the mod classes its windows loaded first. Jars are class path
     * roots ({@link MixinWeaver#jar}).
     */
    static Set<String> jars(String plugin) {
        Set<String> out = new TreeSet<>();
        String name = plugin;
        for (int depth = 0; name != null && depth < 32; depth++) {
            String root = MixinWeaver.jar(name.replace('.', '/') + ".class");
            if (root.isEmpty() || Service.owners.owner(name) != Weaving.MOD) break;
            out.add(root);
            try {
                var model = ClassFile.of().parse(Service.classBytes(name));
                name = model.superclass().map(c -> c.asInternalName().replace('/', '.')).orElse(null);
            } catch (Exception | LinkageError e) {
                out.add("?");
                break;
            }
        }
        for (String loaded : window.loadedIn.getOrDefault(plugin, Set.of())) {
            String root = MixinWeaver.jar(loaded.replace('.', '/') + ".class");
            if (!root.isEmpty()) out.add(root);
        }
        return out;
    }

    /**
     * Each config plugin (by class) whose decisions Decaf trusts after selection, with why the
     * others are not trusted. A decision is known when:
     * <ul>
     *   <li>all three edits are installed, so Mixin asked the plugin about every listed mixin;</li>
     *   <li>no count fell outside a plugin window during selection;</li>
     *   <li>when Decaf left mixins out ({@code configs.excluded > 0}), the plugin's
     *       {@code acceptTargets} is provably empty ({@code [RETURN]});</li>
     *   <li>no window of a plugin whose {@link #jars} meet this plugin's counted, refused an
     *       ask-only query, or had shrunk {@code acceptTargets} sets. The tainted jars are those
     *       plugins' {@link #jars}: their own code and state, a shared base class's, and every
     *       class first loaded while they ran.</li>
     * </ul>
     * Residual (docs): a plugin that reads a static of a class loaded earlier, by an untainted
     * window, which a counted window of a plugin from an unrelated jar then wrote.
     */
    static Map<String, String> verdicts(Set<String> plugins, Set<String> shrunkTargetsPlugins,
            Set<String> failedPlugins) {
        Map<String, String> out = new LinkedHashMap<>();
        Map<String, String> tainted = tainted(plugins, shrunkTargetsPlugins, failedPlugins);
        for (String plugin : plugins) {
            String why;
            if (!installed) why = "not asked (sponge-mixin build is not the audited one)";
            else if (window.unattributed != 0) why = "selection counted outside every plugin window";
            else why = tainted.get(plugin);
            out.put(plugin, why);
        }
        return out;
    }

    /**
     * The plugins (of {@code plugins}) whose code or state a count during selection, a failed
     * plugin initialization (P1-2: {@code getPlugin() == null}), or shrunk {@code acceptTargets}
     * sets (P2-1) may have changed, each with why: its own window counted, Decaf refused while it
     * answered an ask-only question ({@link #ask}), its initialization failed, its
     * {@code acceptTargets} is not provably empty while Decaf left mixins out, its hierarchy is
     * unreadable, or it shares a jar ({@link #jars}) with one of those. Whether or not the edits
     * are installed: the windows are {@link PluginCalls}', not the edits'. Meaningful only when
     * {@link #globalTaint} is null.
     */
    static Map<String, String> tainted(Set<String> plugins, Set<String> shrunkTargetsPlugins,
            Set<String> failedPlugins) {
        Set<String> jars = new TreeSet<>();
        for (String plugin : window.counted.keySet()) jars.addAll(jars(plugin));
        for (String plugin : refusedAsks.keySet()) jars.addAll(jars(plugin));
        for (String plugin : shrunkTargetsPlugins) jars.addAll(jars(plugin));
        for (String plugin : failedPlugins) jars.addAll(jars(plugin));
        Map<String, String> out = new LinkedHashMap<>();
        for (String plugin : plugins) {
            String why = null;
            if (window.counted.containsKey(plugin)) why = "counted in its own window";
            else if (refusedAsks.containsKey(plugin)) why = "refused while asked about " + refusedAsks.get(plugin);
            else if (failedPlugins.contains(plugin)) why = "plugin failed during selection";
            else if (shrunkTargetsPlugins.contains(plugin)) {
                why = "acceptTargets saw fewer targets (mixins left to H5a)";
            } else {
                Set<String> mine = jars(plugin);
                if (mine.contains("?")) why = "plugin hierarchy unreadable";
                else for (String jar : mine) {
                    if (jars.contains(jar)) {
                        why = "shares " + file(jar) + " with a counted plugin";
                        break;
                    }
                }
            }
            if (why != null) out.put(plugin, why);
        }
        return out;
    }

    /** A jar's own name. Its folder is this process's, and two launches must report the same. */
    static String file(String jar) {
        String path = jar.endsWith("!/") ? jar.substring(0, jar.length() - 2) : jar;
        return path.substring(path.lastIndexOf('/', path.length() - 2) + 1);
    }

    /**
     * Why a count during selection cannot be attributed to the plugins whose windows it fell
     * in, so every candidate target is uncertain (the rule before M1), or null when it can: a
     * count outside every plugin window (Mixin's own code, a class load no plugin made), or a
     * counted call of a Mixin member, which acts on the Mixin every config shares.
     */
    static String globalTaint() {
        if (window.unattributed != 0) return "selection counted outside every plugin window";
        if (!window.mixinCounts.isEmpty()) return "a counted Mixin member: " + window.mixinCounts.get(0);
        return null;
    }
}
