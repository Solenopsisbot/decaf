package decaf.rt.real.swap;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.nio.file.Path;
import java.security.ProtectionDomain;
import java.util.Map;
import java.util.Set;

/**
 * Registers the transform before the loader defines its first class.
 *
 * <p>The jar must be on the boot path ({@code Boot-Class-Path} in its manifest, or
 * {@code -Xbootclasspath/a}), because classes of every loader call {@link Guard}.
 *
 * <p>Options: {@code versionFile,gameJar,cacheFile}.
 */
public final class SwapAgent {
    private SwapAgent() {}

    public static void premain(String args, Instrumentation inst) throws Exception {
        String[] a = args.split(",");
        install(inst, WorldTable.load(Path.of(a[0]), Path.of(a[1]), a.length > 2 ? Path.of(a[2]) : null));
    }

    /** One call before Knot defines a class. After the last entrypoint, call {@link Guard#stop}. */
    public static void install(Instrumentation inst, WorldTable table) throws Exception {
        if (SwapAgent.class.getClassLoader() != null) throw new IllegalStateException("not on the boot path");
        Module boot = SwapAgent.class.getModule();
        Module base = Object.class.getModule();
        inst.redefineModule(base, Set.of(boot), Map.of("jdk.internal.misc", Set.of(boot)), Map.of(), Set.of(), Map.of());
        Rewriter.start(table);
        warm();
        hideMark(inst);
        inst.addTransformer(new ClassFileTransformer() {
            @Override public byte[] transform(ClassLoader loader, String name, Class<?> c, ProtectionDomain d, byte[] b) {
                if (loader == null || loader == ClassLoader.getPlatformClassLoader() || name == null) return null;
                try {
                    return Rewriter.transform(loader, name, b);
                } catch (Throwable t) {
                    // The JVM would define the class as it was and say nothing.
                    Guard.uncovered("transform of " + name + " failed: " + t);
                    return null;
                }
            }
        });
    }

    /** Loads what a transform needs now, not from inside another class's definition. */
    private static void warm() {
        Guard.counts();
        Rewriter.hidden(ClassFile.of().build(ClassDesc.of("decaf.Warm"), cb -> cb.withFlags(ClassFile.ACC_PUBLIC)));
    }

    /** {@code Class.getDeclaredFields} drops the mark, as it drops fields the JDK hides. */
    private static void hideMark(Instrumentation inst) throws Exception {
        Class<?> reflection = Class.forName("jdk.internal.reflect.Reflection", false, null);
        ClassDesc guard = ClassDesc.of(Guard.class.getName());
        ClassDesc fields = ClassDesc.of("java.lang.reflect.Field").arrayType();
        boolean[] done = new boolean[1];
        ClassFileTransformer once = new ClassFileTransformer() {
            @Override public byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
                if (c != reflection) return null;
                ClassFile cf = ClassFile.of();
                ClassModel m = cf.parse(b);
                return cf.transformClass(m, (cb, e) -> {
                    if (e instanceof MethodModel mm && mm.methodName().equalsString("filterFields")) {
                        cb.transformMethod(mm, MethodTransform.transformingCode(new CodeTransform() {
                            @Override public void atStart(CodeBuilder x) {
                                x.aload(1).invokestatic(guard, "strip", MethodTypeDesc.of(fields, fields)).astore(1);
                                done[0] = true;
                            }

                            @Override public void accept(CodeBuilder x, CodeElement e) {
                                x.with(e);
                            }
                        }));
                    } else {
                        cb.with(e);
                    }
                });
            }
        };
        inst.addTransformer(once, true);
        try {
            inst.retransformClasses(reflection);
        } finally {
            inst.removeTransformer(once);
        }
        if (!done[0]) throw new IllegalStateException("this JDK filters reflected fields elsewhere");
    }
}
