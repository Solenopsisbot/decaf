package decaf.rt.sandbox;

import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.Collections;
import java.util.Map;
import java.util.Set;
import java.util.WeakHashMap;

// Nothing here names a Gson type: the runtime compiles and runs without Gson on its class path
// (`Twins` reaches Gson reflectively, from the mod's own `Gson`'s class loader).

/**
 * H10 in-game r5b re-review B3': Gson never reflects into Brigadier or the game's command
 * classes for a mod.
 *
 * <p>Gson is parent library code and runs untouched, and its reflection is
 * {@code LibraryGen}'s one {@code setAccessible} allowance (it binds JSON to the caller's own
 * types). That made it a way around {@link GameCommands}: {@code gson.toJson(dispatcher)}
 * reflected into {@code CommandDispatcher}'s private {@code root} and wrote the empty tree as
 * JSON, uncounted, and a {@code JsonSerializer<RootCommandNode>} the mod registered was handed
 * the live root, which reopened every route the class docs there close. Taking the allowance
 * away would gate every Gson call a mod makes (every config file), so the gate is narrower:
 *
 * <ul>
 * <li>Gson's own switch for this, a {@code ReflectionAccessFilter}, refuses reflection into a
 *     class of {@link #FILTERED}, counted ({@link Filter}). A {@code Gson}'s filters are fixed
 *     when it is built, and {@code new Gson()} has none, so the filter goes on a twin of the
 *     mod's {@code Gson} ({@link Twins#twin}): the same configuration ({@code Gson#newBuilder}, which
 *     keeps the mod's adapters, factories and filters) with the filter evaluated first.
 * <li>Every way a mod hands a {@code Gson} to Gson's reflection runs on the twin
 *     ({@link #model}): the {@code Gson} members that serialize or hand out an adapter
 *     ({@code toJson}, {@code toJsonTree}, {@code getAdapter}, {@code getDelegateAdapter}), and
 *     every {@code TypeAdapterFactory#create(Gson, TypeToken)} (Gson's public internal
 *     factories, {@code ObjectTypeAdapter.FACTORY} among them, call {@code getAdapter} on the
 *     {@code Gson} they are handed). An adapter or a serialization context made that way holds
 *     the twin, so whatever it reaches later is filtered too.
 * <li>The public members that would build Gson's reflection without a {@code Gson} to swap are
 *     refused, counted ({@link #refused}): {@code ReflectionHelper.makeAccessible} and
 *     {@code tryMakeAccessible} (a mod's own {@code setAccessible}, under Gson's allowance),
 *     {@code ReflectiveTypeAdapterFactory}'s constructor (it takes its own filter list), and the
 *     constructors of {@code ArrayTypeAdapter} and {@code TreeTypeAdapter}, which take a
 *     {@code Gson} that their adapters later ask for runtime types. Each member of Gson 2.14
 *     (MC 26.3's) that takes a {@code Gson} is one of these or a factory's {@code create}.
 * </ul>
 *
 * <p>Stricter than the game, counted, never a wrong answer: a mod's own {@code
 * CommandDispatcher} (or a mod subclass of one) can't be bound by reflection either, since the
 * filter sees classes, not objects. A {@code TypeAdapterFactory} the mod registered is handed
 * the twin, not the mod's own {@code Gson} (an identity a factory could compare).
 */
final class GameGson {
    private GameGson() {}

    private static final String GSON = "com/google/gson/Gson";
    private static final String CREATE_DESC =
            "(Lcom/google/gson/Gson;Lcom/google/gson/reflect/TypeToken;)Lcom/google/gson/TypeAdapter;";

    /** Packages (binary names) whose classes Gson may not reflect into for a mod. */
    private static final String[] FILTERED = {"com.mojang.brigadier.", "net.minecraft.commands."};

    /**
     * Whether a mod's call of {@code owner#name type} (the declaring owner) runs on a twin: a
     * serializing {@code Gson} member, or any Gson factory's {@code create(Gson, TypeToken)}.
     * By name and type only: no Gson class is loaded to answer.
     */
    static boolean model(String owner, String name, String type) {
        if (!owner.startsWith("com/google/gson/")) return false;
        if (owner.equals(GSON)) {
            return switch (name) {
                case "toJson", "toJsonTree", "getAdapter", "getDelegateAdapter" -> true;
                default -> false;
            };
        }
        return name.equals("create") && type.equals(CREATE_DESC);
    }

    /** Whether a mod's call of {@code owner#name} is refused, counted (see the class docs). */
    static boolean refused(String owner, String name) {
        return switch (owner) {
            case "com/google/gson/internal/reflect/ReflectionHelper" ->
                    name.equals("makeAccessible") || name.equals("tryMakeAccessible");
            case "com/google/gson/internal/bind/ReflectiveTypeAdapterFactory",
                    "com/google/gson/internal/bind/ArrayTypeAdapter",
                    "com/google/gson/internal/bind/TreeTypeAdapter" -> name.equals("<init>");
            default -> false;
        };
    }

    /**
     * One {@link #model} call: the receiver ({@code Gson}'s members) or the {@code Gson}
     * argument (a factory's {@code create}) is swapped for its twin, then the call runs as
     * written.
     */
    static Object invoke(String owner, Object[] args, GameCommands.AsWritten asWritten) throws Throwable {
        Twins.swap(args, owner.equals(GSON) ? 0 : 1);
        return asWritten.run(args);
    }

    /**
     * The twins, by the mod's {@code Gson} (identity: {@code Gson} keeps {@code Object}'s).
     * Typed {@code Object} and reached reflectively: the runtime compiles and loads without Gson
     * on its class path (several tests build it with none), so nothing here links against a Gson
     * type. The Gson types come from the mod's own {@code Gson}'s class loader.
     */
    static final class Twins {
        private static final String GSON_NAME = "com.google.gson.Gson";
        private static final Map<Object, Object> TWINS = new WeakHashMap<>();
        /** The twins themselves, which are their own twin. */
        private static final Set<Object> FILTERED_GSONS = Collections.newSetFromMap(new WeakHashMap<>());

        static void swap(Object[] args, int slot) throws Throwable {
            // `Gson` is final, so its class name is the whole test.
            if (args.length > slot && args[slot] != null
                    && args[slot].getClass().getName().equals(GSON_NAME)) {
                args[slot] = twin(args[slot]);
            }
        }

        /** {@code gson} with {@link Filter} evaluated first: made once per {@code Gson}. */
        static Object twin(Object gson) throws Throwable {
            synchronized (TWINS) {
                if (FILTERED_GSONS.contains(gson)) return gson;
                Object twin = TWINS.get(gson);
                if (twin == null) {
                    // `gson.newBuilder().addReflectionAccessFilter(filter).create()`.
                    // `addReflectionAccessFilter` puts a filter first: it decides before any the
                    // mod added, which the twin keeps (`newBuilder`).
                    Members members = MEMBERS.get(gson.getClass());
                    Object builder = call(members.newBuilder, gson);
                    call(members.addFilter, builder, members.filter);
                    twin = call(members.create, builder);
                    TWINS.put(gson, twin);
                    FILTERED_GSONS.add(twin);
                }
                return twin;
            }
        }

        /** {@code method.invoke}, with what the call threw rethrown as itself. */
        private static Object call(Method method, Object receiver, Object... args) throws Throwable {
            try {
                return method.invoke(receiver, args);
            } catch (InvocationTargetException e) {
                throw e.getCause();
            }
        }

        /** The Gson members a twin is built with, and the filter, per {@code Gson} class. */
        private record Members(Method newBuilder, Method addFilter, Method create, Object filter) {}

        private static final ClassValue<Members> MEMBERS = new ClassValue<>() {
            @Override
            protected Members computeValue(Class<?> gson) {
                try {
                    ClassLoader loader = gson.getClassLoader();
                    Class<?> filterType = Class.forName("com.google.gson.ReflectionAccessFilter", false, loader);
                    Method newBuilder = gson.getMethod("newBuilder");
                    Class<?> builder = newBuilder.getReturnType();
                    return new Members(newBuilder,
                            builder.getMethod("addReflectionAccessFilter", filterType),
                            builder.getMethod("create"),
                            Filter.of(filterType));
                } catch (ReflectiveOperationException e) {
                    // Not Gson 2.11+ (no filters): no twin can be made, so the call is refused.
                    throw decaf.rt.Bridge.refuse("com/google/gson/Gson: no ReflectionAccessFilter in "
                            + gson.getName() + " (r5b B3')");
                }
            }
        };
    }

    /**
     * Refuses, counted, reflection into a class of {@link #FILTERED}; undecided on every other
     * class, so the mod's own filters and Gson's defaults decide as before. Gson asks before it
     * reads a field or calls a constructor (serializing and deserializing alike), for each class
     * of a type's hierarchy.
     *
     * <p>A {@link Proxy} of Gson's {@code ReflectionAccessFilter} (no Gson type at compile time,
     * see {@link Twins}). A {@code Refused} is an {@code Error}, so the proxy throws it as it is.
     */
    static final class Filter implements InvocationHandler {
        private final Object indecisive;

        private Filter(Object indecisive) {
            this.indecisive = indecisive;
        }

        /** The filter, implementing {@code filterType}, Gson's {@code ReflectionAccessFilter}. */
        static Object of(Class<?> filterType) throws ReflectiveOperationException {
            Class<?> result = Class.forName(filterType.getName() + "$FilterResult", false, filterType.getClassLoader());
            Object indecisive = result.getField("INDECISIVE").get(null);
            return Proxy.newProxyInstance(filterType.getClassLoader(), new Class<?>[] {filterType},
                    new Filter(indecisive));
        }

        @Override
        public Object invoke(Object proxy, Method method, Object[] args) {
            return switch (method.getName()) {
                case "check" -> check((Class<?>) args[0]);
                case "equals" -> proxy == args[0];
                case "hashCode" -> System.identityHashCode(proxy);
                default -> "decaf GameGson filter";
            };
        }

        private Object check(Class<?> rawClass) {
            String name = rawClass.getName();
            for (String prefix : FILTERED) {
                if (name.startsWith(prefix)) {
                    throw decaf.rt.Bridge.refuse("com/google/gson/Gson: reflection into "
                            + name.replace('.', '/') + " (r5b B3')");
                }
            }
            return indecisive;
        }
    }
}
