package testprobe;

import decaf.rt.Bridge;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.MobCategory;
import net.minecraft.world.level.Level;

public final class EntityLootProbe implements EntityType.EntityFactory<Entity> {
    private static WeakReference<?>[] cycle;
    private EntityType<?> back;

    public Entity create(EntityType<Entity> type, Level level) {
        throw new AssertionError("factory invoked");
    }

    // Test the two ResourceKey.create transports independently of shim codegen.
    private static ResourceKey<?> create(int route, boolean lane, ResourceKey<?> parent, Identifier id) {
        if (!lane) return (ResourceKey<?>) Bridge.call(route, null, new Object[]{parent, id});
        try {
            return (ResourceKey<?>) Bridge.object2(route, 0, Bridge.linkHandle(parent), Bridge.linkHandle(id));
        } finally {
            Reference.reachabilityFence(parent);
            Reference.reachabilityFence(id);
        }
    }

    private static WeakReference<?>[] watch(EntityType<?> product, ResourceKey<?> key) {
        return new WeakReference<?>[]{new WeakReference<>(product), new WeakReference<>(key),
                new WeakReference<>(key.registry()), new WeakReference<>(key.identifier())};
    }

    private static WeakReference<?>[] discard(ResourceKey<Registry<EntityType<?>>> entities,
                                               ResourceKey<?> loot, int route, boolean lane) {
        var factory = new EntityLootProbe();
        var id = Identifier.parse("lootprobe:cycle");
        factory.back = EntityType.Builder.of(factory, MobCategory.MISC).noSave()
                .build(ResourceKey.create(entities, id));
        var key = create(route, lane, loot, Identifier.parse("lootprobe:entities/cycle"));
        return watch(factory.back, key);
    }

    // Keep only the product alive across collection. A nested parent supplies a
    // distinct, equal registry name, so checking only the location cannot pass.
    private static WeakReference<?>[] earlier(Registry<EntityType<?>> registry,
            ResourceKey<Registry<EntityType<?>>> entities, ResourceKey<?> loot, int route, boolean lane) {
        var name = Identifier.parse("minecraft:loot_table");
        var first = Identifier.parse("lootprobe:entities/before");
        var key = create(route, lane, ResourceKey.create(entities, name), first);
        if (key.registry() != name || name == loot.identifier() || key.identifier() != first)
            throw new AssertionError("earlier fields");
        var id = Identifier.parse("lootprobe:before");
        var type = EntityType.Builder.createNothing(MobCategory.MISC).noSave()
                .build(ResourceKey.create(entities, id));
        Registry.register(registry, id, type);
        return watch(type, key);
    }

    // The registry holds a built product until its freeze, though Java has dropped it.
    public static void pending(ResourceKey<Registry<EntityType<?>>> entities, ResourceKey<?> loot,
                               int route, boolean lane) {
        cycle = discard(entities, loot, route, lane);
        System.gc();
        if (cycle[0].get() == null || cycle[1].get() == null)
            throw new AssertionError("lost pending product");
    }

    // Runs after the freeze that let the cycle go.
    public static WeakReference<?>[] check(Registry<EntityType<?>> registry,
            ResourceKey<Registry<EntityType<?>>> entities, ResourceKey<?> loot, int route, boolean lane) {
        var before = earlier(registry, entities, loot, route, lane);
        var builder = EntityType.Builder.createNothing(MobCategory.MISC).noSave();
        var id = Identifier.parse("lootprobe:nested/after");
        var type = builder.build(ResourceKey.create(entities, id));
        var emptyId = Identifier.parse("lootprobe:empty");
        var empty = builder.noLootTable().build(ResourceKey.create(entities, emptyId));
        System.gc();

        // The late factory runs even before registration and the first getter.
        var late = Identifier.parse("lootprobe:entities/nested/after");
        var key = create(route, lane, loot, late);
        Registry.register(registry, id, type);
        Registry.register(registry, emptyId, empty);
        var stored = type.getDefaultLootTable();
        if (stored != type.getDefaultLootTable() || stored.orElseThrow() != key
                || key.identifier() == late || !key.identifier().equals(late)
                || key.registry() != loot.identifier()) throw new AssertionError("late winner");
        var emptyLocation = Identifier.parse("lootprobe:entities/empty");
        if (empty.getDefaultLootTable().isPresent()
                || create(route, lane, loot, emptyLocation).identifier() != emptyLocation)
            throw new AssertionError("noLootTable interned a key");

        var winner = create(route, lane, loot, Identifier.parse("lootprobe:entities/before"));
        if (winner != before[1].get() || winner.registry() != before[2].get()
                || winner.identifier() != before[3].get()
                || ((EntityType<?>) before[0].get()).getDefaultLootTable().orElseThrow() != winner)
            throw new AssertionError("lost earlier winner");
        if (cycle[0].get() != null || cycle[1].get() != null)
            throw new AssertionError("retained unregistered cycle");
        var fresh = Identifier.parse("lootprobe:entities/cycle");
        if (create(route, lane, loot, fresh).identifier() != fresh)
            throw new AssertionError("stale key generation");
        return watch(type, key);
    }

    public static void verify(WeakReference<?>[] refs, boolean retired) {
        System.gc();
        for (var ref : refs) {
            if ((ref.get() == null) != retired) throw new AssertionError("session ownership");
        }
    }
}
