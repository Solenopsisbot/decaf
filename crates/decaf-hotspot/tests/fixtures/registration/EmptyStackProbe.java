package fixture.registry;

import decaf.rt.Bridge;
import java.lang.ref.Reference;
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

    /** The game gives a fallback back as the same object, by the stub and by both transports. */
    @SuppressWarnings({"deprecation", "removal"})
    private static void fallbacks(ItemStack empty) throws Exception {
        var stub = ItemStack.class.getMethod("getOrDefault",
                Class.forName("net.minecraft.core.component.DataComponentType"), Object.class);
        int route = Bridge.linkVirtual("net/minecraft/world/item/ItemStack", "getOrDefault",
                "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Ljava/lang/Object;");
        // Constructed, so no cache can hand the same object back by chance.
        Object[] values = {
            new Integer(100000), new Long(100000L), new Double(Double.NaN), new Float(Float.NaN),
            new Boolean(true), new Short((short) 1000), new Byte((byte) 5), new Character('\u1000'),
        };
        for (Object value : values) {
            String of = value.getClass().getSimpleName();
            check(stub.invoke(empty, null, value) == value, "stub " + of);
            check(Bridge.call(route, empty, new Object[] {null, value}) == value, "boxed " + of);
            check(Bridge.object2(route, Bridge.linkHandle(empty), 0L, Bridge.linkHandle(value)) == value,
                    "lane " + of);
            Reference.reachabilityFence(value);
        }
        Reference.reachabilityFence(empty);
    }

    public static void field() throws Exception {
        ItemStack empty = read();
        check(empty.getClass() == ItemStack.class, "class");
        check(empty.isEmpty(), "isEmpty");
        check(empty.hashCode() == System.identityHashCode(empty), "identity hash");
        check(empty.equals(empty) && !empty.equals(null), "equals");
        check(empty.toString().equals("0 minecraft:air"), "toString");
        fallbacks(empty);
        int hash = System.identityHashCode(empty);
        empty = null;
        System.gc();
        check(read() == read() && System.identityHashCode(read()) == hash, "one object");
    }
}
