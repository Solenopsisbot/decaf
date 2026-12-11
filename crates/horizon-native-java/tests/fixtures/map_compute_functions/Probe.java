package demo;

import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.BiFunction;
import java.util.function.Function;
import java.util.function.Predicate;

public final class Probe {
    static Map<?, ?> savedMap;
    public static String readSavedMap() { return Integer.toString(savedMap.size()); }
    public enum EKey { A, B, C }

    // --- Jar classes implementing Function / BiFunction / Predicate ---

    static final class ConstFn<K> implements Function<K, Integer> {
        final int value;
        ConstFn(int value) { this.value = value; }
        @Override public Integer apply(K k) { return value; }
    }

    static final class NullFn<K> implements Function<K, Integer> {
        @Override public Integer apply(K k) { return null; }
    }

    static final class ThrowFn<K> implements Function<K, Integer> {
        @Override public Integer apply(K k) { throw new IllegalStateException("fn-boom"); }
    }

    static final class AddBiFn<K> implements BiFunction<K, Integer, Integer> {
        final int delta;
        AddBiFn(int delta) { this.delta = delta; }
        @Override public Integer apply(K k, Integer v) { return (v == null ? 0 : v) + delta; }
    }

    static final class NullBiFn<K> implements BiFunction<K, Integer, Integer> {
        @Override public Integer apply(K k, Integer v) { return null; }
    }

    static final class ThrowBiFn<K> implements BiFunction<K, Integer, Integer> {
        @Override public Integer apply(K k, Integer v) { throw new IllegalStateException("bifn-boom"); }
    }

    static final class MergeAddBiFn implements BiFunction<Integer, Integer, Integer> {
        @Override public Integer apply(Integer oldVal, Integer newVal) { return oldVal + newVal; }
    }

    static final class MergeNullBiFn implements BiFunction<Integer, Integer, Integer> {
        @Override public Integer apply(Integer oldVal, Integer newVal) { return null; }
    }

    static final class EqualsPred<T> implements Predicate<T> {
        final T target;
        EqualsPred(T target) { this.target = target; }
        @Override public boolean test(T t) { return Objects.equals(t, target); }
    }

    static final class EntryKeyPred<K, V> implements Predicate<Map.Entry<K, V>> {
        final K target;
        EntryKeyPred(K target) { this.target = target; }
        @Override public boolean test(Map.Entry<K, V> e) { return Objects.equals(e.getKey(), target); }
    }

    static final class ThrowPred<T> implements Predicate<T> {
        @Override public boolean test(T t) { throw new IllegalStateException("pred-boom"); }
    }

    // --- Static & bound-instance methods used via method references ---

    static Integer strLenPlus5(String k) { return k.length() + 5; }
    static Integer addKeyLen(String k, Integer v) { return (v == null ? 0 : v) + k.length(); }
    static Integer sumVals(Integer a, Integer b) { return a + b; }
    static boolean isKeyA(String k) { return "a".equals(k); }

    static final class Adder {
        final int delta;
        Adder(int delta) { this.delta = delta; }
        Integer addFn(String k) { return delta + k.length(); }
        Integer addBi(String k, Integer v) { return (v == null ? 0 : v) + delta; }
        Integer addEnumBi(EKey k, Integer v) { return (v == null ? 0 : v) + delta; }
        Integer mergeVal(Integer a, Integer b) { return a + b + delta; }
        boolean matchesLen(String k) { return k.length() == delta; }
    }

    // ==================== 1. HashMap ====================

    public static String hashMapComputeJarVal() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        Integer r = m.compute("a", new AddBiFn<String>(10));
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeJarNull() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        Integer r = m.compute("a", new NullBiFn<String>());
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeLambdaCapture() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 2);
        int mul = 3;
        Integer r1 = m.compute("a", (k, v) -> v * mul);
        Integer r2 = m.compute("b", (k, v) -> v == null ? mul + 4 : v);
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "," + m.get("b") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeThrows() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.compute("a", new ThrowBiFn<String>());
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeMutate() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.compute("a", (k, v) -> { m.put("z", 9); m.remove("z"); return v + 5; });
        } catch (ConcurrentModificationException e) {
            ex = "CME";
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeInnerCounted() {
        Map<String, Integer> m = new HashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.compute("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfAbsentJarVal() {
        Map<String, Integer> m = new HashMap<>();
        Integer r1 = m.computeIfAbsent("a", new ConstFn<String>(5));
        Integer r2 = m.computeIfAbsent("a", new ConstFn<String>(9));
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfAbsentJarNull() {
        Map<String, Integer> m = new HashMap<>();
        m.put("p", null);
        Integer r1 = m.computeIfAbsent("a", new NullFn<String>());
        Integer r2 = m.computeIfAbsent("p", new NullFn<String>());
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "," + m.containsKey("p") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfAbsentLambdaCapture() {
        Map<String, Integer> m = new HashMap<>();
        int base = 10;
        Integer r1 = m.computeIfAbsent("a", k -> k.length() + 4);
        Integer r2 = m.computeIfAbsent("b", k -> k.length() + base);
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "," + m.get("b") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfAbsentThrows() {
        Map<String, Integer> m = new HashMap<>();
        String ex = "none";
        try {
            m.computeIfAbsent("a", new ThrowFn<String>());
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfAbsentMutate() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.computeIfAbsent("b", k -> { m.put("z", 9); m.remove("z"); return 5; });
        } catch (ConcurrentModificationException e) {
            ex = "CME";
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfAbsentInnerCounted() {
        Map<String, Integer> m = new HashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.computeIfAbsent("b", k -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("b") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfPresentJarVal() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        Integer r1 = m.computeIfPresent("a", new AddBiFn<String>(5));
        Integer r2 = m.computeIfPresent("b", new AddBiFn<String>(5));
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfPresentJarNull() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        Integer r = m.computeIfPresent("a", new NullBiFn<String>());
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfPresentLambdaCapture() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 2);
        int extra = 5;
        Integer r1 = m.computeIfPresent("a", (k, v) -> v + 1);
        Integer r2 = m.computeIfPresent("a", (k, v) -> v + extra);
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfPresentThrows() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.computeIfPresent("a", new ThrowBiFn<String>());
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfPresentMutate() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.computeIfPresent("a", (k, v) -> { m.put("z", 9); m.remove("z"); return v + 1; });
        } catch (ConcurrentModificationException e) {
            ex = "CME";
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapComputeIfPresentInnerCounted() {
        Map<String, Integer> m = new HashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.computeIfPresent("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapMergeJarValAndAbsent() {
        Map<String, Integer> m = new HashMap<>();
        Integer r1 = m.merge("a", 3, new MergeAddBiFn());
        Integer r2 = m.merge("a", 4, new MergeAddBiFn());
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapMergeJarNull() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        Integer r = m.merge("a", 4, new MergeNullBiFn());
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapMergeLambdaCapture() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 2);
        int bonus = 10;
        Integer r1 = m.merge("a", 3, (o, n) -> o + n);
        Integer r2 = m.merge("a", 4, (o, n) -> o + n + bonus);
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapMergeThrows() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.merge("a", 2, (o, n) -> { throw new IllegalStateException("merge-boom"); });
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapMergeMutate() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String ex = "none";
        try {
            m.merge("a", 2, (o, n) -> { m.put("z", 9); m.remove("z"); return o + n; });
        } catch (ConcurrentModificationException e) {
            ex = "CME";
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapMergeInnerCounted() {
        Map<String, Integer> m = new HashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.merge("a", 2, (o, n) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapReplaceAllJarAndNull() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        m.put("b", 2);
        m.replaceAll(new AddBiFn<String>(10));
        String mid = m.size() + "|" + m.get("a") + "," + m.get("b") + "|" + m.toString();
        m.replaceAll(new NullBiFn<String>());
        return mid + "||" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapReplaceAllLambdaCaptureThrows() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        int delta = 5;
        m.replaceAll((k, v) -> v + delta);
        String ex = "none";
        try {
            m.replaceAll(new ThrowBiFn<String>());
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapReplaceAllInnerCounted() {
        Map<String, Integer> m = new HashMap<>();
        savedMap = m;
        m.put("a", 1);
        m.replaceAll((k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashMapViewsRemoveIf() {
        Map<String, Integer> m1 = new HashMap<>();
        m1.put("a", 1); m1.put("b", 2);
        boolean rk = m1.keySet().removeIf(new EqualsPred<String>("a"));
        Map<String, Integer> m2 = new HashMap<>();
        m2.put("a", 1); m2.put("b", 2);
        int target = 2;
        boolean rv = m2.values().removeIf(v -> v == target);
        Map<String, Integer> m3 = new HashMap<>();
        m3.put("a", 1); m3.put("b", 2);
        boolean re = m3.entrySet().removeIf(new EntryKeyPred<String, Integer>("a"));
        return rk + ":" + m1.size() + ":" + m1.get("a") + ":" + m1.toString() + ":" + m1.entrySet()
            + "|" + rv + ":" + m2.size() + ":" + m2.get("b") + ":" + m2.toString() + ":" + m2.entrySet()
            + "|" + re + ":" + m3.size() + ":" + m3.get("a") + ":" + m3.toString() + ":" + m3.entrySet();
    }

    public static String hashMapViewsRemoveIfThrowsMutate() {
        Map<String, Integer> m1 = new HashMap<>();
        m1.put("a", 1);
        String ex1 = "none";
        try { m1.keySet().removeIf(new ThrowPred<String>()); } catch (IllegalStateException e) { ex1 = e.getMessage(); }
        Map<String, Integer> m2 = new HashMap<>();
        m2.put("a", 1); m2.put("b", 2);
        String ex2 = "none";
        try { m2.keySet().removeIf(k -> { m2.put("z", 9); return false; }); } catch (ConcurrentModificationException e) { ex2 = "CME"; }
        return ex1 + ":" + m1.size() + ":" + m1.toString() + "|" + ex2 + ":" + m2.size() + ":" + m2.get("z");
    }

    public static String hashMapViewRemoveIfInnerCounted() {
        Map<String, Integer> m = new HashMap<>();
        savedMap = m;
        m.put("a", 1);
        boolean r = m.keySet().removeIf(k -> Runtime.getRuntime().freeMemory() >= 0L);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 2. LinkedHashMap ====================

    public static String linkedHashMapComputeAndIf() {
        Map<String, Integer> m = new LinkedHashMap<>();
        m.put("b", 2); m.put("a", 1);
        int cap = 3;
        Integer c1 = m.compute("b", new AddBiFn<String>(10));
        Integer c2 = m.compute("a", new NullBiFn<String>());
        Integer a1 = m.computeIfAbsent("c", new ConstFn<String>(5));
        Integer a2 = m.computeIfAbsent("d", k -> null);
        Integer p1 = m.computeIfPresent("c", (k, v) -> v + cap);
        Integer p2 = m.computeIfPresent("b", new NullBiFn<String>());
        return c1 + "," + c2 + "," + a1 + "," + a2 + "," + p1 + "," + p2
            + "|" + m.size() + "|" + m.get("c") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String linkedHashMapMergeAndReplaceAll() {
        Map<String, Integer> m = new LinkedHashMap<>();
        m.put("b", 2);
        Integer m1 = m.merge("a", 3, new MergeAddBiFn());
        Integer m2 = m.merge("b", 4, new MergeAddBiFn());
        Integer m3 = m.merge("a", 1, new MergeNullBiFn());
        m.put("c", 5);
        m.replaceAll(new AddBiFn<String>(10));
        return m1 + "," + m2 + "," + m3 + "|" + m.size() + "|" + m.get("b") + "," + m.get("c") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String linkedHashMapThrowsMutate() {
        Map<String, Integer> m = new LinkedHashMap<>();
        m.put("a", 1);
        String ex1 = "none";
        try { m.compute("a", new ThrowBiFn<String>()); } catch (IllegalStateException e) { ex1 = e.getMessage(); }
        String ex2 = "none";
        try { m.compute("a", (k, v) -> { m.put("z", 9); m.remove("z"); return v; }); } catch (ConcurrentModificationException e) { ex2 = "CME"; }
        return ex1 + "," + ex2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String linkedHashMapInnerCounted() {
        Map<String, Integer> m = new LinkedHashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.merge("a", 2, (o, n) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String linkedHashMapViewsRemoveIf() {
        Map<String, Integer> m = new LinkedHashMap<>();
        m.put("b", 2); m.put("a", 1); m.put("c", 3);
        boolean rk = m.keySet().removeIf(new EqualsPred<String>("a"));
        boolean rv = m.values().removeIf(v -> v == 3);
        boolean re = m.entrySet().removeIf(new EntryKeyPred<String, Integer>("z"));
        return rk + "," + rv + "," + re + "|" + m.size() + "|" + m.get("b") + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 3. TreeMap ====================

    public static String treeMapComputeAndIf() {
        TreeMap<String, Integer> m = new TreeMap<>();
        m.put("b", 2); m.put("a", 1);
        int cap = 4;
        Integer c1 = m.compute("b", new AddBiFn<String>(10));
        Integer c2 = m.compute("a", new NullBiFn<String>());
        Integer a1 = m.computeIfAbsent("c", new ConstFn<String>(5));
        Integer a2 = m.computeIfAbsent("d", new NullFn<String>());
        Integer p1 = m.computeIfPresent("c", (k, v) -> v + cap);
        Integer p2 = m.computeIfPresent("b", new NullBiFn<String>());
        return c1 + "," + c2 + "," + a1 + "," + a2 + "," + p1 + "," + p2
            + "|" + m.size() + "|" + m.get("c") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String treeMapMergeAndReplaceAll() {
        TreeMap<String, Integer> m = new TreeMap<>();
        m.put("b", 2);
        Integer m1 = m.merge("a", 3, new MergeAddBiFn());
        Integer m2 = m.merge("b", 4, new MergeAddBiFn());
        Integer m3 = m.merge("a", 1, new MergeNullBiFn());
        m.put("c", 5);
        m.replaceAll(new AddBiFn<String>(10));
        return m1 + "," + m2 + "," + m3 + "|" + m.size() + "|" + m.get("b") + "," + m.get("c") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String treeMapThrowsMutate() {
        TreeMap<String, Integer> m = new TreeMap<>();
        m.put("a", 1);
        String ex1 = "none";
        try { m.compute("a", new ThrowBiFn<String>()); } catch (IllegalStateException e) { ex1 = e.getMessage(); }
        String ex2 = "none";
        try { m.compute("a", (k, v) -> { m.put("z", 9); m.remove("z"); return v; }); } catch (ConcurrentModificationException e) { ex2 = "CME"; }
        String ex3 = "none";
        try { m.replaceAll((k, v) -> { m.put("z", 9); m.remove("z"); return v + 1; }); } catch (ConcurrentModificationException e) { ex3 = "CME"; }
        return ex1 + "," + ex2 + "," + ex3 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String treeMapInnerCounted() {
        TreeMap<String, Integer> m = new TreeMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.computeIfPresent("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String treeMapViewsRemoveIf() {
        TreeMap<String, Integer> m = new TreeMap<>();
        m.put("b", 2); m.put("a", 1); m.put("c", 3);
        boolean rk = m.keySet().removeIf(new EqualsPred<String>("a"));
        boolean rv = m.values().removeIf(v -> v == 3);
        boolean re = m.entrySet().removeIf(new EntryKeyPred<String, Integer>("b"));
        return rk + "," + rv + "," + re + "|" + m.size() + "|" + m.get("b") + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 4. Hashtable ====================

    public static String hashtableComputeJarVal() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        Integer r = m.compute("a", new AddBiFn<String>(10));
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableComputeJarNull() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        Integer r = m.compute("a", new NullBiFn<String>());
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableComputeAbsentAndLambdaCapture() {
        Hashtable<String, Integer> m = new Hashtable<>();
        int bonus = 7;
        Integer r1 = m.compute("a", (k, v) -> v == null ? bonus : v);
        Integer r2 = m.compute("a", (k, v) -> v + 1);
        return r1 + "," + r2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableComputeThrowsMutate() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        String ex1 = "none";
        try { m.compute("a", new ThrowBiFn<String>()); } catch (IllegalStateException e) { ex1 = e.getMessage(); }
        String ex2 = "none";
        try { m.compute("a", (k, v) -> { m.put("z", 9); m.remove("z"); return v + 1; }); } catch (ConcurrentModificationException e) { ex2 = "CME"; }
        return ex1 + "," + ex2 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableComputeInnerCounted() {
        Hashtable<String, Integer> m = new Hashtable<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.compute("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableComputeIfAbsentAll() {
        Hashtable<String, Integer> m = new Hashtable<>();
        int cap = 5;
        Integer r1 = m.computeIfAbsent("a", new ConstFn<String>(3));
        Integer r2 = m.computeIfAbsent("a", new ConstFn<String>(99));
        Integer r3 = m.computeIfAbsent("b", new NullFn<String>());
        String ex = "none";
        try { m.computeIfAbsent("b", k -> { m.put("z", 9); m.remove("z"); return cap; }); } catch (ConcurrentModificationException e) { ex = "CME"; }
        return r1 + "," + r2 + "," + r3 + "," + ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableComputeIfPresentAll() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        int cap = 4;
        Integer r1 = m.computeIfPresent("a", new AddBiFn<String>(5));
        Integer r2 = m.computeIfPresent("a", (k, v) -> v + cap);
        Integer r3 = m.computeIfPresent("z", new AddBiFn<String>(1));
        String ex = "none";
        try { m.computeIfPresent("a", (k, v) -> { m.put("z", 9); m.remove("z"); return v; }); } catch (ConcurrentModificationException e) { ex = "CME"; }
        Integer r4 = m.computeIfPresent("a", new NullBiFn<String>());
        return r1 + "," + r2 + "," + r3 + "," + ex + "," + r4 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableMergeAll() {
        Hashtable<String, Integer> m = new Hashtable<>();
        int cap = 2;
        Integer r1 = m.merge("a", 3, new MergeAddBiFn());
        Integer r2 = m.merge("a", 4, new MergeAddBiFn());
        Integer r3 = m.merge("a", 1, (o, n) -> o + n + cap);
        String ex = "none";
        try { m.merge("a", 1, (o, n) -> { m.put("z", 9); m.remove("z"); return o; }); } catch (ConcurrentModificationException e) { ex = "CME"; }
        Integer r4 = m.merge("a", 1, new MergeNullBiFn());
        return r1 + "," + r2 + "," + r3 + "," + ex + "," + r4 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableMergeInnerCounted() {
        Hashtable<String, Integer> m = new Hashtable<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.merge("a", 2, (o, n) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableReplaceAllSingleAndNull() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        m.replaceAll(new AddBiFn<String>(10));
        String exNull = "none";
        try { m.replaceAll(new NullBiFn<String>()); } catch (NullPointerException e) { exNull = "NPE"; }
        String exCme = "none";
        try { m.replaceAll((k, v) -> { m.put("z", 9); m.remove("z"); return v + 1; }); } catch (ConcurrentModificationException e) { exCme = "CME"; }
        return exNull + "," + exCme + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableReplaceAllMultiCounted() {
        Hashtable<String, Integer> m = new Hashtable<>();
        savedMap = m;
        m.put("a", 1); m.put("b", 2);
        m.replaceAll(new AddBiFn<String>(10));
        return m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String hashtableViewsRemoveIfSingle() {
        Hashtable<String, Integer> m1 = new Hashtable<>();
        m1.put("a", 1);
        boolean rk = m1.keySet().removeIf(new EqualsPred<String>("a"));
        Hashtable<String, Integer> m2 = new Hashtable<>();
        m2.put("a", 1);
        boolean rv = m2.values().removeIf(v -> v == 1);
        Hashtable<String, Integer> m3 = new Hashtable<>();
        m3.put("a", 1);
        boolean re = m3.entrySet().removeIf(new EntryKeyPred<String, Integer>("a"));
        return rk + ":" + m1.size() + ":" + m1.toString()
            + "|" + rv + ":" + m2.size() + ":" + m2.toString()
            + "|" + re + ":" + m3.size() + ":" + m3.toString();
    }

    // ==================== 5. IdentityHashMap ====================

    public static String identityMapComputeAndIf() {
        IdentityHashMap<EKey, Integer> m = new IdentityHashMap<>();
        m.put(EKey.A, 1);
        int cap = 5;
        Integer c1 = m.compute(EKey.A, new AddBiFn<EKey>(10));
        Integer c2 = m.compute(EKey.A, (k, v) -> v + cap);
        Integer c3 = m.compute(EKey.A, new NullBiFn<EKey>());
        Integer a1 = m.computeIfAbsent(EKey.A, new ConstFn<EKey>(7));
        Integer a2 = m.computeIfAbsent(EKey.A, new ConstFn<EKey>(99));
        Integer p1 = m.computeIfPresent(EKey.A, new AddBiFn<EKey>(3));
        return c1 + "," + c2 + "," + c3 + "," + a1 + "," + a2 + "," + p1
            + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String identityMapMergeThrowsMutate() {
        IdentityHashMap<EKey, Integer> m = new IdentityHashMap<>();
        Integer m1 = m.merge(EKey.A, 3, new MergeAddBiFn());
        Integer m2 = m.merge(EKey.A, 4, new MergeAddBiFn());
        String ex = "none";
        try { m.compute(EKey.A, new ThrowBiFn<EKey>()); } catch (IllegalStateException e) { ex = e.getMessage(); }
        // IdentityHashMap inherits Map.compute (no CME; put runs after callback)
        Integer m3 = m.compute(EKey.A, (k, v) -> { m.remove(EKey.A); return v + 2; });
        Integer m4 = m.merge(EKey.A, 1, new MergeNullBiFn());
        return m1 + "," + m2 + "," + ex + "," + m3 + "," + m4
            + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String identityMapInnerCounted() {
        IdentityHashMap<EKey, Integer> m = new IdentityHashMap<>();
        savedMap = m;
        m.put(EKey.A, 1);
        Integer r = m.compute(EKey.A, (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String identityMapReplaceAllSingleAndMulti() {
        IdentityHashMap<EKey, Integer> m = new IdentityHashMap<>();
        m.put(EKey.A, 1);
        m.replaceAll(new AddBiFn<EKey>(10));
        String ex = "none";
        try { m.replaceAll((k, v) -> { m.put(EKey.B, 9); m.remove(EKey.B); return v + 1; }); } catch (ConcurrentModificationException e) { ex = "CME"; }
        return ex + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String identityMapReplaceAllMultiCounted() {
        IdentityHashMap<EKey, Integer> m = new IdentityHashMap<>();
        savedMap = m;
        m.put(EKey.A, 1); m.put(EKey.B, 2);
        m.replaceAll(new AddBiFn<EKey>(10));
        return m.size() + "|" + m.get(EKey.A);
    }

    public static String identityMapViewsRemoveIfSingle() {
        IdentityHashMap<EKey, Integer> m = new IdentityHashMap<>();
        m.put(EKey.A, 1);
        boolean rk = m.keySet().removeIf(new EqualsPred<EKey>(EKey.A));
        m.put(EKey.A, 2);
        boolean rv = m.values().removeIf(v -> v == 2);
        m.put(EKey.A, 3);
        boolean re = m.entrySet().removeIf(new EntryKeyPred<EKey, Integer>(EKey.A));
        return rk + "," + rv + "," + re + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 6. WeakHashMap ====================

    public static String weakHashMapComputeAndIf() {
        WeakHashMap<String, Integer> m = new WeakHashMap<>();
        m.put("a", 1);
        int cap = 5;
        Integer c1 = m.compute("a", new AddBiFn<String>(10));
        Integer c2 = m.compute("a", (k, v) -> v + cap);
        Integer c3 = m.compute("a", new NullBiFn<String>());
        Integer a1 = m.computeIfAbsent("a", new ConstFn<String>(7));
        Integer a2 = m.computeIfAbsent("a", new ConstFn<String>(99));
        Integer p1 = m.computeIfPresent("a", new AddBiFn<String>(3));
        return c1 + "," + c2 + "," + c3 + "," + a1 + "," + a2 + "," + p1
            + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String weakHashMapMergeThrowsMutate() {
        WeakHashMap<String, Integer> m = new WeakHashMap<>();
        Integer m1 = m.merge("a", 3, new MergeAddBiFn());
        Integer m2 = m.merge("a", 4, new MergeAddBiFn());
        String ex = "none";
        try { m.compute("a", new ThrowBiFn<String>()); } catch (IllegalStateException e) { ex = e.getMessage(); }
        // WeakHashMap inherits Map.compute (no CME)
        Integer m3 = m.compute("a", (k, v) -> { m.remove("a"); return v + 2; });
        Integer m4 = m.merge("a", 1, new MergeNullBiFn());
        return m1 + "," + m2 + "," + ex + "," + m3 + "," + m4
            + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String weakHashMapInnerCounted() {
        WeakHashMap<String, Integer> m = new WeakHashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.computeIfPresent("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String weakHashMapReplaceAllSingle() {
        WeakHashMap<String, Integer> m = new WeakHashMap<>();
        m.put("a", 1);
        m.replaceAll(new AddBiFn<String>(10));
        String ex = "none";
        try { m.replaceAll((k, v) -> { m.put("z", 9); m.remove("z"); return v + 1; }); } catch (ConcurrentModificationException e) { ex = "CME"; }
        m.replaceAll(new NullBiFn<String>());
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String weakHashMapReplaceAllMultiCounted() {
        WeakHashMap<String, Integer> m = new WeakHashMap<>();
        savedMap = m;
        m.put("a", 1); m.put("b", 2);
        m.replaceAll(new AddBiFn<String>(10));
        return m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String weakHashMapViewsRemoveIfSingle() {
        WeakHashMap<String, Integer> m = new WeakHashMap<>();
        m.put("a", 1);
        boolean rk = m.keySet().removeIf(new EqualsPred<String>("a"));
        m.put("a", 2);
        boolean rv = m.values().removeIf(v -> v == 2);
        m.put("a", 3);
        boolean re = m.entrySet().removeIf(new EntryKeyPred<String, Integer>("a"));
        return rk + "," + rv + "," + re + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 7. ConcurrentHashMap ====================

    public static String chmComputeAndIf() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        m.put("a", 1);
        int cap = 5;
        Integer c1 = m.compute("a", new AddBiFn<String>(10));
        Integer c2 = m.compute("a", (k, v) -> v + cap);
        Integer c3 = m.compute("a", new NullBiFn<String>());
        Integer a1 = m.computeIfAbsent("a", new ConstFn<String>(7));
        Integer a2 = m.computeIfAbsent("a", new ConstFn<String>(99));
        Integer a3 = m.computeIfAbsent("b", new NullFn<String>());
        Integer p1 = m.computeIfPresent("a", new AddBiFn<String>(3));
        return c1 + "," + c2 + "," + c3 + "," + a1 + "," + a2 + "," + a3 + "," + p1
            + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmMergeAndThrows() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        Integer m1 = m.merge("a", 3, new MergeAddBiFn());
        Integer m2 = m.merge("a", 4, new MergeAddBiFn());
        String ex = "none";
        try { m.compute("a", new ThrowBiFn<String>()); } catch (IllegalStateException e) { ex = e.getMessage(); }
        Integer m3 = m.merge("a", 1, new MergeNullBiFn());
        return m1 + "," + m2 + "," + ex + "," + m3
            + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmMutateSameKey() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        savedMap = m;
        m.put("a", 1);
        String ex = "none";
        try {
            m.compute("a", (k, v) -> { m.put("a", 99); return v + 1; });
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmMutateAbsentSameKey() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        savedMap = m;
        String ex = "none";
        try {
            m.computeIfAbsent("a", k -> { m.put("a", 99); return 5; });
        } catch (IllegalStateException e) {
            ex = e.getMessage();
        }
        return ex + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmInnerCounted() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        savedMap = m;
        m.put("a", 1);
        Integer r = m.compute("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmReplaceAllSingleAndNull() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        m.put("a", 1);
        m.replaceAll(new AddBiFn<String>(10));
        String exNull = "none";
        try { m.replaceAll(new NullBiFn<String>()); } catch (NullPointerException e) { exNull = "NPE"; }
        return exNull + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmReplaceAllMultiCounted() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        savedMap = m;
        m.put("a", 1); m.put("b", 2);
        m.replaceAll(new AddBiFn<String>(10));
        return m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String chmViewsRemoveIfSingle() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        m.put("a", 1);
        boolean rk = m.keySet().removeIf(new EqualsPred<String>("a"));
        m.put("a", 2);
        boolean rv = m.values().removeIf(v -> v == 2);
        m.put("a", 3);
        boolean re = m.entrySet().removeIf(new EntryKeyPred<String, Integer>("a"));
        return rk + "," + rv + "," + re + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 8. EnumMap ====================

    public static String enumMapComputeAndIf() {
        EnumMap<EKey, Integer> m = new EnumMap<>(EKey.class);
        m.put(EKey.B, 2); m.put(EKey.A, 1);
        int cap = 4;
        Integer c1 = m.compute(EKey.B, new AddBiFn<EKey>(10));
        Integer c2 = m.compute(EKey.A, new NullBiFn<EKey>());
        Integer a1 = m.computeIfAbsent(EKey.C, new ConstFn<EKey>(5));
        Integer a2 = m.computeIfAbsent(EKey.A, new NullFn<EKey>());
        Integer p1 = m.computeIfPresent(EKey.C, (k, v) -> v + cap);
        Integer p2 = m.computeIfPresent(EKey.B, new NullBiFn<EKey>());
        return c1 + "," + c2 + "," + a1 + "," + a2 + "," + p1 + "," + p2
            + "|" + m.size() + "|" + m.get(EKey.C) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String enumMapMergeAndReplaceAll() {
        EnumMap<EKey, Integer> m = new EnumMap<>(EKey.class);
        m.put(EKey.B, 2);
        Integer m1 = m.merge(EKey.A, 3, new MergeAddBiFn());
        Integer m2 = m.merge(EKey.B, 4, new MergeAddBiFn());
        Integer m3 = m.merge(EKey.A, 1, new MergeNullBiFn());
        m.put(EKey.C, 5);
        m.replaceAll(new AddBiFn<EKey>(10));
        return m1 + "," + m2 + "," + m3 + "|" + m.size() + "|" + m.get(EKey.B) + "," + m.get(EKey.C) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String enumMapThrowsMutate() {
        EnumMap<EKey, Integer> m = new EnumMap<>(EKey.class);
        m.put(EKey.A, 1);
        String ex = "none";
        try { m.compute(EKey.A, new ThrowBiFn<EKey>()); } catch (IllegalStateException e) { ex = e.getMessage(); }
        // EnumMap inherits Map.compute (no CME)
        Integer r = m.compute(EKey.A, (k, v) -> { m.remove(EKey.A); return v + 5; });
        return ex + "," + r + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String enumMapInnerCounted() {
        EnumMap<EKey, Integer> m = new EnumMap<>(EKey.class);
        savedMap = m;
        m.put(EKey.A, 1);
        Integer r = m.compute(EKey.A, (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get(EKey.A) + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String enumMapViewsRemoveIf() {
        EnumMap<EKey, Integer> m = new EnumMap<>(EKey.class);
        m.put(EKey.B, 2); m.put(EKey.A, 1); m.put(EKey.C, 3);
        boolean rk = m.keySet().removeIf(new EqualsPred<EKey>(EKey.A));
        boolean rv = m.values().removeIf(v -> v == 3);
        boolean re = m.entrySet().removeIf(new EntryKeyPred<EKey, Integer>(EKey.B));
        return rk + "," + rv + "," + re + "|" + m.size() + "|" + m.get(EKey.B) + "|" + m.toString() + "|" + m.entrySet();
    }

    // ==================== 9. Method references to jar code ====================

    public static String methodRefsAcrossMaps() {
        Adder add10 = new Adder(10);
        Adder len1 = new Adder(1);

        Map<String, Integer> hm = new HashMap<>();
        hm.put("a", 1);
        Integer r1 = hm.compute("a", Probe::addKeyLen);
        Integer r2 = hm.computeIfAbsent("bb", Probe::strLenPlus5);
        Integer r3 = hm.computeIfPresent("a", add10::addBi);
        Integer r4 = hm.merge("bb", 3, Probe::sumVals);
        hm.replaceAll(add10::addBi);
        boolean r5 = hm.keySet().removeIf(Probe::isKeyA);

        Hashtable<String, Integer> ht = new Hashtable<>();
        ht.put("a", 2);
        Integer t1 = ht.compute("a", add10::addBi);
        Integer t2 = ht.merge("a", 4, add10::mergeVal);
        ht.replaceAll(Probe::addKeyLen);
        boolean t3 = ht.keySet().removeIf(len1::matchesLen);

        ConcurrentHashMap<String, Integer> chm = new ConcurrentHashMap<>();
        Integer c1 = chm.computeIfAbsent("x", add10::addFn);
        Integer c2 = chm.computeIfPresent("x", Probe::addKeyLen);

        EnumMap<EKey, Integer> em = new EnumMap<>(EKey.class);
        em.put(EKey.A, 1);
        em.replaceAll(add10::addEnumBi);

        return r1 + "," + r2 + "," + r3 + "," + r4 + "," + r5 + "|" + hm.size() + "|" + hm.get("bb") + "|" + hm.toString() + "|" + hm.entrySet()
            + "||" + t1 + "," + t2 + "," + t3 + "|" + ht.size() + "|" + ht.toString() + "|" + ht.entrySet()
            + "||" + c1 + "," + c2 + "|" + chm.size() + "|" + chm.get("x") + "|" + chm.toString() + "|" + chm.entrySet()
            + "||" + em.size() + "|" + em.get(EKey.A) + "|" + em.toString() + "|" + em.entrySet();
    }

    public static void main(String[] args) throws Exception {
        String[] methods = {
            "hashMapComputeJarVal",
            "hashMapComputeJarNull",
            "hashMapComputeLambdaCapture",
            "hashMapComputeThrows",
            "hashMapComputeMutate",
            "hashMapComputeInnerCounted",
            "hashMapComputeIfAbsentJarVal",
            "hashMapComputeIfAbsentJarNull",
            "hashMapComputeIfAbsentLambdaCapture",
            "hashMapComputeIfAbsentThrows",
            "hashMapComputeIfAbsentMutate",
            "hashMapComputeIfAbsentInnerCounted",
            "hashMapComputeIfPresentJarVal",
            "hashMapComputeIfPresentJarNull",
            "hashMapComputeIfPresentLambdaCapture",
            "hashMapComputeIfPresentThrows",
            "hashMapComputeIfPresentMutate",
            "hashMapComputeIfPresentInnerCounted",
            "hashMapMergeJarValAndAbsent",
            "hashMapMergeJarNull",
            "hashMapMergeLambdaCapture",
            "hashMapMergeThrows",
            "hashMapMergeMutate",
            "hashMapMergeInnerCounted",
            "hashMapReplaceAllJarAndNull",
            "hashMapReplaceAllLambdaCaptureThrows",
            "hashMapReplaceAllInnerCounted",
            "hashMapViewsRemoveIf",
            "hashMapViewsRemoveIfThrowsMutate",
            "hashMapViewRemoveIfInnerCounted",
            "linkedHashMapComputeAndIf",
            "linkedHashMapMergeAndReplaceAll",
            "linkedHashMapThrowsMutate",
            "linkedHashMapInnerCounted",
            "linkedHashMapViewsRemoveIf",
            "treeMapComputeAndIf",
            "treeMapMergeAndReplaceAll",
            "treeMapThrowsMutate",
            "treeMapInnerCounted",
            "treeMapViewsRemoveIf",
            "hashtableComputeJarVal",
            "hashtableComputeJarNull",
            "hashtableComputeAbsentAndLambdaCapture",
            "hashtableComputeThrowsMutate",
            "hashtableComputeInnerCounted",
            "hashtableComputeIfAbsentAll",
            "hashtableComputeIfPresentAll",
            "hashtableMergeAll",
            "hashtableMergeInnerCounted",
            "hashtableReplaceAllSingleAndNull",
            "hashtableReplaceAllMultiCounted",
            "hashtableViewsRemoveIfSingle",
            "identityMapComputeAndIf",
            "identityMapMergeThrowsMutate",
            "identityMapInnerCounted",
            "identityMapReplaceAllSingleAndMulti",
            "identityMapReplaceAllMultiCounted",
            "identityMapViewsRemoveIfSingle",
            "weakHashMapComputeAndIf",
            "weakHashMapMergeThrowsMutate",
            "weakHashMapInnerCounted",
            "weakHashMapReplaceAllSingle",
            "weakHashMapReplaceAllMultiCounted",
            "weakHashMapViewsRemoveIfSingle",
            "chmComputeAndIf",
            "chmMergeAndThrows",
            "chmMutateSameKey",
            "chmMutateAbsentSameKey",
            "chmInnerCounted",
            "chmReplaceAllSingleAndNull",
            "chmReplaceAllMultiCounted",
            "chmViewsRemoveIfSingle",
            "enumMapComputeAndIf",
            "enumMapMergeAndReplaceAll",
            "enumMapThrowsMutate",
            "enumMapInnerCounted",
            "enumMapViewsRemoveIf",
            "methodRefsAcrossMaps",
        };
        for (String name : methods) {
            String out = (String) Probe.class.getMethod(name).invoke(null);
            System.out.println(name + "=" + out);
        }
    }
}
