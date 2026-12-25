//! `Set.of`/`Map.of`/`Map.ofEntries` and `IdentityHashMap` as JDK 25 runs
//! them (`immutable_collections.rs`): exact duplicate checks and lookups,
//! counted iteration order and string identity.
//!
//! Every expected value is OpenJDK 25.0.5's output for the same sources
//! (`javac --release 21`, then `java -cp` calling each method), pasted
//! verbatim. `RandomImm` is generated (`gen_imm.py 1 150`): random
//! `Set.of`/`Map.of`/`Map.ofEntries` over logging keys whose hashes collide
//! (`e<id>`/`h<id>` per call), records, strings and boxes, with lookups.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = r#"package demo;

import java.util.*;
import java.util.function.*;
import java.util.stream.*;

public final class Probe {
    static final StringBuilder log = new StringBuilder();
    /// Logs each call; equal by name, hashed by the name's hash.
    static final class T {
        final String n; T(String n) { this.n = n; }
        @Override public boolean equals(Object o) { log.append('e').append(n); return o instanceof T t && t.n.equals(n); }
        @Override public int hashCode() { log.append('h').append(n); return n.hashCode(); }
        @Override public String toString() { log.append('s').append(n); return n; }
    }
    record Key(int id) { }

    /// The reviewer's case on #98 (`2` before), and `Set12`'s calls.
    public static String setOfDuplicates() {
        String dup;
        try { dup = String.valueOf(Set.of(new Key(1), new Key(1)).size()); }
        catch (IllegalArgumentException e) { dup = "threw:" + e.getMessage(); }
        log.setLength(0);
        try { Set.of(new T("a"), new T("a")); } catch (IllegalArgumentException e) { log.append("|IAE:" + e.getMessage()); }
        log.append("|");
        Set<T> s = Set.of(new T("a"), new T("b"));
        log.append(s.contains(new T("b")));
        String map;
        try { map = String.valueOf(Map.of(new Key(2), "x", new Key(2), "y").size()); }
        catch (IllegalArgumentException e) { map = e.getMessage(); }
        return dup + log + "|" + map;
    }

    /// `SetN`/`MapN` probe deterministically: lookups are exact.
    public static String probes() {
        log.setLength(0);
        Set<T> s = Set.of(new T("a"), new T("b"), new T("c"));
        log.append(s.contains(new T("c"))).append(s.contains(new T("z"))).append(s.hashCode()).append('|');
        Map<Key, String> m = Map.of(new Key(1), "a", new Key(2), "b", new Key(3), "c");
        log.append(m.get(new Key(2))).append(m.containsKey(new Key(9))).append(m.getOrDefault(new Key(9), "d"))
            .append(m.containsValue("c")).append(m.hashCode());
        return log.toString();
    }

    /// `List.of`/`Set.of`/`Map.ofEntries` with their varargs (more than ten
    /// elements were one element, the array), and `toUnmodifiableSet`.
    public static String varargsFactories() {
        List<Integer> list = List.of(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12);
        Set<Integer> set = Set.of(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11);
        Map<String, Integer> map = Map.ofEntries(Map.entry("a", 1), Map.entry("b", 2));
        Set<Key> collected = Stream.of(new Key(1), new Key(1), new Key(2)).collect(Collectors.toUnmodifiableSet());
        return list.size() + "|" + list.get(11) + "|" + set.size() + "|" + set.contains(11) + "|" + map.get("b")
            + "|" + collected.size() + "|" + collected.contains(new Key(2));
    }

    /// One element: the order is fixed.
    public static String singleIteration() {
        return Set.of("x") + "|" + Map.of("k", 1);
    }

    /// Two or more: `SALT32L`/`REVERSE` order, random per JVM run.
    public static String randomIteration() {
        return Set.of("a", "b", "c") + "|" + Map.of("a", 1, "b", 2);
    }

    /// `IdentityHashMap` keeps identity for jar objects (the reviewer's
    /// case; #98 answered `1|b|true`).
    public static String identityKeys() {
        Map<Key, String> m = new IdentityHashMap<>();
        m.put(new Key(1), "a"); m.put(new Key(1), "b");
        return m.size() + "|" + m.get(new Key(1)) + "|" + m.containsKey(new Key(1));
    }

    /// A string key that no stored key equals is absent.
    public static String identityStrings() {
        Map<String, Integer> m = new IdentityHashMap<>();
        m.put("k", 1);
        // `new String("k")` is counted since #125: an equal string's
        // identity is not known here. An unequal key is absent.
        return String.valueOf(m.get("j"));
    }

    /// An equal string key is present: whether it is the same object is not
    /// known here (a literal is interned; a built string is not).
    public static String identityStringPresent() {
        Map<String, Integer> m = new IdentityHashMap<>();
        m.put("k", 1);
        return String.valueOf(m.get("k"));
    }

    /// Keys and values in an IdentityHashMap both use reference identity,
    /// including the Map default compute methods and the overridden mappings.
    public static String identityOperations() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        m.put(b, 2);
        Integer first = m.get(b);
        Integer same = m.get(a);
        String v1 = new String("v"), v2 = new String("v");
        IdentityHashMap<String, String> n = new IdentityHashMap<>();
        n.put("k", v1);
        boolean removedEqual = n.remove("k", v2);
        boolean replacedEqual = n.replace("k", v2, new String("z"));
        boolean removedSame = n.remove("k", v1);
        return first + ":" + same + ":" + m.size() + ":" + removedEqual + ":"
            + replacedEqual + ":" + removedSame + ":" + n.size();
    }

    /// `Map.computeIfAbsent` on an IdentityHashMap finds keys by reference.
    public static String identityComputeIfAbsent() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        Integer added = m.computeIfAbsent(b, k -> 2);
        Integer kept = m.computeIfAbsent(a, k -> 3);
        return added + ":" + kept + ":" + m.size();
    }

    public static String identityCompute() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        Integer added = m.compute(b, (k, v) -> 2);
        Integer replaced = m.compute(a, (k, v) -> v + 2);
        return added + ":" + replaced + ":" + m.size();
    }

    public static String identityComputeIfPresent() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        Integer absent = m.computeIfPresent(b, (k, v) -> 2);
        Integer present = m.computeIfPresent(a, (k, v) -> v + 2);
        return absent + ":" + present + ":" + m.size();
    }

    public static String identityMerge() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        Integer added = m.merge(b, 2, Integer::sum);
        Integer merged = m.merge(a, 2, Integer::sum);
        return added + ":" + merged + ":" + m.size();
    }

    public static String identityPutIfAbsent() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        Integer added = m.putIfAbsent(b, 2);
        Integer kept = m.putIfAbsent(a, 3);
        return added + ":" + kept + ":" + m.size();
    }

    public static String identityGetOrDefault() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put(a, 1);
        return m.getOrDefault(a, 8) + ":" + m.getOrDefault(b, 9) + ":" + m.size();
    }

    public static String identityCallbackMutation() {
        String a = new String("x"), b = new String("x");
        IdentityHashMap<String, Integer> m = new IdentityHashMap<>();
        m.put("z", 1);
        m.put(a, 2);
        Integer n = m.computeIfAbsent(b, k -> { m.remove("z"); return 3; });
        return n + ":" + m.get(a) + ":" + m.get(b) + ":" + m.size();
    }

    public static String random_m0() { return RandomImm.m0(); }
    public static String random_m1() { return RandomImm.m2(); }
    public static String random_m2() { return RandomImm.m3(); }
    public static String random_m3() { return RandomImm.m4(); }
    public static String random_m4() { return RandomImm.m5(); }
    public static String random_m5() { return RandomImm.m6(); }
    public static String random_m6() { return RandomImm.m7(); }
    public static String random_m7() { return RandomImm.m8(); }
    public static String random_m8() { return RandomImm.m9(); }
    public static String random_m9() { return RandomImm.m10(); }
    public static String random_m10() { return RandomImm.m11(); }
    public static String random_m11() { return RandomImm.m12(); }
    public static String random_m12() { return RandomImm.m13(); }
    public static String random_m13() { return RandomImm.m15(); }
    public static String random_m14() { return RandomImm.m16(); }
    public static String random_m15() { return RandomImm.m17(); }

    /// #752: a method reference to a lookup on `Map.of`/`Set.of`/`List.of`
    /// compares with `equals`, as the direct call does.
    public static String referenceGet() {
        Map<Object, Object> one = Map.of(new Key(1), "a");
        Map<Object, Object> two = Map.of(new Key(1), "a", new Key(2), new Key(20));
        Map<Object, Object> lists = Map.ofEntries(Map.entry(List.of(1), "l1"), Map.entry(List.of(2), "l2"));
        Function<Object, Object> g = one::get, h = two::get, l = lists::get, f = two::containsKey;
        Predicate<Object> k = two::containsKey, v = two::containsValue;
        BiFunction<Object, Object, Object> d = two::getOrDefault;
        return g.apply(new Key(1)) + "," + g.apply(new Key(2)) + "," + h.apply(new Key(2)) + "," + l.apply(List.of(1))
            + "," + k.test(new Key(2)) + "," + k.test(new Key(3)) + "," + v.test(new Key(20)) + "," + v.test("z")
            + "," + d.apply(new Key(1), "d") + "," + d.apply(new Key(3), "d") + "," + f.apply(new Key(1))
            + "," + Optional.of((Object) new Key(1)).map(two::get).orElse("none");
    }

    static String has(Predicate<Object> contains) {
        return "" + contains.test(new Key(1)) + contains.test(new Key(3));
    }

    public static String referenceContains() {
        List<Object> list = List.of(new Key(1), new Key(2)), single = List.of(new Key(1));
        List<Object> copy = List.copyOf(new ArrayList<>(list));
        Set<Object> set = Set.of(new Key(1), new Key(2)), one = Set.of(new Key(1));
        return has(list::contains) + "," + has(single::contains) + "," + has(copy::contains) + "," + has(set::contains)
            + "," + has(one::contains) + "," + Stream.of(new Key(2), new Key(3)).filter(set::contains).count();
    }

    static String thrownBy(Runnable call) {
        try { call.run(); return "ok"; } catch (NullPointerException e) { return "NPE"; }
    }

    public static String referenceNulls() {
        Map<Object, Object> map = Map.of(new Key(1), "a"), none = Map.of();
        Set<Object> set = Set.of(new Key(1), new Key(2));
        List<Object> list = List.of(new Key(1));
        Function<Object, Object> get = map::get, empty = none::get;
        Predicate<Object> key = map::containsKey, value = map::containsValue, in = set::contains, listed = list::contains;
        BiFunction<Object, Object, Object> or = map::getOrDefault;
        return thrownBy(() -> get.apply(null)) + thrownBy(() -> empty.apply(null)) + thrownBy(() -> key.test(null))
            + thrownBy(() -> value.test(null)) + thrownBy(() -> or.apply(null, "d")) + thrownBy(() -> in.test(null))
            + thrownBy(() -> listed.test(null)) + "," + empty.apply("x");
    }

    static String att(Supplier<Object> op) {
        try { return String.valueOf(op.get()); }
        catch (NullPointerException e) { return "NPE"; }
        catch (IllegalArgumentException e) { return e.getMessage(); }
    }

    static String mapRefs(Map<Object, Object> m) {
        Function<Object, Object> get = m::get;
        Predicate<Object> key = m::containsKey, value = m::containsValue;
        BiFunction<Object, Object, Object> or = m::getOrDefault;
        return att(() -> get.apply(new Key(1))) + "," + att(() -> get.apply(null)) + "," + att(() -> key.test(new Key(1)))
            + "," + att(() -> key.test(null)) + "," + att(() -> or.apply(new Key(2), "d")) + "," + att(() -> or.apply(null, "d"))
            + "," + att(() -> value.test("a")) + "," + att(() -> value.test(null));
    }

    static String inRefs(Collection<Object> c) {
        Predicate<Object> in = c::contains;
        return att(() -> in.test(new Key(1))) + "," + att(() -> in.test(new Key(5))) + "," + att(() -> in.test(null));
    }

    static String indexRefs(List<Object> list) {
        Function<Object, Integer> first = list::indexOf, last = list::lastIndexOf;
        return att(() -> first.apply(new Key(1))) + "," + att(() -> last.apply(new Key(1))) + ","
            + att(() -> first.apply(new Key(9))) + "," + att(() -> first.apply(null)) + "," + att(() -> last.apply(null));
    }

    static List<Object> elevenKeys() {
        return List.of(new Key(1), new Key(2), new Key(3), new Key(4), new Key(5), new Key(6), new Key(7),
            new Key(8), new Key(9), new Key(10), new Key(11));
    }

    /// References through the synchronized and unmodifiable views.
    public static String referenceViews() {
        Map<Object, Object> map = Map.of(new Key(1), "a");
        return mapRefs(Collections.synchronizedMap(map)) + "|" + mapRefs(Collections.unmodifiableMap(map))
            + "|" + mapRefs(Collections.unmodifiableMap(Collections.synchronizedMap(map)))
            + "|" + inRefs(Collections.synchronizedList(List.of(new Key(1))))
            + "|" + inRefs(Collections.unmodifiableList(List.of(new Key(1))))
            + "|" + inRefs(Collections.unmodifiableList(elevenKeys()));
    }

    /// Direct lookups through an unmodifiable view of a `Map.of`.
    public static String unmodifiableLookups() {
        Map<Object, Object> m = Collections.unmodifiableMap(Map.of(new Key(1), "a"));
        return att(() -> m.get(new Key(1))) + "," + att(() -> m.get(null)) + "," + att(() -> m.containsKey(new Key(1)))
            + "," + att(() -> m.containsKey(null)) + "," + att(() -> m.getOrDefault(new Key(3), "d"))
            + "," + att(() -> m.containsValue("a")) + "," + att(() -> m.containsValue(null));
    }

    /// `indexOf`/`lastIndexOf` references on immutable lists.
    public static String referenceIndexOf() {
        List<Object> list = List.of(new Key(1), new Key(2), new Key(1));
        return indexRefs(list) + "|" + indexRefs(Collections.synchronizedList(list)) + "|"
            + indexRefs(Collections.unmodifiableList(list)) + "|" + indexRefs(elevenKeys()) + "|"
            + indexRefs(Stream.of((Object) new Key(1)).toList()) + "|" + inRefs(Stream.of((Object) new Key(1)).toList());
    }

    /// The varargs `List.of` (eleven elements or an array) rejects `null`,
    /// also when made through a factory reference, which passes the array's
    /// elements on.
    public static String varargsReferences() {
        List<Object> eleven = elevenKeys();
        Function<Object[], List<Object>> lists = List::of;
        Function<Object[], Set<Object>> sets = Set::of;
        BiFunction<Object, Object, Set<Object>> pair = Set::of;
        BiFunction<Object, Object, Map<Object, Object>> one = Map::of;
        List<Object> list = lists.apply(new Object[] {new Key(1), new Key(2), new Key(3)});
        Set<Object> set = sets.apply(new Object[] {new Key(1)});
        return inRefs(eleven) + "|" + att(() -> eleven.contains(null)) + "," + att(() -> eleven.indexOf(null))
            + "|" + inRefs(List.of(new Object[0])) + "|" + list.size() + "," + inRefs(list) + "," + att(() -> list.contains(null))
            + "|" + set.size() + "," + inRefs(set) + "," + att(() -> set.contains(null))
            + "|" + att(() -> pair.apply(new Key(1), new Key(1))) + "|" + inRefs(pair.apply(new Key(1), new Key(2)))
            + "|" + mapRefs(one.apply(new Key(1), "a"));
    }

    /// `copyOf` and collector sets and maps, and the map views, reject `null`
    /// (all but the `entrySet` of the empty map).
    public static String nullLookups() {
        Map<Object, Object> copy = Map.copyOf(new HashMap<>(Map.of("k", "v")));
        Set<Object> one = Set.copyOf(new ArrayList<>(List.of("a"))), three = Set.copyOf(new ArrayList<>(List.of("a", "b", "c")));
        Set<Object> none = Set.copyOf(new ArrayList<>());
        Map<Object, Object> empty = Map.copyOf(new HashMap<>());
        Set<Object> collected = Stream.of((Object) "a", "b").collect(Collectors.toUnmodifiableSet());
        Map<Object, Object> mapped = Stream.of((Object) "a").collect(Collectors.toUnmodifiableMap(x -> x, x -> x));
        Map<Object, Object> single = Map.of("a", 1);
        Predicate<Object> in = three::contains;
        Function<Object, Object> get = copy::get;
        return att(() -> copy.containsKey(null)) + att(() -> copy.get(null)) + att(() -> copy.containsValue(null))
            + att(() -> copy.getOrDefault(null, "d")) + att(() -> copy.get("k")) + att(() -> one.contains(null))
            + att(() -> three.contains(null)) + att(() -> three.contains("b")) + att(() -> none.contains(null))
            + att(() -> empty.get(null)) + att(() -> empty.containsKey(null)) + att(() -> collected.contains(null))
            + att(() -> mapped.get(null)) + att(() -> in.test(null)) + att(() -> in.test("a")) + att(() -> get.apply(null))
            + att(() -> get.apply("k")) + att(() -> Collections.unmodifiableMap(copy).containsKey(null))
            + att(() -> single.keySet().contains(null)) + att(() -> single.values().contains(null))
            + att(() -> single.entrySet().contains(null)) + att(() -> copy.keySet().contains(null))
            + att(() -> copy.values().contains(null)) + att(() -> copy.entrySet().contains(null))
            + att(() -> Map.of().entrySet().contains(null))
            + att(() -> Collections.unmodifiableMap(copy).entrySet().contains(null));
    }

    /// `containsAll(null)` is a `NullPointerException`, not a failure to run.
    public static String containsAllNull() {
        Predicate<Collection<?>> all = Set.of(new Key(1))::containsAll;
        return att(() -> new ArrayList<>().containsAll(null)) + att(() -> new HashSet<>().containsAll(null))
            + att(() -> Set.of(new Key(1)).containsAll(null)) + att(() -> List.of(new Key(1)).containsAll(null))
            + att(() -> all.test(List.of(new Key(1)))) + att(() -> all.test(null));
    }

    /// The `equals`/`hashCode` calls are the direct call's.
    public static String referenceCalls() {
        Map<Object, Object> map = Map.of(new T("a"), 1, new T("b"), 2);
        Set<Object> set = Set.of(new T("c"), new T("d"));
        List<Object> list = List.of(new T("e"), new T("f"));
        Function<Object, Object> get = map::get;
        Predicate<Object> in = set::contains, listed = list::contains;
        log.setLength(0);
        String out = "" + get.apply(new T("b"));
        log.append('|');
        out += in.test(new T("d"));
        log.append('|');
        out += listed.test(new T("f"));
        return out + "|" + log;
    }

    static String tried(Supplier<Object> op) {
        try { return String.valueOf(op.get()); }
        catch (NullPointerException e) { return "NPE"; }
        catch (UnsupportedOperationException e) { return "UOE"; }
        catch (IndexOutOfBoundsException e) { return e.getMessage(); }
    }

    /// A `null` varargs array, directly and through a factory reference.
    public static String nullVarargs() {
        Function<Object[], List<Object>> lists = List::of;
        Function<Object[], Set<Object>> sets = Set::of;
        Function<Map.Entry<Object, Object>[], Map<Object, Object>> entries = Map::ofEntries;
        Object[] none = null;
        List<Object[]> streamed = new ArrayList<>();
        streamed.add(null);
        return att(() -> List.of((Object[]) null)) + att(() -> Set.of((Object[]) null))
            + att(() -> Map.ofEntries((Map.Entry<Object, Object>[]) null)) + att(() -> List.of(none)) + att(() -> Set.of(none))
            + att(() -> lists.apply(null)) + att(() -> sets.apply(null)) + att(() -> entries.apply(null))
            + att(() -> streamed.stream().map(List::of).toList());
    }

    static String viewRefs(Map<Object, Object> m) {
        BiPredicate<Collection<Object>, Object> unbound = Collection::contains;
        Predicate<Collection<?>> keys = m.keySet()::containsAll, values = m.values()::containsAll;
        return inRefs(m.keySet()) + "," + tried(() -> unbound.test(m.values(), "v")) + ","
            + tried(() -> unbound.test(m.values(), null)) + "," + valueRefs(m.values()) + "," + entryRefs((Collection) m.entrySet()) + ","
            + tried(() -> keys.test(List.of(new Key(1)))) + "," + tried(() -> keys.test(Arrays.asList(new Key(1), null))) + ","
            + tried(() -> keys.test(Arrays.asList(new Key(5), null))) + "," + tried(() -> values.test(List.of("v")));
    }

    static String valueRefs(Collection<Object> c) {
        Predicate<Object> in = c::contains;
        return tried(() -> in.test("v")) + "," + tried(() -> in.test("w")) + "," + tried(() -> in.test(null));
    }

    static String entryRefs(Collection<Object> c) {
        Predicate<Object> in = c::contains;
        return tried(() -> in.test(Map.entry(new Key(1), "v"))) + "," + tried(() -> in.test(Map.entry(new Key(1), "w")))
            + "," + tried(() -> in.test(null));
    }

    /// References through the map views of an immutable map compare with `equals`.
    public static String mapViewReferences() {
        Map<Object, Object> one = Map.of(new Key(1), "v");
        return viewRefs(one) + "|" + viewRefs(Collections.unmodifiableMap(one)) + "|" + viewRefs(Collections.synchronizedMap(one))
            + "|" + viewRefs(Collections.unmodifiableMap(Collections.synchronizedMap(one)))
            + "|" + viewRefs(Map.of()) + "|" + viewRefs(Stream.of("v").collect(Collectors.toUnmodifiableMap(x -> new Key(1), x -> x)));
    }

    /// `containsAll` on the views of an immutable map and on a `copyOf` set
    /// compares with `equals` and stops at the first absent element.
    public static String viewContainsAll() {
        Map<Object, Object> one = Map.of(new Key(1), new Key(2));
        Set<Object> copy = Set.copyOf(List.of(1, 2)), words = Set.copyOf(List.of("a", "b", "c"));
        Map<Object, Object> map = Map.copyOf(Map.of(1, 2));
        return tried(() -> one.keySet().containsAll(List.of(new Key(1)))) + tried(() -> one.values().containsAll(List.of(new Key(2))))
            + tried(() -> one.keySet().containsAll(List.of(new Key(1), new Key(9)))) + tried(() -> one.keySet().containsAll(Set.of(new Key(1))))
            + tried(() -> one.entrySet().containsAll(List.of()))
            + tried(() -> copy.containsAll(Arrays.asList(3, null))) + tried(() -> copy.containsAll(Arrays.asList(1, null)))
            + tried(() -> copy.containsAll(Arrays.asList(null, 3))) + tried(() -> words.containsAll(Arrays.asList("a", "z", null)))
            + tried(() -> Collections.unmodifiableSet(copy).containsAll(Arrays.asList(3, null)))
            + tried(() -> map.keySet().containsAll(Arrays.asList(3, null))) + tried(() -> map.keySet().containsAll(Arrays.asList(1, null)))
            + tried(() -> map.values().containsAll(Arrays.asList(1, null))) + tried(() -> map.values().containsAll(Arrays.asList(2, null)));
    }

    static String searches(List<Object> l) {
        Predicate<Object> in = l::contains;
        Function<Object, Integer> first = l::indexOf, last = l::lastIndexOf;
        Predicate<Collection<?>> all = l::containsAll;
        return tried(() -> l.contains(new Key(1))) + "," + tried(() -> l.indexOf(new Key(1))) + "," + tried(() -> l.lastIndexOf(new Key(1)))
            + "," + tried(() -> l.contains(null)) + "," + tried(() -> l.indexOf(null)) + "," + tried(() -> l.lastIndexOf(null))
            + "," + tried(() -> in.test(new Key(1))) + "," + tried(() -> in.test(new Key(9))) + "," + tried(() -> in.test(null))
            + "," + tried(() -> first.apply(new Key(1))) + "," + tried(() -> last.apply(new Key(1))) + "," + tried(() -> first.apply(null))
            + "," + tried(() -> l.containsAll(Arrays.asList(new Key(1), null))) + "," + tried(() -> l.containsAll(Arrays.asList(new Key(99), null)))
            + "," + tried(() -> all.test(List.of(new Key(2))));
    }

    static List<Object> three() { return List.of(new Key(1), new Key(2), new Key(1)); }

    /// Reversed views search as their list does, `null` included.
    public static String reversedLists() {
        return searches(three().reversed()) + "|" + searches(List.of((Object) new Key(1), new Key(2)).reversed())
            + "|" + searches(List.of((Object) new Key(1)).reversed()) + "|" + searches(List.of().reversed())
            + "|" + searches(elevenKeys().reversed()) + "|" + searches(List.of(new Object[] {new Key(1), new Key(2)}).reversed())
            + "|" + searches(List.copyOf(new ArrayList<>(three())).reversed())
            + "|" + searches(Stream.of((Object) new Key(1), new Key(2)).toList().reversed())
            + "|" + searches(Collections.unmodifiableList(three().reversed())) + "|" + searches(Collections.synchronizedList(three().reversed()))
            + "|" + searches(Collections.synchronizedList(three()).reversed()) + "|" + searches(three().reversed().reversed());
    }

    /// Method references to the searches of lists the program can change.
    public static String listReferences() {
        return searches(new ArrayList<>(three())) + "|" + searches(new LinkedList<>(three()))
            + "|" + searches(new ArrayList<>(three()).reversed()) + "|" + searches(new LinkedList<>(three()).reversed())
            + "|" + searches(Arrays.asList(new Key(1), new Key(2))) + "|" + searches(Collections.unmodifiableList(new ArrayList<>(three())));
    }

    static String logged(Supplier<Object> op) {
        log.setLength(0);
        String answer = tried(op);
        return answer + "/" + log;
    }

    static String order(List<Object> l) {
        return logged(() -> l.contains(new T("b"))) + " " + logged(() -> l.indexOf(new T("b"))) + " " + logged(() -> l.lastIndexOf(new T("b")))
            + " " + logged(() -> l.contains(l.get(0))) + " " + logged(() -> l.indexOf(l.get(l.size() - 1)))
            + " " + logged(() -> l.lastIndexOf(l.get(0))) + " " + logged(() -> l.contains(null))
            + " " + logged(() -> l.containsAll(List.of(new T("b"), new T("c"))));
    }

    static List<Object> letters() { return List.of(new T("a"), new T("b"), new T("c"), new T("d")); }

    /// The `equals` calls of a reversed view and its sub-lists, in order.
    public static String reversedCalls() {
        List<Object> list = Stream.of((Object) new T("a"), new T("b"), new T("c"), new T("d")).toList();
        return order(letters().reversed()) + "|" + order(new ArrayList<>(letters()).reversed())
            + "|" + order(new LinkedList<>(letters()).reversed()) + "|" + order(list.reversed()) + "|" + order(list)
            + "|" + order(list.subList(1, 3)) + "|" + order(list.reversed().subList(1, 3))
            + "|" + order(letters().reversed().subList(1, 3)) + "|" + order(letters().reversed().subList(0, 3).subList(1, 3))
            + "|" + order(new ArrayList<>(letters()).reversed().subList(1, 3))
            + "|" + order(Collections.unmodifiableList(letters().reversed()).subList(1, 3))
            + "|" + order(List.of((Object) new T("a"), new T("b")).reversed())
            + "|" + logged(() -> letters().reversed().equals(new ArrayList<>(List.of(new T("d"), new T("c"), new T("b"), new T("a")))));
    }

    /// A reversed view's `subList`, and `Stream.toList()`'s, as objects.
    public static String reversedSubLists() {
        List<Object> list = three(), sub = list.reversed().subList(0, 2);
        List<Object> streamed = Stream.of((Object) 1, 2, 3).toList().subList(0, 2);
        return (sub instanceof List) + "," + ((Object) sub instanceof RandomAccess) + "," + sub.getClass().getName() + ","
            + sub.reversed().getClass().getName() + "," + sub + "," + sub.size() + "," + sub.equals(List.of(new Key(1), new Key(2)))
            + "," + tried(() -> sub.add(1)) + "," + tried(() -> sub.remove(new Key(1))) + "," + tried(() -> list.reversed().remove(new Key(1)))
            + "," + tried(() -> list.reversed().subList(0, 4)) + "," + tried(() -> list.reversed().subList(2, 1))
            + "," + tried(() -> streamed.add(4)) + "," + streamed.contains(null) + "," + streamed + "," + list;
    }

    enum Shade { RED }

    /// `containsValue` of a literal or cached box that is the stored value,
    /// directly and through an unmodifiable view.
    public static String identityValues() {
        IdentityHashMap<Object, Object> m = new IdentityHashMap<>();
        m.put("k", "v");
        m.put(Shade.RED, 1);
        m.put("two", 2);
        Map<Object, Object> view = Collections.unmodifiableMap(m);
        IdentityHashMap<Object, Object> made = new IdentityHashMap<>();
        made.put("k", new Integer(1));
        return m.containsValue("v") + "," + view.containsValue("v") + "," + m.containsValue(1) + "," + view.containsValue(2)
            + "," + view.containsValue(3) + "," + made.containsValue(1);
    }

    record Id(int n) { }

    static String thrown(java.util.function.Supplier<Object> call) {
        try { return String.valueOf(call.get()); } catch (RuntimeException e) { return e.getClass().getSimpleName(); }
    }

    static String has(Collection<?> in, Object hit, Object miss) {
        Predicate<Object> ref = in::contains;
        return in.contains(hit) + "" + in.contains(miss) + ref.test(hit) + ref.test(miss);
    }

    static <T extends Map<Object, Object>> T with(T map, Object key, Object value) {
        map.put(key, value);
        return map;
    }

    /// `contains`/`containsAll` as method references on a `HashSet` and on
    /// the views of maps that can change run the direct call's lookup.
    public static String mutableViewReferences() {
        Id one = new Id(1), two = new Id(2);
        String out = has(new HashSet<>(List.of(new Id(1))), one, two);
        out += "," + has(with(new HashMap<>(), new Id(1), 1).keySet(), one, two);
        out += "," + has(with(new HashMap<>(), new Id(1), 1).entrySet(), Map.entry(one, 1), Map.entry(two, 1));
        out += "," + has(Collections.singletonMap(new Id(1), 1).keySet(), one, two);
        out += "," + has(Collections.singletonMap(new Id(1), 1).entrySet(), Map.entry(one, 1), Map.entry(two, 1));
        out += "," + has(Collections.unmodifiableMap(with(new LinkedHashMap<>(), new Id(1), 1)).keySet(), one, two);
        out += "," + has(Collections.unmodifiableMap(with(new LinkedHashMap<>(), new Id(1), 1)).entrySet(),
            Map.entry(one, 1), Map.entry(two, 1));
        Map<Object, Object> m = with(new HashMap<>(), new Id(1), 1);
        out += "," + m.keySet().containsAll(List.of(new Id(1))) + m.keySet().containsAll(List.of(new Id(2)));
        out += m.entrySet().containsAll(List.of(Map.entry(new Id(1), 1))) + "" + m.entrySet().containsAll(List.of(Map.entry(new Id(1), 2)));
        Predicate<Object> sorted = with(new TreeMap<>(), "a", 1).keySet()::contains;
        return out + "," + thrown(() -> sorted.test(null)) + sorted.test("a") + sorted.test("b");
    }

    /// A sorted map's `keySet` finds by its order, not by `equals`.
    public static String sortedKeyViews() {
        Map<Object, Object> byCase = with(new TreeMap<Object, Object>((Comparator<Object>) (Comparator<?>) String.CASE_INSENSITIVE_ORDER), "a", 1);
        Object id = new UUID(1, 2), wait = java.time.Duration.ofSeconds(1);
        return has(with(new TreeMap<>(), id, 1).keySet(), new UUID(1, 2), new UUID(1, 3))
            + "," + has(with(new TreeMap<>(), wait, 1).keySet(), java.time.Duration.ofSeconds(1), java.time.Duration.ofSeconds(2))
            + "," + has(byCase.keySet(), "A", "b")
            + byCase.keySet().containsAll(List.of("A")) + byCase.keySet().containsAll(List.of("b"))
            + "," + has(with(new TreeMap<>(), "a", id).values(), new UUID(1, 2), new UUID(1, 3));
    }

    /// Lists of values that differ by name: a miss is `false`.
    public static String distinctMembers() throws Exception {
        return has(new ArrayList<Object>(List.of(java.net.URI.create("a:b"))), java.net.URI.create("a:b"), java.net.URI.create("a:c"))
            + "," + has(new ArrayList<Object>(List.of(String.class.getMethod("length"))),
                String.class.getMethod("length"), String.class.getMethod("isEmpty"))
            + "," + has(new ArrayList<Object>(List.of(Integer.class.getField("MAX_VALUE"))),
                Integer.class.getField("MAX_VALUE"), Integer.class.getField("MIN_VALUE"))
            + "," + has(new ArrayList<Object>(List.of(String.class.getConstructor())),
                String.class.getConstructor(), String.class.getConstructor(String.class))
            + "," + has(new ArrayList<Object>(List.of(new HashMap<>(Map.of("a", 1)))),
                new HashMap<>(Map.of("a", 1)), new HashMap<>(Map.of("a", 2)));
    }

    /// The views of the immutable maps (and `Set.copyOf`) compare list,
    /// `Optional` and `UUID` keys, and a `SimpleEntry`, with `equals`.
    public static String immutableViewKeys() {
        Object list = List.of(new Id(1)), opt = Optional.of(new Id(1)), id = new UUID(1, 2);
        Object[] stored = {list, opt, id};
        Object[] equal = {List.of(new Id(1)), Optional.of(new Id(1)), new UUID(1, 2)};
        Object[] other = {List.of(new Id(2)), Optional.of(new Id(2)), new UUID(1, 3)};
        String out = "";
        for (int i = 0; i < 3; i++) {
            Set<Object> keys = Map.of(stored[i], 1).keySet();
            out += has(keys, equal[i], other[i]) + keys.containsAll(List.of(equal[i])) + keys.containsAll(List.of(other[i])) + ",";
        }
        Set<Object> copy = Set.copyOf(List.of(id));
        out += has(copy, new UUID(1, 2), new UUID(1, 3)) + copy.containsAll(List.of(new UUID(1, 2))) + ",";
        out += has(Map.of("a", "b").entrySet(), new AbstractMap.SimpleEntry<>("a", "b"), new AbstractMap.SimpleEntry<>("a", "c")) + ",";
        return out + has(Map.copyOf(Map.of("a", "b")).entrySet(), new AbstractMap.SimpleEntry<>("a", "b"),
            new AbstractMap.SimpleEntry<>("b", "b"));
    }

    /// `Collections.nCopies` searches with the needle's `equals`.
    public static String copiesSearches() {
        List<Object> copies = Collections.nCopies(3, new Id(1)), none = Collections.nCopies(0, new Id(1));
        Function<Object, Object> first = copies::indexOf, last = copies::lastIndexOf;
        return has(copies, new Id(1), new Id(2)) + "," + copies.indexOf(new Id(1)) + first.apply(new Id(1))
            + "," + copies.lastIndexOf(new Id(1)) + last.apply(new Id(1)) + "," + copies.indexOf(new Id(2))
            + "," + copies.containsAll(List.of(new Id(1), new Id(1))) + copies.containsAll(List.of(new Id(2)))
            + "," + none.contains(new Id(1)) + none.indexOf(new Id(1))
            + "," + Collections.<Object>nCopies(2000, new Id(1)).lastIndexOf(new Id(1));
    }

    static List<Object> six() {
        return new ArrayList<>(List.of(1, 2, 3, 4, 5, 6));
    }

    /// A `subList` of a reversed view reads the list as it is now.
    public static String reversedSubListReads() {
        List<Object> b = six(), s = b.reversed().subList(1, 3), all = b.reversed().subList(0, 6).subList(1, 5);
        Predicate<Object> ref = s::contains;
        String out = s + "" + all;
        b.set(3, 40);
        b.set(2, 30);
        out += s + "" + all + s.contains(40) + ref.test(40) + s.contains(4) + s.indexOf(40) + s.lastIndexOf(5)
            + s.containsAll(List.of(40, 5)) + s.equals(List.of(5, 40)) + Objects.equals(List.of(5, 40), s)
            + (s.hashCode() == List.of(5, 40).hashCode()) + s.reversed() + s.stream().map(String::valueOf).collect(Collectors.joining())
            + new ArrayList<>(s);
        List<Object> rv = b.reversed();
        var it = b.iterator();
        rv.add("k");
        out += "," + thrown(it::next) + thrown(s::size) + thrown(() -> ref.test(40)) + thrown(all::toString) + b;
        List<Object> c = six(), head = c.subList(0, 2);
        c.reversed().addFirst("z");
        return out + thrown(head::size) + c;
    }

    /// One write through a `subList` of a reversed view.
    static String reversedWrite(int op) {
        List<Object> b = op == 9 ? new LinkedList<>(six()) : six(), s = b.reversed().subList(1, 5);
        switch (op) {
            case 0 -> s.add("k");
            case 1 -> s.addFirst("k");
            case 2 -> s.addLast("k");
            case 3 -> s.clear();
            case 4 -> s.removeFirst();
            case 5 -> s.removeLast();
            case 6 -> s.removeIf(o -> (Integer) o % 2 == 0);
            case 7 -> s.sort(null);
            case 8 -> s.subList(0, 2).add("k");
            case 9 -> s.add("k");
            case 10 -> s.add(1, "k");
            case 11 -> s.set(0, "k");
            case 12 -> s.remove(0);
            case 13 -> { var i = s.iterator(); i.next(); i.remove(); }
            case 14 -> s.replaceAll(o -> "k");
            case 15 -> Collections.swap(s, 0, 1);
            case 16 -> Collections.sort((List<Integer>) (List<?>) s);
            case 17 -> Collections.reverse(s);
            case 18 -> s.addAll(List.of("k", "l"));
            case 19 -> s.remove((Object) 3);
            default -> throw new AssertionError();
        }
        return s + "" + b;
    }
    public static String reversedWrite0() { return reversedWrite(0); }
    public static String reversedWrite1() { return reversedWrite(1); }
    public static String reversedWrite2() { return reversedWrite(2); }
    public static String reversedWrite3() { return reversedWrite(3); }
    public static String reversedWrite4() { return reversedWrite(4); }
    public static String reversedWrite5() { return reversedWrite(5); }
    public static String reversedWrite6() { return reversedWrite(6); }
    public static String reversedWrite7() { return reversedWrite(7); }
    public static String reversedWrite8() { return reversedWrite(8); }
    public static String reversedWrite9() { return reversedWrite(9); }
    public static String reversedWrite10() { return reversedWrite(10); }
    public static String reversedWrite11() { return reversedWrite(11); }
    public static String reversedWrite12() { return reversedWrite(12); }
    public static String reversedWrite13() { return reversedWrite(13); }
    public static String reversedWrite14() { return reversedWrite(14); }
    public static String reversedWrite15() { return reversedWrite(15); }
    public static String reversedWrite16() { return reversedWrite(16); }
    public static String reversedWrite17() { return reversedWrite(17); }
    public static String reversedWrite18() { return reversedWrite(18); }
    public static String reversedWrite19() { return reversedWrite(19); }
}
"#;

const RANDOM_IMM: &str = r#"package demo;

import java.util.*;

/// Seeded random `Set.of`/`Map.of` programs (`gen_imm.py 1 150`, the first 16 with no counted call).
final class RandomImm {
    static final StringBuilder log = new StringBuilder();
    /** Logs every equals/hashCode; equal by id, hash id % 4 (collisions). */
    static final class T {
        final int id; T(int id) { this.id = id; }
        @Override public boolean equals(Object o) { log.append('e').append(id); return o instanceof T t && t.id == id; }
        @Override public int hashCode() { log.append('h').append(id); return id % 4; }
        @Override public String toString() { return "T" + id; }
    }
    record K(int id) { }
    static String run(java.util.function.Supplier<Object> op) {
        try { return String.valueOf(op.get()); }
        catch (RuntimeException e) { return "!" + e.getClass().getSimpleName() + (e.getMessage() == null ? "" : ":" + e.getMessage()); }
    }

    static Object a0;
    public static String m0() {
        log.setLength(0);
        String made = run(() -> { a0 = Set.of(new Object[] {new T(4), new T(7)}); return ((Set<Object>) a0).size(); });
        log.append(made).append('|');
        if (a0 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a0).contains(new K(1)))).append(';');
        log.append(run(() -> ((Set<Object>) a0).containsAll(List.of(new K(3), Integer.valueOf(0))))).append(';');
        log.append(run(() -> ((Set<Object>) a0).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a0).contains(new T(0)))).append(';');
        log.append(run(() -> ((Set<Object>) a0).equals(Set.of(new K(1))))).append(';');
        log.append(run(() -> ((Set<Object>) a0).hashCode())).append(';');
        if (((Set<Object>) a0).size() <= 1) log.append(String.valueOf(((Set<Object>) a0).isEmpty() ? "[]" : (a0 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a0).iterator().next())));
        return log.toString();
    }
    static Object a2;
    public static String m2() {
        log.setLength(0);
        String made = run(() -> { a2 = Map.ofEntries(); return ((Map<Object, Integer>) a2).size(); });
        log.append(made).append('|');
        if (a2 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a2).containsKey(Integer.valueOf(3)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a2).get(new T(8)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a2).containsKey(new T(8)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a2).getOrDefault(new K(2), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a2).hashCode())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a2).containsKey(null))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a2).containsKey(null))).append(';');
        if (((Map<Object, Integer>) a2).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a2).isEmpty() ? "[]" : (a2 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a2).iterator().next())));
        return log.toString();
    }
    static Object a3;
    public static String m3() {
        log.setLength(0);
        String made = run(() -> { a3 = Map.of(new T(7), 0, new T(8), 1, new T(8), 2, new K(3), 3, new T(6), 4, new T(0), 5, "s2", 6, new K(0), 7, new T(2), 8); return ((Map<Object, Integer>) a3).size(); });
        log.append(made).append('|');
        if (a3 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a3).get(new T(8)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a3).containsValue(0))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a3).getOrDefault(new T(4), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a3).getOrDefault(new T(2), -1))).append(';');
        if (((Map<Object, Integer>) a3).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a3).isEmpty() ? "[]" : (a3 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a3).iterator().next())));
        return log.toString();
    }
    static Object a4;
    public static String m4() {
        log.setLength(0);
        String made = run(() -> { a4 = Map.ofEntries(Map.entry(new T(8), 0)); return ((Map<Object, Integer>) a4).size(); });
        log.append(made).append('|');
        if (a4 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a4).getOrDefault(new T(7), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a4).get(new K(3)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a4).containsValue(2))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a4).getOrDefault(new T(4), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a4).containsValue(4))).append(';');
        if (((Map<Object, Integer>) a4).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a4).isEmpty() ? "[]" : (a4 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a4).iterator().next())));
        return log.toString();
    }
    static Object a5;
    public static String m5() {
        log.setLength(0);
        String made = run(() -> { a5 = Map.of(); return ((Map<Object, Integer>) a5).size(); });
        log.append(made).append('|');
        if (a5 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a5).hashCode())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a5).containsKey(null))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a5).hashCode())).append(';');
        if (((Map<Object, Integer>) a5).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a5).isEmpty() ? "[]" : (a5 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a5).iterator().next())));
        return log.toString();
    }
    static Object a6;
    public static String m6() {
        log.setLength(0);
        String made = run(() -> { a6 = Map.of(); return ((Map<Object, Integer>) a6).size(); });
        log.append(made).append('|');
        if (a6 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a6).getOrDefault(new K(0), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a6).getOrDefault(new T(3), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a6).getOrDefault(new T(1), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a6).getOrDefault(new T(6), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a6).containsKey(null))).append(';');
        if (((Map<Object, Integer>) a6).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a6).isEmpty() ? "[]" : (a6 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a6).iterator().next())));
        return log.toString();
    }
    static Object a7;
    public static String m7() {
        log.setLength(0);
        String made = run(() -> { a7 = Set.of(); return ((Set<Object>) a7).size(); });
        log.append(made).append('|');
        if (a7 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a7).equals(new HashSet<>((Set<Object>) a7)))).append(';');
        log.append(run(() -> ((Set<Object>) a7).equals(Set.of(new T(5))))).append(';');
        log.append(run(() -> ((Set<Object>) a7).containsAll(List.of(new K(1), new K(0))))).append(';');
        log.append(run(() -> ((Set<Object>) a7).contains(new K(2)))).append(';');
        log.append(run(() -> ((Set<Object>) a7).contains(new T(6)))).append(';');
        log.append(run(() -> ((Set<Object>) a7).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a7).contains(null))).append(';');
        if (((Set<Object>) a7).size() <= 1) log.append(String.valueOf(((Set<Object>) a7).isEmpty() ? "[]" : (a7 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a7).iterator().next())));
        return log.toString();
    }
    static Object a8;
    public static String m8() {
        log.setLength(0);
        String made = run(() -> { a8 = Set.of(new Object[] {new T(8), new K(1), new T(0), new T(2), new T(2)}); return ((Set<Object>) a8).size(); });
        log.append(made).append('|');
        if (a8 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a8).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a8).contains(new T(5)))).append(';');
        log.append(run(() -> ((Set<Object>) a8).contains(null))).append(';');
        log.append(run(() -> ((Set<Object>) a8).contains(new T(5)))).append(';');
        if (((Set<Object>) a8).size() <= 1) log.append(String.valueOf(((Set<Object>) a8).isEmpty() ? "[]" : (a8 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a8).iterator().next())));
        return log.toString();
    }
    static Object a9;
    public static String m9() {
        log.setLength(0);
        String made = run(() -> { a9 = Set.of(new Object[] {new T(2), new T(1), Integer.valueOf(3), new T(8), new T(1)}); return ((Set<Object>) a9).size(); });
        log.append(made).append('|');
        if (a9 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a9).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a9).equals(Set.of(new T(0))))).append(';');
        log.append(run(() -> ((Set<Object>) a9).contains(null))).append(';');
        log.append(run(() -> ((Set<Object>) a9).contains(new T(3)))).append(';');
        log.append(run(() -> ((Set<Object>) a9).contains(new T(7)))).append(';');
        if (((Set<Object>) a9).size() <= 1) log.append(String.valueOf(((Set<Object>) a9).isEmpty() ? "[]" : (a9 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a9).iterator().next())));
        return log.toString();
    }
    static Object a10;
    public static String m10() {
        log.setLength(0);
        String made = run(() -> { a10 = Map.of(new K(2), 0); return ((Map<Object, Integer>) a10).size(); });
        log.append(made).append('|');
        if (a10 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a10).size())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a10).get(new T(0)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a10).containsValue(3))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a10).get(new T(6)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a10).getOrDefault(new T(7), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a10).containsValue(5))).append(';');
        if (((Map<Object, Integer>) a10).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a10).isEmpty() ? "[]" : (a10 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a10).iterator().next())));
        return log.toString();
    }
    static Object a11;
    public static String m11() {
        log.setLength(0);
        String made = run(() -> { a11 = Map.of("s1", 0, new T(3), 1, new T(5), 2, new T(4), 3); return ((Map<Object, Integer>) a11).size(); });
        log.append(made).append('|');
        if (a11 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a11).containsValue(1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a11).containsKey(new T(0)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a11).getOrDefault(new T(4), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a11).hashCode())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a11).containsKey(Integer.valueOf(0)))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a11).get(new T(3)))).append(';');
        if (((Map<Object, Integer>) a11).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a11).isEmpty() ? "[]" : (a11 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a11).iterator().next())));
        return log.toString();
    }
    static Object a12;
    public static String m12() {
        log.setLength(0);
        String made = run(() -> { a12 = Set.of(new T(1), new T(0), new T(5)); return ((Set<Object>) a12).size(); });
        log.append(made).append('|');
        if (a12 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a12).equals(Set.of(new T(8))))).append(';');
        log.append(run(() -> ((Set<Object>) a12).contains(null))).append(';');
        log.append(run(() -> ((Set<Object>) a12).contains(null))).append(';');
        log.append(run(() -> ((Set<Object>) a12).contains(Integer.valueOf(2)))).append(';');
        if (((Set<Object>) a12).size() <= 1) log.append(String.valueOf(((Set<Object>) a12).isEmpty() ? "[]" : (a12 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a12).iterator().next())));
        return log.toString();
    }
    static Object a13;
    public static String m13() {
        log.setLength(0);
        String made = run(() -> { a13 = Set.of(new Object[] {new T(5), Integer.valueOf(1), new T(4), new K(1), new T(3), new T(1), new K(3), "s2", "s3"}); return ((Set<Object>) a13).size(); });
        log.append(made).append('|');
        if (a13 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a13).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a13).contains(new K(0)))).append(';');
        log.append(run(() -> ((Set<Object>) a13).contains(new T(2)))).append(';');
        log.append(run(() -> ((Set<Object>) a13).contains(new T(4)))).append(';');
        log.append(run(() -> ((Set<Object>) a13).contains(Integer.valueOf(0)))).append(';');
        log.append(run(() -> ((Set<Object>) a13).containsAll(List.of(new T(8), new T(8))))).append(';');
        if (((Set<Object>) a13).size() <= 1) log.append(String.valueOf(((Set<Object>) a13).isEmpty() ? "[]" : (a13 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a13).iterator().next())));
        return log.toString();
    }
    static Object a15;
    public static String m15() {
        log.setLength(0);
        String made = run(() -> { a15 = Map.ofEntries(Map.entry(new T(8), 0), Map.entry(new T(8), 1), Map.entry(new T(4), 2), Map.entry(new T(4), 3)); return ((Map<Object, Integer>) a15).size(); });
        log.append(made).append('|');
        if (a15 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a15).containsKey(null))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a15).containsValue(3))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a15).containsKey(new T(5)))).append(';');
        if (((Map<Object, Integer>) a15).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a15).isEmpty() ? "[]" : (a15 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a15).iterator().next())));
        return log.toString();
    }
    static Object a16;
    public static String m16() {
        log.setLength(0);
        String made = run(() -> { a16 = Set.of(new T(6), Integer.valueOf(3), new T(4), new T(3), new K(0), new T(8), new K(0)); return ((Set<Object>) a16).size(); });
        log.append(made).append('|');
        if (a16 == null) return log.toString();
        log.append(run(() -> ((Set<Object>) a16).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a16).hashCode())).append(';');
        log.append(run(() -> ((Set<Object>) a16).equals(Set.of(Integer.valueOf(2))))).append(';');
        log.append(run(() -> ((Set<Object>) a16).contains(null))).append(';');
        log.append(run(() -> ((Set<Object>) a16).contains(null))).append(';');
        log.append(run(() -> ((Set<Object>) a16).equals(Set.of(new T(0))))).append(';');
        log.append(run(() -> ((Set<Object>) a16).hashCode())).append(';');
        if (((Set<Object>) a16).size() <= 1) log.append(String.valueOf(((Set<Object>) a16).isEmpty() ? "[]" : (a16 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a16).iterator().next())));
        return log.toString();
    }
    static Object a17;
    public static String m17() {
        log.setLength(0);
        String made = run(() -> { a17 = Map.ofEntries(Map.entry(new T(8), 0), Map.entry(new T(0), 1), Map.entry(new T(7), 2)); return ((Map<Object, Integer>) a17).size(); });
        log.append(made).append('|');
        if (a17 == null) return log.toString();
        log.append(run(() -> ((Map<Object, Integer>) a17).getOrDefault(new T(8), -1))).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a17).size())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a17).hashCode())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a17).hashCode())).append(';');
        log.append(run(() -> ((Map<Object, Integer>) a17).hashCode())).append(';');
        if (((Map<Object, Integer>) a17).size() <= 1) log.append(String.valueOf(((Map<Object, Integer>) a17).isEmpty() ? "[]" : (a17 instanceof Map<?, ?> mm ? mm.keySet().iterator().next() : ((Set<?>) a17).iterator().next())));
        return log.toString();
    }
}
"#;

fn fixture(test: &str) -> Fixture {
    Fixture::build(
        test,
        &[
            ("demo/Probe.java", PROBE),
            ("demo/RandomImm.java", RANDOM_IMM),
        ],
    )
}

/// Runs each `(method, JDK 25 answer)` and checks that nothing was counted.
fn assert_exact(test: &str, cases: &[(&str, &str)]) {
    let fixture = fixture(test);
    for (method, expected) in cases {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let text = fixture.text_on(&mut host, method);
        assert_eq!(&text, expected, "{method}");
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

/// The reviewer's case on #98: `Set.of` of equal records throws
/// "duplicate element" (`Set12` calls `e0.equals(e1)`), as does `Map.of`
/// with "duplicate key". `SetN`/`MapN` lookups probe as the JDK does
/// (`hashCode`, then `equals` slot by slot), the varargs factories keep
/// their elements, `toUnmodifiableSet` dedupes, and one element iterates
/// in its fixed order.
#[test]
fn set_of_and_map_of_check_duplicates_and_probe_like_jdk_25() {
    assert_exact(
        "set-of-and-map-of-check-duplicates-and-p",
        &[
            (
                "setOfDuplicates",
                "threw:duplicate element: Key[id=1]easa|IAE:duplicate element: a|eaebebtrue|duplicate key: Key[id=2]",
            ),
            (
                "probes",
                "hahbhchcectruehzezezfalsehahbhc294|bfalsedtrue288",
            ),
            ("varargsFactories", "12|12|11|true|2|2|true"),
            ("singleIteration", "[x]|{k=1}"),
        ],
    );
}

/// `IdentityHashMap` compares jar objects by identity, and a key no equal
/// value matches is absent.
#[test]
fn identity_hash_maps_keep_identity() {
    assert_exact(
        "identity-hash-maps-keep-identity",
        &[
            ("identityKeys", "2|null|false"),
            ("identityStrings", "null"),
            ("identityOperations", "2:1:2:false:false:true:0"),
            // Both "k" literals are the same interned String (JLS 3.10.5).
            ("identityStringPresent", "1"),
            ("identityComputeIfAbsent", "2:1:2"),
            ("identityCompute", "2:3:2"),
            ("identityComputeIfPresent", "null:3:1"),
            ("identityMerge", "2:3:2"),
            ("identityPutIfAbsent", "null:1:2"),
            ("identityGetOrDefault", "1:9:1"),
            ("identityCallbackMutation", "3:2:3:2"),
        ],
    );
}

/// #752: `map::get`, `containsKey`, `getOrDefault`, `containsValue` and
/// `contains` as method references on `Map.of`/`Set.of`/`List.of` run the
/// direct call's lookup (the host's matched keys by object identity).
#[test]
fn immutable_lookup_references_use_equals() {
    assert_exact(
        "immutable-lookup-references-use-equals",
        &[
            (
                "referenceGet",
                "a,null,Key[id=20],l1,true,false,true,false,a,d,true,a",
            ),
            (
                "referenceContains",
                "truefalse,truefalse,truefalse,truefalse,truefalse,1",
            ),
            ("referenceNulls", "NPENPENPENPENPENPENPE,null"),
            ("referenceCalls", "2truetrue|hbeb|eded|efef"),
        ],
    );
}

/// The same lookups through the synchronized and unmodifiable views, by
/// `indexOf`/`lastIndexOf`, on the varargs and factory-reference
/// collections, and `null` in every one that rejects it.
#[test]
fn immutable_lookups_through_views_and_factories() {
    assert_exact(
        "immutable-lookups-through-views-and-fact",
        &[
            (
                "referenceViews",
                "a,NPE,true,NPE,d,NPE,true,NPE|a,NPE,true,NPE,d,NPE,true,NPE|a,NPE,true,NPE,d,NPE,true,NPE|true,false,NPE|true,false,NPE|true,true,NPE",
            ),
            ("unmodifiableLookups", "a,NPE,true,NPE,d,true,NPE"),
            (
                "referenceIndexOf",
                "0,2,-1,NPE,NPE|0,2,-1,NPE,NPE|0,2,-1,NPE,NPE|0,0,8,NPE,NPE|0,0,-1,-1,-1|true,false,false",
            ),
            (
                "varargsReferences",
                "true,true,NPE|NPE,NPE|false,false,NPE|3,true,false,NPE,NPE|1,true,false,NPE,NPE|duplicate element: Key[id=1]|true,false,NPE|a,NPE,true,NPE,d,NPE,true,NPE",
            ),
            (
                "nullLookups",
                "NPENPENPENPEvNPENPEtrueNPENPENPENPENPENPEtrueNPEvNPENPENPENPENPENPENPEfalsefalse",
            ),
            ("containsAllNull", "NPENPENPENPEtrueNPE"),
        ],
    );
}

/// A `null` varargs array throws, and references through the map views of an
/// immutable map, `containsAll` on them and `containsValue` of a stored
/// literal answer as Java does.
#[test]
fn immutable_views_and_null_varargs() {
    assert_exact(
        "immutable-views-and-null-varargs",
        &[
            ("nullVarargs", "NPENPENPENPENPENPENPENPENPE"),
            (
                "mapViewReferences",
                "true,false,NPE,true,NPE,true,false,NPE,true,false,NPE,true,NPE,false,true|true,false,NPE,true,NPE,true,false,NPE,true,false,false,true,NPE,false,true|true,false,NPE,true,NPE,true,false,NPE,true,false,NPE,true,NPE,false,true|true,false,NPE,true,NPE,true,false,NPE,true,false,false,true,NPE,false,true|false,false,NPE,false,NPE,false,false,NPE,false,false,false,false,false,false,false|true,false,NPE,true,NPE,true,false,NPE,true,false,NPE,true,NPE,false,true",
            ),
            (
                "viewContainsAll",
                "truetruefalsetruetruefalseNPENPEfalsefalsefalseNPEfalseNPE",
            ),
            ("identityValues", "true,true,true,true,false,false"),
        ],
    );
}

/// Reversed views and their sub-lists search as their list does (the same
/// `equals` calls, `null` refused or not), also through method references,
/// as do the lists a program can change.
#[test]
fn reversed_lists_search_like_their_list() {
    assert_exact(
        "reversed-lists-search-like-their-list",
        &[
            (
                "reversedLists",
                "true,0,2,NPE,NPE,NPE,true,false,NPE,0,2,NPE,NPE,false,true|true,1,1,NPE,NPE,NPE,true,false,NPE,1,1,NPE,NPE,false,true|true,0,0,NPE,NPE,NPE,true,false,NPE,0,0,NPE,NPE,false,false|false,-1,-1,NPE,NPE,NPE,false,false,NPE,-1,-1,NPE,false,false,false|true,10,10,NPE,NPE,NPE,true,true,NPE,10,10,NPE,NPE,false,true|true,1,1,NPE,NPE,NPE,true,false,NPE,1,1,NPE,NPE,false,true|true,0,2,NPE,NPE,NPE,true,false,NPE,0,2,NPE,NPE,false,true|true,1,1,false,-1,-1,true,false,false,1,1,-1,false,false,true|true,0,2,NPE,NPE,NPE,true,false,NPE,0,2,NPE,NPE,false,true|true,0,2,NPE,NPE,NPE,true,false,NPE,0,2,NPE,NPE,false,true|true,0,2,NPE,NPE,NPE,true,false,NPE,0,2,NPE,NPE,false,true|true,0,2,NPE,NPE,NPE,true,false,NPE,0,2,NPE,NPE,false,true",
            ),
            (
                "listReferences",
                "true,0,2,false,-1,-1,true,false,false,0,2,-1,false,false,true|true,0,2,false,-1,-1,true,false,false,0,2,-1,false,false,true|true,0,2,false,-1,-1,true,false,false,0,2,-1,false,false,true|true,0,2,false,-1,-1,true,false,false,0,2,-1,false,false,true|true,0,0,false,-1,-1,true,false,false,0,0,-1,false,false,true|true,0,2,false,-1,-1,true,false,false,0,2,-1,false,false,true",
            ),
            (
                "reversedCalls",
                "true/ebeb 2/ebebeb 2/ebeb true/ededed 3/eaeaea 0/ededed NPE/ true/ebebececec|true/ebeb 2/ebebeb 2/ebeb true/edededed 3/eaeaeaea 0/edededed false/ true/ebebececec|true/ebeb 2/ebebeb 2/ebeb true/edededed 3/eaeaeaea 0/edededed false/ true/ebebececec|true/ebeb 2/ebebeb 2/ebeb true/ededed 3/eaeaea 0/ededed false/ true/ebebececec|true/ebeb 1/ebeb 1/ebebeb true/ 3/ededed 0/eaeaea false/ true/ebebececec|true/eb 0/eb 0/ebeb true/ 1/ec 0/eb false/ true/ebecec|true/eb 1/ebeb 1/eb true/ec 1/eb 0/ec false/ true/ebecec|true/eb 1/ebeb 1/eb true/ec 1/eb 0/ec NPE/ true/ebecec|true/eb 1/ebeb 1/eb true/ec 1/eb 0/ec NPE/ true/ebecec|true/eb 1/ebeb 1/eb true/ecec 1/ebeb 0/ecec false/ true/ebecec|true/eb 1/ebeb 1/eb true/ec 1/eb 0/ec NPE/ true/ebecec|true/ebeb 0/eb 0/ebeb true/ebeb 1/eaea 0/ebeb NPE/ false/ebebecec|true/edecebea",
            ),
            (
                "reversedSubLists",
                "true,false,java.util.ReverseOrderListView,java.util.ImmutableCollections$SubList,[Key[id=1], Key[id=2]],2,true,UOE,UOE,UOE,Range [0, 4) out of bounds for length 3,Range [2, 1) out of bounds for length 3,UOE,false,[1, 2],[Key[id=1], Key[id=2], Key[id=1]]",
            ),
        ],
    );
}

/// Generated programs: every duplicate check, lookup, `hashCode` and
/// `equals`, with their `hashCode`/`equals` calls, matches JDK 25.
#[test]
fn random_set_of_and_map_of_programs_match_jdk_25() {
    assert_exact(
        "random-set-of-and-map-of-programs-match-",
        &[
            (
                "random_m0",
                "e42|e7false;e7false;h4h73;e0e7false;false;h4h73;",
            ),
            (
                "random_m1",
                "0|false;null;false;-1;0;!NullPointerException;!NullPointerException;[]",
            ),
            (
                "random_m2",
                "h7h8h8e8!IllegalArgumentException:duplicate key: T8|",
            ),
            ("random_m3", "1|e7-1;null;false;e4-1;false;T8"),
            ("random_m4", "0|0;!NullPointerException;0;[]"),
            ("random_m5", "0|-1;-1;-1;-1;!NullPointerException;[]"),
            (
                "random_m6",
                "0|true;false;false;false;false;0;!NullPointerException;[]",
            ),
            (
                "random_m7",
                "h8h0e0e0h2e2h2e2e2!IllegalArgumentException:duplicate element: T2|",
            ),
            (
                "random_m8",
                "h2h1h8h1e1!IllegalArgumentException:duplicate element: T1|",
            ),
            ("random_m9", "1|1;e0null;false;e6null;e7-1;false;K[id=2]"),
            (
                "random_m10",
                "h3h5h44|true;h0e0e0false;h4e43;h4h5h33622;false;h3e31;",
            ),
            (
                "random_m11",
                "h1h0h5e53|false;!NullPointerException;!NullPointerException;false;",
            ),
            (
                "random_m12",
                "h5h4h3e3h1e1e1e1e19|h4h5h3h17241;false;h2e2e2e2e2e2false;h4e4true;false;h8e8e8e8e8e8e8e8false;",
            ),
            (
                "random_m13",
                "h8h8e8!IllegalArgumentException:duplicate key: T8|",
            ),
            (
                "random_m14",
                "h6h4h3e3h8e8e8e8e8e8!IllegalArgumentException:duplicate element: K[id=0]|",
            ),
            ("random_m15", "h8h0e0h73|h8e80;3;h8h0h72;h8h0h72;h8h0h72;"),
        ],
    );
}

/// A method reference to `contains` on a `HashSet` or on a view of a map that
/// can change compares as the direct call does, as do a sorted map's
/// `keySet`, lists of JDK values that differ by name, the immutable maps'
/// views and `Collections.nCopies`.
#[test]
fn lookups_that_need_equals_on_jdk_collections() {
    assert_exact(
        "lookups-that-need-equals-on-jdk-collecti",
        &[
            (
                "mutableViewReferences",
                "truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,NullPointerExceptiontruefalse",
            ),
            (
                "sortedKeyViews",
                "truefalsetruefalse,truefalsetruefalse,truefalsetruefalsetruefalse,truefalsetruefalse",
            ),
            (
                "distinctMembers",
                "truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse,truefalsetruefalse",
            ),
            (
                "immutableViewKeys",
                "truefalsetruefalsetruefalse,truefalsetruefalsetruefalse,truefalsetruefalsetruefalse,truefalsetruefalsetrue,truefalsetruefalse,truefalsetruefalse",
            ),
            (
                "copiesSearches",
                "truefalsetruefalse,00,22,-1,truefalse,false-1,1999",
            ),
        ],
    );
}

/// A `subList` of a reversed view reads the list as it is now, and fails fast
/// once the list's size changes.
#[test]
fn reversed_sub_lists_read_their_list_live() {
    assert_exact(
        "reversed-sub-lists-read-their-list-live",
        &[(
            "reversedSubListReads",
            "[5, 4][5, 4, 3, 2][5, 40][5, 40, 30, 2]truetruefalse10truetruetruetrue[40, 5]540[5, 40],ConcurrentModificationExceptionConcurrentModificationExceptionConcurrentModificationExceptionConcurrentModificationException[k, 1, 2, 30, 40, 5, 6]ConcurrentModificationException[1, 2, 3, 4, 5, 6, z]",
        )],
    );
}

/// A write through a `subList` of a reversed view is not modelled: each one
/// is counted, never applied to a copy.
#[test]
fn writes_through_reversed_sub_lists_are_counted() {
    let fixture = fixture("writes-through-reversed-sub-lists-are-co");
    for op in 0..20 {
        let method = format!("reversedWrite{op}");
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method(
            "demo/Probe",
            &method,
            "()Ljava/lang/String;",
            None,
            &mut host,
        );
        assert!(host.unknown_host_call_count() > 0, "{method}: {answer:?}");
    }
}

/// What no run can reproduce is counted: the iteration order of a
/// `Set.of`/`Map.of` of two or more (JDK 25 printed `[c, b, a]|{b=2, a=1}`
/// for this one), and an `IdentityHashMap` lookup by a string whose equal
/// value is a key.
#[test]
fn random_orders_and_ambiguous_identities_are_counted() {
    let fixture = fixture("random-orders-and-ambiguous-identities-a");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let error = fixture
        .jar
        .invoke_method(
            "demo/Probe",
            "randomIteration",
            "()Ljava/lang/String;",
            None,
            &mut host,
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            horizon_native_java::NativeError::UnknownValueUsed { .. }
        ),
        "{error:?}"
    );
    // Concatenation cannot finish all the old placeholder-printing steps.
    assert!(host.unknown_host_calls().iter().any(|(call, count)| call
        == "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;"
        && *count > 0));
}
