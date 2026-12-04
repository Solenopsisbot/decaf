package decaf.rt;

import static java.lang.constant.ConstantDescs.CD_boolean;
import static java.lang.constant.ConstantDescs.CD_long;

import java.lang.classfile.ClassFile;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.jar.JarEntry;
import java.util.jar.JarOutputStream;

public final class CacheProbe {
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
        } finally {
            if (old == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", old);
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
        var longResult = MethodTypeDesc.of(CD_long);
        byte[] caller = classFile.build(ClassDesc.of("cacheprobe.Clock"), cb -> cb
                .withMethodBody("call", longResult, ClassFile.ACC_STATIC,
                        code -> code.invokestatic(ClassDesc.of("java.lang.System"), "currentTimeMillis",
                                longResult).lreturn()));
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
        try (var loader = new ModClassLoader(new String[] {mod.toString()}, facts.toString(), CacheProbe.class.getClassLoader())) {
            byte[] bytes = loader.transform(caller);
            if (loader.cacheHits != hits) throw new AssertionError("cache hits " + loader.cacheHits + " != " + hits);
            return bytes;
        }
    }
}
