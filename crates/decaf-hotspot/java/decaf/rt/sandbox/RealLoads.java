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
     * Whether a lookup through a non-mod loader ({@code requested}, not under {@code caller}'s
     * {@link decaf.rt.ModClassLoader}) resolved {@code answer} from Decaf's application class path
     * where the reference launch's application class loader does not hold it.
     */
    static boolean foreignAppClass(ClassLoader caller, ClassLoader requested, Class<?> answer) {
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
        Class<?> declaring = info.getDeclaringClass();
        if (declaring.isArray() || modDefined(declaring)) return;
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
        if (value != null && isLoader(value, 0)) handed(call);
    }

    /** {@link #seen} before a counted or refused call: the count records it, and the real call runs. */
    public static void seenCounted(Object value, String call) {
        if (value != null && isLoader(value, 0)) reached(call);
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
     */
    public static void seenBy(Object value, Object receiver, String call) {
        if (value != null && isLoader(value, 0) && !runsModCode(receiver, call)
                && !runsExactMember(receiver, call) && !exactReceiverCall(receiver, call)) {
            handed(call);
        }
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
            case "java/util/logging/Logger" -> cls == java.util.logging.Logger.class
                    || (cls.getClassLoader() == null && cls.getName().equals("java.util.logging.LogManager$RootLogger"));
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
        } catch (IllegalArgumentException | SecurityException unread) {
            return false;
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
            var handle = lookup.findVirtual(type, call.substring(name + 1, at),
                    java.lang.invoke.MethodType.fromMethodDescriptorString(call.substring(at), type.getClassLoader()));
            return modDefined(lookup.revealDirect(handle).getDeclaringClass());
        } catch (ReflectiveOperationException | LinkageError | TypeNotPresentException unread) {
            return false;
        }
    }

    private static boolean modDefined(Class<?> type) {
        return type.getClassLoader() instanceof decaf.rt.ModClassLoader;
    }

    /**
     * {@link #seen} for {@code method.invoke(target, arguments)}. A member of {@code Class} is the
     * boundary's to answer, and an exact member is as exact through reflection.
     */
    public static void invoked(java.lang.reflect.Method method, Object target, Object[] arguments) {
        if (method == null) return;
        Class<?> declaring = method.getDeclaringClass();
        String owner = declaring.getName().replace('.', '/');
        if (declaring == Class.class || LoaderWatch.exact(owner, method.getName())
                || exactReceiverCall(target, owner, method.getName())) {
            return;
        }
        // A mod's own class, whose code is looked at itself.
        if (modDefined(declaring) && !declaring.isInterface()
                && !java.lang.reflect.Proxy.isProxyClass(declaring)) return;
        boolean handed = LoaderWatch.readsFields(owner)
                ? holdsLoader(new Object[] {target, arguments}, new java.util.IdentityHashMap<>(),
                        new java.util.IdentityHashMap<>(), 0)
                : target != null && isLoader(target, 0) || arguments != null && isLoader(arguments, 0);
        if (handed) handed(owner + "#" + method.getName() + Boundary.descriptor(method));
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
            if (isDirectLoader(mt.returnType(), depth)) return true;
            for (Class<?> p : mt.parameterArray()) {
                if (isDirectLoader(p, depth)) return true;
            }
            return false;
        }
        if (value instanceof java.lang.reflect.Type) {
            if (depth >= TYPE_DEPTH) return true;
            Class<?> cls = value.getClass();
            if (!knownPureType(cls)) return true;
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
        if (value == null) return false;
        if (isDirectLoader(value, 0)) return true;
        Class<?> type = value.getClass();
        if (pureLeaf(type)) return false;
        if (seen.put(value, Boolean.TRUE) != null) return false;
        if (depth > WALK_DEPTH || seen.size() > WALK_OBJECTS) return true;
        if (value instanceof Object[] values) {
            for (Object each : values) if (holdsLoader(each, seen, seenClasses, depth + 1)) return true;
            return false;
        }
        if (type.isArray()) return false;
        if (type.getClassLoader() == null || type.getClassLoader() == ClassLoader.getPlatformClassLoader()) {
            return jdkHolds(value, seen, seenClasses, depth);
        }
        // Gson's JSON AST and Gson/GsonBuilder instances hold no mod loader unless one was given
        // to them (and watched) first. TypeToken is NOT exempted: it can hold L.getClass().
        if (type.getClassLoader() == RealLoads.class.getClassLoader() && switch (type.getName()) {
            case "com.google.gson.Gson", "com.google.gson.GsonBuilder",
                    "com.google.gson.JsonObject", "com.google.gson.JsonArray",
                    "com.google.gson.JsonPrimitive", "com.google.gson.JsonNull" -> true;
            default -> false;
        }) {
            return false;
        }
        for (Class<?> at = type; at != null && at != Object.class; at = at.getSuperclass()) {
            if (at.getClassLoader() == null) {
                if (at.getName().equals("java.lang.Record") || at.getName().equals("java.lang.Enum")) {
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
                    if (holdsLoader(fieldValue, seen, seenClasses, depth + 1)) return true;
                }
            } catch (IllegalAccessException | LinkageError | TypeNotPresentException | SecurityException unread) {
                return true;
            }
        }
        return false;
    }

    /**
     * What a JDK object hands on. Known leaf types return false; known containers are walked;
     * every unknown JDK object type or mod subclass of a JDK type fails closed (returns true).
     */
    private static boolean jdkHolds(Object value, java.util.IdentityHashMap<Object, Boolean> seen,
            java.util.IdentityHashMap<Class<?>, Boolean> seenClasses, int depth) {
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
            try {
                for (var entry : map.entrySet()) {
                    if (holdsLoader(entry.getKey(), seen, seenClasses, depth + 1)
                            || holdsLoader(entry.getValue(), seen, seenClasses, depth + 1)) {
                        return true;
                    }
                }
                return false;
            } catch (RuntimeException unread) {
                return true;
            }
        }
        if (value instanceof java.util.Collection<?> col) {
            try {
                for (Object each : col) {
                    if (holdsLoader(each, seen, seenClasses, depth + 1)) return true;
                }
                return false;
            } catch (RuntimeException unread) {
                return true;
            }
        }
        // Fail closed on any JDK object type we do not know how to walk.
        return true;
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

    /** Whether this is a Knot launch and real Knot would define {@code type} (Finding 3). */
    static boolean knotDefinesOnKnot(Class<?> type) {
        return decaf.rt.Driver.loader instanceof decaf.rt.ModClassLoader mods && mods.knot()
                && knotDefines(type);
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
