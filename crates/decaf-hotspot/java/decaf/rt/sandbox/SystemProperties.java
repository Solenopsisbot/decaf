package decaf.rt.sandbox;

import java.io.IOException;
import java.io.InputStream;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.Reader;
import java.util.AbstractCollection;
import java.util.AbstractSet;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.NoSuchElementException;
import java.util.Objects;
import java.util.Properties;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.function.BiConsumer;
import java.util.function.BiFunction;
import java.util.function.Function;
import java.util.function.Predicate;

/**
 * Per-launch system property overlay ({@code docs/hotspot/sandbox.md}, "System properties").
 *
 * <p>Each launch's {@code ModClassLoader} gets its own {@link State}, initialized lazily from the
 * host's {@code StdHost.properties} snapshot. Real {@code java.lang.System.props} is never written,
 * so Decaf's own runtime reads are unaffected and sequential launches in one JVM stay isolated.
 *
 * <p>Writes to reserved JDK, OS, parent-library, Fabric, Minecraft, or Decaf-runtime keys stay
 * counted (never mutating the overlay) and taint the affected key(s) so later reads count too.
 */
final class SystemProperties {
    private static final Map<ClassLoader, State> STATES = new WeakHashMap<>();

    private static final Set<String> RESERVED_EXACT = Set.of(
            "native.encoding",
            "stdout.encoding",
            "stderr.encoding",
            "stdin.encoding",
            "line.separator",
            "path.separator",
            "file.separator",
            "file.encoding",
            "max.bg.threads");

    private static final String[] RESERVED_PREFIXES = {
            // JDK / JVM / OS / IO / net / AWT / XML / security
            "java.", "jdk.", "sun.", "os.", "user.", "file.", "path.", "line.",
            "awt.", "swing.", "javax.", "com.sun.", "org.xml.", "org.w3c.",
            "org.ietf.", "org.jcp.", "http.", "https.", "ftp.", "socks",
            "networkaddress.", "apple.", "prism.", "glass.", "quantum.",
            // Parent-loaded libraries, Fabric Loader/API, Mixin, Minecraft, Decaf runtime
            "fabric.", "fabric-api.", "fabricloader.",
            "mixin.", "org.spongepowered.",
            "io.netty.",
            "log4j.", "log4j2.", "org.apache.logging.", "slf4j.", "org.slf4j.",
            "com.mojang.", "net.minecraft.", "minecraft.",
            "com.google.", "guava.",
            "org.lwjgl.", "org.objectweb.",
            "decaf.rewrite.", "decaf.loader.", "decaf.spike.", "decaf.mixin.", "decaf.placeholders."
    };

    private SystemProperties() {}

    static boolean isReserved(String key) {
        if (key == null) return false;
        if (RESERVED_EXACT.contains(key)) return true;
        for (String prefix : RESERVED_PREFIXES) {
            if (key.startsWith(prefix)) return true;
        }
        return false;
    }

    private static void checkKey(String key) {
        if (key == null) throw new NullPointerException("key can't be null");
        if (key.isEmpty()) throw new IllegalArgumentException("key can't be empty");
    }

    static final class State {
        String[] initialEntries;
        OverlayProperties properties;
        boolean allTainted;
        final Set<String> taintedKeys = new HashSet<>();

        boolean isTainted(Object key) {
            return allTainted || (key instanceof String s && taintedKeys.contains(s));
        }

        boolean hasAnyTaint() {
            return allTainted || !taintedKeys.isEmpty();
        }

        void taintKey(Object key) {
            if (key instanceof String s) taintedKeys.add(s);
            else allTainted = true;
        }

        void taintAll() {
            allTainted = true;
        }
    }

    static Object invoke(ClassLoader loader, String owner, String name, String desc, Object[] args) {
        State state;
        synchronized (STATES) {
            state = STATES.computeIfAbsent(loader, unused -> new State());
        }
        synchronized (state) {
            return dispatch(state, owner, name, desc, args);
        }
    }

    private static Object dispatch(State state, String owner, String name, String desc, Object[] args) {
        return switch (owner) {
            case "java/lang/System" -> switch (name) {
                case "getProperties" -> {
                    if (state.hasAnyTaint()) {
                        yield Boundary.counted(owner, name, desc, Properties.class);
                    }
                    yield ensureProperties(state);
                }
                case "setProperties" -> {
                    if (args[0] == null && !state.hasAnyTaint()) {
                        ensureInitialEntries(state);
                        state.properties = new OverlayProperties(state, state.initialEntries);
                        yield null;
                    }
                    state.taintAll();
                    Boundary.count(owner, name, desc);
                    yield null;
                }
                case "setProperty" -> {
                    String key = (String) args[0];
                    String value = (String) args[1];
                    checkKey(key);
                    if (value == null) throw new NullPointerException();
                    if (state.isTainted(key) || isReserved(key)) {
                        state.taintKey(key);
                        yield Boundary.counted(owner, name, desc, String.class);
                    }
                    OverlayProperties props = ensureProperties(state);
                    yield (String) props.setPropertyInternal(key, value);
                }
                case "clearProperty" -> {
                    String key = (String) args[0];
                    checkKey(key);
                    if (state.isTainted(key) || isReserved(key)) {
                        state.taintKey(key);
                        yield Boundary.counted(owner, name, desc, String.class);
                    }
                    OverlayProperties props = ensureProperties(state);
                    yield (String) props.removeInternal(key);
                }
                case "getProperty" -> {
                    String key = (String) args[0];
                    checkKey(key);
                    if (state.isTainted(key)) {
                        yield Boundary.counted(owner, name, desc, String.class);
                    }
                    if (state.properties != null) {
                        String value = state.properties.getPropertyInternal(key);
                        yield value == null && args.length > 1 ? (String) args[1] : value;
                    }
                    yield Boundary.model(owner, name, desc,
                            java.util.Arrays.copyOf(args, args.length, String[].class));
                }
                default -> throw new AssertionError(owner + "#" + name + desc);
            };
            case "java/lang/Boolean" -> {
                String key = (String) args[0];
                if (key == null || key.isEmpty()) yield Boolean.FALSE;
                if (state.isTainted(key)) {
                    yield Boundary.counted(owner, name, desc, boolean.class);
                }
                if (state.properties != null) {
                    yield "true".equalsIgnoreCase(state.properties.getPropertyInternal(key));
                }
                yield Boundary.model(owner, name, desc, new String[] {key});
            }
            case "java/lang/Integer" -> {
                String nm = (String) args[0];
                Integer fallback = args.length == 1 ? null : (Integer) args[1];
                if (nm == null || nm.isEmpty()) yield fallback;
                if (state.isTainted(nm) || isReserved(nm)) {
                    yield Boundary.counted(owner, name, desc, Integer.class);
                }
                String v = readUntainted(state, nm);
                if (v != null) {
                    try {
                        yield Integer.decode(v);
                    } catch (NumberFormatException ignored) {
                    }
                }
                yield fallback;
            }
            case "java/lang/Long" -> {
                String nm = (String) args[0];
                Long fallback = args.length == 1 ? null : (Long) args[1];
                if (nm == null || nm.isEmpty()) yield fallback;
                if (state.isTainted(nm) || isReserved(nm)) {
                    yield Boundary.counted(owner, name, desc, Long.class);
                }
                String v = readUntainted(state, nm);
                if (v != null) {
                    try {
                        yield Long.decode(v);
                    } catch (NumberFormatException ignored) {
                    }
                }
                yield fallback;
            }
            default -> throw new AssertionError(owner + "#" + name + desc);
        };
    }

    private static String readUntainted(State state, String key) {
        if (state.properties != null) return state.properties.getPropertyInternal(key);
        return (String) Boundary.model("java/lang/System", "getProperty",
                "(Ljava/lang/String;)Ljava/lang/String;", new String[] {key});
    }

    private static void ensureInitialEntries(State state) {
        if (state.initialEntries == null) {
            state.initialEntries = (String[]) Boundary.model("java/lang/System", "getProperties",
                    "()Ljava/util/Properties;", new String[0]);
        }
    }

    private static OverlayProperties ensureProperties(State state) {
        if (state.properties == null) {
            ensureInitialEntries(state);
            state.properties = new OverlayProperties(state, state.initialEntries);
        }
        return state.properties;
    }

    /**
     * Live {@link Properties} returned by {@code System.getProperties()} for one launch.
     *
     * <p>{@link FileStreams#jdkClass} maps this class to {@code java.util.Properties.class}.
     * Locking order is always {@code state} then {@code super}'s monitor, matching {@link #invoke}.
     */
    @SuppressWarnings("unchecked")
    static final class OverlayProperties extends Properties {
        private final State state;

        OverlayProperties(State state, String[] entries) {
            this.state = state;
            for (int i = 0; i < entries.length; i += 2) {
                super.put(entries[i], entries[i + 1]);
            }
        }

        String getPropertyInternal(String key) {
            return super.getProperty(key);
        }

        Object setPropertyInternal(String key, String value) {
            return super.put(key, value);
        }

        Object removeInternal(String key) {
            return super.remove(key);
        }

        private boolean isDetached() {
            return state.properties != this;
        }

        private boolean blockedWrite(Object key) {
            if (isDetached()) return false;
            if (state.isTainted(key) || (key instanceof String s && isReserved(s))) {
                state.taintKey(key);
                return true;
            }
            return false;
        }

        private boolean readTainted(Object key) {
            return !isDetached() && state.isTainted(key);
        }

        private boolean anyTainted() {
            return !isDetached() && state.hasAnyTaint();
        }

        @Override public Object setProperty(String key, String value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "setProperty",
                            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;", Object.class);
                }
                return super.put(key, value);
            }
        }

        @Override public Object put(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "put",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.put(key, value);
            }
        }

        @Override public Object putIfAbsent(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "putIfAbsent",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.putIfAbsent(key, value);
            }
        }

        @Override public void putAll(Map<?, ?> t) {
            Objects.requireNonNull(t);
            List<Map.Entry<?, ?>> snapshot = new ArrayList<>(t.entrySet());
            for (Map.Entry<?, ?> entry : snapshot) {
                if (entry.getKey() == null || entry.getValue() == null) throw new NullPointerException();
            }
            synchronized (state) {
                if (isDetached()) {
                    for (Map.Entry<?, ?> entry : snapshot) {
                        super.put(entry.getKey(), entry.getValue());
                    }
                    return;
                }
                boolean blocked = state.allTainted;
                if (!blocked) {
                    for (Map.Entry<?, ?> entry : snapshot) {
                        Object k = entry.getKey();
                        if (state.isTainted(k) || (k instanceof String s && isReserved(s))) {
                            blocked = true;
                            break;
                        }
                    }
                }
                if (blocked) {
                    for (Map.Entry<?, ?> entry : snapshot) state.taintKey(entry.getKey());
                    Boundary.count("java/util/Properties", "putAll", "(Ljava/util/Map;)V");
                    return;
                }
                for (Map.Entry<?, ?> entry : snapshot) {
                    super.put(entry.getKey(), entry.getValue());
                }
            }
        }

        @Override public Object remove(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.remove(key);
            }
        }

        @Override public boolean remove(Object key, Object value) {
            if (key == null) throw new NullPointerException();
            if (value == null) return false;
            synchronized (state) {
                if (blockedWrite(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "remove",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                return super.remove(key, value);
            }
        }

        @Override public Object replace(Object key, Object value) {
            if (key == null || value == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.replace(key, value);
            }
        }

        @Override public boolean replace(Object key, Object oldValue, Object newValue) {
            if (key == null || oldValue == null || newValue == null) throw new NullPointerException();
            synchronized (state) {
                if (blockedWrite(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "replace",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z", boolean.class);
                }
                return super.replace(key, oldValue, newValue);
            }
        }

        @Override public Object computeIfAbsent(Object key, Function<? super Object, ?> mappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(mappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "computeIfAbsent",
                            "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;", Object.class);
                }
                return super.computeIfAbsent(key, mappingFunction);
            }
        }

        @Override public Object computeIfPresent(Object key, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "computeIfPresent",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                return super.computeIfPresent(key, remappingFunction);
            }
        }

        @Override public Object compute(Object key, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "compute",
                            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;", Object.class);
                }
                return super.compute(key, remappingFunction);
            }
        }

        @Override public Object merge(Object key, Object value, BiFunction<? super Object, ? super Object, ?> remappingFunction) {
            if (key == null || value == null) throw new NullPointerException();
            Objects.requireNonNull(remappingFunction);
            synchronized (state) {
                if (blockedWrite(key)) {
                    return Boundary.counted("java/util/Properties", "merge",
                            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;",
                            Object.class);
                }
                return super.merge(key, value, remappingFunction);
            }
        }

        @Override public void clear() {
            synchronized (state) {
                if (isDetached()) {
                    super.clear();
                    return;
                }
                state.taintAll();
                Boundary.count("java/util/Properties", "clear", "()V");
            }
        }

        @Override public void replaceAll(BiFunction<? super Object, ? super Object, ?> function) {
            Objects.requireNonNull(function);
            synchronized (state) {
                if (isDetached()) {
                    super.replaceAll(function);
                    return;
                }
                state.taintAll();
                Boundary.count("java/util/Properties", "replaceAll",
                        "(Ljava/util/function/BiFunction;)V");
            }
        }

        @Override public void load(Reader reader) throws IOException {
            Properties tmp = new Properties();
            tmp.load(reader);
            mergeLoaded(tmp, "(Ljava/io/Reader;)V");
        }

        @Override public void load(InputStream inStream) throws IOException {
            Properties tmp = new Properties();
            tmp.load(inStream);
            mergeLoaded(tmp, "(Ljava/io/InputStream;)V");
        }

        private void mergeLoaded(Properties tmp, String desc) {
            synchronized (state) {
                if (isDetached()) {
                    for (String name : tmp.stringPropertyNames()) {
                        super.put(name, tmp.getProperty(name));
                    }
                    return;
                }
                boolean blocked = state.allTainted;
                if (!blocked) {
                    for (String name : tmp.stringPropertyNames()) {
                        if (state.isTainted(name) || isReserved(name)) {
                            blocked = true;
                            break;
                        }
                    }
                }
                if (blocked) {
                    for (String name : tmp.stringPropertyNames()) state.taintKey(name);
                    Boundary.count("java/util/Properties", "load", desc);
                    return;
                }
                for (String name : tmp.stringPropertyNames()) {
                    super.put(name, tmp.getProperty(name));
                }
            }
        }

        @Override public String getProperty(String key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readTainted(key)) {
                    return (String) Boundary.counted("java/util/Properties", "getProperty",
                            "(Ljava/lang/String;)Ljava/lang/String;", String.class);
                }
                return super.getProperty(key);
            }
        }

        @Override public String getProperty(String key, String defaultValue) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readTainted(key)) {
                    return (String) Boundary.counted("java/util/Properties", "getProperty",
                            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", String.class);
                }
                return super.getProperty(key, defaultValue);
            }
        }

        @Override public Object get(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readTainted(key)) {
                    return Boundary.counted("java/util/Properties", "get",
                            "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.get(key);
            }
        }

        @Override public Object getOrDefault(Object key, Object defaultValue) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readTainted(key)) {
                    return Boundary.counted("java/util/Properties", "getOrDefault",
                            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                }
                return super.getOrDefault(key, defaultValue);
            }
        }

        @Override public boolean containsKey(Object key) {
            if (key == null) throw new NullPointerException();
            synchronized (state) {
                if (readTainted(key)) {
                    return (boolean) Boundary.counted("java/util/Properties", "containsKey",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.containsKey(key);
            }
        }

        @Override public boolean contains(Object value) {
            if (value == null) throw new NullPointerException();
            synchronized (state) {
                if (anyTainted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "contains",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.contains(value);
            }
        }

        @Override public boolean containsValue(Object value) {
            if (value == null) throw new NullPointerException();
            synchronized (state) {
                if (anyTainted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "containsValue",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.containsValue(value);
            }
        }

        @Override public int size() {
            synchronized (state) {
                if (anyTainted()) {
                    return (int) Boundary.counted("java/util/Properties", "size", "()I", int.class);
                }
                return super.size();
            }
        }

        @Override public boolean isEmpty() {
            synchronized (state) {
                if (anyTainted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "isEmpty", "()Z", boolean.class);
                }
                return super.isEmpty();
            }
        }

        @Override public Enumeration<Object> keys() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Enumeration<Object>) Boundary.counted("java/util/Properties", "keys",
                            "()Ljava/util/Enumeration;", Enumeration.class);
                }
                return super.keys();
            }
        }

        @Override public Enumeration<Object> elements() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Enumeration<Object>) Boundary.counted("java/util/Properties", "elements",
                            "()Ljava/util/Enumeration;", Enumeration.class);
                }
                return super.elements();
            }
        }

        @Override public Enumeration<?> propertyNames() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Enumeration<?>) Boundary.counted("java/util/Properties", "propertyNames",
                            "()Ljava/util/Enumeration;", Enumeration.class);
                }
                return super.propertyNames();
            }
        }

        @Override public Set<String> stringPropertyNames() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Set<String>) Boundary.counted("java/util/Properties", "stringPropertyNames",
                            "()Ljava/util/Set;", Set.class);
                }
                return super.stringPropertyNames();
            }
        }

        @Override public String toString() {
            synchronized (state) {
                if (anyTainted()) {
                    return (String) Boundary.counted("java/util/Properties", "toString",
                            "()Ljava/lang/String;", String.class);
                }
                return super.toString();
            }
        }

        @Override public boolean equals(Object o) {
            if (o == this) return true;
            synchronized (state) {
                if (anyTainted()) {
                    return (boolean) Boundary.counted("java/util/Properties", "equals",
                            "(Ljava/lang/Object;)Z", boolean.class);
                }
                return super.equals(o);
            }
        }

        @Override public int hashCode() {
            synchronized (state) {
                if (anyTainted()) {
                    return (int) Boundary.counted("java/util/Properties", "hashCode", "()I", int.class);
                }
                return super.hashCode();
            }
        }

        @Override public void forEach(BiConsumer<? super Object, ? super Object> action) {
            Objects.requireNonNull(action);
            synchronized (state) {
                if (anyTainted()) {
                    Boundary.count("java/util/Properties", "forEach",
                            "(Ljava/util/function/BiConsumer;)V");
                    return;
                }
                super.forEach(action);
            }
        }

        @Override public void list(PrintStream out) {
            synchronized (state) {
                if (anyTainted()) {
                    Boundary.count("java/util/Properties", "list", "(Ljava/io/PrintStream;)V");
                    return;
                }
                super.list(out);
            }
        }

        @Override public void list(PrintWriter out) {
            synchronized (state) {
                if (anyTainted()) {
                    Boundary.count("java/util/Properties", "list", "(Ljava/io/PrintWriter;)V");
                    return;
                }
                super.list(out);
            }
        }

        @Override public Object clone() {
            synchronized (state) {
                if (anyTainted()) {
                    return Boundary.counted("java/util/Properties", "clone",
                            "()Ljava/lang/Object;", Object.class);
                }
                Properties copy = new Properties();
                for (Map.Entry<Object, Object> entry : super.entrySet()) {
                    copy.put(entry.getKey(), entry.getValue());
                }
                return copy;
            }
        }

        @Override public Set<Object> keySet() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Set<Object>) Boundary.counted("java/util/Properties", "keySet",
                            "()Ljava/util/Set;", Set.class);
                }
            }
            return new GuardedKeySet();
        }

        @Override public Set<Map.Entry<Object, Object>> entrySet() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Set<Map.Entry<Object, Object>>) Boundary.counted("java/util/Properties", "entrySet",
                            "()Ljava/util/Set;", Set.class);
                }
            }
            return new GuardedEntrySet();
        }

        @Override public Collection<Object> values() {
            synchronized (state) {
                if (anyTainted()) {
                    return (Collection<Object>) Boundary.counted("java/util/Properties", "values",
                            "()Ljava/util/Collection;", Collection.class);
                }
            }
            return new GuardedValues();
        }

        private Set<Object> rawKeySet() { return super.keySet(); }
        private Set<Map.Entry<Object, Object>> rawEntrySet() { return super.entrySet(); }

        private final class GuardedKeySet extends AbstractSet<Object> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean contains(Object o) { return OverlayProperties.this.containsKey(o); }

            @Override public boolean remove(Object o) {
                if (o == null) throw new NullPointerException();
                synchronized (state) {
                    if (blockedWrite(o)) {
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    return rawKeySet().remove(o);
                }
            }

            @Override public void clear() {
                synchronized (state) {
                    if (isDetached()) {
                        rawKeySet().clear();
                        return;
                    }
                    state.taintAll();
                    Boundary.count("java/util/Set", "clear", "()V");
                }
            }

            @Override public boolean removeIf(Predicate<? super Object> filter) {
                Objects.requireNonNull(filter);
                synchronized (state) {
                    if (isDetached()) return rawKeySet().removeIf(filter);
                    if (anyTainted()) {
                        return (boolean) Boundary.counted("java/util/Collection", "removeIf",
                                "(Ljava/util/function/Predicate;)Z", boolean.class);
                    }
                    List<Object> toRemove = new ArrayList<>();
                    for (Object k : rawKeySet()) {
                        if (filter.test(k)) toRemove.add(k);
                    }
                    for (Object k : toRemove) {
                        if (k instanceof String s && isReserved(s)) {
                            for (Object r : toRemove) state.taintKey(r);
                            return (boolean) Boundary.counted("java/util/Collection", "removeIf",
                                    "(Ljava/util/function/Predicate;)Z", boolean.class);
                        }
                    }
                    boolean modified = false;
                    for (Object k : toRemove) modified |= rawKeySet().remove(k);
                    return modified;
                }
            }

            @Override public Iterator<Object> iterator() {
                synchronized (state) {
                    if (anyTainted()) {
                        return (Iterator<Object>) Boundary.counted("java/util/Set", "iterator",
                                "()Ljava/util/Iterator;", Iterator.class);
                    }
                }
                Iterator<Object> delegate = rawKeySet().iterator();
                return new Iterator<>() {
                    private Object lastKey;
                    private boolean hasLast;

                    @Override public boolean hasNext() { return delegate.hasNext(); }

                    @Override public Object next() {
                        lastKey = delegate.next();
                        hasLast = true;
                        return lastKey;
                    }

                    @Override public void remove() {
                        if (!hasLast) throw new IllegalStateException();
                        synchronized (state) {
                            if (blockedWrite(lastKey)) {
                                hasLast = false;
                                Boundary.count("java/util/Iterator", "remove", "()V");
                                return;
                            }
                            delegate.remove();
                            hasLast = false;
                        }
                    }
                };
            }
        }

        private final class GuardedEntrySet extends AbstractSet<Map.Entry<Object, Object>> {
            @Override public int size() { return OverlayProperties.this.size(); }

            @Override public boolean contains(Object o) {
                if (!(o instanceof Map.Entry<?, ?> entry)) return false;
                Object k = entry.getKey();
                Object v = entry.getValue();
                if (k == null || v == null) return false;
                synchronized (state) {
                    if (readTainted(k)) {
                        return (boolean) Boundary.counted("java/util/Set", "contains",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    return rawEntrySet().contains(o);
                }
            }

            @Override public boolean remove(Object o) {
                if (!(o instanceof Map.Entry<?, ?> entry)) return false;
                Object k = entry.getKey();
                if (k == null || entry.getValue() == null) return false;
                synchronized (state) {
                    if (blockedWrite(k)) {
                        return (boolean) Boundary.counted("java/util/Set", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    return rawEntrySet().remove(o);
                }
            }

            @Override public void clear() {
                synchronized (state) {
                    if (isDetached()) {
                        rawEntrySet().clear();
                        return;
                    }
                    state.taintAll();
                    Boundary.count("java/util/Set", "clear", "()V");
                }
            }

            @Override public Iterator<Map.Entry<Object, Object>> iterator() {
                synchronized (state) {
                    if (anyTainted()) {
                        return (Iterator<Map.Entry<Object, Object>>) Boundary.counted("java/util/Set", "iterator",
                                "()Ljava/util/Iterator;", Iterator.class);
                    }
                }
                Iterator<Map.Entry<Object, Object>> delegate = rawEntrySet().iterator();
                return new Iterator<>() {
                    private Object lastKey;
                    private boolean hasLast;

                    @Override public boolean hasNext() { return delegate.hasNext(); }

                    @Override public Map.Entry<Object, Object> next() {
                        Map.Entry<Object, Object> raw = delegate.next();
                        lastKey = raw.getKey();
                        hasLast = true;
                        return new GuardedEntry(raw);
                    }

                    @Override public void remove() {
                        if (!hasLast) throw new IllegalStateException();
                        synchronized (state) {
                            if (blockedWrite(lastKey)) {
                                hasLast = false;
                                Boundary.count("java/util/Iterator", "remove", "()V");
                                return;
                            }
                            delegate.remove();
                            hasLast = false;
                        }
                    }
                };
            }
        }

        private final class GuardedEntry implements Map.Entry<Object, Object> {
            private final Map.Entry<Object, Object> raw;

            GuardedEntry(Map.Entry<Object, Object> raw) {
                this.raw = raw;
            }

            @Override public Object getKey() { return raw.getKey(); }
            @Override public Object getValue() { return raw.getValue(); }

            @Override public Object setValue(Object value) {
                if (value == null) throw new NullPointerException();
                synchronized (state) {
                    Object key = raw.getKey();
                    if (blockedWrite(key)) {
                        return Boundary.counted("java/util/Map$Entry", "setValue",
                                "(Ljava/lang/Object;)Ljava/lang/Object;", Object.class);
                    }
                    return raw.setValue(value);
                }
            }

            @Override public boolean equals(Object o) { return raw.equals(o); }
            @Override public int hashCode() { return raw.hashCode(); }
            @Override public String toString() { return raw.toString(); }
        }

        private final class GuardedValues extends AbstractCollection<Object> {
            @Override public int size() { return OverlayProperties.this.size(); }
            @Override public boolean contains(Object o) { return OverlayProperties.this.containsValue(o); }

            @Override public void clear() {
                synchronized (state) {
                    if (isDetached()) {
                        rawEntrySet().clear();
                        return;
                    }
                    state.taintAll();
                    Boundary.count("java/util/Collection", "clear", "()V");
                }
            }

            @Override public boolean remove(Object o) {
                if (o == null) return false;
                synchronized (state) {
                    if (anyTainted()) {
                        return (boolean) Boundary.counted("java/util/Collection", "remove",
                                "(Ljava/lang/Object;)Z", boolean.class);
                    }
                    Object removableKey = null;
                    for (Map.Entry<Object, Object> entry : rawEntrySet()) {
                        if (Objects.equals(entry.getValue(), o)) {
                            Object k = entry.getKey();
                            if (!isDetached() && k instanceof String s && isReserved(s)) {
                                state.taintKey(k);
                                return (boolean) Boundary.counted("java/util/Collection", "remove",
                                        "(Ljava/lang/Object;)Z", boolean.class);
                            }
                            if (removableKey == null) removableKey = k;
                        }
                    }
                    return removableKey != null && rawKeySet().remove(removableKey);
                }
            }

            @Override public Iterator<Object> iterator() {
                synchronized (state) {
                    if (anyTainted()) {
                        return (Iterator<Object>) Boundary.counted("java/util/Collection", "iterator",
                                "()Ljava/util/Iterator;", Iterator.class);
                    }
                }
                Iterator<Map.Entry<Object, Object>> delegate = rawEntrySet().iterator();
                return new Iterator<>() {
                    private Object lastKey;
                    private boolean hasLast;

                    @Override public boolean hasNext() { return delegate.hasNext(); }

                    @Override public Object next() {
                        if (!delegate.hasNext()) throw new NoSuchElementException();
                        Map.Entry<Object, Object> entry = delegate.next();
                        lastKey = entry.getKey();
                        hasLast = true;
                        return entry.getValue();
                    }

                    @Override public void remove() {
                        if (!hasLast) throw new IllegalStateException();
                        synchronized (state) {
                            if (blockedWrite(lastKey)) {
                                hasLast = false;
                                Boundary.count("java/util/Iterator", "remove", "()V");
                                return;
                            }
                            delegate.remove();
                            hasLast = false;
                        }
                    }
                };
            }
        }
    }
}
