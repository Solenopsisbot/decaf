package decaf.rt.real.swap;

import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;

/** Stands for Mixin: changes {@code Thing.spin} in memory, before the swap's transform sees it. */
public final class Weave {
    public static void premain(String args, Instrumentation inst) {
        inst.addTransformer(new ClassFileTransformer() {
            @Override public byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
                if (!"g/Thing".equals(n)) return null;
                ClassFile cf = ClassFile.of();
                return cf.transformClass(cf.parse(b), (cb, e) -> {
                    if (e instanceof MethodModel m && m.methodName().equalsString("spin")) {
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
                });
            }
        });
    }
}
