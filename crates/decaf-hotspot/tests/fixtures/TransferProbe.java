package fx;

import java.util.ArrayList;
import java.util.List;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.lookup.v1.block.BlockApiLookup;
import net.fabricmc.fabric.api.lookup.v1.item.ItemApiLookup;
import net.fabricmc.fabric.api.transfer.v1.context.ContainerItemContext;
import net.fabricmc.fabric.api.transfer.v1.fluid.CauldronFluidContent;
import net.fabricmc.fabric.api.transfer.v1.fluid.FluidStorage;
import net.fabricmc.fabric.api.transfer.v1.item.ItemStorage;
import net.fabricmc.fabric.api.transfer.v1.item.ItemVariant;
import net.fabricmc.fabric.api.transfer.v1.storage.Storage;
import net.fabricmc.fabric.impl.lookup.block.BlockApiLookupImpl;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.ColorCollection;
import net.minecraft.world.level.block.LayeredCauldronBlock;
import net.minecraft.world.level.material.Fluids;

@SuppressWarnings({"rawtypes", "unchecked"})
public final class TransferProbe {
    private static void check(boolean value, String operation) {
        if (!value) throw new AssertionError(operation);
    }

    private static Identifier id(String path) {
        return Identifier.fromNamespaceAndPath("fabric", path);
    }

    private static List fallbacks(BlockApiLookup lookup) {
        return ((BlockApiLookupImpl) lookup).getFallbackProviders();
    }

    public static final class Forward implements ModInitializer {
        public void onInitialize() {
            int[] calls = {0};
            var type = FluidStorage.CombinedItemApiProvider.class;
            var empty = net.fabricmc.fabric.api.event.EventFactory.createArrayBacked(type, callbacks -> {
                check(callbacks.length == 0 && callbacks.getClass() == FluidStorage.CombinedItemApiProvider[].class,
                        "typed empty handlers");
                calls[0]++;
                return null;
            });
            check(calls[0] == 1, "invoker factory calls " + calls[0]);
            check(empty.invoker() == null, "null factory result");
            FluidStorage.CombinedItemApiProvider result = context -> null;
            var event = net.fabricmc.fabric.api.event.EventFactory.createArrayBacked(type, callbacks -> result);
            check(event.invoker() == result && event.invoker() == result, "factory result identity");
            var marker = new IllegalStateException("stop");
            try {
                net.fabricmc.fabric.api.event.EventFactory.createArrayBacked(type, callbacks -> {
                    calls[0]++;
                    throw marker;
                });
                throw new AssertionError("swallowed invoker factory exception");
            } catch (IllegalStateException failure) {
                check(failure == marker && calls[0] == 2, "invoker factory exception identity");
            }
            Identifier first = id("sided_item_storage");
            BlockApiLookup before = BlockApiLookup.get(first, Storage.class, Direction.class);
            BlockApiLookup.BlockApiProvider provider = (l, p, s, b, c) -> null;
            before.registerFallback(provider);
            before.registerFallback(provider);
            try {
                before.registerFallback(null);
                throw new AssertionError("null registration");
            } catch (NullPointerException expected) {}
            check(fallbacks(before).size() == 2, "reject before mutation");
            check(before == BlockApiLookup.get(id("sided_item_storage"), Storage.class, Direction.class),
                    "equal id before initialization");
            check(before.getId() == first && before == ItemStorage.SIDED && before.getId() == first,
                    "first identifier retained");
            check(before.apiClass() == Storage.class && before.contextClass() == Direction.class, "classes");
            List list = fallbacks(before);
            check(list.size() == 4 && list.get(0) == provider && list.get(1) == provider
                    && list.get(2) != provider && list.get(3) != provider, "ordered fallback list");
            before.registerFallback(provider);
            check(list.size() == 5 && list.get(4) == provider, "live fallback list");
            check(FluidStorage.GENERAL_COMBINED_PROVIDER != null, "event as first field");
            contents();
        }
    }

    public static final class Reverse implements ModInitializer {
        public void onInitialize() {
            check(CauldronFluidContent.getForFluid(Fluids.WATER) != null, "cauldron first");
            check(ItemStorage.ITEM != null && fallbacks(ItemStorage.SIDED).size() == 2, "item lookup first");
            contents();
        }
    }

    private static void colorRecords() {
        String label = new String("canvas_sign");
        var plain = ColorCollection.create(label);
        check(plain != ColorCollection.create(label) && plain.white() == label && plain.black() == label,
                "fresh record with identical input references");
        var names = ColorCollection.prefixWithColor(plain);
        check(names.white().equals("white_canvas_sign") && names.lightBlue().equals("light_blue_canvas_sign")
                && names.lightGray().equals("light_gray_canvas_sign") && names.black().equals("black_canvas_sign"),
                "serialized colors");
        ArrayList<Identifier> results = new ArrayList<>();
        var mapped = names.map(name -> {
            var key = id(name);
            results.add(key);
            return key;
        });
        check(results.size() == 16 && mapped.white() == results.get(0) && mapped.orange() == results.get(1)
                && mapped.lightGray() == results.get(8) && mapped.black() == results.get(15), "mapping identity");
        int[] index = {0};
        mapped.forEach(value -> check(value == results.get(index[0]++), "callback order"));
        check(index[0] == 16, "each color visited once");
        RuntimeException marker = new RuntimeException("stop");
        index[0] = 0;
        try {
            names.map(value -> {
                if (++index[0] == 5) throw marker;
                return ColorCollection.create(value);
            });
            throw new AssertionError("mapping failure swallowed");
        } catch (RuntimeException ex) {
            check(ex == marker && index[0] == 5, "partial map not retried");
        }
        check(mapped.white() == results.get(0), "original values survive subsequent failure");
    }

    private static void contents() {
        colorRecords();
        check(ItemStorage.ITEM == ItemApiLookup.get(id("item_storage"), Storage.<ItemVariant>asClass(),
                ContainerItemContext.class), "item binding");
        check(ItemStorage.SIDED.getProvider(Blocks.COMPOSTER) != null, "composter");
        check(ItemStorage.ITEM.getProvider(Items.SHULKER_BOX) != null
                && ItemStorage.ITEM.getProvider(Items.BUNDLE) != null, "plain item providers");
        ArrayList<Item> items = new ArrayList<>();
        Items.DYED_SHULKER_BOX.forEach(items::add);
        Items.DYED_BUNDLE.forEach(items::add);
        check(items.size() == 32 && items.get(0) == Items.DYED_SHULKER_BOX.white()
                && items.get(15) == Items.DYED_SHULKER_BOX.black()
                && items.get(16) == Items.DYED_BUNDLE.white()
                && items.get(31) == Items.DYED_BUNDLE.black(), "colors");
        for (int i = 0; i < items.size(); i++) {
            check(ItemStorage.ITEM.getProvider(items.get(i)) != null, "dyed item provider");
            for (int j = 0; j < i; j++) check(items.get(i) != items.get(j), "distinct items");
        }
        int[] seen = {0};
        RuntimeException marker = new RuntimeException("consumer");
        try {
            Items.DYED_BUNDLE.forEach(item -> {
                check(item == items.get(16 + seen[0]), "order and identity");
                if (++seen[0] == 4) throw marker;
            });
            throw new AssertionError("consumer exception swallowed");
        } catch (RuntimeException expected) {
            check(expected == marker && seen[0] == 4, "consumer not retried");
        }

        check(fallbacks(FluidStorage.SIDED).size() == 1, "fluid fallback");
        check(FluidStorage.ITEM.getProvider(Items.BUCKET) != null
                && FluidStorage.ITEM.getProvider(Items.POTION) != null
                && FluidStorage.ITEM.getProvider(Items.GLASS_BOTTLE) != null, "combined providers");
        var bucket = FluidStorage.combinedItemApiProvider(Items.BUCKET);
        check(bucket == FluidStorage.combinedItemApiProvider(Items.BUCKET)
                && bucket != FluidStorage.GENERAL_COMBINED_PROVIDER
                && bucket != FluidStorage.combinedItemApiProvider(Items.POTION), "event identities");
        var water = CauldronFluidContent.getForFluid(Fluids.WATER);
        check(water == CauldronFluidContent.getForBlock(Blocks.WATER_CAULDRON)
                && water.block == Blocks.WATER_CAULDRON && water.fluid == Fluids.WATER
                && water.levelProperty == LayeredCauldronBlock.LEVEL && water.maxLevel == 3
                && water.amountPerLevel == 27000, "water cauldron");
        check(CauldronFluidContent.getForFluid(Fluids.EMPTY).block == Blocks.CAULDRON
                && CauldronFluidContent.getForFluid(Fluids.LAVA).block == Blocks.LAVA_CAULDRON
                && FluidStorage.SIDED.getProvider(Blocks.WATER_CAULDRON) != null
                && FluidStorage.SIDED.getProvider(Blocks.LAVA_CAULDRON) != null
                && FluidStorage.SIDED.getProvider(Blocks.CAULDRON) != null, "cauldron maps");
    }

    public static final class Conflict implements ModInitializer {
        public void onInitialize() {
            var other = ItemApiLookup.get(id("item_storage"), String.class, ContainerItemContext.class);
            try {
                Object ignored = ItemStorage.SIDED;
                throw new AssertionError("item conflict missed");
            } catch (ExceptionInInitializerError failure) {
                check(failure.getCause() instanceof IllegalArgumentException, "item conflict type");
            }
            try {
                Object ignored = ItemStorage.ITEM;
                throw new AssertionError("failed initialization retried");
            } catch (NoClassDefFoundError expected) {}
            check(other == ItemApiLookup.get(id("item_storage"), String.class, ContainerItemContext.class),
                    "failed binding preserved");
            try {
                BlockApiLookup.get(id("sided_item_storage"), String.class, Direction.class);
                throw new AssertionError("earlier sided binding lost");
            } catch (IllegalArgumentException expected) {}
            var previous = BlockApiLookup.get(id("sided_item_storage"), Storage.class, Direction.class);
            check(fallbacks(previous).isEmpty() && previous.getProvider(Blocks.COMPOSTER) == null,
                    "no subsequent registration");
        }
    }

    public static final class EarlyConflict implements ModInitializer {
        public void onInitialize() {
            BlockApiLookup.get(id("sided_fluid_storage"), String.class, Direction.class);
            try {
                Object ignored = FluidStorage.GENERAL_COMBINED_PROVIDER;
                throw new AssertionError("sided conflict missed");
            } catch (ExceptionInInitializerError failure) {
                check(failure.getCause() instanceof IllegalArgumentException, "sided conflict type");
            }
            try {
                Object ignored = FluidStorage.SIDED;
                throw new AssertionError("failed fluid initialization retried");
            } catch (NoClassDefFoundError expected) {}
            ItemApiLookup.get(id("fluid_storage"), String.class, ContainerItemContext.class);
        }
    }
}
