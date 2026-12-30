package decaf.rt;

import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.LambdaConversionException;
import java.lang.invoke.LambdaMetafactory;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandleInfo;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.WeakHashMap;

/**
 * The bootstrap {@link ModClassLoader} puts on every mod {@code invokedynamic} that used
 * {@link LambdaMetafactory}. It links the real lambda (HotSpot's own spinning, so the object
 * is exactly what Java makes) and remembers, for each object the call site produces, the
 * key Decaf's interpreter gives that lambda ({@code callback_marker.rs}):
 * {@code <class#method>:<site>[~<n>]:<interfaces>:<owner#name(desc)>:<captures>}. When the
 * lambda crosses into the host (an event listener, a supplier) Rust hands the host that key,
 * so listener bookkeeping matches Decaf's.
 *
 * <p>Captured values are not rendered into the key (Decaf escapes them as value markers);
 * a capturing lambda's key carries its own evaluation number instead. The key's role is
 * identity, and that holds either way.
 */
public final class Lambdas {
    private Lambdas() {}

    /**
     * Per lambda class (one per call site): raw metadata already interned or cached on {@link Class},
     * holding no strong {@link Class} reference so {@link #SITES}'s weak keys can be collected when a
     * {@link ModClassLoader} unloads. Formatted key strings are built lazily only if the lambda
     * actually crosses into the host via {@link #keyOf}.
     */
    private static final class Site {
        final Set<String> ownerMods;
        final String source;
        final int site;
        final String ifaceName;
        final String targetOwnerOrOverride;
        final String targetName;
        final String targetDesc;
        final boolean fresh;
        final boolean ordinalAdapter;
        final boolean copiesSet;
        /** {@link #consumerType}, or null. Its loader is the lambda's own, which keeps it alive. */
        final WeakReference<Class<?>> consumed;
        private volatile String tail;
        private volatile String fixedKey;

        Site(Set<String> ownerMods, String source, int site, String ifaceName, String targetOwnerOrOverride,
                String targetName, String targetDesc, boolean fresh, boolean ordinalAdapter,
                boolean copiesSet, Class<?> consumed) {
            this.ownerMods = ownerMods;
            this.source = source;
            this.site = site;
            this.ifaceName = ifaceName;
            this.targetOwnerOrOverride = targetOwnerOrOverride;
            this.targetName = targetName;
            this.targetDesc = targetDesc;
            this.fresh = fresh;
            this.ordinalAdapter = ordinalAdapter;
            this.copiesSet = copiesSet;
            this.consumed = consumed == null ? null : new WeakReference<>(consumed);
        }

        private String tail() {
            String t = tail;
            if (t != null) return t;
            String target = targetName == null ? targetOwnerOrOverride
                    : targetOwnerOrOverride.replace('.', '/') + "#" + targetName + targetDesc;
            t = ":" + ifaceName.replace('.', '/') + ":" + target + ":";
            tail = t;
            return t;
        }

        String fixedKey() {
            String k = fixedKey;
            if (k != null) return k;
            k = source + ":" + site + tail();
            fixedKey = k;
            return k;
        }

        String freshKey(long eval) {
            return source + ":" + site + "~" + eval + tail();
        }
    }

    /**
     * Plan #9: weak-keyed map from generated lambda class to its compact {@link Site} metadata
     * (no strong {@link Class} values, avoiding both {@link ModClassLoader} retention and
     * {@code ClassValue}'s per-class 32-slot {@code ClassValueMap} array overhead).
     */
    private static final Map<Class<?>, Site> SITES = new WeakHashMap<>();
    /**
     * Keys already given to capturing lambda objects that crossed into the host.
     * The keys are weak: once the JVM collects a lambda, its key is dropped, so
     * a mod that crosses a lambda per tick does not grow this table for ever.
     */
    private static final Map<Key, String> FRESH = new HashMap<>();
    private static final ReferenceQueue<Object> COLLECTED = new ReferenceQueue<>();
    private static long evaluation;

    /** A lambda object as a map key, compared by identity whether or not it is still reachable. */
    private interface Key {
        Object get();

        default boolean is(Object other) {
            Object referent = get();
            return referent != null && other instanceof Key key && referent == key.get();
        }
    }

    /** The key of an entry: weak, so it never keeps its lambda alive. */
    private static final class WeakKey extends WeakReference<Object> implements Key {
        private final int hash;

        WeakKey(Object lambda) {
            super(lambda, COLLECTED);
            hash = System.identityHashCode(lambda);
        }

        @Override
        public int hashCode() {
            return hash;
        }

        @Override
        public boolean equals(Object other) {
            return this == other || is(other);
        }
    }

    /** A lookup's key: strong for the moment of the lookup, and never registered. */
    private static final class StrongKey implements Key {
        private final Object lambda;

        StrongKey(Object lambda) {
            this.lambda = lambda;
        }

        @Override
        public Object get() {
            return lambda;
        }

        @Override
        public int hashCode() {
            return System.identityHashCode(lambda);
        }

        @Override
        public boolean equals(Object other) {
            return is(other);
        }
    }

    /** Drop the keys whose lambda the JVM has collected. */
    private static void expunge() {
        for (Object stale; (stale = COLLECTED.poll()) != null; ) {
            FRESH.remove(stale);
        }
    }
    private static final MethodHandle NOTE;

    static {
        try {
            NOTE = MethodHandles.lookup().findStatic(Lambdas.class, "note",
                    MethodType.methodType(Object.class, Object.class, java.lang.invoke.MutableCallSite.class,
                            MethodHandle.class, Site.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /** How many crossed capturing lambdas still have a key, for a test that it stays bounded. */
    static int freshKeys() {
        synchronized (FRESH) {
            expunge();
            return FRESH.size();
        }
    }

    /** How many generated lambda classes are currently tracked in {@link #SITES}, for GC tests. */
    static int siteCount() {
        synchronized (SITES) {
            return SITES.size();
        }
    }

    /** Associate a verified GETFIELD handle with its own hidden lambda class.
     * Putting this handle in the weak-keyed SITES value would pin the loader. */
    private static final class EnumField {
        volatile MethodHandle read;
    }
    private static final ClassValue<EnumField> ENUM_FIELDS = new ClassValue<>() {
        @Override protected EnumField computeValue(Class<?> type) { return new EnumField(); }
    };

    static MethodHandle enumField(Object getter, Class<?> component) {
        if (!(getter instanceof java.util.function.ToIntFunction<?>)) return null;
        MethodHandle read = ENUM_FIELDS.get(getter.getClass()).read;
        return read != null && read.type().parameterType(0) == component ? read : null;
    }

    private static void registerEnumField(Class<?> lambda, MethodHandles.Lookup caller,
            MethodHandle target, String kind) {
        Class<?> owner = caller.lookupClass();
        MethodHandleInfo info = caller.revealDirect(target);
        if (!owner.isEnum() || !java.lang.reflect.Modifier.isFinal(owner.getModifiers())
                || info.getDeclaringClass() != owner || info.getReferenceKind() != MethodHandleInfo.REF_invokeVirtual
                || !info.getMethodType().equals(MethodType.methodType(int.class))) return;
        try {
            // This is a direct, non-static field read with the defining class's
            // own lookup. It cannot invoke the mod's implementation method.
            MethodHandle read = caller.findGetter(owner, kind.substring("metaIntField:".length()), int.class);
            MethodHandleInfo field = caller.revealDirect(read);
            if (field.getDeclaringClass() == owner && field.getReferenceKind() == MethodHandleInfo.REF_getField
                    && field.getModifiers() == (java.lang.reflect.Modifier.PRIVATE | java.lang.reflect.Modifier.FINAL)) {
                ENUM_FIELDS.get(lambda).read = read;
            }
        } catch (ReflectiveOperationException unsupported) {
            // The regular factory retains its counted fallback.
        }
    }

    /** Non-capturing final Enum.ordinal or an exact bytecode-checked adapter.
     * Neither forwarded targets nor formatted callback keys authorize a lookup. */
    static boolean isEnumOrdinal(Object getter) {
        if (!(getter instanceof java.util.function.ToIntFunction<?>)) return false;
        synchronized (SITES) {
            Site s = SITES.get(getter.getClass());
            return s != null && !s.fresh && "java.util.function.ToIntFunction".equals(s.ifaceName)
                    && (s.ordinalAdapter || "java.lang.Enum".equals(s.targetOwnerOrOverride)
                            && "ordinal".equals(s.targetName) && "()I".equals(s.targetDesc));
        }
    }

    /**
     * A verified direct or sandbox-forwarded non-capturing {@code Lists::newArrayList} reference
     * resolving to the parent Guava {@code Lists} class.
     */
    private static boolean copiesSet(String name, MethodType factory, Object kind,
            Object[] original, MethodHandleInfo target) {
        return name.equals("apply") && "meta".equals(kind) && original.length == 3
                && factory.parameterCount() == 0 && factory.returnType() == java.util.function.Function.class
                && target.getReferenceKind() == MethodHandleInfo.REF_invokeStatic
                && target.getName().equals("newArrayList")
                && target.getDeclaringClass().getClassLoader() == Lambdas.class.getClassLoader()
                && target.getDeclaringClass().getName().equals("com.google.common.collect.Lists")
                && target.getMethodType().equals(MethodType.methodType(java.util.ArrayList.class, Iterable.class))
                && original[0].equals(MethodType.methodType(Object.class, Object.class))
                && original[2].equals(MethodType.methodType(java.util.List.class, java.util.Set.class));
    }

    private static boolean forwardedCopiesSet(MethodHandles.Lookup caller, String name,
            MethodType factory, Object kind, Object[] original, String originalTarget) {
        if (!"com/google/common/collect/Lists#newArrayList(Ljava/lang/Iterable;)Ljava/util/ArrayList;"
                .equals(originalTarget)
                || !name.equals("apply") || !"meta".equals(kind) || original.length != 3
                || factory.parameterCount() != 0 || factory.returnType() != java.util.function.Function.class
                || !original[0].equals(MethodType.methodType(Object.class, Object.class))
                || !original[2].equals(MethodType.methodType(java.util.List.class, java.util.Set.class))) {
            return false;
        }
        MethodHandleInfo info = caller.revealDirect((MethodHandle) original[1]);
        if (info.getReferenceKind() != MethodHandleInfo.REF_invokeStatic
                || info.getDeclaringClass() != caller.lookupClass()
                || !info.getName().startsWith("$decaf$sandbox$")
                || !info.getMethodType().equals(MethodType.methodType(java.util.ArrayList.class, Iterable.class))) {
            return false;
        }
        try {
            return Class.forName("com.google.common.collect.Lists", false, caller.lookupClass().getClassLoader())
                    .getClassLoader() == Lambdas.class.getClassLoader();
        } catch (ClassNotFoundException | LinkageError unavailable) {
            return false;
        }
    }

    static boolean copiesSet(Object callback) {
        Class<?> type = callback.getClass();
        if (!type.isHidden() || type.getClassLoader() != Driver.loader) return false;
        synchronized (SITES) {
            Site site = SITES.get(type);
            return site != null && site.copiesSet;
        }
    }

    /**
     * The parameter type of a non-capturing {@code Consumer} made from a static method reference,
     * or null. The target's own type must equal the instantiated one: a type reader such as
     * typetools looks at the target, which may take a supertype. Synthetic targets are lambda
     * bodies or generated code, not method references.
     */
    private static Class<?> consumerType(MethodHandles.Lookup caller, String name, MethodType factory,
            Object kind, Object[] original, MethodHandleInfo target) {
        if (!name.equals("accept") || !"meta".equals(kind) || original.length != 3
                || factory.parameterCount() != 0 || factory.returnType() != java.util.function.Consumer.class
                || target.getReferenceKind() != MethodHandleInfo.REF_invokeStatic
                || !original[0].equals(MethodType.methodType(void.class, Object.class))
                || !original[2].equals(target.getMethodType())) return null;
        Class<?> owner = target.getDeclaringClass();
        Class<?> type = target.getMethodType().parameterType(0);
        ClassLoader loader = caller.lookupClass().getClassLoader();
        int flags = target.getModifiers();
        if (loader == null || owner.getClassLoader() != loader || type.getClassLoader() != loader
                || type.isArray() || owner.isInterface() || owner.isHidden()
                || (flags & java.lang.classfile.ClassFile.ACC_SYNTHETIC) != 0
                || !java.lang.reflect.Modifier.isPublic(flags) && owner != caller.lookupClass()) return null;
        return type;
    }

    /** {@link #consumerType} of the site that made {@code consumer}, when {@code loader} defined both. */
    static Class<?> consumerEvent(Object consumer, ClassLoader loader) {
        Class<?> made = consumer.getClass();
        if (!made.isHidden() || made.getClassLoader() != loader) return null;
        Site site;
        synchronized (SITES) {
            site = SITES.get(made);
        }
        Class<?> type = site == null || site.consumed == null ? null : site.consumed.get();
        return type != null && type.getClassLoader() == loader ? type : null;
    }

    /**
     * Whether {@code lambda} captures nothing, was made for {@code iface} by a site in
     * {@code source} ({@code owner#method}, internal owner), and calls exactly the method
     * {@code owner#name desc} (binary owner). False for a site whose target Decaf replaced: its
     * recorded name is then not the method that runs.
     */
    static boolean calls(Object lambda, String source, String iface, String owner, String name, String desc) {
        return calls(lambda, false, source, iface, owner, name, desc);
    }

    /** {@link #calls}, for a lambda that captures something. What it captured is not checked. */
    static boolean callsCapturing(Object lambda, String source, String iface, String owner, String name,
            String desc) {
        return calls(lambda, true, source, iface, owner, name, desc);
    }

    private static boolean calls(Object lambda, boolean captures, String source, String iface, String owner,
            String name, String desc) {
        Site s;
        synchronized (SITES) {
            s = SITES.get(lambda.getClass());
        }
        return s != null && s.fresh == captures && s.source.equals(source) && s.ifaceName.equals(iface)
                && s.targetName != null && s.targetName.equals(name) && s.targetDesc.equals(desc)
                && s.targetOwnerOrOverride.equals(owner);
    }

    /** The interpreter-compatible key of a lambda object, or null. */
    static String keyOf(Object o) {
        Class<?> cls = o.getClass();
        if (!cls.isSynthetic()) return null;
        Site s;
        synchronized (SITES) {
            s = SITES.get(cls);
        }
        if (s == null) return null;
        if (!s.fresh) return s.fixedKey();
        synchronized (FRESH) {
            String key = FRESH.get(new StrongKey(o));
            if (key == null) {
                expunge();
                key = s.freshKey(++evaluation);
                FRESH.put(new WeakKey(o), key);
            }
            return key;
        }
    }

    /** The creating lookup class owns a method reference, even if its target is in another jar. */
    public static Set<String> ownerModsOf(Class<?> lambda) {
        synchronized (SITES) {
            Site site = SITES.get(lambda);
            return site == null ? Set.of() : site.ownerMods;
        }
    }

    private static void remember(Class<?> cls, Site site) {
        synchronized (SITES) {
            SITES.putIfAbsent(cls, site);
        }
    }

    /**
     * The first object a call site makes: remember its class's key, then relink the site to
     * the plain target, so steady-state lambda creation costs exactly what it does in Java.
     */
    static Object note(Object lambda, java.lang.invoke.MutableCallSite cs, MethodHandle plain, Site site) {
        remember(lambda.getClass(), site);
        cs.setTarget(plain);
        return lambda;
    }

    /**
     * {@code args} contains the original bootstrap arguments followed by the original target
     * (empty for ordinary lambdas), source method, bytecode offset and kind
     * ({@code "meta"}, verified ordinal/field metadata or {@code "alt"}).
     */
    public static CallSite metafactory(MethodHandles.Lookup caller, String name, MethodType factoryType,
            Object... args) throws LambdaConversionException {
        int n = args.length;
        String originalTarget = (String) args[n - 4];
        String source = (String) args[n - 3];
        int siteIndex = (Integer) args[n - 2];
        boolean alt = "alt".equals(args[n - 1]);
        Object[] original = Arrays.copyOf(args, n - 4);
        CallSite real = alt
                ? LambdaMetafactory.altMetafactory(caller, name, factoryType, original)
                : LambdaMetafactory.metafactory(caller, name, factoryType, (MethodType) original[0],
                        (MethodHandle) original[1], (MethodType) original[2]);
        boolean fresh = factoryType.parameterCount() > 0;
        // Keep only immutable IDs. A strong reference to the lookup class would pin the loader.
        Set<String> owners = decaf.rt.sandbox.ModThreads.ownerModsOf(caller.lookupClass());
        Site site;
        if (!originalTarget.isEmpty()) {
            site = new Site(owners, source, siteIndex, factoryType.returnType().getName(),
                    originalTarget, null, null, fresh, false,
                    forwardedCopiesSet(caller, name, factoryType, args[n - 1], original, originalTarget),
                    null);
        } else {
            MethodHandleInfo info = caller.revealDirect((MethodHandle) original[1]);
            site = new Site(owners, source, siteIndex, factoryType.returnType().getName(),
                    info.getDeclaringClass().getName(), info.getName(),
                    info.getMethodType().toMethodDescriptorString(), fresh,
                    "metaOrdinal".equals(args[n - 1]) && info.getDeclaringClass() == caller.lookupClass()
                            && info.getReferenceKind() == MethodHandleInfo.REF_invokeStatic
                            && info.getMethodType().equals(MethodType.methodType(int.class, Enum.class)),
                    copiesSet(name, factoryType, args[n - 1], original, info),
                    consumerType(caller, name, factoryType, args[n - 1], original, info));
        }
        // Plan #9 strict allow-list: a non-capturing lambda linked as a ConstantCallSite already
        // holds its pre-instantiated singleton handle. Reading that constant executes no mod code,
        // registers the site's metadata directly on the hidden lambda class, and avoids wrapping
        // the call site in a MutableCallSite + bound filterReturnValue LambdaForm.
        if (!fresh && real instanceof ConstantCallSite) {
            try {
                Object singleton = real.getTarget().invoke();
                if (singleton != null && singleton.getClass().isSynthetic()) {
                    remember(singleton.getClass(), site);
                    if (originalTarget.isEmpty() && args[n - 1] instanceof String kind
                            && kind.startsWith("metaIntField:")
                            && factoryType.returnType() == java.util.function.ToIntFunction.class
                            && name.equals("applyAsInt")) {
                        registerEnumField(singleton.getClass(), caller, (MethodHandle) original[1], kind);
                    }
                    return real;
                }
            } catch (Throwable ignored) {
                // Fall through to the exact MutableCallSite + note wrapper below.
            }
        }
        java.lang.invoke.MutableCallSite cs = new java.lang.invoke.MutableCallSite(factoryType);
        MethodHandle note = MethodHandles.insertArguments(NOTE, 1, cs, real.getTarget(), site)
                .asType(MethodType.methodType(factoryType.returnType(), factoryType.returnType()));
        cs.setTarget(MethodHandles.filterReturnValue(real.getTarget(), note));
        return cs;
    }
}
