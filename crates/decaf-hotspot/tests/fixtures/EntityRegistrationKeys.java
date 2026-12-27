package fx;

import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.MobCategory;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;
import net.minecraft.world.level.block.entity.BlockEntityTypes;

// Both registries use the same two names. For each write the caller supplies
// a second, equal Identifier after the product's ResourceKey has been interned.
public final class EntityRegistrationKeys implements ModInitializer {
    private static volatile byte[] pressure;

    private static Identifier id(String text) {
        return Identifier.fromNamespaceAndPath("keyfixture", text);
    }

    private record Snapshot<T>(WeakReference<T> product, WeakReference<ResourceKey<T>> key,
                               WeakReference<Identifier> first, WeakReference<Identifier> other) {
        void verify(Registry<T> registry, ResourceKey<Registry<T>> owner, String text) {
            var lookup = id(text);
            var stored = registry.getValue(lookup);
            if (stored == null || product.get() != stored)
                throw new AssertionError("lost product " + text);
            var reopened = ResourceKey.create(owner, lookup);
            if (key.get() != reopened || first.get() != reopened.identifier()
                    || registry.getKey(stored) != reopened.identifier())
                throw new AssertionError("lost original key or location " + text);
            if (other.get() != null) throw new AssertionError("retained losing input " + text);
        }
    }

    private static <T> Snapshot<T> publish(Registry<T> registry, ResourceKey<T> key,
                                           Identifier other, T product, boolean holder) {
        var first = key.identifier();
        if (first == other || !first.equals(other)) throw new AssertionError("fixture identity");
        if (holder) {
            var ref = Registry.registerForHolder(registry, other, product);
            if (ref.key() != key || ref.value() != product) throw new AssertionError("wrong holder");
        } else if (Registry.register(registry, other, product) != product) {
            throw new AssertionError("wrong product");
        }
        if (registry.getKey(product) != first) throw new AssertionError("location replaced " + first);
        return new Snapshot<>(new WeakReference<>(product), new WeakReference<>(key),
                new WeakReference<>(first), new WeakReference<>(other));
    }

    private static Snapshot<EntityType<?>> entity(String text, boolean holder) {
        var key = ResourceKey.create(Registries.ENTITY_TYPE, id(text));
        var type = EntityType.Builder.createNothing(MobCategory.MISC).sized(2, 3).build(key);
        return publish(BuiltInRegistries.ENTITY_TYPE, key, id(text), type, holder);
    }

    private static Snapshot<BlockEntityType<?>> block(String text, boolean holder) {
        var key = ResourceKey.create(Registries.BLOCK_ENTITY_TYPE, id(text));
        var type = FabricBlockEntityTypeBuilder.<BlockEntity>create((pos, state) -> null).build();
        return publish(BuiltInRegistries.BLOCK_ENTITY_TYPE, key, id(text), type, holder);
    }

    @Override
    public void onInitialize() {
        var direct = entity("direct", false);
        var holder = entity("holder", true);
        var blockDirect = block("direct", false);
        var blockHolder = block("holder", true);
        var chest = BuiltInRegistries.BLOCK_ENTITY_TYPE.getKey(BlockEntityTypes.CHEST);
        // Let all four helper frames return before forcing nursery collections.
        for (int i = 0; i < 1024; ++i) pressure = new byte[512 * 1024];
        direct.verify(BuiltInRegistries.ENTITY_TYPE, Registries.ENTITY_TYPE, "direct");
        holder.verify(BuiltInRegistries.ENTITY_TYPE, Registries.ENTITY_TYPE, "holder");
        blockDirect.verify(BuiltInRegistries.BLOCK_ENTITY_TYPE, Registries.BLOCK_ENTITY_TYPE, "direct");
        blockHolder.verify(BuiltInRegistries.BLOCK_ENTITY_TYPE, Registries.BLOCK_ENTITY_TYPE, "holder");
        if (blockDirect.product().get().builtInRegistryHolder().key() != blockDirect.key().get()
                || blockHolder.product().get().builtInRegistryHolder().key() != blockHolder.key().get())
            throw new AssertionError("block entity holder lost its original registered key");
        if (BuiltInRegistries.BLOCK_ENTITY_TYPE.getKey(BlockEntityTypes.CHEST) != chest)
            throw new AssertionError("changed vanilla location");
    }
}
