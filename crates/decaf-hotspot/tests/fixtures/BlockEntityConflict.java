package fx;

import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;
import net.minecraft.world.level.block.entity.BlockEntityTypes;

// Separate entrypoints let each conflict consume its result independently.
// A marker write proves execution continued past a rejected registration.
public final class BlockEntityConflict {
    private static Identifier id(String name) {
        return Identifier.fromNamespaceAndPath("conflict", name);
    }

    private static BlockEntityType<?> make() {
        return FabricBlockEntityTypeBuilder.<BlockEntity>create((pos, state) -> null).build();
    }

    public static void key() {
        var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
        var id = id("same_key");
        var first = make();
        var second = make();
        if (first == second || Registry.register(registry, id, first) != first)
            throw new AssertionError("expected distinct products and a successful first write");
        if (Registry.register(registry, id, second) == second)
            Registry.register(registry, id("after_key"), make());
    }

    public static void value() {
        var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
        var first = make();
        if (Registry.register(registry, id("original"), first) != first)
            throw new AssertionError("expected a successful first write");
        if (Registry.registerForHolder(registry, id("same_value"), first).value() == first)
            Registry.register(registry, id("after_value"), make());
    }

    public static void vanillaKey() {
        var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
        var fresh = make();
        if (Registry.register(registry, "chest", fresh) == fresh)
            Registry.register(registry, id("after_vanilla_key"), make());
    }

    public static void vanillaValue() {
        var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
        BlockEntityType<?> first = BlockEntityTypes.CHEST;
        var again = BlockEntityTypes.CHEST;
        if (first != again || first == BlockEntityTypes.FURNACE)
            throw new AssertionError("expected one object per vanilla field");
        // Bootstrap already registered CHEST. Even this first alias must fail.
        var alias = ResourceKey.create(Registries.BLOCK_ENTITY_TYPE, id("alias"));
        if (Registry.registerForHolder(registry, alias, again).value() == first)
            Registry.register(registry, id("after_vanilla_value"), make());
    }
}
