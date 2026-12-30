package decaf.rt.real.swap;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.invoke.VarHandle;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.LongAdder;

/**
 * What rewritten bytecode calls. Defined by the boot loader, so every class of the launch sees one.
 *
 * <p>Each world or state object carries an int, the <b>mark</b>:
 *
 * <ul>
 * <li>{@code 0}: made before the stop, or allocated by nobody we know;
 * <li>{@code 1}: its constructor ran after the stop. Its fields are its own;
 * <li>{@code 2} and up: host-backed. The number is the host's handle;
 * <li>{@code -2} and down: constructed after the stop, then taken over by the host
 *     ({@link #adopt}). The handle is the number without its sign.
 * </ul>
 *
 * Until the stop {@link #epoch} is 0 and every check returns at once. A check never replaces the
 * field instruction: it returns, or throws {@link Counted}, or first puts the host's value into
 * the field. The original instruction then runs, so a null receiver fails as it always did.
 */
public final class Guard {
    public static final String MARK = "decaf$mark";
    static final int REAL = 1;

    private static final Memory U = Memory.make();

    /** 0 before the stop, 1 after it. A constructor stamps this into the mark. */
    public static volatile int epoch;
    private static volatile Host host;

    /** One field or method some instruction names. */
    static final class Member {
        final String owner;
        final String name;
        final String desc;
        final String key;
        /** Game code can change the field after startup, and the version file does not vouch for it. */
        final boolean stale;
        final boolean woven;
        /** An instance field a Mixin added to a game class: the host has never heard of it. */
        volatile boolean added;
        /** An instance field a mod's own class declares. */
        volatile boolean mods;
        /** Only what the field refers to can change, not the reference itself. */
        volatile boolean setOnce;
        volatile long offset = -1;

        Member(String owner, String name, String desc, boolean stale, boolean woven) {
            this.owner = owner;
            this.name = name;
            this.desc = desc;
            this.key = owner + "#" + name + desc;
            this.stale = stale;
            this.woven = woven;
        }
    }

    private static volatile Member[] members = new Member[4096];
    private static volatile long[] markOffset = new long[4096];
    private static int used;
    private static final Map<String, Integer> ids = new ConcurrentHashMap<>();

    private static final Map<String, LongAdder> counts = new ConcurrentHashMap<>();
    private static final Map<String, LongAdder> answers = new ConcurrentHashMap<>();
    private static final Map<String, LongAdder> bodies = new ConcurrentHashMap<>();
    private static final List<String> uncovered = Collections.synchronizedList(new ArrayList<>());

    private Guard() {}

    // ---- the transform's side -------------------------------------------------------------

    /** The same for an instance field that keeps the reference its constructor gave it. */
    static int setOnce(String owner, String name, String desc) {
        int id = member(owner, name, desc, true, false);
        members[id].setOnce = true;
        return id;
    }

    static synchronized int member(String owner, String name, String desc, boolean stale, boolean woven) {
        String key = owner + "#" + name + desc;
        Integer known = ids.get(key);
        if (known != null) return known;
        if (used == members.length) {
            Member[] m = java.util.Arrays.copyOf(members, used * 2);
            long[] o = java.util.Arrays.copyOf(markOffset, used * 2);
            markOffset = o;
            members = m;
        }
        members[used] = new Member(owner, name, desc, stale, woven);
        ids.put(key, used);
        return used++;
    }

    /** The same for an instance field that a Mixin added to a game class. */
    static int added(String owner, String name, String desc) {
        int id = member(owner, name, desc, false, false);
        members[id].added = true;
        return id;
    }

    /** The same for an instance field that a mod's subclass of a game class declares. */
    static int declaredByMod(String owner, String name, String desc) {
        int id = member(owner, name, desc, false, false);
        members[id].mods = true;
        return id;
    }

    /** An access the transform saw and cannot check. It must be empty at the stop. */
    static void uncovered(String what) {
        uncovered.add(what);
    }

    // ---- the stop -------------------------------------------------------------------------

    /** From here on the host owns the world. Never undone. Returns the accesses nobody checks. */
    public static synchronized List<String> stop(Host h) {
        if (h == null) throw new NullPointerException("host");
        if (epoch != 0) throw new IllegalStateException("already stopped");
        host = h;
        epoch = REAL;
        return List.copyOf(uncovered);
    }

    /**
     * An object of the real class {@code c} that stands for the host's {@code handle}. No
     * constructor runs and every field is asked for. A class without a mark is refused: nothing
     * could tell its fields from real ones. So is a class whose constructor a Mixin changed,
     * unless {@link Host#weaves} says for {@code Class#<init>} that the host did that work: here
     * it never runs, and no later access would show that it is missing.
     */
    public static Object allocate(Class<?> c, int handle) throws InstantiationException {
        if (epoch != REAL) throw new IllegalStateException("not stopped");
        if (handle <= REAL) throw new IllegalArgumentException("handle " + handle);
        long at = markOffset(c);
        if (at < 0) throw count("allocate " + c.getName() + ": its fields are not checked", null);
        for (Class<?> k = c; k != null; k = k.getSuperclass()) {
            String n = k.getName().replace('.', '/');
            if (Rewriter.wovenInits.contains(n) && !host.weaves(n + "#<init>")) {
                throw count("allocate " + c.getName() + ": Mixins changed the constructor of " + k.getName(), null);
            }
        }
        Object o = U.allocateInstance(c);
        U.putInt(o, at, handle);
        return o;
    }

    /**
     * The host takes over an object whose constructor ran after the stop, such as an entity a mod
     * adds to a level. From here on its game fields and world methods are asked for like those of
     * an {@link #allocate allocated} object, and {@link Host#KEEP} leaves a field with the JVM.
     * What a mod's class declares and what Mixins added stay the object's own: their initializers
     * ran.
     */
    public static void adopt(Object o, int handle) {
        if (epoch != REAL) throw new IllegalStateException("not stopped");
        if (handle <= REAL) throw new IllegalArgumentException("handle " + handle);
        long at = markOffset(o.getClass());
        if (at < 0) throw count("adopt " + o.getClass().getName() + ": its fields are not checked", null);
        if (!U.compareAndSetInt(o, at, REAL, -handle)) {
            throw new IllegalStateException("not an object made after the stop: " + o.getClass().getName());
        }
    }

    /** The handle behind an object, or 0 if it is not host-backed. */
    public static int handle(Object o) {
        long at = o == null ? -1 : markOffset(o.getClass());
        int mark = at < 0 ? 0 : U.getInt(o, at);
        return hosted(mark) ? Math.abs(mark) : 0;
    }

    private static boolean hosted(int mark) {
        return mark != 0 && mark != REAL;
    }

    public static Map<String, Long> counts() {
        return copy(counts);
    }

    public static Map<String, Long> answers() {
        return copy(answers);
    }

    /** Methods of host-backed objects whose real body ran. */
    public static Map<String, Long> bodies() {
        return copy(bodies);
    }

    public static List<String> uncovered() {
        return List.copyOf(uncovered);
    }

    static void clearReport() {
        counts.clear();
        answers.clear();
        bodies.clear();
    }

    private static Map<String, Long> copy(Map<String, LongAdder> m) {
        Map<String, Long> out = new java.util.TreeMap<>();
        m.forEach((k, v) -> out.put(k, v.sum()));
        return out;
    }

    private static void add(Map<String, LongAdder> m, String key) {
        m.computeIfAbsent(key, k -> new LongAdder()).increment();
    }

    private static Counted count(String what, Object self) {
        add(counts, what);
        return new Counted(what + (self == null ? "" : " on a " + self.getClass().getName()));
    }

    // ---- instance fields ------------------------------------------------------------------

    /** Before {@code getfield}. */
    public static void read(Object o, int id) {
        if (epoch == 0 || o == null) return;
        long at = markOffset[id];
        Member m = members[id];
        if (at != 0) {
            int mark = U.getInt(o, at);
            if (mark == REAL || mark == 0 && !m.stale) return;
        }
        slowRead(o, m, id);
    }

    private static void slowRead(Object o, Member m, int id) {
        long at = markOffset(o.getClass());
        if (at < 0) throw count("unmarked " + m.key, o);
        if (id >= 0) markOffset[id] = at;
        int mark = U.getInt(o, at);
        if (mark == REAL) return;
        if (mark == 0) {
            left(o, m);
            return;
        }
        if (mark < 0 && m.mods) return;
        if (m.added && (mark < 0 || OWN.containsKey(new Own(o, offset(o, m), null)))) {
            add(answers, "own " + m.key);
            return;
        }
        Object v = host.read(o, Math.abs(mark), m.key);
        if (v == Host.COUNT) throw count("get " + m.key, o);
        if (v == Host.KEEP) {
            // An object no constructor ran for has nothing to keep.
            if (mark > 0) throw count("get " + m.key + ": nothing was ever stored there", o);
            add(answers, "keep " + m.key);
            return;
        }
        fits(v, m.desc, o, "get " + m.key);
        add(answers, "get " + m.key);
        store(o, offset(o, m), m.desc, v);
    }

    /**
     * The fields Mixins added to host-backed objects and mods' code has written since. Only code
     * in this JVM can reach such a field, so from its first write on the object's own memory is
     * right. Before that it is not: the constructor that may have set it never ran here.
     *
     * <p>This holds as long as the host keeps the one Java object of a handle alive.
     */
    private static final Map<Own, Boolean> OWN = new ConcurrentHashMap<>();
    private static final java.lang.ref.ReferenceQueue<Object> GONE = new java.lang.ref.ReferenceQueue<>();

    private static final class Own extends java.lang.ref.WeakReference<Object> {
        private final long at;
        private final int hash;

        Own(Object o, long at, java.lang.ref.ReferenceQueue<Object> gone) {
            super(o, gone);
            this.at = at;
            this.hash = System.identityHashCode(o) * 31 + (int) at;
        }

        @Override public int hashCode() {
            return hash;
        }

        @Override public boolean equals(Object x) {
            if (x == this) return true;
            Object o = get();
            return o != null && x instanceof Own k && k.at == at && k.get() == o;
        }
    }

    /** An object from before the stop: true unless later game code would have changed the field. */
    private static void left(Object o, Member m) {
        if (!m.stale) return;
        if (m.setOnce && settled(U.getReference(o, offset(o, m)), 0, new int[] {256})) return;
        if (!host.current(o, m.key)) throw count("stale " + m.key, o);
        add(answers, "current " + m.key);
    }

    /** Before a {@code getfield} whose container the method around it changes or lets go of. */
    public static void lentRead(Object o, int id) {
        if (epoch == 0 || o == null) return;
        lends(o, members[id]);
    }

    private static void lends(Object o, Member m) {
        long at = markOffset(o.getClass());
        // Without a mark nothing says when the object was made.
        if (at >= 0 && U.getInt(o, at) != 0) return;
        lent(U.getReference(o, offset(o, m)), o, m);
    }

    /** After such a {@code getstatic}. */
    public static void lent(Object v, int id) {
        if (epoch != 0) lent(v, null, members[id]);
    }

    private static void lent(Object v, Object o, Member m) {
        if (settled(v, 0, new int[] {256})) return;
        if (!host.lends(o, m.key)) throw count("lend " + m.key, o);
        add(answers, "lend " + m.key);
    }

    /** Before {@code putfield}. */
    public static void write(Object o, Object v, int id) {
        if (epoch == 0 || o == null) return;
        long at = markOffset[id];
        if (at != 0 && U.getInt(o, at) == REAL) return;
        slowWrite(o, v, members[id], id);
    }

    public static void write(Object o, int v, int id) {
        if (epoch == 0 || o == null) return;
        long at = markOffset[id];
        if (at != 0 && U.getInt(o, at) == REAL) return;
        Member m = members[id];
        Object boxed = switch (m.desc) {
            case ":Z" -> v != 0;
            case ":B" -> (byte) v;
            case ":C" -> (char) v;
            case ":S" -> (short) v;
            default -> v;
        };
        slowWrite(o, boxed, m, id);
    }

    public static void write(Object o, long v, int id) {
        if (epoch == 0 || o == null) return;
        long at = markOffset[id];
        if (at != 0 && U.getInt(o, at) == REAL) return;
        slowWrite(o, v, members[id], id);
    }

    public static void write(Object o, float v, int id) {
        if (epoch == 0 || o == null) return;
        long at = markOffset[id];
        if (at != 0 && U.getInt(o, at) == REAL) return;
        slowWrite(o, v, members[id], id);
    }

    public static void write(Object o, double v, int id) {
        if (epoch == 0 || o == null) return;
        long at = markOffset[id];
        if (at != 0 && U.getInt(o, at) == REAL) return;
        slowWrite(o, v, members[id], id);
    }

    private static void slowWrite(Object o, Object v, Member m, int id) {
        long at = markOffset(o.getClass());
        if (at < 0) throw count("unmarked " + m.key, o);
        if (id >= 0) markOffset[id] = at;
        int mark = U.getInt(o, at);
        if (mark == REAL) return;
        if (mark == 0) {
            // Rust read this object at the stop. A change now reaches only the JVM's copy.
            if (!host.current(o, m.key)) throw count("late write " + m.key, o);
            add(answers, "current " + m.key);
            return;
        }
        if (mark < 0 && m.mods) return;
        if (m.added) {
            if (mark > 0) OWN.put(new Own(o, offset(o, m), GONE), true);
            for (Object dead; (dead = GONE.poll()) != null; ) OWN.remove(dead);
            add(answers, "own " + m.key);
            return;
        }
        if (!host.write(o, Math.abs(mark), m.key, v)) throw count("put " + m.key, o);
        given(o, m.key, v);
        add(answers, "put " + m.key);
    }

    /** A record's own {@code equals}, {@code hashCode} or {@code toString} reads this component. */
    public static void component(Object o, int id) {
        if (epoch == 0 || o == null || !o.getClass().getName().equals(members[id].owner.replace('/', '.'))) return;
        read(o, id);
    }

    // ---- static fields --------------------------------------------------------------------

    /** Before {@code getstatic} or {@code putstatic} of a field that play changes. */
    public static void shared(int id) {
        if (epoch == 0) return;
        shared(members[id]);
    }

    private static void shared(Member m) {
        if (!host.current(null, m.key)) throw count("static " + m.key, null);
        add(answers, "current " + m.key);
    }

    /** Before {@code putstatic} of any game field outside the class initializer. */
    public static void sharedWrite(int id) {
        if (epoch == 0) return;
        sharedWrite(members[id]);
    }

    private static void sharedWrite(Member m) {
        if (!host.current(null, m.key)) throw count("late write static " + m.key, null);
        add(answers, "current " + m.key);
    }

    // ---- methods --------------------------------------------------------------------------

    /** At the start of a world method: whether {@link #call} must be asked first. */
    public static boolean asks(Object self, int id) {
        if (epoch == 0) return false;
        long at = markOffset[id];
        if (at == 0) markOffset[id] = at = markOffset(self.getClass());
        return at > 0 && hosted(U.getInt(self, at));
    }

    /** The host's answer, or {@link Host#RUN}. */
    public static Object call(Object self, Object[] args, int id) {
        Member m = members[id];
        Object v = host.call(self, handle(self), m.key, m.woven, args);
        if (v == Host.RUN) {
            add(bodies, m.key);
            return v;
        }
        if (v == Host.COUNT) throw count((m.woven ? "call (woven) " : "call ") + m.key, self);
        if (m.woven && !host.weaves(m.key)) throw count("call (woven, answered without its Mixins) " + m.key, self);
        for (Object a : args) given(self, m.key, a);
        String r = m.desc.substring(m.desc.indexOf(')') + 1);
        if (!r.equals("V")) fits(v, ":" + r, self, "call " + m.key);
        add(answers, "call " + m.key);
        return v;
    }

    /**
     * After the host answered a call or took a write: what it was given. An object the JVM still
     * owns would now have two owners. The host moves its copy, the mod reads the old fields.
     */
    private static void given(Object self, String member, Object v) {
        if (v == null || v instanceof Enum<?>) return;
        long at = markOffset(v.getClass());
        if (at >= 0 ? U.getInt(v, at) != REAL : !Rewriter.game(v.getClass()) && steady(v)) return;
        if (!host.borrows(self, member, v)) throw count("given to " + member + ": a " + v.getClass().getName() + " the JVM owns", self);
    }

    /** Settled, and no object in it is the JVM's own. */
    private static boolean steady(Object v) {
        return settled(v, 0, new int[] {256}, true);
    }

    public static int asInt(Object v) {
        return switch (v) {
            case Boolean b -> b ? 1 : 0;
            case Character c -> c;
            case Byte b -> b;
            case Short s -> s;
            default -> (Integer) v;
        };
    }

    public static long asLong(Object v) {
        return (Long) v;
    }

    public static float asFloat(Object v) {
        return (Float) v;
    }

    public static double asDouble(Object v) {
        return (Double) v;
    }

    // ---- constructors and allocation by others --------------------------------------------

    /** Before {@code clone()}: a copy would share the handle, and a write to it would reach the original. */
    public static void copied(Object o) {
        if (epoch != 0 && handle(o) != 0) throw count("clone of a " + o.getClass().getName(), o);
    }

    /** After a mod allocates an object without a constructor: its unset fields are what the mod asked for. */
    public static Object made(Object o) {
        if (epoch == 0 || o == null) return o;
        long at = markOffset(o.getClass());
        if (at < 0) return o;
        U.putInt(o, at, REAL);
        return o;
    }

    // ---- reflection and handles -----------------------------------------------------------

    public static void reflectRead(Field f, Object o) {
        if (epoch == 0 || f == null) return;
        if (Modifier.isStatic(f.getModifiers())) {
            if (!Rewriter.game(f.getDeclaringClass())) return;
            Member m = reflected(f);
            if (m.stale) shared(m);
            if (!Rewriter.followed(m.key)) return;
            U.ensureClassInitialized(f.getDeclaringClass());
            lent(U.getReference(U.staticFieldBase(f), U.staticFieldOffset(f)), null, m);
            return;
        }
        if (o == null || !f.getDeclaringClass().isInstance(o)) return;
        namedRead(reflected(f), o);
    }

    public static void reflectWrite(Field f, Object o, Object v) {
        if (epoch == 0 || f == null) return;
        if (Modifier.isStatic(f.getModifiers())) {
            if (Rewriter.game(f.getDeclaringClass())) sharedWrite(reflected(f));
            return;
        }
        if (o == null || !f.getDeclaringClass().isInstance(o)) return;
        long at = markOffset(o.getClass());
        if (at >= 0 && U.getInt(o, at) != REAL) slowWrite(o, v, reflected(f), -1);
    }

    private static Member reflected(Field f) {
        String owner = f.getDeclaringClass().getName().replace('.', '/');
        String desc = ":" + f.getType().descriptorString();
        return members[Rewriter.field(owner, f.getName(), desc)];
    }

    /** Before an access that names no field: {@code Unsafe}, an updater, a var handle. */
    public static void raw(Object o) {
        if (epoch == 0 || o == null) return;
        if (o instanceof Class<?> c) {
            // The base of a static field, if the class is the game's.
            if (Rewriter.game(c)) throw count("static fields by offset: " + c.getName(), null);
            return;
        }
        long at = markOffset(o.getClass());
        if (at >= 0 && U.getInt(o, at) != REAL) throw count("access by offset or updater: " + o.getClass().getName(), o);
    }

    private static Object rawPass(Object o) {
        raw(o);
        return o;
    }

    private static void namedRead(Member m, Object o) {
        if (epoch == 0 || o == null) return;
        long at = markOffset(o.getClass());
        if (at >= 0 && U.getInt(o, at) != REAL) slowRead(o, m, -1);
        // What a reflective caller does with the container cannot be followed.
        if (Rewriter.followed(m.key)) lends(o, m);
    }

    private static void namedWrite(Member m, Object o, Object v) {
        if (epoch == 0 || o == null) return;
        long at = markOffset(o.getClass());
        if (at >= 0 && U.getInt(o, at) != REAL) slowWrite(o, v, m, -1);
    }

    /** After {@code findGetter} or {@code findSetter}. */
    public static MethodHandle handle(MethodHandle h, Class<?> c, String name) {
        MethodType t = h.type();
        boolean reads = t.returnType() != void.class;
        Class<?> value = reads ? t.returnType() : t.parameterType(1);
        Member m = members[Rewriter.field(c.getName().replace('.', '/'), name, ":" + value.descriptorString())];
        if (markOffset(c) < 0 && !Rewriter.followed(m.key)) return h; // never host-backed
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle check = reads
                ? l.findStatic(Guard.class, "namedRead", MethodType.methodType(void.class, Member.class, Object.class))
                : l.findStatic(Guard.class, "namedWrite",
                    MethodType.methodType(void.class, Member.class, Object.class, Object.class));
            check = MethodHandles.insertArguments(check, 0, m);
            return MethodHandles.foldArguments(h, check.asType(t.changeReturnType(void.class)));
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    public static MethodHandle handle(MethodHandle h, Field f) {
        if (Modifier.isStatic(f.getModifiers())) {
            return staticHandle(h, f.getDeclaringClass(), f.getName(), f.getType(), h.type().returnType() == void.class);
        }
        return handle(h, f.getDeclaringClass(), f.getName());
    }

    /** After {@code findStaticGetter} or {@code findStaticSetter}. */
    public static MethodHandle staticHandle(MethodHandle h, Class<?> c, String name, Class<?> type, boolean writes) {
        Member m = staticMember(c, name, type);
        if (m == null) return h;
        try {
            MethodHandles.Lookup l = MethodHandles.lookup();
            MethodHandle check = l.findStatic(Guard.class, writes ? "namedStaticWrite" : "namedStaticRead",
                MethodType.methodType(void.class, Member.class)).bindTo(m);
            if (!writes && Rewriter.followed(m.key)) {
                MethodHandle pass = l.findStatic(Guard.class, "namedLent", MethodType.methodType(Object.class, Member.class,
                    Object.class)).bindTo(m);
                h = MethodHandles.filterReturnValue(h, pass.asType(MethodType.methodType(type, type)));
            }
            return MethodHandles.foldArguments(h, check);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private static void namedStaticRead(Member m) {
        if (epoch != 0 && m.stale) shared(m);
    }

    private static void namedStaticWrite(Member m) {
        if (epoch != 0) sharedWrite(m);
    }

    private static Object namedLent(Member m, Object v) {
        if (epoch != 0) lent(v, null, m);
        return v;
    }

    private static Member staticMember(Class<?> c, String name, Class<?> type) {
        int id = Rewriter.staticField(c, name + ":" + type.descriptorString());
        return id < 0 ? null : members[id];
    }

    /** After {@code findStaticVarHandle}: there is no operand to check, so the handle itself counts. */
    public static VarHandle staticHandle(VarHandle h, Class<?> c, String name, Class<?> type, boolean writes) {
        Member m = staticMember(c, name, type);
        if (m == null) return h;
        if (epoch != 0) throw count("var handle on static " + m.key, null);
        uncovered("var handle on static " + m.key);
        return h;
    }

    /** After {@code findVarHandle}: which of its operations a mod uses is not known, so all count. */
    public static VarHandle handle(VarHandle h, Class<?> c, String name) {
        if (h.coordinateTypes().size() != 1 || markOffset(c) < 0) return h;
        try {
            MethodHandle check = MethodHandles.lookup().findStatic(Guard.class, "rawPass",
                MethodType.methodType(Object.class, Object.class));
            Class<?> receiver = h.coordinateTypes().getFirst();
            return MethodHandles.filterCoordinates(h, 0, check.asType(MethodType.methodType(receiver, receiver)));
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    public static VarHandle handle(VarHandle h, Field f) {
        if (Modifier.isStatic(f.getModifiers())) return staticHandle(h, f.getDeclaringClass(), f.getName(), f.getType(), true);
        return handle(h, f.getDeclaringClass(), f.getName());
    }

    /** Bytes of a hidden class: the JVM shows those to no agent. */
    public static byte[] hidden(byte[] b) {
        byte[] r = Rewriter.hidden(b);
        return r == null ? b : r;
    }

    /** {@code Class.getDeclaredFields} without the mark. */
    public static Field[] strip(Field[] all) {
        int n = 0;
        for (Field f : all) if (!f.getName().equals(MARK)) n++;
        if (n == all.length) return all;
        Field[] out = new Field[n];
        n = 0;
        for (Field f : all) if (!f.getName().equals(MARK)) out[n++] = f;
        return out;
    }

    // ---- memory ---------------------------------------------------------------------------

    private static final ClassValue<Long> MARKS = new ClassValue<>() {
        @Override protected Long computeValue(Class<?> c) {
            for (Class<?> k = c; k != null && k.getClassLoader() != null; k = k.getSuperclass()) {
                if (!Rewriter.marks(k.getName())) continue;
                return U.objectFieldOffset(k, MARK);
            }
            return -1L;
        }
    };

    private static long markOffset(Class<?> c) {
        return MARKS.get(c);
    }

    /** Where the JVM would find the field: from the owner the instruction names, upwards. */
    private static long offset(Object o, Member m) {
        long at = m.offset;
        if (at >= 0) return at;
        String owner = m.owner.replace('/', '.');
        Class<?> k = o.getClass();
        while (k != null && !k.getName().equals(owner)) k = k.getSuperclass();
        try {
            for (; k != null; k = k.getSuperclass()) {
                for (Field f : k.getDeclaredFields()) {
                    if (f.getName().equals(m.name) && (":" + f.getType().descriptorString()).equals(m.desc)
                        && !Modifier.isStatic(f.getModifiers())) return m.offset = U.objectFieldOffset(f);
                }
            }
        } catch (LinkageError e) {
            throw count("fields of " + k.getName() + " do not link: " + e, o);
        }
        throw count("no such field " + m.key, o);
    }

    private static void store(Object o, long at, String desc, Object v) {
        switch (desc) {
            case ":Z" -> U.putBoolean(o, at, (Boolean) v);
            case ":B" -> U.putByte(o, at, (Byte) v);
            case ":C" -> U.putChar(o, at, (Character) v);
            case ":S" -> U.putShort(o, at, (Short) v);
            case ":I" -> U.putInt(o, at, (Integer) v);
            case ":J" -> U.putLong(o, at, (Long) v);
            case ":F" -> U.putFloat(o, at, (Float) v);
            case ":D" -> U.putDouble(o, at, (Double) v);
            default -> U.putReference(o, at, v);
        }
    }

    /** The host's value must be one the field or method can hold, and one nobody can change behind the host. */
    private static void fits(Object v, String desc, Object self, String what) {
        Class<?> box = switch (desc) {
            case ":Z" -> Boolean.class;
            case ":B" -> Byte.class;
            case ":C" -> Character.class;
            case ":S" -> Short.class;
            case ":I" -> Integer.class;
            case ":J" -> Long.class;
            case ":F" -> Float.class;
            case ":D" -> Double.class;
            default -> null;
        };
        if (box != null) {
            if (!box.isInstance(v)) throw count(what + ": the host's answer has another type", self);
            return;
        }
        if (v == null) return;
        if (desc.startsWith(":[") || v.getClass().isArray()) throw count(what + ": an array cannot be watched", self);
        try {
            Class<?> t = Class.forName(desc.substring(2, desc.length() - 1).replace('/', '.'), false,
                self.getClass().getClassLoader());
            if (!t.isInstance(v)) throw count(what + ": the host's answer has another type", self);
        } catch (ClassNotFoundException e) {
            throw count(what + ": " + e, self);
        }
        // An object the JVM owns is no answer either: what a mod does to it stays here.
        if (v instanceof Host.View || steady(v) || host.fixed(v)) return;
        throw count(what + ": nothing says that a " + v.getClass().getName() + " cannot change", self);
    }

    /**
     * Whether the value found in a field is one that nobody can change, with all it holds. A game
     * object in it answers for its own fields. {@code left} limits how many elements are looked at.
     */
    private static boolean settled(Object v, int depth, int[] left) {
        return settled(v, depth, left, false);
    }

    /** With {@code hosted}, a marked object must also have its fields asked for: not the JVM's own. */
    private static boolean settled(Object v, int depth, int[] left, boolean hosted) {
        if (v == null) return true;
        long at = markOffset(v.getClass());
        if (at >= 0) return !hosted || U.getInt(v, at) != REAL;
        if (Rewriter.game(v.getClass())) return true;
        if (depth > 4 || !constant(v)) return false;
        Iterable<?> all = switch (v) {
            case Map<?, ?> m -> {
                if (!settled(m.keySet().iterator(), m.size(), depth, left, hosted)) yield null;
                yield m.values();
            }
            case Iterable<?> i when !(v instanceof java.nio.file.Path) -> i;
            case java.util.Optional<?> o -> o.stream().toList();
            default -> List.of();
        };
        return all != null && settled(all.iterator(), 0, depth, left, hosted);
    }

    private static boolean settled(java.util.Iterator<?> all, int size, int depth, int[] left, boolean hosted) {
        if (size > left[0]) return false;
        while (all.hasNext()) {
            if (--left[0] < 0 || !settled(all.next(), depth + 1, left, hosted)) return false;
        }
        return true;
    }

    /** Values and containers of the JDK and Guava that nobody can change. */
    private static boolean constant(Object v) {
        if (v instanceof String || v instanceof Number && v.getClass().getPackageName().equals("java.lang")
            || v instanceof Boolean || v instanceof Character || v instanceof java.util.UUID || v instanceof Enum<?>
            || v instanceof Class<?> || v instanceof java.util.Optional<?> || v instanceof java.util.OptionalInt
            || v instanceof java.util.OptionalLong || v instanceof java.util.OptionalDouble
            || v instanceof java.nio.file.Path || v instanceof java.net.URI
            || v instanceof java.time.temporal.TemporalAccessor || v instanceof java.time.temporal.TemporalAmount) return true;
        String n = v.getClass().getName();
        if (n.startsWith("it.unimi.dsi.fastutil.")) return n.endsWith("ImmutableList");
        return !n.endsWith("Builder") && (n.startsWith("java.util.ImmutableCollections$")
            || n.startsWith("com.google.common.collect.RegularImmutable") || n.startsWith("com.google.common.collect.Immutable")
            || n.startsWith("com.google.common.collect.SingletonImmutable")
            || n.startsWith("com.google.common.collect.JdkBackedImmutable"));
    }
}
