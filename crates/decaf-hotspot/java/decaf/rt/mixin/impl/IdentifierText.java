package decaf.rt.mixin.impl;

import java.io.IOException;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.Collection;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.spongepowered.asm.launch.MixinBootstrap;
import org.spongepowered.asm.mixin.extensibility.IMixinConfig;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;

/**
 * Whether the selected plan does exactly one thing to {@code Identifier}: c2me's per-instance
 * {@code toString} cache (F1 item 1; the cache itself is {@code bridge/identifier_text.rs}).
 *
 * <p>Decaf never weaves a game class, so this is a proof about what real Fabric's Mixin does when
 * it applies the plan to {@code net.minecraft.resources.Identifier}. Everything that decides that
 * is pinned by the SHA-256 of its class bytes, read from the running pack:
 *
 * <ul>
 *   <li><b>The Mixins.</b> c2me's {@code opts.allocs} {@code MixinIdentifier} targets it, and any
 *       other Mixin that may target it is a pinned one that touches neither {@code toString} nor
 *       a static ({@link #INERT}). Whether those others apply doesn't matter.
 *   <li><b>c2me's own plugin.</b> {@code shouldApplyMixin} answers {@code isEnabled} for this
 *       Mixin, which {@code ModuleMixinPlugin.onLoad} reads from {@code ModuleEntryPoint}: a
 *       {@code static final boolean enabled = true} constant. So the Mixin is always applied.
 *   <li><b>Live Mixin extensions</b> ({@code IExtension}). One runs on every class Mixin
 *       transforms and may drop or edit any Mixin first. Every one that isn't Mixin's or
 *       MixinExtras' own must be pinned ({@link #EXTENSIONS}), and what it consults must leave
 *       this Mixin alone: MixinSquared's registered cancellers are pinned
 *       ({@link #CANCELLERS}) and it has no annotation adjusters, and mixinconstraints only
 *       edits Mixins of the package it was made for.
 *   <li><b>No Mixin targets any of those classes</b>, so their bytes are what runs.
 * </ul>
 *
 * <p>The game loads {@code Identifier} after the {@code preLaunch} entrypoints, which may still
 * add an extension or a canceller, so {@link MixinWeaver} asks after selection and again before
 * the first later entrypoint ({@link decaf.rt.mixin.Weaving#recheckIdentifierText}).
 *
 * <p>Not seen: a bytecode transformer that isn't Mixin's (a mod that wraps Fabric's own
 * transformer). Decaf models none of those for any game class.
 */
final class IdentifierText {
    private IdentifierText() {}

    private static final String TARGET = "net.minecraft.resources.Identifier";

    private static final String ALLOCS = "com.ishland.c2me.opts.allocs.";
    /** {@code @Overwrite toString()}: {@code if (cachedString != null) return cachedString;}, else build and keep. */
    private static final String CACHE = ALLOCS + "mixin.MixinIdentifier";
    private static final String PLUGIN = ALLOCS + "MixinPlugin";

    /** c2me 0.4.2-alpha.0.126: the cache Mixin and everything that decides whether it applies. */
    private static final Map<String, Set<String>> C2ME = Map.of(
            CACHE, Set.of("48b610d5607cf0520753f405a25b2657c8267e202b699070c27b0ea1c24df84a"),
            PLUGIN, Set.of("8f87c3a05dbe39d051b81cc1ee69079b008c4847e486471e787b9c3366a3c280"),
            ALLOCS + "ModuleEntryPoint", Set.of("9c9150bc0fe8d1d24ff7ca6914922b6d4b261dba73e548043fc05305f43cf8a8"),
            "com.ishland.c2me.base.common.ModuleMixinPlugin",
            Set.of("d4c8f31d4fba90a52962fb0e570e0eb585eebd4cc6ad1da5d2913943d687b585"));

    /**
     * Mixins into {@code Identifier} that change neither {@code toString} nor a static. c2me's
     * serializer adds a {@code byte[]} field and its getter. ModernFix replaces the namespace and
     * path with equal, shared Strings when the constructor returns.
     */
    private static final Map<String, Set<String>> INERT = Map.of(
            "com.ishland.c2me.rewrites.chunk_serializer.mixin.IdentifierMixin",
            Set.of("1254ff794642761fe3fd587250fffef80b8400d87d2574152b7066f61831dc0b"),
            "org.embeddedt.modernfix.common.mixin.perf.deduplicate_location.MixinIdentifier",
            Set.of("b79a32d85122b649230ca03a96653a2ce2831853ba58fee8583db4fb0a7a8244"));

    private static final String SQUARED = "com.bawnorton.mixinsquared.";
    private static final String CANCEL = SQUARED + "canceller.ExtensionCancelApplication";
    private static final String ADJUST = SQUARED + "adjuster.ExtensionAnnotationAdjust";
    private static final String CONSTRAINTS = "com.moulberry.mixinconstraints.mixin.ConstraintsMixinExtension";

    /** Each extension with the classes its {@code preApply} runs, by class name. */
    private static final Map<String, List<String>> EXTENSIONS = Map.of(
            // Consults MixinCancellerRegistrar.cancellers, checked in extension().
            CANCEL, List.of(SQUARED + "canceller.MixinCancellerRegistrar",
                    SQUARED + "reflection.TargetClassContextExtension", SQUARED + "reflection.FieldReference"),
            // Copies each annotation through MixinAnnotationAdjusterRegistrar.adjusters, checked too.
            ADJUST, List.of(SQUARED + "adjuster.MixinAnnotationAdjusterRegistrar",
                    SQUARED + "adjuster.tools.AdjustableAnnotationNode",
                    SQUARED + "reflection.TargetClassContextExtension", SQUARED + "reflection.FieldReference",
                    SQUARED + "reflection.MixinInfoExtension", SQUARED + "reflection.StateExtension"),
            // Edits the Mixins of one package, checked too.
            CONSTRAINTS, List.of("com.moulberry.mixinconstraints.util.MixinHacks"),
            // These four only record what Mixin did, or edit one named class at export:
            // spark's and Not Enough Crashes' source maps, XaeroPlus's GuiMap, c2me's threading checks.
            "me.lucko.spark.fabric.plugin.FabricSparkMixinPlugin", List.of(),
            "fudge.notenoughcrashes.stacktrace.SourceMapPlugin$Capture", List.of(),
            "xaeroplus.util.compat.GuiMapAsmWorkaroundMixinPlugin$ComputeLimitsExtension", List.of(),
            "com.ishland.c2me.fixes.worldgen.threading_issues.MixinPlugin$1", List.of());

    /** The pins of {@link #EXTENSIONS}: MixinSquared 0.3.3 and 0.3.7-beta.1, mixinconstraints 1.0.9 and 1.1.0. */
    private static final Map<String, Set<String>> EXTENSION_PINS = Map.ofEntries(
            Map.entry(CANCEL, Set.of(
                    "a071595b1adcfdba8c6cf8a692e204e10006516bb5d0610e289e53fc651d8788",
                    "2077d6afcb2152dd84b42d81def64df8603d4f9226d7cc3b493ba080807db0e2")),
            Map.entry(SQUARED + "canceller.MixinCancellerRegistrar", Set.of(
                    "3174027ffca0a62a8a5f8716e9e4c249b30f593b6f0217992d5aacb8809fede1",
                    "f7b9dad03fea32a3d5eacecb9d702139d47ebd8db19260381a05d895af2304d8")),
            Map.entry(ADJUST, Set.of(
                    "07512ca17a753e1ffb85fed378d5d72072eccb327b4cbd0534f916f402f42d16",
                    "de5eb9e80f3baa109c98abb76d4c408e33d5a65218734abe78aefcfb3f8f249c")),
            Map.entry(SQUARED + "adjuster.MixinAnnotationAdjusterRegistrar", Set.of(
                    "87294ae4ee3cfaf60c66f7a5321ab43831a090a53998413fb8002dba479c07ce",
                    "f131b433c131dc2bff244d2a341512028037b7bd7062bb1c935ced992409ac0e")),
            Map.entry(SQUARED + "adjuster.tools.AdjustableAnnotationNode", Set.of(
                    "1f3ed1a05177c9934dc0f00298a54034b8dcbde97b6ee8d85d6d9aba273c7cda",
                    "7e5848b2c8f48e1a8cb86b8ef6e6fff368e650f670ecd5c9ef578a1e4d4f58ce")),
            Map.entry(SQUARED + "reflection.TargetClassContextExtension", Set.of(
                    "cc029285364db56f5f42f230c7fe66f046216bd02caf1e7bbe768beb27e3e39c",
                    "d28b682a90aa7e6b6f7fb6c0056f5447bb7732078531fbbec3d57b30e69a1c24")),
            Map.entry(SQUARED + "reflection.FieldReference", Set.of(
                    "86dbb0ff2296a604a359f2bc5f8ae59efbe17a736057aebcfe447fa15208c5a8",
                    "979102f80c10cbe41e74abeee7554bdec78cd330c98ef4c502fc5e5fa46765de")),
            Map.entry(SQUARED + "reflection.MixinInfoExtension", Set.of(
                    "e434fe57498e7e7d0efc0569429c02a08794a43722dc5aaf03fcf1c854df72df",
                    "d08e72ed9a968427b38ae699afcf43dc8b97a71ed88e230d3e1f7ebe013f92dc")),
            Map.entry(SQUARED + "reflection.StateExtension", Set.of(
                    "0b84908c927ba525aae0b3273a6b267b87e2d0fb3ce5c25c9391ddd3d4ac4ab1",
                    "7c9e4493c1e4db99b51839b2fbc68e45280acf0ef9aff85edea9a1e27e598c81")),
            Map.entry(CONSTRAINTS, Set.of("f6925db577d8cd0d4eca34818cf27e57c483fd94221b7e9270ac2a9f329c2821")),
            Map.entry("com.moulberry.mixinconstraints.util.MixinHacks",
                    Set.of("15cab292f8de687d4297462b7150ae9cfabe526afcffbede8729f224b959ca96")),
            Map.entry("me.lucko.spark.fabric.plugin.FabricSparkMixinPlugin",
                    Set.of("5e68abfbff941dc2b1533cc077805b8855b8fa40d953346022b7f66625327990")),
            Map.entry("fudge.notenoughcrashes.stacktrace.SourceMapPlugin$Capture",
                    Set.of("690f2b2de391ca2064530c907179523fd474162823b901b7c3a2dab39f13270d")),
            Map.entry("xaeroplus.util.compat.GuiMapAsmWorkaroundMixinPlugin$ComputeLimitsExtension",
                    Set.of("b44a50c16b4ded16c514396914693424153d5bdde73a43246e967a0287251c5f")),
            Map.entry("com.ishland.c2me.fixes.worldgen.threading_issues.MixinPlugin$1",
                    Set.of("4b475ce619534a6640656ab840f7a7922c769d10d0b71e88ab0fe464028a4945")));

    /** Do a Barrel Roll's canceller names one Mixin, Equipment Compare's {@code KeyMappingMixin}. */
    private static final Map<String, Set<String>> CANCELLERS = Map.of(
            "nl.enjarai.doabarrelroll.DABRMixinCanceller",
            Set.of("145c9a26e03c91d269cb292ea2a1630bd6ca749b4a9f1f1ca604d875af458947"));

    /** Why the proof fails, or null when the plan does exactly c2me's cache to {@code Identifier}. */
    static String refuted(Configs configs, Map<String, Object> selected) {
        try {
            // Every Mixin of the plan with the classes it may target (binary names).
            Map<String, Set<String>> plan = new LinkedHashMap<>();
            var mappers = Configs.mappers(selected.values());
            for (String mixin : configs.auditMixins.keySet()) {
                Set<String> targets = configs.possibleTargets(mixin, mappers);
                if (targets == null) return "unknown targets: " + mixin;
                Set<String> names = new LinkedHashSet<>();
                for (String target : targets) names.add(target.replace('/', '.'));
                plan.put(mixin, names);
            }
            // Every class whose bytes the proof read: none may be a Mixin target itself.
            Set<String> read = new LinkedHashSet<>();
            String why = mixins(configs, plan, selected, read);
            if (why == null) why = extensions(read);
            if (why == null) {
                for (var entry : plan.entrySet()) {
                    for (String target : entry.getValue()) {
                        if (read.contains(target)) return entry.getKey() + " targets " + target;
                    }
                }
            }
            return why;
        } catch (ReflectiveOperationException | IOException | RuntimeException | LinkageError unknown) {
            return "unreadable: " + decaf.rt.mixin.Weaving.describe(unknown);
        }
    }

    private static String mixins(Configs configs, Map<String, Set<String>> plan, Map<String, Object> selected,
            Set<String> read) throws IOException {
        boolean cached = false;
        for (var entry : plan.entrySet()) {
            String mixin = entry.getKey();
            if (!entry.getValue().contains(TARGET)) continue;
            if (CACHE.equals(mixin)) {
                cached = true;
                continue;
            }
            String why = unpinned(INERT, mixin, read);
            if (why != null) return why;
        }
        if (!cached) return "no c2me MixinIdentifier";
        for (String name : C2ME.keySet()) {
            String why = unpinned(C2ME, name, read);
            if (why != null) return why;
        }
        // The one config that lists it, with the plugin Mixin made for it.
        Set<String> declaring = configs.declaring(CACHE);
        if (declaring.size() != 1) return CACHE + " declared by " + declaring;
        IMixinConfigPlugin plugin = selected.get(declaring.iterator().next()) instanceof IMixinConfig config
                ? config.getPlugin() : null;
        if (plugin == null || !plugin.getClass().getName().equals(PLUGIN)) {
            return "plugin " + (plugin == null ? null : plugin.getClass().getName());
        }
        return null;
    }

    private static String extensions(Set<String> read) throws ReflectiveOperationException, IOException {
        List<Object> live = live();
        if (live == null) return "Mixin's extensions are unreadable";
        for (Object extension : live) {
            Class<?> type = extension.getClass();
            String name = type.getName();
            if (!EXTENSIONS.containsKey(name)) return "extension " + name;
            if (type.getClassLoader() != Service.loader) return "foreign extension " + name;
            String why = unpinned(EXTENSION_PINS, name, read);
            for (String helper : EXTENSIONS.get(name)) {
                if (why == null) why = unpinned(EXTENSION_PINS, helper, read);
            }
            if (why != null) return why;
            switch (name) {
                case CANCEL -> {
                    for (Object canceller : registered(SQUARED + "canceller.MixinCancellerRegistrar", "cancellers")) {
                        Class<?> of = canceller.getClass();
                        why = of.getClassLoader() != Service.loader ? "foreign canceller " + of.getName()
                                : unpinned(CANCELLERS, of.getName(), read);
                        if (why != null) return why;
                    }
                }
                case ADJUST -> {
                    var adjusters = registered(SQUARED + "adjuster.MixinAnnotationAdjusterRegistrar", "adjusters");
                    if (!adjusters.isEmpty()) return "annotation adjusters " + adjusters.size();
                }
                case CONSTRAINTS -> {
                    Field field = type.getDeclaredField("mixinPackage");
                    field.setAccessible(true);
                    // Its preApply compares IMixinConfig.getMixinPackage(), which ends in a dot.
                    if ((ALLOCS + "mixin.").equals(field.get(extension))) return "mixinconstraints edits c2me's Mixins";
                }
                default -> { }
            }
        }
        return null;
    }

    private static Collection<?> registered(String registrar, String field) throws ReflectiveOperationException {
        Field set = Class.forName(registrar, true, Service.loader).getDeclaredField(field);
        set.setAccessible(true);
        return new ArrayList<>((Collection<?>) set.get(null));
    }

    /** Null when {@code name}'s bytes are one of its pins, else the reason. */
    private static String unpinned(Map<String, Set<String>> pins, String name, Set<String> read) throws IOException {
        Set<String> pinned = pins.get(name);
        if (pinned == null) return "unpinned " + name;
        read.add(name);
        try {
            String digest = decaf.rt.sandbox.AsyncFiles.digest(Service.classBytes(name));
            return pinned.contains(digest) ? null : "changed " + name;
        } catch (ClassNotFoundException absent) {
            return "absent " + name;
        }
    }

    /**
     * Whether every live non-builtin Mixin {@code IExtension} is pinned and cannot mutate Mixin
     * annotations or inject hooks into unhooked methods (used by {@link decaf.rt.GameMixins#methodHooked}).
     * Cancellers and constraints may only disable mixins; annotation adjusters must be empty.
     */
    static boolean extensionsSafeForMethodHooks(Set<String> targetedClasses) {
        try {
            List<Object> live = live();
            if (live == null) return false;
            if (live.isEmpty()) return true;
            Set<String> read = new LinkedHashSet<>();
            for (Object extension : live) {
                Class<?> type = extension.getClass();
                String name = type.getName();
                if (!EXTENSIONS.containsKey(name) || type.getClassLoader() != Service.loader) return false;
                if (unpinned(EXTENSION_PINS, name, read) != null) return false;
                for (String helper : EXTENSIONS.get(name)) {
                    if (unpinned(EXTENSION_PINS, helper, read) != null) return false;
                }
                if (ADJUST.equals(name)) {
                    if (!registered(SQUARED + "adjuster.MixinAnnotationAdjusterRegistrar", "adjusters").isEmpty()) {
                        return false;
                    }
                }
            }
            for (String used : read) {
                if (targetedClasses.contains(used)) return false;
            }
            return true;
        } catch (ReflectiveOperationException | IOException | RuntimeException | LinkageError unknown) {
            return false;
        }
    }

    /**
     * The live {@code IExtension}s that are not Mixin's or MixinExtras' own, registered or
     * active, or null when Mixin's lists can't be read. Empty when no transformer runs.
     */
    static List<Object> live() {
        List<Object> out = new ArrayList<>();
        if (!(Service.transformer instanceof org.spongepowered.asm.mixin.transformer.IMixinTransformer mt)) return out;
        Object registry = mt.getExtensions();
        if (registry == null) return out;
        ClassLoader builtinLoader = MixinBootstrap.class.getClassLoader();
        for (String fieldName : new String[] {"extensions", "activeExtensions"}) {
            try {
                Field f = registry.getClass().getDeclaredField(fieldName);
                f.setAccessible(true);
                if (!(f.get(registry) instanceof List<?> list)) continue;
                for (Object ext : list) {
                    if (ext == null) continue;
                    String name = ext.getClass().getName();
                    boolean builtin = ext.getClass().getClassLoader() == builtinLoader
                            && (name.startsWith("org.spongepowered.asm.mixin.")
                                    || name.startsWith("com.llamalad7.mixinextras."));
                    if (!builtin) out.add(ext);
                }
            } catch (ReflectiveOperationException e) {
                return null;
            }
        }
        return out;
    }
}
