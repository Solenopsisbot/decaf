package decaf.rt.fabric;

import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;

/**
 * Friends &amp; Foes' static {@code @Accessor}s of {@code GiveGiftToHero.GIFTS}, routed as
 * {@link BeaconAccessor} routes the beacon's: the proxy's call of the synthetic target method
 * becomes the bridge call that keeps the map ({@code bridge/villager_gifts.rs}).
 *
 * <p>The interface is known by its digest. It has a getter and a {@code @Mutable} setter of the
 * one field, and nothing else (javap of 5.0.6).
 */
final class GiftAccessor {
    static final String MIXIN = "com/faboslav/friendsandfoes/common/mixin/GiveGiftToHeroAccessor";
    static final String TARGET = "net/minecraft/world/entity/ai/behavior/GiveGiftToHero";
    private static final String DIGEST = "b191aa97d7a0aae8280e316c7987a606c5d143a54eea64424e1d5b317436c16c";
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");

    private GiftAccessor() {}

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
        // The getter calls at once. The setter first loads its argument (aload_0, one byte).
        switch (source.substring(MIXIN.length() + 1) + call.type().stringValue()) {
            case "friendsandfoes$getGifts()Ljava/util/Map;" -> {
                if (siteOffset != 0) return false;
                code.invokestatic(BRIDGE, "villagerGifts", MethodTypeDesc.ofDescriptor("()Ljava/lang/Object;"))
                        .checkcast(ClassDesc.of("java.util.Map"));
            }
            case "friendsandfoes$setGifts(Ljava/util/Map;)V" -> {
                if (siteOffset != 1) return false;
                code.ldc(source).invokestatic(BRIDGE, "putVillagerGifts",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/String;)V"));
            }
            default -> {
                return false;
            }
        }
        return true;
    }
}
