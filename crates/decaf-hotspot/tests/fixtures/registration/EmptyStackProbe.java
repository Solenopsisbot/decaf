package fixture.registry;

import net.minecraft.world.item.ItemStack;

/** {@code ItemStack.EMPTY} as a mod reads it. */
public final class EmptyStackProbe {
    private EmptyStackProbe() {}

    private static void check(boolean holds, String what) {
        if (!holds) throw new AssertionError(what);
    }

    public static ItemStack read() throws Exception {
        return (ItemStack) ItemStack.class.getMethod("$decaf$get$EMPTY").invoke(null);
    }

    public static void field() throws Exception {
        ItemStack empty = read();
        check(empty.getClass() == ItemStack.class, "class");
        check(empty.isEmpty(), "isEmpty");
        check(empty.hashCode() == System.identityHashCode(empty), "identity hash");
        check(empty.equals(empty) && !empty.equals(null), "equals");
        check(empty.toString().equals("0 minecraft:air"), "toString");
        int hash = System.identityHashCode(empty);
        empty = null;
        System.gc();
        check(read() == read() && System.identityHashCode(read()) == hash, "one object");
    }
}
