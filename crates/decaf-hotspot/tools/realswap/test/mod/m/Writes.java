package m;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicIntegerFieldUpdater;

import g.Living;
import g.Thing;

/** Every way a mod can write {@code Thing.age}, and one write of each type. */
public class Writes {
    public interface Way {
        void to(Thing t, int v) throws Throwable;
    }

    public static final Map<String, Way> ALL = new LinkedHashMap<>();
    public static final Map<String, Way> RAW = new LinkedHashMap<>();

    static {
        ALL.put("putfield", (t, v) -> t.age = v);
        ALL.put("putfield through a subclass", (t, v) -> ((Living) t).age = v);
        ALL.put("Field.set", (t, v) -> Thing.class.getField("age").set(t, v));
        ALL.put("Field.setInt", (t, v) -> Thing.class.getField("age").setInt(t, v));
        ALL.put("findSetter", (t, v) -> {
            MethodHandle h = MethodHandles.lookup().findSetter(Thing.class, "age", int.class);
            h.invokeExact(t, v);
        });
        ALL.put("unreflectSetter", (t, v) -> {
            MethodHandle h = MethodHandles.lookup().unreflectSetter(Thing.class.getField("age"));
            h.invokeExact(t, v);
        });
        RAW.put("VarHandle.set", (t, v) -> {
            VarHandle h = MethodHandles.lookup().findVarHandle(Thing.class, "age", int.class);
            h.set(t, v);
        });
        RAW.put("VarHandle.compareAndSet", (t, v) -> {
            VarHandle h = MethodHandles.lookup().findVarHandle(Thing.class, "age", int.class);
            boolean done = h.compareAndSet(t, t.age, v);
        });
        RAW.put("Unsafe.putInt", (t, v) -> Reads.U.putInt(t, Reads.U.objectFieldOffset(Thing.class.getField("age")), v));
        RAW.put("field updater", (t, v) -> Counter.UP.set((Counter) t, v));
    }

    /** An updater needs a volatile field its own class can reach. */
    public static class Counter extends Living {
        static final AtomicIntegerFieldUpdater<Counter> UP = AtomicIntegerFieldUpdater.newUpdater(Counter.class, "n");
        public volatile int n;

        public Counter(int id) {
            super(id);
        }
    }

    public static void each(Thing t) {
        t.time = 11L;
        t.x = 12.5;
        t.turn = 13.5f;
        t.gone = true;
        t.small = 14;
        t.medium = 15;
        t.letter = 'q';
        t.label = "mod";
    }

    public static String all(Thing t) {
        return t.time + " " + t.x + " " + t.turn + " " + t.gone + " " + t.small + " " + t.medium + " " + t.letter + " " + t.label;
    }
}
