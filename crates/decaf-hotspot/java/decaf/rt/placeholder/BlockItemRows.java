package decaf.rt.placeholder;

import decaf.rt.Bridge;
import decaf.rt.Placeholder;
import decaf.rt.Placeholders;
import decaf.rt.Refused;
import decaf.rt.sandbox.Boundary;

import java.util.Collection;
import java.util.Map;
import java.util.Set;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Function;

/**
 * {@code Item.BY_BLOCK} as Fabric's {@code BlockItemTracker} hands it to a registered item's own
 * {@code registerBlocks} (Farmer's Delight's tomato seeds, which file a second block).
 *
 * <p>26.3 stores a {@code HashMap} there. Its contents are not known, so this is a placeholder of
 * that field and refuses every use but one: {@code put} of a mod's own block, which writes that
 * block's row whatever else the map holds. The bridge keeps the row ({@code block_item_put.rs}) and
 * says whether the previous one is known to be missing. If not, {@code put} answers a counted
 * placeholder.
 */
public final class BlockItemRows implements Map<Object, Object>, Placeholder {
    private static final String OWNER = "net/minecraft/world/item/Item";
    private static final String FIELD = "BY_BLOCK";
    private static final String DESC = "Ljava/util/Map;";
    private static final String PUT = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";

    // Read by Placeholders (FIELDS) and by the bridge, as in ByClassWrites.
    @SuppressWarnings("unused") private final String $decaf$key = Placeholders.callKey(OWNER, FIELD, DESC);
    @SuppressWarnings("unused") private final String $decaf$call = OWNER + "#" + FIELD + DESC;
    /** The mod reached for something else: where the game goes on, it may write any row. */
    private boolean refused;

    /** Called by the bridge ({@code block_item_put.rs}). */
    static Object create() {
        return new BlockItemRows();
    }

    /** Called by the bridge once {@code registerBlocks} has returned. */
    boolean refused() {
        return refused;
    }

    private Refused use(String member) {
        refused = true;
        return Placeholders.used(this, "java/util/Map#" + member);
    }

    @Override
    public Object put(Object block, Object item) {
        boolean first;
        try {
            first = Bridge.putBlockItemRow(block, item);
        } catch (Throwable unsupported) {
            refused = true;
            throw unsupported;
        }
        if (first) return null;
        Boundary.countTrusted(OWNER, FIELD + ".put", PUT);
        return Placeholders.forCall(Object.class, OWNER, FIELD + ".put", PUT);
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
