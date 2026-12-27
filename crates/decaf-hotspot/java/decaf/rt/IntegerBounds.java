package decaf.rt;

import java.lang.classfile.ClassFile;
import java.lang.classfile.Instruction;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MethodRefEntry;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/** Literal IntegerProperty bounds in the exact bytes passed to defineClass. */
final class IntegerBounds {
    private static final String TYPE = "net/minecraft/world/level/block/state/properties/IntegerProperty";
    private static final String FACTORY = "(Ljava/lang/String;II)L" + TYPE + ";";
    private static final StackWalker WALK = StackWalker.getInstance(
            java.util.Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));
    record Literal(String name, int min, int max) {}
    private final Map<Class<?>, Map<Integer, Literal>> callers = new ConcurrentHashMap<>();
    /** Recorded here so that one pass over a class's constant pool serves all three. */
    final BlockNumbers blockNumbers = new BlockNumbers();
    final ToolNumbers toolNumbers = new ToolNumbers();

    void record(Class<?> type, byte[] bytes) {
        try {
            var model = ClassFile.of().parse(bytes);
            boolean bounds = false, numbers = false, tools = false;
            for (var entry : model.constantPool()) {
                if (!(entry instanceof MethodRefEntry ref)) continue;
                bounds |= ref.owner().asInternalName().equals(TYPE)
                        && ref.name().equalsString("create") && ref.type().equalsString(FACTORY);
                numbers |= BlockNumbers.setter(ref);
                tools |= ToolNumbers.relevant(ref);
            }
            if (bounds) {
                var sites = initializers(model);
                if (!sites.isEmpty()) callers.put(type, sites);
            }
            if (numbers) blockNumbers.record(type, model);
            if (tools) toolNumbers.record(type, model);
        } catch (RuntimeException unsupported) {
            // No evidence. The normal counted-numeric gate still applies.
        }
    }

    static Map<Integer, Literal> initializers(java.lang.classfile.ClassModel model) {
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
        }
        return Map.copyOf(sites);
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
