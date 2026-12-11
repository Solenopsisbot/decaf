package decaf.rt.sandbox;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.ConstantInstruction.LoadConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.NewMultiArrayInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Predicate;

/**
 * Realpack-r22 ("Class tweakers" in docs/hotspot/fabric.md): the sites in a mod class that the
 * JVM would fail on Decaf's shim surface but that run on Fabric because some selected mod's
 * class tweaker ({@link Tweaks}) changes the game class. Each is counted or refused instead of
 * throwing an error nothing records:
 *
 * <ul>
 * <li>a call or field access to a game member whose vanilla access the mod's class may not use,
 *     which an {@code accessible} or {@code extendable} row widens: counted (a constructor is
 *     refused, as Decaf refuses any counted construction);
 * <li>a write to a final game field that a {@code mutable} row makes writable: counted;
 * <li>a reference to a non-public game class an {@code accessible}/{@code extendable} class row
 *     opens ({@code new}, a cast, a class constant, an array of it): refused;
 * <li>a call that resolves only through an interface an {@code inject-interface} row adds to a
 *     game class: counted; a call, cast or {@code instanceof} through such an interface guards
 *     the receiver ({@link Tweaks#guarded}, {@link Tweaks#injected});
 * <li>an {@code extend-enum} constant, and {@code values()}/{@code valueOf} of the enum it
 *     extends: counted (the surface's answer would miss the constant);
 * <li>a mod class Java cannot define because it extends a final game class or overrides a final
 *     game method that an {@code extendable} row opens: refused ({@link #refusedDefinition}).
 * </ul>
 *
 * A site the tweakers do not change is left alone: real Fabric fails it the same way.
 */
public final class TweakSites {
    private static final ClassFile CLASS_FILE = ClassFile.of();
    private static final ClassDesc TWEAKS = ClassDesc.of("decaf.rt.sandbox.Tweaks");
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");
    private static final DirectMethodHandleDesc COUNTED = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, TWEAKS, "counted",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_String, CD_String, CD_String));
    private static final DirectMethodHandleDesc GUARDED = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, TWEAKS, "guarded",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_String, CD_String));

    /** What a planned site becomes. */
    public enum Kind { COUNT, REFUSE, GUARD_CALL, GUARD_CAST }

    /** A planned site: {@code key} names it in the count or the refusal. */
    public record Plan(Kind kind, String key) {}

    /** A class's shape, as far as access and resolution need it. */
    record Node(String name, int flags, String parent, List<String> interfaces,
            Map<String, Integer> methods, Map<String, Integer> fields) {}

    private final ClassInputs inputs;
    private final Predicate<String> shim;
    private final ConcurrentHashMap<String, Optional<Node>> nodes = new ConcurrentHashMap<>();

    /** @param shim whether an internal name is a game class of the shim surface */
    public TweakSites(ClassInputs inputs, Predicate<String> shim) {
        this.inputs = inputs;
        this.shim = shim;
    }

    public void clearTransientCaches() {
        nodes.clear();
        missing.clear();
    }

    private Node node(String name) {
        if (name == null || name.startsWith("[") || Policy.jdk(name)) return null;
        inputs.depend(name);
        return nodes.computeIfAbsent(name, n -> {
            byte[] bytes = inputs.bytes(n);
            if (bytes == null) return Optional.empty();
            ClassModel cm = CLASS_FILE.parse(bytes);
            var methods = new HashMap<String, Integer>();
            for (var m : cm.methods()) methods.put(m.methodName().stringValue() + m.methodType().stringValue(), m.flags().flagsMask());
            var fields = new HashMap<String, Integer>();
            for (var f : cm.fields()) fields.put(f.fieldName().stringValue() + ":" + f.fieldType().stringValue(), f.flags().flagsMask());
            return Optional.of(new Node(n, cm.flags().flagsMask(), cm.superclass().map(c -> c.asInternalName()).orElse(null),
                    cm.interfaces().stream().map(i -> i.asInternalName()).toList(), Map.copyOf(methods), Map.copyOf(fields)));
        }).orElse(null);
    }

    // ---- Access (JVMS 5.4.4) from a mod class to a game class. Different loaders: different
    // runtime packages, never nestmates, so only public, or protected from a subclass, pass. ----

    private boolean isShim(String name) {
        return name != null && !name.startsWith("[") && !Policy.jdk(name) && shim.test(name);
    }

    private static int widenClass(int flags, int access) {
        if ((access & (Tweaks.ACCESSIBLE | Tweaks.EXTENDABLE)) != 0) flags = flags | ACC_PUBLIC;
        if ((access & Tweaks.EXTENDABLE) != 0) flags &= ~ACC_FINAL;
        return flags;
    }

    private static int widenMethod(int flags, int access) {
        if ((access & Tweaks.ACCESSIBLE) != 0) flags = (flags & ~(ACC_PRIVATE | ACC_PROTECTED)) | ACC_PUBLIC;
        if ((access & Tweaks.EXTENDABLE) != 0) {
            if ((flags & ACC_PUBLIC) == 0) flags = (flags & ~ACC_PRIVATE) | ACC_PROTECTED;
            flags &= ~ACC_FINAL;
        }
        return flags;
    }

    private static int widenField(int flags, int access) {
        if ((access & Tweaks.ACCESSIBLE) != 0) flags = (flags & ~(ACC_PRIVATE | ACC_PROTECTED)) | ACC_PUBLIC;
        if ((access & Tweaks.MUTABLE) != 0) flags &= ~ACC_FINAL;
        return flags;
    }

    /**
     * @param receiver the instruction's class for an instance member reached through an object
     *     ({@code getfield}, {@code putfield}, {@code invokevirtual}), else null: a protected
     *     instance member of another runtime package also needs the receiver to be the caller's
     *     class or a subclass of it (JVMS 4.10.1.8), or the verifier rejects the mod class.
     */
    private boolean memberAccessible(String caller, String declaring, int flags, String receiver) {
        if ((flags & ACC_PUBLIC) != 0) return true;
        if ((flags & ACC_PROTECTED) != 0) {
            return subclass(caller, declaring)
                    && (receiver == null || (flags & ACC_STATIC) != 0 || subclass(receiver, caller));
        }
        return false;
    }

    private boolean subclass(String caller, String target) {
        Set<String> seen = new HashSet<>();
        for (String c = caller; c != null && seen.add(c); ) {
            if (c.equals(target)) return true;
            Node n = node(c);
            if (n == null) return false;
            c = n.parent;
        }
        return false;
    }

    /**
     * A non-public game class the caller references: null when the class is public, not a game
     * class, or no tweaker opens it (Fabric fails the same); else the refusal key.
     */
    private String closedClass(String name) {
        if (!isShim(name)) return null;
        Node n = node(name);
        if (n == null || (n.flags & ACC_PUBLIC) != 0) return null;
        int access = Tweaks.table.classAccess(name);
        return (widenClass(n.flags, access) & ACC_PUBLIC) != 0 ? "class tweaker accessible class " + name : null;
    }

    // ---- Resolution (JVMS 5.4.3.2-3), over mod and game classes; JDK classes end the walk. ----

    record Declared(Node node, int flags) {}

    private Declared method(String owner, String key) {
        Node n = node(owner);
        if (n == null) return null;
        if ((n.flags & ACC_INTERFACE) == 0) {
            for (Node c = n; c != null; c = node(c.parent)) {
                Integer f = c.methods.get(key);
                if (f != null) return new Declared(c, f);
            }
            for (Node c = n; c != null; c = node(c.parent)) {
                Declared d = interfaceMethod(c.interfaces, key, new HashSet<>());
                if (d != null) return d;
            }
            return null;
        }
        Integer f = n.methods.get(key);
        return f != null ? new Declared(n, f) : interfaceMethod(n.interfaces, key, new HashSet<>());
    }

    private Declared interfaceMethod(List<String> interfaces, String key, Set<String> seen) {
        for (String i : interfaces) {
            if (!seen.add(i)) continue;
            Node n = node(i);
            if (n == null) continue;
            Integer f = n.methods.get(key);
            if (f != null && (f & (ACC_PRIVATE | ACC_STATIC)) == 0) return new Declared(n, f);
            Declared d = interfaceMethod(n.interfaces, key, seen);
            if (d != null) return d;
        }
        return null;
    }

    private Declared field(String owner, String key, Set<String> seen) {
        if (owner == null || !seen.add(owner)) return null;
        Node n = node(owner);
        if (n == null) return null;
        Integer f = n.fields.get(key);
        if (f != null) return new Declared(n, f);
        for (String i : n.interfaces) {
            Declared d = field(i, key, seen);
            if (d != null) return d;
        }
        return field(n.parent, key, seen);
    }

    /** Every class and interface of {@code owner}'s hierarchy, {@code owner} first. */
    private List<Node> hierarchy(String owner) {
        var out = new ArrayList<Node>();
        var pending = new ArrayList<String>();
        var seen = new HashSet<String>();
        pending.add(owner);
        while (!pending.isEmpty()) {
            Node n = node(pending.removeFirst());
            if (n == null || !seen.add(n.name)) continue;
            out.add(n);
            if (n.parent != null) pending.add(n.parent);
            pending.addAll(n.interfaces);
        }
        return out;
    }

    /**
     * An interface a tweaker injects into a game class of {@code owner}'s hierarchy that declares
     * {@code key}, or null: on Fabric the call resolves there.
     */
    private String injectedDeclaring(String owner, String key) {
        var injected = Tweaks.table.injected();
        if (injected.isEmpty()) return null;
        for (Node c : hierarchy(owner)) {
            Set<String> into = isShim(c.name) ? injected.get(c.name) : null;
            if (into == null) continue;
            for (String iface : into) {
                if (method(iface, key) != null) return iface;
            }
        }
        return null;
    }

    private final ConcurrentHashMap<String, Boolean> missing = new ConcurrentHashMap<>();

    /**
     * Whether a tweaker injects {@code iface} into some game class whose shim does not implement
     * it. The surface builder applies Fabric API's own tweakers (docs/hotspot/shims.md), so most
     * injections are already there; a call or cast through those runs as on Fabric.
     */
    private boolean missingInjection(String iface) {
        if (!Tweaks.table.injectedInterfaces().contains(iface)) return false;
        Boolean known = missing.get(iface);
        if (known != null) return known;
        boolean answer = false;
        for (var e : Tweaks.table.injected().entrySet()) {
            if (!e.getValue().contains(iface) || !isShim(e.getKey()) || node(e.getKey()) == null) continue;
            if (hierarchy(e.getKey()).stream().noneMatch(n -> n.name.equals(iface))) {
                answer = true;
                break;
            }
        }
        missing.put(iface, answer);
        return answer;
    }

    // ---- Planning. ----

    /**
     * Cheap filter for {@code ModClassLoader.rewrittenMethods}: whether {@link #plan} could
     * answer non-null. Every call on a non-JDK owner may resolve through an injected interface,
     * so with any injection every such call goes on to {@link #plan}.
     */
    public boolean mayPlan(CodeElement element) {
        Tweaks.Table t = Tweaks.table;
        if (t.isEmpty()) return false;
        return switch (element) {
            case InvokeInstruction i -> !Policy.jdk(i.owner().asInternalName()) && !i.owner().asInternalName().startsWith("[");
            case FieldInstruction f -> t.memberNames().contains(f.name().stringValue())
                    || t.enums().containsKey(f.owner().asInternalName());
            case TypeCheckInstruction c -> t.injectedInterfaces().contains(c.type().asInternalName())
                    || t.classes().containsKey(c.type().asInternalName());
            case NewObjectInstruction n -> t.classes().containsKey(n.className().asInternalName());
            case NewReferenceArrayInstruction a -> t.classes().containsKey(a.componentType().asInternalName());
            case NewMultiArrayInstruction a -> !t.classes().isEmpty();
            case LoadConstantInstruction c -> c.constantValue() instanceof ClassDesc || c.constantValue() instanceof DirectMethodHandleDesc;
            case InvokeDynamicInstruction d -> true;
            default -> false;
        };
    }

    /** The plan for {@code element} in class {@code caller} (internal name), or null. */
    public Plan plan(String caller, CodeElement element) {
        if (!mayPlan(element)) return null;
        return switch (element) {
            case InvokeInstruction i -> call(caller, i.owner().asInternalName(), i.name().stringValue(),
                    i.type().stringValue(), i.opcode() == Opcode.INVOKEINTERFACE, i.opcode() == Opcode.INVOKESTATIC,
                    i.opcode() == Opcode.INVOKEVIRTUAL ? i.owner().asInternalName() : null);
            case FieldInstruction f -> field(caller, f);
            case TypeCheckInstruction c -> missingInjection(c.type().asInternalName())
                    ? new Plan(Kind.GUARD_CAST, c.type().asInternalName()) : refuse(closedClass(c.type().asInternalName()));
            case NewObjectInstruction n -> refuse(closedClass(n.className().asInternalName()));
            case NewReferenceArrayInstruction a -> refuse(closedClass(a.componentType().asInternalName()));
            case NewMultiArrayInstruction a -> refuse(closedClass(element(a.arrayType().asSymbol())));
            case LoadConstantInstruction c -> constant(caller, c.constantValue());
            case InvokeDynamicInstruction d -> {
                for (ConstantDesc arg : d.bootstrapArgs()) {
                    Plan p = constant(caller, arg);
                    if (p != null) yield new Plan(Kind.REFUSE, p.key);
                }
                yield null;
            }
            default -> null;
        };
    }

    private static Plan refuse(String key) { return key == null ? null : new Plan(Kind.REFUSE, key); }

    private static String element(ClassDesc array) {
        ClassDesc c = array;
        while (c.isArray()) c = c.componentType();
        return c.isClassOrInterface() ? c.descriptorString().substring(1, c.descriptorString().length() - 1) : null;
    }

    private Plan constant(String caller, ConstantDesc value) {
        if (value instanceof ClassDesc c) return refuse(closedClass(element(c)));
        if (value instanceof DirectMethodHandleDesc h) {
            String owner = h.owner().descriptorString();
            owner = owner.substring(1, owner.length() - 1);
            Plan p = switch (h.kind()) {
                // For a field handle, lookupDescriptor() is the field's type descriptor.
                case GETTER, SETTER, STATIC_GETTER, STATIC_SETTER -> fieldPlan(caller, owner, h.methodName(),
                        h.lookupDescriptor(),
                        h.kind() == DirectMethodHandleDesc.Kind.SETTER || h.kind() == DirectMethodHandleDesc.Kind.STATIC_SETTER,
                        h.kind() == DirectMethodHandleDesc.Kind.STATIC_GETTER || h.kind() == DirectMethodHandleDesc.Kind.STATIC_SETTER,
                        null);
                default -> call(caller, owner, h.methodName(), h.lookupDescriptor(), h.isOwnerInterface(),
                        h.kind() == DirectMethodHandleDesc.Kind.STATIC || h.kind() == DirectMethodHandleDesc.Kind.INTERFACE_STATIC,
                        null);
            };
            // A handle cannot be counted in place: the constant itself is refused.
            return p == null || p.kind == Kind.GUARD_CALL ? null : new Plan(Kind.REFUSE, p.key);
        }
        return null;
    }

    private Plan call(String caller, String owner, String name, String desc, boolean iface, boolean isStatic,
            String receiver) {
        Tweaks.Table t = Tweaks.table;
        String key = name + desc;
        if (iface && !isStatic && missingInjection(owner)) {
            return new Plan(Kind.GUARD_CALL, owner + "#" + key);
        }
        String closed = closedClass(owner);
        if (closed != null) return new Plan(name.equals("<init>") ? Kind.REFUSE : Kind.COUNT, closed);
        Declared d = method(owner, key);
        if (d == null) {
            String via = injectedDeclaring(owner, key);
            return via == null ? null
                    : new Plan(Kind.COUNT, "class tweaker inject-interface " + via + " " + owner + "#" + key);
        }
        if (isShim(d.node.name) && t.enums().containsKey(d.node.name) && isStatic
                && (name.equals("values") || name.equals("valueOf"))) {
            return new Plan(Kind.COUNT, "class tweaker extend-enum " + d.node.name + "#" + key);
        }
        if (!isShim(d.node.name) || memberAccessible(caller, d.node.name, d.flags, receiver)) return null;
        int widened = widenMethod(d.flags, t.methodAccess(d.node.name, name, desc));
        if (!memberAccessible(caller, d.node.name, widened, receiver)) return null;
        String why = "class tweaker method " + d.node.name + "#" + key;
        return new Plan(name.equals("<init>") ? Kind.REFUSE : Kind.COUNT, why);
    }

    private Plan field(String caller, FieldInstruction f) {
        boolean put = f.opcode() == Opcode.PUTFIELD || f.opcode() == Opcode.PUTSTATIC;
        boolean isStatic = f.opcode() == Opcode.GETSTATIC || f.opcode() == Opcode.PUTSTATIC;
        return fieldPlan(caller, f.owner().asInternalName(), f.name().stringValue(), f.type().stringValue(), put, isStatic,
                isStatic ? null : f.owner().asInternalName());
    }

    private Plan fieldPlan(String caller, String owner, String name, String desc, boolean put, boolean isStatic,
            String receiver) {
        Tweaks.Table t = Tweaks.table;
        String closed = closedClass(owner);
        if (closed != null) return new Plan(Kind.COUNT, closed);
        Declared d = field(owner, name + ":" + desc, new HashSet<>());
        if (d == null) {
            Set<String> constants = t.enums().get(owner);
            return isStatic && !put && constants != null && constants.contains(name) && isShim(owner)
                    ? new Plan(Kind.COUNT, "class tweaker extend-enum " + owner + "#" + name) : null;
        }
        if (!isShim(d.node.name)) return null;
        boolean now = memberAccessible(caller, d.node.name, d.flags, receiver) && !(put && (d.flags & ACC_FINAL) != 0);
        if (now) return null;
        int widened = widenField(d.flags, t.fieldAccess(d.node.name, name, desc));
        boolean after = memberAccessible(caller, d.node.name, widened, receiver) && !(put && (widened & ACC_FINAL) != 0);
        return after ? new Plan(Kind.COUNT, "class tweaker field " + d.node.name + "#" + name + ":" + desc) : null;
    }

    /**
     * Why Java would refuse to define mod class {@code bytes} where Fabric's tweaked game classes
     * let it: it extends a final or non-public game class, implements a non-public game
     * interface, or overrides a final game method, and a tweaker opens that. Null otherwise.
     */
    public String refusedDefinition(byte[] bytes) {
        Tweaks.Table t = Tweaks.table;
        if (t.isEmpty() || t.classes().isEmpty() && t.methods().isEmpty()) return null;
        ClassModel cm = CLASS_FILE.parse(bytes);
        String name = cm.thisClass().asInternalName();
        String parent = cm.superclass().map(c -> c.asInternalName()).orElse(null);
        if (isShim(parent)) {
            Node p = node(parent);
            if (p != null) {
                int access = t.classAccess(parent);
                if ((p.flags & ACC_PUBLIC) == 0 && (widenClass(p.flags, access) & ACC_PUBLIC) != 0)
                    return name + " extends " + parent + ", which only a class tweaker makes accessible";
                if ((p.flags & ACC_FINAL) != 0 && (widenClass(p.flags, access) & ACC_FINAL) == 0)
                    return name + " extends final " + parent + ", which only a class tweaker makes extendable";
            }
        }
        for (var i : cm.interfaces()) {
            String closed = closedClass(i.asInternalName());
            if (closed != null) return name + " implements " + i.asInternalName() + ", which only a " + closed + " opens";
        }
        if (t.methods().isEmpty() || parent == null) return null;
        for (var m : cm.methods()) {
            int flags = m.flags().flagsMask();
            String mname = m.methodName().stringValue();
            if ((flags & (ACC_STATIC | ACC_PRIVATE)) != 0 || mname.startsWith("<")) continue;
            String key = mname + m.methodType().stringValue();
            for (Node c = node(parent); c != null; c = node(c.parent)) {
                Integer f = c.methods.get(key);
                if (f == null || !isShim(c.name)) continue;
                if ((f & ACC_FINAL) != 0 && (f & ACC_PRIVATE) == 0
                        && (widenMethod(f, t.methodAccess(c.name, mname, m.methodType().stringValue())) & ACC_FINAL) == 0) {
                    return name + "#" + key + " overrides final " + c.name + "#" + key
                            + ", which only a class tweaker makes extendable";
                }
                break;
            }
        }
        return null;
    }

    // ---- Emission. ----

    /** Emit {@code plan} in place of {@code element}. */
    public static void emit(CodeBuilder code, CodeElement element, Plan plan) {
        switch (plan.kind) {
            case REFUSE -> {
                code.ldc(plan.key);
                code.invokestatic(BRIDGE, "refuse", MethodTypeDesc.of(ClassDesc.of("decaf.rt.Refused"), CD_String));
                code.athrow();
            }
            case GUARD_CAST -> {
                code.dup();
                code.ldc(plan.key);
                code.invokestatic(TWEAKS, "injected", MethodTypeDesc.of(CD_void, CD_Object, CD_String));
                code.with(element);
            }
            case GUARD_CALL -> {
                var i = (InvokeInstruction) element;
                MethodTypeDesc type = i.typeSymbol().insertParameterTypes(0, i.owner().asSymbol());
                code.invokedynamic(DynamicCallSiteDesc.of(GUARDED, i.name().stringValue(), type,
                        i.owner().asInternalName(), i.type().stringValue()));
            }
            case COUNT -> {
                if (element instanceof InvokeInstruction i) {
                    MethodTypeDesc type = i.typeSymbol();
                    if (i.opcode() != Opcode.INVOKESTATIC) type = type.insertParameterTypes(0, i.owner().asSymbol());
                    code.invokedynamic(DynamicCallSiteDesc.of(COUNTED, i.name().stringValue(), type,
                            i.owner().asInternalName(), i.name().stringValue(), i.type().stringValue()));
                } else if (element instanceof FieldInstruction f) {
                    ClassDesc owner = f.owner().asSymbol(), value = f.typeSymbol();
                    MethodTypeDesc type = switch (f.opcode()) {
                        case GETFIELD -> MethodTypeDesc.of(value, owner);
                        case PUTFIELD -> MethodTypeDesc.of(CD_void, owner, value);
                        case GETSTATIC -> MethodTypeDesc.of(value);
                        default -> MethodTypeDesc.of(CD_void, value);
                    };
                    code.invokedynamic(DynamicCallSiteDesc.of(COUNTED, f.name().stringValue(), type,
                            f.owner().asInternalName(), f.name().stringValue(), ":" + f.type().stringValue()));
                } else {
                    throw new AssertionError(element);
                }
            }
        }
    }
}
