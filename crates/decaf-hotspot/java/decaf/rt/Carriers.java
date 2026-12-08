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

    private record Spec(Class<?> superclass, boolean superclassIsShim, List<Class<?>> interfaces,
            List<Boolean> interfaceIsShim, boolean unknownClass) {}

    private static final ConcurrentHashMap<Spec, Class<?>> CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Spec> NAME_OWNERS = new ConcurrentHashMap<>();
    private static final Class<?> NONE = Void.class;

    /** Called on bridge shutdown so a later session with a different shim surface starts clean. */
    static void reset() {
        CACHE.clear();
        NAME_OWNERS.clear();
    }

    /**
     * Native check backed by Rust's immutable session {@code Facts} table without taking
     * {@code STATE}, so carrier generation can distinguish shim classes from external
     * library/JDK ancestors and interfaces without deadlocking.
     */
    static native boolean isShimClass(String internalName);

    static boolean isShim(Class<?> cls) {
        if (cls == null || cls.isPrimitive() || cls.isArray()) return false;
        try {
            return isShimClass(internal(cls));
        } catch (UnsatisfiedLinkError unavailable) {
            return false;
        }
    }

    /**
     * B5: whether {@code internalName} is a {@code final} concrete shim whose entire superclass
     * chain up to {@code Object} consists only of shims (or stateless {@code java.lang.Record})
     * and which inherits no unguarded non-shim interface {@code default} methods.
     */
    static boolean isSafeFinalShim(String internalName) {
        try {
            Class<?> cls = load(internalName);
            if (cls == null || cls.isInterface() || cls.isEnum()
                    || !Modifier.isFinal(cls.getModifiers()) || !isShim(cls)) {
                return false;
            }
            for (Class<?> s = cls.getSuperclass(); s != null && s != Object.class; s = s.getSuperclass()) {
                if (s == Record.class) continue;
                if (!isShim(s)) return false;
            }
            Set<String> shimConcrete = new HashSet<>();
            for (Class<?> c = cls; c != null && c != Object.class; c = c.getSuperclass()) {
                if (!isShim(c)) continue;
                for (Method m : c.getDeclaredMethods()) {
                    int mod = m.getModifiers();
                    if (!Modifier.isStatic(mod) && !Modifier.isAbstract(mod) && !Modifier.isPrivate(mod)) {
                        shimConcrete.add(m.getName() + descriptor(m));
                    }
                }
            }
            for (Class<?> iface : allInterfaces(cls)) {
                if (isShim(iface)) continue;
                for (Method m : iface.getDeclaredMethods()) {
                    int mod = m.getModifiers();
                    if (m.isDefault() && !Modifier.isStatic(mod) && !Modifier.isPrivate(mod)) {
                        if (!shimConcrete.contains(m.getName() + descriptor(m))) {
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
            Class<?> declared = load(declaredInternal);
            if (declared == null || !carrierable(declared)) return null;

            Class<?> superclass;
            boolean superclassIsShim;
            if (!declared.isInterface()) {
                if (declared != Object.class && !declaredIsShim
                        && !declaredInternal.equals("com/mojang/serialization/MapCodec")
                        && load("decaf/impl/" + declaredInternal + "$$Impl") == null) {
                    return null;
                }
                superclass = declared;
                superclassIsShim = declaredIsShim;
            } else {
                superclass = Object.class;
                superclassIsShim = false;
            }

            List<Class<?>> rawIfaces = new ArrayList<>();
            List<Boolean> rawIfaceShim = new ArrayList<>();
            if (declared.isInterface()) {
                rawIfaces.add(declared);
                rawIfaceShim.add(declaredIsShim);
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
                            superclassIsShim = true;
                        }
                    } else if (declared == Object.class || declared.isInterface()
                            || declared.isAssignableFrom(cand)) {
                        rawIfaces.add(cand);
                        rawIfaceShim.add(extraIsShim[i]);
                    }
                }
            }

            // Prune interfaces already implemented by superclass or by a more specific interface.
            List<Class<?>> keptIfaces = new ArrayList<>();
            List<Boolean> keptIfaceShim = new ArrayList<>();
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
                    keptIfaceShim.add(rawIfaceShim.get(i));
                }
            }

            // Never fabricate a bare Object carrier with no real supertype or interface.
            if (superclass == Object.class && keptIfaces.isEmpty()) return null;

            // Sort interfaces canonically so Spec equality and generated carrier names are
            // deterministic regardless of extraTypes order or encounter order.
            if (keptIfaces.size() > 1) {
                List<Class<?>> unsorted = keptIfaces;
                Integer[] order = new Integer[unsorted.size()];
                for (int i = 0; i < order.length; i++) order[i] = i;
                Arrays.sort(order, Comparator.comparing(i -> unsorted.get(i).getName()));
                List<Class<?>> sortedIfaces = new ArrayList<>(order.length);
                List<Boolean> sortedFlags = new ArrayList<>(order.length);
                for (int idx : order) {
                    sortedIfaces.add(unsorted.get(idx));
                    sortedFlags.add(keptIfaceShim.get(idx));
                }
                keptIfaces = sortedIfaces;
                keptIfaceShim = sortedFlags;
            }

            Spec spec = new Spec(superclass, superclassIsShim,
                    List.copyOf(keptIfaces), List.copyOf(keptIfaceShim), unknownClass);
            Class<?> carrier = CACHE.computeIfAbsent(spec, Carriers::generateOrNone);
            if (carrier == NONE) return null;
            return (Object) ALLOCATE.invokeExact(carrier);
        } catch (Throwable unavailable) {
            return null;
        }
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
        StringBuilder key = new StringBuilder(128);
        key.append(spec.superclass.getName())
                .append('|').append(spec.superclassIsShim ? '1' : '0')
                .append('|').append(spec.unknownClass ? 'U' : 'K');
        for (int i = 0; i < spec.interfaces.size(); i++) {
            key.append('|').append(spec.interfaces.get(i).getName())
                    .append(':').append(spec.interfaceIsShim.get(i) ? '1' : '0');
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

    private static boolean hasAccessibleInstanceFields(Class<?> c) {
        for (Field f : c.getDeclaredFields()) {
            int mod = f.getModifiers();
            if (!Modifier.isStatic(mod) && (Modifier.isPublic(mod) || Modifier.isProtected(mod))) {
                return true;
            }
        }
        return false;
    }

    /**
     * Whether {@code c} is a direct {@code SpikeShimGen} {@code $$Impl}-backed {@code java.*}
     * class (such as {@code java.util.concurrent.CompletableFuture}) where the JVM forbids
     * split-package access to package-private members and every public/protected method is
     * overridable and overridden by the carrier.
     */
    private static boolean isJdkLibraryAdapter(Spec spec, Class<?> c) {
        return !spec.superclassIsShim
                && c == spec.superclass
                && c.getName().startsWith("java.")
                && load("decaf/impl/" + internal(c) + "$$Impl") != null;
    }

    private static Class<?> generate(Spec spec) {
        // B4: verify every non-shim superclass ancestor has no unguarded state or unoverridable
        // concrete methods. Decide shim vs non-shim strictly from Facts.
        Set<String> finals = new HashSet<>(JDK_FINAL);
        Set<String> concreteInShimSuper = new HashSet<>();
        for (Class<?> c = spec.superclass; c != null && c != Object.class; c = c.getSuperclass()) {
            boolean cIsShim = isShim(c);
            if (!cIsShim) {
                boolean jdkAdapter = isJdkLibraryAdapter(spec, c);
                if (hasAccessibleInstanceFields(c) || (!jdkAdapter && hasInstanceFields(c))) {
                    throw new IllegalStateException("stateful non-shim ancestor " + c.getName());
                }
                for (Method m : ordered(c.getDeclaredMethods())) {
                    int mod = m.getModifiers();
                    if (Modifier.isStatic(mod) || Modifier.isPrivate(mod)) continue;
                    boolean accessible = Modifier.isPublic(mod) || Modifier.isProtected(mod);
                    String sig = m.getName() + descriptor(m);
                    if (Modifier.isFinal(mod) && !JDK_FINAL.contains(sig)) {
                        if (accessible || !jdkAdapter) {
                            throw new IllegalStateException("final method on non-shim ancestor " + c.getName() + "." + sig);
                        }
                    }
                    if (!Modifier.isAbstract(mod) && !accessible && !jdkAdapter) {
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
