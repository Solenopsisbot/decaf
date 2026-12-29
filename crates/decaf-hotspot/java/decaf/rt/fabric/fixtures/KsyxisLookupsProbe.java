package decaf.rt.fabric;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.util.HashSet;

/**
 * {@link KsyxisLookups}' own rules: which question is the plugin's, and which end is the reviewed
 * one. What needs a launch (the caller's bytes, the shims, the search path) is in {@code
 * tests/ksyxis_lookups.rs}.
 */
public final class KsyxisLookupsProbe {
    private static final String OWNER = "org/spongepowered/asm/service/IClassBytecodeProvider";
    private static final String DESC = "(Ljava/lang/String;ZI)Lorg/objectweb/asm/tree/ClassNode;";
    private static final String FOUND = "net.minecraft.server.MinecraftServer";
    private static final String MISSED = "net.minecraft.entity.Entity";
    private static int checks;

    private static void check(boolean got, boolean want, String what) {
        if (got != want) throw new AssertionError(what + ": got " + got);
        checks++;
    }

    private static boolean asked(Object... args) {
        return KsyxisLookups.question(OWNER, "getClassNode", DESC, args);
    }

    /** An instance of a class with only the node's name. */
    private static Object node() throws Exception {
        String name = "org.objectweb.asm.tree.ClassNode";
        byte[] bytes = ClassFile.of().build(ClassDesc.of(name), type -> type.withMethodBody("<init>",
                java.lang.constant.ConstantDescs.MTD_void, ClassFile.ACC_PUBLIC, code -> code.aload(0)
                        .invokespecial(java.lang.constant.ConstantDescs.CD_Object, "<init>",
                                java.lang.constant.ConstantDescs.MTD_void).return_())
                .withFlags(ClassFile.ACC_PUBLIC));
        return new ClassLoader(null) {
            Class<?> define() { return defineClass(name, bytes, 0, bytes.length); }
        }.define().getConstructor().newInstance();
    }

    public static void main(String[] args) throws Exception {
        Object self = new Object();
        var all = new HashSet<>(KsyxisLookups.PRESENT);
        all.addAll(KsyxisLookups.ABSENT);
        check(all.size() == 21 && KsyxisLookups.PRESENT.size() == 4, true, "21 names, 4 of them found");
        for (String name : all) check(asked(self, name, false, 7), true, name);

        for (Object name : new Object[] {"net.minecraft.client.Minecraft", "net.minecraft.world.entity.Entity",
                "net/minecraft/server/MinecraftServer", "/" + FOUND, "net.minecraft..server.MinecraftServer",
                FOUND + " ", FOUND + ".class", "[L" + FOUND + ";", FOUND.toLowerCase(), "", null, 7}) {
            check(asked(self, name, false, 7), false, "name " + name);
        }
        check(asked(self, FOUND, true, 7), false, "transformers");
        for (int flags : new int[] {0, 1, 3, 5, 15}) check(asked(self, FOUND, false, flags), false, "flags " + flags);
        check(asked(self, FOUND, false), false, "no reader flags");
        check(asked(self, FOUND, null, 7), false, "an operand nobody can read");
        Object[] exact = {self, FOUND, false, 7};
        check(KsyxisLookups.question("net/fabricmc/loader/impl/launch/knot/MixinServiceKnot", "getClassNode", DESC, exact),
                false, "the service's own member");
        check(KsyxisLookups.question(OWNER, "getClassBytes", DESC, exact), false, "another member");
        check(KsyxisLookups.question(OWNER, "getClassNode", "(Ljava/lang/String;Z)Lorg/objectweb/asm/tree/ClassNode;", exact),
                false, "another overload");
        check(KsyxisLookups.asks(KsyxisLookupsProbe.class, OWNER, "getClassNode", DESC, exact), false, "another caller");
        check(KsyxisLookups.supplied(FOUND), false, "no launch");

        Object node = node();
        var missing = new ClassNotFoundException(MISSED);
        check(KsyxisLookups.answered(FOUND, node, null), true, "found");
        check(KsyxisLookups.answered(MISSED, null, missing), true, "missing");
        check(KsyxisLookups.answered(FOUND, null, missing), false, "a present class was not found");
        check(KsyxisLookups.answered(MISSED, node, null), false, "an absent class was found");
        check(KsyxisLookups.answered(FOUND, null, null), false, "null");
        check(KsyxisLookups.answered(FOUND, new Object(), null), false, "no node");
        check(KsyxisLookups.answered("net.minecraft.Other", null, missing), false, "a name nobody reviewed");
        for (Throwable other : new Throwable[] {new java.io.IOException(), new NoClassDefFoundError(),
                new IllegalArgumentException(), new ClassNotFoundException() {}}) {
            check(KsyxisLookups.answered(MISSED, null, other), false, other.toString());
            check(KsyxisLookups.answered(FOUND, null, other), false, other.toString());
        }
        System.out.println(checks + " checks passed");
    }
}
