package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.InputStream;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import java.lang.reflect.Array;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.Collection;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Spliterator;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Whether the code running now is inside a loop over a collection whose order Java does not fix.
 *
 * <p>Two JDK orders differ between launches of the same program on the same JDK:
 * <ul>
 *   <li>A hash table keyed by objects with no value {@code hashCode}. HotSpot draws an identity
 *       hash from a generator of the thread that first asks for it, so the hash depends on how
 *       many the thread drew before.</li>
 *   <li>{@code Set.of}, {@code Map.of} and their copies. {@code ImmutableCollections.SALT32L} is
 *       made from {@code System.nanoTime()} once per JVM, to vary the order between runs.</li>
 * </ul>
 *
 * <p>A key whose class wrote its own {@code hashCode} counts as the first kind: what it reads is not
 * checked. A generated record hash is followed into the components.
 *
 * <p>The bridge asks after a call that registered something: registrations made in such a loop have
 * no one position. The live frames of the thread are read ({@code java.lang.LiveStackFrame}), so mod
 * code runs unchanged. The order of a list filled from such a loop earlier is not recognized.
 */
public final class HashOrder {
    private HashOrder() {}

    /** The JDK's own frames that are a loop over their receiver. */
    private static boolean loops(String method) {
        return switch (method) {
            case "forEach", "forEachRemaining", "tryAdvance", "replaceAll", "removeIf" -> true;
            default -> false;
        };
    }

    private record Access(MethodHandles.Lookup lookup, StackWalker walker, MethodHandle locals) {}

    private static Access access;
    private static final Map<String, Optional<MethodHandle>> FIELDS = new HashMap<>();
    /** The collections found so far, in the order they were found: a collection's number is its place. */
    private static final List<WeakReference<Object>> SEEN = new ArrayList<>();
    private static final Map<String, List<int[]>> LOOPS = new HashMap<>();
    /** Why a class's hash is not a value, or empty. Weak keys: a class of a closed launch can go. */
    private static final Map<Class<?>, String> HASHES = new WeakHashMap<>();

    /**
     * The outermost such loop this thread is in, as {@code number\treason}, or null.
     *
     * @param trusted the JDK's own lookup, which the bridge reads through JNI. The package stays
     *     closed to mods, as it is in the game.
     */
    public static synchronized String observe(MethodHandles.Lookup trusted) throws Throwable {
        if (access == null) {
            Class<?> live = Class.forName("java.lang.LiveStackFrame");
            var walker = (StackWalker) trusted.findStatic(live, "getStackWalker",
                    MethodType.methodType(StackWalker.class, java.util.Set.class))
                    .invoke((java.util.Set<?>) EnumSet.of(StackWalker.Option.RETAIN_CLASS_REFERENCE));
            access = new Access(trusted, walker, trusted.findVirtual(live, "getLocals",
                    MethodType.methodType(Object[].class))
                    .asType(MethodType.methodType(Object[].class, Object.class)));
        }
        Object[] found = new Object[2];
        List<StackWalker.StackFrame> frames = access.walker.walk(stream -> stream.toList());
        for (StackWalker.StackFrame frame : frames) {
            Class<?> type = frame.getDeclaringClass();
            // Decaf's own loops are not the game's.
            if (type.getName().startsWith("decaf.rt.")) continue;
            boolean jdk = type.getClassLoader() == null;
            if (jdk && !loops(frame.getMethodName())) continue;
            Object[] locals = (Object[]) access.locals.invokeExact((Object) frame);
            for (int slot = 0; slot < locals.length; slot++) {
                Object local = locals[slot];
                if (local == null || !walks(type, jdk, slot, local)) continue;
                Object table = table(local, 0);
                if (table == null) continue;
                String why = unordered(table);
                if (why == null || !jdk && !inLoop(frame, slot)) continue;
                found[0] = table;
                found[1] = why;
            }
        }
        if (found[0] == null) return null;
        return number(found[0]) + "\t" + found[1];
    }

    /**
     * Whether a frame's local can be what its loop walks, not an element of it. A mod's loop holds
     * an iterator. The JDK's holds its receiver, or what it took from it: a compiled
     * {@code HashMap$KeySpliterator.forEachRemaining} keeps the map and not {@code this}.
     */
    private static boolean walks(Class<?> type, boolean jdk, int slot, Object local) {
        if (local instanceof Iterator<?> || jdk && (local instanceof Spliterator<?> || traverser(local))) return true;
        return jdk && (slot == 0 || local instanceof HashMap<?, ?> && type.getName().startsWith("java.util.HashMap$"));
    }

    /** A concurrent map's traverser that is not one of its iterators: those hold the map. */
    private static boolean traverser(Object value) {
        return value.getClass().getName().startsWith("java.util.concurrent.ConcurrentHashMap$")
                && (value instanceof Spliterator<?> || value.getClass().getName().endsWith("$Traverser"));
    }

    private static int number(Object table) {
        for (int i = 0; i < SEEN.size(); i++) if (SEEN.get(i).refersTo(table)) return i;
        SEEN.add(new WeakReference<>(table));
        return SEEN.size() - 1;
    }

    /** The hash table a view, iterator or spliterator of the JDK walks, itself included, or null. */
    private static Object table(Object value, int depth) throws Throwable {
        // A mod's own iterator is not one of these. Its fields are not read.
        if (value instanceof HashMap<?, ?> || value instanceof IdentityHashMap<?, ?>
                || value instanceof WeakHashMap<?, ?>) {
            return value;
        }
        // Its buckets stand for a concurrent map: that is all a compiled `forEach` keeps of it.
        if (value instanceof ConcurrentHashMap<?, ?>) return get(ConcurrentHashMap.class, value, "table");
        if (value instanceof java.util.HashSet<?>) return get(java.util.HashSet.class, value, "map");
        Class<?> type = value.getClass();
        String name = type.getName();
        if (type.getClassLoader() != null || !name.startsWith("java.util.") || depth == 4) return null;
        if (name.equals("java.util.ImmutableCollections$MapN") || name.equals("java.util.ImmutableCollections$SetN")
                || name.equals("java.util.ImmutableCollections$Set12")) {
            return value;
        }
        if (name.startsWith("java.util.stream.")) return null;
        if (traverser(value)) return get(type, value, "tab");
        for (String field : new String[] { "map", "this$0", "i", "it", "collection" }) {
            // Collections$Unmodifiable...$1 holds the wrapped iterator in `i` beside `this$0`.
            Object next = get(type, value, field);
            if (next == null || next == value) continue;
            Object table = table(next, depth + 1);
            if (table != null) return table;
        }
        return null;
    }

    /** A declared or inherited reference field of a JDK class, or null when it has none. */
    private static Object get(Class<?> type, Object value, String name) throws Throwable {
        MethodHandle getter = FIELDS.computeIfAbsent(type.getName() + "." + name, key -> {
            for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
                for (var f : c.getDeclaredFields()) {
                    if (!f.getName().equals(name) || f.getType().isPrimitive()) continue;
                    try {
                        return Optional.of(access.lookup.unreflectGetter(f)
                                .asType(MethodType.methodType(Object.class, Object.class)));
                    } catch (IllegalAccessException closed) {
                        throw new IllegalStateException(closed);
                    }
                }
            }
            return Optional.empty();
        }).orElse(null);
        return getter == null ? null : (Object) getter.invokeExact(value);
    }

    /** Why two launches can walk {@code table} in different orders, or null when they cannot. */
    private static String unordered(Object table) throws Throwable {
        String name = table.getClass().getName();
        switch (name) {
            case "java.util.ImmutableCollections$MapN": return "java.util.Map.of: salted per JVM";
            case "java.util.ImmutableCollections$SetN": return "java.util.Set.of: salted per JVM";
            case "java.util.ImmutableCollections$Set12":
                return ((Collection<?>) table).size() < 2 ? null : "java.util.Set.of: salted per JVM";
            default:
        }
        // A linked map walks in insertion order whatever its hashes are.
        if (table instanceof LinkedHashMap<?, ?>) return null;
        Class<?> base = table instanceof HashMap<?, ?> ? HashMap.class
                : table instanceof WeakHashMap<?, ?> ? WeakHashMap.class
                : table instanceof Object[] ? ConcurrentHashMap.class : IdentityHashMap.class;
        // Read the buckets, not a view: a mod's subclass can override every method.
        Object buckets = base == ConcurrentHashMap.class ? table : get(base, table, "table");
        if (buckets == null) return null;
        // One loop registers many times.
        if (last != null && last.refersTo(buckets)) return lastWhy;
        String why = buckets(base, buckets);
        last = new WeakReference<>(buckets);
        lastWhy = why;
        return why;
    }

    private static WeakReference<Object> last;
    private static String lastWhy;

    private static String buckets(Class<?> base, Object buckets) throws Throwable {
        int keys = 0;
        String why = null;
        for (int i = 0, n = Array.getLength(buckets); i < n; i++) {
            Object node = Array.get(buckets, i);
            if (base == IdentityHashMap.class) {
                if (i % 2 == 0 && node != null) {
                    keys++;
                    why = "identity map";
                }
                continue;
            }
            if (node != null && node.getClass().getName().endsWith("$TreeBin")) {
                node = get(node.getClass(), node, "first");
            }
            for (; node != null; node = get(node.getClass(), node, "next")) {
                Object key = node instanceof Reference<?> weak ? weak.get() : get(node.getClass(), node, "key");
                keys++;
                if (why == null && key != null) why = identity(key, 0);
                if (why != null && keys > 1) return why;
            }
        }
        return keys < 2 ? null : why;
    }

    /**
     * Why the hash of {@code key} is not shown to be a function of its value alone, or null when it
     * is. No mod code runs here: a {@code hashCode} someone wrote is not known, only a record's own.
     */
    private static String identity(Object key, int depth) throws Throwable {
        Class<?> type = key.getClass();
        if (depth == 4) return "hash of a deeply nested " + type.getName();
        // These hash what they hold. The JDK's own only.
        Collection<?> parts = type.getClassLoader() != null ? null
                : key instanceof List<?> || key instanceof java.util.Set<?> ? (Collection<?>) key
                : key instanceof Map<?, ?> map ? map.entrySet()
                : key instanceof Map.Entry<?, ?> entry ? java.util.Arrays.asList(entry.getKey(), entry.getValue())
                : key instanceof Optional<?> optional ? optional.stream().toList() : null;
        // An identity map's own hash is of its keys' identities.
        if (key instanceof IdentityHashMap<?, ?>) return "identity map";
        if (parts == null) {
            String known = HASHES.get(type);
            if (known == null) HASHES.put(type, known = hash(type));
            if (!known.equals(RECORD)) return known.isEmpty() ? null : known;
            parts = components(type, key);
        }
        for (Object part : parts) {
            String why = part == null ? null : identity(part, depth + 1);
            if (why != null) return why;
        }
        return null;
    }

    /** {@link #HASHES} for a record that did not write its own: the hash of its components. */
    private static final String RECORD = "record";

    private static String hash(Class<?> type) throws Throwable {
        // Resolves the one member. Class.getMethod would load every type its class names.
        Class<?> declares = access.lookup.revealDirect(access.lookup.findVirtual(type, "hashCode",
                MethodType.methodType(int.class))).getDeclaringClass();
        if (declares == Object.class || declares == Enum.class) return "identity hash of " + type.getName();
        if (declares.getClassLoader() == null) return "";
        // 31 * namespace.hashCode() + path.hashCode() in 26.3. The shim's body asks the host for it.
        if (declares.getName().equals("net.minecraft.resources.Identifier")) return "";
        if (type.isRecord() && generated(type)) return RECORD;
        return "hashCode written by " + declares.getName();
    }

    /** Whether a record's {@code hashCode} is the one javac makes, from {@code ObjectMethods}. */
    private static boolean generated(Class<?> type) {
        byte[] bytes = bytes(type);
        if (bytes == null) return false;
        for (MethodModel method : ClassFile.of().parse(bytes).methods()) {
            if (!method.methodName().equalsString("hashCode") || !method.methodType().equalsString("()I")) continue;
            List<Instruction> body = method.code().stream().flatMap(code -> code.elementStream())
                    .filter(Instruction.class::isInstance).map(Instruction.class::cast).toList();
            return body.size() == 3 && body.get(1) instanceof InvokeDynamicInstruction call
                    && call.bootstrapMethod().owner().descriptorString().equals("Ljava/lang/runtime/ObjectMethods;");
        }
        return false;
    }

    /** A record's reference components. The key was hashed, so their types are resolved already. */
    private static List<Object> components(Class<?> type, Object key) throws Throwable {
        List<Object> parts = new ArrayList<>();
        for (var field : type.getDeclaredFields()) {
            if (Modifier.isStatic(field.getModifiers()) || field.getType().isPrimitive()) continue;
            parts.add((Object) access.lookup.unreflectGetter(field)
                    .asType(MethodType.methodType(Object.class, Object.class)).invokeExact(key));
        }
        return parts;
    }

    /**
     * Whether {@code frame} is inside a loop that reads local {@code slot}. An interpreted frame
     * keeps the iterator of a loop it has left, a compiled one does not. Without the class's bytes
     * the answer is yes.
     */
    private static boolean inLoop(StackWalker.StackFrame frame, int slot) {
        int at = frame.getByteCodeIndex();
        if (at < 0) return true;
        Class<?> type = frame.getDeclaringClass();
        String key = System.identityHashCode(type) + " " + type.getName() + "." + frame.getMethodName()
                + frame.getDescriptor() + " " + slot;
        List<int[]> loops = LOOPS.get(key);
        if (loops == null) {
            loops = loops(type, frame.getMethodName(), frame.getDescriptor(), slot);
            if (loops == null) return true;
            LOOPS.put(key, loops);
        }
        for (int[] loop : loops) if (at >= loop[0] && at < loop[1]) return true;
        return false;
    }

    /** The backward branches of a method whose body loads {@code slot}: [start, end). Null: not known. */
    private static List<int[]> loops(Class<?> type, String name, String descriptor, int slot) {
        byte[] bytes = bytes(type);
        if (bytes == null) return null;
        for (MethodModel method : ClassFile.of().parse(bytes).methods()) {
            if (!method.methodName().equalsString(name) || !method.methodType().equalsString(descriptor)) continue;
            CodeModel model = method.code().orElse(null);
            if (!(model instanceof CodeAttribute code)) return null;
            var jumps = new ArrayList<int[]>();
            var loads = new ArrayList<Integer>();
            int at = 0;
            for (var element : code) {
                if (!(element instanceof Instruction instruction)) continue;
                if (instruction instanceof BranchInstruction branch) {
                    int target = code.labelToBci(branch.target());
                    if (target <= at) jumps.add(new int[] { target, at + instruction.sizeInBytes() });
                }
                if (instruction instanceof LoadInstruction load && load.slot() == slot) loads.add(at);
                at += instruction.sizeInBytes();
            }
            jumps.removeIf(loop -> loads.stream().noneMatch(load -> load >= loop[0] && load < loop[1]));
            return jumps;
        }
        return null;
    }

    private static byte[] bytes(Class<?> type) {
        if (type.isHidden()) return null;
        if (type.getClassLoader() instanceof ModClassLoader loader) return loader.definedBytes(type.getName());
        try (InputStream in = type.getClassLoader()
                .getResourceAsStream(type.getName().replace('.', '/') + ".class")) {
            return in == null ? null : in.readAllBytes();
        } catch (java.io.IOException unreadable) {
            return null;
        }
    }
}
