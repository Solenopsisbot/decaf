package decaf.rt;

import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandleInfo;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.invoke.MethodHandles.Lookup;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Carries the constant-pool owner across JVM resolution of an inherited call.
 *
 * <p>The mod loader rewrites an instruction whose symbolic owner is not the class that
 * declares the resolved shim method into an {@code invokedynamic} bootstrapped here.
 * At link time the bootstrap resolves the alias route once ({@link Bridge#alias}) and
 * bakes it into the call site. Per call, the adapter parks that alias in a thread-local
 * slot for the few instructions between itself and the shim stub, and {@link #route}
 * takes it back. The stub is the generated one, unchanged: it still asks for its route
 * by its declaration's ID, so the executed shim code and its route IDs are the
 * generated ones.
 *
 * <p>The parking window is exact. It spans only the original method handle's dispatch
 * and the stub's first instruction:
 *
 * <ul>
 *   <li>A receiver whose class overrides the method never opens the window. The override
 *       runs mod code, and its own {@code super} call reaches the stub directly with the
 *       declaring class as its symbolic owner.
 *   <li>A static call initializes the declaring class before the window opens, which is
 *       when the original instruction would have initialized it.
 *   <li>The slot is cleared on return and on a thrown exception, and a stub only takes a
 *       parked alias that names its own declaration.
 * </ul>
 *
 * <p>{@link #legacy} is the adapter that scopes the owner to the whole call and inspects
 * the stack. It serves a runtime without the route table (a recording transport) and a
 * member whose inheritance cannot be judged.
 */
public final class SymbolicCall {
    private SymbolicCall() {}

    /** The alias parked for the stub the adapter is about to enter. */
    private record Alias(int declared, int alias) {}

    private static final ThreadLocal<Alias> PARKED = new ThreadLocal<>();
    /** Dispatch-thread parked slot; avoids {@link ThreadLocal#get} on the single dispatch thread. */
    private static Alias dispatchParked;

    /** Called by {@link Bridge} when binding or clearing the dispatch thread. */
    static void clearDispatch() {
        dispatchParked = null;
    }

    /** Whether an alias is parked on this thread; the bridge fixture checks it. */
    static boolean parked() {
        return Bridge.isDispatchThread() ? dispatchParked != null : PARKED.get() != null;
    }

    /** The adapter the most recent bootstrap produced: {@code linked}, or why not. */
    static volatile String lastLink = "none";

    public static CallSite bootstrap(Lookup lookup, String name, MethodType type,
                                     MethodHandle original, String owner) {
        try {
            CallSite site = new ConstantCallSite(linked(lookup, name, type, original, owner));
            lastLink = "linked";
            return site;
        } catch (Throwable noLinkedAdapter) {
            lastLink = "legacy: " + noLinkedAdapter;
            try {
                return legacy(name, type, original, owner);
            } catch (ReflectiveOperationException brokenHandle) {
                throw new BootstrapMethodError(brokenHandle);
            }
        }
    }

    /** The class or interface whose declaration of the method a call on `owner` selects. */
    private static Class<?> declaring(Class<?> owner, String name, Class<?>[] parameters)
            throws NoSuchMethodException {
        try {
            return owner.getMethod(name, parameters).getDeclaringClass();
        } catch (NoSuchMethodException notPublic) {
            for (Class<?> at = owner; at != null; at = at.getSuperclass()) {
                try {
                    return at.getDeclaredMethod(name, parameters).getDeclaringClass();
                } catch (NoSuchMethodException declaredHigher) {
                    // Keep looking up the chain.
                }
            }
            throw notPublic;
        }
    }

    /** The call site's target: the original handle, with the alias parked around it. */
    private static MethodHandle linked(Lookup lookup, String name, MethodType type,
                                       MethodHandle original, String owner) throws Throwable {
        MethodHandleInfo info = lookup.revealDirect(original);
        int kind = info.getReferenceKind();
        boolean virtual = kind == MethodHandleInfo.REF_invokeVirtual
                || kind == MethodHandleInfo.REF_invokeInterface;
        // The stub that answers is the one in the class that declares the method the
        // call selects. For an interface method inherited through a class, the resolved
        // handle names the symbolic class instead, so a virtual call is looked up on
        // the receiver's declared type, as the JVM selects it.
        Class<?> selectedOn = virtual ? type.parameterType(0) : info.getDeclaringClass();
        Class<?> declaring = declaring(selectedOn, info.getName(), info.getMethodType().parameterArray());
        String declaringName = declaring.getName().replace('.', '/');
        // The mod named the declaring class itself, so the alias would be the stub's own route
        // and parking it changes nothing: the call is the JVM's. Asking the bridge would only
        // refuse the first call from a mod thread, and leave dispatch the legacy adapter there.
        if (virtual && declaringName.equals(owner)) return original.asType(type);
        int declared = Bridge.declaredRoute(declaringName, info.getName(),
                info.getMethodType().toMethodDescriptorString());
        int alias = Bridge.alias(declared, owner);
        MethodHandle target = original.asType(type);
        if (kind == MethodHandleInfo.REF_invokeStatic) {
            Class.forName(declaring.getName(), true, declaring.getClassLoader());
        }
        if (virtual) {
            MethodHandle inherits = MethodHandles.insertArguments(INHERITS, 0,
                            new Inheritance(name, info.getMethodType().parameterArray(), declaring))
                    .asType(MethodType.methodType(boolean.class, type.parameterType(0)));
            target = MethodHandles.guardWithTest(inherits, parked(target, declared, alias), target);
        } else {
            target = parked(target, declared, alias);
        }
        return target;
    }

    /** Park the alias, run {@code target}, and clear the slot on either exit. */
    private static MethodHandle parked(MethodHandle target, int declared, int alias) throws Throwable {
        MethodType type = target.type();
        // begin(args) parks the alias before the call. Its answer is a placeholder the
        // body drops, so the call keeps the target's arguments where they are.
        MethodHandle begin = MethodHandles.dropArguments(
                MethodHandles.insertArguments(BEGIN, 0, new Alias(declared, alias)), 0,
                type.parameterList());
        MethodHandle body = MethodHandles.foldArguments(
                MethodHandles.dropArguments(target, 0, Alias.class), begin);
        Class<?> result = type.returnType();
        if (result == void.class) {
            // Nothing to pass along: tryFinally's cleanup sees both exits.
            return MethodHandles.tryFinally(body,
                    MethodHandles.dropArguments(CLEAR_VOID, 0, type.parameterList()));
        }
        // A normal return passes through a filter; a thrown one meets a handler that
        // clears the slot and rethrows the same exception. The handler keeps the
        // call's arguments after the cleared throwable, as foldArguments requires.
        List<Class<?>> handlerParameters = new ArrayList<>();
        handlerParameters.add(Throwable.class);
        handlerParameters.addAll(type.parameterList());
        MethodHandle rethrow = MethodHandles.dropArguments(
                MethodHandles.throwException(result, Throwable.class), 1, handlerParameters);
        MethodHandle handler = MethodHandles.foldArguments(rethrow, CLEAR_THROWN);
        return MethodHandles.catchException(MethodHandles.filterReturnValue(body, clear(result)),
                Throwable.class, handler);
    }

    private static MethodHandle clear(Class<?> result) throws Throwable {
        Lookup own = MethodHandles.lookup();
        String name = switch (result.getTypeName()) {
            case "int" -> "clearInt";
            case "long" -> "clearLong";
            case "float" -> "clearFloat";
            case "double" -> "clearDouble";
            default -> null;
        };
        if (name == null) {
            return own.findStatic(SymbolicCall.class, "clearObject",
                    MethodType.methodType(Object.class, Object.class)).asType(MethodType.methodType(result, result));
        }
        return own.findStatic(SymbolicCall.class, name, MethodType.methodType(result, result));
    }

    // ---- the parked slot --------------------------------------------------------------------

    private static Alias begin(Alias next) {
        if (Bridge.isDispatchThread()) {
            Alias previous = dispatchParked;
            dispatchParked = next;
            return previous;
        }
        Alias previous = PARKED.get();
        PARKED.set(next);
        return previous;
    }

    private static void clearParked() {
        if (Bridge.isDispatchThread()) {
            dispatchParked = null;
        } else {
            PARKED.set(null);
        }
    }

    private static Object clearObject(Object value) {
        clearParked();
        return value;
    }

    private static int clearInt(int value) {
        clearParked();
        return value;
    }

    private static long clearLong(long value) {
        clearParked();
        return value;
    }

    private static float clearFloat(float value) {
        clearParked();
        return value;
    }

    private static double clearDouble(double value) {
        clearParked();
        return value;
    }

    private static void clearVoid() {
        clearParked();
    }

    private static Throwable clearThrown(Throwable thrown) {
        clearParked();
        return thrown;
    }

    /**
     * The route a shim stub should call. A stub entered directly from an adapter takes
     * the alias parked for its own declaration; any other stub keeps the declared route.
     */
    public static int route(int declared) {
        if (Bridge.isDispatchThread()) {
            Alias parked = dispatchParked;
            if (parked != null && parked.declared() == declared) {
                dispatchParked = null;
                return parked.alias();
            }
        } else {
            Alias parked = PARKED.get();
            if (parked != null && parked.declared() == declared) {
                PARKED.set(null);
                return parked.alias();
            }
        }
        if (LEGACY_ACTIVE.get() != 0 && LEGACY_OWNER.isBound()) return legacyAlias(declared);
        return declared;
    }

    /** Whether each receiver class inherits the method from the declaring class as it is. */
    private static final class Inheritance {
        private final String name;
        private final Class<?>[] parameters;
        private final Class<?> declaring;
        private Class<?> seen;
        private boolean inherited;

        Inheritance(String name, Class<?>[] parameters, Class<?> declaring) {
            this.name = name;
            this.parameters = parameters;
            this.declaring = declaring;
        }

        boolean of(Object receiver) {
            // A null receiver is not ours to judge: the original handle fails on it where
            // the JVM would, and no alias is parked.
            if (receiver == null) {
                return false;
            }
            Class<?> clazz = receiver.getClass();
            if (clazz != seen) {
                seen = clazz;
                inherited = inherits(clazz);
            }
            return inherited;
        }

        private boolean inherits(Class<?> clazz) {
            try {
                // The method a virtual call on `clazz` selects, found the way linking
                // finds the declaration: public or not. `getMethod` alone misses a
                // protected method, and left an inherited `Entity.setSharedFlag`
                // counted under its declaring class instead of the owner the mod named.
                return declaring(clazz, name, parameters) == declaring;
            } catch (NoSuchMethodException notDeclared) {
                return false;
            }
        }
    }

    // ---- method handles ---------------------------------------------------------------------

    private static final MethodHandle INHERITS;
    private static final MethodHandle BEGIN;
    private static final MethodHandle CLEAR_THROWN;
    private static final MethodHandle CLEAR_VOID;

    static {
        try {
            Lookup own = MethodHandles.lookup();
            INHERITS = own.findStatic(SymbolicCall.class, "inherits",
                    MethodType.methodType(boolean.class, Inheritance.class, Object.class));
            BEGIN = own.findStatic(SymbolicCall.class, "begin",
                    MethodType.methodType(Alias.class, Alias.class));
            CLEAR_THROWN = own.findStatic(SymbolicCall.class, "clearThrown",
                    MethodType.methodType(Throwable.class, Throwable.class));
            CLEAR_VOID = own.findStatic(SymbolicCall.class, "clearVoid", MethodType.methodType(void.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private static boolean inherits(Inheritance site, Object receiver) {
        return site.of(receiver);
    }

    // ---- the legacy adapter -----------------------------------------------------------------

    private static final ScopedValue<String> LEGACY_OWNER = ScopedValue.newInstance();
    /** Active count of {@link #legacyInvoke} frames; avoids {@link ScopedValue#isBound} on the fast path. */
    private static final AtomicInteger LEGACY_ACTIVE = new AtomicInteger();
    private static final StackWalker WALKER = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    static CallSite legacy(String name, MethodType type, MethodHandle original, String owner)
            throws ReflectiveOperationException {
        MethodHandle invoke = MethodHandles.lookup().findStatic(SymbolicCall.class, "legacyInvoke",
                MethodType.methodType(Object.class, MethodHandle.class, String.class, Object[].class));
        return new ConstantCallSite(MethodHandles.insertArguments(invoke, 0, original.asFixedArity(), owner)
                .asCollector(Object[].class, type.parameterCount()).asType(type));
    }

    private static Object legacyInvoke(MethodHandle target, String owner, Object[] args) throws Throwable {
        LEGACY_ACTIVE.incrementAndGet();
        try {
            return ScopedValue.where(LEGACY_OWNER, owner).call(() -> forward(target, args));
        } finally {
            LEGACY_ACTIVE.decrementAndGet();
        }
    }

    private static Object forward(MethodHandle target, Object[] args) throws Throwable {
        return target.invokeWithArguments(args);
    }

    private static int legacyAlias(int declared) {
        // A mod override or a class initializer may make its own call while the binding is
        // live. Only the shim entered directly by our original JVM instruction inherits it:
        // past this adapter's own frames and the stub's frame, nothing but MethodHandle
        // plumbing may lie between the stub and the call that started the window.
        boolean direct = WALKER.walk(frames -> {
            Iterator<StackWalker.StackFrame> seen = frames.iterator();
            while (seen.hasNext() && seen.next().getDeclaringClass() == SymbolicCall.class) {
                // The walk's caller, this method and route().
            }
            // The frame that ended the loop above is the stub's.
            while (seen.hasNext()) {
                StackWalker.StackFrame frame = seen.next();
                if (frame.getDeclaringClass() != MethodHandle.class) {
                    return frame.getDeclaringClass() == SymbolicCall.class
                            && frame.getMethodName().equals("forward");
                }
            }
            return false;
        });
        return direct ? Bridge.alias(declared, LEGACY_OWNER.get()) : declared;
    }
}
