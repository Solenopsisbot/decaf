package demo;

import java.util.*;
import java.util.concurrent.*;
import java.util.function.*;

public class Round4Probe {
    enum Color { RED, GREEN, BLUE }

    static int countedVal() {
        return Runtime.getRuntime().freeMemory() >= 0L ? 99 : 0;
    }

    static Map<String, Integer> taintedMap() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        m.compute("a", (k, v) -> countedVal());
        return m;
    }

    static class WPlain extends WeakHashMap<String, Integer> {}
    static class HtPlain extends Hashtable<String, Integer> {}
    static class CPlain extends ConcurrentHashMap<String, Integer> {}
    static class EPlain extends EnumMap<Color, Integer> {
        EPlain() { super(Color.class); }
    }
    static class WPut extends WeakHashMap<String, Integer> {
        @Override public Integer put(String k, Integer v) { return super.put(k, v + 1); }
    }
    static class WGet extends WeakHashMap<String, Integer> {
        @Override public Integer get(Object k) { Integer v = super.get(k); return v == null ? 100 : v + 1000; }
    }
    static class WRemove extends WeakHashMap<String, Integer> {
        @Override public Integer remove(Object k) { return null; }
    }
    static class EPut extends EnumMap<Color, Integer> {
        EPut() { super(Color.class); }
        @Override public Integer put(Color k, Integer v) { return super.put(k, v + 1); }
    }
    static class IPut extends IdentityHashMap<String, Integer> {
        @Override public Integer put(String k, Integer v) { return super.put(k, v + 1); }
    }
    static class Lru extends LinkedHashMap<String, Integer> {
        @Override protected boolean removeEldestEntry(Map.Entry<String, Integer> e) { return size() > 2; }
    }
    static class HPut extends HashMap<String, Integer> {
        int puts;
        @Override public Integer put(String k, Integer v) { puts++; return super.put(k, v); }
    }

    // ---- Item 1: tainted map read through enclosing collection ----
    public static String enclosingListToString() {
        List<Object> l = new ArrayList<>();
        l.add(taintedMap());
        return l.toString();
    }

    public static String enclosingListConcat() {
        List<Object> l = new ArrayList<>();
        l.add(taintedMap());
        return "x" + l;
    }

    public static String enclosingTreeMapValueToString() {
        Map<String, Object> t = new TreeMap<>();
        t.put("m", taintedMap());
        return t.toString();
    }

    public static String enclosingListHashCode() {
        List<Object> l = new ArrayList<>();
        l.add(taintedMap());
        return "" + l.hashCode();
    }

    public static String enclosingHashSetAddTainted() {
        Map<String, Integer> o = new HashMap<>();
        o.put("a", 99);
        Set<Object> s = new HashSet<>();
        s.add(o);
        boolean added = s.add(taintedMap());
        return added + "|" + s.size();
    }

    public static String enclosingHashMapValueBeforeTaint() {
        Map<String, Integer> m = new HashMap<>();
        m.put("a", 1);
        Map<String, Object> outer = new HashMap<>();
        outer.put("m", m);
        m.merge("a", 1, (x, y) -> countedVal());
        return outer.toString();
    }

    public static String enclosingNestedListToString() {
        List<Object> inner = new ArrayList<>();
        inner.add(taintedMap());
        List<Object> outer = new ArrayList<>();
        outer.add(inner);
        return outer.toString();
    }

    public static String enclosingListCopyOf() {
        List<Object> l = new ArrayList<>();
        l.add(taintedMap());
        return List.copyOf(l).toString();
    }

    public static String enclosingListEquals() {
        Map<String, Integer> o = new HashMap<>();
        o.put("a", 1);
        List<Object> l = new ArrayList<>();
        l.add(taintedMap());
        List<Object> other = new ArrayList<>();
        other.add(o);
        return "" + l.equals(other);
    }

    // ---- Item 2: single-entry Hashtable/WeakHashMap/IdentityHashMap view removeIf ----
    public static String singleEntryHashtableRemoveIfMutateFalse() {
        Map<String, Integer> m = new Hashtable<>();
        m.put("a", 1);
        try {
            boolean r = m.keySet().removeIf(x -> { if (x.equals("a")) m.put("c", 2); return false; });
            return r + "|" + m.size();
        } catch (ConcurrentModificationException e) {
            return "CME|" + m.size();
        }
    }

    public static String singleEntryWeakHashMapRemoveIfMutateFalse() {
        Map<String, Integer> m = new WeakHashMap<>();
        m.put("a", 1);
        try {
            boolean r = m.keySet().removeIf(x -> { if (x.equals("a")) m.put("b", 2); return false; });
            return r + "|" + m.size();
        } catch (ConcurrentModificationException e) {
            return "CME|" + m.size();
        }
    }

    public static String singleEntryIdentityHashMapRemoveIfMutateFalse() {
        Map<String, Integer> m = new IdentityHashMap<>();
        m.put("a", 1);
        try {
            boolean r = m.keySet().removeIf(x -> { if (x.equals("a")) m.put("b", 2); return false; });
            return r + "|" + m.size();
        } catch (ConcurrentModificationException e) {
            return "CME|" + m.size();
        }
    }

    public static String singleEntryWeakHashMapRemoveIfNoMutate() {
        Map<String, Integer> m = new WeakHashMap<>();
        m.put("a", 1);
        boolean r1 = m.keySet().removeIf(x -> { m.put("a", 5); return false; });
        boolean r2 = m.keySet().removeIf(x -> x.equals("a"));
        return r1 + "|" + r2 + "|" + m.size();
    }

    // ---- Item 4: plain jar subclasses without overrides ----
    public static String plainWeakHashMapSubclassExact() {
        WPlain m = new WPlain();
        m.put("a", 1);
        Integer r1 = m.compute("a", (k, v) -> v + 1);
        Integer r2 = m.computeIfPresent("a", (k, v) -> v + 1);
        Integer r3 = m.merge("a", 5, Integer::sum);
        m.replaceAll((k, v) -> v * 2);
        Integer r4 = m.computeIfAbsent("b", k -> 7);
        WPlain one = new WPlain();
        one.put("x", 1);
        boolean rem = one.keySet().removeIf(k -> k.equals("x"));
        return r1 + "," + r2 + "," + r3 + "," + r4 + "|" + m.get("a") + "," + m.get("b") + "|" + rem + "," + one.size();
    }

    public static String plainHashtableSubclassExact() {
        HtPlain m = new HtPlain();
        m.put("a", 1);
        Integer r1 = m.compute("a", (k, v) -> v + 1);
        Integer r2 = m.merge("a", 5, Integer::sum);
        return r1 + "," + r2 + "|" + m.get("a") + "|" + m.size();
    }

    public static String plainConcurrentHashMapSubclassExact() {
        CPlain m = new CPlain();
        m.put("a", 1);
        Integer r1 = m.compute("a", (k, v) -> v + 1);
        Integer r2 = m.merge("a", 5, Integer::sum);
        return r1 + "," + r2 + "|" + m.get("a") + "|" + m.size();
    }

    public static String plainEnumMapSubclassExact() {
        EPlain m = new EPlain();
        m.put(Color.BLUE, 1);
        m.put(Color.RED, 2);
        Integer r1 = m.compute(Color.RED, (k, v) -> v + 1);
        Integer r2 = m.merge(Color.BLUE, 5, Integer::sum);
        Integer r3 = m.computeIfAbsent(Color.GREEN, k -> 9);
        m.replaceAll((k, v) -> v * 10);
        return r1 + "," + r2 + "," + r3 + "|" + m.toString();
    }

    // ---- Item 5: jar subclasses overriding virtual hooks ----
    public static String weakPutOverrideMergeAbsent() {
        WPut m = new WPut();
        m.merge("a", 10, Integer::sum);
        return "" + m.get("a");
    }

    public static String weakPutOverrideMergePresentNullOld() {
        WPut m = new WPut();
        m.put("a", 1);
        m.merge("b", 10, Integer::sum);
        return m.get("a") + "|" + m.get("b");
    }

    public static String weakGetOverrideCompute() {
        WGet m = new WGet();
        m.put("a", 1);
        Integer r = m.compute("a", (k, v) -> v + 1);
        return r + "|" + m.size();
    }

    public static String weakRemoveOverrideCompute() {
        WRemove m = new WRemove();
        m.put("a", 1);
        m.compute("a", (k, v) -> null);
        return "" + m.size();
    }

    public static String enumPutOverrideMergeAbsent() {
        EPut m = new EPut();
        m.merge(Color.RED, 10, Integer::sum);
        return "" + m.get(Color.RED);
    }

    public static String identityPutOverrideComputeAndMerge() {
        IPut m = new IPut();
        m.merge("a", 10, Integer::sum);
        m.compute("b", (k, v) -> 20);
        m.computeIfAbsent("c", k -> 30);
        return m.get("a") + "|" + m.get("b") + "|" + m.get("c");
    }

    public static String lruRemoveEldestCompute() {
        Lru m = new Lru();
        m.compute("a", (k, v) -> 1);
        m.compute("b", (k, v) -> 2);
        m.compute("c", (k, v) -> 3);
        return m.size() + "|" + m.toString();
    }

    public static String hashMapPutOverrideComputeExact() {
        HPut m = new HPut();
        m.put("a", 1);
        m.puts = 0;
        m.compute("b", (k, v) -> 2);
        m.merge("c", 3, Integer::sum);
        m.computeIfAbsent("d", k -> 4);
        return m.puts + "|" + m.size() + "|" + m.get("b") + "," + m.get("c") + "," + m.get("d");
    }

    public static void main(String[] args) throws Exception {
        String[] methods = {
            "enclosingListToString",
            "enclosingListConcat",
            "enclosingTreeMapValueToString",
            "enclosingListHashCode",
            "enclosingHashSetAddTainted",
            "enclosingHashMapValueBeforeTaint",
            "enclosingNestedListToString",
            "enclosingListCopyOf",
            "enclosingListEquals",
            "singleEntryHashtableRemoveIfMutateFalse",
            "singleEntryWeakHashMapRemoveIfMutateFalse",
            "singleEntryIdentityHashMapRemoveIfMutateFalse",
            "singleEntryWeakHashMapRemoveIfNoMutate",
            "plainWeakHashMapSubclassExact",
            "plainHashtableSubclassExact",
            "plainConcurrentHashMapSubclassExact",
            "plainEnumMapSubclassExact",
            "weakPutOverrideMergeAbsent",
            "weakPutOverrideMergePresentNullOld",
            "weakGetOverrideCompute",
            "weakRemoveOverrideCompute",
            "enumPutOverrideMergeAbsent",
            "identityPutOverrideComputeAndMerge",
            "lruRemoveEldestCompute",
            "hashMapPutOverrideComputeExact",
        };
        for (String name : methods) {
            String out = (String) Round4Probe.class.getMethod(name).invoke(null);
            System.out.println(name + "=" + out);
        }
    }
}
