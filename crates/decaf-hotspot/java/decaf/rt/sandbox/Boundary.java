package decaf.rt.sandbox;

import decaf.rt.Bridge;
import decaf.rt.ModClassLoader;
import java.io.OutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import decaf.rt.sandbox.Policy.Action;
import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.AccessibleObject;
import java.lang.reflect.Array;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Member;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Queue;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;

/** Links only rewritten sites. Ordinary mod invocations never enter this class. */
public final class Boundary {
    private static final MethodHandle DISPATCH;

    static {
        try {
            DISPATCH = MethodHandles.lookup().findVirtual(Site.class, "invoke",
                    MethodType.methodType(Object.class, Object[].class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    private Boundary() {}

    static native void count(String owner, String name, String desc);
    private static native void writeConsole(String text);

    private static byte[] vfsClass() throws java.io.IOException {
        try (var stream = Boundary.class.getResourceAsStream("VfsCalls.class")) {
            return Objects.requireNonNull(stream).readAllBytes();
        }
    }

    private static final ThreadLocal<PrintStream[]> CONSOLES = ThreadLocal.withInitial(
            () -> new PrintStream[] { newConsole(), newConsole() });

    private static PrintStream newConsole() {
        return new PrintStream(new OutputStream() {
            @Override public void write(int b) { write(new byte[] {(byte) b}, 0, 1); }
            @Override public void write(byte[] bytes, int offset, int length) {
                writeConsole(new String(bytes, offset, length, StandardCharsets.UTF_8));
            }
        }, false, StandardCharsets.UTF_8);
    }

    public static PrintStream console(boolean error) {
        return CONSOLES.get()[error ? 1 : 0];
    }
    static native Object model(String owner, String name, String desc, String[] args);

    public static CallSite link(MethodHandles.Lookup caller, String ignored, MethodType type,
            String owner, String name, String desc, int action, int isStatic) throws ReflectiveOperationException {
        Action plan = Action.values()[action];
        MethodHandle original = null;
        if (plan == Action.GUARD) {
            Class<?> declaring = isStatic == 0 ? type.parameterType(0)
                    : Class.forName(owner.replace('/', '.'), false, caller.lookupClass().getClassLoader());
            MethodType memberType = MethodType.fromMethodDescriptorString(desc, declaring.getClassLoader());
            original = isStatic == 0 ? caller.findVirtual(declaring, name, memberType)
                    : caller.findStatic(declaring, name, memberType);
            original = original.asFixedArity();
        }
        Site site = new Site(caller.lookupClass(), owner, name, desc, plan, isStatic != 0, original, type.returnType());
        return new ConstantCallSite(DISPATCH.bindTo(site).asCollector(Object[].class, type.parameterCount()).asType(type));
    }

    private record Site(Class<?> caller, String owner, String name, String desc, Action plan,
            boolean isStatic, MethodHandle original, Class<?> result) {
        Object invoke(Object[] args) throws Throwable {
            if (!isStatic) Objects.requireNonNull(args[0]);
            return switch (plan) {
                case COUNT -> counted(owner, name, desc, result);
                case REFUSE -> throw Bridge.refuse(owner + "#" + name + desc);
                case MODEL -> Models.invoke(owner, name, desc, args);
                case GUARD -> guarded(args);
                case PASS -> throw new AssertionError("unclassified sandbox site");
            };
        }

        private Object guarded(Object[] args) throws Throwable {
            Object receiver = isStatic ? null : args[0];
            if (receiver instanceof AccessibleObject && receiver instanceof Member member) {
                if (name.equals("setAccessible") || name.equals("trySetAccessible")) {
                    if (name.equals("trySetAccessible") || Boolean.TRUE.equals(args[1])) requireLocal(member.getDeclaringClass());
                } else {
                    Action target = memberAction(member);
                    // Decaf resolves the reflection member but counts Method.invoke for
                    // this JDK call. Never resolve a real process entry point.
                    if (member.getDeclaringClass() == Runtime.class && member.getName().equals("exec")) {
                        return counted(owner, name, desc, result);
                    }
                    if (target != Action.PASS || shim(member.getDeclaringClass())) throw Bridge.refuse(memberKey(member));
                    if (member instanceof Method method && !Modifier.isStatic(method.getModifiers()) && args[1] != null
                            && action(args[1].getClass(), method.getName(), descriptor(method)) != Action.PASS) {
                        throw Bridge.refuse(memberKey(member));
                    }
                }
            } else if (isStatic && owner.startsWith("java/lang/reflect/") && name.equals("setAccessible")) {
                if (Boolean.TRUE.equals(args[1])) {
                    for (AccessibleObject target : (AccessibleObject[]) args[0]) {
                        requireLocal(((Member) target).getDeclaringClass());
                    }
                }
            } else if (receiver instanceof MethodHandles.Lookup) {
                if (args[1] instanceof Member target) {
                    if (memberAction(target) != Action.PASS || shim(target.getDeclaringClass())) {
                        throw Bridge.refuse(memberKey(target));
                    }
                } else {
                    Class<?> target = args[1] instanceof Class<?> cls ? cls : args[1].getClass();
                    String member = name.equals("findConstructor") ? "<init>" :
                            args.length > 2 && args[2] instanceof String text ? text : "";
                    String type = "";
                    for (Object arg : args) {
                        if (arg instanceof MethodType mt) type = mt.toMethodDescriptorString();
                    }
                    if (name.equals("findVirtual") && target == Runtime.class && member.equals("exec")) {
                        throw new NoSuchMethodException("no such method: java.lang.Runtime.exec");
                    }
                    if (action(target, member, type) != Action.PASS || shim(target)) {
                        throw Bridge.refuse(internal(target) + "#" + member + type);
                    }
                }
            } else if (isStatic && owner.equals("java/lang/invoke/MethodHandles")) {
                requireLocal((Class<?>) args[0]);
            } else if (receiver instanceof Class<?> target && name.equals("newInstance")) {
                if (action(target, "<init>", "()V") != Action.PASS || shim(target)) {
                    throw Bridge.refuse(internal(target) + "#<init>()V");
                }
            } else if (receiver instanceof Executor || receiver instanceof ThreadFactory ||
                    receiver instanceof java.net.http.HttpClient || receiver instanceof java.net.http.HttpClient.Builder) {
                if (receiver.getClass() == ThreadPoolExecutor.class) {
                    // JDK construction validates the parameters but creates no workers.
                    // Work through the Executor interface uses the interpreter's inline rule.
                    args[0] = InlineExecutor.forPool((ThreadPoolExecutor) receiver);
                } else if (!Models.isLocalModel(receiver) && receiver.getClass().getClassLoader() != caller.getClassLoader()) {
                    return counted(owner, name, desc, result);
                }
            }
            return original.invokeWithArguments(args);
        }

        private boolean shim(Class<?> type) {
            return caller.getClassLoader() instanceof ModClassLoader loader && loader.isShim(internal(type));
        }

        private void requireLocal(Class<?> target) {
            if (target.getClassLoader() != caller.getClassLoader() ||
                    Policy.direct(internal(target), "", "") != Action.PASS) {
                throw Bridge.refuse(owner + "#" + name + desc);
            }
        }
    }

    private static Action memberAction(Member m) {
        String name = m instanceof Constructor<?> ? "<init>" : m.getName();
        return action(m.getDeclaringClass(), name, descriptor(m));
    }

    private static String memberKey(Member m) {
        return internal(m.getDeclaringClass()) + "#" + (m instanceof Constructor<?> ? "<init>" : m.getName())
                + descriptor(m);
    }

    private static String descriptor(Member m) {
        return switch (m) {
            case Method method -> MethodType.methodType(method.getReturnType(), method.getParameterTypes()).descriptorString();
            case Constructor<?> constructor -> MethodType.methodType(void.class, constructor.getParameterTypes()).descriptorString();
            case Field field -> field.getType().descriptorString();
            default -> throw new AssertionError("unknown reflection member");
        };
    }

    private static Action action(Class<?> owner, String member, String descriptor) {
        if (owner == null) return Action.PASS;
        Action a = Policy.direct(internal(owner), member, descriptor);
        if (a != Action.PASS || member.equals("<init>")) return a;
        for (Class<?> iface : owner.getInterfaces()) {
            a = action(iface, member, descriptor);
            if (a != Action.PASS) return a;
        }
        return action(owner.getSuperclass(), member, descriptor);
    }

    private static String internal(Class<?> type) {
        return type.getName().replace('.', '/');
    }

    static Object counted(String owner, String name, String desc, Class<?> result) {
        count(owner, name, desc);
        if (result.isArray()) return Array.newInstance(result.getComponentType(), 0);
        if (result == List.class || result == Iterable.class || result == java.util.Collection.class
                || result == ArrayList.class) return new ArrayList<>();
        if (result == Set.class || result == HashSet.class) return new HashSet<>();
        if (result == Map.class || result == HashMap.class) return new HashMap<>();
        if (result == Queue.class || result == java.util.Deque.class) return new ArrayDeque<>();
        if (result == boolean.class) return false;
        if (result == char.class) return (char) 0;
        if (result == byte.class) return (byte) 0;
        if (result == short.class) return (short) 0;
        if (result == int.class) return 0;
        if (result == long.class) return 0L;
        if (result == float.class) return 0F;
        if (result == double.class) return 0D;
        return null;
    }
}
