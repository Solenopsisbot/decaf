package testprobe;

import decaf.rt.Refused;
import net.minecraft.core.HolderGetter;
import net.minecraft.core.HolderSet;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.tags.TagKey;
import net.minecraft.world.level.block.Block;

/**
 * The calls Farmer's Delight's {@code ModItems.knifeItem} makes: a lookup over the block registry
 * and its tag sets. The caller reads the counts between these methods.
 */
public final class RegistrationLookupProbe {
    private RegistrationLookupProbe() {}

    private static Registry<Block> blocks;
    private static TagKey<Block> tag;
    private static ResourceKey<Block> key;
    private static HolderGetter<Block> lookup;
    private static HolderSet.Named<Block> set;

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    private static String refused(String what, Runnable call) {
        try {
            call.run();
        } catch (Refused expected) {
            return expected.getMessage();
        }
        throw new AssertionError("answered " + what);
    }

    private static HolderGetter<Block> acquire() {
        return BuiltInRegistries.acquireBootstrapRegistrationLookup(blocks);
    }

    /** Everything the calls below read, so that they count nothing of their own. */
    public static void prepare(ResourceKey<Registry<Block>> registryKey, Registry<Block> registry) {
        blocks = registry;
        var id = Identifier.parse("lookupprobe:thing");
        tag = TagKey.create(registryKey, id);
        key = ResourceKey.create(registryKey, id);
        check(blocks != null, "BLOCK");
    }

    /** The game's class, another object for each call, with Object's own identity methods. */
    public static void acquired() {
        lookup = acquire();
        var other = acquire();
        check("net.minecraft.core.MappedRegistry$1".equals(lookup.getClass().getName()), "class");
        check(lookup.getClass() == other.getClass() && lookup != other, "a new lookup");
        check(lookup.equals(lookup) && !lookup.equals(other), "equals");
        check(lookup.hashCode() == System.identityHashCode(lookup), "hashCode");
    }

    /** The call returns, for a tag no data pack has named yet. */
    public static void tagSet() {
        set = lookup.getOrThrow(tag);
        check(set != null, "a set");
    }

    /** Neither bound nor unbound, and no member: each question names the counted call. */
    public static void tagSetRefusesEveryUse() {
        use("isBound", set::isBound);
        use("size", set::size);
        use("contains", () -> set.contains(null));
        use("key", set::key);
        use("unwrap", set::unwrap);
        use("unwrapKey", set::unwrapKey);
        use("stream", set::stream);
        use("iterator", set::iterator);
        use("toString", set::toString);
    }

    private static void use(String what, Runnable call) {
        var message = refused(what, call);
        check(message != null && message.contains("MappedRegistry$1#getOrThrow"),
                what + ": " + message);
    }

    public static void getTag() {
        refused("get(TagKey)", () -> lookup.get(tag));
    }

    public static void getKey() {
        refused("get(ResourceKey)", () -> lookup.get(key));
    }

    public static void getOrThrowKey() {
        refused("getOrThrow(ResourceKey)", () -> lookup.getOrThrow(key));
    }

    public static void canSerialize() {
        refused("canSerialize", () -> lookup.canSerialize(lookup));
    }

    public static void randomElement() {
        refused("getRandomElementOf", () -> lookup.getRandomElementOf(tag, null));
    }

    /** The factory is not answered: its counted placeholder refuses the first use. */
    public static void unanswered() {
        var unknown = acquire();
        var message = refused("getOrThrow", () -> unknown.getOrThrow(tag));
        check(message != null && message.contains("#acquireBootstrapRegistrationLookup"),
                "refusal: " + message);
    }
}
