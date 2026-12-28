package decaf.rt.sandbox;

import decaf.rt.ModClassLoader;
import java.io.InputStream;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.attribute.StackMapFrameInfo;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.IncrementInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.SwitchCase;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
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
 * <p>The bridge asks after a call that registered something. The live frames of the thread are read
 * ({@code java.lang.LiveStackFrame}), so mod code runs unchanged. There are two kinds of loop:
 * <ul>
 *   <li><b>One that asks an iterator</b>, enumeration or spliterator of the JDK. The loop is that
 *       object, on any thread and for as long as the object lives. A frame is inside it when it holds
 *       the object in a local, and control can go from the call it is in to an instruction that reads
 *       the local and back to the call, with nothing stored in the local on the way. A step ends when
 *       the object moves.</li>
 *   <li><b>A JDK method that walks the buckets with its own locals</b> ({@code HashMap.forEach}).
 *       No object stands for the call. The loop is the table, the method, the locals the method does
 *       not write in its loop (what it calls for each element is one) and the call sites and live
 *       locals of every frame below it. The steps are the elements, not the visits to them.</li>
 * </ul>
 *
 * <p>A suspended frame cannot change its locals, so one call of the second kind is never taken for
 * two. What the objects in those locals hold can change, so it is not compared. Two calls can be
 * taken for one, when a caller repeats the call and shows no difference: they are one loop until the
 * thread registers something outside it. The rows of one element keep their order, which holds for
 * two calls as well, and the rows of two elements have none, which is too little and never too much.
 * No bucket index decides it, so each launch finds the same loops and steps.
 *
 * <p>Objects are held by weak references and compared by identity. A collected one is equal to
 * nothing. No identity hash is drawn. Only locals the bytecode still reads are compared, since a
 * compiled frame drops the others.
 *
 * <p>What cannot be read is thrown, never answered: the caller then knows of no order.
 *
 * <p>Not recognized, so no answer is not a proof of an order:
 * <ul>
 *   <li>an order made before the loop: a list, a linked map or a shared hash bucket filled from an
 *       unordered loop, {@code toArray()}, {@code List.copyOf}, {@code toList()}, the ties of a
 *       sort, what a {@code flatMap} took from an unordered set behind {@code stream().iterator()}</li>
 *   <li>an iterator asked outside a loop, or held in a field or by a mod's own iterator</li>
 *   <li>the hash tables of other libraries</li>
 *   <li>the halves of a split spliterator, which are two loops, and a thread started for each
 *       element, which is in none</li>
 * </ul>
 */
public final class HashOrder {
    private HashOrder() {}

    /** The JDK's own methods that hand each element of their receiver to someone. */
    private static boolean loops(String method) {
        return switch (method) {
            case "forEach", "forEachRemaining", "tryAdvance", "replaceAll", "removeIf" -> true;
            default -> false;
        };
    }

    /** {@code hides}: whether the VM has a compiler that takes objects apart. C1 does not. */
    private record Access(MethodHandles.Lookup lookup, StackWalker walker, MethodHandle locals, MethodHandle mode,
            boolean hides) {}

    private static Access access;
    private static final Map<String, Optional<MethodHandle>> FIELDS = new HashMap<>();
    private static int made;

    /** A loop with no fixed order. */
    private static final class Loop {
        final int id = made++;
        final String why;
        /** The iterator, or null for a walk of the buckets. */
        final WeakReference<Object> cursor;
        /** What tells a walk of the buckets from another: {@link #activation}. */
        final WeakReference<Object> table;
        final Object[] activation;
        /** The step of the last look, and where the loop stood in it. */
        int step;
        Object[] at;
        /** Every element a walk of the buckets was seen at, by the numbers among its locals. */
        final Map<List<Object>, List<Map.Entry<Object[], Integer>>> visited = new HashMap<>();
        int elements;

        Loop(String why, Object cursor, Object table, Object[] activation) {
            this.why = why;
            this.cursor = cursor == null ? null : new WeakReference<>(cursor);
            this.table = table == null ? null : new WeakReference<>(table);
            this.activation = activation;
        }

        /** An iterator never stands in one place twice. */
        void moved(Object[] now) {
            if (at != null && same(at, now)) return;
            if (at != null) step++;
            at = now;
        }

        void visits(Object[] now) {
            if (at != null && same(at, now)) return;
            at = now;
            List<Object> numbers = new ArrayList<>();
            for (Object one : now) if (one instanceof Long) numbers.add(one);
            var alike = visited.computeIfAbsent(numbers, key -> new ArrayList<>());
            for (var one : alike) {
                if (same(one.getKey(), now)) {
                    step = one.getValue();
                    return;
                }
            }
            step = elements++;
            alike.add(Map.entry(now, step));
        }
    }

    /** The loops over the buckets each thread was in when it last registered. */
    private static final ThreadLocal<List<Loop>> OPEN = ThreadLocal.withInitial(List::of);

    /** The loops that ask an iterator, while it is alive: it can be asked again much later. */
    private static final List<Loop> CURSORS = new ArrayList<>();

    /**
     * The loops with no fixed order this thread is in, outermost first, one a line as
     * {@code loop\tstep\treason}, or null. Two registrations with the same loop and step were made
     * for one element of it.
     *
     * @param trusted the JDK's own lookup, which the bridge reads through JNI. The package stays
     *     closed to mods, as it is in the game.
     */
    public static synchronized String observe(MethodHandles.Lookup trusted) throws Throwable {
        if (access == null) access = access(trusted);
        // After an error the loops of the last look stay: this thread can still be in them.
        List<Loop> now = loops(access.walker.walk(stream -> stream.toList()), OPEN.get());
        if (now.isEmpty()) {
            OPEN.remove();
            return null;
        }
        OPEN.set(now);
        var out = new StringBuilder();
        for (Loop loop : now) {
            if (!out.isEmpty()) out.append('\n');
            out.append(loop.id).append('\t').append(loop.step).append('\t').append(loop.why);
        }
        return out.toString();
    }

    private static Access access(MethodHandles.Lookup trusted) throws Throwable {
        Class<?> live = Class.forName("java.lang.LiveStackFrame");
        var walker = (StackWalker) trusted.findStatic(live, "getStackWalker",
                MethodType.methodType(StackWalker.class, java.util.Set.class))
                .invoke((java.util.Set<?>) EnumSet.of(StackWalker.Option.RETAIN_CLASS_REFERENCE));
        // The VM's own text. System.getProperty is the mods', who can write it.
        String vm = (String) trusted.findStatic(Class.forName("jdk.internal.misc.VM"), "getSavedProperty",
                MethodType.methodType(String.class, String.class)).invokeExact("java.vm.info");
        return new Access(trusted, walker, trusted.findVirtual(live, "getLocals",
                MethodType.methodType(Object[].class))
                .asType(MethodType.methodType(Object[].class, Object.class)),
                trusted.findGetter(Class.forName("java.lang.LiveStackFrameInfo"), "mode", int.class)
                .asType(MethodType.methodType(int.class, Object.class)),
                vm == null || !vm.contains("emulated-client") && !vm.contains("interpreted mode"));
    }

    /** Every loop with no fixed order the frames are in, outermost first. */
    private static List<Loop> loops(List<StackWalker.StackFrame> frames, List<Loop> before) throws Throwable {
        List<Loop> loops = new ArrayList<>();
        // The JDK passes one iterator down through several frames.
        List<Object> met = new ArrayList<>();
        for (int i = frames.size() - 1; i >= 0; i--) {
            StackWalker.StackFrame frame = frames.get(i);
            Class<?> type = frame.getDeclaringClass();
            // Decaf's own loops are not the game's.
            if (type.getName().startsWith("decaf.rt.") || frame.isNativeMethod()) continue;
            boolean jdk = type.getClassLoader() == null;
            boolean hands = jdk && loops(frame.getMethodName());
            Object[] locals = locals(frame);
            if (hands && buckets(type) && !frame.getMethodName().equals("tryAdvance")) {
                Loop loop = walk(frames, i, locals, before);
                if (loop != null) loops.add(loop);
                continue;
            }
            List<Map.Entry<Integer, Loop>> here = new ArrayList<>();
            boolean hidden = access.hides && compiled(frame);
            for (int slot = 0; slot < locals.length; slot++) {
                Object local = locals[slot];
                if (local == null && hidden) {
                    // C2 may take an iterator apart and keep its fields in registers. The slot then
                    // shows null, where a slot no longer needed shows a zero.
                    Code code = code(frame);
                    int bci = frame.getByteCodeIndex();
                    if (code.region(slot, bci) > 0 && code.asks(slot, bci)
                            || hands && slot == 0 && asks(type.getName()) && code.live(slot, bci)) {
                        throw new IllegalStateException("compiled code hides the iterator of " + name(frame));
                    }
                }
                if (local == null || !cursor(local)) continue;
                List<Walk> asked = new ArrayList<>();
                walks(local, 0, asked);
                if (asked.isEmpty()) continue;
                int length = code(frame).region(slot, frame.getByteCodeIndex());
                // A step that is a call of its own can be repeated by any caller.
                if (length == 0 && !(hands && slot == 0)) continue;
                for (Walk walk : asked) {
                    if (met.stream().anyMatch(one -> one == walk.cursor)) continue;
                    met.add(walk.cursor);
                    Loop loop = asked(walk);
                    if (loop != null) here.add(Map.entry(-length, loop));
                }
            }
            // Of two loops in one method the longer holds the other.
            here.sort(Map.Entry.comparingByKey());
            here.forEach(entry -> loops.add(entry.getValue()));
            if (hands && frame.getMethodName().equals("tryAdvance") && compiled(frame) && wraps(type)
                    && !cursor(locals.length == 0 ? null : locals[0])) {
                // It no longer needs what it wraps, and says nothing about it. Its caller may.
                boolean held = false;
                for (var under : frames.subList(i + 1, frames.size())) {
                    if (under.isNativeMethod()) continue;
                    for (Object local : locals(under)) held |= local != null && holds(local, type, 0);
                }
                if (!held) throw new IllegalStateException("compiled code hides the iterator of " + name(frame));
            }
        }
        return loops;
    }

    /** The loop that asks {@code walk}'s iterator, or null when the order is fixed. */
    private static Loop asked(Walk walk) throws Throwable {
        Loop loop = null;
        for (int i = CURSORS.size() - 1; i >= 0 && loop == null; i--) {
            // One look at the table is enough: what it handed out so far had no fixed order.
            if (CURSORS.get(i).cursor.refersTo(walk.cursor)) loop = CURSORS.get(i);
        }
        if (loop == null) {
            String why = unordered(walk.table);
            if (why == null) return null;
            CURSORS.removeIf(one -> one.cursor.refersTo(null));
            CURSORS.add(loop = new Loop(why, walk.cursor, null, null));
        }
        loop.moved(walk.at);
        return loop;
    }

    /** The loop that frame {@code i}, a JDK method that walks the buckets, is, or null when the order is fixed. */
    private static Loop walk(List<StackWalker.StackFrame> frames, int i, Object[] locals, List<Loop> before)
            throws Throwable {
        StackWalker.StackFrame frame = frames.get(i);
        // A compiled KeySpliterator.forEachRemaining keeps the map and not `this`. What the method
        // calls for each element is its one argument, and can be a table itself.
        Object table = locals.length == 0 ? null : owner(locals[0]);
        for (int slot = 2; slot < locals.length && table == null; slot++) table = owner(locals[slot]);
        if (table == null) throw new IllegalStateException("no table in " + name(frame));
        boolean known = false;
        for (Loop loop : before) known |= loop.cursor == null && loop.table.refersTo(table);
        String why = unordered(table);
        if (why == null && !known) return null;

        Code code = code(frame);
        int bci = frame.getByteCodeIndex();
        BitSet writes = code.writes(bci);
        boolean hidden = access.hides && compiled(frame);
        List<Object> same = new ArrayList<>(List.of(name(frame)));
        List<Object> at = new ArrayList<>();
        for (Local local : code.live(bci)) {
            boolean fixed = !writes.get(local.slot);
            // A node is in its table, so no compiler hides it: a null is the end of a bucket.
            Object value = value(locals, local, fixed && hidden);
            if (value == HIDDEN && !fixed) throw new IllegalStateException("no place in " + name(frame));
            (fixed ? same : at).add(value);
        }
        if (at.isEmpty()) throw new IllegalStateException("no element in " + name(frame));
        for (var under : frames.subList(i + 1, frames.size())) {
            same.add(name(under));
            same.add((long) under.getByteCodeIndex());
            // Without its bytecode a frame tells two calls apart by the call site only.
            Code its = under.isNativeMethod() || under.getClassName().startsWith("decaf.rt.") ? null : find(under);
            if (its == null) continue;
            Object[] held = locals(under);
            hidden = access.hides && compiled(under);
            for (Local local : its.live(under.getByteCodeIndex())) same.add(value(held, local, hidden));
        }
        Object[] activation = same.toArray();
        Loop loop = null;
        for (Loop one : before) {
            if (one.cursor == null && one.table.refersTo(table) && same(one.activation, activation)) loop = one;
        }
        if (loop == null) {
            if (why == null) return null;
            loop = new Loop(why, null, table, activation);
        }
        loop.visits(at.toArray());
        return loop;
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

    /** A local the frame does not show. It is equal to any other: two calls are then one loop. */
    private static final Object HIDDEN = new Object();

    /**
     * A live local, to compare later: an object by identity and without keeping it, or a number.
     * {@code hidden}: a null can be an object that compiled code took apart.
     */
    private static Object value(Object[] locals, Local local, boolean hidden) {
        // A long is in the second of its two slots.
        int slot = local.slot + (local.kind.slotSize() - 1);
        Object value = slot < locals.length ? locals[slot] : null;
        boolean number = value != null && value.getClass().getName().startsWith("java.lang.LiveStackFrameInfo$");
        if (local.kind == TypeKind.REFERENCE) {
            return number || value == null && hidden ? HIDDEN : value == null ? "" : new WeakReference<>(value);
        }
        if (!number) return HIDDEN;
        long bits = Long.parseLong(value.toString());
        // The interpreter's slot is 64 bits wide and an int sets the low half only.
        return local.kind.slotSize() == 2 ? bits : (Object) (long) (int) bits;
    }

    /** Values to compare later: objects by identity and without keeping them. */
    private static Object weak(Object value) { return value == null ? "" : new WeakReference<>(value); }

    private static boolean same(Object[] a, Object[] b) {
        if (a.length != b.length) return false;
        for (int i = 0; i < a.length; i++) {
            if (a[i] == HIDDEN || b[i] == HIDDEN) continue;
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

    /** Whether a type is one that {@link #cursor} looks for, by its name: it may not be loaded. */
    private static boolean asks(String type) {
        String simple = type.substring(Math.max(type.lastIndexOf('/'), type.lastIndexOf('.')) + 1);
        return simple.contains("Iterator") || simple.contains("Spliterator") || simple.contains("Enumerat")
                || simple.endsWith("Traverser");
    }

    /** Whether a JDK class hands out what another iterator gives it. */
    private static boolean wraps(Class<?> type) {
        for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
            for (var field : c.getDeclaredFields()) {
                if (Iterator.class.isAssignableFrom(field.getType())
                        || Spliterator.class.isAssignableFrom(field.getType())) return true;
            }
        }
        return false;
    }

    /** An iterator over a hash table, the table, and where it stands. */
    private record Walk(Object cursor, Object table, Object[] at) {}

    /** What a loop asks for its next element. */
    private static boolean cursor(Object local) {
        return local instanceof Iterator<?> || local instanceof Enumeration<?> || local instanceof Spliterator<?>
                || traverser(local);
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

    /**
     * The JDK's hash table iterators that {@code value} is or wraps. One that asks several in turn, as
     * {@code Stream.concat} does, is in a loop of each: which of them moved is seen.
     */
    private static void walks(Object value, int depth, List<Walk> all) throws Throwable {
        Class<?> type = value.getClass();
        String name = type.getName();
        // A mod's own iterator is not read: its fields may name classes that are not loaded.
        if (depth == 6 || type.getClassLoader() instanceof ModClassLoader || name.startsWith("decaf.rt.")) return;
        boolean jdk = type.getClassLoader() == null;
        if (jdk && name.startsWith("java.util.stream.") && sorted(value)) return;
        // AbstractMap's key iterator belongs to the table and asks the entry iterator.
        int before = all.size();
        for (Object held : held(type, value)) {
            if (held != null && held != value && cursor(held)) walks(held, depth + 1, all);
        }
        if (!jdk || all.size() > before) return;
        // Its buckets stand for a concurrent map: that is all a compiled `forEach` keeps of it.
        Object table = traverser(value) ? get(type, value, "tab") : owner(value);
        if (table == null) return;
        // The tasks of one `forEach(parallelism, ...)` share its elements out: they are one loop.
        all.add(new Walk(name.endsWith("Task") ? table : value, table, position(type, value)));
    }

    /**
     * Where a hash table's iterator stands. {@code next} moves with every element and with nothing
     * else. The iterators without it are compared whole, so a {@code remove()} or a second
     * {@code hasNext()} in a step can read as another step.
     */
    private static Object[] position(Class<?> type, Object cursor) throws Throwable {
        if (getter(type, "next") != null) return new Object[] { weak(get(type, cursor, "next")) };
        List<Object> all = new ArrayList<>();
        for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
            for (var field : c.getDeclaredFields()) {
                if (Modifier.isStatic(field.getModifiers()) || field.getName().equals("expectedModCount")) continue;
                Object value = get(type, cursor, field.getName());
                all.add(field.getType().isPrimitive() ? value.toString() : weak(value));
            }
        }
        return all.toArray();
    }

    /** Whether {@code value} is of that type, or an iterator that asks one. */
    private static boolean holds(Object value, Class<?> type, int depth) throws Throwable {
        if (type.isInstance(value)) return true;
        if (depth == 6 || !cursor(value) || value.getClass().getClassLoader() instanceof ModClassLoader) return false;
        for (Object held : held(value.getClass(), value)) {
            if (held != null && held != value && holds(held, type, depth + 1)) return true;
        }
        return false;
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

    /** The fields of a table's nodes. Read once a class: a table is read at every registration. */
    private record Node(MethodHandle key, MethodHandle next, MethodHandle hash, boolean tree) {}

    private static final ClassValue<Node> NODES = new ClassValue<>() {
        @Override protected Node computeValue(Class<?> type) {
            return new Node(getter(type, "key"), getter(type, "next"), getter(type, "hash"),
                    type.getName().endsWith("$TreeNode"));
        }
    };

    private static String buckets(Class<?> base, Object table) throws Throwable {
        Object[] buckets = (Object[]) table;
        int keys = 0;
        String why = null;
        Object moved = null;
        for (int i = 0; i < buckets.length; i++) {
            Object node = buckets[i];
            if (node == null) continue;
            if (base == IdentityHashMap.class) {
                if (i % 2 == 0) {
                    keys++;
                    why = "identity map";
                }
                continue;
            }
            if (base == ConcurrentHashMap.class) {
                String name = node.getClass().getName();
                if (name.endsWith("$TreeBin")) node = get(node.getClass(), node, "first");
                // A bucket that a resize has moved. All of the new table is read, once.
                if (name.endsWith("$ForwardingNode")) {
                    moved = get(node.getClass(), node, "nextTable");
                    continue;
                }
            }
            List<Object> hashes = null;
            while (node != null) {
                Node fields = NODES.get(node.getClass());
                Object key = node instanceof Reference<?> weak ? weak.get()
                        : fields.key == null ? null : (Object) fields.key.invokeExact(node);
                keys++;
                String one = key == null || key instanceof String ? null : identity(key, 0);
                if (fields.tree && one == null && !(key instanceof Comparable<?>)) {
                    // HashMap.tieBreakOrder asks for their identity hashes.
                    if (hashes == null) hashes = new ArrayList<>();
                    Object hash = (Object) fields.hash.invokeExact(node);
                    if (hashes.contains(hash)) one = "tree bucket of keys with one hash";
                    hashes.add(hash);
                }
                // The first key is another one in another launch. The reason is not.
                if (one != null && (why == null || one.compareTo(why) < 0)) why = one;
                node = (Object) fields.next.invokeExact(node);
            }
        }
        if (moved != null) {
            String there = buckets(base, moved);
            if (there != null && (why == null || there.compareTo(why) < 0)) why = there;
            // A key can be in both, and one in each is two.
            if (why != null) keys = Math.max(keys, 2);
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

    /** A local that is read again before it is written, and as what. */
    private record Local(int slot, TypeKind kind) {}

    /**
     * What a method does with its locals, by instruction: the slot each reads and writes or -1, and
     * the instructions that can run after it, a handler's included. {@code types} are the slots its
     * stack map says hold an iterator, by bytecode index.
     */
    private static final class Code {
        final int[] at;
        final int[][] next;
        final int[][] last;
        final int[] loads;
        final TypeKind[] kinds;
        final int[] stores;
        final Map<Integer, BitSet> types;
        private final Map<Long, BitSet> regions = new HashMap<>();
        private final Map<Integer, List<Local>> live = new HashMap<>();

        Code(int[] at, int[][] next, int[] loads, TypeKind[] kinds, int[] stores, Map<Integer, BitSet> types) {
            this.at = at;
            this.next = next;
            this.loads = loads;
            this.kinds = kinds;
            this.stores = stores;
            this.types = types;
            int[] count = new int[at.length];
            for (int[] to : next) for (int i : to) count[i]++;
            last = new int[at.length][];
            for (int i = 0; i < at.length; i++) last[i] = new int[count[i]];
            for (int i = 0; i < at.length; i++) for (int to : next[i]) last[to][--count[to]] = i;
        }

        private int index(int bci) {
            int index = java.util.Arrays.binarySearch(at, bci);
            if (index < 0) throw new IllegalStateException("no instruction at " + bci);
            return index;
        }

        /** What can run between two visits of the call at {@code bci} with one value in {@code slot}. */
        private BitSet between(int slot, int bci) {
            return regions.computeIfAbsent((long) slot << 32 | bci, key -> {
                var after = new BitSet();
                var todo = new java.util.ArrayDeque<Integer>();
                for (int i : next[index(bci)]) todo.add(i);
                while (!todo.isEmpty()) {
                    int i = todo.pop();
                    if (after.get(i)) continue;
                    after.set(i);
                    if (stores[i] == slot && slot >= 0) continue;
                    for (int n : next[i]) todo.add(n);
                }
                var before = new BitSet();
                todo.add(index(bci));
                while (!todo.isEmpty()) {
                    int i = todo.pop();
                    if (before.get(i)) continue;
                    before.set(i);
                    for (int n : last[i]) if (slot < 0 || stores[n] != slot) todo.add(n);
                }
                after.and(before);
                return after;
            });
        }

        /**
         * The length of the loop around the call at {@code bci} that asks what is in {@code slot}, or
         * 0. The interpreter keeps the iterator of a loop it has left, and nothing leads from there to
         * a question that does not store another first.
         */
        int region(int slot, int bci) {
            BitSet between = between(slot, bci);
            for (int i = between.nextSetBit(0); i >= 0; i = between.nextSetBit(i + 1)) {
                if (loads[i] == slot) return between.cardinality();
            }
            return 0;
        }

        /** Whether that loop knows an iterator in {@code slot}. With no stack map, any may be one. */
        boolean asks(int slot, int bci) {
            if (types == null) return true;
            BitSet between = between(slot, bci);
            for (int i = between.nextSetBit(0); i >= 0; i = between.nextSetBit(i + 1)) {
                BitSet here = types.get(at[i]);
                if (here != null && here.get(slot)) return true;
            }
            return false;
        }

        /** The slots written between two visits of the call at {@code bci}. */
        BitSet writes(int bci) {
            var writes = new BitSet();
            BitSet between = between(-1, bci);
            for (int i = between.nextSetBit(0); i >= 0; i = between.nextSetBit(i + 1)) {
                if (stores[i] >= 0) writes.set(stores[i]);
            }
            return writes;
        }

        boolean live(int slot, int bci) {
            return live(bci).stream().anyMatch(local -> local.slot == slot);
        }

        /** The locals still to be read after the call at {@code bci}. A compiled frame shows no others. */
        List<Local> live(int bci) {
            return live.computeIfAbsent(bci, key -> {
                List<Local> all = new ArrayList<>();
                var slots = new BitSet();
                for (int slot : loads) if (slot >= 0) slots.set(slot);
                for (int slot = slots.nextSetBit(0); slot >= 0; slot = slots.nextSetBit(slot + 1)) {
                    var done = new BitSet();
                    var todo = new java.util.ArrayDeque<Integer>();
                    for (int i : next[index(bci)]) todo.add(i);
                    while (!todo.isEmpty()) {
                        int i = todo.pop();
                        if (done.get(i)) continue;
                        done.set(i);
                        if (loads[i] == slot) {
                            all.add(new Local(slot, kinds[i]));
                            break;
                        }
                        if (stores[i] == slot) continue;
                        for (int n : next[i]) todo.add(n);
                    }
                }
                return all;
            });
        }
    }

    private static final ClassValue<Map<String, Optional<Code>>> CODES = new ClassValue<>() {
        @Override protected Map<String, Optional<Code>> computeValue(Class<?> type) { return new HashMap<>(); }
    };

    private static Code code(StackWalker.StackFrame frame) {
        Code code = find(frame);
        if (code == null) throw new IllegalStateException("no bytecode for " + name(frame));
        return code;
    }

    /** The bytecode a frame runs, or null when it is not at hand. */
    private static Code find(StackWalker.StackFrame frame) {
        Class<?> type = frame.getDeclaringClass();
        return CODES.get(type).computeIfAbsent(frame.getMethodName() + frame.getDescriptor(), key -> {
            byte[] bytes = bytes(type);
            if (bytes == null) return Optional.empty();
            for (MethodModel method : ClassFile.of().parse(bytes).methods()) {
                if (key.equals(method.methodName().stringValue() + method.methodType().stringValue())
                        && method.code().orElse(null) instanceof CodeAttribute code) return Optional.of(read(code));
            }
            return Optional.empty();
        }).orElse(null);
    }

    private static Code read(CodeAttribute code) {
        List<Instruction> all = new ArrayList<>();
        for (var element : (CodeModel) code) if (element instanceof Instruction one) all.add(one);
        int n = all.size();
        int[] at = new int[n], loads = new int[n], stores = new int[n];
        var kinds = new TypeKind[n];
        for (int i = 1; i < n; i++) at[i] = at[i - 1] + all.get(i - 1).sizeInBytes();
        List<BitSet> next = new ArrayList<>();
        var types = types(code);
        for (int i = 0; i < n; i++) {
            Instruction one = all.get(i);
            loads[i] = stores[i] = -1;
            var to = new ArrayList<Integer>();
            boolean falls = true;
            switch (one) {
                case LoadInstruction load -> {
                    loads[i] = load.slot();
                    kinds[i] = load.typeKind();
                    if (types != null && i + 1 < n && all.get(i + 1) instanceof TypeCheckInstruction cast
                            && asks(cast.type().asInternalName())) {
                        types.computeIfAbsent(at[i], key -> new BitSet()).set(load.slot());
                    }
                }
                case StoreInstruction store -> stores[i] = store.slot();
                case IncrementInstruction increment -> {
                    loads[i] = stores[i] = increment.slot();
                    kinds[i] = TypeKind.INT;
                }
                case ReturnInstruction _, ThrowInstruction _, DiscontinuedInstruction.RetInstruction _ -> falls = false;
                // A subroutine comes back behind the call of it.
                case DiscontinuedInstruction.JsrInstruction call -> to.add(code.labelToBci(call.target()));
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
            var set = new BitSet();
            for (int target : to) set.set(java.util.Arrays.binarySearch(at, target));
            if (falls && i + 1 < n) set.set(i + 1);
            next.add(set);
        }
        for (var caught : code.exceptionHandlers()) {
            int handler = java.util.Arrays.binarySearch(at, code.labelToBci(caught.handler()));
            int start = java.util.Arrays.binarySearch(at, code.labelToBci(caught.tryStart()));
            int end = code.labelToBci(caught.tryEnd());
            for (int i = start; i < n && at[i] < end; i++) next.get(i).set(handler);
        }
        return new Code(at, next.stream().map(set -> set.stream().toArray()).toArray(int[][]::new),
                loads, kinds, stores, types);
    }

    /** The slots the stack map gives an iterator's type. A loop has a frame where it starts again. */
    private static Map<Integer, BitSet> types(CodeAttribute code) {
        var table = code.findAttribute(Attributes.stackMapTable()).orElse(null);
        if (table == null) return null;
        Map<Integer, BitSet> types = new HashMap<>();
        for (var frame : table.entries()) {
            var slots = new BitSet();
            int slot = 0;
            for (var local : frame.locals()) {
                if (local instanceof StackMapFrameInfo.ObjectVerificationTypeInfo object
                        && asks(object.className().asInternalName())) slots.set(slot);
                slot += local == StackMapFrameInfo.SimpleVerificationTypeInfo.LONG
                        || local == StackMapFrameInfo.SimpleVerificationTypeInfo.DOUBLE ? 2 : 1;
            }
            types.put(code.labelToBci(frame.target()), slots);
        }
        return types;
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
