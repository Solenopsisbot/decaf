package decaf.rt.fabric;

import decaf.rt.Driver;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/** Decaf's resolved Java/Kotlin entrypoint contract. Every declaration gets its own receiver. */
public final class Entrypoints {
    private Entrypoints() {}

    public static void open(String[] jars, String facts, String[] refusedClasses) throws Exception {
        Driver.loader = new FabricClassLoader(jars, facts, refusedClasses);
        Thread.currentThread().setContextClassLoader(Driver.loader);
    }

    public static int[] refusedCounts() {
        return ((FabricClassLoader) Driver.loader).refusedCounts();
    }

    public static String invoke(String binaryName, String method) {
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
                Object receiver = lookup.findConstructor(cls, type).invoke();
                target.invoke(receiver);
            }
            return null;
        } catch (Throwable t) {
            return Driver.describe(t);
        }
    }
}
