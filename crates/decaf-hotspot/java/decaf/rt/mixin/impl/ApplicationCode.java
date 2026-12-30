package decaf.rt.mixin.impl;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationElement;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.Utf8Entry;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;

import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.Mixins;
import org.spongepowered.asm.mixin.injection.InjectionPoint;
import org.spongepowered.asm.mixin.injection.selectors.TargetSelector;
import org.spongepowered.asm.mixin.injection.struct.InjectionInfo;

/**
 * The code outside Mixin that it runs when it applies Mixins to a class (sponge-mixin 0.17.5), as
 * rows for {@link decaf.rt.mixin.Weaving#applicationCode}. One member stands for all that Mixin
 * calls of a type. The rows only say that such code exists: what it does is not read.
 */
final class ApplicationCode {
    private ApplicationCode() {}

    private static final String AT = "Lorg/spongepowered/asm/mixin/injection/At;";
    private static final String DEBUG = "Lorg/spongepowered/asm/mixin/Debug;";
    private static final String EXPORT = "org/spongepowered/asm/mixin/transformer/ext/extensions/"
            + "ExtensionClassExporter#export(Lorg/spongepowered/asm/mixin/MixinEnvironment;"
            + "Ljava/lang/String;ZLorg/objectweb/asm/tree/ClassNode;)V";
    /** How the row of a Mixin extension ends. */
    static final String EXTENSION =
            "#preApply(Lorg/spongepowered/asm/mixin/transformer/ext/ITargetClassContext;)V";
    private static final String FIND = "#find(Ljava/lang/String;Lorg/objectweb/asm/tree/InsnList;"
            + "Ljava/util/Collection;)Z";

    /** The hooks of a config's plugin, unless they always return at once. */
    static void plugin(Class<?> plugin, Set<String> rows) {
        if (own(plugin)) return;
        String owner = plugin.getName().replace('.', '/');
        for (String hook : List.of("preApply", "postApply")) {
            if (!PluginMethods.always(owner, hook, LaunchMain.APPLY, List.of(Opcode.RETURN))) {
                rows.add(owner + "#" + hook + LaunchMain.APPLY);
            }
        }
    }

    /** What is registered with Mixin itself. {@code game}: a selected Mixin targets a game class. */
    static void registered(List<Object> extensions, boolean game, Set<String> rows) throws ReflectiveOperationException {
        // Fabric API's Mixins are applied too, so these may run without a Mixin of a mod.
        for (Object extension : extensions) {
            rows.add(name(extension.getClass()) + EXTENSION);
        }
        for (String handler : Mixins.getErrorHandlerClasses()) {
            rows.add(handler.replace('.', '/') + "#onApplyError(Ljava/lang/String;Ljava/lang/Throwable;"
                    + "Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;"
                    + "Lorg/spongepowered/asm/mixin/extensibility/IMixinErrorHandler$ErrorAction;)"
                    + "Lorg/spongepowered/asm/mixin/extensibility/IMixinErrorHandler$ErrorAction;");
        }
        if (MixinEnvironment.getCurrentEnvironment().getOption(MixinEnvironment.Option.DEBUG_EXPORT)) rows.add(EXPORT);
        if (!game) return;
        for (Object entry : map(InjectionInfo.class, "registry").values()) {
            Class<?> type = (Class<?>) field(entry.getClass(), "injectorType").get(entry);
            if (!own(type)) rows.add(name(type) + "#prepare()V");
        }
        for (Object type : map(InjectionPoint.class, "types").values()) {
            if (!own((Class<?>) type)) rows.add(name((Class<?>) type) + FIND);
        }
        for (Object entry : map(TargetSelector.class, "dynamicSelectors").values()) {
            Class<?> type = (Class<?>) field(entry.getClass(), "type").get(entry);
            if (!own(type)) rows.add(name(type) + "#next()Lorg/spongepowered/asm/mixin/injection/selectors/ITargetSelector;");
        }
    }

    /**
     * What a Mixin itself names: an injection point by its class, which needs no registration, and
     * an export of the class it is applied to.
     */
    static void named(ClassModel mixin, Set<String> rows) {
        boolean any = false;
        for (var entry : mixin.constantPool()) {
            any |= entry instanceof Utf8Entry text && (text.equalsString(AT) || text.equalsString(DEBUG));
        }
        if (!any) return;
        List<Annotation> all = new ArrayList<>();
        mixin.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> all.addAll(a.annotations()));
        mixin.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> all.addAll(a.annotations()));
        for (var method : mixin.methods()) {
            method.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> all.addAll(a.annotations()));
            method.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> all.addAll(a.annotations()));
        }
        for (Annotation annotation : all) read(annotation, rows);
    }

    private static void read(Annotation annotation, Set<String> rows) {
        String type = annotation.className().stringValue();
        for (AnnotationElement element : annotation.elements()) {
            if (type.equals(DEBUG) && element.name().equalsString("export")
                    && !(element.value() instanceof AnnotationValue.OfBoolean export && !export.booleanValue())) {
                rows.add(EXPORT);
            }
            if (type.equals(AT) && element.name().equalsString("value")
                    && element.value() instanceof AnnotationValue.OfString value) {
                // InjectionPoint.findClass takes a name with a dot or a dollar as a class.
                for (String part : value.stringValue().split(":")) {
                    if (part.indexOf('.') >= 0 || part.indexOf('$') >= 0) rows.add(part.replace('.', '/') + FIND);
                }
            }
            read(element.value(), rows);
        }
    }

    private static void read(AnnotationValue value, Set<String> rows) {
        if (value instanceof AnnotationValue.OfAnnotation nested) read(nested.annotation(), rows);
        if (value instanceof AnnotationValue.OfArray array) array.values().forEach(v -> read(v, rows));
    }

    /** Mixin's and MixinExtras' own code, which only edits the class. */
    private static boolean own(Class<?> type) {
        return type.getClassLoader() == Mixins.class.getClassLoader();
    }

    private static String name(Class<?> type) {
        return type.getName().replace('.', '/');
    }

    private static Map<?, ?> map(Class<?> owner, String name) throws ReflectiveOperationException {
        return (Map<?, ?>) field(owner, name).get(null);
    }

    private static Field field(Class<?> owner, String name) throws ReflectiveOperationException {
        Field field = owner.getDeclaredField(name);
        field.setAccessible(true);
        return field;
    }
}
