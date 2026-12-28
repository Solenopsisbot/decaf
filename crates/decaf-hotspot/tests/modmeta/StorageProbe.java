package probe;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.LanguageAdapter;
import net.fabricmc.loader.impl.FabricLoaderImpl;
import net.fabricmc.loader.impl.ModContainerImpl;
import net.fabricmc.loader.impl.entrypoint.EntrypointStorage;
import net.fabricmc.loader.impl.util.DefaultLanguageAdapter;

/** What mods do to Fabric Loader's entrypoint storage by reflection, one static method each. */
public final class StorageProbe {
    static final List<String> LOG = new ArrayList<>();
    static ModContainerImpl owner;

    private static void check(boolean held, String what) {
        if (!held) throw new AssertionError(what);
    }

    private static Field field(Class<?> type, String name) throws Exception {
        Field field = type.getDeclaredField(name);
        field.setAccessible(true);
        return field;
    }

    @SuppressWarnings("unchecked")
    private static Map<String, List<Object>> map() throws Exception {
        Field storageField = FabricLoaderImpl.class.getDeclaredField("entrypointStorage");
        try {
            storageField.get(FabricLoaderImpl.INSTANCE);
            throw new AssertionError("read without access");
        } catch (IllegalAccessException expected) {
        }
        storageField.setAccessible(true);
        try {
            storageField.get("another object");
            throw new AssertionError("read of another object");
        } catch (IllegalArgumentException expected) {
        }
        Object storage = storageField.get(FabricLoaderImpl.INSTANCE);
        check(storage.getClass() == EntrypointStorage.class && storage == storageField.get(FabricLoader.getInstance()),
                "storage");
        Field entries = field(EntrypointStorage.class, "entryMap");
        Object map = entries.get(storage);
        check(map == entries.get(storage), "one map");
        return (Map<String, List<Object>>) map;
    }

    private static Object entry(LanguageAdapter adapter, Class<?> type) throws Exception {
        Constructor<?> constructor = Class.forName("net.fabricmc.loader.impl.entrypoint.EntrypointStorage$NewEntry")
                .getDeclaredConstructor(ModContainerImpl.class, LanguageAdapter.class, String.class);
        constructor.setAccessible(true);
        owner = FabricLoader.getInstance().getModContainer("b_other").map(ModContainerImpl.class::cast).get();
        Object made = constructor.newInstance(owner, adapter, type.getName());
        check(made.getClass() == constructor.getDeclaringClass()
                && made != constructor.newInstance(owner, adapter, type.getName()), "entry");
        return made;
    }

    public static void add() throws Exception {
        var map = map();
        String shape = map.getClass().getName() + " " + map.keySet() + " " + map.get("main").getClass().getName();
        check(shape.equals("@SHAPE@"), shape);
        check(map.get("main").size() == 1 && map.get("client").size() == 1 && map.get("absent") == null, "sizes");
        check(DefaultLanguageAdapter.INSTANCE == DefaultLanguageAdapter.INSTANCE
                && DefaultLanguageAdapter.INSTANCE.getClass() == DefaultLanguageAdapter.class, "adapter");
        map.get("main").add(entry(DefaultLanguageAdapter.INSTANCE, Added.class));
        map.get("client").add(entry(DefaultLanguageAdapter.INSTANCE, Added.class));
        check(map().get("main").size() == 2, "added");
    }

    public static void read() throws Exception {
        map();
    }

    public static void create() throws Exception {
        map().computeIfAbsent("server", key -> new ArrayList<>())
                .add(entry(DefaultLanguageAdapter.INSTANCE, Added.class));
    }

    /** Keys no metadata has: null, and an empty one. */
    public static void nullKey() throws Exception {
        var map = map();
        var loader = FabricLoader.getInstance();
        check(loader.getEntrypoints(null, ModInitializer.class).isEmpty()
                && loader.getEntrypointContainers(null, ModInitializer.class).isEmpty(), "no null key");
        loader.invokeEntrypoints(null, ModInitializer.class, made -> check(false, "invoked"));
        for (String key : new String[] {null, ""}) {
            Added.made = null;
            map.put(key, new ArrayList<>(List.of(entry(DefaultLanguageAdapter.INSTANCE, Added.class))));
            var containers = loader.getEntrypointContainers(key, ModInitializer.class);
            check(containers.size() == 1 && Added.made == null, "containers of " + key);
            var container = containers.get(0);
            check(container.getProvider() == owner && container.getDefinition().equals("probe.StorageProbe$Added"),
                    "container of " + key);
            var seen = new ArrayList<Object>();
            loader.invokeEntrypoints(key, ModInitializer.class, seen::add);
            check(seen.size() == 1 && seen.get(0) == Added.made && Added.made != null, "invoked " + key);
            check(container.getEntrypoint() == Added.made
                    && loader.getEntrypoints(key, ModInitializer.class).equals(seen), "one instance of " + key);
            var failure = new IllegalStateException("handler");
            try {
                loader.invokeEntrypoints(key, ModInitializer.class, made -> {
                    throw failure;
                });
                throw new AssertionError("no failure of " + key);
            } catch (RuntimeException gathered) {
                check(gathered.getCause() == failure && gathered.getMessage().equals("Could not execute entrypoint "
                        + "stage '" + key + "' due to errors, provided by 'b_other' at 'probe.StorageProbe$Added'!"),
                        gathered.toString());
            }
        }
    }

    /** One entry under two keys, neither of them in the metadata. */
    public static void sharedKeys() throws Exception {
        Object entry = entry(DefaultLanguageAdapter.INSTANCE, Added.class);
        for (String key : new String[] {"", null}) {
            map().put(key, new ArrayList<>(List.of(entry)));
            FabricLoader.getInstance().getEntrypointContainers(key, ModInitializer.class);
        }
    }

    public static void removed() throws Exception {
        map().get("main").clear();
    }

    public static void foreign() throws Exception {
        map().get("main").add("an entry");
    }

    public static void shared() throws Exception {
        Object entry = entry(DefaultLanguageAdapter.INSTANCE, Added.class);
        map().get("main").add(entry);
        map().get("server").add(entry);
    }

    public static void otherField() throws Exception {
        field(FabricLoaderImpl.class, "modMap");
    }

    public static void otherAdapter() throws Exception {
        entry(null, Added.class);
    }

    public static void instanceMap() throws Exception {
        field(map().get("main").get(0).getClass(), "instanceMap");
    }

    interface Query {
        List<?> ask(String key, Class<?> type);
    }

    public static void reference() throws Exception {
        map();
        Query query = FabricLoader.getInstance()::getEntrypointContainers;
        query.ask("main", ModInitializer.class);
    }

    public static final class First implements ModInitializer {
        @Override public void onInitialize() {
            LOG.add("first");
        }
    }

    public static final class Second implements ModInitializer {
        @Override public void onInitialize() {
            throw new AssertionError("not a stage of this launch");
        }
    }

    public static final class Added implements ModInitializer {
        static Added made;

        public Added() {
            check(made == null, "one instance");
            made = this;
        }

        @Override public void onInitialize() {
            LOG.add("added");
        }
    }

    public static final class Last implements DedicatedServerModInitializer {
        @Override public void onInitializeServer() {
            check(LOG.equals(List.of("first", "added")), LOG.toString());
            var loader = FabricLoader.getInstance();
            var containers = loader.getEntrypointContainers("main", ModInitializer.class);
            check(containers.size() == 2, "containers");
            var first = containers.get(0);
            check(first.getProvider() == loader.getModContainer("a_base").get()
                    && first.getDefinition().equals("probe.StorageProbe$First"), "declared container");
            var added = containers.get(1);
            check(added.getProvider() == owner && added.getEntrypoint() == Added.made
                    && added.getDefinition().equals("probe.StorageProbe$Added"), "added container");
            check(loader.getEntrypoints("main", ModInitializer.class).get(1) == Added.made, "entrypoints");
            var seen = new ArrayList<Object>();
            loader.invokeEntrypoints("main", ModInitializer.class, seen::add);
            check(seen.size() == 2 && seen.get(1) == Added.made, "invoked");
            check(loader.getEntrypoints("absent", ModInitializer.class).isEmpty(), "absent key");
        }
    }
}
