package decaf.rt.real.swap;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;

/**
 * Stands for Mixin: changes {@code Thing.spin} in memory, before the swap's transform sees it, and
 * adds a field with its getter and setter. {@code Loom} gets a changed constructor.
 */
public final class Weave {
    public static void premain(String args, Instrumentation inst) {
        inst.addTransformer(new ClassFileTransformer() {
            @Override public byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
                if ("g/Loom".equals(n)) return idle(b, "<init>", ClassTransform.ACCEPT_ALL);
                if (!"g/Thing".equals(n)) return null;
                ClassDesc thing = ClassDesc.of("g.Thing");
                ClassDesc i = ConstantDescs.CD_int;
                return idle(b, "spin", ClassTransform.endHandler(cb -> cb
                    .withField("mod$extra", i, ClassFile.ACC_PRIVATE)
                    .withMethodBody("mod$extra", MethodTypeDesc.of(i), ClassFile.ACC_PUBLIC,
                        x -> x.aload(0).getfield(thing, "mod$extra", i).ireturn())
                    .withMethodBody("mod$extra", MethodTypeDesc.of(ConstantDescs.CD_void, i), ClassFile.ACC_PUBLIC,
                        x -> x.aload(0).iload(1).putfield(thing, "mod$extra", i).return_())));
            }
        });
    }

    /** The class with one instruction more at the start of a method. */
    private static byte[] idle(byte[] b, String method, ClassTransform before) {
        ClassFile cf = ClassFile.of();
        return cf.transformClass(cf.parse(b), before.andThen((cb, e) -> {
            if (e instanceof MethodModel m && m.methodName().equalsString(method)) {
                cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                    @Override public void atStart(CodeBuilder x) {
                        x.nop();
                    }

                    @Override public void accept(CodeBuilder x, CodeElement e) {
                        x.with(e);
                    }
                }));
            } else {
                cb.with(e);
            }
        }));
    }
}
