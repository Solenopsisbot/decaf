package fx;

import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.MobCategory;

// Independent entrypoints exercise each failure, then use the surviving pair.
public final class EntityConflict {
    private static final Identifier FIRST = Identifier.parse("conflict:first");
    private static final Identifier SECOND = Identifier.parse("conflict:second");
    private static EntityType<?> second;

    public static void setup() {
        var builder = EntityType.Builder.createNothing(MobCategory.MISC);
        var key = ResourceKey.create(Registries.ENTITY_TYPE, FIRST);
        var first = builder.build(key);
        second = builder.build(key);
        if (first == second || Registry.register(BuiltInRegistries.ENTITY_TYPE, FIRST, first) != first)
            throw new AssertionError("distinct products from one builder");
    }

    public static void duplicateId() {
        var key = ResourceKey.create(Registries.ENTITY_TYPE, FIRST);
        if (Registry.registerForHolder(BuiltInRegistries.ENTITY_TYPE, key, second).value() == second)
            throw new AssertionError("replaced first product");
    }

    public static void duplicateProduct() {
        var registry = BuiltInRegistries.ENTITY_TYPE;
        var first = registry.getValue(FIRST);
        if (Registry.register(registry, SECOND, first) == first)
            throw new AssertionError("aliased first product");
    }

    public static void finish() {
        var registry = BuiltInRegistries.ENTITY_TYPE;
        if (Registry.registerForHolder(registry, SECOND, second).value() != second
                || registry.getValue(SECOND) != second || registry.getValue(FIRST) == second)
            throw new AssertionError("rejected arguments were consumed");
    }
}
