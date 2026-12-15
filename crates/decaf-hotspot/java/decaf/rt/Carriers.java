package decaf.rt;

import static java.lang.classfile.ClassFile.ACC_FINAL;
import static java.lang.classfile.ClassFile.ACC_PROTECTED;
import static java.lang.classfile.ClassFile.ACC_PUBLIC;
import static java.lang.classfile.ClassFile.ACC_SUPER;
import static java.lang.classfile.ClassFile.ACC_SYNTHETIC;
import static java.lang.constant.ConstantDescs.CD_Boolean;
import static java.lang.constant.ConstantDescs.CD_Byte;
import static java.lang.constant.ConstantDescs.CD_Character;
import static java.lang.constant.ConstantDescs.CD_Double;
import static java.lang.constant.ConstantDescs.CD_Float;
import static java.lang.constant.ConstantDescs.CD_Integer;
import static java.lang.constant.ConstantDescs.CD_Long;
import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_Short;
import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_boolean;
import static java.lang.constant.ConstantDescs.CD_double;
import static java.lang.constant.ConstantDescs.CD_float;
import static java.lang.constant.ConstantDescs.CD_int;
import static java.lang.constant.ConstantDescs.CD_long;

import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.TypeKind;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.TreeMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Runtime carriers for pre-existing loader {@code ClassRule::Unknown} host values whose exact
 * runtime class is not yet materialized as a concrete shim. Game-model families (static codecs,
 * {@code StreamCodec}/{@code ByteBufCodecs}, {@code Registry}, {@code FabricVersion}) never use
 * {@code UnknownClassCarrier}: they either materialize as their exact concrete shim class or stay
 * counted placeholders ({@code bridge/mod.rs::requires_exact_shim}).
 *
 * <p>Every generated carrier:
 * <ul>
 *   <li>Lives in package {@code decaf.impl.carrier.} (outside {@code decaf.rt.}, so sandbox
 *       policies treat it like {@code decaf.impl.*$$Impl}), with a deterministic name derived
 *       from its sorted {@link Spec}.</li>
 *   <li>Overrides {@code toString}, {@code equals}, and {@code hashCode} to route to the host
 *       model ({@link Bridge#hostToString}, {@link Bridge#hostEquals}, {@link Bridge#hostHashCode}),
 *       never inheriting {@code Object}'s versions.</li>
 *   <li>Implements every unimplemented abstract method (including {@code Comparable#compareTo})
 *       and, for library/JDK interfaces, every non-static overridable method via
 *       {@link Bridge#callNamed}.</li>
 *   <li>Implements {@link UnknownClassCarrier} so rewritten mod bytecode routes direct
 *       {@code instanceof}, {@code checkcast}, {@code getClass}, {@code Class#isInstance},
 *       {@code Class#cast}, and pattern switches to Rust instead of answering from the synthetic
 *       carrier class.</li>
 * </ul>
 */
public final class Carriers {
    private Carriers() {}

    private static final String PACKAGE = "decaf.impl.carrier.";
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");
    private static final ClassDesc HOST_CARRIER = ClassDesc.of("decaf.rt.HostCarrier");
    private static final ClassDesc UNKNOWN_CLASS_CARRIER = ClassDesc.of("decaf.rt.UnknownClassCarrier");
    private static final MethodTypeDesc HOST_TO_STRING = MethodTypeDesc.of(CD_String, CD_Object);
    private static final MethodTypeDesc HOST_EQUALS = MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object);
    private static final MethodTypeDesc HOST_HASH_CODE = MethodTypeDesc.of(CD_int, CD_Object);
    private static final MethodTypeDesc ARG = MethodTypeDesc.of(CD_Object, CD_Object);
    private static final MethodTypeDesc CALL_NAMED = MethodTypeDesc.ofDescriptor(
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;");
    private static final Set<String> JDK_FINAL = Set.of(
            "getClass()Ljava/lang/Class;", "notify()V", "notifyAll()V",
            "wait()V", "wait(J)V", "wait(JI)V");
    private static final String TO_STRING = "toString()Ljava/lang/String;";
    private static final String EQUALS = "equals(Ljava/lang/Object;)Z";
    private static final String HASH_CODE = "hashCode()I";
    private static final MethodHandle ALLOCATE = allocator();

    private record Spec(long epoch, Class<?> superclass, List<Class<?>> interfaces,
            String transitiveShimKey, boolean unknownClass) {}

    private static final Object EPOCH_LOCK = new Object();
    private static volatile long lastEpoch = -1L;
    private static final ConcurrentHashMap<Spec, Class<?>> CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Spec> NAME_OWNERS = new ConcurrentHashMap<>();
    private static final Class<?> NONE = Void.class;

    /** Called on bridge shutdown so a later session with a different shim surface starts clean. */
    static void reset() {
        synchronized (EPOCH_LOCK) {
            CACHE.clear();
            NAME_OWNERS.clear();
            lastEpoch = -1L;
        }
    }

    /**
     * Native check backed by Rust's active session {@code Facts} mirror (short-held
     * {@code ACTIVE_FACTS} mutex, separate from {@code STATE}), so carrier generation can
     * distinguish shim classes from external library/JDK ancestors and interfaces without
     * deadlocking.
     */
    static native boolean isShimClass(String internalName);

    /** Monotonic epoch bumped on every {@code bridge::install}, {@code Installation::drop}, and {@code scope} exit. */
    static native long factsEpoch();

    /** Whether active {@code Facts} declares instance method {@code (name, desc)} on shim {@code owner}. */
    static native boolean shimDeclaresMethod(String owner, String name, String desc);

    private static long syncEpoch() {
        long epoch;
        try {
            epoch = factsEpoch();
        } catch (UnsatisfiedLinkError unavailable) {
            epoch = 0L;
        }
        if (lastEpoch != epoch) {
            synchronized (EPOCH_LOCK) {
                if (lastEpoch != epoch) {
                    CACHE.clear();
                    NAME_OWNERS.clear();
                    lastEpoch = epoch;
                }
            }
        }
        return epoch;
    }

    static boolean isShim(Class<?> cls) {
        if (cls == null || cls.isPrimitive() || cls.isArray()) return false;
        try {
            return isShimClass(internal(cls));
        } catch (UnsatisfiedLinkError unavailable) {
            return false;
        }
    }

    private static boolean shimChainDeclares(Class<?> cls, String name, String desc) {
        for (Class<?> c = cls; c != null && c != Object.class; c = c.getSuperclass()) {
            if (!isShim(c)) continue;
            try {
                if (shimDeclaresMethod(internal(c), name, desc)) return true;
            } catch (UnsatisfiedLinkError unavailable) {
                return false;
            }
        }
        return false;
    }

    // Only the parent-loaded Fabric fdcd7c055 registration record. The byte
    // pins cover routed bodies (including the synthetic bridge), not just
    // declarations. Never use this as a fallback in isSafeFinalShim or make.
    static boolean isRegistrationShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/server/permissions/PermissionProviderCheck";
            Class<?> predicate = java.util.function.Predicate.class;
            if (cls != load(owner) || !isShim(cls) || !cls.isRecord()
                    || cls.getSuperclass() != Record.class
                    || cls.getModifiers() != (Modifier.PUBLIC | Modifier.FINAL)
                    || !Arrays.equals(cls.getInterfaces(), new Class<?>[]{predicate})
                    || predicate.getInterfaces().length != 0
                    || !pinnedClass(cls, "afc898f368656104a4fe57ad0880f78051eafdd7844a1081de948feafbe2fedb")
                    || !pinnedClass(load("net/minecraft/commands/Commands"),
                            "dcae311e78c3234d049c1e3819f1800ef2ea0ea6c565310219e6c90443ed6dcf")) {
                return false;
            }
            String check = "Lnet/minecraft/server/permissions/PermissionCheck;";
            var components = cls.getRecordComponents();
            if (components.length != 1 || !components[0].getName().equals("test")
                    || !components[0].getType().descriptorString().equals(check)
                    || cls.getDeclaredFields().length != 1
                    || cls.getDeclaredField("test").getModifiers() != (Modifier.PRIVATE | Modifier.FINAL)
                    || !shimDeclaresMethod(owner, "<init>", "(" + check + ")V")) return false;
            Set<String> routed = new HashSet<>(Set.of(TO_STRING, EQUALS, HASH_CODE,
                    "test()" + check, "test(Ljava/lang/Object;)Z",
                    "test(Lnet/minecraft/server/permissions/PermissionSetSupplier;)Z"));
            for (Method m : cls.getDeclaredMethods()) {
                if (Modifier.isStatic(m.getModifiers())) continue;
                String desc = descriptor(m);
                if (!Modifier.isPublic(m.getModifiers()) || !routed.remove(m.getName() + desc)
                        || !shimDeclaresMethod(owner, m.getName(), desc)) return false;
            }
            Set<String> defaults = new HashSet<>(Set.of(
                    "and(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
                    "or(Ljava/util/function/Predicate;)Ljava/util/function/Predicate;",
                    "negate()Ljava/util/function/Predicate;"));
            for (Method m : cls.getMethods()) {
                if (m.isDefault() && (m.getDeclaringClass() != predicate
                        || !defaults.remove(m.getName() + descriptor(m)))) return false;
            }
            return defaults.isEmpty() && routed.isEmpty();
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // The Fabric fdcd7c055 concrete class, its routed superclass and the
    // static field getters are all part of this identity contract.
    static boolean isBlockStatePropertyShim(Class<?> cls) {
        try {
            String pkg = "net/minecraft/world/level/block/state/properties/";
            Class<?> base = load(pkg + "Property");
            return cls.getSuperclass() == base && base.getSuperclass() == Object.class
                    && cls.getInterfaces().length == 0 && base.getInterfaces().length == 0
                    && cls.getModifiers() == (Modifier.PUBLIC | Modifier.FINAL)
                    && isShim(cls) && isShim(base)
                    && shimChainDeclares(cls, "toString", "()Ljava/lang/String;")
                    && shimChainDeclares(cls, "equals", "(Ljava/lang/Object;)Z")
                    && shimChainDeclares(cls, "hashCode", "()I")
                    && pinnedClass(base, "549dddf6f94ebf7e21ed3ecec6f9a41806775b9ae01825a8550580a4b34e8a6b")
                    && pinnedClass(load(pkg + "BlockStateProperties"),
                            "14741b62b4b463ad054cdb3581f0fdc37025419f816c88e0abdc79fe5514ee74")
                    && ((cls == load(pkg + "EnumProperty")
                            && pinnedClass(cls, "00867d97cdcbcd4ec71fc2f289da23def762d62712ecb65d11ae53cc56def478"))
                        || (cls == load(pkg + "BooleanProperty")
                            && pinnedClass(cls, "f4e38afce6151ed765cbe28d05d94f2d1ece92054a7a575696c8060b917e526c")));
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // Fabric fdcd7c055. Object.toString calls this class's routed hashCode.
    // The two static sets are admitted separately from generic final shims.
    static boolean isFeatureFlagSetShim(Class<?> cls) {
        try {
            String owner = "net/minecraft/world/flag/FeatureFlagSet";
            return cls == load(owner) && isShim(cls)
                    && cls.getModifiers() == (Modifier.PUBLIC | Modifier.FINAL)
                    && cls.getSuperclass() == Object.class && cls.getInterfaces().length == 0
                    && cls.getMethod("toString").getDeclaringClass() == Object.class
                    && shimDeclaresMethod(owner, "equals", "(Ljava/lang/Object;)Z")
                    && shimDeclaresMethod(owner, "hashCode", "()I")
                    && pinnedClass(cls, "fb9d301e2d017a0ceba1059ab66aaa197d515793017968b5c2d17cb9f831c50d")
                    && pinnedClass(load("net/minecraft/world/flag/FeatureFlags"),
                            "288034ac7311cf87055c295c9d63b159fe3561b41ea52491d7a7c806df8571ea");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    static final String RULE_BUILDER = "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder";
    static final String BOOLEAN_BUILDER = RULE_BUILDER + "$BooleanRuleBuilder";
    static final String RULE = "net/minecraft/world/level/gamerules/GameRule";
    static final String CATEGORY = RULE + "Category";
    static final String FOR_BOOLEAN = "(Z)L" + BOOLEAN_BUILDER + ";";
    static final String REGISTER_INTEGER = "(Ljava/lang/String;L" + CATEGORY + ";III)L" + RULE + ";";

    // Parent-loaded fdcd7c055 shims only. The pins cover every body, the
    // static field accessors, inherited builder methods and covariant bridges.
    // No unguarded default interface or inherited non-Object methods.
    static boolean isGameRuleShim(Class<?> cls) {
        try {
            if (cls == null || !isShim(cls) || cls.getInterfaces().length != 0
                    || (cls.getModifiers() & ~Modifier.STATIC) != (Modifier.PUBLIC | Modifier.FINAL)
                    || !pinnedClass(load(RULE), "0ad06b847d406b3b6a37498926f0a4b30b9d5cdbf2ad792eeacdef3c2fd270be")) {
                return false;
            }
            if (cls == load(CATEGORY)) {
                return cls.getSuperclass() == Record.class && cls.isRecord()
                        && shimDeclaresMethod(CATEGORY, "toString", "()Ljava/lang/String;")
                        && shimDeclaresMethod(CATEGORY, "equals", "(Ljava/lang/Object;)Z")
                        && shimDeclaresMethod(CATEGORY, "hashCode", "()I")
                        && pinnedClass(cls, "26855a7237d1ac6b1e1c48fa243ad3ae4347b152dac42efe2a9f4c119aa737d8");
            }
            Class<?> base = load(RULE_BUILDER);
            return cls == load(BOOLEAN_BUILDER) && cls.getSuperclass() == base
                    && isShim(base) && base.getSuperclass() == Object.class && base.getInterfaces().length == 0
                    && cls.getMethod("equals", Object.class).getDeclaringClass() == Object.class
                    && cls.getMethod("hashCode").getDeclaringClass() == Object.class
                    && cls.getMethod("toString").getDeclaringClass() == Object.class
                    && pinnedClass(base, "fbb7411f74c6c00ad42e0d80a2c051fc5f4440831981cc82b75b0bb2dac63f80")
                    && pinnedClass(cls, "5ecc9295297d9399c625b10a2b257542876d799d3b9e08186251b9ffffb2fbe0");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    // A private array binds the proof to this exact crossing. A normal shim,
    // named call or scalar route can never reuse the proof while it is live.
    private static final ThreadLocal<Object[]> RULE_LITERALS = new ThreadLocal<>();

    static boolean literalRuleOperands(Object[] args) {
        return args != null && RULE_LITERALS.get() == args;
    }

    private static Object literalRuleCall(String owner, String name, String desc, Object[] args) {
        int route = Bridge.declaredRoute(owner, name, desc);
        if (RULE_LITERALS.get() != null) throw Bridge.refuse("nested literal game rule call");
        RULE_LITERALS.set(args);
        try {
            return Bridge.call(route, null, args);
        } finally {
            RULE_LITERALS.remove();
        }
    }

    // Only emitted by ModClassLoader for adjacent constants. Preserve the
    // original verifier descriptor, including the concrete category class.
    public static java.lang.invoke.CallSite literalRuleSite(MethodHandles.Lookup caller, String name, MethodType type)
            throws ReflectiveOperationException {
        String desc = type.descriptorString();
        String owner;
        if (!(caller.lookupClass().getClassLoader() instanceof ModClassLoader)
                || !caller.hasFullPrivilegeAccess() || !isGameRuleShim(load(CATEGORY))) {
            throw Bridge.refuse("unverified game rule site");
        }
        if (name.equals("forBoolean") && desc.equals(FOR_BOOLEAN)
                && type.returnType() == load(BOOLEAN_BUILDER) && isGameRuleShim(type.returnType())) {
            owner = RULE_BUILDER;
        } else if (name.equals("registerInteger") && desc.equals(REGISTER_INTEGER)
                && type.parameterType(1) == load(CATEGORY) && type.returnType() == load(RULE)
                && pinnedIntegerOwner()) {
            owner = RULE + "s";
        } else {
            throw Bridge.refuse("unverified game rule call");
        }
        var lookup = MethodHandles.lookup();
        lookup.ensureInitialized(load(owner));
        var target = lookup.findStatic(Carriers.class, "literalRuleCall",
                MethodType.methodType(Object.class, String.class, String.class, String.class, Object[].class));
        return new java.lang.invoke.ConstantCallSite(target.bindTo(owner).bindTo(name).bindTo(desc)
                .asCollector(Object[].class, type.parameterCount()).asType(type));
    }

    private static boolean pinnedIntegerOwner() {
        try {
            Class<?> rules = load(RULE + "s");
            return isShim(rules)
                    && pinnedClass(rules, "4fb6737afa1ff4c384bb9295978316f512fd7c4100a588aa4edc9a35539f5886");
        } catch (Throwable unavailable) {
            return false;
        }
    }

    static boolean pinnedClass(Class<?> cls, String expected) throws Exception {
        if (cls == null || cls.getClassLoader() != Carriers.class.getClassLoader()) return false;
        try (var stream = cls.getResourceAsStream("/" + internal(cls) + ".class")) {
            if (stream == null) return false;
            var digest = java.security.MessageDigest.getInstance("SHA-256").digest(stream.readAllBytes());
            return java.util.HexFormat.of().formatHex(digest).equals(expected);
        }
    }

    /**
     * Strict structural audit for a {@code final} concrete shim class (used by verification tests
     * and full-surface scans, never as an un-allowlisted runtime fallback):
     * <ul>
     *   <li>{@code final}, non-interface, non-enum shim in {@code Facts};</li>
     *   <li>every superclass up to {@code Object} is a shim or {@code java.lang.Record};</li>
     *   <li>all three of {@code toString}, {@code equals}, and {@code hashCode} are declared in
     *       {@code Facts} on a shim in its superclass chain (proving {@code ShimGen} generated
     *       {@code Bridge.call} stubs rather than inheriting {@code Object} or javac
     *       {@code ObjectMethods});</li>
     *   <li>every non-shim interface {@code default} method is overridden by a {@code Facts}
     *       bridge stub on its shim superclass chain.</li>
     * </ul>
     */
    static boolean isSafeFinalShim(String internalName) {
        try {
            syncEpoch();
            Class<?> cls = load(internalName);
            if (cls == null || cls.isInterface() || cls.isEnum()
                    || !Modifier.isFinal(cls.getModifiers()) || !isShim(cls)) {
                return false;
            }
            for (Class<?> s = cls.getSuperclass(); s != null && s != Object.class; s = s.getSuperclass()) {
                if (s == Record.class) continue;
                if (!isShim(s)) return false;
            }
            if (!shimChainDeclares(cls, "toString", "()Ljava/lang/String;")
                    || !shimChainDeclares(cls, "equals", "(Ljava/lang/Object;)Z")
                    || !shimChainDeclares(cls, "hashCode", "()I")) {
                return false;
            }
            for (Class<?> iface : allInterfaces(cls)) {
                if (isShim(iface)) continue;
                for (Method m : iface.getDeclaredMethods()) {
                    int mod = m.getModifiers();
                    if (m.isDefault() && !Modifier.isStatic(mod) && !Modifier.isPrivate(mod)) {
                        if (!shimChainDeclares(cls, m.getName(), descriptor(m))) {
                            return false;
                        }
                    }
                }
            }
            return true;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * Called by Rust ({@code bridge/mod.rs::encode_value}): allocate a carrier for a host value
     * whose declared return type is {@code declaredInternal} and whose guaranteed supertypes (from
     * {@code HostRef::declared_types}) are {@code extraTypesInternal}. Returns {@code null} when
     * no carrier may be generated (e.g. a final/sealed type or an arbitrary concrete non-shim
     * class), so the bridge falls back or refuses with {@code no shim class}.
     *
     * <p>Never throws and never calls a native: Rust holds the bridge lock across this call.
     */
    static Object make(String declaredInternal, boolean declaredIsShim,
            String[] extraTypesInternal, boolean[] extraIsShim, boolean unknownClass) {
        try {
            long epoch = syncEpoch();
            Class<?> declared = load(declaredInternal);
            if (declared == null || !carrierable(declared)) return null;

            Class<?> superclass;
            if (!declared.isInterface()) {
                // B3: never subclass arbitrary concrete non-shim/JDK classes (no $$Impl wildcard).
                if (declared != Object.class && !declaredIsShim) {
                    return null;
                }
                superclass = declared;
            } else {
                superclass = Object.class;
            }

            List<Class<?>> rawIfaces = new ArrayList<>();
            if (declared.isInterface()) {
                rawIfaces.add(declared);
            }

            if (extraTypesInternal != null && extraIsShim != null) {
                int n = Math.min(extraTypesInternal.length, extraIsShim.length);
                for (int i = 0; i < n; i++) {
                    String name = extraTypesInternal[i];
                    if (name == null || name.isEmpty()) continue;
                    Class<?> cand = load(name);
                    if (cand == null || !carrierable(cand)) continue;
                    if (!cand.isInterface()) {
                        if (extraIsShim[i] && declared.isAssignableFrom(cand)
                                && superclass.isAssignableFrom(cand)) {
                            superclass = cand;
                        }
                    } else if (declared == Object.class || declared.isInterface()
                            || declared.isAssignableFrom(cand)) {
                        rawIfaces.add(cand);
                    }
                }
            }

            // Prune interfaces already implemented by superclass or by a more specific interface.
            List<Class<?>> keptIfaces = new ArrayList<>();
            for (int i = 0; i < rawIfaces.size(); i++) {
                Class<?> iface = rawIfaces.get(i);
                if (iface.isAssignableFrom(superclass)) continue;
                boolean redundant = false;
                for (int j = 0; j < rawIfaces.size(); j++) {
                    if (i == j) continue;
                    Class<?> other = rawIfaces.get(j);
                    if (other == iface) {
                        if (j < i) {
                            redundant = true;
                            break;
                        }
                    } else if (iface.isAssignableFrom(other)) {
                        redundant = true;
                        break;
                    }
                }
                if (!redundant) {
                    keptIfaces.add(iface);
                }
            }

            // Never fabricate a bare Object carrier with no real supertype or interface.
            if (superclass == Object.class && keptIfaces.isEmpty()) return null;

            // Sort interfaces canonically so Spec equality and generated carrier names are
            // deterministic regardless of extraTypes order or encounter order.
            if (keptIfaces.size() > 1) {
                keptIfaces.sort(Comparator.comparing(Class::getName));
            }

            String transitiveKey = transitiveShimKey(superclass, keptIfaces);
            Spec spec = new Spec(epoch, superclass, List.copyOf(keptIfaces), transitiveKey, unknownClass);
            Class<?> carrier = CACHE.computeIfAbsent(spec, Carriers::generateOrNone);
            if (carrier == NONE) return null;
            return (Object) ALLOCATE.invokeExact(carrier);
        } catch (Throwable unavailable) {
            return null;
        }
    }

    private static String transitiveShimKey(Class<?> superclass, List<Class<?>> interfaces) {
        StringBuilder sb = new StringBuilder(128);
        sb.append("S:");
        for (Class<?> c = superclass; c != null && c != Object.class; c = c.getSuperclass()) {
            sb.append(c.getName()).append('=').append(isShim(c) ? '1' : '0').append(';');
        }
        TreeMap<String, Boolean> ifaceBits = new TreeMap<>();
        if (superclass != Object.class) {
            for (Class<?> iface : allInterfaces(superclass)) {
                ifaceBits.put(iface.getName(), isShim(iface));
            }
        }
        for (Class<?> iface : interfaces) {
            for (Class<?> superIface : allInterfaces(iface)) {
                ifaceBits.put(superIface.getName(), isShim(superIface));
            }
        }
        sb.append("I:");
        for (var entry : ifaceBits.entrySet()) {
            sb.append(entry.getKey()).append('=').append(entry.getValue() ? '1' : '0').append(';');
        }
        return sb.toString();
    }

    // ---- Mod-code type-check hooks (called by Rewrite.java) -------------------------------

    /** Called by rewritten {@code instanceof} when {@code operand instanceof UnknownClassCarrier}. */
    public static boolean unknownInstanceOf(Object operand, String targetInternal) {
        return Bridge.carrierInstanceOf(operand, targetInternal);
    }

    /** Called by rewritten {@code checkcast}: guards both placeholders and unknown-class carriers. */
    public static Object checkCast(Object operand, String targetInternal) {
        if (Placeholders.isPlaceholder(operand)) {
            throw Placeholders.used(operand, "checkcast " + targetInternal);
        }
        if (operand instanceof UnknownClassCarrier) {
            Bridge.carrierCheckCast(operand, targetInternal);
        }
        return operand;
    }

    /** Called by rewritten {@code Object#getClass}: guards placeholders and unknown-class carriers. */
    public static void checkGetClass(Object receiver) {
        if (Placeholders.isPlaceholder(receiver)) {
            throw Placeholders.used(receiver, "java/lang/Object#getClass()Ljava/lang/Class;");
        }
        if (receiver instanceof UnknownClassCarrier) {
            Bridge.carrierGetClass(receiver);
        }
    }

    /** Called by rewritten {@code Class#isInstance(Object)}. */
    public static boolean classIsInstance(Class<?> target, Object operand) {
        if (target == null) throw new NullPointerException();
        if (Placeholders.isPlaceholder(operand)) {
            throw Placeholders.used(operand, "java/lang/Class#isInstance(Ljava/lang/Object;)Z");
        }
        if (operand == null || target.isPrimitive()) return false;
        if (operand instanceof UnknownClassCarrier) {
            return Bridge.carrierInstanceOf(operand, internal(target));
        }
        return target.isInstance(operand);
    }

    /** Called by rewritten {@code Class#cast(Object)}. */
    public static Object classCast(Class<?> target, Object operand) {
        if (target == null) throw new NullPointerException();
        if (Placeholders.isPlaceholder(operand)) {
            throw Placeholders.used(operand, "java/lang/Class#cast(Ljava/lang/Object;)Ljava/lang/Object;");
        }
        // On JDK 25, casting null to a primitive Class returns null and casting any non-null
        // object to a primitive Class throws ClassCastException without querying the object.
        if (target.isPrimitive()) {
            return target.cast(operand);
        }
        if (operand instanceof UnknownClassCarrier) {
            Bridge.carrierCheckCast(operand, internal(target));
        }
        return target.cast(operand);
    }

    /** Called by {@link Placeholders#typeSwitch} when the selector is an unknown-class carrier. */
    static int typeSwitch(Object selector, int restartIndex, MethodHandles.Lookup lookup, Object[] labels) {
        if (restartIndex < 0) {
            throw new IllegalArgumentException("restartIndex < 0: " + restartIndex);
        }
        for (int i = restartIndex; i < labels.length; i++) {
            Object label = labels[i];
            if (label instanceof Class<?> c) {
                if (classIsInstance(c, selector)) return i;
            } else if (label instanceof Enum.EnumDesc<?> ed) {
                // F5: match enum-constant labels against the real enum class and constant,
                // never against Enum$EnumDesc. Skip removed/unresolvable constants like JDK.
                String desc = ed.constantType().descriptorString();
                String enumInternal = desc.substring(1, desc.length() - 1);
                if (Bridge.carrierInstanceOf(selector, enumInternal)) {
                    Object constant;
                    try {
                        constant = ed.resolveConstantDesc(lookup);
                    } catch (ReflectiveOperationException | IllegalArgumentException unavailable) {
                        continue;
                    }
                    if (selector == constant || Bridge.hostEquals(selector, constant)) {
                        return i;
                    }
                }
            } else if (label != null) {
                // Includes String and Integer labels: ask the host model whether the carrier
                // can be that class (false when ruled out, counted if declared only as a
                // shared interface such as Comparable/CharSequence/Object).
                if (classIsInstance(label.getClass(), selector) && Bridge.hostEquals(selector, label)) {
                    return i;
                }
            }
        }
        return labels.length;
    }

    // ---- Carrier class generation ---------------------------------------------------------

    private static Class<?> load(String internal) {
        try {
            return Class.forName(internal.replace('/', '.'), false, Carriers.class.getClassLoader());
        } catch (Throwable missing) {
            return null;
        }
    }

    private static boolean carrierable(Class<?> type) {
        if (type.isPrimitive() || type.isArray() || type.isEnum() || type == Enum.class || type.isHidden()) {
            return false;
        }
        int flags = type.getModifiers();
        if (!Modifier.isPublic(flags) || Modifier.isFinal(flags) || type.isSealed()) {
            return false;
        }
        Module module = type.getModule();
        return !module.isNamed() || module.isExported(type.getPackageName());
    }

    private static Class<?> generateOrNone(Spec spec) {
        try {
            return generate(spec);
        } catch (Throwable unavailable) {
            return NONE;
        }
    }

    private static String carrierName(Spec spec) {
        Class<?> primary = spec.superclass != Object.class ? spec.superclass : spec.interfaces.get(0);
        StringBuilder key = new StringBuilder(160);
        key.append(spec.epoch)
                .append('|').append(spec.superclass.getName())
                .append('|').append(spec.unknownClass ? 'U' : 'K')
                .append('|').append(spec.transitiveShimKey);
        for (Class<?> iface : spec.interfaces) {
            key.append('|').append(iface.getName());
        }
        long hash = 0xcbf29ce484222325L;
        for (int i = 0; i < key.length(); i++) {
            hash ^= key.charAt(i);
            hash *= 0x100000001b3L;
        }
        return PACKAGE + primary.getName() + "$$Carrier$" + Long.toUnsignedString(hash, 16);
    }

    private static boolean hasInstanceFields(Class<?> c) {
        for (Field f : c.getDeclaredFields()) {
            if (!Modifier.isStatic(f.getModifiers())) return true;
        }
        return false;
    }

    private static Class<?> generate(Spec spec) {
        // B3 + B4: verify every non-shim superclass ancestor has no instance state and no
        // unoverridable concrete methods (final or package-private). No JDK/$$Impl wildcard.
        // Decide shim vs non-shim strictly from Facts.
        Set<String> finals = new HashSet<>(JDK_FINAL);
        Set<String> concreteInShimSuper = new HashSet<>();
        for (Class<?> c = spec.superclass; c != null && c != Object.class; c = c.getSuperclass()) {
            boolean cIsShim = isShim(c);
            if (!cIsShim) {
                if (hasInstanceFields(c)) {
                    throw new IllegalStateException("stateful non-shim ancestor " + c.getName());
                }
                for (Method m : ordered(c.getDeclaredMethods())) {
                    int mod = m.getModifiers();
                    if (Modifier.isStatic(mod) || Modifier.isPrivate(mod)) continue;
                    String sig = m.getName() + descriptor(m);
                    if (Modifier.isFinal(mod) && !JDK_FINAL.contains(sig)) {
                        throw new IllegalStateException("final method on non-shim ancestor " + c.getName() + "." + sig);
                    }
                    if (!Modifier.isAbstract(mod) && !Modifier.isPublic(mod) && !Modifier.isProtected(mod)) {
                        throw new IllegalStateException("package-private concrete method on non-shim ancestor " + c.getName() + "." + sig);
                    }
                }
            } else {
                for (Method m : ordered(c.getDeclaredMethods())) {
                    int mod = m.getModifiers();
                    if (Modifier.isStatic(mod) || Modifier.isPrivate(mod)) continue;
                    String sig = m.getName() + descriptor(m);
                    if (Modifier.isFinal(mod)) finals.add(sig);
                    if (!Modifier.isAbstract(mod)) concreteInShimSuper.add(sig);
                }
            }
        }

        String name = carrierName(spec);
        Spec existing = NAME_OWNERS.putIfAbsent(name, spec);
        if (existing != null && !existing.equals(spec)) {
            throw new IllegalStateException("carrier name hash collision: " + name);
        }

        List<ClassDesc> ifaceDescs = new ArrayList<>(spec.interfaces.size() + 1);
        for (Class<?> iface : spec.interfaces) {
            ifaceDescs.add(ClassDesc.of(iface.getName()));
        }
        ifaceDescs.add(spec.unknownClass ? UNKNOWN_CLASS_CARRIER : HOST_CARRIER);

        byte[] bytes = ClassFile.of().build(ClassDesc.of(name), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_FINAL | ACC_SUPER | ACC_SYNTHETIC);
            cb.withSuperclass(ClassDesc.of(spec.superclass.getName()));
            cb.withInterfaceSymbols(ifaceDescs);
            // Only a verified server map view or its iterator gets this private root.
            // A weak JNI reference alone cannot keep either the view or the levels alive.
            if (spec.interfaces.contains(Iterable.class) || spec.interfaces.contains(java.util.Collection.class)
                    || spec.interfaces.contains(java.util.Iterator.class)) {
                cb.withField("decaf$serverLevels", CD_Object.arrayType(),
                        java.lang.classfile.ClassFile.ACC_PRIVATE | ACC_SYNTHETIC);
            }

            Set<String> emitted = new HashSet<>();
            // 1. Always route Object's toString, equals, hashCode to the host model unless final.
            if (!finals.contains(TO_STRING)) {
                emitted.add(TO_STRING);
                cb.withMethodBody("toString", MethodTypeDesc.of(CD_String), ACC_PUBLIC, code -> code
                        .aload(0)
                        .invokestatic(BRIDGE, "hostToString", HOST_TO_STRING)
                        .areturn());
            }
            if (!finals.contains(EQUALS)) {
                emitted.add(EQUALS);
                cb.withMethodBody("equals", MethodTypeDesc.of(CD_boolean, CD_Object), ACC_PUBLIC, code -> code
                        .aload(0)
                        .aload(1)
                        .invokestatic(BRIDGE, "hostEquals", HOST_EQUALS)
                        .ireturn());
            }
            if (!finals.contains(HASH_CODE)) {
                emitted.add(HASH_CODE);
                cb.withMethodBody("hashCode", MethodTypeDesc.of(CD_int), ACC_PUBLIC, code -> code
                        .aload(0)
                        .invokestatic(BRIDGE, "hostHashCode", HOST_HASH_CODE)
                        .ireturn());
            }

            // 2. Superclass methods: decide per-ancestor from Facts (isShim).
            if (spec.superclass != Object.class) {
                for (Class<?> c = spec.superclass; c != null && c != Object.class; c = c.getSuperclass()) {
                    boolean cIsShim = isShim(c);
                    for (Method m : ordered(c.getDeclaredMethods())) {
                        int mod = m.getModifiers();
                        if (Modifier.isStatic(mod) || Modifier.isFinal(mod) || Modifier.isPrivate(mod)) {
                            continue;
                        }
                        String sig = m.getName() + descriptor(m);
                        if (cIsShim) {
                            // Shim ancestor: concrete methods are already bridge stubs; implement abstract ones.
                            if (!Modifier.isAbstract(mod) || concreteInShimSuper.contains(sig)) continue;
                            if (!Modifier.isPublic(mod) && !Modifier.isProtected(mod)) {
                                throw new IllegalStateException("package-private abstract " + c.getName() + "." + sig);
                            }
                            emitNamed(cb, m, emitted, finals, Modifier.isPublic(mod) ? ACC_PUBLIC : ACC_PROTECTED);
                        } else {
                            // Non-shim ancestor (stateless): override every overridable method (concrete or abstract)
                            // unless a shim subclass already overrides it.
                            if (m.isSynthetic() || concreteInShimSuper.contains(sig)) continue;
                            if (!Modifier.isPublic(mod) && !Modifier.isProtected(mod)) continue;
                            emitNamed(cb, m, emitted, finals, Modifier.isPublic(mod) ? ACC_PUBLIC : ACC_PROTECTED);
                        }
                    }
                }
                for (Class<?> iface : allInterfaces(spec.superclass)) {
                    emitInterfaceMethods(cb, iface, !isShim(iface), emitted, finals, concreteInShimSuper);
                }
            }

            // 3. Implemented interfaces (and all transitive superinterfaces): decide per-interface from Facts.
            for (Class<?> iface : spec.interfaces) {
                for (Class<?> superIface : allInterfaces(iface)) {
                    emitInterfaceMethods(cb, superIface, !isShim(superIface), emitted, finals, concreteInShimSuper);
                }
            }
        });

        ClassLoader parent = loaderFor(spec);
        return new Definer(parent).define(name, bytes);
    }

    private static ClassLoader loaderFor(Spec spec) {
        ClassLoader base = Carriers.class.getClassLoader();
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        ClassLoader sup = spec.superclass.getClassLoader();
        if (sup != null && sup != base && sup != platform) return sup;
        for (Class<?> iface : spec.interfaces) {
            ClassLoader il = iface.getClassLoader();
            if (il != null && il != base && il != platform) return il;
        }
        return base;
    }

    private static void emitInterfaceMethods(ClassBuilder cb, Class<?> iface, boolean includeDefaults,
            Set<String> emitted, Set<String> finals, Set<String> concreteInShimSuper) {
        for (Method m : ordered(iface.getDeclaredMethods())) {
            int mod = m.getModifiers();
            if (Modifier.isStatic(mod) || Modifier.isPrivate(mod) || Modifier.isFinal(mod)) continue;
            if (!Modifier.isAbstract(mod) && (!includeDefaults || !m.isDefault())) continue;
            String sig = m.getName() + descriptor(m);
            if (concreteInShimSuper.contains(sig)) continue;
            if (!Modifier.isPublic(mod) && !Modifier.isProtected(mod)) {
                throw new IllegalStateException("package-private abstract " + iface.getName() + "." + sig);
            }
            emitNamed(cb, m, emitted, finals, ACC_PUBLIC);
        }
    }

    private static void emitNamed(ClassBuilder cb, Method m, Set<String> emitted, Set<String> finals, int access) {
        String desc = descriptor(m);
        String sig = m.getName() + desc;
        if (finals.contains(sig) || !emitted.add(sig)) return;
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(desc);
        String owner = internal(m.getDeclaringClass());
        cb.withMethodBody(m.getName(), mt, access, code -> {
            code.ldc(owner).ldc(m.getName()).ldc(desc).aload(0).invokestatic(BRIDGE, "arg", ARG);
            boxArgs(code, mt, 1);
            code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
            unbox(code, mt.returnType());
        });
    }

    private static void boxArgs(CodeBuilder code, MethodTypeDesc mt, int slot) {
        code.loadConstant(mt.parameterCount()).anewarray(CD_Object);
        for (int i = 0; i < mt.parameterCount(); i++) {
            ClassDesc p = mt.parameterType(i);
            code.dup().loadConstant(i);
            code.loadLocal(TypeKind.from(p), slot);
            box(code, p);
            code.invokestatic(BRIDGE, "arg", ARG).aastore();
            slot += TypeKind.from(p).slotSize();
        }
    }

    private static void box(CodeBuilder code, ClassDesc t) {
        if (!t.isPrimitive()) return;
        ClassDesc w = switch (t.descriptorString()) {
            case "Z" -> CD_Boolean;
            case "B" -> CD_Byte;
            case "C" -> CD_Character;
            case "S" -> CD_Short;
            case "I" -> CD_Integer;
            case "J" -> CD_Long;
            case "F" -> CD_Float;
            case "D" -> CD_Double;
            default -> throw new IllegalArgumentException(t.descriptorString());
        };
        code.invokestatic(w, "valueOf", MethodTypeDesc.of(w, t));
    }

    private static void unbox(CodeBuilder code, ClassDesc t) {
        switch (t.descriptorString()) {
            case "V" -> code.pop().return_();
            case "Z" -> code.invokestatic(BRIDGE, "unZ", MethodTypeDesc.of(CD_boolean, CD_Object)).ireturn();
            case "B", "C", "S", "I" -> code.invokestatic(BRIDGE, "unI", MethodTypeDesc.of(CD_int, CD_Object)).ireturn();
            case "J" -> code.invokestatic(BRIDGE, "unJ", MethodTypeDesc.of(CD_long, CD_Object)).lreturn();
            case "F" -> code.invokestatic(BRIDGE, "unF", MethodTypeDesc.of(CD_float, CD_Object)).freturn();
            case "D" -> code.invokestatic(BRIDGE, "unD", MethodTypeDesc.of(CD_double, CD_Object)).dreturn();
            default -> code.checkcast(t).areturn();
        }
    }

    private static Set<Class<?>> allInterfaces(Class<?> type) {
        var out = new LinkedHashSet<Class<?>>();
        var pending = new ArrayDeque<Class<?>>();
        for (Class<?> c = type; c != null; c = c.getSuperclass()) {
            if (c.isInterface()) pending.add(c);
            for (Class<?> i : c.getInterfaces()) pending.add(i);
        }
        while (!pending.isEmpty()) {
            Class<?> i = pending.removeFirst();
            if (out.add(i)) {
                for (Class<?> parent : i.getInterfaces()) pending.add(parent);
            }
        }
        return out;
    }

    private static Method[] ordered(Method[] methods) {
        Arrays.sort(methods, Comparator.comparing(Method::getName)
                .thenComparing(Carriers::descriptor)
                .thenComparing(m -> m.getDeclaringClass().getName()));
        return methods;
    }

    private static String descriptor(Method m) {
        return MethodType.methodType(m.getReturnType(), m.getParameterTypes()).descriptorString();
    }

    private static String internal(Class<?> type) {
        return type.getName().replace('.', '/');
    }

    private static final class Definer extends ClassLoader {
        Definer(ClassLoader parent) {
            super("decaf-carrier", parent);
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            return switch (name) {
                case "decaf.rt.Bridge" -> Bridge.class;
                case "decaf.rt.HostCarrier" -> HostCarrier.class;
                case "decaf.rt.UnknownClassCarrier" -> UnknownClassCarrier.class;
                case "decaf.rt.Refused" -> Refused.class;
                default -> super.loadClass(name, resolve);
            };
        }

        Class<?> define(String name, byte[] bytes) {
            return defineClass(name, bytes, 0, bytes.length);
        }
    }

    private static MethodHandle allocator() {
        try {
            Class<?> type = Class.forName("sun.misc.Unsafe");
            Field field = type.getDeclaredField("theUnsafe");
            field.setAccessible(true);
            return MethodHandles.lookup()
                    .findVirtual(type, "allocateInstance", MethodType.methodType(Object.class, Class.class))
                    .bindTo(field.get(null));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }
}
