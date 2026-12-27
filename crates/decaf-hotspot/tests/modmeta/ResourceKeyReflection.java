package probe;

import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.enchantment.Enchantments;
import net.minecraft.world.level.levelgen.Noises;
import net.minecraft.world.level.levelgen.presets.WorldPresets;
import net.minecraft.world.level.levelgen.synth.NormalNoise;

// Also runs against the vanilla 26.3 server on JDK 25.
public final class ResourceKeyReflection implements ModInitializer {
    private static class Broken {
        static { if (true) throw new IllegalStateException(); }
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static void verify() throws ClassNotFoundException {
        var loader = ResourceKeyReflection.class.getClassLoader();
        String noises = "net.minecraft.world.level.levelgen.Noises";
        try {
            Class.forName(Broken.class.getName());
            throw new AssertionError("mod initializer did not run");
        } catch (ExceptionInInitializerError expected) {}
        try {
            Class.forName(noises, true, null);
            throw new AssertionError("bootstrap loader found Noises");
        } catch (ClassNotFoundException expected) {}
        check(loader.loadClass(noises) == Noises.class, "loadClass");
        check(Class.forName("[L" + noises + ";") == Noises[].class, "array");
        check(Class.forName(noises, false, loader) == Noises.class, "initialize=false");

        // Neither lookup nor the literal reserves a key. Both identifiers of a
        // live sibling must win when the class initializes.
        var top = ResourceKey.<Registry<NormalNoise>>createRegistryKey(Identifier.parse("probe:top"));
        var name = Identifier.parse("worldgen/noise");
        var vegetation = Identifier.parse("vegetation");
        var early = ResourceKey.create(ResourceKey.create(top, name), vegetation);
        check(early.registry() == name && early.identifier() == vegetation, "early key");

        check(Class.forName(noises) == Noises.class, "one-argument lookup");
        check(early.registry() == name && early.identifier() == vegetation, "immediate promotion");
        var temperature = Identifier.parse("temperature");
        var late = ResourceKey.create(Registries.NOISE, temperature);
        check(late.identifier() != temperature, "temperature already interned");
        check(late == Noises.TEMPERATURE && late.identifier() == Noises.TEMPERATURE.identifier(),
                "static temperature");
        check(early == Noises.VEGETATION && early.registry() == name && early.identifier() == vegetation,
                "live sibling");

        var presets = WorldPresets.class;
        var normal = Identifier.parse("normal");
        var first = ResourceKey.create(Registries.WORLD_PRESET, normal);
        check(Class.forName(presets.getName(), true, loader) == presets, "explicit initialization");
        var flat = Identifier.parse("flat");
        var second = ResourceKey.create(Registries.WORLD_PRESET, flat);
        check(second.identifier() != flat && second == WorldPresets.FLAT, "flat already interned");
        check(first == WorldPresets.NORMAL && first.identifier() == normal, "literal");

        Class.forName("net.minecraft.world.item.enchantment.Enchantments");
        var knockback = Identifier.parse("knockback");
        var enchantment = ResourceKey.create(Registries.ENCHANTMENT, knockback);
        check(enchantment.identifier() != knockback && enchantment == Enchantments.KNOCKBACK,
                "knockback already interned");

        // These classes were already initialized by bootstrap.
        Class.forName("net.minecraft.world.level.biome.Biomes");
        Class.forName("net.minecraft.world.item.equipment.EquipmentAssets");
    }

    public void onInitialize() {
        try {
            verify();
        } catch (ClassNotFoundException e) {
            throw new AssertionError(e);
        }
    }

    // On vanilla these initializers fail before the game registries exist.
    // The bridge must count each attempt and leave both factories unclaimed.
    public static void beforeBootstrap() throws ClassNotFoundException {
        var loader = ResourceKeyReflection.class.getClassLoader();
        Class.forName("net.minecraft.world.level.block.Blocks", false, loader);
        Class.forName("net.minecraft.world.item.Items", false, loader);
        Class.forName("net.minecraft.world.level.block.Blocks");
        Class.forName("net.minecraft.world.item.Items");
        var stone = Identifier.parse("stone");
        var stick = Identifier.parse("stick");
        check(ResourceKey.create(Registries.BLOCK, stone).identifier() == stone, "assumed Blocks");
        check(ResourceKey.create(Registries.ITEM, stick).identifier() == stick, "assumed Items");
    }

    // The test runner changes the release class or facts for this entrypoint.
    public static void unverified() throws ClassNotFoundException {
        check(Class.forName("net.minecraft.world.level.levelgen.Noises") == Noises.class,
                "unverified lookup");
    }

    public static void main(String[] args) throws Exception {
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        verify();
    }
}
