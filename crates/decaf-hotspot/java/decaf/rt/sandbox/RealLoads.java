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

    /**
     * Libraries of the 26.3 server that Decaf's class path lacks, whole or in part. There a lookup
     * finds the class, and the mod goes on with it.
     */
    private static final String[] SERVER_LIBRARIES = {
        "com/sun/jna/", "oshi/", "joptsimple/", "net/jpountz/", "com/azure/json/",
        "com/microsoft/aad/msal4j/", "org/jspecify/", "com/mojang/authlib/", "com/mojang/util/",
        "com/mojang/jtracy/", "io/netty/",
        // The Loader's own classes without a shim.
        "net/fabricmc/loader/",
    };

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

    /** A mod asked for {@code internal}, which nothing here supplies. */
    public static void absent(String internal, boolean client) {
        // The client's list of libraries is not known.
        if (client || serverLibrary(internal)) sign(DIFFERS, "a lookup of " + internal + ", which Decaf lacks");
        if (launcher(internal)) Boundary.countInert(internal, "<load>", "()V");
    }

    /** The Loader's classes that a look at the mod loader leads to: Knot's own, and its superclass's package. */
    private static boolean launcher(String internal) {
        return internal.startsWith("net/fabricmc/loader/impl/launch/")
                || internal.startsWith("net/fabricmc/loader/impl/mrj/");
    }

    static boolean serverLibrary(String internal) {
        for (String prefix : SERVER_LIBRARIES) if (internal.startsWith(prefix)) return true;
        return false;
    }

    /**
     * {@code caller}'s call names a class: a binary or internal name, or an array's. It may ask
     * another loader than the mod loader, where Knot would have answered.
     */
    static void named(Class<?> caller, String name) {
        if (name == null || !(caller.getClassLoader() instanceof decaf.rt.ModClassLoader mods)) return;
        String internal = DecafNames.element(name).replace('.', '/');
        boolean client = mods.client();
        if (mods.isShim(internal)) shim(mods, internal);
        else if ((client || serverLibrary(internal)) && mods.getResource(internal + ".class") == null) {
            absent(internal, client);
        }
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
     * Whether {@code value} hands a library's reflection the mod loader or its class: itself, or in
     * an array. The library then reads what {@link #loaderShape} counts.
     */
    static boolean handsLoader(Object value) {
        if (value instanceof Object[] values) {
            for (Object each : values) if (!(each instanceof Object[]) && handsLoader(each)) return true;
            return false;
        }
        return value instanceof Class<?> type ? loaderClass(type) : value instanceof decaf.rt.ModClassLoader;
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
        if (value != null && holdsLoader(value, new java.util.IdentityHashMap<>(), 0)) reached(call);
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
                && !runsExactMember(receiver, call)) {
            handed(call);
        }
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
        // The boundary answers a loader's state where it sees the call, which it does not here.
        return LoaderWatch.exact(owner, name)
                && !(owner.equals("java/lang/ClassLoader") && Policy.loaderState(owner, name));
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
                && holdsLoader(value, new java.util.IdentityHashMap<>(), 0)) handed(call);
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
        if (declaring == Class.class || LoaderWatch.exact(owner, method.getName())) return;
        // A mod's own class, whose code is looked at itself.
        if (modDefined(declaring) && !declaring.isInterface()
                && !java.lang.reflect.Proxy.isProxyClass(declaring)) return;
        boolean handed = LoaderWatch.readsFields(owner)
                ? holdsLoader(new Object[] {target, arguments}, new java.util.IdentityHashMap<>(), 0)
                : target != null && isLoader(target, 0) || arguments != null && isLoader(arguments, 0);
        if (handed) handed(owner + "#" + method.getName() + Boundary.descriptor(method));
    }

    /** {@link #seen} for code that reads the fields of what it is given. */
    public static void seenInside(Object value, String call) {
        if (value != null && holdsLoader(value, new java.util.IdentityHashMap<>(), 0)) handed(call);
    }

    /** The loader or its class, itself or in an array (which {@code invoke} nests). */
    private static boolean isLoader(Object value, int depth) {
        if (value instanceof Class<?> type) {
            while (type.isArray()) type = type.getComponentType();
            return loaderClass(type);
        }
        if (value instanceof decaf.rt.ModClassLoader) return true;
        if (depth < 3 && value instanceof Object[] values) {
            for (Object each : values) if (each != null && isLoader(each, depth + 1)) return true;
        }
        return false;
    }

    private static final int WALK_DEPTH = 16, WALK_OBJECTS = 4096;

    /**
     * Whether the loader is reachable through the fields, elements and values of {@code value}.
     * A graph too large to read, or one with a field that cannot be read, counts as holding it.
     * No method of a mod runs: only fields, and the elements of the JDK's own containers.
     */
    private static boolean holdsLoader(Object value, java.util.IdentityHashMap<Object, Boolean> seen, int depth) {
        if (value == null) return false;
        if (isLoader(value, 3)) return true;
        Class<?> type = value.getClass();
        if (value instanceof String || value instanceof Number || value instanceof Boolean
                || value instanceof Character || value instanceof Class<?> || type.isEnum()) {
            return false;
        }
        if (seen.put(value, Boolean.TRUE) != null) return false;
        if (depth > WALK_DEPTH || seen.size() > WALK_OBJECTS) return true;
        if (value instanceof Object[] values) {
            for (Object each : values) if (holdsLoader(each, seen, depth + 1)) return true;
            return false;
        }
        if (type.isArray()) return false;
        if (type.getClassLoader() == null || type.getClassLoader() == ClassLoader.getPlatformClassLoader()) {
            return jdkHolds(value, seen, depth);
        }
        // Gson's own trees and adapters hold no loader that was not given to it, and looked at, first.
        if (type.getName().startsWith("com.google.gson.") || type.getName().startsWith("decaf.")) return false;
        for (Class<?> at = type; at != null && at != Object.class; at = at.getSuperclass()) {
            if (at.getClassLoader() == null) {
                return !at.getName().equals("java.lang.Record") && jdkHolds(value, seen, depth);
            }
            try {
                for (java.lang.reflect.Field field : at.getDeclaredFields()) {
                    if (java.lang.reflect.Modifier.isStatic(field.getModifiers()) || field.getType().isPrimitive()) continue;
                    if (!field.trySetAccessible() || holdsLoader(field.get(value), seen, depth + 1)) return true;
                }
            } catch (IllegalAccessException | LinkageError | TypeNotPresentException unread) {
                return true;
            }
        }
        return false;
    }

    /** What a JDK object hands on: a container's content. Another JDK object's fields are closed. */
    private static boolean jdkHolds(Object value, java.util.IdentityHashMap<Object, Boolean> seen, int depth) {
        if (value instanceof java.util.concurrent.atomic.AtomicReference<?> ref) return holdsLoader(ref.get(), seen, depth + 1);
        if (value instanceof java.lang.ref.Reference<?> ref) return holdsLoader(ref.get(), seen, depth + 1);
        if (value instanceof java.util.Optional<?> optional) return holdsLoader(optional.orElse(null), seen, depth + 1);
        if (value instanceof java.util.Map.Entry<?, ?> entry && value.getClass().getClassLoader() == null) {
            return holdsLoader(entry.getKey(), seen, depth + 1) || holdsLoader(entry.getValue(), seen, depth + 1);
        }
        if (!(value instanceof java.util.Collection<?>) && !(value instanceof java.util.Map<?, ?>)) return false;
        // A mod's subclass of a container may answer its iteration with anything.
        if (value.getClass().getClassLoader() != null) return true;
        if (value instanceof java.util.Map<?, ?> map) {
            for (var entry : map.entrySet()) {
                if (holdsLoader(entry.getKey(), seen, depth + 1) || holdsLoader(entry.getValue(), seen, depth + 1)) return true;
            }
            return false;
        }
        for (Object each : (java.util.Collection<?>) value) if (holdsLoader(each, seen, depth + 1)) return true;
        return false;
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
