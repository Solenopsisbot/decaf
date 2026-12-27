package fx;

import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.entity.BlockEntityTypes;

public final class BlockEntityKeys implements ModInitializer {
    private static WeakReference<Identifier> chest, furnace, caller;

    @Override
    public void onInitialize() {
        var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
        var equal = Identifier.parse("minecraft:chest");
        var first = registry.getKey(BlockEntityTypes.CHEST);
        var second = registry.getKey(BlockEntityTypes.FURNACE);
        if (first == equal || !first.equals(equal) || first == second
                || !second.equals(Identifier.parse("minecraft:furnace")))
            throw new AssertionError("wrong or aliased registry locations");
        chest = new WeakReference<>(first);
        furnace = new WeakReference<>(second);
        caller = new WeakReference<>(equal);
        if (!sameKeys()) throw new AssertionError("different reverse lookup instances");
    }

    private static boolean sameKeys() {
        var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
        return !chest.refersTo(null) && !furnace.refersTo(null)
                && chest.refersTo(registry.getKey(BlockEntityTypes.CHEST))
                && furnace.refersTo(registry.getKey(BlockEntityTypes.FURNACE));
    }

    public static boolean retained() {
        return caller.refersTo(null) && sameKeys();
    }

    public static boolean released() {
        return chest.refersTo(null) && furnace.refersTo(null);
    }
}
