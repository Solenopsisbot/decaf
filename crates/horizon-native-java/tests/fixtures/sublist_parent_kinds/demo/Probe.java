package demo;

import java.util.*;
import java.util.concurrent.CopyOnWriteArrayList;

public class Probe {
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

    public static final int OPS = 30;
    public static final int KINDS = 9;

    // case id = kind * 100 + op
    public static String probe(int id) {
        int kind = id / 100, op = id % 100;
        List<String> p = parent(kind);
        List<String> v = p.subList(1, 4); // [b, c, d]
        String extra = "";
        try {
            switch (op) {
                case 0: p.set(2, "X"); extra = v.get(1); break;              // parent write seen by view
                case 1: p.set(2, "X"); extra = String.valueOf(v.indexOf("X")); break;
                case 2: p.set(2, "X"); extra = String.valueOf(v.contains("X")); break;
                case 3: p.set(2, "X"); extra = Arrays.toString(v.toArray()); break;
                case 4: p.set(2, "X"); extra = String.valueOf(v.hashCode()); break;
                case 5: { Iterator<String> it = v.iterator(); it.next(); it.remove(); break; }
                case 6: { ListIterator<String> it = v.listIterator(); it.next(); it.set("L"); break; }
                case 7: { ListIterator<String> it = v.listIterator(1); it.add("M"); break; }
                case 8: v.removeIf(s -> s.equals("c")); break;
                case 9: v.addAll(List.of("y", "z")); break;
                case 10: v.addAll(0, List.of("y", "z")); break;
                case 11: Collections.swap(v, 0, 2); break;
                case 12: Collections.fill(v, "f"); break;
                case 13: v.subList(0, 2).clear(); break;
                case 14: v.subList(1, 2).set(0, "n"); break;
                case 15: v.retainAll(List.of("c")); break;
                case 16: v.removeAll(List.of("c")); break;
                case 17: p.remove(0); extra = String.valueOf(v.size()); break;
                case 18: p.add("q"); extra = v.toString(); break;
                case 19: p.set(1, "X"); StringBuilder sb = new StringBuilder(); v.forEach(sb::append); extra = sb.toString(); break;
                case 20: p.add("q"); extra = String.valueOf(v.stream().count()); break;
                case 21: v.add(0, "h"); break;
                case 22: extra = v.remove(1); break;
                case 23: extra = String.valueOf(v.remove("c")); break;
                case 24: extra = String.valueOf(v.equals(List.of("b", "c", "d"))); break;
                case 25: v.set(0, "S"); extra = v.subList(0, 1).toString(); break;
                case 26: { List<String> w = v.subList(0, 2); v.add("r"); extra = w.toString(); break; }
                case 27: { List<String> w = v.subList(0, 2); w.add("r"); extra = v.toString(); break; }
                case 28: Collections.replaceAll(v, "c", "R"); break;
                case 29: extra = String.valueOf(v.lastIndexOf("d")) + Collections.max(v); break;
            }
            return p + "|" + v + "|" + extra;
        } catch (Exception e) {
            return e.getClass().getName();
        }
    }

    public static String viewClasses() {
        StringBuilder sb = new StringBuilder();
        for (int k = 0; k < KINDS; k++) {
            List<String> p = parent(k);
            List<String> v = p.subList(1, 4);
            List<String> w = v.subList(0, 2);
            if (k > 0) sb.append('\n');
            sb.append(k).append('=')
              .append(v.getClass().getName()).append('|')
              .append(v instanceof RandomAccess).append('|')
              .append(w.getClass().getName()).append('|')
              .append(w instanceof RandomAccess);
        }
        return sb.toString();
    }

    public static String edges() {
        StringBuilder sb = new StringBuilder();
        // 1. synchronizedList mutated before subList must read live elements.
        List<String> backing = new ArrayList<>(List.of("a", "b", "c"));
        List<String> sync = Collections.synchronizedList(backing);
        sync.add("d");
        backing.set(1, "B");
        List<String> sv = sync.subList(1, 4);
        sv.add("e");
        sb.append("syncLive=").append(backing).append('|').append(sync).append('|').append(sv);

        // 2. COWSubList iterator is a snapshot (no CME on parent mutation after creation).
        CopyOnWriteArrayList<String> cow = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d", "e"));
        List<String> cv = cow.subList(1, 4);
        Iterator<String> it = cv.iterator();
        cow.set(2, "X");
        StringBuilder snap = new StringBuilder();
        while (it.hasNext()) snap.append(it.next());
        sb.append("|cowSnap=").append(snap);

        // 3. COWSubList listIterator backwards + forEachRemaining + UOE on remove/set/add before next.
        CopyOnWriteArrayList<String> cow2 = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d", "e"));
        List<String> cv2 = cow2.subList(1, 4);
        ListIterator<String> lit = cv2.listIterator(3);
        StringBuilder back = new StringBuilder();
        while (lit.hasPrevious()) back.append(lit.previousIndex()).append(':').append(lit.previous());
        StringBuilder rem = new StringBuilder();
        lit.forEachRemaining(rem::append);
        String uoe;
        try { lit.remove(); uoe = "no"; } catch (UnsupportedOperationException e) { uoe = "UOE"; }
        sb.append("|cowListIter=").append(back).append('/').append(rem).append('/').append(uoe);

        // 4. Stale COWSubList check points: subList, addAll(empty), containsAll(empty), equals(self), equals(non-list).
        CopyOnWriteArrayList<String> cow3 = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d", "e"));
        List<String> cv3 = cow3.subList(1, 4);
        cow3.set(2, "X");
        String staleSub, staleAddAll, staleContainsAll, staleEqSelf, staleEqOther, staleOob;
        try { cv3.subList(0, 1); staleSub = "no"; } catch (Exception e) { staleSub = e.getClass().getSimpleName(); }
        try { cv3.addAll(List.of()); staleAddAll = "no"; } catch (Exception e) { staleAddAll = e.getClass().getSimpleName(); }
        try { cv3.containsAll(List.of()); staleContainsAll = "no"; } catch (Exception e) { staleContainsAll = e.getClass().getSimpleName(); }
        staleEqSelf = String.valueOf(cv3.equals(cv3));
        staleEqOther = String.valueOf(cv3.equals("not-a-list"));
        try { cv3.get(9); staleOob = "no"; } catch (Exception e) { staleOob = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        sb.append("|cowStale=").append(staleSub).append(',').append(staleAddAll).append(',')
          .append(staleContainsAll).append(',').append(staleEqSelf).append(',')
          .append(staleEqOther).append(',').append(staleOob);

        // 5. COWSubList bounds exception on from > to (IOOBE with null message).
        CopyOnWriteArrayList<String> cow4 = new CopyOnWriteArrayList<>(List.of("a", "b", "c"));
        String cowBounds;
        try { cow4.subList(2, 1); cowBounds = "no"; } catch (Exception e) { cowBounds = e.getClass().getSimpleName() + ":" + e.getMessage(); }
        sb.append("|cowBounds=").append(cowBounds);

        // 6. COWSubList removeIf when predicate mutates parent throws CME even if nothing matches.
        CopyOnWriteArrayList<String> cow5 = new CopyOnWriteArrayList<>(List.of("a", "b", "c", "d"));
        List<String> cv5 = cow5.subList(1, 3);
        String cowRemoveIfMut;
        try {
            cv5.removeIf(s -> { cow5.set(0, "Z"); return false; });
            cowRemoveIfMut = "no";
        } catch (Exception e) {
            cowRemoveIfMut = e.getClass().getSimpleName();
        }
        sb.append("|cowRemoveIfMut=").append(cowRemoveIfMut);

        return sb.toString();
    }

    public static void main(String[] a) {
        if (a.length > 0 && "classes".equals(a[0])) {
            System.out.println(viewClasses());
            return;
        }
        if (a.length > 0 && "edges".equals(a[0])) {
            System.out.println(edges());
            return;
        }
        for (int k = 0; k < KINDS; k++)
            for (int o = 0; o < OPS; o++)
                System.out.println((k * 100 + o) + "=" + probe(k * 100 + o));
    }
}
