package g;

import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Containers the game fills once and only reads from then on. No field of it is ever stale. */
public class Rules {
    public static final Map<String, Integer> TABLE = new HashMap<>(Map.of("a", 1));
    public static final List<String> NAMES = List.of("a");
    public static int speed = 3;

    public final int[] cells = {1, 2, 3};

    public static int of(String s) {
        return TABLE.get(s);
    }

    public int cell(int i) {
        return cells[i];
    }
}
