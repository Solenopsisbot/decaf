package fx;

import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.tags.BlockTags;
import net.minecraft.tags.TagKey;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.MobCategory;

// Each method is the first entrypoint of a separate preLaunch session.
public final class EarlyBuilderTags {
    private static volatile byte[] pressure;

    private static WeakReference<?> stale() {
        return new WeakReference<>(TagKey.create(Registries.BLOCK, Identifier.parse("minecraft:planks")));
    }

    private static WeakReference<?>[] construct(boolean withFactory) {
        var first = Identifier.parse("minecraft:default_immune_to");
        var wool = Identifier.parse("minecraft:wool");
        var tag = TagKey.create(Registries.BLOCK, first);
        var sibling = TagKey.create(Registries.BLOCK, wool);
        var other = TagKey.create(Registries.BLOCK, Identifier.parse("fixture:other"));
        if (first != tag.location() || wool != sibling.location())
            throw new AssertionError("not the first live tags");
        var builder = withFactory
                ? EntityType.Builder.<Entity>of((type, level) -> null, MobCategory.MISC)
                : EntityType.Builder.createNothing(MobCategory.MISC);
        var refs = new WeakReference<?>[] {
            new WeakReference<>(tag), new WeakReference<>(first),
            new WeakReference<>(sibling), new WeakReference<>(wool), new WeakReference<>(other)
        };
        Reference.reachabilityFence(tag);
        Reference.reachabilityFence(sibling);
        Reference.reachabilityFence(builder);
        return refs;
    }

    private static void collect(WeakReference<?> control) {
        var retained = new byte[896][];
        for (int i = 0; i < 12288; ++i)
            retained[i % retained.length] = pressure = new byte[65536];
        Reference.reachabilityFence(retained);
        if (!control.refersTo(null)) throw new AssertionError("unowned tag survived GC");
    }

    private static void check(boolean withFactory) {
        collect(stale());
        var refs = construct(withFactory);
        collect(refs[4]);
        // Do not read any static field until we have checked the weak references.
        if (refs[0].refersTo(null) || refs[2].refersTo(null))
            throw new AssertionError("lost an implicitly initialized tag");
        if (refs[0].get() != BlockTags.DEFAULT_IMMUNE_TO || refs[1].get() != BlockTags.DEFAULT_IMMUNE_TO.location()
                || refs[2].get() != BlockTags.WOOL || refs[3].get() != BlockTags.WOOL.location())
            throw new AssertionError("lost a first location");
        var late = Identifier.parse("minecraft:planks");
        var planks = TagKey.create(Registries.BLOCK, late);
        if (planks != BlockTags.PLANKS || planks.location() == late
                || planks.location() != BlockTags.PLANKS.location())
            throw new AssertionError("stale generation or wrong replacement location");
    }

    public static void of() { check(true); }
    public static void createNothing() { check(false); }
}
