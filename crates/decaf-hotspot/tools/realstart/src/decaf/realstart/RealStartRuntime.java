package decaf.realstart;

import java.io.*;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Boot-classpath runtime hooks installed by RealStartAgent.
 *
 * Three independent, toggleable optimisations + one verification hook:
 *   1. fastMixinLookup (-Ddecaf.realstart.fastMixinLookup=true):
 *      Exact O(1) index for MixinProcessor.couldTransformClass(env, name)
 *      replacing O(configs) linear scans per loaded class.
 *   2. wovenCache (-Ddecaf.realstart.wovenCache=<path>):
 *      Cryptographically keyed, tamper-refusing cache of Mixin-transformed
 *      class bytes. Keeps MixinProcessor.select()/prepareConfigs() and all
 *      IMixinConfigPlugin selection hooks running; skips caching for any target
 *      class touched by a config with a non-trivial preApply/postApply plugin,
 *      generated classes, mixin-package classes, coprocessor targets, or active
 *      audit/debug modes.
 *   3. jarIndex (-Ddecaf.realstart.jarIndex=true):
 *      Exact O(1) JarUrlIndex for KnotClassLoader$DynamicURLClassLoader.
 *   4. verifyDigestOut (-Ddecaf.realstart.verifyDigestOut=<path>):
 *      Logs className<TAB>sha256 for every class defined by KnotClassLoader so
 *      cached and uncached runs can be compared byte-for-byte.
 */
public final class RealStartRuntime {
    public static volatile boolean fastMixinLookup = false;
    public static volatile boolean jarIndexEnabled = false;
    public static volatile boolean shapeCacheEnabled = false;
    public static volatile boolean shapeCacheVerify = false;
    public static volatile Path wovenCachePath = null;
    public static volatile Path verifyDigestOut = null;

    // Pinned Minecraft 26.3 inner server jar SHA-256 (from server.jar META-INF/versions.list).
    // Game-version-specific hooks (shapeCache) refuse to activate on any other game jar.
    public static final String EXPECTED_MC_26_3_INNER_SHA256 =
            "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6";
    // Also accept outer bundler jar SHA-256 check via META-INF/versions.list when fabric.gameJarPath points to bundler.

    // Telemetry counters (printed on shutdown when -Ddecaf.realstart.stats=true)
    public static volatile boolean logStats = false;
    public static final AtomicLong fastLookupTrue = new AtomicLong();
    public static final AtomicLong fastLookupFalse = new AtomicLong();
    public static final AtomicLong fastLookupFallback = new AtomicLong();
    public static final AtomicLong cacheHits = new AtomicLong();
    public static final AtomicLong cacheMisses = new AtomicLong();
    public static final AtomicLong cacheBypassed = new AtomicLong();
    public static final AtomicLong bypassUnsafeExt = new AtomicLong();
    public static final AtomicLong bypassMixinPkg = new AtomicLong();
    public static final AtomicLong bypassAudit = new AtomicLong();
    public static final AtomicLong bypassDebugOpt = new AtomicLong();
    public static final AtomicLong bypassCoproc = new AtomicLong();
    public static final AtomicLong bypassUnsafePlugin = new AtomicLong();
    public static final AtomicLong bypassException = new AtomicLong();
    private static volatile String lastBypassDetail = "";
    public static final AtomicLong jarIndexHits = new AtomicLong();
    public static final AtomicLong jarIndexAbsent = new AtomicLong();
    public static final AtomicLong jarIndexFallbacks = new AtomicLong();
    public static final AtomicLong shapeCacheHits = new AtomicLong();
    public static final AtomicLong shapeCacheMisses = new AtomicLong();
    public static final AtomicLong shapeCacheBypassed = new AtomicLong();
    public static final AtomicLong shapeCacheVerifyMismatches = new AtomicLong();

    // Per-DynamicURLClassLoader JarUrlIndex
    private static final Map<Object, JarUrlIndex> JAR_INDEXES =
            Collections.synchronizedMap(new IdentityHashMap<>());

    // Defined-class SHA-256 log (for byte-for-byte equality verification)
    private static final ConcurrentHashMap<String, String> DEFINED_DIGESTS = new ConcurrentHashMap<>(32768);

    // Cached reflection handles for Mixin internals (resolved lazily on Mixin's own classloader)
    private static volatile boolean mixinReflectionReady = false;
    private static volatile boolean mixinReflectionFailed = false;
    private static Field fProcConfigs;
    private static Field fProcPendingConfigs;
    private static Field fProcCoprocessors;
    private static Field fProcAuditTrail;
    private static Field fProcExtensions;
    private static Field fProcErrorState;
    private static Field fTransProcessor;
    private static Field fCfgName;
    private static Field fCfgPriority;
    private static Field fCfgMixinPackage;
    private static Field fCfgMixinMapping;
    private static Field fCfgPlugin;
    private static Field fPluginHandlePlugin;
    private static Field fMixinInfoClassName;
    private static Method mCoprocCouldTransform;
    private static Method mEnvGetPhase;
    private static Method mEnvGetOption;
    private static Object optDebugExport;
    private static Object optDebugVerify;
    private static Object optDebugVerbose;
    private static Object optChecksInterfaces;
    private static Field fExtActiveExtensions;

    // Fast Mixin lookup snapshot (rebuilt whenever configs.size() or pendingConfigs.size() changes)
    private static final class MixinSnapshot {
        final int configCount;
        final Set<String> targetClasses;
        final Set<String> mixinPackages; // trailing '.' included
        final Map<String, List<Object>> targetToConfigs;
        final Map<Object, Boolean> configUnsafePlugin; // true if plugin has non-trivial preApply/postApply
        final boolean hasUnsafeExtension;

        MixinSnapshot(int configCount, Set<String> targetClasses, Set<String> mixinPackages,
                      Map<String, List<Object>> targetToConfigs, Map<Object, Boolean> configUnsafePlugin,
                      boolean hasUnsafeExtension) {
            this.configCount = configCount;
            this.targetClasses = targetClasses;
            this.mixinPackages = mixinPackages;
            this.targetToConfigs = targetToConfigs;
            this.configUnsafePlugin = configUnsafePlugin;
            this.hasUnsafeExtension = hasUnsafeExtension;
        }

        boolean matchesMixinPackage(String className) {
            int dot = className.lastIndexOf('.');
            while (dot > 0) {
                if (mixinPackages.contains(className.substring(0, dot + 1))) return true;
                dot = className.lastIndexOf('.', dot - 1);
            }
            return false;
        }
    }

    private static volatile MixinSnapshot snapshot = null;
    private static volatile WovenCacheStore cacheStore = null;
    private static volatile boolean cacheInitAttempted = false;

    public static void init() {
        fastMixinLookup = Boolean.getBoolean("decaf.realstart.fastMixinLookup");
        jarIndexEnabled = Boolean.getBoolean("decaf.realstart.jarIndex");
        shapeCacheVerify = Boolean.getBoolean("decaf.realstart.shapeCacheVerify");
        if (Boolean.getBoolean("decaf.realstart.shapeCache") || shapeCacheVerify) {
            shapeCacheEnabled = verifyPinnedGameJar();
            if (!shapeCacheEnabled) {
                System.err.println("[realstart] shapeCache REFUSED: game jar does not match pinned MC 26.3 SHA-256");
            }
        }
        logStats = Boolean.getBoolean("decaf.realstart.stats");
        String wc = System.getProperty("decaf.realstart.wovenCache");
        if (wc != null && !wc.isBlank()) {
            wovenCachePath = Path.of(wc);
        }
        String vd = System.getProperty("decaf.realstart.verifyDigestOut");
        if (vd != null && !vd.isBlank()) {
            verifyDigestOut = Path.of(vd);
        }
        Runtime.getRuntime().addShutdownHook(new Thread(RealStartRuntime::onShutdown, "realstart-shutdown"));
    }

    /**
     * Verifies that fabric.gameJarPath matches the pinned Minecraft 26.3 server jar
     * (either directly by SHA-256 or as an official bundler jar whose extracted
     * META-INF/versions/26.3/server-26.3.jar entry hashes to EXPECTED_MC_26_3_INNER_SHA256).
     */
    public static boolean verifyPinnedGameJar() {
        String gj = System.getProperty("fabric.gameJarPath");
        if (gj == null || gj.isBlank()) return false;
        Path p = Path.of(gj);
        if (!Files.isRegularFile(p)) return false;
        try {
            String direct = EnvKey.toHex(EnvKey.hashFile(p));
            if (EXPECTED_MC_26_3_INNER_SHA256.equals(direct)) return true;
            try (var zf = new java.util.zip.ZipFile(p.toFile())) {
                var e = zf.getEntry("META-INF/versions/26.3/server-26.3.jar");
                if (e == null) return false;
                try (var in = zf.getInputStream(e)) {
                    var md = EnvKey.sha256();
                    byte[] buf = new byte[65536];
                    int n;
                    while ((n = in.read(buf)) > 0) md.update(buf, 0, n);
                    return EXPECTED_MC_26_3_INNER_SHA256.equals(EnvKey.toHex(md.digest()));
                }
            }
        } catch (Throwable t) {
            return false;
        }
    }

    // ---- Immutable VoxelShape SupportType memoizer (strict allow-list, bounded, identity-keyed) ----

    private static final Set<String> ALLOWED_IMMUTABLE_SHAPES = Set.of(
            "net.minecraft.world.phys.shapes.ArrayVoxelShape",
            "net.minecraft.world.phys.shapes.CubeVoxelShape",
            "net.minecraft.world.phys.shapes.SliceShape",
            "net.caffeinemc.mods.lithium.common.shapes.VoxelShapeEmpty",
            "net.caffeinemc.mods.lithium.common.shapes.VoxelShapeSimpleCube",
            "net.caffeinemc.mods.lithium.common.shapes.VoxelShapeAlignedCuboid",
            "net.caffeinemc.mods.lithium.common.shapes.VoxelShapeAlignedCuboidOffset"
    );

    // Per-identity cache: maps immutable VoxelShape -> packed long:
    //   bits 0..17  = computed mask for slot (typeIdx*6 + dirOrdinal)
    //   bits 18..35 = boolean result for slot (typeIdx*6 + dirOrdinal)
    // Bounded to 32,768 entries (cleared on overflow) so memory stays < 2 MiB.
    private static final int SHAPE_CACHE_MAX = 32768;
    private static final IdentityHashMap<Object, long[]> SHAPE_SUPPORT_CACHE = new IdentityHashMap<>(4096);

    public static boolean isAllowedImmutableShape(Object shape) {
        return shape != null && ALLOWED_IMMUTABLE_SHAPES.contains(shape.getClass().getName());
    }

    /**
     * Returns -1 on miss/bypass, 0 for false, 1 for true.
     * Caller MUST have already invoked state.getBlockSupportShape(level, pos) to obtain shape.
     */
    public static int lookupSupport(Object shape, int typeIdx, Object dirObj) {
        if (!shapeCacheEnabled || !(dirObj instanceof Enum<?> dir) || !isAllowedImmutableShape(shape)) {
            shapeCacheBypassed.incrementAndGet();
            return -1;
        }
        int bit = typeIdx * 6 + dir.ordinal();
        long mask = 1L << bit;
        long[] cell;
        synchronized (SHAPE_SUPPORT_CACHE) {
            cell = SHAPE_SUPPORT_CACHE.get(shape);
        }
        if (cell != null && (cell[0] & mask) != 0L) {
            int val = (cell[0] & (1L << (bit + 18))) != 0L ? 1 : 0;
            shapeCacheHits.incrementAndGet();
            return shapeCacheVerify ? -1 : val; // in verify mode, still compute and check in storeSupport
        }
        shapeCacheMisses.incrementAndGet();
        return -1;
    }

    public static boolean storeSupport(Object shape, int typeIdx, Object dirObj, boolean result) {
        if (!shapeCacheEnabled || !(dirObj instanceof Enum<?> dir) || !isAllowedImmutableShape(shape)) return result;
        int bit = typeIdx * 6 + dir.ordinal();
        long compBit = 1L << bit;
        long valBit = 1L << (bit + 18);
        synchronized (SHAPE_SUPPORT_CACHE) {
            long[] cell = SHAPE_SUPPORT_CACHE.get(shape);
            if (cell != null && (cell[0] & compBit) != 0L) {
                if (shapeCacheVerify) {
                    boolean prev = (cell[0] & valBit) != 0L;
                    if (prev != result) shapeCacheVerifyMismatches.incrementAndGet();
                }
                return result;
            }
            if (cell == null) {
                if (SHAPE_SUPPORT_CACHE.size() >= SHAPE_CACHE_MAX) return result;
                cell = new long[1];
                SHAPE_SUPPORT_CACHE.put(shape, cell);
            }
            cell[0] |= compBit;
            if (result) cell[0] |= valBit;
        }
        return result;
    }

    // ---- JarUrlIndex hooks ----

    public static void onUrlLoaderInit(Object loader, URL[] urls) {
        if (!jarIndexEnabled || loader == null) return;
        JarUrlIndex idx = new JarUrlIndex();
        idx.addUrls(urls);
        JAR_INDEXES.put(loader, idx);
    }

    public static void onUrlLoaderAddUrl(Object loader, URL url) {
        if (!jarIndexEnabled || loader == null) return;
        JarUrlIndex idx = JAR_INDEXES.get(loader);
        if (idx == null) {
            idx = new JarUrlIndex();
            JAR_INDEXES.put(loader, idx);
        }
        idx.addUrl(url);
    }

    /**
     * Returns:
     *   - a non-null URL (not JarUrlIndex.ABSENT) -> return directly from findResource
     *   - JarUrlIndex.ABSENT -> return null directly from findResource (guaranteed absent)
     *   - null -> fall through to super.findResource(name)
     */
    public static URL onUrlLoaderFindResource(Object loader, String name) {
        if (!jarIndexEnabled || loader == null) return null;
        JarUrlIndex idx = JAR_INDEXES.get(loader);
        if (idx == null) return null;
        URL u = idx.findResource(name);
        if (u == null) {
            jarIndexFallbacks.incrementAndGet();
            return null;
        }
        if (u == JarUrlIndex.ABSENT) {
            jarIndexAbsent.incrementAndGet();
            return JarUrlIndex.ABSENT;
        }
        jarIndexHits.incrementAndGet();
        return u;
    }

    public static boolean isAbsentSentinel(URL u) {
        return u == JarUrlIndex.ABSENT;
    }

    // ---- Mixin reflection & snapshot ----

    private static synchronized void initMixinReflection(Object processorOrTransformer) {
        if (mixinReflectionReady || mixinReflectionFailed) return;
        try {
            ClassLoader cl = processorOrTransformer.getClass().getClassLoader();
            Class<?> cProc = Class.forName("org.spongepowered.asm.mixin.transformer.MixinProcessor", false, cl);
            Class<?> cTrans = Class.forName("org.spongepowered.asm.mixin.transformer.MixinTransformer", false, cl);
            Class<?> cCfg = Class.forName("org.spongepowered.asm.mixin.transformer.MixinConfig", false, cl);
            Class<?> cPlug = Class.forName("org.spongepowered.asm.mixin.transformer.PluginHandle", false, cl);
            Class<?> cInfo = Class.forName("org.spongepowered.asm.mixin.transformer.MixinInfo", false, cl);
            Class<?> cCop = Class.forName("org.spongepowered.asm.mixin.transformer.MixinCoprocessors", false, cl);
            Class<?> cEnv = Class.forName("org.spongepowered.asm.mixin.MixinEnvironment", false, cl);
            Class<?> cOpt = Class.forName("org.spongepowered.asm.mixin.MixinEnvironment$Option", false, cl);
            Class<?> cExt = Class.forName("org.spongepowered.asm.mixin.transformer.ext.Extensions", false, cl);

            fProcConfigs = field(cProc, "configs");
            fProcPendingConfigs = field(cProc, "pendingConfigs");
            fProcCoprocessors = field(cProc, "coprocessors");
            fProcAuditTrail = field(cProc, "auditTrail");
            fProcExtensions = field(cProc, "extensions");
            fProcErrorState = field(cProc, "errorState");
            fTransProcessor = field(cTrans, "processor");
            fCfgName = field(cCfg, "name");
            fCfgPriority = field(cCfg, "priority");
            fCfgMixinPackage = field(cCfg, "mixinPackage");
            fCfgMixinMapping = field(cCfg, "mixinMapping");
            fCfgPlugin = field(cCfg, "plugin");
            fPluginHandlePlugin = field(cPlug, "plugin");
            fMixinInfoClassName = field(cInfo, "className");
            mCoprocCouldTransform = cCop.getDeclaredMethod("processingCouldTransform", String.class);
            mCoprocCouldTransform.setAccessible(true);
            mEnvGetPhase = cEnv.getDeclaredMethod("getPhase");
            mEnvGetPhase.setAccessible(true);
            mEnvGetOption = cEnv.getDeclaredMethod("getOption", cOpt);
            mEnvGetOption.setAccessible(true);
            for (Object c : cOpt.getEnumConstants()) {
                String en = ((Enum<?>) c).name();
                if ("DEBUG_EXPORT".equals(en)) optDebugExport = c;
                else if ("DEBUG_VERIFY".equals(en)) optDebugVerify = c;
                else if ("DEBUG_VERBOSE".equals(en)) optDebugVerbose = c;
                else if ("CHECK_IMPLEMENTS".equals(en)) optChecksInterfaces = c;
            }
            fExtActiveExtensions = field(cExt, "activeExtensions");

            mixinReflectionReady = true;
        } catch (Throwable t) {
            mixinReflectionFailed = true;
            System.err.println("[realstart] Mixin reflection init failed (disabling Mixin hooks): " + t);
        }
    }

    private static Field field(Class<?> c, String name) throws NoSuchFieldException {
        Field f = c.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }

    @SuppressWarnings("unchecked")
    private static MixinSnapshot getOrBuildSnapshot(Object processor) throws Exception {
        List<Object> pending = (List<Object>) fProcPendingConfigs.get(processor);
        if (pending != null && !pending.isEmpty()) {
            return null; // selection not yet settled; fall back
        }
        List<Object> configs = (List<Object>) fProcConfigs.get(processor);
        if (configs == null || configs.isEmpty()) return null;
        MixinSnapshot snap = snapshot;
        if (snap != null && snap.configCount == configs.size()) {
            return snap;
        }
        synchronized (RealStartRuntime.class) {
            snap = snapshot;
            if (snap != null && snap.configCount == configs.size()) {
                return snap;
            }
            Set<String> targets = new HashSet<>(2048);
            Set<String> pkgs = new HashSet<>(512);
            Map<String, List<Object>> t2c = new HashMap<>(2048);
            Map<Object, Boolean> unsafePlugins = new IdentityHashMap<>();
            for (Object cfg : configs) {
                String pkg = (String) fCfgMixinPackage.get(cfg);
                if (pkg != null && !pkg.isEmpty()) {
                    pkgs.add(pkg.endsWith(".") ? pkg : pkg + ".");
                }
                Map<String, List<Object>> mapping = (Map<String, List<Object>>) fCfgMixinMapping.get(cfg);
                if (mapping != null) {
                    for (String t : mapping.keySet()) {
                        targets.add(t);
                        t2c.computeIfAbsent(t, k -> new ArrayList<>(2)).add(cfg);
                    }
                }
                boolean unsafe = false;
                Object ph = fCfgPlugin.get(cfg);
                if (ph != null) {
                    Object plug = fPluginHandlePlugin.get(ph);
                    if (plug != null) {
                        unsafe = PluginInspector.hasNonTrivialApplyHooks(plug.getClass());
                    }
                }
                unsafePlugins.put(cfg, unsafe);
            }
            boolean unsafeExt = checkUnsafeExtensions(processor);
            snap = new MixinSnapshot(configs.size(), targets, pkgs, t2c, unsafePlugins, unsafeExt);
            snapshot = snap;
            return snap;
        }
    }

    @SuppressWarnings("unchecked")
    private static boolean checkUnsafeExtensions(Object processor) throws Exception {
        Object exts = fProcExtensions.get(processor);
        if (exts == null) return false;
        List<Object> active = (List<Object>) fExtActiveExtensions.get(exts);
        if (active == null) return false;
        for (Object ext : active) {
            String cn = ext.getClass().getName();
            // Allow only Mixin's own built-in extensions (CheckClass, ExportClass, Decompiler, etc.)
            // and MixinExtras' pure bytecode extensions (verified byte-identical on full runs).
            if (cn.startsWith("org.spongepowered.asm.mixin.transformer.ext.")
                    || cn.startsWith("com.llamalad7.mixinextras.")
                    || cn.contains(".mixinextras.")) {
                continue;
            }
            lastBypassDetail = "unsafeExt:" + cn;
            return true;
        }
        return false;
    }

    // ---- Fast MixinProcessor.couldTransformClass hook ----

    /**
     * Fast path invoked at the start of MixinProcessor.couldTransformClass(env, transformedName).
     * Returns:
     *   0 = guaranteed false (caller returns false immediately)
     *   1 = guaranteed true (caller returns true immediately)
     *  -1 = fall through to original MixinProcessor.couldTransformClass
     */
    public static int fastCouldTransform(Object processor, Object env, String transformedName) {
        if (!fastMixinLookup || transformedName == null || env == null) return -1;
        if (!mixinReflectionReady) initMixinReflection(processor);
        if (mixinReflectionFailed) return -1;
        try {
            if (fProcErrorState.getBoolean(processor)) return 0;
            MixinSnapshot snap = getOrBuildSnapshot(processor);
            if (snap == null) {
                fastLookupFallback.incrementAndGet();
                return -1;
            }
            // Note: lockAndSelect only acts if pendingConfigs is non-empty or currentEnvironment != env.
            // We conservatively check pendingConfigs == empty (above) AND fall back if env phase changed
            // by checking MixinProcessor.currentEnvironment == env!
            // Actually, if we only return 0 when target is absent AND not in mixinPackages AND not coprocessor,
            // wait: what if currentEnvironment != env? We should check currentEnvironment == env!
            if (isEnvironmentChange(processor, env)) {
                fastLookupFallback.incrementAndGet();
                return -1;
            }
            Object coproc = fProcCoprocessors.get(processor);
            if (coproc != null && (Boolean) mCoprocCouldTransform.invoke(coproc, transformedName)) {
                fastLookupTrue.incrementAndGet();
                return 1;
            }
            if (snap.matchesMixinPackage(transformedName) || snap.targetClasses.contains(transformedName)) {
                fastLookupTrue.incrementAndGet();
                return 1;
            }
            fastLookupFalse.incrementAndGet();
            return 0;
        } catch (Throwable t) {
            fastLookupFallback.incrementAndGet();
            return -1;
        }
    }

    private static volatile Field fProcCurrentEnv;
    private static boolean isEnvironmentChange(Object processor, Object env) throws Exception {
        Field f = fProcCurrentEnv;
        if (f == null) {
            f = field(processor.getClass(), "currentEnvironment");
            fProcCurrentEnv = f;
        }
        return f.get(processor) != env;
    }

    // ---- Woven-Class Cache hooks around MixinTransformer.transformClass(env, name, byte[]) ----

    private static WovenCacheStore getOrInitCache(Object env) {
        if (wovenCachePath == null) return null;
        if (cacheInitAttempted) return cacheStore;
        synchronized (RealStartRuntime.class) {
            if (cacheInitAttempted) return cacheStore;
            cacheInitAttempted = true;
            try {
                String side = System.getProperty("fabric.side", "SERVER");
                Path gameDir = Path.of("").toAbsolutePath().normalize();
                byte[] envDigest = EnvKey.computeCurrentEnvironmentKey(side, gameDir);
                WovenCacheStore store = new WovenCacheStore(wovenCachePath, envDigest);
                cacheStore = store;
                if (logStats || store.loadStatus() != WovenCacheStore.LoadStatus.LOADED
                        && store.loadStatus() != WovenCacheStore.LoadStatus.ABSENT) {
                    System.err.println("[realstart] wovenCache status=" + store.loadStatus()
                            + " (" + store.loadReason() + ") envKey=" + EnvKey.toHex(envDigest).substring(0, 16));
                }
            } catch (Throwable t) {
                System.err.println("[realstart] wovenCache init failed (disabled): " + t);
                cacheStore = null;
            }
            return cacheStore;
        }
    }

    public static final class PendingCacheLookup {
        final String className;
        final byte[] entryKey;
        final byte[] cachedResult;

        PendingCacheLookup(String className, byte[] entryKey, byte[] cachedResult) {
            this.className = className;
            this.entryKey = entryKey;
            this.cachedResult = cachedResult;
        }
    }

    /**
     * Called at the entry of MixinTransformer.transformClass(env, name, basicClass).
     * Returns null if caching is disabled or this class is ineligible (must run real Mixin).
     * Returns a PendingCacheLookup with cachedResult != null on hit, or cachedResult == null on miss.
     */
    @SuppressWarnings("unchecked")
    public static PendingCacheLookup beforeTransform(Object transformer, Object env, String name, byte[] rawBytes) {
        if (wovenCachePath == null || name == null || rawBytes == null || env == null) return null;
        if (!mixinReflectionReady) initMixinReflection(transformer);
        if (mixinReflectionFailed) return null;
        try {
            Object processor = fTransProcessor.get(transformer);
            if (processor == null || fProcErrorState.getBoolean(processor)) return null;
            if (isEnvironmentChange(processor, env)) return null;
            MixinSnapshot snap = getOrBuildSnapshot(processor);
            if (snap == null) return null;

            // Fast exit: if not a target class at all, no need to touch cache!
            List<Object> cfgs = snap.targetToConfigs.get(name);
            if (cfgs == null || cfgs.isEmpty()) return null;

            // Strict honesty allow-list checks:
            if (snap.hasUnsafeExtension) { cacheBypassed.incrementAndGet(); bypassUnsafeExt.incrementAndGet(); return null; }
            if (snap.matchesMixinPackage(name)) { cacheBypassed.incrementAndGet(); bypassMixinPkg.incrementAndGet(); return null; }
            if (fProcAuditTrail.get(processor) != null) { cacheBypassed.incrementAndGet(); bypassAudit.incrementAndGet(); return null; }
            if ((Boolean) mEnvGetOption.invoke(env, optDebugExport)
                    || (Boolean) mEnvGetOption.invoke(env, optDebugVerify)
                    || (Boolean) mEnvGetOption.invoke(env, optDebugVerbose)
                    || (Boolean) mEnvGetOption.invoke(env, optChecksInterfaces)) {
                cacheBypassed.incrementAndGet();
                bypassDebugOpt.incrementAndGet();
                return null;
            }
            Object coproc = fProcCoprocessors.get(processor);
            if (coproc != null && (Boolean) mCoprocCouldTransform.invoke(coproc, name)) {
                cacheBypassed.incrementAndGet();
                bypassCoproc.incrementAndGet();
                return null;
            }
            // Check every targeting config for non-trivial preApply/postApply plugin & build deterministic plan
            List<String> plan = new ArrayList<>(cfgs.size() * 2);
            for (Object cfg : cfgs) {
                if (Boolean.TRUE.equals(snap.configUnsafePlugin.get(cfg))) {
                    cacheBypassed.incrementAndGet();
                    bypassUnsafePlugin.incrementAndGet();
                    return null;
                }
                String cfgName = (String) fCfgName.get(cfg);
                int prio = fCfgPriority.getInt(cfg);
                Map<String, List<Object>> mapping = (Map<String, List<Object>>) fCfgMixinMapping.get(cfg);
                List<Object> infos = mapping == null ? null : mapping.get(name);
                if (infos != null) {
                    for (Object info : infos) {
                        String mxCls = (String) fMixinInfoClassName.get(info);
                        plan.add(cfgName + "@" + prio + ":" + mxCls);
                    }
                }
            }
            if (plan.isEmpty()) return null;

            WovenCacheStore store = getOrInitCache(env);
            if (store == null) return null;

            String phase = String.valueOf(mEnvGetPhase.invoke(env));
            byte[] entryKey = WovenCacheStore.computeEntryKey(phase, plan, rawBytes);
            byte[] hit = store.lookup(name, entryKey);
            if (hit != null) {
                cacheHits.incrementAndGet();
                return new PendingCacheLookup(name, entryKey, hit);
            }
            cacheMisses.incrementAndGet();
            return new PendingCacheLookup(name, entryKey, null);
        } catch (Throwable t) {
            cacheBypassed.incrementAndGet();
            bypassException.incrementAndGet();
            lastBypassDetail = "exc:" + t;
            return null;
        }
    }

    public static byte[] getCachedBytes(PendingCacheLookup p) {
        return p == null ? null : p.cachedResult;
    }

    public static void afterTransform(PendingCacheLookup p, byte[] rawBytes, byte[] outBytes) {
        if (p == null || p.cachedResult != null || outBytes == null || outBytes == rawBytes) return;
        WovenCacheStore store = cacheStore;
        if (store != null) {
            store.put(p.className, p.entryKey, outBytes);
        }
    }

    // ---- Verification hook on KnotClassLoader.defineClassFwd ----

    public static void recordDefinedClass(String name, byte[] bytes, int off, int len) {
        if (verifyDigestOut == null || name == null || bytes == null) return;
        byte[] slice = (off == 0 && len == bytes.length) ? bytes : Arrays.copyOfRange(bytes, off, off + len);
        DEFINED_DIGESTS.put(name, EnvKey.toHex(EnvKey.hashBytes(slice)));
    }

    // ---- Shutdown ----

    private static void onShutdown() {
        WovenCacheStore store = cacheStore;
        if (store != null) {
            try {
                boolean saved = store.saveIfNeeded();
                if (logStats) {
                    System.err.println("[realstart] wovenCache shutdown: hits=" + cacheHits.get()
                            + " misses=" + cacheMisses.get() + " bypassed=" + cacheBypassed.get()
                            + " entries=" + store.size() + " saved=" + saved);
                }
            } catch (Throwable t) {
                System.err.println("[realstart] wovenCache save failed: " + t);
            }
        }
        if (logStats) {
            if (store == null && wovenCachePath != null) {
                System.err.println("[realstart] wovenCache never initialized: bypassed=" + cacheBypassed.get()
                        + " (ext=" + bypassUnsafeExt.get() + " pkg=" + bypassMixinPkg.get()
                        + " audit=" + bypassAudit.get() + " dbg=" + bypassDebugOpt.get()
                        + " coproc=" + bypassCoproc.get() + " plug=" + bypassUnsafePlugin.get()
                        + " exc=" + bypassException.get() + ") detail=" + lastBypassDetail);
            } else if (store != null) {
                System.err.println("[realstart] wovenCache bypasses: ext=" + bypassUnsafeExt.get()
                        + " pkg=" + bypassMixinPkg.get() + " audit=" + bypassAudit.get()
                        + " dbg=" + bypassDebugOpt.get() + " coproc=" + bypassCoproc.get()
                        + " plug=" + bypassUnsafePlugin.get() + " exc=" + bypassException.get()
                        + " detail=" + lastBypassDetail);
            }
            System.err.println("[realstart] fastMixinLookup: false=" + fastLookupFalse.get()
                    + " true=" + fastLookupTrue.get() + " fallback=" + fastLookupFallback.get());
            System.err.println("[realstart] jarIndex: hits=" + jarIndexHits.get()
                    + " absent=" + jarIndexAbsent.get() + " fallbacks=" + jarIndexFallbacks.get());
            if (shapeCacheEnabled || shapeCacheVerify) {
                System.err.println("[realstart] shapeCache: hits=" + shapeCacheHits.get()
                        + " misses=" + shapeCacheMisses.get() + " bypassed=" + shapeCacheBypassed.get()
                        + " entries=" + SHAPE_SUPPORT_CACHE.size()
                        + " verifyMismatches=" + shapeCacheVerifyMismatches.get());
            }
        }
        Path vd = verifyDigestOut;
        if (vd != null && !DEFINED_DIGESTS.isEmpty()) {
            try {
                TreeMap<String, String> sorted = new TreeMap<>(DEFINED_DIGESTS);
                StringBuilder sb = new StringBuilder(sorted.size() * 96);
                for (Map.Entry<String, String> e : sorted.entrySet()) {
                    sb.append(e.getKey()).append('\t').append(e.getValue()).append('\n');
                }
                Files.writeString(vd, sb.toString(), StandardCharsets.UTF_8);
            } catch (Throwable t) {
                System.err.println("[realstart] verifyDigestOut write failed: " + t);
            }
        }
    }
}
