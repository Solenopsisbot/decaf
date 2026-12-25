package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Executable;
import java.lang.reflect.Field;
import java.lang.reflect.Member;
import java.lang.reflect.Modifier;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * A filtered Mixin cannot add a child-loader interface to an already defined parent
 * class. Keep names, never load a mixin (or resolve an optional interface) to check a
 * cast. H7 has one mod set per VM. Publish before plugin code and retain for callbacks.
 */
public final class GameMixins {
    private GameMixins() {}

    public record Missing(String mod, String mixin, String target, Set<String> interfaces) {
        Refused refusal(String operation) {
            return new Refused("unwoven game interface: mod=" + mod + " mixin=" + mixin
                    + " target=" + target + " observation=" + operation);
        }
    }

    private record Index(Map<String, Map<String, Missing>> byInterface, Map<String, Missing> direct) {}
    private static volatile Index index = new Index(Map.of(), Map.of());

    public static void install(Iterable<Missing> rows) {
        Map<String, Map<String, Missing>> byInterface = new HashMap<>();
        Map<String, Missing> direct = new HashMap<>();
        for (Missing row : rows) {
            for (String iface : row.interfaces) {
                byInterface.computeIfAbsent(iface, k -> new LinkedHashMap<>()).putIfAbsent(row.target, row);
                direct.putIfAbsent(row.target, row);
            }
        }
        index = new Index(byInterface, direct);
    }

    public static boolean query(String name) {
        return switch (name) {
            case "isInstance", "cast", "isAssignableFrom", "asSubclass",
                    "getInterfaces", "getGenericInterfaces", "getAnnotatedInterfaces" -> true;
            default -> false;
        };
    }

    public static void observe(String name, Class<?> receiver, Object argument) {
        if (receiver == null) return;
        switch (name) {
            case "isInstance", "cast" -> check(receiver, argument);
            case "isAssignableFrom" -> {
                if (argument instanceof Class<?> source) checkType(receiver, source);
            }
            case "asSubclass" -> {
                if (argument instanceof Class<?> target) checkType(target, receiver);
            }
            default -> {
                // These three Class APIs enumerate *direct* interfaces only.
                Missing row = index.direct.get(receiver.getName());
                if (row != null) throw row.refusal(name);
            }
        }
    }

    // Game classes (dotted names) whose static initializer a selected game-target mixin may
    // change the synchronized-data id pool of (Configs.touchesSyncedData). HotSpot never applies
    // a game-target mixin, so the bridge's SynchedEntityData.defineId model refuses any class
    // whose superclass chain reaches one (wave 1220 P4). Only ever grows.
    private static final Set<String> syncedData = ConcurrentHashMap.newKeySet();

    public static void markSyncedData(String target) {
        syncedData.add(target.replace('/', '.'));
    }

    public static boolean syncedData(String name) {
        return syncedData.contains(name.replace('/', '.'));
    }

    // Every game class (dotted name) a selected game-target mixin names (Configs.gameTarget, fed
    // by MixinWeaver.readSelection from Mixin's own selection and by the unwoven config lists).
    // HotSpot applies none of them, so a value the bridge answers from a class's 26.3 bytecode
    // is exact only for a class no such mixin targets: wave 1220 P4's models count otherwise.
    // Only ever grows.
    private static final Set<String> targeted = ConcurrentHashMap.newKeySet();

    // Method-level hooks recorded alongside `targeted` for audited client-key carriers
    // (bridge/client_keys.rs). A class in `targeted` with no entry here, or whose set contains
    // "*", is treated as class-wide hooked (fail closed). Only ever grows.
    private static final Map<String, Set<String>> methodHooks = new ConcurrentHashMap<>();
    private static volatile java.util.function.BooleanSupplier methodHookExtensionsSafe = () -> true;

    public static void markTargeted(String target) {
        targeted.add(target.replace('/', '.'));
    }

    public static void setMethodHookExtensionsSafe(java.util.function.BooleanSupplier check) {
        methodHookExtensionsSafe = check != null ? check : () -> false;
    }

    public static void markMethodHooks(String target, Set<String> hooks) {
        String dotted = target.replace('/', '.');
        var set = methodHooks.computeIfAbsent(dotted, k -> ConcurrentHashMap.newKeySet());
        if (hooks == null) {
            set.add("*");
        } else {
            set.addAll(hooks);
        }
    }

    public static void markAllTargetedOpaque() {
        for (String target : targeted) {
            methodHooks.computeIfAbsent(target, k -> ConcurrentHashMap.newKeySet()).add("*");
        }
    }

    public static boolean targeted(String name) {
        return targeted.contains(name.replace('/', '.'));
    }

    /**
     * Whether a selected game-target mixin may alter {@code target#name+descriptor}.
     * Fails closed: if {@code target} was marked via {@link #markTargeted} without method
     * hook provenance, or if any unverified non-builtin Mixin {@code IExtension} (or live
     * MixinSquared annotation adjuster) is active, returns {@code true}.
     */
    public static boolean methodHooked(String target, String name, String descriptor) {
        String dotted = target.replace('/', '.');
        if (!targeted.contains(dotted)) return false;
        if (!methodHookExtensionsSafe.getAsBoolean()) return true;
        Set<String> hooks = methodHooks.get(dotted);
        if (hooks == null || hooks.contains("*")) return true;
        return hooks.contains(name) || (descriptor != null && !descriptor.isEmpty() && hooks.contains(name + descriptor));
    }

    // Whether a selected mixin targets the runtime class of `object`, one of its superclasses or
    // any interface they implement: every class whose method an invokevirtual/invokeinterface
    // on `object` can resolve to (a serializer's createAccessor, say). A class only named
    // alongside (EntityDataSerializers, whose <clinit> and registerSerializer Fabric API hooks)
    // is not one of them.
    public static boolean targetedType(Object object) {
        if (object == null || targeted.isEmpty()) return false;
        java.util.ArrayDeque<Class<?>> todo = new java.util.ArrayDeque<>();
        java.util.Set<Class<?>> seen = new java.util.HashSet<>();
        todo.add(object.getClass());
        while (!todo.isEmpty()) {
            Class<?> type = todo.poll();
            if (!seen.add(type)) continue;
            if (targeted.contains(type.getName())) return true;
            // ArrayDeque refuses null: Object and interfaces have no superclass.
            Class<?> parent = type.getSuperclass();
            if (parent != null) todo.add(parent);
            for (Class<?> face : type.getInterfaces()) todo.add(face);
        }
        return false;
    }

    private static final StackWalker SYNCED_DATA_WALK =
            StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    // The class whose code called SynchedEntityData.defineId on this thread: the frame right
    // after the shim's own, or null. Called by the bridge (bridge/entity_data.rs) while it
    // answers that call, so the shim frame is on this stack; never calls a native.
    public static Class<?> syncedDataCaller() {
        return SYNCED_DATA_WALK.walk(frames -> frames
                .dropWhile(f -> !f.getClassName().equals("net.minecraft.network.syncher.SynchedEntityData")
                        || !f.getMethodName().equals("defineId"))
                .skip(1)
                .findFirst()
                .<Class<?>>map(StackWalker.StackFrame::getDeclaringClass)
                .orElse(null));
    }

    public static boolean added(String iface) {
        return index.byInterface.containsKey(iface);
    }

    private static boolean added(Class<?> type) {
        while (type.isArray()) type = type.componentType();
        return type.isInterface() && added(type.getName().replace('.', '/'));
    }

    // A mixin can repeat a relationship the parent already has (including
    // through a superclass). Inspect parent bytes without defining any class.
    private static final Map<String, Set<String>> inherited = new ConcurrentHashMap<>();

    private static Set<String> inherited(String target) {
        Set<String> names = new HashSet<>();
        collect(target.replace('.', '/'), names);
        return Set.copyOf(names);
    }

    private static void collect(String name, Set<String> names) {
        if (!names.add(name) || name.equals("java/lang/Object")) return;
        try (var in = GameMixins.class.getResourceAsStream("/" + name + ".class")) {
            if (in == null) return;
            var model = ClassFile.of().parse(in.readAllBytes());
            model.superclass().ifPresent(parent -> collect(parent.asInternalName(), names));
            for (var iface : model.interfaces()) collect(iface.asInternalName(), names);
        } catch (IOException | IllegalArgumentException unavailable) {
            // Missing edges cannot establish that the relationship already exists.
        }
    }

    // JDK code may perform the eventual store or cast without a mod frame.
    // Attribute the refusal to the first selected contributor for this interface.
    public static void requireWoven(String iface, String operation) {
        var targets = index.byInterface.get(iface);
        if (targets == null) return;
        for (Missing row : targets.values()) {
            if (!inherited.computeIfAbsent(row.target, GameMixins::inherited).contains(iface))
                throw row.refusal(operation + " " + iface);
        }
    }

    public static void requireWoven(Class<?> type, String operation) {
        if (type != null && added(type)) {
            while (type.isArray()) type = type.componentType();
            requireWoven(type.getName().replace('.', '/'), operation);
        }
    }

    // Combinators can hide the original signature behind an erased handle.
    public static void combinator(String name, Object[] arguments) {
        if (index.direct.isEmpty()) return;
        for (Object argument : arguments) {
            if (argument instanceof Class<?> type) requireWoven(type, name);
            if (argument instanceof MethodHandle handle) signature(handle.type(), name);
            if (argument instanceof MethodType type) signature(type, name);
        }
    }

    private static void signature(MethodType type, String name) {
        requireWoven(type.returnType(), name);
        for (Class<?> parameter : type.parameterList()) requireWoven(parameter, name);
    }

    public static void receiver(Object value, String iface) {
        if (value != null) checkName(value.getClass(), iface);
    }

    /** Reflection performs implicit receiver and argument conversions before entering mod code. */
    public static boolean reflective(Member member) {
        if (index.direct.isEmpty()) return false;
        if (!Modifier.isStatic(member.getModifiers()) && added(member.getDeclaringClass())) return true;
        if (member instanceof Executable method) {
            for (Class<?> type : method.getParameterTypes()) if (added(type)) return true;
        }
        return member instanceof Field f && added(f.getType());
    }

    public static void conversions(Member member, String operation, Object[] args) {
        if (!Modifier.isStatic(member.getModifiers()) && !(member instanceof java.lang.reflect.Constructor<?>))
            check(member.getDeclaringClass(), args[1]);
        if (member instanceof Field f && operation.equals("set")) check(f.getType(), args[2]);
        if (member instanceof Executable method && args[args.length - 1] instanceof Object[] values
                && values.length == method.getParameterCount()) {
            Class<?>[] types = method.getParameterTypes();
            Object[] copy = values.clone();
            args[args.length - 1] = copy;
            for (int i = 0; i < types.length; i++) check(types[i], copy[i]);
        }
    }

    public static void check(Class<?> target, Object value) {
        if (value != null) checkType(target, value.getClass());
    }

    private static void checkType(Class<?> target, Class<?> source) {
        if (!target.isAssignableFrom(source)) checkName(source, target.getName().replace('.', '/'));
    }

    public static void checkName(Class<?> source, String iface) {
        while (iface.startsWith("[") && source.isArray()) {
            source = source.componentType();
            iface = iface.substring(1);
            if (iface.startsWith("L") && iface.endsWith(";")) iface = iface.substring(1, iface.length() - 1);
        }
        var targets = index.byInterface.get(iface);
        if (targets == null || source.isArray() || source.isPrimitive()) return;
        Missing row = find(source, targets);
        if (row != null && !implementsName(source, iface.replace('/', '.'))) throw row.refusal(iface);
    }

    // Check only failed labels preceding the JDK's match (and respect a guard restart).
    static MethodHandle typeSwitch(MethodHandle base, Object[] labels) {
        try {
            MethodHandle check = MethodHandles.lookup().findStatic(GameMixins.class, "checkLabels",
                    MethodType.methodType(int.class, Object[].class, int.class, Object.class, int.class));
            check = check.bindTo(labels).asType(base.type().insertParameterTypes(0, int.class));
            return MethodHandles.foldArguments(check, base);
        } catch (ReflectiveOperationException impossible) {
            throw new AssertionError(impossible);
        }
    }

    private static int checkLabels(Object[] labels, int result, Object selector, int restart) {
        for (int i = restart; i < result; i++) {
            if (labels[i] instanceof Class<?> type) check(type, selector);
        }
        return result;
    }

    // An inexact invocation (including an explicit asType adapter) may cast an
    // argument before reaching the target, or cast its result on the way out.
    // Check values on the wide side of those conversions. Never run a target twice.
    public static MethodHandle adapt(MethodHandle handle, MethodType requested) {
        if (handle == null || requested == null || index.direct.isEmpty()) return handle;
        MethodType actual = handle.type();
        if (handle.isVarargsCollector()) {
            signature(actual, "varargs");
            signature(requested, "varargs");
        }
        if (actual.equals(requested) || actual.parameterCount() != requested.parameterCount()) return handle;
        MethodHandle result = handle;
        if (narrows(actual.returnType(), requested.returnType())) {
            result = MethodHandles.filterReturnValue(result, filter(actual.returnType(), requested.returnType()));
        }
        for (int i = 0; i < actual.parameterCount(); i++) {
            Class<?> from = requested.parameterType(i), to = actual.parameterType(i);
            if (narrows(from, to)) {
                result = MethodHandles.filterArguments(result.asType(requested), i, filter(from, to));
            }
        }
        return result;
    }

    public static MethodHandle generic(MethodHandle handle) {
        if (handle == null || index.direct.isEmpty()) return handle;
        if (handle.isVarargsCollector()) {
            signature(handle.type(), "varargs");
            return handle;
        }
        return adapt(handle, MethodType.genericMethodType(handle.type().parameterCount()));
    }

    public static void bind(MethodHandle handle, Object value) {
        if (handle != null && handle.type().parameterCount() > 0) check(handle.type().parameterType(0), value);
    }

    private static boolean narrows(Class<?> from, Class<?> to) {
        return !from.isPrimitive() && added(to) && !to.isAssignableFrom(from);
    }

    private static MethodHandle filter(Class<?> from, Class<?> to) {
        try {
            MethodHandle check = MethodHandles.lookup().findStatic(GameMixins.class, "check",
                    MethodType.methodType(void.class, Class.class, Object.class)).bindTo(to);
            return MethodHandles.foldArguments(MethodHandles.identity(from),
                    check.asType(MethodType.methodType(void.class, from)));
        } catch (ReflectiveOperationException impossible) {
            throw new AssertionError(impossible);
        }
    }

    /** Preserve the JDK lookup's access checks, then guard each use, including bound handles. */
    public static MethodHandle guard(MethodHandle original, String name, Class<?> bound)
            throws ReflectiveOperationException {
        MethodHandle before = MethodHandles.lookup().findStatic(GameMixins.class, "observe",
                MethodType.methodType(void.class, String.class, Class.class, Object.class)).bindTo(name);
        if (bound != null) before = before.bindTo(bound);
        if (before.type().parameterCount() > original.type().parameterCount())
            before = MethodHandles.insertArguments(before, before.type().parameterCount() - 1, (Object) null);
        return MethodHandles.foldArguments(original, before.asType(original.type().changeReturnType(void.class)));
    }

    private static Missing find(Class<?> source, Map<String, Missing> targets) {
        for (Class<?> c = source; c != null; c = c.getSuperclass()) {
            Missing row = targets.get(c.getName());
            if (row != null) return row;
            for (Class<?> i : c.getInterfaces()) {
                row = find(i, targets);
                if (row != null) return row;
            }
        }
        return null;
    }

    private static boolean implementsName(Class<?> source, String name) {
        for (Class<?> c = source; c != null; c = c.getSuperclass()) {
            if (c.getName().equals(name)) return true;
            for (Class<?> i : c.getInterfaces()) if (implementsName(i, name)) return true;
        }
        return false;
    }
}
