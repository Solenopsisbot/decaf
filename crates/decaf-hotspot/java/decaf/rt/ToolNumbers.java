package decaf.rt;

import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.ExceptionCatch;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.constant.MethodTypeDesc;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Literal numbers given to {@code new ToolMaterial(..)}, to an {@code Item.Properties} tool setter,
 * {@code stacksTo} or {@code durability} and to the calls that make a food, a consumable or its status effect
 * ({@code State::tool_numbers_known}), in the exact bytes passed to defineClass.
 *
 * <p>The rule is {@link BlockNumbers}'s: after a counted 0 or false no number is known, unless the
 * code shows that it is a constant and that no jump, switch or return came before the call. Tool
 * code adds one step to it. A mod's helper or item constructor takes the numbers as parameters and
 * hands them on ({@code material(tag, 2281, 4.0F, 15, tag)}), so here a number may also be a
 * parameter that its method never stored to, when that method's own caller is a recorded call of
 * it that pushes a constant there. One such step is followed, never two. A boolean is a constant
 * 0 or 1 in the same way.
 */
final class ToolNumbers {
    static final String MATERIAL = "net/minecraft/world/item/ToolMaterial";
    static final String PROPERTIES = "net/minecraft/world/item/Item$Properties";
    private static final String MATERIAL_INIT =
            "(Lnet/minecraft/tags/TagKey;IFFILnet/minecraft/tags/TagKey;)V";
    private static final String SETTER = "(L" + MATERIAL + ";FF)L" + PROPERTIES + ";";
    private static final String FOOD = "net/minecraft/world/food/FoodProperties$Builder";
    private static final String CONSUMABLE = "net/minecraft/world/item/component/Consumable$Builder";
    private static final String EFFECT = "net/minecraft/world/effect/MobEffectInstance";
    private static final String APPLY =
            "net/minecraft/world/item/consume_effects/ApplyStatusEffectsConsumeEffect";
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** What an operand is known to be. */
    sealed interface Operand permits Literal, Parameter, Unknown {}
    record Literal(Object value) implements Operand {}
    /** The method's own declared parameter, by position. */
    record Parameter(int index) implements Operand {}
    record Unknown() implements Operand {}
    private static final Operand UNKNOWN = new Unknown();

    /** A call instruction of one class. */
    record Site(String method, String type, int bci) {}
    /** The method it names and every argument, in order. */
    record Call(String owner, String name, String type, boolean exact, List<Operand> arguments) {}

    private final Map<Class<?>, Map<Site, Call>> callers = new ConcurrentHashMap<>();

    static boolean target(String owner, String name, String type) {
        return switch (owner) {
            case MATERIAL -> name.equals("<init>") && type.equals(MATERIAL_INIT);
            case PROPERTIES -> switch (name) {
                case "pickaxe", "axe", "hoe", "shovel", "sword" -> type.equals(SETTER);
                case "stacksTo", "durability" -> type.equals("(I)L" + PROPERTIES + ";");
                default -> false;
            };
            case FOOD -> name.equals("nutrition") && type.equals("(I)L" + FOOD + ";")
                    || name.equals("saturationModifier") && type.equals("(F)L" + FOOD + ";");
            case CONSUMABLE -> name.equals("consumeSeconds") && type.equals("(F)L" + CONSUMABLE + ";");
            case EFFECT -> name.equals("<init>") && (type.equals("(Lnet/minecraft/core/Holder;II)V")
                    || type.equals("(Lnet/minecraft/core/Holder;IIZZ)V"));
            case APPLY -> name.equals("<init>") && type.equals("(L" + EFFECT + ";F)V");
            default -> false;
        };
    }

    /** A target, or a method that could hand its numbers on to one. */
    static boolean relevant(MemberRefEntry ref) {
        String owner = ref.owner().asInternalName();
        String type = ref.type().stringValue();
        if (target(owner, ref.name().stringValue(), type)) return true;
        if (!type.startsWith("(") || !type.contains("L" + MATERIAL + ";")) return false;
        for (var parameter : MethodTypeDesc.ofDescriptor(type).parameterList()) {
            if (number(parameter.descriptorString())) return true;
        }
        return false;
    }

    private static boolean number(String type) {
        return type.equals("I") || type.equals("F") || type.equals("Z");
    }

    void record(Class<?> type, ClassModel model) {
        var sites = sites(model);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    static Map<Site, Call> sites(ClassModel model) {
        var sites = new HashMap<Site, Call>();
        for (var method : model.methods()) scan(method, sites);
        return Map.copyOf(sites);
    }

    /** Every label a jump, a switch or a handler reaches, the loader's own checks aside. */
    static Set<Label> joins(List<CodeElement> elements) {
        var joins = new HashSet<Label>();
        for (int at = 0; at < elements.size(); at++) {
            switch (elements.get(at)) {
                case ExceptionCatch caught -> joins.add(caught.handler());
                case BranchInstruction branch -> {
                    if (BlockNumbers.guardEnd(elements, at, branch) < 0) joins.add(branch.target());
                }
                case TableSwitchInstruction table -> {
                    joins.add(table.defaultTarget());
                    table.cases().forEach(c -> joins.add(c.target()));
                }
                case LookupSwitchInstruction lookup -> {
                    joins.add(lookup.defaultTarget());
                    lookup.cases().forEach(c -> joins.add(c.target()));
                }
                default -> {}
            }
        }
        return joins;
    }

    private static void scan(MethodModel method, Map<Site, Call> sites) {
        var code = method.code().orElse(null);
        if (code == null) return;
        var elements = code.elementList();
        var parameters = new HashMap<Integer, Integer>();
        int slot = method.flags().has(AccessFlag.STATIC) ? 0 : 1;
        var types = method.methodTypeSymbol().parameterList();
        for (int index = 0; index < types.size(); index++) {
            parameters.put(slot, index);
            slot += wide(types.get(index).descriptorString()) ? 2 : 1;
        }
        // Another path joins here, and may have stored to a parameter first (a loop).
        var joins = joins(elements);
        var stack = new ArrayList<Operand>();
        int offset = 0;
        for (int at = 0; at < elements.size(); at++) {
            var element = elements.get(at);
            if (element instanceof LabelTarget label && joins.contains(label.label())) return;
            if (!(element instanceof Instruction ins)) continue;
            switch (ins) {
                case BranchInstruction branch -> {
                    // The loader's check of a static read, which refuses or goes on.
                    int end = BlockNumbers.guardEnd(elements, at, branch);
                    if (end < 0 || !pop(stack, 1)) return;
                    if (elements.get(end) instanceof LabelTarget label && joins.contains(label.label())) return;
                    for (; at < end; at++) {
                        if (elements.get(at) instanceof Instruction skipped) offset += skipped.sizeInBytes();
                    }
                    continue;
                }
                case ConstantInstruction constant -> stack.add(new Literal(constant.constantValue()));
                case LoadInstruction load -> {
                    Integer index = parameters.get(load.slot());
                    stack.add(index == null ? UNKNOWN : new Parameter(index));
                }
                case StoreInstruction store -> {
                    if (!pop(stack, 1)) return;
                    parameters.remove(store.slot());
                    parameters.remove(store.slot() + 1);
                }
                case NewObjectInstruction made -> stack.add(UNKNOWN);
                case FieldInstruction field -> {
                    boolean isStatic = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.PUTSTATIC;
                    boolean read = field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.GETFIELD;
                    if (!pop(stack, (isStatic ? 0 : 1) + (read ? 0 : 1))) return;
                    if (read) stack.add(UNKNOWN);
                }
                case InvokeDynamicInstruction call -> {
                    if (!pop(stack, call.typeSymbol().parameterCount())) return;
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(UNKNOWN);
                }
                case InvokeInstruction call -> {
                    int count = call.typeSymbol().parameterCount();
                    if (stack.size() < count) return;
                    var arguments = List.copyOf(stack.subList(stack.size() - count, stack.size()));
                    if (!pop(stack, count + (call.opcode() == Opcode.INVOKESTATIC ? 0 : 1))) return;
                    if (relevant(call.method())) {
                        sites.put(new Site(method.methodName().stringValue(), method.methodType().stringValue(), offset),
                                new Call(call.owner().asInternalName(), call.name().stringValue(),
                                        call.type().stringValue(),
                                        call.opcode() == Opcode.INVOKESTATIC || call.opcode() == Opcode.INVOKESPECIAL,
                                        arguments));
                    }
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(UNKNOWN);
                }
                default -> {
                    // One entry stands for a long or a double too, so of the stack
                    // instructions only these two are followed.
                    if (ins.opcode() == Opcode.DUP && !stack.isEmpty()) stack.add(stack.getLast());
                    else if (ins.opcode() == Opcode.POP) {
                        if (!pop(stack, 1)) return;
                    } else if (ins.opcode() != Opcode.NOP) return;
                }
            }
            offset += ins.sizeInBytes();
        }
    }

    private static boolean wide(String type) {
        return type.equals("J") || type.equals("D");
    }

    private static boolean pop(List<Operand> stack, int count) {
        if (stack.size() < count) return false;
        stack.subList(stack.size() - count, stack.size()).clear();
        return true;
    }

    /**
     * Whether every number of the call the bridge is answering, with {@code args}, is a constant of
     * the mod's code. The frame above the bridge's own must be the shim's method and the ones above
     * it the mod's. Hidden frames are shown, so a reflective call between them is other code.
     */
    static boolean verified(Object[] args, String owner, String name, String type) {
        ModClassLoader loader = Driver.loader;
        return loader != null && target(owner, name, type)
                && loader.integerBounds.toolNumbers.calledWith(args, owner, name, type);
    }

    private boolean calledWith(Object[] args, String owner, String name, String type) {
        if (callers.isEmpty()) return false;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(3).toList();
            if (above.size() < 2) return false;
            var shim = above.get(0);
            if (!shim.getClassName().equals(owner.replace('/', '.')) || !shim.getMethodName().equals(name)
                    || !shim.getDescriptor().equals(type)) return false;
            Call call = site(above.get(1));
            if (call == null || !call.owner().equals(owner) || !call.name().equals(name)
                    || !call.type().equals(type)) return false;
            return literal(args, call, above.get(1), above.size() > 2 ? site(above.get(2)) : null);
        });
    }

    private Call site(StackWalker.StackFrame frame) {
        return callers.getOrDefault(frame.getDeclaringClass(), Map.of()).get(
                new Site(frame.getMethodName(), frame.getDescriptor(), frame.getByteCodeIndex()));
    }

    private static boolean literal(Object[] args, Call call, StackWalker.StackFrame method, Call outer) {
        // A virtual call names a method an override may stand in for.
        boolean followed = outer != null && outer.exact()
                && outer.owner().replace('/', '.').equals(method.getClassName())
                && outer.name().equals(method.getMethodName()) && outer.type().equals(method.getDescriptor());
        return literal(args, call, followed ? outer : null);
    }

    /** {@code outer} is the call of the method {@code call} is in, or null when it is not known. */
    static boolean literal(Object[] args, Call call, Call outer) {
        var types = MethodTypeDesc.ofDescriptor(call.type()).parameterList();
        if (args == null || args.length != types.size()) return false;
        for (int index = 0; index < args.length; index++) {
            if (!number(types.get(index).descriptorString())) continue;
            Operand operand = call.arguments().get(index);
            if (operand instanceof Parameter parameter && outer != null) {
                operand = outer.arguments().get(parameter.index());
            }
            // The code pushes a boolean as an int. Float.equals compares the bits.
            Object given = args[index] instanceof Boolean flag ? Integer.valueOf(flag ? 1 : 0) : args[index];
            if (!(operand instanceof Literal known) || !known.value().equals(given)) return false;
        }
        return true;
    }
}
