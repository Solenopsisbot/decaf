package decaf.rt;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

import java.io.IOException;
import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.TypeKind;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Generates the shim classes for a facts file ({@code tools/api_facts.py}).
 *
 * <p>A shim has the game's (or loader's) class name, supertypes and the exact members the
 * mods reference, and nothing else: no Mojang code. Every method body hands the call to
 * {@link Bridge#call} with the member's id (its index among the facts file's M/F lines, the
 * same numbering the Rust adapter reads). Fields become static accessors ({@code $g$name},
 * {@code $gf$name}) because a field read has no code to hook: {@link ModClassLoader}
 * rewrites the mods' {@code getstatic}/{@code getfield} on a shim into calls to them.
 *
 * <p>Interfaces also get a concrete {@code decaf/impl/<name>$$Impl}: the class Rust
 * instantiates (AllocObject, no constructor) for a host value whose declared type is that
 * interface. Library and JDK interfaces that appear as a shim member's declared type get one
 * too, dispatching their abstract methods by name ({@link Bridge#callNamed}).
 *
 * <p>Usage: {@code java decaf.rt.SpikeShimGen facts.txt outDir}
 */
final class SpikeShimGen {
    record Cls(int flags, String name, String sup, List<String> ifaces, boolean known) {
        boolean isInterface() {
            return (flags & ACC_INTERFACE) != 0;
        }

        boolean isEnum() {
            return (flags & ACC_ENUM) != 0 && "java/lang/Enum".equals(sup);
        }
    }

    record Mem(char kind, int id, int flags, String owner, String name, String desc, boolean known) {
        boolean isStatic() {
            return (flags & ACC_STATIC) != 0;
        }
    }

    static final ClassDesc BRIDGE = ClassDesc.ofInternalName("decaf/rt/Bridge");
    static final ClassDesc MARKER = ClassDesc.ofInternalName("decaf/rt/Marker");
    static final MethodTypeDesc MARKER_CTOR = MethodTypeDesc.of(CD_void, MARKER);
    static final MethodTypeDesc ENUM_MARKER_CTOR = MethodTypeDesc.of(CD_void, CD_String, CD_int, MARKER);
    static final MethodTypeDesc CALL = MethodTypeDesc.ofDescriptor(
            "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;");
    static final MethodTypeDesc CALL_NAMED = MethodTypeDesc.ofDescriptor(
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;");
    static final MethodTypeDesc ARG = MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/Object;");

    /** Object's final methods: never redeclared by any shim. */
    static final Set<String> JDK_FINAL = Set.of(
            "getClass()Ljava/lang/Class;", "notify()V", "notifyAll()V", "wait()V", "wait(J)V", "wait(JI)V");
    /** Enum's final methods: never redeclared by an enum shim (its real ones answer). */
    static final Set<String> ENUM_FINAL = Set.of(
            "name()Ljava/lang/String;", "ordinal()I", "equals(Ljava/lang/Object;)Z", "hashCode()I",
            "getDeclaringClass()Ljava/lang/Class;", "describeConstable()Ljava/util/Optional;",
            "clone()Ljava/lang/Object;", "finalize()V");

    final Map<String, Cls> classes = new LinkedHashMap<>();
    final Map<String, List<Mem>> members = new HashMap<>();
    final Map<String, List<String>> enumConstants = new HashMap<>();
    final Set<String> declaredTypes = new LinkedHashSet<>();
    final Path out;

    SpikeShimGen(Path out) {
        this.out = out;
    }

    public static void main(String[] args) throws IOException {
        SpikeShimGen gen = new SpikeShimGen(Path.of(args[1]));
        gen.read(Path.of(args[0]));
        int n = gen.generate();
        System.out.println("shimgen: " + n + " classes, " + gen.classes.size() + " shims");
    }

    /** The facts file, numbering M/F lines in file order (Rust numbers them the same way). */
    void read(Path facts) throws IOException {
        int id = 0;
        for (String line : Files.readAllLines(facts)) {
            String[] p = line.split(" ");
            switch (p[0]) {
                case "C" -> classes.put(p[2], new Cls(Integer.decode(p[1]), p[2], p[3],
                        p[4].equals("-") ? List.of() : List.of(p[4].split(",")), p[5].equals("known")));
                case "M", "F" -> {
                    Mem m = new Mem(p[0].charAt(0), id++, Integer.decode(p[1]), p[2], p[3], p[4], p[5].equals("known"));
                    members.computeIfAbsent(m.owner, k -> new ArrayList<>()).add(m);
                    String desc = m.kind == 'M' ? MethodTypeDesc.ofDescriptor(m.desc).returnType().descriptorString() : m.desc;
                    if (desc.startsWith("L")) declaredTypes.add(desc.substring(1, desc.length() - 1));
                }
                case "E" -> enumConstants.computeIfAbsent(p[1], k -> new ArrayList<>()).add(p[2]);
                default -> throw new IllegalStateException(line);
            }
        }
    }

    int generate() throws IOException {
        int n = 0;
        for (Cls c : classes.values()) {
            write(c.name, c.isInterface() ? iface(c) : cls(c));
            n++;
            if (c.isInterface()) {
                write(implName(c.name), shimInterfaceImpl(c));
                n++;
            }
        }
        // Library/JDK interfaces some shim member declares as its type.
        for (String t : declaredTypes) {
            if (classes.containsKey(t)) continue;
            Class<?> k;
            try {
                k = Class.forName(t.replace('/', '.'), false, SpikeShimGen.class.getClassLoader());
            } catch (ClassNotFoundException | LinkageError e) {
                continue;
            }
            if (k.isSealed() || Modifier.isFinal(k.getModifiers()) || k.isPrimitive() || k.isArray()
                    || t.startsWith("java/lang/") || !Modifier.isPublic(k.getModifiers())) {
                continue; // nothing may extend it: a host value of this type is a counted refusal
            }
            write(implName(t), k.isInterface() ? libraryInterfaceImpl(k) : libraryClassImpl(k));
            n++;
        }
        return n;
    }

    static String implName(String iface) {
        return "decaf/impl/" + iface + "$$Impl";
    }

    void write(String name, byte[] bytes) throws IOException {
        Path p = out.resolve(name + ".class");
        Files.createDirectories(p.getParent());
        Files.write(p, bytes);
    }

    // ---- classes ---------------------------------------------------------------------------

    byte[] cls(Cls c) {
        ClassDesc self = ClassDesc.ofInternalName(c.name);
        return ClassFile.of().build(self, cb -> {
            // Never abstract or final: Rust allocates host values of this class, and mods
            // subclass it.
            cb.withFlags(ACC_PUBLIC | ACC_SUPER | (c.isEnum() ? ACC_ENUM : 0));
            cb.withSuperclass(ClassDesc.ofInternalName(c.sup));
            cb.withInterfaceSymbols(c.ifaces.stream().map(ClassDesc::ofInternalName).toList());
            markerCtor(cb, c);
            MutableContainerShim.declare(cb, c.name);
            Set<String> declared = new HashSet<>();
            List<String> constants = c.isEnum() ? enumConstants.getOrDefault(c.name, List.of()) : List.of();
            for (Mem m : members.getOrDefault(c.name, List.of())) {
                if (m.kind == 'F') {
                    if (constants.contains(m.name)) continue; // a real enum constant field
                    fieldAccessors(cb, c, m);
                    continue;
                }
                String sig = m.name + m.desc;
                if (m.name.equals("<clinit>") || JDK_FINAL.contains(sig)) continue;
                if (c.isEnum() && (ENUM_FINAL.contains(sig) || sig.startsWith("compareTo("))) continue;
                if (c.isEnum() && (sig.equals("values()[L" + c.name + ";")
                        || sig.equals("valueOf(Ljava/lang/String;)L" + c.name + ";"))) continue;
                if (m.name.equals("<init>")) {
                    if (c.isEnum() || (MutableContainerShim.applies(c.name)
                            && m.desc.equals(MutableContainerShim.CTOR.descriptorString()))) continue;
                    shimCtor(cb, c, m);
                } else {
                    method(cb, m, m.isStatic() ? ACC_PUBLIC | ACC_STATIC : ACC_PUBLIC, false);
                }
                declared.add(sig);
            }
            // Abstract methods of the shim interfaces it implements, so a host value of
            // this class answers them (Block answers ItemLike.asItem()).
            for (Mem m : interfaceAbstracts(c, new HashSet<>())) {
                if (declared.add(m.name + m.desc) && !JDK_FINAL.contains(m.name + m.desc)) {
                    method(cb, m, ACC_PUBLIC, false);
                }
            }
            if (c.isEnum()) enumBody(cb, c, constants);
            // Record's abstract members, when the facts didn't name them: the host answers.
            if ("java/lang/Record".equals(c.sup)) {
                for (String[] om : new String[][] {{"equals", "(Ljava/lang/Object;)Z"}, {"hashCode", "()I"},
                        {"toString", "()Ljava/lang/String;"}}) {
                    if (!declared.add(om[0] + om[1])) continue;
                    MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(om[1]);
                    cb.withMethodBody(om[0], mt, ACC_PUBLIC, code -> {
                        code.ldc(c.name).ldc(om[0]).ldc(om[1]).aload(0).invokestatic(BRIDGE, "arg", ARG);
                        args(code, mt, 1);
                        code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
                        unbox(code, mt.returnType());
                    });
                }
            }
        });
    }

    /** {@code <init>(Marker)}: the chain every shim constructor runs instead of real code. */
    void markerCtor(ClassBuilder cb, Cls c) {
        if (c.isEnum()) {
            cb.withMethodBody(INIT_NAME, ENUM_MARKER_CTOR, ACC_PROTECTED, code -> code
                    .aload(0).aload(1).iload(2)
                    .invokespecial(CD_Enum, INIT_NAME, MethodTypeDesc.of(CD_void, CD_String, CD_int))
                    .return_());
            return;
        }
        Cls sup = classes.get(c.sup);
        cb.withMethodBody(INIT_NAME, MARKER_CTOR, ACC_PUBLIC, code -> {
            code.aload(0);
            if (sup != null && !sup.isInterface()) {
                code.aload(1).invokespecial(ClassDesc.ofInternalName(sup.name), INIT_NAME, MARKER_CTOR);
            } else {
                code.invokespecial(ClassDesc.ofInternalName(c.sup), INIT_NAME, MTD_void);
            }
            code.return_();
        });
    }

    /** A constructor with the real signature: marker chain, then the host builds the object. */
    void shimCtor(ClassBuilder cb, Cls c, Mem m) {
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(m.desc);
        cb.withMethodBody(INIT_NAME, mt, ACC_PUBLIC, code -> {
            code.aload(0).aconst_null().invokespecial(ClassDesc.ofInternalName(c.name), INIT_NAME, MARKER_CTOR);
            dispatch(code, m.id, true, mt, 1);
            code.pop().return_();
        });
    }

    void enumBody(ClassBuilder cb, Cls c, List<String> constants) {
        ClassDesc self = ClassDesc.ofInternalName(c.name);
        ClassDesc arr = self.arrayType();
        for (String k : constants) {
            cb.withField(k, self, ACC_PUBLIC | ACC_STATIC | ACC_FINAL | ACC_ENUM);
        }
        cb.withField("$VALUES", arr, ACC_PRIVATE | ACC_STATIC | ACC_FINAL | ACC_SYNTHETIC);
        cb.withMethodBody(CLASS_INIT_NAME, MTD_void, ACC_STATIC, code -> {
            for (int i = 0; i < constants.size(); i++) {
                code.new_(self).dup().ldc(constants.get(i)).loadConstant(i).aconst_null()
                        .invokespecial(self, INIT_NAME, ENUM_MARKER_CTOR)
                        .putstatic(self, constants.get(i), self);
            }
            code.loadConstant(constants.size()).anewarray(self);
            for (int i = 0; i < constants.size(); i++) {
                code.dup().loadConstant(i).getstatic(self, constants.get(i), self).aastore();
            }
            code.putstatic(self, "$VALUES", arr).return_();
        });
        cb.withMethodBody("values", MethodTypeDesc.of(arr), ACC_PUBLIC | ACC_STATIC, code -> code
                .getstatic(self, "$VALUES", arr)
                .invokevirtual(arr, "clone", MethodTypeDesc.of(CD_Object))
                .checkcast(arr).areturn());
        cb.withMethodBody("valueOf", MethodTypeDesc.of(self, CD_String), ACC_PUBLIC | ACC_STATIC, code -> code
                .ldc(self).aload(0)
                .invokestatic(CD_Enum, "valueOf", MethodTypeDesc.of(CD_Enum, CD_Class, CD_String))
                .checkcast(self).areturn());
    }

    void fieldAccessors(ClassBuilder cb, Cls c, Mem m) {
        ClassDesc type = ClassDesc.ofDescriptor(m.desc);
        ClassDesc self = ClassDesc.ofInternalName(c.name);
        int access = ACC_PUBLIC | ACC_STATIC;
        if (m.isStatic() || c.isInterface()) {
            cb.withMethodBody("$g$" + m.name, MethodTypeDesc.of(type), access, code -> {
                code.loadConstant(m.id).invokestatic(BRIDGE, "getStatic", MethodTypeDesc.of(CD_Object, CD_int));
                refuseCountedNull(code, self, m.name, type);
                unbox(code, type);
            });
            cb.withMethodBody("$p$" + m.name, MethodTypeDesc.of(CD_void, type), access, code -> {
                code.loadConstant(m.id);
                load(code, type, 0);
                box(code, type);
                code.invokestatic(BRIDGE, "putStatic", MethodTypeDesc.of(CD_void, CD_int, CD_Object)).return_();
            });
        } else {
            cb.withMethodBody("$gf$" + m.name, MethodTypeDesc.of(type, self), access, code -> {
                code.loadConstant(m.id).aload(0).invokestatic(BRIDGE, "arg", ARG)
                        .invokestatic(BRIDGE, "getField", MethodTypeDesc.of(CD_Object, CD_int, CD_Object));
                unbox(code, type);
            });
            cb.withMethodBody("$pf$" + m.name, MethodTypeDesc.of(CD_void, self, type), access, code -> {
                code.loadConstant(m.id).aload(0);
                load(code, type, 1);
                box(code, type);
                code.invokestatic(BRIDGE, "putField", MethodTypeDesc.of(CD_void, CD_int, CD_Object, CD_Object)).return_();
            });
        }
    }

    // ---- interfaces ------------------------------------------------------------------------

    byte[] iface(Cls c) {
        return ClassFile.of().build(ClassDesc.ofInternalName(c.name), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_INTERFACE | ACC_ABSTRACT);
            cb.withSuperclass(CD_Object);
            cb.withInterfaceSymbols(c.ifaces.stream().map(ClassDesc::ofInternalName).toList());
            for (Mem m : members.getOrDefault(c.name, List.of())) {
                if (m.kind == 'M' && JDK_FINAL.contains(m.name + m.desc)) continue;
                if (m.kind == 'F') {
                    fieldAccessors(cb, c, m);
                } else if (m.name.equals("<clinit>") || m.name.equals("<init>") || JDK_FINAL.contains(m.name + m.desc)) {
                    continue;
                } else if (m.isStatic()) {
                    method(cb, m, ACC_PUBLIC | ACC_STATIC, true);
                } else if (abstractInInterface(m)) {
                    cb.withMethod(m.name, MethodTypeDesc.ofDescriptor(m.desc), ACC_PUBLIC | ACC_ABSTRACT, mb -> {});
                } else {
                    method(cb, m, ACC_PUBLIC, true); // a default method: the host answers
                }
            }
        });
    }

    static boolean abstractInInterface(Mem m) {
        return !m.known || (m.flags & ACC_ABSTRACT) != 0;
    }

    /** Abstract instance methods across a type's shim interfaces (and theirs), for an Impl. */
    List<Mem> interfaceAbstracts(Cls c, Set<String> seen) {
        List<Mem> out = new ArrayList<>();
        for (String i : c.ifaces) {
            Cls ic = classes.get(i);
            if (ic == null || !seen.add(i)) continue;
            for (Mem m : members.getOrDefault(i, List.of())) {
                if (m.kind == 'M' && !m.isStatic() && !m.name.startsWith("<") && abstractInInterface(m)) out.add(m);
            }
            out.addAll(interfaceAbstracts(ic, seen));
        }
        // The superclass's interfaces too.
        Cls sup = classes.get(c.sup);
        if (sup != null && !c.isInterface()) out.addAll(interfaceAbstracts(sup, seen));
        return out;
    }

    static void emitHostObjectMethods(ClassBuilder cb, Set<String> seen) {
        if (seen.add("toString()Ljava/lang/String;")) {
            cb.withMethodBody("toString", MethodTypeDesc.of(CD_String), ACC_PUBLIC, code -> code
                    .aload(0)
                    .invokestatic(BRIDGE, "hostToString", MethodTypeDesc.of(CD_String, CD_Object))
                    .areturn());
        }
        if (seen.add("equals(Ljava/lang/Object;)Z")) {
            cb.withMethodBody("equals", MethodTypeDesc.of(CD_boolean, CD_Object), ACC_PUBLIC, code -> code
                    .aload(0)
                    .aload(1)
                    .invokestatic(BRIDGE, "hostEquals", MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object))
                    .ireturn());
        }
        if (seen.add("hashCode()I")) {
            cb.withMethodBody("hashCode", MethodTypeDesc.of(CD_int), ACC_PUBLIC, code -> code
                    .aload(0)
                    .invokestatic(BRIDGE, "hostHashCode", MethodTypeDesc.of(CD_int, CD_Object))
                    .ireturn());
        }
    }

    byte[] shimInterfaceImpl(Cls c) {
        Cls self = new Cls(0, c.name, "java/lang/Object", List.of(c.name), true);
        return ClassFile.of().build(ClassDesc.ofInternalName(implName(c.name)), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_SUPER | ACC_SYNTHETIC);
            cb.withSuperclass(CD_Object);
            cb.withInterfaceSymbols(ClassDesc.ofInternalName(c.name));
            Set<String> seen = new HashSet<>();
            emitHostObjectMethods(cb, seen);
            for (Mem m : interfaceAbstracts(self, new HashSet<>())) {
                if (seen.add(m.name + m.desc) && !JDK_FINAL.contains(m.name + m.desc)) method(cb, m, ACC_PUBLIC, false);
            }
            // Library superinterfaces' abstract methods (Registry extends Keyable).
            for (String lib : libSuperInterfaces(c, new HashSet<>())) {
                try {
                    Class<?> k = Class.forName(lib.replace('/', '.'), false, SpikeShimGen.class.getClassLoader());
                    namedMethods(cb, k, seen);
                } catch (ClassNotFoundException | LinkageError e) {
                    // absent library: nothing to implement
                }
            }
        });
    }

    Set<String> libSuperInterfaces(Cls c, Set<String> seen) {
        Set<String> out = new LinkedHashSet<>();
        for (String i : c.ifaces) {
            if (!seen.add(i)) continue;
            Cls ic = classes.get(i);
            if (ic == null) out.add(i);
            else out.addAll(libSuperInterfaces(ic, seen));
        }
        return out;
    }

    /** Reflection does not specify an order. Fix it before selecting duplicate signatures
     * or allocating constant-pool entries for generated library adapters. */
    static Method[] ordered(Method[] methods) {
        java.util.Arrays.sort(methods, java.util.Comparator.comparing(Method::getName)
                .thenComparing(m -> java.lang.invoke.MethodType.methodType(m.getReturnType(),
                        m.getParameterTypes()).descriptorString())
                .thenComparing(m -> m.getDeclaringClass().getName()));
        return methods;
    }

    byte[] libraryInterfaceImpl(Class<?> k) {
        return ClassFile.of().build(ClassDesc.ofInternalName(implName(k.getName().replace('.', '/'))), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_SUPER | ACC_SYNTHETIC);
            cb.withSuperclass(CD_Object);
            cb.withInterfaceSymbols(ClassDesc.ofInternalName(k.getName().replace('.', '/')));
            // A host-owned interface value can be a counted placeholder. Even a default
            // method must first ask the host whether this particular receiver is modelled.
            Set<String> seen = new HashSet<>();
            emitHostObjectMethods(cb, seen);
            for (Method method : ordered(k.getMethods())) {
                if (!Modifier.isStatic(method.getModifiers())) named(cb, method, seen, ACC_PUBLIC);
            }
        });
    }

    /**
     * A subclass of a library class (DFU's {@code MapCodec}) that Rust allocates for a host
     * value declared as that class. It has no constructor (AllocObject runs none) and
     * overrides every overridable method, so the host answers each one; a final method would
     * run the library's code on an object it never built, so such a class gets no Impl
     * when its final methods are public.
     */
    byte[] libraryClassImpl(Class<?> k) {
        String name = k.getName().replace('.', '/');
        return ClassFile.of().build(ClassDesc.ofInternalName(implName(name)), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_SUPER | ACC_SYNTHETIC);
            cb.withSuperclass(ClassDesc.ofInternalName(name));
            Set<String> seen = new HashSet<>();
            emitHostObjectMethods(cb, seen);
            for (Class<?> c = k; c != null && c != Object.class; c = c.getSuperclass()) {
                for (Method m : ordered(c.getDeclaredMethods())) {
                    int mod = m.getModifiers();
                    if (Modifier.isStatic(mod) || Modifier.isFinal(mod) || Modifier.isPrivate(mod) || m.isSynthetic()
                            || !(Modifier.isPublic(mod) || Modifier.isProtected(mod))) continue;
                    named(cb, m, seen, Modifier.isPublic(mod) ? ACC_PUBLIC : ACC_PROTECTED);
                }
            }
            for (Class<?> i : k.getInterfaces()) namedMethods(cb, i, seen);
        });
    }

    void named(ClassBuilder cb, Method m, Set<String> seen, int access) {
        String desc = java.lang.invoke.MethodType.methodType(m.getReturnType(), m.getParameterTypes())
                .toMethodDescriptorString();
        if (!seen.add(m.getName() + desc) || JDK_FINAL.contains(m.getName() + desc)) return;
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(desc);
        String owner = m.getDeclaringClass().getName().replace('.', '/');
        cb.withMethodBody(m.getName(), mt, access, code -> {
            code.ldc(owner).ldc(m.getName()).ldc(desc).aload(0).invokestatic(BRIDGE, "arg", ARG);
            args(code, mt, 1);
            code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
            unbox(code, mt.returnType());
        });
    }

    /** Every abstract method of a library interface, dispatched by name. */
    void namedMethods(ClassBuilder cb, Class<?> k, Set<String> seen) {
        for (Method m : ordered(k.getMethods())) {
            if (!Modifier.isAbstract(m.getModifiers()) || Modifier.isStatic(m.getModifiers())) continue;
            String desc = java.lang.invoke.MethodType.methodType(m.getReturnType(), m.getParameterTypes())
                    .toMethodDescriptorString();
            if (!seen.add(m.getName() + desc) || JDK_FINAL.contains(m.getName() + desc)) continue;
            MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(desc);
            String owner = m.getDeclaringClass().getName().replace('.', '/');
            cb.withMethodBody(m.getName(), mt, ACC_PUBLIC, code -> {
                code.ldc(owner).ldc(m.getName()).ldc(desc).aload(0).invokestatic(BRIDGE, "arg", ARG);
                args(code, mt, 1);
                code.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
                unbox(code, mt.returnType());
            });
        }
    }

    // ---- bodies ----------------------------------------------------------------------------

    void method(ClassBuilder cb, Mem m, int flags, boolean onInterface) {
        MethodTypeDesc mt = MethodTypeDesc.ofDescriptor(m.desc);
        boolean instance = (flags & ACC_STATIC) == 0;
        cb.withMethodBody(m.name, mt, flags, code -> {
            String result = mt.returnType().descriptorString();
            if (BridgeLanes.enabled() && mt.parameterCount() == 0 && switch (result) {
                case "Z", "B", "C", "S", "I", "J" -> true;
                default -> false;
            }) {
                code.loadConstant(m.id);
                if (instance) code.aload(0);
                else code.aconst_null();
                code.invokestatic(BRIDGE, "invoke0", MethodTypeDesc.of(CD_long, CD_int, CD_Object));
                if (result.equals("J")) code.lreturn();
                else code.l2i().ireturn();
            } else {
                dispatch(code, m.id, instance, mt, instance ? 1 : 0);
                unbox(code, mt.returnType());
            }
        });
    }

    /** Push member id, receiver (or null) and the boxed arguments; call Bridge.call. */
    static void dispatch(CodeBuilder code, int id, boolean instance, MethodTypeDesc mt, int firstSlot) {
        code.loadConstant(id);
        dispatchArguments(code, instance, mt, firstSlot);
    }

    static void dispatchArguments(CodeBuilder code, boolean instance, MethodTypeDesc mt, int firstSlot) {
        if (instance) code.aload(0).invokestatic(BRIDGE, "arg", ARG);
        else code.aconst_null();
        args(code, mt, firstSlot);
        code.invokestatic(BRIDGE, "call", CALL);
    }

    static void args(CodeBuilder code, MethodTypeDesc mt, int slot) {
        code.loadConstant(mt.parameterCount()).anewarray(CD_Object);
        for (int i = 0; i < mt.parameterCount(); i++) {
            ClassDesc p = mt.parameterType(i);
            code.dup().loadConstant(i);
            load(code, p, slot);
            box(code, p);
            code.invokestatic(BRIDGE, "arg", ARG).aastore();
            slot += TypeKind.from(p).slotSize();
        }
    }

    static void load(CodeBuilder code, ClassDesc t, int slot) {
        code.loadLocal(TypeKind.from(t), slot);
    }

    static void box(CodeBuilder code, ClassDesc t) {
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

    /** A static reference field the host does not model answers a counted `null`. Never hand
     * that to mod code: a counted unknown must refuse, as the interpreter's does. */
    static void refuseCountedNull(CodeBuilder code, ClassDesc owner, String name, ClassDesc type) {
        String desc = type.descriptorString();
        if (!desc.startsWith("L") && !desc.startsWith("[")) return;
        String declared = owner.descriptorString();
        var present = code.newLabel();
        code.dup().ifnonnull(present)
                .ldc("counted static field " + declared.substring(1, declared.length() - 1) + "#" + name + desc)
                .invokestatic(BRIDGE, "refuse", MethodTypeDesc.of(ClassDesc.of("decaf.rt.Refused"), CD_String))
                .athrow()
                .labelBinding(present);
    }

    /** Turn Bridge's Object answer into the declared return type, and return it. */
    static void unbox(CodeBuilder code, ClassDesc t) {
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
}
