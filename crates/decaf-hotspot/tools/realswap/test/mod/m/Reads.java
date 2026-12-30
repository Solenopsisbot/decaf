package m;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.lang.reflect.Field;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.function.IntSupplier;
import java.util.function.ToIntFunction;

import g.Thing;

/** Every way a mod can read {@code Thing.age}. */
public class Reads {
    public interface Way {
        int of(Thing t) throws Throwable;
    }

    public static final Map<String, Way> ALL = new LinkedHashMap<>();
    static final sun.misc.Unsafe U;

    static {
        try {
            Field f = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            f.setAccessible(true);
            U = (sun.misc.Unsafe) f.get(null);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
        ALL.put("getfield", t -> t.age);
        ALL.put("getfield in a lambda that captured it", t -> {
            IntSupplier s = () -> t.age;
            return s.getAsInt();
        });
        ALL.put("getfield in an anonymous class", t -> new Callable<Integer>() {
            @Override public Integer call() {
                return t.age;
            }
        }.call());
        ALL.put("string concatenation", t -> Integer.parseInt("" + t.age));
        ALL.put("compound", t -> t.age * 2 - t.age);
        ALL.put("Field.get", t -> (Integer) Thing.class.getField("age").get(t));
        ALL.put("Field.getInt", t -> Thing.class.getField("age").getInt(t));
        ALL.put("Field.getLong", t -> (int) Thing.class.getField("age").getLong(t));
        ALL.put("findGetter", t -> {
            MethodHandle h = MethodHandles.lookup().findGetter(Thing.class, "age", int.class);
            return (int) h.invokeExact(t);
        });
        ALL.put("unreflectGetter", t -> {
            MethodHandle h = MethodHandles.lookup().unreflectGetter(Thing.class.getField("age"));
            return (int) h.invokeExact(t);
        });
        ALL.put("hidden class", t -> {
            byte[] b;
            try (var in = Reads.class.getResourceAsStream("Peek.class")) {
                b = in.readAllBytes();
            }
            Class<?> c = MethodHandles.lookup().defineHiddenClass(b, true).lookupClass();
            @SuppressWarnings("unchecked") ToIntFunction<Thing> f = (ToIntFunction<Thing>) c.getConstructor().newInstance();
            return f.applyAsInt(t);
        });
    }

    /** Ways that name no field at the access. */
    public static final Map<String, Way> RAW = new LinkedHashMap<>();

    static {
        RAW.put("findVarHandle", t -> {
            VarHandle h = MethodHandles.lookup().findVarHandle(Thing.class, "age", int.class);
            return (int) h.get(t);
        });
        RAW.put("unreflectVarHandle", t -> {
            VarHandle h = MethodHandles.lookup().unreflectVarHandle(Thing.class.getField("age"));
            return (int) h.getVolatile(t);
        });
        RAW.put("Unsafe.getInt", t -> U.getInt(t, U.objectFieldOffset(Thing.class.getField("age"))));
    }
}
