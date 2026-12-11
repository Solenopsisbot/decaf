package demo;

import net.minecraft.core.Holder;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;

@SuppressWarnings({"rawtypes", "unchecked"})
public final class Probe {
    private static Identifier id(String value) { return Identifier.parse(value); }

    public static String rows() {
        Registry blocks = BuiltInRegistries.BLOCK;
        Registry items = BuiltInRegistries.ITEM;
        Registry entities = BuiltInRegistries.ENTITY_TYPE;
        Object stone = blocks.getValue(id("minecraft:stone"));
        Object diamond = items.getValue(id("minecraft:diamond"));
        return String.join("|",
            Boolean.toString(blocks.containsKey(id("minecraft:stone"))),
            Boolean.toString(items.containsKey(id("minecraft:diamond"))),
            Boolean.toString(entities.containsKey(id("minecraft:pig"))),
            Boolean.toString(blocks.get(id("minecraft:stone")).isPresent()),
            Boolean.toString(items.getOptional(id("minecraft:diamond")).isPresent()),
            Boolean.toString(stone == blocks.get(id("minecraft:stone")).get()),
            Boolean.toString(diamond == items.getValue(id("minecraft:diamond"))),
            blocks.getKey(stone).toString(),
            items.getKey(diamond).toString(),
            Boolean.toString(blocks.getResourceKey(stone).isPresent()),
            Boolean.toString(items.getResourceKey(diamond).isPresent()));
    }

    public static String holders() {
        Registry blocks = BuiltInRegistries.BLOCK;
        Holder.Reference first = (Holder.Reference) blocks.get(id("minecraft:stone")).get();
        Holder.Reference second = (Holder.Reference) blocks.get(id("minecraft:stone")).get();
        ResourceKey key = ResourceKey.create(blocks.key(), id("minecraft:stone"));
        Holder.Reference byKey = (Holder.Reference) blocks.get(key).get();
        return first.getClass().getName() + "|" + first.isBound() + "|"
            + (first == second) + "|" + first.equals(second) + "|" + (first == byKey)
            + "|" + (first.value() == blocks.getValue(id("minecraft:stone")))
            + "|" + first.is(id("minecraft:stone")) + "|" + first.is(id("minecraft:dirt"))
            + "|" + first.is(key) + "|" + (first.key() == key) + "|" + first.key()
            + "|" + (blocks.getOptional(key).get() == first.value());
    }

    public static String unknownBlockContains() {
        return Boolean.toString(BuiltInRegistries.BLOCK.containsKey(id("minecraft:unknown_block")));
    }

    public static String unknownItemGet() {
        return Boolean.toString(BuiltInRegistries.ITEM.get(id("minecraft:unknown_item")).isPresent());
    }

    public static String unknownItemKeyGet() {
        Registry registry = BuiltInRegistries.ITEM;
        ResourceKey key = ResourceKey.create(registry.key(), id("minecraft:unknown_item"));
        return Boolean.toString(registry.get(key).isPresent());
    }

    public static String unknownItemKeyOptional() {
        Registry registry = BuiltInRegistries.ITEM;
        ResourceKey key = ResourceKey.create(registry.key(), id("minecraft:unknown_item"));
        return Boolean.toString(registry.getOptional(key).isPresent());
    }

    public static String unknownRegistryContains() {
        return Boolean.toString(BuiltInRegistries.MOB_EFFECT.containsKey(id("minecraft:unknown_biome")));
    }

    public static String unknownRegistryGet() {
        return Boolean.toString(BuiltInRegistries.MOB_EFFECT.getOptional(id("minecraft:unknown_biome")).isPresent());
    }

    public static String unknownEntityContains() {
        return Boolean.toString(BuiltInRegistries.ENTITY_TYPE.containsKey(id("minecraft:unknown_entity")));
    }

    public static String unknownEntityGet() {
        return Boolean.toString(BuiltInRegistries.ENTITY_TYPE.getOptional(id("minecraft:unknown_entity")).isPresent());
    }

    public static String unknownEntityValue() {
        return Boolean.toString(BuiltInRegistries.ENTITY_TYPE.getValue(id("minecraft:unknown_entity")) != null);
    }

    public static String laterRead() {
        return Boolean.toString(BuiltInRegistries.BLOCK.containsKey(id("minecraft:stone")));
    }
}
