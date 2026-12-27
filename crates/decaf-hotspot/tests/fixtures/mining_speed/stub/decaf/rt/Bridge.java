package decaf.rt;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * The bridge's Java face without the native: routes are facts rows, and a call goes to the running
 * measurement first, as {@code bridge/mod.rs}'s {@code call} sends it. Every other call is recorded.
 */
public class Bridge {
    static List<String> rows;
    static final List<String> routed = new ArrayList<>();
    static final Set<String> asked = new HashSet<>();
    static boolean measuring;

    public static Object arg(Object o) { return o; }
    static int tryIsShim(String digest, String name) { return -1; }
    public static int unI(Object o) { return o instanceof Boolean b ? b ? 1 : 0 : o instanceof Integer i ? i : 0; }
    public static boolean unZ(Object o) { return unI(o) != 0; }
    public static float unF(Object o) { return o instanceof Float f ? f : 0; }
    public static Refused refuse(String what) { throw new IllegalStateException(what); }
    public static Object getStatic(int id) { return null; }

    public static Object call(int id, Object receiver, Object[] args) {
        String row = rows.get(id);
        if (measuring) {
            int member = member(row);
            Object answer = MiningSpeeds.answer(member, receiver, args);
            if (answer != args) {
                asked.add(row);
                return answer;
            }
        }
        routed.add(row);
        // A builder's setters answer the builder. Nothing else has a value here.
        return row.contains(" net/minecraft/world/item/Item$Properties ") ? receiver : null;
    }

    private static int member(String row) {
        String operands = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/block/state/BlockState;)";
        if (row.endsWith(" net/minecraft/world/item/Item getDestroySpeed " + operands + "F")) return 0;
        if (row.endsWith(" net/minecraft/world/item/ItemStack getItem ()Lnet/minecraft/world/item/Item;")) return 1;
        if (row.endsWith(" net/minecraft/world/item/Item isCorrectToolForDrops " + operands + "Z")) return 2;
        return -1;
    }
}
