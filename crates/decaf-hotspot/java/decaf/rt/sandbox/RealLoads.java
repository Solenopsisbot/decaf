package decaf.rt.sandbox;

/**
 * What a mod asks of its loader that has other code run in the real launch than here
 * ({@code bridge/bootstrap_hold.rs}). Nothing in Decaf can run that code, so it is only noted: the
 * files it may change are unknown from then on.
 */
public final class RealLoads {
    private RealLoads() {}

    /** Mixin applies the selected Mixins to the class, and runs the mods' code that belongs to it. */
    private static final int LOAD = 0;
    /** Any other code. */
    private static final int DIFFERS = 1;
    /** A reach of the loader's fields, which holds the transformer of every later class. */
    private static final int REACHED = 2;

    /** Whether the declared launch has a name. */
    private enum Declared { YES, NO, MAYBE }

    /**
     * A mod asked for {@code internal}, which Decaf's own loader answered from a shim. Knot defines
     * the real class. The Loader's classes come from its parent, without Mixin. Whether mods have
     * code that runs then was asked when the selection ended, so later code is asked for here.
     */
    public static void shim(decaf.rt.ModClassLoader mods, String internal) {
        if (aboveKnot(internal)) {
            sign(DIFFERS, "a load of " + internal + ", which the mod loader is not here");
            Boundary.countInert(internal, "<load>", "()V");
        }
        if (internal.startsWith("net/fabricmc/loader/") || internal.startsWith("net/fabricmc/api/")) return;
        sign(mods.lateApplicationCode() ? DIFFERS : LOAD, "a load of " + internal);
    }

    /**
     * Knot's interface: a shim of it is no type of Decaf's loader. Its superclass is Decaf's own
     * class of that name, which the loader extends.
     */
    private static boolean aboveKnot(String internal) {
        return internal.equals("net/fabricmc/loader/impl/launch/knot/KnotClassDelegate$ClassLoaderAccess");
    }

    /**
     * The mod loader found no {@code internal}. Unless the declared launch provably lacks it too,
     * the mod goes another way there. {@code ModClassLoader.missingLoads} counts the load;
     * launcher classes are always counted and signed.
     */
    public static void absent(decaf.rt.ModClassLoader mods, String internal) {
        if (declared(mods, internal) != Declared.NO || launcher(internal)) {
            sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        }
        if (launcher(internal)) Boundary.countInert(internal, "<load>", "()V");
    }

    /** The Loader's classes that a look at the mod loader leads to: Knot's own, and its superclass's package. */
    static boolean launcher(String internal) {
        return internal.startsWith("net/fabricmc/loader/impl/launch/")
                || internal.startsWith("net/fabricmc/loader/impl/mrj/");
    }

    /** ASM hierarchy lookup on a plain ClassWriter/SimpleVerifier that diverges from Knot. */
    static void asmDivergent(String owner, String name) {
        sign(DIFFERS, owner + "#" + name + " diverges from real Knot");
    }

    /**
     * The declared launch's answer for the class {@code internal}, from {@link
     * ClassResources#holders}: the one judge of which of its sources hold a name.
     */
    private static Declared declared(decaf.rt.ModClassLoader mods, String internal) {
        // Knot strips these by side, as this loader does.
        if (mods.isAbsentOnSide(internal.replace('/', '.'))) return Declared.NO;
        ClassResources.Holders held;
        try {
            held = ClassResources.holders(mods, internal + ".class");
        } catch (UnsatisfiedLinkError alone) {
            // A probe of the loader without the bridge, as in sign().
            return Declared.MAYBE;
        }
        // A jar surely holds it: a mod's, a server library's, the JDK's, the game's or MixinExtras.
        if (!held.copies().isEmpty() || held.jdk() != null && !held.jdk().isEmpty()
                || held.server() && held.has(ClassResources.GAME) || held.has(ClassResources.LOADER_MOD)) {
            return Declared.YES;
        }
        return held.nowhere() ? Declared.NO : Declared.MAYBE;
    }

    /**
     * {@code caller}'s call names a class: a binary or internal name, or an array's. It may ask
     * another loader than the mod loader, where Knot would have answered.
     */
    static void named(Class<?> caller, String name) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        String internal = DecafNames.element(name).replace('.', '/');
        if (mods.isShim(internal)) shim(mods, internal);
        else if (mods.getResource(internal + ".class") == null) absent(mods, internal);
    }

    /**
     * A lookup of {@code caller}'s found no class. Whichever loader it asked, Knot holds the mods,
     * the game and its libraries, so any class that is not proven absent is signed and counted once
     * (mod loader misses are already counted via {@code ModClassLoader.missingLoads}).
     */
    static void failed(Class<?> caller, String name, long missesBefore) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        // NoClassDefFoundError's and some loaders' messages say more than the name.
        int end = 0;
        while (end < name.length() && " :(;".indexOf(name.charAt(end)) < 0) end++;
        String internal = DecafNames.element(name.substring(0, end)).replace('.', '/');
        if (internal.isEmpty()) return;
        Declared there = declared(mods, internal);
        if (there == Declared.NO) return;
        sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        if (!mods.recordedMissingLoad(missesBefore, internal)) {
            Boundary.countInert(internal, "<load>", "()V");
        }
    }

    /**
     * Whether a swallowed class miss inside a library wrapper ({@code ClassUtils.convertClassNamesToClasses})
     * diverges from the reference launch: true whenever the class is not proven absent.
     */
    static boolean swallowedClassMiss(Class<?> caller, String name) {
        if (name == null) return false;
        if (!(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return true;
        String trimmed = name.trim();
        if (trimmed.isEmpty()) return false;
        String internal = DecafNames.element(trimmed).replace('.', '/');
        if (internal.isEmpty()) return false;
        if (declared(mods, internal) == Declared.NO && !launcher(internal)) return false;
        sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        return true;
    }

    /**
     * Single audited post-check for every name-to-class and descriptor-to-class route:
     * {@code Class.forName}, {@code ClassLoader#loadClass/find*}, {@code MethodType.fromMethodDescriptorString},
     * {@code ConstantDesc#resolveConstantDesc}, {@code Lookup#findClass}, and library class-lookup wrappers.
     * Refuses {@code decaf.*} names; returns {@code true} (caller counts) if a resolved class is absent
     * on the launch side or comes from Decaf's application class path on a non-mod loader where the
     * reference launch's application loader lacks it.
     */
    static boolean auditClassLookup(ClassLoader caller, ClassLoader requested, Object answer) {
        if (answer == null) return false;
        if (answer instanceof Class<?> found) {
            return auditSingleClass(caller, requested, found);
        }
        if (answer instanceof Class<?>[] array) {
            for (Class<?> each : array) {
                if (each != null && auditSingleClass(caller, requested, each)) return true;
            }
            return false;
        }
        if (answer instanceof java.lang.invoke.MethodType mt) {
            if (auditSingleClass(caller, requested, mt.returnType())) return true;
            for (Class<?> p : mt.parameterArray()) {
                if (auditSingleClass(caller, requested, p)) return true;
            }
            return false;
        }
        if (answer instanceof Enum<?> e) {
            return auditSingleClass(caller, requested, e.getDeclaringClass());
        }
        return false;
    }

    private static boolean auditSingleClass(ClassLoader caller, ClassLoader requested, Class<?> found) {
        Class<?> element = DecafNames.element(found);
        if (element.isPrimitive()) return false;
        String binary = element.getName();
        if (DecafNames.isDecafName(binary)) {
            throw decaf.rt.Bridge.refuse("class lookup resolved Decaf internal class " + binary);
        }
        if (caller instanceof decaf.rt.ModClassLoader mods && mods.isAbsentOnSide(binary)) {
            sign(DIFFERS, "a lookup of " + binary.replace('.', '/') + ", absent on this side");
            return true;
        }
        return foreignAppClass(caller, requested, found);
    }

    /**
     * Whether a lookup through a non-mod loader ({@code requested}, not under {@code caller}'s
     * {@link decaf.rt.ModClassLoader}) resolved {@code answer} from Decaf's application class path
     * where the reference launch's application class loader does not hold it.
     */
    private static boolean foreignAppClass(ClassLoader caller, ClassLoader requested, Class<?> answer) {
        if (requested == null || answer == null
                || !(caller instanceof decaf.rt.ModClassLoader mods) || mods.fabricSources() == null
                || underModLoader(requested, mods)) {
            return false;
        }
        // Without a proven side, Decaf does not know whether the application loader is a server's
        // or a client's; a mod's own ClassLoader subclass is still checked, while direct lookups
        // through the parent loader are left to RealLoads.named.
        if (requested == Boundary.class.getClassLoader()
                && mods.referenceSide() == decaf.rt.ModClassLoader.ReferenceSide.UNKNOWN) {
            return false;
        }
        Class<?> element = DecafNames.element(answer);
        if (element.isPrimitive() || element.getClassLoader() != Boundary.class.getClassLoader()) {
            return false;
        }
        String internal = element.getName().replace('.', '/');
        if (ClassResources.onAppClassLoader(mods, internal + ".class")) return false;
        sign(DIFFERS, "a lookup of " + internal + " on a non-mod class loader");
        return true;
    }

    private static boolean underModLoader(ClassLoader loader, decaf.rt.ModClassLoader mods) {
        for (ClassLoader cur = loader; cur != null; cur = cur.getParent()) {
            if (cur == mods) return true;
        }
        return false;
    }

    /**
     * A resource lookup was answered by the host's model, not by {@link ClassResources}: a plugin
     * window's request without an exact answer. The mod may go another way than in the real
     * launch. The call is counted where it is answered.
     */
    static void unexact(String path) {
        sign(DIFFERS, "a lookup of the resource " + path + ", answered by the host");
    }

    /**
     * {@code mods} is not a Fabric launch's loader, so nothing here knows its class path. A null,
     * an empty or a listed answer, or a system loader's, is counted.
     */
    static void unknownClassPath(ClassLoader loader, String owner, String name, String desc, String path,
            Object answer, int size) {
        if (path == null || !(loader instanceof decaf.rt.ModClassLoader)) return;
        if (answer != null && size != 0 && !name.equals("getResources")
                && !name.startsWith("getSystemResource")) {
            return;
        }
        sign(DIFFERS, "a lookup of the resource " + path + ", on a class path that is not known");
        Boundary.countInert(owner, name, desc);
    }

    /** {@link #named} for each class a method or field descriptor names. */
    static void described(Class<?> caller, String descriptor) {
        if (descriptor == null) return;
        for (int i = descriptor.indexOf('L'); i >= 0; i = descriptor.indexOf('L', i + 1)) {
            int end = descriptor.indexOf(';', i);
            if (end < 0) return;
            named(caller, descriptor.substring(i + 1, end));
            i = end;
        }
    }

    /** A call names classes that cannot be read without running mod code. */
    static void unread() {
        sign(DIFFERS, "a lookup of classes whose names are not known");
    }

    /** A selected Mixin targets a library class, which Decaf cannot weave. */
    public static void library(String name) {
        sign(DIFFERS, "Mixins of the library class " + name.replace('.', '/'));
    }

    /**
     * Whether {@code Class#name} reads more of the mod loader's class than Decaf's has right. Its
     * names and modifiers are Knot's, it is defined by the launcher's loader as Knot's is, and a
     * type test against a JDK class answers as there. Its superclass, interface, members,
     * annotations, package and jar are not Knot's, nor are those of Decaf's classes above it. A mod
     * that finds Knot's fields can put its own transformer in front of every later load.
     *
     * <p>Asked where {@link Policy} does not pass the member. What it passes
     * ({@link Policy#serviceClassExact} less {@link Policy#pluginGameClassShape}) is exact here.
     */
    static boolean loaderShape(String name, Class<?> target) {
        return loaderClass(target) && !name.equals("getClassLoader") && !name.equals("newInstance");
    }

    /** Whether {@code type} is Decaf's mod class loader or one of its Decaf superclasses. */
    static boolean isLoaderClass(Class<?> type) {
        return type != null && loaderClass(type);
    }

    private static boolean loaderClass(Class<?> type) {
        return ClassLoader.class.isAssignableFrom(type) && type.getClassLoader() == RealLoads.class.getClassLoader();
    }

    static void loaderRead(String name) {
        sign(DIFFERS, "Class#" + name + " on the mod loader");
        if (name.equals("getDeclaredField") || name.equals("getDeclaredFields") || name.equals("getField")
                || name.equals("getFields")) {
            sign(REACHED, "Class#" + name + " on the mod loader");
        }
    }

    /**
     * Whether a {@link Policy#loaderState} member answers from what Decaf's loader or its parent
     * defined. A mod's own loader keeps its own, except where the JDK asks its parents too.
     */
    static boolean loaderState(String name, Object receiver) {
        if (receiver instanceof Module module) return !module.isNamed() && !ownLoader(module.getClassLoader());
        return name.equals("getPackage") || name.equals("getPackages") || !ownLoader(receiver);
    }

    private static boolean ownLoader(Object loader) {
        return loader != null && loader.getClass().getClassLoader() instanceof decaf.rt.ModClassLoader;
    }

    static void loaderStateRead(String owner, String name) {
        sign(DIFFERS, owner + "#" + name + ", which the real loader answers otherwise");
    }

    /**
     * Whether {@code value} hands a library's reflection the mod loader or its class: itself, in
     * an array, inside a {@code Type}, or inside a {@code MethodType}. Fails closed on depth.
     */
    static boolean handsLoader(Object value) {
        return value != null && isLoader(value, 0);
    }

    /**
     * Fail-closed check at {@code decaf.rt.Lambdas.metafactory}: every rewritten
     * {@code LambdaMetafactory}/{@code altMetafactory} site passes through it. If an unwrapped
     * target naming a watched non-mod member ever arrives without a forwarder, count it here.
     */
    public static void checkUnwrappedLambda(java.lang.invoke.MethodHandleInfo info) {
        if (info == null) return;
        try {
            Class<?> declaring = info.getDeclaringClass();
            if (declaring.isArray()) return;
            boolean polymorphicMod = modDefined(declaring)
                    && (declaring.isInterface() || java.lang.reflect.Modifier.isAbstract(info.getModifiers()));
            if (modDefined(declaring) && !polymorphicMod) return;
            String owner = declaring.getName().replace('.', '/');
            if (owner.startsWith("decaf/")) return;
            String member = info.getName();
            String desc = info.getMethodType().toMethodDescriptorString();
            int kind = info.getReferenceKind();
            boolean isStatic = kind == java.lang.invoke.MethodHandleInfo.REF_invokeStatic
                    || kind == java.lang.invoke.MethodHandleInfo.REF_newInvokeSpecial;
            if (LoaderWatch.operands(owner, member, desc, isStatic) != null) {
                handed(owner + "#" + member + desc);
            }
        } catch (LinkageError | RuntimeException unread) {
            handed("java/lang/invoke/LambdaMetafactory#metafactory()V");
        }
    }

    static void loaderHanded(String owner, String name) {
        sign(DIFFERS, owner + "#" + name + " on the mod loader");
        // What is handed the loader can read its fields.
        sign(REACHED, owner + "#" + name + " on the mod loader");
    }

    /**
     * Code that Rewrite puts before a mod's call into code that is not a mod's ({@link LoaderWatch}):
     * {@code value} is an operand of {@code call}, written {@code owner#name} and descriptor.
     */
    public static void seen(Object value, String call) {
        if (value != null && (isLoader(value, 0) || modStructuralHoldsLoader(value))) handed(call);
    }

    /** {@link #seen} before a counted or refused call: the count records it, and the real call runs. */
    public static void seenCounted(Object value, String call) {
        if (value != null && (isLoader(value, 0) || modStructuralHoldsLoader(value))) reached(call);
    }

    /** {@link #seenCounted} for code that reads the fields of what it is given. */
    public static void seenCountedInside(Object value, String call) {
        if (value != null && holdsLoader(value, new java.util.IdentityHashMap<>(),
                new java.util.IdentityHashMap<>(), 0)) {
            reached(call);
        }
    }

    private static void reached(String call) {
        sign(REACHED, call.substring(0, call.indexOf('(')) + " on the mod loader");
    }

    /**
     * {@link #seen} for a parameter of a virtual or interface call. Where the call runs a mod's own
     * code on {@code receiver}, the value stays with the mod, whose code is looked at itself.
     * Where the runtime receiver inherits a {@code readsFields} class (e.g. a mod interface on a
     * {@code TypeAdapter} subclass), also check {@link #holdsLoader}.
     */
    public static void seenBy(Object value, Object receiver, String call) {
        if (value == null) return;
        boolean direct = isLoader(value, 0);
        if (!direct) {
            if (receiver != null && mayReadFields(receiver.getClass())) {
                if (runsModCode(receiver, call)) return;
                if (holdsLoader(value, new java.util.IdentityHashMap<>(),
                        new java.util.IdentityHashMap<>(), 0)) {
                    handed(call);
                }
                return;
            }
            if (modStructuralHoldsLoader(value) && !runsModCode(receiver, call)
                    && !runsExactMember(receiver, call) && !exactReceiverCall(receiver, call)) {
                handed(call);
            }
            return;
        }
        if (!runsModCode(receiver, call)
                && !runsExactMember(receiver, call) && !exactReceiverCall(receiver, call)) {
            handed(call);
        }
    }

    /** Cached O(1) check whether a runtime class hierarchy includes any {@code LoaderWatch.readsFields} type. */
    private static final ClassValue<Boolean> MAY_READ_FIELDS = new ClassValue<>() {
        @Override
        protected Boolean computeValue(Class<?> type) {
            return hierarchyReadsFields(type, new java.util.IdentityHashMap<>());
        }
    };

    private static boolean mayReadFields(Class<?> type) {
        try {
            return type != null && MAY_READ_FIELDS.get(type);
        } catch (LinkageError | RuntimeException unread) {
            return true;
        }
    }

    private static boolean hierarchyReadsFields(Class<?> type, java.util.IdentityHashMap<Class<?>, Boolean> seen) {
        if (type == null || type == Object.class || seen.put(type, Boolean.TRUE) != null) return false;
        String internal = type.getName().replace('.', '/');
        if (LoaderWatch.readsFields(internal)) return true;
        if (hierarchyReadsFields(type.getSuperclass(), seen)) return true;
        for (Class<?> iface : type.getInterfaces()) {
            if (hierarchyReadsFields(iface, seen)) return true;
        }
        return false;
    }

    /** Compact helpers emitted by {@link LoaderWatch#check} to keep rewritten methods small. */
    public static void seenBySelf(Object receiver, String call) { seenBy(receiver, receiver, call); }
    public static void seenInsideBySelf(Object receiver, String call) { seenInsideBy(receiver, receiver, call); }
    public static void seen0By(Object receiver, Object ignored, String call) { seenBy(receiver, receiver, call); }
    public static void seen0InsideBy(Object receiver, Object ignored, String call) { seenInsideBy(receiver, receiver, call); }
    public static void seen0Counted(Object receiver, Object ignored, String call) { seenCounted(receiver, call); }
    public static void seen0CountedInside(Object receiver, Object ignored, String call) { seenCountedInside(receiver, call); }
    public static void seen1By(Object receiver, Object arg, String call) { seenBy(arg, receiver, call); }
    public static void seen1InsideBy(Object receiver, Object arg, String call) { seenInsideBy(arg, receiver, call); }
    public static void seen1Counted(Object receiver, Object arg, String call) { seenCounted(arg, call); }
    public static void seen1CountedInside(Object receiver, Object arg, String call) { seenCountedInside(arg, call); }
    public static void seen1BothBy(Object receiver, Object arg, String call) {
        seenBy(receiver, receiver, call);
        seenBy(arg, receiver, call);
    }
    public static void seen1BothInsideBy(Object receiver, Object arg, String call) {
        seenInsideBy(receiver, receiver, call);
        seenInsideBy(arg, receiver, call);
    }
    public static void seen1BothCounted(Object receiver, Object arg, String call) {
        seenCounted(receiver, call);
        seenCounted(arg, call);
    }
    public static void seen1BothCountedInside(Object receiver, Object arg, String call) {
        seenCountedInside(receiver, call);
        seenCountedInside(arg, call);
    }
    public static void seen2Static(Object a0, Object a1, String call) { seen(a0, call); seen(a1, call); }
    public static void seen2StaticInside(Object a0, Object a1, String call) { seenInside(a0, call); seenInside(a1, call); }
    public static void seenCounted2Static(Object a0, Object a1, String call) { seenCounted(a0, call); seenCounted(a1, call); }
    public static void seenCounted2StaticInside(Object a0, Object a1, String call) { seenCountedInside(a0, call); seenCountedInside(a1, call); }
    public static void seen3Static(Object a0, Object a1, Object a2, String call) {
        seen(a0, call); seen(a1, call); seen(a2, call);
    }
    public static void seen3StaticInside(Object a0, Object a1, Object a2, String call) {
        seenInside(a0, call); seenInside(a1, call); seenInside(a2, call);
    }
    public static void seenCounted3Static(Object a0, Object a1, Object a2, String call) {
        seenCounted(a0, call); seenCounted(a1, call); seenCounted(a2, call);
    }
    public static void seenCounted3StaticInside(Object a0, Object a1, Object a2, String call) {
        seenCountedInside(a0, call); seenCountedInside(a1, call); seenCountedInside(a2, call);
    }
    public static void seen4Static(Object a0, Object a1, Object a2, Object a3, String call) {
        seen(a0, call); seen(a1, call); seen(a2, call); seen(a3, call);
    }
    public static void seen4StaticInside(Object a0, Object a1, Object a2, Object a3, String call) {
        seenInside(a0, call); seenInside(a1, call); seenInside(a2, call); seenInside(a3, call);
    }
    public static void seenCounted4Static(Object a0, Object a1, Object a2, Object a3, String call) {
        seenCounted(a0, call); seenCounted(a1, call); seenCounted(a2, call); seenCounted(a3, call);
    }
    public static void seenCounted4StaticInside(Object a0, Object a1, Object a2, Object a3, String call) {
        seenCountedInside(a0, call); seenCountedInside(a1, call); seenCountedInside(a2, call); seenCountedInside(a3, call);
    }
    public static void seen2By(Object receiver, Object a0, Object a1, String call) {
        seenBy(a0, receiver, call);
        seenBy(a1, receiver, call);
    }
    public static void seen2InsideBy(Object receiver, Object a0, Object a1, String call) {
        seenInsideBy(a0, receiver, call);
        seenInsideBy(a1, receiver, call);
    }
    public static void seen2Counted(Object receiver, Object a0, Object a1, String call) {
        seenCounted(a0, call);
        seenCounted(a1, call);
    }
    public static void seen2CountedInside(Object receiver, Object a0, Object a1, String call) {
        seenCountedInside(a0, call);
        seenCountedInside(a1, call);
    }
    public static void seen3By(Object receiver, Object a0, Object a1, Object a2, String call) {
        seenBy(a0, receiver, call); seenBy(a1, receiver, call); seenBy(a2, receiver, call);
    }
    public static void seen3InsideBy(Object receiver, Object a0, Object a1, Object a2, String call) {
        seenInsideBy(a0, receiver, call); seenInsideBy(a1, receiver, call); seenInsideBy(a2, receiver, call);
    }
    public static void seen4By(Object receiver, Object a0, Object a1, Object a2, Object a3, String call) {
        seenBy(a0, receiver, call); seenBy(a1, receiver, call); seenBy(a2, receiver, call); seenBy(a3, receiver, call);
    }
    public static void seen4InsideBy(Object receiver, Object a0, Object a1, Object a2, Object a3, String call) {
        seenInsideBy(a0, receiver, call); seenInsideBy(a1, receiver, call); seenInsideBy(a2, receiver, call); seenInsideBy(a3, receiver, call);
    }

    /** The boundary's handles for exact members: adapted, so they cannot be read back as one. */
    private static final java.util.Map<java.lang.invoke.MethodHandle, Boolean> EXACT_HANDLES =
            java.util.Collections.synchronizedMap(new java.util.WeakHashMap<>());

    /** The boundary made {@code handle} for {@code owner#name}: the same call through its guard. */
    static void boundaryHandle(java.lang.invoke.MethodHandle handle, String owner, String name) {
        if (exactThroughHandle(owner, name)) EXACT_HANDLES.put(handle, Boolean.TRUE);
    }

    /** Whether a handle of this member hands the loader out no more than the direct call does. */
    private static boolean exactThroughHandle(String owner, String name) {
        String normalized = (owner.equals("java/security/SecureClassLoader")
                || owner.equals(Policy.KNOT_SUPERCLASS)) ? "java/lang/ClassLoader" : owner;
        // The boundary answers a loader's state where it sees the call, which it does not here.
        return LoaderWatch.exact(owner, name)
                && !(normalized.equals("java/lang/ClassLoader") && Policy.loaderState(normalized, name));
    }

    /** Whether {@code receiver} is an exact JDK/pinned stream or logger class for {@code call}. */
    private static boolean exactReceiverCall(Object receiver, String call) {
        if (receiver == null) return false;
        int hash = call.indexOf('#'), paren = call.indexOf('(', hash);
        if (hash < 0 || paren < 0) return false;
        return exactReceiverCall(receiver, call.substring(0, hash), call.substring(hash + 1, paren));
    }

    private static boolean exactReceiverCall(Object receiver, String owner, String name) {
        if (receiver == null) return false;
        // Class and ModClassLoader inherit Object#equals (pure reference identity `==`): calling
        // `Class.equals(other)` or `L.equals(other)` never dispatches to `other` or inspects it.
        if (name.equals("equals") && (receiver instanceof Class<?> || receiver instanceof decaf.rt.ModClassLoader)) {
            return true;
        }
        if (!LoaderWatch.exactReceiverMember(owner, name)) return false;
        Class<?> cls = receiver.getClass();
        return switch (owner) {
            case "java/io/PrintStream" -> cls == java.io.PrintStream.class || Boundary.isConsoleStream(receiver);
            case "java/io/PrintWriter" -> cls == java.io.PrintWriter.class;
            case "org/slf4j/Logger", "org/apache/logging/log4j/Logger" ->
                    cls.getClassLoader() == RealLoads.class.getClassLoader() && switch (cls.getName()) {
                        case "org.apache.logging.slf4j.Log4jLogger",
                                "org.slf4j.helpers.NOPLogger",
                                "org.apache.logging.log4j.core.Logger",
                                "org.apache.logging.log4j.simple.SimpleLogger",
                                "org.apache.logging.log4j.status.StatusLogger" -> true;
                        default -> false;
                    };
            default -> false;
        };
    }

    /**
     * Whether {@code call} invokes a method handle that runs exactly one member, one that is not
     * counted when it is called as written. Any other bound or adapted handle cannot be read and is
     * not one.
     */
    private static boolean runsExactMember(Object receiver, String call) {
        if (!(receiver instanceof java.lang.invoke.MethodHandle handle)
                || !call.startsWith("java/lang/invoke/MethodHandle#invoke")) {
            return false;
        }
        if (EXACT_HANDLES.containsKey(handle)) return true;
        try {
            var member = java.lang.invoke.MethodHandles.publicLookup().revealDirect(handle);
            return exactThroughHandle(member.getDeclaringClass().getName().replace('.', '/'), member.getName());
        } catch (LinkageError | RuntimeException unread) {
            return false;
        }
    }

    private static final java.lang.invoke.MethodHandle WATCH_HANDLE_ARGS = watchHandleArgsMethod();

    private static java.lang.invoke.MethodHandle watchHandleArgsMethod() {
        try {
            return java.lang.invoke.MethodHandles.lookup().findStatic(RealLoads.class, "watchHandleInvocation",
                    java.lang.invoke.MethodType.methodType(void.class, String.class, boolean.class, boolean.class,
                            Object.class, Object[].class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /**
     * Wraps a {@link java.lang.invoke.MethodHandle} obtained from {@code MethodHandles.Lookup} so
     * every invocation (including via {@code invokeExact}, {@code invoke}, {@code bindTo},
     * {@code insertArguments}, {@code invokeWithArguments}, or library callbacks) checks operands
     * against {@link #isLoader} or {@link #holdsLoader} at the point where the target is known.
     */
    static java.lang.invoke.MethodHandle wrapLookupHandle(java.lang.invoke.MethodHandles.Lookup caller,
            String lookupOp, Object[] lookupArgs, java.lang.invoke.MethodHandle handle) {
        if (handle == null) return null;
        boolean isBind = lookupOp.equals("bind");
        boolean isStaticOp = lookupOp.equals("findStatic") || lookupOp.equals("findConstructor")
                || lookupOp.equals("unreflectConstructor");
        boolean isMethodOp = isBind || isStaticOp || lookupOp.equals("findVirtual")
                || lookupOp.equals("findSpecial") || lookupOp.equals("unreflect")
                || lookupOp.equals("unreflectSpecial");
        if (!isMethodOp) return handle;
        Class<?> declaring = null;
        String member = null;
        String desc = null;
        boolean isStatic = isStaticOp;
        boolean dispatched = !isStaticOp && !lookupOp.equals("findSpecial") && !lookupOp.equals("unreflectSpecial");
        boolean isAbstract = false;
        Object boundReceiver = isBind ? lookupArgs[1] : null;
        if (isBind) {
            declaring = lookupArgs[1].getClass();
            member = (String) lookupArgs[2];
            desc = ((java.lang.invoke.MethodType) lookupArgs[3]).toMethodDescriptorString();
            try {
                var m = declaring.getMethod(member, ((java.lang.invoke.MethodType) lookupArgs[3]).parameterArray());
                declaring = m.getDeclaringClass();
            } catch (ReflectiveOperationException | LinkageError ignored) {}
        } else if (lookupArgs[1] instanceof java.lang.reflect.Method m) {
            declaring = m.getDeclaringClass();
            member = m.getName();
            desc = Boundary.descriptor(m);
            isStatic = java.lang.reflect.Modifier.isStatic(m.getModifiers());
            dispatched = !isStatic && !lookupOp.equals("unreflectSpecial");
            isAbstract = java.lang.reflect.Modifier.isAbstract(m.getModifiers());
        } else if (lookupArgs[1] instanceof java.lang.reflect.Constructor<?> c) {
            declaring = c.getDeclaringClass();
            member = "<init>";
            desc = Boundary.descriptor(c);
            isStatic = true;
            dispatched = false;
        } else if (lookupArgs[1] instanceof Class<?> target) {
            declaring = target;
            member = lookupOp.equals("findConstructor") ? "<init>"
                    : lookupArgs.length > 2 && lookupArgs[2] instanceof String s ? s : "";
            for (Object a : lookupArgs) {
                if (a instanceof java.lang.invoke.MethodType mt) desc = mt.toMethodDescriptorString();
            }
            try {
                var info = caller.revealDirect(handle);
                declaring = info.getDeclaringClass();
                member = info.getName();
                desc = info.getMethodType().toMethodDescriptorString();
                int kind = info.getReferenceKind();
                isStatic = kind == java.lang.invoke.MethodHandleInfo.REF_invokeStatic
                        || kind == java.lang.invoke.MethodHandleInfo.REF_newInvokeSpecial;
                dispatched = kind == java.lang.invoke.MethodHandleInfo.REF_invokeVirtual
                        || kind == java.lang.invoke.MethodHandleInfo.REF_invokeInterface;
                isAbstract = java.lang.reflect.Modifier.isAbstract(info.getModifiers());
            } catch (IllegalArgumentException | SecurityException ignored) {}
        }
        if (declaring == null || member == null || desc == null || declaring.isArray()) return handle;
        String owner = declaring.getName().replace('.', '/');
        if (owner.startsWith("decaf/") || exactThroughHandle(owner, member)) return handle;
        boolean polymorphicMod = modDefined(declaring)
                && (declaring.isInterface() || isAbstract || java.lang.reflect.Proxy.isProxyClass(declaring));
        if (modDefined(declaring) && !polymorphicMod) {
            // Check whether a concrete mod class inherits a non-mod interface default method
            // (HotSpot revealDirect(findVirtual) reports the subclass for default methods).
            try {
                var specLookup = java.lang.invoke.MethodHandles.privateLookupIn(
                        declaring, java.lang.invoke.MethodHandles.lookup());
                var mtCheck = java.lang.invoke.MethodType.fromMethodDescriptorString(desc, declaring.getClassLoader());
                Class<?> actual = specLookup.revealDirect(
                        specLookup.findSpecial(declaring, member, mtCheck, declaring)).getDeclaringClass();
                if (modDefined(actual)) return handle;
                declaring = actual;
                owner = declaring.getName().replace('.', '/');
                if (owner.startsWith("decaf/") || exactThroughHandle(owner, member)) return handle;
            } catch (ReflectiveOperationException | LinkageError | RuntimeException ignored) {
                return handle;
            }
        }
        boolean reflectiveInvoke = (owner.equals("java/lang/reflect/Method") && member.equals("invoke"))
                || (owner.equals("java/lang/reflect/Constructor") && member.equals("newInstance"));
        boolean reads = reflectiveInvoke || LoaderWatch.readsFields(owner) || (dispatched && mayReadFields(declaring));
        if (!reads && LoaderWatch.operands(owner, member, desc, isStatic) == null) return handle;
        // Never wrap a handle whose parameters are all primitives (no object can carry a loader).
        var mt = handle.type();
        boolean hasRef = false;
        for (int i = 0; i < mt.parameterCount(); i++) {
            if (!mt.parameterType(i).isPrimitive()) {
                hasRef = true;
                break;
            }
        }
        if (!hasRef) return handle;
        String key = owner + "#" + member + desc;
        try {
            var collector = java.lang.invoke.MethodHandles.insertArguments(
                            WATCH_HANDLE_ARGS, 0, key, dispatched, reads, boundReceiver)
                    .asCollector(Object[].class, mt.parameterCount())
                    .asType(mt.changeReturnType(void.class));
            var wrapped = java.lang.invoke.MethodHandles.foldArguments(handle, collector);
            return handle.isVarargsCollector() ? wrapped.withVarargs(true) : wrapped;
        } catch (RuntimeException | LinkageError failed) {
            return handle;
        }
    }

    private static void watchHandleInvocation(String key, boolean dispatched, boolean reads,
            Object boundReceiver, Object[] args) {
        try {
            Object receiver = boundReceiver != null ? boundReceiver
                    : (dispatched && args.length > 0 ? args[0] : null);
            if (dispatched && receiver != null && runsModCode(receiver, key)) return;
            if (dispatched && receiver != null && !reads && !mayReadFields(receiver.getClass())
                    && exactReceiverCall(receiver, key)) {
                return;
            }
            boolean checkFields = reads || (dispatched && receiver != null && mayReadFields(receiver.getClass()));
            int start = (dispatched && boundReceiver == null) ? 1 : 0;
            if (dispatched && boundReceiver == null && args.length > 0 && args[0] != null) {
                if (isLoader(args[0], 0)) {
                    handed(key);
                    return;
                }
            }
            for (int i = start; i < args.length; i++) {
                Object arg = args[i];
                if (arg == null) continue;
                boolean hit = checkFields
                        ? holdsLoader(arg, new java.util.IdentityHashMap<>(),
                                new java.util.IdentityHashMap<>(), 0)
                        : isLoader(arg, 0);
                if (hit) {
                    handed(key);
                    return;
                }
            }
        } catch (LinkageError | RuntimeException unread) {
            handed(key);
        }
    }

    /**
     * Guard folded before {@code ObjectMethods.bootstrap("equals")} on mod records (B-KS5):
     * counts whenever comparing two non-identical, non-null component values {@code a} and {@code b}
     * runs non-mod, non-exact {@code a.equals(b)} with {@code b} being or holding the mod loader.
     * Never throws into mod code.
     */
    public static void checkRecordEquals(Class<?> recordClass, java.lang.invoke.MethodHandle[] getters,
            String call, Object self, Object other) {
        if (self == null || other == null || self == other || other.getClass() != recordClass) return;
        for (var getter : getters) {
            try {
                Object a = getter.invokeExact(self);
                Object b = getter.invokeExact(other);
                if (a == null || b == null || a == b) continue;
                if (a instanceof Class<?> || a instanceof decaf.rt.ModClassLoader) continue;
                if (runsModCode(a, "java/lang/Object#equals(Ljava/lang/Object;)Z")) continue;
                if (isLoader(a, 0) || isLoader(b, 0)) {
                    handed(call);
                    return;
                }
                if (!pureLeaf(a.getClass())
                        && (holdsLoader(a, new java.util.IdentityHashMap<>(),
                                new java.util.IdentityHashMap<>(), 0)
                            || holdsLoader(b, new java.util.IdentityHashMap<>(),
                                new java.util.IdentityHashMap<>(), 0))) {
                    handed(call);
                    return;
                }
            } catch (Throwable unread) {
                if (unread instanceof decaf.rt.Refused r) throw r;
                handed(call);
                return;
            }
        }
    }

    /** {@link #seenBy} for code that reads the fields of what it is given. */
    public static void seenInsideBy(Object value, Object receiver, String call) {
        if (value != null && !runsModCode(receiver, call)
                && holdsLoader(value, new java.util.IdentityHashMap<>(),
                        new java.util.IdentityHashMap<>(), 0)) {
            handed(call);
        }
    }

    /**
     * Whether the method {@code call} names runs, on {@code receiver}, a body that a mod's class
     * declares, a lambda's among them: its body is the mod's, or a forwarder that looks.
     */
    private static boolean runsModCode(Object receiver, String call) {
        if (receiver == null) return false;
        Class<?> type = receiver.getClass();
        if (!modDefined(type) || java.lang.reflect.Proxy.isProxyClass(type)) return false;
        // A serializable lambda keeps the member as written; another hidden class may only hold a handle.
        if (type.isHidden() && (receiver instanceof java.io.Serializable || !type.getName().contains("$$Lambda"))) {
            return false;
        }
        int name = call.indexOf('#'), at = call.indexOf('(', name);
        try {
            // A method handle's lookup reads this one member. `getDeclaredMethods` would load the
            // types of every other one, which the call never does.
            var lookup = java.lang.invoke.MethodHandles.privateLookupIn(type, java.lang.invoke.MethodHandles.lookup());
            var mt = java.lang.invoke.MethodType.fromMethodDescriptorString(call.substring(at), type.getClassLoader());
            String methodName = call.substring(name + 1, at);
            var handle = lookup.findVirtual(type, methodName, mt);
            Class<?> decl = lookup.revealDirect(handle).getDeclaringClass();
            if (!modDefined(decl)) return false;
            // HotSpot's revealDirect(findVirtual) reports the receiver class for inherited
            // interface default methods (e.g. Map#getOrDefault). findSpecial resolves the actual
            // declaring class or interface without loading unrelated method signatures.
            var specLookup = decl == type ? lookup
                    : java.lang.invoke.MethodHandles.privateLookupIn(decl, java.lang.invoke.MethodHandles.lookup());
            Class<?> actual = specLookup.revealDirect(
                    specLookup.findSpecial(decl, methodName, mt, decl)).getDeclaringClass();
            return modDefined(actual);
        } catch (ReflectiveOperationException | LinkageError | RuntimeException unread) {
            return false;
        }
    }

    private static boolean modDefined(Class<?> type) {
        return type.getClassLoader() instanceof decaf.rt.ModClassLoader;
    }

    /**
     * Whether {@code value} is a mod-defined structural container ({@code Iterable}, {@code Map},
     * {@code Map.Entry}, {@code Iterator}, {@code Spliterator}) whose object graph holds the mod
     * loader. Passing such a mod container to non-mod code (e.g. {@code List#equals},
     * {@code Objects.equals}, {@code Map#putAll}) lets non-mod code pull the loader back out via
     * structural iteration without passing the loader as a direct argument.
     */
    private static boolean modStructuralHoldsLoader(Object value) {
        if (value == null || !modDefined(value.getClass())) return false;
        if (!(value instanceof Iterable<?> || value instanceof java.util.Map<?, ?>
                || value instanceof java.util.Map.Entry<?, ?> || value instanceof java.util.Iterator<?>
                || value instanceof java.util.Spliterator<?>)) {
            return false;
        }
        return holdsLoader(value, new java.util.IdentityHashMap<>(), new java.util.IdentityHashMap<>(), 0, true);
    }

    /**
     * {@link #seen} for {@code method.invoke(target, arguments)}. A member of {@code Class} is the
     * boundary's to answer, and an exact member is as exact through reflection.
     */
    public static void invoked(java.lang.reflect.Method method, Object target, Object[] arguments) {
        if (method == null) return;
        try {
            Class<?> declaring = method.getDeclaringClass();
            String owner = declaring.getName().replace('.', '/');
            if (declaring == Class.class || LoaderWatch.exact(owner, method.getName())
                    || exactReceiverCall(target, owner, method.getName())) {
                return;
            }
            // A mod's own concrete class or runtime mod override, whose code is looked at itself.
            if (modDefined(declaring) && !declaring.isInterface()
                    && !java.lang.reflect.Modifier.isAbstract(method.getModifiers())
                    && !java.lang.reflect.Proxy.isProxyClass(declaring)) return;
            String key = owner + "#" + method.getName() + Boundary.descriptor(method);
            if (target != null && !java.lang.reflect.Modifier.isStatic(method.getModifiers())
                    && runsModCode(target, key)) {
                return;
            }
            boolean reflectiveInvoke = (declaring == java.lang.reflect.Method.class && method.getName().equals("invoke"))
                    || (declaring == java.lang.reflect.Constructor.class && method.getName().equals("newInstance"));
            boolean reads = reflectiveInvoke || LoaderWatch.readsFields(owner)
                    || (target != null && mayReadFields(target.getClass()));
            boolean handed = reads
                    ? holdsLoader(new Object[] {target, arguments}, new java.util.IdentityHashMap<>(),
                            new java.util.IdentityHashMap<>(), 0)
                    : target != null && isLoader(target, 0) || arguments != null && isLoader(arguments, 0);
            if (handed) handed(owner + "#" + method.getName() + Boundary.descriptor(method));
        } catch (LinkageError | RuntimeException unread) {
            handed("java/lang/reflect/Method#invoke(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;");
        }
    }

    /** {@link #seen} for {@code constructor.newInstance(arguments)}. */
    public static void constructed(java.lang.reflect.Constructor<?> ctor, Object[] arguments) {
        if (ctor == null || arguments == null) return;
        try {
            Class<?> declaring = ctor.getDeclaringClass();
            String owner = declaring.getName().replace('.', '/');
            if (LoaderWatch.exact(owner, "<init>")) return;
            if (modDefined(declaring) && !java.lang.reflect.Proxy.isProxyClass(declaring)) return;
            boolean reads = LoaderWatch.readsFields(owner) || mayReadFields(declaring);
            boolean handed = reads
                    ? holdsLoader(arguments, new java.util.IdentityHashMap<>(),
                            new java.util.IdentityHashMap<>(), 0)
                    : isLoader(arguments, 0);
            if (handed) handed(owner + "#<init>" + Boundary.descriptor(ctor));
        } catch (LinkageError | RuntimeException unread) {
            handed("java/lang/reflect/Constructor#newInstance([Ljava/lang/Object;)Ljava/lang/Object;");
        }
    }

    /** {@link #seen} for code that reads the fields of what it is given. */
    public static void seenInside(Object value, String call) {
        if (value != null && holdsLoader(value, new java.util.IdentityHashMap<>(),
                new java.util.IdentityHashMap<>(), 0)) {
            handed(call);
        }
    }

    private static final int ARRAY_DEPTH = 8, TYPE_DEPTH = 8;

    /**
     * Whether {@code value} directly is or names the mod loader: a {@code Class<?>}, a
     * {@code ModClassLoader}, a {@code MethodType}, or a {@code java.lang.reflect.Type}.
     * Fails closed on mod/unknown {@code Type} implementations and on recursion depth.
     */
    private static boolean isDirectLoader(Object value, int depth) {
        if (value instanceof Class<?> type) {
            while (type.isArray()) type = type.getComponentType();
            return loaderClass(type);
        }
        if (value instanceof decaf.rt.ModClassLoader) return true;
        if (value instanceof java.lang.invoke.MethodType mt) {
            try {
                if (isDirectLoader(mt.returnType(), depth)) return true;
                for (Class<?> p : mt.parameterArray()) {
                    if (isDirectLoader(p, depth)) return true;
                }
                return false;
            } catch (LinkageError | RuntimeException unread) {
                return true;
            }
        }
        if (value instanceof java.lang.reflect.Type) {
            if (depth >= TYPE_DEPTH) return true;
            Class<?> cls = value.getClass();
            if (!knownPureType(cls)) return true;
            try {
                if (value instanceof java.lang.reflect.ParameterizedType pt) {
                    if (typeHoldsLoader(pt.getRawType(), depth + 1)
                            || typeHoldsLoader(pt.getOwnerType(), depth + 1)) return true;
                    for (var arg : pt.getActualTypeArguments()) {
                        if (typeHoldsLoader(arg, depth + 1)) return true;
                    }
                    return false;
                }
                if (value instanceof java.lang.reflect.GenericArrayType gat) {
                    return typeHoldsLoader(gat.getGenericComponentType(), depth + 1);
                }
                if (value instanceof java.lang.reflect.WildcardType wt) {
                    for (var b : wt.getUpperBounds()) if (typeHoldsLoader(b, depth + 1)) return true;
                    for (var b : wt.getLowerBounds()) if (typeHoldsLoader(b, depth + 1)) return true;
                    return false;
                }
                if (value instanceof java.lang.reflect.TypeVariable<?> tv) {
                    for (var b : tv.getBounds()) if (typeHoldsLoader(b, depth + 1)) return true;
                    var decl = tv.getGenericDeclaration();
                    return decl instanceof Class<?> c && isDirectLoader(c, depth + 1);
                }
                return true;
            } catch (LinkageError | RuntimeException unread) {
                // Never throw TypeNotPresentException or any reflective/linkage error from an
                // inserted helper into mod code: fail closed (count) instead (B-KS6).
                return true;
            }
        }
        return false;
    }

    private static boolean typeHoldsLoader(java.lang.reflect.Type type, int depth) {
        return type != null && isDirectLoader(type, depth);
    }

    /** Boot JDK or immutable Gson/Guava/commons-lang3 {@code Type} value classes (no mod code). */
    private static boolean knownPureType(Class<?> cls) {
        if (cls.getClassLoader() == null) return true;
        if (cls.getClassLoader() != RealLoads.class.getClassLoader()) return false;
        String name = cls.getName();
        return name.startsWith("com.google.gson.internal.GsonTypes$")
                || name.startsWith("com.google.gson.internal.$Gson$Types$")
                || name.startsWith("com.google.common.reflect.Types$")
                || name.startsWith("org.apache.commons.lang3.reflect.TypeUtils$");
    }

    /**
     * The loader or its class, itself, in a {@code Type}/{@code MethodType}, or in an array
     * (which {@code invoke} and varargs nest). Fails closed when an array exceeds {@link #ARRAY_DEPTH}.
     */
    private static boolean isLoader(Object value, int depth) {
        try {
            if (isDirectLoader(value, 0)) return true;
            if (value instanceof Object[] values) {
                if (values.length == 0) return false;
                Class<?> comp = values.getClass().getComponentType();
                if (!comp.isArray() && java.lang.reflect.Modifier.isFinal(comp.getModifiers())
                        && comp != Class.class && comp != java.lang.invoke.MethodType.class
                        && !ClassLoader.class.isAssignableFrom(comp)
                        && !java.lang.reflect.Type.class.isAssignableFrom(comp)) {
                    return false;
                }
                if (depth >= ARRAY_DEPTH) return true;
                for (Object each : values) if (each != null && isLoader(each, depth + 1)) return true;
            }
            return false;
        } catch (LinkageError | RuntimeException unread) {
            return true;
        }
    }

    private static final int WALK_DEPTH = 16, WALK_OBJECTS = 4096;

    /** Exact final JDK leaf value types (and plain {@code Object}) that cannot hold a loader. */
    private static boolean pureLeaf(Class<?> type) {
        return type == Object.class || type == String.class || type == Boolean.class
                || type == Character.class || type == Integer.class || type == Long.class
                || type == Double.class || type == Float.class || type == Short.class
                || type == Byte.class || type == Class.class || type == java.math.BigInteger.class
                || type == java.math.BigDecimal.class || type == java.util.UUID.class;
    }

    /** Known boot/platform JDK leaf types whose state is purely primitive/text/temporal/path. */
    private static boolean pureJdkLeaf(Class<?> type) {
        if (type.getClassLoader() != null && type.getClassLoader() != ClassLoader.getPlatformClassLoader()) {
            return false;
        }
        if (type.isEnum()) return true;
        String name = type.getName();
        return type == StringBuilder.class || type == StringBuffer.class
                || type == java.io.StringWriter.class || type == java.io.CharArrayWriter.class
                || type == java.util.Locale.class || type == java.util.Currency.class
                || type == java.util.regex.Pattern.class || type == java.net.URI.class
                || type == java.net.URL.class || type == java.io.File.class
                || type == java.util.BitSet.class || type == java.util.Date.class
                || type == java.util.OptionalInt.class || type == java.util.OptionalLong.class
                || type == java.util.OptionalDouble.class
                || type == java.util.concurrent.atomic.AtomicBoolean.class
                || type == java.util.concurrent.atomic.AtomicInteger.class
                || type == java.util.concurrent.atomic.AtomicLong.class
                || type == java.util.concurrent.atomic.LongAdder.class
                || type == java.util.concurrent.atomic.DoubleAdder.class
                || name.startsWith("java.time.")
                || name.startsWith("java.nio.charset.")
                || name.startsWith("sun.nio.fs.")
                || name.startsWith("java.nio.") && name.endsWith("Buffer");
    }

    /**
     * Whether the loader is reachable through the fields (instance and static), elements and values
     * of {@code value}. Fails closed whenever a walk stops early: depth or object limit,
     * inaccessible field, unknown JDK object type, mod {@code Type}, or reflective failure.
     */
    private static boolean holdsLoader(Object value, java.util.IdentityHashMap<Object, Boolean> seen,
            java.util.IdentityHashMap<Class<?>, Boolean> seenClasses, int depth) {
        return holdsLoader(value, seen, seenClasses, depth, false);
    }

    private static boolean holdsLoader(Object value, java.util.IdentityHashMap<Object, Boolean> seen,
            java.util.IdentityHashMap<Class<?>, Boolean> seenClasses, int depth, boolean modStructural) {
        if (value == null) return false;
        if (isDirectLoader(value, 0)) return true;
        Class<?> type = value.getClass();
        if (pureLeaf(type)) return false;
        if (seen.put(value, Boolean.TRUE) != null) return false;
        if (depth > WALK_DEPTH || seen.size() > WALK_OBJECTS) return true;
        if (value instanceof Object[] values) {
            for (Object each : values) if (holdsLoader(each, seen, seenClasses, depth + 1, modStructural)) return true;
            return false;
        }
        if (type.isArray()) return false;
        if (type.getClassLoader() == null || type.getClassLoader() == ClassLoader.getPlatformClassLoader()) {
            return jdkHolds(value, seen, seenClasses, depth);
        }
        // Gson containers & configuration objects: JsonNull / LazilyParsedNumber / FormattingStyle
        // and Gson enums hold no arbitrary objects; JsonPrimitive, JsonArray, JsonObject,
        // TypeToken, Excluder, GsonBuilder, and Gson walk every user-supplied value/factory/adapter
        // so B-KS2 is closed while ordinary Gson instances without loaders stay clean.
        if (type.getClassLoader() == RealLoads.class.getClassLoader()) {
            String tname = type.getName();
            if (tname.equals("com.google.gson.JsonNull")
                    || tname.equals("com.google.gson.internal.LazilyParsedNumber")
                    || tname.equals("com.google.gson.FormattingStyle")
                    || tname.equals("decaf.rt.sandbox.GameGson$Filter")) {
                return false;
            }
            if (tname.startsWith("com.google.gson.") && type.isEnum()) {
                return false;
            }
            if (tname.equals("com.google.gson.reflect.TypeToken")) {
                return walkNamedFields(type, value, new String[] {"type", "rawType"}, seen, seenClasses, depth);
            }
            if (tname.equals("com.google.gson.internal.Excluder")) {
                return walkNamedFields(type, value,
                        new String[] {"serializationStrategies", "deserializationStrategies"},
                        seen, seenClasses, depth);
            }
            if (tname.equals("com.google.gson.GsonBuilder")) {
                return walkNamedFields(type, value,
                        new String[] {"excluder", "longSerializationPolicy", "fieldNamingPolicy",
                                "instanceCreators", "factories", "hierarchyFactories",
                                "objectToNumberStrategy", "numberToNumberStrategy", "reflectionFilters"},
                        seen, seenClasses, depth);
            }
            if (tname.equals("com.google.gson.Gson")) {
                if (walkNamedFields(type, value,
                        new String[] {"builderFactories", "builderHierarchyFactories", "instanceCreators",
                                "excluder", "fieldNamingStrategy", "objectToNumberStrategy",
                                "numberToNumberStrategy", "reflectionFilters"},
                        seen, seenClasses, depth)) {
                    return true;
                }
                try {
                    var tlField = type.getDeclaredField("threadLocalAdapterResults");
                    if (!tlField.trySetAccessible()) return true;
                    if (tlField.get(value) instanceof ThreadLocal<?> tl
                            && holdsLoader(tl.get(), seen, seenClasses, depth + 1)) {
                        return true;
                    }
                    var factoriesField = type.getDeclaredField("factories");
                    if (!factoriesField.trySetAccessible()) return true;
                    if (factoriesField.get(value) instanceof Iterable<?> fs) {
                        for (Object f : fs) {
                            if (f == null) continue;
                            String fn = f.getClass().getName();
                            if (fn.startsWith("com.google.gson.internal.bind.")
                                    || fn.startsWith("com.google.gson.internal.sql.")
                                    || fn.startsWith("com.google.gson.Gson$")) continue;
                            if (holdsLoader(f, seen, seenClasses, depth + 1)) return true;
                        }
                    }
                    return false;
                } catch (ReflectiveOperationException | LinkageError | RuntimeException unread) {
                    return true;
                }
            }
            if (tname.equals("com.google.gson.JsonPrimitive")) {
                return walkNamedFields(type, value, new String[] {"value"}, seen, seenClasses, depth);
            }
            if (tname.equals("com.google.gson.JsonArray") && value instanceof Iterable<?> it) {
                try {
                    for (Object each : it) {
                        if (holdsLoader(each, seen, seenClasses, depth + 1)) return true;
                    }
                    return false;
                } catch (LinkageError | RuntimeException unread) {
                    return true;
                }
            }
            if (tname.equals("com.google.gson.JsonObject")) {
                try {
                    var entries = (java.util.Set<?>) type.getMethod("entrySet").invoke(value);
                    for (Object each : entries) {
                        if (each instanceof java.util.Map.Entry<?, ?> entry) {
                            if (holdsLoader(entry.getKey(), seen, seenClasses, depth + 1)
                                    || holdsLoader(entry.getValue(), seen, seenClasses, depth + 1)) {
                                return true;
                            }
                        } else {
                            return true;
                        }
                    }
                    return false;
                } catch (ReflectiveOperationException | LinkageError | RuntimeException unread) {
                    return true;
                }
            }
        }
        for (Class<?> at = type; at != null && at != Object.class; at = at.getSuperclass()) {
            if (at.getClassLoader() == null) {
                String jdkName = at.getName();
                if (jdkName.equals("java.lang.Record") || jdkName.equals("java.lang.Enum")
                        || jdkName.equals("java.util.AbstractCollection")
                        || jdkName.equals("java.util.AbstractList")
                        || jdkName.equals("java.util.AbstractSequentialList")
                        || jdkName.equals("java.util.AbstractSet")
                        || jdkName.equals("java.util.AbstractMap")) {
                    return false;
                }
                if (modStructural && (jdkName.equals("java.util.AbstractMap$SimpleEntry")
                        || jdkName.equals("java.util.AbstractMap$SimpleImmutableEntry"))) {
                    return false;
                }
                return jdkHolds(value, seen, seenClasses, depth);
            }
            boolean walkStatics = seenClasses.put(at, Boolean.TRUE) == null;
            try {
                for (java.lang.reflect.Field field : at.getDeclaredFields()) {
                    if (field.getType().isPrimitive()) continue;
                    boolean isStatic = java.lang.reflect.Modifier.isStatic(field.getModifiers());
                    if (isStatic && !walkStatics) continue;
                    if (!field.trySetAccessible()) return true;
                    Object fieldValue = field.get(isStatic ? null : value);
                    if (holdsLoader(fieldValue, seen, seenClasses, depth + 1, modStructural)) return true;
                }
            } catch (IllegalAccessException | LinkageError | RuntimeException unread) {
                return true;
            }
        }
        return false;
    }

    private static boolean walkNamedFields(Class<?> type, Object value, String[] fieldNames,
            java.util.IdentityHashMap<Object, Boolean> seen,
            java.util.IdentityHashMap<Class<?>, Boolean> seenClasses, int depth) {
        try {
            for (String fieldName : fieldNames) {
                var f = type.getDeclaredField(fieldName);
                if (!f.trySetAccessible()) return true;
                if (holdsLoader(f.get(value), seen, seenClasses, depth + 1)) return true;
            }
            return false;
        } catch (ReflectiveOperationException | LinkageError | RuntimeException unread) {
            return true;
        }
    }

    /**
     * What a JDK object hands on. Known leaf types return false; known containers are walked;
     * every unknown JDK object type or mod subclass of a JDK type fails closed (returns true).
     */
    private static boolean jdkHolds(Object value, java.util.IdentityHashMap<Object, Boolean> seen,
            java.util.IdentityHashMap<Class<?>, Boolean> seenClasses, int depth) {
        try {
            Class<?> type = value.getClass();
            if (pureJdkLeaf(type)) return false;
            // A mod's subclass of a JDK class may hold hidden state or override accessors.
            if (type.getClassLoader() != null) return true;
            if (value instanceof java.util.concurrent.atomic.AtomicReference<?> ref) {
                return holdsLoader(ref.get(), seen, seenClasses, depth + 1);
            }
            if (value instanceof java.util.concurrent.atomic.AtomicReferenceArray<?> arr) {
                for (int i = 0, len = arr.length(); i < len; i++) {
                    if (holdsLoader(arr.get(i), seen, seenClasses, depth + 1)) return true;
                }
                return false;
            }
            if (value instanceof java.util.concurrent.atomic.AtomicStampedReference<?> ref) {
                return holdsLoader(ref.getReference(), seen, seenClasses, depth + 1);
            }
            if (value instanceof java.util.concurrent.atomic.AtomicMarkableReference<?> ref) {
                return holdsLoader(ref.getReference(), seen, seenClasses, depth + 1);
            }
            if (value instanceof java.lang.ref.Reference<?> ref) {
                return holdsLoader(ref.get(), seen, seenClasses, depth + 1);
            }
            if (value instanceof java.util.Optional<?> optional) {
                return holdsLoader(optional.orElse(null), seen, seenClasses, depth + 1);
            }
            if (value instanceof java.util.Map.Entry<?, ?> entry) {
                return holdsLoader(entry.getKey(), seen, seenClasses, depth + 1)
                        || holdsLoader(entry.getValue(), seen, seenClasses, depth + 1);
            }
            if (value instanceof java.util.Map<?, ?> map) {
                for (var entry : map.entrySet()) {
                    if (holdsLoader(entry.getKey(), seen, seenClasses, depth + 1)
                            || holdsLoader(entry.getValue(), seen, seenClasses, depth + 1)) {
                        return true;
                    }
                }
                return false;
            }
            if (value instanceof java.util.Collection<?> col) {
                for (Object each : col) {
                    if (holdsLoader(each, seen, seenClasses, depth + 1)) return true;
                }
                return false;
            }
            // Fail closed on any JDK object type we do not know how to walk.
            return true;
        } catch (LinkageError | RuntimeException unread) {
            return true;
        }
    }

    private static void handed(String call) {
        int name = call.indexOf('#'), type = call.indexOf('(', name);
        String owner = call.substring(0, name), member = call.substring(name + 1, type);
        loaderHanded(owner, member);
        Boundary.countInert(owner, member, call.substring(type));
    }

    /**
     * What {@code Class#name} answers for {@code target} in the real launch, when that is Knot's and
     * Decaf's parent loader defined the class here. Null: the call as written is exact. Fabric's
     * launch gives Knot the game, its libraries and every mod. Only the Loader's own jars stay with
     * the parent (Fabric Loader 0.20.1, {@code LoaderLibrary}): the Loader, Mixin and ASM.
     */
    static Object knotAnswer(String name, Class<?> target) {
        if (!(decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mods) || !mods.knot()) return null;
        return switch (name) {
            case "getClassLoader" -> knotDefines(DecafNames.element(target)) ? mods : null;
            case "getModule" -> !target.getModule().isNamed() && knotDefines(DecafNames.element(target)) ? mods.getUnnamedModule() : null;
            // Knot defines each package with no attribute, whatever the jar's manifest says.
            case "getPackage" -> !target.isArray() && knotDefines(target) ? mods.plainPackage(target.getPackageName()) : null;
            default -> null;
        };
    }

    /**
     * A proxy that Knot's loader defines and Decaf's parent loader defined here (an annotation of a
     * library's type, or a proxy the library makes): its module and that module's package belong to
     * the defining loader, and nothing here can stand for them.
     */
    static boolean proxyModule(String name, Class<?> target) {
        if (!name.equals("getModule") && !name.equals("getPackage")) return false;
        Class<?> element = target;
        while (element.isArray()) element = element.getComponentType();
        return java.lang.reflect.Proxy.isProxyClass(element) && knotAnswer("getClassLoader", element) != null;
    }

    static void proxyRead(String name) {
        sign(DIFFERS, "Class#" + name + " on a proxy the mod loader defines");
    }

    /** Whether this launch models Fabric's Knot class loader. */
    static boolean isKnotLaunch() {
        return decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mods && mods.knot();
    }

    /**
     * Positive list of binary class-name prefixes that real Fabric Loader 0.20.1 defines on
     * {@code AppClassLoader} (not Knot): Loader, Fabric API's loader interfaces, Mixin, and ASM.
     */
    private static boolean isAppLoaderClass(String binaryName) {
        return binaryName.startsWith("net.fabricmc.loader.")
                || binaryName.startsWith("net.fabricmc.api.")
                || binaryName.startsWith("org.spongepowered.")
                || binaryName.startsWith("org.objectweb.asm.");
    }

    /**
     * Whether {@code el} is a stack-trace frame whose loader is {@code "app"} on Decaf while real
     * Fabric defines that class (or proxy) on {@code "knot"} (B-KS7 / Finding 3).
     */
    static boolean knotDefinesFrameOnKnot(StackTraceElement el) {
        if (el == null || !isKnotLaunch()) return false;
        if (!"app".equals(el.getClassLoaderName())) return false;
        String cls = el.getClassName();
        return cls == null || !isAppLoaderClass(cls);
    }

    /**
     * Whether a JVM-generated {@code ClassCastException} message names a class in
     * {@code "unnamed module of loader 'app'"} that real Fabric defines on {@code 'knot'} (Finding 5).
     */
    static boolean castMessageNamesKnotClass(String message) {
        if (message == null || !isKnotLaunch()) return false;
        String suffix = "in unnamed module of loader 'app'";
        for (int idx = message.indexOf(suffix); idx >= 0; idx = message.indexOf(suffix, idx + suffix.length())) {
            // HotSpot formats either "<A> is in unnamed module of loader 'app'" or
            // "<A> and <B> are in unnamed module of loader 'app'".
            int clauseStart = Math.max(message.lastIndexOf('(', idx), message.lastIndexOf(';', idx)) + 1;
            String clause = message.substring(clauseStart, idx).trim();
            if (clause.endsWith(" is")) clause = clause.substring(0, clause.length() - 3).trim();
            else if (clause.endsWith(" are")) clause = clause.substring(0, clause.length() - 4).trim();
            for (String part : clause.split(" and ")) {
                String cls = part.trim();
                if (!cls.isEmpty() && !isAppLoaderClass(cls)) return true;
            }
        }
        return false;
    }

    /** Whether this is a Knot launch and real Knot would define {@code type} (Finding 3). */
    static boolean knotDefinesOnKnot(Class<?> type) {
        return isKnotLaunch() && knotDefines(type);
    }

    /** Whether a hidden frame name {@code pkg.Host$$Lambda/0x...} belongs to a Knot-defined parent class. */
    static boolean knotDefinesHiddenOnKnot(String binaryName) {
        if (!(decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mods) || !mods.knot()) return false;
        int slash = binaryName.indexOf('/');
        String host = slash > 0 ? binaryName.substring(0, slash) : binaryName;
        int lambda = host.indexOf("$$");
        if (lambda > 0) host = host.substring(0, lambda);
        String internal = host.replace('.', '/');
        if (Policy.jdk(internal) || host.startsWith("decaf.") || host.startsWith("net.fabricmc.loader.")
                || host.startsWith("net.fabricmc.api.") || host.startsWith("org.spongepowered.")
                || host.startsWith("org.objectweb.asm.")) {
            return false;
        }
        return RealLoads.class.getClassLoader().getResource(internal + ".class") != null;
    }

    /** Whether AppClassLoader resolves {@code internal} to a class real Knot would define (not App). */
    static boolean appLoaderResolvesKnot(String internal) {
        if (internal == null || internal.isEmpty()) return false;
        if (Policy.jdk(internal) || internal.startsWith("decaf/")
                || internal.startsWith("net/fabricmc/loader/") || internal.startsWith("net/fabricmc/api/")
                || internal.startsWith("org/spongepowered/") || internal.startsWith("org/objectweb/asm/")) {
            return false;
        }
        try {
            Class<?> cls = Class.forName(internal.replace('/', '.'), false, RealLoads.class.getClassLoader());
            return knotDefines(cls);
        } catch (ClassNotFoundException | LinkageError absent) {
            return false;
        }
    }

    private static boolean knotDefines(Class<?> type) {
        if (type.getClassLoader() != RealLoads.class.getClassLoader()) return false;
        // A proxy goes to its interface's loader, in a module of its own.
        if (java.lang.reflect.Proxy.isProxyClass(type)) {
            return type.getInterfaces().length != 0 && knotDefines(type.getInterfaces()[0]);
        }
        String name = type.getName();
        return !name.startsWith("decaf.") && !name.startsWith("net.fabricmc.loader.")
                && !name.startsWith("net.fabricmc.api.") && !name.startsWith("org.spongepowered.")
                && !name.startsWith("org.objectweb.asm.");
    }

    private static void sign(int kind, String what) {
        try {
            Boundary.realLaunchSign(kind, what);
        } catch (UnsatisfiedLinkError alone) {
            // A probe of the loader without the bridge, which has no files. A launch binds the
            // sandbox's natives or fails.
        }
    }
}
