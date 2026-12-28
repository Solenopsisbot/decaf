package decaf.rt;

import java.util.AbstractSet;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;
import java.util.NoSuchElementException;
import java.util.Objects;
import java.util.Set;
import java.util.Spliterator;
import java.util.Spliterators;
import java.util.function.Consumer;
import java.util.stream.Stream;
import java.util.stream.StreamSupport;

/**
 * Walks of the game's block registry, over the objects the bridge handed out for its entries
 * ({@code bridge/registry_views.rs}, which says what each stands for in 26.3).
 *
 * <p>The game's views are live. These hold the entries of one moment, so every use asks first
 * whether the registry was written since, and is counted and refused if it was.
 */
final class RegistryViews {
    private RegistryViews() {}

    private static final String REGISTRY = "net/minecraft/core/MappedRegistry";

    /** One answered call, and whether the registry still holds what it did then. */
    private static final class Moment {
        private final long session;
        private final int rows;
        private final String name, descriptor;
        private volatile long checked;

        Moment(long session, int rows, String name, String descriptor) {
            this.session = session;
            this.rows = rows;
            this.name = name;
            this.descriptor = descriptor;
            checked = Bridge.registryWrites();
        }

        void require() {
            long writes = Bridge.registryWrites();
            if (writes == checked) return;
            if (!Bridge.registryViewCurrent(session, rows)) {
                throw Bridge.countAndRefuse(REGISTRY, name, descriptor, "the registry was written during a walk");
            }
            checked = writes;
        }

        /** The mod is about to see an order that the next launch need not have. */
        void unordered() {
            require();
            if (!Bridge.registryWalkUnordered(session)) {
                throw Bridge.countAndRefuse(REGISTRY, name, descriptor, "a walk after the launch");
            }
        }
    }

    static Iterator<Object> iterator(long session, int rows, Object[] unused, Object[] blocks) {
        return new Walk(new Moment(session, rows, "iterator", "()Ljava/util/Iterator;"), blocks);
    }

    /** {@code Registry.stream()}: {@code Iterable}'s default spliterator, which knows no size. */
    static Stream<Object> stream(long session, int rows, Object[] unused, Object[] blocks) {
        var walk = new Walk(new Moment(session, rows, "stream", "()Ljava/util/stream/Stream;"), blocks);
        return StreamSupport.stream(Spliterators.spliteratorUnknownSize(walk, 0), false);
    }

    private static final class Walk implements Iterator<Object> {
        private final Moment moment;
        private final Object[] blocks;
        private int next;

        Walk(Moment moment, Object[] blocks) {
            this.moment = moment;
            this.blocks = blocks;
        }

        @Override
        public boolean hasNext() {
            moment.require();
            return next < blocks.length;
        }

        @Override
        public Object next() {
            if (!hasNext()) throw new NoSuchElementException();
            return blocks[next++];
        }

        /** Guava's hands this on to the registry's list, which then lacks an entry its maps have. */
        @Override
        public void remove() {
            throw Bridge.countAndRefuse(REGISTRY, moment.name, moment.descriptor, "java/util/Iterator#remove()V");
        }
    }

    /**
     * {@code MappedRegistry.entrySet()}. The keys are the registry's own key objects, put into a map
     * in the order they were registered, so the walk has the order the game's {@code byKey} would
     * have for them: that of their identity hashes. Two launches of the game do not agree on it, so a
     * walk is noted ({@code bridge/registration_order.rs}).
     */
    static Set<Map.Entry<Object, Object>> entrySet(long session, int rows, Object[] keys, Object[] blocks) {
        var entries = new HashMap<Object, Object>();
        for (int i = 0; i < keys.length; i++) entries.put(keys[i], blocks[i]);
        if (entries.size() != keys.length) throw Bridge.refuse("two blocks with one registry key");
        return Collections.unmodifiableSet(
                new Entries(new Moment(session, rows, "entrySet", "()Ljava/util/Set;"), entries));
    }

    private static final class Entries extends AbstractSet<Map.Entry<Object, Object>> {
        private final Moment moment;
        private final Map<Object, Object> entries;

        Entries(Moment moment, Map<Object, Object> entries) {
            this.moment = moment;
            this.entries = entries;
        }

        @Override
        public int size() {
            moment.require();
            return entries.size();
        }

        @Override
        public boolean contains(Object object) {
            moment.require();
            return object instanceof Map.Entry<?, ?> entry && entries.entrySet().contains(entry);
        }

        @Override
        public Iterator<Map.Entry<Object, Object>> iterator() {
            moment.unordered();
            var walk = entries.entrySet().iterator();
            return new Iterator<>() {
                @Override
                public boolean hasNext() {
                    moment.require();
                    return walk.hasNext();
                }

                @Override
                public Map.Entry<Object, Object> next() {
                    moment.require();
                    return new Entry(walk.next());
                }
            };
        }

        @Override
        public Spliterator<Map.Entry<Object, Object>> spliterator() {
            moment.unordered();
            return new Split(moment, entries.entrySet().spliterator());
        }
    }

    /** As Guava's {@code CollectSpliterators.map}, which keeps the sizes and the splits. */
    private record Split(Moment moment, Spliterator<Map.Entry<Object, Object>> from)
            implements Spliterator<Map.Entry<Object, Object>> {
        @Override
        public boolean tryAdvance(Consumer<? super Map.Entry<Object, Object>> action) {
            moment.require();
            return from.tryAdvance(entry -> action.accept(new Entry(entry)));
        }

        @Override
        public Spliterator<Map.Entry<Object, Object>> trySplit() {
            moment.require();
            var split = from.trySplit();
            return split == null ? null : new Split(moment, split);
        }

        @Override
        public long estimateSize() {
            return from.estimateSize();
        }

        @Override
        public int characteristics() {
            return from.characteristics() & ~(DISTINCT | NONNULL | SORTED);
        }

        @Override
        public Comparator<? super Map.Entry<Object, Object>> getComparator() {
            throw new IllegalStateException();
        }
    }

    /** As Guava's {@code AbstractMapEntry}. A registered block and its key are never null. */
    private static final class Entry implements Map.Entry<Object, Object> {
        private final Object key, value;

        Entry(Map.Entry<Object, Object> entry) {
            key = entry.getKey();
            value = entry.getValue();
        }

        @Override
        public Object getKey() {
            return key;
        }

        @Override
        public Object getValue() {
            return value;
        }

        @Override
        public Object setValue(Object value) {
            throw new UnsupportedOperationException();
        }

        @Override
        public boolean equals(Object object) {
            return object instanceof Map.Entry<?, ?> that
                    && Objects.equals(key, that.getKey()) && Objects.equals(value, that.getValue());
        }

        @Override
        public int hashCode() {
            return key.hashCode() ^ value.hashCode();
        }

        @Override
        public String toString() {
            return key + "=" + value;
        }
    }
}
