package decaf.rt.real.swap;

import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassElement;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeModel;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.attribute.StackMapFrameInfo;
import java.lang.classfile.attribute.StackMapFrameInfo.ObjectVerificationTypeInfo;
import java.lang.classfile.attribute.StackMapFrameInfo.SimpleVerificationTypeInfo;
import java.lang.classfile.attribute.StackMapFrameInfo.VerificationTypeInfo;
import java.lang.classfile.attribute.StackMapTableAttribute;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.reflect.AccessFlag;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Puts a {@link Guard} check in front of every access to a field that may not hold the truth after
 * the stop, in every class the launch defines outside the JDK.
 *
 * <p>It runs on the bytes the JVM is about to define, so after Mixin. Mixin reads classes as
 * resources and never sees this output. Nothing is removed or reordered: each check is inserted
 * before the original instruction, adds no branch, and leaves the stack as it was, so the class's
 * own stack maps stay valid and are kept.
 *
 * <p>Two changes are not checks. The highest marked class of a chain gets an int field, the mark,
 * and its constructors stamp it first. World methods of the game begin by asking the host.
 */
public final class Rewriter {
    private static final ClassDesc GUARD = ClassDesc.of("decaf.rt.real.swap.Guard");
    private static final ClassDesc HOST = ClassDesc.of("decaf.rt.real.swap.Host");
    private static final ClassDesc OBJECT = ConstantDescs.CD_Object;
    private static final ClassDesc FIELD = ClassDesc.of("java.lang.reflect.Field");
    private static final ClassDesc HANDLE = ConstantDescs.CD_MethodHandle;
    private static final ClassDesc VAR = ConstantDescs.CD_VarHandle;
    private static final MethodTypeDesc READ = MethodTypeDesc.of(ConstantDescs.CD_void, OBJECT, ConstantDescs.CD_int);

    private static final ClassFile CF = ClassFile.of(ClassFile.StackMapsOption.DROP_STACK_MAPS,
        ClassFile.DeadCodeOption.KEEP_DEAD_CODE);

    private static final Set<String> UPDATERS = Set.of(
        "java/util/concurrent/atomic/AtomicIntegerFieldUpdater", "java/util/concurrent/atomic/AtomicLongFieldUpdater",
        "java/util/concurrent/atomic/AtomicReferenceFieldUpdater");
    private static final Set<String> UNSAFES = Set.of("sun/misc/Unsafe", "jdk/internal/misc/Unsafe");
    private static final String LOOKUP = "java/lang/invoke/MethodHandles$Lookup";

    private static volatile WorldTable table;
    /** Superclass of each class seen or looked up that is not the game's. */
    private static final Map<String, String> supers = new ConcurrentHashMap<>();
    private static final Map<String, Owner> owners = new ConcurrentHashMap<>();
    private static final String NONE = "";

    static final AtomicLong classes = new AtomicLong();
    static final AtomicLong reads = new AtomicLong();
    static final AtomicLong writes = new AtomicLong();
    static final AtomicLong statics = new AtomicLong();
    static final AtomicLong lentReads = new AtomicLong();
    static final AtomicLong indirect = new AtomicLong();
    static final AtomicLong methods = new AtomicLong();
    static final AtomicLong wovenMethods = new AtomicLong();
    static final AtomicLong addedMethods = new AtomicLong();
    static final AtomicLong marked = new AtomicLong();
    static final AtomicLong beforeSuper = new AtomicLong();
    static final AtomicLong bytesIn = new AtomicLong();
    static final AtomicLong bytesOut = new AtomicLong();
    static final AtomicLong nanos = new AtomicLong();
    /** World methods whose code is not the game's own, by key. */
    static final Set<String> woven = ConcurrentHashMap.newKeySet();
    /** Marked game classes with a constructor that is not the game's own code. */
    static final Set<String> wovenInits = ConcurrentHashMap.newKeySet();
    static final Set<String> hiddenSeen = ConcurrentHashMap.newKeySet();

    private Rewriter() {}

    /** What an instruction's owner class is. */
    private record Owner(String markRoot, boolean world, boolean game) {
        static final Owner PLAIN = new Owner(null, false, false);
    }

    public static void start(WorldTable t) {
        table = t;
    }

    static boolean marks(String binaryName) {
        WorldTable.Type t = table.type(binaryName.replace('.', '/'));
        return t != null && t.name.equals(t.markRoot);
    }

    /** A class of the game jar: its changeable fields are checked, or it has none. */
    static boolean game(Class<?> c) {
        return table.type(c.getName().replace('.', '/')) != null;
    }

    /** The id of a static field of the game that this class has or inherits, or -1. */
    static int staticField(Class<?> c, String field) {
        Site s = staticWrite(c.getName().replace('.', '/'), field, c.getClassLoader());
        return s == null ? -1 : s.id;
    }

    /** Whether what this field of a game class refers to can change behind it. */
    static boolean followed(String key) {
        return table.type(key.substring(0, key.indexOf('#'))) != null && FieldUse.followed(key, table.nested);
    }

    /** The id of a field that reflection or a handle names. */
    static int field(String owner, String name, String desc) {
        Site s = site(owner, name + desc, null, true);
        if (s == null) s = site(owner, name + desc, null, false);
        return s != null ? s.id : Guard.member(owner, name, desc, false, false);
    }

    /** Numbers for the report. */
    public static Map<String, Long> stats() {
        Map<String, Long> m = new java.util.LinkedHashMap<>();
        m.put("classes rewritten", classes.get());
        m.put("instance reads checked", reads.get());
        m.put("instance writes checked", writes.get());
        m.put("static accesses checked", statics.get());
        m.put("reads that lend a game container to a mod", lentReads.get());
        m.put("reflective, handle, offset and updater sites", indirect.get());
        m.put("writes before super() left alone", beforeSuper.get());
        m.put("classes given the mark", marked.get());
        m.put("world methods that ask the host", methods.get());
        m.put("of these changed by Mixin", wovenMethods.get());
        m.put("of these added by Mixin", addedMethods.get());
        m.put("classes with a constructor changed by Mixin", (long) wovenInits.size());
        m.put("bytes in", bytesIn.get());
        m.put("bytes out", bytesOut.get());
        m.put("transform ms", nanos.get() / 1_000_000);
        m.put("superclass lookups", (long) supers.size());
        m.put("hidden classes rewritten", (long) hiddenSeen.size());
        return m;
    }

    public static Set<String> woven() {
        return Set.copyOf(woven);
    }

    /** Marked game classes whose constructors do work a Mixin put there. */
    public static Set<String> wovenConstructors() {
        return Set.copyOf(wovenInits);
    }

    static byte[] hidden(byte[] b) {
        ClassModel m = ClassFile.of().parse(b);
        byte[] r = transform(null, m.thisClass().asInternalName(), b);
        if (r != null) hiddenSeen.add(m.thisClass().asInternalName());
        return r;
    }

    /** The rewritten class, or null when nothing in it needs a check. */
    public static byte[] transform(ClassLoader loader, String name, byte[] b) {
        long from = System.nanoTime();
        try {
            String sup = superOf(b);
            WorldTable.Type type = table.type(name);
            if (type == null) supers.put(name, sup == null ? NONE : sup);
            boolean root = type != null && name.equals(type.markRoot);
            boolean asks = type != null && type.world;
            if (!root && !asks && !interesting(loader, name, b)) return null;
            byte[] r = new Work(loader, name, b, type, root, asks).run();
            if (r == null) return null;
            classes.incrementAndGet();
            bytesIn.addAndGet(b.length);
            bytesOut.addAndGet(r.length);
            return r;
        } finally {
            nanos.addAndGet(System.nanoTime() - from);
        }
    }

    // ---- owners ---------------------------------------------------------------------------

    private static Owner owner(ClassLoader loader, String name) {
        if (name.startsWith("[") || name.startsWith("java/")) return Owner.PLAIN;
        Owner known = owners.get(name);
        if (known != null) return known;
        WorldTable.Type t = table.type(name);
        Owner o;
        if (t != null) {
            o = new Owner(t.markRoot, t.world, true);
        } else {
            String sup = supers.get(name);
            if (sup == null) {
                sup = lookUp(loader, name);
                if (sup == null) return Owner.PLAIN; // no such class: the instruction cannot link either
                supers.put(name, sup);
            }
            Owner up = sup.equals(NONE) ? Owner.PLAIN : owner(loader, sup);
            o = up.markRoot == null ? Owner.PLAIN : new Owner(up.markRoot, up.world, false);
        }
        owners.put(name, o);
        return o;
    }

    private static String lookUp(ClassLoader loader, String name) {
        try (InputStream in = loader == null ? ClassLoader.getSystemResourceAsStream(name + ".class")
            : loader.getResourceAsStream(name + ".class")) {
            if (in == null) return null;
            String sup = superOf(in.readAllBytes());
            return sup == null ? NONE : sup;
        } catch (IOException e) {
            return null;
        }
    }

    /** What to check about one named field, or null. */
    private record Site(int id, boolean isStatic) {}

    private static Site site(String owner, String field, ClassLoader loader, boolean isStatic) {
        Owner o = owner(loader, owner);
        int colon = field.indexOf(':');
        String name = field.substring(0, colon);
        String desc = field.substring(colon);
        WorldTable.Type d = declaring(loader, owner, field);
        if (isStatic) {
            if (d == null) return null; // a mod's own, or added by a Mixin: only mods write it
            WorldTable.Kind k = d.statics.get(field);
            if (k == null || k == WorldTable.Kind.FIXED || table.current.containsKey(d.name + "#" + field)) return null;
            return new Site(Guard.member(d.name, name, desc, true, false), true);
        }
        if (o.markRoot == null) return null;
        if (d == null) {
            // Declared by a mod's subclass or added by a Mixin. A host-backed object has it unset.
            if (!o.world && !o.game) return null;
            if (o.game) return new Site(Guard.added(owner, name, desc), false);
            return new Site(Guard.member(owner, name, desc, false, false), false);
        }
        WorldTable.Kind k = d.fields.get(field);
        if (k == null) return null;
        boolean stale = k != WorldTable.Kind.FIXED && !table.current.containsKey(d.name + "#" + field);
        if (stale && k != WorldTable.Kind.WRITTEN) return new Site(Guard.setOnce(d.name, name, desc), false);
        return new Site(Guard.member(d.name, name, desc, stale, false), false);
    }

    /** A static field of the game that code outside its class initializer writes, whatever the jar does with it. */
    private static Site staticWrite(String owner, String field, ClassLoader loader) {
        WorldTable.Type d = declaring(loader, owner, field);
        if (d == null || !d.statics.containsKey(field)) return null;
        int colon = field.indexOf(':');
        boolean stale = d.statics.get(field) != WorldTable.Kind.FIXED && !table.current.containsKey(d.name + "#" + field);
        return new Site(Guard.member(d.name, field.substring(0, colon), field.substring(colon), stale, false), true);
    }

    private static WorldTable.Type declaring(ClassLoader loader, String owner, String field) {
        String k = owner;
        for (int i = 0; i < 64 && k != null && !k.equals(NONE); i++) {
            if (table.type(k) != null) return table.declaring(k, field);
            owner(loader, k);
            k = supers.get(k);
        }
        return null;
    }

    // ---- a quick look at the constant pool ------------------------------------------------

    /** Offsets of the constant pool's entries. The last element is where the pool ends. */
    private static int[] pool(byte[] b) {
        int n = u2(b, 8);
        int[] at = new int[n + 1];
        int o = 10;
        for (int i = 1; i < n; i++) {
            at[i] = o;
            switch (b[o]) {
                case 1 -> o += 3 + u2(b, o + 1);
                case 3, 4, 9, 10, 11, 12, 17, 18 -> o += 5;
                case 5, 6 -> {
                    o += 9;
                    i++;
                }
                case 15 -> o += 4;
                case 7, 8, 16, 19, 20 -> o += 3;
                default -> throw new IllegalArgumentException("constant pool tag " + b[o]);
            }
        }
        at[n] = o;
        return at;
    }

    private static int u2(byte[] b, int o) {
        return (b[o] & 255) << 8 | b[o + 1] & 255;
    }

    private static String utf(byte[] b, int o) {
        return new String(b, o + 3, u2(b, o + 1), StandardCharsets.UTF_8);
    }

    private static String superOf(byte[] b) {
        int[] at = pool(b);
        int c = u2(b, at[at.length - 1] + 4);
        return c == 0 ? null : utf(b, at[u2(b, at[c] + 1)]);
    }

    private static boolean interesting(ClassLoader loader, String self, byte[] b) {
        int[] at = pool(b);
        boolean hit = false;
        for (int i = 1; i < at.length - 1; i++) {
            if (at[i] == 0) continue;
            int tag = b[at[i]];
            if (tag != 9 && tag != 10) continue;
            String owner = utf(b, at[u2(b, at[u2(b, at[i] + 1)] + 1)]);
            if (tag == 10) {
                if (sensitive(owner)) return true;
                if (!owner.startsWith("[") && utf(b, at[u2(b, at[u2(b, at[i] + 3)] + 1)]).equals("clone")
                    && owner(loader, self).markRoot != null) return true;
                continue;
            }
            if (hit) continue;
            Owner o = owner(loader, owner);
            hit = o.markRoot != null || table.type(owner) != null || !o.equals(Owner.PLAIN);
        }
        return hit;
    }

    private static boolean sensitive(String owner) {
        return owner.equals("java/lang/reflect/Field") || owner.equals(LOOKUP) || UPDATERS.contains(owner)
            || UNSAFES.contains(owner);
    }

    // ---- one class ------------------------------------------------------------------------

    private static final class Work {
        final ClassLoader loader;
        final String name;
        final byte[] bytes;
        final WorldTable.Type type;
        final boolean root;
        final boolean asks;
        final boolean selfMarked;
        final ClassDesc self;
        Map<String, String> original;
        boolean changed;

        Work(ClassLoader loader, String name, byte[] bytes, WorldTable.Type type, boolean root, boolean asks) {
            this.loader = loader;
            this.name = name;
            this.bytes = bytes;
            this.type = type;
            this.root = root;
            this.asks = asks;
            this.selfMarked = owner(loader, name).markRoot != null;
            this.self = ClassDesc.ofInternalName(name);
        }

        byte[] run() {
            ClassModel m = CF.parse(bytes);
            handles(m);
            if (asks || type != null && selfMarked) original = original();
            byte[] out = CF.transformClass(m, (cb, e) -> {
                if (e instanceof MethodModel mm && mm.code().isPresent()) {
                    cb.transformMethod(mm, (mb, me) -> {
                        if (me instanceof CodeModel code) mb.transformCode(code, new Body(m, mm, code));
                        else mb.with(me);
                    });
                } else {
                    cb.with(e);
                }
            });
            if (root) {
                marked.incrementAndGet();
                changed = true;
                out = CF.transformClass(CF.parse(out), java.lang.classfile.ClassTransform.endHandler(cb ->
                    cb.withField(Guard.MARK, ConstantDescs.CD_int, fb -> fb.withFlags(
                        ClassFile.ACC_PRIVATE | ClassFile.ACC_TRANSIENT | ClassFile.ACC_SYNTHETIC))));
            }
            return changed ? out : null;
        }

        /** A constant method handle on a field reaches no instruction we can stand before. */
        void handles(ClassModel m) {
            Set<Integer> own = new HashSet<>();
            m.findAttribute(Attributes.bootstrapMethods()).ifPresent(b -> b.bootstrapMethods().forEach(x -> {
                // A record's equals, hashCode and toString: checked where they are called.
                if (objectMethods(x.bootstrapMethod())) x.arguments().forEach(v -> own.add(v.index()));
            }));
            for (var e : m.constantPool()) {
                if (own.contains(e.index())) continue;
                if (e instanceof java.lang.classfile.constantpool.MethodHandleEntry h && h.kind() <= 4
                    && h.reference() instanceof java.lang.classfile.constantpool.FieldRefEntry f
                    && site(f.owner().asInternalName(), f.name().stringValue() + ":" + f.type().stringValue(), loader,
                        h.kind() == 2 || h.kind() == 4) != null) {
                    Guard.uncovered("constant handle in " + name + " on " + f.owner().asInternalName() + "#"
                        + f.name().stringValue());
                }
            }
        }

        static boolean objectMethods(java.lang.classfile.constantpool.MethodHandleEntry h) {
            return h.reference().owner().asInternalName().equals("java/lang/runtime/ObjectMethods");
        }

        /** The code of the game's own methods, as the jar has them. */
        Map<String, String> original() {
            Map<String, String> out = new HashMap<>();
            try (InputStream in = loader == null ? null : loader.getResourceAsStream(name + ".class")) {
                if (in == null) return out;
                for (MethodModel m : ClassFile.of().parse(in.readAllBytes()).methods()) {
                    m.code().ifPresent(c -> out.put(m.methodName().stringValue() + m.methodType().stringValue(), shape(c)));
                }
            } catch (IOException e) {
                return Map.of();
            }
            return out;
        }

        static String shape(CodeModel c) {
            StringBuilder s = new StringBuilder();
            // By position: labels that only debug tables use move nothing.
            Map<Label, Integer> at = new HashMap<>();
            int i = 0;
            for (CodeElement e : c) {
                if (e instanceof LabelTarget l) at.put(l.label(), i);
                else if (e instanceof Instruction) i++;
            }
            for (CodeElement e : c) {
                switch (e) {
                    case BranchInstruction b -> s.append(b.opcode()).append(at.get(b.target()));
                    case TableSwitchInstruction t -> {
                        s.append("T").append(at.get(t.defaultTarget()));
                        t.cases().forEach(k -> s.append(',').append(k.caseValue()).append(':').append(at.get(k.target())));
                    }
                    case LookupSwitchInstruction t -> {
                        s.append("L").append(at.get(t.defaultTarget()));
                        t.cases().forEach(k -> s.append(',').append(k.caseValue()).append(':').append(at.get(k.target())));
                    }
                    case java.lang.classfile.instruction.ExceptionCatch x -> s.append("X").append(at.get(x.tryStart()))
                        .append(at.get(x.tryEnd())).append(at.get(x.handler()));
                    case Instruction x -> s.append(x);
                    default -> { }
                }
                if (e instanceof Instruction) s.append(';');
            }
            return s.toString();
        }

        final class Body implements CodeTransform {
            final MethodModel method;
            final String methodName;
            final MethodTypeDesc type;
            final boolean isStatic;
            final boolean init;
            final StackMapTableAttribute maps;
            final CodeAttribute code;
            final List<StackMapFrameInfo> added = new ArrayList<>();
            /** Still before super() or this(). */
            boolean raw;
            int pendingNew;
            /** Game fields whose container this method changes or lets go of. */
            private Set<String> lent;

            Body(ClassModel m, MethodModel method, CodeModel code) {
                this.method = method;
                this.methodName = method.methodName().stringValue();
                this.type = method.methodTypeSymbol();
                this.isStatic = method.flags().has(AccessFlag.STATIC);
                this.init = methodName.equals("<init>");
                this.raw = init;
                this.code = (CodeAttribute) code;
                this.maps = this.code.findAttribute(Attributes.stackMapTable()).orElse(null);
            }

            @Override public void atStart(CodeBuilder c) {
                if (init && root) {
                    // The field is this class's own, so the verifier allows the store before super().
                    c.aload(0).getstatic(GUARD, "epoch", ConstantDescs.CD_int)
                        .putfield(self, Guard.MARK, ConstantDescs.CD_int);
                    changed = true;
                }
                if (init && original != null
                    && !shape((CodeModel) code).equals(original.get("<init>" + method.methodType().stringValue()))) {
                    wovenInits.add(name);
                }
                if (asks && !isStatic && !init && !methodName.startsWith("lambda$")) ask(c);
            }

            @Override public void atEnd(CodeBuilder c) {
                if (maps == null && added.isEmpty()) return;
                List<StackMapFrameInfo> all = new ArrayList<>(added);
                if (maps != null) all.addAll(maps.entries());
                c.with(StackMapTableAttribute.of(all));
            }

            void ask(CodeBuilder c) {
                String key = methodName + method.methodType().stringValue();
                String was = original.get(key);
                boolean isWoven = was == null || !was.equals(shape((CodeModel) code));
                methods.incrementAndGet();
                if (isWoven) {
                    (was == null ? addedMethods : wovenMethods).incrementAndGet();
                    woven.add(name + "#" + key);
                }
                int id = Guard.member(name, methodName, method.methodType().stringValue(), false, isWoven);
                Label run = c.newLabel();
                Label pop = c.newLabel();
                c.aload(0).loadConstant(id).invokestatic(GUARD, "asks",
                    MethodTypeDesc.of(ConstantDescs.CD_boolean, OBJECT, ConstantDescs.CD_int)).ifeq(run);
                c.aload(0).loadConstant(type.parameterCount()).anewarray(OBJECT);
                List<VerificationTypeInfo> locals = new ArrayList<>();
                locals.add(ObjectVerificationTypeInfo.of(self));
                for (int i = 0; i < type.parameterCount(); i++) {
                    ClassDesc p = type.parameterType(i);
                    c.dup().loadConstant(i).loadLocal(TypeKind.from(p), c.parameterSlot(i));
                    box(c, p);
                    c.aastore();
                    locals.add(verification(p));
                }
                c.loadConstant(id).invokestatic(GUARD, "call",
                    MethodTypeDesc.of(OBJECT, OBJECT, OBJECT.arrayType(), ConstantDescs.CD_int));
                c.dup().getstatic(HOST, "RUN", OBJECT).if_acmpeq(pop);
                answer(c, type.returnType());
                c.labelBinding(pop);
                added.add(StackMapFrameInfo.of(pop, locals, List.of(ObjectVerificationTypeInfo.of(OBJECT))));
                c.pop();
                c.labelBinding(run);
                added.add(StackMapFrameInfo.of(run, locals, List.of()));
                // Two frames may not share an offset.
                if (maps != null && maps.entries().stream().anyMatch(f -> code.labelToBci(f.target()) == 0)) c.nop();
                changed = true;
            }

            static VerificationTypeInfo verification(ClassDesc t) {
                if (!t.isPrimitive()) return ObjectVerificationTypeInfo.of(t);
                return switch (TypeKind.from(t)) {
                    case LONG -> SimpleVerificationTypeInfo.LONG;
                    case FLOAT -> SimpleVerificationTypeInfo.FLOAT;
                    case DOUBLE -> SimpleVerificationTypeInfo.DOUBLE;
                    default -> SimpleVerificationTypeInfo.INTEGER;
                };
            }

            void answer(CodeBuilder c, ClassDesc r) {
                if (r.equals(ConstantDescs.CD_void)) {
                    c.pop().return_();
                } else if (!r.isPrimitive()) {
                    c.checkcast(r).areturn();
                } else {
                    TypeKind k = TypeKind.from(r).asLoadable();
                    ClassDesc p = k.upperBound();
                    String as = switch (k) {
                        case LONG -> "asLong";
                        case FLOAT -> "asFloat";
                        case DOUBLE -> "asDouble";
                        default -> "asInt";
                    };
                    c.invokestatic(GUARD, as, MethodTypeDesc.of(p, OBJECT)).return_(k);
                }
            }

            static void box(CodeBuilder c, ClassDesc p) {
                if (!p.isPrimitive()) return;
                ClassDesc b = switch (p.descriptorString()) {
                    case "Z" -> ConstantDescs.CD_Boolean;
                    case "B" -> ConstantDescs.CD_Byte;
                    case "C" -> ConstantDescs.CD_Character;
                    case "S" -> ConstantDescs.CD_Short;
                    case "I" -> ConstantDescs.CD_Integer;
                    case "J" -> ConstantDescs.CD_Long;
                    case "F" -> ConstantDescs.CD_Float;
                    default -> ConstantDescs.CD_Double;
                };
                c.invokestatic(b, "valueOf", MethodTypeDesc.of(b, p));
            }

            @Override public void accept(CodeBuilder c, CodeElement e) {
                switch (e) {
                    case FieldInstruction f -> field(c, f);
                    case InvokeInstruction i -> invoke(c, i);
                    case NewObjectInstruction n -> {
                        pendingNew++;
                        c.with(n);
                    }
                    case InvokeDynamicInstruction i -> {
                        if (selfMarked && !isStatic && objectMethods(i.invokedynamic().bootstrap().bootstrapMethod())) record(c, i);
                        c.with(i);
                    }
                    default -> c.with(e);
                }
            }

            /** The JDK reads a record's fields through handles here: this one's and the other one's. */
            void record(CodeBuilder c, InvokeDynamicInstruction i) {
                for (var x : i.invokedynamic().bootstrap().arguments()) {
                    if (!(x instanceof java.lang.classfile.constantpool.MethodHandleEntry h)) continue;
                    var f = h.reference();
                    Site s = site(f.owner().asInternalName(), f.name().stringValue() + ":" + f.type().stringValue(), loader, false);
                    if (s == null) continue;
                    for (int slot = 0; slot <= type.parameterCount(); slot++) {
                        c.aload(slot).loadConstant(s.id).invokestatic(GUARD, "component", READ);
                        reads.incrementAndGet();
                    }
                    changed = true;
                }
            }

            /**
             * Whether code of a mod gets hold of a container the game made. The game may only ever
             * read it: then no other check stands in the way, and what the mod does to it would
             * reach nobody. Returns the field's member, or -1.
             */
            int lends(FieldInstruction f, String field) {
                if (f.opcode() != Opcode.GETFIELD && f.opcode() != Opcode.GETSTATIC) return -1;
                String owner = f.owner().asInternalName();
                WorldTable.Type d = Rewriter.declaring(loader, owner, field);
                if (d == null) return -1;
                String key = d.name + "#" + field;
                if (!FieldUse.followed(key, table.nested)) return -1;
                WorldTable.Kind k = (d.fields.containsKey(field) ? d.fields : d.statics).get(field);
                boolean mods = Work.this.type == null || k == WorldTable.Kind.FIXED || k == WorldTable.Kind.SHARED
                    || !table.declares(name, methodName + method.methodType().stringValue()) || merged(method);
                if (!mods) return -1;
                if (lent == null) {
                    FieldUse use = new FieldUse(table.nested, x -> {
                        int h = x.indexOf('#');
                        WorldTable.Type t = Rewriter.declaring(loader, x.substring(0, h), x.substring(h + 1));
                        return t == null ? x : t.name + x.substring(h);
                    });
                    use.read(name, method);
                    lent = use.changed();
                }
                if (!lent.contains(key)) return -1;
                boolean stale = k != WorldTable.Kind.FIXED && !table.current.containsKey(key);
                int colon = field.indexOf(':');
                return Guard.member(d.name, field.substring(0, colon), field.substring(colon), stale, false);
            }

            /** An {@code @Overwrite} has the name of the game's own method. */
            static boolean merged(MethodModel m) {
                return m.findAttribute(Attributes.runtimeVisibleAnnotations()).stream().flatMap(a -> a.annotations().stream())
                    .anyMatch(a -> a.className().stringValue().endsWith("/MixinMerged;"));
            }

            void field(CodeBuilder c, FieldInstruction f) {
                boolean isStaticField = f.opcode() == Opcode.GETSTATIC || f.opcode() == Opcode.PUTSTATIC;
                String owner = f.owner().asInternalName();
                String field = f.name().stringValue() + ":" + f.type().stringValue();
                boolean making = isStaticField && methodName.equals("<clinit>") && owner.equals(name);
                int lends = making ? -1 : lends(f, field);
                if (lends >= 0) {
                    lentReads.incrementAndGet();
                    changed = true;
                    if (!isStaticField) c.dup().loadConstant(lends).invokestatic(GUARD, "lentRead", READ);
                }
                if (f.opcode() == Opcode.PUTSTATIC && !making) {
                    Site w = staticWrite(owner, field, loader);
                    if (w != null) {
                        c.loadConstant(w.id).invokestatic(GUARD, "sharedWrite",
                            MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_int));
                        statics.incrementAndGet();
                        changed = true;
                    }
                    c.with(f);
                    return;
                }
                checked(c, f, owner, field, isStaticField);
                if (lends >= 0 && isStaticField) c.dup().loadConstant(lends).invokestatic(GUARD, "lent", READ);
            }

            void checked(CodeBuilder c, FieldInstruction f, String owner, String field, boolean isStaticField) {
                Site s = site(owner, field, loader, isStaticField);
                if (s == null) {
                    c.with(f);
                    return;
                }
                if (isStaticField) {
                    if (methodName.equals("<clinit>") && owner.equals(name)) {
                        c.with(f);
                        return;
                    }
                    c.loadConstant(s.id).invokestatic(GUARD, "shared",
                        MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_int));
                    c.with(f);
                    statics.incrementAndGet();
                    changed = true;
                    return;
                }
                changed = true;
                if (f.opcode() == Opcode.GETFIELD) {
                    c.dup().loadConstant(s.id).invokestatic(GUARD, "read", READ).with(f);
                    reads.incrementAndGet();
                    return;
                }
                if (raw && owner.equals(name)) {
                    // The receiver is the object under construction. Verifier rules keep it out of a call.
                    c.with(f);
                    beforeSuper.incrementAndGet();
                    return;
                }
                TypeKind k = TypeKind.from(f.typeSymbol()).asLoadable();
                ClassDesc v = k == TypeKind.REFERENCE ? OBJECT : k.upperBound();
                MethodTypeDesc check = MethodTypeDesc.of(ConstantDescs.CD_void, OBJECT, v, ConstantDescs.CD_int);
                if (k.slotSize() == 1) {
                    c.dup2().loadConstant(s.id).invokestatic(GUARD, "write", check);
                } else {
                    int slot = c.allocateLocal(k);
                    c.storeLocal(k, slot).dup().loadLocal(k, slot).loadConstant(s.id)
                        .invokestatic(GUARD, "write", check).loadLocal(k, slot);
                }
                c.with(f);
                writes.incrementAndGet();
            }

            void invoke(CodeBuilder c, InvokeInstruction i) {
                String owner = i.owner().asInternalName();
                String n = i.name().stringValue();
                MethodTypeDesc t = i.typeSymbol();
                if (n.equals("<init>")) {
                    if (pendingNew > 0) pendingNew--;
                    else raw = false;
                    c.with(i);
                    return;
                }
                if (n.equals("clone") && t.parameterCount() == 0 && i.opcode() != Opcode.INVOKESTATIC
                    && !owner.startsWith("[") && selfMarked) {
                    c.dup().invokestatic(GUARD, "copied", MethodTypeDesc.of(ConstantDescs.CD_void, OBJECT)).with(i);
                    hit();
                    return;
                }
                if (!sensitive(owner)) {
                    c.with(i);
                    return;
                }
                if (owner.equals("java/lang/reflect/Field")) reflection(c, i, n, t);
                else if (owner.equals(LOOKUP)) lookup(c, i, n, t);
                else if (UNSAFES.contains(owner) && n.equals("allocateInstance")) {
                    c.with(i).invokestatic(GUARD, "made", MethodTypeDesc.of(OBJECT, OBJECT));
                    hit();
                } else if (i.opcode() != Opcode.INVOKESTATIC && t.parameterCount() > 0 && t.parameterType(0).equals(OBJECT)) {
                    int[] slots = spill(c, t, 1);
                    c.dup().invokestatic(GUARD, "raw", MethodTypeDesc.of(ConstantDescs.CD_void, OBJECT));
                    restore(c, t, slots, 1);
                    c.with(i);
                    hit();
                } else {
                    c.with(i);
                }
            }

            void hit() {
                indirect.incrementAndGet();
                changed = true;
            }

            void reflection(CodeBuilder c, InvokeInstruction i, String n, MethodTypeDesc t) {
                if (t.parameterCount() == 1 && n.startsWith("get") && t.parameterType(0).equals(OBJECT)) {
                    c.dup2().invokestatic(GUARD, "reflectRead", MethodTypeDesc.of(ConstantDescs.CD_void, FIELD, OBJECT)).with(i);
                    hit();
                } else if (t.parameterCount() == 2 && n.startsWith("set")) {
                    int[] slots = spill(c, t, 1);
                    c.dup2();
                    restore(c, t, slots, 1);
                    box(c, t.parameterType(1));
                    c.invokestatic(GUARD, "reflectWrite", MethodTypeDesc.of(ConstantDescs.CD_void, FIELD, OBJECT, OBJECT));
                    restore(c, t, slots, 1);
                    c.with(i);
                    hit();
                } else {
                    c.with(i);
                }
            }

            void lookup(CodeBuilder c, InvokeInstruction i, String n, MethodTypeDesc t) {
                switch (n) {
                    case "findStaticGetter", "findStaticSetter", "findStaticVarHandle" -> {
                        int[] slots = spill(c, t, 0);
                        restore(c, t, slots, 0);
                        c.with(i).aload(slots[0]).aload(slots[1]).aload(slots[2]);
                        ClassDesc h = n.equals("findStaticVarHandle") ? VAR : HANDLE;
                        c.loadConstant(n.equals("findStaticSetter") ? 1 : 0).invokestatic(GUARD, "staticHandle",
                            MethodTypeDesc.of(h, h, ConstantDescs.CD_Class, ConstantDescs.CD_String, ConstantDescs.CD_Class,
                                ConstantDescs.CD_boolean));
                        hit();
                    }
                    case "findGetter", "findSetter", "findVarHandle" -> {
                        int[] slots = spill(c, t, 0);
                        restore(c, t, slots, 0);
                        c.with(i).aload(slots[0]).aload(slots[1]);
                        ClassDesc h = n.equals("findVarHandle") ? VAR : HANDLE;
                        c.invokestatic(GUARD, "handle", MethodTypeDesc.of(h, h, ConstantDescs.CD_Class, ConstantDescs.CD_String));
                        hit();
                    }
                    case "unreflectGetter", "unreflectSetter", "unreflectVarHandle" -> {
                        int[] slots = spill(c, t, 0);
                        restore(c, t, slots, 0);
                        ClassDesc h = n.equals("unreflectVarHandle") ? VAR : HANDLE;
                        c.with(i).aload(slots[0]).invokestatic(GUARD, "handle", MethodTypeDesc.of(h, h, FIELD));
                        hit();
                    }
                    case "defineHiddenClass", "defineHiddenClassWithClassData" -> {
                        int[] slots = spill(c, t, 0);
                        c.aload(slots[0]).invokestatic(GUARD, "hidden",
                            MethodTypeDesc.of(ConstantDescs.CD_byte.arrayType(), ConstantDescs.CD_byte.arrayType()));
                        restore(c, t, slots, 1);
                        c.with(i);
                        hit();
                    }
                    default -> c.with(i);
                }
            }

            /** Moves the arguments from {@code from} on into fresh locals. */
            int[] spill(CodeBuilder c, MethodTypeDesc t, int from) {
                int[] slots = new int[t.parameterCount()];
                for (int k = t.parameterCount() - 1; k >= from; k--) {
                    TypeKind kind = TypeKind.from(t.parameterType(k)).asLoadable();
                    slots[k] = c.allocateLocal(kind);
                    c.storeLocal(kind, slots[k]);
                }
                return slots;
            }

            void restore(CodeBuilder c, MethodTypeDesc t, int[] slots, int from) {
                for (int k = from; k < t.parameterCount(); k++) {
                    c.loadLocal(TypeKind.from(t.parameterType(k)).asLoadable(), slots[k]);
                }
            }
        }
    }
}
