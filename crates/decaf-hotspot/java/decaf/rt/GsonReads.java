package decaf.rt;

import decaf.rt.fabric.IMBlockerVersion;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/**
 * {@code GsonHelper}'s reads of one string, object or array, run on the caller's own Gson tree as
 * 26.3's bodies run them ({@code javap -c -p net.minecraft.util.GsonHelper}).
 *
 * <p>The host has no Gson tree, so each of these was a counted call with an unknown answer.
 * Cristel Lib reads the {@code type} of a data pack's condition this way in its bootstrap
 * callback. But Gson is the game's own library on the JVM's class path, not a shim, and the
 * bodies call nothing else of the game's. The bridge's {@code call} native
 * ({@code bridge/mod.rs}, {@code Fast::GsonRead}) asks {@link #call} first, on the pinned Fabric
 * surface only and with no bridge state held.
 */
public final class GsonReads {
    private GsonReads() {}

    // The members, as bridge/mod.rs's GSON_READ_OPS numbers them.
    static final int GET_STRING = 0;
    static final int GET_OBJECT = 1;
    static final int GET_ARRAY = 2;
    static final int TO_OBJECT = 3;

    /**
     * One member. Answers {@code args} itself, which no member can answer, when the call must take
     * its route instead; nothing has changed then. A {@code JsonSyntaxException} is the member's.
     */
    public static Object call(int op, Object[] args) throws Throwable {
        // Read once: the array is the caller's.
        Object from = args[0];
        String key = (String) args[1];
        // A null has no tree to read, and an unknown one is the route's to refuse.
        if (from == null || Placeholders.isPlaceholder(from) || Placeholders.isPlaceholder(key)) return args;
        Object element = from;
        if (op != TO_OBJECT) {
            if (!(boolean) Gson.HAS.invokeExact(from, key)) {
                throw syntax("Missing " + key + ", expected to find a" + expected(op));
            }
            element = (Object) Gson.GET.invokeExact(from, key);
            if (element == null || Placeholders.isPlaceholder(element)) return args;
        }
        MethodHandle is = op == GET_STRING ? Gson.IS_PRIMITIVE : op == GET_ARRAY ? Gson.IS_ARRAY : Gson.IS_OBJECT;
        if ((boolean) is.invokeExact(element)) {
            MethodHandle as = op == GET_STRING ? Gson.AS_STRING : op == GET_ARRAY ? Gson.AS_ARRAY : Gson.AS_OBJECT;
            return (Object) as.invokeExact(element);
        }
        // The message needs the game's Commons Lang. Without it the call is counted, never reworded.
        if (!IMBlockerVersion.pinnedLang()) return args;
        throw syntax("Expected " + key + " to be a" + expected(op) + ", was " + type(element));
    }

    private static String expected(int op) {
        return op == GET_STRING ? " string" : op == GET_ARRAY ? " JsonArray" : " JsonObject";
    }

    // GsonHelper.getType, for an element that is not null.
    private static String type(Object element) throws Throwable {
        String text = IMBlockerVersion.abbreviated(String.valueOf(element));
        if ((boolean) Gson.IS_NULL.invokeExact(element)) return "null (json)";
        if ((boolean) Gson.IS_ARRAY.invokeExact(element)) return "an array (" + text + ")";
        if ((boolean) Gson.IS_OBJECT.invokeExact(element)) return "an object (" + text + ")";
        if ((boolean) Gson.IS_PRIMITIVE.invokeExact(element)) {
            Object primitive = (Object) Gson.AS_PRIMITIVE.invokeExact(element);
            if ((boolean) Gson.IS_NUMBER.invokeExact(primitive)) return "a number (" + text + ")";
            if ((boolean) Gson.IS_BOOLEAN.invokeExact(primitive)) return "a boolean (" + text + ")";
        }
        return text;
    }

    private static Throwable syntax(String message) throws Throwable {
        return (Throwable) Gson.SYNTAX.invokeExact(message);
    }

    /** Gson by name: it is not on the runtime's compile class path. Its owner is the shim's parent. */
    private static final class Gson {
        static final MethodHandle HAS, GET, IS_PRIMITIVE, IS_ARRAY, IS_OBJECT, IS_NULL;
        static final MethodHandle AS_STRING, AS_ARRAY, AS_OBJECT, AS_PRIMITIVE, IS_NUMBER, IS_BOOLEAN, SYNTAX;

        static {
            try {
                var lookup = MethodHandles.publicLookup();
                Class<?> object = type("JsonObject");
                Class<?> element = type("JsonElement");
                Class<?> primitive = type("JsonPrimitive");
                Class<?> array = type("JsonArray");
                HAS = lookup.findVirtual(object, "has", MethodType.methodType(boolean.class, String.class))
                        .asType(MethodType.methodType(boolean.class, Object.class, String.class));
                GET = lookup.findVirtual(object, "get", MethodType.methodType(element, String.class))
                        .asType(MethodType.methodType(Object.class, Object.class, String.class));
                IS_PRIMITIVE = is(lookup, element, "isJsonPrimitive");
                IS_ARRAY = is(lookup, element, "isJsonArray");
                IS_OBJECT = is(lookup, element, "isJsonObject");
                IS_NULL = is(lookup, element, "isJsonNull");
                IS_NUMBER = is(lookup, primitive, "isNumber");
                IS_BOOLEAN = is(lookup, primitive, "isBoolean");
                AS_STRING = as(lookup, element, "getAsString", String.class);
                AS_ARRAY = as(lookup, element, "getAsJsonArray", array);
                AS_OBJECT = as(lookup, element, "getAsJsonObject", object);
                AS_PRIMITIVE = as(lookup, element, "getAsJsonPrimitive", primitive);
                SYNTAX = lookup.findConstructor(type("JsonSyntaxException"),
                                MethodType.methodType(void.class, String.class))
                        .asType(MethodType.methodType(Throwable.class, String.class));
            } catch (ReflectiveOperationException e) {
                throw new ExceptionInInitializerError(e);
            }
        }

        private static Class<?> type(String name) throws ClassNotFoundException {
            return Class.forName("com.google.gson." + name, false, GsonReads.class.getClassLoader());
        }

        private static MethodHandle is(MethodHandles.Lookup lookup, Class<?> owner, String name)
                throws ReflectiveOperationException {
            return lookup.findVirtual(owner, name, MethodType.methodType(boolean.class))
                    .asType(MethodType.methodType(boolean.class, Object.class));
        }

        private static MethodHandle as(MethodHandles.Lookup lookup, Class<?> owner, String name, Class<?> result)
                throws ReflectiveOperationException {
            return lookup.findVirtual(owner, name, MethodType.methodType(result))
                    .asType(MethodType.methodType(Object.class, Object.class));
        }
    }
}
