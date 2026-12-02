package demo;

import java.util.Optional;
import net.minecraft.core.DefaultedRegistry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;

public final class Probe {
    private static Identifier id(String value) { return Identifier.parse(value); }

    public static String rows() {
        DefaultedRegistry<Object> blocks = BuiltInRegistries.BLOCK;
        DefaultedRegistry<Object> items = BuiltInRegistries.ITEM;
        DefaultedRegistry<Object> entities = BuiltInRegistries.ENTITY_TYPE;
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

    public static String unknownBlockContains() {
        return Boolean.toString(BuiltInRegistries.BLOCK.containsKey(id("minecraft:unknown_block")));
    }

    public static String unknownItemGet() {
        return Boolean.toString(BuiltInRegistries.ITEM.get(id("minecraft:unknown_item")).isPresent());
    }

    public static String unknownBiomeContains() {
        return Boolean.toString(BuiltInRegistries.BIOME.containsKey(id("minecraft:unknown_biome")));
    }

    public static String unknownBiomeGet() {
        return Boolean.toString(BuiltInRegistries.BIOME.getOptional(id("minecraft:unknown_biome")).isPresent());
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
