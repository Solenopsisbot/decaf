import decaf.rt.sandbox.HashOrder;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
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

    /** One loop of {@code count} steps, each registering once. */
    static void open(String what, int count, String reason, Runnable body) {
        steps(what, reason, "0".repeat(count), IntStream.range(0, count).toArray(), body);
    }

    /**
     * What {@code body} registers, by the outermost loop each was made in: {@code loops} numbers
     * the loops as they are met, '-' for none, and {@code steps} the steps of each.
     */
    static void steps(String what, String reason, String loops, int[] steps, Runnable body) {
        var got = run(body);
        var ids = new ArrayList<String>();
        var seen = new StringBuilder();
        var at = new ArrayList<Integer>();
        for (String one : got) {
            if (one.equals("null")) {
                seen.append('-');
                at.add(0);
                continue;
            }
            String[] outer = one.split("\n")[0].split("\t");
            if (!ids.contains(outer[0])) ids.add(outer[0]);
            seen.append(ids.indexOf(outer[0]));
            at.add(Integer.parseInt(outer[1]));
            if (!outer[2].contains(reason)) throw new AssertionError(what + ": " + got);
        }
        if (!seen.toString().equals(loops) || !at.equals(IntStream.of(steps).boxed().toList())) {
            throw new AssertionError(what + ": " + got);
        }
    }

    /** Every loop of the {@code i}th registration, as {@code loop:step}, outermost first. */
    static List<String> nest(List<String> got, int i) {
        return got.get(i).lines().map(line -> line.split("\t")).map(p -> p[0] + ":" + p[1]).toList();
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

    static int ticks;

    static void caught(Collection<?> values) {
        for (Object value : values) {
            try {
                register(value);
                throw new IllegalStateException();
            } catch (IllegalStateException next) {
                last = next;
            }
        }
    }

    static void sometimes(Object value) {
        if (ticks++ % 10_000 == 0) register(value);
    }

    static Spliterator<?> held;

    static boolean advance() { return held.tryAdvance(HashOrderProbe::register); }

    /** Every look inside is an error, or none is. */
    static void unread(String what, Runnable body) {
        try {
            run(body);
        } catch (AssertionError refused) {
            if (refused.getCause() instanceof IllegalStateException) return;
        }
        throw new AssertionError(what + ": " + found);
    }

    /** {@code Collection.addAll} calls the {@code add} of its receiver. */
    static class Registers extends ArrayList<Object> {
        @Override public boolean addAll(Collection<?> all) {
            boolean changed = false;
            for (Object one : all) changed |= add(one);
            return changed;
        }
        @Override public boolean add(Object one) { register(one); return true; }
    }

    static class Deque extends AbstractCollection<Object> {
        @Override public boolean add(Object one) { register(one); return true; }
        @Override public Iterator<Object> iterator() { return Collections.emptyIterator(); }
        @Override public int size() { return 0; }
    }

    static int mode;
    static Object last;

    static void tick(Object value) { if (mode != 0) slow(value); }

    /** Runs hot in both modes, so asking does not throw the compiled loop away. */
    static void slow(Object value) {
        last = value;
        if (mode == 2) register(value);
    }

    static void hot(Set<Kind> kinds) { for (Kind kind : kinds) tick(kind); }

    static void hotAdvance(Set<Kind> kinds) {
        Spliterator<Kind> all = kinds.spliterator();
        while (all.tryAdvance(HashOrderProbe::tick));
    }

    static void hotList(List<Kind> kinds) { for (Kind kind : kinds) tick(kind); }

    /** A loop C2 may have taken apart: {@code read} tells what it says when it has not. */
    static void hidden(String what, Runnable loop, Runnable read) {
        for (int i = 0; i < 300_000; i++) {
            mode = i & 1;
            loop.run();
        }
        mode = 2;
        try {
            read.run();
        } catch (AssertionError refused) {
            if (!(refused.getCause() instanceof IllegalStateException why)
                    || !why.getMessage().contains("hides the iterator")) throw refused;
            System.out.println("hidden: " + what);
        }
    }

    /** "Aa" and "BB" have one hash. */
    static IntFunction<String> bit(int number) { return bit -> (number & bit) == 0 ? "Aa" : "BB"; }

    static <T> Set<T> set(Supplier<T> make) {
        return Stream.generate(make).limit(3).collect(Collectors.toSet());
    }

    public static void main(String[] args) throws Exception {
        var field = MethodHandles.Lookup.class.getDeclaredField("IMPL_LOOKUP");
        field.setAccessible(true);
        trusted = (MethodHandles.Lookup) field.get(null);
        boolean compiled = args.length > 0;

        // Waystones' shape: Collectors.toSet() of a class with no hashCode of its own.
        Set<Kind> kinds = set(Kind::new);
        // First, while the loop has met one class of spliterator: C2 then takes it apart.
        hidden("tryAdvance", () -> hotAdvance(kinds),
                () -> open("a hot tryAdvance", 3, "identity hash", () -> hotAdvance(kinds)));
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
        steps("an ordered loop inside", "identity hash", "000000", new int[] {0, 0, 1, 1, 2, 2},
                () -> { for (Kind kind : kinds) for (String name : List.of("x", "y")) register(name); });
        steps("each step in turn", "identity hash", "000111", new int[] {0, 1, 2, 0, 1, 2},
                () -> { for (String name : List.of("x", "y")) for (Kind kind : kinds) register(kind); });
        // Nothing tells these two calls apart but the outer iterator, and what the lambda calls could
        // have moved that. They are one loop, and the two rows of one element keep their order.
        steps("the same, by forEach", "identity hash", "000000", new int[] {0, 1, 2, 0, 1, 2},
                () -> { for (String name : List.of("x", "y")) own.forEach((k, v) -> register(k)); });
        // Every step of the outer loop is one loop of the inner kind, though nothing else changes.
        for (Runnable two : List.<Runnable>of(
                () -> { for (Kind kind : kinds) for (String name : salted.keySet()) register(name); },
                () -> { for (Kind kind : kinds) salted.forEach((k, v) -> register(k)); },
                () -> own.forEach((k, v) -> own.forEach((x, y) -> register(x))),
                () -> own.forEach((k, v) -> kinds.stream().forEach(HashOrderProbe::register)),
                () -> kinds.stream().flatMap(k -> kinds.stream()).forEach(HashOrderProbe::register))) {
            var nested = run(two);
            var outer = new HashSet<String>();
            var inner = new HashSet<String>();
            for (int i = 0; i < 9; i++) {
                var at = nest(nested, i);
                outer.add(at.get(0));
                inner.add(at.get(1));
                if (at.size() != 2 || !at.get(0).endsWith(":" + i / 3) || !at.get(1).endsWith(":" + i % 3)) {
                    throw new AssertionError("two unordered loops: " + nested);
                }
            }
            if (nested.size() != 9 || outer.size() != 3 || inner.size() != 9) throw new AssertionError(nested);
        }

        // Three loops over one set are three. What one step registers has an order.
        steps("three loops", "identity hash", "000111222222", new int[] {0, 1, 2, 0, 1, 2, 0, 0, 1, 1, 2, 2}, () -> {
            each(kinds);
            each(kinds);
            for (Kind kind : kinds) { register(kind); register(kind); }
        });
        steps("three by forEach", "identity hash", "000111222222", new int[] {0, 1, 2, 0, 1, 2, 0, 0, 1, 1, 2, 2}, () -> {
            own.forEach((k, v) -> register(k));
            own.forEach((k, v) -> register(k));
            own.forEach((k, v) -> { register(k); register(k); });
        });
        steps("one call site again", "identity hash", "000111", new int[] {0, 1, 2, 0, 1, 2}, () -> {
            for (int i = 0; i < 2; i++) own.forEach((k, v) -> register(k));
        });
        // The first call registers for the first key only, the second for the last: no index goes back.
        steps("one call site, other keys", "identity hash", "01", new int[] {0, 0}, () -> {
            int[] n = new int[2];
            for (String name : List.of("x", "y")) own.forEach((k, v) -> {
                if (n[name.equals("x") ? 0 : 1]++ == (name.equals("x") ? 0 : 2)) register(k);
            });
        });
        // The iterator of the ended loop is still in its slot, inside the loop around it.
        steps("after a loop, in a loop", "identity hash", "000000-", new int[] {0, 0, 1, 1, 2, 2, 0}, () -> {
            for (String name : List.of("x")) {
                for (Kind kind : kinds) { register(kind); register(kind); }
                register(name);
            }
        });
        // The first loop's iterator is gone, and the second has none.
        steps("after a collection", "identity hash", "000111", new int[] {0, 1, 2, 0, 1, 2}, () -> {
            each(kinds);
            System.gc();
            own.forEach((k, v) -> register(k));
        });
        steps("removing in a step", "identity hash", "000000", new int[] {0, 0, 1, 1, 2, 2}, () -> {
            var copy = new HashSet<>(kinds);
            for (var it = copy.iterator(); it.hasNext();) { register(it.next()); it.remove(); register("x"); }
        });

        // What runs in a step moves an iterator that a frame below holds. That is no new loop.
        for (boolean itself : new boolean[] { false, true }) {
            steps("another iterator moves", "identity hash", "000", new int[] {0, 1, 2}, () -> {
                Iterator<String> names = List.of("x", "y", "z", "w").iterator();
                if (itself) names.next();
                own.forEach((k, v) -> { names.next(); register(k); });
            });
            steps("another moves, by stream", "identity hash", "000", new int[] {0, 1, 2}, () -> {
                Iterator<String> names = List.of("x", "y", "z", "w").iterator();
                if (itself) names.next();
                kinds.stream().forEach(k -> { names.next(); register(k); });
            });
        }
        steps("the outer loop's own moves", "identity hash", "000", new int[] {0, 1, 2}, () -> {
            for (Iterator<String> names = List.of("x", "y", "z", "w").iterator(); names.hasNext();) {
                names.next();
                own.forEach((k, v) -> { names.next(); register(k); });
            }
        });
        var words = new HashMap<>(Map.of("a", 1, "b", 2, "c", 3));
        fixed("another iterator moves, String keys", () -> {
            Iterator<String> names = List.of("x", "y", "z").iterator();
            words.forEach((k, v) -> { names.next(); register(k); });
        });

        // One call site again and again, each time for the element that is ready. Which bucket it is
        // in tells nothing: the elements are the steps, in every launch.
        var order = new ArrayList<>(kinds);
        for (int turn = 0; turn < 3; turn++) {
            Collections.rotate(order, 1);
            steps("a pass for each", "identity hash", "000", new int[] {0, 1, 2}, () -> {
                int[] pass = new int[1];
                BiConsumer<Kind, String> ready = (k, v) -> { if (k == order.get(pass[0])) register(k); };
                while (pass[0] < 3) {
                    own.forEach(ready);
                    pass[0]++;
                }
            });
            // The second pass registers for the element of the first again, and for another.
            steps("an element again", "identity hash", "000000", new int[] {0, 0, 1, 0, 1, 2}, () -> {
                int[] turns = { 0, 0, 1, 0, 1, 2 };
                int[] pass = new int[1];
                BiConsumer<Kind, String> ready = (k, v) -> { if (k == order.get(turns[pass[0]])) register(k); };
                while (pass[0] < 6) {
                    own.forEach(ready);
                    pass[0]++;
                }
            });
            // A lambda made for each pass is another object in each, and that does tell them apart.
            steps("a lambda for each", "identity hash", "012", new int[] {0, 0, 0}, () -> {
                int[] pass = new int[1];
                while (pass[0] < 3) {
                    own.forEach((k, v) -> { if (k == order.get(pass[0])) register(k); });
                    pass[0]++;
                }
            });
        }
        steps("passes with an iterator", "identity hash", "012", new int[] {0, 0, 0}, () -> {
            int[] pass = new int[1];
            while (pass[0] < 3) {
                for (Kind kind : own.keySet()) if (kind == order.get(pass[0])) register(kind);
                pass[0]++;
            }
        });
        // A registration outside ends it. So does a change of the table.
        steps("passes with a row between", "identity hash", "0-1-2-", new int[6], () -> {
            int[] pass = new int[1];
            while (pass[0] < 3) {
                own.forEach((k, v) -> { if (k == order.get(pass[0])) register(k); });
                register("between");
                pass[0]++;
            }
        });
        steps("passes that take one out", "identity hash", "01", new int[2], () -> {
            var left = new HashMap<>(own);
            int[] pass = new int[1];
            while (pass[0] < 2) {
                left.forEach((k, v) -> { if (k == order.get(pass[0])) register(k); });
                left.remove(order.get(pass[0]++));
            }
        });
        // An iterator is its loop wherever it is asked.
        steps("one iterator in two loops", "identity hash", "0-00", new int[] {0, 0, 1, 2}, () -> {
            Iterator<Kind> all = kinds.iterator();
            for (int i = 0; i < 1 && all.hasNext(); i++) register(all.next());
            register("between");
            while (all.hasNext()) register(all.next());
        });
        open("a caught error in each step", 3, "identity hash", () -> caught(kinds));
        open("do while", 3, "identity hash", () -> {
            Iterator<Kind> all = kinds.iterator();
            do register(all.next()); while (all.hasNext());
        });
        open("removeIf", 3, "identity hash", () -> new HashSet<>(kinds).removeIf(k -> { register(k); return false; }));
        open("replaceAll", 3, "identity hash", () -> own.replaceAll((k, v) -> { register(k); return v; }));

        // One element a call.
        open("tryAdvance", 3, "identity hash", () -> {
            Spliterator<Kind> all = kinds.spliterator();
            while (all.tryAdvance(HashOrderProbe::register));
        });
        open("tryAdvance, salted", 3, "salted", () -> {
            Spliterator<String> all = Set.of("a", "b", "c").spliterator();
            while (all.tryAdvance(HashOrderProbe::register));
        });
        open("tryAdvance, held", 3, "identity hash", () -> {
            held = kinds.spliterator();
            while (advance());
        });
        fixed("tryAdvance, String keys", () -> {
            Spliterator<String> all = words.keySet().spliterator();
            while (all.tryAdvance(HashOrderProbe::register));
        });
        // Compiled code drops what this one asks once it has asked.
        Runnable wrapped = () -> {
            held = Set.of("a", "b", "c").spliterator();
            while (advance());
        };
        if (compiled) unread("tryAdvance, held and salted", wrapped);
        else open("tryAdvance, held and salted", 3, "salted", wrapped);

        // The mapper runs inside `hasNext`, below a spliterator that only the stream's iterator holds.
        open("a stream's iterator, mapped", 3, "salted", () -> {
            for (var it = Set.of("a", "b", "c").stream().map(k -> { register(k); return k; }).iterator(); it.hasNext();) {
                it.next();
            }
        });
        // One iterator over two sets: the second one's steps are its own.
        var both = new HashSet<String>();
        for (String one : run(() -> {
            for (var it = Stream.concat(kinds.stream(), Set.of("a", "b", "c").stream()).iterator(); it.hasNext();) {
                register(it.next());
            }
        })) both.add(one);
        if (both.size() != 6) throw new AssertionError("two sets in one stream: " + both);

        // Methods of the JDK that walk one collection and call the other's.
        open("addAll", 3, "identity hash", () -> new Deque().addAll(kinds));
        open("a mod's addAll", 3, "identity hash", () -> new Registers().addAll(kinds));
        open("putAll", 3, "identity hash", () -> new TreeMap<Object, Object>() {
            @Override public Object put(Object key, Object value) { register(key); return null; }
        }.putAll(own));
        fixed("addAll of a list", () -> new Deque().addAll(List.of("a", "b")));

        // A concurrent map moves its buckets while a loop is in them.
        var moving = new ConcurrentHashMap<Kind, String>(own);
        open("concurrent, moving", 3, "identity hash", () -> moving.forEach((k, v) -> {
            if (moving.size() == 3) for (int i = 0; i < 300; i++) moving.put(new Kind(), "more");
            if (!v.equals("more")) register(k);
        }));
        List<String> got;
        open("concurrent forEach, by a task", 3, "identity hash",
                () -> concurrent.forEach(Long.MAX_VALUE, (k, v) -> register(k)));

        // Keys of one hash that cannot be compared: the tree they are in asks for their identity.
        var tree = new HashMap<List<String>, Integer>(256);
        for (int i = 0; i < 16; i++) {
            tree.put(IntStream.of(8, 4, 2, 1).mapToObj(bit(i)).toList(), i);
        }
        open("a tree of one hash", 16, "tree bucket", () -> each(tree.keySet()));
        fixed("a tree of strings", () -> each(new HashSet<>(tree.keySet().stream().map(k -> String.join("", k)).toList())));
        open("math contexts", 2, "hashCode written by java.math.MathContext",
                () -> each(new HashSet<>(List.of(java.math.MathContext.DECIMAL32, java.math.MathContext.DECIMAL64))));

        // Keys put in the same buckets between two loops.
        var growing = new HashMap<Kind, String>();
        growing.put(new Kind(), "x");
        fixed("one key", () -> each(growing.keySet()));
        for (Kind kind : kinds) growing.put(kind, "x");
        open("then more", 4, "identity hash", () -> each(growing.keySet()));
        var mixed = new HashMap<Object, String>(Map.of("a", "x", "b", "x"));
        fixed("String keys only", () -> each(mixed.keySet()));
        mixed.put(new Kind(), "x");
        open("then another kind", 3, "identity hash", () -> each(mixed.keySet()));
        mixed.keySet().removeIf(Kind.class::isInstance);
        fixed("and gone", () -> each(mixed.keySet()));
        var counted = new ConcurrentHashMap<Object, String>(Map.of("a", "x", "b", "x"));
        fixed("concurrent String keys", () -> each(counted.keySet()));
        counted.put(new Kind(), "x");
        open("concurrent, grown", 3, "identity hash", () -> each(counted.keySet()));

        // The reason names no key of this launch's order.
        var kindsAndTones = new HashSet<Object>(List.of(Tone.values()));
        kindsAndTones.addAll(kinds);
        open("two classes", 6, "identity hash of HashOrderProbe$Kind", () -> each(kindsAndTones));

        open("identity forEach", 3, "identity map", () -> new IdentityHashMap<>(own).forEach((k, v) -> register(k)));
        open("identity stream", 3, "identity map", () -> new IdentityHashMap<>(own).keySet().stream().forEach(HashOrderProbe::register));
        open("weak forEach", 3, "identity hash", () -> new WeakHashMap<>(own).forEach((k, v) -> register(k)));
        open("weak stream", 3, "identity hash", () -> new WeakHashMap<>(own).keySet().stream().forEach(HashOrderProbe::register));
        open("Hashtable", 3, "identity hash", () -> each(new Hashtable<>(own).keySet()));
        open("Hashtable.forEach", 3, "identity hash", () -> new Hashtable<>(own).forEach((k, v) -> register(k)));
        open("its keys()", 3, "identity hash", () -> {
            for (var keys = new Hashtable<>(own).keys(); keys.hasMoreElements();) register(keys.nextElement());
        });
        fixed("Hashtable of String", () -> each(new Hashtable<>(Map.of("a", 1, "b", 2)).keySet()));
        open("a stream's iterator", 3, "identity hash", () -> {
            for (var it = kinds.stream().map(k -> k).iterator(); it.hasNext();) register(it.next());
        });
        fixed("a sorted stream's iterator", () -> {
            for (var it = Set.of("a", "b", "c").stream().sorted().iterator(); it.hasNext();) register(it.next());
        });
        open("method types", 2, "hashCode written by java.lang.invoke.MethodType", () -> each(new HashSet<>(List.of(
                MethodType.methodType(Kind.class), MethodType.methodType(Tone.class)))));
        class Names extends ArrayList<Kind> { Names(Kind kind) { add(kind); } }
        open("a mod's list as a key", 2, "hashCode written by java.util.A",
                () -> each(new HashSet<>(List.of(new Names(new Kind()), new Names(new Kind())))));
        fixed("values of the JDK", () -> each(new HashSet<>(List.of(1, 2L, 'c', UUID.nameUUIDFromBytes(new byte[1]),
                java.time.Duration.ofDays(1), java.nio.file.Path.of("a"), Optional.of("x")))));

        // Not seen: the order was made before the loop. Said in the class comment.
        fixed("a list filled from one", () -> each(new ArrayList<>(kinds)));
        fixed("a linked map filled from one", () -> {
            var linked = new LinkedHashMap<Kind, String>();
            for (Kind kind : kinds) linked.put(kind, "x");
            linked.forEach((k, v) -> register(k));
        });

        // Compiled while it runs, one loop stays one.
        var many = new HashMap<Kind, String>();
        for (int i = 0; i < 100_000; i++) many.put(new Kind(), "x");
        for (Runnable one : List.<Runnable>of(() -> many.forEach((k, v) -> sometimes(k)),
                () -> { for (Kind kind : many.keySet()) sometimes(kind); },
                () -> many.keySet().stream().forEach(HashOrderProbe::sometimes))) {
            ticks = 0;
            got = run(one);
            var loops = got.stream().map(line -> line.split("\t")[0]).distinct().toList();
            var steps = got.stream().map(line -> line.split("\t")[1]).distinct().toList();
            if (got.size() != 10 || loops.size() != 1 || steps.size() != 10) throw new AssertionError("compiled: " + got);
        }
        // A loop C2 has taken apart shows no iterator: an error, not an answer.
        hidden("for", () -> hot(kinds), () -> open("a hot loop", 3, "identity hash", () -> hot(kinds)));
        // Nor does it say that the order would have been fixed.
        var plain = new ArrayList<>(kinds);
        hidden("list", () -> hotList(plain), () -> fixed("a hot list", () -> hotList(plain)));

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
