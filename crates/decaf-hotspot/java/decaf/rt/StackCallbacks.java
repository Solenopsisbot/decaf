package decaf.rt;

/**
 * The attack listeners that keep no {@code ItemStack} they read, for {@code bridge/stack_window.rs}.
 *
 * <p>Only {@code KUtil.onAttackEntity} of Kiwi-mc26.3-Fabric-26.3.2.jar. Its bytecode, whole:
 * {@code getItem()}'s stack goes straight to {@code isEmpty()} (offsets 15, 18).
 * {@code getItemInHand(hand)}'s is stored in local 6, loaded once, and is the receiver of
 * {@code is(Object)} (42 to 52). Neither is stored in a field or an array, returned, thrown,
 * captured or passed as an argument. Both methods are Decaf's shims, which hand nothing to a mod.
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

    /** Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for {@link #keepsNoStack}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(OWNER);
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
}
