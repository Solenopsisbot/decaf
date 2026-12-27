package decaf.rt.sandbox;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attribute;
import java.lang.classfile.AttributedElement;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.FieldModel;
import java.lang.classfile.MethodModel;
import java.lang.classfile.TypeAnnotation;
import java.lang.classfile.attribute.AnnotationDefaultAttribute;
import java.lang.classfile.attribute.EnclosingMethodAttribute;
import java.lang.classfile.attribute.ExceptionsAttribute;
import java.lang.classfile.attribute.InnerClassesAttribute;
import java.lang.classfile.attribute.NestHostAttribute;
import java.lang.classfile.attribute.NestMembersAttribute;
import java.lang.classfile.attribute.PermittedSubclassesAttribute;
import java.lang.classfile.attribute.RecordAttribute;
import java.lang.classfile.attribute.RecordComponentInfo;
import java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeInvisibleParameterAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeInvisibleTypeAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeVisibleParameterAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeVisibleTypeAnnotationsAttribute;
import java.lang.classfile.attribute.SignatureAttribute;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.NewMultiArrayInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicConstantDesc;
import java.lang.constant.MethodTypeDesc;
import java.nio.charset.StandardCharsets;
import java.util.List;

/**
 * calls-r4 ruling 1 (docs/hotspot/sandbox.md, "Guava StandardSystemProperty"): the static half
 * of "mod code never gets Guava's {@code StandardSystemProperty} class or a constant of it".
 *
 * <p>{@link Rewrite} counts every member call and static field read on the class and refuses
 * every class constant ({@link #constant}). Everything else in a mod class file that names the
 * type is a door reflection opens with no call to gate: a field, method, parameter or record
 * component declared with the type ({@code getDeclaredField("x").getType()},
 * {@code getGenericReturnType()}), an annotation's class value, an exception or inner-class
 * entry, a bootstrap argument (a {@code LambdaMetafactory} {@code MethodType}, an
 * {@code EnumDesc}), a call or field reference of another owner whose descriptor names it (the
 * callee or field holder is itself such a declaration), or an {@code anewarray}
 * ({@code new StandardSystemProperty[0].getClass().getComponentType()}). {@link #declared}
 * finds the first one and {@code Rewrite.validate} refuses the class. Allowed, because they hand
 * over nothing: {@code checkcast}/{@code instanceof}, an {@code invokedynamic} to
 * {@code StringConcatFactory} (a JDK bootstrap; the operand came from a gated site), and the
 * attributes reflection never reads ({@code StackMapTable}, local variable tables, code type
 * annotations). No realpack jar names the class.
 */
final class StandardSystemPropertyScan {
    private static final byte[] NEEDLE = "StandardSystemProperty".getBytes(StandardCharsets.US_ASCII);
    private static final String OWNER = LibraryPolicy.STANDARD_SYSTEM_PROPERTY;

    private StandardSystemPropertyScan() {}

    /** Whether the raw class file contains the type's simple name at all (a cheap pre-check). */
    static boolean mayMention(byte[] bytes) {
        outer:
        for (int i = 0, n = bytes.length - NEEDLE.length; i <= n; i++) {
            for (int j = 0; j < NEEDLE.length; j++) {
                if (bytes[i + j] != NEEDLE[j]) continue outer;
            }
            return true;
        }
        return false;
    }

    /** A loadable constant that is the class, one of its array classes, or a MethodType naming it. */
    static boolean constant(ConstantDesc value) {
        return value instanceof ClassDesc c && mentions(c.descriptorString())
                || value instanceof MethodTypeDesc m && mentions(m.descriptorString());
    }

    /** Where {@code model} names the type outside the sites Rewrite gates, or null. */
    static String declared(ClassModel model) {
        if (model.superclass().map(c -> mentions(c)).orElse(false)) return "superclass";
        for (ClassEntry i : model.interfaces()) if (mentions(i)) return "interface";
        String where = attributes(model, "class");
        if (where != null) return where;
        for (FieldModel f : model.fields()) {
            String at = "field " + f.fieldName().stringValue();
            if (mentions(f.fieldType().stringValue())) return at;
            where = attributes(f, at);
            if (where != null) return where;
        }
        for (MethodModel m : model.methods()) {
            String at = "method " + m.methodName().stringValue() + m.methodType().stringValue();
            if (mentions(m.methodType().stringValue())) return at;
            where = attributes(m, at);
            if (where != null) return where;
            if (m.code().isEmpty()) continue;
            for (CodeElement e : m.code().get()) {
                where = instruction(e);
                if (where != null) return at + ": " + where;
            }
        }
        return null;
    }

    private static String instruction(CodeElement e) {
        return switch (e) {
            // Gated at the site: Rewrite counts these (every member and static field counts).
            case FieldInstruction f when f.owner().asInternalName().equals(OWNER) -> null;
            case InvokeInstruction i when i.owner().asInternalName().equals(OWNER) -> null;
            case FieldInstruction f -> mentions(f.owner()) || mentions(f.type().stringValue())
                    ? "field reference " + f.owner().asInternalName() + "#" + f.name().stringValue() : null;
            case InvokeInstruction i -> mentions(i.owner()) || mentions(i.type().stringValue())
                    ? "call " + i.owner().asInternalName() + "#" + i.name().stringValue() + i.type().stringValue()
                    : null;
            case InvokeDynamicInstruction i -> {
                boolean concat = i.bootstrapMethod().owner().descriptorString()
                        .equals("Ljava/lang/invoke/StringConcatFactory;");
                if (!concat && mentions(i.typeSymbol().descriptorString())) yield "invokedynamic " + i.name();
                if (mentions(i.bootstrapMethod())) yield "bootstrap " + i.name();
                for (ConstantDesc arg : i.bootstrapArgs()) {
                    if (mentions(arg)) yield "bootstrap argument of " + i.name();
                }
                yield null;
            }
            case NewReferenceArrayInstruction a -> mentions(a.componentType()) ? "anewarray" : null;
            case NewMultiArrayInstruction a -> mentions(a.arrayType()) ? "multianewarray" : null;
            default -> null;
        };
    }

    /** The attributes reflection reads: signatures, annotations, exceptions, nesting, records. */
    private static String attributes(AttributedElement element, String at) {
        for (Attribute<?> a : element.attributes()) {
            boolean hit = switch (a) {
                case SignatureAttribute s -> mentions(s.signature().stringValue());
                case RuntimeVisibleAnnotationsAttribute r -> annotations(r.annotations());
                case RuntimeInvisibleAnnotationsAttribute r -> annotations(r.annotations());
                case RuntimeVisibleParameterAnnotationsAttribute r ->
                        r.parameterAnnotations().stream().anyMatch(StandardSystemPropertyScan::annotations);
                case RuntimeInvisibleParameterAnnotationsAttribute r ->
                        r.parameterAnnotations().stream().anyMatch(StandardSystemPropertyScan::annotations);
                case RuntimeVisibleTypeAnnotationsAttribute r ->
                        r.annotations().stream().map(TypeAnnotation::annotation).anyMatch(StandardSystemPropertyScan::annotation);
                case RuntimeInvisibleTypeAnnotationsAttribute r ->
                        r.annotations().stream().map(TypeAnnotation::annotation).anyMatch(StandardSystemPropertyScan::annotation);
                case AnnotationDefaultAttribute d -> value(d.defaultValue());
                case ExceptionsAttribute x -> x.exceptions().stream().anyMatch(StandardSystemPropertyScan::mentions);
                case EnclosingMethodAttribute m -> mentions(m.enclosingClass())
                        || m.enclosingMethodType().map(t -> mentions(t.stringValue())).orElse(false);
                case InnerClassesAttribute c -> c.classes().stream().anyMatch(info -> mentions(info.innerClass())
                        || info.outerClass().map(StandardSystemPropertyScan::mentions).orElse(false));
                case NestHostAttribute h -> mentions(h.nestHost());
                case NestMembersAttribute m -> m.nestMembers().stream().anyMatch(StandardSystemPropertyScan::mentions);
                case PermittedSubclassesAttribute p ->
                        p.permittedSubclasses().stream().anyMatch(StandardSystemPropertyScan::mentions);
                case RecordAttribute r -> r.components().stream().anyMatch(StandardSystemPropertyScan::component);
                default -> false;
            };
            if (hit) return at + " " + a.attributeName().stringValue();
        }
        return null;
    }

    private static boolean component(RecordComponentInfo c) {
        return mentions(c.descriptor().stringValue()) || attributes(c, "") != null;
    }

    private static boolean annotations(List<Annotation> list) {
        return list.stream().anyMatch(StandardSystemPropertyScan::annotation);
    }

    private static boolean annotation(Annotation a) {
        if (mentions(a.className().stringValue())) return true;
        return a.elements().stream().anyMatch(e -> value(e.value()));
    }

    private static boolean value(AnnotationValue v) {
        return switch (v) {
            case AnnotationValue.OfClass c -> mentions(c.className().stringValue());
            case AnnotationValue.OfEnum e -> mentions(e.className().stringValue());
            case AnnotationValue.OfAnnotation a -> annotation(a.annotation());
            case AnnotationValue.OfArray a -> a.values().stream().anyMatch(StandardSystemPropertyScan::value);
            default -> false;
        };
    }

    private static boolean mentions(ConstantDesc desc) {
        return switch (desc) {
            case ClassDesc c -> mentions(c.descriptorString());
            case MethodTypeDesc m -> mentions(m.descriptorString());
            case DirectMethodHandleDesc h -> mentions(h.owner().descriptorString()) || mentions(h.lookupDescriptor());
            case DynamicConstantDesc<?> d -> mentions(d.constantType().descriptorString()) || mentions(d.bootstrapMethod())
                    || d.bootstrapArgsList().stream().anyMatch(StandardSystemPropertyScan::mentions);
            default -> false;
        };
    }

    private static boolean mentions(ClassEntry entry) {
        return mentions(entry.asInternalName());
    }

    private static boolean mentions(String text) {
        return LibraryPolicy.standardSystemProperty(text);
    }
}
