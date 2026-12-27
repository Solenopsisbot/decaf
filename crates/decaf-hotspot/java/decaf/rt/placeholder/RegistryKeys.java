package decaf.rt.placeholder;

import decaf.rt.Bridge;
import decaf.rt.Placeholder;
import decaf.rt.Placeholders;
import decaf.rt.Refused;

import java.util.Collection;
import java.util.Iterator;
import java.util.Set;
import java.util.Spliterator;
import java.util.function.Consumer;
import java.util.function.IntFunction;
import java.util.function.Predicate;
import java.util.stream.Stream;

/**
 * The counted answer of {@code keySet()} on a built-in registry (docs/hotspot/bridge.md). It is a
 * placeholder like any other: the call is counted and the ids are never claimed. Only
 * {@code contains(id)} is answered, and only with {@code true}, for an id the bridge saw a mod
 * register. An id it does not know is refused, never called absent.
 *
 * <p>The facts, from javap of 26.3: {@code MappedRegistry.keySet()} returns
 * {@code Collections.unmodifiableSet(byLocation.keySet())}, a live view of a {@code HashMap}, so each
 * query asks the bridge again and nothing is kept here. The view cannot be written.
 */
public final class RegistryKeys implements Set<Object>, Placeholder {
    static final String CONTAINS = "contains(Ljava/lang/Object;)Z";

    // The two fields every generated placeholder declares (Placeholders.FIELDS).
    @SuppressWarnings("unused") private final String $decaf$key;
    @SuppressWarnings("unused") private final String $decaf$call;
    /** The session that made the call. The bridge knows no id for any other. */
    private final long session;
    /** The registry's own object, as the caller had it. */
    private final Object registry;

    private RegistryKeys(long session, Object registry, String key, String call) {
        this.$decaf$key = key;
        this.$decaf$call = call;
        this.session = session;
        this.registry = registry;
    }

    /** Only the bridge calls this, once it has counted the call that {@code key} and {@code call} name. */
    static Object of(long session, Object registry, String key, String call) {
        return new RegistryKeys(session, registry, key, call);
    }

    private Refused use(String member) {
        return Placeholders.used(this, "java/util/Set#" + member);
    }

    @Override
    public boolean contains(Object key) {
        // An unknown operand names its own producer.
        if (Placeholders.isPlaceholder(key)) throw Placeholders.used(key, "java/util/Set#" + CONTAINS);
        if (Bridge.registryKeyPresent(session, registry, key)) return true;
        throw use(CONTAINS);
    }

    // Every other member is a use of the unknown ids.

    @Override public int size() { throw use("size()I"); }
    @Override public boolean isEmpty() { throw use("isEmpty()Z"); }
    @Override public Iterator<Object> iterator() { throw use("iterator()Ljava/util/Iterator;"); }
    @Override public Spliterator<Object> spliterator() { throw use("spliterator()Ljava/util/Spliterator;"); }
    @Override public Stream<Object> stream() { throw use("stream()Ljava/util/stream/Stream;"); }
    @Override public Stream<Object> parallelStream() { throw use("parallelStream()Ljava/util/stream/Stream;"); }
    @Override public void forEach(Consumer<? super Object> action) {
        throw use("forEach(Ljava/util/function/Consumer;)V");
    }
    @Override public Object[] toArray() { throw use("toArray()[Ljava/lang/Object;"); }
    @Override public <T> T[] toArray(T[] a) { throw use("toArray([Ljava/lang/Object;)[Ljava/lang/Object;"); }
    @Override public <T> T[] toArray(IntFunction<T[]> generator) {
        throw use("toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;");
    }
    @Override public boolean containsAll(Collection<?> c) { throw use("containsAll(Ljava/util/Collection;)Z"); }
    @Override public boolean add(Object key) { throw use("add(Ljava/lang/Object;)Z"); }
    @Override public boolean addAll(Collection<?> c) { throw use("addAll(Ljava/util/Collection;)Z"); }
    @Override public boolean remove(Object key) { throw use("remove(Ljava/lang/Object;)Z"); }
    @Override public boolean removeAll(Collection<?> c) { throw use("removeAll(Ljava/util/Collection;)Z"); }
    @Override public boolean retainAll(Collection<?> c) { throw use("retainAll(Ljava/util/Collection;)Z"); }
    @Override public boolean removeIf(Predicate<? super Object> filter) {
        throw use("removeIf(Ljava/util/function/Predicate;)Z");
    }
    @Override public void clear() { throw use("clear()V"); }
    @Override public boolean equals(Object other) { throw use("equals(Ljava/lang/Object;)Z"); }
    @Override public int hashCode() { throw use("hashCode()I"); }
    @Override public String toString() { throw use("toString()Ljava/lang/String;"); }
}
