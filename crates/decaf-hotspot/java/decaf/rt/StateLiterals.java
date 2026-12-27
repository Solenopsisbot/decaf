package decaf.rt;

import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * The literal {@code int} a mod's code boxes right before it calls
 * {@code BlockItemStateProperties.with(Property, Comparable)}, in the exact bytes passed to
 * defineClass (Rust {@code bridge/block_item_state.rs}).
 *
 * <p>The rule is {@link BlockNumbers}'s: a counted call may have answered a made-up 0 that nothing
 * marks, so a number is known only when the code shows that it is a constant, and that no jump,
 * switch, return or throw came before the call in its method. The three instructions are
 * {@code iconst; Integer.valueOf(I); with}, with nothing between them.
 */
final class StateLiterals {
    private static final String OWNER = "net/minecraft/world/item/component/BlockItemStateProperties";
    private static final String TYPE =
            "(Lnet/minecraft/world/level/block/state/properties/Property;Ljava/lang/Comparable;)L" + OWNER + ";";
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** A call instruction of one class. */
    record Site(String method, String type, int bci) {}

    private final Map<Class<?>, Map<Site, Integer>> callers = new ConcurrentHashMap<>();

    static boolean relevant(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(OWNER) && ref.name().equalsString("with")
                && ref.type().equalsString(TYPE);
    }

    void record(Class<?> type, ClassModel model) {
        var sites = sites(model);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    static Map<Site, Integer> sites(ClassModel model) {
        var sites = new HashMap<Site, Integer>();
        for (var method : model.methods()) scan(method, sites);
        return Map.copyOf(sites);
    }

    private static void scan(MethodModel method, Map<Site, Integer> sites) {
        var code = method.code().orElse(null);
        if (code == null) return;
        var elements = code.elementList();
        // Another path joins at these labels.
        var joins = ToolNumbers.joins(elements);
        Integer pushed = null, boxed = null;
        int offset = 0;
        for (int at = 0; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) return;
            if (!(element instanceof Instruction ins)) continue;
            if (ins instanceof BranchInstruction branch) {
                // The loader's check of a static read, which refuses or goes on.
                int end = BlockNumbers.guardEnd(elements, at, branch);
                if (end < 0) return;
                if (elements.get(end) instanceof LabelTarget label && joins.contains(label.label())) return;
                for (; at < end; at++) {
                    if (elements.get(at) instanceof Instruction skipped) offset += skipped.sizeInBytes();
                }
                pushed = boxed = null;
                continue;
            }
            if (ins instanceof TableSwitchInstruction || ins instanceof LookupSwitchInstruction
                    || ins instanceof ReturnInstruction || ins instanceof ThrowInstruction
                    || ins instanceof DiscontinuedInstruction) return;
            if (boxed != null && ins.opcode() == Opcode.INVOKEVIRTUAL
                    && ins instanceof InvokeInstruction call && relevant(call.method())) {
                sites.put(new Site(method.methodName().stringValue(), method.methodType().stringValue(), offset),
                        boxed);
            }
            boxed = boxes(ins) ? pushed : null;
            pushed = ins instanceof ConstantInstruction constant
                    && constant.constantValue() instanceof Integer number ? number : null;
            offset += ins.sizeInBytes();
        }
    }

    private static boolean boxes(Instruction ins) {
        return ins.opcode() == Opcode.INVOKESTATIC && ins instanceof InvokeInstruction call
                && call.owner().asInternalName().equals("java/lang/Integer")
                && call.name().equalsString("valueOf") && call.type().equalsString("(I)Ljava/lang/Integer;");
    }

    /** Whether {@code args} are the operands of a call whose code pushes {@code literal}, and it is 0. */
    static boolean zero(Object[] args, Integer literal) {
        return args != null && args.length == 2 && args[1] instanceof Integer number && number == 0
                && number.equals(literal);
    }

    /**
     * Whether the {@code with} the bridge is answering, with {@code args}, is given a literal 0. The
     * frame above the bridge's own must be the shim's method and the one above it the mod's. Hidden
     * frames are shown, so a method handle or a reflective call between them is other code.
     */
    static boolean verified(Object[] args) {
        ModClassLoader loader = Driver.loader;
        return loader != null && loader.integerBounds.stateLiterals.calledWithZero(args);
    }

    private boolean calledWithZero(Object[] args) {
        if (callers.isEmpty()) return false;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (above.size() < 2) return false;
            var shim = above.get(0);
            var caller = above.get(1);
            return shim.getClassName().equals(OWNER.replace('/', '.')) && shim.getMethodName().equals("with")
                    && shim.getDescriptor().equals(TYPE)
                    && zero(args, callers.getOrDefault(caller.getDeclaringClass(), Map.of()).get(
                            new Site(caller.getMethodName(), caller.getDescriptor(), caller.getByteCodeIndex())));
        });
    }
}
