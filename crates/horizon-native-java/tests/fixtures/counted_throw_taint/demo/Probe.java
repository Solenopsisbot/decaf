package demo;

import java.util.ArrayList;
import java.util.List;
import java.util.ConcurrentModificationException;

/** A counted call that ends in a throw still ran counted code: what it could reach stays uncertain. */
public class Probe {
    static List<Integer> list() { return new ArrayList<>(List.of(1, 2, 3, 4)); }

    /** A comparator that changes the list structurally on its first comparison: `List.sort` counts, then throws. */
    static String thrownSort(List<Integer> l) {
        boolean[] once = {false};
        try {
            l.sort((a, b) -> {
                if (!once[0]) { once[0] = true; l.add(0); }
                return Integer.compare(b, a);
            });
            return "no";
        } catch (ConcurrentModificationException e) { return "CME"; }
    }

    public static String textAfterThrownSort() { List<Integer> l = list(); return thrownSort(l) + l; }
    public static String sizeAfterThrownSort() { List<Integer> l = list(); return thrownSort(l) + l.size(); }
    public static String otherAfterThrownSort() {
        List<Integer> l = list(); List<Integer> other = new ArrayList<>(List.of(7, 8));
        return thrownSort(l) + other;
    }
    public static String plainSort() { List<Integer> l = list(); l.sort((a, b) -> Integer.compare(b, a)); return l + "" + l.size(); }
}
