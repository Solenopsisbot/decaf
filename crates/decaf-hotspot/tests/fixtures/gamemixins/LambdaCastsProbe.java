package decaf.rt;

import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;

/**
 * Runs {@code mod.LambdaCasts} through the mod loader and through plain Java, and compares. The
 * two differ only where an unwoven {@code game.Widget} reaches a cast Fabric would let through.
 */
public final class LambdaCastsProbe {
    private static final String ROW = "unwoven game interface: mod=ducks mixin=ducks.WidgetMixin"
            + " target=game.Widget observation=";
    private static final String FOCUS = "mod/LambdaCasts$Focus";
    private static int refusals;

    private LambdaCastsProbe() {}

    private static void check(boolean condition, String what) {
        if (!condition) throw new AssertionError(what);
    }

    private static Object call(Class<?> mod, String method, Object... args) {
        try {
            Class<?>[] types = args.length == 2 ? new Class<?>[] {String.class, int.class} : new Class<?>[] {String.class};
            return mod.getMethod(method, types).invoke(null, args);
        } catch (InvocationTargetException thrown) {
            return thrown.getCause();
        } catch (ReflectiveOperationException broken) {
            throw new AssertionError(broken);
        }
    }

    /** What the case answered or threw, and what its bodies saw. */
    private static String outcome(Class<?> mod, String name, int value) throws Exception {
        List<?> seen = (List<?>) mod.getField("SEEN").get(null);
        seen.clear();
        Object answer = call(mod, "run", name, value);
        // A cast's message names each class's loader.
        String text = answer instanceof Throwable thrown
                ? thrown.getClass().getName() + ": " + String.valueOf(thrown.getMessage()).replaceAll(" \\(.*", "")
                : String.valueOf(answer);
        return text + " " + seen;
    }

    /** Answers how many refusals the mod loader's run raised. */
    public static int run(String jar, String facts) throws Exception {
        // Lithium repeats Iterable on SortedArraySet. The JDK superclass already
        // implements it, via Set and Collection. Lambda creation needs no weaving.
        GameMixins.install(List.of(
                new GameMixins.Missing("ducks", "ducks.WidgetMixin", "game.Widget", Set.of(FOCUS)),
                new GameMixins.Missing("ducks", "ducks.SortedMixin", "game.Widget$Sorted",
                        Set.of("java/lang/Iterable"))));
        GameMixins.requireWoven("java/lang/Iterable", "lambda");
        Driver.open(new String[] {jar}, facts);
        Class<?> mod = Class.forName("mod.LambdaCasts", true, Driver.loader);
        try (var plain = new URLClassLoader(new URL[] {Path.of(jar).toUri().toURL()},
                LambdaCastsProbe.class.getClassLoader())) {
            Class<?> reference = Class.forName("mod.LambdaCasts", true, plain);
            for (String name : List.of("create", "update", "invoke", "watch", "library", "reference", "captured",
                    "first", "second", "identity")) {
                for (int value = 0; value < 5; value++) {
                    String at = name + " " + value;
                    String java = outcome(reference, name, value);
                    String ours = outcome(mod, name, value);
                    // Values 3 and 4 are the unwoven target and its subclass. "first" fails on its
                    // other argument before it reaches them.
                    boolean unwoven = value > 2 && !Set.of("create", "first", "identity").contains(name);
                    if (unwoven) {
                        check(java.startsWith("java.lang.ClassCastException"), at + ": " + java);
                        check(ours.equals("decaf.rt.Refused: " + ROW + FOCUS + " []"), at + ": " + ours);
                        refusals++;
                    } else {
                        check(ours.equals(java), at + ": " + ours + "\nJava: " + java);
                    }
                }
            }
            for (String name : List.of("owner", "capture", "result", "array", "marker", "own", "itself", "primitive")) {
                check(!(call(reference, "create", name) instanceof Throwable), name);
                Object made = call(mod, "create", name);
                check(made instanceof Refused refused && refused.getMessage().equals(ROW + "lambda " + FOCUS),
                        name + ": " + made);
                refusals++;
            }
        }
        return refusals;
    }

    public static void main(String[] args) throws Exception {
        System.out.println("refusals=" + run(args[0], args[1]));
    }
}
