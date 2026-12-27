package testprobe;

import decaf.rt.GameMixins;
import decaf.rt.Refused;
import java.util.Set;
import java.util.function.Supplier;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.MobCategory;
import net.minecraft.world.flag.FeatureFlag;

public final class EntityFeatureProbe {
    private static EntityType<?> register(Registry<EntityType<?>> registry,
            ResourceKey<Registry<EntityType<?>>> entities, EntityType.Builder<?> builder, String name) {
        var id = Identifier.parse("featureprobe:" + name);
        EntityType<?> type = builder.build(ResourceKey.create(entities, id));
        Registry.register(registry, id, type);
        return type;
    }

    private static void refused(Supplier<?> call) {
        try {
            call.get();
        } catch (Refused expected) {
            return;
        }
        throw new AssertionError("answered a refused call");
    }

    private static void throwsNull(Supplier<?> call) {
        try {
            call.get();
        } catch (NullPointerException expected) {
            return;
        }
        throw new AssertionError("accepted null");
    }

    public static void check(Registry<EntityType<?>> registry,
            ResourceKey<Registry<EntityType<?>>> entities, FeatureFlag flag, FeatureFlag unknown) {
        FeatureFlag[] flags = {flag};
        var builder = EntityType.Builder.createNothing(MobCategory.MISC);
        var other = EntityType.Builder.createNothing(MobCategory.MISC);
        if (builder.requiredFeatures(flags) != builder) throw new AssertionError("builder identity");
        register(registry, entities, builder, "earlier");
        var alias = builder.sized(2, 3);

        // The game throws before it stores a set.
        throwsNull(() -> alias.requiredFeatures((FeatureFlag[]) null));
        throwsNull(() -> alias.requiredFeatures(new FeatureFlag[]{null}));
        register(registry, entities, builder, "thrown");

        // An operand the bridge refuses before it asks the host.
        refused(() -> alias.requiredFeatures(new FeatureFlag[]{unknown}));
        var operand = register(registry, entities, builder, "operand");
        refused(operand::requiredFeatures);

        // A hook the bridge refuses before it asks the host, through the builder's alias.
        builder.requiredFeatures(flags);
        GameMixins.markTargeted("net/minecraft/world/flag/FeatureFlagRegistry");
        refused(() -> alias.requiredFeatures(flags));
        var hooked = register(registry, entities, builder, "hooked");
        refused(hooked::requiredFeatures);
        if (hooked.getWidth() != 2 || hooked.getHeight() != 3) throw new AssertionError("dimensions");
        register(registry, entities, other, "other");

        // A clean selection does not name the refused call's set. An exact call does.
        GameMixins.settle(Set.of(), Set.of());
        var settled = register(registry, entities, builder, "settled");
        refused(settled::requiredFeatures);
        if (builder.requiredFeatures(flags) != alias) throw new AssertionError("alias identity");
        register(registry, entities, builder, "restored");
    }
}
