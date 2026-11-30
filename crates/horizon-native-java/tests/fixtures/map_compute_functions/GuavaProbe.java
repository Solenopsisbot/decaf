package demo;

import com.google.common.collect.HashBiMap;
import com.google.common.collect.ImmutableMap;
import com.google.common.collect.Maps;
import java.util.*;
import java.util.concurrent.ConcurrentMap;
import java.util.function.BiFunction;
import java.util.function.Function;
import java.util.function.Predicate;

public final class GuavaProbe {
    static final class AddBiFn implements BiFunction<String, Integer, Integer> {
        final int delta;
        AddBiFn(int delta) { this.delta = delta; }
        @Override public Integer apply(String k, Integer v) { return (v == null ? 0 : v) + delta; }
    }

    static final class NullBiFn implements BiFunction<String, Integer, Integer> {
        @Override public Integer apply(String k, Integer v) { return null; }
    }

    static final class ConstFn implements Function<String, Integer> {
        final int value;
        ConstFn(int value) { this.value = value; }
        @Override public Integer apply(String k) { return value; }
    }

    static final class MergeAddBiFn implements BiFunction<Integer, Integer, Integer> {
        @Override public Integer apply(Integer a, Integer b) { return a + b; }
    }

    static final class EqualsPred<T> implements Predicate<T> {
        final T target;
        EqualsPred(T target) { this.target = target; }
        @Override public boolean test(T t) { return Objects.equals(t, target); }
    }

    public static String hashBiMapComputeAndMerge() {
        HashBiMap<String, Integer> m = HashBiMap.create();
        m.put("a", 1);
        Integer c1 = m.compute("a", new AddBiFn(10));
        Integer c2 = m.compute("a", new NullBiFn());
        Integer a1 = m.computeIfAbsent("b", new ConstFn(5));
        Integer p1 = m.computeIfPresent("b", (k, v) -> v + 2);
        Integer m1 = m.merge("b", 3, new MergeAddBiFn());
        return c1 + "," + c2 + "," + a1 + "," + p1 + "," + m1
            + "|" + m.size() + "|" + m.get("b") + "|" + m.inverse().get(10) + "|" + m.toString();
    }

    public static String hashBiMapComputeInnerCounted() {
        HashBiMap<String, Integer> m = HashBiMap.create();
        m.put("a", 1);
        Integer r = m.compute("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.inverse().get(1) + "|" + m.toString();
    }

    public static String hashBiMapReplaceAllCounted() {
        HashBiMap<String, Integer> m = HashBiMap.create();
        m.put("a", 1); m.put("b", 2);
        m.replaceAll(new AddBiFn(10));
        return m.size() + "|" + m.get("a") + "|" + m.inverse().get(11);
    }

    public static String hashBiMapViewRemoveIfCounted() {
        HashBiMap<String, Integer> m = HashBiMap.create();
        m.put("a", 1); m.put("b", 2);
        boolean r = m.keySet().removeIf(new EqualsPred<String>("a"));
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.inverse().get(1);
    }

    public static String immutableMapRefuses() {
        Map<String, Integer> m = ImmutableMap.of("a", 1);
        String e1 = "none", e2 = "none", e3 = "none", e4 = "none", e5 = "none", e6 = "none";
        try { m.compute("a", new AddBiFn(1)); } catch (UnsupportedOperationException e) { e1 = "UOE"; }
        try { m.computeIfAbsent("b", new ConstFn(2)); } catch (UnsupportedOperationException e) { e2 = "UOE"; }
        try { m.computeIfPresent("a", new AddBiFn(1)); } catch (UnsupportedOperationException e) { e3 = "UOE"; }
        try { m.merge("a", 1, new MergeAddBiFn()); } catch (UnsupportedOperationException e) { e4 = "UOE"; }
        try { m.replaceAll(new AddBiFn(1)); } catch (UnsupportedOperationException e) { e5 = "UOE"; }
        try { m.keySet().removeIf(new EqualsPred<String>("a")); } catch (UnsupportedOperationException e) { e6 = "UOE"; }
        return e1 + "," + e2 + "," + e3 + "," + e4 + "," + e5 + "," + e6
            + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String mapsNewConcurrentMapCompute() {
        ConcurrentMap<String, Integer> m = Maps.newConcurrentMap();
        m.put("a", 1);
        Integer c1 = m.compute("a", new AddBiFn(10));
        Integer c2 = m.compute("a", new NullBiFn());
        Integer a1 = m.computeIfAbsent("a", new ConstFn(5));
        Integer p1 = m.computeIfPresent("a", (k, v) -> v + 2);
        Integer m1 = m.merge("a", 3, new MergeAddBiFn());
        return c1 + "," + c2 + "," + a1 + "," + p1 + "," + m1
            + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static String mapsNewConcurrentMapInnerCounted() {
        ConcurrentMap<String, Integer> m = Maps.newConcurrentMap();
        m.put("a", 1);
        Integer r = m.compute("a", (k, v) -> Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0);
        return r + "|" + m.size() + "|" + m.get("a") + "|" + m.toString() + "|" + m.entrySet();
    }

    public static void main(String[] args) throws Exception {
        String[] methods = {
            "hashBiMapComputeAndMerge",
            "hashBiMapComputeInnerCounted",
            "hashBiMapReplaceAllCounted",
            "hashBiMapViewRemoveIfCounted",
            "immutableMapRefuses",
            "mapsNewConcurrentMapCompute",
            "mapsNewConcurrentMapInnerCounted",
        };
        for (String name : methods) {
            String out = (String) GuavaProbe.class.getMethod(name).invoke(null);
            System.out.println(name + "=" + out);
        }
    }
}
