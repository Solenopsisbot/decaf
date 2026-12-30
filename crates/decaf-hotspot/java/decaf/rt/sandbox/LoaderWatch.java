package decaf.rt.sandbox;

import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.Set;

import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_void;

/**
 * Which operands of a mod's call into code that is not a mod's can be the mod loader, or its
 * class. Decaf's loader is not Knot's, and nothing here knows what such code reads of it, so the
 * value is looked at before the call runs and the call is counted if it is the loader
 * ({@link RealLoads#seen}). No list of members decides what is counted: only {@link #exact} lists
 * members, and those are the ones that are not.
 */
final class LoaderWatch {
    private LoaderWatch() {}

    private static final ClassDesc REAL_LOADS = ClassDesc.of("decaf.rt.sandbox.RealLoads");
    private static final MethodTypeDesc SEEN = MethodTypeDesc.of(CD_void, CD_Object, CD_String);
    private static final MethodTypeDesc SEEN_BY = MethodTypeDesc.of(CD_void, CD_Object, CD_Object, CD_String);
    private static final MethodTypeDesc INVOKED = MethodTypeDesc.of(CD_void,
            ClassDesc.of("java.lang.reflect.Method"), CD_Object, CD_Object.arrayType());

    /** {@code Method.invoke}, whose member says at run time what is handed to what. */
    private static boolean reflective(String owner, String name) {
        return owner.equals("java/lang/reflect/Method") && name.equals("invoke");
    }

    /** The types the mod loader, or its class, is an instance of. */
    private static final Set<String> HOLDS = Set.of("java/lang/Object", "java/lang/ClassLoader",
            "java/security/SecureClassLoader", Policy.KNOT_SUPERCLASS, "java/lang/Class",
            "java/lang/reflect/AnnotatedElement", "java/lang/reflect/Type",
            "java/lang/reflect/GenericDeclaration", "java/io/Serializable", "java/lang/constant/Constable",
            "java/lang/invoke/TypeDescriptor", "java/lang/invoke/TypeDescriptor$OfField");

    /**
     * JDK types that only store, hand back, compare and hash what they are given. Exact names: the
     * field updaters beside {@code AtomicReference} inspect the class they are given.
     */
    private static final Set<String> OPAQUE = Set.of("java/util/Collection", "java/util/SequencedCollection",
            "java/util/List", "java/util/Set", "java/util/Map", "java/util/Map$Entry", "java/util/Queue",
            "java/util/Deque", "java/util/Iterator", "java/util/ArrayList", "java/util/LinkedList",
            "java/util/ArrayDeque", "java/util/HashSet", "java/util/LinkedHashSet", "java/util/TreeSet",
            "java/util/HashMap", "java/util/LinkedHashMap", "java/util/IdentityHashMap",
            "java/util/WeakHashMap", "java/util/TreeMap", "java/util/Optional", "java/util/Arrays",
            "java/util/Collections", "java/util/concurrent/ConcurrentHashMap",
            "java/util/concurrent/ConcurrentMap", "java/util/concurrent/CopyOnWriteArrayList",
            "java/util/concurrent/CopyOnWriteArraySet", "java/util/concurrent/ConcurrentLinkedQueue",
            "java/util/concurrent/ConcurrentLinkedDeque", "java/util/concurrent/LinkedBlockingQueue",
            "java/util/concurrent/atomic/AtomicReference", "java/util/concurrent/atomic/AtomicReferenceArray",
            "java/lang/ref/Reference", "java/lang/ref/WeakReference", "java/lang/ref/SoftReference",
            "java/lang/ref/PhantomReference", "java/lang/ThreadLocal", "java/lang/InheritableThreadLocal",
            "java/util/stream/Stream");

    /**
     * Libraries that read the fields of an object they are given: what the object holds is handed
     * to them too.
     */
    static boolean readsFields(String owner) {
        return owner.startsWith("com/google/gson/") || owner.startsWith("org/apache/commons/lang3/builder/")
                || owner.startsWith("org/apache/commons/lang3/reflect/")
                || owner.startsWith("com/electronwill/nightconfig/core/conversion/")
                || owner.startsWith("com/electronwill/nightconfig/core/serde/")
                || owner.equals("java/io/ObjectOutputStream");
    }

    /**
     * Members whose answer, given Decaf's loader, is the one Knot's gives, or whose difference is
     * handled elsewhere: {@link Policy#loaderState}, the Class members ({@link RealLoads#loaderShape})
     * and the loader's resources ({@code docs/hotspot/fabric.md}, "Not covered").
     */
    static boolean exact(String owner, String name) {
        if (OPAQUE.contains(owner)) return true;
        return switch (owner) {
            case "java/lang/Object", "java/util/Objects", "java/lang/invoke/MethodType" -> true;
            case "java/lang/String" -> name.equals("valueOf") || name.equals("format")
                    || name.equals("formatted") || name.equals("join");
            case "java/lang/StringBuilder", "java/lang/StringBuffer" -> name.equals("append") || name.equals("insert");
            case "java/lang/System" -> name.equals("identityHashCode") || name.equals("arraycopy");
            case "java/io/PrintStream", "java/io/PrintWriter" -> name.equals("print") || name.equals("println")
                    || name.equals("printf") || name.equals("format") || name.equals("append");
            case "java/lang/ClassLoader", "java/security/SecureClassLoader", Policy.KNOT_SUPERCLASS -> switch (name) {
                case "<init>", "loadClass", "getName", "toString", "equals", "hashCode", "getParent",
                        "getUnnamedModule", "isRegisteredAsParallelCapable", "getResource", "getResources",
                        "getResourceAsStream", "resources", "getSystemClassLoader", "getPlatformClassLoader",
                        "getSystemResource", "getSystemResources", "getSystemResourceAsStream" -> true;
                default -> Policy.loaderState("java/lang/ClassLoader", name);
            };
            case "java/lang/Class" -> name.equals("forName") || name.equals("isInstance")
                    || name.equals("isAssignableFrom") || name.equals("cast") || name.equals("asSubclass");
            case "java/lang/Thread" -> name.equals("setContextClassLoader") || name.equals("holdsLock");
            case "java/lang/reflect/Proxy" -> name.equals("newProxyInstance") || name.equals("getProxyClass");
            case "java/util/ServiceLoader" -> name.equals("load");
            case "org/objectweb/asm/tree/analysis/SimpleVerifier" -> name.equals("setClassLoader");
            case "org/slf4j/Logger", "org/apache/logging/log4j/Logger", "java/util/logging/Logger" -> switch (name) {
                case "trace", "debug", "info", "warn", "error", "fatal", "log", "printf" -> true;
                default -> false;
            };
            default -> false;
        };
    }

    /**
     * The operands of a call of {@code owner#name} that may be the loader: index 0 the receiver,
     * index {@code p + 1} parameter {@code p}. Null when none can, or the member is exact.
     * {@code owner} is the class that declares the member, which is not a mod's.
     */
    static boolean[] operands(String owner, String name, String descriptor, boolean isStatic) {
        if (exact(owner, name)) return null;
        MethodTypeDesc type = MethodTypeDesc.ofDescriptor(descriptor);
        boolean reads = readsFields(owner);
        boolean[] watch = new boolean[type.parameterCount() + 1];
        boolean any = false;
        // A constructor's receiver is not an object yet. A Class receiver is the boundary's.
        if (!isStatic && !name.equals("<init>") && HOLDS.contains(owner) && !owner.equals("java/lang/Class")
                && !(typeView(owner) && Policy.serviceClassExact(name))) {
            watch[0] = any = true;
        }
        for (int p = 0; p < type.parameterCount(); p++) {
            String parameter = type.parameterType(p).descriptorString();
            String element = parameter.substring(parameter.lastIndexOf('[') + 1);
            if (element.length() < 2) continue;
            element = element.substring(1, element.length() - 1);
            if (!HOLDS.contains(element) && !reads) continue;
            // A library's lookup of a class by name asks the loader what `loadClass` answers.
            if (element.equals("java/lang/ClassLoader") && LibraryPolicy.classLookup(owner, name, descriptor)) continue;
            watch[p + 1] = any = true;
        }
        return any ? watch : null;
    }

    /** The views a {@code Class} has besides its own, whose members answer as its members do. */
    private static boolean typeView(String owner) {
        return owner.equals("java/lang/reflect/Type") || owner.equals("java/lang/reflect/AnnotatedElement")
                || owner.equals("java/lang/reflect/GenericDeclaration");
    }

    /**
     * Look at {@code value}, on the stack, for the call {@code key}; the stack is unchanged.
     * {@code receiver} is the local that holds what a virtual or interface call dispatches on, or
     * -1: where that runs a mod's own code, nothing is handed out ({@link RealLoads#seenBy}).
     * {@code counted}: the call is counted or refused and does not run here, so only what follows
     * it is marked ({@link RealLoads#seenCounted}).
     */
    private static void look(CodeBuilder code, String owner, String key, int receiver, boolean counted) {
        String look = (counted ? "seenCounted" : "seen") + (readsFields(owner) ? "Inside" : "");
        code.dup();
        if (receiver < 0 || counted) code.ldc(key).invokestatic(REAL_LOADS, look, SEEN);
        else code.aload(receiver).ldc(key).invokestatic(REAL_LOADS, look + "By", SEEN_BY);
    }

    /** With the operands of {@code call} on the stack, look at those {@code watch} names. */
    static void check(CodeBuilder code, InvokeInstruction call, String owner, boolean[] watch, boolean counted) {
        String key = owner + "#" + call.name().stringValue() + call.type().stringValue();
        MethodTypeDesc type = call.typeSymbol();
        if (reflective(owner, call.name().stringValue())) {
            int arguments = code.allocateLocal(TypeKind.REFERENCE);
            int target = code.allocateLocal(TypeKind.REFERENCE);
            code.astore(arguments).astore(target).dup().aload(target).aload(arguments)
                    .invokestatic(REAL_LOADS, "invoked", INVOKED).aload(target).aload(arguments);
            return;
        }
        int count = type.parameterCount();
        boolean dispatched = call.opcode() == Opcode.INVOKEVIRTUAL || call.opcode() == Opcode.INVOKEINTERFACE;
        // The deepest operand looked at; what lies above it waits in locals. A dispatched call's
        // receiver is read for its parameters too.
        int first = 0;
        while (!dispatched && !watch[first]) first++;
        int[] slots = new int[count];
        for (int p = count - 1; p >= first; p--) {
            TypeKind kind = TypeKind.from(type.parameterType(p));
            slots[p] = code.allocateLocal(kind);
            code.storeLocal(kind, slots[p]);
        }
        int receiver = -1;
        if (dispatched) {
            receiver = code.allocateLocal(TypeKind.REFERENCE);
            code.dup().astore(receiver);
        }
        if (watch[first]) look(code, owner, key, -1, counted);
        for (int p = first; p < count; p++) {
            code.loadLocal(TypeKind.from(type.parameterType(p)), slots[p]);
            if (watch[p + 1]) look(code, owner, key, receiver, counted);
        }
    }

    /** A forwarder's parameters are the call's operands: look at those {@code watch} names. */
    static void checkParameters(CodeBuilder code, MethodTypeDesc forwarder, String owner, String key,
            boolean isStatic, boolean dispatched, boolean[] watch, boolean counted) {
        if (reflective(owner, key.substring(owner.length() + 1, key.indexOf('(')))) {
            for (int p = 0; p < 3; p++) code.aload(code.parameterSlot(p));
            code.invokestatic(REAL_LOADS, "invoked", INVOKED);
            return;
        }
        int base = isStatic ? 1 : 0;
        for (int p = 0; p < forwarder.parameterCount(); p++) {
            int operand = base + p;
            if (operand >= watch.length || !watch[operand]) continue;
            code.loadLocal(TypeKind.from(forwarder.parameterType(p)), code.parameterSlot(p));
            look(code, owner, key, dispatched && operand != 0 ? code.parameterSlot(0) : -1, counted);
            code.pop();
        }
    }
}
