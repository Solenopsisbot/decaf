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
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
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
 * <p>The sink and the stove turn theirs one call further away: their {@code <clinit>} gives the
 * shape to {@code new ConnectedCounterShapes(shape)}. That constructor, matched by the SHA-256 of
 * its file too, turns only its parameter and {@code Block.box} of six constants, through its own
 * {@code rotate}, by each direction of {@code Direction.Plane.HORIZONTAL.iterator()}. The bridge
 * gives that iterator over the live constants, or counts the call and refuses every use of what
 * it gave ({@code bridge/block_enums.rs}), so no other direction reaches a turn.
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

    /** What turns a counter's shape for a block's initializer. */
    private static final String COUNTER = "com.lunazstudios.cobblefurnies.util.block.ConnectedCounterShapes";
    private static final String COUNTER_SHA256 = "c35354c375ead07b10e97e402e6861a67fe1182f51d0461dc5d91a62c3c1428f";

    private static final String UTIL_INTERNAL = UTIL.replace('.', '/');
    private static final String COUNTER_INTERNAL = COUNTER.replace('.', '/');
    private static final String BLOCK = "net/minecraft/world/level/block/Block";
    private static final String SHAPES = "net/minecraft/world/phys/shapes/Shapes";
    private static final String SHAPE = "net/minecraft/world/phys/shapes/VoxelShape";
    private static final String DIRECTION = "net/minecraft/core/Direction";
    private static final String BOX = "(DDDDDD)L" + SHAPE + ";";
    private static final String OR = "(L" + SHAPE + ";L" + SHAPE + ";)L" + SHAPE + ";";
    private static final String OR_ALL = "(L" + SHAPE + ";[L" + SHAPE + ";)L" + SHAPE + ";";
    private static final String TURN = "(L" + SHAPE + ";L" + DIRECTION + ";)L" + SHAPE + ";";
    private static final String NEW_COUNTER = "(L" + SHAPE + ";)V";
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

    /** The {@code rotateShape} and {@code new ConnectedCounterShapes} calls of each class's
     * {@code <clinit>} that {@link #sites} proved. An offset holds one call, so one set serves both. */
    private final Map<Class<?>, Set<Integer>> callers = new ConcurrentHashMap<>();

    /** Whether {@link ModClassLoader} keeps the source digest of {@code binaryName} for {@link #verified}. */
    public static boolean watched(String binaryName) {
        return binaryName.equals(UTIL) || binaryName.equals(SWITCH) || binaryName.equals(COUNTER);
    }

    static boolean relevant(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(UTIL_INTERNAL) && ref.name().equalsString("rotateShape")
                && ref.type().equalsString(TURN);
    }

    static boolean makesCounter(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals(COUNTER_INTERNAL) && ref.name().equalsString("<init>")
                && ref.type().equalsString(NEW_COUNTER);
    }

    void record(Class<?> type, ClassModel model) {
        var on = trace;
        var scan = on == null ? null : on.scan(type);
        var sites = sites(model, scan);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    /** The offsets of those calls whose shape, and direction if they take one, are known. */
    static Set<Integer> sites(ClassModel model) {
        return sites(model, null);
    }

    /** {@code seen}: where to note how the walk went, or null. It has no part in the answer. */
    private static Set<Integer> sites(ClassModel model, Scan seen) {
        var sites = new HashSet<Integer>();
        if (seen != null) seen.stop = "no_initializer";
        for (var method : model.methods()) {
            if (method.methodName().equalsString("<clinit>") && method.methodType().equalsString("()V")) {
                // Stays when the walk throws.
                if (seen != null) seen.stop = "unreadable";
                scan(model, method, sites, seen);
            }
        }
        if (seen != null) seen.proved = sites.size();
        return Set.copyOf(sites);
    }

    /**
     * Straight-line code from the start, so each store read here is the one that ran. The one jump
     * allowed is the loader's own check of a static read ({@link BlockNumbers#guardEnd}). An
     * instruction this does not follow ends the walk.
     */
    private static void scan(ClassModel model, MethodModel method, Set<Integer> sites, Scan seen) {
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
            if (element instanceof LabelTarget label && joins.contains(label.label())) {
                if (seen != null) seen.join(offset);
                return;
            }
            if (!(element instanceof Instruction ins)) continue;
            // A return below ends the walk at this instruction.
            if (seen != null) seen.at(offset, ins);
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
                case NewObjectInstruction made when made.className().asInternalName().equals(COUNTER_INTERNAL) ->
                        stack.add(Operand.UNKNOWN);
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
                    if (isStatic && !call.isInterface()
                            && call.owner().asInternalName().equals("decaf/rt/Placeholders")
                            && call.name().equalsString("store")
                            && call.type().equalsString("([Ljava/lang/Object;ILjava/lang/Object;)V")) {
                        store(operands);
                        break;
                    }
                    boolean known = isStatic && !call.isInterface() && knownShape(call, operands);
                    if (isStatic && relevant(call.method()) && operands.get(0) == Operand.KNOWN_SHAPE
                            && operands.get(1) == Operand.KNOWN_DIRECTION) sites.add(offset);
                    else if (seen != null && isStatic && relevant(call.method())) seen.unproved(offset, operands);
                    if (call.opcode() == Opcode.INVOKESPECIAL && !call.isInterface() && makesCounter(call.method())) {
                        // Its first operand is the new object.
                        if (operands.get(1) == Operand.KNOWN_SHAPE) sites.add(offset);
                        else if (seen != null) seen.unproved(offset, List.of(operands.get(1), Operand.KNOWN_DIRECTION));
                    }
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
                            store(operands);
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

    /** Both AASTORE and its checked replacement store the same value on normal return.
     * The helper checks the element without retaining the array. */
    private static void store(List<Object> operands) {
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
        var on = trace;
        if (on != null) on.asked();
        ModClassLoader loader = Driver.loader;
        if (loader == null) return no("no_loader");
        boolean proved = loader.integerBounds.shapeTurns.corner(loader);
        if (proved && on != null) on.proved();
        return proved;
    }

    /**
     * The frames above the bridge's own, innermost first: the shim's constructor,
     * {@code rotateVec3} for a turned corner, the lambda's body, the lambda's hidden class, the
     * bridge running {@code forAllBoxes}, the shim's method, {@code rotateShape}, for a counter
     * {@code rotate} and the constructor of {@code ConnectedCounterShapes}, and a recorded call of
     * a block's {@code <clinit>}.
     */
    private boolean corner(ModClassLoader loader) {
        if (callers.isEmpty()) return no("no_proved_caller");
        var frames = WALK.walk(all -> all.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(14).toList());
        int at = 0;
        if (!is(frames, at++, "net.minecraft.world.phys.Vec3", "<init>", "(DDD)V")) {
            return no("constructor_frame", frames, 0);
        }
        boolean turned = is(frames, at, UTIL, "rotateVec3", TURN_CORNER);
        if (turned) at++;
        if (!is(frames, at, UTIL, "lambda$rotateShape$0", TURN_BOX)) {
            return no(turned ? "box_frame_of_a_turned_corner" : "box_frame", frames, at);
        }
        Class<?> util = frames.get(at++).getDeclaringClass();
        if (at >= frames.size()) return no("consumer_frame", frames, at);
        var consumer = frames.get(at++);
        if (!consumer.getDeclaringClass().isHidden() || consumer.getDeclaringClass().getNestHost() != util
                || !consumer.getMethodName().equals("consume") || !consumer.getDescriptor().equals("(DDDDDD)V")) {
            return no("consumer_frame", frames, at - 1);
        }
        int bridge = at;
        while (at < frames.size() && frames.get(at).getDeclaringClass() == Bridge.class) at++;
        if (at == bridge) return no("bridge_frame", frames, at);
        if (!is(frames, at++, SHAPE.replace('/', '.'), "forAllBoxes",
                "(L" + SHAPES + "$DoubleLineConsumer;)V")) return no("boxes_frame", frames, at - 1);
        if (!is(frames, at, UTIL, "rotateShape", TURN)) return no("turn_frame", frames, at);
        if (frames.get(at++).getDeclaringClass() != util) return no("turn_frame_of_another_class");
        Class<?> counter = null;
        if (is(frames, at, COUNTER, "rotate", TURN)) {
            counter = frames.get(at++).getDeclaringClass();
            if (!is(frames, at, COUNTER, "<init>", NEW_COUNTER)) return no("counter_frame", frames, at);
            if (frames.get(at++).getDeclaringClass() != counter) return no("counter_frame_of_another_class");
        }
        if (at >= frames.size()) return no("caller_frame", frames, at);
        var block = frames.get(at);
        if (!block.getMethodName().equals("<clinit>")) return no("caller_not_an_initializer", frames, at);
        if (!callers.getOrDefault(block.getDeclaringClass(), Set.of()).contains(block.getByteCodeIndex())) {
            return noSite(block);
        }
        // Null for a class a Mixin changed.
        if (util.getClassLoader() != loader) return no("turner_loader");
        if (!UTIL_SHA256.equals(loader.sourceDigest(UTIL))) return noDigest(loader, UTIL);
        if (counter != null) {
            if (counter.getClassLoader() != loader) return no("counter_loader");
            if (!COUNTER_SHA256.equals(loader.sourceDigest(COUNTER))) return noDigest(loader, COUNTER);
        }
        return !turned || switchKnown(loader);
    }

    private static boolean is(List<StackWalker.StackFrame> frames, int at, String owner, String name, String type) {
        return at < frames.size() && frames.get(at).getClassName().equals(owner)
                && frames.get(at).getMethodName().equals(name) && frames.get(at).getDescriptor().equals(type);
    }

    /** Whether {@code rotateVec3}, which has just read the table, found javac's cases in it. */
    private static boolean switchKnown(ModClassLoader loader) {
        if (!SWITCH_SHA256.equals(loader.sourceDigest(SWITCH))) return noDigest(loader, SWITCH);
        try {
            Class<?> type = Class.forName(SWITCH, false, loader);
            if (type.getClassLoader() != loader) return no("switch_loader");
            var field = type.getDeclaredField(SWITCH_FIELD);
            field.setAccessible(true);
            // Longer when a class tweaker adds a constant to the enum.
            return field.get(null) instanceof int[] cases && cases.length >= SWITCH_CASES.length
                    && Arrays.equals(Arrays.copyOf(cases, SWITCH_CASES.length), SWITCH_CASES) || no("switch_cases");
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            return no("switch_unavailable");
        }
    }

    // ---- --fabric-epoch-ladder only ----------------------------------------------------------
    //
    // Why a corner was not proved, for the report's fabric_vec3_corners (bridge/vec3_trace.rs).
    // Nothing above reads any of it. A row holds counts and the fixed words written here, never a
    // name, an offset, a digest or a number of a mod's. It takes no stack of its own: it looks at
    // the frames corner() had already read.

    /** Null unless the launch asked for the trace. */
    private static volatile Trace trace;

    /** Called by Rust before the loader opens. */
    static void traceStart() {
        trace = new Trace();
    }

    /** Called by Rust for the report, and stops. Tab-separated rows; none when never started. */
    static String[] traceRows() {
        var on = trace;
        trace = null;
        return on == null ? new String[0] : on.rows();
    }

    static boolean tracing() {
        return trace != null;
    }

    /** A class whose bytes {@link IntegerBounds#record} could not follow to the end. */
    static void traceUnreadable() {
        var on = trace;
        if (on != null) on.count("classes", "unreadable");
    }

    static boolean writeMark(MemberRefEntry ref) {
        return ref.owner().asInternalName().equals("decaf/rt/Bridge") && ref.name().equalsString("vec3Written");
    }

    /**
     * What each {@code Bridge.vec3Written()} of a class about to run stands before. The marks are
     * in the bytes given to defineClass, so a class from the rewrite cache has them too. A mark
     * found here may never run.
     */
    static void traceWrites(ClassModel model) {
        var on = trace;
        if (on == null) return;
        try {
            for (var method : model.methods()) {
                var code = method.code().orElse(null);
                if (code == null) continue;
                boolean open = false;
                for (var element : code) {
                    if (element instanceof InvokeInstruction call && writeMark(call.method())) {
                        if (open) on.count("write", "other");
                        open = true;
                    } else if (open) {
                        String kind = switch (element) {
                            case FieldInstruction field when field.opcode() == Opcode.PUTFIELD -> "field_store";
                            case InvokeInstruction call when call.name().equalsString("fromVector3d") -> "added_method_call";
                            case InvokeDynamicInstruction site -> "added_method_reference";
                            default -> null;
                        };
                        if (kind == null) continue;
                        on.count("write", kind);
                        open = false;
                    }
                }
                if (open) on.count("write", "other");
            }
        } catch (RuntimeException unsupported) {
            on.count("write", "unreadable");
        }
    }

    /** Always false: the answer of the check that calls it. */
    private static boolean no(String why) {
        var on = trace;
        if (on != null) on.reject(why, "-", "-");
        return false;
    }

    private static boolean no(String why, List<StackWalker.StackFrame> frames, int at) {
        var on = trace;
        if (on != null) on.reject(why, found(frames, at), "-");
        return false;
    }

    private static boolean noDigest(ModClassLoader loader, String name) {
        var on = trace;
        if (on != null) {
            on.reject(name.equals(UTIL) ? "turner_digest" : name.equals(COUNTER) ? "counter_digest" : "switch_digest", "-",
                    loader.sourceDigest(name) != null ? "another_file"
                            : loader.wovenDigest(name) != null ? "changed_by_a_mixin" : "not_recorded");
        }
        return false;
    }

    private static boolean noSite(StackWalker.StackFrame block) {
        var on = trace;
        if (on != null) on.reject("caller_site", "-", on.site(block.getDeclaringClass(), block.getByteCodeIndex()));
        return false;
    }

    /** What kind of class stands where another was expected. */
    private static String found(List<StackWalker.StackFrame> frames, int at) {
        if (at >= frames.size()) return "nothing";
        Class<?> type = frames.get(at).getDeclaringClass();
        String name = type.getName();
        if (type.isHidden()) return "hidden_class";
        if (name.equals(UTIL)) return "turner";
        if (type == Bridge.class) return "bridge";
        if (name.startsWith("decaf.")) return "decaf";
        if (name.startsWith("net.minecraft.")) return "game";
        ClassLoader from = type.getClassLoader();
        if (from == null || from == ClassLoader.getPlatformClassLoader()) return "jdk";
        return from instanceof ModClassLoader ? "mod" : "other";
    }

    /** How {@link #scan} went for one class. */
    private static final class Scan {
        volatile String stop = "unreadable";
        private volatile int end;
        volatile int proved;
        private final Map<Integer, String> unproved = new ConcurrentHashMap<>();

        void at(int offset, Instruction ins) {
            end = offset;
            stop = ins.opcode() == Opcode.RETURN ? "end"
                    : "stopped_at_" + ins.opcode().kind().name().toLowerCase(Locale.ROOT);
        }

        void join(int offset) {
            end = offset;
            stop = "stopped_at_a_join";
        }

        void unproved(int offset, List<Object> operands) {
            boolean shape = operands.get(0) == Operand.KNOWN_SHAPE;
            unproved.put(offset, shape ? "direction_unknown"
                    : operands.get(1) == Operand.KNOWN_DIRECTION ? "shape_unknown" : "shape_and_direction_unknown");
        }

        /** Why the call at {@code offset} is not among the proved ones. */
        String why(int offset) {
            String operand = unproved.get(offset);
            // A walk that stopped never came to the calls after it.
            return operand != null ? operand : offset >= end ? "scan_" + stop : "no_turn_at_this_offset";
        }
    }

    private static final class Trace {
        /** Refused calls kept in order. The counts go on. */
        private static final int ROWS = 64;
        private final Map<Class<?>, Scan> scans = new HashMap<>();
        private final Map<String, Long> counts = new TreeMap<>();
        private final List<String> refused = new ArrayList<>();
        private long asked;

        synchronized Scan scan(Class<?> type) {
            var scan = new Scan();
            scans.put(type, scan);
            return scan;
        }

        synchronized String site(Class<?> type, int offset) {
            var scan = scans.get(type);
            return scan == null ? "caller_not_scanned" : scan.why(offset);
        }

        synchronized void count(String group, String what) {
            counts.merge(group + "\t" + what, 1L, Long::sum);
        }

        synchronized void asked() {
            asked++;
        }

        synchronized void proved() {
            count("proof", "proved");
        }

        synchronized void reject(String why, String found, String detail) {
            count("refused", why);
            // The number of the call, from 0, which Rust counts too.
            if (refused.size() < ROWS) {
                refused.add("row\t" + (asked - 1) + "\t" + why + "\t" + found + "\t" + detail);
            }
        }

        synchronized String[] rows() {
            var rows = new ArrayList<String>();
            rows.add("count\tproof\tasked\t" + asked);
            var all = new TreeMap<>(counts);
            for (var scan : scans.values()) {
                all.merge("caller\t" + scan.stop, 1L, Long::sum);
                if (scan.proved > 0) all.merge("site\tproved", (long) scan.proved, Long::sum);
                for (var why : scan.unproved.values()) all.merge("site\t" + why, 1L, Long::sum);
            }
            all.forEach((what, count) -> rows.add("count\t" + what + "\t" + count));
            rows.addAll(refused);
            return rows.toArray(String[]::new);
        }
    }
}
