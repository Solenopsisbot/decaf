package demo;

import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.BiFunction;
import java.util.function.Function;

public final class NullArgProbe {
    public enum EKey { A, B }

    // ==================== 1. HashMap ====================

    public static String hashMapNullArgs() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok";
        try { m.compute("a", null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, (x, y) -> x + y); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 2, null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + m.size() + "|" + m.toString();
    }

    // ==================== 2. LinkedHashMap ====================

    public static String linkedHashMapNullArgs() {
        Map<String, Integer> m = new LinkedHashMap<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok";
        try { m.compute("a", null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, (x, y) -> x + y); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 2, null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + m.size() + "|" + m.toString();
    }

    // ==================== 3. TreeMap ====================

    public static String treeMapEmptyNullKeys() {
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok";
        TreeMap<String, Integer> m1 = new TreeMap<>();
        try { m1.compute(null, (k, v) -> 1); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        TreeMap<String, Integer> m2 = new TreeMap<>();
        try { m2.computeIfAbsent(null, k -> 1); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        TreeMap<String, Integer> m3 = new TreeMap<>();
        try { m3.computeIfPresent(null, (k, v) -> 1); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        TreeMap<String, Integer> m4 = new TreeMap<>();
        try { m4.merge(null, 1, Integer::sum); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        TreeMap<String, Integer> m5 = new TreeMap<>();
        c5 = String.valueOf(m5.compute(null, (k, v) -> null));
        TreeMap<String, Integer> m6 = new TreeMap<>();
        c6 = String.valueOf(m6.computeIfAbsent(null, k -> null));
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6;
    }

    public static String treeMapNonEmptyNullArgs() {
        TreeMap<String, Integer> m = new TreeMap<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok", c8 = "ok", c9 = "ok", c10 = "ok", c11 = "ok";
        try { m.compute(null, (k, v) -> 1); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.compute("a", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent(null, k -> 1); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent(null, (k, v) -> 1); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(null, 1, Integer::sum); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, Integer::sum); } catch (Exception e) { c8 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 1, null); } catch (Exception e) { c9 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c10 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c11 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + c8 + "|" + c9 + "|" + c10 + "|" + c11 + "|" + m.size() + "|" + m.toString();
    }

    // ==================== 4. Hashtable ====================

    public static String hashtableNullKeysAndFns() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok", c8 = "ok", c9 = "ok", c10 = "ok", c11 = "ok", c12 = "ok";
        try { m.compute(null, (k, v) -> 1); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.compute("a", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.compute(null, null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent(null, k -> 1); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent(null, null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent(null, (k, v) -> 1); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c8 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent(null, null); } catch (Exception e) { c9 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(null, 1, Integer::sum); } catch (Exception e) { c10 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 1, null); } catch (Exception e) { c11 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(null, 1, null); } catch (Exception e) { c12 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + c8 + "|" + c9 + "|" + c10 + "|" + c11 + "|" + c12 + "|" + m.size() + "|" + m.toString();
    }

    public static String hashtableMergeNullValAndReplaceAllNull() {
        Hashtable<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        Integer r1 = m.merge("absent", null, (x, y) -> 9);
        Integer r2 = m.merge("a", null, (x, y) -> (x == null ? 0 : x) + (y == null ? 10 : y));
        String c1 = "ok", c2 = "ok", c3 = "ok";
        try { m.replaceAll(null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll((k, v) -> null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return r1 + "|" + r2 + "|" + c1 + "|" + c2 + "|" + c3 + "|" + m.size() + "|" + m.get("a") + "|" + m.toString();
    }

    // ==================== 5. IdentityHashMap ====================

    public static String identityHashMapNullArgs() {
        Map<String, Integer> m = new IdentityHashMap<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok";
        try { m.compute("a", null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, Integer::sum); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 2, null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + m.size() + "|" + m.toString();
    }

    // ==================== 6. WeakHashMap ====================

    public static String weakHashMapNullArgs() {
        Map<String, Integer> m = new WeakHashMap<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok";
        try { m.compute("a", null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, Integer::sum); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 2, null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + m.size() + "|" + m.toString();
    }

    // ==================== 7. ConcurrentHashMap & Properties ====================

    public static String concurrentHashMapNullArgs() {
        ConcurrentHashMap<String, Integer> m = new ConcurrentHashMap<>();
        m.put("a", 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok", c8 = "ok", c9 = "ok", c10 = "ok", c11 = "ok", c12 = "ok";
        try { m.compute(null, (k, v) -> 1); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.compute("a", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent(null, k -> 1); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent("b", null); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent(null, (k, v) -> 1); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfPresent("a", null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(null, 1, Integer::sum); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", null, Integer::sum); } catch (Exception e) { c8 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge("a", 1, null); } catch (Exception e) { c9 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c10 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll((k, v) -> null); } catch (Exception e) { c11 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c12 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + c8 + "|" + c9 + "|" + c10 + "|" + c11 + "|" + c12 + "|" + m.size() + "|" + m.toString();
    }

    public static String propertiesNullArgs() {
        Properties p = new Properties();
        p.put("a", "1");
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok";
        try { p.compute(null, (k, v) -> "1"); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { p.compute("a", null); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { p.computeIfAbsent(null, k -> "1"); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { p.merge("a", null, (x, y) -> "2"); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { p.replaceAll(null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { p.replaceAll((k, v) -> null); } catch (Exception e) { c6 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + p.size() + "|" + p.toString();
    }

    // ==================== 8. EnumMap ====================

    public static String enumMapNullKeysAndFns() {
        EnumMap<EKey, Integer> m = new EnumMap<>(EKey.class);
        m.put(EKey.A, 1);
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok", c8 = "ok", c9 = "ok", c10 = "ok", c11 = "ok", c12 = "ok", c13 = "ok", c14 = "ok";
        try { m.put(null, 1); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.compute(null, (k, v) -> 1); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        c3 = String.valueOf(m.compute(null, (k, v) -> null));
        try { m.compute(EKey.A, null); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.computeIfAbsent(null, k -> 1); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        c6 = String.valueOf(m.computeIfAbsent(null, k -> null));
        try { m.computeIfAbsent(EKey.B, null); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        c8 = String.valueOf(m.computeIfPresent(null, (k, v) -> 1));
        try { m.computeIfPresent(EKey.A, null); } catch (Exception e) { c9 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(null, 1, Integer::sum); } catch (Exception e) { c10 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(EKey.A, null, Integer::sum); } catch (Exception e) { c11 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.merge(EKey.A, 1, null); } catch (Exception e) { c12 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.replaceAll(null); } catch (Exception e) { c13 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { m.keySet().removeIf(null); } catch (Exception e) { c14 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + c8 + "|" + c9 + "|" + c10 + "|" + c11 + "|" + c12 + "|" + c13 + "|" + c14 + "|" + m.size() + "|" + m.toString();
    }

    // ==================== 9. SetFromMap, Map.entry/copyOf, Immutable views ====================

    public static String setFromMapAndImmutableViewNullArgs() {
        String c1 = "ok", c2 = "ok", c3 = "ok", c4 = "ok", c5 = "ok", c6 = "ok", c7 = "ok", c8 = "ok", c9 = "ok", c10 = "ok";
        try { Collections.newSetFromMap(new HashMap<String, Boolean>()).removeIf(null); } catch (Exception e) { c1 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Map.entry(null, 1); } catch (Exception e) { c2 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Map.entry("a", null); } catch (Exception e) { c3 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Map.Entry.copyOf(null); } catch (Exception e) { c4 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Map.of("a", 1).keySet().removeIf(null); } catch (Exception e) { c5 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        c6 = String.valueOf(Map.of("a", 1).keySet().removeIf(k -> false));
        try { Map.of("a", 1).keySet().removeIf(k -> true); } catch (Exception e) { c7 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Map.of("a", 1).entrySet().removeIf(null); } catch (Exception e) { c8 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Collections.singletonMap("a", 1).keySet().removeIf(null); } catch (Exception e) { c9 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        try { Collections.emptyMap().keySet().removeIf(null); } catch (Exception e) { c10 = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        return c1 + "|" + c2 + "|" + c3 + "|" + c4 + "|" + c5 + "|" + c6 + "|" + c7 + "|" + c8 + "|" + c9 + "|" + c10;
    }

    public static void main(String[] args) throws Exception {
        String[] methods = {
            "hashMapNullArgs",
            "linkedHashMapNullArgs",
            "treeMapEmptyNullKeys",
            "treeMapNonEmptyNullArgs",
            "hashtableNullKeysAndFns",
            "hashtableMergeNullValAndReplaceAllNull",
            "identityHashMapNullArgs",
            "weakHashMapNullArgs",
            "concurrentHashMapNullArgs",
            "propertiesNullArgs",
            "enumMapNullKeysAndFns",
            "setFromMapAndImmutableViewNullArgs",
        };
        for (String name : methods) {
            String out = (String) NullArgProbe.class.getMethod(name).invoke(null);
            System.out.println(name + "=" + out);
        }
    }
}
