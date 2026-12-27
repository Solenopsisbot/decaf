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

    static Event<Callback> sumOr(Callback empty) {
        return EventFactory.createArrayBacked(Callback.class, empty, all -> value -> {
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
            for (int bad = 0; bad < 3; bad++) {
                try {
                    event.addPhaseOrdering(bad == 0 ? null : Event.DEFAULT_PHASE,
                            bad == 1 ? null : Event.DEFAULT_PHASE);
                    throw new AssertionError("invalid phase ordering accepted");
                } catch (NullPointerException expected) {
                    check(bad != 2, "self ordering should not throw a null pointer exception");
                } catch (IllegalArgumentException expected) {
                    check(bad == 2, "a null phase should throw a null pointer exception");
                }
                check(event.invoker() == before, "rejected ordering changed the invoker");
            }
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

    /** The overload with an empty invoker: no listener, one listener, then the mod's factory. */
    public static final class FollowedEmpty implements ModInitializer {
        public void onInitialize() {
            List<Callback[]> arrays = new ArrayList<>();
            List<Callback> made = new ArrayList<>();
            Callback empty = value -> -1;
            Event<Callback> event = EventFactory.createArrayBacked(Callback.class, empty, all -> {
                arrays.add(all);
                Callback invoker = value -> all.length;
                made.add(invoker);
                return invoker;
            });
            check(event.invoker() == empty && event.invoker() == empty, "the empty invoker itself");
            Callback first = value -> 1;
            event.register(first);
            check(event.invoker() == first, "the only listener itself");
            check(arrays.isEmpty(), "no factory call before the second listener");
            Callback second = value -> 2;
            event.register(Event.DEFAULT_PHASE, second);
            check(made.size() == 1 && event.invoker() == made.get(0), "the factory's own invoker");
            check(arrays.get(0).getClass() == Callback[].class && arrays.get(0).length == 2
                    && arrays.get(0)[0] == first && arrays.get(0)[1] == second, "typed array, order and identity");
            event.register(first);
            check(made.size() == 2 && event.invoker() == made.get(1) && arrays.get(1) != arrays.get(0)
                    && arrays.get(1).length == 3 && arrays.get(1)[2] == first, "one factory call per later listener");
            check(made.get(0).call(null) == 2 && event.invoker().call(null) == 3, "an old invoker keeps its array");

            Object token = new Object();
            Event<Callback> ordered = sumOr(value -> value == token ? 7 : 0);
            check(ordered.invoker().call(token) == 7, "empty invoker's argument and return value");
            for (int i = 1; i <= 3; i++) {
                int id = i;
                ordered.register(value -> {
                    check(value == token, "argument identity");
                    return id;
                });
            }
            check(ordered.invoker().call(token) == 123, "registration order and return value");

            refusals();
            nulls();
        }

        private static void refusals() {
            int[] calls = {0};
            var stop = new IllegalStateException("stop");
            Callback empty = value -> { throw stop; };
            Event<Callback> event = EventFactory.createArrayBacked(Callback.class, empty, all -> {
                calls[0]++;
                if (all.length == 2) throw stop;
                return value -> all.length;
            });
            try {
                event.invoker().call(null);
                throw new AssertionError("swallowed empty invoker exception");
            } catch (IllegalStateException thrown) {
                check(thrown == stop, "empty invoker exception identity");
            }
            try {
                event.register((Callback) null);
                throw new AssertionError("null listener");
            } catch (NullPointerException expected) {
                check("Tried to register a null listener!".equals(expected.getMessage()), "null listener message");
            }
            try {
                ((Event) event).register(new Object());
                throw new AssertionError("wrong listener type");
            } catch (ArrayStoreException expected) {}
            check(event.invoker() == empty, "a refused listener changes nothing");
            Callback only = value -> 1;
            event.register(only);
            try {
                event.register(value -> 2);
                throw new AssertionError("swallowed factory exception");
            } catch (IllegalStateException thrown) {
                check(thrown == stop && calls[0] == 1 && event.invoker() == only, "a failed factory keeps the invoker");
            }
            event.register(value -> 3);
            check(calls[0] == 2 && event.invoker().call(null) == 3, "and keeps its listener");
        }

        private static void nulls() {
            Event<Callback> event = EventFactory.createArrayBacked(Callback.class, null, all -> null);
            check(event.invoker() == null, "null empty invoker");
            Callback only = value -> 1;
            event.register(only);
            check(event.invoker() == only, "one listener after a null empty invoker");
            event.register(only);
            check(event.invoker() == null, "null invoker from the factory");

            Callback empty = value -> 0;
            Event<Callback> bare = EventFactory.createArrayBacked(Callback.class, empty, null);
            check(bare.invoker() == empty, "a null factory is not used without listeners");
            bare.register(only);
            check(bare.invoker() == only, "or with one");
            try {
                bare.register(only);
                throw new AssertionError("null factory");
            } catch (NullPointerException expected) {
                check(bare.invoker() == only, "a null factory keeps the invoker");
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

    /** No refusal is lost to the shortcut for one listener. */
    public static final class PhaseEmpty implements ModInitializer {
        public void onInitialize() {
            Event<Callback> event = sumOr(value -> 0);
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

    public static final class MixedEmpty implements ModInitializer {
        public void onInitialize() {
            sumOr(value -> 0).invoker();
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

    public static final class ForeignEmpty implements ModInitializer {
        public void onInitialize() {
            Runnable empty = () -> {};
            EventFactory.createArrayBacked(Runnable.class, empty, all -> empty).invoker();
            throw new AssertionError("answered an event for a JDK callback type");
        }
    }
}
