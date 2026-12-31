package lib;

import java.util.Map;

/** Left out of the jar, so what it changes is uncertain to the interpreter. */
public class Init {
    public static void change(Map<String, Integer> map) {
        map.put("changed", 7);
    }
}
