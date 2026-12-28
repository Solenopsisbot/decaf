package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.InputStream;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.instruction.ArrayLoadInstruction;
import java.lang.classfile.instruction.ArrayStoreInstruction;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.ConvertInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.IncrementInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.MonitorInstruction;
import java.lang.classfile.instruction.NewMultiArrayInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.OperatorInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.SwitchCase;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.WeakReference;
import java.lang.reflect.Modifier;
import java.util.ArrayDeque;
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
import java.util.Properties;
import java.util.Spliterator;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Which hash tables the code running now takes elements from, and whether Java fixes their order.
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
 * <p>The bridge asks after a call that registered something. The live frames of the thread are read
 * ({@code java.lang.LiveStackFrame}), so mod code runs unchanged. The answer names <b>tables</b>, not
 * loops or steps: which walk of a table a registration belongs to, and which element of it, cannot be
 * told soundly from the frames. A registration is made from a table when
 * <ul>
 *   <li>a frame holds an iterator, enumeration or spliterator over it that it will read again, or is
 *       a JDK method that walks its buckets;</li>
 *   <li>a frame is in a loop, or is called again by a frame below it that is, and the code that runs
 *       again hands the table to anything but a plain lookup or update ({@link #PLAIN}). "Take the
 *       first one that is ready, start again" is such a loop, and no iterator is live in it.</li>
 * </ul>
 *
 * <p>A table has no fixed order when it held two keys and one has no value hash. One that has lost
 * entries has none either: what it held is no longer seen, and which entries are gone can depend on
 * the order. Once found, that holds for as long as the table lives, and for what was registered from
 * it before. All of this is more than has to be. A loop whose order is fixed after all is answered
 * too, and the same way in every launch.
 *
 * <p>Only locals the bytecode still reads count, since a compiled frame drops the others. Where the
 * code that runs again gets its table or iterator from a call, a dropped local is all there is of it.
 * An interpreted frame shows it. For a compiled one the last answer of that place counts, or the place
 * itself as if it were a table with no order.
 *
 * <p><b>Refused</b> (thrown; the caller then knows of no order): an iterator that C2 took apart, an
 * iterator or table in a frame whose bytecode is not at hand, and a field or hash that cannot be read.
 *
 * <p><b>Not recognized and not said</b>, so no answer is not a proof of an order:
 * <ul>
 *   <li>an order made before the loop: a list, an array, a linked map or a shared hash bucket filled
 *       from such a table, {@code List.copyOf}, {@code toList()}, the buffer of a {@code flatMap}
 *       under {@code stream().iterator()}, and the ties of a sort</li>
 *   <li>a table that no frame names: one that a helper reads and hands an element of up to the loop,
 *       or that is more than one field away from a local</li>
 *   <li>one element taken outside any loop, and methods that repeat by calling each other</li>
 *   <li>the hash tables of other libraries, and a loop in a hidden class</li>
 *   <li>a thread started for each element, and Decaf's own loops</li>
 *   <li>a {@code ConcurrentHashMap} counts no changes: that it lost its only key without a value hash
 *       is seen when it is the element at hand, or by the size at a later look</li>
 * </ul>
 */
public final class HashOrder {
    private HashOrder() {}

    /** Calls on a collection that take no element by its place. */
    private static final java.util.Set<String> PLAIN = java.util.Set.of("add", "addAll", "clear", "compute",
            "computeIfAbsent", "computeIfPresent", "contains", "containsAll", "containsKey", "containsValue", "equals",
            "get", "getClass", "getOrDefault", "hashCode", "isEmpty", "merge", "put", "putAll", "putIfAbsent", "remove",
            "replace", "size");

    /** {@code hides}: whether the VM has a compiler that takes objects apart. C1 does not. */
    private record Access(MethodHandles.Lookup lookup, StackWalker walker, MethodHandle locals, MethodHandle mode,
            MethodHandle loaded, MethodHandle uninitialized, boolean hides) {}

    private static Access access;
    private static final Map<String, Optional<MethodHandle>> FIELDS = new HashMap<>();

    /** What is known of one table, or of a place in compiled code that stands for one. */
    private static final class Table {
        final int id = made++;
        final WeakReference<Object> is;
        /** Why a key's hash is no value, the most keys seen, and why the table has no order. */
        String why;
        int keys;
        String open;
        /** What the table counted at the last look. */
        Object changes;
        /** Of a concurrent map: its entries at the last full look, and the looks until the next. */
        int entries;
        int rest;

        Table(Object is, String open) {
            this.is = new WeakReference<>(is);
            this.open = open;
        }

        /** A smaller name wins: which key comes first differs, and which keys there are does not. */
        void key(String one) {
            if (one != null && (why == null || one.compareTo(why) < 0)) why = one;
        }

    }

    private static final String LOST = "a hash table that lost entries";
    private static int made;
    private static List<Table> tables = new ArrayList<>();
    private static int purge = 64;

    /**
     * The tables that this thread takes elements from, outermost first, one a line as
     * {@code table\treason}, or null. The reason is empty while the order is fixed.
     *
     * @param trusted the JDK's own lookup, which the bridge reads through JNI. The package stays
     *     closed to mods, as it is in the game.
     */
    public static synchronized String observe(MethodHandles.Lookup trusted) throws Throwable {
        if (access == null) access = access(trusted);
        List<Table> found = new ArrayList<>();
        List<StackWalker.StackFrame> frames = access.walker.walk(stream -> stream.toList());
        boolean again = false;
        for (int i = frames.size() - 1; i >= 0; i--) {
            StackWalker.StackFrame frame = frames.get(i);
            // Decaf's own loops are not the game's.
            if (frame.isNativeMethod() || frame.getClassName().startsWith("decaf.rt.")) continue;
            again |= look(frame, again, frames, found);
        }
        var out = new StringBuilder();
        for (int i = 0; i < found.size(); i++) {
            Table table = found.get(i);
            if (found.indexOf(table) < i) continue;
            out.append(table.id).append('\t').append(table.open == null ? "" : table.open).append('\n');
        }
        return out.isEmpty() ? null : out.toString();
    }

    private static Access access(MethodHandles.Lookup trusted) throws Throwable {
        Class<?> live = Class.forName("java.lang.LiveStackFrame");
        var walker = (StackWalker) trusted.findStatic(live, "getStackWalker",
                MethodType.methodType(StackWalker.class, java.util.Set.class))
                .invoke((java.util.Set<?>) EnumSet.of(StackWalker.Option.RETAIN_CLASS_REFERENCE));
        // The VM's own text. System.getProperty is the mods', who can write it.
        String vm = (String) trusted.findStatic(Class.forName("jdk.internal.misc.VM"), "getSavedProperty",
                MethodType.methodType(String.class, String.class)).invokeExact("java.vm.info");
        Class<?> unsafe = Class.forName("jdk.internal.misc.Unsafe");
        return new Access(trusted, walker, trusted.findVirtual(live, "getLocals",
                MethodType.methodType(Object[].class))
                .asType(MethodType.methodType(Object[].class, Object.class)),
                trusted.findGetter(Class.forName("java.lang.LiveStackFrameInfo"), "mode", int.class)
                .asType(MethodType.methodType(int.class, Object.class)),
                trusted.findVirtual(ClassLoader.class, "findLoadedClass",
                        MethodType.methodType(Class.class, String.class)),
                trusted.findVirtual(unsafe, "shouldBeInitialized", MethodType.methodType(boolean.class, Class.class))
                .bindTo(trusted.findStatic(unsafe, "getUnsafe", MethodType.methodType(unsafe)).invoke()),
                vm == null || !vm.contains("emulated-client") && !vm.contains("interpreted mode"));
    }

    /** Adds the tables {@code frame} takes from. Answers whether its call is in a loop. */
    private static boolean look(StackWalker.StackFrame frame, boolean again, List<StackWalker.StackFrame> frames,
            List<Table> found) throws Throwable {
        Class<?> type = frame.getDeclaringClass();
        boolean jdk = type.getClassLoader() == null;
        Object[] locals = (Object[]) access.locals.invokeExact((Object) frame);
        // LiveStackFrameInfo.MODE_COMPILED
        boolean compiled = ((int) access.mode.invokeExact((Object) frame) & 2) != 0;
        Method method = method(frame);
        if (method == null) {
            List<Table> held = new ArrayList<>();
            for (Object local : locals) reach(local, held);
            for (Table table : held) {
                if (table.open != null) throw new IllegalStateException("no bytecode for " + name(frame));
            }
            return false;
        }
        int bci = frame.getByteCodeIndex();
        for (int slot = 0; slot < locals.length; slot++) {
            if (cursor(locals[slot]) && method.live(slot, bci)) reach(locals[slot], found);
        }
        BitSet region = method.region(bci);
        boolean loops = !region.isEmpty();
        if (access.hides && compiled) {
            // C2 may take an iterator apart and keep its fields in registers. The slot then shows null,
            // where a slot no longer needed shows a zero.
            for (int slot = 0; slot < locals.length; slot++) {
                if (locals[slot] == null && method.live(slot, bci) && (method.asks(slot) || slot == 0 && !method.isStatic
                        && (Iterator.class.isAssignableFrom(type) || Spliterator.class.isAssignableFrom(type)))) {
                    throw new IllegalStateException("compiled code hides the iterator of " + name(frame));
                }
            }
        }
        if (jdk) {
            // Set12.forEach calls twice and has no loop.
            if (buckets(type) && (loops || frame.getMethodName().equals("forEach"))) walked(frame, method, locals, compiled, found);
            return loops;
        }
        if (!loops && !again) return false;
        for (Source source : method.sources(bci, again ? null : region)) {
            Object value = null;
            boolean live = source.slot < 0 || method.live(source.slot, bci);
            if (source.slot >= 0) {
                if (!live && compiled) {
                    if (!source.asks) continue;
                    if (source.last == null) {
                        source.last = List.of(new Table(null, "compiled code dropped what " + name(frame) + " takes from"));
                    }
                    found.addAll(source.last);
                    continue;
                }
                value = source.slot < locals.length ? locals[source.slot] : null;
            }
            if (source.field != null) value = source.read(value, type, frames);
            List<Table> held = new ArrayList<>();
            reach(value, held);
            if (!live) source.last = held;
            found.addAll(held);
        }
        return loops;
    }

    /** A JDK method that hands out the elements of its table without an iterator. */
    private static void walked(StackWalker.StackFrame frame, Method method, Object[] locals, boolean compiled,
            List<Table> found) throws Throwable {
        // A compiled KeySpliterator.forEachRemaining keeps the map and not `this`. What the method
        // calls for each element is its one argument, and can be a table itself.
        Object table = null;
        for (int slot = 0; slot < locals.length && table == null; slot++) {
            if (slot != 1 && (!compiled || method.live(slot, frame.getByteCodeIndex()))) table = owner(locals[slot]);
        }
        List<Table> held = new ArrayList<>();
        if (table != null) reach(table, held);
        // The second call of Set12.forEach needs `this` no more. The first one did.
        else held = method.last != null ? method.last
                : List.of(new Table(null, "compiled code dropped the table of " + name(frame)));
        method.last = held;
        found.addAll(held);
    }

    private static String name(StackWalker.StackFrame frame) {
        return frame.getClassName() + "." + frame.getMethodName() + frame.getDescriptor();
    }

    /** What a loop asks for its next element. */
    private static boolean cursor(Object value) {
        return value instanceof Iterator<?> || value instanceof Enumeration<?> || value instanceof Spliterator<?>
                || value != null && traverser(value);
    }

    /**
     * What walks a concurrent map's buckets: its iterators, its spliterators, its tasks and the one in
     * its `forEach`. Where that one was before a resize, a `TableStack`, has a table too.
     */
    private static boolean traverser(Object value) {
        Class<?> type = value.getClass();
        return type.getClassLoader() == null && type.getName().startsWith("java.util.concurrent.ConcurrentHashMap$")
                && getter(type, "tab") != null && getter(type, "baseIndex") != null;
    }

    /** The JDK classes whose own methods walk the buckets of their table. */
    private static boolean buckets(Class<?> type) {
        String name = type.getName();
        if (name.startsWith("java.util.ImmutableCollections$")) return SALTED.contains(name.split("\\$")[1]);
        int nested = name.indexOf('$');
        return switch (nested < 0 ? name : name.substring(0, nested)) {
            case "java.util.HashMap", "java.util.WeakHashMap", "java.util.IdentityHashMap", "java.util.Hashtable" -> true;
            default -> false;
        };
    }

    private static final java.util.Set<String> SALTED = java.util.Set.of("MapN", "SetN", "Set12");

    private static boolean table(Object value) {
        return value instanceof HashMap<?, ?> || value instanceof IdentityHashMap<?, ?>
                || value instanceof WeakHashMap<?, ?> || value instanceof Hashtable<?, ?>
                || value instanceof ConcurrentHashMap<?, ?> || value != null && salted(value);
    }

    private static boolean salted(Object value) {
        String name = value.getClass().getName();
        return name.startsWith("java.util.ImmutableCollections$") && SALTED.contains(name.substring(31));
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

    private static void reach(Object value, List<Table> to) throws Throwable { reach(value, new ArrayList<>(), to); }

    /** Looks at the tables that {@code value}, a collection or an iterator, is, wraps or walks. */
    private static void reach(Object value, List<Object> met, List<Table> to) throws Throwable {
        boolean cursor = cursor(value);
        if (!cursor && !(value instanceof Iterable<?>) && !(value instanceof Map<?, ?>)) return;
        for (Object one : met) if (one == value) return;
        met.add(value);
        // A linked map walks in insertion order whatever its hashes are.
        if (value instanceof LinkedHashMap<?, ?>) return;
        Class<?> type = value.getClass();
        String name = type.getName();
        // The game's collections are the host's.
        if (name.startsWith("decaf.rt.") || name.startsWith("net.minecraft.") || name.startsWith("com.mojang.")) return;
        if (value instanceof Properties) {
            reach(get(Properties.class, value, "map"), met, to);
            return;
        }
        if (table(value)) {
            to.add(look(value, null));
            return;
        }
        if (type.getClassLoader() != null) {
            for (Object held : held(type, value)) reach(held, met, to);
            return;
        }
        if (!cursor) {
            for (String field : new String[] { "map", "m", "c", "this$0" }) reach(get(type, value, field), met, to);
            return;
        }
        if (traverser(value)) {
            Object map = get(type, value, "map");
            to.add(look(map != null ? map : first(value), value));
            return;
        }
        // AbstractMap's key iterator belongs to the table and asks the entry iterator.
        int before = to.size();
        for (Object held : held(type, value)) if (cursor(held)) reach(held, met, to);
        if (to.size() == before) {
            Object owner = owner(value);
            if (owner != null) reach(owner, met, to);
        }
    }

    /** The buckets a traverser of a concurrent map started with. A resize takes it to others and back. */
    private static Object first(Object traverser) throws Throwable {
        Object tab = get(traverser.getClass(), traverser, "tab");
        for (Object s = get(traverser.getClass(), traverser, "stack"); s != null; s = get(s.getClass(), s, "next")) {
            tab = get(s.getClass(), s, "tab");
        }
        return tab;
    }

    /** The references in a value's own fields that can be read without loading a class of a mod. */
    private static List<Object> held(Class<?> type, Object value) throws Throwable {
        List<Object> held = new ArrayList<>();
        for (MethodHandle getter : HELD.get(type)) held.add((Object) getter.invokeExact(value));
        return held;
    }

    private static final ClassValue<List<MethodHandle>> HELD = new ClassValue<>() {
        @Override protected List<MethodHandle> computeValue(Class<?> type) {
            List<MethodHandle> all = new ArrayList<>();
            try {
                for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
                    if (!(c.getClassLoader() instanceof ModClassLoader)) {
                        for (var field : c.getDeclaredFields()) {
                            if (Modifier.isStatic(field.getModifiers()) || field.getType().isPrimitive()) continue;
                            all.add(access.lookup.unreflectGetter(field)
                                    .asType(MethodType.methodType(Object.class, Object.class)));
                        }
                        continue;
                    }
                    byte[] bytes = bytes(c);
                    if (bytes == null) throw new IllegalStateException("no bytecode for " + c.getName());
                    for (var field : ClassFile.of().parse(bytes).fields()) {
                        if ((field.flags().flagsMask() & ClassFile.ACC_STATIC) != 0) continue;
                        Class<?> of = loaded(field.fieldType().stringValue(), c);
                        if (of == null) continue;
                        all.add(access.lookup.findGetter(c, field.fieldName().stringValue(), of)
                                .asType(MethodType.methodType(Object.class, Object.class)));
                    }
                }
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
            return all;
        }
    };

    /** The class of a field's descriptor as {@code from} sees it, if it is one and is loaded. */
    private static Class<?> loaded(String descriptor, Class<?> from) {
        if (!descriptor.startsWith("L")) return null;
        String name = descriptor.substring(1, descriptor.length() - 1).replace('/', '.');
        try {
            if (from.getName().equals(name)) return from;
            if (from.getClassLoader() == null || name.startsWith("java.")) return Class.forName(name, false, null);
            return (Class<?>) access.loaded.invoke(from.getClassLoader(), name);
        } catch (Throwable none) {
            return null;
        }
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

    /**
     * What is known of {@code table} after a look at it. The buckets of a concurrent map stand for the
     * map where that is all there is. {@code traverser}: what walks a concurrent map, or null.
     */
    private static Table look(Object table, Object traverser) throws Throwable {
        Table known = null;
        Object buckets = table instanceof ConcurrentHashMap<?, ?> ? get(ConcurrentHashMap.class, table, "table") : null;
        for (int i = tables.size() - 1; i >= 0 && known == null; i--) {
            Table one = tables.get(i);
            if (one.is.refersTo(table) || buckets != null && one.is.refersTo(buckets)
                    || table instanceof Object[] && one.is.get() instanceof ConcurrentHashMap<?, ?> map
                    && get(ConcurrentHashMap.class, map, "table") == table) known = one;
        }
        if (known == null) {
            if (tables.size() >= purge) {
                tables.removeIf(one -> one.is.refersTo(null));
                purge = 2 * tables.size() + 64;
            }
            tables.add(known = new Table(table, null));
        }
        if (salted(table)) {
            int size = table instanceof Map<?, ?> map ? map.size() : ((Collection<?>) table).size();
            if (size > 1) {
                known.open = table instanceof Map<?, ?> ? "java.util.Map.of: salted per JVM" : "java.util.Set.of: salted per JVM";
            }
            return known;
        }
        if (table instanceof ConcurrentHashMap<?, ?> || table instanceof Object[]) {
            concurrent(known, traverser != null ? first(traverser) : buckets, traverser);
            return known;
        }
        Class<?> base = table instanceof HashMap<?, ?> ? HashMap.class
                : table instanceof WeakHashMap<?, ?> ? WeakHashMap.class
                : table instanceof Hashtable<?, ?> ? Hashtable.class : IdentityHashMap.class;
        // Every key that goes in or out counts one, and so does each time a Hashtable grows.
        int changes = (int) get(base, table, "modCount");
        if (known.changes != null && (int) known.changes == changes) return known;
        known.changes = changes;
        if (base == WeakHashMap.class) {
            // When its keys go is the collector's choice.
            if (changes > 1) known.open = "weak map: by identity hash, or what the collector left";
            return known;
        }
        int size = (int) get(base, table, base == Hashtable.class ? "count" : "size");
        known.keys = Math.max(known.keys, size);
        // Read the buckets, not a view: a mod's subclass can override every method.
        if (base == IdentityHashMap.class) {
            if (changes > 1 || size > 1) known.open = "identity map";
        } else {
            // A key that went is no longer seen, and which ones went first can be the order's choice.
            if (size != changes) known.open = LOST;
            else if (size > 0) scan((Object[]) get(base, table, "table"), known, null);
            if (known.open != LOST && known.why != null && known.keys > 1) known.open = known.why;
        }
        return known;
    }

    /**
     * A concurrent map does not count its changes. Every look reads the element at hand. All of the
     * table is read again after a share of it was handed out, so that a loop is not quadratic.
     */
    private static void concurrent(Table known, Object buckets, Object traverser) throws Throwable {
        if (known.open != null) return;
        boolean lost = false;
        Object at = null;
        if (traverser != null) {
            boolean removes = getter(traverser.getClass(), "lastReturned") != null;
            at = get(traverser.getClass(), traverser, removes ? "lastReturned" : "next");
            // Iterator.remove forgets the element.
            lost = removes && at == null;
            if (at != null) known.key(hashOf(at));
        }
        if (known.rest-- <= 0 || known.why != null) {
            int entries = buckets == null ? 0 : scan((Object[]) buckets, known, at);
            lost |= entries < known.entries || traverser != null && entries == 0;
            known.entries = entries;
            known.rest = entries / 8;
        }
        // One reason: which of the two is seen first can differ.
        if (lost || known.why != null && known.keys > 1) known.open = "concurrent map: by identity hash, or entries it lost";
    }

    /** The fields of a table's nodes. */
    private record Node(MethodHandle key, MethodHandle next, MethodHandle hash, boolean tree) {}

    private static final ClassValue<Node> NODES = new ClassValue<>() {
        @Override protected Node computeValue(Class<?> type) {
            return new Node(getter(type, "key"), getter(type, "next"), getter(type, "hash"),
                    type.getName().endsWith("$TreeNode"));
        }
    };

    private static String hashOf(Object node) throws Throwable {
        Node fields = NODES.get(node.getClass());
        Object key = fields.key == null ? null : (Object) fields.key.invokeExact(node);
        return key == null || key instanceof String ? null : identity(key, 0);
    }

    /** Reads every key. {@code at} is an element that counts, also when it is gone. Answers the entries. */
    private static int scan(Object[] buckets, Table known, Object at) throws Throwable {
        int entries = 0;
        boolean met = at == null;
        Object moved = null;
        for (Object node : buckets) {
            if (node == null) continue;
            String name = node.getClass().getName();
            if (name.endsWith("$TreeBin")) node = get(node.getClass(), node, "first");
            // A bucket that a resize has moved. All of the new table is read, once.
            if (name.endsWith("$ForwardingNode")) {
                moved = get(node.getClass(), node, "nextTable");
                continue;
            }
            List<Object> hashes = null;
            while (node != null) {
                Node fields = NODES.get(node.getClass());
                entries++;
                met |= node == at;
                String one = hashOf(node);
                if (fields.tree && one == null && !((Object) fields.key.invokeExact(node) instanceof Comparable<?>)) {
                    // HashMap.tieBreakOrder asks for their identity hashes.
                    if (hashes == null) hashes = new ArrayList<>();
                    Object hash = (Object) fields.hash.invokeExact(node);
                    if (hashes.contains(hash)) one = "tree bucket of keys with one hash";
                    hashes.add(hash);
                }
                known.key(one);
                node = (Object) fields.next.invokeExact(node);
            }
        }
        // A key can be in both.
        if (moved != null) entries = Math.max(entries, scan((Object[]) moved, known, null));
        known.keys = Math.max(known.keys, met ? entries : entries + 1);
        return entries;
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
        // A MathContext asks its rounding mode, an enum.
        return name.startsWith("java.time.") || name.startsWith("java.math.Big") || name.startsWith("sun.nio.fs.")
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

    /** Where a method gets a collection or iterator from: a local, a field of one, or a static field. */
    private static final class Source {
        final int slot;
        final String owner;
        final String field;
        final String descriptor;
        /** Whether the code asks it as an iterator or collection, and not only passes it on. */
        boolean asks;
        /** The tables behind a local that is dead here, when a frame last showed it. */
        List<Table> last;
        private MethodHandle getter;
        private Class<?> holder;

        Source(int slot, FieldInstruction from) {
            this.slot = slot;
            owner = from == null ? null : from.owner().asInternalName();
            field = from == null ? null : from.name().stringValue();
            descriptor = from == null ? null : from.type().stringValue();
        }

        boolean same(Source other) {
            return slot == other.slot && java.util.Objects.equals(owner, other.owner)
                    && java.util.Objects.equals(field, other.field);
        }

        /** The field's value, or null when no code can have read it: its class is not there yet. */
        Object read(Object from, Class<?> in, List<StackWalker.StackFrame> frames) throws Throwable {
            if (owner.startsWith("net/minecraft/") || owner.startsWith("com/mojang/") || owner.startsWith("decaf/rt/")) {
                return null;
            }
            if (getter == null) {
                Class<?> declares = loaded("L" + owner + ";", in);
                Class<?> of = loaded(descriptor, in);
                if (declares == null || of == null) return null;
                holder = declares;
                getter = slot < 0 ? access.lookup.findStaticGetter(declares, field, of)
                        : access.lookup.findGetter(declares, field, of).asType(MethodType.methodType(Object.class, Object.class));
                if (slot < 0) {
                    holder = access.lookup.revealDirect(getter).getDeclaringClass();
                    // Its own initializer can be what runs.
                    Class<?> uses = holder;
                    if ((boolean) access.uninitialized.invokeExact(uses)
                            && frames.stream().noneMatch(frame -> frame.getDeclaringClass() == uses)) {
                        getter = null;
                        return null;
                    }
                    getter = getter.asType(MethodType.methodType(Object.class));
                }
            }
            if (slot < 0) return (Object) getter.invokeExact();
            // Another variable can have the slot now.
            return !holder.isInstance(from) ? null : (Object) getter.invokeExact(from);
        }
    }

    /** What a method does with its locals and with the collections it names, by instruction. */
    private static final class Method {
        final boolean isStatic;
        /** The tables that a JDK method was last seen to walk. */
        List<Table> last;
        private final Instruction[] code;
        private final int[] at;
        /** What can run next, handlers included, and how many of these take the stack along. */
        private final int[][] next;
        private final int[] flows;
        private final int[][] before;
        /** Calls of the method by itself: its start runs again. */
        private final BitSet recurses = new BitSet();
        private final Map<Integer, BitSet> regions = new HashMap<>();
        private final Map<Long, Boolean> live = new HashMap<>();
        private final Map<Integer, List<Source>> sources = new HashMap<>();
        private List<Source> all;
        private BitSet asked;

        Method(boolean isStatic, CodeAttribute body, String self) {
            this.isStatic = isStatic;
            List<Instruction> all = new ArrayList<>();
            for (var element : (CodeModel) body) if (element instanceof Instruction one) all.add(one);
            code = all.toArray(Instruction[]::new);
            int n = code.length;
            at = new int[n];
            for (int i = 1; i < n; i++) at[i] = at[i - 1] + code[i - 1].sizeInBytes();
            next = new int[n][];
            flows = new int[n];
            List<BitSet> handlers = new ArrayList<>();
            for (int i = 0; i < n; i++) handlers.add(new BitSet());
            for (var caught : body.exceptionHandlers()) {
                int handler = index(body.labelToBci(caught.handler()));
                int end = body.labelToBci(caught.tryEnd());
                for (int i = index(body.labelToBci(caught.tryStart())); i < n && at[i] < end; i++) handlers.get(i).set(handler);
            }
            int[] count = new int[n + 1];
            for (int i = 0; i < n; i++) {
                var to = new ArrayList<Integer>();
                boolean falls = true;
                switch (code[i]) {
                    case ReturnInstruction _, ThrowInstruction _, DiscontinuedInstruction.RetInstruction _ -> falls = false;
                    // A subroutine comes back behind the call of it.
                    case DiscontinuedInstruction.JsrInstruction call -> to.add(body.labelToBci(call.target()));
                    case BranchInstruction branch -> {
                        to.add(body.labelToBci(branch.target()));
                        falls = branch.opcode() != Opcode.GOTO && branch.opcode() != Opcode.GOTO_W;
                    }
                    case LookupSwitchInstruction table -> {
                        falls = false;
                        to.add(body.labelToBci(table.defaultTarget()));
                        for (SwitchCase c : table.cases()) to.add(body.labelToBci(c.target()));
                    }
                    case TableSwitchInstruction table -> {
                        falls = false;
                        to.add(body.labelToBci(table.defaultTarget()));
                        for (SwitchCase c : table.cases()) to.add(body.labelToBci(c.target()));
                    }
                    case InvokeInstruction call when (call.owner().asInternalName() + "." + call.name().stringValue()
                            + call.type().stringValue()).equals(self) -> recurses.set(i);
                    default -> { }
                }
                to.replaceAll(this::index);
                if (falls && i + 1 < n) to.add(i + 1);
                flows[i] = to.size();
                handlers.get(i).stream().forEach(to::add);
                next[i] = to.stream().mapToInt(one -> one).toArray();
                for (int one : next[i]) count[one]++;
                if (recurses.get(i)) count[0]++;
            }
            before = new int[n][];
            for (int i = 0; i < n; i++) before[i] = new int[count[i]];
            for (int i = 0; i < n; i++) {
                for (int one : next[i]) before[one][--count[one]] = i;
                if (recurses.get(i)) before[0][--count[0]] = i;
            }
        }

        private int index(int bci) {
            int index = java.util.Arrays.binarySearch(at, bci);
            if (index < 0) throw new IllegalStateException("no instruction at " + bci);
            return index;
        }

        /** What can run between two visits of the call at {@code bci}: empty outside a loop. */
        BitSet region(int bci) {
            return regions.computeIfAbsent(index(bci), call -> {
                var after = new BitSet();
                var todo = new ArrayDeque<Integer>();
                todo.add(call);
                boolean first = true;
                while (!todo.isEmpty()) {
                    int i = todo.pop();
                    if (!first && after.get(i)) continue;
                    if (!first) after.set(i);
                    first = false;
                    for (int one : next[i]) if (!after.get(one)) todo.push(one);
                    if (recurses.get(i)) todo.push(0);
                }
                if (!after.get(call)) return new BitSet();
                var back = new BitSet();
                todo.add(call);
                while (!todo.isEmpty()) {
                    int i = todo.pop();
                    if (back.get(i)) continue;
                    back.set(i);
                    for (int one : before[i]) todo.push(one);
                }
                after.and(back);
                return after;
            });
        }

        /** Whether a local is read after the call at {@code bci} before it is written. */
        boolean live(int slot, int bci) {
            int call = index(bci);
            return live.computeIfAbsent((long) slot << 32 | call, key -> {
                var done = new BitSet();
                var todo = new ArrayDeque<Integer>();
                for (int one : next[call]) todo.push(one);
                while (!todo.isEmpty()) {
                    int i = todo.pop();
                    if (done.get(i)) continue;
                    done.set(i);
                    if (code[i] instanceof LoadInstruction load && load.slot() == slot
                            || code[i] instanceof IncrementInstruction step && step.slot() == slot) return true;
                    if (code[i] instanceof StoreInstruction store && store.slot() == slot) continue;
                    for (int one : next[i]) todo.push(one);
                }
                return false;
            });
        }

        /** Whether the code asks what is in {@code slot} for elements somewhere. */
        boolean asks(int slot) {
            if (asked == null) {
                asked = new BitSet();
                for (Source one : sources(0, null)) if (one.asks && one.field == null) asked.set(one.slot);
            }
            return asked.get(slot);
        }

        /** The collections {@code region} takes from or passes on, or those of the whole method. */
        List<Source> sources(int bci, BitSet region) {
            if (region != null) return sources.computeIfAbsent(index(bci), key -> find(region));
            if (all == null) all = find(null);
            return all;
        }

        private List<Source> find(BitSet region) {
            List<Source> found = new ArrayList<>();
            for (int i = 0; i < code.length; i++) {
                if (region != null && !region.get(i)) continue;
                Instruction from = i == 0 ? null : code[i - 1];
                Source source = switch (code[i]) {
                    case LoadInstruction load when load.typeKind() == TypeKind.REFERENCE -> new Source(load.slot(), null);
                    case FieldInstruction get when get.opcode() == Opcode.GETSTATIC -> new Source(-1, get);
                    case FieldInstruction get when get.opcode() == Opcode.GETFIELD
                            && from instanceof LoadInstruction load -> new Source(load.slot(), get);
                    default -> null;
                };
                if (source == null || source.field != null && !source.descriptor.startsWith("L")) continue;
                if (!takes(i, region, new BitSet(), source)) continue;
                Source known = null;
                for (Source one : found) if (one.same(source)) known = one;
                if (known == null) found.add(source);
                else known.asks |= source.asks;
            }
            return found;
        }

        /** Whether the value that instruction {@code from} pushes goes anywhere but into {@link #PLAIN} calls. */
        private boolean takes(int from, BitSet region, BitSet copies, Source source) {
            boolean takes = false;
            var done = new java.util.HashSet<Long>();
            var todo = new ArrayDeque<Long>();
            for (int k = 0; k < flows[from]; k++) todo.push((long) next[from][k] << 32);
            while (!todo.isEmpty()) {
                long state = todo.pop();
                int i = (int) (state >> 32);
                // The stack above the value, in slots.
                int above = (int) state;
                if (region != null && !region.get(i) || !done.add(state)) continue;
                int[] effect = effect(code[i]);
                int after = above - effect[0] + effect[1];
                if (above < effect[0]) {
                    // How deep the value lies after the instruction, if it is still there.
                    int kept = -1;
                    switch (code[i]) {
                        case InvokeInstruction call -> takes |= given(call.typeSymbol(), above,
                                call.opcode() == Opcode.INVOKESTATIC ? null : call, source);
                        case InvokeDynamicInstruction call -> takes |= given(call.typeSymbol(), above, null, source);
                        case FieldInstruction put -> takes |= above == 0
                                && (put.opcode() == Opcode.PUTFIELD || put.opcode() == Opcode.PUTSTATIC);
                        case ArrayStoreInstruction _ -> takes |= above == 0;
                        // A copy is what is done with it.
                        case StoreInstruction store when !copies.get(store.slot()) -> {
                            copies.set(store.slot());
                            for (int k = 0; k < code.length; k++) {
                                if ((region == null || region.get(k)) && code[k] instanceof LoadInstruction load
                                        && load.slot() == store.slot()) takes |= takes(k, region, copies, source);
                            }
                        }
                        default -> {
                            switch (code[i].opcode()) {
                                case CHECKCAST -> kept = 0;
                                case DUP -> {
                                    todo.push((long) next[i][0] << 32);
                                    kept = 1;
                                }
                                case SWAP, DUP_X1, DUP_X2, DUP2, DUP2_X1, DUP2_X2 -> takes = true;
                                default -> { }
                            }
                        }
                    }
                    if (kept < 0) continue;
                    after = kept;
                }
                for (int k = 0; k < flows[i]; k++) todo.push((long) next[i][k] << 32 | after);
            }
            return takes;
        }

        /** Whether a call takes from its argument or receiver with {@code above} slots over it. */
        private static boolean given(MethodTypeDesc type, int above, InvokeInstruction receiver, Source source) {
            for (int k = type.parameterCount() - 1; k >= 0; k--) {
                above -= slots(type.parameterType(k));
                if (above < 0) {
                    String of = type.parameterType(k).descriptorString();
                    source.asks |= of.startsWith("L") && asks(of.substring(1, of.length() - 1));
                    return true;
                }
            }
            if (receiver == null) return true;
            String owner = receiver.owner().asInternalName();
            if (owner.startsWith("java/") && PLAIN.contains(receiver.name().stringValue())) return false;
            source.asks |= asks(owner);
            return true;
        }

        /** Whether a type, by its name, is one of the JDK's that can hand out a hash table's elements. */
        private static boolean asks(String type) {
            if (!type.startsWith("java/util/") && !type.equals("java/lang/Iterable")) return false;
            String name = type.substring(type.lastIndexOf('/') + 1);
            // Not HashMap$TreeNode.
            String own = name.substring(name.lastIndexOf('$') + 1);
            for (String part : new String[] { "Itera", "Itr", "Spliterator", "Enumerat", "Traverser", "Set", "Map", "Collection",
                    "Hashtable" }) {
                if (own.contains(part)) return true;
            }
            return false;
        }

        private static int slots(ClassDesc type) { return TypeKind.from(type).slotSize(); }

        private static int slots(MethodTypeDesc type) {
            int slots = 0;
            for (ClassDesc one : type.parameterList()) slots += slots(one);
            return slots;
        }

        /** The slots an instruction takes from the stack and puts on it. */
        private static int[] effect(Instruction instruction) {
            int pops = 0;
            int pushes = 0;
            switch (instruction) {
                case LoadInstruction load -> pushes = load.typeKind().slotSize();
                case StoreInstruction store -> pops = store.typeKind().slotSize();
                case ConstantInstruction constant -> pushes = constant.typeKind().slotSize();
                case FieldInstruction field -> {
                    int slots = slots(field.typeSymbol());
                    switch (field.opcode()) {
                        case GETSTATIC -> pushes = slots;
                        case PUTSTATIC -> pops = slots;
                        case GETFIELD -> { pops = 1; pushes = slots; }
                        default -> pops = 1 + slots;
                    }
                }
                case InvokeInstruction call -> {
                    pops = slots(call.typeSymbol()) + (call.opcode() == Opcode.INVOKESTATIC ? 0 : 1);
                    pushes = slots(call.typeSymbol().returnType());
                }
                case InvokeDynamicInstruction call -> {
                    pops = slots(call.typeSymbol());
                    pushes = slots(call.typeSymbol().returnType());
                }
                case NewObjectInstruction _ -> pushes = 1;
                case NewMultiArrayInstruction array -> { pops = array.dimensions(); pushes = 1; }
                case ArrayLoadInstruction load -> { pops = 2; pushes = load.typeKind().slotSize(); }
                case ArrayStoreInstruction store -> pops = 2 + store.typeKind().slotSize();
                case ConvertInstruction convert -> {
                    pops = convert.fromType().slotSize();
                    pushes = convert.toType().slotSize();
                }
                case OperatorInstruction operator -> {
                    int slots = operator.typeKind().slotSize();
                    switch (operator.opcode()) {
                        case ARRAYLENGTH -> { pops = 1; pushes = 1; }
                        case INEG, LNEG, FNEG, DNEG -> { pops = slots; pushes = slots; }
                        case ISHL, ISHR, IUSHR, LSHL, LSHR, LUSHR -> { pops = slots + 1; pushes = slots; }
                        case LCMP, FCMPL, FCMPG, DCMPL, DCMPG -> { pops = 2 * slots; pushes = 1; }
                        default -> { pops = 2 * slots; pushes = slots; }
                    }
                }
                case ReturnInstruction out -> pops = out.typeKind().slotSize();
                case ThrowInstruction _, MonitorInstruction _, LookupSwitchInstruction _, TableSwitchInstruction _ -> pops = 1;
                case BranchInstruction branch -> pops = switch (branch.opcode()) {
                    case GOTO, GOTO_W -> 0;
                    case IF_ACMPEQ, IF_ACMPNE, IF_ICMPEQ, IF_ICMPNE, IF_ICMPLT, IF_ICMPGE, IF_ICMPGT, IF_ICMPLE -> 2;
                    default -> 1;
                };
                case DiscontinuedInstruction.JsrInstruction _ -> pushes = 1;
                default -> {
                    switch (instruction.opcode()) {
                        case POP -> pops = 1;
                        case POP2 -> pops = 2;
                        case DUP -> { pops = 1; pushes = 2; }
                        case DUP_X1 -> { pops = 2; pushes = 3; }
                        case DUP_X2 -> { pops = 3; pushes = 4; }
                        case DUP2 -> { pops = 2; pushes = 4; }
                        case DUP2_X1 -> { pops = 3; pushes = 5; }
                        case DUP2_X2 -> { pops = 4; pushes = 6; }
                        case SWAP -> { pops = 2; pushes = 2; }
                        // A new array of a length, and the type checks.
                        case NEWARRAY, ANEWARRAY, CHECKCAST, INSTANCEOF -> { pops = 1; pushes = 1; }
                        default -> { }
                    }
                }
            }
            return new int[] { pops, pushes };
        }
    }

    private static final ClassValue<Map<String, Optional<Method>>> METHODS = new ClassValue<>() {
        @Override protected Map<String, Optional<Method>> computeValue(Class<?> type) { return new HashMap<>(); }
    };

    /** The bytecode a frame runs, or null when it is not at hand. */
    private static Method method(StackWalker.StackFrame frame) {
        Class<?> type = frame.getDeclaringClass();
        return METHODS.get(type).computeIfAbsent(frame.getMethodName() + frame.getDescriptor(), key -> {
            byte[] bytes = bytes(type);
            if (bytes == null) return Optional.empty();
            for (MethodModel method : ClassFile.of().parse(bytes).methods()) {
                if (key.equals(method.methodName().stringValue() + method.methodType().stringValue())
                        && method.code().orElse(null) instanceof CodeAttribute code) {
                    return Optional.of(new Method((method.flags().flagsMask() & ClassFile.ACC_STATIC) != 0, code,
                            type.getName().replace('.', '/') + "." + key));
                }
            }
            return Optional.empty();
        }).orElse(null);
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
