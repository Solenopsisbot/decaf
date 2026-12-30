package decaf.realstart;

import java.io.*;
import java.lang.classfile.*;
import java.lang.constant.*;
import java.lang.reflect.AccessFlag;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import java.util.jar.*;

/**
 * Self-contained JDK 25 unit test suite for decaf.realstart.
 * Needs NO game jar, NO mod jars, and NO network access.
 */
public final class RealStartTests {
    private static int passed = 0;
    private static int failed = 0;

    public static void main(String[] args) throws Exception {
        Path tmp = Files.createTempDirectory("realstart-tests-");
        try {
            run("envKeySensitivity", () -> testEnvKeySensitivity(tmp));
            run("wovenCacheRoundTripAndRefusals", () -> testWovenCacheRoundTripAndRefusals(tmp));
            run("wovenCacheEntryKeyChange", () -> testWovenCacheEntryKeyChange(tmp));
            run("wovenCacheMinFreeDiskGuard", () -> testWovenCacheMinFreeDiskGuard(tmp));
            run("pluginInspectorTrivialVsNonTrivial", RealStartTests::testPluginInspector);
            run("jarUrlIndexPrecedenceAndMrj", () -> testJarUrlIndex(tmp));
            run("jarUrlIndexManifestClassPath", () -> testJarUrlIndexManifestClassPath(tmp));
            run("agentBytecodeTransformsValid", RealStartTests::testAgentTransforms);
            run("shapeCacheAllowListAndVerifyGate", RealStartTests::testShapeCacheSafety);
        } finally {
            deleteRecursive(tmp);
        }
        System.out.println("RealStartTests: " + passed + " passed, " + failed + " failed");
        if (failed > 0) System.exit(1);
    }

    interface ThrowingRunnable { void run() throws Exception; }

    private static void run(String name, ThrowingRunnable r) {
        try {
            r.run();
            System.out.println("  PASS " + name);
            passed++;
        } catch (Throwable t) {
            System.err.println("  FAIL " + name + ": " + t);
            t.printStackTrace();
            failed++;
        }
    }

    private static void check(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    private static void testEnvKeySensitivity(Path tmp) throws Exception {
        Path cp1 = tmp.resolve("loader.jar");
        Path game = tmp.resolve("game.jar");
        Path modA = tmp.resolve("a.jar");
        Path modB = tmp.resolve("b.jar");
        Files.writeString(cp1, "loader-v1");
        Files.writeString(game, "game-v1");
        Files.writeString(modA, "modA-v1");
        Files.writeString(modB, "modB-v1");

        Map<String, String> props = Map.of("fabric.side", "server");
        byte[] k0 = EnvKey.compute("25.0.4", "25.0.4+1", "Linux", "amd64", "SERVER", props, List.of(cp1), game, List.of(modA, modB));
        byte[] kSame = EnvKey.compute("25.0.4", "25.0.4+1", "Linux", "amd64", "SERVER", props, List.of(cp1), game, List.of(modA, modB));
        check(Arrays.equals(k0, kSame), "identical inputs must produce identical EnvKey");

        // Changing side changes key
        byte[] kClient = EnvKey.compute("25.0.4", "25.0.4+1", "Linux", "amd64", "CLIENT", props, List.of(cp1), game, List.of(modA, modB));
        check(!Arrays.equals(k0, kClient), "side change must change EnvKey");

        // Changing JVM build changes key
        byte[] kJvm = EnvKey.compute("25.0.5", "25.0.5+8", "Linux", "amd64", "SERVER", props, List.of(cp1), game, List.of(modA, modB));
        check(!Arrays.equals(k0, kJvm), "JVM version change must change EnvKey");

        // Changing property changes key
        byte[] kProp = EnvKey.compute("25.0.4", "25.0.4+1", "Linux", "amd64", "SERVER",
                Map.of("fabric.side", "server", "fabric.debug.loadLate", "foo"), List.of(cp1), game, List.of(modA, modB));
        check(!Arrays.equals(k0, kProp), "system property change must change EnvKey");

        // Changing jar order changes key
        byte[] kOrder = EnvKey.compute("25.0.4", "25.0.4+1", "Linux", "amd64", "SERVER", props, List.of(cp1), game, List.of(modB, modA));
        check(!Arrays.equals(k0, kOrder), "mod order change must change EnvKey");

        // Changing 1 byte in a mod jar (even preserving size!) changes key
        Files.writeString(modA, "modA-v2");
        byte[] kByte = EnvKey.compute("25.0.4", "25.0.4+1", "Linux", "amd64", "SERVER", props, List.of(cp1), game, List.of(modA, modB));
        check(!Arrays.equals(k0, kByte), "1-byte mod edit must change EnvKey");
    }

    private static void testWovenCacheRoundTripAndRefusals(Path tmp) throws Exception {
        byte[] envA = EnvKey.hashBytes("env-A".getBytes(StandardCharsets.UTF_8));
        byte[] envB = EnvKey.hashBytes("env-B".getBytes(StandardCharsets.UTF_8));
        Path cacheFile = tmp.resolve("woven.bin");

        // 1. Absent cache
        WovenCacheStore s0 = new WovenCacheStore(cacheFile, envA);
        check(s0.loadStatus() == WovenCacheStore.LoadStatus.ABSENT, "expected ABSENT");

        byte[] raw = "raw-class-bytes".getBytes(StandardCharsets.UTF_8);
        byte[] woven = "woven-class-bytes-12345".getBytes(StandardCharsets.UTF_8);
        byte[] eKey = WovenCacheStore.computeEntryKey("DEFAULT", List.of("a.mixins.json@1000:com.example.MixinA"), raw);
        s0.put("net.example.Target", eKey, woven);
        check(s0.saveIfNeeded(0), "expected saveIfNeeded to write cache");
        check(Files.isRegularFile(cacheFile), "cache file must exist after save");

        // 2. Warm reload succeeds and returns exact bytes
        WovenCacheStore s1 = new WovenCacheStore(cacheFile, envA);
        check(s1.loadStatus() == WovenCacheStore.LoadStatus.LOADED, "expected LOADED, got " + s1.loadStatus());
        check(Arrays.equals(woven, s1.lookup("net.example.Target", eKey)), "warm hit must return identical bytes");

        // 3. Stale envDigest MUST be refused (0 entries loaded!)
        WovenCacheStore sStale = new WovenCacheStore(cacheFile, envB);
        check(sStale.loadStatus() == WovenCacheStore.LoadStatus.REFUSED_STALE_ENV, "expected REFUSED_STALE_ENV, got " + sStale.loadStatus());
        check(sStale.size() == 0, "stale cache must expose 0 entries");
        check(sStale.lookup("net.example.Target", eKey) == null, "stale cache must never return an entry");

        // 4. Single-bit tamper in payload MUST be refused
        byte[] rawFile = Files.readAllBytes(cacheFile);
        byte[] tampered = rawFile.clone();
        tampered[tampered.length - 1] ^= 0x01;
        Path tamperedFile = tmp.resolve("tampered.bin");
        Files.write(tamperedFile, tampered);
        WovenCacheStore sTamper = new WovenCacheStore(tamperedFile, envA);
        check(sTamper.loadStatus() == WovenCacheStore.LoadStatus.REFUSED_CORRUPT_CHECKSUM,
                "expected REFUSED_CORRUPT_CHECKSUM, got " + sTamper.loadStatus());
        check(sTamper.size() == 0, "tampered cache must expose 0 entries");

        // 5. Truncated file MUST be refused
        Path truncFile = tmp.resolve("trunc.bin");
        Files.write(truncFile, Arrays.copyOf(rawFile, rawFile.length - 5));
        WovenCacheStore sTrunc = new WovenCacheStore(truncFile, envA);
        check(sTrunc.loadStatus() == WovenCacheStore.LoadStatus.REFUSED_TRUNCATED_OR_INVALID,
                "expected REFUSED_TRUNCATED_OR_INVALID, got " + sTrunc.loadStatus());

        // 6. Bad magic MUST be refused
        byte[] badMagic = rawFile.clone();
        badMagic[0] = 'X';
        Path badMagicFile = tmp.resolve("badmagic.bin");
        Files.write(badMagicFile, badMagic);
        WovenCacheStore sMagic = new WovenCacheStore(badMagicFile, envA);
        check(sMagic.loadStatus() == WovenCacheStore.LoadStatus.REFUSED_MAGIC_OR_VERSION,
                "expected REFUSED_MAGIC_OR_VERSION, got " + sMagic.loadStatus());

        // 7. Trailing garbage MUST be refused
        byte[] trailing = Arrays.copyOf(rawFile, rawFile.length + 1);
        Path trailingFile = tmp.resolve("trailing.bin");
        Files.write(trailingFile, trailing);
        WovenCacheStore sTrail = new WovenCacheStore(trailingFile, envA);
        check(sTrail.loadStatus() == WovenCacheStore.LoadStatus.REFUSED_TRUNCATED_OR_INVALID,
                "expected REFUSED_TRUNCATED_OR_INVALID for trailing bytes, got " + sTrail.loadStatus());
    }

    private static void testWovenCacheEntryKeyChange(Path tmp) throws Exception {
        byte[] env = EnvKey.hashBytes("env".getBytes(StandardCharsets.UTF_8));
        Path cacheFile = tmp.resolve("entrykey.bin");
        WovenCacheStore s = new WovenCacheStore(cacheFile, env);
        byte[] raw1 = "raw1".getBytes(StandardCharsets.UTF_8);
        byte[] raw2 = "raw2".getBytes(StandardCharsets.UTF_8);
        byte[] k1 = WovenCacheStore.computeEntryKey("DEFAULT", List.of("cfg@1000:M1"), raw1);
        byte[] kPlanDiff = WovenCacheStore.computeEntryKey("DEFAULT", List.of("cfg@1000:M1", "cfg@1000:M2"), raw1);
        byte[] kRawDiff = WovenCacheStore.computeEntryKey("DEFAULT", List.of("cfg@1000:M1"), raw2);
        byte[] kPhaseDiff = WovenCacheStore.computeEntryKey("INIT", List.of("cfg@1000:M1"), raw1);
        s.put("T", k1, "out".getBytes(StandardCharsets.UTF_8));
        check(s.lookup("T", k1) != null, "exact key must hit");
        check(s.lookup("T", kPlanDiff) == null, "changed mixin plan must miss");
        check(s.lookup("T", kRawDiff) == null, "changed raw input bytes must miss");
        check(s.lookup("T", kPhaseDiff) == null, "changed phase must miss");
    }

    private static void testPluginInspector() {
        ClassFile cf = ClassFile.of();
        // Trivial plugin: preApply and postApply are empty (single RETURN)
        byte[] trivialBytes = cf.build(ClassDesc.of("test.TrivialPlugin"), cb -> {
            cb.withSuperclass(ConstantDescs.CD_Object);
            cb.withMethodBody("preApply", MethodTypeDesc.of(ConstantDescs.CD_void), AccessFlag.PUBLIC.mask(), CodeBuilder::return_);
            cb.withMethodBody("postApply", MethodTypeDesc.of(ConstantDescs.CD_void), AccessFlag.PUBLIC.mask(), CodeBuilder::return_);
        });
        // Non-trivial plugin: postApply calls a method / has side effects
        byte[] sideEffectBytes = cf.build(ClassDesc.of("test.SideEffectPlugin"), cb -> {
            cb.withSuperclass(ConstantDescs.CD_Object);
            cb.withMethodBody("preApply", MethodTypeDesc.of(ConstantDescs.CD_void), AccessFlag.PUBLIC.mask(), CodeBuilder::return_);
            cb.withMethodBody("postApply", MethodTypeDesc.of(ConstantDescs.CD_void), AccessFlag.PUBLIC.mask(), c -> {
                c.invokestatic(ClassDesc.of("java.lang.System"), "nanoTime", MethodTypeDesc.of(ConstantDescs.CD_long));
                c.pop2();
                c.return_();
            });
        });
        // Subclass inheriting non-trivial postApply from SideEffectPlugin
        byte[] subBytes = cf.build(ClassDesc.of("test.SubPlugin"), cb -> {
            cb.withSuperclass(ClassDesc.of("test.SideEffectPlugin"));
            cb.withMethodBody("preApply", MethodTypeDesc.of(ConstantDescs.CD_void), AccessFlag.PUBLIC.mask(), CodeBuilder::return_);
        });

        Map<String, byte[]> repo = Map.of(
                "test/TrivialPlugin", trivialBytes,
                "test/SideEffectPlugin", sideEffectBytes,
                "test/SubPlugin", subBytes);
        PluginInspector.BytecodeSource src = repo::get;

        check(!PluginInspector.hasNonTrivialApplyHooks("test/TrivialPlugin", src), "trivial plugin must be allowed");
        check(PluginInspector.hasNonTrivialApplyHooks("test/SideEffectPlugin", src), "non-trivial postApply must be flagged");
        check(PluginInspector.hasNonTrivialApplyHooks("test/SubPlugin", src), "inherited non-trivial postApply must be flagged");
        check(PluginInspector.hasNonTrivialApplyHooks("test/MissingPlugin", src), "missing bytecode must conservatively be flagged");
    }

    private static void testJarUrlIndex(Path tmp) throws Exception {
        Path j1 = tmp.resolve("j1.jar");
        Path j2 = tmp.resolve("j2.jar");
        Path jMr = tmp.resolve("jmr.jar");
        writeJar(j1, false, Map.of("p/Shared.txt", "from-j1", "p/Only1.txt", "only1"));
        writeJar(j2, false, Map.of("p/Shared.txt", "from-j2", "p/Only2.txt", "only2"));
        writeJar(jMr, true, Map.of(
                "p/MrClass.txt", "base",
                "META-INF/versions/21/p/MrClass.txt", "v21",
                "p/MrPlain.txt", "plain"));

        URL u1 = j1.toUri().toURL();
        URL u2 = j2.toUri().toURL();
        URL uMr = jMr.toUri().toURL();
        JarUrlIndex idx = new JarUrlIndex();
        idx.addUrls(new URL[] { u1, u2 });
        idx.addUrl(uMr);

        try (URLClassLoader ucl = new URLClassLoader(new URL[] { u1, u2, uMr }, null)) {
            // Exact URL match for normal and shadowed entries
            for (String res : List.of("p/Shared.txt", "p/Only1.txt", "p/Only2.txt", "p/MrPlain.txt")) {
                URL expected = ucl.findResource(res);
                URL got = idx.findResource(res);
                check(got != null && got != JarUrlIndex.ABSENT, "expected hit for " + res);
                check(expected.toExternalForm().equals(got.toExternalForm()),
                        "URL mismatch for " + res + ": expected=" + expected + " got=" + got);
            }
            // Absent entry returns ABSENT sentinel
            check(idx.findResource("p/DoesNotExist.txt") == JarUrlIndex.ABSENT, "expected ABSENT sentinel");
            // MRJ-overridden entry returns null (delegate to URLClassLoader)
            check(idx.findResource("p/MrClass.txt") == null, "MRJ overridden entry must fall back to URLClassLoader");
        }
    }

    private static void testWovenCacheMinFreeDiskGuard(Path tmp) throws Exception {
        byte[] env = EnvKey.hashBytes("env-guard".getBytes(StandardCharsets.UTF_8));
        Path cacheFile = tmp.resolve("guarded.bin");
        WovenCacheStore s = new WovenCacheStore(cacheFile, env);
        byte[] k = WovenCacheStore.computeEntryKey("DEFAULT", List.of("c@1000:M"), "in".getBytes(StandardCharsets.UTF_8));
        s.put("T", k, "out".getBytes(StandardCharsets.UTF_8));
        // Require absurdly huge free disk (Long.MAX_VALUE) -> must refuse to write!
        boolean wrote = s.saveIfNeeded(Long.MAX_VALUE);
        check(!wrote, "must refuse to write when usable disk < minFreeBytes");
        check(!Files.exists(cacheFile), "refused save must not create cache file");
    }

    private static void testJarUrlIndexManifestClassPath(Path tmp) throws Exception {
        Path jAbsentCp = tmp.resolve("absent-cp.jar");
        Path jPresentCp = tmp.resolve("present-cp.jar");
        Path extra = tmp.resolve("extra.jar");
        writeJarWithCp(jAbsentCp, "does-not-exist.jar", Map.of("a/A.txt", "a"));
        writeJar(extra, false, Map.of("e/E.txt", "e"));
        writeJarWithCp(jPresentCp, "extra.jar", Map.of("b/B.txt", "b"));

        // Jar with absent Class-Path entry is still indexed in O(1)
        JarUrlIndex idx1 = new JarUrlIndex();
        idx1.addUrl(jAbsentCp.toUri().toURL());
        URL u = idx1.findResource("a/A.txt");
        check(u != null && u != JarUrlIndex.ABSENT, "jar with absent Class-Path must still index");

        // Jar with an EXISTING Class-Path target is conservatively marked opaque (falls back to URLClassLoader)
        JarUrlIndex idx2 = new JarUrlIndex();
        idx2.addUrl(jPresentCp.toUri().toURL());
        check(idx2.findResource("b/B.txt") == null, "jar with existing Class-Path must fall back");
        check(idx2.findResource("e/E.txt") == null, "entry via Class-Path must fall back");
    }

    private static void testAgentTransforms() {
        ClassFile cf = ClassFile.of();
        // Verify RealStartAgent bytecode transforms produce valid classfiles that pass ClassFile.verify()
        byte[] fakeProc = cf.build(ClassDesc.of("org.spongepowered.asm.mixin.transformer.MixinProcessor"), cb -> {
            cb.withSuperclass(ConstantDescs.CD_Object);
            cb.withMethodBody("couldTransformClass",
                    MethodTypeDesc.of(ConstantDescs.CD_boolean,
                            ClassDesc.of("org.spongepowered.asm.mixin.MixinEnvironment"), ConstantDescs.CD_String),
                    AccessFlag.SYNCHRONIZED.mask(), c -> { c.iconst_0(); c.ireturn(); });
        });
        byte[] procOut = RealStartAgent.transformMixinProcessor(fakeProc);
        check(cf.verify(procOut).isEmpty(), "transformed MixinProcessor must pass verification: " + cf.verify(procOut));

        byte[] fakeTrans = cf.build(ClassDesc.of("org.spongepowered.asm.mixin.transformer.MixinTransformer"), cb -> {
            cb.withSuperclass(ConstantDescs.CD_Object);
            cb.withMethodBody("transformClass",
                    MethodTypeDesc.of(ClassDesc.ofDescriptor("[B"),
                            ClassDesc.of("org.spongepowered.asm.mixin.MixinEnvironment"),
                            ConstantDescs.CD_String, ClassDesc.ofDescriptor("[B")),
                    AccessFlag.PUBLIC.mask() | AccessFlag.SYNCHRONIZED.mask(), c -> { c.aload(3); c.areturn(); });
        });
        byte[] transOut = RealStartAgent.transformMixinTransformer(fakeTrans);
        check(cf.verify(transOut).isEmpty(), "transformed MixinTransformer must pass verification: " + cf.verify(transOut));

        byte[] fakeUcl = cf.build(ClassDesc.of("net.fabricmc.loader.impl.launch.knot.KnotClassLoader$DynamicURLClassLoader"), cb -> {
            cb.withSuperclass(ClassDesc.of("java.net.URLClassLoader"));
            cb.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void, ClassDesc.ofDescriptor("[Ljava/net/URL;")),
                    AccessFlag.PRIVATE.mask(), c -> {
                        c.aload(0); c.aload(1);
                        c.invokespecial(ClassDesc.of("java.net.URLClassLoader"), "<init>",
                                MethodTypeDesc.of(ConstantDescs.CD_void, ClassDesc.ofDescriptor("[Ljava/net/URL;")));
                        c.return_();
                    });
            cb.withMethodBody("addURL", MethodTypeDesc.of(ConstantDescs.CD_void, ClassDesc.of("java.net.URL")),
                    AccessFlag.PUBLIC.mask(), c -> {
                        c.aload(0); c.aload(1);
                        c.invokespecial(ClassDesc.of("java.net.URLClassLoader"), "addURL",
                                MethodTypeDesc.of(ConstantDescs.CD_void, ClassDesc.of("java.net.URL")));
                        c.return_();
                    });
        });
        byte[] uclOut = RealStartAgent.transformDynamicUrlClassLoader(fakeUcl);
        check(cf.verify(uclOut).isEmpty(), "transformed DynamicURLClassLoader must pass verification: " + cf.verify(uclOut));

        byte[] fakeKnot = cf.build(ClassDesc.of("net.fabricmc.loader.impl.launch.knot.KnotClassLoader"), cb -> {
            cb.withSuperclass(ConstantDescs.CD_Object);
            cb.withMethodBody("defineClassFwd",
                    MethodTypeDesc.of(ClassDesc.of("java.lang.Class"), ConstantDescs.CD_String,
                            ClassDesc.ofDescriptor("[B"), ConstantDescs.CD_int, ConstantDescs.CD_int,
                            ClassDesc.of("java.security.CodeSource")),
                    AccessFlag.PUBLIC.mask(), c -> { c.aconst_null(); c.areturn(); });
        });
        byte[] knotOut = RealStartAgent.transformKnotClassLoader(fakeKnot);
        check(cf.verify(knotOut).isEmpty(), "transformed KnotClassLoader must pass verification: " + cf.verify(knotOut));

        byte[] fakeSupport = cf.build(ClassDesc.of("net.minecraft.world.level.block.SupportType$1"), cb -> {
            cb.withSuperclass(ConstantDescs.CD_Object);
            cb.withMethodBody("isSupporting",
                    MethodTypeDesc.of(ConstantDescs.CD_boolean,
                            ClassDesc.of("net.minecraft.world.level.block.state.BlockState"),
                            ClassDesc.of("net.minecraft.world.level.BlockGetter"),
                            ClassDesc.of("net.minecraft.core.BlockPos"),
                            ClassDesc.of("net.minecraft.core.Direction")),
                    AccessFlag.PUBLIC.mask(), c -> {
                        c.aload(1); c.aload(2); c.aload(3);
                        c.invokevirtual(ClassDesc.of("net.minecraft.world.level.block.state.BlockState"),
                                "getBlockSupportShape",
                                MethodTypeDesc.of(ClassDesc.of("net.minecraft.world.phys.shapes.VoxelShape"),
                                        ClassDesc.of("net.minecraft.world.level.BlockGetter"),
                                        ClassDesc.of("net.minecraft.core.BlockPos")));
                        c.pop();
                        c.iconst_1();
                        c.ireturn();
                    });
        });
        byte[] supOut = RealStartAgent.transformSupportType(fakeSupport, 0);
        check(cf.verify(supOut).isEmpty(), "transformed SupportType must pass verification: " + cf.verify(supOut));

        // Verify pinned game-jar gate refuses when fabric.gameJarPath is absent or wrong
        check(!RealStartRuntime.verifyPinnedGameJar(), "verifyPinnedGameJar must refuse when fabric.gameJarPath is unset");
        check(!RealStartRuntime.isAllowedImmutableShape(new Object()), "custom object must not be allowed in shapeCache");
    }

    enum FakeDir { DOWN, UP, NORTH, SOUTH, WEST, EAST }

    private static void testShapeCacheSafety() {
        // Unallowed shape class must always bypass even if shapeCacheEnabled is true
        boolean prev = RealStartRuntime.shapeCacheEnabled;
        try {
            RealStartRuntime.shapeCacheEnabled = true;
            Object customShape = new Object();
            check(RealStartRuntime.lookupSupport(customShape, 0, FakeDir.UP) == -1, "custom shape must bypass lookup");
            check(RealStartRuntime.storeSupport(customShape, 0, FakeDir.UP, true), "storeSupport must return value unchanged");
            check(RealStartRuntime.lookupSupport(customShape, 0, FakeDir.UP) == -1, "custom shape must never be cached");
            check(RealStartRuntime.lookupSupport(null, 0, FakeDir.UP) == -1, "null shape must bypass");
            check(RealStartRuntime.lookupSupport(customShape, 0, "not-an-enum") == -1, "non-enum dir must bypass");
        } finally {
            RealStartRuntime.shapeCacheEnabled = prev;
        }
    }

    private static void writeJarWithCp(Path p, String cp, Map<String, String> entries) throws IOException {
        Manifest mf = new Manifest();
        mf.getMainAttributes().put(java.util.jar.Attributes.Name.MANIFEST_VERSION, "1.0");
        mf.getMainAttributes().put(java.util.jar.Attributes.Name.CLASS_PATH, cp);
        try (JarOutputStream jos = new JarOutputStream(Files.newOutputStream(p), mf)) {
            for (Map.Entry<String, String> e : entries.entrySet()) {
                jos.putNextEntry(new JarEntry(e.getKey()));
                jos.write(e.getValue().getBytes(StandardCharsets.UTF_8));
                jos.closeEntry();
            }
        }
    }

    private static void writeJar(Path p, boolean multiRelease, Map<String, String> entries) throws IOException {
        Manifest mf = new Manifest();
        mf.getMainAttributes().put(java.util.jar.Attributes.Name.MANIFEST_VERSION, "1.0");
        if (multiRelease) mf.getMainAttributes().putValue("Multi-Release", "true");
        try (JarOutputStream jos = new JarOutputStream(Files.newOutputStream(p), mf)) {
            for (Map.Entry<String, String> e : entries.entrySet()) {
                jos.putNextEntry(new JarEntry(e.getKey()));
                jos.write(e.getValue().getBytes(StandardCharsets.UTF_8));
                jos.closeEntry();
            }
        }
    }

    private static void deleteRecursive(Path p) throws IOException {
        if (!Files.exists(p)) return;
        try (var s = Files.walk(p)) {
            s.sorted(Comparator.reverseOrder()).forEach(x -> {
                try { Files.deleteIfExists(x); } catch (IOException ignored) {}
            });
        }
    }
}
