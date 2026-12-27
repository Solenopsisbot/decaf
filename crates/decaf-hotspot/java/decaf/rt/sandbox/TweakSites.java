package decaf.rt.sandbox;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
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
import java.util.TreeSet;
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
 *     the receiver ({@link Tweaks#injected}, {@link Tweaks#checkType});
 * <li>an {@code extend-enum} constant, and {@code values()}/{@code valueOf} of the enum it
 *     extends: conservatively counted when a declared field is missing;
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
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType,
                    CD_String, CD_String, CD_String, CD_int));

    /** What a planned site becomes. */
    public enum Kind { COUNT, REFUSE, GUARD_CALL, GUARD_DEFAULT, GUARD_CAST, GUARD_TYPE, GUARD_FIELD, GUARD_ENUM, GUARD_ENUM_FIELD }

    /** A planned site: {@code key} names it in the count or the refusal. */
    public record Plan(Kind kind, String key, String targets) {
        Plan(Kind kind, String key) { this(kind, key, null); }
    }

    /** A class's shape, as far as access and resolution need it. */
    record Node(String name, int flags, String parent, List<String> interfaces,
            Map<String, Integer> methods, Map<String, Integer> fields) {}

    private final Tweaks.Table table;
    private final ClassInputs inputs;
    private final Predicate<String> shim;
    private final ConcurrentHashMap<String, Optional<Node>> nodes = new ConcurrentHashMap<>();

    /** @param shim whether an internal name is a game class of the shim surface */
    public TweakSites(ClassInputs inputs, Predicate<String> shim, Tweaks.Table table) {
        this.table = table;
        this.inputs = inputs;
        this.shim = shim;
    }

    public void clearTransientCaches() {
        nodes.clear();
        injections = new InjectionCache();
    }

    // The persistent cache fingerprints the selected mixins, independent of load order.
    // A tweaker decision can depend on whether the target has actually been woven yet.
    // Propagate this marker through the injection index's nested dependency recording too.
    private static final String WEAVE_DEPENDENT = "~tweaker;woven";

    public boolean canStore(Set<String> dependencies) {
        return !dependencies.contains(WEAVE_DEPENDENT);
    }

    private Node node(String name) {
        return node(name, false);
    }

    private Node node(String name, boolean platform) {
        if (name == null || name.startsWith("[") || (!platform && Policy.jdk(name))) return null;
        inputs.depend(name);
        if (inputs.keptTarget(name)) inputs.depend(WEAVE_DEPENDENT);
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
        if (name == null || !table.classes().containsKey(name) || !isShim(name)) return null;
        Node n = node(name);
        if (n == null || (n.flags & ACC_PUBLIC) != 0) return null;
        int access = table.classAccess(name);
        return (widenClass(n.flags, access) & ACC_PUBLIC) != 0 ? "class tweaker accessible class " + name : null;
    }

    // ---- Resolution (JVMS 5.4.3.2-3), include platform parents for injection queries. ----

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
                Declared d = interfaceMethod(c.interfaces, key, new HashSet<>(), false);
                if (d != null) return d;
            }
            return null;
        }
        Integer f = n.methods.get(key);
        return f != null ? new Declared(n, f) : interfaceMethod(n.interfaces, key, new HashSet<>(), false);
    }

    private Declared interfaceMethod(List<String> interfaces, String key, Set<String> seen, boolean platform) {
        for (String i : interfaces) {
            if (!seen.add(i)) continue;
            Node n = node(i, platform);
            if (n == null) continue;
            Integer f = n.methods.get(key);
            if (f != null && (f & (ACC_PRIVATE | ACC_STATIC)) == 0) return new Declared(n, f);
            Declared d = interfaceMethod(n.interfaces, key, seen, platform);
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

    // A declaration shadows declarations on its superinterfaces even if it is
    // abstract. Among unrelated maximally specific declarations a unique default
    // wins. Keep the whole set on a conflict or an entirely abstract resolution.
    private Set<String> dispatchTargets(Set<String> interfaces, String key) {
        var maximal = new HashSet<String>();
        var shadowed = new HashSet<String>();
        var defaults = new HashSet<String>();
        for (String name : interfaces) {
            Node n = node(name, true);
            if (n == null) continue;
            Integer flags = n.methods.get(key);
            if (flags == null || (flags & (ACC_PRIVATE | ACC_STATIC)) != 0) continue;
            maximal.add(name);
            if ((flags & ACC_ABSTRACT) == 0) defaults.add(name);
            for (String parent : n.interfaces) collectInterfaces(parent, shadowed);
        }
        maximal.removeAll(shadowed);
        defaults.retainAll(maximal);
        return defaults.isEmpty() ? maximal : defaults;
    }

    private record Injection(String via, boolean resolved) {}

    /** Compare class-owned calls before and after all injections, including JDK parents. */
    private Injection injectedDeclaring(String owner, String key) {
        var injected = table.injected();
        if (injected.isEmpty()) return null;
        var added = new TreeSet<String>();
        for (Node c : hierarchy(owner)) {
            Set<String> into = injected.get(c.name);
            if (into != null && isShim(c.name)) added.addAll(into);
        }
        if (added.isEmpty()) return null;
        var supplied = new HashSet<String>();
        String via = null;
        for (String iface : added) {
            if (interfaceMethod(List.of(iface), key, new HashSet<>(), true) == null) continue;
            if (via == null) via = iface;
            collectInterfaces(iface, supplied);
        }
        if (via == null) return null;
        var original = new HashSet<String>();
        for (Node c = node(owner, true); c != null; c = node(c.parent, true)) {
            // A declaration on the class chain takes precedence over every default.
            if (c.methods.containsKey(key)) return null;
            for (String iface : c.interfaces) collectInterfaces(iface, original);
        }
        var before = dispatchTargets(original, key);
        if (!original.addAll(supplied)) return null;
        return before.equals(dispatchTargets(original, key)) ? null : new Injection(via, !before.isEmpty());
    }

    /**
     * The game targets missing each injected interface, including its superinterfaces. Carry
     * the targets into the guard: the runtime receiver cannot reveal an absent interface's
     * parents. A semicolon cannot occur in a binary class name, so membership is exact.
     */
    private record Injections(Map<String, String> targets, Set<String> dependencies) {}
    // A lookup begun before a weave can only publish into its old cache.
    private static final class InjectionCache {
        volatile Injections index;
    }
    private volatile InjectionCache injections = new InjectionCache();

    public void woven(String owner) {
        if (table.isEmpty()) return;
        nodes.remove(owner);
        if (!table.injected().isEmpty()) injections = new InjectionCache();
    }

    /** Binary target names for a direct site or a dynamic Class query, or null if unaffected. */
    public String missingInjection(String iface) {
        if (table.injected().isEmpty()) return null;
        InjectionCache cache = injections;
        Injections index = cache.index;
        if (index == null) {
            var targets = new HashMap<String, Set<String>>();
            Set<String> previous = inputs.begin();
            Set<String> dependencies;
            try {
                table.injected().forEach((owner, declared) -> {
                    if (!isShim(owner) || node(owner) == null) return;
                    Set<String> added = new HashSet<>();
                    for (String name : declared) collectInterfaces(name, added);
                    for (Node n : hierarchy(owner)) {
                        added.remove(n.name);
                        added.removeAll(n.interfaces);
                    }
                    for (String name : added) targets.computeIfAbsent(name, k -> new TreeSet<>()).add(owner);
                });
            } finally {
                dependencies = inputs.end(previous);
            }
            var names = new HashMap<String, String>();
            targets.forEach((name, owners) -> names.put(name, binaryNames(owners)));
            cache.index = index = new Injections(Map.copyOf(names), dependencies);
        }
        inputs.dependAll(index.dependencies);
        return index.targets.get(iface);
    }

    private void collectInterfaces(String name, Set<String> out) {
        if (!out.add(name)) return;
        Node n = node(name, true);
        if (n != null) {
            for (String parent : n.interfaces) collectInterfaces(parent, out);
        }
    }

    private static String binaryNames(Set<String> names) {
        return ";" + String.join(";", names).replace('/', '.') + ";";
    }

    private boolean missingConstants(Node n) {
        Set<String> added = table.enums().get(n.name);
        if (added == null || (n.flags & ACC_ENUM) == 0 || !isShim(n.name)) return false;
        for (String name : added) {
            if ((n.fields.getOrDefault(name + ":L" + n.name + ";", 0) & ACC_ENUM) == 0) return true;
        }
        return false;
    }

    private static boolean typeQuery(InvokeInstruction i) {
        if (!i.owner().asInternalName().equals("java/lang/Class")) return false;
        return switch (i.name().stringValue() + i.type().stringValue()) {
            case "isInstance(Ljava/lang/Object;)Z", "cast(Ljava/lang/Object;)Ljava/lang/Object;",
                    "isAssignableFrom(Ljava/lang/Class;)Z" -> true;
            default -> false;
        };
    }

    private static boolean fieldQuery(InvokeInstruction i) {
        if (!i.owner().asInternalName().equals("java/lang/Class")) return false;
        return switch (i.name().stringValue() + i.type().stringValue()) {
            case "getField(Ljava/lang/String;)Ljava/lang/reflect/Field;",
                    "getDeclaredField(Ljava/lang/String;)Ljava/lang/reflect/Field;",
                    "getFields()[Ljava/lang/reflect/Field;", "getDeclaredFields()[Ljava/lang/reflect/Field;" -> true;
            default -> false;
        };
    }

    private static boolean enumQuery(String owner, String name, String desc) {
        return owner.equals("java/lang/Class") && name.equals("getEnumConstants") && desc.equals("()[Ljava/lang/Object;")
                || owner.equals("java/lang/Enum") && name.equals("valueOf")
                && desc.equals("(Ljava/lang/Class;Ljava/lang/String;)Ljava/lang/Enum;");
    }

    private Plan guardEnumQuery(boolean named) {
        var missing = new TreeSet<String>();
        table.enums().forEach((owner, names) -> {
            Node n = node(owner);
            if (n == null || !missingConstants(n)) return;
            if (!named) {
                missing.add(owner);
                return;
            }
            for (String name : names) {
                if (!n.fields.containsKey(name + ":L" + owner + ";")) missing.add(owner + "." + name);
            }
        });
        return missing.isEmpty() ? null : new Plan(named ? Kind.GUARD_ENUM_FIELD : Kind.GUARD_ENUM,
                "class tweaker extend-enum " + missing, binaryNames(missing));
    }

    // ---- Planning. ----

    /**
     * Cheap filter for {@code ModClassLoader.rewrittenMethods}: whether {@link #plan} could
     * answer non-null. Every call on a non-JDK owner may resolve through an injected interface,
     * so with any injection every such call goes on to {@link #plan}.
     */
    public boolean mayPlan(CodeElement element) {
        Tweaks.Table t = table;
        if (t.isEmpty()) return false;
        return switch (element) {
            case InvokeInstruction i -> !Policy.jdk(i.owner().asInternalName()) && !i.owner().asInternalName().startsWith("[")
                    || !t.injected().isEmpty() && (i.opcode() == Opcode.INVOKEINTERFACE || typeQuery(i))
                    || !t.enums().isEmpty() && (fieldQuery(i)
                            || enumQuery(i.owner().asInternalName(), i.name().stringValue(), i.type().stringValue()));
            case FieldInstruction f -> t.memberNames().contains(f.name().stringValue())
                    || t.classes().containsKey(f.owner().asInternalName()) || t.enums().containsKey(f.owner().asInternalName());
            case TypeCheckInstruction c -> !t.injected().isEmpty()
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
            case InvokeInstruction i -> {
                if (!table.injected().isEmpty() && typeQuery(i)) yield new Plan(Kind.GUARD_TYPE, caller);
                if (!table.enums().isEmpty() && fieldQuery(i)) yield guardEnumQuery(i.typeSymbol().parameterCount() == 1);
                yield call(caller, i.owner().asInternalName(), i.name().stringValue(), i.type().stringValue(),
                        i.opcode() == Opcode.INVOKEINTERFACE, i.opcode() == Opcode.INVOKESTATIC,
                        i.opcode() == Opcode.INVOKEVIRTUAL ? i.owner().asInternalName() : null);
            }
            case FieldInstruction f -> field(caller, f);
            case TypeCheckInstruction c -> {
                String name = element(c.type().asSymbol());
                String targets = name == null ? null : missingInjection(name);
                yield targets == null ? refuse(closedClass(name)) : new Plan(Kind.GUARD_CAST, name, targets);
            }
            case NewObjectInstruction n -> refuse(closedClass(n.className().asInternalName()));
            case NewReferenceArrayInstruction a -> refuse(closedClass(a.componentType().asInternalName()));
            case NewMultiArrayInstruction a -> refuse(closedClass(element(a.arrayType().asSymbol())));
            case LoadConstantInstruction c -> constant(caller, c.constantValue());
            case InvokeDynamicInstruction d -> {
                // The lambda's interface is the call site's result, not a bootstrap
                // argument. A shared or ineligible shim can still be inaccessible.
                var factory = d.bootstrapMethod();
                if (factory.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                        && (factory.methodName().equals("metafactory") || factory.methodName().equals("altMetafactory"))) {
                    String closed = closedClass(element(d.typeSymbol().returnType()));
                    if (closed != null) yield new Plan(Kind.REFUSE, closed);
                }
                // A bound Class::getEnumConstants captures the Class, not
                // the constants. Check that exact Class when Supplier.get runs.
                // No other handle or bootstrap argument is exempted.
                if (!table.enums().isEmpty() && enumSupplier(d)) yield guardEnumQuery(false);
                for (ConstantDesc arg : d.bootstrapArgs()) {
                    Plan p = constant(caller, arg);
                    if (p != null) yield new Plan(Kind.REFUSE, p.key);
                }
                yield null;
            }
            default -> null;
        };
    }

    private static boolean enumSupplier(InvokeDynamicInstruction d) {
        var bsm = d.bootstrapMethod();
        var args = d.bootstrapArgs();
        return bsm.kind() == DirectMethodHandleDesc.Kind.STATIC
                && bsm.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                && bsm.methodName().equals("metafactory")
                && bsm.lookupDescriptor().equals("(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;"
                        + "Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodType;Ljava/lang/invoke/MethodHandle;"
                        + "Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/CallSite;")
                && d.name().equalsString("get")
                && d.type().equalsString("(Ljava/lang/Class;)Ljava/util/function/Supplier;")
                && args.size() == 3 && args.get(0).equals(MethodTypeDesc.of(CD_Object))
                && args.get(1) instanceof DirectMethodHandleDesc h
                && h.kind() == DirectMethodHandleDesc.Kind.VIRTUAL && h.owner().equals(CD_Class)
                && h.methodName().equals("getEnumConstants") && h.lookupDescriptor().equals("()[Ljava/lang/Object;")
                && args.get(2) instanceof MethodTypeDesc result && result.parameterCount() == 0
                && result.returnType().isArray();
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
        Tweaks.Table t = table;
        String key = name + desc;
        if (enumQuery(owner, name, desc)) return guardEnumQuery(false);
        if (iface && !isStatic) {
            String targets = missingInjection(owner);
            if (targets != null) return new Plan(Kind.GUARD_CALL, owner + "#" + key, targets);
        }
        if (Policy.jdk(owner)) return null;
        Declared d = method(owner, key);
        if (!isStatic && (d == null || !iface && (d.node.flags & ACC_INTERFACE) != 0)) {
            Injection injection = injectedDeclaring(owner, key);
            if (injection != null) {
                // A method absent on the symbolic owner cannot be rescued by a subclass.
                // If resolution succeeds, a virtual call may still select a class override.
                // GUARD_DEFAULT loads the owner's class literal from the caller.
                // If access itself depends on a tweak, keep the Object-based null check.
                Kind kind = receiver != null && injection.resolved && closedClass(owner) == null
                        ? Kind.GUARD_DEFAULT : Kind.COUNT;
                return new Plan(kind, "class tweaker inject-interface " + injection.via + " " + owner + "#" + key);
            }
        }
        if (d == null) return null;
        if (isStatic != ((d.flags & ACC_STATIC) != 0)) return null;
        int widened = widenMethod(d.flags, t.methodAccess(d.node.name, name, desc));
        if (!memberAccessible(caller, d.node.name, widened, receiver)) return null;
        String closed = closedClass(owner);
        if (closed != null) return new Plan(name.equals("<init>") ? Kind.REFUSE : Kind.COUNT, closed);
        if (isStatic && t.enums().containsKey(d.node.name)
                && (key.equals("values()[L" + d.node.name + ";")
                    || key.equals("valueOf(Ljava/lang/String;)L" + d.node.name + ";"))
                && missingConstants(d.node)) {
            return new Plan(Kind.COUNT, "class tweaker extend-enum " + d.node.name + "#" + key);
        }
        if (!isShim(d.node.name) || memberAccessible(caller, d.node.name, d.flags, receiver)) return null;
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
        Tweaks.Table t = table;
        Declared d = field(owner, name + ":" + desc, new HashSet<>());
        if (d == null) {
            Set<String> constants = t.enums().get(owner);
            return isStatic && !put && constants != null && constants.contains(name) && isShim(owner)
                    && desc.equals("L" + owner + ";")
                    ? new Plan(Kind.COUNT, "class tweaker extend-enum " + owner + "#" + name) : null;
        }
        if (!isShim(d.node.name) || isStatic != ((d.flags & ACC_STATIC) != 0)) return null;
        int widened = widenField(d.flags, t.fieldAccess(d.node.name, name, desc));
        if (!memberAccessible(caller, d.node.name, widened, receiver) || put && (widened & ACC_FINAL) != 0) return null;
        String closed = closedClass(owner);
        if (closed != null) return new Plan(Kind.COUNT, closed);
        if (!put || (d.flags & ACC_FINAL) == 0) {
            if (memberAccessible(caller, d.node.name, d.flags, receiver)) return null;
            if (receiver != null && (d.flags & ACC_PROTECTED) != 0 && subclass(caller, d.node.name)) {
                // A super.field reference names the superclass even when the operand is this.
                return new Plan(Kind.GUARD_FIELD, caller);
            }
        }
        return new Plan(Kind.COUNT, "class tweaker field " + d.node.name + "#" + name + ":" + desc);
    }

    /**
     * Why Java would refuse to define mod class {@code bytes} where Fabric's tweaked game classes
     * let it: it extends a final or non-public game class, implements a non-public game
     * interface, or overrides a final game method, and a tweaker opens that. Null otherwise.
     */
    public String refusedDefinition(byte[] bytes) {
        Tweaks.Table t = table;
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

    /**
     * For a protected superclass field, keep the ordinary route on a receiver of the caller's
     * own kind. Narrow it for the verifier. Only a foreign receiver needs the widened access.
     * A put may have a category-2 value above its receiver.
     */
    private static void guardedField(CodeBuilder code, FieldInstruction f, String caller, Runnable ordinary) {
        ClassDesc own = ClassDesc.ofInternalName(caller);
        var foreign = code.newLabel();
        var done = code.newLabel();
        var kind = TypeKind.from(f.typeSymbol());
        int slot = -1;
        if (f.opcode() == Opcode.PUTFIELD) {
            slot = code.allocateLocal(kind);
            code.storeLocal(kind, slot);
        }
        code.dup().instanceOf(own).ifeq(foreign).checkcast(own);
        if (slot >= 0) code.loadLocal(kind, slot);
        ordinary.run();
        code.goto_(done).labelBinding(foreign);
        if (slot >= 0) code.loadLocal(kind, slot);
        countedField(code, f);
        code.labelBinding(done);
    }

    private static void countedField(CodeBuilder code, FieldInstruction f) {
        ClassDesc value = f.typeSymbol();
        MethodTypeDesc type = switch (f.opcode()) {
            case GETFIELD -> MethodTypeDesc.of(value, CD_Object);
            case PUTFIELD -> MethodTypeDesc.of(CD_void, CD_Object, value);
            case GETSTATIC -> MethodTypeDesc.of(value);
            default -> MethodTypeDesc.of(CD_void, value);
        };
        int instance = f.opcode() == Opcode.GETFIELD || f.opcode() == Opcode.PUTFIELD ? 1 : 0;
        code.invokedynamic(DynamicCallSiteDesc.of(COUNTED, f.name().stringValue(), type,
                f.owner().asInternalName(), f.name().stringValue(), ":" + f.type().stringValue(), instance));
    }

    private static void countedCall(CodeBuilder code, InvokeInstruction i) {
        MethodTypeDesc type = i.typeSymbol();
        boolean instance = i.opcode() != Opcode.INVOKESTATIC;
        if (instance) type = type.insertParameterTypes(0, CD_Object);
        code.invokedynamic(DynamicCallSiteDesc.of(COUNTED, i.name().stringValue(), type,
                i.owner().asInternalName(), i.name().stringValue(), i.type().stringValue(), instance ? 1 : 0));
    }

    /** Run the ordinary rewrite after guards that still need the original operation. */
    public static void emit(CodeBuilder code, CodeElement element, Plan plan, Runnable ordinary) {
        switch (plan.kind) {
            case REFUSE -> {
                code.ldc(plan.key);
                code.invokestatic(BRIDGE, "refuse", MethodTypeDesc.of(ClassDesc.of("decaf.rt.Refused"), CD_String));
                code.athrow();
            }
            case GUARD_CAST -> {
                var type = ((TypeCheckInstruction) element).type().asSymbol();
                int rank = 0;
                for (; type.isArray(); type = type.componentType()) rank++;
                code.dup().ldc(plan.key).ldc(plan.targets).ldc(rank);
                code.invokestatic(TWEAKS, "injected", MethodTypeDesc.of(CD_void, CD_Object, CD_String, CD_String, CD_int));
                ordinary.run();
            }
            case GUARD_TYPE -> {
                boolean fromClass = ((InvokeInstruction) element).name().equalsString("isAssignableFrom");
                code.dup2().ldc(ClassDesc.ofInternalName(plan.key)).ldc(fromClass ? 1 : 0);
                code.invokestatic(TWEAKS, "checkType", MethodTypeDesc.of(CD_void, CD_Class, CD_Object, CD_Class, CD_boolean));
                ordinary.run();
            }
            case GUARD_ENUM_FIELD -> {
                code.dup2().ldc(plan.targets);
                boolean inherited = ((InvokeInstruction) element).name().equalsString("getField");
                code.invokestatic(TWEAKS, inherited ? "checkPublicEnumField" : "checkEnumField",
                        MethodTypeDesc.of(CD_void, CD_Class, CD_String, CD_String));
                ordinary.run();
            }
            case GUARD_FIELD -> guardedField(code, (FieldInstruction) element, plan.key, ordinary);
            case GUARD_ENUM -> {
                boolean lookup = ((InvokeInstruction) element).opcode() == Opcode.INVOKESTATIC;
                if (lookup) code.swap();
                boolean inherited = ((InvokeInstruction) element).name().equalsString("getFields");
                code.dup().ldc(plan.targets).invokestatic(TWEAKS, inherited ? "checkPublicEnumFields" : "checkEnum",
                        MethodTypeDesc.of(CD_void, CD_Class, CD_String));
                if (lookup) code.swap();
                ordinary.run();
            }
            case GUARD_CALL, GUARD_DEFAULT -> {
                var i = (InvokeInstruction) element;
                // Check only the receiver. Restore arguments (including long/double) and
                // run the ordinary sandbox policy, including for platform interfaces.
                var type = i.typeSymbol();
                int[] slots = new int[type.parameterCount()];
                for (int n = slots.length - 1; n >= 0; n--) {
                    TypeKind kind = TypeKind.from(type.parameterType(n));
                    slots[n] = code.allocateLocal(kind);
                    code.storeLocal(kind, slots[n]);
                }
                Runnable reload = () -> {
                    for (int n = 0; n < slots.length; n++) code.loadLocal(TypeKind.from(type.parameterType(n)), slots[n]);
                };
                if (plan.kind == Kind.GUARD_CALL) {
                    code.dup().ldc(i.owner().asInternalName()).ldc(plan.targets).iconst_0();
                    code.invokestatic(TWEAKS, "injected", MethodTypeDesc.of(CD_void, CD_Object, CD_String, CD_String, CD_int));
                    reload.run();
                    ordinary.run();
                } else {
                    var count = code.newLabel();
                    var done = code.newLabel();
                    code.dup().ldc(i.owner().asSymbol()).ldc(i.name().stringValue()).ldc(i.type().stringValue());
                    code.invokestatic(TWEAKS, "classOverride",
                            MethodTypeDesc.of(CD_boolean, CD_Object, CD_Class, CD_String, CD_String));
                    code.ifeq(count);
                    reload.run();
                    ordinary.run();
                    code.goto_(done).labelBinding(count);
                    reload.run();
                    countedCall(code, i);
                    code.labelBinding(done);
                }
            }
            case COUNT -> {
                if (element instanceof InvokeInstruction i) {
                    countedCall(code, i);
                } else if (element instanceof FieldInstruction f) {
                    countedField(code, f);
                } else {
                    throw new AssertionError(element);
                }
            }
        }
    }
}
