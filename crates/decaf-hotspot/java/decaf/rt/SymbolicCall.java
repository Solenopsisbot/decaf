package decaf.rt;

import java.lang.invoke.*;

/** Carry the constant-pool owner across JVM resolution of an inherited call. */
public final class SymbolicCall {
    private static final ScopedValue<String> OWNER = ScopedValue.newInstance();
    private static final StackWalker WALKER = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    public static CallSite bootstrap(MethodHandles.Lookup lookup, String name, MethodType type,
                                     MethodHandle original, String owner) throws ReflectiveOperationException {
        MethodHandle invoke = MethodHandles.lookup().findStatic(SymbolicCall.class, "invoke",
                MethodType.methodType(Object.class, MethodHandle.class, String.class, Object[].class));
        return new ConstantCallSite(MethodHandles.insertArguments(invoke, 0, original.asFixedArity(), owner)
                .asCollector(Object[].class, type.parameterCount()).asType(type));
    }

    private static Object invoke(MethodHandle target, String owner, Object[] args) throws Throwable {
        return ScopedValue.where(OWNER, owner).call(() -> forward(target, args));
    }

    private static Object forward(MethodHandle target, Object[] args) throws Throwable {
        return target.invokeWithArguments(args);
    }

    /** A mod override or a class initializer may make its own call while the binding is live.
     * Only the shim entered directly by our original JVM instruction inherits its owner. */
    public static int route(int declared) {
        if (!OWNER.isBound()) return declared;
        boolean direct = WALKER.walk(frames -> frames.skip(2)
                .dropWhile(f -> f.getDeclaringClass() == MethodHandle.class)
                .findFirst().filter(f -> f.getDeclaringClass() == SymbolicCall.class
                        && f.getMethodName().equals("forward")).isPresent());
        return direct ? Bridge.alias(declared, OWNER.get()) : declared;
    }
}
