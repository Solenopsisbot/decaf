package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationElement;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeModel;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.constant.ClassDesc;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Function;

import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import org.spongepowered.asm.mixin.refmap.IReferenceMapper;

/**
 * docs/hotspot/mixin.md, "The launch class's main": the {@code HEAD} hooks selected Mixins put
 * into the game's {@code main(String[])}, in the order the game runs them, and which of them
 * Decaf can run as they are.
 *
 * <p>The game's {@code main} never runs on Decaf, so its hooks do not either. One kind needs
 * nothing of {@code main}: a handler that only constructs mod objects and stores each in a static
 * field, for the mod's initializer to read later. {@link #plan} finds those from the mixin's
 * bytes, by shape and never by mod. It copies the handler's own code into a class of its own,
 * which the mod loader rewrites and defines as it does any mod class.
 *
 * <p>The hooks into one point run in Mixin's apply order ({@code MixinInfo.compareTo}), then in
 * their order in the class. A hook that Decaf cannot run, or cannot tell applies, stops every
 * later one: what it would have done first is not known. Whatever could run before all of them,
 * or change them, leaves them all.
 */
final class LaunchMain {
    private LaunchMain() {}

    private static final ClassFile CF = ClassFile.of();
    private static final String MAIN = "([Ljava/lang/String;)V";
    private static final String CALLBACK = "Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;";
    private static final Set<String> HANDLERS = Set.of("(" + CALLBACK + ")V", "([Ljava/lang/String;" + CALLBACK + ")V");
    static final String INJECT = "Lorg/spongepowered/asm/mixin/injection/Inject;";
    static final String CONSTANT = "Lorg/spongepowered/asm/mixin/injection/ModifyConstant;";
    private static final String OVERWRITE = "Lorg/spongepowered/asm/mixin/Overwrite;";
    private static final String SHADOW = "Lorg/spongepowered/asm/mixin/Shadow;";
    static final String WRAP_METHOD = "Lcom/llamalad7/mixinextras/injector/wrapmethod/WrapMethod;";
    /** Injection points that name an instruction, or leave the method. */
    private static final Set<String> INSIDE = Set.of(
            "INVOKE", "INVOKE_ASSIGN", "INVOKE_STRING", "FIELD", "NEW", "CONSTANT", "RETURN", "TAIL");
    static final String APPLY = "(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;Ljava/lang/String;"
            + "Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;)V";

    /** A mixin that may apply to the launch class; {@code known}: Mixin certainly applies it. */
    record Member(String mixin, boolean known, IMixinInfo info) {}

    /** Whether an injector selects the method read. */
    enum Selects { NO, MAYBE, EXACTLY }

    /**
     * The hooks into {@code target}'s {@code main}, in order. {@code rows} are the launch's
     * selection ({@code Weaving.pluginDecisions}); {@code plugins} answers a config's plugin
     * class ({@code ""}: none, null: not known).
     */
    static List<Weaving.LaunchHook> plan(String target, String[] rows, Configs configs,
            Map<String, IReferenceMapper> mappers, Function<String, String> plugins) {
        List<Member> members = new ArrayList<>();
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (cells[0].equals("*")) return unknown("the Mixin selection is not certain");
            if (cells[0].equals("?")) {
                if (cells[1].equals(target)) return unknown("which Mixins apply to " + target + " is not certain");
                continue;
            }
            boolean early = cells[1].equals("early") && names(cells[3], target);
            if (!names(cells[2], target) && !early) continue;
            IMixinInfo info = Decisions.info(cells[0]);
            // Without Mixin's own object its place in the order is not known.
            if (info == null) return unknown("Mixin did not prepare " + cells[0]);
            members.add(new Member(cells[0], !cells[1].equals("0") && !early, info));
        }
        members.sort((a, b) -> order(a.info, b.info));

        List<Weaving.LaunchHook> hooks = new ArrayList<>();
        String all = null;
        String stop = null;
        for (Member member : members) {
            ClassModel model;
            try {
                model = CF.parse(Service.classBytes(member.mixin));
            } catch (Exception | LinkageError unreadable) {
                return unknown(member.mixin + " cannot be read");
            }
            Set<String> declaring = configs.declaring(member.mixin);
            var owner = configs.auditMixins.get(member.mixin);
            if (declaring.isEmpty() || owner == null) all = first(all, member.mixin + ": its config is not known");
            for (String path : declaring) {
                String plugin = plugins.apply(path);
                if (plugin == null || mappers.get(path) == null) {
                    all = first(all, member.mixin + ": its config is not known");
                } else if (!plugin.isEmpty() && !(PluginMethods.always(plugin, "preApply", APPLY, List.of(Opcode.RETURN))
                        && PluginMethods.always(plugin, "postApply", APPLY, List.of(Opcode.RETURN)))) {
                    all = first(all, plugin + " may edit " + target + " as it applies " + member.mixin);
                }
            }
            if (!quietInitializer(model)) all = first(all, member.mixin + " initializes " + target);
            for (MethodModel method : model.methods()) {
                List<Annotation> annotations = annotations(method);
                List<Annotation> injectors = annotations.stream().filter(LaunchMain::injector).toList();
                if (injectors.isEmpty()) {
                    if (replaces(method, annotations, "main", MAIN)) all = first(all, member.mixin + " replaces main");
                    continue;
                }
                Selects selects = Selects.NO;
                boolean head = false;
                for (Annotation injector : injectors) {
                    Selects one = selects(injector, member.mixin, target, "main", MAIN, declaring, mappers);
                    if (one == Selects.NO || !atHead(injector)) continue;
                    head = true;
                    selects = one;
                    // Both run before, or out of, Mixin's apply order.
                    if (injector.className().equalsString(WRAP_METHOD)) all = first(all, member.mixin + " wraps main");
                    if (element(injector, "order") != null) all = first(all, member.mixin + " orders its injector");
                }
                if (!head) continue;
                String handler = method.methodName().stringValue();
                String why = stop;
                if (why == null && !member.known) why = "whether it applies is not certain";
                if (why == null && injectors.size() > 1) why = "it has several injectors";
                if (why == null && declaring.size() != 1) why = "several configs list its Mixin";
                if (why == null) why = problem(target, member.mixin, model, method, annotations, selects);
                String name = target + "$launch$" + hooks.size();
                hooks.add(new Weaving.LaunchHook(owner == null ? "" : owner.getKey(), member.mixin, handler,
                        method.methodType().stringValue(), name, why == null ? carrier(name, model, method) : null, why));
                if (why != null && stop == null) stop = "it runs after " + member.mixin + "#" + handler + ", which does not run";
            }
        }
        if (all != null) {
            String reason = all;
            hooks.replaceAll(hook -> hook.left(reason));
        }
        return hooks;
    }

    static List<Weaving.LaunchHook> unknown(String why) {
        return List.of(new Weaving.LaunchHook("", "*", "*", "", "", null, why));
    }

    static String first(String a, String b) {
        return a == null ? b : a;
    }

    static boolean names(String targets, String target) {
        for (String name : targets.split(",")) if (name.replace('/', '.').equals(target)) return true;
        return false;
    }

    /** Mixin's apply order: priority, then the order it prepared them in. */
    @SuppressWarnings("unchecked")
    static int order(IMixinInfo a, IMixinInfo b) {
        return ((Comparable<Object>) a).compareTo(b);
    }

    static List<Annotation> annotations(MethodModel method) {
        List<Annotation> out = new ArrayList<>();
        method.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> out.addAll(a.annotations()));
        method.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> out.addAll(a.annotations()));
        return out;
    }

    /** Mixin's and MixinExtras's injectors, and any other annotation with their members. */
    static boolean injector(Annotation annotation) {
        String type = annotation.className().stringValue();
        return Configs.INJECTORS.contains(type) || type.startsWith("Lcom/llamalad7/mixinextras/injector/")
                || element(annotation, "at") != null || element(annotation, "method") != null;
    }

    static AnnotationValue element(Annotation annotation, String name) {
        for (AnnotationElement element : annotation.elements()) {
            if (element.name().equalsString(name)) return element.value();
        }
        return null;
    }

    static List<AnnotationValue> values(AnnotationValue value) {
        return value == null ? List.of() : value instanceof AnnotationValue.OfArray array ? array.values() : List.of(value);
    }

    static String text(AnnotationValue value) {
        return value instanceof AnnotationValue.OfString text ? text.stringValue() : null;
    }

    /**
     * A method that becomes, or may become, the target's {@code name}. Injectors into a method
     * another mixin merged follow rules Decaf does not model.
     */
    static boolean replaces(MethodModel method, List<Annotation> annotations, String name, String descriptor) {
        for (Annotation annotation : annotations) {
            if (annotation.className().equalsString(SHADOW)) return false;
            if (annotation.className().equalsString(OVERWRITE) && element(annotation, "aliases") != null) return true;
        }
        return method.methodName().equalsString(name) && method.methodType().equalsString(descriptor);
    }

    /** What the mixin adds to the target's static initializer: nothing, or its own constants. */
    static boolean quietInitializer(ClassModel model) {
        for (MethodModel method : model.methods()) {
            if (!method.methodName().equalsString("<clinit>")) continue;
            for (var element : method.code().orElseThrow()) {
                if (!(element instanceof Instruction instruction)) continue;
                boolean quiet = switch (instruction) {
                    case java.lang.classfile.instruction.ConstantInstruction constant ->
                            constant.opcode() != Opcode.LDC && constant.opcode() != Opcode.LDC_W
                                    && constant.opcode() != Opcode.LDC2_W
                                    || constant.constantValue() instanceof String
                                    || constant.constantValue() instanceof Number;
                    case FieldInstruction field -> field.opcode() == Opcode.PUTSTATIC
                            && field.owner().asInternalName().equals(model.thisClass().asInternalName());
                    default -> instruction.opcode() == Opcode.RETURN;
                };
                if (!quiet) return false;
            }
        }
        return true;
    }

    /** Whether {@code injector} selects {@code target}'s {@code name} with {@code descriptor}. */
    static Selects selects(Annotation injector, String mixin, String target, String name, String descriptor,
            Set<String> declaring, Map<String, IReferenceMapper> mappers) {
        List<AnnotationValue> methods = values(element(injector, "method"));
        if (methods.isEmpty() || element(injector, "target") != null) return Selects.MAYBE;
        // The selectors as written and as each config's refmap maps them.
        Set<String> selectors = new LinkedHashSet<>();
        for (AnnotationValue value : methods) {
            String raw = text(value);
            if (raw == null) return Selects.MAYBE;
            selectors.add(raw);
            for (String path : declaring) {
                IReferenceMapper mapper = mappers.get(path);
                String mapped = mapper == null ? null : mapper.remap(mixin.replace('.', '/'), raw);
                if (mapped == null) return Selects.MAYBE;
                selectors.add(mapped);
            }
        }
        String owner = "L" + target.replace('.', '/') + ";";
        Set<String> exact = Set.of(name, name + descriptor, owner + name, owner + name + descriptor);
        if (selectors.size() == 1 && methods.size() == 1 && exact.contains(selectors.iterator().next())) {
            return Selects.EXACTLY;
        }
        for (String selector : selectors) {
            String selected = Configs.selectorName(selector);
            if (selected.equals("*") || selected.equals(name)) return Selects.MAYBE;
        }
        return Selects.NO;
    }

    /**
     * Whether the injector may put code where {@code HEAD} does, before the method's first node.
     * In 26.3 that is a label, so a point that names an instruction comes later, even the first
     * one ({@code SharedConstants.tryDetectVersion()}, then {@code new OptionParser()}, on both
     * sides). A shift back from either could reach the label.
     */
    private static boolean atHead(Annotation injector) {
        if (injector.className().equalsString(CONSTANT)) return false;
        List<AnnotationValue> points = values(element(injector, "at"));
        if (points.isEmpty()) return true;
        for (AnnotationValue point : points) {
            if (!(point instanceof AnnotationValue.OfAnnotation at)) return true;
            String value = text(element(at.annotation(), "value"));
            if (value == null || !INSIDE.contains(value) || element(at.annotation(), "by") != null) return true;
            var shift = element(at.annotation(), "shift");
            boolean before = shift != null
                    && !(shift instanceof AnnotationValue.OfEnum named && named.constantName().equalsString("AFTER"));
            if (!before) continue;
            String named = text(element(at.annotation(), "target"));
            if (named == null || !named.contains(";") || named.contains("tryDetectVersion")
                    || named.contains("joptsimple/OptionParser")) return true;
        }
        return false;
    }

    /** Why the hook is not one Decaf can run by itself, or null. */
    private static String problem(String target, String mixin, ClassModel model, MethodModel method,
            List<Annotation> annotations, Selects selects) {
        Annotation inject = annotations.getFirst();
        if (annotations.size() != 1 || !inject.className().equalsString(INJECT)
                || method.findAttribute(Attributes.runtimeVisibleParameterAnnotations()).isPresent()
                || method.findAttribute(Attributes.runtimeInvisibleParameterAnnotations()).isPresent()) {
            return "it is not a plain @Inject";
        }
        if (selects != Selects.EXACTLY || !only(inject, Set.of("method", "at", "remap"))) {
            return "its @Inject has a modifier Decaf does not model";
        }
        List<AnnotationValue> at = values(element(inject, "at"));
        if (at.size() != 1 || !(at.getFirst() instanceof AnnotationValue.OfAnnotation point)
                || !only(point.annotation(), Set.of("value", "remap"))
                || !"HEAD".equals(text(element(point.annotation(), "value")))) {
            return "it is not at HEAD alone";
        }
        if (model.flags().has(AccessFlag.INTERFACE) || !method.flags().has(AccessFlag.STATIC)
                || !HANDLERS.contains(method.methodType().stringValue()) || method.code().isEmpty()) {
            return "its handler does not fit main";
        }
        return publishes(method.code().get(), mixin) ? null
                : "it does more than store new mod objects in static fields";
    }

    static boolean only(Annotation annotation, Set<String> names) {
        return annotation.elements().stream().allMatch(e -> names.contains(e.name().stringValue()));
    }

    /**
     * Whether the code is {@code Y.f = new X();} any number of times, over the mods' own classes.
     * It then uses neither {@code main}'s arguments nor the callback, nor the merged class.
     */
    private static boolean publishes(CodeModel code, String mixin) {
        if (!code.exceptionHandlers().isEmpty()) return false;
        List<Instruction> body = code.elementStream().filter(Instruction.class::isInstance)
                .map(Instruction.class::cast).toList();
        int at = 0;
        for (; at + 4 < body.size(); at += 4) {
            if (!(body.get(at) instanceof NewObjectInstruction made && body.get(at + 1).opcode() == Opcode.DUP
                    && body.get(at + 2) instanceof InvokeInstruction init && init.opcode() == Opcode.INVOKESPECIAL
                    && init.name().equalsString("<init>") && init.type().equalsString("()V")
                    && init.owner().asInternalName().equals(made.className().asInternalName())
                    && body.get(at + 3) instanceof FieldInstruction field && field.opcode() == Opcode.PUTSTATIC
                    && modClass(made.className().asInternalName(), mixin)
                    && modClass(field.owner().asInternalName(), mixin))) return false;
        }
        return at == body.size() - 1 && body.get(at).opcode() == Opcode.RETURN;
    }

    static boolean modClass(String internal, String mixin) {
        String name = internal.replace('/', '.');
        return !internal.startsWith("[") && !name.equals(mixin) && !Configs.isGame(name)
                && Service.owners.owner(name) == Weaving.MOD;
    }

    /**
     * The handler, unchanged, in a class of its own beside {@code main}'s: the JVM checks its
     * accesses from there, as it does on the merged class.
     */
    static byte[] carrier(String name, ClassModel mixin, MethodModel handler) {
        return CF.build(ClassDesc.of(name), type -> type
                .withVersion(mixin.majorVersion(), mixin.minorVersion())
                .withFlags(AccessFlag.PUBLIC, AccessFlag.FINAL, AccessFlag.SUPER, AccessFlag.SYNTHETIC)
                .withMethod(handler.methodName(), handler.methodType(),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                        method -> method.transformCode(handler.code().get(), CodeTransform.ACCEPT_ALL)));
    }
}
