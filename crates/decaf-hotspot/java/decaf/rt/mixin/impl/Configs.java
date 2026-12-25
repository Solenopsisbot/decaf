package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;
import decaf.rt.GameMixins;
import org.spongepowered.asm.mixin.refmap.IClassReferenceMapper;
import org.spongepowered.asm.mixin.refmap.IReferenceMapper;

import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Which mixins of each selected config real Mixin applies on HotSpot (docs/hotspot/mixin.md,
 * "Target classes").
 *
 * <p>Mixin can only change a class the mod loader defines: a shim's body is a native into
 * Decaf's host, and the game itself runs in Rust. So each listed {@code @Mixin} class is
 * classified by its targets ({@code value} and {@code targets} of the annotation):
 *
 * <ul>
 *   <li><b>Woven</b>: every target the mod set can name is a mod class ({@link Weaving#MOD}).
 *       A target no path supplies is skipped by Mixin with a warning, exactly as real Fabric
 *       does for an optional mod that is absent, so it does not block weaving.</li>
 *   <li><b>Left to H5a</b>: a target is a parent class (a shim, a game library, Fabric API's
 *       host-modelled implementation) or a game or loader name ({@code net.minecraft.},
 *       {@code com.mojang.}, {@code net.fabricmc.}) no mod jar supplies. Mixin never sees the
 *       class. The interpreter's load decisions and Decaf's mixin-to-hook routing keep owning
 *       the game part, exactly as before H7. Every other class such a mixin targets would run
 *       without part of its real weave, so every load of it counts: a mod class it also
 *       targets, and a game library (Gson, Guava, fastutil, netty, JOML, LWJGL...) Knot would
 *       weave but the parent loader defines here. If the config is {@code required}, a mod
 *       target loaded before selection finished is refused, as Fabric fails it.</li>
 * </ul>
 *
 * <p>Ownership comes first: a class a mod jar supplies is a mod class even in a
 * {@code net.minecraft} package.
 *
 * <p>The served document is the original with its {@code mixins}, {@code client} and
 * {@code server} lists reduced to the woven entries; every other key (package, plugin,
 * refmap, priority, injector defaults, {@code required}) is unchanged. So a config's package
 * still refuses direct loads of its classes, its plugin still runs, and its priorities and
 * order among the woven mixins are the same as on real Fabric.
 */
final class Configs {
    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/Mixin;";
    private static final Gson GSON = new Gson();
    private static final ClassFile CLASS_FILE = ClassFile.of();
    private static final String[] LIST_KEYS = {"mixins", "client", "server"};
    private static final String[] KNOT_EXCLUDED = {"java.", "javax.", "jdk.", "sun.", "com.sun.",
            "org.apache.logging.log4j.", "org.spongepowered.", "org.objectweb.asm.",
            "com.llamalad7.mixinextras."};
    /** Fabric Loader 0.20.1 bundles this mod (0.5.5) and adds its config itself (FabricMixinBootstrap). */
    static final String MIXINEXTRAS_ID = "mixinextras";
    static final String MIXINEXTRAS_CONFIG = "mixinextras.init.mixins.json";
    /**
     * {@code fabric-compat} for the bundled MixinExtras: its fabric.mod.json depends on
     * {@code fabricloader >=0.14.25}, which Fabric Loader 0.20.1's table (and 0.19.3's) maps to
     * 0.10.0 (10000).
     */
    static final int MIXINEXTRAS_COMPAT = 10000;

    /** One config Mixin is given: the resource path, Fabric's decorations and the filtered document. */
    record Selected(String path, String modId, int compat, byte[] document, int woven, int excluded) {}

    final List<Selected> selected = new ArrayList<>();
    /** Mod classes a mixin left out of the weave also targets: every load counts. */
    final Set<String> unwoven = new LinkedHashSet<>();
    /** The subset of {@link #unwoven} a {@code required} config's left-out mixin targets. */
    final Set<String> unwovenRequired = new LinkedHashSet<>();
    /** Parent library classes (not shims, not the JDK or log4j) a left-out mixin targets. */
    final Set<String> unwovenParents = new LinkedHashSet<>();
    /**
     * Every target of every mixin given to Mixin, with the mixins that target it. Read from
     * the config files first; {@code MixinWeaver.start} replaces it with what Mixin selected.
     */
    final Map<String, java.util.TreeSet<String>> keptBy = new LinkedHashMap<>();
    /**
     * Realpack-r20 (docs/hotspot/fabric-api-audit.md): one row per mixin that applies on this
     * side, kept or left out, by mixin class: its mod id and targets (internal names, null when
     * unreadable). Real Fabric applies all of them, so the audited Fabric API entrypoints check
     * every one ({@link #auditRow} reads the class only then). {@code MixinWeaver.readSelection}
     * adds the ones a config plugin's {@code getMixins} lists.
     */
    final Map<String, Map.Entry<String, List<String>>> auditMixins = new LinkedHashMap<>();
    // A plugin can reject individual targets or edit them in pre/postApply.
    // Game targets filtered before shouldApplyMixin have no exact plugin decision.
    final Set<String> opaqueMixins = new LinkedHashSet<>();
    private final Map<String, Set<String>> declaringConfigs = new LinkedHashMap<>();
    private final Map<String, Set<String>> softTargets = new LinkedHashMap<>();
    boolean incomplete;
    int woven;
    int excluded;
    /** Every selected config's {@code package} (without trailing dot), for O(depth) lookup. */
    final Set<String> packagePrefixes = new java.util.HashSet<>();

    private final URL[] urls;
    private final Weaving.Owners owners;
    private final ClassLoader loader;
    private final boolean client;

    Configs(ClassLoader loader, URL[] urls, Weaving.Owners owners, String side) {
        this.loader = loader;
        this.urls = urls;
        this.owners = owners;
        this.client = side.equals("CLIENT");
    }

    /**
     * Filter every row (see {@link Weaving#open}). Two mods naming one config path stop the
     * launch, with Fabric's own message: Mixin config names are global.
     */
    void read(String[] rows) throws IOException {
        try {
            Map<String, String> owner = new LinkedHashMap<>();
            URL extras = loader.getResource(MIXINEXTRAS_CONFIG);
            boolean extrasAdded = extras == null;
            // With an explicit loadLate launch the resolver sends the exact insertion
            // point, including when MixinExtras itself was moved.
            boolean explicit = false;
            for (int i = 0; i + 3 < rows.length; i += 4) {
                if (MIXINEXTRAS_ID.equals(rows[i])) explicit = true;
            }
            for (int i = 0; i + 3 < rows.length; i += 4) {
                String modId = rows[i], path = rows[i + 1];
                // Fabric adds the builtin MixinExtras mod's config at its place in mod-id order.
                if (!extrasAdded && (explicit ? modId.equals(MIXINEXTRAS_ID) : modId.compareTo(MIXINEXTRAS_ID) > 0)) {
                    addExtras(owner, extras);
                    extrasAdded = true;
                }
                int compat = Integer.parseInt(rows[i + 2]);
                int jar = Integer.parseInt(rows[i + 3]);
                // The host supplies MixinExtras and adds its one config below. A copy a mod
                // bundles is the same mod id, which Fabric resolves to a single version.
                if (modId.equals(MIXINEXTRAS_ID)) continue;
                String previous = owner.putIfAbsent(path, modId);
                if (previous != null) {
                    throw new IllegalStateException(String.format(
                            "Non-unique Mixin config name %s used by the mods %s and %s", path, previous, modId));
                }
                URL url = jar >= 0 && jar < urls.length ? java.net.URI.create("jar:" + urls[jar] + "!/" + path).toURL() : loader.getResource(path);
                add(path, modId, compat, read(url, path));
            }
            if (!extrasAdded) addExtras(owner, extras);
        } finally {
            targetCache.clear();
            ownerCache.clear();
            gameModCache.clear();
        }
    }

    private void addExtras(Map<String, String> owner, URL extras) throws IOException {
        if (owner.putIfAbsent(MIXINEXTRAS_CONFIG, MIXINEXTRAS_ID) != null) {
            throw new IllegalStateException(String.format(
                    "Non-unique Mixin config name %s used by the mods %s and %s",
                    MIXINEXTRAS_CONFIG, owner.get(MIXINEXTRAS_CONFIG), MIXINEXTRAS_ID));
        }
        add(MIXINEXTRAS_CONFIG, MIXINEXTRAS_ID, MIXINEXTRAS_COMPAT, read(extras, MIXINEXTRAS_CONFIG));
    }

    private static JsonObject read(URL url, String path) throws IOException {
        if (url == null) throw new IOException("Mixin config " + path + " not found");
        try (InputStream in = Service.open(url)) {
            return JsonParser.parseReader(new InputStreamReader(in, StandardCharsets.UTF_8)).getAsJsonObject();
        }
    }

    private void add(String path, String modId, int compat, JsonObject config) {
        String pkg = config.has("package") && config.get("package").isJsonPrimitive()
                ? config.get("package").getAsString() : "";
        if (!pkg.isEmpty()) packagePrefixes.add(pkg);
        // Stage 1 (M12', m20): record plugin class -> declaring mod ID before Mixin loads the plugin.
        if (config.has("plugin") && config.get("plugin").isJsonPrimitive()) {
            String plugin = config.get("plugin").getAsString();
            if (!plugin.isEmpty()) {
                configPlugin.put(path, plugin);
                decaf.rt.sandbox.ModThreads.registerPluginMods(loader, plugin, List.of(modId));
            }
        }
        boolean required = config.get("required") instanceof JsonElement r && r.isJsonPrimitive() && r.getAsBoolean();
        int keptHere = 0, droppedHere = 0;
        for (String list : LIST_KEYS) {
            if (!(config.get(list) instanceof JsonArray entries)) continue;
            boolean applies = list.equals("mixins") || list.equals("client") == client;
            JsonArray kept = new JsonArray();
            for (JsonElement entry : entries) {
                if (!entry.isJsonPrimitive()) {
                    if (applies) incomplete = true;
                    kept.add(entry);
                    continue;
                }
                String name = pkg.isEmpty() ? entry.getAsString() : pkg + "." + entry.getAsString();
                if (applies) {
                    declaringConfigs.computeIfAbsent(name, k -> new LinkedHashSet<>()).add(path);
                    if (config.has("plugin")) opaqueMixins.add(name);
                }
                if (applies && !auditMixins.containsKey(name)) {
                    List<String> listed = targets(name);
                    auditMixins.put(name, Map.entry(modId, listed == null ? List.of("?")
                            : listed.stream().map(t -> t.replace('.', '/')).toList()));
                }
                // A config can list a class supplied by another jar (or on the other side).
                // ModClassLoader resolves @MixinMerged from the actual class resource.
                // A config whose fabric-compat Decaf cannot compute exactly weaves nothing:
                // the compatibility level changes how Mixin applies injectors.
                // A supported static accessor needs Mixin's real selection and
                // coprocessor even though the target itself stays in the parent.
                // The loader's Owners decides per side (P8: one is selected on a server).
                if (compat >= 0 && (weaves(name, applies)
                        || (applies && owners.shimAccessor(modId, path, name)))) {
                    kept.add(entry);
                    if (applies) {
                        keptHere++;
                        List<String> targets = targets(name);
                        if (targets != null) {
                            for (String target : targets) {
                                keptBy.computeIfAbsent(target, t -> new java.util.TreeSet<>()).add(name);
                            }
                        }
                    }
                } else if (applies) {
                    droppedHere++;
                    unwovenTargets(modId, name, required);
                }
            }
            config.add(list, kept);
        }
        woven += keptHere;
        excluded += droppedHere;
        byte[] document = GSON.toJson(config).getBytes(StandardCharsets.UTF_8);
        selected.add(new Selected(path, modId, Math.max(compat, 0), document, keptHere, droppedHere));
    }

    private final Map<String, Integer> ownerCache = new java.util.HashMap<>();
    private final Map<String, Boolean> gameModCache = new java.util.HashMap<>();

    private int ownerOf(String target) {
        Integer cached = ownerCache.get(target);
        if (cached != null) return cached;
        int owner = owners.owner(target);
        ownerCache.put(target, owner);
        return owner;
    }

    /**
     * Fast path for game/loader targets ({@link #isGame}): when no mod jar contains the class
     * (O(1) package check via {@code JarIndex}), {@code owners.owner(target)} can never return
     * {@link Weaving#MOD}, avoiding a parent-classpath zip scan across 20+ jars including shims.jar.
     */
    private boolean isGameModClass(String target) {
        Boolean cached = gameModCache.get(target);
        if (cached != null) return cached;
        boolean result;
        if (loader instanceof java.net.URLClassLoader ucl) {
            if (ucl.findResource(target.replace('.', '/') + ".class") == null) {
                result = false;
            } else {
                result = ownerOf(target) == Weaving.MOD;
            }
        } else {
            result = ownerOf(target) == Weaving.MOD;
        }
        gameModCache.put(target, result);
        return result;
    }

    /** Whether the mixin class {@code name} goes to Mixin (class docs). */
    private boolean weaves(String name, boolean applies) {
        List<String> targets = targets(name);
        // Unreadable or not a @Mixin class: Mixin itself reports it, as on real Fabric.
        if (targets == null) return true;
        for (String target : targets) {
            if (isGame(target)) {
                if (!isGameModClass(target)) return false;
                continue;
            }
            int owner = ownerOf(target);
            if (owner == Weaving.MOD) continue;
            if (owner == Weaving.PARENT) return false;
        }
        return true;
    }

    final Map<String, Map<String, Set<String>>> filteredGame = new LinkedHashMap<>();
    final List<GameMixins.Missing> missing = new ArrayList<>();
    /** Classes read to prove pinned client-key mixins; none may itself be a mixin target. */
    final Set<String> pinnedClientKeyDeps = new LinkedHashSet<>();
    /** Declaring config path -> plugin class name when a config declares a {@code plugin}. */
    private final Map<String, String> configPlugin = new LinkedHashMap<>();
    private final Map<String, Boolean> filterOnlyPluginCache = new java.util.HashMap<>();

    /**
     * Whether {@code mixin} may be altered by an {@code IMixinConfigPlugin} (dynamic
     * {@code getMixins()}, or non-empty {@code preApply}/{@code postApply}). A config plugin
     * whose bytecode directly subclasses {@code Object} and has strictly empty {@code preApply}/
     * {@code postApply} and null {@code getMixins()} can only filter listed mixins, which leaves
     * the union over listed mixins a strict over-approximation of hooks.
     */
    boolean mixinPluginOpaque(String mixin) {
        Set<String> configs = declaring(mixin);
        if (configs.isEmpty()) return true;
        for (String path : configs) {
            String plugin = configPlugin.get(path);
            if (plugin != null && !pluginIsFilterOnly(plugin)) return true;
        }
        return false;
    }

    /** Read {@code name}'s class bytes from the mod jars first (avoiding parent shims of Fabric API). */
    private byte[] modClassBytes(String name) throws ClassNotFoundException, IOException {
        if (loader instanceof java.net.URLClassLoader ucl) {
            URL url = ucl.findResource(name.replace('.', '/') + ".class");
            if (url != null) {
                try (InputStream in = Service.open(url)) {
                    return in.readAllBytes();
                }
            }
        }
        return Service.classBytes(name);
    }

    private boolean pluginIsFilterOnly(String pluginName) {
        Boolean cached = filterOnlyPluginCache.get(pluginName);
        if (cached != null) return cached;
        boolean ok = false;
        try {
            ClassModel model = CLASS_FILE.parse(modClassBytes(pluginName));
            boolean directObject = model.superclass()
                    .map(s -> s.asInternalName().equals("java/lang/Object"))
                    .orElse(false);
            if (directObject) {
                boolean preEmpty = false, postEmpty = false, getMixinsNull = false;
                String applyDesc = "(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;"
                        + "Ljava/lang/String;Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;)V";
                for (var m : model.methods()) {
                    String mname = m.methodName().stringValue();
                    String mdesc = m.methodType().stringValue();
                    if (mname.equals("preApply") && mdesc.equals(applyDesc)) {
                        var ops = m.code().orElseThrow().elementStream()
                                .filter(java.lang.classfile.Instruction.class::isInstance)
                                .map(e -> ((java.lang.classfile.Instruction) e).opcode()).toList();
                        preEmpty = ops.equals(List.of(java.lang.classfile.Opcode.RETURN));
                    } else if (mname.equals("postApply") && mdesc.equals(applyDesc)) {
                        var ops = m.code().orElseThrow().elementStream()
                                .filter(java.lang.classfile.Instruction.class::isInstance)
                                .map(e -> ((java.lang.classfile.Instruction) e).opcode()).toList();
                        postEmpty = ops.equals(List.of(java.lang.classfile.Opcode.RETURN));
                    } else if (mname.equals("getMixins") && mdesc.equals("()Ljava/util/List;")) {
                        var ops = m.code().orElseThrow().elementStream()
                                .filter(java.lang.classfile.Instruction.class::isInstance)
                                .map(e -> ((java.lang.classfile.Instruction) e).opcode()).toList();
                        getMixinsNull = ops.equals(List.of(
                                java.lang.classfile.Opcode.ACONST_NULL,
                                java.lang.classfile.Opcode.ARETURN));
                    }
                }
                ok = preEmpty && postEmpty && getMixinsNull;
            }
        } catch (ClassNotFoundException | IOException | RuntimeException unreadable) {
            ok = false;
        }
        if (ok) pinnedClientKeyDeps.add(pluginName);
        filterOnlyPluginCache.put(pluginName, ok);
        return ok;
    }

    /**
     * Byte-pinned client-key mixins whose exact effect on the target class has been verified from
     * bytecode: each entry maps mixin binary name -> (mixin sha256, helper class -> sha256,
     * exact hooked method selectors). Anything unpinned or modified falls through to strict
     * {@link #selectors(String, boolean)} (which marks any interface-adding or field-initializing
     * mixin class-wide {@code *}).
     */
    private record PinnedClientKeyMixin(String target, String digest, Map<String, String> deps, Set<String> hooks) {}

    private static final Map<String, PinnedClientKeyMixin> PINNED_CLIENT_KEY_MIXINS = Map.of(
            // Fabric API KeyMappingCategoryMixin: only sorts private SORT_ORDER via CategoryComparator
            // on RETURN of register(Identifier). Leaves non-null return value & duplicate check intact.
            "net.fabricmc.fabric.mixin.client.keymapping.KeyMappingCategoryMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.KeyMapping$Category",
                    "c85e009e800da7ee427369f4ae8cf759ef5d38d96edfc81368b27125da98a6b3",
                    Map.of("net.fabricmc.fabric.impl.client.keymapping.CategoryComparator",
                            "c7c3c5769942a3529212c8d9994a8e4edd619973327fe13e57ac05eaecb12058"),
                    Set.of("SORT_ORDER", "register_null")),
            // Fabric API KeyMappingMixin: implements abstract-only KeyMappingExtensions, initializes
            // @Unique conflictContext, hooks click/set/isDown/consumeClick/same.
            "net.fabricmc.fabric.mixin.client.keymapping.KeyMappingMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.KeyMapping",
                    "c1777add31b7122ea83894a2508bc2b5b51c41ac15d2aa3138b43324a24d68a4",
                    Map.of("net.fabricmc.fabric.impl.client.keymapping.KeyMappingExtensions",
                            "8bb3c9271bcb240c2ec33a963c9d82f710a33ea6ede0629ab330668257f08a34"),
                    Set.of("click", "set", "isDown", "consumeClick", "same")),
            // Jade KeyMappingMixin: implements abstract-only KeyMappingEx, initializes @Unique active,
            // hooks setAll/resetMapping/click/set.
            "snownee.jade.mixin.key_extension.KeyMappingMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.KeyMapping",
                    "d646581fac825ae0021de5ab2736fb2876180bd78e8264bdcd791b4dbcb5402e",
                    Map.of("snownee.jade.key_extension.KeyMappingEx",
                            "717196d611247e48d3e42e7024b8a755e1298205aa198d13cac7a29a78497642"),
                    Set.of("setAll", "resetMapping", "click", "set")),
            // Kuma KeyMappingMixin: implements abstract-only KumaKeyMapping, initializes @Unique
            // modifier/context fields, hooks same/matches(KeyEvent)/matchesMouse/isDown/isDefault/consumeClick.
            "net.blay09.mods.kuma.mixin.KeyMappingMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.KeyMapping",
                    "7d1477c9534dd470ee8985578164673340080cc5aaada51ad949ea219028c953",
                    Map.of("net.blay09.mods.kuma.api.KumaKeyMapping",
                            "07fc3ecd28842bf378a073a67af0dda70ac6a50d6dc6130df84a9ea2e461a2db",
                            "net.blay09.mods.kuma.api.KeyModifiers",
                            "562f4b428625069588e4d5bf33ce258025801df29b08994ccab074ed4e885e04",
                            "net.blay09.mods.kuma.api.KeyConflictContext",
                            "42b6400bcd24ab361db11eb1bb4bf92547930c50c7fcabc6b18875a802b3940a"),
                    Set.of("same", "matches(Lnet/minecraft/client/input/KeyEvent;)Z",
                            "matchesMouse", "isDown", "isDefault", "consumeClick")),
            // Controlify KeyMappingMixin: implements abstract-only KeyMappingHandle, empty <init>,
            // adds only controlify$* and @Unique incClickCount.
            "dev.isxander.controlify.mixins.feature.bind.KeyMappingMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.KeyMapping",
                    "501a6c7c48ab8deaa596141649f0d398955554db0db9df1b7b8b4b8645a53d2d",
                    Map.of("dev.isxander.controlify.bindings.KeyMappingHandle",
                            "fad5c6bc8b6f6ec5169fee0f539349ab78820cde801824d3552dcab2f284045e"),
                    Set.of("controlify$setPressed", "controlify$addToggleCondition", "incClickCount")),
            // PuzzlesLib KeyMappingFabricMixin: implements abstract-only ActivationContextKeyMapping,
            // empty <init>, hooks isDown and matches(KeyEvent).
            "fuzs.puzzleslib.fabric.mixin.client.KeyMappingFabricMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.KeyMapping",
                    "058d26b98bce2485ef51a7baadadf686f872f6a1f5488787ee42f663c270128e",
                    Map.of("fuzs.puzzleslib.fabric.impl.client.key.ActivationContextKeyMapping",
                            "0dca92368ecb7aeb9ef69fd5f76cba0033892905013a4a05dfe189c8b5ab3377"),
                    Set.of("isDown", "matches(Lnet/minecraft/client/input/KeyEvent;)Z")),
            // Controlify ToggleKeyMappingMixin: extends KeyMappingMixin, initializes @Unique
            // controlifyToggleSupplier, hooks setDown.
            "dev.isxander.controlify.mixins.feature.bind.ToggleKeyMappingMixin",
            new PinnedClientKeyMixin(
                    "net.minecraft.client.ToggleKeyMapping",
                    "d324b8d2822ecd35d4b19b001f3bb9e584bbde0f11e05256b2f963136dd68b34",
                    Map.of("dev.isxander.controlify.bindings.KeyMappingHandle",
                            "fad5c6bc8b6f6ec5169fee0f539349ab78820cde801824d3552dcab2f284045e"),
                    Set.of("setDown")));

    private Set<String> methodHooksFor(String mixin, String target, byte[] bytes) {
        PinnedClientKeyMixin pinned = PINNED_CLIENT_KEY_MIXINS.get(mixin);
        if (pinned != null && pinned.target.equals(target)
                && pinned.digest.equals(decaf.rt.sandbox.AsyncFiles.digest(bytes))) {
            boolean depsMatch = true;
            for (var dep : pinned.deps.entrySet()) {
                try {
                    String got = decaf.rt.sandbox.AsyncFiles.digest(modClassBytes(dep.getKey()));
                    if (!dep.getValue().equals(got)) {
                        depsMatch = false;
                        break;
                    }
                } catch (IOException | ClassNotFoundException e) {
                    depsMatch = false;
                    break;
                }
            }
            if (depsMatch) {
                pinnedClientKeyDeps.add(mixin);
                pinnedClientKeyDeps.addAll(pinned.deps.keySet());
                return pinned.hooks;
            }
        }
        return selectorsOfBytes(bytes, true);
    }

    void gameTarget(String modId, String name, String target) {
        // Every target is recorded before anything below can fail, except an accessor-only
        // mixin's (onlyAddsAccessors): an unreadable mixin class counts as changing its target.
        boolean accessorOnly;
        byte[] bytes = null;
        try {
            bytes = modClassBytes(name);
            accessorOnly = onlyAddsAccessors(CLASS_FILE.parse(bytes));
        } catch (IOException | ClassNotFoundException | IllegalArgumentException e) {
            accessorOnly = false;
        }
        if (!accessorOnly) {
            GameMixins.markTargeted(target);
            GameMixins.markMethodHooks(target, bytes == null ? null : methodHooksFor(name, target, bytes));
        }
        if (!filteredGame.computeIfAbsent(modId, k -> new LinkedHashMap<>())
                .computeIfAbsent(name, k -> new LinkedHashSet<>()).add(target)) return;
        Set<String> interfaces = new LinkedHashSet<>();
        try {
            ClassModel model = CLASS_FILE.parse(Service.classBytes(name));
            if (touchesSyncedData(model)) GameMixins.markSyncedData(target);
            // An accessor/invoker mixin is itself an interface added to its targets.
            if ((model.flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0) interfaces.add(name.replace('.', '/'));
            for (var iface : model.interfaces()) interfaces.add(iface.asInternalName());
            model.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> soft(a.annotations(), interfaces));
            model.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> soft(a.annotations(), interfaces));
            for (String iface : List.copyOf(interfaces)) parents(iface, interfaces);
        } catch (IOException | ClassNotFoundException e) {
            throw new IllegalStateException("Cannot inspect filtered mixin " + modId + " " + name + " " + target, e);
        }
        if (!interfaces.isEmpty()) missing.add(new GameMixins.Missing(modId, name, target, Set.copyOf(interfaces)));
    }

    private static final String ACCESSOR = "Lorg/spongepowered/asm/mixin/gen/Accessor;";
    private static final String INVOKER = "Lorg/spongepowered/asm/mixin/gen/Invoker;";

    /**
     * Whether a game-target mixin only adds accessor and invoker members to its targets, so it
     * cannot change what any member the target already has does (wave 1220 P4: such a target
     * stays out of {@code GameMixins.targeted}). Strict: the mixin is an interface with no
     * superinterfaces (a default inherited through one could take over a dispatch) and no
     * fields, and each method is abstract or static (no default bodies) and annotated
     * {@code @Accessor} or {@code @Invoker}, with no other Mixin annotation. A setter accessor
     * (one returning {@code void}) marks its target, {@code @Mutable} or not: it writes a field
     * the real game's later answers read (a {@code @Mutable} one even a {@code static final}
     * such as {@code Display$Default.INSTANCE}), while HotSpot leaves it unapplied (review
     * P3-2). An empty interface (friendsandfoes' {@code SpawnEggItemAccessor}) only adds itself.
     * Anything else, or a class that can't be read, counts as a mixin that changes its targets.
     */
    static boolean onlyAddsAccessors(ClassModel model) {
        if ((model.flags().flagsMask() & ClassFile.ACC_INTERFACE) == 0) return false;
        if (!model.interfaces().isEmpty() || !model.fields().isEmpty()) return false;
        for (var method : model.methods()) {
            int flags = method.flags().flagsMask();
            if ((flags & (ClassFile.ACC_ABSTRACT | ClassFile.ACC_STATIC)) == 0) return false;
            if (method.methodName().equalsString("<clinit>")) return false;
            boolean generated = false;
            List<Annotation> annotations = new ArrayList<>();
            for (var element : method) {
                if (element instanceof java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute a) annotations.addAll(a.annotations());
                if (element instanceof java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute a) annotations.addAll(a.annotations());
            }
            for (var annotation : annotations) {
                String type = annotation.className().stringValue();
                if (type.equals(ACCESSOR)) {
                    if (method.methodTypeSymbol().returnType().descriptorString().equals("V")) return false;
                    generated = true;
                } else if (type.equals(INVOKER)) generated = true;
                else if (type.startsWith("Lorg/spongepowered/") || type.startsWith("Lcom/llamalad7/")) return false;
            }
            if (!generated) return false;
        }
        return true;
    }

    /**
     * Whether a game-target mixin can change its targets' synchronized-data id pool
     * (SynchedEntityData.defineId numbers ids per class through the private
     * ClassTreeIdRegistry, from the nearest superclass that defined one). It can if it names
     * {@code SynchedEntityData.defineId} or {@code ClassTreeIdRegistry}, if an annotation
     * selects the target's static initializer ({@code "<clinit>"}), or if its own static
     * initializer, which Mixin appends to the target's ({@code MixinApplicatorStandard}), may
     * run code other than the JDK's, the game's or its own ({@link #clinitLeavesPlainCode}):
     * a helper method or another class's initializer can call {@code defineId(Target.class,
     * ...)} without the mixin naming it (review P1-1). Never applied on HotSpot, such a mixin
     * would leave the game's pool differing from the captured 26.3 table.
     */
    static boolean touchesSyncedData(ClassModel model) {
        if (clinitLeavesPlainCode(model)) return true;
        for (var entry : model.constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.MemberRefEntry ref
                    && ref.owner().asInternalName().equals("net/minecraft/network/syncher/SynchedEntityData")
                    && ref.name().equalsString("defineId")) return true;
            if (entry instanceof java.lang.classfile.constantpool.ClassEntry type
                    && type.asInternalName().equals("net/minecraft/util/ClassTreeIdRegistry")) return true;
        }
        for (var method : model.methods()) {
            for (var element : method) {
                if (element instanceof java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute a
                        && selectsClinit(a.annotations())) return true;
                if (element instanceof java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute a
                        && selectsClinit(a.annotations())) return true;
            }
        }
        return false;
    }

    /**
     * Whether the mixin's static initializer, or a method of its own it reaches (a direct call or
     * a {@code LambdaMetafactory} implementation handle), uses a class other than the JDK's,
     * the game's ({@code net/minecraft}, {@code com/mojang}) or the mixin itself: an invoke, a
     * field access, a {@code new} or a class constant; or reflection or method handles
     * ({@code java/lang/reflect}, {@code java/lang/invoke}, {@code Class}, {@code ClassLoader},
     * {@code ServiceLoader}, a method-handle, method-type or dynamic constant, an
     * {@code invokedynamic} bootstrap other than {@code LambdaMetafactory} /
     * {@code StringConcatFactory}); or a call to a method the mixin doesn't declare. Such code
     * may reach {@code defineId} for the target, so the target's pool is unknown. Deliberately
     * coarse: the settled 198's ten entity-chain mixins with a static initializer use only JDK,
     * DFU and game members, so none is marked (review P1-1 scan).
     */
    static boolean clinitLeavesPlainCode(ClassModel model) {
        String self = model.thisClass().asInternalName();
        Map<String, java.lang.classfile.MethodModel> own = new LinkedHashMap<>();
        for (var method : model.methods()) {
            own.put(method.methodName().stringValue() + method.methodType().stringValue(), method);
        }
        java.util.ArrayDeque<String> work = new java.util.ArrayDeque<>();
        Set<String> seen = new LinkedHashSet<>();
        if (own.containsKey("<clinit>()V")) {
            work.add("<clinit>()V");
            seen.add("<clinit>()V");
        }
        while (!work.isEmpty()) {
            var method = own.get(work.pop());
            if (method == null) return true;
            var code = method.code();
            if (code.isEmpty()) continue;
            for (var element : code.get()) {
                if (element instanceof java.lang.classfile.instruction.InvokeInstruction call) {
                    String owner = call.owner().asInternalName();
                    if (owner.equals(self)) {
                        String key = call.name().stringValue() + call.type().stringValue();
                        if (seen.add(key)) work.add(key);
                    } else if (!plainClass(owner)) return true;
                } else if (element instanceof java.lang.classfile.instruction.FieldInstruction field) {
                    String owner = field.owner().asInternalName();
                    if (!owner.equals(self) && !plainClass(owner)) return true;
                } else if (element instanceof java.lang.classfile.instruction.NewObjectInstruction made) {
                    String type = made.className().asInternalName();
                    if (!type.equals(self) && !plainClass(type)) return true;
                } else if (element instanceof java.lang.classfile.instruction.InvokeDynamicInstruction indy) {
                    var bootstrap = indy.invokedynamic().bootstrap();
                    String factory = bootstrap.bootstrapMethod().reference().owner().asInternalName();
                    if (factory.equals("java/lang/invoke/StringConcatFactory")) continue;
                    if (!factory.equals("java/lang/invoke/LambdaMetafactory")) return true;
                    for (var argument : bootstrap.arguments()) {
                        if (!(argument instanceof java.lang.classfile.constantpool.MethodHandleEntry handle)) continue;
                        var target = handle.reference();
                        String owner = target.owner().asInternalName();
                        if (owner.equals(self)) {
                            String key = target.name().stringValue() + target.type().stringValue();
                            if (seen.add(key)) work.add(key);
                        } else if (!plainClass(owner)) return true;
                    }
                } else if (element instanceof java.lang.classfile.instruction.ConstantInstruction.LoadConstantInstruction load) {
                    var entry = load.constantEntry();
                    if (entry instanceof java.lang.classfile.constantpool.ClassEntry type) {
                        String name = type.asInternalName();
                        if (!name.equals(self) && !plainClass(name)) return true;
                    } else if (entry instanceof java.lang.classfile.constantpool.MethodHandleEntry
                            || entry instanceof java.lang.classfile.constantpool.MethodTypeEntry
                            || entry instanceof java.lang.classfile.constantpool.ConstantDynamicEntry) {
                        return true;
                    }
                }
            }
        }
        return false;
    }

    /** A JDK or game class that is not a reflection or method-handle entry point; arrays by element. */
    private static boolean plainClass(String name) {
        int dims = 0;
        while (dims < name.length() && name.charAt(dims) == '[') dims++;
        if (dims > 0) {
            String element = name.substring(dims);
            if (!element.startsWith("L")) return true;
            name = element.substring(1, element.length() - 1);
        }
        if (name.startsWith("java/lang/reflect/") || name.startsWith("java/lang/invoke/")
                || name.equals("java/lang/Class") || name.equals("java/lang/ClassLoader")
                || name.equals("java/util/ServiceLoader") || name.startsWith("sun/misc/")
                || name.startsWith("jdk/internal/")) return false;
        return name.startsWith("java/") || name.startsWith("javax/") || name.startsWith("jdk/")
                || name.startsWith("sun/") || name.startsWith("net/minecraft/")
                || name.startsWith("com/mojang/");
    }

    private static boolean selectsClinit(List<Annotation> annotations) {
        for (var annotation : annotations) {
            for (var pair : annotation.elements()) {
                if (selectsClinit(pair.value())) return true;
            }
        }
        return false;
    }

    private static boolean selectsClinit(AnnotationValue value) {
        return switch (value) {
            case AnnotationValue.OfString text -> text.stringValue().contains("<clinit>");
            case AnnotationValue.OfArray array -> {
                for (var item : array.values()) if (selectsClinit(item)) yield true;
                yield false;
            }
            case AnnotationValue.OfAnnotation nested -> selectsClinit(List.of(nested.annotation()));
            default -> false;
        };
    }

    private static void soft(List<Annotation> annotations, Set<String> interfaces) {
        for (var annotation : annotations) {
            if (!annotation.className().equalsString("Lorg/spongepowered/asm/mixin/Implements;")) continue;
            for (var element : annotation.elements()) {
                if (!(element.value() instanceof AnnotationValue.OfArray array)) continue;
                for (var item : array.values()) {
                    if (!(item instanceof AnnotationValue.OfAnnotation nested)) continue;
                    for (var pair : nested.annotation().elements()) {
                        if (pair.name().equalsString("iface") && pair.value() instanceof AnnotationValue.OfClass type) {
                            String descriptor = type.className().stringValue();
                            interfaces.add(descriptor.substring(1, descriptor.length() - 1));
                        }
                    }
                }
            }
        }
    }

    private static void parents(String name, Set<String> interfaces) throws IOException {
        try {
            for (var parent : CLASS_FILE.parse(Service.classBytes(name)).interfaces()) {
                if (interfaces.add(parent.asInternalName())) parents(parent.asInternalName(), interfaces);
            }
        } catch (ClassNotFoundException optional) {
            // Keep the name itself. Resolving it here would load an optional dependency.
        }
    }

    String gameReport() {
        return GSON.toJson(filteredGame);
    }

    private void unwovenTargets(String modId, String name, boolean required) {
        List<String> targets = targets(name);
        if (targets == null) return;
        for (String target : targets) {
            if (isGame(target)) {
                if (isGameModClass(target)) {
                    unwoven.add(target);
                    if (required) unwovenRequired.add(target);
                } else {
                    gameTarget(modId, name, target);
                }
                continue;
            }
            int owner = ownerOf(target);
            if (owner == Weaving.MOD) {
                unwoven.add(target);
                if (required) unwovenRequired.add(target);
            } else if (owner == Weaving.PARENT && knotTransforms(target)) {
                unwovenParents.add(target);
            }
        }
    }

    /**
     * A game, game-engine or loader name: the shims and Decaf's host own these, so a mixin
     * into one is H5a's (hooks, interface mixins, counts). Fabric API classes missing from the
     * shims count here too, never as an absent optional mod.
     */
    static boolean isGame(String name) {
        return name.startsWith("net.minecraft.") || name.startsWith("com.mojang.")
                || name.startsWith("net.fabricmc.");
    }

    /**
     * Whether Knot would hand this parent class to Mixin. It transforms every class it loads
     * except the JDK's (the platform loader defines them) and log4j's; Mixin, ASM and
     * MixinExtras are the weaver itself.
     */
    static boolean knotTransforms(String name) {
        for (String prefix : KNOT_EXCLUDED) {
            if (name.startsWith(prefix)) return false;
        }
        return true;
    }

    /** Injector annotations (Mixin's and MixinExtras'): their {@code method} selects target methods. */
    private static final Set<String> INJECTORS = Set.of(
            "Lorg/spongepowered/asm/mixin/injection/Inject;",
            "Lorg/spongepowered/asm/mixin/injection/Redirect;",
            "Lorg/spongepowered/asm/mixin/injection/ModifyArg;",
            "Lorg/spongepowered/asm/mixin/injection/ModifyArgs;",
            "Lorg/spongepowered/asm/mixin/injection/ModifyVariable;",
            "Lorg/spongepowered/asm/mixin/injection/ModifyConstant;");
    private static final String SHADOW = "Lorg/spongepowered/asm/mixin/Shadow;";

    /**
     * Realpack-r20: the audit row ({@code modId \t mixin \t targets \t names}, lists
     * comma-separated) of mixin class {@code mixin} of mod {@code modId} with {@code targets}
     * (internal names; {@code ?} when unreadable). Its names are
     * the target methods its injectors select (the name before {@code (} or {@code :}, owner
     * prefix dropped; {@code *} for anything else: a wildcard, a regex, a {@code target = @Desc}
     * selector) and the methods it declares (an added method or {@code @Overwrite}), less its
     * {@code @Shadow} stubs. Unreadable bytes give {@code *}.
     */
    static String auditRow(String modId, String mixin, List<String> targets) {
        return modId + "\t" + mixin + "\t" + String.join(",", targets)
                + "\t" + String.join(",", selectors(mixin, false));
    }

    /** Each selected config's refmap, by config name. */
    static Map<String, IReferenceMapper> mappers(java.util.Collection<?> selected) throws ReflectiveOperationException {
        Map<String, IReferenceMapper> mappers = new java.util.HashMap<>();
        for (Object config : selected) {
            var getter = config.getClass().getDeclaredMethod("getReferenceMapper");
            getter.setAccessible(true);
            mappers.put(((org.spongepowered.asm.mixin.extensibility.IMixinConfig) config).getName(),
                    (IReferenceMapper) getter.invoke(config));
        }
        return mappers;
    }

    /** The configs that list {@code mixin} on this side; none for one a plugin added. */
    Set<String> declaring(String mixin) {
        return declaringConfigs.getOrDefault(mixin, Set.of());
    }

    /** Every class {@code mixin} may target, before and after its refmaps, or null when unknown. */
    Set<String> possibleTargets(String mixin, Map<String, IReferenceMapper> mappers) {
        List<String> targets = auditMixins.get(mixin).getValue();
        if (targets.isEmpty() || targets.contains("?")) return null;
        var possible = new LinkedHashSet<>(targets);
        for (String path : declaring(mixin)) {
            // MixinInfo.DeclaredTarget.of remaps string targets, even for an
            // excluded mixin. The prepared config also knows plugin/default refmaps.
            IReferenceMapper mapper = mappers.get(path);
            if (mapper == null) return null;
            if (mapper.isDefault()) continue;
            String ref = mixin.replace('.', '/');
            for (String raw : softTargets.getOrDefault(mixin, Set.of())) {
                String mapped = mapper instanceof IClassReferenceMapper classes
                        ? classes.remapClassName(ref, raw) : mapper.remap(ref, raw);
                if (mapped != null) possible.add(mapped);
            }
        }
        return possible;
    }

    /** Include game targets removed by weaves(), and plugin additions from readSelection. */
    String[] gameFileHooks(boolean extension, Map<String, IReferenceMapper> mappers) {
        if (incomplete) return new String[]{"?"};
        Set<String> changes = new java.util.TreeSet<>();
        for (var entry : auditMixins.entrySet()) {
            String mixin = entry.getKey();
            Set<String> possible = possibleTargets(mixin, mappers);
            if (possible == null) return new String[]{"?"};
            boolean opaque = extension || opaqueMixins.contains(mixin)
                    || declaring(mixin).stream().anyMatch(path -> !mappers.get(path).isDefault());
            Set<String> names = opaque ? Set.of("*") : selectors(mixin, true);
            for (String raw : possible) {
                String owner = raw.replace('.', '/');
                if (owner.isBlank() || owner.contains("#") || !owner.equals(owner.strip())) return new String[]{"?"};
                if (names.contains("*")) changes.add(owner);
                else for (String name : names) changes.add(owner + "#" + name);
            }
        }
        return changes.toArray(String[]::new);
    }

    private static Set<String> selectors(String mixin, boolean game) {
        try {
            return selectorsOfBytes(Service.classBytes(mixin), game);
        } catch (ClassNotFoundException | IOException | RuntimeException unreadable) {
            return Set.of("*");
        }
    }

    private static Set<String> selectorsOfBytes(byte[] bytes, boolean game) {
        Set<String> names = new java.util.TreeSet<>();
        try {
            ClassModel model = CLASS_FILE.parse(bytes);
            // Added interfaces can bring new default-method initialization.
            if (game && (!model.interfaces().isEmpty()
                    || model.findAttribute(Attributes.runtimeInvisibleAnnotations()).stream()
                            .flatMap(a -> a.annotations().stream())
                            .anyMatch(a -> a.className().equalsString("Lorg/spongepowered/asm/mixin/Implements;")))) {
                return Set.of("*");
            }
            for (var method : model.methods()) {
                List<Annotation> annotations = new ArrayList<>();
                method.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> annotations.addAll(a.annotations()));
                method.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> annotations.addAll(a.annotations()));
                boolean injector = false, shadow = false;
                for (Annotation annotation : annotations) {
                    String type = annotation.className().stringValue();
                    if (type.equals(SHADOW)) shadow = true;
                    if (game && type.equals("Lorg/spongepowered/asm/mixin/Overwrite;")
                            && annotation.elements().stream().anyMatch(e -> e.name().equalsString("aliases"))) {
                        return Set.of("*");
                    }
                    if (!INJECTORS.contains(type) && !type.startsWith("Lcom/llamalad7/mixinextras/injector/")) continue;
                    injector = true;
                    boolean named = false;
                    for (var element : annotation.elements()) {
                        if (game && element.name().equalsString("target")) names.add("*");
                        if (!element.name().equalsString("method")) continue;
                        List<AnnotationValue> values = element.value() instanceof AnnotationValue.OfArray array
                                ? array.values() : List.of(element.value());
                        for (AnnotationValue value : values) {
                            named = true;
                            if (value instanceof AnnotationValue.OfString text) {
                                names.add(game ? gameSelector(text.stringValue()) : selectorName(text.stringValue()));
                            } else names.add("*");
                        }
                    }
                    if (!named) names.add("*");
                }
                if (!injector && !shadow) {
                    String name = method.methodName().stringValue();
                    if (!game) names.add(name);
                    else if (name.equals("<init>")) {
                        // Mixin copies instance initialization into target constructors of
                        // any descriptor. javac's empty super() stub contributes nothing.
                        var ops = method.code().orElseThrow().elementStream()
                                .filter(java.lang.classfile.Instruction.class::isInstance)
                                .map(e -> ((java.lang.classfile.Instruction) e).opcode()).toList();
                        if (!ops.equals(List.of(java.lang.classfile.Opcode.ALOAD_0,
                                java.lang.classfile.Opcode.INVOKESPECIAL, java.lang.classfile.Opcode.RETURN))) {
                            names.add(name);
                        }
                    } else names.add(name + method.methodType().stringValue());
                }
            }
        } catch (RuntimeException unreadable) {
            // Unreadable here (a malformed class, or one Decaf refuses to read for a mod): it
            // may touch anything. This never changes the launch; only the audit reads it.
            names.add("*");
        }
        return names;
    }

    private static String gameSelector(String selector) {
        String name = selectorName(selector);
        if ("*".equals(name) || selector.contains(":")) return "*";
        int start = selector.indexOf('(');
        if (start < 0) return name;
        String descriptor = selector.substring(start);
        // Reject malformed or dynamic selectors rather than matching a literal
        // that Mixin could normalize, remap or broaden.
        java.lang.constant.MethodTypeDesc.ofDescriptor(descriptor);
        return name + descriptor;
    }

    /** A selector's method name, or {@code *} when it is not a plain name. */
    private static String selectorName(String selector) {
        String s = selector;
        if (s.startsWith("L") && s.indexOf(';') > 0) s = s.substring(s.indexOf(';') + 1);
        int end = s.length();
        for (int i = 0; i < s.length(); i++) {
            if (s.charAt(i) == '(' || s.charAt(i) == ':') {
                end = i;
                break;
            }
        }
        String name = s.substring(0, end);
        if (name.isEmpty()) return "*";
        if (name.equals("<init>") || name.equals("<clinit>")) return name;
        for (int i = 0; i < name.length(); i++) {
            if (!Character.isJavaIdentifierPart(name.charAt(i))) return "*";
        }
        return name;
    }

    private final Map<String, List<String>> targetCache = new LinkedHashMap<>();

    /** The binary names a {@code @Mixin} class targets, or null if it is no readable mixin. */
    private List<String> targets(String mixin) {
        return targetCache.computeIfAbsent(mixin, name -> {
            byte[] bytes;
            try {
                bytes = Service.classBytes(name);
            } catch (ClassNotFoundException | IOException e) {
                return null;
            }
            ClassModel model;
            try {
                model = CLASS_FILE.parse(bytes);
            } catch (IllegalArgumentException malformed) {
                return null;
            }
            List<Annotation> annotations = new ArrayList<>();
            model.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> annotations.addAll(a.annotations()));
            model.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> annotations.addAll(a.annotations()));
            for (Annotation annotation : annotations) {
                if (!annotation.className().equalsString(MIXIN)) continue;
                List<String> out = new ArrayList<>();
                for (var element : annotation.elements()) {
                    if (!(element.value() instanceof AnnotationValue.OfArray array)) continue;
                    for (AnnotationValue value : array.values()) {
                        if (value instanceof AnnotationValue.OfClass type) {
                            String descriptor = type.className().stringValue();
                            if (descriptor.startsWith("L") && descriptor.endsWith(";"))
                                out.add(descriptor.substring(1, descriptor.length() - 1).replace('/', '.'));
                        } else if (value instanceof AnnotationValue.OfString text) {
                            softTargets.computeIfAbsent(name, k -> new LinkedHashSet<>()).add(text.stringValue());
                            out.add(text.stringValue().replace('/', '.'));
                        }
                    }
                }
                return out;
            }
            return null;
        });
    }
}
