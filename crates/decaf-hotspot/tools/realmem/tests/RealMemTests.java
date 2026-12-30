package realmem.tests;

import realmem.RealMemHelper;

import java.io.*;
import java.lang.reflect.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import java.util.jar.*;
import java.util.zip.*;

/**
 * Unit tests for RealMemHelper's safe memory-release primitives:
 *  - R1: MemoryReserve.reserve nulling
 *  - R2: URLClassPath$JarLoader close + transparent reopen on late read
 *  - R3: ZipFileSystem cen/inodes eviction + transparent initCEN reload on cached ZipPath (both beginRead & iteratorOf)
 *  - R5: BlockStateBase$Cache & occlusionShapesByFace identity-preserving dedup + refusal when Cache has extra fields
 *
 * Run via: bash crates/decaf-hotspot/tools/realmem/run-tests.sh
 */
public final class RealMemTests {
    public static void main(String[] args) throws Exception {
        testZipFsLazyEvictAndReload();
        testUrlClassLoaderJarReopen();
        testMemoryReserveRelease();
        testBlockCacheDedupIdentityAndNegativeGuard();
        testMixinStateAndClassInfoRelease();
        testGcAndTrimNativeHeap();
        System.out.println("ALL REALMEM UNIT TESTS PASSED (6/6)");
    }

    static void testZipFsLazyEvictAndReload() throws Exception {
        Path tmpZip = Files.createTempFile("realmem-test-", ".jar");
        try {
            byte[] payload1 = "hello-fabric-mod-json-12345".getBytes(StandardCharsets.UTF_8);
            byte[] payload2 = "nested-resource-bytes-67890".getBytes(StandardCharsets.UTF_8);
            try (ZipOutputStream zos = new ZipOutputStream(Files.newOutputStream(tmpZip))) {
                zos.putNextEntry(new ZipEntry("fabric.mod.json"));
                zos.write(payload1);
                zos.closeEntry();
                zos.putNextEntry(new ZipEntry("assets/demo/data.txt"));
                zos.write(payload2);
                zos.closeEntry();
            }

            URI uri = URI.create("jar:" + tmpZip.toUri());
            try (FileSystem fs = FileSystems.newFileSystem(uri, Map.of("accessMode", "readOnly"))) {
                Path cachedFile = fs.getPath("/fabric.mod.json");
                Path cachedNested = fs.getPath("/assets/demo/data.txt");
                Path cachedDir = fs.getPath("/assets/demo");

                if (!Arrays.equals(payload1, Files.readAllBytes(cachedFile))) {
                    throw new AssertionError("initial read mismatch");
                }

                RealMemHelper.Stats st = RealMemHelper.evictIdleZipFileSystems();
                if (st.count() < 1) {
                    throw new AssertionError("expected >=1 evicted ZipFS, got " + st);
                }

                Field fInodes = fs.getClass().getDeclaredField("inodes");
                fInodes.setAccessible(true);
                Field fCen = fs.getClass().getDeclaredField("cen");
                fCen.setAccessible(true);
                if (fInodes.get(fs) != null || fCen.get(fs) != null) {
                    throw new AssertionError("ZipFileSystem cen/inodes were not evicted!");
                }
                if (!fs.isOpen()) {
                    throw new AssertionError("ZipFileSystem must remain isOpen() == true");
                }

                // Exercise iteratorOf() (write-lock path) on cached directory ZipPath.
                List<String> entries = new ArrayList<>();
                try (DirectoryStream<Path> ds = Files.newDirectoryStream(cachedDir)) {
                    for (Path p : ds) entries.add(p.getFileName().toString());
                }
                if (!entries.equals(List.of("data.txt"))) {
                    throw new AssertionError("directory listing mismatch after reload: " + entries);
                }

                // Evict again, then exercise beginRead() path via exists/isDirectory/readAllBytes.
                RealMemHelper.evictIdleZipFileSystems();
                if (fInodes.get(fs) != null || fCen.get(fs) != null) {
                    throw new AssertionError("second eviction failed");
                }
                if (!Files.exists(cachedFile) || Files.isDirectory(cachedFile) || !Files.isDirectory(cachedDir)) {
                    throw new AssertionError("exists/isDirectory mismatch after reload");
                }
                byte[] after1 = Files.readAllBytes(cachedFile);
                byte[] after2 = Files.readAllBytes(cachedNested);
                if (!Arrays.equals(payload1, after1) || !Arrays.equals(payload2, after2)) {
                    throw new AssertionError("reloaded bytes mismatch");
                }
                if (cachedFile.getFileSystem() != fs || !fs.isOpen()) {
                    throw new AssertionError("FileSystem identity or open state changed");
                }
            }
            System.out.println("PASS: testZipFsLazyEvictAndReload");
        } finally {
            Files.deleteIfExists(tmpZip);
        }
    }

    static void testUrlClassLoaderJarReopen() throws Exception {
        Path tmpJar = Files.createTempFile("realmem-jar-", ".jar");
        try {
            byte[] resA = "resource-A-content".getBytes(StandardCharsets.UTF_8);
            byte[] resB = "resource-B-late-load-content".getBytes(StandardCharsets.UTF_8);
            try (JarOutputStream jos = new JarOutputStream(Files.newOutputStream(tmpJar))) {
                jos.putNextEntry(new JarEntry("a.txt"));
                jos.write(resA);
                jos.closeEntry();
                jos.putNextEntry(new JarEntry("b.txt"));
                jos.write(resB);
                jos.closeEntry();
            }

            class FakeKnotCl extends ClassLoader {
                final URLClassLoader urlLoader;
                FakeKnotCl(URLClassLoader u) { super(null); this.urlLoader = u; }
            }
            try (URLClassLoader ucl = new URLClassLoader(new URL[]{tmpJar.toUri().toURL()}, null)) {
                try (InputStream in = ucl.getResourceAsStream("a.txt")) {
                    if (!Arrays.equals(resA, in.readAllBytes())) {
                        throw new AssertionError("initial jar read mismatch");
                    }
                }
                FakeKnotCl fakeKnot = new FakeKnotCl(ucl);
                RealMemHelper.Stats st = RealMemHelper.closeIdleJarLoaders(fakeKnot);
                if (st.count() < 1) {
                    throw new AssertionError("expected >=1 closed jar, got " + st);
                }
                Field ucpField = URLClassLoader.class.getDeclaredField("ucp");
                ucpField.setAccessible(true);
                Object ucp = ucpField.get(ucl);
                Field loadersField = ucp.getClass().getDeclaredField("loaders");
                loadersField.setAccessible(true);
                List<?> loaders = (List<?>) loadersField.get(ucp);
                Object jarLoader = loaders.get(0);
                Field jarField = jarLoader.getClass().getDeclaredField("jar");
                jarField.setAccessible(true);
                if (jarField.get(jarLoader) != null) {
                    throw new AssertionError("jar field not cleared by closeIdleJarLoaders");
                }
                try (InputStream in = ucl.getResourceAsStream("b.txt")) {
                    if (in == null || !Arrays.equals(resB, in.readAllBytes())) {
                        throw new AssertionError("late jar read after close failed");
                    }
                }
            }
            System.out.println("PASS: testUrlClassLoaderJarReopen");
        } finally {
            Files.deleteIfExists(tmpJar);
        }
    }

    static void testMemoryReserveRelease() throws Exception {
        // Compile a tiny stand-in net.minecraft.util.MemoryReserve into an isolated temp classloader.
        Path dir = Files.createTempDirectory("realmem-mr-");
        try {
            Path src = dir.resolve("net/minecraft/util/MemoryReserve.java");
            Files.createDirectories(src.getParent());
            Files.writeString(src,
                "package net.minecraft.util;\n" +
                "public class MemoryReserve { private static byte[] reserve = new byte[4096]; }\n");
            compile(dir, src);
            try (URLClassLoader cl = new URLClassLoader(new URL[]{dir.toUri().toURL()}, null)) {
                Class<?> cls = Class.forName("net.minecraft.util.MemoryReserve", true, cl);
                RealMemHelper.Stats st = RealMemHelper.releaseMemoryReserve(cl);
                if (st.count() != 4096) throw new AssertionError("expected 4096 released, got " + st);
                Field f = cls.getDeclaredField("reserve");
                f.setAccessible(true);
                if (f.get(null) != null) throw new AssertionError("reserve not nulled");
            }
            System.out.println("PASS: testMemoryReserveRelease");
        } finally {
            deleteTree(dir);
        }
    }

    static void testBlockCacheDedupIdentityAndNegativeGuard() throws Exception {
        // Positive test: 4-field Cache dedup preserves VoxelShape == identity strictly.
        runBlockCacheCase(false);
        // Negative test: 5th unexpected Mixin field on Cache must disable Cache dedup (allowed=false).
        runBlockCacheCase(true);
        System.out.println("PASS: testBlockCacheDedupIdentityAndNegativeGuard");
    }

    static void runBlockCacheCase(boolean addExtraField) throws Exception {
        Path dir = Files.createTempDirectory("realmem-bc-");
        try {
            writeAndCompileBlockStandins(dir, addExtraField);
            try (URLClassLoader cl = new URLClassLoader(new URL[]{dir.toUri().toURL()}, null)) {
                Class<?> regCls = Class.forName("net.minecraft.core.registries.BuiltInRegistries", true, cl);
                Object blockReg = regCls.getField("BLOCK").get(null);
                // Capture pre-dedup shape references for every state.
                Class<?> bsbCls = Class.forName("net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase", true, cl);
                Field fCache = bsbCls.getDeclaredField("cache"); fCache.setAccessible(true);
                Field fOcc = bsbCls.getDeclaredField("occlusionShapesByFace"); fOcc.setAccessible(true);
                Class<?> cacheCls = Class.forName("net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase$Cache", true, cl);
                Field fcShape = cacheCls.getDeclaredField("collisionShape"); fcShape.setAccessible(true);

                List<Object> states = new ArrayList<>();
                List<Object> beforeShape = new ArrayList<>();
                List<Object[]> beforeOcc = new ArrayList<>();
                for (Object blk : (Iterable<?>) blockReg) {
                    Object sd = blk.getClass().getMethod("getStateDefinition").invoke(blk);
                    for (Object st : (List<?>) sd.getClass().getMethod("getPossibleStates").invoke(sd)) {
                        states.add(st);
                        beforeShape.add(fcShape.get(fCache.get(st)));
                        beforeOcc.add(((Object[]) fOcc.get(st)).clone());
                    }
                }

                RealMemHelper.Stats stats = RealMemHelper.deduplicateBlockStateCaches(cl);
                // Verify == identity of every VoxelShape is 100% preserved!
                for (int i = 0; i < states.size(); i++) {
                    Object st = states.get(i);
                    if (fcShape.get(fCache.get(st)) != beforeShape.get(i)) {
                        throw new AssertionError("collisionShape == identity changed at state " + i);
                    }
                    Object[] occNow = (Object[]) fOcc.get(st);
                    Object[] occPrev = beforeOcc.get(i);
                    for (int d = 0; d < occPrev.length; d++) {
                        if (occNow[d] != occPrev[d]) {
                            throw new AssertionError("occlusionShape == identity changed at state " + i + " dir " + d);
                        }
                    }
                }
                Object c0 = fCache.get(states.get(0));
                Object c1 = fCache.get(states.get(1)); // same shape ref -> deduped iff !addExtraField
                Object c2 = fCache.get(states.get(2)); // distinct shape ref (equal value) -> NEVER deduped!
                if (addExtraField) {
                    if (c0 == c1) throw new AssertionError("Cache dedup should have been refused when extra field exists");
                    if (!stats.detail().contains("allowed=false")) throw new AssertionError("expected allowed=false: " + stats);
                } else {
                    if (c0 != c1) throw new AssertionError("expected identical Cache objects to be deduplicated");
                    if (c0 == c2) throw new AssertionError("distinct VoxelShape instances must NOT be merged");
                    if (fOcc.get(states.get(0)) != fOcc.get(states.get(1))) {
                        throw new AssertionError("expected identical occlusionShapesByFace arrays to be deduplicated");
                    }
                    if (fOcc.get(states.get(0)) == fOcc.get(states.get(2))) {
                        throw new AssertionError("distinct occlusionShapesByFace shape refs must NOT be merged");
                    }
                }
            }
        } finally {
            deleteTree(dir);
        }
    }

    static void writeAndCompileBlockStandins(Path dir, boolean addExtraField) throws Exception {
        Path pShape = dir.resolve("net/minecraft/world/phys/shapes/VoxelShape.java");
        Path pBsb = dir.resolve("net/minecraft/world/level/block/state/BlockBehaviour.java");
        Path pBlock = dir.resolve("net/minecraft/world/level/block/Block.java");
        Path pReg = dir.resolve("net/minecraft/core/registries/BuiltInRegistries.java");
        for (Path p : List.of(pShape, pBsb, pBlock, pReg)) Files.createDirectories(p.getParent());

        Files.writeString(pShape,
            "package net.minecraft.world.phys.shapes;\n" +
            "public class VoxelShape { public final int id; public VoxelShape(int id) { this.id = id; }\n" +
            "  @Override public boolean equals(Object o) { return o instanceof VoxelShape v && v.id == id; }\n" +
            "  @Override public int hashCode() { return id; } }\n");
        Files.writeString(pBsb,
            "package net.minecraft.world.level.block.state;\n" +
            "import net.minecraft.world.phys.shapes.VoxelShape;\n" +
            "public class BlockBehaviour {\n" +
            "  public static class BlockStateBase {\n" +
            "    public static final class Cache {\n" +
            "      public final VoxelShape collisionShape;\n" +
            "      public final boolean largeCollisionShape;\n" +
            "      private final boolean[] faceSturdy;\n" +
            "      public final boolean isCollisionShapeFullBlock;\n" +
            (addExtraField ? "      public int mixinExtraField;\n" : "") +
            "      public Cache(VoxelShape s, boolean l, boolean[] fs, boolean f) { collisionShape=s; largeCollisionShape=l; faceSturdy=fs; isCollisionShapeFullBlock=f; }\n" +
            "    }\n" +
            "    private Cache cache;\n" +
            "    private VoxelShape[] occlusionShapesByFace;\n" +
            "    public BlockStateBase(Cache c, VoxelShape[] occ) { this.cache = c; this.occlusionShapesByFace = occ; }\n" +
            "  }\n" +
            "}\n");
        Files.writeString(pBlock,
            "package net.minecraft.world.level.block;\n" +
            "import java.util.*;\n" +
            "import net.minecraft.world.level.block.state.BlockBehaviour.BlockStateBase;\n" +
            "public class Block {\n" +
            "  public static class StateDef { final List<BlockStateBase> s; StateDef(List<BlockStateBase> s) { this.s = s; } public List<BlockStateBase> getPossibleStates() { return s; } }\n" +
            "  private final StateDef def;\n" +
            "  public Block(List<BlockStateBase> s) { this.def = new StateDef(s); }\n" +
            "  public StateDef getStateDefinition() { return def; }\n" +
            "}\n");
        Files.writeString(pReg,
            "package net.minecraft.core.registries;\n" +
            "import java.util.*;\n" +
            "import net.minecraft.world.level.block.Block;\n" +
            "import net.minecraft.world.level.block.state.BlockBehaviour.BlockStateBase;\n" +
            "import net.minecraft.world.phys.shapes.VoxelShape;\n" +
            "public class BuiltInRegistries {\n" +
            "  public static final List<Block> BLOCK;\n" +
            "  static {\n" +
            "    VoxelShape sA = new VoxelShape(1);\n" +
            "    VoxelShape sB = new VoxelShape(1); // equal by value, DISTINCT by ==!\n" +
            "    boolean[] fs = new boolean[]{true, false, true, true, false, true};\n" +
            "    var st0 = new BlockStateBase(new BlockStateBase.Cache(sA, false, fs.clone(), true), new VoxelShape[]{sA, sA});\n" +
            "    var st1 = new BlockStateBase(new BlockStateBase.Cache(sA, false, fs.clone(), true), new VoxelShape[]{sA, sA});\n" +
            "    var st2 = new BlockStateBase(new BlockStateBase.Cache(sB, false, fs.clone(), true), new VoxelShape[]{sB, sB});\n" +
            "    BLOCK = List.of(new Block(List.of(st0, st1, st2)));\n" +
            "  }\n" +
            "}\n");
        compile(dir, pShape, pBsb, pBlock, pReg);
    }

    static void testMixinStateAndClassInfoRelease() throws Exception {
        Path dir = Files.createTempDirectory("realmem-mx-");
        try {
            // Stand-ins matching KnotClassLoader + MixinTransformer/Processor/Config/MixinInfo/ClassInfo shapes.
            Path pCi = dir.resolve("org/spongepowered/asm/mixin/transformer/ClassInfo.java");
            Path pMi = dir.resolve("org/spongepowered/asm/mixin/transformer/MixinInfo.java");
            Path pCfg = dir.resolve("org/spongepowered/asm/mixin/transformer/MixinConfig.java");
            Path pProc = dir.resolve("org/spongepowered/asm/mixin/transformer/MixinProcessor.java");
            Path pTr = dir.resolve("org/spongepowered/asm/mixin/transformer/MixinTransformer.java");
            Path pDel = dir.resolve("fake/KnotDelegate.java");
            Path pCl = dir.resolve("fake/FakeKnotLoader.java");
            for (Path p : List.of(pCi, pMi, pCfg, pProc, pTr, pDel, pCl)) Files.createDirectories(p.getParent());

            Files.writeString(pCi,
                "package org.spongepowered.asm.mixin.transformer;\n" +
                "import java.util.*;\n" +
                "public class ClassInfo {\n" +
                "  private static final Map<String, ClassInfo> cache = new HashMap<>();\n" +
                "  private final String name;\n" +
                "  private final boolean isMixin;\n" +
                "  private final Set<Object> appliedMixins;\n" +
                "  private final Set<Object> mixins;\n" +
                "  private final Map<Object, Object> correspondingTypes = new HashMap<>();\n" +
                "  public ClassInfo(String n, boolean m, boolean hasApplied) {\n" +
                "    name = n; isMixin = m;\n" +
                "    appliedMixins = hasApplied ? new HashSet<>(List.of(\"m\")) : new HashSet<>();\n" +
                "    mixins = new HashSet<>();\n" +
                "    cache.put(n, this);\n" +
                "  }\n" +
                "  public static Map<String, ClassInfo> getCache() { return cache; }\n" +
                "}\n");
            Files.writeString(pMi,
                "package org.spongepowered.asm.mixin.transformer;\n" +
                "import java.util.*;\n" +
                "public class MixinInfo {\n" +
                "  public static class State { private final Object classNode; protected Object validationClassNode;\n" +
                "    public State(Object cn) { this.classNode = cn; this.validationClassNode = cn; }\n" +
                "    public Object getNode() { return classNode; } }\n" +
                "  private final List<String> targetClassNames;\n" +
                "  private State state;\n" +
                "  public MixinInfo(List<String> targets, Object node) { this.targetClassNames = targets; this.state = new State(node); }\n" +
                "  public Object node() { return state.getNode(); }\n" +
                "}\n");
            Files.writeString(pCfg,
                "package org.spongepowered.asm.mixin.transformer;\n" +
                "import java.util.*;\n" +
                "public class MixinConfig { private final List<MixinInfo> mixins; public MixinConfig(List<MixinInfo> m) { this.mixins = m; } }\n");
            Files.writeString(pProc,
                "package org.spongepowered.asm.mixin.transformer;\n" +
                "import java.util.*;\n" +
                "public class MixinProcessor { private final List<MixinConfig> configs; public MixinProcessor(List<MixinConfig> c) { this.configs = c; } }\n");
            Files.writeString(pTr,
                "package org.spongepowered.asm.mixin.transformer;\n" +
                "public class MixinTransformer { private final MixinProcessor processor; public MixinTransformer(MixinProcessor p) { this.processor = p; } }\n");
            Files.writeString(pDel,
                "package fake;\n" +
                "import java.util.*;\n" +
                "public class KnotDelegate {\n" +
                "  private final Object mixinTransformer;\n" +
                "  private final Set<String> loaded;\n" +
                "  public KnotDelegate(Object mt, Set<String> loaded) { this.mixinTransformer = mt; this.loaded = loaded; }\n" +
                "  public boolean isClassLoaded(String name) { return loaded.contains(name); }\n" +
                "}\n");
            Files.writeString(pCl,
                "package fake;\n" +
                "import java.net.*;\n" +
                "import java.util.*;\n" +
                "import org.spongepowered.asm.mixin.transformer.*;\n" +
                "public class FakeKnotLoader extends URLClassLoader {\n" +
                "  private final KnotDelegate delegate;\n" +
                "  public final MixinInfo doneMixin, pendingMixin, mixedMixin;\n" +
                "  public FakeKnotLoader(URL[] urls) {\n" +
                "    super(urls, null);\n" +
                "    new ClassInfo(\"java/lang/Object\", false, false);\n" +
                "    new ClassInfo(\"pkg/PureUnmutated\", false, false);\n" +
                "    new ClassInfo(\"pkg/MutatedSuper\", false, true);\n" +
                "    new ClassInfo(\"pkg/SomeMixin\", true, false);\n" +
                "    new ClassInfo(\"pkg/UnloadedTarget\", false, false);\n" +
                "    doneMixin = new MixinInfo(List.of(\"pkg/LoadedA\"), \"NODE_DONE\");\n" +
                "    pendingMixin = new MixinInfo(List.of(\"pkg/UnloadedTarget\"), \"NODE_PENDING\");\n" +
                "    mixedMixin = new MixinInfo(List.of(\"pkg/LoadedA\", \"pkg/UnloadedTarget\"), \"NODE_MIXED\");\n" +
                "    var cfg = new MixinConfig(List.of(doneMixin, pendingMixin, mixedMixin));\n" +
                "    var tr = new MixinTransformer(new MixinProcessor(List.of(cfg)));\n" +
                "    delegate = new KnotDelegate(tr, Set.of(\"pkg.LoadedA\"));\n" +
                "  }\n" +
                "}\n");
            compile(dir, pCi, pMi, pCfg, pProc, pTr, pDel, pCl);

            try (URLClassLoader boot = new URLClassLoader(new URL[]{dir.toUri().toURL()}, null)) {
                Class<?> fklCls = Class.forName("fake.FakeKnotLoader", true, boot);
                ClassLoader fakeKnot = (ClassLoader) fklCls.getConstructor(URL[].class)
                    .newInstance((Object) new URL[]{dir.toUri().toURL()});
                RealMemHelper.Stats st = RealMemHelper.releaseCompletedMixinState(fakeKnot);
                Object doneMi = fklCls.getField("doneMixin").get(fakeKnot);
                Object pendMi = fklCls.getField("pendingMixin").get(fakeKnot);
                Object mixMi = fklCls.getField("mixedMixin").get(fakeKnot);
                if (doneMi.getClass().getMethod("node").invoke(doneMi) != null) {
                    throw new AssertionError("completed MixinInfo classNode should be cleared");
                }
                if (!"NODE_PENDING".equals(pendMi.getClass().getMethod("node").invoke(pendMi))) {
                    throw new AssertionError("unloaded-target MixinInfo classNode must be kept");
                }
                if (!"NODE_MIXED".equals(mixMi.getClass().getMethod("node").invoke(mixMi))) {
                    throw new AssertionError("partially-loaded MixinInfo classNode must be kept");
                }
                Class<?> ciCls = Class.forName("org.spongepowered.asm.mixin.transformer.ClassInfo", false, boot);
                @SuppressWarnings("unchecked")
                Map<String, ?> cache = (Map<String, ?>) ciCls.getMethod("getCache").invoke(null);
                if (cache.containsKey("pkg/PureUnmutated")) throw new AssertionError("pure unmutated ClassInfo should be evicted");
                if (!cache.containsKey("java/lang/Object")) throw new AssertionError("Object ClassInfo must be kept");
                if (!cache.containsKey("pkg/MutatedSuper")) throw new AssertionError("mutated ClassInfo must be kept");
                if (!cache.containsKey("pkg/SomeMixin")) throw new AssertionError("mixin ClassInfo must be kept");
                if (!cache.containsKey("pkg/UnloadedTarget")) throw new AssertionError("unloaded target ClassInfo must be kept");
                System.out.println("PASS: testMixinStateAndClassInfoRelease (" + st.detail() + ")");
            }
        } finally {
            deleteTree(dir);
        }
    }

    static void testGcAndTrimNativeHeap() {
        String out = RealMemHelper.gcAndTrimNativeHeap();
        if (out.startsWith("trim-unavailable")) {
            throw new AssertionError("System.trim_native_heap failed: " + out);
        }
        System.out.println("PASS: testGcAndTrimNativeHeap (" + out.replace('\n', ' ') + ")");
    }

    static void compile(Path outDir, Path... sources) throws Exception {
        var compiler = javax.tools.ToolProvider.getSystemJavaCompiler();
        List<String> args = new ArrayList<>();
        args.add("-d");
        args.add(outDir.toString());
        for (Path s : sources) args.add(s.toString());
        int rc = compiler.run(null, null, null, args.toArray(String[]::new));
        if (rc != 0) throw new AssertionError("javac failed rc=" + rc);
    }

    static void deleteTree(Path dir) throws IOException {
        try (var s = Files.walk(dir)) {
            s.sorted(Comparator.reverseOrder()).forEach(p -> {
                try { Files.deleteIfExists(p); } catch (IOException ignored) {}
            });
        }
    }
}
