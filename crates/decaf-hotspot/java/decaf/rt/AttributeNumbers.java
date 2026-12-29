package decaf.rt;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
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
import java.lang.classfile.instruction.LineNumber;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.StoreInstruction;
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
 * The amount given to {@code new AttributeModifier(..)}, in the exact bytes passed to defineClass
 * ({@code State::modifier_amount_known}).
 *
 * <p>The rule is {@link ToolNumbers}'s, and that class is left as it is: after a counted 0 or false
 * no number is known, unless the code shows where it came from, with no jump, switch or return
 * before the call. Farmer's Delight's {@code createAttributes(material, damage, speed)} gives
 * {@code (double) (damage + material.attackDamageBonus())}, {@code (double) speed} and {@code 1.0}.
 * So besides a constant this follows a widened float, and one sum: a constant plus the bonus of a
 * {@code ToolMaterial} read from a {@code static final} field of a mod's class that is given one
 * named constant of the game ({@link #fixedFields}). A parameter is followed one step, to the
 * recorded call that gave it, never two.
 *
 * <p>This class proves no bonus. It names the field and the constant, and the bridge accepts the
 * sum only when the object in the field is that constant and the amount that arrived is that sum,
 * bit for bit.
 *
 * <p>Known amounts do not make a known list: a branch on a counted boolean can skip an {@code add}.
 * So a {@code build()} is recorded only on a builder that stayed on the operand stack from
 * {@code ItemAttributeModifiers.builder()}, through its {@code add}s, on the same code
 * ({@link Building}, {@link #built}). {@link EquipmentLiterals} follows its builder the same way.
 */
final class AttributeNumbers {
    static final String MODIFIER = "net/minecraft/world/entity/ai/attributes/AttributeModifier";
    static final String MODIFIER_INIT = "(Lnet/minecraft/resources/Identifier;D"
            + "Lnet/minecraft/world/entity/ai/attributes/AttributeModifier$Operation;)V";
    private static final String MATERIAL = ToolNumbers.MATERIAL;
    private static final String MATERIAL_TYPE = "L" + MATERIAL + ";";
    private static final String GETTER = "$decaf$get$";
    private static final String LIST = "net/minecraft/world/item/component/ItemAttributeModifiers";
    private static final String LIST_BUILDER = LIST + "$Builder";
    private static final String PROPERTIES = "net/minecraft/world/item/Item$Properties";
    private static final String APPLY = "(L" + LIST + ";)L" + PROPERTIES + ";";
    private static final String BUILD = "()L" + LIST + ";";
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    /** What an operand is known to be. */
    sealed interface Operand permits Literal, Parameter, Static, Checked, Bonus, Sum, Wide, Building, Built, Factory, Unknown {}
    record Literal(Object value) implements Operand {}
    /** The method's own declared parameter, by position. */
    record Parameter(int index) implements Operand {}
    /** A {@code getstatic} of a field of type {@code ToolMaterial}. */
    record Static(String owner, String name) implements Operand {}
    /** The loader's checked read of the {@code ToolMaterial} constant of this name ({@link #checkedConstant}). */
    record Checked(String constant) implements Operand {}
    /** {@code material.attackDamageBonus()}. */
    record Bonus(Operand material) implements Operand {}
    /** An {@code fadd}. */
    record Sum(Operand left, Operand right) implements Operand {}
    /** An {@code f2d}. */
    record Wide(Operand number) implements Operand {}
    /** The one reference to a list builder that only the code followed here has added to. */
    record Building() implements Operand {}
    /** The result of a complete builder chain, before it can escape or be selected by a branch. */
    record Built() implements Operand {}
    /** A static call. Only a method that returns a Built directly can supply the list. */
    record Factory(String owner, String name, String type) implements Operand {}
    record Unknown() implements Operand {}
    private static final Operand UNKNOWN = new Unknown();

    /** A call instruction of one class. */
    record Site(String method, String type, int bci) {}
    /** The method it names and every argument, in order. */
    record Call(String owner, String name, String type, boolean exact, List<Operand> arguments) {}
    /** A constant plus the bonus of the material in {@code owner.field}. */
    record Added(Float constant, Static material) {}
    /** A class, and the constant each of its {@link #fixedFields} holds. */
    private record Fixed(Class<?> type, Map<String, String> constants) {}
    /** A store to a static field on the code that is followed. */
    private record Store(FieldInstruction field, Operand value) {}

    private final Map<Class<?>, Map<Site, Call>> callers = new ConcurrentHashMap<>();
    private final Set<Factory> factories = ConcurrentHashMap.newKeySet();
    private final Map<String, Fixed> fixed = new ConcurrentHashMap<>();

    static boolean target(String owner, String name, String type) {
        return owner.equals(MODIFIER) && name.equals("<init>") && type.equals(MODIFIER_INIT);
    }

    private static boolean builds(String owner, String name, String type) {
        return owner.equals(LIST_BUILDER) && name.equals("build") && type.equals(BUILD);
    }

    private static boolean applies(String owner, String name, String type) {
        return owner.equals(PROPERTIES) && name.equals("attributes") && type.equals(APPLY);
    }

    /** A modifier, building or submitting a list, or a method that could hand its numbers on. */
    static boolean relevant(MemberRefEntry ref) {
        String type = ref.type().stringValue();
        if (target(ref.owner().asInternalName(), ref.name().stringValue(), type)
                || applies(ref.owner().asInternalName(), ref.name().stringValue(), type)
                || builds(ref.owner().asInternalName(), ref.name().stringValue(), type)) return true;
        if (!type.startsWith("(") || !type.contains(MATERIAL_TYPE)) return false;
        for (var parameter : MethodTypeDesc.ofDescriptor(type).parameterList()) {
            String number = parameter.descriptorString();
            if (number.equals("F") || number.equals("D")) return true;
        }
        return false;
    }

    /** {@code original} is the class before the loader's rewrite, {@code defined} what defineClass was given. */
    void record(Class<?> type, ClassModel original, ClassModel defined) {
        var constants = fixedFields(original, defined);
        if (!constants.isEmpty()) fixed.put(defined.thisClass().asInternalName(), new Fixed(type, constants));
        var sites = sites(defined, factories);
        if (!sites.isEmpty()) callers.put(type, sites);
    }

    static Map<Site, Call> sites(ClassModel model) {
        return sites(model, new HashSet<>());
    }

    private static Map<Site, Call> sites(ClassModel model, Set<Factory> factories) {
        var sites = new HashMap<Site, Call>();
        for (var method : model.methods()) scan(method, sites, new ArrayList<>(), factories);
        return Map.copyOf(sites);
    }

    /**
     * The {@code static final ToolMaterial} fields that hold one named constant of the game, each
     * with that constant's name. {@code original} is the class before the loader's rewrite and
     * {@code defined} the bytes given to defineClass, and both must show it: a plain
     * {@code getstatic ToolMaterial.X} stored to the field there, and the loader's checked read of
     * the same {@code X} here. A field filled from anything else, such as a call that may have
     * branched on a counted boolean, another field or a supplier, is not one of them.
     */
    static Map<String, String> fixedFields(ClassModel original, ClassModel defined) {
        var checked = stored(defined);
        if (checked.isEmpty()) return Map.of();
        var plain = stored(original);
        var fixed = new HashMap<String, String>();
        checked.forEach((field, value) -> {
            if (value instanceof Checked(String constant)
                    && new Static(MATERIAL, constant).equals(plain.get(field))) fixed.put(field, constant);
        });
        return Map.copyOf(fixed);
    }

    /**
     * What each {@code static final ToolMaterial} field is given by its one store, when that is on
     * the straight-line code at the start of the initializer. Since class file version 53 no other
     * class or method can store one (JVMS 6.5 putstatic).
     */
    private static Map<String, Operand> stored(ClassModel model) {
        if (model.majorVersion() < ClassFile.JAVA_9_VERSION) return Map.of();
        String self = model.thisClass().asInternalName();
        var names = new HashSet<String>();
        for (var field : model.fields()) {
            if (field.flags().has(AccessFlag.STATIC) && field.flags().has(AccessFlag.FINAL)
                    && field.fieldType().equalsString(MATERIAL_TYPE)) names.add(field.fieldName().stringValue());
        }
        if (names.isEmpty()) return Map.of();
        var count = new HashMap<String, Integer>();
        var straight = new ArrayList<Store>();
        for (var method : model.methods()) {
            var code = method.code().orElse(null);
            if (code == null) continue;
            for (var element : code.elementList()) {
                // Whatever class it names: a subclass's name reaches the same field.
                if (element instanceof FieldInstruction store && store.opcode() == Opcode.PUTSTATIC
                        && store.type().equalsString(MATERIAL_TYPE)) {
                    count.merge(store.name().stringValue(), 1, Integer::sum);
                }
            }
            if (method.methodName().equalsString("<clinit>")) scan(method, new HashMap<>(), straight, new HashSet<>());
        }
        var stored = new HashMap<String, Operand>();
        for (var store : straight) {
            String name = store.field().name().stringValue();
            if (names.contains(name) && count.getOrDefault(name, 0) == 1
                    && store.field().owner().asInternalName().equals(self)
                    && store.field().type().equalsString(MATERIAL_TYPE)) stored.put(name, store.value());
        }
        return stored;
    }

    /**
     * The constant {@code X} when the call at {@code at} is {@code ToolMaterial.$decaf$get$X()} with
     * all of the loader's check after it, as {@link ShimFields.Access#emit} writes them:
     * {@code dup; ifnonnull L; ldc "counted static field ..#X.."; Bridge.refuse; athrow; L:}. Null for
     * any other call, one with a part missing or with another field's message included.
     */
    private static String checkedConstant(List<CodeElement> elements, int at, InvokeInstruction call) {
        if (call.opcode() != Opcode.INVOKESTATIC || call.isInterface()
                || !call.owner().asInternalName().equals(MATERIAL)
                || !call.name().stringValue().startsWith(GETTER)
                || !call.type().equalsString("()" + MATERIAL_TYPE)) return null;
        String name = call.name().stringValue().substring(GETTER.length());
        int dup = following(elements, at);
        if (dup < 0 || !(elements.get(dup) instanceof Instruction copy) || copy.opcode() != Opcode.DUP) return null;
        int jump = following(elements, dup);
        if (jump < 0 || !(elements.get(jump) instanceof BranchInstruction branch)
                || BlockNumbers.guardEnd(elements, jump, branch) < 0) return null;
        return elements.get(following(elements, jump)) instanceof ConstantInstruction message
                && ("counted static field " + MATERIAL + "#" + name + MATERIAL_TYPE).equals(message.constantValue())
                ? name : null;
    }

    /** The element after {@code at}, line numbers aside, or -1. */
    private static int following(List<CodeElement> elements, int at) {
        for (int next = at + 1; next < elements.size(); next++) {
            if (!(elements.get(next) instanceof LineNumber)) return next;
        }
        return -1;
    }

    /** {@code stores} takes every static store on the code that is followed. */
    private static void scan(MethodModel method, Map<Site, Call> sites, List<Store> stores, Set<Factory> factories) {
        var code = method.code().orElse(null);
        if (code == null) return;
        List<CodeElement> elements = code.elementList();
        var parameters = new HashMap<Integer, Integer>();
        int slot = method.flags().has(AccessFlag.STATIC) ? 0 : 1;
        var types = method.methodTypeSymbol().parameterList();
        for (int index = 0; index < types.size(); index++) {
            parameters.put(slot, index);
            String type = types.get(index).descriptorString();
            slot += type.equals("J") || type.equals("D") ? 2 : 1;
        }
        // Another path joins here, and may have stored to a parameter first (a loop).
        var joins = ToolNumbers.joins(elements);
        // As in ToolNumbers, one entry stands for a long or a double too.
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
                    Operand value = stack.isEmpty() ? UNKNOWN : stack.getLast();
                    if (!pop(stack, (isStatic ? 0 : 1) + (read ? 0 : 1))) return;
                    if (read) {
                        stack.add(isStatic && field.type().equalsString(MATERIAL_TYPE)
                                ? new Static(field.owner().asInternalName(), field.name().stringValue()) : UNKNOWN);
                    } else if (isStatic) {
                        stores.add(new Store(field, value));
                    }
                }
                case InvokeDynamicInstruction call -> {
                    if (!pop(stack, call.typeSymbol().parameterCount())) return;
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(UNKNOWN);
                }
                case InvokeInstruction call -> {
                    int count = call.typeSymbol().parameterCount();
                    boolean isStatic = call.opcode() == Opcode.INVOKESTATIC;
                    if (stack.size() < count + (isStatic ? 0 : 1)) return;
                    var arguments = List.copyOf(stack.subList(stack.size() - count, stack.size()));
                    Operand on = isStatic ? null : stack.get(stack.size() - count - 1);
                    String constant = checkedConstant(elements, at, call);
                    Operand result = constant != null ? new Checked(constant)
                            : building(call, on) ? new Building() : call.opcode() == Opcode.INVOKEVIRTUAL
                            && call.owner().asInternalName().equals(MATERIAL)
                            && call.name().equalsString("attackDamageBonus") && call.type().equalsString("()F")
                            ? new Bonus(stack.getLast()) : UNKNOWN;
                    pop(stack, count + (isStatic ? 0 : 1));
                    boolean ends = builds(call.owner().asInternalName(), call.name().stringValue(),
                            call.type().stringValue());
                    if (ends && on instanceof Building) {
                        result = new Built();
                    } else if (isStatic && call.type().stringValue().endsWith(")L" + LIST + ";")) {
                        result = new Factory(call.owner().asInternalName(), call.name().stringValue(),
                                call.type().stringValue());
                    }
                    if (relevant(call.method()) && (!ends || on instanceof Building)) {
                        sites.put(new Site(method.methodName().stringValue(), method.methodType().stringValue(), offset),
                                new Call(call.owner().asInternalName(), call.name().stringValue(),
                                        call.type().stringValue(),
                                        isStatic || call.opcode() == Opcode.INVOKESPECIAL, arguments));
                    }
                    if (!call.typeSymbol().returnType().descriptorString().equals("V")) stack.add(result);
                }
                default -> {
                    switch (ins.opcode()) {
                        case DUP -> {
                            if (stack.isEmpty()) return;
                            // Other code may add to a builder through a second reference.
                            if (stack.getLast() instanceof Building) stack.set(stack.size() - 1, UNKNOWN);
                            stack.add(stack.getLast());
                        }
                        case POP -> {
                            if (!pop(stack, 1)) return;
                        }
                        // It throws or goes on, so nothing it read can have chosen what follows.
                        case CHECKCAST -> {
                            if (!pop(stack, 1)) return;
                            stack.add(UNKNOWN);
                        }
                        case FADD -> {
                            if (stack.size() < 2) return;
                            var sum = new Sum(stack.get(stack.size() - 2), stack.getLast());
                            pop(stack, 2);
                            stack.add(sum);
                        }
                        case F2D -> {
                            if (stack.isEmpty()) return;
                            stack.add(new Wide(stack.removeLast()));
                        }
                        case ARETURN -> {
                            if (method.flags().has(AccessFlag.STATIC) && stack.size() == 1
                                    && stack.getFirst() instanceof Built && code.exceptionHandlers().isEmpty()) {
                                factories.add(new Factory(method.parent().orElseThrow().thisClass().asInternalName(),
                                        method.methodName().stringValue(), method.methodType().stringValue()));
                            }
                            return;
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

    /** Whether this call makes a list builder, or adds to the followed one, {@code on}, and returns it. */
    private static boolean building(InvokeInstruction call, Operand on) {
        String type = call.type().stringValue();
        if (call.opcode() == Opcode.INVOKESTATIC) {
            return !call.isInterface() && call.owner().asInternalName().equals(LIST)
                    && call.name().equalsString("builder") && type.equals("()L" + LIST_BUILDER + ";");
        }
        return on instanceof Building && call.opcode() == Opcode.INVOKEVIRTUAL
                && call.owner().asInternalName().equals(LIST_BUILDER) && call.name().equalsString("add")
                && type.endsWith(")L" + LIST_BUILDER + ";");
    }

    private static boolean pop(List<Operand> stack, int count) {
        if (stack.size() < count) return false;
        stack.subList(stack.size() - count, stack.size()).clear();
        return true;
    }

    /**
     * What the code shows of the amount in {@code args}, the call the bridge is answering:
     * {@code {amount}} when it is a constant of the mod's code; {@code {number, class, field, name}}
     * when it is that number plus the bonus of the material in that field, which the code gives the
     * {@code ToolMaterial} constant of that name and the caller must check; null when nothing is
     * shown. The frame above the bridge's own must be the shim's constructor and the ones above it
     * the mod's, as in {@link ToolNumbers#verified}.
     */
    static Object[] evidence(Object[] args) {
        ModClassLoader loader = Driver.loader;
        return loader == null ? null : loader.integerBounds.attributeNumbers.shown(args);
    }

    /**
     * Whether the {@code build()} the bridge is answering ends a list whose every {@code add} the
     * mod's code shows, with nothing that could have skipped one.
     */
    static boolean built() {
        ModClassLoader loader = Driver.loader;
        return loader != null && loader.integerBounds.attributeNumbers.whole();
    }

    /** Each list may be complete and yet the wrong one may have been chosen on a counted false.
     * Follow only a builder result, directly or through one straight-line static factory. */
    static boolean submitted() {
        ModClassLoader loader = Driver.loader;
        if (loader == null) return false;
        AttributeNumbers numbers = loader.integerBounds.attributeNumbers;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (above.size() != 2) return false;
            var shim = above.get(0);
            return applies(shim.getClassName().replace('.', '/'), shim.getMethodName(), shim.getDescriptor())
                    && numbers.direct(numbers.site(above.get(1)));
        });
    }

    boolean direct(Call call) {
        if (call == null || !applies(call.owner(), call.name(), call.type())) return false;
        Operand list = call.arguments().getFirst();
        return list instanceof Built || list instanceof Factory factory && factories.contains(factory);
    }

    private boolean whole() {
        if (callers.isEmpty()) return false;
        return WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (above.size() != 2) return false;
            var shim = above.get(0);
            Call call = site(above.get(1));
            return builds(shim.getClassName().replace('.', '/'), shim.getMethodName(), shim.getDescriptor())
                    && call != null && builds(call.owner(), call.name(), call.type());
        });
    }

    private Object[] shown(Object[] args) {
        if (callers.isEmpty()) return null;
        Object found = WALK.walk(frames -> {
            var above = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(3).toList();
            if (above.size() < 2) return null;
            var shim = above.get(0);
            var method = above.get(1);
            if (!shim.getClassName().equals(MODIFIER.replace('/', '.')) || !shim.getMethodName().equals("<init>")
                    || !shim.getDescriptor().equals(MODIFIER_INIT)) return null;
            Call call = site(method);
            Call outer = above.size() > 2 ? site(above.get(2)) : null;
            // A virtual call names a method an override may stand in for.
            boolean followed = outer != null && outer.exact()
                    && outer.owner().replace('/', '.').equals(method.getClassName())
                    && outer.name().equals(method.getMethodName()) && outer.type().equals(method.getDescriptor());
            return call == null ? null : amount(args, call, followed ? outer : null);
        });
        if (found instanceof Double amount) return new Object[] {amount};
        if (!(found instanceof Added added)) return null;
        Fixed owner = fixed.get(added.material().owner());
        String constant = owner == null ? null : owner.constants().get(added.material().name());
        return constant == null ? null
                : new Object[] {added.constant(), owner.type(), added.material().name(), constant};
    }

    private Call site(StackWalker.StackFrame frame) {
        return callers.getOrDefault(frame.getDeclaringClass(), Map.of()).get(
                new Site(frame.getMethodName(), frame.getDescriptor(), frame.getByteCodeIndex()));
    }

    /**
     * The amount itself when it is a constant, an {@link Added}, or null. {@code outer} is the call
     * of the method {@code call} is in, or null when it is not known.
     */
    static Object amount(Object[] args, Call call, Call outer) {
        if (!target(call.owner(), call.name(), call.type()) || args == null || args.length != 3
                || !(args[1] instanceof Double amount)) return null;
        Operand operand = given(call.arguments().get(1), outer);
        // Double.equals compares the bits.
        if (operand instanceof Literal(Double value)) return value.equals(amount) ? amount : null;
        if (!(operand instanceof Wide wide)) return null;
        Operand number = given(wide.number(), outer);
        if (number instanceof Literal(Float value)) {
            return Double.valueOf(value.doubleValue()).equals(amount) ? amount : null;
        }
        if (!(number instanceof Sum sum)) return null;
        Operand left = given(sum.left(), outer);
        Operand right = given(sum.right(), outer);
        Operand constant = left instanceof Bonus ? right : left;
        Operand bonus = left instanceof Bonus ? left : right;
        return constant instanceof Literal(Float value) && bonus instanceof Bonus read
                && given(read.material(), outer) instanceof Static material ? new Added(value, material) : null;
    }

    /** A parameter as its caller gave it. Of the caller only a constant or a static is taken. */
    private static Operand given(Operand operand, Call outer) {
        if (!(operand instanceof Parameter parameter)) return operand;
        if (outer == null) return UNKNOWN;
        Operand passed = outer.arguments().get(parameter.index());
        return passed instanceof Literal || passed instanceof Static ? passed : UNKNOWN;
    }
}
