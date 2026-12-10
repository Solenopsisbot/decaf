package demo;

import java.util.ArrayList;
import java.util.List;

/**
 * Realpack-r14: a run made over the host while a HotSpot model session holds the resident heap
 * (the sandbox's whole-file calls, `with_host_io`). It allocates the classes the session holds,
 * so a run numbering from zero would take the session's `ArrayList` keys. On JDK 25 `fill()`
 * gives 21 (two elements in the first list, one in the second), `churn()` gives 1 and
 * `box().value` is 42.
 */
public class Nested {
    public static int fill() {
        List<Object> first = new ArrayList<>();
        first.add("inner-0");
        first.add("inner-1");
        List<Object> second = new ArrayList<>();
        second.add("inner-2");
        return first.size() * 10 + second.size();
    }

    /**
     * Garbage past the resident heap's collection trigger (1024 entries over twice the live
     * set): the store at the end of this run would collect if collections were not paused.
     */
    public static int churn() {
        Object[] keep = new Object[1];
        for (int i = 0; i < 3000; i++) {
            keep[0] = new int[1];
        }
        return keep.length;
    }

    /** An object a nested run makes and hands back: the session must still read its field. */
    public static class Box {
        public int value;
    }

    public static Box box() {
        Box box = new Box();
        box.value = 42;
        return box;
    }

    public static void main(String[] args) {
        System.out.println(fill());
        System.out.println(churn());
        System.out.println(box().value);
    }
}
