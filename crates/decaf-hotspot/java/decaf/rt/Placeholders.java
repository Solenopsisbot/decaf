package decaf.rt;

import static java.lang.classfile.ClassFile.ACC_FINAL;
import static java.lang.classfile.ClassFile.ACC_PRIVATE;
import static java.lang.classfile.ClassFile.ACC_PUBLIC;
import static java.lang.classfile.ClassFile.ACC_SUPER;
import static java.lang.classfile.ClassFile.ACC_SYNTHETIC;
import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_String;

import decaf.rt.placeholder.DispenserBehaviors;
import decaf.rt.placeholder.ManipulatorWrites;
import decaf.rt.placeholder.PoiMapWrites;
import java.lang.classfile.ClassFile;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.invoke.MutableCallSite;
import java.lang.invoke.StringConcatException;
import java.lang.invoke.StringConcatFactory;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.runtime.SwitchBootstraps;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;

/**
 * Placeholders for the answers of counted host calls (#705; docs/hotspot/bridge.md,
 * "Placeholders").
 *
 * <p>The interpreter answers a counted reference call with an {@code UnknownValue} that a mod
 * may store, pass to jar code and return, and that refuses every use. HotSpot hands the mod a
 * Java object that does the same, as far as the JVM lets an object see its uses:
 *
 * <ul>
 *   <li>An <b>interface</b> or <b>abstract class</b>, {@code java.lang.Object}, or a
 *       <b>non-final concrete shim class</b>: a class generated here, once per declared type,
 *       that implements or extends it and overrides every method it can, including
 *       {@code toString}, {@code hashCode} and {@code equals}, with a body that throws a counted
 *       {@link Refused} naming the call that produced the placeholder. The text is the
 *       interpreter's {@code UnknownValueUsed} text, which H8's harness pairs by member.
 *       Three verified {@code Codec} defaults can wrap an admitted, already-counted
 *       field without using its data. See {@link DfuCodecs#pinnedRegistrationDefaults}.
 *   <li>A <b>final concrete shim class</b>: the shim class itself, allocated without running a
 *       constructor. Every method on it is a bridge stub, and the bridge refuses a placeholder
 *       receiver or argument. It cannot implement {@link Placeholder}, so it is marked instead
 *       ({@link #mark}): a weak identity table, consulted only for objects of a final shim
 *       class that has had a placeholder. The guard below asks {@link #isPlaceholder}, which
 *       answers for both kinds. Its inherited {@code Object} methods are guarded at mod
 *       code's call sites, like {@code getClass()} on every placeholder.
 *   <li>Anything else (a primitive, an array, {@code String}, a box, an enum, any other final
 *       or sealed class, a concrete JDK or library class, an abstract JDK or library class that
 *       keeps state or has methods a placeholder cannot override): no placeholder. The caller
 *       refuses at return, as before.
 * </ul>
 *
 * <p>The counted {@code StructureSettings.CODEC}, {@code settingsCodec} and loot field plans call the real parent
 * {@code MapCodec} constructor and inherits the verified final {@code forGetter}.
 * Otherwise an object is allocated without a constructor ({@code Unsafe.allocateInstance}), so no
 * shim constructor route runs and nothing is counted again. A JDK or library class that is
 * not a shim must be stateless and fully overridable: otherwise its own code would run on an
 * object no constructor initialized, which is a guess.
 *
 * <p>What the JVM answers without asking the object (null checks, {@code ==}, {@code
 * getClass()}, {@code instanceof}, {@code checkcast}, {@code synchronized}, a typed
 * {@code aastore}, {@code String.valueOf} and {@code append} (javac's concatenation), pattern
 * switches, {@code System.identityHashCode}, {@code Objects}' null checks) is not a use the placeholder
 * sees. In mod code H6's rewrite refuses all of these through {@link #checked}, {@link #check},
 * {@link #same}, {@link #store}, {@link #arraycopy} and the bootstraps below. JDK and library
 * code is not rewritten; there the producing call is already counted, so the verdict is never
 * clean (docs/hotspot/bridge.md, "Known gaps").
 */
public final class Placeholders {
    private Placeholders() {}

    /** Generated classes live here, each in a class loader of its own (see {@link Definer}). */
    private static final String PACKAGE = "decaf.rt.placeholder.";
    /** The producing call's interpreter key ({@code ["owner","name","descriptor"]}). */
    private static final String KEY = "$decaf$key";
    private static final String MAPPING = "$decaf$mapping";
    static final String MAP_SIG = "(Ljava/util/function/Function;Ljava/util/function/Function;)"
            + "Lcom/mojang/serialization/Codec;";
    /** The producing call as {@code owner#name descriptor}, for the refusal text. */
    private static final String CALL = "$decaf$call";
    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.Placeholders");
    private static final ClassDesc MARKER = ClassDesc.of("decaf.rt.Placeholder");
    private static final MethodTypeDesc USED = MethodTypeDesc.of(
            ClassDesc.of("decaf.rt.Refused"), CD_Object, CD_String);
    /** The only {@code Object} methods a placeholder overrides. */
    private static final Set<String> OBJECT_METHODS = Set.of(
            "toString()Ljava/lang/String;", "hashCode()I", "equals(Ljava/lang/Object;)Z");

    /** {@code Unsafe.allocateInstance}: an object of a class with no constructor run. */
    private static final MethodHandle ALLOCATE = allocator();

    /**
     * How a declared type gets its placeholder: the class to allocate and its two fields (none
     * for a final shim class allocated as itself), or the reason it has none.
     */
    private record Plan(Class<?> carrier, Field key, Field call, String unsupported) {}

    /** Plans for shim types, whose own methods are all bridge stubs. */
    private static final ClassValue<Plan> SHIM_PLANS = new ClassValue<>() {
        @Override
        protected Plan computeValue(Class<?> type) {
            return plan(type, true);
        }
    };

    /** Plans for JDK and library types, including the guarded DFU defaults below. */
    private static final ClassValue<Plan> PLANS = new ClassValue<>() {
        @Override
        protected Plan computeValue(Class<?> type) {
            return plan(type, false);
        }
    };

    /** The fields of a generated class, for {@link #used} and {@link #key}. */
    private static final ClassValue<Field[]> FIELDS = new ClassValue<>() {
        @Override
        protected Field[] computeValue(Class<?> carrier) {
            if (!Placeholder.class.isAssignableFrom(carrier)) return null;
            try {
                Field key = carrier.getDeclaredField(KEY);
                Field call = carrier.getDeclaredField(CALL);
                key.setAccessible(true);
                call.setAccessible(true);
                return new Field[] {key, call};
            } catch (ReflectiveOperationException | RuntimeException e) {
                return null;
            }
        }
    };

    // ---- making one -----------------------------------------------------------------------

    /**
     * Called by Rust (bridge {@code encode_value}): a placeholder of the declared type
     * {@code type} (internal name) standing for the counted call {@code call} whose
     * interpreter key is {@code key}, or {@code null} when that type cannot have one, which
     * the bridge refuses at return. {@code shim} says that the type is a generated shim. Never
     * throws and never calls a native: the bridge holds its state across this call.
     */
    static Object make(String type, String key, String call, boolean shim) {
        Class<?> declared;
        try {
            declared = Class.forName(type.replace('/', '.'), false, Placeholders.class.getClassLoader());
        } catch (Throwable missing) {
            return null;
        }
        if (declared == Map.class && call.equals(ManipulatorWrites.CALL)) return new ManipulatorWrites(key, call);
        if (declared == Map.class && call.equals(DispenserBehaviors.CALL)) {
            return new DispenserBehaviors(key, call, new WeakReference<>(Driver.loader));
        }
        return make(declared, key, call, shim);
    }

    /** The session's one placeholder of {@code ALL_MANIPULATORS}, once Rust admitted it. */
    private record Manipulators(WeakReference<Object> map, WeightScope scope) {}
    private static volatile Manipulators manipulators;

    /** Any of these changed by a game Mixin may mean another map, lock or key hash. */
    private static final String[] MANIPULATOR_CLASSES = {
        "net/minecraft/world/level/storage/loot/ContainerComponentManipulators",
        "net/minecraft/core/component/DataComponentType",
        "net/minecraft/core/component/DataComponentType$Builder",
        "net/minecraft/core/component/DataComponentType$Builder$SimpleType",
    };

    /**
     * Called by Rust with the bridge state held, so it calls no native. {@code map} answered a
     * counted read of the pinned static field, and Rust has rooted it as the field's one
     * object for the session.
     */
    private static void admitManipulators(Object map, long epoch) {
        if (Driver.loader == null || !(map instanceof ManipulatorWrites)) return;
        manipulators = new Manipulators(new WeakReference<>(map),
                new WeightScope(epoch, new WeakReference<>(Driver.loader)));
    }

    /**
     * Whether {@code map} is the admitted {@code ALL_MANIPULATORS} of the running session and no
     * selected game Mixin names a class its two answers rest on ({@link ManipulatorWrites}).
     */
    public static boolean liveManipulators(Object map) {
        Manipulators field = manipulators;
        if (map == null || field == null || field.map().get() != map
                || !field.scope().active(Carriers.factsEpoch())) return false;
        for (String name : MANIPULATOR_CLASSES) {
            if (GameMixins.targeted(name)) return false;
        }
        return true;
    }

    /** For {@link DispenserBehaviors}: whether {@code loader} is the running session's mod loader. */
    public static boolean currentLoader(WeakReference<?> loader) {
        return Driver.loader != null && loader.get() == Driver.loader;
    }

    /** For {@link ManipulatorWrites}, which is outside this package. */
    public static boolean hostComponentType(Object key) {
        return Carriers.componentType(key);
    }

    /**
     * Structure settings, two crafting recipe fields, weighted defaults and uniform loot
     * fields use this after counting,
     * outside the bridge lock. Ordinary MapCodec answers still refuse at return.
     * This placeholder runs the parent constructor, so CompressorHolder initializes
     * its private cache. The sole non-Object final method, MapCodec.forGetter,
     * simply calls RecordCodecBuilder.of(getter, this). DFU captures the references
     * without touching the getter, keys, codec name, cache or data.
     */
    private static Object makeCountedMapCodec(String key, String call) {
        try {
            Constructor<?> ctor = CountedMapCodecPlan.CTOR;
            if (ctor == null) return null;
            Object placeholder = ctor.newInstance();
            Field[] fields = FIELDS.get(ctor.getDeclaringClass());
            fields[0].set(placeholder, key);
            fields[1].set(placeholder, call);
            return placeholder;
        } catch (Throwable unavailable) {
            return null;
        }
    }

    /** Cache the audited class only. No object or session is retained here. */
    private static final class CountedMapCodecPlan {
        static final Constructor<?> CTOR = constructor();

        private static Constructor<?> constructor() {
            try {
                String pkg = "com.mojang.serialization.";
                ClassLoader parent = Placeholders.class.getClassLoader();
                Class<?> type = Class.forName(pkg + "MapCodec", false, parent);
                if (!Carriers.pinnedClass(type,
                                "13f446155fd0a5bbf2367c85a3997062ebb57dacf30a71a5c8e5d94077d21b05")
                        || !Carriers.pinnedClass(Class.forName(pkg + "CompressorHolder", false, parent),
                                "38b4d2ec1e28f6c6ef6ac2324d8eba3533e796949dfbeeb37b8d3c549bee433d")
                        || !Carriers.pinnedClass(Class.forName(pkg + "Compressable", false, parent),
                                "e6610e0efb52679706aa580151fda5445a71c6e4b467db3d72c400bb0bce561e")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapDecoder", false, parent),
                                "2f4f5da1623c7d2280cae804738354f1a5365f71a836a98cd3475b0c58e929c4")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapEncoder", false, parent),
                                "2054a55a26e3c83e3fdf3e64e199e52d11cf10843aca98c2a2c11e5024ada75c")
                        || !Carriers.pinnedClass(Class.forName(pkg + "codecs.RecordCodecBuilder", false, parent),
                                "2e9444a76586d507872d354f6e00f6c4bde6d897ca4e8d5d2cd73928d9978ed8")) {
                    return null;
                }
                Method getter = type.getDeclaredMethod("forGetter", java.util.function.Function.class);
                if (!Modifier.isFinal(getter.getModifiers()) || !Modifier.isPublic(getter.getModifiers())
                        || !descriptor(getter).equals("(Ljava/util/function/Function;)"
                                + "Lcom/mojang/serialization/codecs/RecordCodecBuilder;")) {
                    return null;
                }
                Constructor<?> ctor = generate(type, false, getter).getDeclaredConstructor();
                ctor.setAccessible(true);
                return ctor;
            } catch (Throwable unavailable) {
                return null;
            }
        }
    }

    /**
     * The pinned loot helper takes a final RecordCodecBuilder.Instance and produces
     * a P4 of builders. Registration can compose those builders. No evidence for
     * the exact keys, defaults or codecs is needed or assumed. All four leaves
     * and their getters refuse against the original, already-counted call.
     */
    private static Object makeUniformFields(Object instance, String key, String call) {
        try {
            return makeRecordFields(LootFields.UNIFORM, instance, key, call);
        } catch (Throwable unavailable) {
            return null;
        }
    }

    /** 26.3 LootItemConditionalFunction.commonFields groups one optional condition.
     * Only composition is supported. Even an absent condition must refuse decoding. */
    private static Object makeCommonFields(Object instance, String key, String call) {
        try {
            return makeRecordFields(LootFields.COMMON, instance, key, call);
        } catch (Throwable unavailable) {
            return null;
        }
    }

    /** TrunkPlacer groups base_height, height_rand_a and height_rand_b.
     * Only supply the product shape. All three getters and codecs refuse. */
    private static Object makeTrunkFields(Object instance, String key, String call) {
        try {
            return makeRecordFields(TrunkFields.PLAN, instance, key, call);
        } catch (Throwable unavailable) {
            return null;
        }
    }

    // Avoid loading another game shim during unrelated loot declarations.
    private static final class TrunkFields {
        static final FieldPlan PLAN = FieldPlan.load(3);
    }

    private static Object makeRecordFields(FieldPlan plan, Object instance, String key, String call)
            throws ReflectiveOperationException {
        if (plan == null || Driver.loader == null || instance == null
                || instance.getClass() != plan.instance() || isPlaceholder(instance)) return null;
        Object[] fields = new Object[plan.group().getParameterCount()];
        for (int index = 0; index < fields.length; index++) {
            fields[index] = opaqueBuilder(plan.forGetter(), key, call);
            if (fields[index] == null) return null;
        }
        return plan.group().invoke(instance, fields);
    }

    /** A fresh DFU builder whose leaf and getter both refuse against the counted call. */
    private static Object opaqueBuilder(Method forGetter, String key, String call)
            throws ReflectiveOperationException {
        Object leaf = makeCountedMapCodec(key, call);
        if (leaf == null) return null;
        java.util.function.Function<Object, Object> getter = ignored -> {
            throw used(leaf, "com/mojang/serialization/MapEncoder#encode");
        };
        return forGetter.invoke(leaf, getter);
    }

    /**
     * {@code Structure.settingsCodec} makes one fresh builder from a static MapCodec and a
     * getter, and ignores its instance. The answer is final, so it has no ordinary placeholder.
     * The keys, codec and settings stay unknown and refuse against the counted call.
     */
    private static Object makeSettingsBuilder(Object instance, String key, String call) {
        try {
            SettingsPlan plan = SettingsPlan.PINNED;
            if (plan == null || Driver.loader == null || instance == null
                    || instance.getClass() != plan.instance() || isPlaceholder(instance)) return null;
            return opaqueBuilder(plan.forGetter(), key, call);
        } catch (Throwable unavailable) {
            return null;
        }
    }

    private record SettingsPlan(Class<?> instance, Method forGetter) {
        static final SettingsPlan PINNED = load();

        private static SettingsPlan load() {
            try {
                ClassLoader parent = Placeholders.class.getClassLoader();
                Class<?> instance = Class.forName(
                        "com.mojang.serialization.codecs.RecordCodecBuilder$Instance", false, parent);
                // CountedMapCodecPlan pins MapCodec, its forGetter and RecordCodecBuilder.
                if (CountedMapCodecPlan.CTOR == null || !Carriers.pinnedClass(instance,
                        "694823519364866636d3bc6f1a34fe900433eebb7f0e173a16588abdcdf390a0")) return null;
                return new SettingsPlan(instance, Class.forName("com.mojang.serialization.MapCodec", false, parent)
                        .getDeclaredMethod("forGetter", java.util.function.Function.class));
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    private static final class LootFields {
        static final FieldPlan UNIFORM = FieldPlan.load(4);
        static final FieldPlan COMMON = FieldPlan.load(1);
    }

    private record FieldPlan(Class<?> instance, Method forGetter, Method group) {
        private static FieldPlan load(int arity) {
            try {
                ClassLoader parent = Placeholders.class.getClassLoader();
                String loot = "net.minecraft.world.level.storage.loot.";
                if (arity == 3) {
                    Class<?> trunk = Class.forName(
                            "net.minecraft.world.level.levelgen.feature.trunkplacers.TrunkPlacer", false, parent);
                    if (!Carriers.pinnedClass(trunk,
                            "3ad5b2f4c74f00c11cadc7b75386827078d8471ea166d3bd5875a271311da9e5")) return null;
                } else if (arity == 1) {
                    if (!Carriers.pinnedClass(Class.forName(loot + "functions.LootItemConditionalFunction", false, parent),
                            "2ab7b4a532601d0ebccd48a4f534c235a45e05e41bdbbe77445deed9a41ff0d4")) return null;
                } else {
                    Class<?> single = Class.forName(loot + "entries.SingleEntryContainerBase", false, parent);
                    Class<?> uniform = Class.forName(loot + "entries.UniformContainerBase", false, parent);
                    if (single.getSuperclass() != uniform
                            || !Carriers.pinnedClass(single,
                                    "5e75370829aa6e531a5cc28b0ab9b25c30306652f5701598e7a2c5d1a3f94721")
                            || !Carriers.pinnedClass(uniform,
                                    "dffa68cb092be0f2d94e4f7d1d9ded5a96c88ea46e8150bc2d222835b6c272ec")) return null;
                }
                String dfu = "com.mojang.datafixers.";
                Class<?> app = Class.forName(dfu + "kinds.App", false, parent);
                Class<?> product = Class.forName(dfu + "Products$P" + arity, false, parent);
                Class<?> instance = Class.forName(
                        "com.mojang.serialization.codecs.RecordCodecBuilder$Instance", false, parent);
                if (!Carriers.pinnedClass(instance,
                                "694823519364866636d3bc6f1a34fe900433eebb7f0e173a16588abdcdf390a0")
                        || !Carriers.pinnedClass(app,
                                "fc1b6a551065db7c0938651a1984e12dd21271ffb845eea50931fa218cb13ce1")
                        || !Carriers.pinnedClass(product, switch (arity) {
                            case 1 -> "823b5e8356e650e325be82b4a6109cbb808739cd16165bbfa7a4993916fa0e7f";
                            case 3 -> "39b223c8560b305fd4eafce0ca794d166dda7baadcddfa5b994cdaf63f394deb";
                            case 4 -> "fe87f19c271d0428198f2e20731198b23e64e173ea91ac352d02b2cd7f78d641";
                            default -> throw new IllegalArgumentException();
                        })
                        || !Carriers.pinnedClass(Class.forName(dfu + "kinds.Applicative", false, parent),
                                "cddba0e48f3ff7d5d9e64b3fa104a73a4fff0e680196a45a10c63d1317733355")
                        || CountedMapCodecPlan.CTOR == null) return null;
                Class<?>[] arguments = new Class<?>[arity];
                java.util.Arrays.fill(arguments, app);
                Method group = instance.getMethod("group", arguments);
                if (group.getReturnType() != product || !group.isDefault()
                        || !Carriers.pinnedClass(group.getDeclaringClass(),
                                "2d68881a3811d52b610925b013c1261fac7614b08f4843f444a4f19431910b64")) return null;
                Method getter = Class.forName("com.mojang.serialization.MapCodec", false, parent)
                        .getDeclaredMethod("forGetter", java.util.function.Function.class);
                return new FieldPlan(instance, getter, group);
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    static final String OPTIONAL_DEFAULT =
            "(Ljava/lang/String;Ljava/lang/Object;)Lcom/mojang/serialization/MapCodec;";

    // The actual DFU default creates OptionalFieldCodec and captures the
    // fallback in MapCodec.xmap. Retain this privately. Even decoding the
    // empty record through it could otherwise expose the counted fallback.
    private record FloatOptional(MethodHandle capture, Field data) {
        static final FloatOptional PLAN = plan();

        private static FloatOptional plan() {
            var list = ListPlan.PLAN;
            var ctor = CountedMapCodecPlan.CTOR;
            if (list == null || ctor == null) return null;
            try {
                String pkg = "com.mojang.serialization.";
                ClassLoader parent = Placeholders.class.getClassLoader();
                if (!Carriers.pinnedClass(Class.forName(pkg + "MapEncoder$1", false, parent),
                            "d203c994bb7e9a620b6c99a3f688b3640ef9be28ab199bbf0b66d71f8dd798a9")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapEncoder$2", false, parent),
                            "ae08cacd050c6eb0c2182341cacc8f2e0276c47444129541d41e3eabf1ef4cef")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapDecoder$4", false, parent),
                            "d4b3f48fa6ae7a1bb64ae1acf75a9cedc76abec730d0275dcfe446da5dbf7b48")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapDecoder$3", false, parent),
                            "478171a217506e1a6af19104c94cc852dbda52af28b2321f7877c7c3ca07d169")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapEncoder$Implementation", false, parent),
                            "d4cb4920cbaf6983c15f956e688aaa0e0506d8665335f46c22b4ffcd18f4b10d")
                        || !Carriers.pinnedClass(Class.forName(pkg + "MapDecoder$Implementation", false, parent),
                            "3690b55df11443d981e0a5598e3cd680a95d428c086a4c3dbbf56fb4f95c9173")) return null;
                Class<?> carrier = list.data().getDeclaringClass();
                MethodHandle capture = MethodHandles.privateLookupIn(carrier, MethodHandles.lookup())
                        .findSpecial(list.codec(), "optionalFieldOf",
                                MethodType.fromMethodDescriptorString(OPTIONAL_DEFAULT, parent), carrier);
                Field data = ctor.getDeclaringClass().getDeclaredField(MAPPING);
                data.setAccessible(true);
                return new FloatOptional(capture, data);
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    /** Injected at an audited record builder registration, just before forGetter. */
    public static Object floatOptional(Object leaf, String name, Object fallback) throws Throwable {
        if (!(leaf instanceof Placeholder) || !isPlaceholder(fallback)
                || !DfuCodecs.consumeFloatPair(leaf, fallback)) return null;
        return capturedOptional(leaf, name, fallback);
    }

    private static Object capturedOptional(Object leaf, String name, Object fallback) throws Throwable {
        var p = FloatOptional.PLAN;
        if (p == null || leaf.getClass() != ListPlan.PLAN.data().getDeclaringClass()) return null;
        Object captured = p.capture().invoke(leaf, name, fallback);
        String owner = "com/mojang/serialization/Codec";
        String call = owner + "#optionalFieldOf" + OPTIONAL_DEFAULT;
        decaf.rt.sandbox.Boundary.countTrusted(owner, "optionalFieldOf", OPTIONAL_DEFAULT);
        Object result = makeCountedMapCodec(key(owner, "optionalFieldOf", OPTIONAL_DEFAULT), call);
        if (result == null) throw Refused.alreadyCounted(usedText(call, call));
        p.data().set(result, captured);
        return result;
    }

    private static Object make(Class<?> declared, String key, String call, boolean shim) {
        try {
            Plan plan = (shim ? SHIM_PLANS : PLANS).get(declared);
            if (plan.carrier == null) return null;
            Object placeholder = (Object) ALLOCATE.invokeExact(plan.carrier);
            if (plan.key != null) {
                plan.key.set(placeholder, key);
                plan.call.set(placeholder, call);
            } else {
                mark(placeholder, call);
            }
            return placeholder;
        } catch (Throwable unavailable) {
            return null;
        }
    }

    /**
     * H6's {@code Boundary.counted}: the answer to the counted JDK call {@code owner#name desc}
     * whose host answer is a placeholder. A placeholder of the declared result type, or, when
     * that type cannot have one, the refusal at return that {@code Boundary} gave before.
     */
    public static Object forCall(Class<?> result, String owner, String name, String desc) {
        String call = owner + "#" + name + desc;
        Object placeholder = make(result, key(owner, name, desc), call, false);
        if (placeholder == null) throw new Refused(usedText(call, call));
        return placeholder;
    }

    /** Why {@code type} has no placeholder for the given kind, or null when it can have one. */
    static String unsupported(String type, boolean shim) {
        try {
            Class<?> declared = Class.forName(type.replace('/', '.'), false,
                    Placeholders.class.getClassLoader());
            return (shim ? SHIM_PLANS : PLANS).get(declared).unsupported;
        } catch (Throwable missing) {
            return "not loadable: " + missing;
        }
    }

    // ---- marking a final shim placeholder ------------------------------------------------

    /**
     * Whether an object's class is a final shim class that has had a placeholder: a handful at
     * most. The test is the constant target of a call site, a chain of {@code Class.isInstance}
     * on constant classes, which the JIT folds into the guard as plain class compares and
     * deoptimises when {@link #mark} adds a class. Until a final shim placeholder exists the
     * guard costs nothing beyond its {@code instanceof}. An object of any other class never
     * touches {@link #MARKS}. (A volatile array of the classes cost the review's 300M-iteration
     * guard loop about 0.7 ns per iteration.)
     */
    private static final MutableCallSite OF_MARKED_CLASS = new MutableCallSite(
            MethodHandles.dropArguments(MethodHandles.constant(boolean.class, false), 0, Object.class));
    private static final MethodHandle OF_MARKED_CLASS_NOW = OF_MARKED_CLASS.dynamicInvoker();
    /** The classes {@link #OF_MARKED_CLASS} tests, under {@link #MARKS}' lock. */
    private static final java.util.List<Class<?>> MARKED_CLASSES = new java.util.ArrayList<>();
    private static final MethodHandle IS_INSTANCE = isInstance();

    private static MethodHandle isInstance() {
        try {
            return MethodHandles.lookup().findVirtual(Class.class, "isInstance",
                    MethodType.methodType(boolean.class, Object.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static boolean ofMarkedClass(Object object) {
        try {
            return (boolean) OF_MARKED_CLASS_NOW.invokeExact(object);
        } catch (Throwable impossible) {
            throw new AssertionError(impossible);
        }
    }

    /** Final shim placeholders, weakly, by identity, to the call that produced each. */
    private static final HashMap<Mark, String> MARKS = new HashMap<>();
    private static final ReferenceQueue<Object> UNMARKED = new ReferenceQueue<>();

    /** A weak identity key: {@link #MARKS} must never call a shim's own equals or hashCode. */
    private static final class Mark extends WeakReference<Object> {
        private final int hash;

        Mark(Object object, ReferenceQueue<Object> queue) {
            super(object, queue);
            hash = System.identityHashCode(object);
        }

        @Override
        public int hashCode() {
            return hash;
        }

        @Override
        public boolean equals(Object other) {
            if (other == this) return true;
            if (!(other instanceof Mark mark)) return false;
            Object referent = get();
            return referent != null && referent == mark.get();
        }
    }

    /** {@link #make}: {@code placeholder} is a final shim class allocated as itself. */
    private static void mark(Object placeholder, String call) {
        synchronized (MARKS) {
            drainMarks();
            MARKS.put(new Mark(placeholder, UNMARKED), call);
            Class<?> type = placeholder.getClass();
            if (MARKED_CLASSES.contains(type)) return;
            MARKED_CLASSES.add(type);
            MethodHandle yes = MethodHandles.dropArguments(MethodHandles.constant(boolean.class, true), 0, Object.class);
            MethodHandle test = MethodHandles.dropArguments(MethodHandles.constant(boolean.class, false), 0, Object.class);
            for (Class<?> c : MARKED_CLASSES) test = MethodHandles.guardWithTest(IS_INSTANCE.bindTo(c), yes, test);
            OF_MARKED_CLASS.setTarget(test);
            MutableCallSite.syncAll(new MutableCallSite[] {OF_MARKED_CLASS});
        }
    }

    private static void drainMarks() {
        for (Object gone; (gone = UNMARKED.poll()) != null; ) {
            MARKS.remove(gone);
            WEIGHTED_SCOPES.remove(gone);
        }
    }

    /** The call that produced a marked final shim placeholder, or null for any other object. */
    private static String markedCall(Object object) {
        if (!ofMarkedClass(object)) return null;
        synchronized (MARKS) {
            return MARKS.get(new Mark(object, null));
        }
    }

    /**
     * Whether {@code object} is a placeholder of either kind: a generated class, or a marked
     * final shim. H6's {@code Boundary} asks this of a receiver before a gated JDK member runs.
     */
    public static boolean isPlaceholder(Object object) {
        if (object instanceof Placeholder) return true;
        // The class test first, inline: the table lookup is the slow path, for objects of a
        // marked class only.
        return object != null && ofMarkedClass(object) && markedCall(object) != null;
    }

    private static final String WEIGHTED = "net/minecraft/util/random/WeightedList";
    private static final String WEIGHT_BUILDER = WEIGHTED + "$Builder";
    private static final String WEIGHT_BUILD = "()L" + WEIGHTED + ";";
    private static final String WEIGHT_CODEC = WEIGHTED
            + "#codec(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
    private static final String WEIGHT_ELEMENTS = WEIGHTED
            + "#codec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
    private static final String WEIGHT_NONEMPTY = WEIGHTED
            + "#nonEmptyCodec(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
    private static final String CLIMATE_LIST = "net/minecraft/world/level/biome/Climate$ParameterList";
    private static final String CLIMATE_CODEC = CLIMATE_LIST
            + "#codec(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
    /** The shim class of the pinned surface. */
    private static final String CLIMATE_SHA =
            "37d7672611580c63457b757b97bff198e32becae6a919f0113ce636b753b1576";
    /** The shim class of the pinned surface. */
    private static final String WEIGHTED_SHA =
            "b9ff8f0a3c15079c0dde8268de8676a19c533b80beba7e74180b315e1f827159";
    private static final String WEIGHT_OPTIONAL =
            "(Ljava/lang/String;Ljava/lang/Object;)Lcom/mojang/serialization/MapCodec;";

    // These weak identity keys do not run a placeholder's equals/hashCode.
    // A live carrier remains eligible only in its original loader and epoch.
    private record WeightScope(long epoch, WeakReference<ClassLoader> loader) {
        boolean active(long live) {
            return epoch == live && Driver.loader != null && loader.get() == Driver.loader;
        }
    }
    private static final HashMap<Mark, WeightScope> WEIGHTED_SCOPES = new HashMap<>();
    private record WeightedSource(Object codec, Object map, WeightScope scope) {}
    private record WeightedField(Object codec, String name, Object fallback) {}
    /** One result of the Codec overload and the block state codec it was made from. */
    private record WeightedElements(Object codec, Object elements) {}
    /** One result of nonEmptyCodec(MapCodec) and the library map codec it was made from. */
    private record WeightedNonEmpty(Object codec, Object map, WeightScope scope) {}

    /** One result of Climate.ParameterList.codec and the biome field it was made from. */
    private record ClimateList(Object codec, Object map) {}

    private static final String RANGE_FIELD =
            "net/minecraft/util/InclusiveRange#INTLcom/mojang/serialization/Codec;";
    private static final String RANGE_CODEC = "net/minecraft/util/InclusiveRange"
            + "#codec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";

    /** One result of InclusiveRange.codec and the DFU primitive codec it was made from. */
    private record RangeCodec(Object codec, Object element, WeightScope scope) {}

    private static final String PROCESSOR_FIELD =
            "net/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessorType"
            + "#SINGLE_CODECLcom/mojang/serialization/Codec;";
    private static final String COMPACT_CODEC = "net/minecraft/util/ExtraCodecs"
            + "#compactListCodec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";

    /** One result of ExtraCodecs.compactListCodec and the processor codec it was made from. */
    private record CompactList(Object codec, Object element) {}

    private static final String FIXED_HOLDER = "net/minecraft/core/registries/codec/RegistryCodecs"
            + "#holder(Lnet/minecraft/resources/ResourceKey;)Lcom/mojang/serialization/Codec;";
    // Each RegistryFixedCodec retains its key. Keep the proof on this object alone
    // so repeated calls do not accumulate in the static codec field table.
    private record FixedHolder(Object codec, Object registry, WeightScope scope) {}

    private static final String PLACED_SET_FIELD =
            "net/minecraft/world/level/levelgen/placement/PlacedFeature"
            + "#LIST_CODECLcom/mojang/serialization/Codec;";
    private static final String HOLDER_SET_CHECK = "net/minecraft/util/ExtraCodecs"
            + "#nonEmptyHolderSet(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";

    /** One result of ExtraCodecs.nonEmptyHolderSet and the placed feature codec it was made from. */
    private record NonEmptyHolderSet(Object codec, Object element) {}

    private static final String EFFECT_FIELD =
            "net/minecraft/world/item/enchantment/effects/EnchantmentValueEffect"
            + "#CODECLcom/mojang/serialization/Codec;";
    private static final String EFFECT_CODEC = "net/minecraft/world/item/enchantment/ConditionalEffect"
            + "#codec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
    private static final String SIMPLE_RECIPE = "net/minecraft/world/item/crafting/SingleItemRecipe"
            + "#simpleMapCodec(Lnet/minecraft/world/item/crafting/SingleItemRecipe$Factory;)"
            + "Lcom/mojang/serialization/MapCodec;";

    /** One result of ConditionalEffect.codec and the effect codec it was made from. */
    private record EffectCodec(Object codec, Object element) {}

    private static boolean weightedScope(Object object, long epoch) {
        if (object == null) return false;
        synchronized (MARKS) {
            WeightScope scope = WEIGHTED_SCOPES.get(new Mark(object, null));
            return scope != null && scope.active(epoch);
        }
    }

    /** JNI rechecks the builder, including for a call that skipped a Java override. */
    private static boolean weightedBuilder(Object builder, long epoch) {
        return builder instanceof Placeholder && weightedScope(builder, epoch);
    }

    /** Called by the generated override before it uses the original shim stub. */
    public static void checkWeightedBuilder(Object builder, String site) {
        if (!weightedBuilder(builder, Carriers.factsEpoch())) throw used(builder, site);
    }

    private static void captures(Object result, Object fields) throws ReflectiveOperationException {
        Field data = result.getClass().getDeclaredField(MAPPING);
        data.setAccessible(true);
        data.set(result, fields);
    }

    /** Called only by JNI after verifying the producer and counting the call.
     * No use of a generated codec with an arbitrary MapCodec argument is admitted.
     * The Codec overload keeps its ordinary placeholder when a class is not the
     * pinned one: that call was always allowed, only a use of its result is not. */
    private static Object makeWeighted(String key, String call, Object source, long epoch) {
        if (Driver.loader == null || epoch != Carriers.factsEpoch()) return null;
        if (call.equals(WEIGHT_ELEMENTS)) return makeWeightedElements(key, call, source);
        if (call.equals(WEIGHT_NONEMPTY)) return makeWeightedNonEmpty(key, call, source, epoch);
        if (call.equals(CLIMATE_CODEC)) return makeClimateList(key, call, source);
        if (call.equals(RANGE_CODEC)) return makeRange(key, call, source, epoch);
        if (call.equals(COMPACT_CODEC)) return makeCompactList(key, call, source);
        if (call.equals(FIXED_HOLDER)) return makeFixedHolder(key, call, source, epoch);
        if (call.equals(HOLDER_SET_CHECK)) return makeNonEmptyHolderSet(key, call, source);
        if (call.equals(EFFECT_CODEC)) return makeEffectCodec(key, call, source);
        // RecordCodecBuilder.mapCodec's result: a non-null MapCodec, whose final forGetter
        // only captures it. Every other use refuses against the call, which is counted.
        if (call.equals(SIMPLE_RECIPE)) return makeCountedMapCodec(key, call);
        try {
            Class<?> builder = Driver.classFor(WEIGHT_BUILDER);
            Class<?> list = Driver.classFor(WEIGHTED);
            if (!Carriers.pinnedClass(builder,
                            "0e6df64f37aa875954e696595ce483568093e903e67f161403afe58635785ecb")
                    || !Carriers.pinnedClass(list, WEIGHTED_SHA)
                    || builder.getSuperclass() != Object.class || list.getSuperclass() != Object.class
                    || !Modifier.isFinal(list.getModifiers()) || Modifier.isFinal(builder.getModifiers())
                    || builder.getInterfaces().length != 0 || list.getInterfaces().length != 0
                    || list.getMethod("equals", Object.class).getDeclaringClass() != list
                    || list.getMethod("hashCode").getDeclaringClass() != list
                    || builder.getDeclaredMethod("build").getReturnType() != list) return null;
            var scope = new WeightScope(epoch, new WeakReference<>(Driver.loader));
            if (call.equals(WEIGHT_CODEC) && source != null) {
                Class<?> codec = Class.forName("com.mojang.serialization.Codec", false,
                        Placeholders.class.getClassLoader());
                Object result = make(codec, key, call, false);
                if (result != null) captures(result, new WeightedSource(result, source, scope));
                return result;
            }
            if (source != null) return null;
            Class<?> type;
            if (call.equals(WEIGHTED + "#builder()L" + WEIGHT_BUILDER + ";")) type = builder;
            else if (call.equals(WEIGHT_BUILDER + "#build" + WEIGHT_BUILD)) type = list;
            else return null;
            Object result = make(type, key, call, true);
            if (result != null) {
                synchronized (MARKS) {
                    drainMarks();
                    WEIGHTED_SCOPES.put(new Mark(result, UNMARKED), scope);
                }
            }
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    private static Object makeFixedHolder(String key, String call, Object source, long epoch) {
        try {
            Object result = make("com/mojang/serialization/Codec", key, call, false);
            if (result != null) captures(result, new FixedHolder(result, source,
                    new WeightScope(epoch, new WeakReference<>(Driver.loader))));
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /**
     * WeightedList.codec(Codec) ends in Codec.xmap, whose result is a Codec$2: non-null, and
     * with DFU's own fieldOf. Its name, element and list conversions stay unknown. Only the
     * bridge calls this, for the live BlockState.CODEC placeholder, after counting the call.
     */
    private static Object makeWeightedElements(String key, String call, Object elements) {
        try {
            Class<?> codec = Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader());
            Object result = make(codec, key, call, false);
            if (result != null && DfuCodecs.admittedBlockStateCodec(elements) && pinnedWeightedList()) {
                captures(result, new WeightedElements(result, elements));
            }
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /**
     * WeightedList.nonEmptyCodec(MapCodec) ends in Codec.validate over that same Codec.xmap
     * wrapper, so its result is a non-null Codec$2 too. The game may format the element codec
     * inside this counted call, and a mod's own MapCodec could run code there, so only a class
     * of the parent DFU is remembered. No method of the result is admitted: see weightedEither.
     */
    private static Object makeWeightedNonEmpty(String key, String call, Object map, long epoch) {
        try {
            ClassLoader parent = Placeholders.class.getClassLoader();
            Object result = make(Class.forName("com.mojang.serialization.Codec", false, parent),
                    key, call, false);
            if (result != null && map != null && !isPlaceholder(map)
                    && map.getClass().getClassLoader() == parent && pinnedWeightedList()) {
                captures(result, new WeightedNonEmpty(result, map,
                        new WeightScope(epoch, new WeakReference<>(Driver.loader))));
            }
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    private static boolean pinnedWeightedList() {
        try {
            return Carriers.pinnedClass(Driver.classFor(WEIGHTED), WEIGHTED_SHA);
        } catch (Exception | LinkageError unavailable) {
            return false;
        }
    }

    private static final String BIOME_FIELD =
            "net/minecraft/world/level/biome/Biome#CODECLcom/mojang/serialization/Codec;";

    /**
     * Whether {@code map} is DFU 10.0.21's own Codec.fieldOf(String) over the live, admitted
     * Biome.CODEC placeholder: a MapCodec$2 whose field encoder and decoder both hold it. Reads
     * the captures only, and calls no method of the codec.
     */
    private static boolean biomeField(Object map) {
        if (map == null) return false;
        String pkg = "com.mojang.serialization.";
        ClassLoader parent = Placeholders.class.getClassLoader();
        try {
            // Pins MapCodec$2, FieldEncoder and FieldDecoder too.
            if (map.getClass() != Class.forName(pkg + "MapCodec$2", false, parent)
                    || !DfuCodecs.pinnedRegistrationDefaults(
                            Class.forName(pkg + "Codec", false, parent))) return false;
            Object encoder = captured(map, "val$encoder");
            Object decoder = captured(map, "val$decoder");
            if (encoder == null || decoder == null
                    || encoder.getClass() != Class.forName(pkg + "codecs.FieldEncoder", false, parent)
                    || decoder.getClass() != Class.forName(pkg + "codecs.FieldDecoder", false, parent)) {
                return false;
            }
            Object biome = captured(encoder, "elementCodec");
            return captured(decoder, "elementCodec") == biome && isPlaceholder(biome)
                    && BIOME_FIELD.equals(callOf(biome)) && DfuCodecs.admittedCodecField(biome, false);
        } catch (ReflectiveOperationException | RuntimeException | LinkageError unavailable) {
            return false;
        }
    }

    private static Object captured(Object owner, String name) throws ReflectiveOperationException {
        Field field = owner.getClass().getDeclaredField(name);
        field.setAccessible(true);
        return field.get(owner);
    }

    /**
     * Climate.ParameterList.codec(MapCodec) ends in Codec.xmap over a non-empty list codec, so
     * its result is a non-null Codec$2 with DFU's own fieldOf. Its name and data stay unknown.
     * Only the bridge calls this, for a field of Biome.CODEC, after counting the call.
     */
    private static Object makeClimateList(String key, String call, Object map) {
        try {
            Object result = make(Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader()), key, call, false);
            if (result != null && biomeField(map)
                    && Carriers.pinnedClass(Driver.classFor(CLIMATE_LIST), CLIMATE_SHA)) {
                captures(result, new ClimateList(result, map));
            }
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /**
     * InclusiveRange.codec(Codec) ends in Codec.comapFlatMap, a non-null Codec$2 whose name DFU
     * makes from the element's alone. Only that name is known, and Codec.withAlternative(Codec)
     * reads it. Every conversion stays unknown. Only the bridge calls this, for a primitive codec
     * of the parent DFU, after counting the call.
     */
    private static Object makeRange(String key, String call, Object element, long epoch) {
        try {
            Object result = make(Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader()), key, call, false);
            if (result != null && DfuCodecs.rangeElement(element)) {
                captures(result, new RangeCodec(result, element,
                        new WeightScope(epoch, new WeakReference<>(Driver.loader))));
            }
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /** Whether {@code element} is the live, admitted StructureProcessorType.SINGLE_CODEC
     * placeholder. Its permission carries the session, the facts epoch and the Mixin check. */
    private static boolean compactElement(Object element) {
        return isPlaceholder(element) && PROCESSOR_FIELD.equals(callOf(element))
                && DfuCodecs.admittedCodecField(element, false);
    }

    /**
     * ExtraCodecs.compactListCodec(Codec) ends in Codec.xmap over an EitherCodec, so its result
     * is a non-null Codec$2 with DFU's own fieldOf. Its name and data stay unknown. Only the
     * bridge calls this, for the processor codec, after counting the call.
     */
    private static Object makeCompactList(String key, String call, Object element) {
        try {
            Object result = make(Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader()), key, call, false);
            if (result != null && compactElement(element)) captures(result, new CompactList(result, element));
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /** The one use of such a result: Codec.fieldOf(String), while the processor codec is live. */
    private static boolean compactListField(Object self, Object data, String site) {
        return data instanceof CompactList c && c.codec() == self
                && site.equals("com/mojang/serialization/Codec#fieldOf(Ljava/lang/String;)"
                        + "Lcom/mojang/serialization/MapCodec;")
                && compactElement(c.element());
    }

    /** Whether {@code element} is the live, admitted PlacedFeature.LIST_CODEC placeholder. Its
     * permission carries the session, the facts epoch and the Mixin check. */
    private static boolean placedSetElement(Object element) {
        return isPlaceholder(element) && PLACED_SET_FIELD.equals(callOf(element))
                && DfuCodecs.admittedCodecField(element, false);
    }

    /**
     * ExtraCodecs.nonEmptyHolderSet(Codec) is Codec.validate alone, so its result is a non-null
     * Codec$2 with DFU's own fieldOf. Its name holds the identity hash of a HolderSetCodec and
     * stays unknown, as does its data: the check never runs. Only the bridge calls this, for the
     * placed feature codec, after counting the call.
     */
    private static Object makeNonEmptyHolderSet(String key, String call, Object element) {
        try {
            Object result = make(Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader()), key, call, false);
            if (result != null && placedSetElement(element)) {
                captures(result, new NonEmptyHolderSet(result, element));
            }
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /** The one use of such a result: Codec.fieldOf(String), while the placed feature codec is live. */
    private static boolean nonEmptyHolderSetField(Object self, Object data, String site) {
        return data instanceof NonEmptyHolderSet n && n.codec() == self
                && site.equals("com/mojang/serialization/Codec#fieldOf(Ljava/lang/String;)"
                        + "Lcom/mojang/serialization/MapCodec;")
                && placedSetElement(n.element());
    }

    /** Whether {@code element} is the live, admitted EnchantmentValueEffect.CODEC placeholder. Its
     * permission carries the session, the facts epoch and the Mixin check. */
    private static boolean effectElement(Object element) {
        return isPlaceholder(element) && EFFECT_FIELD.equals(callOf(element))
                && DfuCodecs.admittedCodecField(element, false);
    }

    /**
     * ConditionalEffect.codec(Codec) is RecordCodecBuilder.create, so its result is a non-null
     * MapCodecCodec, which overrides none of DFU's registration defaults. Its name and data stay
     * unknown. Only the bridge calls this, for the effect codec, after counting the call.
     */
    private static Object makeEffectCodec(String key, String call, Object element) {
        try {
            Object result = make(Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader()), key, call, false);
            if (result != null && effectElement(element)) captures(result, new EffectCodec(result, element));
            return result;
        } catch (Exception | LinkageError unavailable) {
            return null;
        }
    }

    /** Codec.listOf(), fieldOf(String) and optionalFieldOf(String), which only capture such a
     * result, while the effect codec is live. */
    private static boolean effectCodecField(Object self, Object data) {
        return data instanceof EffectCodec e && e.codec() == self && effectElement(e.element());
    }

    /** The exact name of InclusiveRange.INT or of one live result of InclusiveRange.codec, or null. */
    private static String rangeText(Object self, Object data) {
        if (!Bridge.isDispatchThread() || decaf.rt.sandbox.ModThreads.inTaskWindow()) return null;
        try {
            if (data instanceof RangeCodec r) {
                return r.codec() == self && r.scope().active(Carriers.factsEpoch())
                        ? DfuCodecs.rangeText(r.element()) : null;
            }
            return data == null && RANGE_FIELD.equals(callOf(self))
                    && DfuCodecs.admittedCodecField(self, false) ? DfuCodecs.rangeText(null) : null;
        } catch (Throwable unavailable) {
            if (unavailable instanceof VirtualMachineError fatal) throw fatal;
            // Unavailable parent implementation. Preserve the counted refusal.
            return null;
        }
    }

    /** The one use of such a result: Codec.fieldOf(String), while the biome codec is live. */
    private static boolean climateListField(Object self, Object data, String site) {
        return data instanceof ClimateList c && c.codec() == self
                && site.equals("com/mojang/serialization/Codec#fieldOf(Ljava/lang/String;)"
                        + "Lcom/mojang/serialization/MapCodec;")
                && biomeField(c.map());
    }

    /** The one use of such a result: Codec.fieldOf(String), which only captures it. The
     * element codec's own permission carries the session and the facts epoch. */
    private static boolean weightedElementsField(Object self, Object data, String site) {
        return data instanceof WeightedElements w && w.codec() == self
                && site.equals("com/mojang/serialization/Codec#fieldOf(Ljava/lang/String;)"
                        + "Lcom/mojang/serialization/MapCodec;")
                && DfuCodecs.admittedBlockStateCodec(w.elements());
    }

    /** A weighted fallback is unknown, so never run DFU's optional constructor
     * with that value. Count the field operation separately and admit only
     * MapCodec.forGetter. A null result preserves the existing parent default. */
    public static Object countedOptional(Object self, Object data, String name,
            Object fallback, String site) throws Throwable {
        if (name != null && data == null && isPlaceholder(fallback) && Bridge.isDispatchThread()
                && !decaf.rt.sandbox.ModThreads.inTaskWindow() && DfuCodecs.admittedCodecField(self, false)) {
            boolean pair = switch (callOf(self)) {
                case "net/minecraft/core/component/DataComponentMap#CODECLcom/mojang/serialization/Codec;" ->
                    DfuCodecs.optionalDefault(self, fallback, DfuCodecs.DEFAULT_COMPONENTS);
                case "net/minecraft/world/level/saveddata/maps/MapDecorationType#CODECLcom/mojang/serialization/Codec;" ->
                    DfuCodecs.optionalDefault(self, fallback, DfuCodecs.DEFAULT_TARGET_X);
                case "net/minecraft/world/item/crafting/display/SlotDisplay#CODECLcom/mojang/serialization/Codec;" ->
                    DfuCodecs.optionalDefault(self, fallback, DfuCodecs.DEFAULT_ANY_FUEL);
                default -> false;
            };
            // The pinned DFU constructor only captures the default. Keep
            // the result counted and admit forGetter alone, as for floats.
            if (pair) return capturedOptional(self, name, fallback);
        }
        if (!(data instanceof WeightedSource source)) return null;
        long epoch = Carriers.factsEpoch();
        if (self != source.codec() || !source.scope().active(epoch) || name == null
                || !weightedScope(fallback, epoch)
                || !(WEIGHT_BUILDER + "#build" + WEIGHT_BUILD).equals(markedCall(fallback))) {
            throw used(self, site);
        }
        String owner = "com/mojang/serialization/Codec";
        decaf.rt.sandbox.Boundary.countTrusted(owner, "optionalFieldOf", WEIGHT_OPTIONAL);
        Object field = makeCountedMapCodec(key(owner, "optionalFieldOf", WEIGHT_OPTIONAL), site);
        if (field == null) throw used(self, site);
        try {
            captures(field, new WeightedField(self, name, fallback));
            return field;
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            throw used(self, site);
        }
    }

    // ---- using one ------------------------------------------------------------------------

    // A counted mapping is a fresh placeholder. Keep the actual parent captures
    // alive exactly as long as that object, without adding it to the static field table.
    // The name is DFU's eager one when the source's is known, else null.
    private record Mapping(Object result, Object source, Object encoder, Object decoder, String name) {}

    private static boolean mapped(Object self, Object data) {
        return data instanceof Mapping m && m.result() == self
                && DfuCodecs.admittedCodecField(m.source(), true);
    }

    /**
     * Only a counted result still carrying its own live mapping may be stored
     * in a verified Fabric attachment. A producer string is shared by distinct
     * calls and provides no authority. Do not call any method on the codec.
     */
    private static boolean attachmentMapping(Object result) {
        if (!(result instanceof Placeholder)) return false;
        try {
            Class<?> codec = Class.forName("com.mojang.serialization.Codec", false,
                    Placeholders.class.getClassLoader());
            if (PLANS.get(codec).carrier != result.getClass()) return false;
            Field data = result.getClass().getDeclaredField(MAPPING);
            data.setAccessible(true);
            return data.get(result) instanceof Mapping m && mapped(result, m)
                    && m.source().getClass() == result.getClass()
                    && attachmentSource(key(m.source()))
                    && mappingCapture(m.encoder(), "Encoder", m.source())
                    && mappingCapture(m.decoder(), "Decoder", m.source());
        } catch (ReflectiveOperationException | RuntimeException | LinkageError unavailable) {
            return false;
        }
    }

    /** The fields whose counted mapping an attachment may store: each holds a non-null Codec$2. */
    private static boolean attachmentSource(String source) {
        String codec = "Lcom/mojang/serialization/Codec;";
        return key("net/minecraft/nbt/CompoundTag", "CODEC", codec).equals(source)
                || key("net/minecraft/world/item/ItemStack", "OPTIONAL_CODEC", codec).equals(source);
    }

    // DFU 10.0.21. The anonymous wrappers were byte-pinned before the
    // mapping defaults were installed. Check their actual outer references
    // and functions without calling either function or any codec method.
    private static boolean mappingCapture(Object capture, String family, Object source)
            throws ReflectiveOperationException {
        if (capture == null) return false;
        String name = "com.mojang.serialization." + family;
        ClassLoader parent = Placeholders.class.getClassLoader();
        Class<?> cls = capture.getClass();
        if (cls != Class.forName(name + "$1", false, parent)
                && cls != Class.forName(name + "$2", false, parent)) return false;
        Field outer = cls.getDeclaredField("this$0");
        Field function = cls.getDeclaredField("val$function");
        outer.setAccessible(true);
        function.setAccessible(true);
        return outer.get(capture) == source && function.get(capture) instanceof java.util.function.Function<?, ?>;
    }

    // ExtraCodecs.optionalEmptyMap returns a fresh ExtraCodecs$7 with
    // inherited Object methods. Its constructor only stores the wrapped
    // codec, which Object.toString never reads. Only the name escapes.
    static String optionalMapIdentity() throws Throwable {
        Class<?> type = Driver.classFor("net/minecraft/util/ExtraCodecs$7");
        if (!Carriers.isShim(type) || !Carriers.pinnedClass(type,
                    "65b8e570d833888be7d76bbf78e09a662cbafdbe57c7cdc15634c9f05b314a82")
                || type.getSuperclass() != Object.class
                || type.getMethod("toString").getDeclaringClass() != Object.class
                || type.getMethod("hashCode").getDeclaringClass() != Object.class) return null;
        Object identity = (Object) ALLOCATE.invokeExact(type);
        return identity.toString();
    }

    private static final String SET_FIELD =
            "net/minecraft/world/level/levelgen/structure/StructureSet#DIRECT_CODECLcom/mojang/serialization/Codec;";

    static boolean structureSetElement(Object self) {
        return SET_FIELD.equals(callOf(self)) && DfuCodecs.admittedCodecField(self, false);
    }

    private static final String MATERIAL_FIELD =
            "net/minecraft/client/resources/model/sprite/Material#CODECLcom/mojang/serialization/Codec;";

    public static String codecText(Object self, Object data, String site) {
        String name = data instanceof RangeCodec ? rangeText(self, data)
                : !(data instanceof Mapping m) ? knownText(self)
                : Bridge.isDispatchThread() && !decaf.rt.sandbox.ModThreads.inTaskWindow()
                        && mapped(self, m) ? m.name() : null;
        if (name == null) throw used(self, site);
        return name;
    }

    /** The exact name of an admitted static field, or null. */
    private static String knownText(Object self) {
        if (Bridge.isDispatchThread() && !decaf.rt.sandbox.ModThreads.inTaskWindow()
                && DfuCodecs.admittedCodecField(self, false)) {
            try {
                return switch (callOf(self)) {
                    case SET_FIELD -> DfuCodecs.structureSetText();
                    case RANGE_FIELD -> rangeText(self, null);
                    case "net/minecraft/util/ExtraCodecs#VECTOR3FLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.vectorText();
                    case "net/minecraft/nbt/CompoundTag#CODECLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.admittedExactName(self) ? DfuCodecs.compoundText() : null;
                    case MATERIAL_FIELD ->
                        DfuCodecs.admittedExactName(self) ? DfuCodecs.materialText() : null;
                    case RGB_FIELD,
                         "net/minecraft/core/UUIDUtil#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/level/storage/loot/predicates/LootItemCondition#DIRECT_CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessorType#LIST_CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/core/component/DataComponentPatch#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/item/Item#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/level/block/state/BlockState#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/core/particles/ParticleTypes#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/item/consume_effects/ConsumeEffect#CODECLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.registryFieldText(callOf(self).split("#", 2)[0]);
                    case "net/minecraft/world/level/Level#RESOURCE_KEY_CODECLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.resourceKeyText(false);
                    case "net/minecraft/world/level/storage/loot/LootTable#KEY_CODECLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.resourceKeyText(true);
                    // RegistryCodecs.holder(SOUND_EVENT, DIRECT_CODEC)
                    // returns RegistryFileCodec. Its 26.3 concat recipe is
                    // RegistryFileCodec[key elementCodec], with a fresh String.
                    case "net/minecraft/sounds/SoundEvent#CODECLcom/mojang/serialization/Codec;" -> {
                        String direct = DfuCodecs.soundRecordText();
                        yield direct == null ? null
                                : "RegistryFileCodec[ResourceKey[minecraft:root / minecraft:sound_event] " + direct + "]";
                    }
                    case "net/minecraft/sounds/SoundEvent#DIRECT_CODECLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.soundRecordText();
                    case "net/minecraft/world/item/ItemStack#OPTIONAL_CODECLcom/mojang/serialization/Codec;" ->
                        DfuCodecs.optionalStackText();
                    default -> null;
                };
            } catch (Throwable unavailable) {
                if (unavailable instanceof VirtualMachineError fatal) throw fatal;
                // Unavailable parent implementation. Preserve the counted refusal.
            }
        }
        return null;
    }

    private static final String RGB_FIELD =
            "net/minecraft/util/ExtraCodecs#STRING_RGB_COLORLcom/mojang/serialization/Codec;";

    /** Codec$2 inherits this default, which reads both names through EitherCodec and keeps the
     * codecs. A range codec whose name is unavailable refuses here, before the other is asked. */
    public static void checkAlternative(Object self, Object data, String site) {
        if (rangeText(self, data) != null) return;
        if (!RGB_FIELD.equals(callOf(self)) || !DfuCodecs.admittedCodecField(self, false))
            throw used(self, site);
    }

    private static final String OR_ELSE = "(Ljava/lang/Object;)Lcom/mojang/serialization/Codec;";
    private static final String MAP_RESULT =
            "(Lcom/mojang/serialization/Codec$ResultFunction;)Lcom/mojang/serialization/Codec;";

    /**
     * 26.3 Unit.<clinit> bci 19..25 stores MapCodec.unitCodec(INSTANCE). Ask the parent DFU
     * itself whether the class that factory returns inherits the two defaults below. The probe
     * object stays here.
     */
    private static final class UnitPlan {
        static final Class<?> CODEC = codec();

        private static Class<?> codec() {
            try {
                String pkg = "com.mojang.serialization.";
                ClassLoader parent = Placeholders.class.getClassLoader();
                Class<?> codec = Class.forName(pkg + "Codec", false, parent);
                // Codec.orElse(value) creates Codec$7 as the result function,
                // then Codec.mapResult wraps the receiver in Codec$4.
                if (!DfuCodecs.pinnedRegistrationDefaults(codec)
                        || !Carriers.pinnedClass(Class.forName(pkg + "Codec$7", false, parent),
                                "0310c2f8e46087a9904d8eeffa4cb37b1e550a6724e2c1ee737dc69927bd4aff")
                        || !Carriers.pinnedClass(Class.forName(pkg + "Codec$4", false, parent),
                                "041a4b66b0d0fefc27cd1443110cdc8b7689253cabd80af5913e028e04c97967")) {
                    return null;
                }
                Object probe = Class.forName(pkg + "MapCodec", true, parent)
                        .getMethod("unitCodec", Object.class).invoke(null, new Object());
                Class<?> result = Class.forName(pkg + "Codec$ResultFunction", false, parent);
                return probe.getClass().getMethod("orElse", Object.class).getDeclaringClass() == codec
                        && probe.getClass().getMethod("mapResult", result).getDeclaringClass() == codec
                        ? codec : null;
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    private static boolean valueDefault(String method, String descriptor) {
        return method.equals("orElse") && descriptor.equals(OR_ELSE)
                || method.equals("mapResult") && descriptor.equals(MAP_RESULT);
    }

    /**
     * Unit.CODEC.orElse(value) (LeavesBeGone) runs the parent default on this same object. The
     * field's read is the count. Whatever that default asks of the codec, now or in the wrapper
     * it returns, still reaches a refusal here. The one exception is mapResult, and only with a
     * function that Codec itself declares, never with one a mod wrote.
     */
    public static void checkUnitDefault(Object self, Object operand, String site) {
        if (!DfuCodecs.admittedUnitCodec(self) || UnitPlan.CODEC == null) throw used(self, site);
        if (isPlaceholder(operand)) throw used(operand, site);
        if (site.endsWith(MAP_RESULT) && (operand == null
                || operand.getClass().getClassLoader() != UnitPlan.CODEC.getClassLoader()
                || !operand.getClass().getName().equals("com.mojang.serialization.Codec$7")
                || operand.getClass().getEnclosingClass() != UnitPlan.CODEC)) throw used(self, site);
    }

    public static void checkCodecField(Object self, Object data, String site) {
        // Only the three pinned DFU registration defaults call this guard.
        if (data instanceof FixedHolder h && h.codec() == self
                && h.scope().active(Carriers.factsEpoch())) return;
        if (!DfuCodecs.admittedCodecField(self, false) && !mapped(self, data)
                && !mappedListField(self, data, site) && !weightedElementsField(self, data, site)
                && !climateListField(self, data, site) && !compactListField(self, data, site)
                && !nonEmptyHolderSetField(self, data, site) && !effectCodecField(self, data)) {
            throw used(self, site);
        }
    }

    /** DFU captures the default and defers the name in MapCodec.xmap.
     * As with BlockState, neither the enum codecs, the patch codec,
     * StatePropertiesPredicate.CODEC (Codec.xmap, a Codec$2) nor
     * ExtraCodecs.POSITIVE_FLOAT and NON_EMPTY_STRING (Codec.FLOAT.validate
     * and Codec.STRING.validate, each a Codec$2) overrides
     * Codec.optionalFieldOf(String, Object) in the pinned surface. */
    public static void checkMappedOptional(Object self, Object data, Object fallback, String site) {
        if (!mapped(self, data) && !DfuCodecs.admittedBlockStateCodec(self)
                && !DfuCodecs.admittedEnumDefault(self)
                && !(DfuCodecs.admittedCodecField(self, false) && switch (callOf(self)) {
                    case "net/minecraft/core/component/DataComponentPatch#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/advancements/predicates/StatePropertiesPredicate#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/util/ExtraCodecs#POSITIVE_FLOATLcom/mojang/serialization/Codec;",
                         "net/minecraft/util/ExtraCodecs#NON_EMPTY_STRINGLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/level/levelgen/structure/placement/AbstractSpreadingStructurePlacement$FrequencyReductionMethod#CODECLcom/mojang/serialization/Codec;",
                         "net/minecraft/world/level/levelgen/structure/placement/RandomSpreadType#CODECLcom/mojang/serialization/Codec;" -> true;
                    default -> false;
                })) throw used(self, site);
        if (isPlaceholder(fallback)) throw used(fallback, site);
    }

    public static void checkMappingSource(Object self, Object to, Object from, String site) {
        if (!DfuCodecs.admittedCodecField(self, true) || to == null || from == null) throw used(self, site);
        if (isPlaceholder(to)) throw used(to, site);
        if (isPlaceholder(from)) throw used(from, site);
    }

    /**
     * Codec.xmap and flatXmap wrap the functions and then build an eager
     * string from the receiver. Count this call as well as the original
     * static field and return its own #705 result. Only Material.CODEC's
     * string is given here (ItemStack.OPTIONAL_CODEC's holds an identity hash).
     * DFU then reads it while it names an enclosing codec.
     */
    public static Object countedMapping(Object self, String name, Object encoder, Object decoder) {
        String owner = "com/mojang/serialization/Codec";
        if (!DfuCodecs.admittedCodecField(self, true)
                || !(name.equals("xmap") || name.equals("flatXmap"))) {
            throw used(self, owner + "#" + name + MAP_SIG);
        }
        decaf.rt.sandbox.Boundary.countTrusted(owner, name, MAP_SIG);
        try {
            Class<?> codec = Class.forName(owner.replace('/', '.'), false, Placeholders.class.getClassLoader());
            Object result = forCall(codec, owner, name, MAP_SIG);
            Field data = result.getClass().getDeclaredField(MAPPING);
            data.setAccessible(true);
            // DFU 10.0.21 Codec.xmap/flatXmap, bci 14..18.
            String text = MATERIAL_FIELD.equals(callOf(self)) ? knownText(self) : null;
            if (text != null) text += name.equals("xmap") ? "[xmapped]" : "[flatXmapped]";
            data.set(result, new Mapping(result, self, encoder, decoder, text));
            return result;
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            throw used(self, owner + "#" + name + MAP_SIG);
        }
    }

    private record TagMapping(Object encoder, Object decoder) {}

    private record EitherPlan(Class<?> type, MethodHandle first, MethodHandle second,
            MethodHandle comap, MethodHandle map) {
        static final EitherPlan PLAN = plan();

        private static EitherPlan plan() {
            try {
                ListPlan defaults = ListPlan.PLAN;
                if (defaults == null) return null;
                String pkg = "com.mojang.serialization.";
                ClassLoader parent = Placeholders.class.getClassLoader();
                Class<?> type = Class.forName(pkg + "codecs.EitherCodec", false, parent);
                Class<?> fn = java.util.function.Function.class;
                if (!Carriers.pinnedClass(type, "2f3827571901f4a2e5535e9090c8610890764c800ebc3147bfcba60299668db3")
                        || type.getMethod("xmap", fn, fn).getDeclaringClass() != defaults.codec()) return null;
                var lookup = MethodHandles.publicLookup();
                return new EitherPlan(type,
                        lookup.findVirtual(type, "first", MethodType.methodType(defaults.codec())),
                        lookup.findVirtual(type, "second", MethodType.methodType(defaults.codec())),
                        lookup.findVirtual(type, "comap", MethodType.methodType(
                                Class.forName(pkg + "Encoder", false, parent), fn)),
                        lookup.findVirtual(type, "map", MethodType.methodType(
                                Class.forName(pkg + "Decoder", false, parent), fn)));
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    // TagEntry.CODEC and UUIDUtil.AUTHLIB_CODEC are pinned Codec$2
    // instances. The eager EitherCodec/ListCodec name reads that leaf's
    // stored name. Account for this read independently of the outer xmap.
    private static void countLeafName() {
        decaf.rt.sandbox.Boundary.countTrusted("com/mojang/serialization/Codec$2", "toString",
                "()Ljava/lang/String;");
    }

    /** A counted xmap consumed immediately by a counted class-tweaker put. */
    public static Object tagMapping(Object either, Object to, Object from) throws Throwable {
        EitherPlan p = EitherPlan.PLAN;
        ModClassLoader loader = Driver.loader;
        if (p == null || either == null || either.getClass() != p.type() || loader == null
                || !(to instanceof java.util.function.Function<?, ?>)
                || !(from instanceof java.util.function.Function<?, ?>)
                || isPlaceholder(to) || isPlaceholder(from)) return null;
        Object first = p.first().invoke(either);
        if (!loader.hasPlainCodecName(first) || !DfuCodecs.admittedTagCodec(p.second().invoke(either))) return null;
        Object encoder = p.comap().invoke(either, from);
        Object decoder = p.map().invoke(either, to);
        // This first component inherits both Object.toString and Object.hashCode.
        // Preserve the identity hash computation. The second name remains unknown.
        first.toString();
        countLeafName();
        String owner = "com/mojang/serialization/Codec";
        decaf.rt.sandbox.Boundary.countTrusted(owner, "xmap", MAP_SIG);
        Object result = forCall(ListPlan.PLAN.codec(), owner, "xmap", MAP_SIG);
        ListPlan.PLAN.data().set(result, new TagMapping(encoder, decoder));
        return result;
    }

    // DFU 10.0.21's ListCodec inherits Codec.xmap and Codec.validate.
    // Codec$2.toString would expose its eager name. Keep this result a #705.
    private record ListMapping(Object result, Object source, Object encoder, Object decoder,
            boolean copiesSet) {}

    private record ListPlan(Class<?> codec, Class<?> list, MethodHandle element, MethodHandle min,
            MethodHandle max, MethodHandle comap, MethodHandle map,
            MethodHandle flatComap, MethodHandle flatMap, Field data) {
        static final ListPlan PLAN = plan();

        private static ListPlan plan() {
            try {
                String pkg = "com.mojang.serialization.";
                ClassLoader parent = Placeholders.class.getClassLoader();
                Class<?> codec = Class.forName(pkg + "Codec", false, parent);
                Class<?> list = Class.forName(pkg + "codecs.ListCodec", false, parent);
                Class<?> fn = java.util.function.Function.class;
                if (!DfuCodecs.pinnedRegistrationDefaults(codec)
                        || !DfuCodecs.pinnedMappingDefaults()
                        || list.getMethod("xmap", fn, fn).getDeclaringClass() != codec
                        || list.getMethod("validate", fn).getDeclaringClass() != codec
                        || list.getMethod("flatXmap", fn, fn).getDeclaringClass() != codec) return null;
                MethodHandles.Lookup lookup = MethodHandles.publicLookup();
                Field data = PLANS.get(codec).carrier().getDeclaredField(MAPPING);
                data.setAccessible(true);
                return new ListPlan(codec, list,
                        lookup.findVirtual(list, "elementCodec", MethodType.methodType(codec)),
                        lookup.findVirtual(list, "minSize", MethodType.methodType(int.class)),
                        lookup.findVirtual(list, "maxSize", MethodType.methodType(int.class)),
                        lookup.findVirtual(list, "comap", MethodType.methodType(
                                Class.forName(pkg + "Encoder", false, parent), fn)),
                        lookup.findVirtual(list, "map", MethodType.methodType(
                                Class.forName(pkg + "Decoder", false, parent), fn)),
                        lookup.findVirtual(list, "flatComap", MethodType.methodType(
                                Class.forName(pkg + "Encoder", false, parent), fn)),
                        lookup.findVirtual(list, "flatMap", MethodType.methodType(
                                Class.forName(pkg + "Decoder", false, parent), fn)),
                        data);
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    private static final String ENCODE_START = "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)"
            + "Lcom/mojang/serialization/DataResult;";

    /** Empty input keeps ListCodec.encode's element loop unreachable. */
    private record EmptySetPlan(Object json, Class<?> capture, MethodHandle encodeStart) {
        static final EmptySetPlan PLAN = plan();

        private static EmptySetPlan plan() {
            String pkg = "com.mojang.serialization.";
            ClassLoader parent = Placeholders.class.getClassLoader();
            try {
                Class<?> ops = Class.forName(pkg + "DynamicOps", false, parent);
                Class<?> json = Class.forName(pkg + "JsonOps", false, parent);
                Class<?> encoder = Class.forName(pkg + "Encoder", false, parent);
                Class<?> capture = Class.forName(pkg + "Encoder$1", false, parent);
                Class<?> result = Class.forName(pkg + "DataResult", false, parent);
                Class<?> mapped = Class.forName(pkg + "Codec$2", false, parent);
                if (ListPlan.PLAN == null
                        || !Carriers.pinnedClass(Class.forName("com.google.common.collect.Lists", false, parent),
                                "4dfe33e67024674be051f2650d6e0ab569ee04d18166e909fe8ad9a175cde4ff")
                        || !Carriers.pinnedClass(ops, "e56bf64b34948dbf49bffcee2bd77c53814334ebd878766861b7989031d22248")
                        || !Carriers.pinnedClass(json, "ce4d7acda943591fad22e0e0617acca5e455a038d6e7447aef33c124fa779de7")
                        || !Carriers.pinnedClass(Class.forName(pkg + "JsonOps$ArrayBuilder", false, parent),
                                "bc13937cad8dbe4692d5739c1c6aebbf1e00cddd76ac1bf97dd144362ff3eb1e")
                        || !Carriers.pinnedClass(Class.forName(pkg + "ListBuilder", false, parent),
                                "9dc8fa2e48d5366cb117645e2fa7d319b6a22f1ee73571077917654423eecf41")
                        || !Carriers.pinnedClass(result, "cc5e7cab95ea72d5758986711b8ee804111c1bb3a1ec4e9e679d0a35ba439147")
                        || mapped.getMethod("encodeStart", ops, Object.class).getDeclaringClass() != encoder
                        || capture.getMethod("encodeStart", ops, Object.class).getDeclaringClass() != encoder) return null;
                return new EmptySetPlan(json.getField("INSTANCE").get(null), capture,
                        MethodHandles.publicLookup().findVirtual(encoder, "encodeStart",
                                MethodType.methodType(result, ops, Object.class)));
            } catch (Exception | LinkageError unsupported) {
                return null;
            }
        }
    }

    public static Object encodeEmptySet(Object self, Object data, Object ops, Object value, String site)
            throws Throwable {
        if (!(data instanceof ListMapping m) || m.result() != self || !m.copiesSet()
                || !DfuCodecs.admittedAuthlib(m.source()) || value != java.util.Set.of()
                || ops == null || ops.getClass().getClassLoader() != Placeholders.class.getClassLoader()
                || !ops.getClass().getName().equals("com.mojang.serialization.JsonOps")) throw used(self, site);
        EmptySetPlan p = EmptySetPlan.PLAN;
        if (p == null || ops != p.json() || m.encoder().getClass() != p.capture()) throw used(self, site);
        // Codec$2.encode forwards its three arguments to this exact encoder.
        // Run DFU and the original method reference. Never manufacture a result.
        return p.encodeStart().invoke(m.encoder(), ops, value);
    }

    private static final class PairPlan {
        static final boolean PINNED = pinned();

        private static boolean pinned() {
            String pkg = "com.mojang.serialization.";
            ClassLoader parent = Placeholders.class.getClassLoader();
            try {
                return Carriers.pinnedClass(Class.forName(pkg + "codecs.PairMapCodec", false, parent),
                                "a879cc893b849034069b28b18194e063bc0852ba1de59bc9a4855ccc4d1abb1d")
                        && Carriers.pinnedClass(Class.forName(pkg + "MapCodec$MapCodecCodec", false, parent),
                                "3f318987c98601f968c275a694dcb642312a5ba36a412fa840ea022fc8b35bab");
            } catch (Exception | LinkageError unavailable) {
                return false;
            }
        }
    }

    /** Both fields and the whole pair pipeline have run in the original order. */
    public static Object pairListMapping(Object list, Object to, Object from,
            Object left, Object right) throws Throwable {
        ModClassLoader loader = Driver.loader;
        if (loader == null) return null;
        Object leaf = loader.pairCodecLeaf(left, right);
        if (!DfuCodecs.admittedBlockState(leaf) || !PairPlan.PINNED) return null;
        return listMapping(list, to, from, leaf);
    }

    /** MapCodec.codec()'s record and its component. */
    private record WrapPlan(Class<?> type, MethodHandle map) {
        static final WrapPlan PLAN = plan();

        private static WrapPlan plan() {
            if (!PairPlan.PINNED) return null;
            try {
                String name = "com.mojang.serialization.MapCodec";
                ClassLoader parent = Placeholders.class.getClassLoader();
                Class<?> type = Class.forName(name + "$MapCodecCodec", false, parent);
                return new WrapPlan(type, MethodHandles.publicLookup().findVirtual(type, "codec",
                        MethodType.methodType(Class.forName(name, false, parent))));
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    }

    /** What a counted xmap of such an Either would keep. Nothing may read it. */
    private record WeightedEither(Object encoder, Object decoder) {}

    /**
     * Athena 4.8.0, MultiVariantBlockModel.<clinit> bci 6..31:
     * {@code Codec.either(CODEC.codec(), WeightedList.nonEmptyCodec(CODEC)).xmap(to, from)}.
     * Both branches must hold the same MapCodec object. Codec.xmap then reads the pair's name,
     * whose second half is unknown. As for {@link #tagMapping}, keep the captures, format the
     * first branch as DFU does, count the read of the second and the xmap itself, and return a
     * placeholder that refuses every method. Null leaves the original call, which refuses.
     */
    private static Object weightedEither(Object either, Object to, Object from) throws Throwable {
        if (either == null || either.getClass().getClassLoader() != Placeholders.class.getClassLoader()
                || !either.getClass().getName().equals("com.mojang.serialization.codecs.EitherCodec")
                || !(to instanceof java.util.function.Function<?, ?>)
                || !(from instanceof java.util.function.Function<?, ?>)
                || isPlaceholder(to) || isPlaceholder(from)) return null;
        EitherPlan p = EitherPlan.PLAN;
        if (p == null || either.getClass() != p.type()) return null;
        Object second = p.second().invoke(either);
        if (!(second instanceof Placeholder) || second.getClass() != ListPlan.PLAN.data().getDeclaringClass()
                || !(ListPlan.PLAN.data().get(second) instanceof WeightedNonEmpty leaf)
                || leaf.codec() != second || !leaf.scope().active(Carriers.factsEpoch())) return null;
        WrapPlan wrap = WrapPlan.PLAN;
        Object first = p.first().invoke(either);
        if (wrap == null || first == null || first.getClass() != wrap.type()) return null;
        Object map = wrap.map().invoke(first);
        if (map != leaf.map()) return null;
        Object encoder = p.comap().invoke(either, from);
        Object decoder = p.map().invoke(either, to);
        first.toString();
        countLeafName();
        String owner = "com/mojang/serialization/Codec";
        decaf.rt.sandbox.Boundary.countTrusted(owner, "xmap", MAP_SIG);
        Object result = forCall(ListPlan.PLAN.codec(), owner, "xmap", MAP_SIG);
        ListPlan.PLAN.data().set(result, new WeightedEither(encoder, decoder));
        return result;
    }

    /** Return null for original interface dispatch, including any mod implementation. */
    public static Object listMapping(Object list, Object to, Object from) throws Throwable {
        Object weighted = weightedEither(list, to, from);
        return weighted != null ? weighted : listMapping(list, to, from, null);
    }

    private static Object listMapping(Object list, Object to, Object from, Object pairLeaf) throws Throwable {
        if (list == null || list.getClass().getClassLoader() != Placeholders.class.getClassLoader()
                || !list.getClass().getName().equals("com.mojang.serialization.codecs.ListCodec")
                || !(to instanceof java.util.function.Function<?, ?>) || !(from instanceof java.util.function.Function<?, ?>)
                || isPlaceholder(to) || isPlaceholder(from)) return null;
        ListPlan p = ListPlan.PLAN;
        if (p == null || list.getClass() != p.list()) return null;
        Object leaf = pairLeaf == null ? p.element().invoke(list) : pairLeaf;
        if ((pairLeaf == null && !DfuCodecs.admittedAuthlib(leaf)) || (int) p.min().invoke(list) != 0
                || (int) p.max().invoke(list) != Integer.MAX_VALUE) return null;
        // Codec.xmap bytecodes 0..13. The remaining instructions concatenate
        // the list name and pass it only to the new Codec$2 constructor.
        Object encoder = p.comap().invoke(list, from);
        Object decoder = p.map().invoke(list, to);
        if (pairLeaf == null) countLeafName();
        String owner = "com/mojang/serialization/Codec";
        decaf.rt.sandbox.Boundary.countTrusted(owner, "xmap", MAP_SIG);
        Object result = forCall(p.codec(), owner, "xmap", MAP_SIG);
        p.data().set(result, new ListMapping(result, leaf, encoder, decoder,
                pairLeaf == null && Lambdas.copiesSet(from)));
        return result;
    }

    private static boolean mappedListField(Object self, Object data, String site) {
        return data instanceof ListMapping m && m.result() == self
                && site.equals("com/mojang/serialization/Codec#fieldOf(Ljava/lang/String;)"
                        + "Lcom/mojang/serialization/MapCodec;")
                && (DfuCodecs.admittedAuthlib(m.source()) || DfuCodecs.admittedBlockState(m.source())
                        || DfuCodecs.admittedPlacement(m.source()));
    }

    /** Only called by the exact ExtraCodecs.nonEmptyList shim with its own checker. */
    static Object validatedPlacementList(Object list, java.util.function.Function<?, ?> checker) throws Throwable {
        if (list == null || list.getClass().getClassLoader() != Placeholders.class.getClassLoader()
                || !list.getClass().getName().equals("com.mojang.serialization.codecs.ListCodec")) return null;
        ListPlan p = ListPlan.PLAN;
        if (p == null || list.getClass() != p.list()) return null;
        Object leaf = p.element().invoke(list);
        if (!DfuCodecs.admittedPlacement(leaf) || (int) p.min().invoke(list) != 0
                || (int) p.max().invoke(list) != Integer.MAX_VALUE) return null;
        // Codec.validate passes the same checker twice to flatXmap. Match
        // its bytecodes 0..13, then stop before computing the list's name.
        Object encoder = p.flatComap().invoke(list, checker);
        Object decoder = p.flatMap().invoke(list, checker);
        String owner = "net/minecraft/util/ExtraCodecs";
        String desc = "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
        decaf.rt.sandbox.Boundary.countTrusted(owner, "nonEmptyList", desc);
        Object result = forCall(p.codec(), owner, "nonEmptyList", desc);
        p.data().set(result, new ListMapping(result, leaf, encoder, decoder, false));
        return result;
    }

    /**
     * The body of every generated method: the refusal of the use {@code site} of the
     * placeholder {@code self}, naming the counted call that produced it. That call is the
     * count, so the refusal is not logged a second time, exactly as when a bridge native
     * refuses a placeholder receiver or argument.
     */
    public static Refused used(Object self, String site) {
        // The game would have gone on, perhaps to write the map.
        if (self instanceof PoiMapWrites) Bridge.exposePoiMap(false);
        if (self instanceof DispenserBehaviors) Bridge.exposeDispenserBrush();
        return Refused.alreadyCounted(usedText(site, callOf(self)));
    }

    /**
     * H6's rewrite inserts this before mod code's {@code instanceof}, {@code checkcast},
     * {@code monitorenter}, {@code ifnull} and {@code ifnonnull} ({@code site} names the
     * instruction, and the type for a type check): the operand is handed back unless it is a
     * placeholder, whose use is refused. Also guards {@code StringConcatFactory} operands
     * against indirect {@code StandardSystemProperty#toString()} leaks (calls-r3 re-review M2).
     *
     * <p>One placeholder may be locked: the admitted {@link ManipulatorWrites}, a field known to
     * be non-null whose one object the bridge keeps. Every other check still refuses it.
     *
     * <p>One counted call's result may be null-checked ({@link #builtConsumable}).
     */
    public static Object checked(Object operand, String site) {
        if (isPlaceholder(operand)) {
            if (site.equals("monitorenter") && liveManipulators(operand)) return operand;
            if ((site.equals("ifnull") || site.equals("ifnonnull")) && builtConsumable(operand)) {
                return operand;
            }
            throw used(operand, site);
        }
        if (operand instanceof Enum<?> && isToStringSite(site)) {
            decaf.rt.sandbox.Boundary.checkStandardSystemPropertyToString(operand);
        }
        return operand;
    }

    private static final String CONSUMABLE_BUILD = "net/minecraft/world/item/component/Consumable$Builder"
            + "#build()Lnet/minecraft/world/item/component/Consumable;";

    /**
     * Whether {@code operand} is the counted result of a {@code Consumable.Builder.build()} the
     * bridge followed from its factory. 26.3's body is {@code new Consumable(...)} and
     * {@code areturn}, so the game's value is not null. Nothing else about it is known: a cast,
     * a comparison and every member still refuse. Rust knows the session, the build and the
     * selected Mixins; the call's name alone proves nothing.
     */
    private static boolean builtConsumable(Object operand) {
        return CONSUMABLE_BUILD.equals(callOf(operand)) && Bridge.consumableBuilt(operand);
    }

    /**
     * H6's rewrite calls this on a copy of a call's operand before mod code's call observes it
     * without asking the object: {@code getClass}, {@code toString}, {@code hashCode} and
     * {@code equals} through {@code Object} (a final shim placeholder inherits them, and no
     * placeholder can override {@code getClass}), {@code System.identityHashCode}, and the
     * {@code java.util.Objects} null checks, equality and hashes, which javac also inserts for
     * a bound method reference. Also guards indirect {@code StandardSystemProperty#toString()}
     * sites (calls-r3 re-review M2).
     */
    public static void check(Object operand, String site) {
        if (isPlaceholder(operand)) throw used(operand, site);
        if (operand instanceof Enum<?> && isToStringSite(site)) {
            decaf.rt.sandbox.Boundary.checkStandardSystemPropertyToString(operand);
        }
    }

    private static boolean isToStringSite(String site) {
        return site.equals("concat")
                || site.equals("java/lang/Object#toString()Ljava/lang/String;")
                || site.equals("java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;")
                || site.startsWith("java/util/Objects#toString(")
                || site.equals("java/lang/StringBuilder#append(Ljava/lang/Object;)Ljava/lang/StringBuilder;")
                || site.equals("java/lang/StringBuffer#append(Ljava/lang/Object;)Ljava/lang/StringBuffer;");
    }

    /**
     * H6's rewrite replaces mod code's {@code aastore} with this. The interpreter refuses an
     * unknown value stored into an array whose component is not {@code Object} (it checks the
     * store against the component), after the null and bounds checks, and keeps it in an
     * {@code Object[]}, as a collection keeps it.
     */
    public static void store(Object[] array, int index, Object value) {
        if (value != null && array != null && array.getClass() != Object[].class && isPlaceholder(value)) {
            @SuppressWarnings("unused") Object bounds = array[index];
            throw used(value, "aastore " + internal(array.getClass().getComponentType()));
        }
        if (array != null && index >= 0 && index < array.length)
            GameMixins.check(array.getClass().componentType(), value);
        array[index] = value;
    }

    /**
     * H6's rewrite replaces mod code's {@code System.arraycopy} with this: a placeholder copied
     * into an array whose component is not {@code Object} is refused, as by the interpreter's
     * {@code arraycopy}. A copy {@code System.arraycopy} rejects (bounds, types) is left to it.
     */
    public static void arraycopy(Object src, int srcPos, Object dest, int destPos, int length) {
        if (src instanceof Object[] from && dest instanceof Object[] to && dest.getClass() != Object[].class
                && srcPos >= 0 && destPos >= 0 && length > 0
                && length <= from.length - srcPos && length <= to.length - destPos) {
            for (int i = srcPos; i < srcPos + length; i++) {
                if (isPlaceholder(from[i])) throw used(from[i], "java/lang/System#arraycopy");
                GameMixins.check(to.getClass().componentType(), from[i]);
            }
        }
        System.arraycopy(src, srcPos, dest, destPos, length);
    }

    /**
     * H6's rewrite links mod code's string concatenation through these instead of
     * {@code StringConcatFactory}: the JDK's own concatenation, with every reference operand
     * that could be a placeholder checked first (the interpreter refuses an unknown operand of
     * a concatenation). A {@code String} operand never is one.
     */
    public static CallSite makeConcatWithConstants(MethodHandles.Lookup lookup, String name, MethodType type,
            String recipe, Object... constants) throws StringConcatException {
        return checkConcatResult(
                guarded(StringConcatFactory.makeConcatWithConstants(lookup, name, type, recipe, constants),
                        type, "concat", type.parameterCount()),
                type);
    }

    public static CallSite makeConcat(MethodHandles.Lookup lookup, String name, MethodType type)
            throws StringConcatException {
        return checkConcatResult(
                guarded(StringConcatFactory.makeConcat(lookup, name, type), type, "concat", type.parameterCount()),
                type);
    }

    /**
     * Stage 1 (M11'/M20): guard {@code ObjectMethods.bootstrap} for Java {@code record}
     * {@code toString()} so a record holding a {@code Thread} cannot leak {@code Thread[#...]}
     * past {@link decaf.rt.sandbox.ModThreads#checkString(String)}. Matches
     * {@code ObjectMethods.bootstrap}'s exact parameter and return types.
     */
    public static Object recordToString(MethodHandles.Lookup lookup, String name,
            java.lang.invoke.TypeDescriptor type, Class<?> recordClass, String names,
            MethodHandle... getters) throws Throwable {
        Object result = java.lang.runtime.ObjectMethods.bootstrap(
                lookup, name, type, recordClass, names, getters);
        if (result instanceof CallSite base) {
            return new ConstantCallSite(MethodHandles.filterReturnValue(base.getTarget(), CHECK_STRING_HANDLE));
        }
        return result;
    }

    /**
     * B-KS5: guard {@code ObjectMethods.bootstrap("equals", ...)} for Java {@code record}
     * {@code equals(Object)} so comparing components holding the mod loader against a non-mod,
     * non-exact library object (e.g. {@code JsonNull.INSTANCE.equals(L)}) counts instead of
     * running uncounted. Matches {@code ObjectMethods.bootstrap}'s exact signature.
     */
    public static Object recordEquals(MethodHandles.Lookup lookup, String name,
            java.lang.invoke.TypeDescriptor type, Class<?> recordClass, String names,
            MethodHandle... getters) throws Throwable {
        Object result = java.lang.runtime.ObjectMethods.bootstrap(
                lookup, name, type, recordClass, names, getters);
        if (result instanceof CallSite base && type instanceof MethodType mt
                && mt.parameterCount() == 2 && mt.returnType() == boolean.class) {
            MethodHandle[] refGetters = java.util.Arrays.stream(getters)
                    .filter(g -> !g.type().returnType().isPrimitive())
                    .map(g -> g.asType(MethodType.methodType(Object.class, Object.class)))
                    .toArray(MethodHandle[]::new);
            if (refGetters.length == 0) return base;
            String call = recordClass.getName().replace('.', '/') + "#equals(Ljava/lang/Object;)Z";
            MethodHandle check = MethodHandles.insertArguments(
                            RECORD_EQUALS_CHECK, 0, recordClass, refGetters, call)
                    .asType(MethodType.methodType(void.class, mt.parameterType(0), mt.parameterType(1)));
            return new ConstantCallSite(MethodHandles.foldArguments(base.getTarget(), check));
        }
        return result;
    }

    private static CallSite checkConcatResult(CallSite site, MethodType type) {
        boolean hasRef = false;
        for (int i = 0; i < type.parameterCount(); i++) {
            if (!type.parameterType(i).isPrimitive()) {
                hasRef = true;
                break;
            }
        }
        if (!hasRef) return site;
        return new ConstantCallSite(MethodHandles.filterReturnValue(site.getTarget(), CHECK_STRING_HANDLE));
    }

    /**
     * H6's rewrite links mod code's pattern {@code switch} through this instead of
     * {@code SwitchBootstraps.typeSwitch}: the selector is checked first for a placeholder, and
     * an {@link UnknownClassCarrier} selector routes each label through {@link Carriers#typeSwitch}
     * instead of testing its synthetic carrier class.
     */
    public static CallSite typeSwitch(MethodHandles.Lookup lookup, String name, MethodType type, Object... labels) {
        CallSite base = guarded(SwitchBootstraps.typeSwitch(lookup, name, type, labels), type, "typeSwitch", 1);
        if (type.parameterCount() < 2 || type.parameterType(0).isPrimitive()) {
            return base;
        }
        MethodHandle target = GameMixins.typeSwitch(base.getTarget(), labels);
        MethodHandle test = MethodHandles.dropArguments(
                IS_UNKNOWN_CARRIER.asType(MethodType.methodType(boolean.class, type.parameterType(0))),
                1, type.parameterType(1));
        MethodHandle carrier = MethodHandles.insertArguments(CARRIER_TYPE_SWITCH, 2, lookup, (Object) labels)
                .asType(type);
        return new ConstantCallSite(MethodHandles.guardWithTest(test, carrier, target));
    }

    private static final MethodHandle CHECKED_HANDLE = checkedHandle();
    private static final MethodHandle CHECK_STRING_HANDLE = checkStringHandle();
    private static final MethodHandle RECORD_EQUALS_CHECK = recordEqualsCheckHandle();
    private static final MethodHandle IS_UNKNOWN_CARRIER = isUnknownCarrierHandle();
    private static final MethodHandle CARRIER_TYPE_SWITCH = carrierTypeSwitchHandle();

    private static MethodHandle checkedHandle() {
        try {
            return MethodHandles.lookup().findStatic(Placeholders.class, "checked",
                    MethodType.methodType(Object.class, Object.class, String.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static MethodHandle checkStringHandle() {
        try {
            return MethodHandles.lookup().findStatic(decaf.rt.sandbox.ModThreads.class, "checkString",
                    MethodType.methodType(String.class, String.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static MethodHandle recordEqualsCheckHandle() {
        try {
            return MethodHandles.lookup().findStatic(decaf.rt.sandbox.RealLoads.class, "checkRecordEquals",
                    MethodType.methodType(void.class, Class.class, MethodHandle[].class, String.class,
                            Object.class, Object.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static boolean isUnknownCarrier(Object selector) {
        return selector instanceof UnknownClassCarrier;
    }

    private static MethodHandle isUnknownCarrierHandle() {
        try {
            return MethodHandles.lookup().findStatic(Placeholders.class, "isUnknownCarrier",
                    MethodType.methodType(boolean.class, Object.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static MethodHandle carrierTypeSwitchHandle() {
        try {
            return MethodHandles.lookup().findStatic(Carriers.class, "typeSwitch",
                    MethodType.methodType(int.class, Object.class, int.class,
                            MethodHandles.Lookup.class, Object[].class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /** {@code site}'s target with its first {@code count} reference operands checked. */
    private static CallSite guarded(CallSite site, MethodType type, String use, int count) {
        MethodHandle target = site.getTarget();
        for (int i = 0; i < count && i < type.parameterCount(); i++) {
            Class<?> operand = type.parameterType(i);
            if (operand.isPrimitive() || operand == String.class) continue;
            MethodHandle check = MethodHandles.insertArguments(CHECKED_HANDLE, 1, use)
                    .asType(MethodType.methodType(operand, operand));
            target = MethodHandles.filterArguments(target, i, check);
        }
        return new ConstantCallSite(target);
    }

    /**
     * H6's rewrite replaces mod code's {@code if_acmpeq} and {@code if_acmpne} with this and
     * {@code ifne}/{@code ifeq}: reference identity, unless either side is a placeholder,
     * which the interpreter refuses to compare (the left operand's call is named first).
     */
    public static boolean same(Object left, Object right) {
        if (isPlaceholder(left)) throw used(left, "==");
        if (isPlaceholder(right)) throw used(right, "==");
        return left == right;
    }

    /**
     * Called by Rust when Java hands it an object it has not seen: the interpreter key of a
     * placeholder Java made ({@link #forCall}), or null for any other object.
     */
    static String key(Object object) {
        if (object != null && (WEIGHT_BUILDER + "#build" + WEIGHT_BUILD).equals(markedCall(object))) {
            return key(WEIGHT_BUILDER, "build", WEIGHT_BUILD);
        }
        Field[] fields = object instanceof Placeholder ? FIELDS.get(object.getClass()) : null;
        if (fields == null) return null;
        try {
            return (String) fields[0].get(object);
        } catch (IllegalAccessException e) {
            return null;
        }
    }

    /** The interpreter's {@code UnknownValueUsed} text after the use's site. */
    static String usedText(String site, String call) {
        return site + ": unknown value from counted host call " + call + " was used";
    }

    private static String callOf(Object self) {
        Field[] fields = self == null ? null : FIELDS.get(self.getClass());
        if (fields == null) {
            String marked = self == null ? null : markedCall(self);
            return marked == null ? "<unnamed>" : marked;
        }
        try {
            return (String) fields[1].get(self);
        } catch (IllegalAccessException e) {
            return "<unnamed>";
        }
    }

    /**
     * P8 (w1220): whether {@code object} is a generated placeholder for exactly the counted call
     * {@code owner#name desc} ({@code placeholder.ByClassWrites} wraps only that one).
     */
    public static boolean producedBy(Object object, String owner, String name, String desc) {
        return object instanceof Placeholder && key(owner, name, desc).equals(key(object));
    }

    /** {@link #key(String, String, String)} for a placeholder class outside this package. */
    public static String callKey(String owner, String name, String desc) {
        return key(owner, name, desc);
    }

    /** The interpreter's key for a call: {@code serde_json} of {@code [owner, name, desc]}. */
    static String key(String owner, String name, String desc) {
        return "[" + json(owner) + "," + json(name) + "," + json(desc) + "]";
    }

    private static String json(String text) {
        var out = new StringBuilder(text.length() + 2).append('"');
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\"");
                case '\\' -> out.append("\\\\");
                case '\n' -> out.append("\\n");
                case '\r' -> out.append("\\r");
                case '\t' -> out.append("\\t");
                case '\b' -> out.append("\\b");
                case '\f' -> out.append("\\f");
                default -> {
                    if (c < 0x20) out.append(String.format("\\u%04x", (int) c));
                    else out.append(c);
                }
            }
        }
        return out.append('"').toString();
    }

    // ---- planning a type ------------------------------------------------------------------

    /** Thrown while planning: the type has no placeholder, for this reason. */
    private static final class Unsupported extends Exception {
        Unsupported(String why) {
            super(why, null, false, false);
        }
    }

    private static Plan plan(Class<?> type, boolean shim) {
        try {
            check(type, shim);
            if (Modifier.isFinal(type.getModifiers())) {
                // A final concrete shim (check allowed no other final type): itself.
                return new Plan(type, null, null, null);
            }
            Class<?> carrier = generate(type, shim, null);
            Field[] fields = FIELDS.get(carrier);
            if (fields == null) return new Plan(null, null, null, "generated class has no fields");
            return new Plan(carrier, fields[0], fields[1], null);
        } catch (Unsupported e) {
            return new Plan(null, null, null, e.getMessage());
        } catch (Throwable e) {
            // A signature naming a class that cannot load, a verify error: no placeholder.
            return new Plan(null, null, null, e.toString());
        }
    }

    /** Throws when {@code type} cannot have a placeholder at all. */
    private static void check(Class<?> type, boolean shim) throws Unsupported {
        if (type.isPrimitive() || type.isArray()) throw new Unsupported("primitive or array");
        int flags = type.getModifiers();
        if (!Modifier.isPublic(flags)) throw new Unsupported("not public");
        if (type.isHidden()) throw new Unsupported("hidden class");
        if (type.isEnum() || type == Enum.class) throw new Unsupported("enum");
        Module module = type.getModule();
        if (module.isNamed() && !module.isExported(type.getPackageName())) {
            throw new Unsupported("package not exported");
        }
        boolean concrete = !type.isInterface() && !Modifier.isAbstract(flags);
        if (Modifier.isFinal(flags) || type.isSealed()) {
            // String, the boxes, records and every other final type: only a shim class may be
            // allocated as itself, since its methods are bridge stubs.
            if (shim && concrete && Modifier.isFinal(flags)) return;
            throw new Unsupported("final or sealed");
        }
        if (!shim && concrete && type != Object.class) {
            throw new Unsupported("concrete class outside the shims");
        }
        if (!shim) {
            // A JDK or library superclass must keep no state: no constructor ran.
            for (Class<?> c = type; c != null && c != Object.class; c = c.getSuperclass()) {
                for (Field field : c.getDeclaredFields()) {
                    if (!Modifier.isStatic(field.getModifiers())) {
                        throw new Unsupported("instance field " + c.getName() + "." + field.getName());
                    }
                }
            }
        }
    }

    /**
     * The methods the generated class overrides, by name and descriptor. A final method is
     * skipped for a shim (it is a bridge stub) and makes a JDK or library type unsupported (its
     * code would run). So is a package-private one, which no class in another package can
     * override; an abstract one of either kind leaves nothing to implement it with.
     */
    private static Map<String, Method> overridable(Class<?> type, boolean shim, Method getter)
            throws Unsupported {
        var out = new LinkedHashMap<String, Method>();
        var finals = new HashSet<String>();
        // The class chain first, nearest first, so a final declaration blocks the methods it
        // implements; an interface's type starts at Object.
        for (Class<?> c = type.isInterface() ? Object.class : type; c != null; c = c.getSuperclass()) {
            for (Method method : c.getDeclaredMethods()) {
                if (method.equals(getter)) {
                    // Only the audited final MapCodec.forGetter, never an ordinary plan.
                    finals.add(method.getName() + descriptor(method));
                } else {
                    consider(c, method, shim, out, finals);
                }
            }
        }
        for (Class<?> i : interfaces(type)) {
            for (Method method : i.getDeclaredMethods()) consider(i, method, shim, out, finals);
        }
        return out;
    }

    private static void consider(Class<?> owner, Method method, boolean shim, Map<String, Method> out,
            Set<String> finals) throws Unsupported {
        int flags = method.getModifiers();
        if (Modifier.isStatic(flags) || Modifier.isPrivate(flags)) return;
        String key = method.getName() + descriptor(method);
        // From Object only these three: getClass, notify and wait are final, and clone and
        // finalize stay Object's (overriding finalize would register a finalizer).
        if (owner == Object.class && !OBJECT_METHODS.contains(key)) return;
        if (Modifier.isFinal(flags)) {
            if (!shim) throw new Unsupported("final method " + owner.getName() + "." + key);
            finals.add(key);
            return;
        }
        if (!Modifier.isPublic(flags) && !Modifier.isProtected(flags)) {
            if (Modifier.isAbstract(flags) || !shim) {
                throw new Unsupported("package-private method " + owner.getName() + "." + key);
            }
            return;
        }
        if (!finals.contains(key)) out.putIfAbsent(key, method);
    }

    /** Every superinterface of {@code type}, its own included when it is one. */
    private static Set<Class<?>> interfaces(Class<?> type) {
        var out = new LinkedHashSet<Class<?>>();
        var pending = new ArrayDeque<Class<?>>();
        for (Class<?> c = type; c != null; c = c.getSuperclass()) {
            if (c.isInterface()) pending.add(c);
            for (Class<?> i : c.getInterfaces()) pending.add(i);
        }
        while (!pending.isEmpty()) {
            Class<?> i = pending.removeFirst();
            if (out.add(i)) for (Class<?> parent : i.getInterfaces()) pending.add(parent);
        }
        return out;
    }

    private static String descriptor(Method method) {
        return MethodType.methodType(method.getReturnType(), method.getParameterTypes()).descriptorString();
    }

    private static String internal(Class<?> type) {
        return type.getName().replace('.', '/');
    }

    /** Two verified DFU mappings, their validate form and a default-valued optional field. */
    private static boolean writeCountedMapping(java.lang.classfile.ClassBuilder cb,
            ClassDesc declared, ClassDesc carrier, String method, String descriptor, String site) {
        int flags = ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC;
        MethodTypeDesc guard = MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void,
                CD_Object, CD_Object, CD_Object, CD_String);
        MethodTypeDesc signature = MethodTypeDesc.ofDescriptor(descriptor);
        if (method.equals("optionalFieldOf") && descriptor.equals(
                "(Ljava/lang/String;Ljava/lang/Object;)Lcom/mojang/serialization/MapCodec;")) {
            cb.withMethodBody(method, signature, flags, code -> {
                var ordinary = code.newLabel();
                code.aload(0).aload(0).getfield(carrier, MAPPING, CD_Object)
                        .aload(1).aload(2).ldc(site).invokestatic(SELF, "countedOptional",
                                MethodTypeDesc.of(CD_Object, CD_Object, CD_Object, CD_String, CD_Object, CD_String));
                code.astore(3).aload(3).ifnull(ordinary);
                code.aload(3).checkcast(signature.returnType()).areturn();
                code.labelBinding(ordinary);
                code.aload(0).aload(0).getfield(carrier, MAPPING, CD_Object).aload(2).ldc(site)
                        .invokestatic(SELF, "checkMappedOptional", guard);
                code.aload(0).aload(1).aload(2).invokespecial(declared, method, signature, true).areturn();
            });
            return true;
        }
        // DFU 10.0.21 Codec.validate, bci 0..8, is only flatXmap(checker, checker) on the
        // receiver. The parent default reaches the counted flatXmap below.
        if (method.equals("validate") && descriptor.equals(
                "(Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;")) {
            cb.withMethodBody(method, signature, flags, code -> code
                    .aload(0).aload(1).aload(1).ldc(site).invokestatic(SELF, "checkMappingSource", guard)
                    .aload(0).aload(1).invokespecial(declared, method, signature, true).areturn());
            return true;
        }
        boolean flat = method.equals("flatXmap");
        if (!descriptor.equals(MAP_SIG) || !(flat || method.equals("xmap"))) return false;
        MethodTypeDesc encoder = MethodTypeDesc.ofDescriptor(
                "(Ljava/util/function/Function;)Lcom/mojang/serialization/Encoder;");
        MethodTypeDesc decoder = MethodTypeDesc.ofDescriptor(
                "(Ljava/util/function/Function;)Lcom/mojang/serialization/Decoder;");
        cb.withMethodBody(method, signature, flags, code -> {
            code.aload(0).aload(1).aload(2).ldc(site).invokestatic(SELF, "checkMappingSource", guard);
            // DFU 10.0.21 Codec.xmap/flatXmap, bci 0..13. Resolve each inherited
            // default via the direct superinterface and keep the order of captures.
            code.aload(0).ldc(method);
            code.aload(0).aload(2).invokespecial(declared, flat ? "flatComap" : "comap", encoder, true);
            code.aload(0).aload(1).invokespecial(declared, flat ? "flatMap" : "map", decoder, true);
            code.invokestatic(SELF, "countedMapping", MethodTypeDesc.of(
                    CD_Object, CD_Object, CD_String, CD_Object, CD_Object)).checkcast(declared).areturn();
        });
        return true;
    }

    /** Generate and define the placeholder class for {@code type}. */
    private static Class<?> generate(Class<?> type, boolean shim, Method getter) throws Unsupported {
        Map<String, Method> methods = overridable(type, shim, getter);
        String name = PACKAGE + type.getName() + "$$Placeholder";
        ClassDesc declared = ClassDesc.of(type.getName());
        boolean codec = !shim && type.getName().equals("com.mojang.serialization.Codec")
                && DfuCodecs.pinnedRegistrationDefaults(type);
        boolean mapping = codec && DfuCodecs.pinnedMappingDefaults();
        ClassDesc carrier = ClassDesc.of(name);
        byte[] bytes = ClassFile.of().build(carrier, cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_FINAL | ACC_SUPER | ACC_SYNTHETIC);
            if (type.isInterface()) {
                cb.withSuperclass(CD_Object).withInterfaceSymbols(declared, MARKER);
            } else {
                cb.withSuperclass(declared).withInterfaceSymbols(MARKER);
            }
            if (getter != null) {
                MethodTypeDesc init = MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void);
                cb.withMethodBody("<init>", init, ACC_PRIVATE | ACC_SYNTHETIC, code ->
                        code.aload(0).invokespecial(declared, "<init>", init).return_());
            }
            cb.withField(KEY, CD_String, ACC_PRIVATE | ACC_SYNTHETIC);
            cb.withField(CALL, CD_String, ACC_PRIVATE | ACC_SYNTHETIC);
            if (codec || getter != null) cb.withField(MAPPING, CD_Object, ACC_PRIVATE | ACC_SYNTHETIC);
            for (Method method : methods.values()) {
                String descriptor = descriptor(method);
                String site = internal(method.getDeclaringClass()) + "#" + method.getName() + descriptor;
                if (shim && internal(type).equals(WEIGHT_BUILDER) && method.getDeclaringClass() == type
                        && method.getName().equals("build") && descriptor.equals(WEIGHT_BUILD)) {
                    var signature = MethodTypeDesc.ofDescriptor(descriptor);
                    cb.withMethodBody("build", signature, ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC, code ->
                            code.aload(0).ldc(site).invokestatic(SELF, "checkWeightedBuilder",
                                    MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void, CD_Object, CD_String))
                                    .aload(0).invokespecial(declared, "build", signature).areturn());
                    continue;
                }
                if (mapping && method.getName().equals("toString") && descriptor.equals("()Ljava/lang/String;")) {
                    cb.withMethodBody("toString", MethodTypeDesc.of(CD_String),
                            ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC, code -> code.aload(0)
                                    .aload(0).getfield(carrier, MAPPING, CD_Object).ldc(site)
                                    .invokestatic(SELF, "codecText",
                                            MethodTypeDesc.of(CD_String, CD_Object, CD_Object, CD_String))
                                    .areturn());
                    continue;
                }
                // EitherCodec.xmap eagerly formats both operands. Let
                // DFU visit the real argument in its own order and refuse
                // if either name is unknown.
                if (mapping && method.isDefault() && method.getDeclaringClass() == type
                        && method.getName().equals("withAlternative")
                        && descriptor.equals("(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;")) {
                    MethodTypeDesc signature = MethodTypeDesc.ofDescriptor(descriptor);
                    cb.withMethodBody(method.getName(), signature, ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC,
                            code -> code.aload(0).aload(0).getfield(carrier, MAPPING, CD_Object).ldc(site)
                                    .invokestatic(SELF, "checkAlternative", MethodTypeDesc.of(
                                            java.lang.constant.ConstantDescs.CD_void, CD_Object, CD_Object, CD_String))
                                    .aload(0).aload(1).invokespecial(declared, method.getName(), signature, true).areturn());
                    continue;
                }
                if (codec && method.isDefault() && !method.isBridge() && method.getDeclaringClass() == type
                        && valueDefault(method.getName(), descriptor)) {
                    MethodTypeDesc signature = MethodTypeDesc.ofDescriptor(descriptor);
                    cb.withMethodBody(method.getName(), signature, ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC,
                            code -> code.aload(0).aload(1).ldc(site).invokestatic(SELF, "checkUnitDefault",
                                    MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void,
                                            CD_Object, CD_Object, CD_String))
                                    .aload(0).aload(1).invokespecial(declared, method.getName(), signature, true)
                                    .areturn());
                    continue;
                }
                if (codec && DfuCodecs.registrationDefault(type, method, descriptor)) {
                    // The only admitted arguments are zero arguments or a single
                    // String. Invoke the exact parent default on the same object.
                    MethodTypeDesc signature = MethodTypeDesc.ofDescriptor(descriptor);
                    cb.withMethodBody(method.getName(), signature,
                            ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC, code -> {
                                code.aload(0).aload(0).getfield(carrier, MAPPING, CD_Object).ldc(site)
                                        .invokestatic(SELF, "checkCodecField", MethodTypeDesc.of(
                                                java.lang.constant.ConstantDescs.CD_void, CD_Object, CD_Object, CD_String));
                                code.aload(0);
                                if (signature.parameterCount() == 1) code.aload(1);
                                code.invokespecial(declared, method.getName(), signature, true).areturn();
                            });
                    continue;
                }
                if (mapping && method.isDefault() && !method.isBridge()
                        && method.getDeclaringClass().getName().equals("com.mojang.serialization.Encoder")
                        && method.getName().equals("encodeStart") && descriptor.equals(ENCODE_START)) {
                    MethodTypeDesc signature = MethodTypeDesc.ofDescriptor(descriptor);
                    cb.withMethodBody(method.getName(), signature,
                            ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC, code -> code
                                    .aload(0).aload(0).getfield(carrier, MAPPING, CD_Object)
                                    .aload(1).aload(2).ldc(site)
                                    .invokestatic(SELF, "encodeEmptySet", MethodTypeDesc.of(CD_Object,
                                            CD_Object, CD_Object, CD_Object, CD_Object, CD_String))
                                    .checkcast(signature.returnType()).areturn());
                    continue;
                }
                if (mapping && method.getDeclaringClass() == type && method.isDefault() && !method.isBridge()
                        && writeCountedMapping(cb, declared, carrier, method.getName(), descriptor, site)) {
                    continue;
                }
                cb.withMethodBody(method.getName(), MethodTypeDesc.ofDescriptor(descriptor),
                        ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC, code -> code
                                .aload(0)
                                .ldc(site)
                                .invokestatic(SELF, "used", USED)
                                .athrow());
            }
        });
        ClassLoader parent = type.getClassLoader() == null
                ? Placeholders.class.getClassLoader() : type.getClassLoader();
        return new Definer(parent).define(name, bytes);
    }

    /**
     * Defines one generated class. Its parent sees the declared type; the three runtime
     * classes the generated code names are always this runtime's own, whatever the parent
     * (a JDK type's loader cannot see them). One loader per declared type: nothing keeps a
     * map of loaders, and a type's placeholder class goes with it.
     */
    private static final class Definer extends ClassLoader {
        Definer(ClassLoader parent) {
            super("decaf-placeholder", parent);
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            return switch (name) {
                case "decaf.rt.Placeholders" -> Placeholders.class;
                case "decaf.rt.Placeholder" -> Placeholder.class;
                case "decaf.rt.Refused" -> Refused.class;
                default -> super.loadClass(name, resolve);
            };
        }

        Class<?> define(String name, byte[] bytes) {
            return defineClass(name, bytes, 0, bytes.length);
        }
    }

    /**
     * {@code sun.misc.Unsafe.allocateInstance}, bound, found reflectively so that nothing here
     * names the unsupported class at compile time. jdk.unsupported opens {@code sun.misc}, and
     * {@code allocateInstance} is not one of the memory-access methods JDK 25 warns about.
     */
    private static MethodHandle allocator() {
        try {
            Class<?> type = Class.forName("sun.misc.Unsafe");
            Field field = type.getDeclaredField("theUnsafe");
            field.setAccessible(true);
            return MethodHandles.lookup()
                    .findVirtual(type, "allocateInstance", MethodType.methodType(Object.class, Class.class))
                    .bindTo(field.get(null));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /** Refuse the unknown key by its own origin, and also invalidate the map. */
    public static Refused unknownDispenserKey(Object key, String site) {
        Bridge.exposeDispenserBrush();
        return used(key, site);
    }
}
