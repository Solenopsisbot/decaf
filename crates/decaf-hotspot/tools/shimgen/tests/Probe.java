package mod;

import net.minecraft.shimtest.Surface;

public class Probe extends Surface.Middle {
    static class Hides extends Probe { int field = 37; int own() { return field; } }
    int inherited() { return field; }
    int nullRead(Probe p) { return p.field; }
    public static void verify() throws Exception {
        Probe p = new Probe();
        if (p.inherited() != 29 || Probe.dynamic != 31 || new Hides().own() != 37) throw new AssertionError("field resolution");
        try { p.nullRead(null); throw new AssertionError("null field receiver"); } catch (NullPointerException expected) {}
        Surface.Middle alias = p;
        if (alias.inheritedNumber() != 83) throw new AssertionError("symbolic virtual owner");
        Surface<Integer> shimOverride = new Surface.Overrides();
        if (shimOverride.inheritedNumber() != 84) throw new AssertionError("virtual shim override alias");
        Surface.Middle override = new Probe() {
            @Override public int inheritedNumber() { return ((Surface<Integer>) new Probe()).inheritedNumber(); }
        };
        if (override.inheritedNumber() != 84) throw new AssertionError("nested override route leaked");
        if (!"reason".equals(new Surface.ExternalFailure("reason").getMessage()))
            throw new AssertionError("external throwable arguments");
        var data = new Surface.Data("value");
        if (!data.flag || !"value".equals(data.text)) throw new AssertionError("external data constructor");
        Surface.Order[] order = Surface.Order.values();
        if (order[0] != Surface.Order.THIRD || order[0].getClass() == Surface.Order.class
                || order[1].ordinal() != 1 || order[2] != Surface.Order.valueOf("SECOND")) throw new AssertionError("enum");
        order[1] = null;
        if (Surface.Order.values()[1] == null) throw new AssertionError("values array alias");
        if (!Surface.Defaults.class.getMethod("value").isDefault() || !Surface.Pair.class.isRecord()
                || !Surface.class.getMethod("generic").getAnnotation(Surface.Tag.class).value().equals("declared")
                || Surface.class.getDeclaredField("STABLE").getLong(null) != 407L) throw new AssertionError("metadata");
        if (Surface.absent(826) != 43) throw new AssertionError("bridge result");
    }
    public void onInitialize() {
        // Real StdHost's unmodelled int returns zero and records the exact method.
        if (Surface.absent(9) != 0) throw new AssertionError("unknown int");
    }
}
