package decaf.rt.island;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Field;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * The bridge's door into the game-class island (I2): one host call that
 * {@code voxel_shape_gate::shape_route} sent to the island, run on the island's own classes.
 *
 * <p><b>Values across the two loaders.</b> Island objects never leave the island: the bridge holds
 * a <em>slot</em>, an index into {@link #objects}, interned by identity (one slot per object, so
 * {@code Block.box(0,0,0,16,16,16) == Shapes.block()} stays true, and {@code Vec3.ZERO} stays one
 * object). Plain values convert exactly, both ways: an {@code AABB} by its six doubles (exact
 * class only: an island object of a subclass stays an island object), the {@code Direction}
 * enums and {@code BooleanOp}'s constants by name (a constant a Mixin added has no host name and
 * stays an island object, so any use of it counts). The varargs {@code Shapes.or}'s array is
 * copied element by element, for an entry that only reads it ({@link Island#arrayEntries}).
 * Nothing else converts: a host {@code VoxelShape} or a mod's object never reaches here (the
 * route counts it first).
 *
 * <p><b>Failures count, never fall back.</b> An {@link IslandEdge}, an {@link IslandCounted}, a
 * {@link LinkageError}, any other throwable, and an abort a woven handler swallowed (the
 * per-thread {@link IslandHits} count moved during the call) all come back as {@link #COUNTED};
 * the bridge records the call as an unknown host call. (A JDK exception the real game would throw
 * to the mod also counts: answering it would need the throw to cross the loaders.)
 *
 * <p>Results are an {@code Object[]} {@code {tag, value}}: {@link #VALUE} (a box or null),
 * {@link #OBJECT} ({@code {OBJECT, slot, family}}), {@link #AABB} ({@code double[6]}),
 * {@link #CONSTANT} ({@code "owner|NAME"}, internal owner) or {@link #COUNTED} (a reason).
 */
public final class IslandCalls {
    private IslandCalls() {}

    public static final int VALUE = 0, OBJECT = 1, AABB = 2, CONSTANT = 3, COUNTED = 9;
    /** Call kinds, as the bridge's route kinds. */
    public static final int STATIC = 0, VIRTUAL = 1, CONSTRUCTOR = 2, STATIC_FIELD = 3;
    // CONSTRUCTOR is for the harness's oracle: in a launch the mod has already allocated the shim
    // object a host constructor initializes, so the route never sends a constructor here.

    private static final String AABB_CLASS = "net.minecraft.world.phys.AABB";
    private static final String AABB_NEW = "net/minecraft/world/phys/AABB.<init>(DDDDDD)V";
    private static final String VEC3_CLASS = "net.minecraft.world.phys.Vec3";
    private static final String VOXEL_SHAPE = "net.minecraft.world.phys.shapes.VoxelShape";
    private static final String DISCRETE = "net.minecraft.world.phys.shapes.DiscreteVoxelShape";
    private static final String BOOLEAN_OP = "net.minecraft.world.phys.shapes.BooleanOp";
    /** The enums whose vanilla constants convert by name (internal names), with those names. */
    private static final Map<String, Set<String>> CONSTANTS = Map.of(
            "net/minecraft/core/Direction", Set.of("DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"),
            "net/minecraft/core/Direction$Axis", Set.of("X", "Y", "Z"),
            "net/minecraft/core/Direction$AxisDirection", Set.of("POSITIVE", "NEGATIVE"),
            "net/minecraft/world/phys/shapes/BooleanOp", Set.of("FALSE", "NOT_OR", "ONLY_SECOND", "NOT_FIRST",
                    "ONLY_FIRST", "NOT_SECOND", "NOT_SAME", "NOT_AND", "AND", "SAME", "SECOND", "CAUSES", "FIRST",
                    "CAUSED_BY", "OR", "TRUE"));

    /** The installed island's loader, or null: what an {@link Island} built or a {@link StoredIsland} holds. */
    private static ClassLoader loader;
    /** The installed island's open entry keys ({@code owner.name desc}): a call to any other counts. */
    private static Set<String> open = Set.of();
    /** The open entries that may be handed an array ({@link Island#arrayEntries}). */
    private static Set<String> arrays = Set.of();
    private static final List<Object> objects = new ArrayList<>();
    private static final Map<Object, Integer> slots = new IdentityHashMap<>();

    /** A new launch in this JVM: nothing installed, no slots (LaunchIsland.reset). */
    static synchronized void reset() {
        loader = null;
        open = Set.of();
        arrays = Set.of();
        objects.clear();
        slots.clear();
        IslandHits.reset();
    }

    /**
     * Makes {@code built} the island calls run on: once per launch, after {@link Island#build},
     * and only for an island that may answer (OPEN or PARTIAL). The bridge reports the same
     * island's status, key and open entries to the host, which routes nothing here otherwise.
     */
    public static boolean install(Island built) {
        return built != null && built.status() != Island.Status.CLOSED
                && install(built.loader(), built.openEntries(), built.arrayEntries());
    }

    /** {@link #install(Island)} for an island an earlier launch built, its classes loaded over {@code parent}. */
    static boolean install(StoredIsland stored, ClassLoader parent) {
        return install(stored.loader(parent), stored.open, stored.arrays);
    }

    private static synchronized boolean install(ClassLoader island, java.util.Collection<String> opened, java.util.Collection<String> reduced) {
        if (loader != null) return false;
        loader = island;
        open = Set.copyOf(opened);
        arrays = Set.copyOf(reduced);
        return true;
    }

    /**
     * The launch's step after {@link Island#build} and before any entrypoint: installs
     * {@code built} here (when it may answer) and records its status, key, classes and open
     * entries in the host ({@link decaf.rt.Bridge#islandReport}), once. The host routes a shape
     * call to the island only after this, only for an open entry, and only when every operand
     * converts; a CLOSED island is reported too, so the host's routes count, as without one.
     * Returns whether the host recorded the report.
     */
    public static boolean publish(Island built) {
        if (built == null) return false;
        install(built);
        return report(built.status().name(), built.key(), built.set().classes, built.openEntries());
    }

    /** {@link #publish(Island)} for an island an earlier launch built. */
    static boolean publish(StoredIsland stored, ClassLoader parent) {
        install(stored, parent);
        return report(stored.status, stored.islandKey, stored.islandClasses, stored.open);
    }

    private static boolean report(String status, String key, java.util.Collection<String> classes, java.util.Collection<String> open) {
        return decaf.rt.Bridge.islandReport(status, key,
                classes.stream().map(n -> n.replace('.', '/')).sorted().toArray(String[]::new), open.toArray(String[]::new));
    }

    /**
     * One routed call. {@code owner} is an internal name, {@code desc} the method's descriptor (a
     * field's type for {@link #STATIC_FIELD}). {@code receiver} is a slot or -1. Each argument is
     * a box for a primitive parameter; for a reference parameter null, an {@code Integer} slot, a
     * {@code double[6]} (an {@code AABB} to make) or a {@code String} {@code "owner|NAME"} (a
     * constant to read); for a reference array parameter an {@code Object[]} of such objects.
     */
    public static synchronized Object[] call(String owner, String name, String desc, int kind, int receiver, Object[] args) {
        if (loader == null) return counted("no island installed");
        // The host routes only open entries here; the boundary checks again so that no other path
        // (a stale route, a bridge bug) runs a member the per-entry rule did not open.
        if (kind != CONSTRUCTOR && !open.contains(owner + "." + name + desc)) return counted("entry not open " + owner + "." + name + desc);
        if (IslandHits.spoiled() != null) return counted("an abort interrupted the initializer of " + IslandHits.spoiled());
        long before = IslandHits.mark();
        Object[] out;
        try {
            out = invoke(owner, name, desc, kind, receiver, args);
        } catch (Throwable t) {
            // Edges, slice stubs, link errors, anything else: a count, never a fallback.
            out = counted("island call threw " + t.getClass().getName());
        }
        if (IslandHits.mark() != before) out = counted("an island abort was swallowed inside the call");
        return out;
    }

    /**
     * {@code VoxelShape.forAllBoxes} on island shape {@code receiver}: the boxes in call order,
     * six doubles each, collected through a consumer the island calls (the bridge then hands them
     * to the mod's consumer, as P9 does for host shapes), or {@code null} when the call counts.
     */
    public static synchronized double[] boxes(int receiver) {
        if (loader == null) return null;
        if (!open.contains(VOXEL_SHAPE.replace('.', '/') + ".forAllBoxes(Lnet/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer;)V")) return null;
        if (IslandHits.spoiled() != null) return null;
        long before = IslandHits.mark();
        try {
            Object shape = object(receiver);
            Class<?> consumerType = Class.forName("net.minecraft.world.phys.shapes.Shapes$DoubleLineConsumer", false, loader);
            List<double[]> found = new ArrayList<>();
            Object consumer = Proxy.newProxyInstance(loader, new Class<?>[] {consumerType}, (proxy, method, a) -> {
                if (method.getName().equals("consume") && a != null && a.length == 6) {
                    double[] box = new double[6];
                    for (int i = 0; i < 6; i++) box[i] = (Double) a[i];
                    found.add(box);
                    return null;
                }
                throw new Refused("the forAllBoxes consumer was asked " + method.getName());
            });
            Class<?> shapeType = Class.forName(VOXEL_SHAPE, false, loader);
            MethodHandle forAll = MethodHandles.publicLookup().findVirtual(shapeType, "forAllBoxes",
                    MethodType.methodType(void.class, consumerType));
            forAll.invoke(shape, consumer);
            if (IslandHits.mark() != before) return null;
            double[] flat = new double[found.size() * 6];
            for (int i = 0; i < found.size(); i++) System.arraycopy(found.get(i), 0, flat, i * 6, 6);
            return flat;
        } catch (Throwable t) {
            return null;
        }
    }

    private static Object[] invoke(String owner, String name, String desc, int kind, int receiver, Object[] args) throws Throwable {
        Class<?> type = Class.forName(owner.replace('/', '.'), true, loader);
        MethodHandles.Lookup lookup = MethodHandles.publicLookup();
        if (kind == STATIC_FIELD) {
            Field f = type.getField(name);
            if (!java.lang.reflect.Modifier.isStatic(f.getModifiers())) return counted("not a static field");
            return result(f.get(null), f.getType());
        }
        MethodType mt = MethodType.fromMethodDescriptorString(desc, loader);
        Object[] values = new Object[mt.parameterCount()];
        if (args == null || args.length != values.length) return counted("argument count");
        for (int i = 0; i < values.length; i++) {
            if (args[i] instanceof Object[] && !arrays.contains(owner + "." + name + desc)) return counted("array operand of " + owner + "." + name + desc);
            values[i] = argument(args[i], mt.parameterType(i));
        }
        Object out;
        switch (kind) {
            // Fixed arity: a varargs method takes its array as it is, never collected into another.
            case STATIC -> out = lookup.findStatic(type, name, mt).asFixedArity().invokeWithArguments(values);
            case VIRTUAL -> {
                Object self = object(receiver);
                if (!type.isInstance(self)) return counted("receiver is not a " + owner);
                MethodHandle h = lookup.findVirtual(type, name, mt);
                Object[] all = new Object[values.length + 1];
                all[0] = self;
                System.arraycopy(values, 0, all, 1, values.length);
                out = h.invokeWithArguments(all);
            }
            case CONSTRUCTOR -> out = lookup.findConstructor(type, mt).invokeWithArguments(values);
            default -> {
                return counted("call kind " + kind);
            }
        }
        return result(out, kind == CONSTRUCTOR ? type : mt.returnType());
    }

    /** Converts one bridge argument for a parameter of type {@code p}. */
    private static Object argument(Object a, Class<?> p) throws Throwable {
        if (p.isPrimitive()) {
            if (a instanceof Number n) {
                if (p == int.class) return n.intValue();
                if (p == long.class) return n.longValue();
                if (p == double.class) return n.doubleValue();
                if (p == float.class) return n.floatValue();
                if (p == short.class) return n.shortValue();
                if (p == byte.class) return n.byteValue();
                if (p == char.class) return (char) n.intValue();
                if (p == boolean.class) return n.intValue() != 0;
            }
            if (a instanceof Boolean b && p == boolean.class) return b;
            throw new Refused("argument for " + p + " is " + a);
        }
        if (a == null) return null;
        if (a instanceof Object[] elements) {
            Class<?> component = p.getComponentType();
            if (component == null || component.isPrimitive() || component.isArray()) throw new Refused("an array for " + p);
            Object[] copy = (Object[]) java.lang.reflect.Array.newInstance(component, elements.length);
            // Storing an element of another type throws, and the call counts.
            for (int i = 0; i < elements.length; i++) copy[i] = argument(elements[i], component);
            return copy;
        }
        if (a instanceof Integer slot) return object(slot);
        if (a instanceof double[] d && d.length == 6) {
            // Making the box runs woven AABB code, so it needs an open entry like any call.
            if (!open.contains(AABB_NEW)) throw new Refused("AABB's constructor is not open");
            Class<?> aabb = Class.forName(AABB_CLASS, true, loader);
            return MethodHandles.publicLookup().findConstructor(aabb,
                    MethodType.methodType(void.class, double.class, double.class, double.class, double.class, double.class, double.class))
                    .invokeWithArguments(d[0], d[1], d[2], d[3], d[4], d[5]);
        }
        if (a instanceof String c) {
            int bar = c.indexOf('|');
            String owner = c.substring(0, bar), field = c.substring(bar + 1);
            Set<String> names = CONSTANTS.get(owner);
            if (names == null || !names.contains(field)) throw new Refused("not a convertible constant " + c);
            requireConstant(owner, field);
            return Class.forName(owner.replace('/', '.'), true, loader).getField(field).get(null);
        }
        throw new Refused("argument " + a.getClass().getName());
    }

    /** Reading a constant runs its owner's initializer: its static field must be an open entry. */
    private static void requireConstant(String owner, String field) {
        if (!open.contains(owner + "." + field + "L" + owner + ";")) throw new Refused("constant not open " + owner + "." + field);
    }

    /** Converts one island result of declared type {@code t}. */
    private static Object[] result(Object v, Class<?> t) throws ReflectiveOperationException {
        if (t == void.class) return new Object[] {VALUE, null};
        if (t.isPrimitive() || v == null || v instanceof String || v instanceof Number || v instanceof Boolean
                || v instanceof Character) {
            return new Object[] {VALUE, v};
        }
        Class<?> c = v.getClass();
        if (c.getClassLoader() == loader && c.getName().equals(AABB_CLASS)) {
            double[] d = new double[6];
            String[] names = {"minX", "minY", "minZ", "maxX", "maxY", "maxZ"};
            for (int i = 0; i < 6; i++) d[i] = c.getField(names[i]).getDouble(v);
            return new Object[] {AABB, d};
        }
        for (var e : CONSTANTS.entrySet()) {
            Class<?> owner = Class.forName(e.getKey().replace('/', '.'), false, loader);
            if (!owner.isInstance(v)) continue;
            for (String n : e.getValue()) {
                requireConstant(e.getKey(), n);
                if (owner.getField(n).get(null) == v) return new Object[] {CONSTANT, e.getKey() + "|" + n};
            }
        }
        return new Object[] {OBJECT, slot(v), family(v)};
    }

    /** The host family of island object {@code v} ({@code voxel_shape_gate::island_declared_types}). */
    private static String family(Object v) throws ClassNotFoundException {
        if (Class.forName(VOXEL_SHAPE, false, loader).isInstance(v)) return "vs";
        if (v.getClass().getName().equals(VEC3_CLASS) && v.getClass().getClassLoader() == loader) return "v3";
        if (Class.forName(DISCRETE, false, loader).isInstance(v)) return "dvs";
        if (Class.forName(BOOLEAN_OP, false, loader).isInstance(v)) return "op";
        if (instance("it.unimi.dsi.fastutil.doubles.DoubleList", v, loader)) return "dl";
        if (v instanceof List<?>) return "list";
        return "obj";
    }

    private static boolean instance(String className, Object v, ClassLoader loader) {
        try {
            return Class.forName(className, false, loader).isInstance(v);
        } catch (ClassNotFoundException absent) {
            return false;
        }
    }

    private static int slot(Object v) {
        Integer s = slots.get(v);
        if (s != null) return s;
        objects.add(v);
        slots.put(v, objects.size() - 1);
        return objects.size() - 1;
    }

    private static Object object(int slot) {
        if (slot < 0 || slot >= objects.size()) throw new Refused("no island object in slot " + slot);
        return objects.get(slot);
    }

    /** A call the boundary itself cannot make (a bad slot, an operand it cannot convert): counted. */
    private static final class Refused extends RuntimeException {
        Refused(String why) {
            super(why, null, false, false);
        }
    }

    private static Object[] counted(String why) {
        return new Object[] {COUNTED, why};
    }
}
