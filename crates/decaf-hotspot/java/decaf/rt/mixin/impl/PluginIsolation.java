package decaf.rt.mixin.impl;

import java.lang.classfile.ClassFile;
import java.lang.classfile.Instruction;
import java.lang.classfile.constantpool.StringEntry;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.util.Set;

/**
 * A closed proof for an independent selector. No static or instance state, helper calls,
 * dynamic linkage, class initialization, ambient inputs, or mutable target sets. Anything
 * outside the proof can share state with other plugins, even across unrelated jars.
 */
final class PluginIsolation {
    private PluginIsolation() {}

    static boolean independent(String name, Set<String> phases) {
        try {
            var type = ClassFile.of().parse(Service.classBytes(name));
            if (!type.superclass().orElseThrow().asInternalName().equals("java/lang/Object")
                    || type.interfaces().size() != 1 || !type.interfaces().getFirst().asInternalName()
                    .equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")) return false;
            var found = new java.util.HashSet<String>();
            for (var m : type.methods()) {
                String method = m.methodName().stringValue();
                if (!phases.contains(method) && !(method.equals("<clinit>") && phases.contains("<init>"))) continue;
                if (m.code().isEmpty() || m.flags().has(java.lang.reflect.AccessFlag.SYNCHRONIZED)) return false;
                found.add(method);
                for (var e : m.code().get()) {
                    if (!(e instanceof Instruction op)) continue;
                    switch (op.opcode()) {
                        case RETURN, IRETURN, ARETURN, ACONST_NULL, ALOAD_0, ICONST_0, ICONST_1,
                                IFEQ, IFNE, GOTO -> {}
                        case ALOAD_1, ALOAD_2 -> {
                            if (!method.equals("shouldApplyMixin")) return false;
                        }
                        case LDC, LDC_W -> {
                            if (!(((ConstantInstruction.LoadConstantInstruction) op).constantEntry()
                                    instanceof StringEntry)) return false;
                        }
                        case INVOKEVIRTUAL -> {
                            // Only immutable names and literals. No locale, class lookup or user dispatch.
                            var invoke = (InvokeInstruction) op;
                            if (!method.equals("shouldApplyMixin") || !invoke.owner().asInternalName().equals("java/lang/String")
                                    || !Set.of("equals", "startsWith", "endsWith").contains(invoke.name().stringValue()))
                                return false;
                        }
                        case INVOKESPECIAL -> {
                            var invoke = (InvokeInstruction) op;
                            if (!invoke.owner().asInternalName().equals("java/lang/Object")
                                    || !invoke.name().equalsString("<init>")) return false;
                        }
                        default -> { return false; }
                    }
                }
            }
            return found.containsAll(phases);
        } catch (Exception | LinkageError ignored) {
            return false;
        }
    }
}
