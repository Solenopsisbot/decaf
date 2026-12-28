import java.lang.reflect.Method;
import java.util.List;
import java.util.Map;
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
        System.out.println(map.getClass().getName() + " " + map.keySet() + " "
                + ((List<?>) map.get(args[0])).getClass().getName());
    }
}
