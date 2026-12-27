package probe;

import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.DefaultedRegistry;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;

/**
 * Times the calls a mod makes most, on generated shims: `docs/hotspot/bridge.md`,
 * "Generated shims through the model session". Each case runs in its own process,
 * chosen by {@code CASE}, after a warm-up of the same length.
 *
 * <p>A reference answer is a new Java object each call, and it lives until the reaper
 * releases it, so those cases run fewer iterations than the scalar ones.
 */
public final class SessionBench implements net.fabricmc.api.ModInitializer {
    /** The case, substituted by the script that builds the probe jars. */
    static final String CASE = "@@CASE@@";
    static volatile long sink;

    @Override
    public void onInitialize() {
        Identifier stone = Identifier.fromNamespaceAndPath("minecraft", "stone");
        DefaultedRegistry defaulted = BuiltInRegistries.ITEM;
        Registry registry = BuiltInRegistries.ITEM;
        FabricLoader loader = FabricLoader.getInstance();
        Component component = Component.literal("hi");
        int scalar = 1_000_000, reference = 200_000;
        // Read once, as a mod keeps a constant in a field of its own: the host's
        // BlockPos.ZERO is not a canonical handle, so a second read of the static
        // field is refused as an unresolved identity.
        net.minecraft.core.BlockPos zero = net.minecraft.core.BlockPos.ZERO;
        net.minecraft.core.BlockPos made = new net.minecraft.core.BlockPos(7, 2, 3);
        long ns = switch (CASE) {
            case "getXHost" -> time(scalar, () -> zero.getX());
            // The same call with the static field read inline, as a mod usually writes it.
            case "getXHostInline" -> time(scalar, () -> net.minecraft.core.BlockPos.ZERO.getX());
            case "getXJar" -> time(200_000, () -> made.getX());
            case "containsKeyDefaulted" -> time(scalar, () -> defaulted.containsKey(stone) ? 1 : 0);
            case "containsKeyRegistry" -> time(scalar, () -> registry.containsKey(stone) ? 1 : 0);
            case "getPath" -> time(scalar, () -> stone.getPath().length());
            case "getGameDir" -> time(scalar, () -> loader.getGameDir() == null ? 0 : 1);
            case "getString" -> time(scalar, () -> component.getString().length());
            case "literal" -> time(reference, () -> Component.literal("hi") == null ? 0 : 1);
            case "fromNamespaceAndPath" -> time(reference,
                    () -> Identifier.fromNamespaceAndPath("probe", "y") == null ? 0 : 1);
            default -> throw new AssertionError(CASE);
        };
        // H6 captures the console, so the result leaves through the entrypoint's failure.
        throw new IllegalStateException("SESSION_BENCH " + CASE + " " + ns);
    }

    interface Op {
        long run();
    }

    static long time(int n, Op op) {
        long sum = 0;
        for (int i = 0; i < n; i++) sum += op.run();
        long start = System.nanoTime();
        for (int i = 0; i < n; i++) sum += op.run();
        long elapsed = System.nanoTime() - start;
        sink += sum;
        return elapsed / n;
    }
}
