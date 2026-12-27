package fixture.registry;

import java.util.HashSet;
import java.util.List;
import java.util.Set;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.Item;

/** One registry's {@code keySet()} as a mod uses it. The bridge test reads the counts. */
public final class RegistryKeysProbe {
    private RegistryKeysProbe() {}

    public static final class Thing extends Item {
        Thing(Item.Properties properties) {
            super(properties);
        }
    }

    // This class is not rewritten, so the shims' static fields are read through their getters.
    private static Object read(String owner, String name) throws Exception {
        return Class.forName(owner).getMethod("$decaf$get$" + name).invoke(null);
    }

    @SuppressWarnings("unchecked")
    public static Object registry(String name) throws Exception {
        return (Registry<Object>) read("net.minecraft.core.registries.BuiltInRegistries", name);
    }

    public static Object id(String text) {
        return Identifier.parse(text);
    }

    @SuppressWarnings("unchecked")
    public static Object thing(String text) throws Exception {
        var root = (ResourceKey<Registry<Item>>) read("net.minecraft.core.registries.Registries", "ITEM");
        return new Thing(new Item.Properties().setId(ResourceKey.create(root, Identifier.parse(text))));
    }

    @SuppressWarnings("unchecked")
    public static void register(String text, Object thing) throws Exception {
        Registry.register((Registry<Object>) registry("ITEM"), Identifier.parse(text), thing);
    }

    @SuppressWarnings("unchecked")
    public static Object value(String text) throws Exception {
        return ((Registry<Object>) registry("ITEM")).getValue(Identifier.parse(text));
    }

    public static Object keys(Object registry) {
        return ((Registry<?>) registry).keySet();
    }

    public static boolean contains(Object keys, Object key) {
        return ((Set<?>) keys).contains(key);
    }

    /** One use of the set that is not {@code contains}. */
    @SuppressWarnings("unchecked")
    public static void use(Object object, Object id, String what) {
        Set<Object> keys = (Set<Object>) object;
        switch (what) {
            case "size" -> keys.size();
            case "isEmpty" -> keys.isEmpty();
            case "iterator" -> keys.iterator();
            case "spliterator" -> keys.spliterator();
            case "stream" -> keys.stream();
            case "parallelStream" -> keys.parallelStream();
            case "forEach" -> keys.forEach(key -> {});
            case "toArray" -> keys.toArray();
            case "toArray typed" -> keys.toArray(new Object[0]);
            case "toArray generator" -> keys.toArray(Object[]::new);
            case "containsAll" -> keys.containsAll(List.of(id));
            case "add" -> keys.add(id);
            case "addAll" -> keys.addAll(List.of(id));
            case "remove" -> keys.remove(id);
            case "removeAll" -> keys.removeAll(List.of(id));
            case "retainAll" -> keys.retainAll(List.of(id));
            case "removeIf" -> keys.removeIf(key -> true);
            case "clear" -> keys.clear();
            case "equals" -> keys.equals(Set.of());
            case "hashCode" -> keys.hashCode();
            case "toString" -> keys.toString();
            case "copy" -> new HashSet<>(keys);
            default -> throw new IllegalArgumentException(what);
        }
    }
}
