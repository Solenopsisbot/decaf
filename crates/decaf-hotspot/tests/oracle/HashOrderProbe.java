import decaf.rt.sandbox.HashOrder;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.*;
import java.util.stream.*;

/** {@link HashOrder} against loops with and without a fixed order. Runs interpreted and compiled. */
public class HashOrderProbe {
    static class Kind { int id; }
    enum Tone { A, B, C }
    record Id(String path) {}
    record Toned(String path, Tone tone) {}
    record Written(String path) { @Override public int hashCode() { return System.identityHashCode(this); } }
    /** Balm's shape: the mod's own map class, registering from {@code forEach}. */
    static class Registrations<T> extends HashMap<T, String> {}

    static MethodHandles.Lookup trusted;
    static boolean compiled;
    static final List<String> found = new ArrayList<>();

    static void register(Object ignored) {
        String said;
        try {
            said = HashOrder.observe(trusted);
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
        found.add(said == null ? "" : said);
    }

    static List<String> run(Runnable body) {
        found.clear();
        body.run();
        // -Xcomp: no frame has shown yet what a compiled one drops, and a place stands for it.
        if (compiled) found.replaceAll(one -> one.replaceAll("\\d+\tcompiled code dropped.*\n", ""));
        return List.copyOf(found);
    }

    /** The tables with no order that {@code got} names, each with the registrations made from it. */
    static Map<String, BitSet> open(List<String> got) {
        var all = new TreeMap<String, BitSet>();
        var without = new HashSet<String>();
        for (int i = 0; i < got.size(); i++) {
            for (String line : got.get(i).lines().toList()) {
                String[] parts = line.split("\t", 2);
                all.computeIfAbsent(parts[0], id -> new BitSet()).set(i);
                if (!parts[1].isEmpty()) without.add(parts[0]);
            }
        }
        all.keySet().retainAll(without);
        return all;
    }

    /** {@code body} registers {@code count} times, all from one table, which has no order. */
    static void open(String what, int count, String reason, Runnable body) {
        var got = run(body);
        boolean one = open(got).values().stream().anyMatch(rows -> rows.cardinality() == count);
        if (got.size() != count || !one || !got.getLast().contains(reason)) throw new AssertionError(what + ": " + got);
    }

    /** No table that {@code body} registers from is without an order. */
    static void fixed(String what, Runnable body) {
        var got = run(body);
        if (got.isEmpty() || !open(got).isEmpty()) throw new AssertionError(what + ": " + got);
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

    static void sometimes(Object value) {
        if (ticks++ % 10_000 == 0) register(value);
    }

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

    static Spliterator<?> held;
    static Iterator<?> asked;

    static boolean advance() { return held.tryAdvance(HashOrderProbe::register); }

    /** {@code Collection.addAll} calls the {@code add} of its receiver. */
    static class Deque extends AbstractCollection<Object> {
        @Override public boolean add(Object one) { register(one); return true; }
        @Override public Iterator<Object> iterator() { return Collections.emptyIterator(); }
        @Override public int size() { return 0; }
    }

    /** A mod's own iterator, around one of the JDK's or over a set it empties. */
    static class Own<T> implements Iterator<T> {
        final Iterator<T> in;
        Own(Iterator<T> in) { this.in = in; }
        @Override public boolean hasNext() { return in.hasNext(); }
        @Override public T next() { return in.next(); }
    }

    static class Draining<T> implements Iterator<T> {
        final Set<T> left;
        Draining(Set<T> left) { this.left = left; }
        @Override public boolean hasNext() { return !left.isEmpty(); }
        @Override public T next() {
            T one = left.iterator().next();
            left.remove(one);
            return one;
        }
    }

    /** Resolves what is ready, from a set in a field. */
    static class Resolver {
        final Set<Object> left;
        Resolver(Collection<?> all) { left = new HashSet<>(all); }
        Set<Object> left() { return left; }
        void all() { while (!left.isEmpty()) next(); }
        void next() {
            Object one = left.iterator().next();
            register(one);
            left.remove(one);
        }
        void byBreak() {
            while (!left.isEmpty()) for (Object one : left) { register(one); left.remove(one); break; }
        }
        void byCall() {
            while (!left().isEmpty()) for (Object one : left()) { register(one); left().remove(one); break; }
        }
    }

    static void recurse(Iterator<?> all) { if (all.hasNext()) { register(all.next()); recurse(all); } }

    static void recurse(Set<?> left) {
        if (left.isEmpty()) return;
        Object one = left.iterator().next();
        left.remove(one);
        register(one);
        recurse(left);
    }

    static void deep(Iterator<?> all, int depth) {
        if (depth == 0) register(all.next()); else deep(all, depth - 1);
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
        String vm = System.getProperty("java.vm.info");
        for (int i = vm.contains("interpreted") || vm.contains("emulated") ? 299_990 : 0; i < 300_000; i++) {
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

    static <T> Set<T> identity(Collection<T> all) {
        Set<T> set = Collections.newSetFromMap(new IdentityHashMap<>());
        set.addAll(all);
        return set;
    }

    public static void main(String[] args) throws Exception {
        var field = MethodHandles.Lookup.class.getDeclaredField("IMPL_LOOKUP");
        field.setAccessible(true);
        trusted = (MethodHandles.Lookup) field.get(null);
        compiled = args.length > 0;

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
        open("Set.of two, forEach", 2, "salted", () -> Set.of("a", "b").forEach(HashOrderProbe::register));
        open("Set.of three", 3, "salted", () -> Set.of("a", "b", "c").forEach(HashOrderProbe::register));
        open("Set.of stream", 3, "salted", () -> Set.of("a", "b", "c").stream().forEach(HashOrderProbe::register));

        // One table is one table, whatever walks it and however often.
        open("three loops", 12, "identity hash", () -> {
            each(kinds);
            kinds.forEach(HashOrderProbe::register);
            for (Kind kind : kinds) { register(kind); register("x"); }
        });
        open("an ordered loop inside", 6, "identity hash",
                () -> { for (Kind kind : kinds) for (String name : List.of("x", "y")) register(name); });
        open("an ordered loop outside", 6, "identity hash",
                () -> { for (String name : List.of("x", "y")) own.forEach((k, v) -> register(k)); });
        for (Runnable two : List.<Runnable>of(
                () -> { for (Kind kind : kinds) for (String name : salted.keySet()) register(name); },
                () -> { for (Kind kind : kinds) salted.forEach((k, v) -> register(k)); },
                () -> own.forEach((k, v) -> kinds.stream().forEach(HashOrderProbe::register)))) {
            var tables = open(run(two)).values();
            if (tables.size() != 2 || tables.stream().anyMatch(rows -> rows.cardinality() != 9)) {
                throw new AssertionError("two unordered loops: " + found);
            }
        }

        // What runs for an element moves an iterator that a frame below holds.
        open("another iterator moves", 3, "identity hash", () -> {
            Iterator<String> names = List.of("x", "y", "z").iterator();
            own.forEach((k, v) -> { names.next(); register(k); });
        });
        open("another moves, by stream", 3, "identity hash", () -> {
            Iterator<String> names = List.of("x", "y", "z").iterator();
            kinds.stream().forEach(k -> { names.next(); register(k); });
        });
        var words = new HashMap<>(Map.of("a", 1, "b", 2, "c", 3));
        fixed("another iterator moves, String keys", () -> {
            Iterator<String> names = List.of("x", "y", "z").iterator();
            words.forEach((k, v) -> { names.next(); register(k); });
        });

        // Passes, each for the element that is ready or for the first there is.
        var order = new ArrayList<>(kinds);
        open("a pass for each", 3, "identity hash", () -> {
            int[] pass = new int[1];
            BiConsumer<Kind, String> ready = (k, v) -> { if (k == order.get(pass[0])) register(k); };
            while (pass[0] < 3) { own.forEach(ready); pass[0]++; }
        });
        open("a pass for each, by an iterator", 3, "identity hash", () -> {
            int[] pass = new int[1];
            while (pass[0] < 3) {
                for (Kind kind : own.keySet()) if (kind == order.get(pass[0])) register(kind);
                pass[0]++;
            }
        });
        open("the first only, by forEach", 3, "", () -> {
            var left = new IdentityHashMap<>(own);
            Kind[] done = new Kind[1];
            while (!left.isEmpty()) {
                left.forEach((k, v) -> { if (done[0] == null) { register(k); done[0] = k; } });
                left.remove(done[0]);
                done[0] = null;
            }
        });
        open("the first only, by break", 3, "", () -> {
            Set<Kind> left = new HashSet<>(kinds);
            while (!left.isEmpty()) for (Kind kind : left) { register(kind); left.remove(kind); break; }
        });
        open("found, then registered", 3, "", () -> {
            Set<Kind> left = new HashSet<>(kinds);
            while (!left.isEmpty()) {
                Kind ready = null;
                for (Kind kind : left) if (kind.id != 1) { ready = kind; break; }
                left.remove(ready);
                register(ready);
            }
        });
        open("found by a stream", 3, "", () -> {
            Map<Kind, String> left = new HashMap<>(own);
            while (!left.isEmpty()) {
                Kind ready = left.keySet().stream().findFirst().get();
                left.remove(ready);
                register(ready);
            }
        });
        open("from a field", 3, "", () -> new Resolver(kinds).byBreak());
        open("by a method called again", 3, "", () -> new Resolver(kinds).all());
        // The table is a call's result, and the iterator is read no more. See `last` of a place.
        if (!compiled) open("from a getter", 3, "", () -> new Resolver(kinds).byCall());
        open("by recursion", 3, "", () -> recurse(new HashSet<>(kinds)));
        open("by recursion over an iterator", 2, "", () -> recurse(new HashSet<>(Arrays.asList(new Kind(), new Kind())).iterator()));

        // Two keys at one time are enough, also when one is gone at the first look.
        for (Supplier<Set<Object>> make : List.<Supplier<Set<Object>>>of(HashSet::new, ConcurrentHashMap::newKeySet,
                () -> Collections.newSetFromMap(new IdentityHashMap<>()))) {
            Supplier<Set<Object>> two = () -> {
                Set<Object> set = make.get();
                set.add(new Kind());
                set.add(new Kind());
                return set;
            };
            open("two, removed first", 2, "", () -> {
                for (var it = two.get().iterator(); it.hasNext();) { Object one = it.next(); it.remove(); register(one); }
            });
            open("two, removed after", 2, "", () -> {
                for (var it = two.get().iterator(); it.hasNext();) { register(it.next()); it.remove(); }
            });
            open("two, removeIf", 2, "", () -> two.get().removeIf(k -> { register(k); return true; }));
            open("two, by break", 2, "", () -> {
                Set<Object> left = two.get();
                while (!left.isEmpty()) for (Object one : left) { left.remove(one); register(one); break; }
            });
            fixed("one", () -> { Set<Object> set = make.get(); set.add(new Kind()); each(set); });
        }
        open("a queue that grows", 4, "", () -> {
            Set<Object> left = new HashSet<>(List.of(new Kind()));
            for (int i = 0; !left.isEmpty(); i++) {
                Object one = left.iterator().next();
                register(one);
                if (i == 0) for (int k = 0; k < 3; k++) left.add(new Kind());
                left.remove(one);
            }
        });

        open("one iterator in two loops", 3, "identity hash", () -> {
            Iterator<Kind> all = kinds.iterator();
            for (int i = 0; i < 1 && all.hasNext(); i++) register(all.next());
            while (all.hasNext()) register(all.next());
        });
        open("far down", 3, "identity hash", () -> { Iterator<Kind> all = kinds.iterator(); while (all.hasNext()) deep(all, 9); });
        open("a mod's iterator", 3, "identity hash", () -> { for (var all = new Own<>(kinds.iterator()); all.hasNext();) register(all.next()); });
        open("a mod's iterator that empties a set", 3, "", () -> {
            for (var all = new Draining<>(new HashSet<>(kinds)); all.hasNext();) register(all.next());
        });
        open("many around one", 3, "identity hash", () -> {
            Iterator<Kind> all = kinds.iterator();
            for (int i = 0; i < 20; i++) all = new Own<>(all);
            while (all.hasNext()) register(all.next());
        });
        fixed("a mod's iterator over strings", () -> { for (var all = new Own<>(words.keySet().iterator()); all.hasNext();) register(all.next()); });
        open("an iterator in a field", 3, "identity hash", () -> { asked = kinds.iterator(); while (asked.hasNext()) register(asked.next()); });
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
        open("tryAdvance, held", 3, "identity hash", () -> { held = kinds.spliterator(); while (advance()); });
        open("tryAdvance, held and salted", 3, "salted", () -> { held = Set.of("a", "b", "c").spliterator(); while (advance()); });
        fixed("tryAdvance, String keys", () -> {
            Spliterator<String> all = words.keySet().spliterator();
            while (all.tryAdvance(HashOrderProbe::register));
        });
        // The mapper runs inside `hasNext`, below a spliterator that only the stream's iterator holds.
        open("a stream's iterator, mapped", 3, "salted", () -> {
            for (var it = Set.of("a", "b", "c").stream().map(k -> { register(k); return k; }).iterator(); it.hasNext();) {
                it.next();
            }
        });

        // Methods of the JDK that walk one collection and call the other's.
        open("addAll", 3, "identity hash", () -> new Deque().addAll(kinds));
        open("putAll", 3, "identity hash", () -> new TreeMap<Object, Object>() {
            @Override public Object put(Object key, Object value) { register(key); return null; }
        }.putAll(own));
        fixed("addAll of a list", () -> new Deque().addAll(List.of("a", "b")));

        // A concurrent map moves its buckets while a loop is in them.
        for (BiConsumer<ConcurrentHashMap<Kind, String>, BiConsumer<Kind, String>> walk
                : List.<BiConsumer<ConcurrentHashMap<Kind, String>, BiConsumer<Kind, String>>>of(
                        ConcurrentHashMap::forEach, (map, to) -> { for (var e : map.entrySet()) to.accept(e.getKey(), e.getValue()); })) {
            var moving = new ConcurrentHashMap<Kind, String>(own);
            open("concurrent, moving", 3, "identity hash", () -> walk.accept(moving, (k, v) -> {
                if (moving.size() == 3) for (int i = 0; i < 300; i++) moving.put(new Kind(), "more");
                if (!v.equals("more")) register(k);
            }));
        }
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
        // What was taken out is not seen, so this says too much on purpose.
        mixed.keySet().removeIf(Kind.class::isInstance);
        open("and gone", 2, "lost entries", () -> each(mixed.keySet()));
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
        open("method types", 2, "hashCode written by java.lang.invoke.MethodType", () -> each(new HashSet<>(List.of(
                MethodType.methodType(Kind.class), MethodType.methodType(Tone.class)))));
        class Names extends ArrayList<Kind> { Names(Kind kind) { add(kind); } }
        open("a mod's list as a key", 2, "hashCode written by java.util.A",
                () -> each(new HashSet<>(List.of(new Names(new Kind()), new Names(new Kind())))));
        fixed("values of the JDK", () -> each(new HashSet<>(List.of(1, 2L, 'c', UUID.nameUUIDFromBytes(new byte[1]),
                java.time.Duration.ofDays(1), java.nio.file.Path.of("a"), Optional.of("x")))));

        // A table that a loop only fills or looks into orders nothing.
        fixed("filled in a loop", () -> {
            Set<Object> seen = new HashSet<>();
            Map<Object, Object> by = new IdentityHashMap<>();
            for (Kind kind : order) { if (seen.add(kind)) register(kind); by.put(kind, seen.contains(kind) ? "x" : "y"); }
        });

        // One slot is of a string and then of an object whose field is asked.
        class Box { final Collection<?> all = List.of("x"); }
        fixed("a slot used twice", () -> {
            for (int i = 0; i < 3; i++) {
                { String text = "x" + i; register(text); }
                { Box box = new Box(); String.valueOf(box.all); }
            }
        });

        // Not seen: the order was made before the loop. Said in the class comment.
        fixed("a list filled from one", () -> each(new ArrayList<>(kinds)));
        fixed("a linked map filled from one", () -> {
            var linked = new LinkedHashMap<Kind, String>();
            for (Kind kind : kinds) linked.put(kind, "x");
            linked.forEach((k, v) -> register(k));
        });

        fixed("a flat map, buffered by the iterator", () -> {
            for (var it = Stream.of("b", "a").flatMap(k -> kinds.stream()).iterator(); it.hasNext();) register(it.next());
        });

        // Compiled while it runs, one loop stays one.
        var many = new HashMap<Kind, String>();
        for (int i = 0; i < 100_000; i++) many.put(new Kind(), "x");
        for (Runnable one : List.<Runnable>of(() -> many.forEach((k, v) -> sometimes(k)),
                () -> { for (Kind kind : many.keySet()) sometimes(kind); },
                () -> many.keySet().stream().forEach(HashOrderProbe::sometimes))) {
            ticks = 0;
            open("compiled", 10, "identity hash", one);
        }
        // Not quadratic: 5,000 rows from one map of 5,000 names.
        var large = new ConcurrentHashMap<String, String>();
        for (int i = 0; i < 5_000; i++) large.put("n" + i, "x");
        long start = System.nanoTime();
        fixed("a large concurrent map", () -> each(large.keySet()));
        if (System.nanoTime() - start > 40_000_000_000L) throw new AssertionError("a large concurrent map took too long");
        System.out.println("large: " + (System.nanoTime() - start) / 1_000_000 + " ms");

        // A loop C2 has taken apart shows no iterator: an error, not an answer.
        hidden("for", () -> hot(kinds), () -> open("a hot loop", 3, "identity hash", () -> hot(kinds)));
        // Nor does it say that the order would have been fixed.
        var plain = new ArrayList<>(kinds);
        hidden("list", () -> hotList(plain), () -> fixed("a hot list", () -> hotList(plain)));

        fixed("no loop", () -> register("x"));
        fixed("a list", () -> each(List.of(new Kind(), new Kind())));
        fixed("an array list", () -> { for (var all = new ArrayList<>(kinds).listIterator(); all.hasNext();) register(all.next()); });
        fixed("values() of an enum", () -> { for (Tone tone : Tone.values()) register(tone); });
        fixed("String keys", () -> each(new HashSet<>(List.of("a", "b", "c"))));
        fixed("records of values", () -> each(new HashSet<>(List.of(new Id("a"), new Id("b")))));
        fixed("lists of values", () -> each(new HashSet<>(List.of(List.of(new Id("a"), 1), List.of("b", 2L)))));
        fixed("String map", () -> new HashMap<>(salted).forEach((k, v) -> register(k)));
        fixed("linked", () -> each(new LinkedHashSet<>(kinds)));
        fixed("linked map", () -> new LinkedHashMap<>(own).forEach((k, v) -> register(k)));
        fixed("enum map", () -> each(new EnumMap<>(Map.of(Tone.A, 1, Tone.B, 2)).keySet()));
        fixed("tree", () -> each(new TreeSet<>(Set.of("a", "b"))));
        fixed("tree map", () -> new TreeMap<>(Map.of("a", 1, "b", 2)).forEach((k, v) -> register(k)));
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
