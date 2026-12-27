package demo;

import java.util.ArrayList;
import java.util.ConcurrentModificationException;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Set;

public class Probe {
    public static String cursors() {
        List<String> list = new ArrayList<>(List.of("a", "b", "c"));
        Iterator<String> first = list.iterator();
        Iterator<String> second = list.iterator();
        String a = first.next();
        list.set(0, "x");
        list.set(1, "y");
        String b = first.next();
        String x = second.next();
        list.add("z");
        list.remove(3);
        boolean more = second.hasNext();
        try {
            second.next();
            return "missed modification";
        } catch (ConcurrentModificationException expected) {
            return a + b + x + more + list.size();
        }
    }

    public static void main(String[] args) {
        System.out.println(cursors());
        System.out.println(factories());
    }

    public static String factories() {
        int empty = Map.of().size();
        int boxed = Map.of(7, 8).get(7);
        try {
            Set.of(4, 4);
            return "missed duplicate";
        } catch (IllegalArgumentException expected) {
            return empty + "/" + boxed + "/" + expected.getClass().getSimpleName();
        }
    }
}
