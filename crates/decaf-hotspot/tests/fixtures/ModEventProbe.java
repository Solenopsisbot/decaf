package fx;

import java.util.ArrayList;
import java.util.List;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.Event;
import net.fabricmc.fabric.api.event.EventFactory;
import net.minecraft.resources.Identifier;

/** Events a mod makes for its own callback type, held to fabric-api-base 2.1.0's ArrayBackedEvent. */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class ModEventProbe {
    @FunctionalInterface
    public interface Callback {
        int call(Object value);
    }

    static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
    }

    static Event<Callback> sum() {
        return EventFactory.createArrayBacked(Callback.class, all -> value -> {
            int total = 0;
            for (Callback one : all) total = total * 10 + one.call(value);
            return total;
        });
    }

    /** Everything Decaf follows: no line of this entrypoint may fail. */
    public static final class Followed implements ModInitializer {
        public void onInitialize() {
            List<Callback[]> arrays = new ArrayList<>();
            List<Callback> made = new ArrayList<>();
            Event<Callback> event = EventFactory.createArrayBacked(Callback.class, all -> {
                arrays.add(all);
                Callback invoker = value -> all.length;
                made.add(invoker);
                return invoker;
            });
            check(arrays.size() == 1 && arrays.get(0).getClass() == Callback[].class
                    && arrays.get(0).length == 0, "one factory call with an empty typed array");
            check(event.invoker() == made.get(0) && event.invoker() == event.invoker(), "initial invoker");
            Callback first = value -> 1;
            event.register(first);
            check(made.size() == 2 && event.invoker() == made.get(1), "one new invoker per listener");
            check(arrays.get(1) != arrays.get(0) && arrays.get(1).length == 1 && arrays.get(1)[0] == first,
                    "listener identity in a new array");
            event.register(Event.DEFAULT_PHASE, first);
            check(made.size() == 3 && arrays.get(2).length == 2 && arrays.get(2)[1] == first,
                    "the default phase, and a repeated listener");
            check(event.invoker().call(null) == 2 && made.get(0).call(null) == 0, "an old invoker keeps its array");

            Object token = new Object();
            Event<Callback> ordered = sum();
            check(ordered.invoker().call(token) == 0, "no listener");
            for (int i = 1; i <= 3; i++) {
                int id = i;
                ordered.register(value -> {
                    check(value == token, "argument identity");
                    return id;
                });
            }
            check(ordered.invoker().call(token) == 123, "registration order and return value");
            var stop = new IllegalStateException("stop");
            ordered.register(value -> { throw stop; });
            try {
                ordered.invoker().call(token);
                throw new AssertionError("swallowed listener exception");
            } catch (IllegalStateException thrown) {
                check(thrown == stop, "listener exception identity");
            }

            refusals();
            check(EventFactory.createArrayBacked(Callback.class, all -> null).invoker() == null, "null invoker");
        }

        private static void refusals() {
            int[] calls = {0};
            var stop = new IllegalStateException("stop");
            Event<Callback> event = EventFactory.createArrayBacked(Callback.class, all -> {
                calls[0]++;
                if (all.length == 1) throw stop;
                return value -> all.length;
            });
            Callback before = event.invoker();
            try {
                event.register((Callback) null);
                throw new AssertionError("null listener");
            } catch (NullPointerException expected) {
                check("Tried to register a null listener!".equals(expected.getMessage()), "null listener message");
            }
            try {
                event.register((Identifier) null, value -> 0);
                throw new AssertionError("null phase");
            } catch (NullPointerException expected) {
                check("Tried to register a listener for a null phase!".equals(expected.getMessage()),
                        "null phase message");
            }
            try {
                ((Event) event).register(new Object());
                throw new AssertionError("wrong listener type");
            } catch (ArrayStoreException expected) {}
            check(calls[0] == 1 && event.invoker() == before, "a refused listener changes nothing");
            try {
                event.register(value -> 0);
                throw new AssertionError("swallowed factory exception");
            } catch (IllegalStateException thrown) {
                check(thrown == stop && event.invoker() == before, "a failed factory keeps the invoker");
            }
            event.register(value -> 0);
            check(calls[0] == 3 && event.invoker().call(null) == 2, "and keeps its listener");
            try {
                EventFactory.createArrayBacked(Callback.class, all -> { throw stop; });
                throw new AssertionError("swallowed first factory exception");
            } catch (IllegalStateException thrown) {
                check(thrown == stop, "first factory exception identity");
            }
        }
    }

    /** A second phase: the listener array is Fabric's sort's, so the invoker is refused. */
    public static final class Phase implements ModInitializer {
        public void onInitialize() {
            Event<Callback> event = sum();
            event.register(Identifier.fromNamespaceAndPath("fx", "early"), value -> 1);
            event.invoker();
            throw new AssertionError("answered an event with two phases");
        }
    }

    public static final class Ordering implements ModInitializer {
        public void onInitialize() {
            Event<Callback> event = sum();
            event.register(value -> 1);
            event.addPhaseOrdering(Identifier.fromNamespaceAndPath("fx", "early"), Event.DEFAULT_PHASE);
            event.invoker();
            throw new AssertionError("answered an event with a phase order");
        }
    }

    /** With a mixin on ArrayBackedEvent (the test's plugin argument), nothing is followed. */
    public static final class Mixed implements ModInitializer {
        public void onInitialize() {
            sum().invoker();
            throw new AssertionError("answered an event whose class a mixin changes");
        }
    }

    /** A callback type of the game's or the JDK's is not the mod's own. */
    public static final class Foreign implements ModInitializer {
        public void onInitialize() {
            EventFactory.createArrayBacked(Runnable.class, all -> () -> {}).invoker();
            throw new AssertionError("answered an event for a JDK callback type");
        }
    }
}
