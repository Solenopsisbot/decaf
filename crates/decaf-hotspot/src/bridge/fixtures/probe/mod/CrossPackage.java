package probe.mod;

import decaf.rt.ProtectedStub;
import decaf.rt.SymbolicCall;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/**
 * A mod class in another package than the protected declaration it inherits, the shape of a
 * mod's {@code Entity} subclass calling {@code setSharedFlag} on itself. Outside the package it
 * reaches the protected member only as its own subclass, so the call names this class as the
 * owner and runs with this class's lookup, as the loader's rewrite of it does.
 */
public class CrossPackage extends ProtectedStub.Middle {
    /** The rewritten {@code invokevirtual probe/mod/CrossPackage.getX()I} on a fresh instance. */
    public static int callInherited() throws Throwable {
        MethodHandles.Lookup lookup = MethodHandles.lookup();
        MethodType type = MethodType.methodType(int.class, CrossPackage.class);
        MethodHandle original = lookup.findVirtual(CrossPackage.class, "getX", MethodType.methodType(int.class));
        MethodHandle linked = SymbolicCall.bootstrap(lookup, "getX", type, original, "probe/mod/CrossPackage")
                .dynamicInvoker().asType(type);
        return (int) linked.invokeExact(new CrossPackage());
    }
}
