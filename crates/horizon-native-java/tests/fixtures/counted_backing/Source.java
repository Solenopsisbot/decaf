package unknown;
import java.util.*;
public final class Source {
    @SuppressWarnings("unchecked") public static void touchWide(Object[] values) { ((List<Object>)values[4999]).set(0,"x"); }
    public static Object obj() { return "x"; }
    public static Object unrelated() { return "unrelated"; }
    @SuppressWarnings("unchecked") public static void touch(Object o) { ((List<Object>) o).add("x"); }
    @SuppressWarnings("unchecked") public static void touchSet(Object o) { ((Set<Object>) o).add("x"); }
    public static List<Object> list() { return new ArrayList<>(List.of("a")); }
}
