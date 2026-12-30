package m;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;

import g.Rules;

/** A mod's ways to a container that the game only reads. */
public final class Takes {
    static final MethodHandle EARLY;

    static {
        try {
            EARLY = MethodHandles.lookup().findStaticGetter(Rules.class, "TABLE", Map.class);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private Takes() {}

    public static Object read() {
        return Rules.TABLE.get("a") + Rules.speed + Rules.NAMES.size();
    }

    public static Object cell(Rules r) {
        return r.cells[1];
    }

    public static Object name() {
        List<String> names = Rules.NAMES;
        return keep(names);
    }

    private static Object keep(Object o) {
        return o;
    }

    /** Each changes, or could change, what the game holds. */
    public static Map<String, Callable<Object>> bad(Rules r) {
        Map<String, Callable<Object>> m = new LinkedHashMap<>();
        m.put("puts into a static map", () -> Rules.TABLE.put("b", 2));
        m.put("hands a static map on", () -> keep(Rules.TABLE));
        m.put("writes a static the game never writes", () -> Rules.speed = 9);
        m.put("stores into an array", () -> r.cells[0] = 9);
        m.put("reads a static map by reflection", () -> Rules.class.getField("TABLE").get(null));
        m.put("writes a static by reflection", () -> {
            Rules.class.getField("speed").setInt(null, 9);
            return null;
        });
        m.put("reads an array by reflection", () -> Rules.class.getField("cells").get(r));
        m.put("a static getter from before the stop", () -> call(EARLY));
        m.put("a static getter", () -> call(MethodHandles.lookup().findStaticGetter(Rules.class, "TABLE", Map.class)));
        m.put("a static setter", () -> call(MethodHandles.insertArguments(
            MethodHandles.lookup().findStaticSetter(Rules.class, "speed", int.class), 0, 9)));
        m.put("a reflected static getter", () -> call(MethodHandles.lookup().unreflectGetter(Rules.class.getField("TABLE"))));
        m.put("a static var handle", () -> MethodHandles.lookup().findStaticVarHandle(Rules.class, "speed", int.class));
        m.put("a getter of an array", () -> call(MethodHandles.lookup().findGetter(Rules.class, "cells", int[].class).bindTo(r)));
        return m;
    }

    private static Object call(MethodHandle h) throws Exception {
        try {
            return h.invoke();
        } catch (Exception | Error e) {
            throw e;
        } catch (Throwable t) {
            throw new AssertionError(t);
        }
    }
}
