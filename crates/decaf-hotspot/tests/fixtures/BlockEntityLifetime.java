package fx;

import com.mojang.serialization.Lifecycle;
import java.lang.ref.WeakReference;
import java.util.Optional;
import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;

public final class BlockEntityLifetime {
    private static volatile byte[] pressure;

    private static BlockEntityType<?> build(boolean empty) {
        var builder = FabricBlockEntityTypeBuilder.<BlockEntity>create((pos, state) -> null);
        return empty ? builder.build(null) : builder.addBlock(Blocks.COMPOSTER).build();
    }

    // Leave the frame holding the product before applying allocation pressure.
    private static WeakReference<?> create(String name, boolean local) {
        var product = build("second".equals(name));
        if ((product.getClass().getClassLoader() == BlockEntityLifetime.class.getClassLoader()) != local)
            throw new AssertionError("unexpected builder implementation");
        if (name != null) {
            var registry = BuiltInRegistries.BLOCK_ENTITY_TYPE;
            var id = Identifier.fromNamespaceAndPath("lifetime", name);
            if ("mapped".equals(name)) {
                var mapped = (MappedRegistry<BlockEntityType<?>>) registry;
                var key = ResourceKey.create(Registries.BLOCK_ENTITY_TYPE, id);
                // The info constructor counts. This checks only the product
                // retained by the resulting mapped registry row.
                var info = new RegistrationInfo(Optional.empty(), Lifecycle.stable());
                if (mapped.register(key, product, info).value() != product)
                    throw new AssertionError("wrong mapped registration");
            } else if ("second".equals(name)) {
                var key = ResourceKey.create(Registries.BLOCK_ENTITY_TYPE, id);
                if (Registry.register(registry, key, product) != product)
                    throw new AssertionError("wrong keyed registration");
            } else if ("via_holder".equals(name)) {
                if (Registry.registerForHolder(registry, id, product).value() != product)
                    throw new AssertionError("wrong registered holder value");
            } else if (Registry.register(registry, id, product) != product) {
                throw new AssertionError("wrong registration result");
            }
        }
        return new WeakReference<>(product);
    }

    private static void check(String name, WeakReference<?> reference) {
        var value = reference.get();
        if (value == null) throw new AssertionError("collected " + name);
        var id = Identifier.fromNamespaceAndPath("lifetime", name);
        if (BuiltInRegistries.BLOCK_ENTITY_TYPE.getValue(id) != value)
            throw new AssertionError("replaced " + name);
    }

    private static void run(boolean local) {
        var first = create("first", local);
        var second = create("second", local);
        var mapped = create("mapped", local);
        var viaHolder = create("via_holder", local);
        var discard = create(null, local);
        for (int i = 0; i < 1024; ++i) pressure = new byte[512 * 1024];
        if (discard.get() != null) throw new AssertionError("retained unregistered product");
        check("mapped", mapped);
        check("first", first);
        check("second", second);
        check("via_holder", viaHolder);
    }

    public static void loader() { run(true); }
    public static void shim() { run(false); }

    // Early registration alone cannot establish an intrusive constructor holder.
    public static void holder() {
        var type = build(false);
        type.builtInRegistryHolder().value();
    }
}
