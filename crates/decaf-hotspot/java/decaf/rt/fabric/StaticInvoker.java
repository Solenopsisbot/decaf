package decaf.rt.fabric;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Pattern;

/**
 * One static {@code @Invoker} of an interface mixin whose game target is a parent shim. Mixin
 * selects the interface and generates its real proxy, so the class loads as on Fabric. The
 * proxy calls a synthetic method Mixin would add to the target, which a parent shim cannot
 * acquire. Only that call is replaced: it counts the game method the invoker names and
 * refuses. The host never ran the method, so the call must not return. The one exception is
 * {@code PoiTypes.registerBlockStates} (Balm, Friends and Foes), whose writes the bridge keeps
 * when it can ({@code Bridge.registerPoiStates}).
 *
 * <p>{@link #read} accepts an interface only when every method is such an invoker and the shim
 * declares each invoked method, static and with the same descriptor. Anything else stays
 * filtered (docs/hotspot/mixin.md, "Static invoker proxies").
 */
record StaticInvoker(String target, String name, String descriptor) {
    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/Mixin;";
    private static final String INVOKER = "Lorg/spongepowered/asm/mixin/gen/Invoker;";
    private static final Pattern IDENTIFIER = Pattern.compile("[A-Za-z_][A-Za-z0-9_]*");

    /** Opens the declaration of a parent shim by internal name, or answers null. */
    interface Shims {
        ClassModel open(String internal);
    }

    /** Each invoker of {@code mixin} by {@link #key}, or an empty map if any part is unsupported. */
    static Map<String, StaticInvoker> read(ClassModel mixin, Shims shims) {
        int flags = mixin.flags().flagsMask();
        if ((flags & ClassFile.ACC_INTERFACE) == 0 || !mixin.interfaces().isEmpty()
                || !mixin.fields().isEmpty() || mixin.methods().isEmpty()) return Map.of();
        String target = target(mixin);
        ClassModel shim = target == null ? null : shims.open(target);
        if (shim == null) return Map.of();
        Map<String, StaticInvoker> found = new HashMap<>();
        for (MethodModel method : mixin.methods()) {
            int access = method.flags().flagsMask();
            if ((access & ClassFile.ACC_STATIC) == 0 || (access & ClassFile.ACC_PUBLIC) == 0) return Map.of();
            String name = invoked(method);
            String descriptor = method.methodType().stringValue();
            if (name == null || !declares(shim, name, descriptor)) return Map.of();
            found.put(key(mixin.thisClass().asInternalName() + "#" + method.methodName().stringValue(), descriptor),
                    new StaticInvoker(target, name, descriptor));
        }
        return found;
    }

    static String key(String source, String descriptor) {
        return source + descriptor;
    }

    /**
     * Whether {@code call} has the shape of Mixin's generated proxy call. MethodMapper names the
     * synthetic target {@code <mod>$<method>_$md$<session>$<index>}.
     */
    static boolean proxyCall(InvokeInstruction call) {
        return call.opcode() == Opcode.INVOKESTATIC && call.name().stringValue().contains("_$md$");
    }

    private boolean poiStates() {
        return target.equals("net/minecraft/world/entity/ai/village/poi/PoiTypes")
                && name.equals("registerBlockStates")
                && descriptor.equals("(Lnet/minecraft/core/Holder;Ljava/util/Set;)V");
    }

    void emit(CodeBuilder code, String source) {
        if (poiStates()) {
            // Takes the two operands the replaced call would have, and returns void as it does.
            code.ldc(source).invokestatic(ClassDesc.of("decaf.rt.Bridge"), "registerPoiStates",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/String;)V"));
            return;
        }
        // The arguments are already evaluated, as on Fabric. Nothing after the call may run.
        code.ldc(target).ldc(name).ldc(descriptor).ldc(source)
                .invokestatic(ClassDesc.of("decaf.rt.Bridge"), "countAndRefuse",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;"
                                + "Ljava/lang/String;)Ldecaf/rt/Refused;"))
                .athrow();
    }

    private static boolean declares(ClassModel shim, String name, String descriptor) {
        for (MethodModel method : shim.methods()) {
            if (method.methodName().equalsString(name) && method.methodType().equalsString(descriptor)) {
                int access = method.flags().flagsMask();
                return (access & ClassFile.ACC_STATIC) != 0 && (access & ClassFile.ACC_SYNTHETIC) == 0;
            }
        }
        return false;
    }

    /** The one class {@code @Mixin} names, or null. Any other Mixin or loader annotation is unsupported. */
    private static String target(ClassModel mixin) {
        List<Annotation> all = new ArrayList<>();
        mixin.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> all.addAll(a.annotations()));
        mixin.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> all.addAll(a.annotations()));
        String target = null;
        for (Annotation annotation : all) {
            if (!annotation.className().equalsString(MIXIN)) {
                if (special(annotation)) return null;
                continue;
            }
            for (var element : annotation.elements()) {
                if (!(element.value() instanceof AnnotationValue.OfArray array)) continue;
                for (AnnotationValue value : array.values()) {
                    if (target != null) return null;
                    if (value instanceof AnnotationValue.OfClass type) {
                        String name = type.className().stringValue();
                        if (!name.startsWith("L") || !name.endsWith(";")) return null;
                        target = name.substring(1, name.length() - 1);
                    } else if (value instanceof AnnotationValue.OfString text) {
                        target = text.stringValue().replace('.', '/');
                    } else {
                        return null;
                    }
                }
            }
        }
        return target;
    }

    /** The method {@code @Invoker} names, by Mixin's own rule, or null for anything but a plain method name. */
    private static String invoked(MethodModel method) {
        // Mixin's coprocessor reads visible annotations only.
        var visible = method.findAttribute(Attributes.runtimeVisibleAnnotations());
        if (visible.isEmpty()) return null;
        var invisible = method.findAttribute(Attributes.runtimeInvisibleAnnotations());
        if (invisible.isPresent() && invisible.get().annotations().stream().anyMatch(StaticInvoker::special)) return null;
        boolean invoker = false;
        String name = "";
        for (Annotation annotation : visible.get().annotations()) {
            if (!annotation.className().equalsString(INVOKER)) {
                if (special(annotation)) return null;
                continue;
            }
            invoker = true;
            for (var element : annotation.elements()) {
                if (element.name().equalsString("value")) {
                    if (!(element.value() instanceof AnnotationValue.OfString text)) return null;
                    name = text.stringValue();
                } else if (!element.name().equalsString("remap")) {
                    return null;
                }
            }
        }
        if (!invoker) return null;
        if (name.isEmpty()) name = inflect(method.methodName().stringValue());
        // A constructor, a selector with an owner or descriptor and a compiler-made name all stay out.
        return name != null && IDENTIFIER.matcher(name).matches() ? name : null;
    }

    /** AccessorInfo.AccessorName: {@code callFoo} is {@code foo}, and {@code callFOO} is {@code FOO}. */
    private static String inflect(String accessor) {
        String rest = accessor.startsWith("invoke") ? accessor.substring(6)
                : accessor.startsWith("call") ? accessor.substring(4) : "";
        if (rest.isEmpty() || rest.charAt(0) < 'A' || rest.charAt(0) > 'Z') return null;
        if (rest.equals(rest.toUpperCase(java.util.Locale.ROOT))) return rest;
        return (char) (rest.charAt(0) + 32) + rest.substring(1);
    }

    private static boolean special(Annotation annotation) {
        String name = annotation.className().stringValue();
        return name.startsWith("Lorg/spongepowered/") || name.startsWith("Lcom/llamalad7/")
                || name.startsWith("Lnet/fabricmc/");
    }
}
