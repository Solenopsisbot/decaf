package decaf.rt;

import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NopInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.MethodTypeDesc;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.function.Predicate;

/**
 * The static reads of a map whose value is the receiver of one {@code Map.put} and nothing else, for
 * {@link ModClassLoader}'s rewrite of {@code PoiTypes.TYPE_BY_STATE}
 * ({@link decaf.rt.placeholder.PoiMapWrites}).
 *
 * <p>The proof is on the method's own instructions, from the {@code getstatic} to the {@code pop} of
 * the put's result. It counts the stack slots above the read value and holds when:
 *
 * <ul>
 * <li>no jump, switch or handler enters between the two, and no instruction there leaves but by
 *     throwing. So each run of the read goes on to that one put, or throws;
 * <li>every instruction before the put is of a listed kind and takes only slots above the value. So
 *     none duplicates, stores, casts, compares, returns or passes it;
 * <li>the put is {@code invokeinterface java/util/Map.put} with exactly its two arguments above the
 *     value, which is therefore its receiver;
 * <li>the next instruction pops the result.
 * </ul>
 *
 * <p>An exception on the way, from the put included, clears the operand stack (JVMS 2.10). No local
 * holds the value, so a handler cannot see it, wherever that handler is.
 */
final class PutReceivers {
    static final String PUT = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";

    private PutReceivers() {}

    /**
     * The offsets of those reads in {@code method}.
     *
     * @param read whether a {@code getstatic} is one to look at
     * @param plain whether the loader leaves this put as it is
     */
    static Set<Integer> reads(MethodModel method, Predicate<FieldInstruction> read, Predicate<InvokeInstruction> plain) {
        var code = method.code().orElse(null);
        if (code == null) return Set.of();
        var elements = code.elementList();
        Set<Label> joins = null;
        var found = new HashSet<Integer>();
        int offset = 0;
        for (int at = 0; at < elements.size(); at++) {
            // `joins` does not know where a jsr goes.
            if (elements.get(at) instanceof DiscontinuedInstruction) return Set.of();
            if (!(elements.get(at) instanceof Instruction ins)) continue;
            if (ins instanceof FieldInstruction field && field.opcode() == Opcode.GETSTATIC && read.test(field)) {
                if (joins == null) {
                    joins = ToolNumbers.joins(elements);
                    if (!shown(elements, joins)) return Set.of();
                }
                if (onlyReceives(elements, at + 1, joins, plain)) found.add(offset);
            }
            offset = ModClassLoader.advanceOffset(offset, ins);
        }
        return found;
    }

    /**
     * Whether every join is among the elements. The class file API leaves a jump's target out when
     * a class that needs stack maps has none there. The JVM refuses such a class, but only later.
     */
    private static boolean shown(List<CodeElement> elements, Set<Label> joins) {
        var targets = new HashSet<Label>();
        for (var element : elements) {
            if (element instanceof LabelTarget label) targets.add(label.label());
        }
        return targets.containsAll(joins);
    }

    private static boolean onlyReceives(List<CodeElement> elements, int at, Set<Label> joins,
            Predicate<InvokeInstruction> plain) {
        int above = 0;
        for (; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) return false;
            if (!(element instanceof Instruction ins)) continue;
            if (above == 2 && ins instanceof InvokeInstruction call && put(call)) {
                return plain.test(call) && dropped(elements, at + 1, joins);
            }
            int taken, left;
            switch (ins) {
                case ConstantInstruction constant -> {
                    taken = 0;
                    left = constant.typeKind().slotSize();
                }
                case LoadInstruction load -> {
                    taken = 0;
                    left = load.typeKind().slotSize();
                }
                case NewObjectInstruction made -> {
                    taken = 0;
                    left = 1;
                }
                case NopInstruction nothing -> taken = left = 0;
                case TypeCheckInstruction check -> taken = left = 1;
                case FieldInstruction field -> {
                    // A store may be to the very field that was read.
                    if (field.opcode() != Opcode.GETSTATIC && field.opcode() != Opcode.GETFIELD) return false;
                    taken = field.opcode() == Opcode.GETFIELD ? 1 : 0;
                    left = TypeKind.from(field.typeSymbol()).slotSize();
                }
                case InvokeInstruction call -> {
                    taken = slots(call.typeSymbol()) + (call.opcode() == Opcode.INVOKESTATIC ? 0 : 1);
                    left = TypeKind.from(call.typeSymbol().returnType()).slotSize();
                }
                case InvokeDynamicInstruction call -> {
                    taken = slots(call.typeSymbol());
                    left = TypeKind.from(call.typeSymbol().returnType()).slotSize();
                }
                default -> {
                    // `new T(..)` duplicates its own object.
                    if (ins.opcode() != Opcode.DUP) return false;
                    taken = 1;
                    left = 2;
                }
            }
            if (taken > above) return false;
            above += left - taken;
        }
        return false;
    }

    private static int slots(MethodTypeDesc type) {
        int slots = 0;
        for (var parameter : type.parameterList()) slots += TypeKind.from(parameter).slotSize();
        return slots;
    }

    private static boolean put(InvokeInstruction call) {
        return call.opcode() == Opcode.INVOKEINTERFACE && call.owner().asInternalName().equals("java/util/Map")
                && call.name().equalsString("put") && call.type().equalsString(PUT);
    }

    private static boolean dropped(List<CodeElement> elements, int at, Set<Label> joins) {
        for (; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) return false;
            if (element instanceof Instruction ins) return ins.opcode() == Opcode.POP;
        }
        return false;
    }
}
