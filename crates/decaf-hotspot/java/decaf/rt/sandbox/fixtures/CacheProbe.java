package decaf.rt;

import static java.lang.constant.ConstantDescs.CD_boolean;
import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_void;

import decaf.rt.sandbox.ClassInputs;
import decaf.rt.sandbox.RewriteCache;
import java.lang.classfile.ClassFile;
import java.lang.classfile.attribute.SourceFileAttribute;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.ref.WeakReference;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Set;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicReference;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.jar.JarOutputStream;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;

public final class CacheProbe {
    /** A loader for {@code try}: the loader itself is not {@code AutoCloseable}, as Knot is not. */
    private static final class Loader extends ModClassLoader implements AutoCloseable {
        Loader(String[] jars, String facts, ClassLoader parent) throws java.io.IOException {
            super(jars, facts, parent);
        }
    }

    // Realpack-r13: this fixture's loaders read an empty, headerless facts file, which is
    // spike mode; it opts in (ModClassLoader.SPIKE_FACTS_PROPERTY).
    static {
        System.setProperty("decaf.spike.facts", "1");
    }

    public static void check(String scratch) throws Exception {
        Path root = Files.createDirectory(Path.of(scratch, "cache-probe"));
        Path mod = root.resolve("mod.jar");
        Path facts = Files.writeString(root.resolve("facts"), "");
        ClassDesc base = ClassDesc.of("cacheprobe.Base");
        ClassFile classFile = ClassFile.of();
        byte[] inherited = classFile.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File")));
        makeJar(mod, "cacheprobe/Base.class", inherited);
        byte[] declared = classFile.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File"))
                .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                        code -> code.iconst_1().ireturn()));
        byte[] caller = classFile.build(ClassDesc.of("cacheprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));
        Path cache = root.resolve("entries");
        String old = System.setProperty("decaf.rewrite.cache", cache.toString());
        try {
            byte[] initial = transform(mod, facts, caller, 0);
            if (Arrays.equals(initial, caller)) throw new AssertionError("inherited File.exists must rewrite");
            if (!Arrays.equals(initial, transform(mod, facts, caller, 1))) throw new AssertionError("warm cache");
            try (var files = Files.list(cache)) {
                Path payload = files.filter(p -> p.toString().endsWith(".jarcache")).findFirst().orElseThrow();
                Files.write(payload, new byte[] {1, 2, 3});
            }
            if (!Arrays.equals(initial, transform(mod, facts, caller, 0))) throw new AssertionError("damaged cache");
            makeJar(mod, "cacheprobe/Base.class", declared);
            if (!Arrays.equals(caller, transform(mod, facts, caller, 0))) throw new AssertionError("changed supertype");
            if (!Arrays.equals(caller, transform(mod, facts, caller, 1))) throw new AssertionError("cached pass-through");
            Files.writeString(facts, "\n");
            Path stray = Files.writeString(cache.resolve("decaf-rewrite-stray.part"), "");
            Files.setLastModifiedTime(stray, java.nio.file.attribute.FileTime.fromMillis(0));
            if (!Arrays.equals(caller, transform(mod, facts, caller, 0))) throw new AssertionError("changed facts");
            if (Files.exists(stray)) throw new AssertionError("stray part left on disk");
            discardedRuns(mod, facts);
        } finally {
            if (old == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", old);
        }
    }

    /** The second POP has another incoming edge. It must retain the original typed site. */
    private static void discardedRuns(Path mod, Path facts) throws Exception {
        var cf = ClassFile.of();
        var task = ClassDesc.of("java.lang.Runnable");
        var executor = ClassDesc.of("java.util.concurrent.Executor");
        var future = ClassDesc.of("java.util.concurrent.CompletableFuture");
        var run = MethodTypeDesc.of(future, task, executor);
        var body = MethodTypeDesc.of(CD_void, task, executor, CD_boolean);
        byte[] raw = cf.build(ClassDesc.of("cacheprobe.Async"), cb -> cb.withMethodBody(
                "call", body, ClassFile.ACC_STATIC, code -> {
                    var second = code.newLabel();
                    var join = code.newLabel();
                    code.aload(0).aload(1).invokestatic(future, "runAsync", run).pop()
                            .iload(2).ifne(second).aconst_null().goto_(join)
                            .labelBinding(second).aload(0).aload(1).invokestatic(future, "runAsync", run)
                            .labelBinding(join).pop().return_();
                }));
        byte[] cold = transform(mod, facts, raw, 0);
        if (!Arrays.equals(cold, transform(mod, facts, raw, 1))) throw new AssertionError("warm runAsync");
        if (!cf.verify(cold).isEmpty()) throw new AssertionError("invalid discarded runAsync rewrite");
        var sites = cf.parse(cold).methods().getFirst().code().orElseThrow().elementStream()
                .filter(InvokeDynamicInstruction.class::isInstance).map(InvokeDynamicInstruction.class::cast)
                .toList();
        if (sites.size() != 2 || !sites.getFirst().typeSymbol().equals(run.changeReturnType(CD_void))
                || !sites.getLast().typeSymbol().equals(run)) throw new AssertionError("runAsync POP join");
        for (var site : sites) {
            if (!site.bootstrapArgs().get(2).equals(run.descriptorString())) {
                throw new AssertionError("lost counted runAsync descriptor");
            }
        }
    }

    /** Run in fresh JVMs with the original and a recompiled Policy on the classpath. */
    public static void main(String[] args) throws Exception {
        if (args[0].equals("parent")) {
            parent(args[1], args[2]);
            return;
        }
        Path root = Path.of(args[0]);
        Path mod = root.resolve("clock.jar");
        Path facts = root.resolve("clock-facts");
        var classFile = ClassFile.of();
        var stringResult = MethodTypeDesc.of(CD_String);
        byte[] caller = classFile.build(ClassDesc.of("cacheprobe.Clock"), cb -> cb
                .withMethodBody("call", stringResult, ClassFile.ACC_STATIC,
                        code -> code.invokestatic(ClassDesc.of("java.lang.System"), "lineSeparator",
                                stringResult).areturn()));
        if (!Files.exists(mod)) makeJar(mod, "cacheprobe/Clock.class", caller);
        if (!Files.exists(facts)) Files.createFile(facts);
        byte[] result = transform(mod, facts, caller, Integer.parseInt(args[1]));
        int action = classFile.parse(result).methods().getFirst().code().orElseThrow().elementStream()
                .filter(InvokeDynamicInstruction.class::isInstance).map(InvokeDynamicInstruction.class::cast)
                .map(call -> (Integer) call.bootstrapArgs().get(3)).findFirst().orElseThrow();
        if (action != Integer.parseInt(args[2])) throw new AssertionError("stale policy action " + action);
    }

    private static void makeJar(Path file, String name, byte[] bytes) throws Exception {
        try (var jar = new JarOutputStream(Files.newOutputStream(file))) {
            jar.putNextEntry(new JarEntry(name));
            jar.write(bytes);
            jar.closeEntry();
        }
    }

    /**
     * A jar with a manifest {@code Class-Path}. The rewrite cache follows the link the way
     * {@code URLClassLoader} does, so the linked jar's bytes must decide the cache key.
     */
    private static void makeJar(Path file, String classPath, String name, byte[] bytes) throws Exception {
        var manifest = new java.util.jar.Manifest();
        manifest.getMainAttributes().put(java.util.jar.Attributes.Name.MANIFEST_VERSION, "1.0");
        if (classPath != null) {
            manifest.getMainAttributes().put(java.util.jar.Attributes.Name.CLASS_PATH, classPath);
        }
        try (var jar = new JarOutputStream(Files.newOutputStream(file), manifest)) {
            jar.putNextEntry(new JarEntry(name));
            jar.write(bytes);
            jar.closeEntry();
        }
    }

    /**
     * A jar whose manifest Class-Path names a dependency jar is cacheable, and a changed
     * dependency must be a miss: the linked class is what the inherited-call decision reads.
     */
    public static void classPath(String scratch) throws Exception {
        Path root = Files.createDirectory(Path.of(scratch, "classpath-probe"));
        Path dep = root.resolve("dep.jar");
        Path mod = root.resolve("mod.jar");
        Path facts = Files.writeString(root.resolve("facts"), "");
        ClassDesc base = ClassDesc.of("cacheprobe.Base");
        var classFile = ClassFile.of();
        byte[] inherited = classFile.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File")));
        byte[] declared = classFile.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File"))
                .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                        code -> code.iconst_1().ireturn()));
        byte[] caller = classFile.build(ClassDesc.of("cacheprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));
        Path cache = root.resolve("entries");
        String old = System.setProperty("decaf.rewrite.cache", cache.toString());
        try {
            makeJar(dep, null, "cacheprobe/Base.class", inherited);
            makeJar(mod, "dep.jar", "cacheprobe/Caller.class", caller);
            byte[] initial = transform(mod, facts, caller, 0);
            if (Arrays.equals(initial, caller)) throw new AssertionError("class-path base must rewrite");
            if (!Arrays.equals(initial, transform(mod, facts, caller, 1))) {
                throw new AssertionError("class-path jar must cache");
            }
            makeJar(dep, null, "cacheprobe/Base.class", declared);
            if (!Arrays.equals(caller, transform(mod, facts, caller, 0))) {
                throw new AssertionError("changed class-path dependency must miss");
            }
            if (!Arrays.equals(caller, transform(mod, facts, caller, 1))) {
                throw new AssertionError("cached class-path pass-through");
            }
            // H9: a Class-Path entry that names no file supplies no classes (URLClassLoader skips
            // it), so the jar stays cacheable and the entry's absence is part of the key.
            makeJar(dep, null, "cacheprobe/Base.class", inherited);
            makeJar(mod, "dep.jar missing.jar", "cacheprobe/Caller.class", caller);
            if (!Arrays.equals(initial, transform(mod, facts, caller, 0))) {
                throw new AssertionError("absent class-path entry must rewrite");
            }
            if (!Arrays.equals(initial, transform(mod, facts, caller, 1))) {
                throw new AssertionError("absent class-path entry must cache");
            }
            // A nested jar extracted into a fresh per-launch temp directory with an absent
            // Class-Path entry must still hit the warm cache across launches.
            Path movedDir = Files.createDirectory(root.resolve("ephemeral-dir"));
            Files.copy(dep, movedDir.resolve("dep.jar"));
            Path movedMod = Files.copy(mod, movedDir.resolve("mod.jar"));
            if (!Arrays.equals(initial, transform(movedMod, facts, caller, 1))) {
                throw new AssertionError("absent class-path entry in new temp dir must hit warm cache");
            }
            // Once that file exists, its bytes can decide a rewrite: the old entries no longer apply.
            byte[] unused = classFile.build(ClassDesc.of("cacheprobe.Unused"), cb -> {});
            makeJar(root.resolve("missing.jar"), null, "cacheprobe/Unused.class", unused);
            if (!Arrays.equals(initial, transform(mod, facts, caller, 0))) {
                throw new AssertionError("a class-path entry that appears must miss");
            }
            if (!Arrays.equals(initial, transform(mod, facts, caller, 1))) {
                throw new AssertionError("the appeared class-path entry must cache");
            }
            // A Class-Path entry this cache cannot fingerprint, a directory, keeps the jar uncacheable.
            Files.createDirectory(root.resolve("linked"));
            makeJar(mod, "dep.jar linked/", "cacheprobe/Caller.class", caller);
            if (!Arrays.equals(initial, transform(mod, facts, caller, 0))) {
                throw new AssertionError("unresolvable class-path entry must rewrite");
            }
            if (!Arrays.equals(initial, transform(mod, facts, caller, 0))) {
                throw new AssertionError("unresolvable class-path entry must stay uncached");
            }
        } finally {
            if (old == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", old);
        }
    }

    /**
     * A class the mod jar and the parent class path both hold. The loader is parent-first, so
     * the JVM loads the parent's copy: the rewrite must follow the parent's shape, and a change
     * to the parent copy must invalidate the entry even though the mod jar did not change.
     *
     * Run in fresh JVMs, one phase each: the parent jar is on the class path when the JVM starts,
     * and {@link RewriteCache#parentFingerprint} is computed once per JVM, so a change inside one
     * JVM would not be observable (and cannot happen in production either).
     */
    public static void parent(String scratch, String phase) throws Exception {
        Path root = Path.of(scratch, "parent-probe");
        Path mod = root.resolve("mod.jar");
        Path parent = root.resolve("parent.jar");
        Path facts = root.resolve("facts");
        Path cache = root.resolve("cache");
        ClassDesc base = ClassDesc.of("cacheprobe.Base");
        var classFile = ClassFile.of();
        byte[] caller = classFile.build(ClassDesc.of("cacheprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));
        switch (phase) {
            case "prepare" -> {
                Files.createDirectories(root);
                Files.writeString(facts, "");
                // The mod copy declares exists; the parent copy inherits File.exists.
                makeJar(mod, "cacheprobe/Base.class", classFile.build(base, cb -> cb
                        .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                                code -> code.iconst_1().ireturn())));
                makeJar(parent, "cacheprobe/Base.class",
                        classFile.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File"))));
            }
            case "run" -> {
                parentVisible();
                String old = System.setProperty("decaf.rewrite.cache", cache.toString());
                try {
                    byte[] initial = transform(mod, facts, caller, 0);
                    if (Arrays.equals(initial, caller)) throw new AssertionError("parent supertype must decide");
                    if (!Arrays.equals(initial, transform(mod, facts, caller, 1))) {
                        throw new AssertionError("unchanged parent copy must cache");
                    }
                } finally {
                    restore(old);
                }
            }
            case "change" -> makeJar(parent, "cacheprobe/Base.class", classFile.build(base, cb -> cb
                    .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                            code -> code.iconst_1().ireturn())));
            case "verify" -> {
                parentVisible();
                String old = System.setProperty("decaf.rewrite.cache", cache.toString());
                try {
                    // The parent copy now declares exists, so the call is not gated.
                    if (!Arrays.equals(caller, transform(mod, facts, caller, 0))) {
                        throw new AssertionError("changed parent copy must miss");
                    }
                } finally {
                    restore(old);
                }
            }
            default -> throw new IllegalArgumentException(phase);
        }
    }

    /** The probe JVM must put the parent jar on the application class path, not just the mod jar. */
    private static void parentVisible() {
        URL visible = CacheProbe.class.getClassLoader().getResource("cacheprobe/Base.class");
        if (visible == null || !visible.toExternalForm().contains("parent.jar")) {
            throw new AssertionError("parent copy not on the class path: " + visible);
        }
    }

    private static void restore(String old) {
        if (old == null) System.clearProperty("decaf.rewrite.cache");
        else System.setProperty("decaf.rewrite.cache", old);
    }

    private static byte[] transform(Path mod, Path facts, byte[] caller, int hits) throws Exception {
        try (var loader = new Loader(new String[] {mod.toString()}, facts.toString(), CacheProbe.class.getClassLoader())) {
            byte[] bytes = loader.transform(caller);
            if (loader.cacheHits != hits) throw new AssertionError("cache hits " + loader.cacheHits + " != " + hits);
            return bytes;
        }
    }

    /**
     * Regression probes for hotspot-optplan review items:
     * <ul>
     *   <li>{@code RewriteCache.entryKey} across different PID temp dirs;</li>
     *   <li>same-named nested jars with different content (no collision);</li>
     *   <li>woven vs unwoven keys in the same jar cache;</li>
     *   <li>{@code releaseMemory()} followed by {@code store()} preserving prior entries;</li>
     *   <li>concurrent {@code RewriteCache.forSource} across parallel loader threads;</li>
     *   <li>lazy {@code ShimFields} overridden load, clear, reload, and WeakHashMap parent GC.</li>
     * </ul>
     */
    public static void optplan(String scratch) throws Exception {
        Path root = Files.createDirectory(Path.of(scratch, "optplan-probe"));
        Path cache = root.resolve("cache");
        String old = System.setProperty("decaf.rewrite.cache", cache.toString());
        try {
            checkNestedPidAndSameNameNoCollision(root);
            checkWovenVsUnwovenAndReleaseThenStore(root);
            checkSpoofedCrcMisses(root);
            checkConcurrentForSource(root);
            checkLazyShimFieldsAndWeakParent(root);
            checkBigPackAndIntegrity(root);
            checkSymlinkAndFifoEntries(root);
        } finally {
            restore(old);
        }
    }

    private static void checkBigPackAndIntegrity(Path root) throws Exception {
        Path bigDir = Files.createDirectories(root.resolve("bigpack-520"));
        Path facts = Files.writeString(bigDir.resolve("facts"), "");
        var cf = ClassFile.of();
        ClassDesc base = ClassDesc.of("bigprobe.Base");
        byte[] inherited = cf.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File")));
        byte[] declared = cf.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File"))
                .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                        code -> code.iconst_1().ireturn()));
        byte[] caller = cf.build(ClassDesc.of("bigprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));

        // 1) 520 jars (> 256 old MAX_CLOSURE) must cache cleanly and invalidate if jar #500 changes.
        int nJars = 520;
        String[] jarPaths = new String[nJars];
        Path jar0 = bigDir.resolve("mod-0.jar");
        makeJar(jar0, "bigprobe/Caller.class", caller);
        jarPaths[0] = jar0.toString();
        for (int i = 1; i < nJars; i++) {
            Path p = bigDir.resolve("mod-" + i + ".jar");
            if (i == 500) {
                makeJar(p, "bigprobe/Base.class", inherited);
            } else {
                makeJar(p, "bigprobe/Pad" + i + ".class", new byte[] {(byte) i, (byte) (i >>> 8)});
            }
            jarPaths[i] = p.toString();
        }
        byte[] rewritten;
        try (var cold = new Loader(jarPaths, facts.toString(), CacheProbe.class.getClassLoader())) {
            URL u = cold.findResource("bigprobe/Caller.class");
            rewritten = cold.transform(caller, u);
            if (cold.cacheHits != 0) throw new AssertionError("520-jar cold expected 0 hits, got " + cold.cacheHits);
            if (Arrays.equals(rewritten, caller)) throw new AssertionError("520-jar caller must rewrite");
            cold.releaseStartupCaches();
            if (cold.verifyRewriteCache() != null) {
                throw new AssertionError("clean cold flush reported tamper: " + cold.verifyRewriteCache());
            }
        }
        try (var warm = new Loader(jarPaths, facts.toString(), CacheProbe.class.getClassLoader())) {
            URL u = warm.findResource("bigprobe/Caller.class");
            byte[] hit = warm.transform(caller, u);
            if (warm.cacheHits != 1) throw new AssertionError("520-jar warm expected 1 hit, got " + warm.cacheHits);
            if (!Arrays.equals(hit, rewritten)) throw new AssertionError("520-jar warm bytes differed");
            if (warm.verifyRewriteCache() != null) {
                throw new AssertionError("clean warm run reported tamper: " + warm.verifyRewriteCache());
            }
            // Mutate the consulted .jarcache file on disk mid-launch: verifyRewriteCache() must catch it.
            Path cacheDir = Path.of(System.getProperty("decaf.rewrite.cache"));
            Path targetCache = null;
            try (var files = Files.list(cacheDir)) {
                for (Path f : files.filter(p -> p.toString().endsWith(".jarcache")).toList()) {
                    byte[] raw = Files.readAllBytes(f);
                    if (new String(raw, StandardCharsets.ISO_8859_1).contains("bigprobe/Caller.class")) {
                        targetCache = f;
                        break;
                    }
                }
            }
            if (targetCache == null) throw new AssertionError("could not find 520-jar .jarcache file");
            byte[] originalCache = Files.readAllBytes(targetCache);
            byte[] mutated = originalCache.clone();
            mutated[mutated.length - 1] ^= 0x5A;
            Files.write(targetCache, mutated);
            String tamper = warm.verifyRewriteCache();
            if (tamper == null) {
                throw new AssertionError("mid-launch .jarcache mutation was not detected by verifyRewriteCache()");
            }
            // Restore original bytes so subsequent check sees clean cache before changing jar #500.
            Files.write(targetCache, originalCache);
        }
        // Mutating jar #500 (past 256) must invalidate the hierarchical closure key.
        makeJar(bigDir.resolve("mod-500.jar"), "bigprobe/Base.class", declared);
        try (var afterChange = new Loader(jarPaths, facts.toString(), CacheProbe.class.getClassLoader())) {
            URL u = afterChange.findResource("bigprobe/Caller.class");
            byte[] pass = afterChange.transform(caller, u);
            if (afterChange.cacheHits != 0) {
                throw new AssertionError("changing jar #500 must miss, got hits=" + afterChange.cacheHits);
            }
            if (!Arrays.equals(pass, caller)) {
                throw new AssertionError("jar #500 declared exists() must produce pass-through bytes");
            }
        }

        // 2) Corrupt truncated .jarcache with a VALID CRC32 trailer must not throw AIOOBE.
        Path corruptDir = Files.createDirectories(root.resolve("corrupt-crc-cache"));
        Path modC = bigDir.resolve("corrupt-mod.jar");
        makeJar(modC, "bigprobe/Base.class", inherited);
        makeJar(modC, "bigprobe/Caller.class", caller);
        makeMultiJar(modC, new String[] {"bigprobe/Base.class", "bigprobe/Caller.class"},
                new byte[][] {inherited, caller});
        String prevProp = System.setProperty("decaf.rewrite.cache", corruptDir.toString());
        try {
            try (var l = new Loader(new String[] {modC.toString()}, facts.toString(),
                    CacheProbe.class.getClassLoader())) {
                l.transform(caller, l.findResource("bigprobe/Caller.class"));
            }
            Path cacheFile;
            try (var files = Files.list(corruptDir)) {
                cacheFile = files.filter(p -> p.toString().endsWith(".jarcache")).findFirst().orElseThrow();
            }
            // Craft a payload declaring deps=5 with valid FORMAT & valid CRC32 but truncated immediately.
            byte[] badPayload = new byte[] {
                0x48, 0x43, 0x36, 0x03, // FORMAT
                0x00, 0x00, 0x00, 0x05, // deps = 5
                0x00, 0x00, 0x00, 0x00, // 4 trailing bytes (too short for 5 deps)
            };
            var crc = new java.util.zip.CRC32();
            crc.update(badPayload);
            long v = crc.getValue();
            byte[] framed = Arrays.copyOf(badPayload, badPayload.length + 8);
            for (int i = 0; i < 8; i++) framed[badPayload.length + i] = (byte) (v >>> (56 - i * 8));
            Files.write(cacheFile, framed);
            try (var l = new Loader(new String[] {modC.toString()}, facts.toString(),
                    CacheProbe.class.getClassLoader())) {
                byte[] res = l.transform(caller, l.findResource("bigprobe/Caller.class"));
                if (l.cacheHits != 0 || Arrays.equals(res, caller)) {
                    throw new AssertionError("truncated valid-CRC cache must fall back cleanly to rewriting");
                }
            }
        } finally {
            System.setProperty("decaf.rewrite.cache", prevProp);
        }
    }

    /**
     * A {@code .jarcache} path that is a symlink, or a FIFO, must never be served or followed:
     * <ul>
     *   <li>a pre-existing symlink to forged bytes outside the cache dir misses (no hit, target untouched);
     *   <li>a consulted entry swapped mid-launch for a symlink to identical bytes poisons the launch;
     *   <li>a FIFO, or a symlink to one, misses promptly instead of blocking {@code open(2)} forever.
     * </ul>
     */
    private static void checkSymlinkAndFifoEntries(Path root) throws Exception {
        Path dir = Files.createDirectories(root.resolve("symlink-fifo"));
        Path cacheDir = dir.resolve("cache");
        Path outside = Files.createDirectories(dir.resolve("outside"));
        Path facts = Files.writeString(dir.resolve("facts"), "");
        var cf = ClassFile.of();
        ClassDesc base = ClassDesc.of("linkprobe.Base");
        byte[] inherited = cf.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File")));
        byte[] caller = cf.build(ClassDesc.of("linkprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));
        Path mod = dir.resolve("mod.jar");
        makeMultiJar(mod, new String[] {"linkprobe/Base.class", "linkprobe/Caller.class"},
                new byte[][] {inherited, caller});
        String[] jars = {mod.toString()};
        String prev = System.setProperty("decaf.rewrite.cache", cacheDir.toString());
        try {
            // Cold run writes one real entry; remember its bytes and path.
            byte[] rewritten;
            try (var cold = new Loader(jars, facts.toString(), CacheProbe.class.getClassLoader())) {
                rewritten = cold.transform(caller, cold.findResource("linkprobe/Caller.class"));
                if (Arrays.equals(rewritten, caller)) throw new AssertionError("symlink probe caller must rewrite");
            }
            Path entry;
            try (var files = Files.list(cacheDir)) {
                entry = files.filter(p -> p.toString().endsWith(".jarcache")).findFirst().orElseThrow();
            }
            byte[] genuine = Files.readAllBytes(entry);

            // 1) Pre-existing symlink to a byte-identical file outside the cache dir: not followed.
            Path external = Files.write(outside.resolve("forged.jarcache"), genuine);
            var stamp = java.nio.file.attribute.FileTime.fromMillis(1_000_000L);
            Files.setLastModifiedTime(external, stamp);
            Files.delete(entry);
            Files.createSymbolicLink(entry, external);
            try (var l = new Loader(jars, facts.toString(), CacheProbe.class.getClassLoader())) {
                byte[] res = l.transform(caller, l.findResource("linkprobe/Caller.class"));
                if (l.cacheHits != 0) throw new AssertionError("symlinked .jarcache was served: hits=" + l.cacheHits);
                if (!Arrays.equals(res, rewritten)) throw new AssertionError("symlink fallback bytes differ");
            }
            if (!Files.getLastModifiedTime(external).equals(stamp)) {
                throw new AssertionError("touch() followed the symlink and re-dated its target");
            }
            if (!Arrays.equals(Files.readAllBytes(external), genuine)) {
                throw new AssertionError("symlink target was modified");
            }

            // 2) A consulted regular entry swapped mid-launch for a symlink to identical bytes poisons.
            Files.deleteIfExists(entry);
            Files.write(entry, genuine);
            try (var l = new Loader(jars, facts.toString(), CacheProbe.class.getClassLoader())) {
                l.transform(caller, l.findResource("linkprobe/Caller.class"));
                if (l.cacheHits != 1) throw new AssertionError("regular entry expected 1 hit, got " + l.cacheHits);
                Files.delete(entry);
                Files.createSymbolicLink(entry, external);
                if (l.verifyRewriteCache() == null) {
                    throw new AssertionError("mid-launch symlink swap was not detected");
                }
                Files.delete(entry);
                Files.write(entry, genuine);
            }

            // 3) A FIFO, and a symlink to a FIFO, must miss promptly rather than hang in open(2).
            Path fifo = outside.resolve("pipe");
            mkfifo(fifo);
            for (int round = 0; round < 2; round++) {
                Files.deleteIfExists(entry);
                if (round == 0) mkfifo(entry);
                else Files.createSymbolicLink(entry, fifo);
                var result = new AtomicReference<Object>();
                Thread t = new Thread(() -> {
                    try (var l = new Loader(jars, facts.toString(), CacheProbe.class.getClassLoader())) {
                        byte[] res = l.transform(caller, l.findResource("linkprobe/Caller.class"));
                        result.set(l.cacheHits == 0 && Arrays.equals(res, rewritten) ? "ok"
                                : "hits=" + l.cacheHits);
                    } catch (Throwable e) {
                        result.set(e);
                    }
                }, "cacheprobe-fifo");
                t.setDaemon(true); // a regression leaves it blocked in open(2); don't keep the JVM alive
                t.start();
                t.join(20_000);
                String what = round == 0 ? "FIFO" : "symlink to FIFO";
                if (t.isAlive()) throw new AssertionError(what + " .jarcache blocked the launch");
                if (!"ok".equals(result.get())) throw new AssertionError(what + " .jarcache: " + result.get());
            }
        } finally {
            restore(prev);
        }
    }

    private static void mkfifo(Path path) throws Exception {
        var p = new ProcessBuilder("mkfifo", path.toString()).inheritIO().start();
        if (p.waitFor() != 0) throw new AssertionError("mkfifo failed for " + path);
    }

    private static void checkNestedPidAndSameNameNoCollision(Path root) throws Exception {
        Path facts = Files.writeString(root.resolve("facts-nested"), "");
        var cf = ClassFile.of();
        ClassDesc base = ClassDesc.of("nestedprobe.Base");
        byte[] inherited = cf.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File")));
        byte[] declared = cf.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File"))
                .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                        code -> code.iconst_1().ireturn()));
        byte[] caller = cf.build(ClassDesc.of("nestedprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));

        // 1) Identical nested jar extracted under two different PID temp dirs must hit the cache.
        Path pid1 = Files.createDirectories(root.resolve("decaf-nested-1001"));
        Path pid2 = Files.createDirectories(root.resolve("decaf-nested-2002"));
        Path jar1 = pid1.resolve("nested.jar");
        Path jar2 = pid2.resolve("nested.jar");
        makeMultiJar(jar1, new String[] {"nestedprobe/Base.class", "nestedprobe/Caller.class"},
                new byte[][] {inherited, caller});
        Files.copy(jar1, jar2);

        byte[] rewritten;
        try (var l1 = new Loader(new String[] {jar1.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u1 = l1.findResource("nestedprobe/Caller.class");
            rewritten = l1.transform(caller, u1);
            if (l1.cacheHits != 0) throw new AssertionError("cold nested jar expected 0 hits");
            if (Arrays.equals(rewritten, caller)) throw new AssertionError("expected rewrite for inherited exists()");
        }
        try (var l2 = new Loader(new String[] {jar2.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u2 = l2.findResource("nestedprobe/Caller.class");
            byte[] hit = l2.transform(caller, u2);
            if (l2.cacheHits != 1) {
                throw new AssertionError("different PID temp dir must hit cache, got hits=" + l2.cacheHits);
            }
            if (!Arrays.equals(hit, rewritten)) throw new AssertionError("cached bytes differed across PID dirs");
        }

        // 2) Same-named nested jar with DIFFERENT content must NEVER collide with jar1's cache entry.
        Path pid3 = Files.createDirectories(root.resolve("decaf-nested-3003"));
        Path jarDifferent = pid3.resolve("nested.jar");
        makeMultiJar(jarDifferent, new String[] {"nestedprobe/Base.class", "nestedprobe/Caller.class"},
                new byte[][] {declared, caller});
        try (var l3 = new Loader(new String[] {jarDifferent.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u3 = l3.findResource("nestedprobe/Caller.class");
            byte[] passThrough = l3.transform(caller, u3);
            if (l3.cacheHits != 0) {
                throw new AssertionError("different content in same-named jar must miss, got hits=" + l3.cacheHits);
            }
            if (!Arrays.equals(passThrough, caller)) {
                throw new AssertionError("same-named jar with declared exists() must not get rewritten bytes");
            }
        }
        // Re-check jar1's cache entry is still intact and hits cleanly.
        try (var l1Again = new Loader(new String[] {jar1.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u1 = l1Again.findResource("nestedprobe/Caller.class");
            byte[] hit = l1Again.transform(caller, u1);
            if (l1Again.cacheHits != 1 || !Arrays.equals(hit, rewritten)) {
                throw new AssertionError("original jar cache entry corrupted by same-named jar");
            }
        }

        // 3) Two same-named jars with different content in the SAME pack get distinct JarCache objects.
        URL uA = new URL("jar:" + jar1.toUri().toURL().toExternalForm() + "!/nestedprobe/Caller.class");
        URL uB = new URL("jar:" + jarDifferent.toUri().toURL().toExternalForm() + "!/nestedprobe/Caller.class");
        var inputs = new ClassInputs(n -> null);
        var packCache = new RewriteCache(inputs, facts,
                new URL[] {jar1.toUri().toURL(), jarDifferent.toUri().toURL()},
                ModClassLoader.class, "");
        RewriteCache.JarCache jcA = packCache.forClass(RewriteCache.key(uA, null));
        RewriteCache.JarCache jcB = packCache.forClass(RewriteCache.key(uB, null));
        if (jcA == null || jcB == null || jcA == jcB) {
            throw new AssertionError("same-named jars with different content must have distinct JarCaches");
        }
        byte[] payA = "payload-A".getBytes(StandardCharsets.UTF_8);
        byte[] payB = "payload-B".getBytes(StandardCharsets.UTF_8);
        jcA.store(RewriteCache.key(uA, null), Set.of(), caller, payA);
        jcB.store(RewriteCache.key(uB, null), Set.of(), caller, payB);
        packCache.releaseMemory();
        var packReload = new RewriteCache(new ClassInputs(n -> null), facts,
                new URL[] {jar1.toUri().toURL(), jarDifferent.toUri().toURL()},
                ModClassLoader.class, "");
        byte[] gotA = packReload.forClass(RewriteCache.key(uA, null)).lookup(RewriteCache.key(uA, null), caller);
        byte[] gotB = packReload.forClass(RewriteCache.key(uB, null)).lookup(RewriteCache.key(uB, null), caller);
        if (!Arrays.equals(gotA, payA) || !Arrays.equals(gotB, payB)) {
            throw new AssertionError("same-named jars in same pack collided in cache");
        }
    }

    @SuppressWarnings("deprecation")
    private static void checkWovenVsUnwovenAndReleaseThenStore(Path root) throws Exception {
        Path facts = Files.writeString(root.resolve("facts-woven"), "");
        Path d1 = Files.createDirectories(root.resolve("woven-pid-1"));
        Path d2 = Files.createDirectories(root.resolve("woven-pid-2"));
        Path jar1 = d1.resolve("mod.jar");
        Path jar2 = d2.resolve("mod.jar");
        byte[] origA = "orig-A".getBytes(StandardCharsets.UTF_8);
        byte[] origB = "orig-B".getBytes(StandardCharsets.UTF_8);
        makeMultiJar(jar1, new String[] {"w/A.class", "w/B.class"}, new byte[][] {origA, origB});
        Files.copy(jar1, jar2);

        URL u1A = new URL("jar:" + jar1.toUri().toURL().toExternalForm() + "!/w/A.class");
        URL u1B = new URL("jar:" + jar1.toUri().toURL().toExternalForm() + "!/w/B.class");
        URL u2A = new URL("jar:" + jar2.toUri().toURL().toExternalForm() + "!/w/A.class");
        URL u2B = new URL("jar:" + jar2.toUri().toURL().toExternalForm() + "!/w/B.class");

        byte[] unwovenOut = "rewritten-unwoven-A".getBytes(StandardCharsets.UTF_8);
        byte[] woven1In = "woven-input-1".getBytes(StandardCharsets.UTF_8);
        byte[] woven1Out = "rewritten-woven-1".getBytes(StandardCharsets.UTF_8);
        byte[] woven2In = "woven-input-2".getBytes(StandardCharsets.UTF_8);
        byte[] woven2Out = "rewritten-woven-2".getBytes(StandardCharsets.UTF_8);
        byte[] outB = "rewritten-B".getBytes(StandardCharsets.UTF_8);

        String kUnwoven1 = RewriteCache.key(u1A, null);
        String kWoven1a = kUnwoven1 + "\nmixin " + ClassInputs.digest(woven1In);
        String kWoven1b = kUnwoven1 + "\nmixin " + ClassInputs.digest(woven2In);
        String kB1 = RewriteCache.key(u1B, null);

        var cache1 = new RewriteCache(new ClassInputs(n -> null), facts,
                new URL[] {jar1.toUri().toURL()}, ModClassLoader.class, "ctx");
        var jc1 = cache1.forClass(kUnwoven1);
        jc1.store(kUnwoven1, Set.of(), origA, unwovenOut);
        jc1.store(kWoven1a, Set.of(), woven1In, woven1Out);
        // releaseMemory() flushes {unwoven, woven1} and clears in-memory entries (loaded = false).
        cache1.releaseMemory();
        // Subsequent store() on the SAME cache must reload prior entries before writing so none are lost.
        jc1.store(kWoven1b, Set.of(), woven2In, woven2Out);
        jc1.store(kB1, Set.of(), origB, outB);
        cache1.releaseMemory();

        // Reload in a fresh RewriteCache from a DIFFERENT PID directory (jar2) and verify all 4 entries.
        String kUnwoven2 = RewriteCache.key(u2A, null);
        String kWoven2a = kUnwoven2 + "\nmixin " + ClassInputs.digest(woven1In);
        String kWoven2b = kUnwoven2 + "\nmixin " + ClassInputs.digest(woven2In);
        String kB2 = RewriteCache.key(u2B, null);

        var cache2 = new RewriteCache(new ClassInputs(n -> null), facts,
                new URL[] {jar2.toUri().toURL()}, ModClassLoader.class, "ctx");
        var jc2 = cache2.forClass(kUnwoven2);
        if (!Arrays.equals(jc2.lookup(kUnwoven2, origA), unwovenOut)) {
            throw new AssertionError("unwoven entry missing or overwritten after releaseMemory()+store()");
        }
        if (!Arrays.equals(jc2.lookup(kWoven2a, woven1In), woven1Out)) {
            throw new AssertionError("woven1 entry missing or collided after releaseMemory()+store()");
        }
        if (!Arrays.equals(jc2.lookup(kWoven2b, woven2In), woven2Out)) {
            throw new AssertionError("woven2 entry missing after releaseMemory()+store()");
        }
        if (!Arrays.equals(jc2.lookup(kB2, origB), outB)) {
            throw new AssertionError("post-release store() entry B missing");
        }
    }

    @SuppressWarnings("deprecation")
    private static void checkConcurrentForSource(Path root) throws Exception {
        Path concDir = Files.createDirectories(root.resolve("concurrent-cache"));
        Path facts = Files.writeString(concDir.resolve("facts"), "");
        int nJars = 24;
        URL[] urls = new URL[nJars];
        URL[] entryUrls = new URL[nJars];
        URL[] unknownUrls = new URL[nJars];
        for (int i = 0; i < nJars; i++) {
            Path p = concDir.resolve("m" + i + ".jar");
            makeJar(p, "c/M" + i + ".class", ("m" + i).getBytes(StandardCharsets.UTF_8));
            urls[i] = p.toUri().toURL();
            entryUrls[i] = new URL("jar:" + urls[i].toExternalForm() + "!/c/M" + i + ".class");
            unknownUrls[i] = new URL("jar:file:/nonexistent/other-" + i + ".jar!/c/X" + i + ".class");
        }
        var inputs = new ClassInputs(name -> {
            if (name.startsWith("c/M") && name.endsWith(".class")) {
                int idx = Integer.parseInt(name.substring(3, name.length() - 6));
                return entryUrls[idx];
            }
            return null;
        });
        var cache = new RewriteCache(inputs, facts, urls, ModClassLoader.class, "");
        int nThreads = 8;
        var start = new CountDownLatch(1);
        var failure = new AtomicReference<Throwable>();
        Thread[] threads = new Thread[nThreads];
        for (int t = 0; t < nThreads; t++) {
            final int tid = t;
            threads[t] = new Thread(() -> {
                try {
                    start.await();
                    for (int iter = 0; iter < 400; iter++) {
                        int idx = (iter + tid * 7) % nJars;
                        var prev = inputs.begin();
                        try {
                            byte[] b = inputs.bytes("c/M" + idx);
                            if (b == null) throw new AssertionError("missing bytes for c/M" + idx);
                        } finally {
                            inputs.end(prev);
                        }
                        if (cache.forClass(RewriteCache.key(entryUrls[idx], null)) == null) {
                            throw new AssertionError("expected JarCache for local jar " + idx);
                        }
                        if (cache.forClass(RewriteCache.key(unknownUrls[idx], null)) != null) {
                            throw new AssertionError("expected null JarCache for unknown jar " + idx);
                        }
                    }
                } catch (Throwable err) {
                    failure.compareAndSet(null, err);
                }
            }, "rewrite-cache-worker-" + t);
            threads[t].start();
        }
        start.countDown();
        for (Thread th : threads) th.join();
        if (failure.get() != null) {
            throw new AssertionError("concurrent RewriteCache.forSource failed", failure.get());
        }
    }

    private static void checkLazyShimFieldsAndWeakParent(Path root) throws Exception {
        Path shimDir = Files.createDirectories(root.resolve("shim-fields"));
        String digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        var cf = ClassFile.of();
        ClassDesc shimDesc = ClassDesc.of("shimprobe.BaseShim");
        byte[] shimBytes = cf.build(shimDesc, cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC)
                .withMethodBody("tick", MethodTypeDesc.of(CD_void), ClassFile.ACC_PUBLIC,
                        code -> code.return_()));
        byte[] callerBytes = cf.build(ClassDesc.of("shimprobe.Caller"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC)
                .withMethodBody("run", MethodTypeDesc.of(CD_void, shimDesc),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(shimDesc, "tick",
                                MethodTypeDesc.of(CD_void)).return_()));
        String indexText = "C shimprobe/BaseShim\nI shimprobe/IfaceShim\nD shimprobe/BaseShim#tick()V\n";
        Path shimJar = shimDir.resolve("shims.jar");
        makeMultiJar(shimJar,
                new String[] {"META-INF/decaf/shims/" + digest, "shimprobe/BaseShim.class"},
                new byte[][] {indexText.getBytes(StandardCharsets.UTF_8), shimBytes});
        InvokeInstruction tickCall = cf.parse(callerBytes).methods().getFirst().code().orElseThrow()
                .elementStream().filter(InvokeInstruction.class::isInstance)
                .map(InvokeInstruction.class::cast).findFirst().orElseThrow();

        // 1) Lazy load, clear, and reload of ShimFields.Index.classes and .overridden.
        try (var parent = new URLClassLoader(new URL[] {shimJar.toUri().toURL()}, null)) {
            ShimFields.Index idx = ShimFields.index(parent, digest);
            if (idx.hasClasses() || idx.hasOverridden()) {
                throw new AssertionError("ShimFields.Index tables must be loaded lazily");
            }
            if (!Boolean.FALSE.equals(idx.classes().get("shimprobe/BaseShim"))
                    || !Boolean.TRUE.equals(idx.classes().get("shimprobe/IfaceShim"))) {
                throw new AssertionError("unexpected ShimFields classes map: " + idx.classes());
            }
            if (!idx.hasClasses() || idx.hasOverridden()) {
                throw new AssertionError("only classes map should be loaded before routedOwner()");
            }
            var inputs = new ClassInputs(parent::getResource);
            var sf = new ShimFields(parent, parent, inputs, idx);
            String routed = sf.routedOwner(tickCall);
            if (!"shimprobe/BaseShim".equals(routed)) {
                throw new AssertionError("expected routedOwner=shimprobe/BaseShim, got " + routed);
            }
            if (!idx.hasOverridden()) {
                throw new AssertionError("overridden set should be loaded after routedOwner()");
            }
            sf.clearTransientCaches();
            if (idx.hasClasses() || idx.hasOverridden()) {
                throw new AssertionError("clearTransientCaches() must clear classes and overridden tables");
            }
            String reloaded = sf.routedOwner(tickCall);
            if (!"shimprobe/BaseShim".equals(reloaded) || !idx.hasOverridden()) {
                throw new AssertionError("overridden set failed to reload after clear: " + reloaded);
            }

            // 2) WeakHashMap entry must NOT be strongly retained by ShimFields.Index.
            WeakReference<?>[] refs = createWeakShimParent(shimJar, digest);
            for (int i = 0; i < 30 && (refs[0].get() != null || refs[1].get() != null); i++) {
                byte[] pressure = new byte[1 << 20];
                if (pressure.length == 0) break;
                System.gc();
                // Access INDEXES so WeakHashMap expunges stale entries once the key is cleared.
                ShimFields.index(parent, digest);
                Thread.sleep(10);
            }
            if (refs[0].get() != null || refs[1].get() != null) {
                throw new AssertionError("ShimFields.INDEXES strongly retained parent ClassLoader: parent="
                        + refs[0].get() + ", index=" + refs[1].get());
            }
        }
    }

    private static WeakReference<?>[] createWeakShimParent(Path shimJar, String digest) throws Exception {
        URLClassLoader tempParent = new URLClassLoader(new URL[] {shimJar.toUri().toURL()}, null);
        ShimFields.Index idx = ShimFields.index(tempParent, digest);
        if (!idx.overridden(tempParent).contains("shimprobe/BaseShim#tick()V")) {
            throw new AssertionError("temp parent failed to load overridden");
        }
        tempParent.close();
        return new WeakReference<?>[] {new WeakReference<>(tempParent), new WeakReference<>(idx)};
    }

    /**
     * M1 regression: a jar that lies about a STORED entry's CRC in its zip headers keeps the exact
     * same JarIndex fingerprint and .jarcache filename as v1 while delivering different class bytes.
     * RewriteCache must hash the actual original class bytes on lookup and treat a mismatch as a
     * miss, rewriting the new bytes rather than returning a stale UNCHANGED or rewritten entry.
     */
    private static void checkSpoofedCrcMisses(Path root) throws Exception {
        Path dir = Files.createDirectories(root.resolve("spoof-crc"));
        Path facts = Files.writeString(dir.resolve("facts"), "");
        var cf = ClassFile.of();
        ClassDesc victim = ClassDesc.of("spoof.Victim");
        ClassDesc fileDesc = ClassDesc.of("java.io.File");
        var methodType = MethodTypeDesc.of(CD_boolean, fileDesc);

        byte[] benign0 = buildVictim(cf, victim, methodType, fileDesc, false, "A");
        byte[] gated0 = buildVictim(cf, victim, methodType, fileDesc, true, "A");
        int padBenign = Math.max(0, gated0.length - benign0.length);
        int padGated = Math.max(0, benign0.length - gated0.length);
        byte[] benign = buildVictim(cf, victim, methodType, fileDesc, false, "A".repeat(1 + padBenign));
        byte[] gated = buildVictim(cf, victim, methodType, fileDesc, true, "A".repeat(1 + padGated));
        if (benign.length != gated.length) {
            throw new AssertionError("expected equal class lengths, got " + benign.length + " vs " + gated.length);
        }

        // 1) Warm the cache with benign v1 (stored as UNCHANGED).
        Path v1 = dir.resolve("mod-v1.jar");
        makeStoredJar(v1, "spoof/Victim.class", benign);
        long v1Crc = crcOf(benign);
        try (var l1 = new Loader(new String[] {v1.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u = l1.findResource("spoof/Victim.class");
            byte[] raw = readUrl(u);
            byte[] out = l1.transform(raw, u);
            if (l1.cacheHits != 0 || !Arrays.equals(out, benign)) {
                throw new AssertionError("expected cold UNCHANGED pass-through for v1, hits=" + l1.cacheHits);
            }
        }
        // Confirm normal warm hit on untouched v1.
        try (var l1Warm = new Loader(new String[] {v1.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u = l1Warm.findResource("spoof/Victim.class");
            byte[] raw = readUrl(u);
            byte[] out = l1Warm.transform(raw, u);
            if (l1Warm.cacheHits != 1 || !Arrays.equals(out, benign)) {
                throw new AssertionError("expected warm hit for untouched v1, hits=" + l1Warm.cacheHits);
            }
        }

        // 2) Craft v2 with gated bytecode (calls File.exists) but spoof its zip CRC to v1's CRC.
        // Same total file size, same entry size, same claimed CRC -> identical JarIndex fingerprint.
        Path v2 = dir.resolve("mod-v2.jar");
        makeStoredJar(v2, "spoof/Victim.class", gated);
        patchZipCrc(v2, crcOf(gated), v1Crc);
        if (Files.size(v2) != Files.size(v1)) {
            throw new AssertionError("spoofed jar size must match v1: " + Files.size(v2) + " vs " + Files.size(v1));
        }
        try (var jf = new JarFile(v2.toFile(), false)) {
            JarEntry entry = jf.getJarEntry("spoof/Victim.class");
            if (entry.getCrc() != v1Crc || entry.getSize() != benign.length) {
                throw new AssertionError("spoofed central-directory metadata mismatch");
            }
            byte[] readBack = jf.getInputStream(entry).readAllBytes();
            if (!Arrays.equals(readBack, gated)) {
                throw new AssertionError("expected STORED entry to deliver gated bytes despite spoofed CRC");
            }
        }
        byte[] rewrittenGated;
        try (var l2 = new Loader(new String[] {v2.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u = l2.findResource("spoof/Victim.class");
            byte[] raw = readUrl(u);
            rewrittenGated = l2.transform(raw, u);
            if (l2.cacheHits != 0) {
                throw new AssertionError("spoofed-CRC v2 must miss the UNCHANGED cache entry, got hits=" + l2.cacheHits);
            }
            if (Arrays.equals(rewrittenGated, gated)) {
                throw new AssertionError("spoofed-CRC v2 bypassed sandbox rewrite (File.exists left unrewritten)");
            }
        }

        // 3) Reverse case: now the cache file holds rewrittenGated for (v1Crc). Loading v1 (benign)
        // must also miss the rewritten entry rather than serving stale rewrittenGated bytes.
        try (var l3 = new Loader(new String[] {v1.toString()}, facts.toString(),
                CacheProbe.class.getClassLoader())) {
            URL u = l3.findResource("spoof/Victim.class");
            byte[] raw = readUrl(u);
            byte[] out = l3.transform(raw, u);
            if (l3.cacheHits != 0 || !Arrays.equals(out, benign)) {
                throw new AssertionError("v1 after spoofed v2 must miss stale rewritten entry, hits=" + l3.cacheHits);
            }
        }
    }

    private static byte[] buildVictim(ClassFile cf, ClassDesc victim, MethodTypeDesc methodType,
            ClassDesc fileDesc, boolean callExists, String sourceFile) {
        return cf.build(victim, cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC)
                .with(SourceFileAttribute.of(sourceFile))
                .withMethodBody("check", methodType, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                    if (callExists) {
                        code.aload(0)
                                .invokevirtual(fileDesc, "exists", MethodTypeDesc.of(CD_boolean))
                                .ireturn();
                    } else {
                        code.iconst_0().ireturn();
                    }
                }));
    }

    private static long crcOf(byte[] bytes) {
        var crc = new CRC32();
        crc.update(bytes);
        return crc.getValue();
    }

    private static byte[] readUrl(URL url) throws Exception {
        try (var in = url.openStream()) {
            return in.readAllBytes();
        }
    }

    private static void makeStoredJar(Path file, String entryName, byte[] payload) throws Exception {
        try (var jar = new JarOutputStream(Files.newOutputStream(file))) {
            var entry = new JarEntry(entryName);
            entry.setMethod(ZipEntry.STORED);
            entry.setSize(payload.length);
            entry.setCompressedSize(payload.length);
            entry.setCrc(crcOf(payload));
            entry.setTime(0L);
            jar.putNextEntry(entry);
            jar.write(payload);
            jar.closeEntry();
        }
    }

    /** Overwrite the 4-byte little-endian CRC32 in both Local File Header and Central Directory. */
    private static void patchZipCrc(Path file, long oldCrc, long newCrc) throws Exception {
        byte[] zip = Files.readAllBytes(file);
        int patched = 0;
        for (int i = 0; i + 30 <= zip.length; i++) {
            int sig = (zip[i] & 0xFF) | ((zip[i + 1] & 0xFF) << 8)
                    | ((zip[i + 2] & 0xFF) << 16) | ((zip[i + 3] & 0xFF) << 24);
            int crcOff = sig == 0x04034b50 ? i + 14 : (sig == 0x02014b50 ? i + 16 : -1);
            if (crcOff >= 0 && crcOff + 4 <= zip.length) {
                long found = Integer.toUnsignedLong(
                        (zip[crcOff] & 0xFF) | ((zip[crcOff + 1] & 0xFF) << 8)
                        | ((zip[crcOff + 2] & 0xFF) << 16) | ((zip[crcOff + 3] & 0xFF) << 24));
                if (found == oldCrc) {
                    zip[crcOff] = (byte) (newCrc & 0xFF);
                    zip[crcOff + 1] = (byte) ((newCrc >>> 8) & 0xFF);
                    zip[crcOff + 2] = (byte) ((newCrc >>> 16) & 0xFF);
                    zip[crcOff + 3] = (byte) ((newCrc >>> 24) & 0xFF);
                    patched++;
                }
            }
        }
        if (patched != 2) {
            throw new AssertionError("expected to patch 2 zip CRC headers (LFH + CDH), patched " + patched);
        }
        Files.write(file, zip);
    }

    private static void makeMultiJar(Path file, String[] names, byte[][] payloads) throws Exception {
        try (var jar = new JarOutputStream(Files.newOutputStream(file))) {
            for (int i = 0; i < names.length; i++) {
                jar.putNextEntry(new JarEntry(names[i]));
                jar.write(payloads[i]);
                jar.closeEntry();
            }
        }
    }
}
