package decaf.rt;

import java.util.Map;

/**
 * The attack and break listeners that keep no {@code ItemStack} they read, for {@code bridge/stack_window.rs}.
 *
 * <p>For an attack, only {@code KUtil.onAttackEntity} of Kiwi-mc26.3-Fabric-26.3.2.jar. Its bytecode, whole:
 * {@code getItem()}'s stack goes straight to {@code isEmpty()} (offsets 15, 18).
 * {@code getItemInHand(hand)}'s is stored in local 6, loaded once, and is the receiver of
 * {@code is(Object)} (42 to 52). Neither is stored in a field or an array, returned, thrown,
 * captured or passed as an argument. Both methods are Decaf's shims, which hand nothing to a mod.
 *
 * <p>For a break, only {@code BlockBreakListener} of FallingTree-26.3-25.jar. {@link #BREAKER} is
 * that class and every class of the jar's common and Fabric code that names an {@code ItemStack}
 * or FallingTree's {@code IItemStack}, so no other can handle one as such. In their bytecode the
 * only field that holds a stack is {@code ItemStackWrapper.raw}, and the wrapper itself is only
 * ever a local, an argument, a capture of a stream's lambda that has run by the time its method
 * returns, or the field of a {@code ToolDamageHandler} that is itself a local. None goes into a
 * static, a collection, or a field of a handler that outlives the call. The game's methods that
 * take one are Decaf's shims.
 */
public final class StackCallbacks {
    private StackCallbacks() {}

    private static final String OWNER = "snownee.kiwi.util.KUtil";
    private static final String SHA256 = "e0489ff4b6ea262dfabfcb51325cf91877dc281a092bb0b3c1b7ae3dda92d2ca";
    private static final String SOURCE = "snownee/kiwi/Kiwi#onInitialize";
    private static final String CALLBACK = "net.fabricmc.fabric.api.event.player.AttackEntityCallback";
    private static final String METHOD = "onAttackEntity";
    private static final String DESC = "(Lnet/minecraft/world/entity/player/Player;Lnet/minecraft/world/level/Level;"
            + "Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/entity/Entity;"
            + "Lnet/minecraft/world/phys/EntityHitResult;)Lnet/minecraft/world/InteractionResult;";

    private static final String FALLING_TREE = "fr.rakambda.fallingtree.";
    private static final String LISTENER = FALLING_TREE + "fabric.event.BlockBreakListener";
    /** Class name after {@link #FALLING_TREE}, and the SHA-256 of its class file. */
    private static final Map<String, String> BREAKER = Map.ofEntries(
            Map.entry("common.FallingTreeCommon",
                    "ada0ff2b1952603d806d096e5ea13c7684815285dafc537830a511dde9f09d63"),
            Map.entry("common.tree.TreeHandler",
                    "90d71887239c34f1339cc33b78a3dbef9f88aa023de7e1afdb15e4a824378185"),
            Map.entry("common.tree.breaking.FallingAnimationTreeBreakingHandler",
                    "fc7d01d9abeeb6fe3007963996e77c82d2257d30368161d3fcba3c233900d55c"),
            Map.entry("common.tree.breaking.InstantaneousTreeBreakingHandler",
                    "10b7e88d4f64cd98995e10dce3fb1cb4b68415c1c50e904fae4bc03ae242fd84"),
            Map.entry("common.tree.breaking.ShiftDownTreeBreakingHandler",
                    "5373d345be5da3a1ad88e029dc8b2a2b456f36dc04804dc206759dc3df0bd6e9"),
            Map.entry("common.tree.breaking.ToolDamageHandler",
                    "d9d4ca93e905d63d0e80df7774bd0444125796c41f1bf2d3d4c6999593b6c408"),
            Map.entry("common.wrapper.IBlock",
                    "a83874d52979722e01c70ed4807bb1377cd3c440e309cdf12fd57f754591b60d"),
            Map.entry("common.wrapper.IItem",
                    "96c0bd8be19efb7c1cab2bba900ddd7f1dcaa32b37292bfa97e7f53c6b4cf666"),
            Map.entry("common.wrapper.IItemStack",
                    "0980f295e4f153479958ce576a1b0ffb6b35c1de3d637eaa9f1be92ea478d911"),
            Map.entry("common.wrapper.IPlayer",
                    "f2e3f52bb45b8dc2a2f674865ccd7cfba191cfcb11aaf788e2d3f5a4caede271"),
            Map.entry("fabric.common.FallingTreeCommonsImpl",
                    "7a1535a416ba1113ef6b4fc49f8847e020397536535b4fa3432cd19b76ab071e"),
            Map.entry("fabric.common.wrapper.BlockWrapper",
                    "8c3ae822e62f49c3ed7fe46a968e780268500990cc58a2a6f1a0f3154d7c836e"),
            Map.entry("fabric.common.wrapper.ItemStackWrapper",
                    "9b6647d135f375cebf73449f95edf879c70a648b1a6166d993e4b0b0ba3335a7"),
            Map.entry("fabric.common.wrapper.ItemWrapper",
                    "da7f539ba1f1e0992ee7661b57cf2e798dd55e85526bddc19528f0e704ed726d"),
            Map.entry("fabric.common.wrapper.PlayerWrapper",
                    "e4752eb35a222eba943eaa290753bbfab16fe95212e12f3c7483e4e77fcc1bab"),
            Map.entry("fabric.event.BlockBreakListener",
                    "94da6783b0a1f93afca1e26a93ebad665f468f5e4e70a614f996fc2ee9fb3240"));

    /**
     * Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for
     * {@link #keepsNoStack} or {@link #breakKeepsNoStack}.
     */
    public static boolean watched(String binaryName) {
        return binaryName.equals(OWNER) || binaryName.startsWith(FALLING_TREE)
                && BREAKER.containsKey(binaryName.substring(FALLING_TREE.length()));
    }

    /** Called by Rust. Whether {@code callback} is a lambda that runs exactly that method, unwoven. */
    static boolean keepsNoStack(Object callback) {
        ModClassLoader loader = Driver.loader;
        if (loader == null || callback == null) return false;
        if (!Lambdas.calls(callback, SOURCE, CALLBACK, OWNER, METHOD, DESC)) return false;
        Class<?> type = callback.getClass();
        if (!type.isHidden() || type.getNestHost().getClassLoader() != loader) return false;
        try {
            // Initializing KUtil is the call's own business.
            if (Class.forName(OWNER, false, loader).getClassLoader() != loader) return false;
        } catch (ClassNotFoundException | LinkageError unavailable) {
            return false;
        }
        // Null for a class a Mixin changed.
        return SHA256.equals(loader.sourceDigest(OWNER));
    }

    /**
     * Called by Rust. Whether {@code callback} is FallingTree's own break listener, with every
     * class that handles a stack for it exactly as inspected and unwoven.
     */
    static boolean breakKeepsNoStack(Object callback) {
        ModClassLoader loader = Driver.loader;
        if (loader == null || callback == null) return false;
        Class<?> type = callback.getClass();
        // Not a subclass, which could keep what the methods it overrides are given.
        if (type.getClassLoader() != loader || !type.getName().equals(LISTENER)) return false;
        for (Map.Entry<String, String> known : BREAKER.entrySet()) {
            String name = FALLING_TREE + known.getKey();
            try {
                // Loading records the digest. Initializing is the call's own business.
                if (Class.forName(name, false, loader).getClassLoader() != loader) return false;
            } catch (ClassNotFoundException | LinkageError unavailable) {
                return false;
            }
            if (!known.getValue().equals(loader.sourceDigest(name))) return false;
        }
        return true;
    }
}
