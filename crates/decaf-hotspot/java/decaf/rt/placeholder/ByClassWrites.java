package decaf.rt.placeholder;

import decaf.rt.GameMixins;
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
 * P8 (w1220, docs/hotspot/mixin.md, "Pinned static accessors"): the counted read of
 * {@code ArgumentTypeInfos.BY_CLASS} that CreativeCore's pinned accessor proxy
 * ({@code fabric.ClientMapAccessor}) hands to mod code. It is a placeholder like any other:
 * the read is counted, and every use the JVM lets an object see is refused with the
 * placeholder text naming that read. The one exception is a write whose effect is known
 * without the map's contents.
 *
 * <p>The facts, from javap of the 26.3 dedicated server and of the 26.3 client jar (sha256
 * {@code 4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d}), which agree:
 * <ul>
 *   <li>{@code ArgumentTypeInfos.<clinit>} stores {@code Maps.newHashMap()}, a
 *       {@code java.util.HashMap}, into the private static final {@code BY_CLASS}. Vanilla
 *       only {@code put}s into it ({@code register}) and reads it ({@code isClassRecognized},
 *       {@code byClass}).</li>
 *   <li>{@code HashMap.put(key, value)} with a {@code Class} key runs no code but the map's own:
 *       {@code Class} overrides neither {@code hashCode} nor {@code equals} and is not
 *       {@code Comparable}, so hashing, a bucket collision and a tree bin all decide by
 *       identity. It never throws and never reads the value.</li>
 * </ul>
 *
 * <p>So {@code put(Class, value)} has a fixed outcome for the caller: it returns normally,
 * with the previous mapping. That previous mapping depends on what the host map holds, which is
 * not available, so it is answered with a counted placeholder that refuses every use. The
 * write itself never reaches the host's map (no host model of {@code BY_CLASS} exists,
 * and Sunrise's command sync would need it live), so the skipped effect is counted under
 * {@code BY_CLASS.put}. A key that is not a {@code Class} could run mod code in {@code hashCode} or
 * {@code equals} against unknown keys, and is refused.
 *
 * <p>The accessor is in CreativeCore's common config, so a client and a dedicated server both
 * select it, and both get this answer.
 *
 * <p>Sodium's client accessor of {@code DebugScreenEntries.ENTRIES_BY_ID} gets the same object
 * with another key type ({@link #wrapDebugEntries}). From javap of the 26.3 client:
 * {@code DebugScreenEntries.<clinit>} stores {@code new HashMap()} in the private static final
 * field, and vanilla only {@code put}s, {@code get}s and copies it. {@code Identifier.hashCode},
 * {@code equals} and {@code compareTo} read two strings of the key and of another
 * {@code Identifier}, so {@code put} calls no mod code and returns normally. The previous mapping
 * and the skipped write are treated as above.
 */
public final class ByClassWrites implements Map<Object, Object>, Placeholder {
    static final String OWNER = "net/minecraft/commands/synchronization/ArgumentTypeInfos";
    static final String FIELD = "BY_CLASS";
    static final String DESC = "Ljava/util/Map;";
    private static final String DEBUG_OWNER = "net/minecraft/client/gui/components/debug/DebugScreenEntries";
    private static final String DEBUG_FIELD = "ENTRIES_BY_ID";

    private final String owner;
    private final String write;
    /** The one class whose instances may be a key, itself and no subclass. */
    private final Class<?> keys;
    static final String PUT = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";

    // Read by Placeholders (FIELDS) for the refusal text and by the bridge when this object is
    // handed to the host: the same two fields every generated placeholder declares. The
    // bridge takes an object of this package for the counted call it carries
    // (bridge/mod.rs, PLACEHOLDER_PACKAGE), as it takes a generated one.
    @SuppressWarnings("unused") private final String $decaf$key;
    @SuppressWarnings("unused") private final String $decaf$call;

    private ByClassWrites(String owner, String field, Class<?> keys) {
        this.$decaf$key = Placeholders.callKey(owner, field, DESC);
        this.$decaf$call = owner + "#" + field + DESC;
        this.owner = owner;
        this.write = field + ".put";
        this.keys = keys;
    }

    /**
     * Called by the rewritten accessor proxy on the result of its counted field read. Only
     * the placeholder of exactly that read is wrapped; any other answer of the counted read
     * (a late count's refusal, a different call) is handed back unchanged.
     *
     * <p>The put-only answer rests on vanilla's initializer: {@code BY_CLASS} is the
     * {@code HashMap} that {@code <clinit>} stores. A selected Mixin that may change the class
     * (an injector, a redirect of {@code Maps.newHashMap}, an overwrite) could leave a different
     * map there, whose {@code put} may throw (a {@code ConcurrentHashMap} refuses a null value) or
     * run mod code. HotSpot applies no game-target Mixin, so it can't know. When
     * {@link GameMixins#targeted} says one names {@code ArgumentTypeInfos} (accessor-only Mixins,
     * such as CreativeCore's and Fabric API's own, leave it unmarked), the plain counted read is
     * handed back and every use refuses (P8 review P2-1).
     */
    public static Object wrap(Object counted) {
        if (GameMixins.targeted(OWNER)) return counted;
        if (Placeholders.producedBy(counted, OWNER, FIELD, DESC)) {
            return new ByClassWrites(OWNER, FIELD, Class.class);
        }
        return counted;
    }

    /**
     * {@link #wrap} for Sodium's accessor. Mixins of the pack do target {@code DebugScreenEntries}
     * and {@code Identifier}, so {@link decaf.rt.fabric.DebugEntryMixins#harmless} checks each one
     * against its pinned bytes instead of refusing them all.
     */
    public static Object wrapDebugEntries(Object counted) {
        if (!Placeholders.producedBy(counted, DEBUG_OWNER, DEBUG_FIELD, DESC)
                || !decaf.rt.fabric.DebugEntryMixins.harmless()) return counted;
        try {
            // The shim, whatever a mod jar holds under this name.
            return new ByClassWrites(DEBUG_OWNER, DEBUG_FIELD, Class.forName(
                    "net.minecraft.resources.Identifier", false, ByClassWrites.class.getClassLoader()));
        } catch (ClassNotFoundException | LinkageError absent) {
            return counted;
        }
    }

    private Refused use(String member) {
        return Placeholders.used(this, "java/util/Map#" + member);
    }

    @Override
    public Object put(Object key, Object value) {
        // An Identifier can itself be the marked result of a counted call: its strings are unknown.
        if (key == null || key.getClass() != keys || Placeholders.isPlaceholder(key)) throw use("put" + PUT);
        decaf.rt.sandbox.Boundary.countTrusted(owner, write, PUT);
        return Placeholders.forCall(Object.class, owner, write, PUT);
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
