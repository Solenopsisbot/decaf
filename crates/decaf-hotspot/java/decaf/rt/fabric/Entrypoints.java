package decaf.rt.fabric;

import decaf.rt.Driver;
import decaf.rt.Bridge;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;

/** Decaf's resolved Java/Kotlin entrypoint contract. Every declaration gets its own receiver. */
public final class Entrypoints {
    private Entrypoints() {}

    private record Declaration(String kind, String className, String method, String adapter) {}
    private static Declaration[] declarations;
    private static Object[] instances;

    public static void open(String[] jars, String facts, String[] refusedClasses, String[] counted,
            String[] weaveRefused, String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows,
            String[] rows) throws Exception {
        declarations = new Declaration[rows.length / 4];
        instances = new Object[declarations.length];
        for (int i = 0; i < declarations.length; i++) {
            int n = 4 * i;
            declarations[i] = new Declaration(rows[n], rows[n + 1], rows[n + 2], rows[n + 3]);
        }
        var loader = new FabricClassLoader(jars, facts, refusedClasses, counted, weaveRefused, weaveCounted,
                pluginCounted, side, mixinRows);
        Driver.loader = loader;
        Thread.currentThread().setContextClassLoader(loader);
        // H7: Mixin selects every config (and runs plugin onLoad) before the first mod class.
        // A plugin that fails (a refused host answer, an exception) stops the launch like a
        // failed bootstrap: mixinFailure() reports it and no entrypoint runs.
        if (loader.weaving != null) {
            try {
                loader.startWeaving();
            } catch (Throwable t) {
                // Recorded by the weaver; nothing else to do here.
            }
        }
    }

    /** H7: why Mixin's config selection failed, or null (docs/hotspot/mixin.md, "Failure model"). */
    public static String mixinFailure() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? null : weaving.failure();
    }

    /** H7: classes whose load the Mixin weave counts, one entry per load (docs/hotspot/mixin.md). */
    public static String[] mixinCounts() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? new String[0] : weaving.counts();
    }

    /** H7: the weave's JSON summary, or null when the real Mixin does not run. */
    public static String mixinSummary() {
        var weaving = ((FabricClassLoader) Driver.loader).weaving;
        return weaving == null ? null : weaving.summary();
    }

    public static int[] refusedCounts() {
        return ((FabricClassLoader) Driver.loader).refusedCounts();
    }

    private static synchronized Object instance(int slot, MethodHandles.Lookup lookup, Class<?> cls) throws Throwable {
        if (instances[slot] == null) {
            instances[slot] = lookup.findConstructor(cls, MethodType.methodType(void.class)).invoke();
        }
        return instances[slot];
    }

    public static List<?> getEntrypoints(Object loader, String kind, Class<?> type) throws Throwable {
        Objects.requireNonNull(loader);
        var result = new ArrayList<>();
        String initializer = Objects.requireNonNullElse(stageInterface(kind), "");
        for (int i = 0; i < declarations.length; i++) {
            var row = declarations[i];
            if (!row.kind.equals(kind)) continue;
            if (!initializer.equals(type.getName()) || !row.method.isEmpty() || !row.adapter.isEmpty())
                throw Bridge.refuse("getEntrypoints(" + kind + ", " + type.getName() + ") " + row.className);
            Class<?> cls = Class.forName(row.className, false, Driver.loader);
            if (cls.getClassLoader() != Driver.loader || !type.isAssignableFrom(cls))
                throw Bridge.refuse("incompatible entrypoint " + row.className);
            result.add(instance(i, MethodHandles.privateLookupIn(cls, MethodHandles.lookup()), cls));
        }
        return result;
    }

    // Bind the optional H6 hook in the trusted runtime loader. Only its absence
    // disables it. A present but broken hook is an initialization failure.
    private static final MethodHandle BEFORE, AFTER, COUNT;
    static {
        MethodHandle before = null, after = null, count = null;
        try {
            var boundary = Class.forName("decaf.rt.sandbox.Boundary", false, Entrypoints.class.getClassLoader());
            before = MethodHandles.publicLookup().findStatic(boundary, "refusalCount", MethodType.methodType(int.class));
            after = MethodHandles.publicLookup().findStatic(boundary, "refusalAt", MethodType.methodType(String.class,int.class));
            count = MethodHandles.publicLookup().findStatic(boundary, "countTrusted",
                    MethodType.methodType(void.class, String.class, String.class, String.class));
        } catch (ClassNotFoundException absent) {
            // Standalone runtime without H6.
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
        BEFORE = before;
        AFTER = after;
        COUNT = count;
    }

    /** The package every Fabric API module's classes live in; see {@link #hostShim}. */
    private static final String FABRIC_API_PACKAGE = "net.fabricmc.fabric.";

    /**
     * Real pack: whether {@code cls}, the class an entrypoint names, is one of the host's
     * generated Fabric API shims, so its entrypoint is counted rather than refused. All three
     * conditions are an allow-list:
     * <ul>
     * <li>the name is in Fabric API's package ({@code net.fabricmc.fabric.}), which
     * {@code FabricClassLoader} delegates parent-first, so a nested Fabric API module's own copy
     * of the class never loads and the host's stands in for it;</li>
     * <li>the class was defined by the runtime's parent (the host shims jar), not by the mod
     * loader or the JDK;</li>
     * <li>it declares the private-chain constructor {@code (decaf.rt.Marker)} that only
     * {@code ShimGen} emits, so it is a generated shim whose every method routes to the host.</li>
     * </ul>
     * Anything else that resolves outside the mod set still refuses.
     */
    private static boolean hostShim(Class<?> cls) {
        if (!cls.getName().startsWith(FABRIC_API_PACKAGE) || cls.getClassLoader() != Driver.loader.getParent()) {
            return false;
        }
        try {
            cls.getDeclaredConstructor(decaf.rt.Marker.class);
            return true;
        } catch (NoSuchMethodException e) {
            return false;
        }
    }

    public static String invoke(String binaryName, String method, int slot) throws Throwable {
        int before = BEFORE == null ? 0 : (int) BEFORE.invokeExact();
        String outcome = run(binaryName, method, slot);
        String refusal = AFTER == null ? null : (String) AFTER.invokeExact(before);
        return refusal == null ? outcome : refusal;
    }

    /** The interface Fabric gives {@code DefaultLanguageAdapter.create} for a stage, or null. */
    private static String stageInterface(String kind) {
        return switch (kind) {
            case "main" -> "net.fabricmc.api.ModInitializer";
            case "server" -> "net.fabricmc.api.DedicatedServerModInitializer";
            case "client" -> "net.fabricmc.api.ClientModInitializer";
            default -> null;
        };
    }

    /**
     * Real pack: null when Fabric Loader 0.20.1's {@code DefaultLanguageAdapter.create} would
     * build the entrypoint the declaration at {@code slot} names in the host shim {@code cls}, or
     * why it would fail. Strict allow-list: every shape this does not accept refuses, though
     * Fabric may build some of them (a static field, a method returning a value).
     * <ul>
     * <li>The declaration uses the default adapter, for a stage whose interface is known.</li>
     * <li>The class is public: {@code create} instantiates it reflectively and unreflects its
     * method with its own lookup, from another package.</li>
     * <li>Class only ({@code "a.B"}): the stage interface is assignable from it ({@code
     * type.isAssignableFrom(c)}, else "cannot be cast"), and it is a concrete class with a public
     * no-argument constructor ({@code getDeclaredConstructor().newInstance()}).</li>
     * <li>{@code "a.B::m"}: no field named {@code m} (Fabric would take the field, or call it
     * ambiguous), exactly one declared method named {@code m} (none is "Could not find", more
     * is "Found multiple"), public, taking no arguments and returning void. An instance method
     * also needs the concrete class and public no-argument constructor above.</li>
     * </ul>
     */
    private static String shimEntrypointProblem(Class<?> cls, int slot) {
        var row = declarations[slot];
        if (!row.adapter.isEmpty() && !row.adapter.equals("default")) {
            return "language adapter " + row.adapter;
        }
        String stage = stageInterface(row.kind);
        if (stage == null) {
            return "entrypoint key " + row.kind;
        }
        if (!Modifier.isPublic(cls.getModifiers())) {
            return "the class is not public";
        }
        if (row.method.isEmpty()) {
            Class<?> type;
            try {
                type = Class.forName(stage, false, cls.getClassLoader());
            } catch (ClassNotFoundException e) {
                return stage + " is not on the host";
            }
            if (!type.isAssignableFrom(cls)) {
                return "it cannot be cast to " + stage;
            }
            return constructible(cls);
        }
        for (var field : cls.getDeclaredFields()) {
            if (field.getName().equals(row.method)) {
                return "it names a field " + row.method + ", which Decaf does not model";
            }
        }
        Method found = null;
        for (var candidate : cls.getDeclaredMethods()) {
            if (!candidate.getName().equals(row.method)) continue;
            if (found != null) {
                return "Fabric finds multiple methods named " + row.method;
            }
            found = candidate;
        }
        if (found == null) {
            return "Fabric cannot find a method named " + row.method;
        }
        if (!Modifier.isPublic(found.getModifiers())) {
            return "the method is not public";
        }
        if (found.getParameterCount() != 0 || found.getReturnType() != void.class) {
            return "the method is not ()V";
        }
        return Modifier.isStatic(found.getModifiers()) ? null : constructible(cls);
    }

    /** Null when {@code create} can instantiate {@code cls}: concrete, public no-arg constructor. */
    private static String constructible(Class<?> cls) {
        if (cls.isInterface() || Modifier.isAbstract(cls.getModifiers())) {
            return "the class is abstract";
        }
        try {
            if (!Modifier.isPublic(cls.getDeclaredConstructor().getModifiers())) {
                return "its no-argument constructor is not public";
            }
        } catch (NoSuchMethodException e) {
            return "it has no no-argument constructor";
        }
        return null;
    }

    private static String run(String binaryName, String method, int slot) {
        try {
            Class<?> cls = Class.forName(binaryName, false, Driver.loader);
            if (cls.getClassLoader() != Driver.loader) {
                // Real pack: a Fabric API module nested in fabric-api.jar declares entrypoints
                // (NetworkingImpl::init, CommonPacketsImpl::init and so on) whose classes the
                // host serves. Real Fabric runs that code against the real game. Decaf runs
                // neither the real code nor the shim (the shim would call the host for an answer
                // to a call the mod never made). It counts the entrypoint as a host effect it
                // skipped, so the run still says it is incomplete.
                // Only an entrypoint Fabric's DefaultLanguageAdapter would build is counted; one
                // it fails on fails here too, with Fabric's reason.
                if (COUNT != null && hostShim(cls)) {
                    String problem = shimEntrypointProblem(cls, slot);
                    if (problem != null) {
                        return "Fabric API entrypoint " + binaryName
                                + (declarations[slot].method.isEmpty() ? "" : "::" + declarations[slot].method)
                                + " fails in Fabric's DefaultLanguageAdapter: " + problem;
                    }
                    COUNT.invokeExact(binaryName.replace('.', '/'), method, "()V");
                    return null;
                }
                return "entrypoint class outside the selected mod set: " + binaryName;
            }
            var lookup = MethodHandles.privateLookupIn(cls, MethodHandles.lookup());
            var type = MethodType.methodType(void.class);
            MethodHandle target;
            boolean isStatic;
            try {
                target = lookup.findStatic(cls, method, type);
                isStatic = true;
            } catch (IllegalAccessException | NoSuchMethodException e) {
                target = lookup.findVirtual(cls, method, type);
                isStatic = false;
            }
            if (lookup.revealDirect(target).getDeclaringClass().getClassLoader() != Driver.loader) {
                return "entrypoint method outside the selected mod set: " + binaryName + "::" + method;
            }
            if (isStatic) {
                target.invoke();
            } else {
                Object receiver = instance(slot, lookup, cls);
                target.invoke(receiver);
            }
            return null;
        } catch (Throwable t) {
            return Driver.describe(t);
        }
    }
}
