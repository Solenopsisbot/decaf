package mod;

import game.Widget;
import java.io.Serializable;
import java.util.ArrayList;
import java.util.List;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.Supplier;
import java.util.function.ToIntBiFunction;

/** A mod whose mixin would add {@link Focus} to {@code game.Widget}. */
public class LambdaCasts {
    public interface Focus {
        boolean preferred();

        /** A static interface method's lambda: its body is an {@code INTERFACE_STATIC} handle. */
        static Consumer<Focus> watcher() { return focus -> SEEN.add("watch " + describe(focus)); }
    }

    public static class Real implements Focus {
        public boolean preferred() { return true; }
    }

    /** IMBlocker 7.3.4's {@code EnglishStateImpl}: the static initializer only makes the lambdas. */
    public enum State {
        CONVERSION(focus -> SEEN.add("conversion " + describe(focus)), focus -> SEEN.add("english " + describe(focus))),
        DISABLE(focus -> SEEN.add("disable " + focus.preferred()), focus -> {});

        private final Consumer<Focus> update;
        private final Consumer<Focus> english;

        State(Consumer<Focus> update, Consumer<Focus> english) {
            this.update = update;
            this.english = english;
        }

        public void update(Focus focus) { update.accept(focus); }
    }

    interface Visitor { void visit(Focus focus); }

    /** What the bodies saw. A body that must not run would add a line. */
    public static final List<String> SEEN = new ArrayList<>();

    static String describe(Focus focus) { return focus == null ? "null" : "" + focus.preferred(); }

    static void any(Object value) { SEEN.add("any"); }

    static int weigh(Focus focus, int weight) { return weight; }

    static Focus same(Focus focus) { return focus; }

    @SuppressWarnings("unchecked")
    static <T> T erased(Object value) { return (T) value; }

    static Object[] values() { return new Object[] {null, new Real(), "text", new Widget(), new Widget.Button()}; }

    /** Each case, by name: what plain Java answers for it is the test's reference. */
    public static Object run(String name, int value) throws Throwable {
        Object given = values()[value];
        switch (name) {
            case "create" -> { return State.values().length; }
            case "update" -> ((Consumer<Object>) (Consumer<?>) State.CONVERSION.update).accept(given);
            case "invoke" -> ((Consumer<Object>) (Consumer<?>) State.DISABLE.update).accept(given);
            case "watch" -> ((Consumer<Object>) (Consumer<?>) Focus.watcher()).accept(given);
            case "library" -> {
                List<Object> all = new ArrayList<>();
                all.add(given);
                all.forEach((Consumer<Object>) (Consumer<?>) State.CONVERSION.english);
            }
            case "reference" -> {
                Consumer<Focus> any = LambdaCasts::any;
                ((Consumer<Object>) (Consumer<?>) any).accept(given);
            }
            case "captured" -> {
                long wide = 1L << 40;
                String text = "kept";
                BiFunction<Focus, String, String> joined = (focus, tail) -> wide + text + describe(focus) + tail;
                return ((BiFunction<Object, Object, Object>) (BiFunction<?, ?, ?>) joined).apply(given, "!");
            }
            // Java casts in argument order: the first bad one decides.
            case "first" -> {
                BiConsumer<String, Focus> pair = (text, focus) -> SEEN.add(text + describe(focus));
                ((BiConsumer<Object, Object>) (BiConsumer<?, ?>) pair).accept(1, given);
            }
            case "second" -> {
                BiConsumer<Focus, String> pair = (focus, text) -> SEEN.add(text + describe(focus));
                ((BiConsumer<Object, Object>) (BiConsumer<?, ?>) pair).accept(given, 1);
            }
            case "identity" -> {
                Object[] made = new Object[2];
                for (int i = 0; i < 2; i++) {
                    Consumer<Focus> constant = focus -> SEEN.add("constant");
                    made[i] = constant;
                }
                return made[0] == made[1];
            }
            default -> throw new AssertionError(name);
        }
        return null;
    }

    /** Lambdas whose casts a forwarder does not make: these still refuse when they are created. */
    public static Object create(String name) {
        Focus real = new Real();
        return switch (name) {
            case "owner" -> { Function<Focus, Boolean> made = Focus::preferred; yield made; }
            case "capture" -> { Supplier<Boolean> made = () -> real.preferred(); yield made; }
            case "result" -> { Function<Focus, Focus> made = LambdaCasts::same; yield made; }
            case "array" -> { Consumer<Focus[]> made = all -> SEEN.add("array"); yield made; }
            case "marker" -> { Consumer<Focus> made = (Consumer<Focus> & Serializable) focus -> SEEN.add("marker"); yield made; }
            case "own" -> { Visitor made = focus -> SEEN.add("own"); yield made; }
            case "itself" -> { Focus made = () -> true; yield made; }
            case "primitive" -> { ToIntBiFunction<Focus, Integer> made = LambdaCasts::weigh; yield made; }
            default -> throw new AssertionError(name);
        };
    }
}
