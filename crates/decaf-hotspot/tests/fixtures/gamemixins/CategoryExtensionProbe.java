package decaf.rt;

import java.lang.reflect.Array;
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.Set;

/**
 * Runs {@code mod.CategoryExtensionMod} through the mod loader and through plain Java. The session
 * has no launch evidence, so {@link GameMixins#categoryExtended} proves nothing: a
 * {@code MobCategory} refuses as before, and every other value has plain Java's result.
 */
public final class CategoryExtensionProbe {
    private static final String CATEGORY = "net.minecraft.world.entity.MobCategory";
    private static final String MIXIN = "me.wesley1808.servercore.mixin.features.dynamic.MobCategoryMixin";
    private static final String REFUSED = "decaf.rt.Refused: unwoven game interface: mod=servercore mixin=" + MIXIN
            + " target=" + CATEGORY + " observation=" + GameMixins.CATEGORY_EXTENSION;
    private static int refusals;

    private CategoryExtensionProbe() {}

    private static void check(boolean condition, String what) {
        if (!condition) throw new AssertionError(what);
    }

    private static String outcome(Class<?> mod, String name, Class<?>[] types, Object... args) throws Exception {
        try {
            return String.valueOf(mod.getMethod(name, types).invoke(null, args));
        } catch (InvocationTargetException thrown) {
            Throwable cause = thrown.getCause();
            if (cause instanceof Refused) return cause.getClass().getName() + ": " + cause.getMessage();
            // The JDK's texts name loaders and locals.
            return cause.getClass().getName();
        }
    }

    private static void refuses(String ours, String at) {
        check(ours.equals(REFUSED), at + ": " + ours);
        refusals++;
    }

    /** Answers how many refusals the mod loader's run raised. */
    public static int run(String jar, String facts) throws Exception {
        GameMixins.install(List.of(new GameMixins.Missing("servercore", MIXIN, CATEGORY,
                Set.of(GameMixins.CATEGORY_EXTENSION))));
        // The runtime is compiled without the game's classes.
        Class<?> type = Class.forName(CATEGORY);
        Object[] constants = type.getEnumConstants();
        Driver.open(new String[] {jar}, facts);
        Class<?> mod = Class.forName("mod.CategoryExtensionMod", true, Driver.loader);
        try (var plain = new URLClassLoader(new URL[] {Path.of(jar).toUri().toURL()},
                CategoryExtensionProbe.class.getClassLoader())) {
            Class<?> reference = Class.forName("mod.CategoryExtensionMod", true, plain);
            Class<?>[] run = {String.class, Object.class};
            for (String operation : List.of("is", "pattern", "cast", "original", "scale", "settings", "interval")) {
                for (Object value : Arrays.asList(null, "text", "own")) {
                    String at = operation + " " + value;
                    String java = outcome(reference, "run", run, operation, value);
                    String ours = outcome(mod, "run", run, operation, value);
                    check(ours.equals(java), at + ": " + ours + "\nJava: " + java);
                }
                refuses(outcome(mod, "run", run, operation, constants[0]), operation);
            }
            Class<?>[] walk = {type.arrayType(), double.class};
            // MISC alone is passed over.
            Object misc = Array.newInstance(type, 1);
            Array.set(misc, 0, constants[1]);
            check(outcome(mod, "walk", walk, misc, 1.0).equals("1"), "walk MISC");
            refuses(outcome(mod, "walk", walk, constants, 1.0), "walk");
        }
        return refusals;
    }
}
