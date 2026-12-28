package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Member;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;

/**
 * Fabric Loader 0.20.1's entrypoint storage, for a mod that reaches it by reflection to add an
 * entrypoint (docs/hotspot/fabric.md, "The loader's entrypoint storage").
 *
 * <p>{@code FabricLoaderImpl.entrypointStorage} is one {@code EntrypointStorage}, whose
 * {@code entryMap} is a {@code HashMap<String, List<Entry>>}. {@code FabricLoaderImpl.setupMods}
 * fills it before {@code preLaunch}: for each mod in loader order and each key of its metadata, one
 * {@code new NewEntry(mod, adapter, value)} per declaration, in an {@code ArrayList}. Every later
 * query and every later stage reads that map.
 *
 * <p>Three members are answered, and nothing else of these classes: reading the two fields, and
 * {@code NewEntry}'s constructor. The storage and the entries are bare objects of the production
 * shims, as {@code Entrypoints}' containers are. The map and its lists are the real JDK classes
 * with the declared entries, so what a mod does to them needs no model. From the moment a mod
 * holds the map, {@link Entrypoints} reads it for every query and the driver reads it at the start
 * of every stage. The one change either accepts is an entry this class made, added after the
 * declared ones. Any other content refuses there.
 *
 * <p>Off unless the driver dispatches what is added ({@link #enable}).
 */
public final class LoaderStorage {
    private LoaderStorage() {}

    private static final String LOADER = "net.fabricmc.loader.impl.FabricLoaderImpl";
    private static final String STORAGE = "net.fabricmc.loader.impl.entrypoint.EntrypointStorage";
    private static final String NEW_ENTRY = STORAGE + "$NewEntry";
    private static final String CONTAINER = "net.fabricmc.loader.impl.ModContainerImpl";
    private static final String ADAPTER_API = "net.fabricmc.loader.api.LanguageAdapter";
    private static final String ADAPTER = "net.fabricmc.loader.impl.util.DefaultLanguageAdapter";

    private static boolean enabled;
    private static Object storage;
    private static Object adapter;
    /** The loader's map once a mod asked for it, or null. */
    private static HashMap<String, List<Object>> entryMap;
    /** The slot of each {@code NewEntry} made here. */
    private static final IdentityHashMap<Object, Integer> slots = new IdentityHashMap<>();
    /** The mod container each added entry was built with, by slot. */
    private static final Map<Integer, Object> providers = new HashMap<>();

    static synchronized void reset() {
        enabled = false;
        storage = null;
        adapter = null;
        entryMap = null;
        slots.clear();
        providers.clear();
    }

    /** The driver runs the entries a mod adds: it asks {@link Entrypoints#added} at each stage. */
    public static synchronized void enable() {
        enabled = true;
    }

    /** Whether {@code member} is one of the three this class answers, on this launch's shims. */
    public static synchronized boolean answers(Member member) {
        Class<?> owner = member.getDeclaringClass();
        if (!enabled || !(Driver.loader instanceof FabricClassLoader)
                || owner.getClassLoader() != Driver.loader.getParent()) return false;
        return switch (member) {
            case Field field -> !Modifier.isStatic(field.getModifiers())
                    && (owner.getName().equals(LOADER) && field.getName().equals("entrypointStorage")
                            && field.getType().getName().equals(STORAGE)
                        || owner.getName().equals(STORAGE) && field.getName().equals("entryMap")
                            && field.getType() == Map.class);
            case Constructor<?> constructor -> {
                Class<?>[] types = constructor.getParameterTypes();
                yield owner.getName().equals(NEW_ENTRY) && types.length == 3
                        && types[0].getName().equals(CONTAINER) && types[1].getName().equals(ADAPTER_API)
                        && types[2] == String.class;
            }
            default -> false;
        };
    }

    /**
     * {@code field.get(target)} of one of the two fields. The caller made the raw read first, so
     * the JDK has checked access and the receiver's type.
     */
    public static synchronized Object read(Field field, Object target) throws Throwable {
        if (field.getName().equals("entrypointStorage")) {
            // The class is final and the loader its only instance.
            if (!Entrypoints.launchLoader(target)) throw refuse("a loader of another launch");
            if (storage == null) storage = bare(STORAGE);
            return storage;
        }
        if (target != storage) throw refuse("a storage of another launch");
        if (entryMap == null) {
            entryMap = build();
            Bridge.exposeEntrypointStorage();
        }
        return entryMap;
    }

    /** {@code new NewEntry(mod, adapter, value)} by reflection, on an accessible constructor. */
    public static synchronized Object construct(Constructor<?> constructor, Object[] supplied) throws Throwable {
        // Only `setAccessible` opens this class, which is not public. The JDK's own complaints about
        // the arguments are not modelled.
        if (!constructor.canAccess(null) || supplied == null || supplied.length != 3) {
            throw refuse("NewEntry built without access or with other arguments");
        }
        Object[] args = supplied.clone();
        if (args[0] == null || !args[0].getClass().getName().equals(CONTAINER)
                || args[0].getClass().getClassLoader() != Driver.loader.getParent()) {
            throw refuse("NewEntry without one of the loader's mod containers");
        }
        if (args[1] == null || args[1] != adapter) throw refuse("NewEntry with another language adapter");
        if (!(args[2] instanceof String value)) throw refuse("NewEntry without a value");
        String[] parts = value.split("::");
        if (parts.length < 1 || parts.length > 2 || parts[0].isEmpty() || !String.join("::", parts).equals(value)) {
            throw refuse("NewEntry with the value " + value);
        }
        Object entry = bare(NEW_ENTRY);
        int slot = Entrypoints.declare(parts[0], parts.length == 2 ? parts[1] : "", Entrypoints.modId(args[0]), value);
        slots.put(entry, slot);
        providers.put(slot, args[0]);
        return entry;
    }

    /** {@code DefaultLanguageAdapter.INSTANCE} as mod code reads it, or null when it is not answered. */
    public static synchronized Object languageAdapter() throws Throwable {
        if (!enabled) return null;
        if (adapter == null) adapter = bare(ADAPTER);
        return adapter;
    }

    /** The container an added entry was built with, or null for a declared one. */
    static synchronized Object provider(int slot) {
        return providers.get(slot);
    }

    /**
     * The slots of {@code kind} in the map a mod holds, or null while no mod has it: the declared
     * ones first, then those added.
     */
    static synchronized List<Integer> slots(String kind) {
        if (entryMap == null) return null;
        List<Integer> declared = Entrypoints.declaredSlots(kind);
        Object list = entryMap.get(kind);
        if (list == null) {
            if (declared.isEmpty() && !entryMap.containsKey(kind)) return declared;
            throw refuse("the entries of " + kind + " were removed");
        }
        if (list.getClass() != ArrayList.class) throw refuse("the entries of " + kind + " are in another list");
        var result = new ArrayList<Integer>();
        for (Object entry : (ArrayList<?>) list) {
            Integer slot = slots.get(entry);
            if (slot == null) throw refuse("the entries of " + kind + " hold an object of the mod's own");
            int at = result.size();
            if (at < declared.size() ? !slot.equals(declared.get(at)) : !providers.containsKey(slot)) {
                throw refuse("the entries of " + kind + " were reordered or removed");
            }
            // One entry in two places shares its instances between them, which no slot does.
            if (result.contains(slot) || !Entrypoints.adopt(slot, kind)) {
                throw refuse("an added entry is in the storage twice");
            }
            result.add(slot);
        }
        if (result.isEmpty() || result.size() < declared.size()) {
            throw refuse("the entries of " + kind + " were removed");
        }
        return result;
    }

    /**
     * The map as {@code FabricLoaderImpl.setupMods} leaves it. Its iteration order is the
     * {@code HashMap}'s own. That depends on the order keys were added only for keys that share a
     * bucket, and a mod's own keys come from its metadata's {@code HashMap}, in an order the slots
     * do not have. So two keys one mod adds to one bucket refuse.
     */
    private static HashMap<String, List<Object>> build() throws Throwable {
        var map = new HashMap<String, List<Object>>();
        var first = new HashMap<String, String>();
        int count = Entrypoints.declaredCount();
        for (int slot = 0; slot < count; slot++) {
            String kind = Entrypoints.kind(slot);
            first.putIfAbsent(kind, Entrypoints.providerId(slot));
            Object entry = bare(NEW_ENTRY);
            slots.put(entry, slot);
            map.computeIfAbsent(kind, k -> new ArrayList<>()).add(entry);
        }
        // `HashMap` doubles its 16 buckets when more than three quarters of them are used.
        int buckets = 16;
        while (map.size() > buckets * 3 / 4) buckets *= 2;
        var owners = new HashMap<String, String>();
        for (var key : first.entrySet()) {
            int hash = key.getKey().hashCode();
            String place = ((hash ^ (hash >>> 16)) & (buckets - 1)) + " " + key.getValue();
            String other = owners.put(place, key.getKey());
            if (other != null) throw refuse("the order of the keys " + other + " and " + key.getKey());
        }
        return map;
    }

    /** A bare object of a loader shim: its {@code (Marker)} constructor runs only {@code Object}'s. */
    private static Object bare(String name) throws Throwable {
        Class<?> shim = Class.forName(name, false, Driver.loader);
        if (shim.getClassLoader() != Driver.loader.getParent() || !Modifier.isFinal(shim.getModifiers())
                || shim.getSuperclass() != Object.class) {
            throw refuse("no exact shim of " + name);
        }
        MethodHandle make = MethodHandles.privateLookupIn(shim, MethodHandles.lookup())
                .findConstructor(shim, MethodType.methodType(void.class, decaf.rt.Marker.class));
        return make.invoke((decaf.rt.Marker) null);
    }

    private static decaf.rt.Refused refuse(String why) {
        return Bridge.refuse("net/fabricmc/loader/impl/entrypoint/EntrypointStorage: " + why);
    }
}
