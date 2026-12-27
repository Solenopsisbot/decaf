package decaf.rt;

import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.Set;

/**
 * Runs {@code mod.PoiExtensionMod} through the mod loader and through plain Java. The session has
 * no launch evidence, so {@link GameMixins#poiExtended} proves nothing: a {@code PoiType} refuses
 * as before, and every other value has plain Java's result.
 */
public final class PoiExtensionProbe {
    private static final String REFUSED = "decaf.rt.Refused: unwoven game interface: mod=wover-block"
            + " mixin=de.ambertation.wover.poi.mixin.PoiTypeMixin"
            + " target=net.minecraft.world.entity.ai.village.poi.PoiType observation=" + GameMixins.POI_EXTENSION;
    private static int refusals;

    private PoiExtensionProbe() {}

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
        GameMixins.install(List.of(new GameMixins.Missing("wover-block",
                "de.ambertation.wover.poi.mixin.PoiTypeMixin",
                "net.minecraft.world.entity.ai.village.poi.PoiType", Set.of(GameMixins.POI_EXTENSION))));
        // The runtime is compiled without the game's classes.
        Class<?> poi = Class.forName("net.minecraft.world.entity.ai.village.poi.PoiType");
        Object type = poi.getConstructor().newInstance();
        Driver.open(new String[] {jar}, facts);
        Class<?> mod = Class.forName("mod.PoiExtensionMod", true, Driver.loader);
        try (var plain = new URLClassLoader(new URL[] {Path.of(jar).toUri().toURL()},
                PoiExtensionProbe.class.getClassLoader())) {
            Class<?> reference = Class.forName("mod.PoiExtensionMod", true, plain);
            Class<?>[] run = {String.class, Object.class};
            for (String operation : List.of("is", "pattern", "cast", "set", "get")) {
                for (Object value : Arrays.asList(null, "text", "own")) {
                    String at = operation + " " + value;
                    String java = outcome(reference, "run", run, operation, value);
                    String ours = outcome(mod, "run", run, operation, value);
                    check(ours.equals(java), at + ": " + ours + "\nJava: " + java);
                }
                refuses(outcome(mod, "run", run, operation, type), operation);
            }
            Class<?>[] set = {poi, Class.forName("net.minecraft.tags.TagKey")};
            check(outcome(mod, "setTag", set, null, null).equals("false"), "setTag null");
            refuses(outcome(mod, "setTag", set, type, null), "setTag");
        }
        return refusals;
    }
}
