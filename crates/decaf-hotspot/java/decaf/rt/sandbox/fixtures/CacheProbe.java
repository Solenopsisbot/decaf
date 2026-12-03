package decaf.rt;

import static java.lang.constant.ConstantDescs.CD_boolean;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

public final class CacheProbe {
    public static void check(String scratch) throws Exception {
        Path root = Files.createDirectory(Path.of(scratch, "cache-probe"));
        Path first = Files.createDirectories(root.resolve("first/cacheprobe")).getParent();
        Path second = Files.createDirectories(root.resolve("second/cacheprobe")).getParent();
        Path facts = Files.writeString(root.resolve("facts"), "");
        ClassDesc base = ClassDesc.of("cacheprobe.Base");
        ClassFile classFile = ClassFile.of();
        Files.write(first.resolve("cacheprobe/Base.class"),
                classFile.build(base, cb -> cb.withSuperclass(ClassDesc.of("java.io.File"))));
        Files.write(second.resolve("cacheprobe/Base.class"), classFile.build(base, cb -> cb
                .withSuperclass(ClassDesc.of("java.io.File"))
                .withMethodBody("exists", MethodTypeDesc.of(CD_boolean), ClassFile.ACC_PUBLIC,
                        code -> code.iconst_1().ireturn())));
        byte[] caller = classFile.build(ClassDesc.of("cacheprobe.Caller"), cb -> cb
                .withMethodBody("call", MethodTypeDesc.of(CD_boolean, base), ClassFile.ACC_STATIC,
                        code -> code.aload(0).invokevirtual(base, "exists",
                                MethodTypeDesc.of(CD_boolean)).ireturn()));
        String old = System.setProperty("decaf.rewrite.cache", root.resolve("entries").toString());
        try {
            byte[] initial = transform(first, facts, caller, 0);
            if (Arrays.equals(initial, caller)) throw new AssertionError("inherited File.exists must rewrite");
            if (!Arrays.equals(initial, transform(first, facts, caller, 1))) throw new AssertionError("warm cache");
            Path payload;
            try (var files = Files.list(root.resolve("entries"))) {
                payload = files.filter(p -> p.toString().endsWith(".idx")).findFirst().orElseThrow();
            }
            Files.write(payload, new byte[] {1, 2, 3});
            if (!Arrays.equals(initial, transform(first, facts, caller, 0))) throw new AssertionError("damaged cache");
            if (!Arrays.equals(caller, transform(second, facts, caller, 0))) throw new AssertionError("changed supertype");
            if (!Arrays.equals(caller, transform(second, facts, caller, 1))) throw new AssertionError("cached pass-through");
            Files.writeString(facts, "\n");
            if (!Arrays.equals(caller, transform(second, facts, caller, 0))) throw new AssertionError("changed facts");
        } finally {
            if (old == null) System.clearProperty("decaf.rewrite.cache");
            else System.setProperty("decaf.rewrite.cache", old);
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
