package decaf.rt;

import static java.lang.classfile.ClassFile.ACC_FINAL;
import static java.lang.classfile.ClassFile.ACC_PRIVATE;
import static java.lang.classfile.ClassFile.ACC_PUBLIC;
import static java.lang.classfile.ClassFile.ACC_SUPER;
import static java.lang.classfile.ClassFile.ACC_SYNTHETIC;
import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_String;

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
 * <p>An object is allocated without a constructor ({@code Unsafe.allocateInstance}), so no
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
        return make(declared, key, call, shim);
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
            for (Object gone; (gone = UNMARKED.poll()) != null; ) MARKS.remove(gone);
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

    // ---- using one ------------------------------------------------------------------------

    /** The guard in the three deferred DFU wrapper constructors. All other
     * placeholders, including other Codec values, keep their original refusal. */
    public static void checkCodecField(Object self, String site) {
        if (!DfuCodecs.admittedCodecField(self)) throw used(self, site);
    }

    /**
     * The body of every generated method: the refusal of the use {@code site} of the
     * placeholder {@code self}, naming the counted call that produced it. That call is the
     * count, so the refusal is not logged a second time, exactly as when a bridge native
     * refuses a placeholder receiver or argument.
     */
    public static Refused used(Object self, String site) {
        return Refused.alreadyCounted(usedText(site, callOf(self)));
    }

    /**
     * H6's rewrite inserts this before mod code's {@code instanceof}, {@code checkcast},
     * {@code monitorenter}, {@code ifnull} and {@code ifnonnull} ({@code site} names the
     * instruction, and the type for a type check): the operand is handed back unless it is a
     * placeholder, whose use is refused. Also guards {@code StringConcatFactory} operands
     * against indirect {@code StandardSystemProperty#toString()} leaks (calls-r3 re-review M2).
     */
    public static Object checked(Object operand, String site) {
        if (isPlaceholder(operand)) throw used(operand, site);
        if (operand instanceof Enum<?> && isToStringSite(site)) {
            decaf.rt.sandbox.Boundary.checkStandardSystemPropertyToString(operand);
        }
        return operand;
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
        MethodHandle target = base.getTarget();
        MethodHandle test = MethodHandles.dropArguments(
                IS_UNKNOWN_CARRIER.asType(MethodType.methodType(boolean.class, type.parameterType(0))),
                1, type.parameterType(1));
        MethodHandle carrier = MethodHandles.insertArguments(CARRIER_TYPE_SWITCH, 2, lookup, (Object) labels)
                .asType(type);
        return new ConstantCallSite(MethodHandles.guardWithTest(test, carrier, target));
    }

    private static final MethodHandle CHECKED_HANDLE = checkedHandle();
    private static final MethodHandle CHECK_STRING_HANDLE = checkStringHandle();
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
            Class<?> carrier = generate(type, shim);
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
    private static Map<String, Method> overridable(Class<?> type, boolean shim) throws Unsupported {
        var out = new LinkedHashMap<String, Method>();
        var finals = new HashSet<String>();
        // The class chain first, nearest first, so a final declaration blocks the methods it
        // implements; an interface's type starts at Object.
        for (Class<?> c = type.isInterface() ? Object.class : type; c != null; c = c.getSuperclass()) {
            for (Method method : c.getDeclaredMethods()) consider(c, method, shim, out, finals);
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

    /** Generate and define the placeholder class for {@code type}. */
    private static Class<?> generate(Class<?> type, boolean shim) throws Unsupported {
        Map<String, Method> methods = overridable(type, shim);
        String name = PACKAGE + type.getName() + "$$Placeholder";
        ClassDesc declared = ClassDesc.of(type.getName());
        boolean codec = !shim && type.getName().equals("com.mojang.serialization.Codec")
                && DfuCodecs.pinnedRegistrationDefaults(type);
        byte[] bytes = ClassFile.of().build(ClassDesc.of(name), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_FINAL | ACC_SUPER | ACC_SYNTHETIC);
            if (type.isInterface()) {
                cb.withSuperclass(CD_Object).withInterfaceSymbols(declared, MARKER);
            } else {
                cb.withSuperclass(declared).withInterfaceSymbols(MARKER);
            }
            cb.withField(KEY, CD_String, ACC_PRIVATE | ACC_SYNTHETIC);
            cb.withField(CALL, CD_String, ACC_PRIVATE | ACC_SYNTHETIC);
            for (Method method : methods.values()) {
                String descriptor = descriptor(method);
                String site = internal(method.getDeclaringClass()) + "#" + method.getName() + descriptor;
                if (codec && DfuCodecs.registrationDefault(type, method, descriptor)) {
                    // The only admitted arguments are zero arguments or a single
                    // String. Invoke the exact parent default on the same object.
                    MethodTypeDesc signature = MethodTypeDesc.ofDescriptor(descriptor);
                    cb.withMethodBody(method.getName(), signature,
                            ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC, code -> {
                                code.aload(0).ldc(site).invokestatic(SELF, "checkCodecField",
                                        MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void, CD_Object, CD_String));
                                code.aload(0);
                                if (signature.parameterCount() == 1) code.aload(1);
                                code.invokespecial(declared, method.getName(), signature, true).areturn();
                            });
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
}
