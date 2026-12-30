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
    private static final MethodTypeDesc SEEN2_BY = MethodTypeDesc.of(CD_void, CD_Object, CD_Object, CD_Object, CD_String);
    private static final MethodTypeDesc SEEN3_BY = MethodTypeDesc.of(CD_void,
            CD_Object, CD_Object, CD_Object, CD_Object, CD_String);
    private static final MethodTypeDesc SEEN4_BY = MethodTypeDesc.of(CD_void,
            CD_Object, CD_Object, CD_Object, CD_Object, CD_Object, CD_String);
    private static final MethodTypeDesc INVOKED = MethodTypeDesc.of(CD_void,
            ClassDesc.of("java.lang.reflect.Method"), CD_Object, CD_Object.arrayType());
    private static final MethodTypeDesc CONSTRUCTED = MethodTypeDesc.of(CD_void,
            ClassDesc.of("java.lang.reflect.Constructor"), CD_Object.arrayType());

    /** {@code Method.invoke}, whose member says at run time what is handed to what. */
    private static boolean reflective(String owner, String name) {
        return owner.equals("java/lang/reflect/Method") && name.equals("invoke");
    }

    /** {@code Constructor.newInstance}, whose declaring class says whether fields are read. */
    private static boolean reflectiveConstructor(String owner, String name) {
        return owner.equals("java/lang/reflect/Constructor") && name.equals("newInstance");
    }

    /** The types the mod loader, or its class, or a {@code Type}/{@code MethodType} naming it, is an instance of. */
    private static final Set<String> HOLDS = Set.of("java/lang/Object", "java/lang/ClassLoader",
            "java/security/SecureClassLoader", Policy.KNOT_SUPERCLASS, "java/lang/Class",
            "java/lang/reflect/AnnotatedElement", "java/lang/reflect/Type",
            "java/lang/reflect/ParameterizedType", "java/lang/reflect/GenericArrayType",
            "java/lang/reflect/WildcardType", "java/lang/reflect/TypeVariable",
            "java/lang/reflect/GenericDeclaration", "java/io/Serializable", "java/lang/constant/Constable",
            "java/lang/invoke/TypeDescriptor", "java/lang/invoke/TypeDescriptor$OfField",
            "java/lang/invoke/TypeDescriptor$OfMethod", "java/lang/invoke/MethodType");

    /**
     * Libraries that read the fields of an object they are given: what the object holds is handed
     * to them too. JSON AST nodes, parsers and character streams do not reflect on Java fields.
     */
    static boolean readsFields(String owner) {
        return (owner.startsWith("com/google/gson/") && !owner.startsWith("com/google/gson/stream/")
                        && !jsonAstType(owner))
                || owner.startsWith("org/apache/commons/lang3/builder/")
                || owner.startsWith("org/apache/commons/lang3/reflect/")
                || owner.equals("com/google/common/reflect/Invokable")
                || owner.startsWith("com/electronwill/nightconfig/core/conversion/")
                || owner.startsWith("com/electronwill/nightconfig/core/serde/")
                || owner.equals("java/io/ObjectOutputStream");
    }

    /** Gson JSON AST classes (not reflective field readers themselves). */
    private static boolean jsonAstType(String owner) {
        return owner.equals("com/google/gson/JsonElement")
                || owner.equals("com/google/gson/JsonObject")
                || owner.equals("com/google/gson/JsonArray")
                || owner.equals("com/google/gson/JsonPrimitive")
                || owner.equals("com/google/gson/JsonNull");
    }

    /** Parameter types that are pure character I/O sinks/sources, never reflected for Java fields. */
    private static boolean ioStreamParameter(String element) {
        return element.equals("java/io/Reader") || element.equals("java/io/Writer")
                || element.equals("java/lang/Appendable")
                || element.equals("com/google/gson/stream/JsonReader")
                || element.equals("com/google/gson/stream/JsonWriter");
    }

    /**
     * Members whose answer, given Decaf's loader, is provably the one Knot's gives and that cannot
     * hand the loader or its class onward (no callbacks, comparators, {@code equals} dispatch, or
     * library interface dispatch). Every entry here has a test against Knot.
     */
    static boolean exact(String owner, String name) {
        return switch (owner) {
            case "java/lang/Object" -> name.equals("getClass") || name.equals("hashCode") || name.equals("toString");
            case "java/util/Objects" -> switch (name) {
                case "requireNonNull", "requireNonNullElse", "isNull", "nonNull",
                        "toString", "toIdentityString", "hashCode", "hash" -> true;
                default -> false;
            };
            case "java/lang/invoke/MethodType" -> true;
            case "java/lang/String" -> name.equals("valueOf") || name.equals("format") || name.equals("formatted");
            case "java/lang/StringBuilder", "java/lang/StringBuffer" -> name.equals("append") || name.equals("insert");
            case "java/lang/System" -> name.equals("identityHashCode") || name.equals("arraycopy");
            case "java/lang/ClassLoader", "java/security/SecureClassLoader", Policy.KNOT_SUPERCLASS -> switch (name) {
                case "<init>", "loadClass", "getName", "toString", "hashCode", "getParent",
                        "getUnnamedModule", "isRegisteredAsParallelCapable", "getResource", "getResources",
                        "getResourceAsStream", "resources", "getSystemClassLoader", "getPlatformClassLoader",
                        "getSystemResource", "getSystemResources", "getSystemResourceAsStream" -> true;
                default -> Policy.loaderState("java/lang/ClassLoader", name);
            };
            case "java/lang/Class" -> name.equals("forName") || name.equals("isInstance")
                    || name.equals("isAssignableFrom") || name.equals("cast");
            case "java/lang/Thread" -> name.equals("setContextClassLoader") || name.equals("holdsLock");
            case "java/lang/reflect/Proxy" -> name.equals("newProxyInstance") || name.equals("getProxyClass");
            case "java/util/ServiceLoader" -> name.equals("load");
            default -> false;
        };
    }

    /**
     * Formatting/logging members that are exact ONLY when the runtime receiver is the exact JDK or
     * pinned logger class (never a library subclass or custom implementation). Checked in
     * {@link RealLoads#exactReceiverCall}.
     */
    static boolean exactReceiverMember(String owner, String name) {
        return switch (owner) {
            case "java/io/PrintStream", "java/io/PrintWriter" -> name.equals("print") || name.equals("println")
                    || name.equals("printf") || name.equals("format") || name.equals("append");
            case "org/slf4j/Logger", "org/apache/logging/log4j/Logger" -> switch (name) {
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
        // Type/AnnotatedElement/GenericDeclaration views only skip methods that are both exact and
        // not guarded by pluginGameClassShape (i.e. Type#getTypeName).
        if (!isStatic && !name.equals("<init>") && HOLDS.contains(owner) && !owner.equals("java/lang/Class")
                && !(typeView(owner) && Policy.serviceClassExact(name) && !Policy.pluginGameClassShape(name))) {
            watch[0] = any = true;
        }
        for (int p = 0; p < type.parameterCount(); p++) {
            String parameter = type.parameterType(p).descriptorString();
            String element = parameter.substring(parameter.lastIndexOf('[') + 1);
            if (element.length() < 2) continue;
            element = element.substring(1, element.length() - 1);
            if (!HOLDS.contains(element) && (!reads || ioStreamParameter(element))) continue;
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

    /** Reusable per-method scratch locals so watch instrumentation never balloons local slots past 255. */
    private static final class ScratchPool {
        final CodeBuilder builder;
        int receiver = -1;
        final int[][] byKind = new int[5][];
        final int[] sizes = new int[5];

        ScratchPool(CodeBuilder builder) {
            this.builder = builder;
            for (int i = 0; i < 5; i++) byKind[i] = new int[8];
        }

        int receiverSlot() {
            if (receiver < 0) receiver = builder.allocateLocal(TypeKind.REFERENCE);
            return receiver;
        }

        int slot(TypeKind kind, int index) {
            int bucket = switch (kind) {
                case REFERENCE -> 0;
                case LONG -> 1;
                case FLOAT -> 2;
                case DOUBLE -> 3;
                default -> 4;
            };
            TypeKind allocKind = bucket == 4 ? TypeKind.INT : kind;
            while (sizes[bucket] <= index) {
                if (sizes[bucket] == byKind[bucket].length) {
                    byKind[bucket] = java.util.Arrays.copyOf(byKind[bucket], byKind[bucket].length * 2);
                }
                byKind[bucket][sizes[bucket]++] = builder.allocateLocal(allocKind);
            }
            return byKind[bucket][index];
        }
    }

    private static final ThreadLocal<ScratchPool> SCRATCH = new ThreadLocal<>();

    /** Clear per-method scratch local cache when a class rewrite finishes. */
    static void clearScratch() {
        SCRATCH.remove();
    }

    private static ScratchPool scratch(CodeBuilder code) {
        ScratchPool pool = SCRATCH.get();
        if (pool == null || pool.builder != code) {
            pool = new ScratchPool(code);
            SCRATCH.set(pool);
        }
        return pool;
    }

    private static String batchStaticName(int arity, boolean reads, boolean counted) {
        String prefix = counted ? "seenCounted" : "seen";
        String suffix = reads ? "Inside" : "";
        return switch (arity) {
            case 1 -> prefix + suffix;
            case 2 -> prefix + "2Static" + suffix;
            case 3 -> prefix + "3Static" + suffix;
            default -> prefix + "4Static" + suffix;
        };
    }

    private static MethodTypeDesc batchStaticDesc(int arity) {
        return switch (arity) {
            case 1 -> SEEN;
            case 2 -> SEEN_BY;
            case 3 -> SEEN2_BY;
            default -> SEEN3_BY;
        };
    }

    private static String batchByName(int arity, boolean reads, boolean counted) {
        if (counted) return batchStaticName(arity, reads, true);
        String suffix = reads ? "InsideBy" : "By";
        return switch (arity) {
            case 1 -> "seen1" + suffix;
            case 2 -> "seen2" + suffix;
            case 3 -> "seen3" + suffix;
            default -> "seen4" + suffix;
        };
    }

    private static MethodTypeDesc batchByDesc(int arity, boolean counted) {
        if (counted) return batchStaticDesc(arity);
        return switch (arity) {
            case 1 -> SEEN_BY;
            case 2 -> SEEN2_BY;
            case 3 -> SEEN3_BY;
            default -> SEEN4_BY;
        };
    }

    /** With the operands of {@code call} on the stack, look at those {@code watch} names. */
    static void check(CodeBuilder code, InvokeInstruction call, String owner, boolean[] watch, boolean counted) {
        String key = owner + "#" + call.name().stringValue() + call.type().stringValue();
        MethodTypeDesc type = call.typeSymbol();
        if (reflective(owner, call.name().stringValue())) {
            ScratchPool pool = scratch(code);
            int arguments = pool.slot(TypeKind.REFERENCE, 0);
            int target = pool.slot(TypeKind.REFERENCE, 1);
            code.astore(arguments).astore(target).dup().aload(target).aload(arguments)
                    .invokestatic(REAL_LOADS, "invoked", INVOKED).aload(target).aload(arguments);
            return;
        }
        if (reflectiveConstructor(owner, call.name().stringValue())) {
            code.dup2().invokestatic(REAL_LOADS, "constructed", CONSTRUCTED);
            return;
        }
        int count = type.parameterCount();
        boolean dispatched = call.opcode() == Opcode.INVOKEVIRTUAL || call.opcode() == Opcode.INVOKEINTERFACE;
        boolean reads = readsFields(owner);
        // Compact 0-local paths for the common 0-arg, 1-arg, and 2-arg call shapes.
        if (count == 0 && watch[0]) {
            String method = (counted || !dispatched) ? batchStaticName(1, reads, counted)
                    : (reads ? "seenInsideBySelf" : "seenBySelf");
            code.dup().ldc(key).invokestatic(REAL_LOADS, method, SEEN);
            return;
        }
        if (!dispatched && !watch[0] && count == 1 && watch[1]
                && TypeKind.from(type.parameterType(0)) == TypeKind.REFERENCE) {
            look(code, owner, key, -1, counted);
            return;
        }
        if (!dispatched && !watch[0] && count == 2 && watch[1] && watch[2]
                && TypeKind.from(type.parameterType(0)) == TypeKind.REFERENCE
                && TypeKind.from(type.parameterType(1)) == TypeKind.REFERENCE) {
            code.dup2().ldc(key).invokestatic(REAL_LOADS, batchStaticName(2, reads, counted), SEEN_BY);
            return;
        }
        if (dispatched && count == 1 && TypeKind.from(type.parameterType(0)) == TypeKind.REFERENCE) {
            if (!watch[0] && watch[1]) {
                String method = counted ? (reads ? "seen1CountedInside" : "seen1Counted")
                        : (reads ? "seen1InsideBy" : "seen1By");
                code.dup2().ldc(key).invokestatic(REAL_LOADS, method, SEEN_BY);
                return;
            }
            if (watch[0] && watch[1]) {
                String method = counted ? (reads ? "seen1BothCountedInside" : "seen1BothCounted")
                        : (reads ? "seen1BothInsideBy" : "seen1BothBy");
                code.dup2().ldc(key).invokestatic(REAL_LOADS, method, SEEN_BY);
                return;
            }
            if (watch[0] && !watch[1]) {
                String method = counted ? (reads ? "seen0CountedInside" : "seen0Counted")
                        : (reads ? "seen0InsideBy" : "seen0By");
                code.dup2().ldc(key).invokestatic(REAL_LOADS, method, SEEN_BY);
                return;
            }
        }
        // Only the topmost (last) parameter is watched on a non-dispatched call: 0 locals.
        if (!dispatched && count >= 2 && watch[count]
                && TypeKind.from(type.parameterType(count - 1)) == TypeKind.REFERENCE) {
            boolean onlyLast = true;
            for (int p = 0; p < count; p++) {
                if (watch[p]) {
                    onlyLast = false;
                    break;
                }
            }
            if (onlyLast) {
                look(code, owner, key, -1, counted);
                return;
            }
        }
        ScratchPool pool = scratch(code);
        if (dispatched && count == 2 && !watch[0] && watch[1] && watch[2]
                && TypeKind.from(type.parameterType(0)) == TypeKind.REFERENCE
                && TypeKind.from(type.parameterType(1)) == TypeKind.REFERENCE) {
            int s0 = pool.slot(TypeKind.REFERENCE, 0);
            int s1 = pool.slot(TypeKind.REFERENCE, 1);
            String method = counted ? (reads ? "seen2CountedInside" : "seen2Counted")
                    : (reads ? "seen2InsideBy" : "seen2By");
            code.astore(s1).astore(s0).dup().aload(s0).aload(s1).ldc(key)
                    .invokestatic(REAL_LOADS, method, SEEN2_BY).aload(s0).aload(s1);
            return;
        }
        // Spill from the deepest watched parameter upward into reused scratch locals, batching
        // up to 4 watched operands per RealLoads call to keep huge <clinit> methods compact.
        int firstParam = 0;
        if (!dispatched && !watch[0]) {
            while (firstParam < count && !watch[firstParam + 1]) firstParam++;
        }
        int[] kindUsed = new int[5];
        int[] slots = new int[count];
        for (int p = count - 1; p >= firstParam; p--) {
            TypeKind kind = TypeKind.from(type.parameterType(p));
            int bucket = switch (kind) {
                case REFERENCE -> 0;
                case LONG -> 1;
                case FLOAT -> 2;
                case DOUBLE -> 3;
                default -> 4;
            };
            slots[p] = pool.slot(kind, kindUsed[bucket]++);
            code.storeLocal(bucket == 4 ? TypeKind.INT : kind, slots[p]);
        }
        int receiver = -1;
        if (dispatched || watch[0]) {
            receiver = pool.receiverSlot();
            code.dup().astore(receiver);
        }
        int[] watchedSlots = new int[count + 1];
        int watchedCount = 0;
        if (watch[0]) watchedSlots[watchedCount++] = receiver;
        for (int p = firstParam; p < count; p++) {
            if (watch[p + 1]) watchedSlots[watchedCount++] = slots[p];
        }
        int idx = 0;
        while (idx < watchedCount) {
            int chunk = Math.min(4, watchedCount - idx);
            if (dispatched && !counted) {
                code.aload(receiver);
                for (int c = 0; c < chunk; c++) code.aload(watchedSlots[idx + c]);
                code.ldc(key).invokestatic(REAL_LOADS, batchByName(chunk, reads, false), batchByDesc(chunk, false));
            } else {
                for (int c = 0; c < chunk; c++) code.aload(watchedSlots[idx + c]);
                code.ldc(key).invokestatic(REAL_LOADS, batchStaticName(chunk, reads, counted), batchStaticDesc(chunk));
            }
            idx += chunk;
        }
        for (int p = firstParam; p < count; p++) {
            TypeKind kind = TypeKind.from(type.parameterType(p));
            TypeKind loadKind = switch (kind) {
                case REFERENCE, LONG, FLOAT, DOUBLE -> kind;
                default -> TypeKind.INT;
            };
            code.loadLocal(loadKind, slots[p]);
        }
    }

    /** A forwarder's parameters are the call's operands: look at those {@code watch} names. */
    static void checkParameters(CodeBuilder code, MethodTypeDesc forwarder, String owner, String key,
            boolean isStatic, boolean dispatched, boolean[] watch, boolean counted) {
        String memberName = key.substring(owner.length() + 1, key.indexOf('('));
        if (reflective(owner, memberName)) {
            for (int p = 0; p < 3; p++) code.aload(code.parameterSlot(p));
            code.invokestatic(REAL_LOADS, "invoked", INVOKED);
            return;
        }
        if (reflectiveConstructor(owner, memberName)) {
            for (int p = 0; p < 2; p++) code.aload(code.parameterSlot(p));
            code.invokestatic(REAL_LOADS, "constructed", CONSTRUCTED);
            return;
        }
        int base = isStatic ? 1 : 0;
        for (int p = 0; p < forwarder.parameterCount(); p++) {
            int operand = base + p;
            if (operand >= watch.length || !watch[operand]) continue;
            code.loadLocal(TypeKind.from(forwarder.parameterType(p)), code.parameterSlot(p));
            look(code, owner, key, dispatched ? code.parameterSlot(0) : -1, counted);
            code.pop();
        }
    }
}
