package realmem;

import java.io.File;
import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.Function;

/**
 * Invokes MC 26.3's WorldLoader.load at the stop point (identical mechanism to lane real-m1's DataPacks.java:
 * no services, no EULA, no world folder) and retains [repository, made] in a static field so the loaded
 * data packs, recipes, tags, and dynamic registries remain live during memory measurement.
 */
public final class DataPackRunner {
    /** Retained live as a running server would keep it. */
    public static volatile Object[] kept;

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

    public static String[] load(ClassLoader game, Path packsDir) throws Throwable {
        Files.createDirectories(packsDir);
        try {
            return loaded(name -> {
                try {
                    return Class.forName("net.minecraft." + name, true, game);
                } catch (ClassNotFoundException e) {
                    throw new IllegalStateException(e);
                }
            }, game, packsDir);
        } catch (InvocationTargetException e) {
            throw e.getCause();
        }
    }

    private static String[] loaded(Function<String, Class<?>> type, ClassLoader game, Path packsDir) throws Exception {
        PathMatcher any = path -> true;
        Object validator = made(type.apply("world.level.validation.DirectoryValidator"), any);
        Class<?> source = type.apply("server.packs.repository.ServerPacksSource");
        Object repository = source.getMethod("createPackRepository", Path.class, validator.getClass())
            .invoke(null, packsDir, validator);
        Object settings = type.apply("world.level.WorldDataConfiguration").getField("DEFAULT").get(null);
        Object pack = made(type.apply("server.WorldLoader$PackConfig"), repository, settings, false, true);
        Object init = made(type.apply("server.WorldLoader$InitConfig"), pack,
            type.apply("commands.Commands$CommandSelection").getField("DEDICATED").get(null),
            type.apply("server.permissions.LevelBasedPermissionSet").getField("OWNER").get(null));
        Class<?> registries = type.apply("core.registries.Registries");
        Object stems = registries.getField("LEVEL_STEM").get(null);
        Object presets = registries.getField("WORLD_PRESET").get(null);
        Object normal = type.apply("world.level.levelgen.presets.WorldPresets").getField("NORMAL").get(null);
        Class<?> output = type.apply("server.WorldLoader$DataLoadOutput");
        Class<?> provider = type.apply("core.HolderLookup$Provider");
        Class<?> access = type.apply("core.RegistryAccess");
        Class<?> lookup = type.apply("core.HolderGetter");
        Class<?> holder = type.apply("core.Holder");
        Class<?> key = type.apply("resources.ResourceKey");
        Class<?> suppliers = type.apply("server.WorldLoader$WorldDataSupplier");
        Class<?> results = type.apply("server.WorldLoader$ResultFactory");

        Object supplier = Proxy.newProxyInstance(game, new Class<?>[]{suppliers}, (self, m, args) -> {
            Object world = call(args[0], "datapackWorldRegistries");
            Object dimensions = call(args[0], "datapackDimensions");
            Object preset = holder.getMethod("value").invoke(lookup.getMethod("getOrThrow", key)
                .invoke(provider.getMethod("lookupOrThrow", key).invoke(world, presets), normal));
            Object madeDim = call(preset, "createWorldDimensions");
            Object baked = call(madeDim, "bake", access.getMethod("lookupOrThrow", key).invoke(dimensions, stems));
            return made(output, madeDim, call(baked, "dimensionsRegistryAccess"));
        });
        Object result = Proxy.newProxyInstance(game, new Class<?>[]{results}, (self, m, args) -> args.clone());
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
        kept = new Object[]{repository, made};
        List<String> rows = new ArrayList<>();
        rows.add("packs=" + ((Collection<?>) call(repository, "getSelectedIds")).size());
        Object rm = call(made[1], "getRecipeManager");
        Object recipesObj = call(rm, "getRecipes");
        int recipeCount = (recipesObj instanceof Collection<?> c)
            ? c.size()
            : ((Collection<?>) call(recipesObj, "values")).size();
        rows.add("recipes=" + recipeCount);
        Object all = call(made[2], "compositeAccess");
        rows.add("registries=" + ((java.util.stream.Stream<?>) access.getMethod("registries").invoke(all)).count());
        return rows.toArray(new String[0]);
    }
}
