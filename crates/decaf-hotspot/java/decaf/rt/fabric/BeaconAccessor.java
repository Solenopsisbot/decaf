package decaf.rt.fabric;

import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;

/**
 * Friends &amp; Foes' static {@code @Accessor}s of the two effect tables of {@code BeaconBlockEntity}.
 * Mixin selects the interface and generates its real proxies, as for {@link StaticInvoker}. Each
 * proxy calls a synthetic method that Mixin would add to the target, which a parent shim cannot
 * acquire. Only that call is replaced, with the bridge call that keeps the tables
 * ({@code bridge/beacon_effects.rs}).
 *
 * <p>The interface is known by its digest. Its three methods are {@code @Mutable} setters of both
 * fields and a getter of {@code VALID_EFFECTS} (javap of 5.0.6).
 */
final class BeaconAccessor {
    static final String MIXIN = "com/faboslav/friendsandfoes/common/mixin/BeaconBlockEntityAccessor";
    static final String TARGET = "net/minecraft/world/level/block/entity/BeaconBlockEntity";
    private static final String DIGEST = "929d91c35eb3ffa2816d1ca1ec11d004fa4ce99f24bd4d52747c2ca127f498cd";
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");

    private BeaconAccessor() {}

    /** Whether this is the pinned mixin's place. The caller checks its owner, its target and its bytes. */
    static boolean named(String mod, String config, String name) {
        return mod.equals("friendsandfoes") && config.equals("friendsandfoes-common.mixins.json")
                && name.equals(MIXIN.replace('/', '.'));
    }

    static boolean pinned(byte[] mixin) {
        return DIGEST.equals(decaf.rt.sandbox.AsyncFiles.digest(mixin));
    }

    static boolean proxyCall(InvokeInstruction call) {
        return call.opcode() == Opcode.INVOKESTATIC && call.owner().asInternalName().equals(TARGET)
                && call.name().stringValue().contains("_$md$");
    }

    /** Replace the proxy's {@code call} in {@code source} ({@code class#method}). False for any other call. */
    static boolean emit(CodeBuilder code, InvokeInstruction call, String source, int siteOffset) {
        if (!proxyCall(call) || !source.startsWith(MIXIN + "#")) return false;
        // A getter calls immediately. Each static setter first loads its one reference
        // argument from slot zero (aload_0), so the call begins one byte later.
        if (siteOffset != (call.type().stringValue().startsWith("()") ? 0 : 1)) return false;
        switch (source.substring(MIXIN.length() + 1) + call.type().stringValue()) {
            case "friendsandfoes$setBeaconEffects(Ljava/util/List;)V" -> put(code, false, source);
            case "friendsandfoes$setValidEffects(Ljava/util/Set;)V" -> put(code, true, source);
            case "friendsandfoes$getValidEffects()Ljava/util/Set;" ->
                    code.invokestatic(BRIDGE, "validBeaconEffects", MethodTypeDesc.ofDescriptor("()Ljava/lang/Object;"))
                            .checkcast(ClassDesc.of("java.util.Set"));
            default -> {
                return false;
            }
        }
        return true;
    }

    private static void put(CodeBuilder code, boolean valid, String source) {
        code.loadConstant(valid ? 1 : 0).ldc(source).invokestatic(BRIDGE, "putBeaconEffects",
                MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;ZLjava/lang/String;)V"));
    }
}
