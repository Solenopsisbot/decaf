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
    record Selected(String path, String modId, int compat, byte[] document, int woven, int excluded, boolean askedAll) {}

    /**
     * A mixin that applies on this side but that Decaf leaves out of the weave. M1 (P1-1): when
     * {@link Decisions#installed()} is true it is served to Mixin anyway ({@link Decisions#askOnly}),
     * so Mixin asks any plugin and records Mixin's own refmap-remapped
     * declared targets for plugin and plugin-less configs alike; {@link #settle} replays every
     * row, with the targets the plugin kept when that is known.
     */
    record LeftOut(String modId, String name, boolean required, String config) {}

    final List<LeftOut> leftOut = new ArrayList<>();
    private final Map<String, LeftOut> softRoutes = new LinkedHashMap<>();
    // Raw mod targets no longer left out after parseTargets routed a mixed
    // declaration to Sponge. Only used before the final guard set is published.
    final Set<String> promotedTargets = java.util.concurrent.ConcurrentHashMap.newKeySet();
    /** M1: each mixin listed on this side by a config with a plugin, with that plugin's class. */
    final Map<String, String> pluginOf = new LinkedHashMap<>();
    /** P3-C: every plugin class declaring a mixin across all configs on this side. */
    final Map<String, Set<String>> pluginsOf = new LinkedHashMap<>();
    /** P1-2 / P1-C: each non-MixinExtras config path declaring a plugin class -> that plugin's class name. */
    final Map<String, String> configPlugin = new LinkedHashMap<>();
    /** Unlisted parent documents are served and checked for plugin exactness, never added as roots. */
    final List<Selected> parentDocuments = new ArrayList<>();
    private final Set<String> declaredPaths = new LinkedHashSet<>();
    private final Set<String> seenParents = new LinkedHashSet<>();
    private final Map<String, String> parentLink = new LinkedHashMap<>();

    /** R4 P2-3: strip any leading {@code /} from a Mixin config path so keys match {@link Service#getResourceAsStream}. */
    static String normalizePath(String path) {
        if (path == null) return "";
        int i = 0;
        while (i < path.length() && path.charAt(i) == '/') i++;
        return i == 0 ? path : path.substring(i);
    }
    /** M1: mixins whose targets {@link #settle} replaced with a known plugin decision. */
    final Set<String> settled = new LinkedHashSet<>();
    /** M1: per mod id, the listed mixins a known plugin decision removed (no target kept). */
    final Map<String, Set<String>> removed = new java.util.TreeMap<>();
    /** M1: per mod id, the listed mixins a known plugin decision kept only some targets of. */
    final Map<String, Set<String>> narrowed = new java.util.TreeMap<>();
    /** Game targets {@link #gameTarget} marked targeted / synced-data since the last {@link #settle}. */
    private final Set<String> targetedMarks = new LinkedHashSet<>();
    private final Set<String> syncedMarks = new LinkedHashSet<>();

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
    final Map<String, Set<String>> declaringConfigs = new LinkedHashMap<>();
    private final Map<String, Set<String>> hardTargets = new LinkedHashMap<>();
    private final Map<String, Set<String>> softTargets = new LinkedHashMap<>();
    private boolean incomplete;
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
                declaredPaths.add(normalizePath(rows[i + 1]));
            }
            if (extras != null) declaredPaths.add(MIXINEXTRAS_CONFIG);
            for (int i = 0; i + 3 < rows.length; i += 4) {
                String modId = rows[i], path = normalizePath(rows[i + 1]);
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
                provenance(path, url);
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
        provenance(MIXINEXTRAS_CONFIG, extras);
    }

    /** E1: served configs that are not the document Knot gives Mixin, and why ({@link #provenance}). */
    final Map<String, String> misread = new LinkedHashMap<>();

    /**
     * E1: Decaf serves a config from the jar that declares it. Fabric hands Mixin only its name,
     * and Knot answers a resource name with the first copy on the class path, whichever jar holds
     * it. When that copy differs, real Mixin reads another package, plugin or refmap than the
     * served document has, so nothing may be concluded from the served one.
     */
    private void provenance(String path, URL served) {
        if (!(loader instanceof java.net.URLClassLoader mods)) {
            misread.put(path, "no class path to look it up on");
            return;
        }
        URL first = mods.findResource(path);
        if (first == null || first.toString().equals(served.toString())) return;
        try (InputStream a = Service.open(first); InputStream b = Service.open(served)) {
            if (!java.util.Arrays.equals(a.readAllBytes(), b.readAllBytes())) {
                misread.put(path, "another jar supplies a different one first");
            }
        } catch (IOException e) {
            misread.put(path, "an earlier copy is unreadable");
        }
    }

    private static JsonObject read(URL url, String path) throws IOException {
        if (url == null) throw new IOException("Mixin config " + path + " not found");
        try (InputStream in = Service.open(url)) {
            return JsonParser.parseReader(new InputStreamReader(in, StandardCharsets.UTF_8)).getAsJsonObject();
        }
    }

    private void add(String path, String modId, int compat, JsonObject config) {
        addConfig(path, modId, compat, config, false);
    }

    private void addConfig(String rawPath, String modId, int compat, JsonObject config, boolean isParent) {
        String path = normalizePath(rawPath);
        // P1-C / R4 P2-3: follow unlisted "parent" config chains (stripping leading `/` and
        // resolving mod-first like Service.getResourceAsStream) before processing this config so
        // parent plugins are registered in ModThreads & configPlugin across multi-hop shared chains.
        if (config.has("parent") && config.get("parent").isJsonPrimitive()) {
            String normParent = normalizePath(config.get("parent").getAsString());
            config.addProperty("parent", normParent);
            if (!normParent.isEmpty() && !MIXINEXTRAS_CONFIG.equals(normParent)
                    && !declaredPaths.contains(normParent)) {
                parentLink.putIfAbsent(path, normParent);
                if (seenParents.add(normParent)) {
                    URL parentUrl = loader instanceof java.net.URLClassLoader ucl
                            ? ucl.findResource(normParent) : loader.getResource(normParent);
                    if (parentUrl != null) {
                        try {
                            addConfig(normParent, modId, compat, read(parentUrl, normParent), true);
                        } catch (IOException | RuntimeException ignored) {
                            // Let Mixin surface any unreadable or malformed parent config itself.
                        }
                    }
                } else {
                    Set<String> visited = new LinkedHashSet<>();
                    for (String anc = normParent; anc != null && visited.add(anc); anc = parentLink.get(anc)) {
                        String existingPlugin = configPlugin.get(anc);
                        if (existingPlugin != null) {
                            decaf.rt.sandbox.ModThreads.registerPluginMods(loader, existingPlugin, List.of(modId));
                        }
                    }
                }
            }
        }
        String pkg = config.has("package") && config.get("package").isJsonPrimitive()
                ? config.get("package").getAsString() : "";
        if (!pkg.isEmpty()) packagePrefixes.add(pkg);
        // Stage 1 (M12', m20): record plugin class -> declaring mod ID before Mixin loads the plugin.
        String plugin = null;
        if (config.has("plugin") && config.get("plugin").isJsonPrimitive()) {
            plugin = config.get("plugin").getAsString();
            if (!plugin.isEmpty()) {
                decaf.rt.sandbox.ModThreads.registerPluginMods(loader, plugin, List.of(modId));
                if (!MIXINEXTRAS_CONFIG.equals(path)) {
                    configPlugin.putIfAbsent(path, plugin);
                }
            } else {
                plugin = null;
            }
        }
        // M1 (P1-1): with the pinned edits in place, every left-out mixin on this side (plugin
        // configs and plugin-less configs alike) is served as askOnly, so Mixin asks any plugin
        // and records Mixin's own refmap-remapped declared targets (Decisions.declared) without
        // resolving or weaving game targets.
        boolean asking = Decisions.installed();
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
                    if (plugin != null) {
                        pluginOf.putIfAbsent(name, plugin);
                        pluginsOf.computeIfAbsent(name, k -> new LinkedHashSet<>()).add(plugin);
                    }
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
                if (asking && applies && compat >= 0 && hasSoftTargets(name)) {
                    softRoutes.putIfAbsent(name, new LeftOut(modId, name, required, path));
                }
                if (compat >= 0 && (weaves(name)
                        || (applies && (owners.shimAccessor(modId, path, name) || shimInvoker(config, name))))) {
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
                    // Until Mixin has asked the plugin, every listed target is assumed.
                    unwovenTargets(modId, name, required, null);
                    leftOut.add(new LeftOut(modId, name, required, path));
                    if (asking) {
                        kept.add(entry);
                        Decisions.askOnly.add(name);
                    }
                }
            }
            config.add(list, kept);
        }
        woven += keptHere;
        excluded += droppedHere;
        byte[] document = GSON.toJson(config).getBytes(StandardCharsets.UTF_8);
        Selected row = new Selected(path, modId, Math.max(compat, 0), document, keptHere, droppedHere,
                droppedHere == 0 || asking);
        (isParent ? parentDocuments : selected).add(row);
    }

    /**
     * At parseTargets the real refmap and plugin have both run. Only re-route a supported,
     * unambiguous listing when the mapper actually introduced a new target. In particular
     * a decline cannot promote a filtered mixin or override an unsupported compatibility.
     */
    void route(String config, String name, List<String> effective) {
        LeftOut row = softRoutes.get(name);
        if (row == null || !row.config().equals(config) || declaringConfigs.get(name).size() != 1
                || targets(name).containsAll(effective)) return;
        if (weaves(effective)) {
            if (!Decisions.askOnly.remove(name)) return;
            leftOut.remove(row);
            // acceptTargets may load a survivor before settle(). Do not
            // attribute the obsolete guard to the plugin doing that load.
            for (String target : targets(name)) {
                if (!unwoven.contains(target) || !effective.contains(target)) continue;
                boolean shared = leftOut.stream().anyMatch(other -> {
                    List<String> raw = targets(other.name());
                    return raw == null || raw.contains(target);
                });
                if (!shared) promotedTargets.add(target);
            }
            woven++;
            excluded--;
        } else if (Decisions.askOnly.add(name)) {
            leftOut.add(row);
            promotedTargets.removeAll(targets(name));
            promotedTargets.removeAll(effective);
            woven--;
            excluded++;
        }
    }

    /**
     * M1 (docs/hotspot/mixin.md, "Plugin decisions"): after Mixin selected, give each listed
     * mixin with a known decision, including pluginless configs ({@code known} maps plugin
     * class to whether they are) the targets the plugin kept, and rebuild what the left-out
     * mixins' targets fed: {@link #unwoven}, {@link #unwovenRequired}, {@link #unwovenParents},
     * {@link #filteredGame}, {@link #missing} and the audit rows. A mixin whose plugin is not
     * known, or whose decision was not recorded, keeps every listed target, as before M1.
     * Called once, before {@code MixinWeaver.readSelection} adds the plugins' companions.
     */
    void settle(Map<String, Boolean> known, Set<String> invalidMixins) {
        settled.clear();
        removed.clear();
        narrowed.clear();
        for (String mixin : declaringConfigs.keySet()) {
            if (invalidMixins.contains(mixin)) continue;
            // P3-C: require every declaring plugin (multi-plugin collision) AND the preparing
            // config's plugin recorded by Decisions.Decided.config() to be trusted.
            Set<String> allPlugins = pluginsOf.getOrDefault(mixin, Set.of());
            if (!allPlugins.stream().allMatch(p -> Boolean.TRUE.equals(known.get(p)))) continue;
            String preparingConfig = Decisions.decidedConfig(mixin);
            if (preparingConfig != null) {
                String preparingPlugin = configPlugin.get(preparingConfig);
                if (preparingPlugin != null && !Boolean.TRUE.equals(known.get(preparingPlugin))) continue;
            }
            List<String> kept = Decisions.decided(mixin);
            if (kept == null) continue;
            settled.add(mixin);
            var row = auditMixins.get(mixin);
            if (row == null) continue;
            List<String> listed = targets(mixin);
            if (kept.isEmpty()) {
                auditMixins.remove(mixin);
                removed.computeIfAbsent(row.getKey(), k -> new java.util.TreeSet<>()).add(mixin);
            } else {
                auditMixins.put(mixin, Map.entry(row.getKey(), kept.stream().map(t -> t.replace('.', '/')).toList()));
                if (listed == null || !new LinkedHashSet<>(kept).containsAll(listed)
                        || !new LinkedHashSet<>(listed).containsAll(kept)) {
                    narrowed.computeIfAbsent(row.getKey(), k -> new java.util.TreeSet<>()).add(mixin);
                }
            }
        }
        unwoven.clear();
        unwovenRequired.clear();
        unwovenParents.clear();
        filteredGame.clear();
        applicationCode.clear();
        missing.clear();
        targetedMarks.clear();
        syncedMarks.clear();
        for (LeftOut row : leftOut) {
            unwovenTargets(row.modId(), row.name(), row.required(),
                    settled.contains(row.name()) ? Decisions.decided(row.name()) : null);
        }
    }

    /** M1: what {@link #settle} left marked, for {@code GameMixins.settle} after the companions. */
    Set<String> targetedMarks() {
        return targetedMarks;
    }

    Set<String> syncedMarks() {
        return syncedMarks;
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

    /**
     * Whether the loader refuses every proxy of static invoker mixin {@code name} at its call
     * ({@link Weaving.Owners#shimInvoker}). A refmap can rename the invoked method, and a plugin
     * or a parent config can supply one, so a config with any of them keeps the ordinary filter.
     */
    private boolean shimInvoker(JsonObject config, String name) {
        if (config.has("plugin") || config.has("parent") || config.has("refmap")) return false;
        try {
            return owners.shimInvoker(name, Service.classBytes(name));
        } catch (IOException | ClassNotFoundException unreadable) {
            return false;
        }
    }

    /** Whether the mixin class {@code name} goes to Mixin (class docs). */
    private boolean weaves(String name) {
        List<String> targets = targets(name);
        // Unreadable or not a @Mixin class: Mixin itself reports it, as on real Fabric.
        return targets == null || weaves(targets);
    }

    private boolean weaves(List<String> targets) {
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
    /** What the game-target mixins themselves name of {@link ApplicationCode}. */
    final Set<String> applicationCode = new LinkedHashSet<>();

    void gameTarget(String modId, String name, String target) {
        // Every target is recorded before anything below can fail, except an accessor-only
        // mixin's (onlyAddsAccessors): an unreadable mixin class counts as changing its target.
        boolean accessorOnly;
        try {
            accessorOnly = onlyAddsAccessors(CLASS_FILE.parse(Service.classBytes(name)));
        } catch (IOException | ClassNotFoundException | IllegalArgumentException e) {
            accessorOnly = false;
        }
        if (!accessorOnly) {
            GameMixins.markTargeted(target);
            targetedMarks.add(target);
        }
        if (!filteredGame.computeIfAbsent(modId, k -> new LinkedHashMap<>())
                .computeIfAbsent(name, k -> new LinkedHashSet<>()).add(target)) return;
        Set<String> interfaces = new LinkedHashSet<>();
        try {
            ClassModel model = CLASS_FILE.parse(Service.classBytes(name));
            ApplicationCode.named(model, applicationCode);
            if (touchesSyncedData(model)) {
                GameMixins.markSyncedData(target);
                syncedMarks.add(target);
            }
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

    /**
     * B1 / B5: whether {@code target} (binary name) is a real parent-loaded (or absent declared
     * server classpath) library class that Knot transforms and Decaf cannot weave (including
     * non-shim {@code com.mojang.*} and {@code net.fabricmc.*} libraries such as Brigadier, DFU,
     * Mojang logging, or absent server libraries such as {@code joptsimple.*} / {@code oshi.*}).
     */
    static boolean isParentLibrary(String target, Weaving.Owners owners) {
        int owner = owners.owner(target);
        String internal = target.replace('.', '/');
        if (target.startsWith("net.minecraft.") || owners.isShim(internal)) return false;
        if (!knotTransforms(target)) return false;
        return owner == Weaving.PARENT
                || (owner == Weaving.ABSENT && decaf.rt.sandbox.RealLoads.declaredServerClasspath(internal));
    }

    /** {@code decided}: the targets a known plugin decision kept, or null for every listed one. */
    private void unwovenTargets(String modId, String name, boolean required, List<String> decided) {
        List<String> targets = decided != null ? decided : targets(name);
        if (targets == null) return;
        for (String target : targets) {
            if (isGame(target)) {
                if (isGameModClass(target)) {
                    unwoven.add(target);
                    if (required) unwovenRequired.add(target);
                } else {
                    gameTarget(modId, name, target);
                    if (isParentLibrary(target, owners)) {
                        unwovenParents.add(target);
                    }
                }
                continue;
            }
            int owner = ownerOf(target);
            if (owner == Weaving.MOD) {
                unwoven.add(target);
                if (required) unwovenRequired.add(target);
            } else if ((owner == Weaving.PARENT
                    || (owner == Weaving.ABSENT
                            && decaf.rt.sandbox.RealLoads.declaredServerClasspath(target.replace('.', '/'))))
                    && knotTransforms(target)) {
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
        return Weaving.knotTransforms(name);
    }

    /** Injector annotations (Mixin's and MixinExtras'): their {@code method} selects target methods. */
    static final Set<String> INJECTORS = Set.of(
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
            mappers.put(normalizePath(((org.spongepowered.asm.mixin.extensibility.IMixinConfig) config).getName()),
                    (IReferenceMapper) getter.invoke(config));
        }
        return mappers;
    }

    /** Whether a config that applies on this side could not be read. */
    boolean incomplete() {
        return incomplete;
    }

    /** Declaring configs on this side, including the source of prepared companions. */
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
            // Settled rows already contain Mixin's runtime targets. Remapping
            // again would resurrect declined targets or remap a second time.
            if (settled.contains(mixin)) continue;
            String ref = mixin.replace('.', '/');
            for (String raw : softTargets.getOrDefault(mixin, Set.of())) {
                String mapped = mapper instanceof IClassReferenceMapper classes
                        ? classes.remapClassName(ref, raw) : mapper.remap(ref, raw);
                if (mapped != null) possible.add(mapped);
            }
        }
        return possible;
    }

    /**
     * What the entity bridge's audit of {@code target} needs from every listed mixin: the mixins that
     * may target it, in listing order, and every class any mixin may target (binary names). Each call
     * reads the lists and mappers afresh, so a late selection shows at once. Null when a mixin's
     * targets are not known, or when one may target a class of {@code dependencies} (internal names,
     * separated by semicolons).
     */
    java.util.Collection<?>[] auditTargets(String target, String dependencies, Map<String, IReferenceMapper> mappers) {
        Set<String> closed = dependencies.isEmpty() ? Set.of() : new java.util.HashSet<>(List.of(dependencies.split(";")));
        String binary = target.replace('/', '.');
        List<String> found = new ArrayList<>();
        Set<String> planned = new java.util.HashSet<>();
        for (String mixin : auditMixins.keySet().toArray(new String[0])) {
            Set<String> possible = possibleTargets(mixin, mappers);
            if (possible == null || possible.isEmpty()) return null;
            boolean ours = false;
            for (String name : possible) {
                if (name.isEmpty() || name.equals("?") || closed.contains(name.replace('.', '/'))) return null;
                String dotted = name.replace('/', '.');
                ours |= dotted.equals(binary);
                planned.add(dotted);
            }
            if (ours) found.add(mixin);
        }
        return new java.util.Collection<?>[]{found, planned};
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
        Set<String> names = new java.util.TreeSet<>();
        try {
            ClassModel model = CLASS_FILE.parse(Service.classBytes(mixin));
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
        } catch (ClassNotFoundException | IOException | RuntimeException unreadable) {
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
    static String selectorName(String selector) {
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
    List<String> targets(String mixin) {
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
                            if (descriptor.startsWith("L") && descriptor.endsWith(";")) {
                                String binary = descriptor.substring(1, descriptor.length() - 1).replace('/', '.');
                                hardTargets.computeIfAbsent(name, k -> new LinkedHashSet<>()).add(binary);
                                out.add(binary);
                            }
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

    /** P2-A: whether {@code mixin} declares any {@code @Mixin(targets = "...")} soft string target. */
    boolean hasSoftTargets(String mixin) {
        if (targets(mixin) == null) return false;
        Set<String> soft = softTargets.get(mixin);
        return soft != null && !soft.isEmpty();
    }

    /**
     * P1-1 / P3-B: binary targets of {@code mixin} with {@code @Mixin(targets = "...")} string
     * targets remapped through each declaring config's {@link IReferenceMapper}, matching
     * {@code MixinInfo.DeclaredTarget.of}. Always invokes {@code remapClassName}/{@code remap}
     * inside a catch-all so custom mappers cannot silently bypass or throw; returns null if the
     * mixin class is unreadable or if any declaring config mapper is unavailable or throws.
     */
    List<String> remappedTargets(String mixin, Map<String, IReferenceMapper> mappers) {
        List<String> raw = targets(mixin);
        if (raw == null) return null;
        Set<String> soft = softTargets.get(mixin);
        if (soft == null || soft.isEmpty()) return raw;
        Set<String> configsForMixin = declaringConfigs.get(mixin);
        if (mappers == null || configsForMixin == null || configsForMixin.isEmpty()) return null;
        Set<String> out = new LinkedHashSet<>(hardTargets.getOrDefault(mixin, Set.of()));
        String ref = mixin.replace('.', '/');
        for (String path : configsForMixin) {
            IReferenceMapper mapper = mappers.get(path);
            if (mapper == null) return null;
            for (String target : soft) {
                String mapped;
                try {
                    mapped = mapper instanceof IClassReferenceMapper classes
                            ? classes.remapClassName(ref, target) : mapper.remap(ref, target);
                } catch (RuntimeException e) {
                    return null;
                }
                if (mapped == null || mapped.isBlank()) return null;
                out.add(mapped.replace('/', '.'));
            }
        }
        return List.copyOf(out);
    }
}
