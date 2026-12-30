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
import java.util.Locale;
import java.util.Map;
import java.util.regex.Pattern;

/**
 * Static {@code @Accessor}s of {@code BeaconBlockEntity.BEACON_EFFECTS} and
 * {@code BeaconBlockEntity.VALID_EFFECTS} on any interface Mixin targeting
 * {@code BeaconBlockEntity}.
 *
 * <p>Mixin selects the interface and generates its real proxies, as for {@link StaticInvoker}. Each
 * proxy calls a synthetic method that Mixin would add to the target, which a parent shim cannot
 * acquire. Only that call is replaced, with the bridge call that keeps the tables
 * ({@code bridge/beacon_effects.rs}).
 *
 * <p>{@link #read} accepts an interface only when its sole {@code @Mixin} target is
 * {@code BeaconBlockEntity} and every method is a public static {@code @Accessor} of
 * {@code BEACON_EFFECTS} or {@code VALID_EFFECTS} with the exact descriptor (and {@code @Mutable}
 * on setters, since both fields are {@code final} in 26.3). Anything else stays filtered.
 */
record BeaconAccessor(Kind kind) {
    enum Kind {
        GET_EFFECTS(true, "()Ljava/util/List;"),
        SET_EFFECTS(false, "(Ljava/util/List;)V"),
        GET_VALID(true, "()Ljava/util/Set;"),
        SET_VALID(false, "(Ljava/util/Set;)V");

        final boolean getter;
        final String descriptor;

        Kind(boolean getter, String descriptor) {
            this.getter = getter;
            this.descriptor = descriptor;
        }
    }

    static final String TARGET = "net/minecraft/world/level/block/entity/BeaconBlockEntity";
    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/Mixin;";
    private static final String ACCESSOR = "Lorg/spongepowered/asm/mixin/gen/Accessor;";
    private static final String MUTABLE = "Lorg/spongepowered/asm/mixin/Mutable;";
    private static final Pattern IDENTIFIER = Pattern.compile("[A-Za-z_][A-Za-z0-9_]*");
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");

    /** Each beacon table accessor of {@code mixin} by {@link #key}, or an empty map if unsupported. */
    static Map<String, BeaconAccessor> read(ClassModel mixin) {
        int flags = mixin.flags().flagsMask();
        if ((flags & ClassFile.ACC_INTERFACE) == 0 || !mixin.interfaces().isEmpty()
                || !mixin.fields().isEmpty() || mixin.methods().isEmpty()) return Map.of();
        if (!TARGET.equals(target(mixin))) return Map.of();
        Map<String, BeaconAccessor> found = new HashMap<>();
        for (MethodModel method : mixin.methods()) {
            int access = method.flags().flagsMask();
            if ((access & ClassFile.ACC_STATIC) == 0 || (access & ClassFile.ACC_PUBLIC) == 0
                    || (access & ClassFile.ACC_SYNTHETIC) != 0) return Map.of();
            Kind kind = accessed(method);
            if (kind == null) return Map.of();
            String descriptor = method.methodType().stringValue();
            found.put(key(mixin.thisClass().asInternalName() + "#" + method.methodName().stringValue(), descriptor),
                    new BeaconAccessor(kind));
        }
        return found;
    }

    static String key(String source, String descriptor) {
        return source + descriptor;
    }

    static boolean proxyCall(InvokeInstruction call) {
        return call.opcode() == Opcode.INVOKESTATIC && call.owner().asInternalName().equals(TARGET)
                && call.name().stringValue().contains("_$md$");
    }

    /** Replace the proxy's {@code call} in {@code source} ({@code class#method}). False for any other call. */
    boolean emit(CodeBuilder code, InvokeInstruction call, String source, int siteOffset) {
        if (!proxyCall(call) || !call.type().equalsString(kind.descriptor)) return false;
        // A getter calls immediately. Each static setter first loads its one reference
        // argument from slot zero (aload_0), so the call begins one byte later.
        if (siteOffset != (kind.getter ? 0 : 1)) return false;
        switch (kind) {
            case GET_EFFECTS -> code.invokestatic(ClassDesc.ofInternalName(TARGET), "$decaf$get$BEACON_EFFECTS",
                    MethodTypeDesc.ofDescriptor("()Ljava/util/List;"));
            case SET_EFFECTS -> put(code, false, source);
            case GET_VALID -> code.invokestatic(BRIDGE, "validBeaconEffects",
                    MethodTypeDesc.ofDescriptor("()Ljava/lang/Object;"))
                    .checkcast(ClassDesc.of("java.util.Set"));
            case SET_VALID -> put(code, true, source);
        }
        return true;
    }

    private static void put(CodeBuilder code, boolean valid, String source) {
        code.loadConstant(valid ? 1 : 0).ldc(source).invokestatic(BRIDGE, "putBeaconEffects",
                MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;ZLjava/lang/String;)V"));
    }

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

    private static Kind accessed(MethodModel method) {
        var visible = method.findAttribute(Attributes.runtimeVisibleAnnotations());
        if (visible.isEmpty()) return null;
        var invisible = method.findAttribute(Attributes.runtimeInvisibleAnnotations());
        if (invisible.isPresent() && invisible.get().annotations().stream().anyMatch(BeaconAccessor::special)) {
            return null;
        }
        boolean accessor = false;
        boolean mutable = false;
        String field = "";
        for (Annotation annotation : visible.get().annotations()) {
            if (annotation.className().equalsString(MUTABLE)) {
                mutable = true;
                continue;
            }
            if (!annotation.className().equalsString(ACCESSOR)) {
                if (special(annotation)) return null;
                continue;
            }
            accessor = true;
            for (var element : annotation.elements()) {
                if (element.name().equalsString("value")) {
                    if (!(element.value() instanceof AnnotationValue.OfString text)) return null;
                    field = text.stringValue();
                } else if (!element.name().equalsString("remap")) {
                    return null;
                }
            }
        }
        if (!accessor) return null;
        String methodName = method.methodName().stringValue();
        if (field.isEmpty()) field = inflect(methodName);
        if (field == null || !IDENTIFIER.matcher(field).matches()) return null;
        String desc = method.methodType().stringValue();
        return switch (field + desc) {
            case "BEACON_EFFECTS()Ljava/util/List;" -> Kind.GET_EFFECTS;
            case "BEACON_EFFECTS(Ljava/util/List;)V" -> mutable ? Kind.SET_EFFECTS : null;
            case "VALID_EFFECTS()Ljava/util/Set;" -> Kind.GET_VALID;
            case "VALID_EFFECTS(Ljava/util/Set;)V" -> mutable ? Kind.SET_VALID : null;
            default -> null;
        };
    }

    private static String inflect(String accessor) {
        String rest = accessor.startsWith("get") || accessor.startsWith("set") ? accessor.substring(3)
                : accessor.startsWith("is") ? accessor.substring(2) : "";
        if (rest.isEmpty() || rest.charAt(0) < 'A' || rest.charAt(0) > 'Z') return null;
        if (rest.equals(rest.toUpperCase(Locale.ROOT))) return rest;
        return (char) (rest.charAt(0) + 32) + rest.substring(1);
    }

    private static boolean special(Annotation annotation) {
        String name = annotation.className().stringValue();
        return name.startsWith("Lorg/spongepowered/") || name.startsWith("Lcom/llamalad7/")
                || name.startsWith("Lnet/fabricmc/");
    }
}
