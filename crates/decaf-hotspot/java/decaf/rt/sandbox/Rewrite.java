package decaf.rt.sandbox;

import static java.lang.constant.ConstantDescs.*;

import java.io.IOException;
import java.lang.classfile.ClassBuilder;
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
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.DynamicConstantDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

import decaf.rt.Bridge;
import decaf.rt.sandbox.Policy.Action;

/** A pass over each mod class, before definition and after any mod bytecode transformers. */
public final class Rewrite {
    private static final ClassDesc BOUNDARY = ClassDesc.of("decaf.rt.sandbox.Boundary");
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");
    private static final DirectMethodHandleDesc LINK = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, BOUNDARY, "link",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType,
                    CD_String, CD_String, CD_String, CD_int, CD_int));

    private final ClassLoader loader;
    private final ConcurrentHashMap<String, List<String>> parents = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, List<String>> directParents = new ConcurrentHashMap<>();

    public Rewrite(ClassLoader loader) {
        this.loader = loader;
    }

    public void validate(ClassModel model) {
        if (model.methods().stream().anyMatch(m -> (m.flags().flagsMask() & ClassFile.ACC_NATIVE) != 0)) {
            throw Bridge.refuse(model.thisClass().asInternalName() + "#native member");
        }
    }

    public boolean needs(CodeElement element) {
        return switch (element) {
            case InvokeInstruction i -> site(i).action != Action.PASS;
            case FieldInstruction f -> consoleField(f) || deniedField(f);
            case LoadConstantInstruction c -> unsafeConstant(c.constantValue());
            case InvokeDynamicInstruction i -> deniedBootstrap(i) || lambdaSite(i) != null;
            default -> false;
        };
    }

    public Pass forClass(ClassModel model) {
        return new Pass(model);
    }

    public final class Pass {
        private final ClassDesc owner;
        private final boolean isInterface;
        private final int majorVersion;
        private final Set<String> names = new HashSet<>();
        private final List<Forwarder> forwarders = new ArrayList<>();

        private Pass(ClassModel model) {
            owner = model.thisClass().asSymbol();
            isInterface = (model.flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0;
            majorVersion = model.majorVersion();
            model.methods().forEach(m -> names.add(m.methodName().stringValue()));
        }

        /** The mod loader retains ownership of the LambdaMetafactory bootstrap and its keys. */
        public String lambda(InvokeDynamicInstruction i, List<ConstantDesc> args) {
            Site site = lambdaSite(i);
            if (site == null) return "";
            DirectMethodHandleDesc old = (DirectMethodHandleDesc) args.get(1);
            String name;
            int suffix = forwarders.size();
            do {
                name = "$decaf$sandbox$" + suffix++;
            } while (!names.add(name));
            MethodTypeDesc type = old.invocationType();
            forwarders.add(new Forwarder(name, type, site));
            DirectMethodHandleDesc.Kind kind = isInterface ? DirectMethodHandleDesc.Kind.INTERFACE_STATIC
                    : DirectMethodHandleDesc.Kind.STATIC;
            args.set(1, MethodHandleDesc.ofMethod(kind, owner, name, type));
            String descriptor = old.owner().descriptorString();
            return descriptor.substring(1, descriptor.length() - 1)
                    + "#" + old.methodName() + old.lookupDescriptor();
        }

        public void finish(ClassBuilder builder) {
            int access = isInterface && majorVersion < 53 ? ClassFile.ACC_PUBLIC : ClassFile.ACC_PRIVATE;
            for (Forwarder f : forwarders) {
                builder.withMethodBody(f.name, f.type,
                        access | ClassFile.ACC_STATIC | ClassFile.ACC_SYNTHETIC, code -> {
                    if (f.site.name.equals("<init>")) {
                        refuse(code, f.site.key());
                        return;
                    }
                    for (int i = 0; i < f.type.parameterCount(); i++) {
                        code.loadLocal(TypeKind.from(f.type.parameterType(i)), code.parameterSlot(i));
                    }
                    link(code, f.site, f.type);
                    code.return_(TypeKind.from(f.type.returnType()));
                });
            }
        }
    }

    public boolean rewrite(CodeBuilder code, CodeElement element) {
        switch (element) {
            case InvokeInstruction i -> {
                Site site = site(i);
                if (site.action == Action.PASS) return false;
                if (site.name.equals("<init>") || i.opcode() == Opcode.INVOKESPECIAL && site.action == Action.GUARD) {
                    // An uninitialized receiver may stay on the stack until athrow, but
                    // must never cross a method boundary as an argument.
                    refuse(code, site.key());
                } else {
                    MethodTypeDesc type = i.typeSymbol();
                    if (!site.isStatic) type = type.insertParameterTypes(0, i.owner().asSymbol());
                    link(code, site, type);
                }
                return true;
            }
            case FieldInstruction f when consoleField(f) -> {
                if (f.name().equalsString("err")) code.iconst_1();
                else code.iconst_0();
                code.invokestatic(BOUNDARY, "console", MethodTypeDesc.of(f.typeSymbol(), CD_boolean));
                return true;
            }
            case FieldInstruction f when deniedField(f) -> {
                refuse(code, f.owner().asInternalName() + "#" + f.name().stringValue()
                        + ":" + f.type().stringValue());
                return true;
            }
            case LoadConstantInstruction c when unsafeConstant(c.constantValue()) -> {
                refuse(code, "dynamic constant or direct method handle");
                return true;
            }
            case InvokeDynamicInstruction i when deniedBootstrap(i) -> {
                refuse(code, "bootstrap " + i.bootstrapMethod());
                return true;
            }
            default -> { return false; }
        }
    }

    private record Site(String owner, String name, String descriptor, Action action, boolean isStatic) {
        String key() { return owner + "#" + name + descriptor; }
    }

    private record Forwarder(String name, MethodTypeDesc type, Site site) {}

    private static void link(CodeBuilder code, Site site, MethodTypeDesc type) {
        code.invokedynamic(DynamicCallSiteDesc.of(LINK, "sandbox", type, site.owner, site.name,
                site.descriptor, site.action.ordinal(), site.isStatic ? 1 : 0));
    }

    private static void refuse(CodeBuilder code, String key) {
        code.ldc(key);
        code.invokestatic(BRIDGE, "refuse", MethodTypeDesc.of(ClassDesc.of("java.lang.RuntimeException"), CD_String));
        code.athrow();
    }

    private Site site(InvokeInstruction i) {
        return site(i.owner().asInternalName(), i.name().stringValue(), i.type().stringValue(),
                i.opcode() == Opcode.INVOKESTATIC);
    }

    private Site lambdaSite(InvokeDynamicInstruction i) {
        if (!isLambda(i.bootstrapMethod()) || i.bootstrapArgs().size() < 2 ||
                !(i.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc h)) return null;
        Site site = site(h.owner().descriptorString().substring(1, h.owner().descriptorString().length() - 1),
                h.methodName(), h.lookupDescriptor(),
                h.kind() == DirectMethodHandleDesc.Kind.STATIC || h.kind() == DirectMethodHandleDesc.Kind.INTERFACE_STATIC);
        return site.action == Action.PASS ? null : site;
    }

    private Site site(String owner, String name, String descriptor, boolean isStatic) {
        Action action = Policy.direct(owner, name, descriptor);
        if (action == Action.PASS && !name.equals("<init>") && !owner.startsWith("[") &&
                !owner.startsWith("java/") && !owner.startsWith("javax/")) {
            for (String parent : parents.computeIfAbsent(owner, this::ancestors)) {
                action = Policy.direct(parent, name, descriptor);
                if (action != Action.PASS) return new Site(parent, name, descriptor, action, isStatic);
            }
        }
        return new Site(owner, name, descriptor, action, isStatic);
    }

    private List<String> ancestors(String owner) {
        Set<String> seen = new HashSet<>();
        List<String> queue = new ArrayList<>();
        queue.add(owner);
        seen.add(owner);
        for (int i = 0; i < queue.size(); i++) {
            String type = queue.get(i);
            if (type.equals("java/lang/Object")) continue;
            for (String parent : directParents.computeIfAbsent(type, this::readParents)) {
                if (seen.add(parent)) queue.add(parent);
            }
        }
        return List.copyOf(queue.subList(1, queue.size()));
    }

    private List<String> readParents(String type) {
        try (var in = loader.getResourceAsStream(type + ".class")) {
            if (in == null) return List.of();
            ClassModel model = ClassFile.of().parse(in.readAllBytes());
            List<String> result = new ArrayList<>();
            model.superclass().ifPresent(c -> result.add(c.asInternalName()));
            model.interfaces().forEach(c -> result.add(c.asInternalName()));
            return List.copyOf(result);
        } catch (IOException e) {
            throw new IllegalArgumentException("Cannot inspect class hierarchy for " + type, e);
        }
    }

    private static boolean consoleField(FieldInstruction f) {
        return f.opcode() == Opcode.GETSTATIC && f.owner().asInternalName().equals("java/lang/System")
                && (f.name().equalsString("out") || f.name().equalsString("err"));
    }

    private static boolean deniedField(FieldInstruction f) {
        String owner = f.owner().asInternalName();
        return owner.startsWith("jdk/internal/") || owner.startsWith("sun/misc/") ||
                owner.startsWith("decaf/rt/") ||
                owner.equals("java/lang/System") && Policy.direct(owner, f.name().stringValue(),
                        f.type().stringValue()) == Action.REFUSE;
    }

    private static boolean unsafeConstant(ConstantDesc value) {
        return value instanceof MethodHandleDesc || value instanceof DynamicConstantDesc<?>;
    }

    private static boolean isLambda(DirectMethodHandleDesc bootstrap) {
        return bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                && (bootstrap.methodName().equals("metafactory") || bootstrap.methodName().equals("altMetafactory"));
    }

    private static boolean deniedBootstrap(InvokeDynamicInstruction i) {
        DirectMethodHandleDesc b = i.bootstrapMethod();
        String owner = b.owner().descriptorString();
        String name = b.methodName();
        if (isLambda(b)) {
            List<ConstantDesc> args = i.bootstrapArgs();
            return args.size() < 3 || !(args.get(1) instanceof DirectMethodHandleDesc h) ||
                    switch (h.kind()) {
                        case GETTER, SETTER, STATIC_GETTER, STATIC_SETTER -> true;
                        default -> args.stream().anyMatch(a -> a != h && unsafeConstant(a));
                    };
        }
        if (owner.equals("Ljava/lang/runtime/ObjectMethods;") && name.equals("bootstrap")) {
            // Record object methods are allowed to read the record's own fields.
            return i.bootstrapArgs().stream().anyMatch(a -> a instanceof DynamicConstantDesc<?> ||
                    a instanceof DirectMethodHandleDesc h && h.kind() != DirectMethodHandleDesc.Kind.GETTER);
        }
        return !(owner.equals("Ljava/lang/invoke/StringConcatFactory;") &&
                (name.equals("makeConcat") || name.equals("makeConcatWithConstants")) ||
                owner.equals("Ljava/lang/runtime/SwitchBootstraps;") &&
                (name.equals("typeSwitch") || name.equals("enumSwitch"))) ||
                i.bootstrapArgs().stream().anyMatch(Rewrite::unsafeConstant);
    }
}
