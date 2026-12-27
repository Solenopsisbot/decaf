package decaf.rt;

import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LineNumber;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Literal numbers given to a {@code BlockBehaviour.Properties} setter, in the exact bytes passed
 * to defineClass ({@code State::prove_block_numbers}).
 *
 * <p>A counted call answers 0 or false and nothing on that value says so, so after one the host
 * takes no setter's number as known. {@code strength(2.0F, 3.0F)} is still known when both numbers
 * are constants pushed right before the call, with no jump into the sequence, and no jump, switch
 * or return anywhere before it in its method: nothing the method read can have chosen them or the
 * call. The one jump allowed is the check {@code ModClassLoader} puts after a static read of a
 * shim ({@link #guardEnd}), which refuses or goes on. Anything else (a local, a field, a parameter,
 * a cast, arithmetic, a call's result, a conditional expression, one unknown argument of two)
 * proves nothing.
 */
final class BlockNumbers {
    static final String TYPE = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
    private static final String ONE = "(F)L" + TYPE + ";";
    private static final String TWO = "(FF)L" + TYPE + ";";
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** A call instruction of one class. */
    record Site(String method, String type, int bci) {}
    /** The setter it calls and the numbers it gives. */
    record Call(String setter, String type, List<Float> numbers) {}

    private final Map<Class<?>, Map<Site, Call>> callers = new ConcurrentHashMap<>();

    /** The setters whose numbers a block's declaration reads. */
    static boolean setter(String name, String type) {
        return switch (name) {
            case "strength" -> type.equals(ONE) || type.equals(TWO);
            case "destroyTime", "explosionResistance", "friction", "speedFactor", "jumpFactor" -> type.equals(ONE);
            default -> false;
        };
    }

    static boolean setter(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(TYPE)
                && setter(ref.name().stringValue(), ref.type().stringValue());
    }

    void record(Class<?> type, ClassModel model) {
        var sites = literals(model);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    static Map<Site, Call> literals(ClassModel model) {
        var sites = new HashMap<Site, Call>();
        for (var method : model.methods()) {
            var code = method.code().orElse(null);
            if (code == null) continue;
            Object first = null, second = null;
            int offset = 0;
            var elements = code.elementList();
            for (int at = 0; at < elements.size(); at++) {
                var element = elements.get(at);
                // javac starts a line at the call of a chain written over several lines.
                if (element instanceof LineNumber) continue;
                // A label may be a jump's or a handler's target.
                if (!(element instanceof Instruction ins)) {
                    first = second = null;
                    continue;
                }
                if (ins instanceof BranchInstruction branch) {
                    int end = guardEnd(elements, at, branch);
                    if (end < 0) break;
                    for (; at < end; at++) {
                        if (elements.get(at) instanceof Instruction skipped) offset += skipped.sizeInBytes();
                    }
                    first = second = null;
                    continue;
                }
                if (ins instanceof TableSwitchInstruction
                        || ins instanceof LookupSwitchInstruction || ins instanceof ReturnInstruction
                        || ins instanceof ThrowInstruction || ins instanceof DiscontinuedInstruction) break;
                if (ins instanceof InvokeInstruction call && ins.opcode() == Opcode.INVOKEVIRTUAL
                        && setter(call.method())) {
                    String type = call.type().stringValue();
                    List<Float> numbers = !(second instanceof Float last) ? null
                            : type.equals(ONE) ? List.of(last)
                            : first instanceof Float before ? List.of(before, last) : null;
                    if (numbers != null) {
                        sites.put(new Site(method.methodName().stringValue(), method.methodType().stringValue(), offset),
                                new Call(call.name().stringValue(), type, numbers));
                    }
                }
                first = second;
                second = ins instanceof ConstantInstruction c ? c.constantValue() : null;
                offset += ins.sizeInBytes();
            }
        }
        return Map.copyOf(sites);
    }

    /**
     * Where the loader's own {@code ifnonnull L; ldc "..."; Bridge.refuse; athrow; L:} that starts
     * at {@code at} has its label, or -1 for any other jump.
     */
    static int guardEnd(List<CodeElement> elements, int at, BranchInstruction branch) {
        if (branch.opcode() != Opcode.IFNONNULL) return -1;
        int step = 0;
        for (int next = at + 1; next < elements.size(); next++) {
            var element = elements.get(next);
            if (element instanceof LineNumber) continue;
            boolean expected = switch (step++) {
                case 0 -> element instanceof ConstantInstruction c && c.constantValue() instanceof String;
                case 1 -> element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKESTATIC
                        && call.owner().asInternalName().equals("decaf/rt/Bridge")
                        && call.name().equalsString("refuse")
                        && call.type().equalsString("(Ljava/lang/String;)Ldecaf/rt/Refused;");
                case 2 -> element instanceof ThrowInstruction;
                default -> element instanceof LabelTarget;
            };
            if (!expected) return -1;
            if (element instanceof LabelTarget label && label.label().equals(branch.target())) return next;
        }
        return -1;
    }

    /**
     * Whether the setter call the bridge is answering, with {@code args}, comes straight from a
     * recorded literal call. The two frames above the bridge's own must be the shim's setter and
     * the mod's method. Hidden frames are shown, so a method handle or a reflective call between
     * them is other code, and so is a subclass that passes its own parameter on.
     */
    static boolean verified(Object[] args, String name, String type) {
        ModClassLoader loader = Driver.loader;
        return loader != null && loader.integerBounds.blockNumbers.calledWith(args, name, type);
    }

    private boolean calledWith(Object[] args, String name, String type) {
        if (callers.isEmpty() || !setter(name, type)) return false;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (above.size() != 2) return false;
            var setter = above.get(0);
            var caller = above.get(1);
            if (!setter.getClassName().equals(TYPE.replace('/', '.')) || !setter.getMethodName().equals(name)
                    || !setter.getDescriptor().equals(type)) return false;
            var call = callers.getOrDefault(caller.getDeclaringClass(), Map.of()).get(
                    new Site(caller.getMethodName(), caller.getDescriptor(), caller.getByteCodeIndex()));
            // Float.equals compares the bits.
            return call != null && call.setter().equals(name) && call.type().equals(type)
                    && call.numbers().equals(java.util.Arrays.asList(args));
        });
    }
}
