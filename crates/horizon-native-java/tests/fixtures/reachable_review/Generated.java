package demo;

import java.util.ArrayList;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
import org.spongepowered.asm.mixin.gen.Invoker;

// The `accessor*` and `invoker*` rows of ClinitProbe.java through the members Mixin
// generates. The oracle rows are Java's answers for the direct accesses Mixin's
// generated code makes; these placeholder bodies are never run.
public class Generated {
    @Mixin(lib.Init.AccGet.class)
    interface Get {
        @Accessor("x")
        static int x() { throw new AssertionError(); }
    }

    @Mixin(lib.Init.AccSet.class)
    interface Set {
        @Accessor("x")
        static void x(int value) { throw new AssertionError(); }
    }

    @Mixin(lib.Init.AccCall.class)
    interface Call {
        @Invoker("poke")
        static void call() { throw new AssertionError(); }
    }

    @Mixin(lib.Init.AccTwice.class)
    interface Twice {
        @Invoker("poke")
        static void call() { throw new AssertionError(); }
    }

    @Mixin(lib.Init.AccInstance.class)
    interface Instance {
        @Invoker("poke")
        void call();
    }

    public static String accessorGet() {
        Probe.global.add("a");
        int x = Get.x();
        return "" + Probe.global.size();
    }

    public static String accessorSet() {
        Probe.global.add("a");
        Set.x(3);
        return "" + Probe.global.size();
    }

    public static String invoker() {
        Probe.global.add("a");
        Call.call();
        return "" + Probe.global.size();
    }

    public static String invokerTwice() {
        Twice.call();
        Probe.fresh = new ArrayList<>();
        Probe.fresh.add("b");
        Twice.call();
        return "" + Probe.fresh.size();
    }

    public static String invokerInstance() {
        Object made = new lib.Init.AccInstance();
        Probe.fresh = new ArrayList<>();
        Probe.fresh.add("b");
        ((Instance) made).call();
        return "" + Probe.fresh.size();
    }

    // Not oracle rows: the second run of `a_refused_static_access_records_no_initializer`.
    static String freshThenGet() {
        Probe.fresh = new ArrayList<>();
        Probe.fresh.add("b");
        int x = Get.x();
        return "" + Probe.fresh.size();
    }

    static String freshThenSet() {
        Probe.fresh = new ArrayList<>();
        Probe.fresh.add("b");
        Set.x(3);
        return "" + Probe.fresh.size();
    }
}
