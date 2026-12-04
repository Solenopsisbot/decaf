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
 *       host-modelled implementation) or a game name ({@code net.minecraft.},
 *       {@code com.mojang.}) the shims lack. Mixin never sees the class. The interpreter's
 *       load decisions and Decaf's mixin-to-hook routing keep owning it, exactly as before H7.
 *       If such a mixin also targets a mod class, that mod class would run without part of
 *       its real weave: every load of it is counted.</li>
 * </ul>
 *
 * <p>The served document is the original with its {@code mixins}, {@code client} and
 * {@code server} lists reduced to the woven entries; every other key (package, plugin,
 * refmap, priority, injector defaults, {@code required}) is unchanged. So a config's package
 * still refuses direct loads of its classes, its plugin still runs, and its priorities and
 * order among the woven mixins are the same as on real Fabric.
 */
final class Configs {
    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/Mixin;";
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
    int woven;
    int excluded;
    /** Every selected config's {@code package}, with a trailing dot. */
    final List<String> packages = new ArrayList<>();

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
        Map<String, String> owner = new LinkedHashMap<>();
        for (int i = 0; i + 3 < rows.length; i += 4) {
            String modId = rows[i], path = rows[i + 1];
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
        URL extras = loader.getResource(MIXINEXTRAS_CONFIG);
        if (extras != null && !owner.containsKey(MIXINEXTRAS_CONFIG)) {
            add(MIXINEXTRAS_CONFIG, MIXINEXTRAS_ID, MIXINEXTRAS_COMPAT, read(extras, MIXINEXTRAS_CONFIG));
        }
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
        if (!pkg.isEmpty()) packages.add(pkg + ".");
        int keptHere = 0, droppedHere = 0;
        for (String list : new String[] {"mixins", "client", "server"}) {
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
                    if (applies) keptHere++;
                } else if (applies) {
                    droppedHere++;
                    unwovenTargets(name);
                }
            }
            config.add(list, kept);
        }
        woven += keptHere;
        excluded += droppedHere;
        byte[] document = new Gson().toJson(config).getBytes(StandardCharsets.UTF_8);
        selected.add(new Selected(path, modId, Math.max(compat, 0), document, keptHere, droppedHere));
    }

    /** Whether the mixin class {@code name} goes to Mixin (class docs). */
    private boolean weaves(String name, boolean applies) {
        List<String> targets = targets(name);
        // Unreadable or not a @Mixin class: Mixin itself reports it, as on real Fabric.
        if (targets == null) return true;
        for (String target : targets) {
            if (isGame(target) || owners.owner(target) == Weaving.PARENT) return false;
        }
        return true;
    }

    private void unwovenTargets(String name) {
        List<String> targets = targets(name);
        if (targets == null) return;
        for (String target : targets) {
            if (!isGame(target) && owners.owner(target) == Weaving.MOD) unwoven.add(target);
        }
    }

    private static boolean isGame(String name) {
        return name.startsWith("net.minecraft.") || name.startsWith("com.mojang.");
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
                model = ClassFile.of().parse(bytes);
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
