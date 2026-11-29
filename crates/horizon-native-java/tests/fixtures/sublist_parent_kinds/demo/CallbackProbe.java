package demo;

import java.util.*;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.stream.Stream;

public class CallbackProbe {
    static List<String> parent(int kind) {
        List<String> base = List.of("a", "b", "c", "d", "e");
        switch (kind) {
            case 0: return new ArrayList<>(base);
            case 1: return new LinkedList<>(base);
            case 2: return new Vector<>(base);
            case 3: return new CopyOnWriteArrayList<>(base);
            case 4: return Arrays.asList(base.toArray(new String[0]));
            case 5: return Collections.synchronizedList(new ArrayList<>(base));
            case 6: {
                Stack<String> s = new Stack<>();
                s.addAll(base);
                return s;
            }
            case 7: return Collections.synchronizedList(new LinkedList<>(base));
            case 8: return Collections.synchronizedList(new CopyOnWriteArrayList<>(base));
            default: throw new IllegalArgumentException("kind=" + kind);
        }
    }

    static String exName(Runnable r) {
        try { r.run(); return "ok"; }
        catch (Throwable t) { return t.getClass().getName() + ":" + t.getMessage(); }
    }

    static String exSimple(Runnable r) {
        try { r.run(); return "ok"; }
        catch (Throwable t) { return t.getClass().getSimpleName(); }
    }

    // Sol's P0 reproducer, verbatim.
    public static String sol() {
        var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
        var v = p.subList(0, 3);
        v.forEach(x -> p.set(0, "z"));
        return exName(() -> v.get(0));
    }

    // The same through List-typed locals.
    public static String asList() {
        List<String> p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
        List<String> v = p.subList(0, 3);
        v.forEach(x -> p.set(0, "z"));
        return exName(() -> v.get(0));
    }

    // ArrayList via var: removeIf predicate writes inside the view.
    public static String arrayListRemoveIf() {
        var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
        var v = p.subList(1, 4);
        boolean r = v.removeIf(x -> { p.set(2, "z"); return x.equals("d"); });
        return r + "|" + p + "|" + v;
    }

    public static final int KINDS = 9;
    public static final int OPS = 10;

    // id = kind * 10 + op; reads p and v directly without a shared wrapper.
    public static String callbackMatrix(int id) {
        int kind = id / 10, op = id % 10;
        List<String> p = parent(kind);
        List<String> v = p.subList(1, 4); // [b, c, d]
        String r = "";
        try {
            switch (op) {
                case 0: v.forEach(x -> p.set(0, "z")); break;
                case 1: v.forEach(x -> p.set(2, "z")); break;
                case 2: v.forEach(x -> v.set(2, "q")); break;
                case 3: r = String.valueOf(v.removeIf(x -> { p.set(0, "z"); return false; })); break;
                case 4: r = String.valueOf(v.removeIf(x -> { p.set(2, "z"); return x.equals("d"); })); break;
                case 5: { StringBuilder sb = new StringBuilder(); v.forEach(x -> { p.set(3, "w"); sb.append(x); }); r = sb.toString(); break; }
                case 6: { List<String> w = p.subList(0, 3); w.forEach(x -> p.set(0, "z")); r = w.get(0); break; }
                case 7: { List<String> w = p.subList(0, 3); w.forEach(x -> p.set(0, "z")); r = String.valueOf(w.size()); break; }
                case 8: { v.forEach(x -> p.set(2, "z")); r = v.get(1); break; }
                case 9: { v.removeIf(x -> { p.set(2, "z"); return false; }); r = v.get(1); break; }
            }
        } catch (Exception e) {
            r = e.getClass().getSimpleName();
        }
        String ps;
        try { ps = p.toString(); } catch (Exception e) { ps = e.getClass().getSimpleName(); }
        String vs;
        try { vs = v.toString(); } catch (Exception e) { vs = e.getClass().getSimpleName(); }
        return r + "|" + ps + "|" + vs;
    }

    public static String callbackExtra(int id) {
        switch (id) {
            case 0: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                var sb = new StringBuilder();
                v.stream().forEach(x -> { p.set(0, "z"); sb.append(x); });
                return sb + "|" + p + "|" + exSimple(() -> v.get(0));
            }
            case 1: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                var sb = new StringBuilder();
                v.stream().forEach(x -> { p.set(2, "z"); sb.append(x); });
                return sb + "|" + p + "|" + v;
            }
            case 2: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                var sb = new StringBuilder();
                v.stream().forEach(x -> { v.set(2, "q"); sb.append(x); });
                return sb + "|" + p + "|" + v;
            }
            case 3: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                var sb = new StringBuilder();
                v.stream().forEach(x -> { v.set(2, "q"); sb.append(x); });
                return sb + "|" + p + "|" + v;
            }
            case 4: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                Stream<String> s = v.stream();
                p.set(0, "z");
                return s.toList() + "|" + p + "|" + exSimple(() -> v.get(0));
            }
            case 5: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                Stream<String> s = v.stream();
                p.add("q");
                return exSimple(() -> s.toList());
            }
            case 6: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                Stream<String> s = v.stream();
                p.add("q");
                return String.valueOf(s.count());
            }
            case 7: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                var sb = new StringBuilder();
                v.iterator().forEachRemaining(x -> { p.set(0, "z"); sb.append(x); });
                return sb + "|" + p + "|" + exSimple(() -> v.get(0));
            }
            case 8: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                var sb = new StringBuilder();
                v.iterator().forEachRemaining(x -> { p.set(2, "z"); sb.append(x); });
                return sb + "|" + p + "|" + v;
            }
            case 9: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                var sb = new StringBuilder();
                v.listIterator().forEachRemaining(x -> { p.set(0, "z"); sb.append(x); });
                return sb + "|" + p + "|" + exSimple(() -> v.get(0));
            }
            case 10: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                var sb = new StringBuilder();
                v.listIterator().forEachRemaining(x -> { p.set(2, "z"); sb.append(x); });
                return sb + "|" + p + "|" + v;
            }
            case 11: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                return exSimple(() -> v.listIterator().forEachRemaining(x -> v.add("q")));
            }
            case 12: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                return exSimple(() -> v.removeIf(x -> { v.set(2, "q"); return false; })) + "|" + p + "|" + v;
            }
            case 13: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                boolean r = v.removeIf(x -> { v.set(2, "q"); return x.equals("b"); });
                return r + "|" + p + "|" + v;
            }
            case 14: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                String r = exSimple(() -> v.removeIf(x -> { if (x.equals("c")) throw new IllegalStateException(); return x.equals("b"); }));
                return r + "|" + p + "|" + v;
            }
            case 15: {
                var p = new LinkedList<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                String r = exSimple(() -> v.removeIf(x -> { if (x.equals("c")) throw new IllegalStateException(); return x.equals("b"); }));
                return r + "|" + p + "|" + v;
            }
            case 16: {
                var p = new Vector<>(List.of("a", "b", "c", "d", "e"));
                var v = p.subList(1, 4);
                String r = exSimple(() -> v.removeIf(x -> { if (x.equals("c")) throw new IllegalStateException(); return x.equals("b"); }));
                return r + "|" + p + "|" + v;
            }
            case 17: {
                // COW same-value string set: parent's own contents stay exact (uncounted).
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                p.set(0, "a");
                return p.toString();
            }
            default:
                throw new IllegalArgumentException("id=" + id);
        }
    }

    // Counted callback operations on linked views: must each count at least one call.
    public static String callbackCounted(int id) {
        switch (id) {
            case 0: {
                var p = new ArrayList<>(List.of("a", "b", "c", "d"));
                var v = p.subList(1, 3);
                v.replaceAll(x -> { p.set(0, "z"); return x.toUpperCase(); });
                return p.get(0) + "|" + v.get(0);
            }
            case 1: {
                var p = new Vector<>(List.of("a", "b", "c", "d"));
                var v = p.subList(1, 3);
                v.replaceAll(String::toUpperCase);
                return p.get(0) + "|" + v.get(0);
            }
            case 2: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d"));
                var v = p.subList(1, 3);
                v.replaceAll(String::toUpperCase);
                return p.get(0) + "|" + v.get(0);
            }
            case 3: {
                var p = new ArrayList<>(List.of("a", "d", "b", "e"));
                var v = p.subList(1, 3);
                v.sort(Comparator.reverseOrder());
                return p.get(0) + "|" + v.get(0);
            }
            case 4: {
                var p = new Vector<>(List.of("a", "d", "b", "e"));
                var v = p.subList(1, 3);
                v.sort(Comparator.reverseOrder());
                return p.get(0) + "|" + v.get(0);
            }
            case 5: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "d", "b", "e"));
                var v = p.subList(1, 3);
                v.sort(Comparator.reverseOrder());
                return p.get(0) + "|" + v.get(0);
            }
            case 6: {
                var p = new ArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                v.spliterator().forEachRemaining(x -> p.set(0, "z"));
                return String.valueOf(p);
            }
            case 7: {
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                v.spliterator().forEachRemaining(x -> p.set(0, "z"));
                return String.valueOf(p);
            }
            case 8: {
                // COW same-value string set: view read must count because plain string
                // reference identity (whether `oldValue == element` cloned the array) is unknown.
                var p = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
                var v = p.subList(0, 3);
                p.set(0, "a");
                return String.valueOf(v.get(0));
            }
            default:
                throw new IllegalArgumentException("id=" + id);
        }
    }

    public static void main(String[] a) {
        if (a.length > 0 && "sol".equals(a[0])) {
            System.out.println("sol=" + sol());
            System.out.println("asList=" + asList());
            System.out.println("arrayListRemoveIf=" + arrayListRemoveIf());
            return;
        }
        if (a.length > 0 && "extra".equals(a[0])) {
            for (int i = 0; i < 18; i++)
                System.out.println(i + "=" + callbackExtra(i));
            return;
        }
        for (int k = 0; k < KINDS; k++)
            for (int o = 0; o < OPS; o++)
                System.out.println((k * 10 + o) + "=" + callbackMatrix(k * 10 + o));
    }
}
