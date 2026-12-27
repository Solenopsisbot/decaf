package decaf.rt;

import java.lang.classfile.ClassFile;
import java.lang.constant.*;
import java.lang.invoke.MethodHandles;
import static java.lang.constant.ConstantDescs.*;

final class LaneProbe {
    static void verify() throws Exception {
        var fp = MethodTypeDesc.of(CD_double, CD_float, CD_double, CD_Object);
        var ref = MethodTypeDesc.of(CD_String, CD_long, CD_Object);
        byte[] bytes = ClassFile.of().build(ClassDesc.of("decaf.rt.GeneratedLanes"), cb -> {
            cb.withMethodBody("fp", fp, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                if (!BridgeLanes.emit(code, 27, false, fp)) throw new AssertionError("missing lane ABI");
            });
            cb.withMethodBody("ref", ref, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                if (!BridgeLanes.emit(code, 29, false, ref)) throw new AssertionError("missing lane ABI");
            });
        });
        var probe = MethodHandles.lookup().defineClass(bytes);
        if (!(Double.valueOf(-13.5).equals(probe.getMethod("fp", float.class, double.class, Object.class)
                .invoke(null, -0.0f, -7.25, "ref")))) throw new AssertionError("floating-point lanes");
        if (!"real reference".equals(probe.getMethod("ref", long.class, Object.class).invoke(null, -9L, null)))
            throw new AssertionError("object lanes");
    }
}
