package demo;

import java.util.*;

public final class Probe {
    static LinkedHashMap<String, Integer> map() {
        var m = new LinkedHashMap<String, Integer>(16, .75f, true);
        m.put("a", 1);
        m.put("b", 2);
        m.put("c", 3);
        return m;
    }

    public static String selfPutAll() {
        var m = map();
        try { m.putAll(m); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    public static String unmodifiableSelfPutAll() {
        var m = map();
        try { m.putAll(Collections.unmodifiableMap(m)); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    public static String synchronizedSelfPutAll() {
        var m = map();
        try { m.putAll(Collections.synchronizedMap(m)); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    public static String nestedSelfPutAll() {
        var m = map();
        var source = Collections.unmodifiableMap(Collections.synchronizedMap(m));
        try { m.putAll(source); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    public static String independentCopyPutAll() {
        var m = map();
        var source = new LinkedHashMap<>(m);
        try { m.putAll(source); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    public static String singleSelfPutAll() {
        var m = new LinkedHashMap<String, Integer>(16, .75f, true);
        m.put("a", 1);
        try { m.putAll(m); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    public static String insertionSelfPutAll() {
        var m = new LinkedHashMap<String, Integer>();
        m.put("a", 1); m.put("b", 2); m.put("c", 3);
        try { m.putAll(m); return "ok|" + m; }
        catch (ConcurrentModificationException e) { return "CME|" + m; }
    }

    static final class Lru extends LinkedHashMap<String, Integer> {
        Lru() { super(16, .75f, true); }
        @Override protected boolean removeEldestEntry(Map.Entry<String, Integer> entry) {
            return size() > 2;
        }
    }

    public static Map<String, Integer> makeLru() {
        var m = new Lru();
        m.put("a", 1); m.put("b", 2); m.get("a"); m.put("c", 3);
        return m;
    }

    public static Map<String, Integer> makeLruPutIfAbsent() {
        var m = new Lru();
        m.putIfAbsent("a", 1); m.putIfAbsent("b", 2); m.get("a"); m.putIfAbsent("c", 3);
        return m;
    }

    public static Map<String, Integer> makeLruPutAll() {
        var m = new Lru();
        var source = new LinkedHashMap<String, Integer>();
        source.put("a", 1); source.put("b", 2); source.put("c", 3);
        m.putAll(source);
        return m;
    }

    public static String readMap(Map<String, Integer> m) { return m.toString(); }
    public static String readSize(Map<String, Integer> m) { return "size=" + m.size(); }
    public static String readEntries(Map<String, Integer> m) { return m.entrySet().toString(); }

    public static void main(String[] args) throws Exception {
        for (String method : new String[] { "selfPutAll", "unmodifiableSelfPutAll",
                "synchronizedSelfPutAll", "nestedSelfPutAll", "independentCopyPutAll",
                "singleSelfPutAll", "insertionSelfPutAll" }) {
            System.out.println(method + "=" + Probe.class.getMethod(method).invoke(null));
        }
        Map<String, Integer> lru = makeLru();
        System.out.println("lruRead=" + readMap(lru));
        System.out.println("lruSize=" + readSize(lru));
        System.out.println("lruEntries=" + readEntries(lru));
        Map<String, Integer> absent = makeLruPutIfAbsent();
        System.out.println("lruAbsentRead=" + readMap(absent));
        System.out.println("lruAbsentSize=" + readSize(absent));
        System.out.println("lruAbsentEntries=" + readEntries(absent));
        Map<String, Integer> all = makeLruPutAll();
        System.out.println("lruAllRead=" + readMap(all));
        System.out.println("lruAllSize=" + readSize(all));
        System.out.println("lruAllEntries=" + readEntries(all));
    }
}
