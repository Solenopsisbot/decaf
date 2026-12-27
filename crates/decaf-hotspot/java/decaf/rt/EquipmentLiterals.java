package decaf.rt;

import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Literal booleans given to {@code Equippable.Builder.setDamageOnHurt}, in the exact bytes passed
 * to defineClass ({@code State::damage_on_hurt_known}).
 *
 * <p>A counted call answers 0 or false and nothing on that value says so, so after one a boolean is
 * known only when the code shows that it is a constant. The builder must also be the one that
 * {@code Equippable.builder(slot)} returned to the same straight-line code: it stays on the operand
 * stack, through the setters the bridge answers, with no jump, jump target, handler, switch or
 * return between that call and this one. So no branch can have chosen the boolean or an earlier
 * setter of this builder. The one jump allowed is the loader's check of a static read
 * ({@link BlockNumbers#guardEnd}), which refuses or goes on.
 *
 * <p>Unlike {@link BlockNumbers}, whose setters write to a builder made elsewhere, a jump
 * <em>before</em> {@code Equippable.builder} does not end the proof. It can choose whether the
 * whole builder is made, as it can for any registration, but nothing in the builder.
 */
final class EquipmentLiterals {
    static final String EQUIP = "net/minecraft/world/item/equipment/Equippable";
    static final String BUILDER = "net/minecraft/world/item/equipment/Equippable$Builder";
    private static final String RESULT = ")L" + BUILDER + ";";
    private static final String FACTORY = "(Lnet/minecraft/world/entity/EquipmentSlot;" + RESULT;
    static final String SETTER = "setDamageOnHurt";
    static final String TYPE = "(Z" + RESULT;
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** For a test that has no loader. With one open this is never read. */
    static EquipmentLiterals withoutLoader;

    /** A call instruction of one class. */
    record Site(String method, String type, int bci) {}

    /** What an operand is known to be, besides a constant's own value. */
    private enum Operand { UNKNOWN, BUILDER }

    private final Map<Class<?>, Map<Site, Boolean>> callers = new ConcurrentHashMap<>();

    static boolean relevant(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(BUILDER)
                && ref.name().equalsString(SETTER) && ref.type().equalsString(TYPE);
    }

    void record(Class<?> type, ClassModel model) {
        var sites = sites(model);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    static Map<Site, Boolean> sites(ClassModel model) {
        var sites = new HashMap<Site, Boolean>();
        for (var method : model.methods()) scan(method, sites);
        return Map.copyOf(sites);
    }

    private static void scan(MethodModel method, Map<Site, Boolean> sites) {
        var code = method.code().orElse(null);
        if (code == null) return;
        var elements = code.elementList();
        var joins = ToolNumbers.joins(elements);
        // The known top of the operand stack. Everything under it is unknown, so clearing it is
        // always safe. As in ToolNumbers, one entry stands for a long or a double too.
        var stack = new ArrayList<Object>();
        int offset = 0;
        for (int at = 0; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) stack.clear();
            if (!(element instanceof Instruction ins)) continue;
            switch (ins) {
                case BranchInstruction branch -> {
                    int end = BlockNumbers.guardEnd(elements, at, branch);
                    if (end >= 0) {
                        pop(stack, 1);
                        if (elements.get(end) instanceof LabelTarget label && joins.contains(label.label())) {
                            stack.clear();
                        }
                        for (; at < end; at++) {
                            if (elements.get(at) instanceof Instruction skipped) offset += skipped.sizeInBytes();
                        }
                        continue;
                    }
                    stack.clear();
                }
                // Their padding, and a jsr's target, are not followed.
                case TableSwitchInstruction table -> {
                    return;
                }
                case LookupSwitchInstruction lookup -> {
                    return;
                }
                case DiscontinuedInstruction old -> {
                    return;
                }
                case ConstantInstruction constant -> stack.add(constant.constantValue());
                case LoadInstruction load -> stack.add(Operand.UNKNOWN);
                case StoreInstruction store -> pop(stack, 1);
                case NewObjectInstruction made -> stack.add(Operand.UNKNOWN);
                case FieldInstruction field -> {
                    boolean isStatic = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.PUTSTATIC;
                    boolean read = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.GETFIELD;
                    pop(stack, (isStatic ? 0 : 1) + (read ? 0 : 1));
                    if (read) stack.add(Operand.UNKNOWN);
                }
                case InvokeDynamicInstruction call -> {
                    pop(stack, call.typeSymbol().parameterCount());
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(Operand.UNKNOWN);
                }
                case InvokeInstruction call -> {
                    // The receiver first, when there is one.
                    var operands = pop(stack, call.typeSymbol().parameterCount()
                            + (call.opcode() == Opcode.INVOKESTATIC ? 0 : 1));
                    Boolean literal = literal(call, operands);
                    if (literal != null) {
                        sites.put(new Site(method.methodName().stringValue(), method.methodType().stringValue(),
                                offset), literal);
                    }
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) {
                        stack.add(literal != null || builder(call, operands) ? Operand.BUILDER : Operand.UNKNOWN);
                    }
                }
                default -> {
                    if (ins.opcode() == Opcode.DUP) stack.add(stack.isEmpty() ? Operand.UNKNOWN : stack.getLast());
                    else if (ins.opcode() == Opcode.POP) pop(stack, 1);
                    else if (ins.opcode() != Opcode.NOP) stack.clear();
                }
            }
            offset += ins.sizeInBytes();
        }
    }

    /** The constant this call gives {@code setDamageOnHurt} on a followed builder, or null. */
    private static Boolean literal(InvokeInstruction call, List<Object> operands) {
        if (call.opcode() != Opcode.INVOKEVIRTUAL || !relevant(call.method())
                || operands.getFirst() != Operand.BUILDER || !(operands.get(1) instanceof Integer value)) return null;
        return switch (value) {
            case 0 -> false;
            case 1 -> true;
            default -> null;
        };
    }

    /**
     * Whether this call makes a builder, or is a reference setter that returns the followed one.
     * Only setters the bridge answers are named: after any other one the builder is unknown.
     */
    private static boolean builder(InvokeInstruction call, List<Object> operands) {
        if (call.opcode() == Opcode.INVOKESTATIC) {
            return !call.isInterface() && call.owner().asInternalName().equals(EQUIP)
                    && call.name().equalsString("builder") && call.type().equalsString(FACTORY);
        }
        return call.opcode() == Opcode.INVOKEVIRTUAL && operands.getFirst() == Operand.BUILDER
                && call.owner().asInternalName().equals(BUILDER)
                && switch (call.name().stringValue()) {
                    case "setEquipSound" -> call.type().equalsString("(Lnet/minecraft/core/Holder;" + RESULT);
                    case "setAsset" -> call.type().equalsString("(Lnet/minecraft/resources/ResourceKey;" + RESULT);
                    default -> false;
                };
    }

    /** The top {@code count} operands, lowest first, taken off the stack. */
    private static List<Object> pop(List<Object> stack, int count) {
        var operands = new ArrayList<Object>();
        for (int missing = stack.size(); missing < count; missing++) operands.add(Operand.UNKNOWN);
        var top = stack.subList(Math.max(0, stack.size() - count), stack.size());
        operands.addAll(top);
        top.clear();
        return operands;
    }

    /**
     * Whether the {@code setDamageOnHurt} the bridge is answering, with {@code args}, comes straight
     * from a recorded call that gives this constant. The two frames above the bridge's own must be
     * the shim's setter and the mod's method. Hidden frames are shown, so a method handle or a
     * reflective call between them is other code.
     */
    static boolean verified(Object[] args) {
        ModClassLoader loader = Driver.loader;
        EquipmentLiterals recorded = loader != null ? loader.integerBounds.equipmentLiterals : withoutLoader;
        return recorded != null && args != null && args.length == 1 && args[0] instanceof Boolean value
                && recorded.calledWith(value);
    }

    private boolean calledWith(Boolean value) {
        if (callers.isEmpty()) return false;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (above.size() != 2) return false;
            var shim = above.get(0);
            var caller = above.get(1);
            return shim.getClassName().equals(BUILDER.replace('/', '.')) && shim.getMethodName().equals(SETTER)
                    && shim.getDescriptor().equals(TYPE)
                    && value.equals(callers.getOrDefault(caller.getDeclaringClass(), Map.of()).get(
                            new Site(caller.getMethodName(), caller.getDescriptor(), caller.getByteCodeIndex())));
        });
    }
}
