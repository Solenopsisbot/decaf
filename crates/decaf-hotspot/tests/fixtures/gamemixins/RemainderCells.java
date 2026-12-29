package fixture;

import decaf.rt.Bridge;

/**
 * The two natives behind BCLib's {@code ItemAccessor}, for a mod's class. Decaf refuses a mod that
 * names its runtime, so this class is on the parent's class path.
 */
public final class RemainderCells {
    private static final Object UNTOUCHED = new Object();

    private RemainderCells() {}

    /** One slot with the known remainder, or null when it is not known. */
    public static Object[] read(Object item) {
        Object[] value = {UNTOUCHED};
        boolean known = Bridge.craftingRemainder(item, value);
        if (known == (value[0] == UNTOUCHED)) {
            throw new AssertionError("answered " + known + " but the slot says otherwise");
        }
        return known ? value : null;
    }

    public static boolean write(Object item, Object template) {
        return Bridge.recordCraftingRemainder(item, template);
    }
}
