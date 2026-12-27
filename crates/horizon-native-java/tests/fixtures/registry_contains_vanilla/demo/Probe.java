package demo;

import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;

/**
 * #721: what `BuiltInRegistries.ITEM` answers for a vanilla id, an id the mod
 * registered, and an id that is really missing. The three registry lookups
 * that read membership are `containsKey`, `getOptional` and `get`.
 *
 * The missing id is one the host has no registration for: the host is one
 * jar's, so its absence in that host is not the game registry's absence, and
 * Decaf counts it (the fixture asserts the counted call). Under Decaf only
 * `demo/` ships, so every call on a stubbed game class reaches the host's
 * model as a real mod's does.
 */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class Probe {
    /**
     * A mod's registration into the built-in item registry, as a mod does at
     * its registry step.
     */
    public static void register() {
        Registry items = BuiltInRegistries.ITEM;
        Registry.register(
            items, Identifier.fromNamespaceAndPath("demo", "test_item"), "value");
    }

    public static String rows() {
        Registry items = BuiltInRegistries.ITEM;
        Identifier stone = Identifier.withDefaultNamespace("stone");
        Identifier modded = Identifier.fromNamespaceAndPath("demo", "test_item");
        return String.join("|",
            Boolean.toString(items.containsKey(stone)),
            Boolean.toString(items.containsKey(modded)),
            Boolean.toString(items.getOptional(stone).isPresent()),
            Boolean.toString(items.getOptional(modded).isPresent()),
            Boolean.toString(items.get(stone).isPresent()),
            Boolean.toString(items.get(modded).isPresent()));
    }

    /** An id no registry in this host holds; Java answers `false`. */
    public static String missingContains() {
        return Boolean.toString(BuiltInRegistries.ITEM.containsKey(
            Identifier.fromNamespaceAndPath("minecraft", "not_a_real_item")));
    }

    /** The same id through `getOptional`; Java answers an empty `Optional`. */
    public static String missingOptional() {
        return Boolean.toString(BuiltInRegistries.ITEM.getOptional(
            Identifier.fromNamespaceAndPath("minecraft", "not_a_real_item")).isPresent());
    }

    /** The same id through `get`; Java answers an empty `Optional`. */
    public static String missingHolder() {
        return Boolean.toString(BuiltInRegistries.ITEM.get(
            Identifier.fromNamespaceAndPath("minecraft", "not_a_real_item")).isPresent());
    }

    /**
     * A vanilla block id outside `Blocks`'s 878 static fields: `minecraft:black_bed`
     * is one of the 408 color-collection blocks (`block_collection_ids_26_3.txt`),
     * so 26.3's full 1,286-entry block table answers `true` without counting.
     */
    public static String coloredBlock() {
        return Boolean.toString(BuiltInRegistries.BLOCK.containsKey(
            Identifier.fromNamespaceAndPath("minecraft", "black_bed")));
    }

    /** An id that is in no registry. */
    public static String missingBlock() {
        return Boolean.toString(BuiltInRegistries.BLOCK.containsKey(
            Identifier.fromNamespaceAndPath("minecraft", "not_a_real_block")));
    }

    /** A known membership read after a counted one: still exact. */
    public static String laterRead() {
        return Boolean.toString(BuiltInRegistries.ITEM.containsKey(
            Identifier.withDefaultNamespace("stone")));
    }
}