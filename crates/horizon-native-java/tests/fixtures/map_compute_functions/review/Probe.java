package demo;

import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.*;

public class Probe {
    static String ex(Throwable t) { return t.getClass().getSimpleName() + ":" + t.getMessage(); }
    static Map<String, Integer> hm() { Map<String, Integer> m = new HashMap<>(); m.put("a", 1); m.put("b", 2); m.put("c", 3); return m; }

    public static String lhmAccessOrderCompute() {
        Map<String, Integer> m = new LinkedHashMap<>(16, 0.75f, true); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        m.compute("a", (k, v) -> v + 10); return m.toString();
    }
    public static String lhmAccessOrderMerge() {
        Map<String, Integer> m = new LinkedHashMap<>(16, 0.75f, true); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        m.merge("b", 5, Integer::sum); return m.toString();
    }
    public static String lhmAccessOrderComputeIfAbsentPresent() {
        Map<String, Integer> m = new LinkedHashMap<>(16, 0.75f, true); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        m.computeIfAbsent("a", k -> 99); return m.toString();
    }
    public static String hmComputeIfAbsentMutates() {
        Map<String, Integer> m = hm();
        try { m.computeIfAbsent("z", k -> { m.put("y", 7); return 9; }); return "no throw " + m; } catch (Exception e) { return ex(e) + " " + m; }
    }
    public static String hmMergeNullValue() {
        Map<String, Integer> m = hm();
        try { m.merge("a", null, Integer::sum); return "no throw"; } catch (Exception e) { return ex(e) + " " + m; }
    }
    public static String hmComputeThrows() {
        Map<String, Integer> m = hm();
        try { m.compute("a", (k, v) -> { throw new IllegalStateException("boom"); }); return "no throw"; } catch (Exception e) { return ex(e) + " " + m + " " + m.get("a"); }
    }
    public static String hmReplaceAllThrowsMidway() {
        Map<String, Integer> m = new LinkedHashMap<>(); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        try { m.replaceAll((k, v) -> { if (k.equals("b")) throw new IllegalStateException("mid"); return v * 10; }); return "no throw"; } catch (Exception e) { return ex(e) + " " + m; }
    }
    public static String lhmKeySetRemoveIfThrowsMidway() {
        Map<String, Integer> m = new LinkedHashMap<>(); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        try { m.keySet().removeIf(k -> { if (k.equals("c")) throw new IllegalStateException("mid"); return true; }); return "no throw"; } catch (Exception e) { return ex(e) + " " + m; }
    }
    public static String treeMapComparatorComputeInsert() {
        Map<String, Integer> m = new TreeMap<>(Comparator.reverseOrder()); m.put("a", 1); m.put("c", 3);
        m.compute("b", (k, v) -> 2); return m.toString();
    }
    public static String treeMapComputeIfAbsentMutates() {
        Map<String, Integer> m = new TreeMap<>(); m.put("a", 1);
        try { m.computeIfAbsent("b", k -> { m.put("c", 3); return 2; }); return "no throw " + m; } catch (Exception e) { return ex(e) + " " + m; }
    }
    public static String hmEntrySetRemoveIfSetValue() {
        Map<String, Integer> m = new LinkedHashMap<>(); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        m.entrySet().removeIf(e -> { e.setValue(e.getValue() * 100); return e.getKey().equals("b"); }); return m.toString();
    }
    public static String hmIteratorSurvivesComputeOnExisting() {
        Map<String, Integer> m = new LinkedHashMap<>(); m.put("a", 1); m.put("b", 2);
        Iterator<String> it = m.keySet().iterator(); it.next();
        m.compute("a", (k, v) -> v + 1);
        try { return it.next() + " " + m; } catch (Exception e) { return ex(e); }
    }
    public static String hmIteratorDiesAfterComputeRemove() {
        Map<String, Integer> m = new LinkedHashMap<>(); m.put("a", 1); m.put("b", 2);
        Iterator<String> it = m.keySet().iterator(); it.next();
        m.compute("a", (k, v) -> null);
        try { return it.next() + " " + m; } catch (Exception e) { return ex(e) + " " + m; }
    }
    public static String hmComputeIfPresentOnNullValue() {
        Map<String, Integer> m = new HashMap<>(); m.put("a", null);
        int[] calls = {0};
        Integer r = m.computeIfPresent("a", (k, v) -> { calls[0]++; return 5; });
        return r + " calls=" + calls[0] + " " + m;
    }
    public static String hmMergeAbsentNoCall() {
        Map<String, Integer> m = hm(); int[] calls = {0};
        m.merge("q", 4, (a, b) -> { calls[0]++; return a + b; });
        return "calls=" + calls[0] + " " + m.get("q") + " size=" + m.size();
    }
    public static String chmComputeIfAbsentNull() {
        Map<String, Integer> m = new ConcurrentHashMap<>(); m.put("a", 1);
        Integer r = m.computeIfAbsent("b", k -> null); return r + " " + m + " " + m.containsKey("b");
    }
    public static String enumMapComputeNullKey() {
        // A captured universe lets this row reach the null-key operation.
        Map<java.util.concurrent.TimeUnit, Integer> m = new EnumMap<>(java.util.concurrent.TimeUnit.class);
        try { m.compute(null, (k, v) -> 1); return "no throw"; } catch (Exception e) { return ex(e); }
    }
    public static String hashtableComputeIfAbsentNullKey() {
        Map<String, Integer> m = new Hashtable<>();
        try { m.computeIfAbsent(null, k -> 1); return "no throw"; } catch (Exception e) { return ex(e); }
    }
    public static String hmMergeRemoveThenSize() {
        Map<String, Integer> m = hm();
        m.merge("a", 1, (x, y) -> null); return m.size() + " " + m.containsKey("a");
    }
    public static String treeMapValuesRemoveIf() {
        TreeMap<String, Integer> m = new TreeMap<>(); m.put("a", 1); m.put("b", 2); m.put("c", 3);
        m.values().removeIf(v -> v % 2 == 1); return m + " first=" + m.firstKey();
    }
    public static String hmComputeReturnSameObjectKeepsIdentity() {
        Map<String, List<String>> m = new HashMap<>(); List<String> l = new ArrayList<>(); m.put("k", l);
        m.compute("k", (k, v) -> { v.add("x"); return v; }); return String.valueOf(m.get("k") == l) + " " + l;
    }
    public static String hmComputeIfAbsentListAppend() {
        Map<String, List<Integer>> m = new HashMap<>();
        for (int i = 0; i < 4; i++) m.computeIfAbsent(i % 2 == 0 ? "even" : "odd", k -> new ArrayList<>()).add(i);
        return new TreeMap<>(m).toString();
    }

    public static void main(String[] a) throws Exception {
        for (java.lang.reflect.Method m : Probe.class.getDeclaredMethods())
            if (m.getParameterCount() == 0 && m.getReturnType() == String.class && java.lang.reflect.Modifier.isPublic(m.getModifiers()))
                System.out.println(m.getName() + "=" + m.invoke(null));
    }
}
