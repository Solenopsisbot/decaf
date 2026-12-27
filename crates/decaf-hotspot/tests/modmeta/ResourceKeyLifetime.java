package probe;

import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.equipment.EquipmentAssets;
import net.minecraft.world.item.enchantment.Enchantments;
import net.minecraft.world.level.levelgen.presets.WorldPresets;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.levelgen.Noises;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.tags.BiomeTags;
import net.minecraft.tags.BlockItemTags;
import net.minecraft.tags.BlockTags;
import net.minecraft.tags.ItemTags;
import net.minecraft.tags.TagKey;

// Run directly against the 26.3 server jar on Java 25 with -Xmx256m so
// bounded allocation pressure can also collect promoted objects.
public final class ResourceKeyLifetime implements ModInitializer {
    private static ResourceKey<Object> held;
    private static final byte[][] pressure = new byte[1024][];

    private static void check(boolean ok, String label) {
        if (!ok) throw new AssertionError(label);
    }

    private static Identifier id() {
        return Identifier.parse("fixture:same");
    }

    private static WeakReference<?>[] create() {
        var first = id();
        var second = id();
        var registry = ResourceKey.createRegistryKey(first);
        var again = ResourceKey.createRegistryKey(second);
        check(first != second && first.equals(second), "equal inputs");
        check(registry == again && again.identifier() == first, "first registry identifier");
        var location = id();
        var entry = ResourceKey.create(registry, location);
        var other = ResourceKey.create(again, second);
        check(entry == other && other.identifier() == location, "first entry identifier");
        check(entry.registry() == first && first != location, "equal fields are distinct");
        check(entry.registryKey() == registry, "live registry");
        var another = ResourceKey.create(Registries.BIOME, second);
        check(another.identifier() == second && another.registry() == Registries.BIOME.identifier(),
                "distinct registries");
        held = entry;
        return new WeakReference<?>[] {
            new WeakReference<>(registry), new WeakReference<>(first), new WeakReference<>(location),
            new WeakReference<>(entry), new WeakReference<>(another), new WeakReference<>(second),
            new WeakReference<>(Registries.BIOME.identifier())
        };
    }

    private static void collect(WeakReference<?> ref, String label) {
        for (int i = 0; i < 32768 && !ref.refersTo(null); i++) {
            pressure[i % pressure.length] = new byte[1 << 16];
            // Guava MapMaker cleans up stale weak values on subsequent writes.
            if (i % 128 == 0) ResourceKey.createRegistryKey(Identifier.parse("fixture:gc_" + i));
        }
        java.util.Arrays.fill(pressure, null);
        check(ref.get() == null, label);
    }

    private static void verifyHeld(WeakReference<?>[] refs) {
        check(refs[1].get() != null && held.registry() == refs[1].get(), "held registry name");
        check(refs[2].get() != null && held.identifier() == refs[2].get(), "held location");
        check(refs[6].get() == Registries.BIOME.identifier(), "static location across GC");
        var fresh = id();
        var replacement = ResourceKey.createRegistryKey(fresh);
        check(replacement.identifier() == fresh, "new registry generation");
        check(ResourceKey.create(replacement, id()) == held && held.registry() != fresh,
                "old entry keeps original registry name");
        check(held.registryKey() == replacement, "registryKey re-interns");
    }

    private static TagKey<Object> heldTag;

    private static WeakReference<?>[] createTag() {
        var name = Identifier.parse("fixture:tags");
        var registry = ResourceKey.<Object>createRegistryKey(name);
        var location = id();
        heldTag = TagKey.create(registry, location);
        var loser = id();
        check(TagKey.create(registry, loser) == heldTag, "same live tag");
        return new WeakReference<?>[] {
            new WeakReference<>(loser), new WeakReference<>(heldTag), new WeakReference<>(registry),
            new WeakReference<>(name), new WeakReference<>(location)
        };
    }

    private static void verifyTag(WeakReference<?>[] refs) {
        var registry = heldTag.registry();
        check(registry == refs[2].get() && registry.identifier() == refs[3].get(), "tag registry");
        check(registry == ResourceKey.createRegistryKey(Identifier.parse("fixture:tags")),
                "tag keeps registry interned");
        check(heldTag.location() == refs[4].get() && heldTag.location() == heldTag.location(),
                "tag location");
    }

    private static void tagLifetime() {
        var refs = createTag();
        collect(refs[0], "duplicate tag retained second input");
        verifyTag(refs);
        heldTag = null;
        for (int i = 1; i < refs.length; i++) collect(refs[i], "released tag field " + i);
        var name = Identifier.parse("fixture:tags");
        var location = id();
        var next = TagKey.create(ResourceKey.createRegistryKey(name), location);
        check(next.registry().identifier() == name && next.location() == location,
                "new tag generation");
    }

    private static WeakReference<?> unrootedTag(Identifier location) {
        return new WeakReference<>(TagKey.create(Registries.BIOME, location));
    }

    private static WeakReference<?>[] staticTags() {
        var first = Identifier.parse("wool");
        var second = Identifier.parse("wool");
        var wool = TagKey.create(Registries.BLOCK, first);
        check(wool == BlockTags.WOOL && wool == TagKey.create(Registries.BLOCK, second),
                "interned wool");
        check(wool.registry() == Registries.BLOCK && wool.location() != first
                && wool.location() != second, "bootstrapped tag fields");
        check(wool.location() == ItemTags.WOOL.location(), "shared BlockItemTagId input");
        var dirt = BlockTags.DIRT;
        var id = Identifier.parse("dirt");
        check(dirt == TagKey.create(Registries.BLOCK, id) && dirt.location() != id
                && dirt.location() == BlockTags.DIRT.location(), "field first");
        var planks = BlockItemTags.PLANKS;
        check(planks.block() == BlockTags.PLANKS && planks.item() == ItemTags.PLANKS
                && planks.block().location() == planks.item().location(), "record first");

        var expired = Identifier.parse("is_forest");
        collect(unrootedTag(expired), "late tag pinned before initialization");
        var ocean = Identifier.parse("is_ocean");
        var tag = TagKey.create(Registries.BIOME, ocean);
        check(tag.location() == ocean && BiomeTags.IS_BEACH != null, "late tag owner");
        check(BiomeTags.IS_FOREST.location() != expired, "revived collected tag");
        var river = Identifier.parse("is_river");
        check(TagKey.create(Registries.BIOME, river).location() != river, "initialized sibling");
        return new WeakReference<?>[] {
            new WeakReference<>(first), new WeakReference<>(second), new WeakReference<>(wool.location()),
            new WeakReference<>(tag), new WeakReference<>(ocean)
        };
    }

    private static void staticTagLifetime() {
        var refs = staticTags();
        collect(refs[0], "retained first duplicate tag location");
        collect(refs[1], "retained second duplicate tag location");
        check(refs[2].get() == BlockTags.WOOL.location(), "static tag location across GC");
        check(refs[3].get() == BiomeTags.IS_OCEAN && refs[4].get() == BiomeTags.IS_OCEAN.location()
                && BiomeTags.IS_OCEAN.registry() == Registries.BIOME, "late tag across GC");
    }

    private static WeakReference<?>[] staticKeys() {
        var top = ResourceKey.<Registry<Biome>>createRegistryKey(Identifier.parse("fixture:top"));
        var name = Identifier.parse("worldgen/biome");
        var nested = ResourceKey.create(top, name);
        var id = Identifier.parse("desert");
        var desert = ResourceKey.create(nested, id);
        check(desert == Biomes.DESERT && desert.identifier() != id, "bootstrapped desert");
        check(desert.registry() != name && desert.registry() == Registries.BIOME.identifier(),
                "original registry name");
        var plains = Biomes.PLAINS;
        var duplicate = ResourceKey.create(nested, Identifier.parse("plains"));
        check(duplicate == plains && duplicate.registry() == Registries.BIOME.identifier(),
                "already read static key");
        var itemTop = ResourceKey.<Registry<Item>>createRegistryKey(Identifier.parse("fixture:items"));
        var itemName = Identifier.parse("item");
        var stone = Identifier.parse("stone");
        var item = ResourceKey.create(ResourceKey.create(itemTop, itemName), stone);
        check(item.identifier() != stone && item.registry() == Registries.ITEM.identifier(),
                "bootstrapped item");
        var equipment = Identifier.parse("equipment_asset");
        var root = ResourceKey.createRegistryKey(equipment);
        check(root == (Object) EquipmentAssets.ROOT_ID && root.identifier() != equipment,
                "bootstrapped equipment");

        var knockback = Identifier.parse("knockback");
        var enchantment = ResourceKey.create(Registries.ENCHANTMENT, knockback);
        check(enchantment == Enchantments.KNOCKBACK && enchantment.identifier() == knockback,
                "late enchantment");
        var normal = Identifier.parse("normal");
        var preset = ResourceKey.create(Registries.WORLD_PRESET, normal);
        check(preset == WorldPresets.NORMAL && preset.identifier() == normal, "late world preset");

        // The first Noises read initializes every sibling. Both fields of an
        // already interned sibling must survive even if it wasn't the field read.
        var noiseName = Identifier.parse("worldgen/noise");
        var noiseParent = ResourceKey.create(top, noiseName);
        var temp = Identifier.parse("temperature");
        var key = ResourceKey.create(noiseParent, temp);
        check(key.registry() == noiseName && key.identifier() == temp, "before Noises");
        var erosion = Identifier.parse("erosion");
        check(Noises.VEGETATION != null, "initialize Noises");
        check(ResourceKey.create(Registries.NOISE, erosion).identifier() != erosion, "after Noises");
        return new WeakReference<?>[] {
            new WeakReference<>(desert.registry()), new WeakReference<>(desert.identifier()),
            new WeakReference<>(key), new WeakReference<>(noiseName), new WeakReference<>(temp),
            new WeakReference<>(name), new WeakReference<>(id)
        };
    }

    public void onInitialize() {
        staticTagLifetime();
        tagLifetime();
        var statics = staticKeys();
        collect(statics[5], "nested name retained");
        collect(statics[6], "duplicate location retained");
        check(statics[0].get() == Biomes.DESERT.registry()
                && statics[1].get() == Biomes.DESERT.identifier(), "static fields across GC");
        check(statics[2].get() == Noises.TEMPERATURE
                && statics[3].get() == Noises.TEMPERATURE.registry()
                && statics[4].get() == Noises.TEMPERATURE.identifier(), "promoted fields across GC");
        check(Registries.BIOME.identifier() == Registries.BIOME.identifier(), "static location");
        var refs = create();
        collect(refs[0], "entry retained registry key");
        collect(refs[4], "unheld key");
        collect(refs[5], "unheld identifier");
        verifyHeld(refs);
        held = null;
        collect(refs[3], "released key");
        collect(refs[1], "released registry name");
        collect(refs[2], "released location");
        var next = id();
        var key = ResourceKey.create(ResourceKey.createRegistryKey(id()), next);
        check(key.identifier() == next, "new entry generation");
    }

    public static void main(String[] args) {
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        new ResourceKeyLifetime().onInitialize();
    }
}
