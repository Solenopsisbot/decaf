package fx;

import fuzs.puzzleslib.common.api.event.v1.core.EventResult;
import fuzs.puzzleslib.common.api.event.v1.core.EventResultHolder;
import fuzs.puzzleslib.fabric.api.event.v1.core.FabricEventFactory;
import java.lang.reflect.Proxy;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.Event;
import net.fabricmc.fabric.api.event.EventFactory;

/** Puzzles Lib 26.3.19's own factories and Proxy handlers, on callbacks only the mod loader sees. */
public final class PuzzlesEventProbe implements ModInitializer {
    public interface Plain {
        void go(Object value);
    }

    public interface Asked {
        EventResult ask(Object value);
    }

    public interface Held {
        EventResultHolder<Object> hold(Object value);
    }

    public interface Flag {
        boolean test(int value);
    }

    private static void check(boolean value, String what) {
        if (!value) throw new AssertionError(what);
    }

    /** The factory's invoker: a Proxy the mod loader defined, and the same one each time. */
    private static <T> T invoker(Event<T> event, String what) {
        T invoker = event.invoker();
        check(invoker != null && Proxy.isProxyClass(invoker.getClass()), what + ": not a Proxy");
        check(invoker.getClass().getClassLoader() == PuzzlesEventProbe.class.getClassLoader(), what + ": loader");
        check(event.invoker() == invoker, what + ": invoker identity");
        return invoker;
    }

    public void onInitialize() {
        needsAdapting();
        plain();
        result();
        holder();
        flag(true);
        flag(false);
        // Its empty answer is the game's own InteractionResult, so only the Proxy is checked.
        Event<Plain> interaction = FabricEventFactory.createInteractionResult(Plain.class);
        Plain before = invoker(interaction, "interaction");
        interaction.register(value -> {});
        check(invoker(interaction, "interaction listener") != before, "a new invoker per listener");
    }

    /** The loader the unadapted class names cannot see the callback, so its factory must throw. */
    private static void needsAdapting() {
        try {
            Proxy.newProxyInstance(EventFactory.class.getClassLoader(), new Class<?>[] {Plain.class},
                    (proxy, method, args) -> null);
        } catch (IllegalArgumentException expected) {
            return;
        }
        throw new AssertionError("EventFactory's loader sees the callback: this test proves nothing");
    }

    private static void plain() {
        Event<Plain> event = FabricEventFactory.create(Plain.class);
        Object token = new Object();
        int[] order = {0};
        Plain empty = invoker(event, "plain");
        empty.go(token);
        for (int i = 1; i <= 3; i++) {
            int id = i;
            event.register(value -> {
                check(value == token, "argument identity");
                order[0] = order[0] * 10 + id;
            });
        }
        empty.go(token);
        check(order[0] == 0, "an old invoker keeps its array");
        invoker(event, "plain listeners").go(token);
        check(order[0] == 123, "registration order: " + order[0]);
        var stop = new IllegalStateException("stop");
        event.register(value -> { throw stop; });
        try {
            event.invoker().go(token);
        } catch (IllegalStateException thrown) {
            check(thrown == stop, "listener exception identity");
            return;
        }
        throw new AssertionError("swallowed listener exception");
    }

    private static void result() {
        Event<Asked> event = FabricEventFactory.createResult(Asked.class);
        check(invoker(event, "result").ask(null) == EventResult.PASS, "no listener passes");
        int[] calls = {0};
        event.register(value -> { calls[0]++; return EventResult.PASS; });
        event.register(value -> { calls[0]++; return EventResult.DENY; });
        event.register(value -> { calls[0]++; return EventResult.ALLOW; });
        check(invoker(event, "result listeners").ask(null) == EventResult.DENY && calls[0] == 2,
                "the first interrupt wins");
    }

    private static void holder() {
        Event<Held> event = FabricEventFactory.createResultHolder(Held.class);
        check(invoker(event, "holder").hold(null) == EventResultHolder.pass(), "no listener passes a holder");
        event.register(value -> EventResultHolder.pass());
        EventResultHolder<Object> answer = EventResultHolder.interrupt(new Object());
        event.register(value -> answer);
        check(invoker(event, "holder listeners").hold(null) == answer, "holder identity");
    }

    private static void flag(boolean stop) {
        Event<Flag> event = FabricEventFactory.createBooleanResult(Flag.class, stop);
        check(invoker(event, "flag").test(7) == !stop, "no listener answers the other value");
        event.register(value -> value == 7 ? !stop : stop);
        check(event.invoker().test(7) == !stop && event.invoker().test(8) == stop, "boolean result");
    }
}
