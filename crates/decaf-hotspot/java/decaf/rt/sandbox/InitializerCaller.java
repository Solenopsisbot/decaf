package decaf.rt.sandbox;

import static java.lang.classfile.Opcode.*;
import static java.lang.constant.ConstantDescs.CD_String;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction.LoadConstantInstruction;
import java.lang.classfile.instruction.IncrementInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.function.Predicate;

/**
 * Fold one closed computation on a stack trace. No array, element or stack depth crosses
 * the boundary. The proof is local to the woven class and the guard is in the rewritten
 * method itself, including on a cache hit. No class-name registry or resource lookup.
 */
public final class InitializerCaller {
    private static final String STRING = "()Ljava/lang/String;";

    private InitializerCaller() {}

    public static boolean matches(ClassModel owner, MethodModel method, Predicate<CodeElement> changed) {
        if (method.flags().flagsMask() != (ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC)
                || !method.methodType().equalsString(STRING)
                || !(method.code().orElse(null) instanceof CodeAttribute code)
                || code.codeLength() != 65 || !code.exceptionHandlers().isEmpty()) return false;

        var ins = new ArrayList<Instruction>();
        for (var e : code) {
            if (e instanceof Instruction i) {
                if (changed.test(i)) return false;
                ins.add(i);
            }
        }
        String self = owner.thisClass().asInternalName();
        // Exact short encodings give fixed BCIs for the loop head, continue and exit.
        return ins.size() == 34
                && call(ins.get(0), INVOKESTATIC, "java/lang/Thread", "currentThread", "()Ljava/lang/Thread;")
                && call(ins.get(1), INVOKEVIRTUAL, "java/lang/Thread", "getStackTrace", "()[Ljava/lang/StackTraceElement;")
                && ins.get(2).opcode() == ASTORE_0 && literal(ins.get(3), "??")
                && ins.get(4).opcode() == ASTORE_1 && ins.get(5).opcode() == ICONST_1
                && ins.get(6).opcode() == ISTORE_2 && ins.get(7).opcode() == ILOAD_2
                && ins.get(8).opcode() == ALOAD_0 && ins.get(9).opcode() == ARRAYLENGTH
                && branch(code, ins.get(10), IF_ICMPGE, 63)
                && ins.get(11).opcode() == ALOAD_0 && ins.get(12).opcode() == ILOAD_2
                && ins.get(13).opcode() == AALOAD && ins.get(14).opcode() == ASTORE_3
                && ins.get(15).opcode() == ALOAD_3 && className(ins.get(16))
                && literal(ins.get(17), owner.thisClass().asSymbol())
                && call(ins.get(18), INVOKEVIRTUAL, "java/lang/Class", "getName", STRING)
                && call(ins.get(19), INVOKEVIRTUAL, "java/lang/String", "equals", "(Ljava/lang/Object;)Z")
                && branch(code, ins.get(20), IFNE, 57)
                && ins.get(21).opcode() == ALOAD_3 && className(ins.get(22))
                && literal(ins.get(23), "java.lang.Thread")
                && call(ins.get(24), INVOKEVIRTUAL, "java/lang/String", "indexOf", "(Ljava/lang/String;)I")
                && branch(code, ins.get(25), IFEQ, 57)
                && ins.get(26).opcode() == ALOAD_3 && className(ins.get(27))
                && ins.get(28).opcode() == ASTORE_1 && branch(code, ins.get(29), GOTO, 63)
                && ins.get(30) instanceof IncrementInstruction inc && inc.opcode() == IINC
                && inc.slot() == 2 && inc.constant() == 1
                && branch(code, ins.get(31), GOTO, 12)
                && ins.get(32).opcode() == ALOAD_1 && ins.get(33).opcode() == ARETURN
                && appended(owner, self, method.methodName().stringValue(), changed);
    }

    // No string identity escapes. Require the constructor's only static call to return
    // directly into the final JDK StringBuilder's append(String) overload.
    private static boolean appended(ClassModel owner, String self, String name, Predicate<CodeElement> changed) {
        for (var ctor : owner.methods()) {
            if (!ctor.methodName().equalsString("<init>") || !ctor.methodType().equalsString("()V")
                    || ctor.code().isEmpty()) continue;
            boolean found = false, pending = false;
            for (var e : ctor.code().get()) {
                if (!(e instanceof Instruction i)) continue;
                if (pending) {
                    if (!call(i, INVOKEVIRTUAL, "java/lang/StringBuilder", "append",
                            "(Ljava/lang/String;)Ljava/lang/StringBuilder;") || changed.test(i)) return false;
                    pending = false;
                }
                if (i.opcode() == INVOKESTATIC) {
                    if (found || !call(i, INVOKESTATIC, self, name, STRING) || changed.test(i)) return false;
                    found = pending = true;
                }
            }
            return found && !pending;
        }
        return false;
    }

    private static boolean branch(CodeAttribute code, Instruction ins, Opcode op, int target) {
        return ins instanceof BranchInstruction b && b.opcode() == op && code.labelToBci(b.target()) == target;
    }

    private static boolean literal(Instruction ins, Object value) {
        return ins instanceof LoadConstantInstruction c && c.opcode() == LDC && value.equals(c.constantValue());
    }

    private static boolean className(Instruction ins) {
        return call(ins, INVOKEVIRTUAL, "java/lang/StackTraceElement", "getClassName", STRING);
    }

    private static boolean call(Instruction ins, Opcode op, String owner, String name, String type) {
        return ins instanceof InvokeInstruction i && i.opcode() == op && !i.isInterface()
                && i.owner().asInternalName().equals(owner) && i.name().equalsString(name) && i.type().equalsString(type);
    }

    /** After the normal currentThread model. On a miss leave the original receiver untouched. */
    public static void guard(CodeBuilder code) {
        var fallback = code.newLabel();
        code.dup().invokestatic(ClassDesc.of("decaf.rt.sandbox.ModThreads"), "initializerCaller",
                MethodTypeDesc.of(CD_String, ClassDesc.of("java.lang.Thread")))
                .dup().ifnull(fallback).swap().pop().areturn().labelBinding(fallback).pop();
    }
}
