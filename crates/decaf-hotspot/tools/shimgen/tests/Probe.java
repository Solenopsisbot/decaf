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
        if (!"escaped:a\tb".equals(built(() -> new Surface.EscapedFailure("a\tb")).getMessage()))
            throw new AssertionError("pure static prologue");
        if (!"Missing entry 5.".equals(built(() -> new Surface.IndexFailure(5)).getMessage()))
            throw new AssertionError("string concatenation prologue");
        if (!"forwarded".equals(built(() -> new Surface.ForwardedFailure("forwarded")).getMessage()))
            throw new AssertionError("library constructor forwarding to a JDK throwable");
        if (!"chained".equals(built(() -> new Surface.ChainedFailure("chained")).getMessage()))
            throw new AssertionError("shim superclass constructor");
        var offers = built(Surface.Offers::new);
        offers.add("x");
        if (offers.size() != 1 || !offers.get(0).equals("x")) throw new AssertionError("JDK data-only constructor");
        if (!(built(Surface.Tags::new) instanceof java.util.AbstractList<?>)) throw new AssertionError("this(...) prologue");
        for (Runnable refusedCtor : new Runnable[]{() -> new Surface.ObjectConcatFailure("x"),
                () -> new Surface.CallFailure(" x "), () -> new Surface.Offers(3)}) {
            try { refusedCtor.run(); throw new AssertionError("constructor not refused"); }
            catch (Error e) { refused(e); }
        }
        Surface.Order[] order = Surface.Order.values();
        if (order[0] != Surface.Order.THIRD || order[0].getClass() == Surface.Order.class
                || order[1].ordinal() != 1 || order[2] != Surface.Order.valueOf("SECOND")) throw new AssertionError("enum");
        order[1] = null;
        if (Surface.Order.values()[1] == null) throw new AssertionError("values array alias");
        if (!Surface.Defaults.class.getMethod("value").isDefault() || !Surface.Pair.class.isRecord()
                || !Surface.class.getMethod("generic").getAnnotation(Surface.Tag.class).value().equals("declared")
                || Surface.STABLE != 407L) throw new AssertionError("metadata");
        if (Surface.absent(826) != 43) throw new AssertionError("bridge result");
        // A static reference field the host does not model is a counted read. It must
        // refuse, never answer a null the mod could take for the game's own value. Run
        // checks the bridge saw exactly three static reads and three refusals.
        if (!readObject().contains("Surface#UNMODELLED_OBJECT")) throw new AssertionError("object static");
        if (!readList().contains("Surface#UNMODELLED_LIST")) throw new AssertionError("list static");
        if (!readMiddle().contains("Surface#UNMODELLED_MIDDLE")) throw new AssertionError("middle static");
        if (Surface.MODELLED.isEmpty()) throw new AssertionError("modelled static");
    }

    static String readObject() {
        try { return "" + Surface.UNMODELLED_OBJECT; } catch (Error e) { return refused(e); }
    }

    static String readList() {
        try { return "" + Surface.UNMODELLED_LIST; } catch (Error e) { return refused(e); }
    }

    static String readMiddle() {
        try { return "" + Surface.UNMODELLED_MIDDLE; } catch (Error e) { return refused(e); }
    }

    /** A constructor the shim must run, not refuse. */
    static <T> T built(java.util.function.Supplier<T> constructor) {
        try { return constructor.get(); }
        catch (Error e) {
            if (e.getClass().getName().equals("decaf.rt.Refused")) throw new AssertionError("refused: " + e.getMessage(), e);
            throw e;
        }
    }

    static String refused(Error e) {
        if (!e.getClass().getName().equals("decaf.rt.Refused"))
            throw new AssertionError("not a counted refusal: " + e, e);
        return String.valueOf(e.getMessage());
    }

    public void onInitialize() {
        // Real StdHost's unmodelled int returns zero and records the exact method.
        if (Surface.absent(9) != 0) throw new AssertionError("unknown int");
    }
}
