package decaf.rt;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MethodRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * IntegerProperty bounds the exact bytes passed to defineClass fix: literals, or an upper bound
 * that is the size of a list the same initializer made from a literal-length array ({@link #sizes}).
 */
final class IntegerBounds {
    private static final String TYPE = "net/minecraft/world/level/block/state/properties/IntegerProperty";
    private static final String FACTORY = "(Ljava/lang/String;II)L" + TYPE + ";";
    private static final StackWalker WALK = StackWalker.getInstance(
            java.util.Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));
    record Literal(String name, int min, int max) {}
    private final Map<Class<?>, Map<Integer, Literal>> callers = new ConcurrentHashMap<>();
    /** Recorded here so that one pass over a class's constant pool serves all eight. */
    final BlockNumbers blockNumbers = new BlockNumbers();
    final ToolNumbers toolNumbers = new ToolNumbers();
    final AttributeNumbers attributeNumbers = new AttributeNumbers();
    final TagLiterals tagLiterals = new TagLiterals();
    final EquipmentLiterals equipmentLiterals = new EquipmentLiterals();
    final StateLiterals stateLiterals = new StateLiterals();
    final ShapeTurns shapeTurns = new ShapeTurns();

    /** {@code original} is the class as woven, before the loader's rewrite, and {@code bytes} what defineClass was given. */
    void record(Class<?> type, byte[] original, byte[] bytes) {
        // --fabric-epoch-ladder only, and last: nothing it finds is evidence.
        boolean tracing = ShapeTurns.tracing();
        try {
            var model = ClassFile.of().parse(bytes);
            boolean bounds = false, numbers = false, tools = false, attributes = false, tags = false, equipment = false, states = false, turns = false, writes = false;
            for (var entry : model.constantPool()) {
                if (!(entry instanceof MethodRefEntry ref)) continue;
                bounds |= ref.owner().asInternalName().equals(TYPE)
                        && ref.name().equalsString("create") && ref.type().equalsString(FACTORY);
                numbers |= BlockNumbers.setter(ref);
                tools |= ToolNumbers.relevant(ref);
                attributes |= AttributeNumbers.relevant(ref);
                tags |= TagLiterals.relevant(ref);
                equipment |= EquipmentLiterals.relevant(ref);
                states |= StateLiterals.relevant(ref);
                turns |= ShapeTurns.relevant(ref) || ShapeTurns.makesCounter(ref);
                writes |= tracing && ShapeTurns.writeMark(ref);
            }
            if (bounds) {
                var sites = initializers(model);
                if (!sites.isEmpty()) callers.put(type, sites);
            }
            if (numbers) blockNumbers.record(type, model);
            if (tools) toolNumbers.record(type, model);
            if (attributes) attributeNumbers.record(type, ClassFile.of().parse(original), model);
            if (tags) tagLiterals.record(type, model);
            if (equipment) equipmentLiterals.record(type, model);
            if (states) stateLiterals.record(type, model);
            if (turns) shapeTurns.record(type, model);
            if (writes) ShapeTurns.traceWrites(model);
        } catch (RuntimeException unsupported) {
            // No evidence. The normal counted-numeric gate still applies.
            if (tracing) ShapeTurns.traceUnreadable();
        }
    }

    static Map<Integer, Literal> initializers(ClassModel model) {
        var sites = new HashMap<Integer, Literal>();
        for (var method : model.methods()) {
            if (!method.methodName().equalsString("<clinit>") || !method.methodType().equalsString("()V")) continue;
            Object first = null, second = null, third = null;
            int offset = 0;
            for (var element : method.code().orElseThrow()) {
                // In particular a branch or handler target between producers
                // ends the proof, even if its fallthrough pushes literals.
                if (!(element instanceof Instruction ins)) {
                    first = second = third = null;
                    continue;
                }
                if (ins instanceof InvokeInstruction call && ins.opcode() == Opcode.INVOKESTATIC
                        && call.owner().asInternalName().equals(TYPE)
                        && call.name().equalsString("create") && call.type().equalsString(FACTORY)
                        && first instanceof String name && second instanceof Integer min && third instanceof Integer max) {
                    sites.put(offset, new Literal(name, min, max));
                }
                first = second;
                second = third;
                third = ins instanceof ConstantInstruction c ? c.constantValue() : null;
                offset += ins.sizeInBytes();
            }
            sizes(model, method, sites);
        }
        return Map.copyOf(sites);
    }

    /** An array made with a literal length. */
    private record Elements(int count) {}
    /** {@code Arrays.asList} of such an array: its size is the array's length and never changes. */
    private record Listed(int count) {}
    /** That list's {@code size()}, less any literal. */
    private record Size(int value) {}
    private static final Object UNKNOWN = new Object();
    private static final String LIST = "Ljava/util/List;";

    /**
     * Beautify's HangingPot and Trellis: {@code VALID = Arrays.asList(a, b, ...)}, then
     * {@code create("flowers", 0, VALID.size() - 1)}. No call the host answers takes part in that
     * number. The list is held in a {@code static final} field of this class, which since class
     * file version 53 only this initializer can store (JVMS 6.5 putstatic).
     *
     * <p>Everything before the call must be straight-line code from the initializer's start, so
     * the store read here is the one that ran. The one jump allowed is the loader's own check of
     * a static read ({@link BlockNumbers#guardEnd}). An instruction this does not follow ends the
     * walk, and any other operand is unknown.
     */
    private static void sizes(ClassModel model, MethodModel method, Map<Integer, Literal> sites) {
        if (model.majorVersion() < ClassFile.JAVA_9_VERSION) return;
        var fixed = new HashSet<String>();
        for (var field : model.fields()) {
            if (field.flags().has(AccessFlag.STATIC) && field.flags().has(AccessFlag.FINAL)
                    && field.fieldType().equalsString(LIST)) fixed.add(field.fieldName().stringValue());
        }
        if (fixed.isEmpty()) return;
        var elements = method.code().orElseThrow().elementList();
        var joins = ToolNumbers.joins(elements);
        var lists = new HashMap<String, Object>();
        // As in ToolNumbers, one entry stands for a long or a double too.
        var stack = new ArrayList<Object>();
        int offset = 0;
        for (int at = 0; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) return;
            if (!(element instanceof Instruction ins)) continue;
            switch (ins) {
                case BranchInstruction branch -> {
                    int end = BlockNumbers.guardEnd(elements, at, branch);
                    if (end < 0 || pop(stack, 1) == null) return;
                    if (elements.get(end) instanceof LabelTarget label && joins.contains(label.label())) return;
                    for (; at < end; at++) {
                        if (elements.get(at) instanceof Instruction skipped) offset += skipped.sizeInBytes();
                    }
                    continue;
                }
                case ConstantInstruction constant -> stack.add(constant.constantValue());
                case NewObjectInstruction made -> stack.add(UNKNOWN);
                case NewReferenceArrayInstruction made -> {
                    var length = pop(stack, 1);
                    if (length == null) return;
                    stack.add(length.getFirst() instanceof Integer count ? new Elements(count) : UNKNOWN);
                }
                case FieldInstruction field -> {
                    boolean isStatic = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.PUTSTATIC;
                    boolean read = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.GETFIELD;
                    var operands = pop(stack, (isStatic ? 0 : 1) + (read ? 0 : 1));
                    if (operands == null) return;
                    String name = field.name().stringValue();
                    boolean own = isStatic && fixed.contains(name) && field.type().equalsString(LIST)
                            && field.owner().asInternalName().equals(model.thisClass().asInternalName());
                    if (read) stack.add(own ? lists.getOrDefault(name, UNKNOWN) : UNKNOWN);
                    else if (own) lists.put(name, operands.getFirst());
                }
                case InvokeDynamicInstruction call -> {
                    if (pop(stack, call.typeSymbol().parameterCount()) == null) return;
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(UNKNOWN);
                }
                case InvokeInstruction call -> {
                    boolean isStatic = call.opcode() == Opcode.INVOKESTATIC;
                    // The receiver first, when there is one.
                    var operands = pop(stack, call.typeSymbol().parameterCount() + (isStatic ? 0 : 1));
                    if (operands == null) return;
                    String owner = call.owner().asInternalName();
                    Object result = UNKNOWN;
                    if (isStatic && owner.equals("java/util/Arrays") && call.name().equalsString("asList")
                            && call.type().equalsString("([Ljava/lang/Object;)Ljava/util/List;")
                            && operands.getFirst() instanceof Elements array) {
                        result = new Listed(array.count());
                    } else if (call.opcode() == Opcode.INVOKEINTERFACE && owner.equals("java/util/List")
                            && call.name().equalsString("size") && call.type().equalsString("()I")
                            && operands.getFirst() instanceof Listed list) {
                        result = new Size(list.count());
                    } else if (isStatic && owner.equals(TYPE) && call.name().equalsString("create")
                            && call.type().equalsString(FACTORY) && operands.get(0) instanceof String name
                            && operands.get(1) instanceof Integer min && operands.get(2) instanceof Size max) {
                        sites.put(offset, new Literal(name, min, max.value()));
                    }
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(result);
                }
                default -> {
                    switch (ins.opcode()) {
                        case DUP -> {
                            if (stack.isEmpty()) return;
                            stack.add(stack.getLast());
                        }
                        case POP -> {
                            if (pop(stack, 1) == null) return;
                        }
                        case AASTORE -> {
                            if (pop(stack, 3) == null) return;
                        }
                        case ISUB -> {
                            var operands = pop(stack, 2);
                            if (operands == null) return;
                            stack.add(operands.get(0) instanceof Size size && operands.get(1) instanceof Integer less
                                    ? new Size(size.value() - less) : UNKNOWN);
                        }
                        case NOP -> {}
                        default -> {
                            return;
                        }
                    }
                }
            }
            offset += ins.sizeInBytes();
        }
    }

    /** The top {@code count} operands, lowest first, taken off the stack; null when it holds fewer. */
    private static List<Object> pop(List<Object> stack, int count) {
        if (stack.size() < count) return null;
        var top = stack.subList(stack.size() - count, stack.size());
        var operands = new ArrayList<>(top);
        top.clear();
        return operands;
    }

    static boolean verified(Object[] args) {
        ModClassLoader loader = Driver.loader;
        if (loader == null || args.length != 3 || !(args[0] instanceof String name)
                || !(args[1] instanceof Integer min) || !(args[2] instanceof Integer max)) return false;
        var expected = new Literal(name, min, max);
        return WALK.walk(frames -> frames.dropWhile(f ->
                !f.getClassName().equals(TYPE.replace('/', '.')) || !f.getMethodName().equals("create")
                || !f.getDescriptor().equals(FACTORY)).skip(1).findFirst().filter(f ->
                f.getMethodName().equals("<clinit>") && f.getDescriptor().equals("()V")
                && expected.equals(loader.integerBounds.callers.getOrDefault(f.getDeclaringClass(), Map.of())
                        .get(f.getByteCodeIndex()))).isPresent());
    }
}
