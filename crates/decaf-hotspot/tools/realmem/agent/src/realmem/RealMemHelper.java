package realmem;

import java.io.IOException;
import java.lang.instrument.Instrumentation;
import java.lang.reflect.*;
import java.net.URLClassLoader;
import java.nio.file.FileSystem;
import java.nio.file.spi.FileSystemProvider;
import java.util.*;
import java.util.concurrent.locks.ReadWriteLock;
import java.util.jar.JarFile;

/**
 * Safe post-startup memory release helper for the real-startup prototype.
 * Every release targets JDK, Fabric Loader, Sponge Mixin, or MC 26.3 game structures only
 * (zero mod-specific or pack-specific names), and preserves all mod-visible behaviour.
 */
public final class RealMemHelper {
    public record Stats(String name, long count, String detail) {}

    // Cached reflection handles for jdk.nio.zipfs.ZipFileSystem lazy reload.
    private static volatile boolean zipFsInitDone;
    private static Field zfsIsOpen;
    private static Field zfsReadOnly;
    private static Field zfsHasUpdate;
    private static Field zfsStreams;
    private static Field zfsRwLock;
    private static Field zfsInodes;
    private static Field zfsCen;
    private static Field zfsEnd;
    private static Method zfsInitCen;

    private static void ensureZipFsHandles(Class<?> zfsClass) {
        if (zipFsInitDone) return;
        synchronized (RealMemHelper.class) {
            if (zipFsInitDone) return;
            try {
                zfsIsOpen = zfsClass.getDeclaredField("isOpen");
                zfsIsOpen.setAccessible(true);
                zfsReadOnly = zfsClass.getDeclaredField("readOnly");
                zfsReadOnly.setAccessible(true);
                zfsHasUpdate = zfsClass.getDeclaredField("hasUpdate");
                zfsHasUpdate.setAccessible(true);
                zfsStreams = zfsClass.getDeclaredField("streams");
                zfsStreams.setAccessible(true);
                zfsRwLock = zfsClass.getDeclaredField("rwlock");
                zfsRwLock.setAccessible(true);
                zfsInodes = zfsClass.getDeclaredField("inodes");
                zfsInodes.setAccessible(true);
                zfsCen = zfsClass.getDeclaredField("cen");
                zfsCen.setAccessible(true);
                zfsEnd = zfsClass.getDeclaredField("end");
                zfsEnd.setAccessible(true);
                zfsInitCen = zfsClass.getDeclaredMethod("initCEN");
                zfsInitCen.setAccessible(true);
                zipFsInitDone = true;
            } catch (ReflectiveOperationException e) {
                throw new RuntimeException("Failed to initialize ZipFileSystem handles", e);
            }
        }
    }

    /**
     * Called from injected hook in jdk.nio.zipfs.ZipFileSystem.beginRead() / iteratorOf().
     * Fast path: single field read when already populated.
     * Slow path: upgrades to writeLock (if needed) and calls initCEN() to transparently restore cen + inodes.
     */
    public static void ensureZipFsLoaded(Object zfs, boolean holdingWriteLock) {
        ensureZipFsHandles(zfs.getClass());
        try {
            if (zfsInodes.get(zfs) != null || !zfsIsOpen.getBoolean(zfs)) {
                return;
            }
            ReadWriteLock lock = (ReadWriteLock) zfsRwLock.get(zfs);
            if (holdingWriteLock) {
                if (zfsInodes.get(zfs) == null && zfsIsOpen.getBoolean(zfs)) {
                    byte[] cen = (byte[]) zfsInitCen.invoke(zfs);
                    zfsCen.set(zfs, cen);
                }
            } else {
                lock.readLock().unlock();
                lock.writeLock().lock();
                try {
                    if (zfsInodes.get(zfs) == null && zfsIsOpen.getBoolean(zfs)) {
                        byte[] cen = (byte[]) zfsInitCen.invoke(zfs);
                        zfsCen.set(zfs, cen);
                    }
                } finally {
                    lock.readLock().lock();
                    lock.writeLock().unlock();
                }
            }
        } catch (Throwable t) {
            throw new RuntimeException("Failed to reload evicted ZipFileSystem", t);
        }
    }

    /** R1: Release net.minecraft.util.MemoryReserve's static 10 MiB crash reserve without running 3 GCs. */
    public static Stats releaseMemoryReserve(ClassLoader knotCl) throws Exception {
        Class<?> cls = Class.forName("net.minecraft.util.MemoryReserve", false, knotCl);
        Field f = cls.getDeclaredField("reserve");
        f.setAccessible(true);
        byte[] arr = (byte[]) f.get(null);
        int len = arr == null ? 0 : arr.length;
        f.set(null, null);
        return new Stats("memreserve", len, "released_bytes=" + len);
    }

    /**
     * R2: Close idle JarFiles held by KnotClassLoader's DynamicURLClassLoader (URLClassPath$JarLoader)
     * and clear JarFileFactory caches. Leaves JarLoader.closed=false and sets jar=null so
     * URLClassPath$JarLoader.ensureOpen() transparently reopens any jar needed by a late class load.
     */
    public static Stats closeIdleJarLoaders(ClassLoader knotCl) throws Exception {
        Field urlLoaderField = knotCl.getClass().getDeclaredField("urlLoader");
        urlLoaderField.setAccessible(true);
        URLClassLoader urlLoader = (URLClassLoader) urlLoaderField.get(knotCl);

        Field ucpField = URLClassLoader.class.getDeclaredField("ucp");
        ucpField.setAccessible(true);
        Object ucp = ucpField.get(urlLoader);

        Field loadersField = ucp.getClass().getDeclaredField("loaders");
        loadersField.setAccessible(true);
        List<?> loaders = (List<?>) loadersField.get(ucp);

        Class<?> jffClass = Class.forName("sun.net.www.protocol.jar.JarFileFactory");
        Method jffGet = jffClass.getMethod("getInstance");
        jffGet.setAccessible(true);
        Object jff = jffGet.invoke(null);
        Method jffClose = jffClass.getMethod("close", JarFile.class);
        jffClose.setAccessible(true);

        int closed = 0;
        int skipped = 0;
        synchronized (ucp) {
            for (Object loader : loaders) {
                if (!loader.getClass().getName().endsWith("$JarLoader")) {
                    skipped++;
                    continue;
                }
                Field jarField = loader.getClass().getDeclaredField("jar");
                jarField.setAccessible(true);
                Field closedField = loader.getClass().getDeclaredField("closed");
                closedField.setAccessible(true);
                if (closedField.getBoolean(loader)) {
                    skipped++;
                    continue;
                }
                JarFile jf = (JarFile) jarField.get(loader);
                if (jf != null) {
                    jffClose.invoke(jff, jf);
                    jarField.set(loader, null);
                    try {
                        jf.close();
                    } catch (IOException ignored) {
                    }
                    closed++;
                }
            }
        }
        // Also clear JarFileFactory's URL cache maps without closing unowned JarFiles:
        // any JarFile no mod retains becomes GC-collectable (Cleaner closes ZipFile$Source),
        // while any JarFile a mod cached remains open and valid.
        int jffCleared = 0;
        synchronized (jff) {
            Field fcField = jffClass.getDeclaredField("fileCache");
            fcField.setAccessible(true);
            Field ucField = jffClass.getDeclaredField("urlCache");
            ucField.setAccessible(true);
            Map<?, ?> fc = (Map<?, ?>) fcField.get(null);
            Map<?, ?> uc = (Map<?, ?>) ucField.get(null);
            jffCleared = fc.size();
            fc.clear();
            uc.clear();
        }
        return new Stats("jarclose", closed + jffCleared,
            "closed=" + closed + " skipped=" + skipped + " jff_evicted=" + jffCleared);
    }

    /**
     * R3: Evict cen + inodes + end from all idle read-only jdk.nio.zipfs.ZipFileSystem instances.
     * Requires RealMemAgent's ZipFileSystem bytecode hook so beginRead()/iteratorOf() transparently
     * calls initCEN() on any subsequent access (even via pre-existing cached ZipPath references).
     */
    public static Stats evictIdleZipFileSystems() throws Exception {
        if (!Hook.zipFsHookInstalled) {
            throw new IllegalStateException("ZipFileSystem lazy-reload hook not installed; refusing eviction");
        }
        int evicted = 0;
        int skipped = 0;
        long cenBytes = 0;
        for (FileSystemProvider provider : FileSystemProvider.installedProviders()) {
            if (!"jar".equals(provider.getScheme())) continue;
            if (!"jdk.nio.zipfs.ZipFileSystemProvider".equals(provider.getClass().getName())) continue;
            Field fsMapField = provider.getClass().getDeclaredField("filesystems");
            fsMapField.setAccessible(true);
            Map<?, ?> fsMap = (Map<?, ?>) fsMapField.get(provider);
            List<Object> snapshot;
            synchronized (fsMap) {
                snapshot = new ArrayList<>(fsMap.values());
            }
            for (Object zfs : snapshot) {
                if (!"jdk.nio.zipfs.ZipFileSystem".equals(zfs.getClass().getName())) continue;
                ensureZipFsHandles(zfs.getClass());
                ReadWriteLock lock = (ReadWriteLock) zfsRwLock.get(zfs);
                lock.writeLock().lock();
                try {
                    boolean open = zfsIsOpen.getBoolean(zfs);
                    boolean ro = zfsReadOnly.getBoolean(zfs);
                    boolean upd = zfsHasUpdate.getBoolean(zfs);
                    Collection<?> streams = (Collection<?>) zfsStreams.get(zfs);
                    if (!open || !ro || upd || (streams != null && !streams.isEmpty())) {
                        skipped++;
                        continue;
                    }
                    byte[] cen = (byte[]) zfsCen.get(zfs);
                    if (cen != null) cenBytes += cen.length;
                    zfsInodes.set(zfs, null);
                    zfsCen.set(zfs, null);
                    zfsEnd.set(zfs, null);
                    evicted++;
                } finally {
                    lock.writeLock().unlock();
                }
            }
        }
        return new Stats("zipfs", evicted, "evicted=" + evicted + " skipped=" + skipped + " cen_mib=" + String.format(Locale.ROOT, "%.2f", cenBytes / 1048576.0));
    }

    /**
     * R4: Release ASM ClassNodes on MixinInfo$State for Mixins whose ALL target classes are already loaded,
     * and evict unmutated non-mixin metadata entries from ClassInfo.cache (rebuilt transparently by ClassInfo.forName).
     */
    public static Stats releaseCompletedMixinState(ClassLoader knotCl) throws Exception {
        Field df = knotCl.getClass().getDeclaredField("delegate");
        df.setAccessible(true);
        Object delegate = df.get(knotCl);
        Method isLoaded = delegate.getClass().getDeclaredMethod("isClassLoaded", String.class);
        isLoaded.setAccessible(true);

        Field mtf = delegate.getClass().getDeclaredField("mixinTransformer");
        mtf.setAccessible(true);
        Object processor = findMixinProcessor(mtf.get(delegate));
        Field cf = processor.getClass().getDeclaredField("configs");
        cf.setAccessible(true);
        List<?> configs = (List<?>) cf.get(processor);

        int clearedMixins = 0;
        int keptMixins = 0;
        Set<String> unloadedTargetInternal = new HashSet<>();

        for (Object cfg : configs) {
            Field mf = cfg.getClass().getDeclaredField("mixins");
            mf.setAccessible(true);
            List<?> mixins = (List<?>) mf.get(cfg);
            if (mixins == null) continue;
            for (Object mi : mixins) {
                Field tnf = mi.getClass().getDeclaredField("targetClassNames");
                tnf.setAccessible(true);
                @SuppressWarnings("unchecked")
                List<String> targets = (List<String>) tnf.get(mi);
                boolean allLoaded = targets != null && !targets.isEmpty();
                if (targets != null) {
                    for (String t : targets) {
                        String dot = t.replace('/', '.');
                        if (!(Boolean) isLoaded.invoke(delegate, dot)) {
                            allLoaded = false;
                            unloadedTargetInternal.add(t.replace('.', '/'));
                        }
                    }
                }
                if (allLoaded) {
                    Field sf = mi.getClass().getDeclaredField("state");
                    sf.setAccessible(true);
                    Object state = sf.get(mi);
                    if (state != null) {
                        Field cnf = state.getClass().getDeclaredField("classNode");
                        cnf.setAccessible(true);
                        if (cnf.get(state) != null) {
                            cnf.set(state, null);
                            clearedMixins++;
                        }
                        Field vnf = state.getClass().getDeclaredField("validationClassNode");
                        vnf.setAccessible(true);
                        vnf.set(state, null);
                    }
                } else {
                    keptMixins++;
                }
            }
        }

        // Evict pure-metadata (unmutated, non-mixin) entries from ClassInfo.cache.
        Class<?> ciClass = Class.forName("org.spongepowered.asm.mixin.transformer.ClassInfo", false, processor.getClass().getClassLoader());
        Field cacheField = ciClass.getDeclaredField("cache");
        cacheField.setAccessible(true);
        @SuppressWarnings("unchecked")
        Map<String, Object> cache = (Map<String, Object>) cacheField.get(null);

        Field fIsMixin = ciClass.getDeclaredField("isMixin");
        fIsMixin.setAccessible(true);
        Field fApplied = ciClass.getDeclaredField("appliedMixins");
        fApplied.setAccessible(true);
        Field fMixins = ciClass.getDeclaredField("mixins");
        fMixins.setAccessible(true);
        Field fCorr = ciClass.getDeclaredField("correspondingTypes");
        fCorr.setAccessible(true);
        Field fName = ciClass.getDeclaredField("name");
        fName.setAccessible(true);

        int ciTotal = cache.size();
        int ciEvicted = 0;
        Iterator<Map.Entry<String, Object>> it = cache.entrySet().iterator();
        while (it.hasNext()) {
            Map.Entry<String, Object> e = it.next();
            Object ci = e.getValue();
            if (ci == null) continue;
            String name = (String) fName.get(ci);
            if ("java/lang/Object".equals(name)) continue;
            if (fIsMixin.getBoolean(ci)) continue;
            Collection<?> applied = (Collection<?>) fApplied.get(ci);
            if (applied != null && !applied.isEmpty()) continue;
            Collection<?> mixins = (Collection<?>) fMixins.get(ci);
            if (mixins != null && !mixins.isEmpty()) continue;
            Map<?, ?> corr = (Map<?, ?>) fCorr.get(ci);
            if (corr != null && !corr.isEmpty()) continue;
            if (unloadedTargetInternal.contains(name)) continue;
            it.remove();
            ciEvicted++;
        }

        return new Stats("mixin", clearedMixins + ciEvicted,
            "cleared_mixin_nodes=" + clearedMixins + " kept_mixins=" + keptMixins
                + " classinfo_evicted=" + ciEvicted + "/" + ciTotal);
    }

    /**
     * R5: Identity-preserving deduplication of BlockStateBase$Cache and BlockStateBase.occlusionShapesByFace.
     * - Refuses Cache dedup if Cache has any unexpected non-static fields (e.g. from a Mixin).
     * - Matches VoxelShape references strictly by == identity so getCollisionShape() and
     *   getFaceOcclusionShape() return the exact same VoxelShape instance as before.
     */
    public static Stats deduplicateBlockStateCaches(ClassLoader knotCl) throws Exception {
        Class<?> bsbClass = Class.forName("net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase", false, knotCl);
        Class<?> cacheClass = Class.forName("net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase$Cache", false, knotCl);
        Class<?> registriesClass = Class.forName("net.minecraft.core.registries.BuiltInRegistries", false, knotCl);
        Class<?> blockClass = Class.forName("net.minecraft.world.level.block.Block", false, knotCl);

        // Verify Cache has ONLY the 4 known immutable fields.
        Set<String> expectedCacheFields = Set.of("collisionShape", "largeCollisionShape", "faceSturdy", "isCollisionShapeFullBlock");
        Set<String> actualCacheFields = new HashSet<>();
        for (Field f : cacheClass.getDeclaredFields()) {
            if (!Modifier.isStatic(f.getModifiers())) {
                actualCacheFields.add(f.getName());
            }
        }
        boolean canDedupCache = actualCacheFields.equals(expectedCacheFields);

        Field fCache = bsbClass.getDeclaredField("cache");
        fCache.setAccessible(true);
        Field fOcc = bsbClass.getDeclaredField("occlusionShapesByFace");
        fOcc.setAccessible(true);

        Field fcShape = cacheClass.getDeclaredField("collisionShape");
        fcShape.setAccessible(true);
        Field fcLarge = cacheClass.getDeclaredField("largeCollisionShape");
        fcLarge.setAccessible(true);
        Field fcSturdy = cacheClass.getDeclaredField("faceSturdy");
        fcSturdy.setAccessible(true);
        Field fcFull = cacheClass.getDeclaredField("isCollisionShapeFullBlock");
        fcFull.setAccessible(true);

        Method getStateDef = blockClass.getMethod("getStateDefinition");
        Object blockReg = registriesClass.getField("BLOCK").get(null);

        record CacheKey(Object shape, boolean large, boolean full, int sturdyBits) {
            @Override
            public boolean equals(Object o) {
                if (this == o) return true;
                if (!(o instanceof CacheKey other)) return false;
                return this.shape == other.shape && this.large == other.large
                    && this.full == other.full && this.sturdyBits == other.sturdyBits;
            }
            @Override
            public int hashCode() {
                int h = System.identityHashCode(shape);
                h = 31 * h + (large ? 1 : 0);
                h = 31 * h + (full ? 1 : 0);
                h = 31 * h + sturdyBits;
                return h;
            }
        }

        final class ShapeArrKey {
            final Object[] arr;
            final int hash;
            ShapeArrKey(Object[] arr) {
                this.arr = arr;
                int h = 1;
                for (Object x : arr) h = 31 * h + System.identityHashCode(x);
                this.hash = h;
            }
            @Override
            public boolean equals(Object o) {
                if (this == o) return true;
                if (!(o instanceof ShapeArrKey other)) return false;
                if (this.arr.length != other.arr.length) return false;
                for (int i = 0; i < arr.length; i++) {
                    if (this.arr[i] != other.arr[i]) return false;
                }
                return true;
            }
            @Override
            public int hashCode() { return hash; }
        }

        Map<CacheKey, Object> cachePool = new HashMap<>(4096);
        Map<ShapeArrKey, Object[]> occPool = new HashMap<>(4096);

        int statesSeen = 0;
        int cachesReplaced = 0;
        int occReplaced = 0;

        for (Object block : (Iterable<?>) blockReg) {
            Object stateDef = getStateDef.invoke(block);
            Method getStates = stateDef.getClass().getMethod("getPossibleStates");
            List<?> states = (List<?>) getStates.invoke(stateDef);
            for (Object st : states) {
                statesSeen++;
                if (canDedupCache) {
                    Object c = fCache.get(st);
                    if (c != null) {
                        boolean[] fs = (boolean[]) fcSturdy.get(c);
                        int bits = 0;
                        if (fs != null && fs.length <= 24) {
                            for (int i = 0; i < fs.length; i++) {
                                if (fs[i]) bits |= (1 << i);
                            }
                            bits |= (fs.length << 24);
                            CacheKey key = new CacheKey(fcShape.get(c), fcLarge.getBoolean(c), fcFull.getBoolean(c), bits);
                            Object canonical = cachePool.putIfAbsent(key, c);
                            if (canonical != null && canonical != c) {
                                fCache.set(st, canonical);
                                cachesReplaced++;
                            }
                        }
                    }
                }
                Object[] occ = (Object[]) fOcc.get(st);
                if (occ != null) {
                    ShapeArrKey key = new ShapeArrKey(occ);
                    Object[] canonical = occPool.putIfAbsent(key, occ);
                    if (canonical != null && canonical != occ) {
                        fOcc.set(st, canonical);
                        occReplaced++;
                    }
                }
            }
        }
        return new Stats("blockcache", cachesReplaced + occReplaced,
            "states=" + statesSeen + " cache_dedup=" + cachesReplaced + " (unique=" + cachePool.size() + ", allowed=" + canDedupCache + ")"
                + " occ_dedup=" + occReplaced + " (unique=" + occPool.size() + ")");
    }

    /** R6: Drop already-loaded patched class byte[] entries from GameTransformer.patchedClasses. */
    public static Stats releaseLoadedGamePatches(ClassLoader knotCl) throws Exception {
        Field df = knotCl.getClass().getDeclaredField("delegate");
        df.setAccessible(true);
        Object delegate = df.get(knotCl);
        Method isLoaded = delegate.getClass().getDeclaredMethod("isClassLoaded", String.class);
        isLoaded.setAccessible(true);

        Field pf = delegate.getClass().getDeclaredField("provider");
        pf.setAccessible(true);
        Object provider = pf.get(delegate);
        Field tf = provider.getClass().getDeclaredField("transformer");
        tf.setAccessible(true);
        Object gameTransformer = tf.get(provider);
        Field pcf = gameTransformer.getClass().getDeclaredField("patchedClasses");
        pcf.setAccessible(true);
        @SuppressWarnings("unchecked")
        Map<String, byte[]> patched = (Map<String, byte[]>) pcf.get(gameTransformer);
        int removed = 0;
        long bytes = 0;
        if (patched != null) {
            Iterator<Map.Entry<String, byte[]>> it = patched.entrySet().iterator();
            while (it.hasNext()) {
                Map.Entry<String, byte[]> e = it.next();
                if ((Boolean) isLoaded.invoke(delegate, e.getKey())) {
                    if (e.getValue() != null) bytes += e.getValue().length;
                    it.remove();
                    removed++;
                }
            }
        }
        return new Stats("loader-misc", removed, "game_patches_removed=" + removed + " bytes=" + bytes);
    }

    /**
     * Trigger one full GC (which shrinks the heap under -XX:-ShrinkHeapInSteps and
     * MinHeapFreeRatio/MaxHeapFreeRatio) followed by HotSpot's System.trim_native_heap
     * diagnostic command (glibc malloc_trim(0)) via JMX.
     */
    public static String gcAndTrimNativeHeap() {
        System.gc();
        try { Thread.sleep(50L); } catch (InterruptedException ie) { Thread.currentThread().interrupt(); }
        System.gc();
        try {
            var mbs = java.lang.management.ManagementFactory.getPlatformMBeanServer();
            var name = new javax.management.ObjectName("com.sun.management:type=DiagnosticCommand");
            Object res = mbs.invoke(name, "systemTrimNativeHeap",
                new Object[]{new String[0]}, new String[]{"[Ljava.lang.String;"});
            return res == null ? "ok" : res.toString().trim();
        } catch (Throwable t) {
            return "trim-unavailable: " + t.getClass().getSimpleName() + ": " + t.getMessage();
        }
    }

    /**
     * Allocate ~10 MiB of short-lived arrays in small chunks to trigger 1-2 SerialGC Copy
     * young collections after a Full GC, cleaning Old Gen card-table entries (wild-pageout finding).
     */
    public static void cardCleanYoungGc() {
        byte[][] sink = new byte[160][];
        for (int i = 0; i < sink.length; i++) {
            sink[i] = new byte[65536];
            if ((i & 15) == 15) {
                Arrays.fill(sink, null);
            }
        }
        sink = null;
    }

    /** Apply all safe post-startup releases in one call, followed by GC + native trim. */
    public static List<Stats> releaseAllSafe(ClassLoader knotCl) throws Exception {
        List<Stats> out = new ArrayList<>();
        out.add(releaseMemoryReserve(knotCl));
        out.add(closeIdleJarLoaders(knotCl));
        if (Hook.zipFsHookInstalled) {
            out.add(evictIdleZipFileSystems());
        }
        out.add(releaseCompletedMixinState(knotCl));
        out.add(deduplicateBlockStateCaches(knotCl));
        out.add(releaseLoadedGamePatches(knotCl));
        String trim = gcAndTrimNativeHeap();
        out.add(new Stats("gc-trim", 1, trim.replace('\n', ' ')));
        return out;
    }

    static Object findMixinProcessor(Object root) {
        if (root == null) throw new IllegalStateException("mixinTransformer is null");
        Set<Object> visited = Collections.newSetFromMap(new IdentityHashMap<>());
        ArrayDeque<Object> queue = new ArrayDeque<>();
        queue.add(root);
        visited.add(root);
        // Also seed with MixinEnvironment.getCurrentEnvironment().getActiveTransformer() if reachable.
        try {
            Class<?> envCls = Class.forName("org.spongepowered.asm.mixin.MixinEnvironment", false, root.getClass().getClassLoader());
            Object env = envCls.getMethod("getCurrentEnvironment").invoke(null);
            Object active = envCls.getMethod("getActiveTransformer").invoke(env);
            if (active != null && visited.add(active)) queue.add(active);
        } catch (Throwable ignored) {
        }
        int steps = 0;
        while (!queue.isEmpty() && steps++ < 128) {
            Object cur = queue.poll();
            Class<?> cls = cur.getClass();
            if ("org.spongepowered.asm.mixin.transformer.MixinProcessor".equals(cls.getName())) {
                return cur;
            }
            for (Class<?> c = cls; c != null && c != Object.class; c = c.getSuperclass()) {
                for (Field f : c.getDeclaredFields()) {
                    if (f.getType().isPrimitive() || f.getType().isArray() || f.getType() == String.class) continue;
                    String fn = f.getName();
                    String tn = f.getType().getName();
                    boolean interesting = fn.equals("processor") || fn.equals("transformer") || fn.equals("delegate")
                        || fn.equals("parent") || fn.equals("wrapped")
                        || tn.contains("Mixin") || tn.contains("Transformer") || tn.contains("Processor");
                    if (!interesting) continue;
                    try {
                        f.setAccessible(true);
                        Object v = Modifier.isStatic(f.getModifiers()) ? f.get(null) : f.get(cur);
                        if (v != null && visited.add(v)) queue.add(v);
                    } catch (Throwable ignored) {
                    }
                }
            }
        }
        throw new IllegalStateException("MixinProcessor not found starting from " + root.getClass().getName());
    }

    public static ClassLoader findKnotClassLoader(Instrumentation inst) {
        for (Class<?> c : inst.getAllLoadedClasses()) {
            if ("net.minecraft.server.Main".equals(c.getName())) {
                return c.getClassLoader();
            }
        }
        throw new IllegalStateException("KnotClassLoader not found via net.minecraft.server.Main");
    }
}
