package demo;

import it.unimi.dsi.fastutil.ints.IntOpenHashSet;
import it.unimi.dsi.fastutil.objects.Object2ObjectAVLTreeMap;
import it.unimi.dsi.fastutil.objects.Object2ObjectArrayMap;
import it.unimi.dsi.fastutil.objects.Object2ObjectLinkedOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.objects.ObjectArrayList;
import it.unimi.dsi.fastutil.objects.ObjectArraySet;
import it.unimi.dsi.fastutil.objects.ObjectLinkedOpenHashSet;
import it.unimi.dsi.fastutil.objects.ObjectOpenHashSet;
import it.unimi.dsi.fastutil.objects.ObjectRBTreeSet;
import it.unimi.dsi.fastutil.objects.Reference2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.objects.ReferenceOpenHashSet;
import java.util.*;
import java.util.function.BiConsumer;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.ToIntFunction;
import java.util.stream.StreamSupport;

/**
 * Each method answers one string. {@code java25.txt} is what JDK 25 prints for
 * them with fastutil 8.5.18 on the class path.
 */
public class Probe {
    static final String[] KEYS = {"bb", "a", "zz", "q", "mm"};

    static <M extends Map<String, Integer>> M fill(M map) {
        for (String key : KEYS) {
            map.put(key, key.length());
        }
        return map;
    }

    static <S extends Set<String>> S fill(S set) {
        for (String key : KEYS) {
            set.add(key);
        }
        return set;
    }

    static Map<String, Integer> open() {
        return fill(new Object2ObjectOpenHashMap<String, Integer>());
    }

    static Set<String> openSet() {
        return fill(new ObjectOpenHashSet<String>());
    }

    static String walk(Collection<?> items) {
        StringBuilder text = new StringBuilder();
        for (Object item : items) {
            text.append(item).append(',');
        }
        return text.toString();
    }

    public static String keySet() {
        return walk(open().keySet());
    }

    public static String values() {
        return walk(open().values());
    }

    public static String entrySet() {
        String text = ""; for (Map.Entry<String, Integer> e : open().entrySet()) { text += e.getKey() + ","; } return text;
    }

    public static String concreteKeySet() {
        Object2ObjectOpenHashMap<String, Integer> m = fill(new Object2ObjectOpenHashMap<String, Integer>()); return walk(m.keySet());
    }

    public static String forEach() {
        StringBuilder text = new StringBuilder(); open().forEach((k, v) -> text.append(k)); return text.toString();
    }

    public static String keyForEach() {
        StringBuilder text = new StringBuilder(); open().keySet().forEach(text::append); return text.toString();
    }

    public static String toText() {
        return open().toString();
    }

    public static String concat() {
        return "" + open();
    }

    public static String concatKeys() {
        return "" + open().keySet();
    }

    public static String valueOf() {
        return String.valueOf(open());
    }

    public static String nestedText() {
        return List.of(openSet()).toString();
    }

    public static String stream() {
        return String.join(",", open().keySet().stream().toList());
    }

    public static String toArray() {
        return Arrays.toString(open().keySet().toArray());
    }

    public static String arrayList() {
        return new ArrayList<>(open().keySet()).toString();
    }

    public static String linkedCopy() {
        return new LinkedHashMap<>(open()).toString();
    }

    public static String copyOf() {
        return List.copyOf(openSet()).toString();
    }

    public static String addAll() {
        List<String> list = new ArrayList<>(); list.addAll(openSet()); return list.toString();
    }

    public static String putAll() {
        Map<String, Integer> m = new LinkedHashMap<>(); m.putAll(open()); return walk(m.keySet());
    }

    public static String joined() {
        return String.join(",", openSet());
    }

    public static String removeIf() {
        StringBuilder text = new StringBuilder(); openSet().removeIf(k -> { text.append(k); return false; }); return text.toString();
    }

    public static String unmodifiable() {
        return walk(Collections.unmodifiableMap(open()).keySet());
    }

    public static String wrappedSet() {
        return walk(Collections.unmodifiableSet(openSet()));
    }

    public static String boundForEach() {
        StringBuilder text = new StringBuilder(); Consumer<BiConsumer<String, Integer>> each = open()::forEach; each.accept((k, v) -> text.append(k)); return text.toString();
    }

    public static String boundAddAll() {
        List<String> list = new ArrayList<>(); Consumer<Collection<String>> add = list::addAll; add.accept(openSet()); return list.toString();
    }

    public static String set() {
        return walk(openSet());
    }

    public static String setIterator() {
        return openSet().iterator().next();
    }

    public static String reduceFirst() {
        return openSet().stream().reduce((x, y) -> x).get();
    }

    public static String spliteratorFirst() {
        return StreamSupport.stream(openSet().spliterator(), false).findFirst().get();
    }

    public static String rbTreeSet() {
        return walk(fill(new ObjectRBTreeSet<String>()));
    }

    public static String avlTreeMap() {
        return walk(fill(new Object2ObjectAVLTreeMap<String, Integer>()).keySet());
    }

    // Identity hashes: Java's order differs from run to run. Only counted.
    public static String referenceMap() {
        return walk(fill(new Reference2ObjectOpenHashMap<String, Integer>()).keySet());
    }

    public static String intSet() {
        Set<Integer> s = new IntOpenHashSet(); s.add(40); s.add(7); s.add(1000); s.add(3); return walk(s);
    }

    public static String twoEntries() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("zz"); s.add("q"); return walk(s);
    }

    public static String reads() {
        Map<String, Integer> m = open(); return m.size() + " " + m.get("a") + " " + m.containsKey("zz") + " " + m.getOrDefault("x", 7) + " " + m.containsValue(2) + " " + m.isEmpty();
    }

    public static String writes() {
        Map<String, Integer> m = open(); m.put("x", 1); m.putIfAbsent("y", 2); m.remove("bb"); return m.size() + " " + m.get("a") + " " + m.get("y");
    }

    public static String membership() {
        Set<String> s = openSet(); return s.contains("q") + " " + s.containsAll(List.of("a", "mm")) + " " + s.equals(openSet()) + " " + s.add("a") + " " + s.remove("zz") + " " + s.size();
    }

    public static String held() {
        List<Set<String>> list = new ArrayList<>(); list.add(openSet()); Map<String, Set<String>> m = new HashMap<>(); m.put("k", openSet()); return list.size() + " " + m.get("k").size() + " " + Objects.requireNonNull(openSet()).size();
    }

    public static String keyMembership() {
        Map<String, Integer> m = open(); return m.keySet().contains("q") + " " + m.values().size() + " " + m.entrySet().size();
    }

    public static String sorted() {
        return new TreeSet<>(openSet()).toString();
    }

    public static String oneEntry() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); Map<String, Integer> m = new Object2ObjectOpenHashMap<>(); m.put("k", 1); return walk(s) + walk(m.keySet());
    }

    public static String empty() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); s.remove("q"); Map<String, Integer> m = new Object2ObjectOpenHashMap<>(); return "[" + walk(s) + walk(m.keySet()) + "]";
    }

    public static String linkedMap() {
        Map<String, Integer> m = fill(new Object2ObjectLinkedOpenHashMap<String, Integer>()); return walk(m.keySet()) + walk(m.values()) + new ArrayList<>(m.keySet());
    }

    public static String arrayMap() {
        Map<String, Integer> m = fill(new Object2ObjectArrayMap<String, Integer>()); return walk(m.keySet()) + walk(m.values());
    }

    public static String linkedSet() {
        Set<String> s = fill(new ObjectLinkedOpenHashSet<String>()); return walk(s) + List.copyOf(s);
    }

    public static String arraySet() {
        Set<String> s = fill(new ObjectArraySet<String>()); return walk(s) + new ArrayList<>(s);
    }

    // An order read in a callback leaves the values around it as they were.
    public static String afterCallback() {
        List<String> list = new ArrayList<>(); Consumer<Collection<String>> add = list::addAll; add.accept(openSet()); return list.size() + " " + list.contains("a");
    }

    public static String afterConstructorReference() {
        Function<Collection<String>, List<String>> copy = ArrayList::new; int size = 5; List<String> list = copy.apply(openSet()); return list.size() + " " + size + " " + list.contains("zz");
    }

    public static String insideCompute() {
        Set<String> s = openSet(); Map<String, Integer> totals = new HashMap<>(); int total = totals.computeIfAbsent("k", k -> { int sum = 0; for (String item : s) { sum += item.length(); } return sum; }); return total + " " + totals.containsKey("k") + " " + totals.get("k") + " " + s.size();
    }

    static final class Sizer implements ToIntFunction<Set<String>> {
        public int applyAsInt(Set<String> s) {
            return s.size();
        }
    }

    // The target behind the interface is a jar method, or reads no order.
    public static String behindInterface() {
        ToIntFunction<Set<String>> lambda = s -> s.size(); ToIntFunction<Set<String>> object = new Sizer(); ToIntFunction<Set<String>> reference = Set::size; Comparator<Set<String>> bySize = (a, b) -> Integer.compare(a.size(), b.size()); return lambda.applyAsInt(openSet()) + " " + object.applyAsInt(openSet()) + " " + reference.applyAsInt(openSet()) + " " + bySize.compare(openSet(), openSet());
    }

    public static String storedOrLookedUp() {
        Set<String> s = openSet(); Set<String> other = Optional.<Set<String>>empty().orElse(s); Map<String, Set<String>> m = new HashMap<>(); m.put("k", other); m.replace("k", s); List<Set<String>> l = new ArrayList<>(); l.add(s); return other.size() + " " + m.get("k").size() + " " + l.indexOf(s) + " " + l.lastIndexOf(s);
    }

    // A set never written to is not a collection to the host yet.
    static Set<String> emptied(Set<String> set) {
        set.add("seed"); set.remove("seed"); return set;
    }

    // A stream taken early reads the set as it is at the terminal.
    static String late(java.util.function.Function<java.util.stream.Stream<String>, Object> terminal, String... before) {
        Set<String> s = emptied(new ObjectOpenHashSet<>()); for (String key : before) s.add(key); java.util.stream.Stream<String> stream = s.stream(); fill(s); return String.valueOf(terminal.apply(stream));
    }

    public static String lateToList() {
        return late(stream -> stream.toList());
    }

    public static String lateOneToList() {
        return late(stream -> stream.toList(), "q");
    }

    public static String lateForEach() {
        StringBuilder text = new StringBuilder(); late(stream -> { stream.forEach(text::append); return ""; }, "q"); return text.toString();
    }

    public static String lateCollect() {
        return late(stream -> stream.collect(java.util.stream.Collectors.joining(",")));
    }

    public static String lateReduce() {
        return late(stream -> stream.reduce("", String::concat), "q");
    }

    public static String lateToArray() {
        return late(stream -> Arrays.toString(stream.toArray()));
    }

    public static String lateMapped() {
        return late(stream -> stream.map(key -> key + "!").toList(), "q");
    }

    public static String lateFindFirst() {
        return late(stream -> stream.findFirst().isPresent());
    }

    public static String lateFindAny() {
        return late(stream -> stream.findAny().isPresent());
    }

    public static String lateCount() {
        return late(stream -> stream.count(), "q");
    }

    public static String lateAnyMatch() {
        return late(stream -> stream.anyMatch("zz"::equals), "q");
    }

    public static String lateSorted() {
        return late(stream -> stream.sorted().toList());
    }

    public static String lateConcat() {
        return late(stream -> java.util.stream.Stream.concat(stream, java.util.stream.Stream.of("x")).count());
    }

    public static String lateIterator() {
        Set<String> s = emptied(new ObjectOpenHashSet<>()); Iterator<String> keys = s.stream().iterator(); s.add("q"); return keys.hasNext() ? keys.next() : "-";
    }

    public static String lateWrapped() {
        Set<String> s = emptied(new ObjectOpenHashSet<>()); java.util.stream.Stream<String> stream = Collections.unmodifiableSet(s).stream(); s.add("q"); return stream.toList().toString();
    }

    public static String lateSwapped() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); java.util.stream.Stream<String> stream = s.stream(); s.remove("q"); s.add("a"); return stream.toList().toString();
    }

    public static String unchangedStream() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); java.util.stream.Stream<String> stream = s.stream(); Iterator<String> keys = s.stream().iterator(); return stream.toList() + keys.next() + keys.hasNext() + emptied(new ObjectOpenHashSet<>()).stream().findFirst().isPresent();
    }

    // A tree set's stream binds its iterator early: one of an empty set stays empty.
    public static String emptyTreeStream() {
        Set<String> s = emptied(new ObjectRBTreeSet<>()); java.util.stream.Stream<String> stream = s.stream(); s.add("q"); s.add("a"); return stream.toList().toString();
    }

    static StringBuilder calls = new StringBuilder();

    // Its equals and hashCode show the order they are called in.
    static final class Key {
        final String name;

        Key(String name) {
            this.name = name;
        }

        @Override
        public int hashCode() {
            calls.append('h').append(name).append(' '); return name.hashCode();
        }

        @Override
        public boolean equals(Object other) {
            calls.append('e').append(name).append(' '); return other instanceof Key key && key.name.equals(name);
        }
    }

    static final Key[] ITEMS = {new Key("bb"), new Key("a"), new Key("zz"), new Key("q"), new Key("mm")};

    static <S extends Set<Key>> S items(S into) {
        for (Key key : ITEMS) {
            into.add(key);
        }
        return into;
    }

    static <M extends Map<Key, Integer>> M itemMap(M into) {
        for (Key key : ITEMS) {
            into.put(key, 1);
        }
        return into;
    }

    static String called(Object answer) {
        String text = answer + " " + calls; calls.setLength(0); return text;
    }

    public static String containsAllWalk() {
        Set<Key> mine = items(new HashSet<>()), theirs = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(mine.containsAll(theirs));
    }

    public static String listContainsAllWalk() {
        List<Key> mine = new ArrayList<>(Arrays.asList(ITEMS)); Set<Key> theirs = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(mine.containsAll(theirs));
    }

    public static String removeAllWalk() {
        Set<Key> mine = items(new HashSet<>()), theirs = items(new ObjectOpenHashSet<>()); mine.add(new Key("x")); calls.setLength(0); return called(mine.removeAll(theirs));
    }

    public static String ownRemoveAllWalk() {
        Set<Key> mine = items(new ObjectOpenHashSet<>()); Set<Key> theirs = items(new HashSet<>()); calls.setLength(0); return called(mine.removeAll(theirs));
    }

    public static String ownRetainAllWalk() {
        Set<Key> mine = items(new ObjectOpenHashSet<>()); Set<Key> theirs = items(new HashSet<>()); calls.setLength(0); return called(mine.retainAll(theirs));
    }

    public static String putAllWalk() {
        Map<Key, Integer> mine = new Object2ObjectOpenHashMap<>(), theirs = itemMap(new Object2ObjectOpenHashMap<>()); calls.setLength(0); mine.putAll(theirs); return called(mine.size());
    }

    public static String keySetEqualsWalk() {
        Set<Key> mine = items(new HashSet<>()); Map<Key, Integer> theirs = itemMap(new Object2ObjectOpenHashMap<>()); calls.setLength(0); return called(mine.equals(theirs.keySet()));
    }

    public static String nestedEqualsWalk() {
        Map<String, Set<Key>> mine = new HashMap<>(), theirs = new HashMap<>(); mine.put("k", items(new HashSet<>())); theirs.put("k", items(new ObjectOpenHashSet<>())); calls.setLength(0); return called(mine.equals(theirs));
    }

    public static String objectsEqualsWalk() {
        Set<Key> mine = items(new HashSet<>()), theirs = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(Objects.equals(mine, theirs));
    }

    public static String boundEqualsWalk() {
        Set<Key> mine = items(new HashSet<>()), theirs = items(new ObjectOpenHashSet<>()); Function<Object, Boolean> same = mine::equals; calls.setLength(0); return called(same.apply(theirs));
    }

    // Nothing is walked: the sizes settle it.
    public static String unequalSizes() {
        Set<Key> mine = items(new HashSet<>()), theirs = items(new ObjectOpenHashSet<>()); mine.add(new Key("x")); return String.valueOf(Objects.equals(mine, theirs));
    }

    // A linked set is walked in the host's order.
    public static String linkedWalk() {
        List<Key> mine = new ArrayList<>(Arrays.asList(ITEMS)); Set<Key> theirs = items(new ObjectLinkedOpenHashSet<>()); return String.valueOf(mine.containsAll(theirs));
    }

    // Strings run no code: every order gives the same answer.
    public static String pureWalks() {
        Set<String> s = openSet(); List<String> list = new ArrayList<>(List.of("bb", "a", "zz", "q", "mm")); Map<String, Set<String>> mine = new HashMap<>(), theirs = new HashMap<>(); mine.put("k", new HashSet<>(list)); theirs.put("k", openSet()); return s.equals(openSet()) + " " + list.containsAll(s) + " " + mine.equals(theirs) + " " + s.retainAll(list) + " " + s.removeAll(List.of("a", "mm")) + " " + s.size();
    }

    // A stream's iterator hands out what the set holds.
    public static String iteratorForEach() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); StringBuilder out = new StringBuilder(); s.stream().iterator().forEachRemaining(out::append); return out.toString();
    }

    public static String iteratorSpliterator() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); StringBuilder out = new StringBuilder(); Spliterators.spliteratorUnknownSize(s.stream().iterator(), 0).forEachRemaining(out::append); return out.toString();
    }

    static Set<String> heldSet;
    static Iterator<String> heldKeys;

    public static String keepIterator() {
        heldSet = new ObjectOpenHashSet<>(); heldSet.add("q"); heldKeys = heldSet.stream().iterator(); return "";
    }

    public static String keepChangedIterator() {
        keepIterator(); heldSet.add("a"); heldSet.remove("q"); return "";
    }

    public static String useKept() {
        return heldKeys.hasNext() ? heldKeys.next() : "-";
    }

    public static String forEachKept() {
        StringBuilder out = new StringBuilder(); heldKeys.forEachRemaining(out::append); return out.toString();
    }

    public static String changeThenUseKept() {
        heldSet.remove("q"); heldSet.add("a"); return useKept();
    }

    public static String iteratorOfEmpty() {
        Set<String> s = emptied(new ObjectOpenHashSet<>()); Iterator<String> keys = s.stream().iterator(); s.add("q"); return keys.hasNext() ? keys.next() : "-";
    }

    public static String iteratorChangedInAction() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); StringBuilder out = new StringBuilder(); s.stream().iterator().forEachRemaining(key -> { out.append(key); s.add("a"); }); return out.toString();
    }

    static Set<String> strings() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("bb"); s.add("a"); s.add("zz"); s.add("q"); s.add("mm"); return s;
    }

    static final class PlainSet extends HashSet<String> {
    }

    // A walker whose own code is the JDK's: no order shows.
    public static String jdkComparatorWalk() {
        Set<String> reverse = new TreeSet<>(Collections.reverseOrder()), folded = new TreeSet<>(String.CASE_INSENSITIVE_ORDER), natural = new TreeSet<>(); reverse.addAll(List.of("bb", "a", "zz", "q", "mm", "x")); folded.addAll(reverse); natural.addAll(reverse); return "" + reverse.containsAll(strings()) + folded.containsAll(strings()) + reverse.removeAll(strings()) + folded.removeAll(strings()) + natural.removeAll(strings()) + reverse + folded + natural;
    }

    public static String plainSubclassWalk() {
        Set<String> mine = new PlainSet(); mine.addAll(List.of("bb", "a", "zz", "q", "mm", "x")); return "" + mine.containsAll(strings()) + mine.removeAll(strings()) + mine;
    }

    static final class LoudSet extends HashSet<String> {
        @Override
        public boolean contains(Object value) {
            calls.append(value).append(' '); return super.contains(value);
        }
    }

    public static String loudSubclassWalk() {
        Set<String> mine = new LoudSet(); mine.addAll(List.of("bb", "a", "zz", "q", "mm")); calls.setLength(0); return called(mine.containsAll(strings()));
    }

    public static String loudComparatorWalk() {
        Set<String> mine = new TreeSet<>((a, b) -> { calls.append(a).append(' '); return a.compareTo(b); }); mine.addAll(List.of("bb", "a", "zz", "q", "mm")); calls.setLength(0); return called(mine.containsAll(strings()));
    }

    // Its compareTo shows the order it is called in, its equals nothing.
    static final class Ranked implements Comparable<Ranked> {
        final String name;

        Ranked(String name) {
            this.name = name;
        }

        // Fixes the order the open-hash set of them is walked in.
        @Override
        public int hashCode() {
            return name.hashCode();
        }

        @Override
        public int compareTo(Ranked other) {
            calls.append(name).append(' '); return name.compareTo(other.name);
        }
    }

    public static String loudCompareToWalk() {
        List<Ranked> all = List.of(new Ranked("bb"), new Ranked("a"), new Ranked("zz"), new Ranked("q"), new Ranked("mm")); Set<Ranked> mine = new TreeSet<>(all), theirs = new ObjectOpenHashSet<>(); for (Ranked item : all) theirs.add(item); calls.setLength(0); return called(mine.containsAll(theirs));
    }

    // A map view's stream iterator, over a map written after it was made.
    static <T> String drain(Iterator<T> items) {
        StringBuilder text = new StringBuilder(); while (items.hasNext()) { text.append(items.next()).append(','); } return text.toString();
    }

    static String lateView(Function<Map<String, Integer>, Collection<?>> view, String... before) {
        Map<String, Integer> m = new Object2ObjectOpenHashMap<>(); for (String key : before) m.put(key, 1); Iterator<?> items = view.apply(m).stream().iterator(); m.put("q", 1); m.put("a", 2); return drain(items);
    }

    public static String lateViewKeys() {
        return lateView(m -> m.keySet(), "q");
    }

    public static String lateViewValues() {
        return lateView(m -> m.values(), "q");
    }

    public static String lateViewEntries() {
        return lateView(m -> m.entrySet(), "q");
    }

    public static String lateViewFromEmpty() {
        return lateView(m -> m.keySet());
    }

    public static String unchangedViewIterator() {
        Map<String, Integer> m = new Object2ObjectOpenHashMap<>(); m.put("q", 1); Iterator<String> keys = m.keySet().stream().iterator(); return drain(keys) + drain(m.values().stream().iterator());
    }

    // A hash is walked in the set's order: its elements' hashCode records it.
    public static String hashWalk() {
        Set<Key> s = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(s.hashCode());
    }

    public static String objectsHashWalk() {
        Set<Key> s = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(Objects.hashCode(s));
    }

    public static String listHashWalk() {
        Set<Key> s = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(List.of(s).hashCode());
    }

    public static String arraysHashWalk() {
        Set<Key> s = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(Arrays.hashCode(new Object[] {s}));
    }

    public static String mapHashWalk() {
        Map<Key, Integer> m = itemMap(new Object2ObjectOpenHashMap<>()); calls.setLength(0); return called(m.hashCode());
    }

    public static String pureHash() {
        return openSet().hashCode() + " " + open().keySet().hashCode();
    }

    // A walker that rejects null throws where the walk meets it.
    static String nullWalked(Collection<String> walker) {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("missing"); s.add(null);
        try {
            return String.valueOf(walker.containsAll(s));
        } catch (NullPointerException e) {
            return "NPE";
        }
    }

    public static String listNullWalk() {
        return nullWalked(List.of("a"));
    }

    public static String setNullWalk() {
        return nullWalked(Set.of("a"));
    }

    static Map<String, Key> keyed() {
        Map<String, Key> m = new Object2ObjectOpenHashMap<>(); for (Key key : ITEMS) m.put(key.name, key); calls.setLength(0); return m;
    }

    public static String valuesContainsWalk() {
        return called(keyed().values().contains(new Key("zz")));
    }

    public static String wrappedValuesContainsWalk() {
        return called(Collections.unmodifiableMap(keyed()).values().contains(new Key("zz")));
    }

    public static String containsValueWalk() {
        return called(keyed().containsValue(new Key("zz")));
    }

    // A lookup compares a jar key with what it probes, in the table's layout.
    public static String loudKeyLookupWalk() {
        Set<String> s = openSet(); calls.setLength(0); return called(s.contains(new Key("zz")));
    }

    public static String rankedLookupWalk() {
        Set<Ranked> s = new ObjectRBTreeSet<>(); for (String key : KEYS) s.add(new Ranked(key)); calls.setLength(0); return called(s.contains(new Ranked("q")));
    }

    static Set<String> loudSorted() {
        Set<String> walker = new TreeSet<>((a, b) -> { calls.append(a).append(' '); return a.compareTo(b); }); walker.addAll(List.of("a", "q", "x", "y", "z", "w", "v")); calls.setLength(0); return walker;
    }

    public static String loudRemoveAllWalk() {
        Set<String> s = openSet(), walker = loudSorted(); return called(s.removeAll(walker));
    }

    public static String loudRetainAllWalk() {
        Set<String> s = openSet(), walker = loudSorted(); return called(s.retainAll(walker));
    }

    public static String ciRemoveAll() {
        Set<String> s = openSet(), walker = new TreeSet<>(String.CASE_INSENSITIVE_ORDER); walker.add("A"); walker.add("Q"); return s.removeAll(walker) + " " + s.size() + s.contains("a") + s.contains("bb");
    }

    static final class LoudMap extends HashMap<String, Integer> {
        @Override
        public boolean containsKey(Object key) {
            calls.append(key).append(' '); return super.containsKey(key);
        }
    }

    public static String loudKeySetContainsAllWalk() {
        Map<String, Integer> m = fill(new LoudMap()); Set<String> s = openSet(); calls.setLength(0); return called(m.keySet().containsAll(s));
    }

    public static String loudKeySetEqualsWalk() {
        Map<String, Integer> m = fill(new LoudMap()); Set<String> s = openSet(); calls.setLength(0); return called(m.keySet().equals(s));
    }

    static final class LoudList extends ArrayList<String> {
        @Override
        public int indexOf(Object value) {
            calls.append(value).append(' '); return super.indexOf(value);
        }
    }

    public static String loudListContainsAllWalk() {
        List<String> list = new LoudList(); list.addAll(List.of("bb", "a", "zz", "q", "mm")); Set<String> s = openSet(); calls.setLength(0); return called(list.containsAll(s));
    }

    // A sorted walker throws at the first element it cannot compare.
    public static String mixedSortedWalk() {
        Set<Object> s = new ObjectOpenHashSet<>(); s.add("b"); s.add(1); s.add(2); s.add(3);
        try {
            return String.valueOf(new TreeSet<Object>(List.of("a")).containsAll(s));
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    // Silent elements: fills, keyed calls and walks run nothing that can tell.
    public static String pureFill() {
        Set<String> set = openSet(); Map<String, Integer> map = open(); map.putAll(open()); map.put("x", 2); return set.size() + " " + set.containsAll(openSet()) + " " + map.get("x") + " " + map.size() + " " + map.values().contains(2);
    }

    // fastutil's iterator reads the set it was made over.
    public static String lateDirectIterator() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); Iterator<String> keys = s.iterator(); s.add("a"); return drain(keys);
    }

    public static String lateViewDirectIterator() {
        Map<String, Integer> m = new Object2ObjectOpenHashMap<>(); m.put("q", 1); Iterator<String> keys = m.keySet().iterator(); m.put("a", 2); return drain(keys);
    }

    public static String unchangedDirectIterator() {
        Set<String> s = new ObjectOpenHashSet<>(); s.add("q"); Map<String, Integer> m = new Object2ObjectOpenHashMap<>(); m.put("k", 1); Iterator<String> keys = s.iterator(); Iterator<Integer> values = m.values().iterator(); return drain(keys) + drain(values);
    }

    // A keyed call runs only its key's code: the values it stores or hands
    // back are loud and run nothing.
    public static String silentKeyLoudValue() {
        Map<String, Object> m = new Object2ObjectOpenHashMap<>(); m.put("q", 1); m.put("a", 2); calls.setLength(0); m.put("q", new Key("zz")); m.put("x", new Key("x")); m.putIfAbsent("mm", new Key("mm")); m.replace("a", new Key("bb")); Object other = m.getOrDefault("missing", new Key("d")); return called(m.size() + " " + (other != null) + m.containsKey("q"));
    }

    // replace(k, old, new) and remove(k, v) compare that key's value only.
    public static String silentComparedValue() {
        Map<String, Object> m = new Object2ObjectOpenHashMap<>(); m.put("q", "1"); m.put("a", "2"); m.put("l", new Key("l")); calls.setLength(0); return called(m.replace("q", "1", new Key("new")) + " " + m.remove("a", "2") + " " + m.size());
    }

    public static String loudComparedValueWalk() {
        Map<String, Object> m = new Object2ObjectOpenHashMap<>(); m.put("q", new Key("q")); m.put("a", new Key("a")); calls.setLength(0); return called(m.replace("q", new Key("q"), 1) + " " + m.remove("a", new Key("a")) + " " + m.size());
    }

    // A Reference collection finds by ==: its keys' code never runs.
    public static String referenceKeyed() {
        Set<Key> s = items(new ReferenceOpenHashSet<>()); Map<Key, Object> m = new Reference2ObjectOpenHashMap<>(); for (Key key : ITEMS) m.put(key, 1); calls.setLength(0); m.put(ITEMS[0], new Key("v")); m.putIfAbsent(new Key("a"), 2); return called(s.add(new Key("a")) + " " + s.contains(ITEMS[0]) + s.remove(ITEMS[1]) + s.contains(new Key("zz")) + " " + m.get(new Key("bb")) + m.containsKey(ITEMS[2]) + s.size());
    }

    // A java.util list or deque stores without looking at any element.
    public static String quietListStores() {
        List<Object> list = new ArrayList<>(); list.add(new Key("l")); LinkedList<Object> linked = new LinkedList<>(); linked.add(null); Deque<Object> deque = new ArrayDeque<>(); deque.add(new Key("d")); Set<Key> loud = new ObjectOpenHashSet<>(); loud.add(ITEMS[0]); loud.add(ITEMS[1]); calls.setLength(0); list.add(openSet()); list.add(0, openSet()); list.set(0, loud); linked.add(openSet()); linked.addFirst(openSet()); linked.offer(openSet()); linked.push(openSet()); deque.push(openSet()); deque.offer(openSet()); deque.addLast(openSet()); return called(list.size() + " " + linked.size() + " " + deque.size());
    }

    // A java.util map reads its keys, not its values.
    static String stored(Map<String, Object> m) {
        m.put("l", new Key("l")); calls.setLength(0); m.put("k", openSet()); m.putIfAbsent("j", openSet()); Object found = m.get("k"); return called(m.size() + " " + (found != null) + m.containsKey("j"));
    }

    static Map<String, Object> filledOpen() {
        Map<String, Object> m = new Object2ObjectOpenHashMap<>(); m.put("a", 1); m.put("b", 2); return m;
    }

    public static String quietMapStores() {
        Map<String, Object> hash = new HashMap<>(); hash.put("n", null); return stored(hash) + stored(new LinkedHashMap<>()) + stored(new TreeMap<>()) + stored(filledOpen());
    }

    public static String quietSetKey() {
        Map<Object, Object> m = new HashMap<>(); m.put("l", new Key("l")); calls.setLength(0); m.put(openSet(), openSet()); return called(m.size() + " " + m.containsKey("l"));
    }

    @SuppressWarnings("unchecked")
    public static String loudKeyPutWalk() {
        Map<Object, Object> m = (Map) open(); calls.setLength(0); return called(m.put(new Key("zz"), 1));
    }

    public static String loudKeyStoreWalk() {
        Map<Object, Object> m = new HashMap<>(); Set<Key> s = items(new ObjectOpenHashSet<>()); calls.setLength(0); return called(m.put(s, 1));
    }

    public static String heldKeyStoreWalk() {
        Map<Object, Object> m = new HashMap<>(); m.put(new Key("zz"), 1); calls.setLength(0); return called(m.put(openSet(), 1));
    }

    public static String heldElementStoreWalk() {
        Set<Object> s = new HashSet<>(); s.add(new Key("zz")); calls.setLength(0); return called(s.add(openSet()));
    }

    @SuppressWarnings("unchecked")
    public static String loudSubclassStoreWalk() {
        List<Object> list = (List) new LoudList(); list.add(new Key("l")); calls.setLength(0); return called(list.add(openSet()));
    }

    public static String referenceValuesWalk() {
        Map<String, Key> m = new Reference2ObjectOpenHashMap<>(); for (Key key : ITEMS) m.put(key.name, key); calls.setLength(0); return called(m.values().contains(new Key("zz")));
    }

    // An entry set's lookup compares the value too.
    public static String referenceEntryWalk() {
        Map<String, Object> m = new Reference2ObjectOpenHashMap<>(); m.put("q", new Key("q")); m.put("a", 1); calls.setLength(0); return called(m.entrySet().contains(Map.entry("q", new Key("q"))));
    }

    public static String referenceKeysWalk() {
        Set<Key> mine = items(new HashSet<>()), theirs = items(new ReferenceOpenHashSet<>()); calls.setLength(0); return called(mine.containsAll(theirs));
    }

    // Elements that are fastutil collections run their own elements' code.
    static String walkedNested(Object x, Object y) {
        Set<Object> mine = new HashSet<>(), theirs = new ObjectOpenHashSet<>(); mine.add(x); mine.add(y); theirs.add(x); theirs.add(y); calls.setLength(0); return called(mine.containsAll(theirs));
    }

    static List<Object> listOf(Object element) {
        List<Object> list = new ObjectArrayList<>(); list.add(element); return list;
    }

    static Map<Object, Object> mapOf(Object key, Object value) {
        Map<Object, Object> map = new Object2ObjectArrayMap<>(); map.put(key, value); return map;
    }

    public static String nestedListWalk() {
        List<Object> x = new ArrayList<>(), y = new ArrayList<>(); x.add(new Key("bb")); y.add(new Key("a")); return walkedNested(x, y);
    }

    public static String nestedFastutilListWalk() {
        return walkedNested(listOf(new Key("bb")), listOf(new Key("a")));
    }

    public static String nestedFastutilValueWalk() {
        return walkedNested(mapOf("bb", new Key("bb")), mapOf("a", new Key("a")));
    }

    public static String pureNestedWalk() {
        return walkedNested(listOf("bb"), mapOf("a", 1));
    }


    // Jar overrides behind `equals` and a map's views (#810).
    static final class SizedArg extends HashSet<String> {
        @Override public int size() { calls.append("size "); return super.size(); }
    }
    static final class IteratedArg extends HashSet<String> {
        @Override public Iterator<String> iterator() { calls.append("iterator "); return super.iterator(); }
    }
    static final class SizedArgMap extends HashMap<String, Integer> {
        @Override public int size() { calls.append("size "); return super.size(); }
    }
    static final class GetMap extends HashMap<String, Integer> {
        @Override public Integer get(Object key) { calls.append("get "); return super.get(key); }
    }
    static final class TwoSet extends AbstractSet<String> {
        @Override public int size() { calls.append("size "); return 2; }
        @Override public Iterator<String> iterator() { return List.of("bb", "a").iterator(); }
    }
    static final class IteratedList extends ArrayList<String> {
        @Override public Iterator<String> iterator() { calls.append("iterator "); return super.iterator(); }
    }
    static final class AskedMap extends HashMap<String, Integer> {
        @Override public boolean containsKey(Object key) { calls.append("containsKey "); return super.containsKey(key); }
        @Override public boolean containsValue(Object value) { calls.append("containsValue "); return super.containsValue(value); }
    }
    static final class AskedOpenMap extends Object2ObjectOpenHashMap<String, Integer> {
        @Override public boolean containsKey(Object key) { calls.append("containsKey "); return super.containsKey(key); }
    }
    static final class AskedChm extends java.util.concurrent.ConcurrentHashMap<String, Integer> {
        @Override public Integer get(Object key) { calls.append("get "); return super.get(key); }
    }
    static final class SizedTreeMap extends TreeMap<String, Integer> {
        @Override public int size() { calls.append("size "); return super.size(); }
    }
    static <S extends Set<String>> S two(S set) {
        set.add("bb"); set.add("a"); calls.setLength(0); return set;
    }
    static <M extends Map<String, Integer>> M asked(M map) {
        fill(map); calls.setLength(0); return map;
    }
    static <S extends Set<String>> S all(S set) {
        fill(set); calls.setLength(0); return set;
    }

    public static String sizedUnequal() {
        Set<String> other = two(new SizedArg()); return called(openSet().equals(other));
    }
    public static String sizedObjects() {
        Set<String> other = two(new SizedArg()); return called(Objects.equals(openSet(), other));
    }
    public static String sizedNested() {
        Set<String> other = two(new SizedArg()); return called(List.of(openSet()).equals(List.of(other)));
    }
    public static String sizedHashSet() {
        Set<String> other = two(new SizedArg()); return called(new HashSet<>(List.of(KEYS)).equals(other));
    }
    public static String sizedHashObjects() {
        Set<String> other = two(new SizedArg()); return called(Objects.equals(new HashSet<>(List.of(KEYS)), other));
    }
    public static String sizedHashEqual() {
        Set<String> other = all(new SizedArg()); return called(new HashSet<>(List.of(KEYS)).equals(other));
    }
    public static String iteratedHashSet() {
        Set<String> other = all(new IteratedArg()); return called(new HashSet<>(List.of(KEYS)).equals(other));
    }
    public static String abstractSetNested() {
        return called(Objects.equals(two(new HashSet<>()), new TwoSet()));
    }
    public static String iteratedList() {
        IteratedList other = new IteratedList(); Collections.addAll(other, KEYS); calls.setLength(0); return called(new ArrayList<>(List.of(KEYS)).equals(other));
    }
    public static String sizedMapArgument() {
        Map<String, Integer> other = asked(new SizedArgMap()); return called(fill(new HashMap<>()).equals(other));
    }
    public static String sizedMapOpen() {
        Map<String, Integer> other = asked(new SizedArgMap()); return called(open().equals(other));
    }
    public static String getMapArgument() {
        Map<String, Integer> other = asked(new GetMap()); return called(fill(new HashMap<>()).equals(other));
    }
    public static String keysContain() {
        Map<String, Integer> m = asked(new AskedMap()); return called(m.keySet().contains("a"));
    }
    public static String keysContainAll() {
        Map<String, Integer> m = asked(new AskedMap()); return called(m.keySet().containsAll(List.of("a", "q")));
    }
    public static String keysRemoveAll() {
        Map<String, Integer> m = asked(new AskedMap()); return called(new ArrayList<>(List.of(KEYS)).removeAll(m.keySet()));
    }
    public static String valuesContain() {
        Map<String, Integer> m = asked(new AskedMap()); return called(m.values().contains(1));
    }
    public static String openKeysContain() {
        Map<String, Integer> m = asked(new AskedOpenMap()); return called(m.keySet().contains("a"));
    }
    public static String chmKeysContain() {
        Map<String, Integer> m = asked(new AskedChm()); return called(m.keySet().contains("a"));
    }
    public static String treeKeysSize() {
        Map<String, Integer> m = asked(new SizedTreeMap()); return called(m.keySet().size());
    }
    // No override runs for these.
    public static String quietViews() {
        Map<String, Integer> sized = asked(new SizedArgMap()), m = asked(new HashMap<>()); return called(sized.keySet().size() + " " + m.keySet().contains("a") + " " + m.values().contains(1));
    }
    public static String quietEquals() {
        Set<String> s = two(new HashSet<>()); return s.equals(two(new HashSet<>())) + " " + s.equals("a") + " " + Objects.equals(s, null) + " " + new ArrayList<>(s).contains("a");
    }

    public static String sizedHashReference() {
        java.util.function.Predicate<Object> same = new HashSet<>(List.of(KEYS))::equals; Set<String> other = two(new SizedArg()); return called(same.test(other));
    }

    // Sets that compare by `containsAll` both ways ask no size.
    static final class LyingArg extends HashSet<String> {
        @Override public int size() { return 99; }
    }
    static final class AskedSkipMap extends java.util.concurrent.ConcurrentSkipListMap<String, Integer> {
        @Override public Integer get(Object key) { calls.append("get "); return super.get(key); }
    }
    static Set<String> single(Set<String> set) {
        set.add("a"); calls.setLength(0); return set;
    }
    public static String newKeySetLying() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = single(new LyingArg()); return called(k.equals(other));
    }
    public static String skipSetSized() {
        Set<String> k = single(new java.util.concurrent.ConcurrentSkipListSet<>()); Set<String> other = single(new SizedArg()); return called(k.equals(other));
    }
    public static String newKeySetSized() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = single(new SizedArg()); return called(k.equals(other));
    }
    public static String newKeySetNested() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = single(new LyingArg()); return called(Objects.equals(k, other));
    }
    public static String chmKeyViewLying() {
        Map<String, Integer> m = new java.util.concurrent.ConcurrentHashMap<>(); m.put("a", 1); Set<String> other = single(new LyingArg()); return called(m.keySet().equals(other));
    }
    public static String newKeySetIterated() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = single(new IteratedArg()); return called(k.equals(other));
    }
    public static String chmSizedMapArgument() {
        Map<String, Integer> m = new java.util.concurrent.ConcurrentHashMap<>(); fill(m); Map<String, Integer> other = asked(new SizedArgMap()); return called(m.equals(other));
    }
    public static String skipEntriesContain() {
        Map<String, Integer> m = asked(new AskedSkipMap()); return called(m.entrySet().contains(Map.entry("a", 1)));
    }
    public static String skipEntriesRemoveAll() {
        Map<String, Integer> m = asked(new AskedSkipMap()); List<Object> list = new ArrayList<>(); list.add(Map.entry("a", 1)); return called(list.removeAll(m.entrySet()));
    }
    public static String openSetAbstractArgument() {
        Set<String> f = two(new ObjectOpenHashSet<>()); return called(f.equals(new TwoSet()));
    }

    // A wrapper's `equals` is that of the set or map behind it.
    public static String wrappedSkipSetLying() {
        Set<String> k = Collections.unmodifiableSet(single(new java.util.concurrent.ConcurrentSkipListSet<>())); Set<String> other = single(new LyingArg()); return called(k.equals(other));
    }
    public static String wrappedNewKeySetLying() {
        Set<String> k = Collections.unmodifiableSet(single(java.util.concurrent.ConcurrentHashMap.newKeySet())); Set<String> other = single(new LyingArg()); return called(k.equals(other));
    }
    public static String twiceWrappedSetSized() {
        Set<String> k = Collections.unmodifiableSet(Collections.synchronizedSet(single(new java.util.concurrent.ConcurrentSkipListSet<>()))); Set<String> other = single(new SizedArg()); return called(Objects.equals(k, other));
    }

    // A concurrent map runs the argument's `get` only for a key of its own. A
    // `ConcurrentHashMap` runs its `entrySet` only when every key was found, a
    // skip list map always.
    static final class EntriedMap extends HashMap<String, Integer> {
        @Override public java.util.Set<Map.Entry<String, Integer>> entrySet() { calls.append("entrySet "); return super.entrySet(); }
    }
    static Map<String, Integer> one(Map<String, Integer> map) {
        map.put("a", 1); calls.setLength(0); return map;
    }
    public static String chmEmptyGetArgument() {
        Map<String, Integer> other = asked(new GetMap()); return called(new java.util.concurrent.ConcurrentHashMap<String, Integer>().equals(other));
    }
    public static String chmShortEntriesArgument() {
        Map<String, Integer> m = one(new java.util.concurrent.ConcurrentHashMap<>()), other = new EntriedMap(); calls.setLength(0); return called(m.equals(other));
    }
    public static String chmEntriesArgument() {
        Map<String, Integer> m = one(new java.util.concurrent.ConcurrentHashMap<>()), other = one(new EntriedMap()); return called(m.equals(other));
    }
    public static String chmEmptyEntriesArgument() {
        Map<String, Integer> other = new EntriedMap(); calls.setLength(0); return called(new java.util.concurrent.ConcurrentHashMap<String, Integer>().equals(other));
    }
    public static String skipShortEntriesArgument() {
        Map<String, Integer> m = one(new java.util.concurrent.ConcurrentSkipListMap<>()), other = new EntriedMap(); calls.setLength(0); return called(m.equals(other));
    }
    public static String skipEmptyGetArgument() {
        Map<String, Integer> other = asked(new GetMap()); return called(new java.util.concurrent.ConcurrentSkipListMap<String, Integer>().equals(other));
    }
    public static String wrappedChmEntriesArgument() {
        Map<String, Integer> m = Collections.unmodifiableMap(new java.util.concurrent.ConcurrentHashMap<String, Integer>()), other = new EntriedMap(); calls.setLength(0); return called(m.equals(other));
    }

    // Its rows are empty: only its own members say what it holds.
    static final class SeenSet extends HashSet<String> {
        @Override public int size() { calls.append("size "); return 1; }
        @Override public Iterator<String> iterator() { calls.append("iterator "); return List.of("a").iterator(); }
        @Override public boolean contains(Object o) { calls.append("contains "); return "a".equals(o); }
    }
    static final class NoneSet extends HashSet<String> {
        @Override public boolean contains(Object o) { calls.append("contains "); return false; }
    }
    static final class NoneCowSet extends java.util.concurrent.CopyOnWriteArraySet<String> {
        @Override public boolean contains(Object o) { calls.append("contains "); return false; }
    }
    static final class TwiceSet extends AbstractSet<String> {
        @Override public int size() { return 2; }
        @Override public Iterator<String> iterator() { calls.append("iterator "); return List.of("a", "a").iterator(); }
    }
    static final class OneSet extends AbstractSet<String> {
        @Override public int size() { calls.append("size "); return 1; }
        @Override public Iterator<String> iterator() { calls.append("iterator "); return List.of("a").iterator(); }
    }
    static final class AddingSet extends HashSet<String> {
        @Override public boolean add(String value) { return super.add(value); }
    }
    static final class ThrowingSet extends HashSet<String> {
        @Override public Iterator<String> iterator() { calls.append("iterator "); throw new ClassCastException(); }
    }
    static final class GetTreeMap extends TreeMap<String, Integer> {
        @Override public Integer get(Object key) { calls.append("get "); return super.get(key); }
    }
    static final class AskedChmKeys extends java.util.concurrent.ConcurrentHashMap<String, Integer> {
        @Override public boolean containsKey(Object key) { calls.append("containsKey "); return super.containsKey(key); }
    }
    static final class SizedChm extends java.util.concurrent.ConcurrentHashMap<String, Integer> {
        @Override public int size() { calls.append("size "); return super.size(); }
    }
    static final class SizedSkipMap extends java.util.concurrent.ConcurrentSkipListMap<String, Integer> {
        @Override public int size() { calls.append("size "); return super.size(); }
    }
    static Set<String> identitySet() {
        return single(Collections.newSetFromMap(new java.util.IdentityHashMap<>()));
    }
    public static String newKeySetSeen() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = new SeenSet(); return called(k.equals(other));
    }
    public static String skipSetSeenObjects() {
        Set<String> k = single(new java.util.concurrent.ConcurrentSkipListSet<>()); Set<String> other = new SeenSet(); return called(Objects.equals(k, other));
    }
    public static String copyOnWriteSeen() {
        Set<String> k = single(new java.util.concurrent.CopyOnWriteArraySet<>()); Set<String> other = new SeenSet(); return called(k.equals(other));
    }
    public static String identitySeen() {
        Set<String> k = identitySet(); Set<String> other = new SeenSet(); return called(k.equals(other));
    }
    public static String copyOnWriteTwice() {
        Set<String> k = single(new java.util.concurrent.CopyOnWriteArraySet<>()); k.add("b"); Set<String> other = new TwiceSet(); return called(k.equals(other));
    }
    public static String newKeySetAbstract() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = new OneSet(); return called(k.equals(other));
    }
    public static String skipSetNone() {
        Set<String> k = single(new java.util.concurrent.ConcurrentSkipListSet<>()); Set<String> other = single(new NoneSet()); return called(k.equals(other));
    }
    public static String newKeySetNoneCopyOnWrite() {
        Set<String> k = single(java.util.concurrent.ConcurrentHashMap.newKeySet()); Set<String> other = single(new NoneCowSet()); return called(k.equals(other));
    }
    public static String skipSetThrowing() {
        Set<String> k = single(new java.util.concurrent.ConcurrentSkipListSet<>()); Set<String> other = single(new ThrowingSet()); return called(k.equals(other));
    }
    public static String addingSetIterated() {
        Set<String> k = single(new AddingSet()); Set<String> other = single(new IteratedArg()); return called(k.equals(other));
    }
    public static String treeMapArgumentGet() {
        Map<String, Integer> m = one(new HashMap<>()), other = one(new GetTreeMap()); return called(m.equals(other));
    }
    public static String treeMapReceiverGet() {
        Map<String, Integer> m = one(new TreeMap<>()), other = one(new GetMap()); return called(m.equals(other));
    }
    public static String skipMapReceiverGet() {
        Map<String, Integer> m = one(new java.util.concurrent.ConcurrentSkipListMap<>()), other = one(new GetMap()); return called(m.equals(other));
    }
    // `AbstractList.equals` takes the argument's `listIterator`.
    static IteratedList iteratedKeys() {
        IteratedList list = new IteratedList(); for (String key : KEYS) list.add(key); calls.setLength(0); return list;
    }
    public static String vectorIteratedList() {
        return called(new java.util.Vector<>(List.of(KEYS)).equals(iteratedKeys()));
    }
    public static String vectorSubListIteratedList() {
        return called(new java.util.Vector<>(List.of(KEYS)).subList(0, KEYS.length).equals(iteratedKeys()));
    }
    public static String arraysListIteratedList() {
        return called(java.util.Arrays.asList(KEYS).equals(iteratedKeys()));
    }
    // Java runs none of the map's overrides for these.
    public static String keysEqualsNothing() {
        Set<String> k = asked(new AskedMap()).keySet(); return called("" + k.equals(k) + k.equals(null) + k.equals("a") + k.equals(Set.of("a")) + k.containsAll(List.of()));
    }
    public static String chmKeysEqualsNothing() {
        Set<String> k = asked(new AskedChmKeys()).keySet(); return called("" + k.equals(k) + k.equals(null) + k.equals("a") + k.containsAll(List.of()) + k.equals(new HashSet<String>()));
    }
    public static String wrappedKeysEqualsSelf() {
        Set<String> k = asked(new AskedChmKeys()).keySet(); return called(Collections.unmodifiableSet(k).equals(k));
    }
    public static String treeKeysEqualsNoSet() {
        Set<String> k = asked(new SizedTreeMap()).keySet(); return called("" + "a".equals(k) + new ArrayList<String>().equals(k));
    }
    public static String chmKeysCopied() {
        Set<String> k = asked(new SizedChm()).keySet(); return called(new ArrayList<>(k).size() + new java.util.LinkedList<>(k).size());
    }
    public static String skipKeysCopied() {
        Set<String> k = asked(new SizedSkipMap()).keySet(); return called(new ArrayList<>(k).size() + new java.util.LinkedList<>(k).size());
    }

    public static void main(String[] args) throws Exception {
        System.out.println("afterCallback=" + afterCallback());
        System.out.println("afterConstructorReference=" + afterConstructorReference());
        System.out.println("insideCompute=" + insideCompute());
        System.out.println("behindInterface=" + behindInterface());
        System.out.println("storedOrLookedUp=" + storedOrLookedUp());
        System.out.println("keySet=" + keySet());
        System.out.println("values=" + values());
        System.out.println("entrySet=" + entrySet());
        System.out.println("concreteKeySet=" + concreteKeySet());
        System.out.println("forEach=" + forEach());
        System.out.println("keyForEach=" + keyForEach());
        System.out.println("toText=" + toText());
        System.out.println("concat=" + concat());
        System.out.println("concatKeys=" + concatKeys());
        System.out.println("valueOf=" + valueOf());
        System.out.println("nestedText=" + nestedText());
        System.out.println("stream=" + stream());
        System.out.println("toArray=" + toArray());
        System.out.println("arrayList=" + arrayList());
        System.out.println("linkedCopy=" + linkedCopy());
        System.out.println("copyOf=" + copyOf());
        System.out.println("addAll=" + addAll());
        System.out.println("putAll=" + putAll());
        System.out.println("joined=" + joined());
        System.out.println("removeIf=" + removeIf());
        System.out.println("unmodifiable=" + unmodifiable());
        System.out.println("wrappedSet=" + wrappedSet());
        System.out.println("boundForEach=" + boundForEach());
        System.out.println("boundAddAll=" + boundAddAll());
        System.out.println("set=" + set());
        System.out.println("setIterator=" + setIterator());
        System.out.println("reduceFirst=" + reduceFirst());
        System.out.println("spliteratorFirst=" + spliteratorFirst());
        System.out.println("rbTreeSet=" + rbTreeSet());
        System.out.println("avlTreeMap=" + avlTreeMap());
        System.out.println("referenceMap=" + referenceMap());
        System.out.println("intSet=" + intSet());
        System.out.println("twoEntries=" + twoEntries());
        System.out.println("reads=" + reads());
        System.out.println("writes=" + writes());
        System.out.println("membership=" + membership());
        System.out.println("held=" + held());
        System.out.println("keyMembership=" + keyMembership());
        System.out.println("sorted=" + sorted());
        System.out.println("oneEntry=" + oneEntry());
        System.out.println("empty=" + empty());
        System.out.println("linkedMap=" + linkedMap());
        System.out.println("arrayMap=" + arrayMap());
        System.out.println("linkedSet=" + linkedSet());
        System.out.println("arraySet=" + arraySet());
        System.out.println("lateToList=" + lateToList());
        System.out.println("lateOneToList=" + lateOneToList());
        System.out.println("lateForEach=" + lateForEach());
        System.out.println("lateCollect=" + lateCollect());
        System.out.println("lateReduce=" + lateReduce());
        System.out.println("lateToArray=" + lateToArray());
        System.out.println("lateMapped=" + lateMapped());
        System.out.println("lateFindFirst=" + lateFindFirst());
        System.out.println("lateFindAny=" + lateFindAny());
        System.out.println("lateCount=" + lateCount());
        System.out.println("lateAnyMatch=" + lateAnyMatch());
        System.out.println("lateSorted=" + lateSorted());
        System.out.println("lateConcat=" + lateConcat());
        System.out.println("lateIterator=" + lateIterator());
        System.out.println("lateWrapped=" + lateWrapped());
        System.out.println("lateSwapped=" + lateSwapped());
        System.out.println("unchangedStream=" + unchangedStream());
        System.out.println("emptyTreeStream=" + emptyTreeStream());
        System.out.println("containsAllWalk=" + containsAllWalk());
        System.out.println("listContainsAllWalk=" + listContainsAllWalk());
        System.out.println("removeAllWalk=" + removeAllWalk());
        System.out.println("ownRemoveAllWalk=" + ownRemoveAllWalk());
        System.out.println("ownRetainAllWalk=" + ownRetainAllWalk());
        System.out.println("putAllWalk=" + putAllWalk());
        System.out.println("keySetEqualsWalk=" + keySetEqualsWalk());
        System.out.println("nestedEqualsWalk=" + nestedEqualsWalk());
        System.out.println("objectsEqualsWalk=" + objectsEqualsWalk());
        System.out.println("boundEqualsWalk=" + boundEqualsWalk());
        System.out.println("unequalSizes=" + unequalSizes());
        System.out.println("linkedWalk=" + linkedWalk());
        System.out.println("pureWalks=" + pureWalks());
        System.out.println("iteratorForEach=" + iteratorForEach());
        System.out.println("iteratorSpliterator=" + iteratorSpliterator());
        System.out.println("iteratorOfEmpty=" + iteratorOfEmpty());
        System.out.println("iteratorChangedInAction=" + iteratorChangedInAction());
        System.out.println("jdkComparatorWalk=" + jdkComparatorWalk());
        System.out.println("plainSubclassWalk=" + plainSubclassWalk());
        System.out.println("loudSubclassWalk=" + loudSubclassWalk());
        System.out.println("loudComparatorWalk=" + loudComparatorWalk());
        System.out.println("loudCompareToWalk=" + loudCompareToWalk());
        // `a>b`: two calls, the second's answer.
        System.out.println("lateViewKeys=" + lateViewKeys());
        System.out.println("lateViewValues=" + lateViewValues());
        System.out.println("lateViewEntries=" + lateViewEntries());
        System.out.println("lateViewFromEmpty=" + lateViewFromEmpty());
        System.out.println("unchangedViewIterator=" + unchangedViewIterator());
        System.out.println("hashWalk=" + hashWalk());
        System.out.println("objectsHashWalk=" + objectsHashWalk());
        System.out.println("listHashWalk=" + listHashWalk());
        System.out.println("arraysHashWalk=" + arraysHashWalk());
        System.out.println("mapHashWalk=" + mapHashWalk());
        System.out.println("pureHash=" + pureHash());
        System.out.println("listNullWalk=" + listNullWalk());
        System.out.println("setNullWalk=" + setNullWalk());
        System.out.println("valuesContainsWalk=" + valuesContainsWalk());
        System.out.println("containsValueWalk=" + containsValueWalk());
        System.out.println("loudKeyLookupWalk=" + loudKeyLookupWalk());
        System.out.println("rankedLookupWalk=" + rankedLookupWalk());
        System.out.println("loudRemoveAllWalk=" + loudRemoveAllWalk());
        System.out.println("loudRetainAllWalk=" + loudRetainAllWalk());
        System.out.println("ciRemoveAll=" + ciRemoveAll());
        System.out.println("loudKeySetContainsAllWalk=" + loudKeySetContainsAllWalk());
        System.out.println("loudKeySetEqualsWalk=" + loudKeySetEqualsWalk());
        System.out.println("loudListContainsAllWalk=" + loudListContainsAllWalk());
        System.out.println("mixedSortedWalk=" + mixedSortedWalk());
        System.out.println("pureFill=" + pureFill());
        System.out.println("lateDirectIterator=" + lateDirectIterator());
        System.out.println("lateViewDirectIterator=" + lateViewDirectIterator());
        System.out.println("unchangedDirectIterator=" + unchangedDirectIterator());
        System.out.println("wrappedValuesContainsWalk=" + wrappedValuesContainsWalk());
        System.out.println("silentKeyLoudValue=" + silentKeyLoudValue());
        System.out.println("silentComparedValue=" + silentComparedValue());
        System.out.println("loudComparedValueWalk=" + loudComparedValueWalk());
        System.out.println("referenceKeyed=" + referenceKeyed());
        System.out.println("quietListStores=" + quietListStores());
        System.out.println("quietMapStores=" + quietMapStores());
        System.out.println("quietSetKey=" + quietSetKey());
        System.out.println("loudKeyPutWalk=" + loudKeyPutWalk());
        System.out.println("loudKeyStoreWalk=" + loudKeyStoreWalk());
        System.out.println("heldKeyStoreWalk=" + heldKeyStoreWalk());
        System.out.println("heldElementStoreWalk=" + heldElementStoreWalk());
        System.out.println("loudSubclassStoreWalk=" + loudSubclassStoreWalk());
        System.out.println("referenceValuesWalk=" + referenceValuesWalk());
        System.out.println("referenceEntryWalk=" + referenceEntryWalk());
        System.out.println("referenceKeysWalk=" + referenceKeysWalk());
        System.out.println("nestedListWalk=" + nestedListWalk());
        System.out.println("nestedFastutilListWalk=" + nestedFastutilListWalk());
        System.out.println("nestedFastutilValueWalk=" + nestedFastutilValueWalk());
        System.out.println("pureNestedWalk=" + pureNestedWalk());
        keepIterator(); System.out.println("keepIterator>useKept=" + useKept());
        keepIterator(); System.out.println("keepIterator>forEachKept=" + forEachKept());
        keepChangedIterator(); System.out.println("keepChangedIterator>useKept=" + useKept());
        keepIterator(); System.out.println("keepIterator>changeThenUseKept=" + changeThenUseKept());
        System.out.println("sizedUnequal=" + sizedUnequal());
        System.out.println("sizedObjects=" + sizedObjects());
        System.out.println("sizedNested=" + sizedNested());
        System.out.println("sizedHashSet=" + sizedHashSet());
        System.out.println("sizedHashObjects=" + sizedHashObjects());
        System.out.println("sizedHashEqual=" + sizedHashEqual());
        System.out.println("iteratedHashSet=" + iteratedHashSet());
        System.out.println("abstractSetNested=" + abstractSetNested());
        System.out.println("iteratedList=" + iteratedList());
        System.out.println("sizedMapArgument=" + sizedMapArgument());
        System.out.println("sizedMapOpen=" + sizedMapOpen());
        System.out.println("getMapArgument=" + getMapArgument());
        System.out.println("keysContain=" + keysContain());
        System.out.println("keysContainAll=" + keysContainAll());
        System.out.println("keysRemoveAll=" + keysRemoveAll());
        System.out.println("valuesContain=" + valuesContain());
        System.out.println("openKeysContain=" + openKeysContain());
        System.out.println("chmKeysContain=" + chmKeysContain());
        System.out.println("treeKeysSize=" + treeKeysSize());
        System.out.println("quietViews=" + quietViews());
        System.out.println("quietEquals=" + quietEquals());
        System.out.println("sizedHashReference=" + sizedHashReference());
        System.out.println("newKeySetLying=" + newKeySetLying());
        System.out.println("skipSetSized=" + skipSetSized());
        System.out.println("newKeySetSized=" + newKeySetSized());
        System.out.println("newKeySetNested=" + newKeySetNested());
        System.out.println("chmKeyViewLying=" + chmKeyViewLying());
        System.out.println("newKeySetIterated=" + newKeySetIterated());
        System.out.println("chmSizedMapArgument=" + chmSizedMapArgument());
        System.out.println("skipEntriesContain=" + skipEntriesContain());
        System.out.println("openSetAbstractArgument=" + openSetAbstractArgument());
        System.out.println("skipEntriesRemoveAll=" + skipEntriesRemoveAll());
        System.out.println("wrappedSkipSetLying=" + wrappedSkipSetLying());
        System.out.println("wrappedNewKeySetLying=" + wrappedNewKeySetLying());
        System.out.println("twiceWrappedSetSized=" + twiceWrappedSetSized());
        System.out.println("chmEmptyGetArgument=" + chmEmptyGetArgument());
        System.out.println("chmShortEntriesArgument=" + chmShortEntriesArgument());
        System.out.println("chmEntriesArgument=" + chmEntriesArgument());
        System.out.println("chmEmptyEntriesArgument=" + chmEmptyEntriesArgument());
        System.out.println("skipShortEntriesArgument=" + skipShortEntriesArgument());
        System.out.println("skipEmptyGetArgument=" + skipEmptyGetArgument());
        System.out.println("wrappedChmEntriesArgument=" + wrappedChmEntriesArgument());
        System.out.println("newKeySetSeen=" + newKeySetSeen());
        System.out.println("skipSetSeenObjects=" + skipSetSeenObjects());
        System.out.println("copyOnWriteSeen=" + copyOnWriteSeen());
        System.out.println("identitySeen=" + identitySeen());
        System.out.println("copyOnWriteTwice=" + copyOnWriteTwice());
        System.out.println("newKeySetAbstract=" + newKeySetAbstract());
        System.out.println("skipSetNone=" + skipSetNone());
        System.out.println("newKeySetNoneCopyOnWrite=" + newKeySetNoneCopyOnWrite());
        System.out.println("skipSetThrowing=" + skipSetThrowing());
        System.out.println("addingSetIterated=" + addingSetIterated());
        System.out.println("treeMapArgumentGet=" + treeMapArgumentGet());
        System.out.println("treeMapReceiverGet=" + treeMapReceiverGet());
        System.out.println("skipMapReceiverGet=" + skipMapReceiverGet());
        System.out.println("vectorIteratedList=" + vectorIteratedList());
        System.out.println("vectorSubListIteratedList=" + vectorSubListIteratedList());
        System.out.println("arraysListIteratedList=" + arraysListIteratedList());
        System.out.println("keysEqualsNothing=" + keysEqualsNothing());
        System.out.println("chmKeysEqualsNothing=" + chmKeysEqualsNothing());
        System.out.println("wrappedKeysEqualsSelf=" + wrappedKeysEqualsSelf());
        System.out.println("treeKeysEqualsNoSet=" + treeKeysEqualsNoSet());
        System.out.println("chmKeysCopied=" + chmKeysCopied());
        System.out.println("skipKeysCopied=" + skipKeysCopied());
    }
}
