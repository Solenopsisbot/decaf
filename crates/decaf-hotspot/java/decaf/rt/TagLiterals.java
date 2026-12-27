package decaf.rt;

import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Literal {@code int}s a mod puts in a {@code CompoundTag} it has just made, and the
 * {@code CustomData.of} of that tag, in the exact bytes passed to defineClass.
 *
 * <p>The rule is {@link ToolNumbers}'s, with no step into a caller: after a counted 0 no number is
 * known, unless the code shows that it is a constant and that no jump, switch or return came
 * before the call in its method. The key must be a constant too, since a mod can build one from a
 * number. The tag must be one the same method made and has given to nothing but such calls, so
 * its whole contents follow from the code.
 *
 * <p>{@code of} is checked as well, because a {@code putInt} the mod skipped over a counted 0 never
 * reaches the bridge: only the code before {@code of} shows that there was none.
 */
final class TagLiterals {
    static final String TAG = "net/minecraft/nbt/CompoundTag";
    static final String DATA = "net/minecraft/world/item/component/CustomData";
    static final String PUT_INT = "(Ljava/lang/String;I)V";
    static final String OF = "(L" + TAG + ";)L" + DATA + ";";
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** For a test that has no loader. With one open this is never read. */
    static TagLiterals withoutLoader;

    /** A call instruction of one class. */
    record Site(String method, String type, int bci) {}

    /** What the code shows about one call. */
    sealed interface Proof permits Put, Data {}
    /** {@code putInt(key, value)}. */
    record Put(String key, int value) implements Proof {}
    /** {@code CustomData.of} of a tag that holds exactly these. */
    record Data(Map<String, Integer> contents) implements Proof {}

    private record Literal(Object value) {}
    /** A tag this method made. {@code own} ends when anything else could have reached it. */
    private static final class Made {
        final Map<String, Integer> contents = new HashMap<>();
        boolean own = true;
    }
    private static final Object UNKNOWN = new Object();

    private final Map<Class<?>, Map<Site, Proof>> callers = new ConcurrentHashMap<>();

    static boolean putInt(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(TAG) && ref.name().equalsString("putInt")
                && ref.type().equalsString(PUT_INT);
    }

    void record(Class<?> type, ClassModel model) {
        var sites = sites(model);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    static Map<Site, Proof> sites(ClassModel model) {
        var sites = new HashMap<Site, Proof>();
        for (var method : model.methods()) scan(method, sites);
        return Map.copyOf(sites);
    }

    private static void scan(MethodModel method, Map<Site, Proof> sites) {
        var code = method.code().orElse(null);
        if (code == null) return;
        var elements = code.elementList();
        var joins = ToolNumbers.joins(elements);
        // As in ToolNumbers, one entry stands for a long or a double too.
        var stack = new ArrayList<Object>();
        var locals = new HashMap<Integer, Object>();
        int offset = 0;
        for (int at = 0; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) return;
            if (!(element instanceof Instruction ins)) continue;
            switch (ins) {
                case BranchInstruction branch -> {
                    // The loader's check of a static read, which refuses or goes on.
                    int end = BlockNumbers.guardEnd(elements, at, branch);
                    if (end < 0 || pop(stack, 1) == null) return;
                    if (elements.get(end) instanceof LabelTarget label && joins.contains(label.label())) return;
                    for (; at < end; at++) {
                        if (elements.get(at) instanceof Instruction skipped) offset += skipped.sizeInBytes();
                    }
                    continue;
                }
                case ConstantInstruction constant -> stack.add(new Literal(constant.constantValue()));
                case LoadInstruction load -> stack.add(locals.getOrDefault(load.slot(), UNKNOWN));
                case StoreInstruction store -> {
                    var stored = pop(stack, 1);
                    if (stored == null) return;
                    // A long or a double takes the next slot too.
                    locals.remove(store.slot() + 1);
                    locals.put(store.slot(), stored.getFirst());
                }
                case NewObjectInstruction made ->
                        stack.add(made.className().asInternalName().equals(TAG) ? new Made() : UNKNOWN);
                case FieldInstruction field -> {
                    boolean isStatic = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.PUTSTATIC;
                    boolean read = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.GETFIELD;
                    var operands = pop(stack, (isStatic ? 0 : 1) + (read ? 0 : 1));
                    if (operands == null) return;
                    escape(operands);
                    if (read) stack.add(UNKNOWN);
                }
                case InvokeDynamicInstruction call -> {
                    var operands = pop(stack, call.typeSymbol().parameterCount());
                    if (operands == null) return;
                    escape(operands);
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(UNKNOWN);
                }
                case InvokeInstruction call -> {
                    // The receiver first, when there is one.
                    var operands = pop(stack, call.typeSymbol().parameterCount()
                            + (call.opcode() == Opcode.INVOKESTATIC ? 0 : 1));
                    if (operands == null) return;
                    var proof = proof(call, operands);
                    if (proof != null) {
                        sites.put(new Site(method.methodName().stringValue(), method.methodType().stringValue(),
                                offset), proof);
                    } else if (!emptyTag(call, operands)) {
                        escape(operands);
                    }
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(UNKNOWN);
                }
                default -> {
                    if (ins.opcode() == Opcode.DUP && !stack.isEmpty()) stack.add(stack.getLast());
                    else if (ins.opcode() == Opcode.POP) {
                        if (pop(stack, 1) == null) return;
                    } else if (ins.opcode() != Opcode.NOP) return;
                }
            }
            offset += ins.sizeInBytes();
        }
    }

    /** {@code new CompoundTag()}, which leaves the tag to the method. */
    private static boolean emptyTag(InvokeInstruction call, List<Object> operands) {
        return call.opcode() == Opcode.INVOKESPECIAL && call.owner().asInternalName().equals(TAG)
                && call.name().equalsString("<init>") && call.type().equalsString("()V")
                && operands.getFirst() instanceof Made;
    }

    /** What is known of this call, or null. A proven {@code putInt} is added to its tag. */
    private static Proof proof(InvokeInstruction call, List<Object> operands) {
        if (operands.isEmpty() || !(operands.getFirst() instanceof Made tag) || !tag.own) return null;
        if (call.opcode() == Opcode.INVOKEVIRTUAL && putInt(call.method())) {
            if (!(operands.get(1) instanceof Literal(String key))
                    || !(operands.get(2) instanceof Literal(Integer value))) return null;
            tag.contents.put(key, value);
            return new Put(key, value);
        }
        // `of` keeps a copy, so the tag is still the method's own.
        if (call.opcode() == Opcode.INVOKESTATIC && !call.isInterface()
                && call.owner().asInternalName().equals(DATA)
                && call.name().equalsString("of") && call.type().equalsString(OF)) {
            return new Data(Map.copyOf(tag.contents));
        }
        return null;
    }

    private static void escape(List<Object> operands) {
        for (var operand : operands) {
            if (operand instanceof Made tag) tag.own = false;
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

    /** Whether the {@code putInt} the bridge is answering is a recorded one of this key and value. */
    static boolean put(Object key, Object value) {
        return key instanceof String name && value instanceof Integer number
                && new Put(name, number).equals(running(TAG, "putInt", PUT_INT));
    }

    /** Whether the {@code CustomData.of} the bridge is answering is a recorded one of these contents. */
    static boolean data(Map<String, Integer> contents) {
        return new Data(contents).equals(running(DATA, "of", OF));
    }

    /**
     * What is recorded for the call the bridge is answering, or null. The frame above the
     * bridge's own must be the shim's method and the next one the mod's. Hidden frames are shown,
     * so a method handle or a reflective call between them is other code.
     */
    private static Proof running(String owner, String name, String type) {
        ModClassLoader loader = Driver.loader;
        TagLiterals recorded = loader != null ? loader.integerBounds.tagLiterals : withoutLoader;
        if (recorded == null || recorded.callers.isEmpty()) return null;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (above.size() < 2) return null;
            var shim = above.get(0);
            if (!shim.getClassName().equals(owner.replace('/', '.')) || !shim.getMethodName().equals(name)
                    || !shim.getDescriptor().equals(type)) return null;
            var mod = above.get(1);
            return recorded.callers.getOrDefault(mod.getDeclaringClass(), Map.of()).get(
                    new Site(mod.getMethodName(), mod.getDescriptor(), mod.getByteCodeIndex()));
        });
    }
}
