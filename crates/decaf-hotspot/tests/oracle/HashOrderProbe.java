import decaf.rt.sandbox.HashOrder;
import java.lang.invoke.MethodHandles;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.*;
import java.util.stream.*;

/** {@link HashOrder} against loops with and without a fixed order. Runs interpreted and compiled. */
public class HashOrderProbe {
    static class Kind {}
    enum Tone { A, B, C }
    record Id(String path) {}
    record Toned(String path, Tone tone) {}
    record Written(String path) { @Override public int hashCode() { return System.identityHashCode(this); } }
    /** Balm's shape: the mod's own map class, registering from {@code forEach}. */
    static class Registrations<T> extends HashMap<T, String> {}

    static MethodHandles.Lookup trusted;
    static final List<String> found = new ArrayList<>();

    static void register(Object ignored) {
        try {
            found.add(String.valueOf(HashOrder.observe(trusted)));
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
    }

    static List<String> run(Runnable body) {
        found.clear();
        body.run();
        return List.copyOf(found);
    }

    static void open(String what, int count, String reason, Runnable body) {
        var got = run(body);
        if (got.size() != count || got.stream().distinct().count() != 1 || !got.getFirst().contains(reason)) {
            throw new AssertionError(what + ": " + got);
        }
    }

    static void fixed(String what, Runnable body) {
        var got = run(body);
        if (got.isEmpty() || !got.stream().allMatch("null"::equals)) throw new AssertionError(what + ": " + got);
    }

    static <T> void each(Collection<T> values) { for (T value : values) register(value); }

    static void eachThenOne(Collection<?> values) {
        for (Object value : values) value.hashCode();
        register("after");
    }

    static void firstThenOne(Collection<?> values) {
        for (Object value : values) { value.hashCode(); break; }
        register("after");
    }

    static <T> Set<T> set(Supplier<T> make) {
        return Stream.generate(make).limit(3).collect(Collectors.toSet());
    }

    public static void main(String[] args) throws Exception {
        var field = MethodHandles.Lookup.class.getDeclaredField("IMPL_LOOKUP");
        field.setAccessible(true);
        trusted = (MethodHandles.Lookup) field.get(null);

        // Waystones' shape: Collectors.toSet() of a class with no hashCode of its own.
        Set<Kind> kinds = set(Kind::new);
        open("for over a set", 3, "identity hash of HashOrderProbe$Kind", () -> each(kinds));
        open("Set.forEach", 3, "identity hash", () -> kinds.forEach(HashOrderProbe::register));
        open("stream", 3, "identity hash", () -> kinds.stream().map(k -> k).forEach(HashOrderProbe::register));
        open("unmodifiable view", 3, "identity hash", () -> each(Collections.unmodifiableSet(kinds)));
        var own = new Registrations<Kind>();
        for (Kind kind : kinds) own.put(kind, "x");
        open("a mod's map", 3, "identity hash", () -> own.forEach((k, v) -> register(k)));
        open("its entries", 3, "identity hash", () -> each(own.entrySet()));
        open("enum keys", 3, "identity hash of HashOrderProbe$Tone", () -> each(new HashSet<>(List.of(Tone.values()))));
        open("class keys", 2, "identity hash of java.lang.Class", () -> each(new HashSet<>(List.of(Kind.class, Tone.class))));
        open("a list key holding one", 2, "identity hash",
                () -> each(new HashSet<>(List.of(List.of(new Kind()), List.of(new Kind())))));
        open("a record holding one", 2, "identity hash of HashOrderProbe$Tone",
                () -> each(new HashSet<>(List.of(new Toned("a", Tone.A), new Toned("a", Tone.B)))));
        open("a set key holding one", 2, "identity hash",
                () -> each(new HashSet<>(List.of(Set.of(new Kind()), Set.of(new Kind())))));
        // What a written hashCode reads is not checked.
        open("a written hash", 2, "hashCode written by HashOrderProbe$Written",
                () -> each(new HashSet<>(List.of(new Written("a"), new Written("b")))));
        var concurrent = new ConcurrentHashMap<Kind, String>(own);
        open("concurrent", 3, "identity hash", () -> each(concurrent.keySet()));
        open("concurrent forEach", 3, "identity hash", () -> concurrent.forEach((k, v) -> register(k)));
        open("concurrent stream", 3, "identity hash", () -> concurrent.keySet().stream().forEach(HashOrderProbe::register));
        open("identity map", 2, "identity map", () -> each(new IdentityHashMap<>(Map.of("a", 1, "b", 2)).keySet()));
        open("weak map", 3, "identity hash", () -> each(new WeakHashMap<>(own).keySet()));

        // Lithostitched's shape: Map.ofEntries. The salt orders it even with String keys.
        Map<String, Integer> salted = Map.ofEntries(Map.entry("a", 1), Map.entry("b", 2), Map.entry("c", 3));
        open("Map.ofEntries", 3, "salted", () -> each(salted.entrySet()));
        open("Map.forEach", 3, "salted", () -> salted.forEach((k, v) -> register(k)));
        open("Set.of two", 2, "salted", () -> each(Set.of("a", "b")));
        open("Set.of three", 3, "salted", () -> Set.of("a", "b", "c").forEach(HashOrderProbe::register));
        open("Set.of stream", 3, "salted", () -> Set.of("a", "b", "c").stream().forEach(HashOrderProbe::register));

        // The outer loop places what an inner one registers.
        String outer = run(() -> each(kinds)).getFirst();
        var nested = run(() -> { for (Kind kind : kinds) for (String name : List.of("x", "y")) register(name); });
        if (!nested.equals(Collections.nCopies(6, outer))) throw new AssertionError("nested: " + nested);
        if (run(() -> each(salted.keySet())).getFirst().equals(outer)) throw new AssertionError("one number for two");

        fixed("no loop", () -> register("x"));
        fixed("a list", () -> each(List.of(new Kind(), new Kind())));
        fixed("String keys", () -> each(new HashSet<>(List.of("a", "b", "c"))));
        fixed("records of values", () -> each(new HashSet<>(List.of(new Id("a"), new Id("b")))));
        fixed("lists of values", () -> each(new HashSet<>(List.of(List.of(new Id("a"), 1), List.of("b", 2L)))));
        fixed("String map", () -> new HashMap<>(salted).forEach((k, v) -> register(k)));
        fixed("linked", () -> each(new LinkedHashSet<>(kinds)));
        fixed("linked map", () -> new LinkedHashMap<>(own).forEach((k, v) -> register(k)));
        fixed("enum map", () -> each(new EnumMap<>(Map.of(Tone.A, 1, Tone.B, 2)).keySet()));
        fixed("tree", () -> each(new TreeSet<>(Set.of("a", "b"))));
        fixed("one identity key", () -> each(new HashSet<>(List.of(new Kind()))));
        fixed("Set.of one", () -> each(Set.of("a")));
        fixed("Map.of one", () -> each(Map.of("a", 1).entrySet()));
        fixed("a list of such sets", () -> List.of(kinds, kinds).forEach(HashOrderProbe::register));
        fixed("a lookup in one", () -> new HashMap<>(own).computeIfAbsent(new Kind(), k -> { register(k); return "x"; }));
        // The interpreter keeps the iterator of a loop that has ended.
        fixed("after the loop", () -> eachThenOne(kinds));
        fixed("after a break", () -> firstThenOne(kinds));

        System.out.println("ok");
    }
}
