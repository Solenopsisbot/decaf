package decaf.rt.placeholder;

import decaf.rt.Placeholder;
import decaf.rt.Placeholders;
import decaf.rt.Refused;

import java.util.Collection;
import java.util.Map;
import java.util.Set;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Function;

/**
 * The counted read of {@code ContainerComponentManipulators.ALL_MANIPULATORS}
 * (docs/hotspot/bridge.md, "The container manipulator map"). It is a placeholder like any
 * other: the read is counted and the contents are never claimed. Two operations have an
 * outcome that does not depend on the contents, and only those are answered:
 *
 * <ul>
 *   <li>{@code synchronized} on it ({@link Placeholders#checked}). The bridge keeps one object
 *       for the field for the whole session, so every reader locks the same monitor.</li>
 *   <li>{@code put(type, value)} with a component type of the host's.</li>
 * </ul>
 *
 * <p>The facts, from javap of the 26.3 server and client (the five classes are the same bytes in
 * both) and a run of the server's own classes:
 * <ul>
 *   <li>{@code <clinit>} stores {@code Stream.collect(Collectors.toMap(..))} into the public
 *       static final field once. On JDK 25 that is a {@code java.util.HashMap}. It is never
 *       null and never replaced, and it is writable.</li>
 *   <li>The game reads it in one place, the lookup behind {@code CODEC}, and never locks it.</li>
 *   <li>{@code DataComponentType$Builder$SimpleType} is the game's only component type. Neither it
 *       nor the interface overrides {@code hashCode} or {@code equals} or is
 *       {@code Comparable}, so {@code HashMap.put} compares such a key by identity, runs no
 *       code but the map's own, never throws and never looks at the value.</li>
 * </ul>
 *
 * <p>The write matters to the game: that lookup is how loot functions find the manipulator.
 * No host model holds the map, so the write is not delivered. It is counted under
 * {@link #WRITE}, and the previous mapping is a counted placeholder which refuses every use.
 *
 * <p>Nothing is answered until the bridge admits this object for the running session, nor when
 * a selected game Mixin may have changed one of the classes above
 * ({@link Placeholders#liveManipulators}).
 */
public final class ManipulatorWrites implements Map<Object, Object>, Placeholder {
    private static final String OWNER =
            "net/minecraft/world/level/storage/loot/ContainerComponentManipulators";
    /** The counted field read this stands for, as {@code owner#name descriptor}. */
    public static final String CALL = OWNER + "#ALL_MANIPULATORSLjava/util/Map;";
    /** The count key of a skipped write: the host map never sees it. */
    static final String WRITE = "ALL_MANIPULATORS.put";
    static final String PUT = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";

    // The two fields every generated placeholder declares (Placeholders.FIELDS).
    @SuppressWarnings("unused") private final String $decaf$key;
    @SuppressWarnings("unused") private final String $decaf$call;

    /** Called by {@link Placeholders} with the bridge state held: no native, nothing thrown. */
    public ManipulatorWrites(String key, String call) {
        this.$decaf$key = key;
        this.$decaf$call = call;
    }

    private Refused use(String member) {
        return Placeholders.used(this, "java/util/Map#" + member);
    }

    @Override
    public Object put(Object key, Object value) {
        // An unknown key names its own producer. Any other key could be null or a mod's own
        // DataComponentType, whose hashCode and equals would run against unknown keys.
        if (Placeholders.isPlaceholder(key)) throw Placeholders.used(key, "java/util/Map#put" + PUT);
        if (!Placeholders.liveManipulators(this) || !Placeholders.hostComponentType(key)) {
            throw use("put" + PUT);
        }
        decaf.rt.sandbox.Boundary.countTrusted(OWNER, WRITE, PUT);
        return Placeholders.forCall(Object.class, OWNER, WRITE, PUT);
    }

    // Every other member is a use of the unknown map.

    @Override public int size() { throw use("size()I"); }
    @Override public boolean isEmpty() { throw use("isEmpty()Z"); }
    @Override public boolean containsKey(Object key) { throw use("containsKey(Ljava/lang/Object;)Z"); }
    @Override public boolean containsValue(Object value) { throw use("containsValue(Ljava/lang/Object;)Z"); }
    @Override public Object get(Object key) { throw use("get(Ljava/lang/Object;)Ljava/lang/Object;"); }
    @Override public Object remove(Object key) { throw use("remove(Ljava/lang/Object;)Ljava/lang/Object;"); }
    @Override public void putAll(Map<?, ?> m) { throw use("putAll(Ljava/util/Map;)V"); }
    @Override public void clear() { throw use("clear()V"); }
    @Override public Set<Object> keySet() { throw use("keySet()Ljava/util/Set;"); }
    @Override public Collection<Object> values() { throw use("values()Ljava/util/Collection;"); }
    @Override public Set<Entry<Object, Object>> entrySet() { throw use("entrySet()Ljava/util/Set;"); }
    @Override public Object getOrDefault(Object key, Object fallback) {
        throw use("getOrDefault(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;");
    }
    @Override public void forEach(BiConsumer<? super Object, ? super Object> action) {
        throw use("forEach(Ljava/util/function/BiConsumer;)V");
    }
    @Override public void replaceAll(BiFunction<? super Object, ? super Object, ?> function) {
        throw use("replaceAll(Ljava/util/function/BiFunction;)V");
    }
    @Override public Object putIfAbsent(Object key, Object value) {
        throw use("putIfAbsent(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;");
    }
    @Override public boolean remove(Object key, Object value) {
        throw use("remove(Ljava/lang/Object;Ljava/lang/Object;)Z");
    }
    @Override public boolean replace(Object key, Object oldValue, Object newValue) {
        throw use("replace(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z");
    }
    @Override public Object replace(Object key, Object value) {
        throw use("replace(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;");
    }
    @Override public Object computeIfAbsent(Object key, Function<? super Object, ?> function) {
        throw use("computeIfAbsent(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;");
    }
    @Override public Object computeIfPresent(Object key, BiFunction<? super Object, ? super Object, ?> function) {
        throw use("computeIfPresent(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;");
    }
    @Override public Object compute(Object key, BiFunction<? super Object, ? super Object, ?> function) {
        throw use("compute(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;");
    }
    @Override public Object merge(Object key, Object value, BiFunction<? super Object, ? super Object, ?> function) {
        throw use("merge(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;");
    }
    @Override public boolean equals(Object other) { throw use("equals(Ljava/lang/Object;)Z"); }
    @Override public int hashCode() { throw use("hashCode()I"); }
    @Override public String toString() { throw use("toString()Ljava/lang/String;"); }
}
