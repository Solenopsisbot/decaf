package decaf.rt;

import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * The {@code Math.random()} calls whose number a method only compares, for
 * {@code StdHost.counted_call_gave_a_number} ({@code docs/hotspot/sandbox.md}).
 *
 * <p>The call is counted and answers {@code 0.0} like any other. A later rule asks whether such a
 * made-up number can be part of a number the mod computes, and nothing on a number says so. Here
 * the bytecode does: the result is multiplied by locals, stored to one {@code double} local, and
 * every load of that local in the method is an operand of a comparison. So the number leaves the
 * method only as the branch it takes, which chooses between the mod's own values.
 */
final class ComparedNumbers {
    private ComparedNumbers() {}

    private static boolean random(CodeElement element) {
        return element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKESTATIC
                && !call.isInterface() && call.name().equalsString("random") && call.type().equalsString("()D")
                && call.owner().asInternalName().equals("java/lang/Math");
    }

    /** The bytecode offsets of those calls in {@code method}. */
    static Set<Integer> sites(MethodModel method) {
        var code = method.code().orElse(null);
        if (code == null) return Set.of();
        var elements = code.elementList();
        if (elements.stream().noneMatch(ComparedNumbers::random)) return Set.of();
        var instructions = elements.stream().filter(e -> e instanceof Instruction).map(e -> (Instruction) e).toList();
        var sites = new HashSet<Integer>();
        int offset = 0;
        for (int at = 0; at < instructions.size(); at++) {
            if (random(instructions.get(at)) && compared(instructions, at + 1)) sites.add(offset);
            offset = ModClassLoader.advanceOffset(offset, instructions.get(at));
        }
        return Set.copyOf(sites);
    }

    /**
     * Whether the {@code double} on the stack before {@code at} goes to a local that is only
     * compared. Another path may join in between, which changes nothing for this value: it is on
     * top of the stack until the store.
     */
    private static boolean compared(List<Instruction> code, int at) {
        while (at + 1 < code.size() && code.get(at) instanceof LoadInstruction factor
                && factor.typeKind() == TypeKind.DOUBLE && code.get(at + 1).opcode() == Opcode.DMUL) at += 2;
        if (at >= code.size() || !(code.get(at) instanceof StoreInstruction store)
                || store.typeKind() != TypeKind.DOUBLE) return false;
        for (int read = 0; read < code.size(); read++) {
            if (!(code.get(read) instanceof LoadInstruction load) || load.typeKind() != TypeKind.DOUBLE
                    || load.slot() != store.slot()) continue;
            // The other operand is below it on the stack. Any jump to the comparison brings its own two.
            if (read + 1 >= code.size()) return false;
            var next = code.get(read + 1).opcode();
            if (next != Opcode.DCMPL && next != Opcode.DCMPG) return false;
        }
        return true;
    }
}
