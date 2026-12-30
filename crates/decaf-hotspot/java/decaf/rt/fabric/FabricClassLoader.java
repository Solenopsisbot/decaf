package decaf.rt.fabric;

import decaf.rt.ModClassLoader;
import decaf.rt.sandbox.Rewrite;
import decaf.rt.sandbox.Tweaks;
import decaf.rt.Refused;
import decaf.rt.Scale;
import decaf.rt.mixin.Weaving;
import java.io.IOException;
import java.net.URL;
import java.lang.classfile.*;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicIntegerArray;

/** One context loader for the entire selected set, including declared libraries and services. */
final class FabricClassLoader extends ModClassLoader {
    // ModDiscoverer.createJavaMod stores this intrinsic property before mod entrypoints run.
    // Keep that launch's original String even if a later property write changes what mods read.
    final String javaVmName = System.getProperty("java.vm.name");

    // As KnotClassLoader does. HotSpot then takes no monitor of this loader for a caller, so
    // `select` alone decides which loads wait for one.
    static {
        registerAsParallelCapable();
    }

    // The host models Fabric API, including its implementation state. Only libraries
    // the game itself ships are parent-first: a mod may bundle its own copy of any other
    // library (night-config, for instance), and Knot would load that copy first.
    static final String[] PARENT_FIRST_PREFIXES = {
        "java.", "decaf.",
        "net.minecraft.", "com.mojang.",
        "net.fabricmc.api.", "net.fabricmc.loader.", "net.fabricmc.fabric.",
        "com.google.gson.", "com.google.common.", "com.google.thirdparty.", "com.google.errorprone.",
        "org.slf4j.",
        "it.unimi.dsi.fastutil.", "io.netty.",
        "org.apache.", "org.joml.", "org.lwjgl.", "org.objectweb.asm.",
        // H7: Mixin and the MixinExtras the host runs, as Knot shares them with every mod.
        "org.spongepowered.", "com.llamalad7.mixinextras."
    };
    private static final String[][] DOT_PREFIXES_BY_CHAR = prefixesByFirstChar(PARENT_FIRST_PREFIXES, false);
    private static final String[][] SLASH_PREFIXES_BY_CHAR = prefixesByFirstChar(PARENT_FIRST_PREFIXES, true);
    private static final String[] NON_ASCII_DOT_PREFIXES = nonAsciiPrefixes(PARENT_FIRST_PREFIXES, false);
    private static final String[] NON_ASCII_SLASH_PREFIXES = nonAsciiPrefixes(PARENT_FIRST_PREFIXES, true);

    private static final Set<String> PLATFORM_PACKAGES = bootPackages();
    private static final Set<String> PLATFORM_INTERNAL_PACKAGES = internalPackages(PLATFORM_PACKAGES);
    /** Second-segment allow-lists for boot-layer packages under {@code com.*} and {@code org.*}. */
    private static final String[] COM_PLATFORM_SEG2 = platformSecondSegments("com");
    private static final String[] ORG_PLATFORM_SEG2 = platformSecondSegments("org");
    private static final boolean PLATFORM_HAS_BARE_COM = PLATFORM_PACKAGES.contains("com");
    private static final boolean PLATFORM_HAS_BARE_ORG = PLATFORM_PACKAGES.contains("org");
    /** First segments of boot-layer packages outside {@code java}, {@code com} and {@code org}. */
    private static final String[] OTHER_PLATFORM_ROOTS = otherPlatformRoots();
    private static final boolean[] OTHER_PLATFORM_FIRST_ASCII = firstCharTable(OTHER_PLATFORM_ROOTS);

    private static String[][] prefixesByFirstChar(String[] prefixes, boolean slash) {
        int[] counts = new int[128];
        for (String p : prefixes) {
            if (!p.isEmpty() && p.charAt(0) < 128) counts[p.charAt(0)]++;
        }
        String[][] buckets = new String[128][];
        int[] fill = new int[128];
        for (int i = 0; i < 128; i++) {
            if (counts[i] > 0) buckets[i] = new String[counts[i]];
        }
        for (String p : prefixes) {
            if (!p.isEmpty() && p.charAt(0) < 128) {
                int c = p.charAt(0);
                buckets[c][fill[c]++] = slash ? p.replace('.', '/') : p;
            }
        }
        return buckets;
    }

    private static String[] nonAsciiPrefixes(String[] prefixes, boolean slash) {
        int count = 0;
        for (String p : prefixes) {
            if (!p.isEmpty() && p.charAt(0) >= 128) count++;
        }
        if (count == 0) return null;
        String[] out = new String[count];
        int i = 0;
        for (String p : prefixes) {
            if (!p.isEmpty() && p.charAt(0) >= 128) {
                out[i++] = slash ? p.replace('.', '/') : p;
            }
        }
        return out;
    }

    private static Set<String> bootPackages() {
        var set = new java.util.HashSet<String>(512);
        for (Module module : ModuleLayer.boot().modules()) {
            set.addAll(module.getPackages());
        }
        return Set.copyOf(set);
    }

    private static Set<String> internalPackages(Set<String> dotPackages) {
        var set = new java.util.HashSet<String>(dotPackages.size() * 2);
        for (String pkg : dotPackages) {
            set.add(pkg.replace('.', '/'));
        }
        return Set.copyOf(set);
    }

    private static String[] platformSecondSegments(String root) {
        String prefix = root + ".";
        var segs = new java.util.HashSet<String>();
        for (String pkg : PLATFORM_PACKAGES) {
            if (!pkg.startsWith(prefix)) continue;
            int dot = pkg.indexOf('.', prefix.length());
            segs.add(dot < 0 ? pkg.substring(prefix.length()) : pkg.substring(prefix.length(), dot));
        }
        return segs.toArray(new String[0]);
    }

    private static String[] otherPlatformRoots() {
        var roots = new java.util.HashSet<String>();
        for (String pkg : PLATFORM_PACKAGES) {
            int dot = pkg.indexOf('.');
            String root = dot < 0 ? pkg : pkg.substring(0, dot);
            if (!root.equals("java") && !root.equals("com") && !root.equals("org")) {
                roots.add(root);
            }
        }
        return roots.toArray(new String[0]);
    }

    private static boolean[] firstCharTable(String[] roots) {
        boolean[] table = new boolean[128];
        for (String root : roots) {
            if (!root.isEmpty()) {
                char c = root.charAt(0);
                if (c < 128) table[c] = true;
            }
        }
        return table;
    }
    private final Map<String, Integer> refused = new HashMap<>();
    private final AtomicIntegerArray counts;
    /** H7: counted loads made on each thread, for Weaving.Owners.countedLoads. */
    private static final ThreadLocal<long[]> COUNTED_LOADS = ThreadLocal.withInitial(() -> new long[1]);
    /** Per index of {@link #counts}: whether a load of that class is refused as well as counted. */
    private final boolean[] refuses;
    /** H7: the first index of the plugin-state list in {@link #counts}. */
    private final int pluginStart;
    /** H7: the real Mixin weave for this mod set, or null when the Mixin libraries are absent. */
    final Weaving weaving;
    private final boolean client;
    /** The class whose {@code main} starts the game on this side. */
    private final String launchClass;
    private final boolean checkGameFiles;
    private volatile String[] gameFileChanges = {"?"};
    private volatile boolean reselected;
    private final Tweaks.Table gameFileTweaks;
    final boolean emptyServerArguments;
    private final long optionsSession;
    // Zero means the module set was not selected. A negative value refuses
    // a selected but shadowed set. Neither can enable a launch-local factory.
    final long transferEpoch;
    private final boolean blockEntities;
    final boolean verifiedBlockEntities;
    /** The event classes {@link ModEvents} follows are the selected ones. */
    final boolean modEvents;
    /** {@link ModEvents}'s answer about the launch's settled mixins, once asked. */
    volatile Boolean modEventMixins;
    /** {@link PackFiles}'s classes and shims are the selected ones. */
    private final boolean packFiles;
    /** {@link BuiltinPacks}'s classes and shim are the selected ones, and so are {@link PackFiles}'s. */
    private final boolean builtinPacks;
    /** The handler Fusion's mixin put into the pack class, set as that class is woven. */
    volatile String packRoots;

    // Fabric API 0.168.0+26.3. This plugin reads the selected mods' custom
    // metadata lazily. The generated parent shim cannot run that code and
    // the Mixin service must never instantiate a parent shim as a plugin.
    private static final String INDIGO =
            "net.fabricmc.fabric.impl.client.indigo.IndigoMixinConfigPlugin";
    private static final String INDIGO_SHA256 =
            "934ac8f2002a53fcf5a095d44cfd1ce97625ff362058b2556b5d4f59941f0d47";
    private final boolean indigo;
    final boolean lattice;
    final IMBlockerVersion imblocker;
    /** {@link Weaving#open}'s rows: every config the launch selected, in Fabric's order. */
    final String[] mixinRows;
    private boolean kuma;
    /** {@link VoicePacks}'s classes are the selected ones, and no Mixin changed the lowered one. */
    private volatile boolean voicePacks;
    /** {@link ItemRemainders}'s files are the selected ones, and no Mixin changed the lowered class. */
    private volatile boolean itemRemainders;
    /** Classes whose woven bytes {@link ClientKeyAccessor#stateUser} accepted. */
    private final Set<String> kumaStateUsers = java.util.concurrent.ConcurrentHashMap.newKeySet();
    private final boolean clientMods;
    /** P8: a 26.3 dedicated server, where CreativeCore's pinned accessor is selected as well. */
    private final boolean serverMaps;
    private final Map<String, ClientMapAccessor> accessors = new HashMap<>();
    /** Static invokers of parent shim methods, by {@link StaticInvoker#key} of the generated proxy. */
    private final Map<String, StaticInvoker> invokers = new HashMap<>();
    /** Whether the calls of {@link BeaconAccessor}'s mixin go to the bridge. Set while the configs are read. */
    private boolean beaconAccessor;
    /** The same for {@link GiftAccessor}'s mixin. */
    private boolean giftAccessor;

    private static boolean selectsIndigo(String side, String[] rows) {
        if (!"CLIENT".equals(side)) return false;
        for (int i = 0; i < rows.length; i += 4) {
            if ("fabric-renderer-indigo".equals(rows[i])
                    && "fabric-renderer-indigo.mixins.json".equals(rows[i + 1])) return true;
        }
        return false;
    }

    // fdcd7c055 combines both 26.3 distributions. The dedicated server has no client
    // application class (see docs/hotspot/shims.md). Scope the negative lookup to
    // that exact indexed parent shim and retain normal selection if a mod supplies it.
    private static final String CLIENT_APP = "net/minecraft/client/Minecraft";
    private static final String CLIENT_RESOURCE = CLIENT_APP + ".class";
    private static final String CLIENT_CATEGORY = "net/minecraft/client/gui/screens/recipebook/SearchRecipeBookCategory";
    private static final String CATEGORY_RESOURCE = CLIENT_CATEGORY + ".class";
    private final boolean clientAppAbsent;
    private final boolean clientCategoryAbsent;

    // Pin the parent-first definitions as well as the bridge's facts and routes.
    // Hash only these fixed, local shim resources, without initializing a class.
    static boolean pinnedServerShims() {
        return pinnedShim(CLIENT_RESOURCE,
                        "f8621660df8c91611e773125baf7b0c6c4abd62a949829bebf9aba375c2d4129")
                && pinnedShim("net/fabricmc/loader/api/FabricLoader.class",
                        "35eeddbd5736e4524158f05947229ab5c4c6b44198cefbb7537ba0059b6c54a0")
                && pinnedShim("net/fabricmc/loader/FabricLoader.class",
                        "0e459e4ce26dab96e7dc51aa1d395f2be7aa1a650670d5d15953d6feb101f03e");
    }

    static boolean pinnedMixinExtrasBootstrap() {
        return pinnedShim("com/llamalad7/mixinextras/MixinExtrasBootstrap.class",
                "89c9354e735f91b52f7739954a1376c452bc8d708d2a90d877f0e089c406e314");
    }

    private volatile Boolean kotlinAdapter;

    /**
     * Whether the {@code KotlinAdapter} this launch would define is the one
     * {@link KotlinEntrypoints} models. The jar's own bytes decide: Fabric Loader 0.20.1
     * instantiates its adapters before Mixin starts, so no Mixin changes that class.
     */
    boolean pinnedKotlinAdapter() {
        // No monitor: the caller holds its declaration's. Two callers read the same bytes.
        Boolean known = kotlinAdapter;
        if (known == null) {
            URL url = findResource(KotlinEntrypoints.ADAPTER.replace('.', '/') + ".class");
            boolean pinned = false;
            if (url != null) {
                try (var in = openResource(url)) {
                    pinned = decaf.rt.sandbox.AsyncFiles.digest(in.readAllBytes())
                            .equals(KotlinEntrypoints.ADAPTER_SHA256);
                } catch (IOException unreadable) {
                    // Not the known adapter.
                }
            }
            kotlinAdapter = known = pinned;
        }
        return known;
    }

    static boolean pinnedShim(String path, String sha256) {
        URL url = FabricClassLoader.class.getClassLoader().getResource(path);
        if (url == null || !(url.getProtocol().equals("file") || url.toExternalForm().startsWith("jar:file:"))) {
            return false;
        }
        try (var in = decaf.rt.sandbox.ClassInputs.open(url)) {
            return decaf.rt.sandbox.AsyncFiles.digest(in.readAllBytes()).equals(sha256);
        } catch (IOException unavailable) {
            return false;
        }
    }

    @Override
    protected boolean absentOnSide(String name) {
        return clientAppAbsent && (name.equals(CLIENT_APP) || name.equals("net.minecraft.client.Minecraft"))
                || clientCategoryAbsent && (name.equals(CLIENT_CATEGORY)
                        || name.equals("net.minecraft.client.gui.screens.recipebook.SearchRecipeBookCategory"));
    }

    private boolean absentResource(String name) {
        return clientAppAbsent && name.equals(CLIENT_RESOURCE) || clientCategoryAbsent && name.equals(CATEGORY_RESOURCE);
    }

    /**
     * Realpack-r22: the rewrite cache's context with the pack's class-tweaker table
     * ({@link decaf.rt.sandbox.Tweaks#read}), which decides which sites are counted. An empty
     * table leaves the context as it was.
     */
    private static String tweakContext(String weave, String tweaks) {
        if (tweaks.isEmpty()) return weave;
        return decaf.rt.sandbox.ClassInputs.digest(("tweaks\n" + weave + "\n" + tweaks)
                .getBytes(java.nio.charset.StandardCharsets.UTF_8));
    }

    /**
     * @param weaveRefused classes H5a refuses because a selected weave changes them (H7)
     * @param weaveCounted classes H5a counts for the same reason
     * @param pluginCounted classes whose static state only an interpreted config plugin set
     *     (H7 adversarial round: Collective's {@code DuskConfig} classes)
     * @param mixinRows {@link Weaving#open}'s rows; when the real Mixin runs, it weaves those
     *     classes itself, so the two weave lists are not applied. It also reruns the plugins, so
     *     a plugin-state load counts only while {@link Weaving#pluginExact} is false. The
     *     counts array keeps all five lists in order: refused, counted, weaveRefused,
     *     weaveCounted, pluginCounted.
     */
    FabricClassLoader(String[] jars, String facts, String[] refused, String[] counted, String[] weaveRefused,
            String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows, String configKey,
            boolean pinnedServer, boolean emptyServerArguments, boolean transfer) throws IOException {
        this(jars, facts, refused, counted, weaveRefused, weaveCounted, pluginCounted, side, mixinRows,
                configKey, pinnedServer, emptyServerArguments, transfer, false);
    }

    FabricClassLoader(String[] jars, String facts, String[] refused, String[] counted, String[] weaveRefused,
            String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows, String configKey,
            boolean pinnedServer, boolean emptyServerArguments, boolean transfer, boolean blockEntities) throws IOException {
        this(jars, facts, refused, counted, weaveRefused, weaveCounted, pluginCounted, side, mixinRows,
                configKey, pinnedServer, emptyServerArguments, transfer, blockEntities, null);
    }

    FabricClassLoader(String[] jars, String facts, String[] refused, String[] counted, String[] weaveRefused,
            String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows, String configKey,
            boolean pinnedServer, boolean emptyServerArguments, boolean transfer, boolean blockEntities,
            byte[] clientVersion) throws IOException {
        this(jars, facts, refused, counted, weaveRefused, weaveCounted, pluginCounted, side, mixinRows,
                configKey, pinnedServer, emptyServerArguments, transfer, blockEntities, clientVersion, Tweaks.read(jars, facts,
                        pinnedServer && "SERVER".equals(side) && mixinRows.length == 0));
    }

    private FabricClassLoader(String[] jars, String facts, String[] refused, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side,
            String[] mixinRows, String configKey, boolean pinnedServer, boolean emptyServerArguments,
            boolean transfer, boolean blockEntities, byte[] clientVersion, Tweaks.Table table) throws IOException {
        // The five guards can change independently of class resources and the tweak table.
        // A newly guarded package needs the original load and its normal guard accounting.
        String[][] lists = {refused, counted, weaveRefused, weaveCounted, pluginCounted};
        boolean clientPlugin = selectsIndigo(side, mixinRows);
        boolean versionReader = LatticeVersion.selected(side, mixinRows);
        boolean localOptions = emptyServerArguments && ServerOptions.unguarded(lists, table);
        // Use this loader's immutable snapshot for both the plan and the rewrite cache.
        super(jars, facts, FabricClassLoader.class.getClassLoader(),
                tweakContext(Weaving.context(side, mixinRows), table.digest())
                        + "\nside\n" + side // Weaving.context is empty for launches without Mixin.
                        + (pinnedServer ? "\npinned-server" : "")
                        + (emptyServerArguments ? "\nempty-server-arguments" : "")
                        + (localOptions ? "\nlocal-server-options" : "")
                        + ("CLIENT".equals(side) ? "\nclient-mod-list-v1\nclient-map-accessors-v3\nvoice-packs-v1" : "")
                        + ("SERVER".equals(side) ? "\nserver-map-accessor-writes-v1" : "")
                        + "\nstatic-invokers-v2"
                        + "\nbeacon-accessor-v2"
                        + "\ngift-accessor-v1"
                        + (transfer ? "\nmod-events-v1" : "")
                        + (clientPlugin ? "\nindigo-plugin-" + INDIGO_SHA256 : "")
                        + (versionReader ? "\nlattice-world-version-v2-" + LatticeVersion.DIGEST : "")
                        + (clientVersion == null ? "" : "\nimblocker-protocol-v1-" + IMBlockerVersion.DIGEST)
                        + (transfer ? "\ntransfer-api-8.0.29" : "")
                        + (transfer && blockEntities ? "\nobject-builder-24.1.15" : "")
                        + (transfer ? "\npack-files-3.1.2-v3\nbuiltin-packs-v1" : "")
                        + (configKey.isEmpty() ? "" : "\nconfig\n" + configKey), table,
                versionReader ? "version.json" : null);
        clientMods = "CLIENT".equals(side) && hasSurface(FABRIC_26_3);
        imblocker = clientMods && clientVersion != null ? new IMBlockerVersion(clientVersion) : null;
        this.mixinRows = mixinRows;
        serverMaps = "SERVER".equals(side) && hasSurface(FABRIC_26_3);
        indigo = clientPlugin && hasSurface(FABRIC_26_3);
        lattice = versionReader && hasSurface(FABRIC_26_3) && !cacheResourceVisible;
        client = !"SERVER".equals(side);
        launchClass = "SERVER".equals(side) ? "net.minecraft.server.Main" : "net.minecraft.client.main.Main";
        checkGameFiles = configKey.startsWith("game-file-effects-v2:");
        gameFileTweaks = table;
        boolean release = pinnedServer && "SERVER".equals(side) && hasSurface(FABRIC_26_3);
        this.emptyServerArguments = release && emptyServerArguments && isShim("net/fabricmc/loader/api/FabricLoader");
        clientAppAbsent = release
                && isShim(CLIENT_APP) && findResource(CLIENT_RESOURCE) == null;
        // The class tweaker is a transform on load. A declaration targeting a
        // client enum does not create the enum on a dedicated server.
        clientCategoryAbsent = release && isShim(CLIENT_CATEGORY) && findResource(CATEGORY_RESOURCE) == null
                && pinnedShim(CATEGORY_RESOURCE, "11db81947849d308295da9ee77b43f0e4b06e006a08a6e70048ac874243d2e26");
        optionsSession = this.emptyServerArguments && localOptions ? decaf.rt.Bridge.serverOptionSession() : 0;
        transferEpoch = !transfer ? 0
                : TransferApi.verify(this) && decaf.rt.Bridge.apiEpoch() > 0 ? decaf.rt.Bridge.apiEpoch() : -1;
        this.blockEntities = transfer && blockEntities;
        verifiedBlockEntities = this.blockEntities && transferEpoch > 0 && BlockEntityBuilders.verify(this);
        modEvents = transferEpoch > 0 && ModEvents.verify(this);
        packFiles = transferEpoch > 0 && PackFiles.verify(this);
        builtinPacks = packFiles && BuiltinPacks.verify(this);
        voicePacks = clientMods && isShim(VoicePacks.REPOSITORY)
                && owner(VoicePacks.REPOSITORY.replace('/', '.')) == Weaving.PARENT
                && owner(VoicePacks.MANAGER.replace('/', '.')) == Weaving.MOD
                && VoicePacks.selected(this, mixinRows);
        itemRemainders = (clientMods || serverMaps)
                && isShim(ItemRemainders.ITEM) && isShim(ItemRemainders.TEMPLATE)
                && owner(ItemRemainders.ITEM.replace('/', '.')) == Weaving.PARENT
                && owner(ItemRemainders.TEMPLATE.replace('/', '.')) == Weaving.PARENT
                && owner(ItemRemainders.CALLER.replace('/', '.')) == Weaving.MOD
                && ItemRemainders.selected(this, mixinRows);
        int total = 0;
        for (String[] list : lists) total += list.length;
        counts = new AtomicIntegerArray(total);
        refuses = new boolean[total];
        // H7 (docs/hotspot/mixin.md): no config, no Mixin, and no startup cost. Opening reads
        // configs and class bytes but loads no mod class: selection waits for start().
        // H9 (docs/hotspot/scale.md): reading the configs is the MIXIN_OPEN phase.
        Scale.begin();
        try {
        weaving = mixinRows.length == 0 ? null : Weaving.open(this, new Weaving.Owners() {
            @Override public int owner(String name) { return FabricClassLoader.this.owner(name); }
            @Override public boolean isLoaded(String name) { return findLoadedClass(name) != null; }
            @Override public boolean isShim(String internalName) { return FabricClassLoader.this.isShim(internalName); }
            @Override public boolean shimAccessor(String mod, String path, String name) {
                if (clientMods && mod.equals("kuma_api") && path.equals("kuma_api.mixins.json")
                        && name.equals(ClientKeyAccessor.ACCESSOR.replace('/', '.'))
                        && isShim(ClientKeyAccessor.MAPPING) && owner(name) == Weaving.MOD
                        && owner(ClientKeyAccessor.MAPPING.replace('/', '.')) == Weaving.PARENT) {
                    kuma = ClientKeyAccessor.selected(FabricClassLoader.this, path);
                    return kuma;
                }
                if ((clientMods || serverMaps) && BeaconAccessor.named(mod, path, name)) {
                    if (!isShim(BeaconAccessor.TARGET) || owner(name) != Weaving.MOD
                            || owner(BeaconAccessor.TARGET.replace('/', '.')) != Weaving.PARENT) return false;
                    URL file = findResource(BeaconAccessor.MIXIN + ".class");
                    if (file == null) return false;
                    try (var in = openResource(file)) {
                        beaconAccessor = BeaconAccessor.pinned(in.readAllBytes());
                    } catch (IOException unreadable) {
                        return false;
                    }
                    return beaconAccessor;
                }
                if ((clientMods || serverMaps) && GiftAccessor.named(mod, path, name)) {
                    if (!isShim(GiftAccessor.TARGET) || owner(name) != Weaving.MOD
                            || owner(GiftAccessor.TARGET.replace('/', '.')) != Weaving.PARENT) return false;
                    URL file = findResource(GiftAccessor.MIXIN + ".class");
                    if (file == null) return false;
                    try (var in = openResource(file)) {
                        giftAccessor = GiftAccessor.pinned(in.readAllBytes());
                    } catch (IOException unreadable) {
                        return false;
                    }
                    return giftAccessor;
                }
                ClientMapAccessor getter = clientMods || serverMaps ? ClientMapAccessor.named(name, clientMods) : null;
                if (getter == null || !getter.mod().equals(mod) || !getter.config().equals(path)
                        || !isShim(getter.target()) || owner(name) != Weaving.MOD
                        || owner(getter.target().replace('/', '.')) != Weaving.PARENT) return false;
                URL url = findResource(name.replace('.', '/') + ".class");
                if (url == null) return false;
                try (var in = openResource(url)) {
                    if (!getter.digest().equals(decaf.rt.sandbox.AsyncFiles.digest(in.readAllBytes()))) return false;
                } catch (IOException unreadable) {
                    return false;
                }
                accessors.put(getter.source(), getter);
                return true;
            }
            @Override public boolean shimInvoker(String name, byte[] mixin) {
                // Fabric API's own mixins have separate rules (TransferApi, the audit).
                if (!(clientMods || serverMaps) || name.startsWith("net.fabricmc.")
                        || owner(name) != Weaving.MOD) return false;
                Map<String, StaticInvoker> found;
                try {
                    found = StaticInvoker.read(ClassFile.of().parse(mixin), target -> {
                        if (!isShim(target) || owner(target.replace('/', '.')) != Weaving.PARENT) return null;
                        try (var in = getParent().getResourceAsStream(target + ".class")) {
                            return in == null ? null : ClassFile.of().parse(in.readAllBytes());
                        } catch (IOException unreadable) {
                            return null;
                        }
                    });
                } catch (IllegalArgumentException malformed) {
                    return false;
                }
                // Mixin falls back to this refmap when a config names none.
                if (found.isEmpty() || findResource("mixin.refmap.json") != null) return false;
                invokers.putAll(found);
                return true;
            }
            @Override public long countedLoads() { return COUNTED_LOADS.get()[0]; }
            @Override public void reselecting() {
                if (checkGameFiles && !reselected) {
                    reselected = true;
                    decaf.rt.Bridge.gameFileReselected();
                }
            }
            @Override public void reselected(java.util.Map<String, String> kept) { weaveReselected(kept); }
        }, side, mixinRows);
        } finally {
            Scale.end(Scale.MIXIN_OPEN);
        }
        // H7: until startWeaving, plugins may still choose which mixins apply.
        if (weaving != null) weaveSelecting();
        else if (checkGameFiles) gameFileChanges = changes(new String[0]);
        int[] start = new int[lists.length];
        for (int l = 0, at = 0; l < lists.length; at += lists[l].length, l++) start[l] = at;
        pluginStart = start[4];
        // A class on a refused list wins over the same class on a counted one; a plugin-state
        // class on any other list takes that list's rule.
        for (int l : weaving == null ? new int[] {4, 3, 1, 2, 0} : new int[] {4, 1, 0}) {
            for (int i = 0; i < lists[l].length; i++) {
                this.refused.put(lists[l][i], start[l] + i);
                refuses[start[l] + i] = l == 0 || l == 2;
            }
        }
    }

    // Both 0.168.0 interfaces declare defaults, so the VM initializes them
    // before the implementing class. The pinned originals have no <clinit>
    // and no superinterfaces. This establishes no behavior for their methods.
    private static final String BLOCK_ENTITY_INTERFACE =
            "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityType";
    private static final String BUILDER_INTERFACE =
            "net/fabricmc/fabric/api/object/builder/v1/entity/FabricEntityType$Builder";

    /** Whether every call of the pinned accessor {@code mixin} (internal name) reaches the bridge. */
    boolean beaconAccessorRouted(String mixin) {
        return beaconAccessor && BeaconAccessor.MIXIN.equals(mixin);
    }

    /** {@link #beaconAccessorRouted} for {@link GiftAccessor}. */
    boolean giftAccessorRouted(String mixin) {
        return giftAccessor && GiftAccessor.MIXIN.equals(mixin);
    }

    boolean entityOwnerKnown(String owner) {
        if (reselected || gameFileTweaks.enums().containsKey(owner)
                || (weaving != null && weaving.selectionUncertain(owner))) return false;
        Set<String> added = gameFileTweaks.injected().get(owner);
        if (added == null) return true;
        String iface = switch (owner) {
            case "net/minecraft/world/level/block/entity/BlockEntityType" -> BLOCK_ENTITY_INTERFACE;
            case "net/minecraft/world/entity/EntityType$Builder" -> BUILDER_INTERFACE;
            default -> null;
        };
        if (iface == null || !added.equals(Set.of(iface))
                || gameFileTweaks.injected().containsKey(iface)
                || gameFileTweaks.enums().containsKey(iface)
                || decaf.rt.GameMixins.targeted(iface)
                || (weaving != null && (weaving.selectionUncertain(iface)
                        || weaving.keptTargets().containsKey(iface.replace('/', '.'))))) return false;
        boolean block = BLOCK_ENTITY_INTERFACE.equals(iface);
        try {
            return TransferApi.verify(this, Map.of(iface + ".class", block
                    ? "b6b918d647e2d2cb442c829226078f2a5fe9a69eb9cd644f362eaa39a84a17f8"
                    : "5b41ab57f7944dc67d8f138c998795bb3a200036adfb196b529170c2deae86f7"),
                    Map.of(iface.replace('/', '.'), block
                    ? "262362aefbbdbe5f22567549811b9f525ea748881f23a9bc97dfc0f288eac8da"
                    : "df0748a987a6211072b49f0ede0c29f567f310cf132099becfb5e05c0bdcf29a"));
        } catch (IOException unknown) {
            return false;
        }
    }

    /**
     * Whether every mixin that may be on {@code owner} is known and no class tweak adds an
     * interface or a constant to it. Unlike {@link #entityOwnerKnown}, a plugin's vote on one of
     * those mixins may be uncertain, so this only serves a proof that holds with and without each.
     */
    boolean entityOwnerBounded(String owner) {
        return !reselected && !gameFileTweaks.enums().containsKey(owner)
                && !gameFileTweaks.injected().containsKey(owner)
                && weaving != null && weaving.selectionBounded();
    }

    /**
     * As {@link #entityOwnerBounded}, for a class to which class tweaks add exactly one interface.
     * {@code edit} is {@code owner#interface}. This says nothing about the interface's own file.
     */
    boolean entityOwnerInjected(String edit) {
        int at = edit.indexOf('#');
        String owner = edit.substring(0, at);
        return !reselected && !gameFileTweaks.enums().containsKey(owner)
                && Set.of(edit.substring(at + 1)).equals(gameFileTweaks.injected().get(owner))
                && weaving != null && weaving.selectionBounded();
    }

    /**
     * Whether no selected Mixin targets {@code owner} and no class tweak adds to it. False until
     * the selection has finished, and when a plugin's vote on {@code owner} is not known.
     */
    boolean unchangedType(String owner) {
        if (reselected || gameFileTweaks.enums().containsKey(owner)
                || gameFileTweaks.injected().containsKey(owner)
                || decaf.rt.GameMixins.targeted(owner)) return false;
        if (weaving == null) return mixinRows.length == 0;
        return !weaving.selectionUncertain(owner)
                && !weaving.keptTargets().containsKey(owner.replace('/', '.'));
    }

    /**
     * The binary names of every mixin on {@code owner}, sorted, or null when {@link #unchangedType}
     * would be false for another reason: a class tweak adds to it, or a mixin on it is not certain.
     * Mixin must have been given each one, and no other.
     */
    List<String> knownMixins(String owner) {
        if (unchangedType(owner)) return List.of();
        if (reselected || gameFileTweaks.enums().containsKey(owner)
                || gameFileTweaks.injected().containsKey(owner)
                || decaf.rt.GameMixins.targeted(owner)
                || weaving == null || weaving.selectionUncertain(owner)) return null;
        List<String> mixins = mixinsOn(owner);
        String kept = weaving.keptTargets().get(owner.replace('/', '.'));
        return !mixins.isEmpty() && decaf.rt.sandbox.ClassInputs.digest(String.join("\n", mixins)
                .getBytes(java.nio.charset.StandardCharsets.UTF_8)).equals(kept) ? mixins : null;
    }

    boolean followsBuiltinPacks() { return builtinPacks; }

    /**
     * As {@link #knownMixins} for a type the host has, whose mixins Decaf never gives to Mixin.
     * {@code GameMixins} marks such a type, so this goes by the finished selection alone.
     */
    List<String> hostTypeMixins(String owner) {
        if (unchangedType(owner)) return List.of();
        if (reselected || gameFileTweaks.enums().containsKey(owner)
                || gameFileTweaks.injected().containsKey(owner)
                || weaving == null || weaving.selectionUncertain(owner)
                || !weaving.selectionBounded()) return null;
        List<String> mixins = mixinsOn(owner);
        return mixins.isEmpty() ? null : mixins;
    }

    /** For a refusal: the mixins known to be on {@code owner}, or nothing. */
    String mixinNames(String owner) {
        List<String> mixins = mixinsOn(owner);
        return mixins.isEmpty() ? "" : " (" + String.join(", ", mixins) + ")";
    }

    /** The mixins whose audit row names {@code owner}, given to Mixin or not, sorted. */
    private List<String> mixinsOn(String owner) {
        String[] rows = weaving == null ? null : weaving.auditRows();
        if (rows == null) return List.of();
        var mixins = new java.util.TreeSet<String>();
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (List.of(cells[2].replace('.', '/').split(",")).contains(owner)) mixins.add(cells[1]);
        }
        return List.copyOf(mixins);
    }

    /** Whether {@link VoicePacks} applies, and the finished selection has its Mixin on the repository. */
    boolean addsVoicePacks() {
        return voicePacks && mixinsOn(VoicePacks.REPOSITORY).contains(VoicePacks.MIXIN.replace('/', '.'));
    }

    /**
     * Whether {@link ItemRemainders} applies, and the finished selection has its Mixin on the item.
     * A tweak on the field lets a mod write it past the bridge, so it does not apply then. The
     * bridge decides about the other mixins on the item.
     */
    boolean addsItemRemainders() {
        return itemRemainders && !reselected
                && !fieldOpened(ItemRemainders.FIELD) && !fieldMutable(ItemRemainders.FIELD)
                && mixinsOn(ItemRemainders.ITEM).contains(ItemRemainders.ACCESSOR.replace('/', '.'));
    }

    /** Whether a mod's access widener makes {@code owner#name:descriptor} accessible. */
    boolean fieldOpened(String field) {
        return (gameFileTweaks.fields().getOrDefault(field, 0) & 1) != 0;
    }

    /** Whether a mod's access widener removes {@code final} from {@code owner#name:descriptor}. */
    boolean fieldMutable(String field) {
        return (gameFileTweaks.fields().getOrDefault(field, 0) & 4) != 0;
    }

    private String[] changes(String[] hooks) {
        if (!emptyServerArguments) return new String[]{"?"};
        var changed = new java.util.TreeSet<>(gameFileTweaks.classes().keySet());
        changed.addAll(gameFileTweaks.injected().keySet());
        changed.addAll(gameFileTweaks.enums().keySet());
        for (String field : gameFileTweaks.fields().keySet()) changed.add(field.substring(0, field.indexOf('#')));
        java.util.Collections.addAll(changed, hooks);
        return changed.toArray(String[]::new);
    }

    String[] gameFileChanges() {
        return reselected ? new String[]{"?"} : gameFileChanges;
    }

    /** H7: where this loader takes a class from, as {@link #loadClass} decides it. */
    private int owner(String name) {
        if (absentOnSide(name)) return Weaving.ABSENT;
        String path = name.replace('.', '/') + ".class";
        if ((!parentFirst(name) || localClass(name)) && findResource(path) != null) return Weaving.MOD;
        if (getParent().getResource(path) != null) return Weaving.PARENT;
        return findResource(path) != null ? Weaving.MOD : Weaving.ABSENT;
    }

    @Override
    protected byte[] weave(String name, byte[] bytes) {
        if (indigo && INDIGO.equals(name) && !INDIGO_SHA256.equals(decaf.rt.sandbox.AsyncFiles.digest(bytes))) {
            throw decaf.rt.Bridge.refuse(name + ": selected Indigo plugin changed");
        }
        if (transferClass(name) && !TransferApi.matches(name, bytes) && !BlockEntityBuilders.matches(name, bytes)) {
            throw decaf.rt.Bridge.refuse(name + ": selected transfer implementation changed");
        }
        byte[] result = weaving == null ? bytes : weaving.weave(name, bytes);
        if (packClass(name)) return PackFiles.adapt(this, name, bytes, result);
        if (kuma && name.equals(ClientKeyAccessor.BINDING.replace('/', '.'))
                && !ClientKeyAccessor.BINDING_DIGEST.equals(decaf.rt.sandbox.AsyncFiles.digest(result))) {
            throw decaf.rt.Bridge.countAndRefuse(ClientKeyAccessor.BINDING, "<load>", "()V", "unverified Kuma binding");
        }
        if (kuma && ClientKeyAccessor.stateUser(name.replace('.', '/'), result)) {
            kumaStateUsers.add(name.replace('.', '/'));
        }
        // The offsets belong to the original class. Leave any other to the ordinary refusal.
        if (voicePacks && name.equals(VoicePacks.MANAGER.replace('/', '.')) && !VoicePacks.unwoven(result)) {
            voicePacks = false;
        }
        if (itemRemainders && name.equals(ItemRemainders.CALLER.replace('/', '.'))
                && !ItemRemainders.unwoven(result)) {
            itemRemainders = false;
        }
        if (lattice && LatticeVersion.PLUGIN.equals(name)
                && !LatticeVersion.DIGEST.equals(decaf.rt.sandbox.AsyncFiles.digest(result))) {
            throw decaf.rt.Bridge.refuse(name + ": selected Lattice plugin changed");
        }
        if (modEvents) result = ModEvents.adapt(name, result);
        return verifiedBlockEntities ? BlockEntityBuilders.adapt(name, result) : result;
    }

    @Override
    protected byte[] generateClass(String name) {
        return weaving == null ? null : weaving.generate(name);
    }

    @Override
    public boolean hasExcludedMixins() {
        return weaving != null && weaving.hasExcludedMixins();
    }

    /** A config was added where no weaver reads one. */
    private volatile boolean lateWithoutWeaver;

    @Override
    public void noteLateMixinConfig() {
        decaf.rt.sandbox.RealLoads.lateConfig("Mixins.addConfiguration called after selection");
        if (weaving != null) {
            weaving.noteLateConfig();
            return;
        }
        lateWithoutWeaver = true;
        if (decaf.rt.mixin.Counted.isBound()) {
            // Launch started with zero Mixin configs, then code called Mixins.addConfiguration.
            decaf.rt.mixin.Counted.decided(new String[] {"*\tglobal"});
        }
    }

    int[] refusedCounts() {
        int[] result = new int[counts.length()];
        for (int i = 0; i < result.length; i++) result[i] = counts.get(i);
        return result;
    }

    // The host models Fabric API, including its implementation state. Only libraries
    // the game itself ships are parent-first: a mod may bundle its own copy of any other
    // library (night-config, for instance), and Knot would load that copy first.
    static boolean parentFirst(String name) {
        return parentFirst(name, name.length(), '.');
    }

    static boolean parentFirstResource(String name) {
        int end = name.length() - 6;
        // Strict allow-list: only scan in slash form when there is no literal '.' in [0, end),
        // matching name.substring(0, end).replace('/', '.') for every possible string.
        if (name.indexOf('.') == end) {
            return parentFirst(name, end, '/');
        }
        return parentFirst(name.substring(0, end).replace('/', '.'));
    }

    static boolean parentFirstInternal(String name) {
        if (name.indexOf('.') < 0) {
            return parentFirst(name, name.length(), '/');
        }
        return parentFirst(name.replace('/', '.'));
    }

    private static boolean matchesAnySegment(String name, int start, int len, String[] segments) {
        for (String seg : segments) {
            if (seg.length() == len && name.regionMatches(start, seg, 0, len)) return true;
        }
        return false;
    }

    private static boolean inPlatformPackages(String name, int end, char sep) {
        int lastSep = name.lastIndexOf(sep, end - 1);
        if (lastSep < 0) return false;
        Set<String> set = sep == '.' ? PLATFORM_PACKAGES : PLATFORM_INTERNAL_PACKAGES;
        return set.contains(name.substring(0, lastSep));
    }

    private static boolean parentFirst(String name, int end, char sep) {
        if (end <= 0) return false;
        char c0 = name.charAt(0);
        String[] bucket = c0 < 128
                ? (sep == '.' ? DOT_PREFIXES_BY_CHAR[c0] : SLASH_PREFIXES_BY_CHAR[c0])
                : (sep == '.' ? NON_ASCII_DOT_PREFIXES : NON_ASCII_SLASH_PREFIXES);
        if (bucket != null) {
            for (String prefix : bucket) {
                if (end >= prefix.length() && name.startsWith(prefix)) return true;
            }
        }
        int firstSep = name.indexOf(sep);
        if (firstSep <= 0 || firstSep >= end) return false;
        if (c0 == 'c' && firstSep == 3 && name.startsWith("com")) {
            int secondSep = name.indexOf(sep, 4);
            if (secondSep < 0 || secondSep >= end) return PLATFORM_HAS_BARE_COM;
            return matchesAnySegment(name, 4, secondSep - 4, COM_PLATFORM_SEG2)
                    && inPlatformPackages(name, end, sep);
        }
        if (c0 == 'o' && firstSep == 3 && name.startsWith("org")) {
            int secondSep = name.indexOf(sep, 4);
            if (secondSep < 0 || secondSep >= end) return PLATFORM_HAS_BARE_ORG;
            return matchesAnySegment(name, 4, secondSep - 4, ORG_PLATFORM_SEG2)
                    && inPlatformPackages(name, end, sep);
        }
        if (c0 < 128 && !OTHER_PLATFORM_FIRST_ASCII[c0]) return false;
        return matchesAnySegment(name, 0, firstSep, OTHER_PLATFORM_ROOTS)
                && inPlatformPackages(name, end, sep);
    }

    private static final ClassDesc ENTRYPOINTS = ClassDesc.of("decaf.rt.fabric.Entrypoints");
    private static final ClassDesc LOADER_STORAGE = ClassDesc.of("decaf.rt.fabric.LoaderStorage");
    private static final MethodTypeDesc GET_ENTRYPOINTS_DESC =
            MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;");
    private static final MethodTypeDesc INVOKE_ENTRYPOINTS_DESC =
            MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/String;Ljava/lang/Class;Ljava/util/function/Consumer;)V");

    /** A mod's {@code invokeEntrypoints(String, Class, Consumer)}, answered by {@code Entrypoints}. */
    private static boolean invokeEntrypointsQuery(InvokeInstruction call) {
        if (!call.name().equalsString("invokeEntrypoints")
                || !call.type().equalsString("(Ljava/lang/String;Ljava/lang/Class;Ljava/util/function/Consumer;)V")) {
            return false;
        }
        String owner = call.owner().asInternalName();
        return call.opcode() == Opcode.INVOKEINTERFACE
                ? owner.equals("net/fabricmc/loader/api/FabricLoader")
                : call.opcode() == Opcode.INVOKEVIRTUAL && loaderClass(owner);
    }

    /** The legacy loader class and the implementation, whose {@code INSTANCE}s are one object. */
    private static boolean loaderClass(String owner) {
        return owner.equals("net/fabricmc/loader/FabricLoader")
                || owner.equals("net/fabricmc/loader/impl/FabricLoaderImpl");
    }

    /**
     * Every spelling a mod can compile: the API interface's ({@code INVOKEINTERFACE}), and the
     * deprecated {@code net.fabricmc.loader.FabricLoader} class's or the implementation's
     * ({@code INVOKEVIRTUAL}, realpack-r6 NB4). {@code Entrypoints} answers only this launch's
     * loader and dispatches any other receiver to its own method.
     */
    private static boolean entrypointQuery(InvokeInstruction call, String name) {
        if (!call.name().equalsString(name)
                || !call.type().equalsString("(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;")) {
            return false;
        }
        String owner = call.owner().asInternalName();
        return call.opcode() == Opcode.INVOKEINTERFACE
                ? owner.equals("net/fabricmc/loader/api/FabricLoader")
                : call.opcode() == Opcode.INVOKEVIRTUAL && loaderClass(owner);
    }

    /** {@code DefaultLanguageAdapter.INSTANCE}, answered by {@link LoaderStorage}. */
    private boolean languageAdapterRead(CodeElement element) {
        return element instanceof FieldInstruction field && field.opcode() == Opcode.GETSTATIC
                && isShim(field.owner().asInternalName())
                && field.name().equalsString("INSTANCE")
                && field.owner().asInternalName().equals("net/fabricmc/loader/impl/util/DefaultLanguageAdapter")
                && field.type().equalsString("Lnet/fabricmc/loader/impl/util/DefaultLanguageAdapter;");
    }

    boolean canModelOptions() {
        return optionsSession != 0 && (weaving == null || weaving.untouchedPackage("joptsimple."))
                && ServerOptions.absent(this::unprovided);
    }

    boolean activeOptionSession() {
        return optionsSession != 0 && optionsSession == decaf.rt.Bridge.serverOptionSession();
    }

    @Override
    protected Map<String, Map<Integer, java.util.function.Consumer<CodeBuilder>>> localLibraryPlans(
            ClassModel model, Set<String> rewritten, byte[] bytes) {
        if (model.thisClass().name().equalsString(decaf.rt.GlitchEvents.MANAGER)) {
            return decaf.rt.GlitchEvents.plan(bytes);
        }
        if (imblocker != null && model.thisClass().name().equalsString(IMBlockerVersion.UTIL)) {
            return IMBlockerVersion.plan(model, bytes, e -> tweakPlan(IMBlockerVersion.UTIL, e) != null);
        }
        if (optionsSession != 0 && ServerOptions.referencesParser(model) && canModelOptions()) {
            String caller = model.thisClass().asInternalName();
            return ServerOptions.plan(model, rewritten, element -> tweakPlan(caller, element) != null);
        }
        return Map.of();
    }

    private boolean launchArgumentsQuery(InvokeInstruction call) {
        if (!emptyServerArguments || !call.name().equalsString("getLaunchArguments")
                || !call.type().equalsString("(Z)[Ljava/lang/String;")) return false;
        String owner = call.owner().asInternalName();
        return call.opcode() == Opcode.INVOKEINTERFACE && call.isInterface()
                && owner.equals("net/fabricmc/loader/api/FabricLoader")
                || call.opcode() == Opcode.INVOKEVIRTUAL && !call.isInterface()
                && loaderClass(owner) && isShim(owner);
    }

    private static final ClassDesc MOD_CONTAINER = ClassDesc.of("net.fabricmc.loader.api.ModContainer");

    /**
     * realpack-r5b: the {@code Entrypoints} method a call to one of an entrypoint container's
     * three methods is rewritten to, or null. Both spellings a mod can compile count: the
     * interface's ({@code INVOKEINTERFACE EntrypointContainer}) and the implementation's
     * ({@code INVOKEVIRTUAL EntrypointContainerImpl}, a {@code public final} class mod code can
     * name). {@code Entrypoints} answers the containers it built and dispatches any other receiver
     * to its own method.
     */
    private static String containerCall(InvokeInstruction call) {
        String owner = call.owner().asInternalName();
        boolean shape = call.opcode() == Opcode.INVOKEINTERFACE
                ? owner.equals("net/fabricmc/loader/api/entrypoint/EntrypointContainer")
                : call.opcode() == Opcode.INVOKEVIRTUAL
                        && owner.equals("net/fabricmc/loader/impl/entrypoint/EntrypointContainerImpl");
        if (!shape) return null;
        return containerMethod(call.name().stringValue(), call.type().stringValue());
    }

    /** {@link #containerCall}'s {@code Entrypoints} method for a container method's name and type. */
    private static String containerMethod(String name, String type) {
        return switch (name) {
            case "getEntrypoint" -> type.equals("()Ljava/lang/Object;") ? "containerGetEntrypoint" : null;
            case "getProvider" -> type.equals("()Lnet/fabricmc/loader/api/ModContainer;") ? "containerGetProvider" : null;
            case "getDefinition" -> type.equals("()Ljava/lang/String;") ? "containerGetDefinition" : null;
            default -> null;
        };
    }

    /**
     * wave-1220 P2: a method reference to one of a container's three methods
     * ({@code EntrypointContainer::getEntrypoint}, as Simple Voice Chat maps its plugin
     * containers with {@code stream().map(...)}) links to the same {@code Entrypoints} method as
     * the call written out ({@link #containerCall}), so its containers answer the instance
     * Fabric's {@code getEntrypoint()} builds instead of the host's counted answer. Only a plain
     * {@code LambdaMetafactory.metafactory} site: an {@code altMetafactory} one may be
     * serializable, and its serialized form names the implementation. The static method takes
     * the receiver as {@code Object}, which {@code LambdaMetafactory} accepts for the site's
     * {@code EntrypointContainer} parameter, and its result is cast back by the site's own
     * erased return type, as the call written out's is. A bound reference evaluates its receiver
     * and checks it for null before the site, in code this does not touch.
     */
    @Override
    protected DirectMethodHandleDesc lambdaImplementation(InvokeDynamicInstruction idi) {
        if (!idi.bootstrapMethod().methodName().equals("metafactory") || idi.bootstrapArgs().size() != 3
                || !(idi.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc target)) {
            return null;
        }
        // An unbound reference (`EntrypointContainer::getEntrypoint`) captures nothing. A bound one
        // (`c::getEntrypoint`, as libjf's entrypoint storage keeps them) captures the receiver, and
        // the class loader widens that one captured type to the static method's `Object`.
        if (idi.typeSymbol().parameterCount() > 1) return null;
        String owner = target.owner().descriptorString();
        boolean shape = target.kind() == DirectMethodHandleDesc.Kind.INTERFACE_VIRTUAL
                ? owner.equals("Lnet/fabricmc/loader/api/entrypoint/EntrypointContainer;")
                : target.kind() == DirectMethodHandleDesc.Kind.VIRTUAL
                        && owner.equals("Lnet/fabricmc/loader/impl/entrypoint/EntrypointContainerImpl;");
        if (!shape) return null;
        String container = containerMethod(target.methodName(), target.lookupDescriptor());
        if (container == null) return null;
        return MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC, ENTRYPOINTS, container,
                MethodTypeDesc.ofDescriptor(container.equals("containerGetDefinition")
                        ? "(Ljava/lang/Object;)Ljava/lang/String;" : "(Ljava/lang/Object;)Ljava/lang/Object;"));
    }

    @Override
    protected boolean versionSurface() {
        // SharedConstants, DetectedVersion, WorldVersion$Simple, DataVersion and version.json are
        // the same bytes in the 26.3 client and server jars, and both Main classes detect the
        // version before Fabric's main entrypoints. The host refuses it before that.
        return clientMods || serverMaps;
    }

    @Override
    protected boolean hasFabricLoader() {
        return true;
    }

    // Decaf's own entrypoint query joins the methods a weave rewrites: the JDK dispatches a
    // proxy itself, so the query reaches the host's declarations instead. Hooked directly into
    // ModClassLoader's single-pass scan to avoid scanning every method's bytecode twice.
    @Override
    protected boolean needsCustomRewrite(CodeElement element) {
        if (kuma && ClientKeyAccessor.relevant(element)) return true;
        if (voicePacks && VoicePacks.relevant(element)) return true;
        if (itemRemainders && ItemRemainders.relevant(element)) return true;
        if (languageAdapterRead(element)) return true;
        if (!(element instanceof InvokeInstruction call)) return false;
        return (!accessors.isEmpty() && ClientMapAccessor.proxyCall(call))
                || (!invokers.isEmpty() && StaticInvoker.proxyCall(call))
                || (beaconAccessor && BeaconAccessor.proxyCall(call))
                || (giftAccessor && GiftAccessor.proxyCall(call))
                || launchArgumentsQuery(call)
                || builtinPacks && BuiltinPacks.relevant(call)
                || entrypointQuery(call, "getEntrypoints")
                || entrypointQuery(call, "getEntrypointContainers")
                || invokeEntrypointsQuery(call)
                || containerCall(call) != null;
    }

    @Override
    protected void rewrite(CodeBuilder code, CodeElement element, String source, int siteOffset,
            Rewrite.Pass sandboxPass) {
        if (packFiles && (element = PackFiles.rewrite(code, source, siteOffset, element, packRoots)) == null) return;
        if (kuma && ClientKeyAccessor.rewrite(code, element, source, siteOffset,
                kumaStateUsers.contains(source.substring(0, source.lastIndexOf('#'))))) return;
        if (voicePacks && VoicePacks.rewrite(code, element, source, siteOffset)) return;
        if (itemRemainders && ItemRemainders.rewrite(code, element, source, siteOffset)) return;
        if (lattice && LatticeVersion.rewrite(code, source, siteOffset, element)) return;
        if (element instanceof InvokeInstruction call) {
            if (siteOffset == 0 && !accessors.isEmpty() && ClientMapAccessor.proxyCall(call)) {
                var getter = accessors.get(source);
                if (getter != null && getter.target().equals(call.owner().asInternalName())) {
                    getter.emit(code);
                    return;
                }
            }
            if (beaconAccessor && BeaconAccessor.emit(code, call, source, siteOffset)) return;
            if (giftAccessor && GiftAccessor.emit(code, call, source, siteOffset)) return;
            if (!invokers.isEmpty() && StaticInvoker.proxyCall(call)) {
                var invoker = invokers.get(StaticInvoker.key(source, call.type().stringValue()));
                if (invoker != null && invoker.target().equals(call.owner().asInternalName())) {
                    invoker.emit(code, source);
                    return;
                }
            }
            if (builtinPacks && BuiltinPacks.relevant(call)
                    && tweakPlan(source.substring(0, source.lastIndexOf('#')), call) == null) {
                BuiltinPacks.emit(code, source);
                return;
            }
            String container;
            if (launchArgumentsQuery(call) && tweakPlan(source.substring(0, source.lastIndexOf('#')), call) == null) {
                // Preserve symbolic owner resolution through this loader's load guards.
                code.ldc(call.owner().asSymbol()).pop().invokestatic(ENTRYPOINTS, "getLaunchArguments",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Z)[Ljava/lang/String;"));
                return;
            } else if (entrypointQuery(call, "getEntrypoints")) {
                code.invokestatic(ENTRYPOINTS, "getEntrypoints", GET_ENTRYPOINTS_DESC);
                return;
            } else if (entrypointQuery(call, "getEntrypointContainers")) {
                code.invokestatic(ENTRYPOINTS, "getEntrypointContainers", GET_ENTRYPOINTS_DESC);
                return;
            } else if (invokeEntrypointsQuery(call)) {
                code.invokestatic(ENTRYPOINTS, "invokeEntrypoints", INVOKE_ENTRYPOINTS_DESC);
                return;
            } else if ((container = containerCall(call)) != null) {
                switch (container) {
                    case "containerGetDefinition" -> code.invokestatic(ENTRYPOINTS, container,
                            MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/String;"));
                    default -> {
                        code.invokestatic(ENTRYPOINTS, container,
                                MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/Object;"));
                        if (container.equals("containerGetProvider")) code.checkcast(MOD_CONTAINER);
                    }
                }
                return;
            }
        }
        if (languageAdapterRead(element)) {
            // Null where the driver does not run what a mod adds: then the read is the host's.
            var answered = code.newLabel();
            code.invokestatic(LOADER_STORAGE, "languageAdapter", MethodTypeDesc.ofDescriptor("()Ljava/lang/Object;"))
                    .dup().ifnonnull(answered).pop();
            super.rewrite(code, element, source, siteOffset, sandboxPass);
            code.labelBinding(answered).checkcast(((FieldInstruction) element).typeSymbol());
            return;
        }
        super.rewrite(code, element, source, siteOffset, sandboxPass);
    }

    private boolean localClass(String name) {
        return (indigo && INDIGO.equals(name)) || transferClass(name) || packClass(name);
    }

    private boolean packClass(String name) {
        return packFiles && PackFiles.contains(name);
    }

    private boolean transferClass(String name) {
        return transferEpoch != 0 && (TransferApi.contains(name)
                || blockEntities && BlockEntityBuilders.contains(name));
    }

    @Override
    protected boolean localImplementation(String internal) {
        return (indigo || transferEpoch != 0) && internal.startsWith("net/fabricmc/fabric/")
                && localClass(internal.replace('/', '.'));
    }

    @Override
    protected CodeTransform implementationGuard(ClassModel owner, MethodModel method, CodeTransform next) {
        String name = owner.thisClass().asInternalName().replace('/', '.');
        if (packClass(name)) return PackFiles.guard(owner, method, next);
        return transferClass(name) ? TransferApi.guard(owner, method, next) : next;
    }

    // Classfile hierarchy queries must see the same bytes that loadClass defines.
    @Override
    public java.util.Enumeration<URL> getResources(String name) throws IOException {
        if (absentResource(name)) return java.util.Collections.emptyEnumeration();
        return super.getResources(name);
    }

    @Override
    public URL getResource(String name) {
        if (absentResource(name)) return null;
        if (name.endsWith(".class") && (!parentFirstResource(name) || ((indigo || transferEpoch != 0)
                && localImplementation(name.substring(0, name.length() - 6))))) {
            URL selected = findResource(name);
            if (selected != null) return selected;
        }
        return super.getResource(name);
    }

    // The rewrite cache fingerprints the copy this loader would define, not just a local one.
    @Override
    protected boolean childFirst(String name) {
        return !parentFirstInternal(name) || localImplementation(name);
    }

    @Override
    public boolean lateApplicationCode() {
        return lateWithoutWeaver || (weaving != null && weaving.lateApplicationCode());
    }

    @Override
    public boolean client() {
        return client;
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        // H9: this loader's own lookup (guards, the resource search) is LOOKUP; the parent's
        // load and findClass are timed inside it and charged to their own phases.
        Scale.begin();
        try {
            return lookUp(name, resolve);
        } finally {
            Scale.end(Scale.LOOKUP);
        }
    }

    private Class<?> lookUp(String name, boolean resolve) throws ClassNotFoundException {
        // Diagnostic only. It precedes every outcome: a refused or absent name is a request too.
        decaf.rt.sandbox.GameTouch.loading(name);
        Integer index = refused.get(name);
        // H7: with the real Mixin running, a mixin package is Mixin's to enforce, as on Knot.
        // H5a's model of it would refuse the plugin loads Mixin itself makes there.
        if (index != null && weaving != null && weaving.mixinPackage(name)) index = null;
        // H7 adversarial round: the JVM's plugins ran exactly as Fabric's, so their state is
        // the JVM's own answer (docs/hotspot/mixin.md, "Plugin state").
        if (index != null && index >= pluginStart && weaving != null && weaving.pluginExact(name)) index = null;
        if (index != null) {
            counts.incrementAndGet(index);
            COUNTED_LOADS.get()[0]++;
            decaf.rt.sandbox.PluginCalls.counted(name.replace('.', '/') + "#<load>()V");
            if (refuses[index]) throw new Refused("Mixin transformation of " + name + " failed");
        }
        Class<?> type;
        try {
            type = select(name, resolve);
        } catch (ClassNotFoundException absent) {
            decaf.rt.sandbox.RealLoads.absent(name.replace('.', '/'), client);
            throw absent;
        }
        String internal = name.replace('.', '/');
        if (type.getClassLoader() != this) {
            decaf.rt.sandbox.RealLoads.checkParentClass(this, type);
            if (isShim(internal)) {
                decaf.rt.sandbox.RealLoads.shim(this, internal);
            }
        } else if (!client && decaf.rt.sandbox.RealLoads.serverLibrary(internal)) {
            // B5 self-attack guard: a mod bundled a class provided by a declared 26.3 server jar
            // absent from `--cp`, which real Fabric's parent classpath would load parent-first.
            decaf.rt.sandbox.RealLoads.absent(internal, false);
        }
        // H7: a class whose weave is uncertain counts on every load, a parent library's too.
        if (weaving != null) weaving.loaded(name);
        return type;
    }

    private Class<?> select(String name, boolean resolve) throws ClassNotFoundException {
        if (blockEntities && !verifiedBlockEntities && BlockEntityBuilders.contains(name)) {
            throw decaf.rt.Bridge.refuse(name + ": unverified Fabric block entity implementation set");
        }
        if (transferEpoch < 0 && transferClass(name)) {
            throw decaf.rt.Bridge.refuse(name + ": unverified Fabric transfer implementation set");
        }
        // Lock order: this loader's monitor, then the bridge state. A thread that defines a class
        // here holds the monitor and asks the bridge (a weave reads its refusals). So the one that
        // holds the state, a host call that looks up a shim, must never wait for the monitor.
        if (parentFirst(name) && !localClass(name)) {
            Class<?> type = fromParent(name);
            if (type != null) {
                if (resolve) resolveClass(type);
                return type;
            }
            synchronized (this) {
                return super.loadClass(name, resolve);
            }
        }
        synchronized (this) {
            Class<?> type = findLoadedClass(name);
            if (type == null) {
                if (findResource(name.replace('.', '/') + ".class") == null) {
                    if (transferClass(name)) throw decaf.rt.Bridge.refuse(name + ": missing transfer implementation");
                    if (indigo && INDIGO.equals(name)) throw decaf.rt.Bridge.refuse(name + ": missing Indigo plugin");
                    return super.loadClass(name, resolve);
                }
                // Diagnostic only: the supertypes this asks for are requested on its behalf.
                decaf.rt.sandbox.GameTouch.enter("define", name);
                try {
                    type = findClass(name);
                } finally {
                    decaf.rt.sandbox.GameTouch.exit();
                }
            }
            if (resolve) resolveClass(type);
            return type;
        }
    }

    /** The class of a parent-first name, without a lock of this loader; null if the parent has none. */
    private Class<?> fromParent(String name) {
        if (absentOnSide(name)) return null;
        int phase = Scale.MISSING;
        Scale.begin();
        try {
            Class<?> type = findLoadedClass(name);
            if (type == null) type = getParent().loadClass(name);
            phase = type.getClassLoader() == this ? Scale.LOOKUP : Scale.PARENT;
            return type;
        } catch (ClassNotFoundException absent) {
            return null;
        } finally {
            Scale.end(phase);
        }
    }

    /**
     * The {@code HEAD} hooks of the side's launch class ({@code Weaving.launchMain}). Read them
     * after every {@code preLaunch} entrypoint: one can still add a Mixin config.
     */
    java.util.List<Weaving.LaunchHook> launchMain() {
        return weaving == null ? java.util.List.of() : settled(weaving.launchMain(launchClass));
    }

    /** The hooks at the end of the game's bootstrap ({@code Weaving.bootstrapTail}), read when it ends. */
    java.util.List<Weaving.LaunchHook> bootstrapTail() {
        return weaving == null ? java.util.List.of() : settled(weaving.bootstrapTail());
    }

    /** {@code Weaving.applies} of the pairs {@code asked}, a Mixin and a target class: one name each. */
    String[] mixinsApply(String[] asked) {
        var answers = weaving == null || reselected
                ? java.util.Collections.nCopies(asked.length / 2, Weaving.Applies.MAY) : weaving.applies(asked);
        return answers.stream().map(Enum::name).toArray(String[]::new);
    }

    /**
     * What the selected Mixins and class tweakers merge into classes Decaf does not weave
     * ({@code Weaving.mergedMembers}, plus {@code inject-interface} and {@code extend-enum} rows):
     * eight strings each. A row of blanks but for its Mixin's place, which has the reason, stands
     * for what cannot be listed.
     */
    String[] mergedMembers() {
        var out = new java.util.ArrayList<String>();
        if (weaving == null) {
            if (lateWithoutWeaver) {
                java.util.Collections.addAll(out, "", "", "", "", "a Mixin config was added after the selection", "", "", "");
            }
        } else {
            for (var merged : weaving.mergedMembers()) {
                java.util.Collections.addAll(out, merged.target(), merged.name(), merged.descriptor(), merged.mod(),
                        merged.mixin(), merged.member(), merged.memberDescriptor(), merged.kind());
            }
            String unknown = weaving.mergedMembersUnknown();
            if (unknown == null && reselected) unknown = "the Mixin selection is not certain";
            if (unknown != null) java.util.Collections.addAll(out, "", "", "", "", unknown, "", "", "");
        }
        addTweakerMembers(out);
        return out.toArray(String[]::new);
    }

    /** Class tweaker {@code inject-interface} and {@code extend-enum} rows on classes Decaf does not weave. */
    private void addTweakerMembers(java.util.List<String> out) {
        if (!gameFileTweaks.injected().isEmpty()) {
            for (String target : new java.util.TreeSet<>(gameFileTweaks.injected().keySet())) {
                String binaryTarget = target.replace('/', '.');
                // Default-package mod classes are transformed by MinecraftGameProvider CLASS_TWEAKS,
                // which Decaf does not apply to mod classes.
                if (!Weaving.knotTransforms(binaryTarget)
                        || (owner(binaryTarget) == Weaving.MOD && binaryTarget.indexOf('.') >= 0)) continue;
                boolean added = false;
                for (String iface : new java.util.TreeSet<>(gameFileTweaks.injected().get(target))) {
                    String binaryIface = iface.replace('/', '.');
                    // B4 (inverted): skip only JDK/Knot-excluded interfaces; count net.minecraft.*
                    // and all other non-JDK interfaces.
                    if (!Weaving.knotTransforms(binaryIface)) continue;
                    java.util.Collections.addAll(out, binaryTarget, iface, "",
                            gameFileTweaks.modOf(target, iface), binaryIface, iface, "", "inject-interface");
                    added = true;
                }
                if (added && owner(binaryTarget) == Weaving.PARENT
                        && !binaryTarget.startsWith("net.minecraft.") && !isShim(target)) {
                    decaf.rt.sandbox.RealLoads.library(binaryTarget);
                }
            }
        }
        if (!gameFileTweaks.enums().isEmpty()) {
            for (String target : new java.util.TreeSet<>(gameFileTweaks.enums().keySet())) {
                String binaryTarget = target.replace('/', '.');
                if (!Weaving.knotTransforms(binaryTarget)
                        || (owner(binaryTarget) == Weaving.MOD && binaryTarget.indexOf('.') >= 0)) continue;
                boolean added = false;
                for (String constant : new java.util.TreeSet<>(gameFileTweaks.enums().get(target))) {
                    java.util.Collections.addAll(out, binaryTarget, constant, "",
                            gameFileTweaks.modOf(target, constant), binaryTarget, constant, "", "extend-enum");
                    added = true;
                }
                if (added && owner(binaryTarget) == Weaving.PARENT
                        && !binaryTarget.startsWith("net.minecraft.") && !isShim(target)) {
                    decaf.rt.sandbox.RealLoads.library(binaryTarget);
                }
            }
        }
    }

    private java.util.List<Weaving.LaunchHook> settled(java.util.List<Weaving.LaunchHook> hooks) {
        if (!reselected) return hooks;
        return hooks.stream().map(hook -> hook.left("the Mixin selection is not certain")).toList();
    }

    /** Define a hook's carrier and answer its handler. */
    java.lang.reflect.Method launchHandler(Weaving.LaunchHook hook) throws ClassNotFoundException {
        return defineFrom(hook.mixin(), hook.name(), hook.carrier()).getDeclaredMethods()[0];
    }

    /**
     * H7 (docs/hotspot/mixin.md): Mixin selects every config, running plugin {@code onLoad},
     * {@code getMixins} and {@code shouldApplyMixin}, then H6 learns the targets of the mixins
     * it will apply. That happens even when selection fails: every later weave refuses then.
     */
    void startWeaving() {
        // H9: Mixin's boot and selection are the MIXIN_SELECT phase.
        Scale.begin();
        try {
            weaving.start();
            if (checkGameFiles) gameFileChanges = changes(weaving.gameFileHooks());
        } finally {
            weaveTargets(weaving.keptTargets(), checkGameFiles ? gameFileChanges() : null);
            Scale.end(Scale.MIXIN_SELECT);
        }
    }
}
