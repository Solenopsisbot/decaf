package decaf.rt.real.swap;

import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandles;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;

/**
 * The few operations on raw fields {@link Guard} needs, over the JDK's own {@code Unsafe}. The
 * public one warns on first use, which a launch would show. This class's only implementation is
 * made at run time, because {@code javac --release} hides the internal type.
 *
 * <p>The package {@code jdk.internal.misc} must be exported to this class's module first:
 * {@link SwapAgent} does it through {@code Instrumentation}.
 */
abstract class Memory {
    abstract int getInt(Object o, long at);

    abstract void putInt(Object o, long at, int v);

    abstract void putBoolean(Object o, long at, boolean v);

    abstract void putByte(Object o, long at, byte v);

    abstract void putChar(Object o, long at, char v);

    abstract void putShort(Object o, long at, short v);

    abstract void putLong(Object o, long at, long v);

    abstract void putFloat(Object o, long at, float v);

    abstract void putDouble(Object o, long at, double v);

    abstract boolean compareAndSetInt(Object o, long at, int from, int to);

    abstract Object getReference(Object o, long at);

    abstract void putReference(Object o, long at, Object v);

    abstract long objectFieldOffset(Field f);

    abstract long objectFieldOffset(Class<?> c, String name);

    abstract Object staticFieldBase(Field f);

    abstract long staticFieldOffset(Field f);

    abstract void ensureClassInitialized(Class<?> c);

    abstract Object allocateInstance(Class<?> c) throws InstantiationException;

    static Memory make() {
        ClassDesc unsafe = ClassDesc.of("jdk.internal.misc.Unsafe");
        ClassDesc base = ClassDesc.of(Memory.class.getName());
        ClassDesc self = ClassDesc.of(Memory.class.getName() + "$Jdk");
        byte[] b = ClassFile.of().build(self, cb -> {
            cb.withFlags(ClassFile.ACC_FINAL).withSuperclass(base);
            cb.withField("U", unsafe, ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC | ClassFile.ACC_FINAL);
            cb.withMethodBody("<clinit>", ConstantDescs.MTD_void, ClassFile.ACC_STATIC, c -> c
                .invokestatic(unsafe, "getUnsafe", MethodTypeDesc.of(unsafe)).putstatic(self, "U", unsafe).return_());
            cb.withMethodBody("<init>", ConstantDescs.MTD_void, 0, c -> c
                .aload(0).invokespecial(base, "<init>", ConstantDescs.MTD_void).return_());
            for (Method m : Memory.class.getDeclaredMethods()) {
                if (!Modifier.isAbstract(m.getModifiers())) continue;
                MethodTypeDesc t = MethodTypeDesc.ofDescriptor(
                    java.lang.invoke.MethodType.methodType(m.getReturnType(), m.getParameterTypes()).descriptorString());
                cb.withMethodBody(m.getName(), t, ClassFile.ACC_FINAL, c -> {
                    c.getstatic(self, "U", unsafe);
                    for (int i = 0; i < t.parameterCount(); i++) {
                        c.loadLocal(java.lang.classfile.TypeKind.from(t.parameterType(i)), c.parameterSlot(i));
                    }
                    c.invokevirtual(unsafe, m.getName(), t).return_(java.lang.classfile.TypeKind.from(t.returnType()));
                });
            }
        });
        try {
            var made = MethodHandles.lookup().defineClass(b).getDeclaredConstructor();
            return (Memory) made.newInstance();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException("no access to the JDK's memory operations", e);
        }
    }
}
