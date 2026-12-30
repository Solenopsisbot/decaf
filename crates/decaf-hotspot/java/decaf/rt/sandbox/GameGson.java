package decaf.rt.sandbox;

import java.lang.reflect.Field;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Set;
import java.util.WeakHashMap;

// Nothing here names a Gson type: the runtime compiles and runs without Gson on its class path
// (several tests build it with no library at all). Gson is reached reflectively, from the class
// loader of the mod's own `Gson` or `GsonBuilder`.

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
 * away would gate every Gson call a mod makes (every config file), so the gate is narrower.
 *
 * <p><b>Every {@code Gson} a mod makes is filtered from birth</b> ({@link Filtered}). Gson's own
 * switch for this is a {@code ReflectionAccessFilter}: Gson asks a {@code Gson}'s filters, in
 * order, before it reads a class's fields or calls its constructor. {@link Filter} refuses,
 * counted, every class of {@link #FILTERED} and decides nothing about any other class, so the
 * mod's own filters and Gson's defaults decide as before. It goes first in the mod's
 * {@code Gson}'s own list, so a mod's {@code ReflectionAccessFilter} that allows everything can't
 * overrule it. The mod's {@code Gson} <i>is</i> the filtered one: a {@code TypeAdapterFactory} it
 * registered is handed that same object ({@code gson == myGson} holds, as in the game).
 * <ul>
 * <li>{@code GsonBuilder#create()} ({@link #model}): the filter goes first in the builder's
 *     filter list for the call, which then runs as written, and the list is put back exactly
 *     as it was. The builder's list is private: no public member shows it.
 * <li>{@code new Gson()} ({@link #madeDefault}, the rewrite's hook right after the
 *     constructor): Gson's default {@code Gson}s share one constructor table, one
 *     {@code @JsonAdapter} factory and one factory list ({@code GsonBuilder.DEFAULT_*}), which
 *     have no filter. The new {@code Gson}'s references to them (and its empty filter list) are
 *     pointed at one filtered default {@code Gson}'s, built once, so a mod's default
 *     {@code Gson}s share them as the game's do: {@code toString} is the same for every one, as
 *     it is in the game. Excluder, naming strategy and every setting are untouched.
 * </ul>
 * What shows the filter: nothing public. {@code toString} prints the factories and the instance
 * creators, never the filters; {@code newBuilder()} copies them into the builder's private list;
 * {@code excluder()} and {@code fieldNamingStrategy()} don't hold them.
 *
 * <p><b>A {@code Gson} the sandbox didn't make</b> (Gson's reflection can construct one, through a
 * mod-built {@code ConstructorConstructor}) has no filter. A mod's call of a serializing
 * {@code Gson} member on one, or of a factory's {@code create(Gson, TypeToken)} handed one, is
 * refused, counted ({@link #invoke}). Nothing is swapped: the mod never holds a {@code Gson} it
 * didn't ask for.
 *
 * <p><b>Refused members</b> ({@link #refused}), each counted: the public members that build Gson's
 * reflection with no {@code Gson} filter in the way. {@code ReflectionHelper.makeAccessible} and
 * {@code tryMakeAccessible} (a mod's own {@code setAccessible}, under Gson's allowance), and
 * {@code ReflectiveTypeAdapterFactory}'s constructor (it takes its own filter list). The
 * constructors of {@code ArrayTypeAdapter} and {@code TreeTypeAdapter} take a {@code Gson} their
 * adapters later serialize with: on a filtered one the filter would refuse, but on one the
 * sandbox didn't make nothing would, so they refuse whatever they're handed. Each member of
 * Gson 2.14 (MC 26.3's) that takes a {@code Gson} is one of these, a factory's {@code create}, or
 * {@code Gson}'s own.
 *
 * <p>Stricter than the game, counted, never a wrong answer: a mod's own {@code
 * CommandDispatcher} (or a mod subclass of one) can't be bound by reflection either, since the
 * filter sees classes, not objects.
 */
final class GameGson {
    private GameGson() {}

    private static final String GSON = "com/google/gson/Gson";
    private static final String BUILDER = "com/google/gson/GsonBuilder";
    private static final String CREATE_DESC =
            "(Lcom/google/gson/Gson;Lcom/google/gson/reflect/TypeToken;)Lcom/google/gson/TypeAdapter;";

    /** Packages (binary names) whose classes Gson may not reflect into for a mod. */
    private static final String[] FILTERED = {"com.mojang.brigadier.", "net.minecraft.commands."};

    /** Whether a mod's {@code new Gson()} is filtered right after it (the rewrite's INIT hook). */
    static boolean made(String owner, String name, String type) {
        return owner.equals(GSON) && name.equals("<init>") && type.equals("()V");
    }

    /**
     * Whether a mod's call of {@code owner#name type} (the declaring owner) is modelled:
     * {@code GsonBuilder#create()}, which makes a filtered {@code Gson}, and every member that
     * serializes with a {@code Gson} or hands out its adapters (a serializing {@code Gson}
     * member, any factory's {@code create(Gson, TypeToken)}), which refuses a {@code Gson} the
     * sandbox didn't make. By name and type only: no Gson class is loaded to answer.
     */
    static boolean model(String owner, String name, String type) {
        if (!owner.startsWith("com/google/gson/")) return false;
        if (owner.equals(GSON)) {
            return switch (name) {
                case "toJson", "toJsonTree", "getAdapter", "getDelegateAdapter" -> true;
                default -> false;
            };
        }
        if (owner.equals(BUILDER)) return name.equals("create") && type.equals("()Lcom/google/gson/Gson;");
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
     * One {@link #model} call. {@code GsonBuilder#create()} makes a filtered {@code Gson}; every
     * other call runs as written on the {@code Gson} it names (the receiver of {@code Gson}'s
     * members, a factory's first argument), refused if the sandbox didn't make it.
     */
    static Object invoke(String owner, Object[] args, GameCommands.AsWritten asWritten) throws Throwable {
        if (owner.equals(BUILDER)) return Filtered.create(args[0], asWritten);
        Object gson = args[owner.equals(GSON) ? 0 : 1];
        if (gson != null && !Filtered.MADE.contains(gson)) {
            throw decaf.rt.Bridge.refuse("com/google/gson/Gson: a Gson the sandbox did not make (r5b B3')");
        }
        return asWritten.run(args);
    }

    /** Whether {@code value} is Decaf's own {@link Filter} proxy installed on every Gson. */
    static boolean isFilter(Object value) {
        return value != null && Proxy.isProxyClass(value.getClass())
                && Proxy.getInvocationHandler(value) instanceof Filter;
    }

    /** The rewrite's hook right after a mod's {@code new Gson()}: see the class docs. */
    static void madeDefault(Object gson) throws ReflectiveOperationException {
        Filtered.adoptDefault(gson);
    }

    /** The {@code Gson}s the sandbox made for mods, all filtered, and how it makes them. */
    static final class Filtered {
        /** By identity: {@code Gson} keeps {@code Object}'s {@code equals} and {@code hashCode}. */
        static final Set<Object> MADE = Collections.synchronizedSet(Collections.newSetFromMap(new WeakHashMap<>()));

        /** {@code builder.create()} with {@link Filter} first in the builder's list for the call. */
        @SuppressWarnings("unchecked")
        static Object create(Object builder, GameCommands.AsWritten asWritten) throws Throwable {
            Library library = Library.of(builder.getClass().getClassLoader());
            synchronized (builder) {
                ArrayDeque<Object> filters = (ArrayDeque<Object>) library.builderFilters.get(builder);
                List<Object> before = new ArrayList<>(filters);
                // Once, first: a builder copied from a filtered `Gson` (`newBuilder`) holds it
                // already, maybe behind a filter the mod added since.
                filters.removeIf(filter -> filter == library.filter);
                filters.addFirst(library.filter);
                try {
                    Object gson = asWritten.run(new Object[] {builder});
                    MADE.add(gson);
                    return gson;
                } finally {
                    filters.clear();
                    filters.addAll(before);
                }
            }
        }

        /**
         * A mod's {@code new Gson()}, just constructed with Gson's shared unfiltered defaults,
         * gets the filtered defaults instead (nothing else has seen it yet).
         */
        static void adoptDefault(Object gson) throws ReflectiveOperationException {
            Library library = Library.of(gson.getClass().getClassLoader());
            for (Field field : library.defaults) field.set(gson, field.get(library.template));
            MADE.add(gson);
        }
    }

    /** Gson's members, the sandbox's filter and the default template, per Gson class loader. */
    private static final class Library {
        private static final java.util.Map<ClassLoader, Library> LIBRARIES = new WeakHashMap<>();

        /** {@code GsonBuilder.reflectionFilters}, the builder's private filter list. */
        final Field builderFilters;
        /** {@code Gson}'s fields that hold, or are built from, its filter list. */
        final List<Field> defaults;
        /** The filter, a {@code ReflectionAccessFilter} of this loader's Gson. */
        final Object filter;
        /** A default {@code Gson} built with the filter: the one every mod default shares. */
        final Object template;

        private Library(ClassLoader loader) throws ReflectiveOperationException {
            Class<?> gson = Class.forName("com.google.gson.Gson", false, loader);
            Class<?> builder = Class.forName("com.google.gson.GsonBuilder", false, loader);
            Class<?> filterType = Class.forName("com.google.gson.ReflectionAccessFilter", false, loader);
            filter = Filter.of(filterType);
            builderFilters = accessible(builder.getDeclaredField("reflectionFilters"));
            List<Field> fields = new ArrayList<>();
            for (String name : new String[] {"reflectionFilters", "constructorConstructor", "jsonAdapterFactory", "factories"}) {
                fields.add(accessible(gson.getDeclaredField(name)));
            }
            defaults = List.copyOf(fields);
            // Runtime code, not rewritten: this `create` is Gson's own, not the model's.
            Object fresh = builder.getConstructor().newInstance();
            builder.getMethod("addReflectionAccessFilter", filterType).invoke(fresh, filter);
            template = builder.getMethod("create").invoke(fresh);
        }

        private static Field accessible(Field field) {
            field.setAccessible(true);
            return field;
        }

        /**
         * This loader's, made on first use. A Gson whose members differ from 2.14's (no filters,
         * other field names) can't be filtered, so its {@code Gson}s are refused, counted.
         */
        static Library of(ClassLoader loader) {
            synchronized (LIBRARIES) {
                Library library = LIBRARIES.get(loader);
                if (library == null) {
                    try {
                        library = new Library(loader);
                    } catch (ReflectiveOperationException | RuntimeException e) {
                        throw decaf.rt.Bridge.refuse("com/google/gson/Gson: a Gson the sandbox can't filter ("
                                + e + ") (r5b B3')");
                    }
                    LIBRARIES.put(loader, library);
                }
                return library;
            }
        }
    }

    /**
     * Refuses, counted, reflection into a class of {@link #FILTERED}; undecided on every other
     * class, so the mod's own filters and Gson's defaults decide as before. Gson asks before it
     * reads a field or calls a constructor (serializing and deserializing alike), for each class
     * of a type's hierarchy.
     *
     * <p>A {@link Proxy} of Gson's {@code ReflectionAccessFilter} (no Gson type at compile time).
     * A {@code Refused} is an {@code Error}, so the proxy throws it as it is.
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
            if (RealLoads.isLoaderClass(rawClass) || name.startsWith("decaf.")) {
                RealLoads.loaderHanded("com/google/gson/Gson", "reflect");
                Boundary.countInert("com/google/gson/Gson", "reflect", "(Ljava/lang/Class;)V");
                throw decaf.rt.Refused.alreadyCounted("com/google/gson/Gson: reflection into "
                        + name.replace('.', '/'));
            }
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
