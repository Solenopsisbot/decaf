package decaf.rt.fabric;

import decaf.rt.Driver;
import decaf.rt.Bridge;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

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
        String initializer = switch (kind) {
            case "main" -> "net.fabricmc.api.ModInitializer";
            case "server" -> "net.fabricmc.api.DedicatedServerModInitializer";
            case "client" -> "net.fabricmc.api.ClientModInitializer";
            default -> "";
        };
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
    private static final MethodHandle BEFORE, AFTER;
    static {
        MethodHandle before = null, after = null;
        try {
            var boundary = Class.forName("decaf.rt.sandbox.Boundary", false, Entrypoints.class.getClassLoader());
            before = MethodHandles.publicLookup().findStatic(boundary, "refusalCount", MethodType.methodType(int.class));
            after = MethodHandles.publicLookup().findStatic(boundary, "refusalAt", MethodType.methodType(String.class,int.class));
        } catch (ClassNotFoundException absent) {
            // Standalone runtime without H6.
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
        BEFORE = before;
        AFTER = after;
    }

    public static String invoke(String binaryName, String method, int slot) throws Throwable {
        int before = BEFORE == null ? 0 : (int) BEFORE.invokeExact();
        String outcome = run(binaryName, method, slot);
        String refusal = AFTER == null ? null : (String) AFTER.invokeExact(before);
        return refusal == null ? outcome : refusal;
    }

    private static String run(String binaryName, String method, int slot) {
        try {
            Class<?> cls = Class.forName(binaryName, false, Driver.loader);
            if (cls.getClassLoader() != Driver.loader) {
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
