package probe;

import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.tags.BlockItemTags;
import net.minecraft.tags.BlockTags;
import net.minecraft.tags.ItemTags;
import net.minecraft.tags.TagKey;
import net.minecraft.world.damagesource.DamageTypes;
import net.minecraft.world.level.levelgen.Noises;

// Run in a fresh JVM. The static reads must come after the factory observations.
public final class KeyOwnerBootstrap implements PreLaunchEntrypoint, ModInitializer {
    private static WeakReference<?> fire, noise, tag, stone;

    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    private static void lookup(String owner, boolean initialize) throws ClassNotFoundException {
        Class.forName("net.minecraft." + owner, initialize, KeyOwnerBootstrap.class.getClassLoader());
    }

    private static void collect(WeakReference<?> control) {
        var pressure = new byte[1024][];
        for (int i = 0; i < 32768 && !control.refersTo(null); i++) {
            pressure[i % pressure.length] = new byte[65536];
        }
        check(control.refersTo(null), "weak control retained");
        java.lang.ref.Reference.reachabilityFence(pressure);
    }

    private static WeakReference<?> stale(Identifier wool) {
        return new WeakReference<>(TagKey.create(Registries.BLOCK, wool));
    }

    private static void reflect() throws ClassNotFoundException {
        lookup("world.damagesource.DamageTypes", false);
        lookup("world.level.levelgen.Noises", false);
        lookup("tags.BlockItemTags", false);
        lookup("tags.BlockTags", false);
        lookup("references.BlockItemIds", false);
        lookup("references.ItemIds", false);
        lookup("references.BlockIds", false);

        var inFire = Identifier.parse("in_fire");
        var temperature = Identifier.parse("temperature");
        var planks = Identifier.parse("planks");
        var rock = Identifier.parse("stone");
        var damage = ResourceKey.create(Registries.DAMAGE_TYPE, inFire);
        var early = ResourceKey.create(Registries.NOISE, temperature);
        var live = TagKey.create(Registries.BLOCK, planks);
        var item = ResourceKey.create(Registries.ITEM, rock);
        check(damage.identifier() == inFire && early.identifier() == temperature
                && live.location() == planks && item.identifier() == rock, "lookup reserved a sibling");
        var expired = Identifier.parse("wool");
        collect(stale(expired));

        lookup("world.damagesource.DamageTypes", true);
        lookup("world.level.levelgen.Noises", true);
        lookup("tags.BlockTags", true);
        lookup("references.BlockItemIds", true);
        var lightning = Identifier.parse("lightning_bolt");
        var erosion = Identifier.parse("erosion");
        var wool = Identifier.parse("wool");
        var late = TagKey.create(Registries.BLOCK, wool);
        check(late.location() != wool && late.location() != expired, "WOOL revived or unreserved");
        check(ResourceKey.create(Registries.DAMAGE_TYPE, lightning).identifier() != lightning, "damage");
        check(ResourceKey.create(Registries.NOISE, erosion).identifier() != erosion, "noises");
        check(ResourceKey.create(Registries.BLOCK, rock).identifier() != rock, "block sibling");
        var seeds = Identifier.parse("wheat_seeds");
        check(ResourceKey.create(Registries.ITEM, seeds).identifier() != seeds, "paired seeds");

        // Paired records do not initialize the separate ItemIds or BlockIds.
        var wheat = Identifier.parse("wheat");
        var water = Identifier.parse("water");
        var crop = ResourceKey.create(Registries.ITEM, wheat);
        var liquid = ResourceKey.create(Registries.BLOCK, water);
        check(crop.identifier() == wheat && liquid.identifier() == water, "independent owners");
        lookup("references.ItemIds", true);
        lookup("references.BlockIds", true);
        var stick = Identifier.parse("stick");
        var lava = Identifier.parse("lava");
        check(ResourceKey.create(Registries.ITEM, stick).identifier() != stick, "item sibling");
        check(ResourceKey.create(Registries.BLOCK, lava).identifier() != lava, "block only");
        check(crop.identifier() == wheat && liquid.identifier() == water, "independent winners");
        check(damage.identifier() == inFire && early.identifier() == temperature
                && live.location() == planks && item.identifier() == rock, "live fields changed");
        fire = new WeakReference<>(damage);
        noise = new WeakReference<>(early);
        tag = new WeakReference<>(live);
        stone = new WeakReference<>(item);
    }

    public void onPreLaunch() {
        try {
            reflect();
        } catch (ClassNotFoundException e) {
            throw new AssertionError(e);
        }
        collect(new WeakReference<>(new Object()));
        check(fire.get() != null && noise.get() != null && tag.get() != null && stone.get() != null,
                "sibling lost before bootstrap");
    }

    public void onInitialize() {
        check(DamageTypes.IN_FIRE == fire.get() && Noises.TEMPERATURE == noise.get(), "keys");
        check(BlockTags.PLANKS == tag.get() && BlockItemTags.PLANKS.block() == tag.get(), "live alias");
        check(BlockTags.WOOL == BlockItemTags.WOOL.block()
                && BlockTags.WOOL.location() == ItemTags.WOOL.location(), "shared default");
        check(ResourceKey.create(Registries.ITEM, Identifier.parse("stone")) == stone.get(), "item");
    }

    public static void main(String[] args) {
        var fixture = new KeyOwnerBootstrap();
        fixture.onPreLaunch();
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        fixture.onInitialize();
    }
}
