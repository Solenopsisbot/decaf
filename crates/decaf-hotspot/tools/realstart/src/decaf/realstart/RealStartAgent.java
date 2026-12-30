package decaf.realstart;

import java.lang.classfile.*;
import java.lang.classfile.instruction.*;
import java.lang.constant.*;
import java.lang.instrument.*;
import java.lang.reflect.AccessFlag;
import java.security.ProtectionDomain;
import java.util.jar.JarFile;

/**
 * -javaagent launcher option for safe real-startup optimisations:
 *   -javaagent:realstart-agent.jar=<path-to-realstart-boot.jar>
 *
 * Controlled via system properties:
 *   -Ddecaf.realstart.fastMixinLookup=true     O(1) MixinProcessor.couldTransformClass index
 *   -Ddecaf.realstart.wovenCache=<file>        Cryptographically verified Mixin woven-class cache
 *   -Ddecaf.realstart.jarIndex=true            Parallel O(1) JarUrlIndex for Knot DynamicURLClassLoader
 *   -Ddecaf.realstart.verifyDigestOut=<file>   Log SHA-256 of every class defined by KnotClassLoader
 *   -Ddecaf.realstart.stats=true               Print hit/miss/fallback counters at shutdown
 */
public final class RealStartAgent {
    private static final ClassDesc RT = ClassDesc.of("decaf.realstart.RealStartRuntime");
    private static final ClassDesc PEND = ClassDesc.of("decaf.realstart.RealStartRuntime$PendingCacheLookup");
    private static final ClassDesc URL_CD = ClassDesc.of("java.net.URL");
    private static final ClassDesc URL_ARR = ClassDesc.ofDescriptor("[Ljava/net/URL;");
    private static final ClassDesc BA = ClassDesc.ofDescriptor("[B");
    private static final ClassDesc O = ConstantDescs.CD_Object;
    private static final ClassDesc S = ConstantDescs.CD_String;
    private static final ClassDesc V = ConstantDescs.CD_void;
    private static final ClassDesc I = ConstantDescs.CD_int;
    private static final ClassDesc Z = ConstantDescs.CD_boolean;

    public static void premain(String args, Instrumentation inst) throws Exception {
        if (args != null && !args.isBlank()) {
            inst.appendToBootstrapClassLoaderSearch(new JarFile(args.trim()));
        }
        Class<?> rt = Class.forName("decaf.realstart.RealStartRuntime", true, null);
        rt.getMethod("init").invoke(null);

        final boolean fastMixin = Boolean.getBoolean("decaf.realstart.fastMixinLookup");
        final boolean wovenCache = System.getProperty("decaf.realstart.wovenCache") != null
                && !System.getProperty("decaf.realstart.wovenCache").isBlank();
        final boolean jarIndex = Boolean.getBoolean("decaf.realstart.jarIndex");
        final boolean shapeCache = (Boolean) rt.getField("shapeCacheEnabled").get(null);
        final boolean verifyDigests = System.getProperty("decaf.realstart.verifyDigestOut") != null
                && !System.getProperty("decaf.realstart.verifyDigestOut").isBlank();

        if (!fastMixin && !wovenCache && !jarIndex && !shapeCache && !verifyDigests) {
            return; // off by default -> zero transformation overhead
        }

        inst.addTransformer(new ClassFileTransformer() {
            @Override
            public byte[] transform(ClassLoader loader, String name, Class<?> cls, ProtectionDomain pd, byte[] bytes) {
                if (name == null || bytes == null) return null;
                try {
                    if (fastMixin && "org/spongepowered/asm/mixin/transformer/MixinProcessor".equals(name)) {
                        return transformMixinProcessor(bytes);
                    }
                    if (wovenCache && "org/spongepowered/asm/mixin/transformer/MixinTransformer".equals(name)) {
                        return transformMixinTransformer(bytes);
                    }
                    if (jarIndex && "net/fabricmc/loader/impl/launch/knot/KnotClassLoader$DynamicURLClassLoader".equals(name)) {
                        return transformDynamicUrlClassLoader(bytes);
                    }
                    if (shapeCache && name.startsWith("net/minecraft/world/level/block/SupportType$")) {
                        int typeIdx = switch (name) {
                            case "net/minecraft/world/level/block/SupportType$1" -> 0;
                            case "net/minecraft/world/level/block/SupportType$2" -> 1;
                            case "net/minecraft/world/level/block/SupportType$3" -> 2;
                            default -> -1;
                        };
                        if (typeIdx >= 0) return transformSupportType(bytes, typeIdx);
                    }
                    if (verifyDigests && "net/fabricmc/loader/impl/launch/knot/KnotClassLoader".equals(name)) {
                        return transformKnotClassLoader(bytes);
                    }
                } catch (Throwable t) {
                    System.err.println("[realstart] transform failed for " + name + ": " + t);
                    t.printStackTrace();
                }
                return null;
            }
        });
    }

    static byte[] transformMixinProcessor(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(bytes), (cb, el) -> {
            if (!(el instanceof MethodModel m)
                    || !m.methodName().equalsString("couldTransformClass")
                    || m.code().isEmpty()) {
                cb.with(el);
                return;
            }
            cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                @Override
                public void atStart(CodeBuilder c) {
                    // int r = RealStartRuntime.fastCouldTransform(this, env, transformedName);
                    // if (r >= 0) return r != 0;
                    int rSlot = c.allocateLocal(TypeKind.INT);
                    Label fallthrough = c.newLabel();
                    c.aload(0);
                    c.aload(1);
                    c.aload(2);
                    c.invokestatic(RT, "fastCouldTransform", MethodTypeDesc.of(I, O, O, S));
                    c.dup();
                    c.istore(rSlot);
                    c.iflt(fallthrough);
                    c.iload(rSlot);
                    c.ireturn();
                    c.labelBinding(fallthrough);
                }

                @Override
                public void accept(CodeBuilder c, CodeElement ce) {
                    c.with(ce);
                }
            }));
        });
    }

    static byte[] transformMixinTransformer(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(bytes), (cb, el) -> {
            // Hook public synchronized byte[] transformClass(MixinEnvironment, String, byte[])
            if (!(el instanceof MethodModel m)
                    || !m.methodName().equalsString("transformClass")
                    || !m.methodType().equalsString("(Lorg/spongepowered/asm/mixin/MixinEnvironment;Ljava/lang/String;[B)[B")
                    || m.code().isEmpty()) {
                cb.with(el);
                return;
            }
            cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                int pendSlot;

                @Override
                public void atStart(CodeBuilder c) {
                    // PendingCacheLookup p = RealStartRuntime.beforeTransform(this, env, name, basicClass);
                    // byte[] hit = RealStartRuntime.getCachedBytes(p);
                    // if (hit != null) return hit;
                    pendSlot = c.allocateLocal(TypeKind.REFERENCE);
                    int hitSlot = c.allocateLocal(TypeKind.REFERENCE);
                    Label miss = c.newLabel();
                    c.aload(0);
                    c.aload(1);
                    c.aload(2);
                    c.aload(3);
                    c.invokestatic(RT, "beforeTransform", MethodTypeDesc.of(PEND, O, O, S, BA));
                    c.dup();
                    c.astore(pendSlot);
                    c.invokestatic(RT, "getCachedBytes", MethodTypeDesc.of(BA, PEND));
                    c.dup();
                    c.astore(hitSlot);
                    c.ifnull(miss);
                    c.aload(hitSlot);
                    c.areturn();
                    c.labelBinding(miss);
                }

                @Override
                public void accept(CodeBuilder c, CodeElement ce) {
                    if (ce instanceof ReturnInstruction) {
                        // Top of stack is byte[] result; record on miss before returning
                        int outSlot = c.allocateLocal(TypeKind.REFERENCE);
                        c.dup();
                        c.astore(outSlot);
                        c.aload(pendSlot);
                        c.aload(3);
                        c.aload(outSlot);
                        c.invokestatic(RT, "afterTransform", MethodTypeDesc.of(V, PEND, BA, BA));
                    }
                    c.with(ce);
                }
            }));
        });
    }

    static byte[] transformDynamicUrlClassLoader(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        ClassModel cm = cf.parse(bytes);
        return cf.transformClass(cm, new ClassTransform() {
            boolean hasFindResource = false;

            @Override
            public void accept(ClassBuilder cb, ClassElement el) {
                if (el instanceof MethodModel m && m.code().isPresent()) {
                    String mn = m.methodName().stringValue();
                    if (mn.equals("<init>") && m.methodType().equalsString("([Ljava/net/URL;)V")) {
                        cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                            @Override
                            public void accept(CodeBuilder c, CodeElement ce) {
                                if (ce instanceof ReturnInstruction) {
                                    c.aload(0);
                                    c.aload(1);
                                    c.invokestatic(RT, "onUrlLoaderInit", MethodTypeDesc.of(V, O, URL_ARR));
                                }
                                c.with(ce);
                            }
                        }));
                        return;
                    }
                    if (mn.equals("addURL") && m.methodType().equalsString("(Ljava/net/URL;)V")) {
                        cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                            @Override
                            public void accept(CodeBuilder c, CodeElement ce) {
                                if (ce instanceof ReturnInstruction) {
                                    c.aload(0);
                                    c.aload(1);
                                    c.invokestatic(RT, "onUrlLoaderAddUrl", MethodTypeDesc.of(V, O, URL_CD));
                                }
                                c.with(ce);
                            }
                        }));
                        return;
                    }
                    if (mn.equals("findResource") && m.methodType().equalsString("(Ljava/lang/String;)Ljava/net/URL;")) {
                        hasFindResource = true;
                    }
                }
                cb.with(el);
            }

            @Override
            public void atEnd(ClassBuilder cb) {
                if (!hasFindResource) {
                    cb.withMethodBody("findResource", MethodTypeDesc.of(URL_CD, S),
                            AccessFlag.PUBLIC.mask(), c -> {
                                Label fallback = c.newLabel();
                                Label notAbsent = c.newLabel();
                                c.aload(0);
                                c.aload(1);
                                c.invokestatic(RT, "onUrlLoaderFindResource", MethodTypeDesc.of(URL_CD, O, S));
                                c.dup();
                                c.astore(2);
                                c.ifnull(fallback);
                                c.aload(2);
                                c.invokestatic(RT, "isAbsentSentinel", MethodTypeDesc.of(Z, URL_CD));
                                c.ifeq(notAbsent);
                                c.aconst_null();
                                c.areturn();
                                c.labelBinding(notAbsent);
                                c.aload(2);
                                c.areturn();
                                c.labelBinding(fallback);
                                c.aload(0);
                                c.aload(1);
                                c.invokespecial(ClassDesc.of("java.net.URLClassLoader"), "findResource",
                                        MethodTypeDesc.of(URL_CD, S));
                                c.areturn();
                            });
                }
            }
        });
    }

    /**
     * Wraps SupportType${1,2,3}.isSupporting(BlockState, BlockGetter, BlockPos, Direction)
     * strictly AFTER the call to BlockState.getBlockSupportShape(BlockGetter, BlockPos)
     * returns the VoxelShape, so every mod virtual override still runs identically.
     */
    static byte[] transformSupportType(byte[] bytes, int typeIdx) {
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(bytes), (cb, el) -> {
            if (!(el instanceof MethodModel m)
                    || !m.methodName().equalsString("isSupporting")
                    || m.code().isEmpty()) {
                cb.with(el);
                return;
            }
            cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                int shapeSlot;
                boolean hooked = false;

                @Override
                public void atStart(CodeBuilder c) {
                    shapeSlot = c.allocateLocal(TypeKind.REFERENCE);
                    c.aconst_null();
                    c.astore(shapeSlot);
                }

                @Override
                public void accept(CodeBuilder c, CodeElement ce) {
                    if (!hooked && ce instanceof InvokeInstruction inv
                            && inv.name().equalsString("getBlockSupportShape")) {
                        hooked = true;
                        c.with(ce);
                        // Stack top is now VoxelShape returned by state.getBlockSupportShape(level, pos)
                        int hitSlot = c.allocateLocal(TypeKind.INT);
                        Label miss = c.newLabel();
                        c.dup();
                        c.astore(shapeSlot);
                        c.dup();
                        c.loadConstant(typeIdx);
                        c.aload(4); // Direction
                        c.invokestatic(RT, "lookupSupport", MethodTypeDesc.of(I, O, I, O));
                        c.dup();
                        c.istore(hitSlot);
                        c.iflt(miss);
                        c.pop(); // pop VoxelShape
                        c.iload(hitSlot);
                        c.ireturn();
                        c.labelBinding(miss);
                        return;
                    }
                    if (hooked && ce instanceof ReturnInstruction) {
                        // Stack top is boolean (int 0/1) result; store and return it
                        int resSlot = c.allocateLocal(TypeKind.INT);
                        c.istore(resSlot);
                        c.aload(shapeSlot);
                        c.loadConstant(typeIdx);
                        c.aload(4);
                        c.iload(resSlot);
                        c.invokestatic(RT, "storeSupport", MethodTypeDesc.of(Z, O, I, O, Z));
                        c.ireturn();
                        return;
                    }
                    c.with(ce);
                }
            }));
        });
    }

    static byte[] transformKnotClassLoader(byte[] bytes) {
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(bytes), (cb, el) -> {
            if (!(el instanceof MethodModel m)
                    || !m.methodName().equalsString("defineClassFwd")
                    || m.code().isEmpty()) {
                cb.with(el);
                return;
            }
            cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                @Override
                public void atStart(CodeBuilder c) {
                    // defineClassFwd(String name, byte[] b, int off, int len, CodeSource cs)
                    c.aload(1);
                    c.aload(2);
                    c.iload(3);
                    c.iload(4);
                    c.invokestatic(RT, "recordDefinedClass", MethodTypeDesc.of(V, S, BA, I, I));
                }

                @Override
                public void accept(CodeBuilder c, CodeElement ce) {
                    c.with(ce);
                }
            }));
        });
    }
}
