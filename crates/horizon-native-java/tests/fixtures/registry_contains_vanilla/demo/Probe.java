package demo;

import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;

/**
 * #721: what `BuiltInRegistries.ITEM` answers for a vanilla id, an id the mod
 * registered, and an id that is really missing. The three registry lookups
 * that read membership are `containsKey`, `getOptional` and `get`.
 *
 * Under Decaf only `demo/` ships, so every call on a stubbed game class
 * reaches the host's model as a real mod's does.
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
        Identifier missing = Identifier.fromNamespaceAndPath("minecraft", "not_a_real_item");
        return String.join("|",
            Boolean.toString(items.containsKey(stone)),
            Boolean.toString(items.containsKey(modded)),
            Boolean.toString(items.containsKey(missing)),
            Boolean.toString(items.getOptional(stone).isPresent()),
            Boolean.toString(items.getOptional(modded).isPresent()),
            Boolean.toString(items.getOptional(missing).isPresent()),
            Boolean.toString(items.get(stone).isPresent()),
            Boolean.toString(items.get(modded).isPresent()),
            Boolean.toString(items.get(missing).isPresent()));
    }

    /**
     * A vanilla block id the host's captured `Blocks` table does not hold:
     * `minecraft:black_bed` is registered from another 26.3 class, so the
     * block registry's contents are not complete in the model.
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