package decaf.rt;

import static java.lang.constant.ConstantDescs.*;
import static decaf.rt.SpikeShimGen.BRIDGE;

import java.lang.classfile.CodeBuilder;
import java.lang.classfile.TypeKind;
import java.lang.constant.*;
import java.util.Arrays;

/** H2's id/long native ABI. The spike bridge remains usable until both halves are installed. */
final class BridgeLanes {
    private static final boolean AVAILABLE = available();
    private static final MethodTypeDesc HANDLE = MethodTypeDesc.of(CD_long, CD_Object);
    private static final ClassDesc REFERENCE = ClassDesc.of("java.lang.ref.Reference");

    /** Whether generated stubs use the lanes. `build.py --abi boxed` sets
     * `decaf.shimgen.abi=boxed` to keep every stub on the boxed `Bridge.call` ABI, the ABI
     * of the pinned releases (docs/hotspot/shims.md, "Pinned releases"), even when this
     * tree's Bridge has the lanes. */
    static boolean enabled() { return AVAILABLE; }

    private static boolean available() {
        if ("boxed".equals(System.getProperty("decaf.shimgen.abi"))) return false;
        try {
            Bridge.class.getMethod("linkHandle", Object.class);
            Bridge.class.getMethod("linkReceiver", Object.class);
            for (int n = 0; n <= 3; n++) {
                Class<?>[] params = new Class<?>[n + 2];
                Arrays.fill(params, long.class);
                params[0] = int.class;
                if (Bridge.class.getMethod("invoke" + n, params).getReturnType() != long.class
                        || Bridge.class.getMethod("object" + n, params).getReturnType() != Object.class)
                    return false;
            }
            return true;
        } catch (NoSuchMethodException e) { return false; }
    }

    static void route(CodeBuilder code, int id) {
        code.loadConstant(id).invokestatic(ClassDesc.of("decaf.rt.SymbolicCall"), "route", MethodTypeDesc.of(CD_int, CD_int));
    }

    static boolean emit(CodeBuilder c, int id, boolean instance, MethodTypeDesc mt) {
        return emit(c, id, instance, false, mt);
    }

    static boolean emit(CodeBuilder c, int id, boolean instance, boolean constructor, MethodTypeDesc mt) {
        int n = mt.parameterCount();
        if (!AVAILABLE || n > 3) return false;
        boolean hasReferences = instance || mt.parameterList().stream().anyMatch(p -> !p.isPrimitive());
        var start = hasReferences ? c.newBoundLabel() : null;
        route(c, id);
        if (instance) c.aload(0).invokestatic(BRIDGE, constructor ? "linkReceiver" : "linkHandle", HANDLE);
        else c.lconst_0();
        int slot = instance ? 1 : 0;
        for (ClassDesc p : mt.parameterList()) {
            var kind = TypeKind.from(p);
            c.loadLocal(kind, slot);
            if (!p.isPrimitive()) c.invokestatic(BRIDGE, "linkHandle", HANDLE);
            else switch (p.descriptorString()) {
                case "J" -> {}
                case "F" -> c.invokestatic(CD_Float, "floatToRawIntBits", MethodTypeDesc.of(CD_int, CD_float)).i2l();
                case "D" -> c.invokestatic(CD_Double, "doubleToRawLongBits", MethodTypeDesc.of(CD_long, CD_double));
                default -> c.i2l();
            }
            slot += kind.slotSize();
        }
        ClassDesc ret = mt.returnType();
        ClassDesc[] params = new ClassDesc[n + 2];
        Arrays.fill(params, CD_long);
        params[0] = CD_int;
        c.invokestatic(BRIDGE, (ret.isPrimitive() ? "invoke" : "object") + n,
                MethodTypeDesc.of(ret.isPrimitive() ? CD_long : CD_Object, params));
        var end = hasReferences ? c.newBoundLabel() : null;
        if (hasReferences) fenceArguments(c, instance, mt);
        if (!ret.isPrimitive()) c.checkcast(ret).areturn();
        else switch (ret.descriptorString()) {
            case "V" -> c.pop2().return_();
            case "J" -> c.lreturn();
            case "F" -> c.l2i().invokestatic(CD_Float, "intBitsToFloat", MethodTypeDesc.of(CD_float, CD_int)).freturn();
            case "D" -> c.invokestatic(CD_Double, "longBitsToDouble", MethodTypeDesc.of(CD_double, CD_long)).dreturn();
            default -> c.l2i().ireturn();
        }
        if (hasReferences) {
            var handler = c.newBoundLabel();
            c.exceptionCatchAll(start, end, handler);
            fenceArguments(c, instance, mt);
            c.athrow();
        }
        return true;
    }

    private static void fenceArguments(CodeBuilder c, boolean instance, MethodTypeDesc mt) {
        if (instance) fence(c, 0);
        int slot = instance ? 1 : 0;
        for (ClassDesc p : mt.parameterList()) {
            if (!p.isPrimitive()) fence(c, slot);
            slot += TypeKind.from(p).slotSize();
        }
    }

    private static void fence(CodeBuilder c, int slot) {
        c.aload(slot).invokestatic(REFERENCE, "reachabilityFence", MethodTypeDesc.of(CD_void, CD_Object));
    }
}
