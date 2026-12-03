package decaf.rt;

import static java.lang.constant.ConstantDescs.CD_boolean;
import static java.lang.constant.ConstantDescs.CD_long;

import java.lang.classfile.ClassFile;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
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

    private static byte[] transform(Path mod, Path facts, byte[] caller, int hits) throws Exception {
        try (var loader = new ModClassLoader(new String[] {mod.toString()}, facts.toString(), CacheProbe.class.getClassLoader())) {
            byte[] bytes = loader.transform(caller);
            if (loader.cacheHits != hits) throw new AssertionError("cache hits " + loader.cacheHits + " != " + hits);
            return bytes;
        }
    }
}
