package decaf.rt;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * The {@code Vec3} corners CobbleFurnies 1.2.1 turns its block shapes through, for
 * {@code bridge/vec3_values.rs}.
 *
 * <p>After a counted call has answered a number, no {@code new Vec3(x, y, z)} is known: nothing on
 * a number says where it came from. These are known all the same, because every number in them
 * comes from constants of the mod's code. Three things show it:
 *
 * <ol>
 * <li><b>The shape and the direction</b> ({@link #sites}). A block's {@code <clinit>} makes the
 * shape with {@code Block.box} of six constants, joins such boxes with {@code Shapes.or}, may keep
 * the result in a {@code static final} field of its own, and gives it to
 * {@code ShapeUtil.rotateShape} with a constant of {@code Direction}. All of it is straight-line
 * code from the start of the initializer, in the exact bytes passed to defineClass.
 * <li><b>What {@code ShapeUtil} makes of them.</b> {@code rotateShape} hands
 * {@code lambda$rotateShape$0} to {@code forAllBoxes}. That makes two {@code Vec3}s from the box's
 * sides less {@code 0.5}, and {@code rotateVec3} makes one from the fields of one of those, times
 * constants its switch on the direction picks. Nothing else goes into a {@code Vec3} there. The
 * class and its switch table are matched by the SHA-256 of their files, unwoven.
 * <li><b>That this call is that one</b> ({@link #verified}). Every frame from the {@code Vec3}
 * constructor to the block's {@code <clinit>} is checked, hidden ones included.
 * </ol>
 *
 * <p>The box itself is the host's answer: {@code forAllBoxes} runs its consumer only for a shape
 * the host knows. Everything else, a shape that is a parameter included, proves nothing.
 */
public final class ShapeTurns {
    private static final String UTIL = "com.lunazstudios.cobblefurnies.util.block.ShapeUtil";
    private static final String UTIL_SHA256 = "ad1bf6dede633bfacf764fbc2be101ce17de7995719ac9d77b1c321145997b48";
    /** javac's table for the switch in {@code rotateVec3}. */
    private static final String SWITCH = UTIL + "$1";
    private static final String SWITCH_SHA256 = "59d18ae856ed2cea240efee436550e4ecec59063d3cdfad6fbe887db143bfcee";
    private static final String SWITCH_FIELD = "$SwitchMap$net$minecraft$core$Direction";
    /** Its content, by the ordinals of 26.3: SOUTH is 1, WEST is 2, EAST is 3, the rest have no case. */
    private static final int[] SWITCH_CASES = {0, 0, 0, 1, 2, 3};

    private static final String UTIL_INTERNAL = UTIL.replace('.', '/');
    private static final String BLOCK = "net/minecraft/world/level/block/Block";
    private static final String SHAPES = "net/minecraft/world/phys/shapes/Shapes";
    private static final String SHAPE = "net/minecraft/world/phys/shapes/VoxelShape";
    private static final String DIRECTION = "net/minecraft/core/Direction";
    private static final String BOX = "(DDDDDD)L" + SHAPE + ";";
    private static final String OR = "(L" + SHAPE + ";L" + SHAPE + ";)L" + SHAPE + ";";
    private static final String OR_ALL = "(L" + SHAPE + ";[L" + SHAPE + ";)L" + SHAPE + ";";
    private static final String TURN = "(L" + SHAPE + ";L" + DIRECTION + ";)L" + SHAPE + ";";
    private static final String TURN_CORNER =
            "(Lnet/minecraft/world/phys/Vec3;L" + DIRECTION + ";)Lnet/minecraft/world/phys/Vec3;";
    private static final String TURN_BOX =
            "(L" + DIRECTION + ";Ljava/util/concurrent/atomic/AtomicReference;DDDDDD)V";
    private static final Set<String> DIRECTIONS = Set.of("DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST");
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** What an operand is known to be. A constant stands for itself. */
    private enum Operand { UNKNOWN, KNOWN_SHAPE, KNOWN_DIRECTION }

    /** An array of shapes this initializer made, while only its own stores have reached it. */
    private static final class Boxes {
        final boolean[] known;
        boolean reached;

        Boxes(int length) {
            known = new boolean[length];
        }

        boolean allKnown() {
            for (boolean one : known) if (!one) return false;
            return !reached;
        }
    }

    /** The {@code rotateShape} calls of each class's {@code <clinit>} that {@link #sites} proved. */
    private final Map<Class<?>, Set<Integer>> callers = new ConcurrentHashMap<>();

    /** Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for {@link #verified}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(UTIL) || binaryName.equals(SWITCH);
    }

    static boolean relevant(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(UTIL_INTERNAL) && ref.name().equalsString("rotateShape")
                && ref.type().equalsString(TURN);
    }

    void record(Class<?> type, ClassModel model) {
        var sites = sites(model);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    /** The offsets of those calls whose shape and direction are both known. */
    static Set<Integer> sites(ClassModel model) {
        var sites = new HashSet<Integer>();
        for (var method : model.methods()) {
            if (method.methodName().equalsString("<clinit>") && method.methodType().equalsString("()V")) {
                scan(model, method, sites);
            }
        }
        return Set.copyOf(sites);
    }

    /**
     * Straight-line code from the start, so each store read here is the one that ran. The one jump
     * allowed is the loader's own check of a static read ({@link BlockNumbers#guardEnd}). An
     * instruction this does not follow ends the walk.
     */
    private static void scan(ClassModel model, MethodModel method, Set<Integer> sites) {
        var code = method.code().orElse(null);
        if (code == null) return;
        // Since class file version 53 only the initializer can store to these (JVMS 6.5 putstatic).
        var fixed = new HashSet<String>();
        if (model.majorVersion() >= ClassFile.JAVA_9_VERSION) {
            for (var field : model.fields()) {
                if (field.flags().has(AccessFlag.STATIC) && field.flags().has(AccessFlag.FINAL)
                        && field.fieldType().equalsString("L" + SHAPE + ";")) fixed.add(field.fieldName().stringValue());
            }
        }
        var elements = code.elementList();
        var joins = ToolNumbers.joins(elements);
        var stored = new HashMap<String, Object>();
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
                case NewReferenceArrayInstruction made -> {
                    var length = pop(stack, 1);
                    if (length == null) return;
                    stack.add(made.componentType().asInternalName().equals(SHAPE)
                            && length.getFirst() instanceof Integer count && count >= 0 && count <= 256
                            ? new Boxes(count) : Operand.UNKNOWN);
                }
                case FieldInstruction field -> {
                    boolean isStatic = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.PUTSTATIC;
                    boolean read = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.GETFIELD;
                    var operands = pop(stack, (isStatic ? 0 : 1) + (read ? 0 : 1));
                    if (operands == null) return;
                    reach(operands);
                    String owner = field.owner().asInternalName();
                    String name = field.name().stringValue();
                    boolean own = isStatic && fixed.contains(name) && field.type().equalsString("L" + SHAPE + ";")
                            && owner.equals(model.thisClass().asInternalName());
                    if (!read) {
                        if (own) stored.put(name, operands.getFirst());
                    } else if (own) {
                        stack.add(stored.getOrDefault(name, Operand.UNKNOWN));
                    } else {
                        stack.add(isStatic && owner.equals(DIRECTION) && DIRECTIONS.contains(name)
                                && field.type().equalsString("L" + DIRECTION + ";")
                                ? Operand.KNOWN_DIRECTION : Operand.UNKNOWN);
                    }
                }
                case InvokeInstruction call -> {
                    boolean isStatic = call.opcode() == Opcode.INVOKESTATIC;
                    var operands = pop(stack, call.typeSymbol().parameterCount() + (isStatic ? 0 : 1));
                    if (operands == null) return;
                    boolean known = isStatic && !call.isInterface() && knownShape(call, operands);
                    if (isStatic && relevant(call.method()) && operands.get(0) == Operand.KNOWN_SHAPE
                            && operands.get(1) == Operand.KNOWN_DIRECTION) sites.add(offset);
                    reach(operands);
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) {
                        stack.add(known ? Operand.KNOWN_SHAPE : Operand.UNKNOWN);
                    }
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
                            var operands = pop(stack, 3);
                            if (operands == null) return;
                            reach(operands.subList(2, 3));
                            if (operands.get(0) instanceof Boxes boxes) {
                                if (operands.get(1) instanceof Integer index && index >= 0
                                        && index < boxes.known.length) {
                                    boxes.known[index] = operands.get(2) == Operand.KNOWN_SHAPE;
                                } else {
                                    boxes.reached = true;
                                }
                            }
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

    /** Whether this static call makes a shape of nothing but constants and known shapes. */
    private static boolean knownShape(InvokeInstruction call, List<Object> operands) {
        String owner = call.owner().asInternalName();
        String type = call.type().stringValue();
        if (owner.equals(BLOCK) && call.name().equalsString("box") && type.equals(BOX)) {
            for (var side : operands) if (!(side instanceof Double)) return false;
            return true;
        }
        if (!owner.equals(SHAPES) || !call.name().equalsString("or") || operands.get(0) != Operand.KNOWN_SHAPE) {
            return false;
        }
        return type.equals(OR) ? operands.get(1) == Operand.KNOWN_SHAPE
                : type.equals(OR_ALL) && operands.get(1) instanceof Boxes boxes && boxes.allKnown();
    }

    /** Other code has these now, and may store to an array among them. */
    private static void reach(List<Object> operands) {
        for (var operand : operands) if (operand instanceof Boxes boxes) boxes.reached = true;
    }

    /** The top {@code count} operands, lowest first, taken off the stack; null when it holds fewer. */
    private static List<Object> pop(List<Object> stack, int count) {
        if (stack.size() < count) return null;
        var top = stack.subList(stack.size() - count, stack.size());
        var operands = new ArrayList<>(top);
        top.clear();
        return operands;
    }

    /** Called by Rust. Whether the {@code Vec3(DDD)} the bridge is answering is one of these corners. */
    static boolean verified() {
        ModClassLoader loader = Driver.loader;
        return loader != null && loader.integerBounds.shapeTurns.corner(loader);
    }

    /**
     * The frames above the bridge's own, innermost first: the shim's constructor,
     * {@code rotateVec3} for a turned corner, the lambda's body, the lambda's hidden class, the
     * bridge running {@code forAllBoxes}, the shim's method, {@code rotateShape}, and a recorded
     * call of a block's {@code <clinit>}.
     */
    private boolean corner(ModClassLoader loader) {
        if (callers.isEmpty()) return false;
        var frames = WALK.walk(all -> all.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(12).toList());
        int at = 0;
        if (!is(frames, at++, "net.minecraft.world.phys.Vec3", "<init>", "(DDD)V")) return false;
        boolean turned = is(frames, at, UTIL, "rotateVec3", TURN_CORNER);
        if (turned) at++;
        if (!is(frames, at, UTIL, "lambda$rotateShape$0", TURN_BOX)) return false;
        Class<?> util = frames.get(at++).getDeclaringClass();
        if (at >= frames.size()) return false;
        var consumer = frames.get(at++);
        if (!consumer.getDeclaringClass().isHidden() || consumer.getDeclaringClass().getNestHost() != util
                || !consumer.getMethodName().equals("consume") || !consumer.getDescriptor().equals("(DDDDDD)V")) {
            return false;
        }
        int bridge = at;
        while (at < frames.size() && frames.get(at).getDeclaringClass() == Bridge.class) at++;
        if (at == bridge || !is(frames, at++, SHAPE.replace('/', '.'), "forAllBoxes",
                "(L" + SHAPES + "$DoubleLineConsumer;)V")) return false;
        if (!is(frames, at, UTIL, "rotateShape", TURN) || frames.get(at++).getDeclaringClass() != util) return false;
        if (at >= frames.size()) return false;
        var block = frames.get(at);
        if (!block.getMethodName().equals("<clinit>")
                || !callers.getOrDefault(block.getDeclaringClass(), Set.of()).contains(block.getByteCodeIndex())) {
            return false;
        }
        // Null for a class a Mixin changed.
        return util.getClassLoader() == loader && UTIL_SHA256.equals(loader.sourceDigest(UTIL))
                && (!turned || switchKnown(loader));
    }

    private static boolean is(List<StackWalker.StackFrame> frames, int at, String owner, String name, String type) {
        return at < frames.size() && frames.get(at).getClassName().equals(owner)
                && frames.get(at).getMethodName().equals(name) && frames.get(at).getDescriptor().equals(type);
    }

    /** Whether {@code rotateVec3}, which has just read the table, found javac's cases in it. */
    private static boolean switchKnown(ModClassLoader loader) {
        if (!SWITCH_SHA256.equals(loader.sourceDigest(SWITCH))) return false;
        try {
            Class<?> type = Class.forName(SWITCH, false, loader);
            if (type.getClassLoader() != loader) return false;
            var field = type.getDeclaredField(SWITCH_FIELD);
            field.setAccessible(true);
            // Longer when a class tweaker adds a constant to the enum.
            return field.get(null) instanceof int[] cases && cases.length >= SWITCH_CASES.length
                    && Arrays.equals(Arrays.copyOf(cases, SWITCH_CASES.length), SWITCH_CASES);
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            return false;
        }
    }
}
