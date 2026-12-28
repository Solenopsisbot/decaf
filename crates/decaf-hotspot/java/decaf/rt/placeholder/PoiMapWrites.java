package decaf.rt.placeholder;

import decaf.rt.Bridge;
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
 * The read of {@code PoiTypes.TYPE_BY_STATE} by a mod whose access widener opens it
 * (docs/hotspot/bridge.md). It is a placeholder like any other: the read is counted and the
 * contents are never claimed. Only {@code put(state, holder)} is answered, for a verified state of a
 * mod's block and a real holder.
 *
 * <p>The facts, from javap of 26.3: {@code <clinit>} stores a {@code java.util.HashMap} into the
 * private static final field. Lithium stores a {@code Reference2ReferenceOpenHashMap} copy. A verified
 * state is one object whose {@code hashCode} and {@code equals} go by identity, so both maps
 * replace that state's holder, return the one before it, run no mod code and never throw.
 *
 * <p>The bridge keeps the write in the entries {@code PoiTypes.registerBlockStates} keeps, so a
 * later duplicate there finds it, and counts it as not delivered: Sunrise has no such map. The
 * previous holder is known while the bridge has seen every write that could hold the state. After that
 * it is a counted placeholder, which refuses every use. Any other use of the map is refused,
 * and from then on the map may hold states the bridge did not see.
 *
 * <p>This object is not the game's map, and JDK code could tell: it has another class, and each read
 * makes a new one. The count of the read is what says so. It is left out at the read only for a
 * {@link #receiver}, which no code but {@link #put} ever gets, and is then made by a put that is not
 * answered.
 */
public final class PoiMapWrites implements Map<Object, Object>, Placeholder {
    public static final String OWNER = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
    public static final String FIELD = "TYPE_BY_STATE";
    /** With the separator of a class tweaker's field key ({@code sandbox.Tweaks}). */
    public static final String DESC = ":Ljava/util/Map;";
    /** The count key of a kept write whose previous holder is not known. */
    static final String WRITE = "TYPE_BY_STATE.put";
    static final String PUT = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";

    // The two fields every generated placeholder declares (Placeholders.FIELDS).
    @SuppressWarnings("unused") private final String $decaf$key;
    @SuppressWarnings("unused") private final String $decaf$call;
    /** The session that read the field. The bridge refuses a write from any other. */
    private final long session;
    /** The read is not counted yet. Only the thread that read the field has such an object. */
    private boolean uncounted;

    private PoiMapWrites(long session, boolean uncounted) {
        this.$decaf$key = Placeholders.callKey(OWNER, FIELD, DESC);
        this.$decaf$call = OWNER + "#" + FIELD + DESC;
        this.session = session;
        this.uncounted = uncounted;
    }

    /**
     * The answer of a read whose value is only the receiver of a put with a dropped result, or null
     * when that read has to count where it is made. The caller has proved the first from the bytecode.
     */
    public static Object receiver(boolean guarded) {
        long session = guarded ? Bridge.poiMapReceiver() : 0;
        return session == 0 ? null : new PoiMapWrites(session, true);
    }

    private void countRead() {
        if (!uncounted) return;
        uncounted = false;
        decaf.rt.sandbox.Boundary.countTrusted(OWNER, FIELD, DESC);
    }

    /** Whether a counted field site names this field. */
    public static boolean field(String owner, String name, String desc) {
        return name.equals(FIELD) && owner.equals(OWNER) && desc.equals(DESC);
    }

    /**
     * {@code counted} is the answer of one counted read of the field. It is handed back as it is, and
     * refuses every use, when {@code guarded} is false or there is no session.
     */
    public static Object wrap(Object counted, boolean guarded) {
        long session = guarded && Placeholders.producedBy(counted, OWNER, FIELD, DESC) ? Bridge.poiMapSession() : 0;
        if (session == 0) {
            Bridge.exposePoiMap(false);
            return counted;
        }
        return new PoiMapWrites(session, false);
    }

    /** The refusal of a use. {@link Placeholders#used} tells the bridge the map is unseen from here. */
    private Refused use(String member) {
        countRead();
        return Placeholders.used(this, "java/util/Map#" + member);
    }

    @Override
    public Object put(Object key, Object value) {
        boolean answered = false;
        try {
            Object previous = write(key, value);
            answered = true;
            return previous;
        } finally {
            // The game would have made the write.
            if (!answered) countRead();
        }
    }

    private Object write(Object key, Object value) {
        // An unknown operand names its own producer. The game would have written it.
        for (Object operand : new Object[] {key, value}) {
            if (Placeholders.isPlaceholder(operand)) {
                Bridge.exposePoiMap(false);
                throw Placeholders.used(operand, "java/util/Map#put" + PUT);
            }
        }
        Object[] previous = new Object[1];
        return switch (Bridge.recordPoiPut(session, key, value, previous)) {
            case Bridge.POI_PUT_KNOWN -> previous[0];
            case Bridge.POI_PUT_UNKNOWN -> {
                decaf.rt.sandbox.Boundary.countTrusted(OWNER, WRITE, PUT);
                yield Placeholders.forCall(Object.class, OWNER, WRITE, PUT);
            }
            default -> throw use("put" + PUT);
        };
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
