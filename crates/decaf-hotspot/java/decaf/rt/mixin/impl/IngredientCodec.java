package decaf.rt.mixin.impl;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;
import org.spongepowered.asm.mixin.extensibility.IMixinConfig;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.refmap.IReferenceMapper;

/**
 * Whether the selected plan's sole Mixin on {@code net.minecraft.world.item.crafting.Ingredient}
 * is pinned Fabric API 0.168.0's {@code IngredientMixin} ({@code fabric-recipe-api-v1-10.0.14}).
 *
 * <p>Decaf never weaves a game class, so this proof establishes from the running pack's actual
 * mod-jar bytes (via {@link java.net.URLClassLoader#findResource}, never parent shims) that:
 *
 * <ul>
 *   <li><b>Sole Mixin on {@code Ingredient}.</b> {@code IngredientMixin} targets {@code Ingredient},
 *       and no other Mixin in the plan may target {@code Ingredient}.
 *   <li><b>SHA-256 content pins.</b> The mod-jar bytes of {@code IngredientMixin},
 *       {@code CustomIngredientImpl}, {@code CustomIngredientStreamCodec}, and
 *       {@code OptionalCustomIngredientStreamCodec} match pinned Fabric API 0.168.0.
 *   <li><b>Declaring config.</b> Exactly one selected config declares {@code IngredientMixin},
 *       with {@code mixinPackage} {@code net.fabricmc.fabric.mixin.recipe.} and no config plugin.
 *   <li><b>Live Mixin extensions.</b> Every non-builtin {@code IExtension} and canceller is
 *       pinned, there are no annotation adjusters, and {@code mixinconstraints} does not target
 *       {@code net.fabricmc.fabric.mixin.recipe.}.
 *   <li><b>No Mixin targets any class whose bytes the proof read.</b>
 * </ul>
 *
 * <p>As with {@link IdentifierText}, {@link MixinWeaver} checks again after {@code preLaunch}
 * ({@link decaf.rt.mixin.Weaving#recheckIngredientCodec}) so a late {@code IExtension} or
 * canceller revokes the proof.
 */
final class IngredientCodec {
    private IngredientCodec() {}

    private static final String TARGET = "net.minecraft.world.item.crafting.Ingredient";
    private static final String MIXIN_PACKAGE = "net.fabricmc.fabric.mixin.recipe.";
    private static final String MIXIN = MIXIN_PACKAGE + "ingredient.IngredientMixin";
    private static final String IMPL_PACKAGE = "net.fabricmc.fabric.impl.recipe.ingredient.";

    /** Fabric API 0.168.0+26.3 ({@code fabric-recipe-api-v1-10.0.14+b9b88df45d.jar}). */
    private static final Map<String, Set<String>> FABRIC_RECIPE = Map.of(
            MIXIN,
            Set.of("4060ec740900844e3dcf290890cb652ef4bd2da272e9236be0e8cd9992c25adc"),
            IMPL_PACKAGE + "CustomIngredientImpl",
            Set.of("a85e2bf4d6181f0234b56f9cb502bd9b9fe64fde98a7f407865792c141bc7c3c"),
            IMPL_PACKAGE + "CustomIngredientStreamCodec",
            Set.of("fdc95c251fa531618646227f0167f6ac2a300bfa166d13c079b4252e54031d17"),
            IMPL_PACKAGE + "OptionalCustomIngredientStreamCodec",
            Set.of("09bab77f3429a9f41523ad1ffbeccf3a6b5c99d2123a0162a17f947592e50f63"));

    /** Why the proof fails, or null when pinned Fabric API {@code IngredientMixin} is sole on {@code Ingredient}. */
    static String refuted(Configs configs, Map<String, Object> selected) {
        try {
            Map<String, Set<String>> plan = IdentifierText.buildPlan(configs, selected);
            if (plan == null) return IdentifierText.unknownTargets(configs, selected);
            Set<String> read = new LinkedHashSet<>();
            String why = mixins(configs, plan, selected, read);
            if (why == null) why = IdentifierText.extensions(read, MIXIN_PACKAGE);
            if (why == null) why = IdentifierText.targetsReadClass(plan, read);
            return why;
        } catch (ReflectiveOperationException | IOException | RuntimeException | LinkageError unknown) {
            return "unreadable: " + decaf.rt.mixin.Weaving.describe(unknown);
        }
    }

    private static String mixins(Configs configs, Map<String, Set<String>> plan, Map<String, Object> selected,
            Set<String> read) throws IOException, ReflectiveOperationException {
        boolean found = false;
        for (var entry : plan.entrySet()) {
            String mixin = entry.getKey();
            if (!entry.getValue().contains(TARGET)) continue;
            if (MIXIN.equals(mixin)) {
                found = true;
                continue;
            }
            return "unpinned " + mixin;
        }
        if (!found) return "no Fabric IngredientMixin";
        for (String name : FABRIC_RECIPE.keySet()) {
            String why = unpinnedModClass(FABRIC_RECIPE, name, read);
            if (why != null) return why;
        }
        Set<String> declaring = configs.declaring(MIXIN);
        if (declaring.size() != 1) return MIXIN + " declared by " + declaring;
        String declaringPath = declaring.iterator().next();
        Object rawConfig = selected.get(declaringPath);
        if (!(rawConfig instanceof IMixinConfig config)) {
            return "unreadable config " + declaringPath;
        }
        IMixinConfigPlugin plugin = config.getPlugin();
        if (plugin != null) {
            return "plugin " + plugin.getClass().getName();
        }
        String pkg = config.getMixinPackage();
        if (!MIXIN_PACKAGE.equals(pkg)) {
            return "mixin package " + pkg;
        }
        IReferenceMapper mapper = Configs.mappers(selected.values()).get(declaringPath);
        if (mapper == null || !mapper.isDefault()) {
            return "refmap " + declaringPath;
        }
        return null;
    }

    /**
     * Reads the mod jar's own bytes via {@code Service.loader.findResource} rather than
     * {@code getResource}, because parent {@code shims.jar} also contains stubs under
     * {@code net.fabricmc.fabric.*} and parent-first lookup would hide mod-jar edits.
     */
    private static String unpinnedModClass(Map<String, Set<String>> pins, String name, Set<String> read)
            throws IOException {
        Set<String> pinned = pins.get(name);
        if (pinned == null) return "unpinned " + name;
        read.add(name);
        if (Service.loader == null) return "absent " + name;
        URL url = Service.loader.findResource(name.replace('.', '/') + ".class");
        if (url == null) return "absent " + name;
        byte[] bytes;
        try (InputStream in = Service.open(url)) {
            bytes = in.readAllBytes();
        }
        String digest = decaf.rt.sandbox.AsyncFiles.digest(bytes);
        return pinned.contains(digest) ? null : "changed " + name;
    }
}
