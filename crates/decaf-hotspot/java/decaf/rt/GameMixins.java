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
            // The game would have gone on, perhaps to Core Lib's overrides or Fabric's unmap.
            switch (target.replace('.', '/')) {
                case "net/minecraft/core/MappedRegistry", "net/minecraft/core/DefaultedMappedRegistry",
                        "net/minecraft/core/WritableRegistry", "net/minecraft/core/DefaultedRegistry",
                        "net/minecraft/core/Registry" -> Bridge.exposeRegistryKeys();
                default -> {}
            }
            return new Refused(text(operation));
        }

        String text(String operation) {
            return "unwoven game interface: mod=" + mod + " mixin=" + mixin
                    + " target=" + target + " observation=" + operation;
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
    // whose superclass chain reaches one (wave 1220 P4). Only ever grows, except once at
    // selection's end (settle, M1).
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
    // Only ever grows, except once at selection's end (settle, M1).
    private static final Set<String> targeted = ConcurrentHashMap.newKeySet();

    public static void markTargeted(String target) {
        targeted.add(target.replace('/', '.'));
    }

    public static boolean targeted(String name) {
        return targeted.contains(name.replace('/', '.'));
    }

    /**
     * M1 (docs/hotspot/mixin.md, "Plugin decisions"): once Mixin has selected, keep only the
     * targets of mixins it may still apply. The config lists marked every listed mixin's
     * targets before any plugin ran; a target only a mixin whose plugin declined it named
     * leaves {@link #targeted} and {@link #syncedData}. The one time either set shrinks: an
     * answer read before this was the conservative one.
     */
    public static void settle(Set<String> stillTargeted, Set<String> stillSyncedData) {
        Set<String> keep = ConcurrentHashMap.newKeySet();
        for (String name : stillTargeted) keep.add(name.replace('/', '.'));
        targeted.retainAll(keep);
        keep = ConcurrentHashMap.newKeySet();
        for (String name : stillSyncedData) keep.add(name.replace('/', '.'));
        syncedData.retainAll(keep);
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

    /** The interface WorldWeaver's Mixin adds to {@code PoiType} (docs/hotspot/bridge.md). */
    public static final String POI_EXTENSION = "de/ambertation/wover/poi/api/PoiTypeExtension";
    private static final String POI_TYPE = "net.minecraft.world.entity.ai.village.poi.PoiType";
    private static final String POI_MIXIN = "de.ambertation.wover.poi.mixin.PoiTypeMixin";

    /** Whether the only class the call below can mean is that Mixin's, on a real {@code PoiType}. */
    private static boolean poiType(Object value) {
        if (value == null || !value.getClass().getName().equals(POI_TYPE)
                || Placeholders.isPlaceholder(value)) return false;
        var targets = index.byInterface.get(POI_EXTENSION);
        Missing row = targets == null ? null : targets.get(POI_TYPE);
        return row != null && row.mixin.equals(POI_MIXIN);
    }

    /**
     * Whether {@code value} has {@link #POI_EXTENSION} in the game: a type the mod constructed
     * or the game registered, in a launch whose Mixins on the class are the pinned files. The
     * object is still the shim, so a rewritten cast leaves it uncast. False keeps the ordinary
     * check, which refuses.
     */
    public static boolean poiExtended(Object value) {
        return poiType(value) && Bridge.poiExtended(value);
    }

    /**
     * {@code wover_setTag(tag)} on such a type. The Mixin stores the tag in a field of its own, which
     * only its handler on {@code is} and {@code wover_getTag} read. The first stays counted and the
     * second refused, so nothing is kept here and the bridge counts the tag as not delivered.
     */
    public static boolean poiSetTag(Object value, Object tag) {
        return poiType(value) && !Placeholders.isPlaceholder(tag) && Bridge.recordPoiTag(value, tag);
    }

    /** The interface ServerCore's Mixin adds to {@code MobCategory} (docs/hotspot/mixin.md). */
    public static final String CATEGORY_EXTENSION = "me/wesley1808/servercore/common/interfaces/IMobCategory";
    private static final String CATEGORY = "net.minecraft.world.entity.MobCategory";
    private static final String CATEGORY_MIXIN =
            "me.wesley1808.servercore.mixin.features.dynamic.MobCategoryMixin";
    /** {@link #categoryWrite}: the fields of the Mixin, as {@code bridge/mob_categories.rs} numbers them. */
    public static final int CATEGORY_CAPACITY = 0, CATEGORY_DESPAWN = 1, CATEGORY_INTERVAL = 2;
    private static final int CATEGORY_SCALE = 3;

    /** The row of that Mixin, when {@code value} is a real {@code MobCategory}. */
    private static Missing category(Object value) {
        if (value == null || !value.getClass().getName().equals(CATEGORY)
                || Placeholders.isPlaceholder(value)) return null;
        var targets = index.byInterface.get(CATEGORY_EXTENSION);
        Missing row = targets == null ? null : targets.get(CATEGORY);
        return row != null && row.mixin.equals(CATEGORY_MIXIN) ? row : null;
    }

    /**
     * Whether {@code value} has {@link #CATEGORY_EXTENSION} in the game: a constant of the enum, in
     * a launch whose Mixins on it are the pinned files. The object is still the shim, so a rewritten
     * cast leaves it uncast. False keeps the ordinary check, which refuses.
     */
    public static boolean categoryExtended(Object value) {
        return category(value) != null && Bridge.categoryExtended(value);
    }

    /** {@code servercore$getOriginalCapacity()} on such a constant. */
    public static int categoryCapacity(Object value) {
        long capacity = Bridge.categoryCapacity(value);
        if (capacity == Long.MIN_VALUE) throw unproved(value);
        return (int) capacity;
    }

    /**
     * One store of {@code servercore$modifySpawningConfig}. The live world does not get it: the
     * bridge counts it, and stops answering a getter whose value it changes.
     */
    public static void categoryWrite(Object value, int stored, int field) {
        if (!Bridge.recordCategoryWrite(value, field, stored)) throw unproved(value);
    }

    /** {@code servercore$modifyCapacity(factor)}, counted the same way. */
    public static void categoryScale(Object value, double factor) {
        if (!Bridge.recordCategoryWrite(value, CATEGORY_SCALE, factor)) throw unproved(value);
    }

    // The launch's evidence went away after categoryExtended was asked.
    private static Refused unproved(Object value) {
        Missing row = category(value);
        return row != null ? row.refusal(CATEGORY_EXTENSION)
                : new Refused("unwoven game interface: observation=" + CATEGORY_EXTENSION);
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

    // In an `inherited` answer: some class on the way could not be read, so more may be missing.
    private static final String UNREAD = "?";

    private static void collect(String name, Set<String> names) {
        // Keep following JDK parents. A game target can inherit a repeated
        // interface (such as Iterable) through its library superclass.
        if (!names.add(name) || name.equals("java/lang/Object")) return;
        try (var in = GameMixins.class.getResourceAsStream("/" + name + ".class")) {
            if (in == null) {
                names.add(UNREAD);
                return;
            }
            var model = ClassFile.of().parse(in.readAllBytes());
            model.superclass().ifPresent(parent -> collect(parent.asInternalName(), names));
            for (var iface : model.interfaces()) collect(iface.asInternalName(), names);
        } catch (IOException | IllegalArgumentException unavailable) {
            // Missing edges cannot establish that the relationship already exists.
            names.add(UNREAD);
        }
    }

    private static final String BLOCK = "net/minecraft/world/level/block/Block";

    /**
     * Whether a selected mixin may add {@code iface} to a vanilla block the host knows by id.
     * Its carrier is a plain {@code Block}, so {@link #checkName} sees only the mixins on
     * {@code Block} and above. {@code exact} is the block's class, or null when unknown: then
     * every class a block can have counts. Returns the refusal's text, or null when no mixin can.
     * The bridge calls this while it holds its state, so it builds no {@link Refused} (which
     * logs itself through a native).
     */
    public static String unwovenBlock(String iface, String exact) {
        var targets = index.byInterface.get(iface);
        if (targets == null) return null;
        Set<String> known = exact == null ? Set.of() : inherited.computeIfAbsent(exact, GameMixins::inherited);
        // Without the bytes of the class and all above it, a target may be missing from them.
        boolean certain = known.contains(BLOCK) && !known.contains(UNREAD);
        if (!certain) known = inherited.computeIfAbsent(BLOCK, GameMixins::inherited);
        if (known.contains(iface)) return null;
        for (Missing row : targets.values()) {
            String target = row.target.replace('.', '/');
            if (known.contains(target) || !certain && mayBeBlock(target)) return row.text(iface);
        }
        return null;
    }

    /**
     * The block class {@code exact} with every class and interface above it (internal names), as
     * their 26.3 files say. Null when one of them can't be read, or when {@code injected} names one:
     * the classes to which a class tweak adds the interface the caller asks about
     * ({@link ModClassLoader#missingInjection}), or null for none.
     */
    static String[] blockTypes(String exact, String injected) {
        Set<String> types = inherited.computeIfAbsent(exact, GameMixins::inherited);
        if (!types.contains(BLOCK) || types.contains(UNREAD)) return null;
        if (injected != null) {
            for (String type : types) {
                if (injected.contains(";" + type.replace('/', '.') + ";")) return null;
            }
        }
        return types.toArray(String[]::new);
    }

    // A class that doesn't extend Block is no block's. An interface may be some block's, and
    // so may a class whose bytes can't be read.
    private static boolean mayBeBlock(String target) {
        if (inherited.computeIfAbsent(target, GameMixins::inherited).contains(BLOCK)) return true;
        try (var in = GameMixins.class.getResourceAsStream("/" + target + ".class")) {
            return in == null
                    || (ClassFile.of().parse(in.readAllBytes()).flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0;
        } catch (IOException | IllegalArgumentException unavailable) {
            return true;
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
