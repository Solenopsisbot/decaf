package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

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
    /** Fabric Loader 0.19.3 bundles this mod and adds its config itself (FabricMixinBootstrap). */
    static final String MIXINEXTRAS_ID = "mixinextras";
    static final String MIXINEXTRAS_CONFIG = "mixinextras.init.mixins.json";
    /**
     * {@code fabric-compat} for the bundled MixinExtras: its fabric.mod.json depends on
     * {@code fabricloader >=0.14.25}, which Fabric Loader 0.19.3's table maps to 0.10.0 (10000).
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
    int woven;
    int excluded;
    /**
     * Why real Mixin must boot for this mod set, one entry per cause (empty: nothing it could
     * do would change an answer, so {@link DeferredWeaver} may leave it unbooted). See
     * {@link #deferrable}.
     */
    final List<String> blockers = new ArrayList<>();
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
            for (int i = 0; i + 3 < rows.length; i += 4) {
                String modId = rows[i], path = rows[i + 1];
                // Fabric adds the builtin MixinExtras mod's config at its place in mod-id order.
                if (!extrasAdded && modId.compareTo(MIXINEXTRAS_ID) > 0) {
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
        try (InputStream in = Reads.open(url)) {
            return JsonParser.parseReader(new InputStreamReader(in, StandardCharsets.UTF_8)).getAsJsonObject();
        }
    }

    private void add(String path, String modId, int compat, JsonObject config) {
        // Decide first, from the document as the mod wrote it: add() reduces its lists below.
        // The host's own MixinExtras config names a plugin that only boots MixinExtras itself;
        // a booted Mixin runs it, an unbooted one has nothing for it to serve.
        if (!modId.equals(MIXINEXTRAS_ID)) blockers.addAll(blockedBy(path, config));
        String pkg = config.has("package") && config.get("package").isJsonPrimitive()
                ? config.get("package").getAsString() : "";
        // Mixin appends a dot to a package that lacks one and compares class names against that:
        // "a.b" and "a.b." name one package, and entries are "a.b" + "." + entry either way.
        if (pkg.endsWith(".")) pkg = pkg.substring(0, pkg.length() - 1);
        if (!pkg.isEmpty()) packagePrefixes.add(pkg);
        boolean required = config.get("required") instanceof JsonElement r && r.isJsonPrimitive() && r.getAsBoolean();
        int keptHere = 0, droppedHere = 0;
        for (String list : LIST_KEYS) {
            if (!(config.get(list) instanceof JsonArray entries)) continue;
            boolean applies = list.equals("mixins") || list.equals("client") == client;
            JsonArray kept = new JsonArray();
            for (JsonElement entry : entries) {
                if (!entry.isJsonPrimitive()) {
                    kept.add(entry);
                    continue;
                }
                String name = pkg.isEmpty() ? entry.getAsString() : pkg + "." + entry.getAsString();
                // A config whose fabric-compat Decaf cannot compute exactly weaves nothing:
                // the compatibility level changes how Mixin applies injectors.
                if (compat >= 0 && weaves(name, applies)) {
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
                    unwovenTargets(name, required);
                }
            }
            config.add(list, kept);
        }
        woven += keptHere;
        excluded += droppedHere;
        byte[] document = GSON.toJson(config).getBytes(StandardCharsets.UTF_8);
        selected.add(new Selected(path, modId, Math.max(compat, 0), document, keptHere, droppedHere));
    }

    /**
     * The only keys of a config document {@link DeferredWeaver} may leave unread, each with the
     * one JSON type Mixin's Gson binds it to (sponge-mixin 0.17.3 / Mixin 0.8.7,
     * {@code MixinConfig}, checked with javap: key names are its {@code @SerializedName}s).
     * Every other key, an unknown one included, means real Mixin must boot and select the
     * config, so a malformed or unusual document fails exactly as it did before (docs/hotspot/mixin.md,
     * "Skipping the bootstrap"):
     *
     * <ul>
     *   <li>{@code required}: boolean. Only decides whether a failed mixin fails the launch;
     *       there is no mixin to apply once {@code woven == 0}.</li>
     *   <li>{@code package}: string. Mixin appends a dot to it, nothing more.</li>
     *   <li>{@code compatibilityLevel}: string, {@code JAVA_8..JAVA_25}: those only log in
     *       {@code initCompatibilityLevel}; any other value fails the config in Mixin.</li>
     *   <li>{@code minVersion}: string, not newer than {@link #MIXIN_VERSION}
     *       ({@code checkVersion} parses it and skips the config when it is newer).</li>
     *   <li>{@code mixins}, {@code client}, {@code server}: arrays of strings, reduced to
     *       the woven entries (none) before Mixin would read them.</li>
     *   <li>{@code refmap}: string. Only read to remap a mixin's references.</li>
     *   <li>{@code priority}: integer. Orders configs; nothing orders one with no mixin.</li>
     *   <li>{@code injectors}: an object with only {@code defaultRequire}, an integer.</li>
     * </ul>
     *
     * Not allowed, and why: {@code plugin} (runs the mod's {@code onLoad}),
     * {@code parent}, {@code target} (a selector Mixin evaluates; the key is {@code target}, not
     * {@code selector}), {@code requiredFeatures} (Mixin checks them), {@code refmapWrapper}
     * (instantiates a mod class), {@code injectors.injectionPoints} and
     * {@code injectors.dynamicSelectors} (load and register mod classes in Mixin's global
     * state), and {@code mixinPriority}, {@code setSourceFile}, {@code verbose},
     * {@code overwrites}, {@code injectors.defaultGroup/namespace/maxShiftBy}, which nothing
     * proves harmless and no pack in the corpus needs.
     */
    private static final Set<String> KNOWN_KEYS = Set.of("required", "package", "compatibilityLevel",
            "minVersion", "mixins", "client", "server", "refmap", "priority", "injectors");
    /** The Mixin build on the parent class path ({@code MixinBootstrap.VERSION}, a constant). */
    private static final String MIXIN_VERSION = "0.8.7";

    private static boolean isString(JsonElement e) {
        return e != null && e.isJsonPrimitive() && e.getAsJsonPrimitive().isString();
    }

    private static boolean isInt(JsonElement e) {
        return e != null && e.isJsonPrimitive() && e.getAsJsonPrimitive().isNumber()
                && e.getAsString().matches("-?\\d{1,9}");
    }

    private static boolean isStrings(JsonElement e) {
        if (!(e instanceof JsonArray list)) return false;
        for (JsonElement entry : list) if (!isString(entry)) return false;
        return true;
    }

    /**
     * Why real Mixin must boot to select this config (empty: nothing it could do with the
     * document changes an answer): any key off the {@link #KNOWN_KEYS} allow-list, or one of them
     * with a type or value Mixin would reject or act on. Takes the document as the mod wrote it.
     */
    private List<String> blockedBy(String path, JsonObject config) {
        List<String> out = new ArrayList<>();
        for (var entry : config.entrySet()) {
            if (!KNOWN_KEYS.contains(entry.getKey())) out.add(path + " has the key \"" + entry.getKey() + "\"");
        }
        if (!isString(config.get("package"))) out.add(path + " has no string \"package\"");
        if (config.has("required") && !(config.get("required").isJsonPrimitive()
                && config.get("required").getAsJsonPrimitive().isBoolean())) {
            out.add(path + " has a \"required\" that is not a boolean");
        }
        if (config.has("compatibilityLevel") && !(isString(config.get("compatibilityLevel"))
                && config.get("compatibilityLevel").getAsString().matches("JAVA_(8|9|1[0-9]|2[0-5])"))) {
            out.add(path + " sets a \"compatibilityLevel\" outside JAVA_8..JAVA_25");
        }
        // A missing minVersion only logs. A present one must provably be met.
        if (config.has("minVersion") && !(isString(config.get("minVersion"))
                && olderOrSame(config.get("minVersion").getAsString(), MIXIN_VERSION))) {
            out.add(path + " has a \"minVersion\" Mixin " + MIXIN_VERSION + " is not known to meet");
        }
        for (String list : LIST_KEYS) {
            if (config.has(list) && !isStrings(config.get(list))) out.add(path + " has a \"" + list + "\" that is not a list of strings");
        }
        if (config.has("refmap") && !isString(config.get("refmap"))) out.add(path + " has a \"refmap\" that is not a string");
        if (config.has("priority") && !isInt(config.get("priority"))) out.add(path + " has a \"priority\" that is not an integer");
        if (config.has("injectors")) {
            JsonElement injectors = config.get("injectors");
            if (!(injectors instanceof JsonObject o) || o.size() != 1 || !isInt(o.get("defaultRequire"))) {
                out.add(path + " has \"injectors\" other than {\"defaultRequire\": int}");
            }
        }
        return out;
    }

    /** Dotted numbers only: {@code 0.8}, {@code 0.8.5}; anything else is not provably older. */
    private static boolean olderOrSame(String version, String than) {
        if (!version.matches("\\d{1,9}(\\.\\d{1,9})*")) return false;
        String[] a = version.split("\\."), b = than.split("\\.");
        for (int i = 0; i < Math.max(a.length, b.length); i++) {
            long x = i < a.length ? Long.parseLong(a[i]) : 0, y = i < b.length ? Long.parseLong(b[i]) : 0;
            if (x != y) return x < y;
        }
        return true;
    }

    /**
     * Whether no config hands Mixin a mixin to apply and none makes it decide anything: nothing
     * is woven ({@link #woven} is 0) and {@link #blockers} is empty. Every answer an unbooted
     * Mixin gives then equals a booted one's, and {@link DeferredWeaver} boots it lazily the
     * moment one could differ.
     */
    boolean deferrable() {
        return woven == 0 && blockers.isEmpty();
    }

    /** Whether the mixin class {@code name} goes to Mixin (class docs). */
    private boolean weaves(String name, boolean applies) {
        List<String> targets = targets(name);
        // Unreadable or not a @Mixin class: Mixin itself reports it, as on real Fabric.
        if (targets == null) return true;
        for (String target : targets) {
            int owner = owners.owner(target);
            if (owner == Weaving.MOD) continue;
            if (isGame(target) || owner == Weaving.PARENT) return false;
        }
        return true;
    }

    private void unwovenTargets(String name, boolean required) {
        List<String> targets = targets(name);
        if (targets == null) return;
        for (String target : targets) {
            int owner = owners.owner(target);
            if (owner == Weaving.MOD) {
                unwoven.add(target);
                if (required) unwovenRequired.add(target);
            } else if (owner == Weaving.PARENT && !isGame(target) && knotTransforms(target)) {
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

    private final Map<String, List<String>> targetCache = new LinkedHashMap<>();

    /** The binary names a {@code @Mixin} class targets, or null if it is no readable mixin. */
    private List<String> targets(String mixin) {
        return targetCache.computeIfAbsent(mixin, name -> {
            byte[] bytes;
            try {
                bytes = Reads.classBytes(name);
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
