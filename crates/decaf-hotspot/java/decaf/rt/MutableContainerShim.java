package decaf.rt;

import java.lang.classfile.ClassBuilder;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

/** The two list constructors in 26.3, also modelled by horizon-native-java's mutable_container.
 * A mod subclass reads this protected field through its own class's constant-pool owner.
 * Its backing list must be the actual Java argument, including the caller's object identity. */
final class MutableContainerShim {
    static final String SIMPLE = "net/minecraft/world/item/component/SimpleMutableContainer";
    static final String GROWABLE = "net/minecraft/world/item/component/GrowableMutableContainer";
    static final ClassDesc LIST = ClassDesc.of("java.util.List");
    static final MethodTypeDesc CTOR = MethodTypeDesc.of(CD_void, LIST);

    static boolean applies(String owner) {
        return owner.equals(SIMPLE) || owner.equals(GROWABLE);
    }

    static void declare(ClassBuilder cb, String owner) {
        if (owner.equals(SIMPLE)) {
            var simple = ClassDesc.ofInternalName(SIMPLE);
            cb.withField("items", LIST, ACC_PROTECTED | ACC_FINAL);
            cb.withMethodBody(INIT_NAME, CTOR, ACC_PUBLIC, code -> code
                    .aload(0).invokespecial(CD_Object, INIT_NAME, MTD_void)
                    .aload(0).aload(1).putfield(simple, "items", LIST).return_());
        } else if (owner.equals(GROWABLE)) {
            cb.withMethodBody(INIT_NAME, CTOR, ACC_PUBLIC, code -> code
                    .aload(0).aload(1).invokespecial(ClassDesc.ofInternalName(SIMPLE), INIT_NAME, CTOR)
                    .return_());
        }
    }
}
