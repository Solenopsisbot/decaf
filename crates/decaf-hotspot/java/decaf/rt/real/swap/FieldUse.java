package decaf.rt.real.swap;

import java.lang.classfile.ClassModel;
import java.lang.classfile.Attributes;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeModel;
import java.lang.classfile.FieldModel;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.Signature;
import java.lang.classfile.TypeKind;
import java.lang.classfile.instruction.ArrayLoadInstruction;
import java.lang.classfile.instruction.ArrayStoreInstruction;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.ConvertInstruction;
import java.lang.classfile.instruction.ExceptionCatch;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.IncrementInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.MonitorInstruction;
import java.lang.classfile.instruction.NewMultiArrayInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewPrimitiveArrayInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.classfile.instruction.NopInstruction;
import java.lang.classfile.instruction.OperatorInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.StackInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.UnaryOperator;

/**
 * What the game's code does with each field once its object exists.
 *
 * <p>A write outside the constructors makes a field {@link WorldTable.Kind#WRITTEN}. A field whose
 * type is a container (an array, a collection, an atomic, a buffer) is {@code CONTAINER} unless
 * every use in the game is a read this class recognises and every value put into it was made fresh
 * in the constructor, or by a factory whose result cannot change. Anything not recognised counts
 * as a change. Two things are not followed: a constructor that keeps a second reference to the
 * container it just made and hands that to someone else, and what a lambda captured.
 *
 * <p>The stack is followed in a straight line and dropped at a branch target. A container still on
 * it there is taken as changed.
 */
final class FieldUse {
    private static final Set<String> READS = Set.of(
        "get", "getOrDefault", "containsKey", "containsValue", "contains", "containsAll", "size", "isEmpty",
        "length", "hashCode", "equals", "toString", "forEach", "indexOf", "lastIndexOf", "stream", "iterator",
        "entrySet", "keySet", "values", "hasNext", "next", "getKey", "getValue", "getInt", "getLong", "getFloat",
        "getDouble", "getBoolean", "getByte", "getShort", "getChar", "nextInt", "nextLong", "toArray", "getFirst",
        "getLast", "listIterator", "subList", "reference2ObjectEntrySet", "object2IntEntrySet", "int2ObjectEntrySet",
        "object2ObjectEntrySet", "fastIterator", "getIntValue", "getIntKey", "firstKey", "lastKey", "first", "last",
        "nextSetBit", "cardinality", "inverse", "rowKeySet", "columnKeySet", "cellSet", "row", "column", "clone",
        "x", "y", "z", "w", "comparator", "headMap", "tailMap", "floorEntry", "ceilingEntry", "floorKey",
        "ceilingKey", "firstEntry", "lastEntry", "toIntArray", "toLongArray", "intStream", "parallelStream",
        "spliterator", "defaultReturnValue", "isPresent", "orElse", "orElseThrow", "map", "flatMap", "filter", "ifPresent",
        "orElseGet", "asMap", "keys", "entries", "getInts", "ordinal", "getClass");
    /** Results that still are, or can reach into, the container. */
    private static final Set<String> VIEWS = Set.of(
        "iterator", "entrySet", "keySet", "values", "listIterator", "subList", "reference2ObjectEntrySet",
        "object2IntEntrySet", "int2ObjectEntrySet", "object2ObjectEntrySet", "fastIterator", "inverse", "rowKeySet",
        "columnKeySet", "cellSet", "row", "column", "headMap", "tailMap", "asMap", "keys", "entries");
    /** Static calls that copy or read their container argument. */
    private static final Set<String> COPIES = Set.of(
        "java/util/List#copyOf", "java/util/Set#copyOf", "java/util/Map#copyOf", "java/util/Arrays#stream",
        "java/util/Arrays#copyOf", "java/util/Arrays#copyOfRange", "java/util/Arrays#hashCode",
        "java/util/Arrays#equals", "java/util/Arrays#toString", "java/util/stream/Stream#of", "java/util/List#of",
        "java/util/Set#of",
        "com/google/common/collect/ImmutableList#copyOf", "com/google/common/collect/ImmutableSet#copyOf",
        "com/google/common/collect/ImmutableMap#copyOf", "com/google/common/collect/Iterables#getLast");
    /** Factories whose result never changes. */
    private static final Set<String> CONSTANT = Set.of(
        "java/util/List#of", "java/util/Set#of", "java/util/Map#of", "java/util/Map#ofEntries", "java/util/List#copyOf",
        "java/util/Set#copyOf", "java/util/Map#copyOf", "java/util/Collections#emptyList",
        "java/util/Collections#emptyMap", "java/util/Collections#emptySet", "java/util/stream/Stream#toList",
        "java/util/Collections#singletonList", "java/util/Collections#singleton");

    /** A value read from a field. {@code filling}: by the initializer of the very object or class it is in. */
    private record Site(String field, boolean filling) {}

    /** The object a constructor makes. */
    private static final Object THIS = new Object();

    private static final Object FRESH = new Object() {
        public String toString() {
            return "fresh";
        }
    };
    private static final Object FIXED_VALUE = new Object() {
        public String toString() {
            return "constant";
        }
    };

    private final Set<String> written = new HashSet<>();
    private final Set<String> changed = new HashSet<>();
    /** A put of a value that is neither fresh nor constant: something else may hold it. */
    private final Set<String> aliased = new HashSet<>();
    /** At least one put that is not a constant factory's result. */
    private final Set<String> notConstant = new HashSet<>();

    /** For a reviewer: which methods write a field, change its container or let go of it. */
    final Map<String, Set<String>> why = new HashMap<>();

    WorldTable.Kind kind(String key) {
        if (written.contains(key)) return WorldTable.Kind.WRITTEN;
        if (!followed(key)) return WorldTable.Kind.FIXED;
        if (!notConstant.contains(key) && !nested.contains(key)) return WorldTable.Kind.FIXED;
        return changed.contains(key) ? WorldTable.Kind.CONTAINER
            : aliased.contains(key) ? WorldTable.Kind.SHARED : WorldTable.Kind.FIXED;
    }

    /** Whether what a field refers to can change while the field stays the same. */
    static boolean followed(String key, Set<String> nested) {
        return nested.contains(key) || container(key.substring(key.lastIndexOf(':') + 1));
    }

    private boolean followed(String key) {
        return followed(key, nested);
    }

    /** The fields whose container the methods read so far change or let go of. */
    Set<String> changed() {
        return changed;
    }

    /**
     * Whether a field of this type can hold something whose contents change behind it. True for
     * every type not known to be a value: a game class answers for its own fields, and what is
     * listed here has nothing that changes.
     */
    static boolean container(String desc) {
        if (desc.length() == 1) return false;
        if (desc.startsWith("[")) return true;
        String n = desc.substring(1, desc.length() - 1);
        if (n.startsWith("net/minecraft/")) return false;
        if (n.startsWith("com/google/common/collect/Immutable")) return n.endsWith("$Builder");
        for (String v : VALUE_PACKAGES) if (n.startsWith(v)) return n.endsWith("Builder");
        return !VALUES.contains(n);
    }

    private static final List<String> VALUE_PACKAGES = List.of(
        "java/util/function/", "java/util/regex/Pattern", "java/time/", "org/slf4j/Logger", "org/slf4j/Marker",
        "com/mojang/serialization/", "com/mojang/datafixers/", "com/mojang/math/", "com/mojang/brigadier/exceptions/",
        "com/google/common/hash/HashCode", "com/google/common/hash/HashFunction", "com/google/common/escape/",
        "com/google/common/primitives/Unsigned", "org/apache/commons/lang3/function/", "jdk/jfr/EventType");
    private static final Set<String> VALUES = Set.of(
        "java/lang/String", "java/lang/Boolean", "java/lang/Byte", "java/lang/Character", "java/lang/Short",
        "java/lang/Integer", "java/lang/Long", "java/lang/Float", "java/lang/Double", "java/lang/Class",
        "java/lang/Runnable", "java/lang/StackTraceElement", "java/util/UUID", "java/util/Optional",
        "java/util/OptionalInt", "java/util/OptionalLong", "java/util/OptionalDouble", "java/util/Locale",
        "java/util/Comparator", "java/util/HexFormat", "java/util/Base64$Encoder", "java/nio/file/Path",
        "java/nio/file/PathMatcher", "java/nio/file/attribute/FileTime", "java/io/File", "java/net/URI", "java/net/URL",
        "com/google/common/base/Splitter", "com/google/common/base/Joiner", "com/google/common/base/CharMatcher",
        "com/google/common/net/HostAndPort", "com/google/gson/Gson", "com/mojang/brigadier/suggestion/SuggestionProvider",
        "com/mojang/brigadier/arguments/ArgumentType", "org/apache/commons/lang3/math/Fraction",
        "it/unimi/dsi/fastutil/Hash$Strategy", "it/unimi/dsi/fastutil/ints/IntImmutableList");

    /**
     * Fields whose type arguments name a container, or do not say: a map of lists. What comes out
     * of such a field can change too, so taking an element out counts as a change.
     */
    private final Set<String> nested;
    /** From a field as an instruction names it to the class that declares it. */
    private final UnaryOperator<String> declaring;

    FieldUse(Set<String> nested, UnaryOperator<String> declaring) {
        this.nested = nested;
        this.declaring = declaring;
    }

    /** Adds the nested fields of a class. */
    static void nested(ClassModel m, Set<String> nested) {
        for (FieldModel f : m.fields()) {
            String desc = f.fieldType().stringValue();
            String sig = f.findAttribute(Attributes.signature()).map(a -> a.signature().stringValue()).orElse(null);
            if (sig != null && nested(Signature.parseFrom(sig), false)) {
                nested.add(m.thisClass().asInternalName() + "#" + f.fieldName().stringValue() + ":" + desc);
            }
        }
    }

    private static boolean nested(Signature s, boolean inside) {
        return switch (s) {
            case Signature.ArrayTypeSig a -> inside || nested(a.componentSignature(), false);
            case Signature.TypeVarSig v -> inside;
            case Signature.ClassTypeSig c -> {
                String d = "L" + c.className().replace('.', '/') + ";";
                if (inside && container(d)) yield true;
                // A game class, a function or a codec answers for what it holds.
                if (!container(d) && !HOLDERS.contains(c.className())) yield false;
                yield c.typeArgs().stream().anyMatch(t -> !(t instanceof Signature.TypeArg.Bounded b)
                    || b.wildcardIndicator() == Signature.TypeArg.Bounded.WildcardIndicator.SUPER || nested(b.boundType(), true));
            }
            default -> false;
        };
    }

    /** Values that hand out what was put into them. */
    private static final Set<String> HOLDERS = Set.of("java/util/Optional", "com/mojang/datafixers/util/Either",
        "com/mojang/datafixers/util/Pair", "com/google/common/collect/ImmutableList", "com/google/common/collect/ImmutableSet",
        "com/google/common/collect/ImmutableMap", "com/google/common/collect/ImmutableSortedMap");

    /** Reads that say something about the elements without handing one out. */
    private static final Set<String> COUNTING = Set.of("size", "isEmpty", "isPresent", "containsKey", "containsValue",
        "contains", "containsAll", "equals", "hashCode", "toString", "getClass", "length");

    void read(ClassModel m) {
        for (MethodModel mm : m.methods()) read(m.thisClass().asInternalName(), mm);
    }

    void read(String self, MethodModel mm) {
        CodeModel code = mm.code().orElse(null);
        if (code != null) {
            String name = mm.methodName().stringValue();
            // Locals are followed without regard to order: every value a slot ever holds.
            Map<Integer, Set<Object>> locals = new HashMap<>();
            if (name.equals("<init>")) locals.put(0, new HashSet<>(Set.of(THIS)));
            int before;
            do {
                before = locals.values().stream().mapToInt(Set::size).sum();
                new Walk(self, name, locals, false).run(code);
            } while (locals.values().stream().mapToInt(Set::size).sum() != before);
            new Walk(self, name, locals, true).run(code);
        }
    }

    private final class Walk {
        final String self;
        final String method;
        final Map<Integer, Set<Object>> locals;
        final boolean record;
        final List<Set<Object>> stack = new ArrayList<>();
        final Set<Label> targets = new HashSet<>();

        Walk(String self, String method, Map<Integer, Set<Object>> locals, boolean record) {
            this.self = self;
            this.method = method;
            this.locals = locals;
            this.record = record;
        }

        void push(Set<Object> v) {
            stack.add(v);
        }

        void push(int n) {
            for (int i = 0; i < n; i++) push(Set.of());
        }

        Set<Object> pop() {
            return stack.isEmpty() ? Set.of() : stack.removeLast();
        }

        void escape(Set<Object> v) {
            if (!record) return;
            for (Object o : v) if (o instanceof Site s) changed(s.field, "lets go of");
        }

        /** Something changed the container. A constructor filling its own object's field does not count. */
        void change(Set<Object> v) {
            if (!record) return;
            for (Object o : v) {
                if (o instanceof Site s && !s.filling) changed(s.field, "changes");
            }
        }

        /** An element of a nested container leaves it: from here on nobody follows it. */
        void handsOut(Set<Object> v) {
            if (!record) return;
            for (Object o : v) {
                if (o instanceof Site s && !s.filling && nested.contains(s.field)) changed(s.field, "takes an element of");
            }
        }

        void changed(String field, String how) {
            changed.add(field);
            why.computeIfAbsent(field, k -> new HashSet<>()).add(how + " in " + self + "." + method);
        }

        void dropAll() {
            stack.forEach(this::escape);
            stack.clear();
        }

        void run(CodeModel code) {
            for (CodeElement e : code) {
                switch (e) {
                    case BranchInstruction b -> targets.add(b.target());
                    case TableSwitchInstruction s -> {
                        targets.add(s.defaultTarget());
                        s.cases().forEach(c -> targets.add(c.target()));
                    }
                    case LookupSwitchInstruction s -> {
                        targets.add(s.defaultTarget());
                        s.cases().forEach(c -> targets.add(c.target()));
                    }
                    case ExceptionCatch c -> targets.add(c.handler());
                    default -> { }
                }
            }
            for (CodeElement e : code) step(e);
        }

        void step(CodeElement e) {
            switch (e) {
                case LabelTarget l -> {
                    if (targets.contains(l.label())) dropAll();
                }
                case LoadInstruction i -> {
                    push(Set.copyOf(locals.getOrDefault(i.slot(), Set.of())));
                    if (i.typeKind().slotSize() == 2) push(1);
                }
                case StoreInstruction i -> {
                    if (i.typeKind().slotSize() == 2) pop();
                    Set<Object> v = pop();
                    if (!v.isEmpty()) locals.computeIfAbsent(i.slot(), k -> new HashSet<>()).addAll(v);
                }
                case FieldInstruction f -> field(f);
                case InvokeInstruction i -> invoke(i);
                case InvokeDynamicInstruction i -> {
                    MethodTypeDesc t = i.typeSymbol();
                    for (int k = t.parameterCount() - 1; k >= 0; k--) escape(take(t.parameterType(k)));
                    result(t.returnType(), Set.of());
                }
                case ConstantInstruction c -> push(c.typeKind().slotSize());
                case NewObjectInstruction n -> push(Set.of(FRESH));
                case NewPrimitiveArrayInstruction n -> {
                    pop();
                    push(Set.of(FRESH));
                }
                case NewReferenceArrayInstruction n -> {
                    pop();
                    push(Set.of(FRESH));
                }
                case NewMultiArrayInstruction n -> {
                    for (int k = 0; k < n.dimensions(); k++) pop();
                    push(Set.of(FRESH));
                }
                case ArrayLoadInstruction a -> {
                    pop();
                    Set<Object> array = pop();
                    // An inner array of a field's array is still that field's content.
                    push(a.typeKind() == TypeKind.REFERENCE ? inner(array) : Set.of());
                    if (a.typeKind().slotSize() == 2) push(1);
                }
                case ArrayStoreInstruction a -> {
                    if (a.typeKind().slotSize() == 2) pop();
                    escape(pop());
                    pop();
                    Set<Object> array = pop();
                    change(array);
                }
                case TypeCheckInstruction t -> {
                    Set<Object> v = pop();
                    push(t.opcode() == Opcode.CHECKCAST ? v : Set.of());
                }
                case ConvertInstruction c -> {
                    for (int k = 0; k < c.fromType().slotSize(); k++) pop();
                    push(c.toType().slotSize());
                }
                case OperatorInstruction o -> operator(o);
                case IncrementInstruction i -> { }
                case NopInstruction n -> { }
                case MonitorInstruction x -> pop();
                case StackInstruction s -> shuffle(s.opcode());
                case ReturnInstruction r -> dropAll();
                case ThrowInstruction t -> dropAll();
                case BranchInstruction b -> {
                    switch (b.opcode()) {
                        case GOTO, GOTO_W -> dropAll();
                        case IF_ACMPEQ, IF_ACMPNE, IF_ICMPEQ, IF_ICMPNE, IF_ICMPGE, IF_ICMPGT, IF_ICMPLE, IF_ICMPLT -> {
                            pop();
                            pop();
                        }
                        default -> pop();
                    }
                }
                case TableSwitchInstruction s -> pop();
                case LookupSwitchInstruction s -> pop();
                default -> { }
            }
        }

        Set<Object> sites(Set<Object> v) {
            Set<Object> out = new HashSet<>();
            for (Object o : v) if (o instanceof Site) out.add(o);
            return out;
        }

        /** The sites whose elements are arrays or containers themselves. */
        Set<Object> inner(Set<Object> array) {
            Set<Object> out = sites(array);
            out.removeIf(o -> {
                String key = ((Site) o).field;
                String d = key.substring(key.lastIndexOf(':') + 1);
                return d.startsWith("[") && !container(d.substring(1)) && !nested.contains(key);
            });
            return out;
        }

        Set<Object> take(ClassDesc t) {
            if (TypeKind.from(t).slotSize() == 2) pop();
            return pop();
        }

        void result(ClassDesc t, Set<Object> v) {
            int n = TypeKind.from(t).slotSize();
            if (n == 0) return;
            push(v);
            if (n == 2) push(1);
        }

        void field(FieldInstruction f) {
            String key = declaring.apply(f.owner().asInternalName() + "#" + f.name().stringValue() + ":" + f.type().stringValue());
            boolean isStatic = f.opcode() == Opcode.GETSTATIC || f.opcode() == Opcode.PUTSTATIC;
            boolean mine = f.owner().asInternalName().equals(self);
            if (f.opcode() == Opcode.GETFIELD || f.opcode() == Opcode.GETSTATIC) {
                boolean filling = mine && (isStatic ? method.equals("<clinit>") : pop().equals(Set.of(THIS)));
                if (!mine && !isStatic) pop();
                result(f.typeSymbol(), followed(key) ? Set.of(new Site(key, filling)) : Set.of());
                return;
            }
            Set<Object> v = take(f.typeSymbol());
            boolean filling = mine && (isStatic ? method.equals("<clinit>") : pop().equals(Set.of(THIS)));
            if (!mine && !isStatic) pop();
            escape(v);
            if (!record) return;
            if (!filling) {
                written.add(key);
                why.computeIfAbsent(key, k -> new HashSet<>()).add("writes in " + self + "." + method);
            }
            if (!v.equals(Set.of(FIXED_VALUE))) notConstant.add(key);
            if (!v.equals(Set.of(FIXED_VALUE)) && !v.equals(Set.of(FRESH))) aliased.add(key);
        }

        void invoke(InvokeInstruction i) {
            MethodTypeDesc t = i.typeSymbol();
            String name = i.name().stringValue();
            String owner = i.owner().asInternalName();
            boolean copies = COPIES.contains(owner + "#" + name)
                    && (!name.equals("of") || t.parameterCount() == 1 && t.parameterType(0).isArray())
                || name.equals("<init>") && (owner.startsWith("java/util/") || owner.startsWith("it/unimi/"));
            boolean reads = READS.contains(name);
            for (int k = t.parameterCount() - 1; k >= 0; k--) {
                Set<Object> arg = take(t.parameterType(k));
                if (!copies) escape(arg);
            }
            Set<Object> out = Set.of();
            if (i.opcode() != Opcode.INVOKESTATIC) {
                Set<Object> self = pop();
                if (!reads && !name.equals("<init>")) change(self);
                if (!COUNTING.contains(name)) handsOut(self);
                if (VIEWS.contains(name) || name.equals("next")) out = sites(self);
            } else if (CONSTANT.contains(owner + "#" + name)) {
                out = Set.of(FIXED_VALUE);
            }
            if (owner.equals("java/util/stream/Stream")) {
                if (name.equals("toList")) out = Set.of(FIXED_VALUE);
                if (name.equals("collect") || name.equals("toArray")) out = Set.of(FRESH);
            }
            if (owner.startsWith("com/google/common/collect/Immutable") && !name.equals("builder") && (name.startsWith("build") || name.equals("of")
                || name.startsWith("copyOf"))) out = Set.of(FIXED_VALUE);
            // What javac writes for an enum: a private method that makes the array of constants.
            if (owner.equals(self) && name.equals("$values")) out = Set.of(FRESH);
            if (i.opcode() == Opcode.INVOKESTATIC && owner.startsWith("com/google/common/collect/")
                && (name.startsWith("new") || name.startsWith("create"))) out = Set.of(FRESH);
            result(t.returnType(), out);
        }

        void operator(OperatorInstruction o) {
            int kind = o.typeKind().slotSize();
            switch (o.opcode()) {
                case ARRAYLENGTH -> {
                    pop();
                    push(1);
                }
                case INEG, FNEG, LNEG, DNEG -> { }
                case LCMP, DCMPG, DCMPL -> {
                    for (int k = 0; k < 4; k++) pop();
                    push(1);
                }
                case FCMPG, FCMPL -> {
                    pop();
                    pop();
                    push(1);
                }
                case LSHL, LSHR, LUSHR -> pop();
                default -> {
                    for (int k = 0; k < kind; k++) pop();
                }
            }
        }

        void shuffle(Opcode op) {
            switch (op) {
                case POP -> pop();
                case POP2 -> {
                    pop();
                    pop();
                }
                case DUP -> {
                    var a = pop();
                    push(a);
                    push(a);
                }
                case DUP_X1 -> {
                    var a = pop();
                    var b = pop();
                    push(a);
                    push(b);
                    push(a);
                }
                case DUP_X2 -> {
                    var a = pop();
                    var b = pop();
                    var c = pop();
                    push(a);
                    push(c);
                    push(b);
                    push(a);
                }
                case DUP2 -> {
                    var a = pop();
                    var b = pop();
                    push(b);
                    push(a);
                    push(b);
                    push(a);
                }
                case DUP2_X1 -> {
                    var a = pop();
                    var b = pop();
                    var c = pop();
                    push(b);
                    push(a);
                    push(c);
                    push(b);
                    push(a);
                }
                case DUP2_X2 -> {
                    var a = pop();
                    var b = pop();
                    var c = pop();
                    var d = pop();
                    push(b);
                    push(a);
                    push(d);
                    push(c);
                    push(b);
                    push(a);
                }
                case SWAP -> {
                    var a = pop();
                    var b = pop();
                    push(a);
                    push(b);
                }
                default -> { }
            }
        }
    }
}
