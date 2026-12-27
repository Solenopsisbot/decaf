package fx;

import java.util.ArrayList;
import java.util.List;
import net.fabricmc.fabric.api.lookup.v1.block.BlockApiLookup;
import net.fabricmc.fabric.api.transfer.v1.fluid.FluidStorage;
import net.fabricmc.fabric.api.transfer.v1.item.ItemStorage;
import net.fabricmc.fabric.api.transfer.v1.storage.Storage;
import net.fabricmc.fabric.impl.lookup.block.BlockApiLookupImpl;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;

/**
 * The two registrations of Balm 26.3.0.4's {@code FabricBalm.onInitialize}: one anonymous
 * provider on {@code ItemStorage.SIDED}, then one on {@code FluidStorage.SIDED}. Fabric API
 * appends a fallback to a list, and {@code find} asks that list in order.
 */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class BalmFallbackProbe {
    private static void check(boolean value, String operation) {
        if (!value) throw new AssertionError(operation);
    }

    private static List fallbacks(BlockApiLookup lookup) {
        return ((BlockApiLookupImpl) lookup).getFallbackProviders();
    }

    private static BlockApiLookup.BlockApiProvider provider(List calls, Object answer) {
        return new BlockApiLookup.BlockApiProvider() {
            @Override
            public Object find(Level level, BlockPos pos, BlockState state, BlockEntity entity, Object context) {
                calls.add(this);
                return answer;
            }
        };
    }

    private static void register(BlockApiLookup lookup, String path, int own) {
        List calls = new ArrayList();
        Object answer = new Object();
        var first = provider(calls, null);
        var second = provider(calls, answer);
        // Balm's own call comes first, so a lookup without the real implementation stops here.
        lookup.registerFallback(first);
        check(lookup == BlockApiLookup.get(Identifier.fromNamespaceAndPath("fabric", path),
                Storage.class, Direction.class), path + " is the shared lookup");
        List list = fallbacks(lookup);
        check(list.size() == own + 1 && list.get(own) == first,
                path + " has Fabric's own fallbacks first: " + list.size());
        Object[] before = list.toArray();
        lookup.registerFallback(second);
        lookup.registerFallback(first);
        try {
            lookup.registerFallback(null);
            throw new AssertionError("null registration");
        } catch (NullPointerException expected) {
            check("BlockApiProvider may not be null.".equals(expected.getMessage()), "null message");
        }

        check(list == fallbacks(lookup) && list.size() == own + 3, path + " kept every registration");
        for (int i = 0; i <= own; i++) check(list.get(i) == before[i], "earlier fallbacks stay in place");
        check(list.get(own) == first && list.get(own + 1) == second && list.get(own + 2) == first,
                "registration order and identity");
        check(calls.isEmpty(), "registration calls no provider");

        // The loop at the end of BlockApiLookupImpl.find, over the mod's own part of the list.
        Object found = null;
        for (Object entry : list.subList(own, list.size())) {
            found = ((BlockApiLookup.BlockApiProvider) entry).find(null, null, null, null, null);
            if (found != null) break;
        }
        check(found == answer && calls.size() == 2 && calls.get(0) == first && calls.get(1) == second,
                "first answer wins, in order");
    }

    public static void items() {
        register(ItemStorage.SIDED, "sided_item_storage", 2);
    }

    public static void fluids() {
        register(FluidStorage.SIDED, "sided_fluid_storage", 1);
    }
}
