package realmem;

import java.lang.classfile.*;
import java.lang.classfile.instruction.*;
import java.lang.constant.*;
import java.lang.instrument.*;
import java.lang.reflect.AccessFlag;
import java.security.ProtectionDomain;
import java.util.*;
import java.util.jar.JarFile;

/**
 * Measurement and memory-release agent for the real-startup prototype.
 * Hooks:
 *  - FabricLoaderImpl.invokeEntrypoints (entrypoint outcomes + optional server-end)
 *  - net.minecraft.server.Main.main right before DedicatedServerSettings (post-freeze)
 *  - jdk.nio.zipfs.ZipFileSystem (only when zipfs/all/ladder op is enabled):
 *    removes ACC_FINAL from cen and injects transparent lazy reload in beginRead()/iteratorOf().
 */
public final class RealMemAgent {
    static final ClassDesc HOOK = ClassDesc.of("realmem.Hook");
    static final ClassDesc S = ConstantDescs.CD_String;
    static final ClassDesc O = ConstantDescs.CD_Object;
    static final ClassDesc T = ConstantDescs.CD_Throwable;
    static final ClassDesc V = ConstantDescs.CD_void;
    static final ClassDesc Z = ConstantDescs.CD_boolean;

    public static void premain(String args, Instrumentation inst) throws Exception {
        String[] parts = args.split(",", 3);
        String bootJar = parts[0];
        String runDir = parts[1];
        String ops = parts.length > 2 ? parts[2] : "none";

        inst.appendToBootstrapClassLoaderSearch(new JarFile(bootJar));
        Class<?> hook = Class.forName("realmem.Hook", true, null);
        Module hookMod = hook.getModule();
        Module agentMod = RealMemAgent.class.getModule();

        // Open JDK internals needed for safe post-startup releases without requiring CLI --add-opens.
        Module base = Object.class.getModule();
        inst.redefineModule(base,
            Set.of(hookMod),
            Map.of(),
            Map.of(
                "jdk.internal.loader", Set.of(agentMod),
                "sun.net.www.protocol.jar", Set.of(agentMod),
                "java.net", Set.of(agentMod)
            ),
            Set.of(),
            Map.of());
        ModuleLayer.boot().findModule("jdk.zipfs").ifPresent(zipfs ->
            inst.redefineModule(zipfs,
                Set.of(hookMod),
                Map.of(),
                Map.of("jdk.nio.zipfs", Set.of(agentMod, hookMod)),
                Set.of(),
                Map.of()));

        var start = hook.getDeclaredMethod("start", String.class, String.class);
        start.setAccessible(true);
        start.invoke(null, runDir, ops);

        hook.getField("onPostFreeze").set(null, (Runnable) () -> MemOps.onPostFreeze(inst, runDir, ops));
        hook.getField("zipFsReloader").set(null,
            (java.util.function.BiConsumer<Object, Boolean>) RealMemHelper::ensureZipFsLoaded);

        boolean enableZipFsHook = hasOp(ops, "zipfs") || hasOp(ops, "all") || hasOp(ops, "ladder") || hasOp(ops, "dp-opt");

        inst.addTransformer(new ClassFileTransformer() {
            @Override
            public byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
                try {
                    if ("net/fabricmc/loader/impl/FabricLoaderImpl".equals(n)) {
                        return rewriteLoader(b);
                    }
                    if ("net/minecraft/server/Main".equals(n)) {
                        return rewriteMain(b, l);
                    }
                    if (enableZipFsHook && "jdk/nio/zipfs/ZipFileSystem".equals(n)) {
                        byte[] out = rewriteZipFileSystem(b);
                        Hook.zipFsHookInstalled = true;
                        return out;
                    }
                } catch (Throwable t) {
                    t.printStackTrace();
                }
                return null;
            }
        });
    }

    static boolean hasOp(String ops, String name) {
        if (ops == null || ops.isEmpty() || "none".equals(ops)) return false;
        for (String p : ops.split("\\+")) {
            if (p.equals(name)) return true;
        }
        return false;
    }

    static byte[] rewriteZipFileSystem(byte[] b) {
        ClassFile cf = ClassFile.of();
        int[] hits = new int[3]; // [0]=cen field, [1]=beginRead, [2]=iteratorOf
        byte[] out = cf.transformClass(cf.parse(b), (cb, e) -> {
            if (e instanceof FieldModel fm && fm.fieldName().equalsString("cen")) {
                hits[0]++;
                int flags = fm.flags().flagsMask() & ~AccessFlag.FINAL.mask();
                cb.withField(fm.fieldName(), fm.fieldType(), fb -> {
                    fb.withFlags(flags);
                    for (FieldElement fe : fm) {
                        if (!(fe instanceof AccessFlags)) fb.with(fe);
                    }
                });
                return;
            }
            if (e instanceof MethodModel m && m.methodName().equalsString("beginRead")) {
                hits[1]++;
                cb.transformMethod(m, MethodTransform.transformingCode((c, ce) -> {
                    if (ce instanceof ReturnInstruction) {
                        c.aload(0);
                        c.iconst_0();
                        c.invokestatic(HOOK, "ensureZipFs", MethodTypeDesc.of(V, O, Z));
                    }
                    c.with(ce);
                }));
                return;
            }
            if (e instanceof MethodModel m && m.methodName().equalsString("iteratorOf")) {
                hits[2]++;
                cb.transformMethod(m, MethodTransform.transformingCode((c, ce) -> {
                    c.with(ce);
                    if (ce instanceof InvokeInstruction i && i.name().equalsString("ensureOpen")) {
                        c.aload(0);
                        c.iconst_1();
                        c.invokestatic(HOOK, "ensureZipFs", MethodTypeDesc.of(V, O, Z));
                    }
                }));
                return;
            }
            cb.with(e);
        });
        if (hits[0] != 1 || hits[1] != 1 || hits[2] != 1) {
            throw new IllegalStateException("unexpected ZipFileSystem shape: " + Arrays.toString(hits));
        }
        return out;
    }

    static byte[] rewriteLoader(byte[] b) {
        ClassFile cf = ClassFile.of();
        int[] hits = new int[3];
        byte[] out = cf.transformClass(cf.parse(b), (cb, e) -> {
            if (!(e instanceof MethodModel m) || !m.methodName().equalsString("invokeEntrypoints")) {
                cb.with(e);
                return;
            }
            cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                boolean first = true;

                @Override
                public void accept(CodeBuilder c, CodeElement ce) {
                    if (first) {
                        first = false;
                        c.aload(1);
                        c.invokestatic(HOOK, "stage", MethodTypeDesc.of(V, S));
                    }
                    if (ce instanceof InvokeInstruction i) {
                        if (i.name().equalsString("getEntrypoint")) {
                            hits[0]++;
                            c.dup();
                            c.aload(1);
                            c.swap();
                            c.invokestatic(HOOK, "begin", MethodTypeDesc.of(V, S, O));
                        }
                        if (i.name().equalsString("gatherExceptions")) {
                            hits[2]++;
                            c.aload(8);
                            c.invokestatic(HOOK, "fail", MethodTypeDesc.of(V, T));
                        }
                        c.with(ce);
                        if (i.name().equalsString("accept")) {
                            hits[1]++;
                            c.invokestatic(HOOK, "ok", MethodTypeDesc.of(V));
                        }
                        return;
                    }
                    if (ce instanceof ReturnInstruction) {
                        c.aload(1);
                        c.invokestatic(HOOK, "stageDone", MethodTypeDesc.of(V, S));
                    }
                    c.with(ce);
                }
            }));
        });
        if (hits[0] != 1 || hits[1] != 1 || hits[2] != 1) {
            throw new IllegalStateException("unexpected FabricLoaderImpl.invokeEntrypoints shape: "
                + hits[0] + "," + hits[1] + "," + hits[2]);
        }
        return out;
    }

    static byte[] rewriteMain(byte[] b, ClassLoader loader) {
        ClassHierarchyResolver resolver = ClassHierarchyResolver.ofResourceParsing(
                loader != null ? loader : ClassLoader.getSystemClassLoader())
            .orElse(cd -> ClassHierarchyResolver.ClassHierarchyInfo.ofClass(ConstantDescs.CD_Object));
        ClassFile cf = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(resolver));
        int[] hits = new int[1];
        byte[] out = cf.transformClass(cf.parse(b), (cb, e) -> {
            if (!(e instanceof MethodModel m) || !m.methodName().equalsString("main")) {
                cb.with(e);
                return;
            }
            cb.transformMethod(m, MethodTransform.transformingCode((c, ce) -> {
                if (ce instanceof NewObjectInstruction ni
                    && ni.className().asInternalName().equals("net/minecraft/server/dedicated/DedicatedServerSettings")) {
                    hits[0]++;
                    Label cont = c.newLabel();
                    c.invokestatic(HOOK, "postFreeze", MethodTypeDesc.of(Z));
                    c.ifeq(cont);
                    c.return_();
                    c.labelBinding(cont);
                }
                c.with(ce);
            }));
        });
        if (hits[0] != 1) {
            throw new IllegalStateException("unexpected Main.main shape: DedicatedServerSettings hits=" + hits[0]);
        }
        return out;
    }
}
