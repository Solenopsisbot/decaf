import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.fabricmc.loader.api.LanguageAdapter;
import net.fabricmc.loader.api.ModContainer;
import net.fabricmc.loader.impl.entrypoint.EntrypointStorage;

/** Prints what the real Fabric Loader 0.20.1 storage holds after {@code args} were added as keys. */
public final class Real {
    public static void main(String[] args) throws Exception {
        var storage = new EntrypointStorage();
        Method create = EntrypointStorage.class.getDeclaredMethod("getOrCreateEntries", String.class);
        create.setAccessible(true);
        for (String key : args) create.invoke(storage, key);
        var field = EntrypointStorage.class.getDeclaredField("entryMap");
        field.setAccessible(true);
        var map = (Map<?, ?>) field.get(storage);
        // A null key is the map's own: null before a mod puts one, then what it holds.
        if (!storage.getEntrypointContainers(null, Runnable.class).isEmpty() || storage.hasEntrypoints(null)) {
            throw new AssertionError("null key before");
        }
        var type = Class.forName(EntrypointStorage.class.getName() + "$NewEntry").getDeclaredConstructors()[0];
        type.setAccessible(true);
        LanguageAdapter adapter = new LanguageAdapter() {
            @Override public <T> T create(ModContainer mod, String value, Class<T> kind) {
                return kind.cast((Runnable) () -> {});
            }
        };
        @SuppressWarnings("unchecked")
        var open = (Map<String, List<Object>>) field.get(storage);
        open.put(null, new ArrayList<>(List.of(type.newInstance(null, adapter, "a.B"))));
        var containers = storage.getEntrypointContainers(null, Runnable.class);
        var made = storage.getEntrypoints(null, Runnable.class);
        if (containers.size() != 1 || made.size() != 1 || containers.get(0).getEntrypoint() != made.get(0)
                || !containers.get(0).getDefinition().equals("a.B") || !storage.hasEntrypoints(null)) {
            throw new AssertionError("null key after");
        }
        open.remove(null);
        System.out.println(map.getClass().getName() + " " + map.keySet() + " "
                + ((List<?>) map.get(args[0])).getClass().getName());
    }
}
