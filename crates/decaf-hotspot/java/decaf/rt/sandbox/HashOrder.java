package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.InputStream;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.SwitchCase;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import java.lang.reflect.Array;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.Collection;
import java.util.EnumSet;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.Hashtable;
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
 * Which loops over a collection whose order Java does not fix the code running now is inside.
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
 * <p>The bridge asks after a call that registered something: the steps of such a loop have no one
 * order among themselves. What one step registers does, and so do two loops. The live frames of the
 * thread are read ({@code java.lang.LiveStackFrame}), so mod code runs unchanged. What cannot be
 * read is thrown, never answered.
 *
 * <p>Not recognized: a list, a linked map or a shared hash bucket filled from such a loop earlier,
 * {@code iterator().next()} outside a loop, the ties of a sort, a mod's own iterator, and the hash
 * tables of other libraries.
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

    private record Access(MethodHandles.Lookup lookup, StackWalker walker, MethodHandle locals, MethodHandle mode) {}

    private static Access access;
    private static final Map<String, Optional<MethodHandle>> FIELDS = new HashMap<>();
    private static int made;

    /**
     * A loop as a frame shows it. {@code at} is where it stands: it changes with every step, and
     * only then. {@code cursor} is the JDK iterator it asks. A JDK method that walks the buckets with
     * its own locals has none. It is told from another call of the same method by the frames below
     * it, which cannot change while it runs.
     */
    private record Walk(Object cursor, Object table, String frame, Object[] at, Object[] below) {}

    private static final class Loop {
        final int id = made++;
        int step;
        final String why;
        final WeakReference<Object> cursor;
        final WeakReference<Object> table;
        final String frame;
        final Object[] below;
        Object[] at;

        Loop(Walk walk, String why) {
            this.why = why;
            cursor = walk.cursor == null ? null : new WeakReference<>(walk.cursor);
            table = new WeakReference<>(walk.table);
            frame = walk.frame;
            below = walk.below;
            at = walk.at;
        }

        /** Whether {@code walk} is this loop, still running. Its order may have been looked up once. */
        boolean is(Walk walk) {
            if (cursor != null || walk.cursor != null) {
                // A collected iterator refers to null, which is not the iterator of a loop that has none.
                return cursor != null && walk.cursor != null && cursor.refersTo(walk.cursor);
            }
            return table.refersTo(walk.table) && frame.equals(walk.frame) && same(below, walk.below)
                    && !back(at, walk.at);
        }
    }

    /** The loops with no fixed order each thread was in when it last registered, outermost first. */
    private static final ThreadLocal<List<Loop>> OPEN = ThreadLocal.withInitial(List::of);

    /**
     * The loops with no fixed order this thread is in, outermost first, one a line as
     * {@code loop\tstep\treason}, or null. Two registrations with the same loop and step were made
     * in one step of it.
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
                    .asType(MethodType.methodType(Object[].class, Object.class)),
                    trusted.findGetter(Class.forName("java.lang.LiveStackFrameInfo"), "mode", int.class)
                    .asType(MethodType.methodType(int.class, Object.class)));
        }
        List<Loop> before = OPEN.get();
        // An error leaves no loop to continue.
        OPEN.remove();
        List<Loop> now = new ArrayList<>();
        boolean continues = true;
        for (Walk walk : walks(access.walker.walk(stream -> stream.toList()))) {
            Loop loop = continues && now.size() < before.size() ? before.get(now.size()) : null;
            if (loop != null && loop.is(walk)) {
                if (!same(loop.at, walk.at)) {
                    loop.step++;
                    loop.at = walk.at;
                    // The loops inside its last step have ended.
                    continues = false;
                }
            } else {
                String why = unordered(walk.table);
                if (why == null) continue;
                continues = false;
                loop = new Loop(walk, why);
            }
            now.add(loop);
        }
        if (now.isEmpty()) return null;
        OPEN.set(now);
        var out = new StringBuilder();
        for (Loop loop : now) {
            if (!out.isEmpty()) out.append('\n');
            out.append(loop.id).append('\t').append(loop.step).append('\t').append(loop.why);
        }
        return out.toString();
    }

    /** Every loop over a hash table in the frames, ordered or not, outermost first. */
    private static List<Walk> walks(List<StackWalker.StackFrame> frames) throws Throwable {
        List<Walk> walks = new ArrayList<>();
        for (int i = frames.size() - 1; i >= 0; i--) {
            StackWalker.StackFrame frame = frames.get(i);
            Class<?> type = frame.getDeclaringClass();
            // Decaf's own loops are not the game's.
            if (type.getName().startsWith("decaf.rt.")) continue;
            boolean jdk = type.getClassLoader() == null;
            if (jdk && !loops(frame.getMethodName())) continue;
            Object[] locals = locals(frame);
            if (jdk && buckets(type) && !frame.getMethodName().equals("tryAdvance")) {
                Object table = null;
                // A compiled KeySpliterator.forEachRemaining keeps the map and not `this`.
                for (int slot = 0; slot < locals.length && table == null; slot++) table = owner(locals[slot]);
                if (table == null) throw new IllegalStateException("no table in " + name(frame));
                List<Object> below = new ArrayList<>();
                for (var under : frames.subList(i + 1, frames.size())) {
                    below.add(name(under));
                    below.add(under.getByteCodeIndex());
                    Object[] held = locals(under);
                    below.addAll(List.of(values(held)));
                    // The next step of a loop around this one moves its iterator, if nothing else.
                    for (Object local : held) {
                        if (local instanceof Iterator<?> && local.getClass().getClassLoader() == null) {
                            below.addAll(List.of(position(local.getClass(), local)));
                        }
                    }
                }
                walks.add(new Walk(null, table, name(frame), values(locals), below.toArray()));
                continue;
            }
            Code code = null;
            List<Map.Entry<Integer, Walk>> here = new ArrayList<>();
            for (int slot = 0; slot < locals.length; slot++) {
                Object local = locals[slot];
                if (local != null && !cursor(local)) continue;
                if (local == null) {
                    // C2 may take an iterator apart and keep its fields in registers. The slot then
                    // shows null, where a slot no longer needed shows a zero.
                    if (!compiled(frame)) continue;
                    if (code == null) code = code(frame);
                    if (code.asks(slot, frame.getByteCodeIndex())) {
                        throw new IllegalStateException("compiled code hides the iterator of " + name(frame));
                    }
                    continue;
                }
                Walk walk = walk(local, 0);
                if (walk == null) continue;
                int length = 0;
                if (!jdk) {
                    if (code == null) code = code(frame);
                    length = code.loop(slot, frame.getByteCodeIndex());
                    if (length == 0) continue;
                }
                // The JDK passes one iterator down through several frames.
                if (walks.stream().noneMatch(w -> w.cursor == walk.cursor)
                        && here.stream().noneMatch(w -> w.getValue().cursor == walk.cursor)) {
                    here.add(Map.entry(-length, walk));
                }
            }
            // Of two loops in one method the longer holds the other.
            here.sort(Map.Entry.comparingByKey());
            here.forEach(entry -> walks.add(entry.getValue()));
        }
        return walks;
    }

    private static Object[] locals(StackWalker.StackFrame frame) throws Throwable {
        return (Object[]) access.locals.invokeExact((Object) frame);
    }

    /** {@code LiveStackFrameInfo.MODE_COMPILED}. */
    private static boolean compiled(StackWalker.StackFrame frame) throws Throwable {
        return ((int) access.mode.invokeExact((Object) frame) & 2) != 0;
    }

    private static String name(StackWalker.StackFrame frame) {
        return frame.getClassName() + "." + frame.getMethodName() + frame.getDescriptor();
    }

    /** Values to compare later: objects by identity and without keeping them, the others as text. */
    private static Object[] values(Object[] locals) {
        Object[] out = new Object[locals.length];
        for (int i = 0; i < out.length; i++) {
            Object local = locals[i];
            out[i] = local == null ? ""
                    : local.getClass().getName().startsWith("java.lang.LiveStackFrameInfo$") ? local.toString()
                    : new WeakReference<>(local);
        }
        return out;
    }

    private static boolean same(Object[] a, Object[] b) {
        if (a.length != b.length) return false;
        for (int i = 0; i < a.length; i++) {
            if (a[i] instanceof WeakReference<?> x) {
                Object value = b[i] instanceof WeakReference<?> y ? y.get() : null;
                if (value == null || !((WeakReference<?>) x).refersTo(cast(value))) return false;
            } else if (!a[i].equals(b[i])) {
                return false;
            }
        }
        return true;
    }

    @SuppressWarnings("unchecked")
    private static <T> T cast(Object value) { return (T) value; }

    /** Whether an index went back: a loop over buckets that starts again is another loop. */
    private static boolean back(Object[] was, Object[] now) {
        for (int i = 0; i < was.length && i < now.length; i++) {
            // The interpreter's slot is 64 bits wide and an int sets the low half only.
            if (was[i] instanceof String a && now[i] instanceof String b && !a.isEmpty() && !b.isEmpty()
                    && (int) Long.parseLong(b) < (int) Long.parseLong(a)) return true;
        }
        return false;
    }

    /** What a loop asks for its next element. */
    private static boolean cursor(Object local) {
        return local instanceof Iterator<?> || local instanceof Enumeration<?> || local instanceof Spliterator<?>
                || traverser(local);
    }

    /** What walks a concurrent map's buckets: its iterators, its spliterators and the one in its `forEach`. */
    private static boolean traverser(Object value) {
        Class<?> type = value.getClass();
        return type.getClassLoader() == null && type.getName().startsWith("java.util.concurrent.ConcurrentHashMap$")
                && getter(type, "tab") != null;
    }

    /** The JDK classes whose own methods walk the buckets of their table. */
    private static boolean buckets(Class<?> type) {
        String name = type.getName();
        int nested = name.indexOf('$');
        return switch (nested < 0 ? name : name.substring(0, nested)) {
            case "java.util.HashMap", "java.util.WeakHashMap", "java.util.IdentityHashMap", "java.util.Hashtable" -> true;
            default -> false;
        };
    }

    private static boolean table(Object value) {
        return value instanceof HashMap<?, ?> || value instanceof IdentityHashMap<?, ?>
                || value instanceof WeakHashMap<?, ?> || value instanceof Hashtable<?, ?>
                || value != null && switch (value.getClass().getName()) {
                    case "java.util.ImmutableCollections$MapN", "java.util.ImmutableCollections$SetN",
                         "java.util.ImmutableCollections$Set12" -> true;
                    default -> false;
                };
    }

    /** The table a view, iterator or spliterator of the JDK's own hash tables belongs to, itself included. */
    private static Object owner(Object value) throws Throwable {
        if (value == null || table(value)) return value;
        Class<?> type = value.getClass();
        if (type.getClassLoader() != null || !type.getName().startsWith("java.util.")) return null;
        for (String field : new String[] { "this$0", "map" }) {
            Object owner = get(type, value, field);
            if (table(owner)) return owner;
        }
        return null;
    }

    /** The JDK's hash table iterator that {@code value} is or wraps, or null. */
    private static Walk walk(Object value, int depth) throws Throwable {
        Class<?> type = value.getClass();
        String name = type.getName();
        // A mod's own iterator is not read: its fields may name classes that are not loaded.
        if (depth == 6 || type.getClassLoader() instanceof ModClassLoader || name.startsWith("decaf.rt.")) return null;
        boolean jdk = type.getClassLoader() == null;
        if (jdk && name.startsWith("java.util.stream.") && sorted(value)) return null;
        // AbstractMap's key iterator belongs to the table and asks the entry iterator.
        for (Object held : held(type, value)) {
            Walk walk = held != null && held != value && cursor(held) ? walk(held, depth + 1) : null;
            if (walk != null) return walk;
        }
        if (!jdk) return null;
        // Its buckets stand for a concurrent map: that is all a compiled `forEach` keeps of it.
        Object table = traverser(value) ? get(type, value, "tab") : owner(value);
        return table == null ? null : new Walk(value, table, null, position(type, value), null);
    }

    /**
     * Where a hash table's iterator stands. {@code next} moves with every element and with nothing
     * else. The iterators without it are compared whole, so a {@code remove()} or a second
     * {@code hasNext()} in a step can read as another step.
     */
    private static Object[] position(Class<?> type, Object cursor) throws Throwable {
        if (getter(type, "next") != null) return values(new Object[] { get(type, cursor, "next") });
        List<Object> all = new ArrayList<>();
        for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
            for (var field : c.getDeclaredFields()) {
                if (Modifier.isStatic(field.getModifiers()) || field.getName().equals("expectedModCount")) continue;
                Object value = get(type, cursor, field.getName());
                if (field.getType().isPrimitive()) all.add(value.toString());
                else all.addAll(List.of(values(new Object[] { value })));
            }
        }
        return all.toArray();
    }

    /** The reference fields of a JDK or library iterator. */
    private static List<Object> held(Class<?> type, Object value) throws Throwable {
        List<Object> held = new ArrayList<>();
        for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
            for (var field : c.getDeclaredFields()) {
                if (Modifier.isStatic(field.getModifiers()) || field.getType().isPrimitive()) continue;
                held.add((Object) access.lookup.unreflectGetter(field)
                        .asType(MethodType.methodType(Object.class, Object.class)).invokeExact(value));
            }
        }
        return held;
    }

    /** Whether a stream's iterator hands out what a sort put in order. */
    private static boolean sorted(Object spliterator) throws Throwable {
        Object stage = get(spliterator.getClass(), spliterator, "ph");
        for (; stage != null; stage = get(stage.getClass(), stage, "previousStage")) {
            if (stage.getClass().getName().startsWith("java.util.stream.SortedOps$")) return true;
        }
        return false;
    }

    /** A declared or inherited field of a JDK class, or null when it has none. */
    private static Object get(Class<?> type, Object value, String name) throws Throwable {
        MethodHandle getter = getter(type, name);
        return getter == null ? null : (Object) getter.invokeExact(value);
    }

    private static MethodHandle getter(Class<?> type, String name) {
        return FIELDS.computeIfAbsent(type.getName() + "." + name, key -> {
            for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
                for (var f : c.getDeclaredFields()) {
                    if (!f.getName().equals(name)) continue;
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
    }

    /** One look at a table: {@code why} holds until a key goes in or out. */
    private record Seen(WeakReference<Object> table, Object changes, String why) {}

    private static final Seen[] SEEN = new Seen[8];
    private static int seen;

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
                : table instanceof Hashtable<?, ?> ? Hashtable.class
                : table instanceof Object[] ? ConcurrentHashMap.class : IdentityHashMap.class;
        // Read the buckets, not a view: a mod's subclass can override every method.
        if (base == ConcurrentHashMap.class) return buckets(base, table);
        Object buckets = get(base, table, "table");
        if (buckets == null) return null;
        // One loop registers many times. A table grows in the same buckets, so ask what counts keys.
        Object changes = get(base, table, "modCount");
        for (Seen one : SEEN) {
            if (one != null && one.table.refersTo(table) && one.changes.equals(changes)) return one.why;
        }
        String why = buckets(base, buckets);
        SEEN[seen++ % SEEN.length] = new Seen(new WeakReference<>(table), changes, why);
        return why;
    }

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
                String one = key == null ? null : identity(key, 0);
                // The first key is another one in another launch. The reason is not.
                if (one != null && (why == null || one.compareTo(why) < 0)) why = one;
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
        // An identity map's own hash is of its keys' identities.
        if (key instanceof IdentityHashMap<?, ?>) return "identity map";
        // These hash what they hold. The JDK's own only, and not around a mod's.
        Collection<?> parts = null;
        if (type.getClassLoader() == null && (key instanceof Collection<?> || key instanceof Map<?, ?>)) {
            for (String field : new String[] { "c", "m" }) {
                Object inner = get(type, key, field);
                if (inner != null && inner.getClass().getClassLoader() != null) {
                    return "hashCode of " + inner.getClass().getName();
                }
            }
        }
        if (type.getClassLoader() == null) {
            parts = key instanceof List<?> || key instanceof java.util.Set<?> ? (Collection<?>) key
                    : key instanceof Map<?, ?> map ? map.entrySet()
                    : key instanceof Map.Entry<?, ?> entry ? java.util.Arrays.asList(entry.getKey(), entry.getValue())
                    : key instanceof Optional<?> optional ? optional.stream().toList() : null;
        }
        if (parts == null) {
            String known = HASHES.get(type);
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

    /** Why a class's hash is not a value, or empty. Kept by the class: a map would ask for its hash. */
    private static final ClassValue<String> HASHES = new ClassValue<>() {
        @Override protected String computeValue(Class<?> type) { return hash(type); }
    };

    private static String hash(Class<?> type) {
        Class<?> declares;
        try {
            // Resolves the one member. Class.getMethod would load every type its class names.
            declares = access.lookup.revealDirect(access.lookup.findVirtual(type, "hashCode",
                    MethodType.methodType(int.class))).getDeclaringClass();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
        if (declares == Object.class || declares == Enum.class) return "identity hash of " + type.getName();
        if (declares.getClassLoader() == null && value(declares.getName())) return "";
        // 31 * namespace.hashCode() + path.hashCode() in 26.3. The shim's body asks the host for it.
        if (declares.getName().equals("net.minecraft.resources.Identifier")) return "";
        if (type.isRecord() && generated(type)) return RECORD;
        return "hashCode written by " + declares.getName();
    }

    /** The JDK classes whose {@code hashCode} is known to read their value and no object's identity. */
    private static boolean value(String name) {
        return name.startsWith("java.time.") || name.startsWith("java.math.") || name.startsWith("sun.nio.fs.")
                || switch (name) {
                    case "java.lang.String", "java.lang.Integer", "java.lang.Long", "java.lang.Short", "java.lang.Byte",
                         "java.lang.Character", "java.lang.Boolean", "java.lang.Double", "java.lang.Float",
                         "java.lang.StackTraceElement", "java.lang.reflect.Method", "java.lang.reflect.Field",
                         "java.lang.reflect.Constructor", "java.io.File", "java.net.URI", "java.nio.charset.Charset",
                         "java.util.UUID", "java.util.Locale", "java.util.BitSet", "java.util.Date",
                         "java.util.OptionalInt", "java.util.OptionalLong", "java.util.OptionalDouble" -> true;
                    default -> false;
                };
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

    /** What a method does with its locals, by instruction. {@code asked}: a loop's own question to one. */
    private record Code(int[] at, int[][] next, int[] loads, int[] stores, BitSet asked, List<int[]> jumps) {
        private int index(int bci) { return java.util.Arrays.binarySearch(at, bci); }

        /**
         * The length of the longest loop around {@code bci} that keeps an iterator in {@code slot},
         * or 0. The interpreter keeps the iterator of a loop it has left. A loop that stores the
         * slot before it reads it is one around the iterator's own.
         */
        int loop(int slot, int bci) {
            int longest = 0;
            for (int[] jump : jumps) {
                if (bci < jump[0] || bci >= jump[1]) continue;
                for (int i = index(jump[0]); i < at.length && at[i] < jump[1] && stores[i] != slot; i++) {
                    if (loads[i] != slot) continue;
                    longest = Math.max(longest, jump[1] - jump[0]);
                    break;
                }
            }
            return longest;
        }

        /** Whether the loop around {@code bci} is still to ask the iterator in {@code slot} for more. */
        boolean asks(int slot, int bci) {
            if (!asked.get(slot) || loop(slot, bci) == 0) return false;
            var done = new BitSet();
            var todo = new java.util.ArrayDeque<Integer>();
            for (int i : next[index(bci)]) todo.add(i);
            while (!todo.isEmpty()) {
                int i = todo.pop();
                if (done.get(i)) continue;
                done.set(i);
                if (loads[i] == slot) return true;
                if (stores[i] == slot) continue;
                for (int n : next[i]) todo.add(n);
            }
            return false;
        }
    }

    private static final ClassValue<Map<String, Code>> CODES = new ClassValue<>() {
        @Override protected Map<String, Code> computeValue(Class<?> type) { return new HashMap<>(); }
    };

    private static Code code(StackWalker.StackFrame frame) {
        Class<?> type = frame.getDeclaringClass();
        return CODES.get(type).computeIfAbsent(frame.getMethodName() + frame.getDescriptor(), key -> {
            byte[] bytes = bytes(type);
            if (bytes == null) throw new IllegalStateException("no bytecode for " + name(frame));
            for (MethodModel method : ClassFile.of().parse(bytes).methods()) {
                if (key.equals(method.methodName().stringValue() + method.methodType().stringValue())
                        && method.code().orElse(null) instanceof CodeAttribute code) return read(code);
            }
            throw new IllegalStateException("no bytecode for " + name(frame));
        });
    }

    private static Code read(CodeAttribute code) {
        List<Instruction> all = new ArrayList<>();
        for (var element : (CodeModel) code) if (element instanceof Instruction one) all.add(one);
        int n = all.size();
        int[] at = new int[n], loads = new int[n], stores = new int[n];
        for (int i = 1; i < n; i++) at[i] = at[i - 1] + all.get(i - 1).sizeInBytes();
        int[][] next = new int[n][];
        var asked = new BitSet();
        var jumps = new ArrayList<int[]>();
        for (int i = 0; i < n; i++) {
            Instruction one = all.get(i);
            loads[i] = one instanceof LoadInstruction load ? load.slot() : -1;
            stores[i] = one instanceof StoreInstruction store ? store.slot() : -1;
            if (loads[i] >= 0 && i + 1 < n && all.get(i + 1) instanceof InvokeInstruction call
                    && switch (call.name().stringValue()) {
                        case "hasNext", "hasMoreElements", "advance" -> true;
                        default -> false;
                    }) asked.set(loads[i]);
            var to = new ArrayList<Integer>();
            boolean falls = !(one instanceof ReturnInstruction || one instanceof ThrowInstruction);
            switch (one) {
                case BranchInstruction branch -> {
                    to.add(code.labelToBci(branch.target()));
                    falls = branch.opcode() != Opcode.GOTO && branch.opcode() != Opcode.GOTO_W;
                }
                case LookupSwitchInstruction table -> {
                    falls = false;
                    to.add(code.labelToBci(table.defaultTarget()));
                    for (SwitchCase c : table.cases()) to.add(code.labelToBci(c.target()));
                }
                case TableSwitchInstruction table -> {
                    falls = false;
                    to.add(code.labelToBci(table.defaultTarget()));
                    for (SwitchCase c : table.cases()) to.add(code.labelToBci(c.target()));
                }
                default -> { }
            }
            for (int target : to) {
                if (target <= at[i]) jumps.add(new int[] { target, at[i] + one.sizeInBytes() });
            }
            if (falls && i + 1 < n) to.add(at[i + 1]);
            next[i] = to.stream().mapToInt(bci -> java.util.Arrays.binarySearch(at, bci)).toArray();
        }
        return new Code(at, next, loads, stores, asked, jumps);
    }

    private static byte[] bytes(Class<?> type) {
        if (type.isHidden()) return null;
        if (type.getClassLoader() instanceof ModClassLoader loader) return loader.definedBytes(type.getName());
        String path = type.getName().replace('.', '/') + ".class";
        try (InputStream in = type.getClassLoader() == null ? ClassLoader.getSystemResourceAsStream(path)
                : type.getClassLoader().getResourceAsStream(path)) {
            return in == null ? null : in.readAllBytes();
        } catch (java.io.IOException unreadable) {
            return null;
        }
    }
}
