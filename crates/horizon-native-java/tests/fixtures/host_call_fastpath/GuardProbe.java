package demo;

import java.util.*;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.network.chat.Component;
import net.minecraftforge.eventbus.api.Event;
import net.minecraftforge.eventbus.api.IEventBus;
import unknown.Source;

/**
 * Rows that put a cached host route (`host_call_site.rs`) next to a check the
 * ordinary dispatch makes: iteration guards (#693), views and sub-lists, jar
 * overrides, counted-call taint, and counted placeholders (#705). Every list
 * is declared as `List`, so each `size()` here is the routed
 * `invokeinterface java/util/List.size()I`. The route answers only a list the
 * host made itself (`Collectors.toList()`'s `ArrayList`, a singleton), never
 * a jar's `new ArrayList<>()`, so the lists here come from a collector.
 */
public final class GuardProbe {
    /** A jar override of `size()`: the route must leave it to the jar body. */
    static final class Sized extends ArrayList<String> {
        @Override public int size() { return 42; }
    }

    private static List<String> abc() {
        return Stream.of("a", "b", "c").collect(Collectors.toList());
    }

    /** A structural add between two `next()`s, with a routed `size()` on each side. */
    public static String sizeAcrossConcurrentAdd() {
        List<String> list = abc();
        Iterator<String> it = list.iterator();
        it.next();
        int before = list.size();
        list.add("d");
        int after = list.size();
        try {
            it.next();
            return before + "," + after + ",no-cme";
        } catch (ConcurrentModificationException e) {
            return before + "," + after + ",cme";
        }
    }

    /** A non-structural `set` keeps the iterator valid and the size unchanged. */
    public static String sizeAfterSetDuringIteration() {
        List<String> list = abc();
        Iterator<String> it = list.iterator();
        it.next();
        list.set(1, "B");
        return list.size() + "," + it.next();
    }

    /** A cleared sub-list shrinks its parent. */
    public static String parentSizeAfterSubListClear() {
        List<String> list = abc();
        list.add("d");
        List<String> window = list.subList(1, 3);
        int windowSize = window.size();
        window.clear();
        return windowSize + "," + list.size() + "," + window.size();
    }

    /** Live views read the list they wrap. */
    public static String viewSizes() {
        List<String> list = abc();
        List<String> readOnly = Collections.unmodifiableList(list);
        List<String> locked = Collections.synchronizedList(list);
        list.add("d");
        return readOnly.size() + "," + locked.size() + "," + list.size();
    }

    /** `removeIf` runs a jar predicate over the host list, then the routed size. */
    public static String sizeAfterRemoveIf() {
        List<String> list = abc();
        list.removeIf(s -> !s.equals("b"));
        return Integer.toString(list.size());
    }

    /** A jar subclass's own `size()` wins over the host row. */
    public static String overriddenSize() {
        List<String> list = new Sized();
        list.add("x");
        return Integer.toString(list.size());
    }

    public static String run() {
        return String.join(
            ";",
            sizeAcrossConcurrentAdd(),
            sizeAfterSetDuringIteration(),
            parentSizeAfterSubListClear(),
            viewSizes(),
            sizeAfterRemoveIf(),
            overriddenSize());
    }

    // ---- Counted rows: no Java oracle (Source is not in the Decaf jar). ----

    /**
     * A list a counted call could have changed: `add` of a counted placeholder
     * is itself counted and taints the list, so its next `size()` counts too.
     */
    public static int taintedSize() {
        List<Object> list = Stream.of((Object) "a").collect(Collectors.toList());
        list.add(Source.object());
        return list.size();
    }

    /** Reachable from every static: a counted opaque call may have changed it (#718). */
    static List<String> cache = Stream.of("a", "b").collect(Collectors.toList());

    /**
     * A routed `Registry.containsKey` that is itself counted (an id outside the
     * vanilla tables, #696) is an opaque call: it taints every collection it
     * could reach, statics included, so `cache`'s routed `size()` after it
     * counts. With a vanilla id the call is answered, reaches nothing, and the
     * size stays exact.
     */
    public static String sizeAfterRoutedRegistry(Registry registry, Identifier key) {
        int before = cache.size();
        boolean found = registry.containsKey(key);
        int after = cache.size();
        return before + "," + found + "," + after;
    }

    /** #696: an id a registry without complete contents lacks is counted, never `false`. */
    public static int unknownRegistryIds(int count, Registry registry, Identifier key) {
        int found = 0;
        for (int i = 0; i < count; i++) if (registry.containsKey(key)) found++;
        return found;
    }

    // Counted placeholders (#705) at each routed call site.
    public static String placeholderList() { return Integer.toString(Source.list().size()); }
    public static String placeholderRegistry(Identifier key) {
        return Boolean.toString(Source.registry().containsKey(key));
    }
    public static String placeholderKey(Registry registry) {
        return Boolean.toString(registry.containsKey(Source.key()));
    }
    public static String placeholderPos() { return Integer.toString(Source.pos().getX()); }
    public static String placeholderBus(Event event) {
        return Boolean.toString(Source.bus().post(event));
    }
    public static String placeholderEvent(IEventBus bus) {
        return Boolean.toString(bus.post(Source.event()));
    }
    public static String placeholderText() {
        return Component.literal(Source.text()) != null ? "built" : "null";
    }

    public static void main(String[] args) {
        System.out.println(run());
    }
}
