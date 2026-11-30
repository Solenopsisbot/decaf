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

    public static String hashBiMapNullArgsAndDuplicateValue() {
        HashBiMap<String, Integer> m = HashBiMap.create();
        m.put("a", 1);
        m.put("b", 2);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok", c8 = "ok", c9 = "ok", c10 = "ok";
        try { m.compute("a", null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("c", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, new MergeAddBiFn()); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 1, null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.inverse().replaceAll(null); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c8 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.compute("b", (k, v) -> 1); } catch (Exception e) { c9 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { ImmutableMap.of("a", 1).keySet().removeIf(null); } catch (Exception e) { c10 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + c8 + "|" + c9 + "|" + c10
            + "|" + m.size() + "|" + m.get("b");
    }

    public static String hashBiMapInverseOrderAndDuplicateKey() {
        HashBiMap<String, Integer> m1 = HashBiMap.create();
        m1.put("a", 1); m1.put("b", 2);
        m1.inverse().put(1, "ax");
        String sPut = m1.toString() + "|" + m1.inverse().toString() + "|" + m1.keySet().iterator().next();

        HashBiMap<String, Integer> m2 = HashBiMap.create();
        m2.put("a", 1); m2.put("b", 2);
        m2.inverse().compute(1, (k, v) -> v + "x");
        String sCompute = m2.toString() + "|" + m2.keySet().iterator().next();

        HashBiMap<String, Integer> m3 = HashBiMap.create();
        m3.put("a", 1); m3.put("b", 2);
        m3.inverse().merge(1, "q", (o, n) -> o + n);
        String sMerge = m3.toString();

        HashBiMap<String, Integer> m4 = HashBiMap.create();
        m4.put("a", 1); m4.put("b", 2);
        m4.inverse().computeIfPresent(1, (k, v) -> v + "x");
        String sCip = m4.toString();

        HashBiMap<String, Integer> m5 = HashBiMap.create();
        m5.put("a", 1); m5.put("b", 2);
        String dupMsg = "ok";
        try {
            m5.inverse().put(1, "b");
        } catch (IllegalArgumentException e) {
            dupMsg = e.getClass().getSimpleName() + ":" + e.getMessage();
        }
        m5.inverse().forcePut(1, "b");
        String sForce = m5.toString() + "|" + m5.inverse().toString();

        return sPut + "||" + sCompute + "||" + sMerge + "||" + sCip + "||" + dupMsg + "||" + sForce;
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
            "hashBiMapNullArgsAndDuplicateValue",
            "hashBiMapInverseOrderAndDuplicateKey",
        };
        for (String name : methods) {
            String out = (String) GuavaProbe.class.getMethod(name).invoke(null);
            System.out.println(name + "=" + out);
        }
    }
}
