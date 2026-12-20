package decaf.rt.island;

import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.PseudoInstruction;
import java.lang.classfile.TypeKind;
import java.lang.classfile.constantpool.MethodHandleEntry;
import java.lang.classfile.constantpool.StringEntry;
import java.lang.classfile.instruction.ArrayLoadInstruction;
import java.lang.classfile.instruction.ArrayStoreInstruction;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.ConvertInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.IncrementInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewPrimitiveArrayInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.classfile.instruction.OperatorInstruction;
import java.lang.classfile.instruction.StackInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * A whole-pack proof that a {@code static final} array field is never written after its owner's
 * static initializer returns (I2, the read-only arm of {@link EntryReach}'s mod-static rule).
 *
 * <p>Why it matters: the island defines its own copy of every mod class it reaches, so a mod
 * static holds two arrays at run time, the island's and the launch's. They hold the same elements
 * exactly when both initializers compute the same thing (the island walks its initializer in the
 * entry's reach, so it makes no forbidden access) and nobody writes either array afterwards. This
 * class decides the second half, conservatively, over every class of every mod jar plus the
 * island's woven copy of each reached mod class.
 *
 * <p>A field (matched by name and descriptor, whatever owner a reference names, so a Mixin's
 * {@code @Shadow} copy of the field counts as the field) is <b>read-only</b> when:
 * <ul>
 *   <li>every {@code putstatic} to it is in the {@code <clinit>} of the class that names it, and
 *       stores an array that initializer created ({@code newarray} or {@code anewarray}) and
 *       whose every copy on the stack, followed in straight-line code, is only filled (element
 *       stores, the {@code {a, b, c}} initializer's {@code dup} chains) and stored to that
 *       class's array statics: no local, argument or other alias of the new array exists;</li>
 *   <li>every {@code getstatic} of it is followed the same way, every copy being used only by an
 *       element load, {@code arraylength}, or {@code clone()} on the array type (a copy), or, in
 *       the {@code <clinit>} of the class that names it, by an element store. Anything else (a
 *       local variable, a method argument, a return, a branch while a copy is live, an
 *       instruction the simulation does not model) lets the reference escape, and the field is
 *       not read-only;</li>
 *   <li>no class names the field as a string constant (reflection by name) or through a field
 *       method handle constant.</li>
 * </ul>
 * Only the array is proven; its elements are only safe when they are themselves immutable
 * (primitives or Strings), which {@link EntryReach} checks from the descriptor.
 */
final class ReadOnlyStatics {
    /** {@code name:desc} to the first reason the field may change after initialization. */
    private final Map<String, String> escapes = new HashMap<>();
    /** {@code name:desc} with at least one creation the rules accept. */
    private final Set<String> created = new HashSet<>();
    /**
     * Every string constant shaped like a Java identifier, to the first class naming it: a field
     * named by one may be reached reflectively. Kept as strings, not models, so the whole pack
     * fits in memory.
     */
    private final Map<String, String> strings = new HashMap<>();

    /** Adds one class (a pack class, or the island's woven copy of a reached mod class). */
    void scan(ClassModel model) {
        analyze(model);
    }

    /** The {@code name:desc} keys anyone may ask about, or null for all. */
    private Set<String> interest;
    private Set<String> interestNames;

    /**
     * Limits the pass to these {@code name:desc} keys (the array statics the reached mod classes
     * declare): a class whose constant pool names none of them is skipped after one look, which
     * is what keeps the pass over the whole pack affordable. {@link #why} answers only these.
     */
    void interest(Set<String> keys) {
        interest = keys;
        interestNames = new HashSet<>();
        for (String k : keys) interestNames.add(k.substring(0, k.indexOf(':')));
    }

    /** Why {@code name desc} may change after its owner's initializer, or null when it is read-only. */
    String why(String name, String desc) {
        String key = name + ":" + desc;
        if (interest != null && !interest.contains(key)) return "array static " + name + " was not among those the pack pass looked for";
        String e = escapes.get(key);
        if (e != null) return e;
        if (strings.containsKey(name)) return strings.get(name) + " names " + name + " as a string (reflection)";
        if (!created.contains(key)) return "array static " + name + " has no initializer the read-only rule accepts";
        return null;
    }

    private void escape(String key, String why) {
        escapes.putIfAbsent(key, why);
    }

    private void analyze(ClassModel model) {
        String self = model.thisClass().asInternalName();
        boolean relevant = interest == null;
        for (var entry : model.constantPool()) {
            if (entry instanceof StringEntry s) {
                String v = s.stringValue();
                if (interestNames != null ? interestNames.contains(v)
                        : !v.isEmpty() && v.length() <= 128 && Character.isJavaIdentifierStart(v.charAt(0))
                                && v.chars().allMatch(Character::isJavaIdentifierPart)) {
                    strings.putIfAbsent(v.intern(), self);
                }
            } else if (entry instanceof MethodHandleEntry h && h.kind() <= 4) {
                // REF_getField(1), REF_getStatic(2), REF_putField(3), REF_putStatic(4).
                var ref = h.reference();
                escape(ref.name().stringValue() + ":" + ref.type().stringValue(), self + " takes a field handle to " + ref.name().stringValue());
            } else if (!relevant && entry instanceof java.lang.classfile.constantpool.FieldRefEntry f
                    && interest.contains(f.name().stringValue() + ":" + f.type().stringValue())) {
                relevant = true;
            }
        }
        if (!relevant) return;
        for (MethodModel method : model.methods()) {
            if (method.code().isEmpty()) continue;
            boolean clinit = method.methodName().equalsString("<clinit>");
            CodeModel code = method.code().get();
            List<CodeElement> elements = code.elementList();
            Set<Label> targets = targets(code);
            String where = self + "." + method.methodName().stringValue();
            // In an initializer, the stores the creation rule accepts: instruction index to field key.
            Map<Integer, String> accepted = new HashMap<>();
            if (clinit) {
                for (int i = 0; i < elements.size(); i++) {
                    CodeElement e = elements.get(i);
                    if (!(e instanceof NewPrimitiveArrayInstruction) && !(e instanceof NewReferenceArrayInstruction)) continue;
                    Track t = track(elements, i, targets, true, self);
                    if (t.escape == null) {
                        accepted.putAll(t.storedTo);
                    } else {
                        for (String key : t.storedTo.values()) escape(key, where + " lets the array it stores into " + key + " escape: " + t.escape);
                    }
                }
            }
            for (int i = 0; i < elements.size(); i++) {
                if (!(elements.get(i) instanceof FieldInstruction f)) continue;
                String desc = f.type().stringValue();
                if (!desc.startsWith("[")) continue;
                String key = f.name().stringValue() + ":" + desc;
                boolean own = clinit && f.owner().asInternalName().equals(self);
                switch (f.opcode()) {
                    case PUTSTATIC -> {
                        if (own && key.equals(accepted.get(i))) {
                            created.add(key);
                        } else {
                            escape(key, where + " stores into " + f.name().stringValue()
                                    + (own ? " an array it may alias" : " outside its owner's initializer"));
                        }
                    }
                    case GETSTATIC -> {
                        Track t = track(elements, i, targets, own, self);
                        if (t.escape != null) escape(key, where + " lets " + f.name().stringValue() + " escape: " + t.escape);
                    }
                    default -> { }
                }
            }
        }
    }

    /** What following one array reference found: why it escapes (or null), and which own statics it was stored to. */
    private static final class Track {
        String escape;
        final Map<Integer, String> storedTo = new HashMap<>();
    }

    private static Set<Label> targets(CodeModel code) {
        Set<Label> out = new HashSet<>();
        for (var e : code) {
            if (e instanceof BranchInstruction b) out.add(b.target());
            else if (e instanceof TableSwitchInstruction t) {
                out.add(t.defaultTarget());
                t.cases().forEach(c -> out.add(c.target()));
            } else if (e instanceof LookupSwitchInstruction l) {
                out.add(l.defaultTarget());
                l.cases().forEach(c -> out.add(c.target()));
            }
        }
        code.exceptionHandlers().forEach(h -> out.add(h.handler()));
        return out;
    }

    /**
     * Follows the array reference the instruction at {@code i} pushes ({@code getstatic},
     * {@code newarray} or {@code anewarray}), with every copy {@code dup} makes of it, through
     * straight-line code until no copy is left on the stack. Each slot is simulated: a copy may be
     * the array operand of an element load, {@code arraylength}, the receiver of the array's
     * {@code clone()}, the array operand of an element store when {@code ownInitializer}, or, in
     * the initializer, the value of a {@code putstatic} to an array static of {@code self} (noted
     * in {@link Track#storedTo}). Any other use of a copy (a local, an argument, an element, a
     * return, a field, a branch while a copy is live, an instruction this does not model) is an
     * escape.
     */
    private static Track track(List<CodeElement> elements, int i, Set<Label> targets, boolean ownInitializer, String self) {
        Track out = new Track();
        // The simulated stack above the starting point, one entry per slot, top last: true is a copy.
        ArrayList<Boolean> stack = new ArrayList<>();
        stack.add(true);
        for (int j = i + 1; j < elements.size(); j++) {
            if (!stack.contains(true)) return out;
            CodeElement e = elements.get(j);
            if (e instanceof Label l) {
                if (targets.contains(l)) {
                    out.escape = "a jump target while it is on the stack";
                    return out;
                }
                continue;
            }
            if (e instanceof PseudoInstruction || !(e instanceof Instruction ins)) continue;
            if (e instanceof ArrayLoadInstruction a) {
                boolean index = pop(stack, 1), array = pop(stack, 1);
                if (index) return escaped(out, "used as an index");
                push(stack, slots(a.typeKind()));
                continue;
            }
            if (e instanceof ArrayStoreInstruction a) {
                boolean value = pop(stack, slots(a.typeKind())), index = pop(stack, 1), array = pop(stack, 1);
                if (value) return escaped(out, "stored as an element");
                if (index) return escaped(out, "used as an index");
                if (array && !ownInitializer) return escaped(out, "an element store outside its owner's initializer");
                continue;
            }
            if (ins.opcode() == Opcode.ARRAYLENGTH) {
                pop(stack, 1);
                push(stack, 1);
                continue;
            }
            if (e instanceof InvokeInstruction call) {
                MethodTypeDesc t = MethodTypeDesc.ofDescriptor(call.type().stringValue());
                boolean args = false;
                List<ClassDesc> params = t.parameterList();
                for (int p = params.size() - 1; p >= 0; p--) args |= pop(stack, slots(TypeKind.from(params.get(p))));
                boolean receiver = call.opcode() != Opcode.INVOKESTATIC && pop(stack, 1);
                if (args) return escaped(out, "passed to " + call.owner().asInternalName() + "." + call.name().stringValue());
                if (receiver && !(call.opcode() == Opcode.INVOKEVIRTUAL && call.owner().asInternalName().startsWith("[")
                        && call.name().equalsString("clone") && params.isEmpty())) {
                    return escaped(out, "the receiver of " + call.owner().asInternalName() + "." + call.name().stringValue());
                }
                push(stack, slots(TypeKind.from(t.returnType()))); // clone()'s copy is a new array
                continue;
            }
            if (e instanceof FieldInstruction f && f.opcode() == Opcode.PUTSTATIC) {
                boolean value = pop(stack, slots(TypeKind.from(f.typeSymbol())));
                if (!value) continue;
                if (ownInitializer && f.owner().asInternalName().equals(self) && f.type().stringValue().startsWith("[")) {
                    out.storedTo.put(j, f.name().stringValue() + ":" + f.type().stringValue());
                    continue;
                }
                return escaped(out, "stored to " + f.owner().asInternalName() + "." + f.name().stringValue());
            }
            if (e instanceof StackInstruction st) {
                if (!permute(stack, st.opcode())) return escaped(out, "used by " + st.opcode());
                continue;
            }
            int[] effect = effect(e);
            if (effect == null) return escaped(out, "used by " + ins.opcode() + " (not modelled)");
            if (pop(stack, effect[0])) return escaped(out, "used by " + ins.opcode());
            push(stack, effect[1]);
        }
        return stack.contains(true) ? escaped(out, "the method ends while it is on the stack") : out;
    }

    private static Track escaped(Track t, String why) {
        t.escape = why;
        return t;
    }

    /** Pops {@code n} slots (fewer if the simulated stack is shorter: those are older values); whether any was a copy. */
    private static boolean pop(ArrayList<Boolean> stack, int n) {
        boolean any = false;
        for (int k = 0; k < n && !stack.isEmpty(); k++) any |= stack.remove(stack.size() - 1);
        return any;
    }

    private static void push(ArrayList<Boolean> stack, int n) {
        for (int k = 0; k < n; k++) stack.add(false);
    }

    /**
     * The JVM's stack shuffles over slots. Returns false when one reaches below the simulated
     * window while a copy is on the stack (the shuffle's effect on it would be unknown).
     */
    private static boolean permute(ArrayList<Boolean> stack, Opcode op) {
        int need = switch (op) {
            case POP, DUP -> 1;
            case POP2, DUP_X1, DUP2, SWAP -> 2;
            case DUP_X2, DUP2_X1 -> 3;
            case DUP2_X2 -> 4;
            default -> -1;
        };
        if (need < 0) return false;
        if (stack.size() < need) {
            // Slots below the window are never copies; pad with them.
            while (stack.size() < need) stack.add(0, false);
        }
        int n = stack.size();
        List<Boolean> top = new ArrayList<>(stack.subList(n - need, n));
        for (int k = 0; k < need; k++) stack.remove(stack.size() - 1);
        // top is ordered bottom..top: v[need-1] is the top slot.
        List<Boolean> v = top;
        List<Boolean> r = switch (op) {
            case POP -> List.of();
            case POP2 -> List.of();
            case DUP -> List.of(v.get(0), v.get(0));
            case DUP_X1 -> List.of(v.get(1), v.get(0), v.get(1));
            case DUP_X2 -> List.of(v.get(2), v.get(0), v.get(1), v.get(2));
            case DUP2 -> List.of(v.get(0), v.get(1), v.get(0), v.get(1));
            case DUP2_X1 -> List.of(v.get(1), v.get(2), v.get(0), v.get(1), v.get(2));
            case DUP2_X2 -> List.of(v.get(2), v.get(3), v.get(0), v.get(1), v.get(2), v.get(3));
            case SWAP -> List.of(v.get(1), v.get(0));
            default -> null;
        };
        stack.addAll(r);
        return true;
    }

    private static int slots(TypeKind k) {
        return k == TypeKind.VOID ? 0 : k.slotSize();
    }

    /** {pops, pushes} in slots for the other instructions straight-line code may hold, or null. */
    private static int[] effect(CodeElement e) {
        if (e instanceof LoadInstruction l) return new int[] {0, slots(l.typeKind())};
        if (e instanceof StoreInstruction s) return new int[] {slots(s.typeKind()), 0};
        if (e instanceof ConstantInstruction c) return new int[] {0, slots(c.typeKind())};
        if (e instanceof IncrementInstruction) return new int[] {0, 0};
        if (e instanceof NewObjectInstruction) return new int[] {0, 1};
        if (e instanceof NewPrimitiveArrayInstruction || e instanceof NewReferenceArrayInstruction) return new int[] {1, 1};
        if (e instanceof TypeCheckInstruction) return new int[] {1, 1};
        if (e instanceof ConvertInstruction c) return new int[] {slots(c.fromType()), slots(c.toType())};
        if (e instanceof FieldInstruction f) {
            int size = slots(TypeKind.from(f.typeSymbol()));
            return switch (f.opcode()) {
                case GETSTATIC -> new int[] {0, size};
                case GETFIELD -> new int[] {1, size};
                case PUTFIELD -> new int[] {1 + size, 0};
                default -> null;
            };
        }
        if (e instanceof OperatorInstruction o) {
            int s = slots(o.typeKind());
            return switch (o.opcode()) {
                case INEG, LNEG, FNEG, DNEG -> new int[] {s, s};
                case ISHL, ISHR, IUSHR -> new int[] {2, 1};
                case LSHL, LSHR, LUSHR -> new int[] {3, 2};
                case LCMP -> new int[] {4, 1};
                case FCMPL, FCMPG -> new int[] {2, 1};
                case DCMPL, DCMPG -> new int[] {4, 1};
                default -> new int[] {2 * s, s}; // binary arithmetic and logic
            };
        }
        return null;
    }
}
