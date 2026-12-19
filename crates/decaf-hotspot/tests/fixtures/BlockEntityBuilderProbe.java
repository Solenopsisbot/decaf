package fx;

import java.util.List;
import java.util.Set;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.lookup.v1.block.BlockApiLookup;
import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityType;
import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder;
import net.fabricmc.fabric.mixin.lookup.BlockEntityTypeAccessor;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;

@SuppressWarnings({"rawtypes", "unchecked"})
public final class BlockEntityBuilderProbe implements ModInitializer {
    private static void check(boolean value, String operation) {
        if (!value) throw new AssertionError(operation);
    }

    private static Set<?> blocks(BlockEntityType value) {
        return ((BlockEntityTypeAccessor) value).getBlocks();
    }

    private static void expectNull(Runnable call) {
        try {
            call.run();
            throw new AssertionError("missing null rejection");
        } catch (NullPointerException expected) {}
    }

    public void onInitialize() {
        int[] calls = {0};
        FabricBlockEntityTypeBuilder.Factory factory = (pos, state) -> {
            ++calls[0];
            return null;
        };
        expectNull(() -> FabricBlockEntityTypeBuilder.create(factory, (Block[]) null));
        var missing = FabricBlockEntityTypeBuilder.create(null, Blocks.COMPOSTER);
        expectNull(missing::build);
        Block[] source = { Blocks.COMPOSTER, Blocks.COMPOSTER };
        var builder = FabricBlockEntityTypeBuilder.create(factory, source);
        source[0] = Blocks.CAULDRON;
        check(builder.canPotentiallyExecuteCommands(true) == builder, "same receiver");
        var first = builder.build();
        check(first.onlyOpCanSetNbt(), "explicit command flag");
        check(blocks(first).size() == 1 && blocks(first).contains(Blocks.COMPOSTER), "deduplication");
        check(builder.addBlock(Blocks.CAULDRON) == builder
                && builder.addBlocks(List.of(Blocks.WATER_CAULDRON)) == builder
                && builder.addBlocks(Blocks.LAVA_CAULDRON) == builder, "fluent block additions");
        var second = builder.canPotentiallyExecuteCommands(false).build();
        check(first != second && !second.onlyOpCanSetNbt() && first.onlyOpCanSetNbt(), "snapshot flags");
        check(blocks(first) != blocks(second) && blocks(first).size() == 1 && blocks(second).size() == 4,
                "independent snapshots");
        FabricBlockEntityType extended = first;
        expectNull(() -> extended.addValidBlock(null));
        extended.addValidBlock(Blocks.CAULDRON);
        check(blocks(first).size() == 2 && blocks(second).size() == 4, "mutable product");
        var id = Identifier.fromNamespaceAndPath("blockfixture", "type");
        check(Registry.register(BuiltInRegistries.BLOCK_ENTITY_TYPE, id, first) == first, "registration identity");
        BlockApiLookup lookup = BlockApiLookup.get(id, Object.class, Object.class);
        expectNull(() -> lookup.registerForBlockEntity((entity, context) -> null, null));
        try {
            lookup.registerForBlockEntity((entity, context) -> null,
                    FabricBlockEntityTypeBuilder.create(factory).build());
            throw new AssertionError("empty registration accepted");
        } catch (IllegalArgumentException expected) {}
        lookup.registerForBlockEntity((entity, context) -> { ++calls[0]; return context; }, first);
        var provider = lookup.getProvider(Blocks.COMPOSTER);
        check(provider != null && provider == lookup.getProvider(Blocks.CAULDRON)
                && lookup.getProvider(Blocks.WATER_CAULDRON) == null, "provider registered against first snapshot");
        check(provider.find(null, null, null, null, new Object()) == null && calls[0] == 0,
                "no eager callback and null entity rejected");
    }
}
