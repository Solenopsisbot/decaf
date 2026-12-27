package decaf.rt.placeholder;

import decaf.rt.Bridge;
import decaf.rt.Placeholder;
import decaf.rt.Placeholders;
import decaf.rt.Refused;

import java.lang.ref.WeakReference;
import java.util.Collection;
import java.util.Map;
import java.util.Set;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Function;

/**
 * The counted read of {@code DispenserBlock.DISPENSER_REGISTRY} (docs/hotspot/bridge.md). It is a
 * placeholder like any other: the read is counted and the contents are never claimed. Only
 * {@code get(Items.BRUSH)} is answered, with the behavior 26.3 itself registers for the brush, while
 * the bridge can say that the entry is still there. Any other key is refused, never called absent.
 *
 * <p>The facts, from javap of 26.3: the map is an {@code IdentityHashMap}, stored once by
 * {@code <clinit>}, so {@code get} runs no code but its own. {@code DispenseItemBehavior.bootStrap}
 * registers a new {@code DispenseItemBehavior$11} for {@code Items.BRUSH} before any mod's entrypoint.
 *
 * <p>Every other use is refused. The game would go on from there, and may replace the entry, so from
 * then on the bridge answers no {@code get} either ({@link Placeholders#used} tells it).
 */
public final class DispenserBehaviors implements Map<Object, Object>, Placeholder {
    /** The counted field read this stands for, as {@code owner#name descriptor}. */
    public static final String CALL =
            "net/minecraft/world/level/block/DispenserBlock#DISPENSER_REGISTRYLjava/util/Map;";
    static final String GET = "get(Ljava/lang/Object;)Ljava/lang/Object;";

    // The two fields every generated placeholder declares (Placeholders.FIELDS).
    @SuppressWarnings("unused") private final String $decaf$key;
    @SuppressWarnings("unused") private final String $decaf$call;
    /** The mod loader of the session that read the field. No other session gets an answer. */
    private final WeakReference<?> loader;

    /** Called by {@link Placeholders} with the bridge state held: no native, nothing thrown. */
    public DispenserBehaviors(String key, String call, WeakReference<?> loader) {
        this.$decaf$key = key;
        this.$decaf$call = call;
        this.loader = loader;
    }

    private Refused use(String member) {
        return Placeholders.used(this, "java/util/Map#" + member);
    }

    @Override
    public Object get(Object key) {
        // An unknown operand names its own producer.
        if (Placeholders.isPlaceholder(key)) {
            throw Placeholders.unknownDispenserKey(key, "java/util/Map#" + GET);
        }
        Object behavior = Placeholders.currentLoader(loader) ? Bridge.dispenserBrushBehavior(key) : null;
        if (behavior != null) return behavior;
        throw use(GET);
    }

    // Every other member is a use of the unknown map.

    @Override public int size() { throw use("size()I"); }
    @Override public boolean isEmpty() { throw use("isEmpty()Z"); }
    @Override public boolean containsKey(Object key) { throw use("containsKey(Ljava/lang/Object;)Z"); }
    @Override public boolean containsValue(Object value) { throw use("containsValue(Ljava/lang/Object;)Z"); }
    @Override public Object put(Object key, Object value) { throw use("put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"); }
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
