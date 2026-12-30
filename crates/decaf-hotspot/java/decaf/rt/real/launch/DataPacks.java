package decaf.rt.real.launch;

import java.lang.management.ManagementFactory;
import java.lang.management.MemoryPoolMXBean;
import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.nio.file.Path;
import java.nio.file.PathMatcher;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Executor;
import java.util.concurrent.Future;
import java.util.function.Function;
import javax.management.ObjectName;

/**
 * A measurement, not a part of the launch: the game's own data pack load, called at the stop, out
 * of the game's order (docs/hotspot/real-startup.md, "Measuring the data pack load"). Only
 * {@code DECAF_REAL_DATA_PACKS} makes Rust call it. It does what the game's test server does before
 * it makes a server: no services, no EULA, no world folder.
 */
public final class DataPacks {
    private DataPacks() {}

    /** What the load made, kept alive as a server would keep it. */
    static Object[] kept;

    private static Object made(Class<?> type, Object... args) throws Exception {
        for (Constructor<?> one : type.getConstructors()) {
            if (one.getParameterCount() == args.length) return one.newInstance(args);
        }
        throw new NoSuchMethodException(type + " with " + args.length + " parameters");
    }

    private static Method method(Class<?> type, String name, int parameters) throws Exception {
        for (Method one : type.getMethods()) {
            if (one.getName().equals(name) && one.getParameterCount() == parameters && !one.isBridge()) return one;
        }
        throw new NoSuchMethodException(type + "." + name);
    }

    private static Object call(Object on, String name, Object... args) throws Exception {
        return method(on.getClass(), name, args.length).invoke(on, args);
    }

    /**
     * Load every data pack a new world of a dedicated server has, with its normal dimensions, and
     * keep the result. {@code packs} is an empty folder for the world's own packs.
     */
    public static String[] load(ClassLoader game, String packs) throws Throwable {
        try {
            return loaded(name -> {
                try {
                    return Class.forName("net.minecraft." + name, true, game);
                } catch (ClassNotFoundException e) {
                    throw new IllegalStateException(e);
                }
            }, game, packs);
        } catch (InvocationTargetException e) {
            throw e.getCause();
        }
    }

    private static String[] loaded(Function<String, Class<?>> type, ClassLoader game, String packs) throws Exception {
        PathMatcher any = path -> true;
        Object validator = made(type.apply("world.level.validation.DirectoryValidator"), any);
        Class<?> source = type.apply("server.packs.repository.ServerPacksSource");
        Object repository = source.getMethod("createPackRepository", Path.class, validator.getClass())
                .invoke(null, Path.of(packs), validator);
        Object settings = type.apply("world.level.WorldDataConfiguration").getField("DEFAULT").get(null);
        // safeMode false, initMode true: the game's own arguments for a world that does not exist yet.
        Object pack = made(type.apply("server.WorldLoader$PackConfig"), repository, settings, false, true);
        Object init = made(type.apply("server.WorldLoader$InitConfig"), pack,
                type.apply("commands.Commands$CommandSelection").getField("DEDICATED").get(null),
                type.apply("server.permissions.LevelBasedPermissionSet").getField("OWNER").get(null));
        Class<?> registries = type.apply("core.registries.Registries");
        Object stems = registries.getField("LEVEL_STEM").get(null), presets = registries.getField("WORLD_PRESET").get(null);
        Object normal = type.apply("world.level.levelgen.presets.WorldPresets").getField("NORMAL").get(null);
        Class<?> output = type.apply("server.WorldLoader$DataLoadOutput");
        Class<?> provider = type.apply("core.HolderLookup$Provider"), access = type.apply("core.RegistryAccess");
        Class<?> lookup = type.apply("core.HolderGetter"), holder = type.apply("core.Holder"), key = type.apply("resources.ResourceKey");
        Class<?> suppliers = type.apply("server.WorldLoader$WorldDataSupplier"), results = type.apply("server.WorldLoader$ResultFactory");
        Object supplier = Proxy.newProxyInstance(game, new Class<?>[] {suppliers}, (self, method, args) -> {
            Object world = call(args[0], "datapackWorldRegistries"), dimensions = call(args[0], "datapackDimensions");
            Object preset = holder.getMethod("value").invoke(lookup.getMethod("getOrThrow", key)
                    .invoke(provider.getMethod("lookupOrThrow", key).invoke(world, presets), normal));
            Object made = call(preset, "createWorldDimensions");
            Object baked = call(made, "bake", access.getMethod("lookupOrThrow", key).invoke(dimensions, stems));
            return made(output, made, call(baked, "dimensionsRegistryAccess"));
        });
        Object result = Proxy.newProxyInstance(game, new Class<?>[] {results}, (self, method, args) -> args.clone());
        Class<?> util = type.apply("util.Util");
        Executor background = (Executor) util.getMethod("backgroundExecutor").invoke(null);
        Method load = method(type.apply("server.WorldLoader"), "load", 5);
        Function<Executor, Object> start = main -> {
            try {
                return load.invoke(null, init, supplier, result, background, main);
            } catch (InvocationTargetException e) {
                throw new IllegalStateException(e.getCause());
            } catch (IllegalAccessException e) {
                throw new IllegalStateException(e);
            }
        };
        Object[] made = (Object[]) ((Future<?>) util.getMethod("blockUntilDone", Function.class).invoke(null, start)).get();
        kept = new Object[] {repository, made};
        List<String> rows = new ArrayList<>();
        rows.add("packs " + ((java.util.Collection<?>) call(repository, "getSelectedIds")).size());
        rows.add("recipes " + ((java.util.Collection<?>) call(call(made[1], "getRecipeManager"), "getRecipes")).size());
        Object all = call(made[2], "compositeAccess");
        rows.add("registries " + ((java.util.stream.Stream<?>) access.getMethod("registries").invoke(all)).count());
        return rows.toArray(new String[0]);
    }

    /** The JVM's memory pools outside the Java heap: name, used and committed bytes. */
    public static String[] pools() {
        List<String> rows = new ArrayList<>();
        for (MemoryPoolMXBean one : ManagementFactory.getMemoryPoolMXBeans()) {
            if (one.getType() == java.lang.management.MemoryType.HEAP) continue;
            rows.add(one.getName() + "\t" + one.getUsage().getUsed() + "\t" + one.getUsage().getCommitted());
        }
        return rows.toArray(new String[0]);
    }

    /** The first lines of the JVM's own {@code GC.class_histogram}. */
    public static String[] histogram() throws Exception {
        String all = (String) ManagementFactory.getPlatformMBeanServer().invoke(
                new ObjectName("com.sun.management:type=DiagnosticCommand"), "gcClassHistogram",
                new Object[] {new String[0]}, new String[] {String[].class.getName()});
        return all.lines().limit(43).map(String::strip).toArray(String[]::new);
    }
}
