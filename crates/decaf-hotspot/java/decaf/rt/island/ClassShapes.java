package decaf.rt.island;

import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_String;

import java.lang.classfile.AccessFlags;
import java.lang.classfile.ClassElement;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeModel;
import java.lang.classfile.FieldModel;
import java.lang.classfile.Interfaces;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Superclass;
import java.lang.classfile.attribute.InnerClassesAttribute;
import java.lang.classfile.attribute.NestHostAttribute;
import java.lang.classfile.attribute.NestMembersAttribute;
import java.lang.classfile.attribute.PermittedSubclassesAttribute;
import java.lang.classfile.attribute.RecordAttribute;
import java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute;
import java.lang.classfile.attribute.SignatureAttribute;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.Set;
import java.util.function.Predicate;

/**
 * The bytes of the island's modelled classes (docs/hotspot/island.md, "Class sources"): slices,
 * edges and, for a harness without shims only, hollow stand-ins. Everything here is built from
 * the player's own bytes at launch; nothing is copied into Decaf.
 */
final class ClassShapes {
    private ClassShapes() {}

    private static final ClassFile CF = ClassFile.of();
    private static final ClassDesc COUNTED = ClassDesc.of("decaf.rt.island.IslandCounted");
    private static final ClassDesc EDGE = ClassDesc.of("decaf.rt.island.IslandEdge");
    private static final MethodTypeDesc RAISE = MethodTypeDesc.of(ClassDesc.of("java.lang.Error"), CD_String);

    /**
     * A slice of world-owning class {@code raw}: its kept static methods copied byte for byte,
     * its identity members as {@code return arg0}, every other static method a counted stub, no
     * fields, no initializer, no other member, superclass {@code Object}, no interfaces.
     *
     * <p>Refused (an exception) unless every kept body calls only kept or identity methods of the
     * same class or classes {@code island} accepts (the island's own classes and the JDK), reads
     * no field of the sliced class and has no {@code invokedynamic}: then the slice runs exactly
     * the real code for those methods.
     */
    static byte[] slice(byte[] raw, Set<String> kept, Set<String> identities, Predicate<String> island) {
        ClassModel model = CF.parse(raw);
        String self = model.thisClass().asInternalName();
        for (MethodModel m : model.methods()) {
            if (!kept.contains(m.methodName().stringValue()) || !isStatic(m)) continue;
            CodeModel code = m.code().orElseThrow(() -> new IllegalStateException("slice " + self + "." + m.methodName() + " has no code"));
            for (var element : code) {
                if (element instanceof InvokeInstruction call) {
                    String owner = call.owner().asInternalName();
                    String member = call.name().stringValue();
                    boolean own = owner.equals(self)
                            && (kept.contains(member) || identities.contains(member + call.typeSymbol().descriptorString()));
                    if (!own && (owner.equals(self) || !island.test(owner))) {
                        throw new IllegalStateException("slice " + self + "." + m.methodName() + " calls " + owner + "." + member);
                    }
                } else if (element instanceof FieldInstruction field && field.owner().asInternalName().equals(self)) {
                    throw new IllegalStateException("slice " + self + "." + m.methodName() + " uses field " + field.name());
                } else if (element instanceof InvokeDynamicInstruction) {
                    throw new IllegalStateException("slice " + self + "." + m.methodName() + " has invokedynamic");
                }
            }
        }
        int flags = ClassFile.ACC_PUBLIC | ClassFile.ACC_SUPER | (model.flags().flagsMask() & ClassFile.ACC_FINAL);
        return CF.transformClass(model, (builder, element) -> {
            switch (element) {
                case MethodModel m when isStatic(m) && !m.methodName().equalsString("<clinit>") -> {
                    String name = m.methodName().stringValue();
                    String desc = m.methodType().stringValue();
                    if (kept.contains(name)) builder.with(m);
                    else if (identities.contains(name + desc)) builder.withMethodBody(m.methodName(), m.methodType(),
                            m.flags().flagsMask() & ~(ClassFile.ACC_NATIVE | ClassFile.ACC_SYNCHRONIZED),
                            code -> identity(code, m.methodTypeSymbol(), self, name));
                    else builder.withMethodBody(m.methodName(), m.methodType(),
                            m.flags().flagsMask() & ~(ClassFile.ACC_NATIVE | ClassFile.ACC_SYNCHRONIZED | ClassFile.ACC_ABSTRACT),
                            code -> raise(code, COUNTED, "raise", self + "#" + name + desc));
                }
                case MethodModel m -> { }
                case FieldModel f -> { }
                case Superclass s -> builder.withSuperclass(CD_Object);
                case Interfaces i -> { }
                case AccessFlags a -> builder.withFlags(flags);
                case InnerClassesAttribute a -> { }
                case NestHostAttribute a -> { }
                case NestMembersAttribute a -> { }
                case PermittedSubclassesAttribute a -> { }
                case RecordAttribute a -> { }
                case SignatureAttribute a -> { }
                case RuntimeVisibleAnnotationsAttribute a -> { }
                case RuntimeInvisibleAnnotationsAttribute a -> { }
                default -> builder.with(element);
            }
        });
    }

    /** {@code return arg0}, after checking the descriptor allows it (one reference in, the same type out). */
    private static void identity(CodeBuilder code, MethodTypeDesc type, String owner, String name) {
        if (type.parameterCount() < 1 || type.parameterType(0).isPrimitive()
                || !type.parameterType(0).equals(type.returnType())) {
            throw new IllegalStateException("identity member " + owner + "." + name + type.descriptorString() + " cannot return its first argument");
        }
        code.aload(0).areturn();
    }

    /** {@code throw Marker.method("text")}: no branch, so no stack map frame is needed. */
    private static void raise(CodeBuilder code, ClassDesc marker, String method, String text) {
        code.ldc(text).invokestatic(marker, method, RAISE).athrow();
    }

    /**
     * An EDGE class: the real name, fields and method signatures (so woven code links against it
     * exactly as against the real class), but its static initializer and every body throw
     * {@link IslandEdge}. The real initializer never runs.
     *
     * <p>The class can never initialize, so its supertypes only serve type checks. It keeps every
     * supertype {@code resolvable} accepts (internal names: the island loader can load it) and
     * drops the rest, the superclass becoming {@code Object}: island code cannot name a type its
     * loader cannot resolve, so no check it makes changes. A mod initializer's
     * {@code net.fabricmc.api.ModInitializer}, which the island does not see, is the usual case.
     */
    static byte[] edge(byte[] raw, Predicate<String> resolvable) {
        ClassModel model = CF.parse(raw);
        String binary = model.thisClass().asInternalName().replace('/', '.');
        boolean[] clinit = {false};
        return CF.transformClass(model, new java.lang.classfile.ClassTransform() {
            @Override
            public void accept(java.lang.classfile.ClassBuilder builder, ClassElement element) {
                if (element instanceof Superclass sup) {
                    builder.withSuperclass(resolvable.test(sup.superclassEntry().asInternalName())
                            ? sup.superclassEntry().asSymbol() : CD_Object);
                } else if (element instanceof Interfaces ifs) {
                    builder.withInterfaceSymbols(ifs.interfaces().stream()
                            .filter(i -> resolvable.test(i.asInternalName())).map(i -> i.asSymbol()).toList());
                } else if (element instanceof MethodModel m && m.code().isPresent()) {
                    if (m.methodName().equalsString("<clinit>")) clinit[0] = true;
                    builder.withMethod(m.methodName(), m.methodType(), m.flags().flagsMask(), mb -> {
                        for (var me : m) {
                            if (!(me instanceof CodeModel)) mb.with(me);
                        }
                        mb.withCode(code -> raise(code, EDGE, "reached", binary));
                    });
                } else {
                    builder.with(element);
                }
            }

            @Override
            public void atEnd(java.lang.classfile.ClassBuilder builder) {
                if (!clinit[0]) builder.withMethodBody("<clinit>", MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void),
                        ClassFile.ACC_STATIC, code -> raise(code, EDGE, "reached", binary));
            }
        });
    }

    /**
     * {@code woven} with the bodies of {@code methods} (name plus descriptor, to the label the
     * abort reports) replaced by a throw of {@link IslandEdge}: the island's handler edges
     * ({@link EdgeScan.HandlerEdge}). Signatures, other methods and the constant pool stay.
     */
    static byte[] abortMethods(byte[] woven, java.util.Map<String, String> methods) {
        if (methods.isEmpty()) return woven;
        ClassModel model = CF.parse(woven);
        return CF.transformClass(model, (builder, element) -> {
            String label = element instanceof MethodModel m && m.code().isPresent()
                    ? methods.get(m.methodName().stringValue() + m.methodType().stringValue()) : null;
            if (label == null) {
                builder.with(element);
                return;
            }
            MethodModel m = (MethodModel) element;
            builder.withMethod(m.methodName(), m.methodType(), m.flags().flagsMask(), mb -> {
                for (var me : m) {
                    if (!(me instanceof CodeModel)) mb.with(me);
                }
                mb.withCode(code -> raise(code, EDGE, "reached", label));
            });
        });
    }

    /**
     * A link-only stand-in for a game class outside the island, for a harness that has no shims
     * (the shim plays this role in a launch): real name, access flags, superclass and interfaces,
     * no members. Loading it, resolving a descriptor or a type check works; any call, field access
     * or allocation is a linkage error, never a silent answer.
     */
    static byte[] hollow(byte[] raw) {
        ClassModel model = CF.parse(raw);
        // An enum flag without the enum's members would make reflection misreport it.
        int flags = model.flags().flagsMask() & ~ClassFile.ACC_ENUM;
        return CF.build(model.thisClass().asSymbol(), builder -> {
            builder.withVersion(model.majorVersion(), model.minorVersion());
            builder.withFlags(flags);
            model.superclass().ifPresent(s -> builder.withSuperclass(s));
            builder.withInterfaces(model.interfaces());
        });
    }

    /** Every class {@code raw} names, in a class constant or a descriptor (internal names). */
    static java.util.Set<String> named(byte[] raw) {
        ClassModel model = CF.parse(raw);
        java.util.Set<String> out = new java.util.TreeSet<>();
        for (var entry : model.constantPool()) {
            switch (entry) {
                case java.lang.classfile.constantpool.ClassEntry c -> {
                    if (c.asInternalName().startsWith("[")) described(c.asInternalName(), out);
                    else out.add(c.asInternalName());
                }
                case java.lang.classfile.constantpool.NameAndTypeEntry t -> described(t.type().stringValue(), out);
                case java.lang.classfile.constantpool.MethodTypeEntry t -> described(t.descriptor().stringValue(), out);
                default -> { }
            }
        }
        for (var f : model.fields()) described(f.fieldType().stringValue(), out);
        for (var m : model.methods()) described(m.methodType().stringValue(), out);
        return out;
    }

    private static final java.util.regex.Pattern DESCRIBED = java.util.regex.Pattern.compile("L([^;]+);");

    private static void described(String descriptor, java.util.Set<String> out) {
        var m = DESCRIBED.matcher(descriptor);
        while (m.find()) out.add(m.group(1));
    }

    static boolean isStatic(MethodModel m) {
        return (m.flags().flagsMask() & ClassFile.ACC_STATIC) != 0;
    }

    /** Whether {@code raw} names a class of Decaf's runtime (its constant pool's class entries). */
    static String runtimeReference(byte[] raw) {
        for (var entry : CF.parse(raw).constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.ClassEntry c
                    && c.asInternalName().startsWith("decaf/rt/")) {
                return c.asInternalName();
            }
        }
        return null;
    }
}
