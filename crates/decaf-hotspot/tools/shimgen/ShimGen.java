package decaf.rt;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;
import static decaf.rt.SpikeShimGen.*;

import java.io.*;
import java.lang.classfile.*;
import java.lang.classfile.attribute.*;
import java.lang.classfile.instruction.*;
import java.lang.constant.*;
import java.nio.file.*;
import java.util.*;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.jar.JarOutputStream;
import java.util.zip.ZipEntry;

/** Generate from declarations only. No input Code or shared constant pool enters an output class. */
public final class ShimGen {
    static final ClassFile CF = ClassFile.of(ClassFile.ConstantPoolSharingOption.NEW_POOL);
    static final ClassDesc SIMPLE = ClassDesc.of("net.minecraft.world.item.component.SimpleMutableContainer");
    static final ClassDesc GROWABLE = ClassDesc.of("net.minecraft.world.item.component.GrowableMutableContainer");
    static final ClassDesc LIST = ClassDesc.of("java.util.List");
    static final MethodTypeDesc LIST_CTOR = MethodTypeDesc.of(CD_void, LIST);
    static final String HEADER = "# decaf-shims 1";
    static final String GET = "$decaf$get$", PUT = "$decaf$put$";
    final Map<String, Source> sources = new TreeMap<>();
    final BufferedWriter facts;
    final JarOutputStream jar;
    final SpikeShimGen adapters;
    final Set<String> sealed = new HashSet<>();
    final Set<String> returnTypes = new TreeSet<>();
    final java.security.MessageDigest digest;
    int nextId;

    record Source(JarFile jar, JarEntry entry) {
        ClassModel model() throws IOException {
            try (var in = jar.getInputStream(entry)) { return CF.parse(in.readAllBytes()); }
        }
    }

    ShimGen(BufferedWriter facts, JarOutputStream jar, Path out) {
        try { digest = java.security.MessageDigest.getInstance("SHA-256"); }
        catch (java.security.NoSuchAlgorithmException e) { throw new AssertionError(e); }
        this.facts = facts;
        this.jar = jar;
        this.adapters = new SpikeShimGen(out);
    }

    public static void main(String[] args) throws IOException {
        if (args.length == 2) { SpikeShimGen.main(args); return; }
        if (args.length < 3 || !args[0].equals("--full"))
            throw new IllegalArgumentException("--full OUTPUT_DIRECTORY API_JAR...");
        Path out = Path.of(args[1]);
        List<JarFile> inputs = new ArrayList<>();
        String fingerprint;
        try (var facts = Files.newBufferedWriter(out.resolve("facts.txt"));
             var jar = new JarOutputStream(Files.newOutputStream(out.resolve("shims.jar")))) {
            ShimGen gen = new ShimGen(facts, jar, out);
            for (int i = 2; i < args.length; i++) {
                JarFile input = new JarFile(new File(args[i]), false, JarFile.OPEN_READ, Runtime.Version.parse("25"));
                inputs.add(input);
                input.versionedStream().filter(e -> e.getName().endsWith(".class")
                        && !e.getName().equals("module-info.class") && !e.getName().startsWith("META-INF/"))
                        .forEach(e -> gen.sources.putIfAbsent(e.getName().substring(0, e.getName().length()-6),
                                new Source(input, e)));
            }
            facts.write(HEADER + " " + "0".repeat(64) + "\n");
            gen.line("# constructor-limits 1");
            for (var entry : gen.sources.entrySet()) {
                ClassModel cm = entry.getValue().model();
                if (!cm.thisClass().asInternalName().equals(entry.getKey()))
                    throw new IOException("wrong class in " + entry.getKey());
                gen.generate(cm);
            }
            gen.generateAdapters();
            fingerprint = java.util.HexFormat.of().formatHex(gen.digest.digest());
            StringBuilder index = new StringBuilder();
            for (Cls cls : gen.adapters.classes.values())
                index.append(cls.isInterface() ? "I " : "C ").append(cls.name()).append('\n');
            for (String key : gen.overriddenMethods()) index.append("D ").append(key).append('\n');
            gen.entry("META-INF/decaf/shims/" + fingerprint, index.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
            System.out.printf("%d API classes, %d route rows%n", gen.sources.size(), gen.nextId);
        } finally {
            for (JarFile file : inputs) file.close();
        }
        try (var output = new RandomAccessFile(out.resolve("facts.txt").toFile(), "rw")) {
            output.seek(HEADER.length() + 1);
            output.writeBytes(fingerprint);
        }
    }

    Set<String> overriddenMethods() {
        var declared = new HashMap<String, Set<String>>();
        for (var group : adapters.members.entrySet()) {
            var keys = new HashSet<String>();
            for (var m : group.getValue()) keys.add(m.name() + m.desc());
            declared.put(group.getKey(), keys);
        }
        var result = new TreeSet<String>();
        for (var cls : adapters.classes.values()) {
            var own = declared.get(cls.name());
            if (own == null) continue;
            var parents = new ArrayDeque<String>(cls.ifaces());
            parents.add(cls.sup());
            var seen = new HashSet<String>();
            while (!parents.isEmpty()) {
                String parent = parents.remove();
                Cls ancestor = adapters.classes.get(parent);
                if (ancestor == null || !seen.add(parent)) continue;
                for (String signature : declared.getOrDefault(parent, Set.of()))
                    if (own.contains(signature)) result.add(parent + "#" + signature);
                parents.add(ancestor.sup());
                parents.addAll(ancestor.ifaces());
            }
        }
        return result;
    }

    void line(String s) {
        digest.update(s.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        digest.update((byte)'\n');
        try { facts.write(s); facts.write('\n'); }
        catch (IOException e) { throw new UncheckedIOException(e); }
    }

    void write(String name, byte[] bytes) throws IOException {
        entry(name + ".class", bytes);
    }

    void entry(String name, byte[] bytes) throws IOException {
        var entry = new ZipEntry(name);
        entry.setTimeLocal(java.time.LocalDateTime.of(1980, 1, 1, 0, 0));
        jar.putNextEntry(entry);
        jar.write(bytes);
        jar.closeEntry();
    }

    static String flags(int flags) { return "0x" + Integer.toHexString(flags); }

    void generate(ClassModel cm) throws IOException {
        String name = cm.thisClass().asInternalName();
        ClassDesc self = cm.thisClass().asSymbol();
        ClassDesc sup = cm.superclass().orElseThrow().asSymbol();
        List<String> interfaces = cm.interfaces().stream().map(i -> i.asInternalName()).toList();
        var cls = new Cls(cm.flags().flagsMask(), name, cm.superclass().get().asInternalName(), interfaces, true);
        adapters.classes.put(name, cls);
        if (cm.findAttribute(Attributes.permittedSubclasses()).isPresent()) sealed.add(name);
        line("C " + flags(cls.flags()) + " " + name + " " + cls.sup() + " "
                + (interfaces.isEmpty() ? "-" : String.join(",", interfaces)) + " known");
        var enums = cls.isEnum() ? enumConstants(cm) : Map.<String,ClassDesc>of();
        var backing = cls.isEnum() ? enumBacking(cm) : Optional.<String>empty();
        int ordinal = 0;
        for (String constant : enums.keySet()) line("E " + name + " " + constant + " " + ordinal++);
        byte[] bytes = CF.build(self, cb -> {
            for (ClassElement e : cm) {
                if (e instanceof FieldModel field) {
                    cb.with(field);
                    remember(field.fieldTypeSymbol());
                    String fn = field.fieldName().stringValue();
                    int f = field.flags().flagsMask();
                    int id = route("F", f, name, fn, field.fieldType().stringValue());
                    if ((f & ACC_ENUM) == 0 && field.findAttribute(Attributes.constantValue()).isEmpty()
                            && !(self.equals(SIMPLE) && fn.equals("items") && field.fieldTypeSymbol().equals(LIST))) {
                        fieldAccessors(cb, self, field, id);
                    }
                } else if (e instanceof MethodModel method) {
                    remember(method.methodTypeSymbol().returnType());
                    String mn = method.methodName().stringValue();
                    int f = method.flags().flagsMask();
                    String desc = method.methodType().stringValue();
                    int id = route("M", f, name, mn, desc);
                    if ((f & (ACC_PRIVATE | ACC_STATIC)) == 0 && !mn.startsWith("<")) {
                        adapters.members.computeIfAbsent(name, k -> new ArrayList<>())
                                .add(new Mem('M', id, f, name, mn, desc, true));
                    }
                    // Abstract declarations and annotations keep the original method attributes.
                    if ((f & ACC_NATIVE) != 0) throw new IllegalArgumentException("unbound original native: " + name + "." + mn);
                    cb.withMethod(method.methodName(), method.methodType(), f, mb -> {
                        for (MethodElement me : method) {
                            if (me instanceof Attribute<?> && !(me instanceof CodeModel)) mb.with(me);
                        }
                        if ((f & ACC_ABSTRACT) == 0) mb.withCode(code ->
                                body(code, self, cls, method, id, enums, backing));
                    });
                } else if (!(e instanceof SourceDebugExtensionAttribute
                        || e instanceof UnknownAttribute)) {
                    cb.with(e);
                }
            }
            cb.withVersion(JAVA_25_VERSION, 0);
            if (!cls.isInterface()) marker(cb, self, sup, cls);
        });
        Abi.verify(cm, bytes);
        write(name, bytes);
    }

    int route(String kind, int f, String owner, String name, String desc) {
        line(kind + " " + flags(f) + " " + owner + " " + name + " " + desc + " known");
        return nextId++;
    }

    static void fieldAccessors(ClassBuilder cb, ClassDesc self, FieldModel field, int id) {
        String name = field.fieldName().stringValue();
        ClassDesc type = field.fieldTypeSymbol();
        int f = field.flags().flagsMask();
        boolean stat = (f & ACC_STATIC) != 0;
        int access = (f & (ACC_PUBLIC | ACC_PRIVATE | ACC_PROTECTED)) | ACC_SYNTHETIC | ACC_STATIC;
        var get = stat ? MethodTypeDesc.of(type) : MethodTypeDesc.of(type, self);
        cb.withMethodBody(GET + name, get, access, c -> {
            c.loadConstant(id);
            if (stat) {
                c.invokestatic(BRIDGE, "getStatic", MethodTypeDesc.of(CD_Object, CD_int));
                refuseCountedNull(c, self, name, type);
            } else {
                nonNullReceiver(c);
                c.invokestatic(BRIDGE, "arg", ARG).invokestatic(BRIDGE, "getField",
                        MethodTypeDesc.of(CD_Object, CD_int, CD_Object));
            }
            unbox(c, type);
        });
        if ((f & ACC_FINAL) != 0) return;
        var put = stat ? MethodTypeDesc.of(CD_void, type) : MethodTypeDesc.of(CD_void, self, type);
        cb.withMethodBody(PUT + name, put, access, c -> {
            c.loadConstant(id);
            if (!stat) nonNullReceiver(c);
            load(c, type, stat ? 0 : 1);
            box(c, type);
            c.invokestatic(BRIDGE, stat ? "putStatic" : "putField", stat
                    ? MethodTypeDesc.of(CD_void, CD_int, CD_Object)
                    : MethodTypeDesc.of(CD_void, CD_int, CD_Object, CD_Object)).return_();
        });
    }

    static void nonNullReceiver(CodeBuilder c) {
        c.aload(0).invokestatic(ClassDesc.of("java.util.Objects"), "requireNonNull", ARG);
    }

    boolean enumFamily(Cls cls) {
        return cls.isEnum() || (cls.flags() & ACC_ENUM) != 0 && sources.containsKey(cls.sup());
    }

    void marker(ClassBuilder cb, ClassDesc self, ClassDesc sup, Cls cls) {
        boolean en = enumFamily(cls);
        cb.withMethodBody(INIT_NAME, en ? ENUM_MARKER_CTOR : MARKER_CTOR, ACC_PROTECTED | ACC_SYNTHETIC, c -> {
            if (en) {
                c.aload(0).aload(1).iload(2);
                if (sup.equals(CD_Enum)) c.invokespecial(sup, INIT_NAME, MethodTypeDesc.of(CD_void, CD_String, CD_int));
                else c.aload(3).invokespecial(sup, INIT_NAME, ENUM_MARKER_CTOR);
            } else if (sources.containsKey(cls.sup())) {
                c.aload(0).aload(1).invokespecial(sup, INIT_NAME, MARKER_CTOR);
            } else if (sup.equals(CD_Object) || sup.equals(ClassDesc.of("java.lang.Record"))) {
                c.aload(0).invokespecial(sup, INIT_NAME, MTD_void);
            } else {
                // Calling a real library constructor on invented arguments could have real side effects.
                c.ldc("external superclass constructor: " + cls.name() + " -> " + cls.sup())
                        .invokestatic(BRIDGE, "refuse", MethodTypeDesc.of(ClassDesc.of("decaf.rt.Refused"), CD_String))
                        .athrow();
                return;
            }
            c.return_();
        });
    }

    /** Only extract allocation types for constant-specific subclasses. No instructions are copied. */
    static Map<String, ClassDesc> enumConstants(ClassModel cm) {
        Map<String, ClassDesc> constants = new LinkedHashMap<>();
        for (var f : cm.fields()) if ((f.flags().flagsMask() & ACC_ENUM) != 0)
            constants.put(f.fieldName().stringValue(), null);
        cm.methods().stream().filter(m -> m.methodName().equalsString("<clinit>")).forEach(m -> {
            ClassDesc allocated = null;
            for (var instruction : m.code().orElseThrow()) {
                if (instruction instanceof InvokeInstruction i && i.opcode() == Opcode.INVOKESPECIAL
                        && i.name().equalsString("<init>")) allocated = i.owner().asSymbol();
                if (instruction instanceof FieldInstruction f && f.opcode() == Opcode.PUTSTATIC
                        && f.owner().asSymbol().equals(cm.thisClass().asSymbol()) && constants.containsKey(f.name().stringValue())) {
                    constants.put(f.name().stringValue(), Objects.requireNonNull(allocated));
                    allocated = null;
                }
            }
        });
        if (constants.containsValue(null)) throw new IllegalArgumentException("unresolved enum " + cm.thisClass());
        return constants;
    }

    static Optional<String> enumBacking(ClassModel cm) {
        var array = cm.thisClass().asSymbol().arrayType();
        return cm.methods().stream().filter(m -> m.methodName().equalsString("values")
                && m.methodTypeSymbol().equals(MethodTypeDesc.of(array))).flatMap(m -> m.code().orElseThrow().elementStream())
                .filter(e -> e instanceof FieldInstruction f && f.opcode() == Opcode.GETSTATIC
                        && f.owner().asSymbol().equals(cm.thisClass().asSymbol()) && f.typeSymbol().equals(array))
                .map(e -> ((FieldInstruction)e).name().stringValue()).findFirst();
    }

    static void enumArray(CodeBuilder c, ClassDesc self, Set<String> constants) {
        c.loadConstant(constants.size()).anewarray(self);
        int i = 0;
        for (String k : constants) c.dup().loadConstant(i++).getstatic(self, k, self).aastore();
    }

    final Map<String, String> externalRoots = new HashMap<>();
    final Map<String, Set<String>> safeLibraryConstructors = new HashMap<>();

    String externalRoot(Cls cls) {
        var chain = new ArrayList<String>();
        String owner = cls.sup();
        while (sources.containsKey(owner) && !externalRoots.containsKey(owner)) {
            chain.add(owner);
            try { owner = sources.get(owner).model().superclass().orElseThrow().asInternalName(); }
            catch (IOException e) { throw new UncheckedIOException(e); }
        }
        String root = externalRoots.getOrDefault(owner, owner);
        for (String name : chain) externalRoots.put(name, root);
        externalRoots.put(cls.name(), root);
        return root;
    }

    static boolean localOrLiteral(Instruction ins) {
        if (ins instanceof LoadInstruction) return true;
        if (!(ins instanceof ConstantInstruction literal)) return false;
        var value = literal.constantValue();
        return ins.opcode() == Opcode.ACONST_NULL || value instanceof String || value instanceof Integer
                || value instanceof Long || value instanceof Double || value instanceof Float;
    }

    static boolean loadsThis(Instruction ins) {
        return ins instanceof LoadInstruction load && load.typeKind() == TypeKind.REFERENCE && load.slot() == 0;
    }

    /** A library constructor that calls Object() and only stores its arguments or literals
     * into its own fields cannot start a thread, perform I/O, or enter a mod callback. */
    static boolean dataOnlyConstructor(MethodModel method) {
        if (method.code().isEmpty() || !method.code().get().exceptionHandlers().isEmpty()) return false;
        var ops = method.code().get().elementStream().filter(Instruction.class::isInstance)
                .map(Instruction.class::cast).toList();
        if (ops.size() < 3 || ops.getLast().opcode() != Opcode.RETURN || !loadsThis(ops.getFirst())
                || !(ops.get(1) instanceof InvokeInstruction init) || init.opcode() != Opcode.INVOKESPECIAL
                || !init.owner().asSymbol().equals(CD_Object) || !init.name().equalsString(INIT_NAME)
                || !init.typeSymbol().equals(MTD_void) || (ops.size() - 3) % 3 != 0) return false;
        for (int i = 2; i < ops.size() - 1; i += 3) {
            if (!loadsThis(ops.get(i)) || !localOrLiteral(ops.get(i + 1))
                    || !(ops.get(i + 2) instanceof FieldInstruction field) || field.opcode() != Opcode.PUTFIELD
                    || !field.owner().equals(method.parent().orElseThrow().thisClass())) return false;
        }
        return true;
    }

    static Set<String> inspectLibrary(String name) {
        var allowed = new HashSet<String>();
        try (var in = ShimGen.class.getClassLoader().getResourceAsStream(name + ".class")) {
            if (in == null) return allowed;
            boolean throwable = name.startsWith("java/") && Throwable.class.isAssignableFrom(
                    Class.forName(name.replace('/', '.'), false, null));
            for (var method : CF.parse(in.readAllBytes()).methods())
                if (method.methodName().equalsString(INIT_NAME) && (throwable || dataOnlyConstructor(method)))
                    allowed.add(method.methodType().stringValue());
        } catch (ClassNotFoundException ignored) {
            // The JDK bootstrap loader cannot supply this class.
        } catch (IOException e) { throw new UncheckedIOException(e); }
        return allowed;
    }

    /** Project the actual arguments of a direct safe super call, including e.g. the
     * constant changesType boolean supplied by a data fixer. Discard the original body. */
    boolean emitExternalSuper(CodeBuilder c, Cls cls, MethodModel method) {
        if (sources.containsKey(cls.sup()) || !method.code().orElseThrow().exceptionHandlers().isEmpty()) return false;
        var allowed = safeLibraryConstructors.computeIfAbsent(cls.sup(), ShimGen::inspectLibrary);
        if (allowed.isEmpty()) return false;
        List<Instruction> arguments = new ArrayList<>();
        for (var element : method.code().orElseThrow()) {
            if (!(element instanceof Instruction ins)) continue;
            if (localOrLiteral(ins)) { arguments.add(ins); continue; }
            if (arguments.isEmpty() || !loadsThis(arguments.getFirst()) || !(ins instanceof InvokeInstruction target)
                    || target.opcode() != Opcode.INVOKESPECIAL || !target.name().equalsString(INIT_NAME)
                    || !target.owner().asInternalName().equals(cls.sup()) || !allowed.contains(target.type().stringValue())
                    || target.typeSymbol().parameterCount() + 1 != arguments.size()) return false;
            for (var arg : arguments) {
                if (arg instanceof LoadInstruction load) c.loadLocal(load.typeKind(), load.slot());
                else if (arg.opcode() == Opcode.ACONST_NULL) c.aconst_null();
                else c.loadConstant(((ConstantInstruction)arg).constantValue());
            }
            c.invokespecial(target.owner().asSymbol(), INIT_NAME, target.typeSymbol());
            return true;
        }
        return false;
    }

    void body(CodeBuilder c, ClassDesc self, Cls cls, MethodModel m, int id,
              Map<String,ClassDesc> enums, Optional<String> backing) {
        String name = m.methodName().stringValue();
        MethodTypeDesc mt = m.methodTypeSymbol();
        if (name.equals("<clinit>")) {
            int i = 0;
            for (var k : enums.entrySet()) {
                c.new_(k.getValue()).dup().ldc(k.getKey()).loadConstant(i++).aconst_null()
                        .invokespecial(k.getValue(), INIT_NAME, ENUM_MARKER_CTOR).putstatic(self, k.getKey(), self);
            }
            backing.ifPresent(field -> {
                enumArray(c, self, enums.keySet());
                c.putstatic(self, field, self.arrayType());
            });
            c.return_();
        } else if (cls.isEnum() && name.equals("values") && mt.equals(MethodTypeDesc.of(self.arrayType()))) {
            if (backing.isPresent()) c.getstatic(self, backing.get(), self.arrayType())
                    .invokevirtual(self.arrayType(), "clone", MethodTypeDesc.of(CD_Object)).checkcast(self.arrayType());
            else enumArray(c, self, enums.keySet());
            c.areturn();
        } else if (cls.isEnum() && name.equals("valueOf") && mt.equals(MethodTypeDesc.of(self, CD_String))) {
            c.ldc(self).aload(0).invokestatic(CD_Enum, "valueOf", MethodTypeDesc.of(CD_Enum, CD_Class, CD_String))
                    .checkcast(self).areturn();
        } else if (name.equals(INIT_NAME) && mt.equals(LIST_CTOR) && (self.equals(SIMPLE) || self.equals(GROWABLE))) {
            // mutable_container.rs stores the caller's list, including its identity, on the declaring class.
            if (self.equals(GROWABLE)) c.aload(0).aload(1).invokespecial(SIMPLE, INIT_NAME, LIST_CTOR);
            else c.aload(0).aconst_null().invokespecial(self, INIT_NAME, MARKER_CTOR)
                    .aload(0).aload(1).putfield(self, "items", LIST);
            c.return_();
        } else {
            if (name.equals(INIT_NAME)) {
                String root = externalRoot(cls);
                if (enumFamily(cls)) c.aload(0).aload(1).iload(2).aconst_null().invokespecial(self, INIT_NAME, ENUM_MARKER_CTOR);
                else if (root.equals("java/lang/Object") || root.equals("java/lang/Record"))
                    c.aload(0).aconst_null().invokespecial(self, INIT_NAME, MARKER_CTOR);
                else if (!emitExternalSuper(c, cls, m)) {
                    line("X " + cls.name() + " " + mt.descriptorString() + " " + root);
                    c.loadConstant(id).ldc(root).invokestatic(BRIDGE, "refuseConstructor",
                            MethodTypeDesc.of(ClassDesc.of("decaf.rt.Refused"), CD_int, CD_String)).athrow();
                    return;
                }
            }
            boolean instance = (m.flags().flagsMask() & ACC_STATIC) == 0;
            if (!BridgeLanes.emit(c, id, instance, name.equals(INIT_NAME), mt)) {
                BridgeLanes.route(c, id);
                dispatchArguments(c, instance, mt, instance ? 1 : 0);
                unbox(c, mt.returnType());
            }
        }
    }

    void generateAdapters() throws IOException {
        var factory = new HostAdapters(adapters, sealed);
        for (Cls cls : adapters.classes.values()) {
            byte[] impl = factory.make(cls);
            if (impl != null) write(implName(cls.name()), impl);
        }
        // Library interfaces carried by host answers include Java collections and functions.
        for (String type : returnTypes) {
            if (sources.containsKey(type)) continue;
            try {
                Class<?> k = Class.forName(type.replace('/', '.'), false, ShimGen.class.getClassLoader());
                if (!java.lang.reflect.Modifier.isPublic(k.getModifiers()) || k.isSealed()
                        || !k.getModule().isExported(k.getPackageName())) continue;
                if (k.isInterface()) write(implName(type), adapters.libraryInterfaceImpl(k));
                else if (type.equals("com/mojang/serialization/MapCodec"))
                    write(implName(type), adapters.libraryClassImpl(k));
            } catch (ClassNotFoundException | LinkageError e) {
                // Missing optional library. The Rust bridge counts a missing carrier on use.
            }
        }
    }

    void remember(ClassDesc type) {
        String desc = type.descriptorString();
        if (desc.startsWith("L")) returnTypes.add(desc.substring(1, desc.length()-1));
    }
}
