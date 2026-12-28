package fixture.registry;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.NoSuchElementException;
import java.util.Optional;
import java.util.Set;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;

/** Walks of the block registry as mods make them. The bridge test reads the counts. */
public final class RegistryViewsProbe {
    private RegistryViewsProbe() {}

    public static final class Lamp extends Block {
        Lamp(BlockBehaviour.Properties properties) {
            super(properties);
        }
    }

    // This class is not rewritten, so the shims' static fields are read through their getters.
    private static Object read(String owner, String name) throws Exception {
        return Class.forName(owner).getMethod("$decaf$get$" + name).invoke(null);
    }

    @SuppressWarnings("unchecked")
    public static Registry<Block> blocks() throws Exception {
        return (Registry<Block>) read("net.minecraft.core.registries.BuiltInRegistries", "BLOCK");
    }

    private static Object stone() throws Exception {
        return read("net.minecraft.world.level.block.Blocks", "STONE");
    }

    @SuppressWarnings("unchecked")
    private static ResourceKey<Block> key(String text) throws Exception {
        var root = (ResourceKey<Registry<Block>>) read("net.minecraft.core.registries.Registries", "BLOCK");
        return ResourceKey.create(root, Identifier.parse(text));
    }

    public static Object lamp(String text) throws Exception {
        return new Lamp(BlockBehaviour.Properties.of().setId(key(text)));
    }

    public static void register(String text, Object block) throws Exception {
        Registry.register(blocks(), Identifier.parse(text), (Block) block);
    }

    private static void check(boolean holds, String what) {
        if (!holds) throw new AssertionError(what);
    }

    /** Every view, with {@code lamps} as the last entries. */
    public static void walk(Object[] lamps) throws Exception {
        int size = 1286 + lamps.length;
        var walked = new ArrayList<Object>();
        Iterator<Block> blocks = blocks().iterator();
        while (blocks.hasNext()) walked.add(blocks.next());
        try {
            blocks.next();
            check(false, "next past the end");
        } catch (NoSuchElementException expected) {
            check(expected.getMessage() == null, "its message");
        }
        check(walked.size() == size, "iterator " + walked.size());
        check(walked.get(1) == stone(), "stone is Blocks.STONE");
        for (int i = 0; i < lamps.length; i++) check(walked.get(1286 + i) == lamps[i], "lamp " + i);
        var distinct = new IdentityHashMap<Object, Object>();
        for (Object block : walked) distinct.put(block, block);
        check(distinct.size() == size, "distinct " + distinct.size());

        Stream<Block> stream = blocks().stream();
        check(!stream.isParallel(), "parallel");
        check(same(stream.filter(block -> true).collect(Collectors.toList()), walked), "stream");
        var each = new ArrayList<Object>();
        blocks().forEach(each::add);
        check(same(each, walked), "forEach");

        Set<Map.Entry<ResourceKey<Block>, Block>> entries = blocks().entrySet();
        check(entries.getClass().getName().equals("java.util.Collections$UnmodifiableSet"), "class");
        check(entries.size() == size && !entries.isEmpty(), "entries " + entries.size());
        var byKey = new HashMap<Object, Object>();
        for (var entry : entries) byKey.put(entry.getKey(), entry.getValue());
        check(byKey.size() == size, "keys " + byKey.size());
        check(byKey.get(key("minecraft:stone")) == stone(), "stone by key");
        check(byKey.get(key("demo:lamp")) == lamps[0], "lamp by key");
        // One order, however it is read, and that of a map with the same keys.
        var order = new ArrayList<>(entries);
        check(order.equals(entries.stream().toList()), "stream order");
        var copy = new HashMap<Object, Object>();
        for (Object block : walked) {
            for (var entry : entries) {
                if (entry.getValue() == block) copy.put(entry.getKey(), block);
            }
        }
        check(new ArrayList<>(copy.entrySet()).equals(order), "map order");
        var first = order.getFirst();
        check(entries.contains(first) && entries.contains(Map.entry(first.getKey(), first.getValue())), "contains");
        check(!entries.contains(Map.entry(first.getKey(), new Object())) && !entries.contains("x"), "contains not");
        check(new HashSet<>(entries).equals(entries), "equals");
        for (Runnable write : List.<Runnable>of(entries::clear, () -> entries.remove(first), () -> first.setValue(null))) {
            try {
                write.run();
                check(false, "a write");
            } catch (UnsupportedOperationException expected) {
                check(expected.getMessage() == null, "its message");
            }
        }
    }

    private static boolean same(List<?> a, List<?> b) {
        if (a.size() != b.size()) return false;
        for (int i = 0; i < a.size(); i++) if (a.get(i) != b.get(i)) return false;
        return true;
    }

    /** {@code getOptional} of an id the registry lacks. */
    public static void absent(String text) throws Exception {
        Object found = blocks().getOptional(Identifier.parse(text));
        check(found == Optional.empty(), text);
    }

    public static Object present(String text) throws Exception {
        return blocks().getOptional(Identifier.parse(text)).orElseThrow();
    }

    public static Object view(String what) throws Exception {
        return switch (what) {
            case "iterator" -> blocks().iterator();
            case "stream" -> blocks().stream();
            case "entrySet" -> blocks().entrySet();
            default -> throw new IllegalArgumentException(what);
        };
    }

    /** One use of a view. */
    public static void use(Object view) {
        switch (view) {
            case Iterator<?> iterator -> iterator.next();
            case Stream<?> stream -> stream.findFirst();
            case Set<?> set -> set.iterator().next();
            default -> throw new IllegalArgumentException();
        }
    }
}
