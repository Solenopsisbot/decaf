package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;
import decaf.rt.mixin.impl.LaunchMain.Member;
import decaf.rt.mixin.impl.LaunchMain.Selects;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.Function;

import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import org.spongepowered.asm.mixin.refmap.IReferenceMapper;

/**
 * docs/hotspot/mixin.md, "The end of the game's bootstrap": the hooks selected Mixins put at the
 * end of {@code Bootstrap.bootStrap()}, in the order the game runs them, and which of them Decaf
 * can run as they are.
 *
 * <p>The game's bootstrap never runs on Decaf. A handler at its {@code TAIL} whose whole body is
 * one call of a mod's own static {@code ()V} method uses neither {@code Bootstrap} nor the
 * callback, so it can run by itself once the point is reached. In 26.3 {@code bootStrap()} returns
 * early only when it already ran; the {@code TAIL} is its other, last {@code return}.
 *
 * <p>The interpreter's pass over the bootstrap counted every callback listed here, and every one
 * at an earlier point of the method, before the JVM started ({@code bootstrap_mixins.rs}). Those
 * counts, and the file epoch they set, stand: a hook run here starts after them, like the
 * entrypoints. Only what decides whether the end is reached, or in which order its own hooks run,
 * keeps a hook from running.
 */
final class BootstrapTail {
    private BootstrapTail() {}

    private static final ClassFile CF = ClassFile.of();
    static final String TARGET = "net.minecraft.server.Bootstrap";
    private static final String METHOD = "bootStrap";
    private static final String DESCRIPTOR = "()V";
    private static final String HANDLER = "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";
    private static final String EXTRAS = "Lcom/llamalad7/mixinextras/injector/";
    private static final String CANCELLABLE = "Lcom/llamalad7/mixinextras/sugar/Cancellable;";
    /** Injection points before the end of the method, with no shift. */
    private static final Set<String> EARLIER = Set.of(
            "HEAD", "INVOKE", "INVOKE_ASSIGN", "INVOKE_STRING", "FIELD", "NEW", "CONSTANT");
    /**
     * Plugins with a {@code postApply} that was read and leaves {@code Bootstrap} alone, by the
     * exact classes it runs. ModernFix 5.27.21's edits a class only for its own
     * {@code BlockStateBaseMixin}, then calls its platform hook, which is empty on Fabric. The hook
     * loader tries the NeoForge one first: {@code ""} is a class that must be absent.
     */
    private static final Map<String, Map<String, String>> SPARING = Map.of(
            "org.embeddedt.modernfix.core.ModernFixMixinPlugin", Map.of(
                    "org.embeddedt.modernfix.core.ModernFixMixinPlugin",
                    "06001ab49517d67716a3c6815475fb01c2b20bd48f0cc9dcf538096181f8cf12",
                    "org.embeddedt.modernfix.platform.ModernFixPlatformHooks",
                    "36d906c36bb18541d78be8edf91e888fe8a65dd678aee7506e3be993db5e7eec",
                    "org.embeddedt.modernfix.platform.PlatformHookLoader",
                    "5eba522e5c0f3f95af4e70a51202f28a5610576fd293f8024062c129500c8a9e",
                    "org.embeddedt.modernfix.platform.neoforge.ModernFixPlatformHooksImpl", "",
                    "org.embeddedt.modernfix.platform.fabric.ModernFixPlatformHooksImpl",
                    "4f1549a5d597c552ee1f9add097ed90bf8f220f81fb224d4b5e212b254656275"));

    /**
     * The hooks at the end of the bootstrap, in order. {@code rows} are the launch's selection
     * ({@code Weaving.pluginDecisions}); {@code plugins} answers a config's plugin class
     * ({@code ""}: none, null: not known).
     */
    static List<Weaving.LaunchHook> plan(String[] rows, Configs configs,
            Map<String, IReferenceMapper> mappers, Function<String, String> plugins) {
        List<Member> members = new ArrayList<>();
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (cells[0].equals("*")) return LaunchMain.unknown("the Mixin selection is not certain");
            if (cells[0].equals("?")) {
                if (cells[1].equals(TARGET)) {
                    return LaunchMain.unknown("which Mixins apply to " + TARGET + " is not certain");
                }
                continue;
            }
            boolean early = cells[1].equals("early") && LaunchMain.names(cells[3], TARGET);
            if (!LaunchMain.names(cells[2], TARGET) && !early) continue;
            IMixinInfo info = Decisions.info(cells[0]);
            // Without Mixin's own object its place in the order is not known.
            if (info == null) return LaunchMain.unknown("Mixin did not prepare " + cells[0]);
            members.add(new Member(cells[0], !cells[1].equals("0") && !early, info));
        }
        members.sort((a, b) -> LaunchMain.order(a.info(), b.info()));

        List<Weaving.LaunchHook> hooks = new ArrayList<>();
        String all = null;
        String stop = null;
        // A Mixin that may not apply is read like one that does: it may still end the method early.
        for (Member member : members) {
            String mixin = member.mixin();
            ClassModel model;
            try {
                model = CF.parse(Service.classBytes(mixin));
            } catch (Exception | LinkageError unreadable) {
                return LaunchMain.unknown(mixin + " cannot be read");
            }
            Set<String> declaring = configs.declaring(mixin);
            var owner = configs.auditMixins.get(mixin);
            if (declaring.isEmpty() || owner == null) {
                all = LaunchMain.first(all, mixin + ": its config is not known");
            }
            for (String path : declaring) {
                String plugin = plugins.apply(path);
                if (plugin == null || mappers.get(path) == null) {
                    all = LaunchMain.first(all, mixin + ": its config is not known");
                } else if (!plugin.isEmpty() && !spares(plugin)) {
                    all = LaunchMain.first(all, plugin + " may edit " + TARGET + " as it applies " + mixin);
                }
            }
            if (!LaunchMain.quietInitializer(model)) {
                all = LaunchMain.first(all, mixin + " initializes " + TARGET);
            }
            for (MethodModel method : model.methods()) {
                List<Annotation> annotations = LaunchMain.annotations(method);
                List<Annotation> injectors = annotations.stream().filter(LaunchMain::injector).toList();
                if (injectors.isEmpty()) {
                    if (LaunchMain.replaces(method, annotations, METHOD, DESCRIPTOR)) {
                        all = LaunchMain.first(all, mixin + " replaces " + METHOD);
                    }
                    continue;
                }
                Selects selects = Selects.NO;
                boolean end = false;
                for (Annotation injector : injectors) {
                    Selects one = LaunchMain.selects(injector, mixin, TARGET, METHOD, DESCRIPTOR, declaring, mappers);
                    if (one == Selects.NO) continue;
                    all = LaunchMain.first(all, diverts(mixin, method, injector));
                    if (!atEnd(injector)) continue;
                    end = true;
                    selects = one;
                    if (LaunchMain.element(injector, "order") != null) {
                        all = LaunchMain.first(all, mixin + " orders its injector");
                    }
                }
                if (!end) continue;
                String handler = method.methodName().stringValue();
                String why = stop;
                if (why == null && !member.known()) why = "whether it applies is not certain";
                if (why == null && injectors.size() > 1) why = "it has several injectors";
                if (why == null && declaring.size() != 1) why = "several configs list its Mixin";
                if (why == null) why = problem(mixin, model, method, annotations, selects);
                String name = TARGET + "$bootstrap$" + hooks.size();
                hooks.add(new Weaving.LaunchHook(owner == null ? "" : owner.getKey(), mixin, handler, name,
                        why == null ? LaunchMain.carrier(name, model, method) : null, why));
                if (why != null && stop == null) {
                    stop = "it runs after " + mixin + "#" + handler + ", which does not run";
                }
            }
        }
        if (all != null) {
            String reason = all;
            hooks.replaceAll(hook -> hook.left(reason));
        }
        return hooks;
    }

    /** Whether the plugin leaves {@code Bootstrap}'s bytes alone when Mixin applies to it. */
    private static boolean spares(String plugin) {
        var empty = List.of(Opcode.RETURN);
        if (!PluginMethods.always(plugin, "preApply", LaunchMain.APPLY, empty)) return false;
        if (PluginMethods.always(plugin, "postApply", LaunchMain.APPLY, empty)) return true;
        Map<String, String> read = SPARING.get(plugin);
        if (read == null) return false;
        for (var type : read.entrySet()) {
            try {
                if (type.getValue().isEmpty()) {
                    if (Service.owners.owner(type.getKey()) != Weaving.ABSENT) return false;
                    continue;
                }
                byte[] digest = Decisions.sha256(Service.classBytes(type.getKey()));
                if (!type.getValue().equals(java.util.HexFormat.of().formatHex(digest))) return false;
            } catch (Exception | LinkageError unreadable) {
                return false;
            }
        }
        return true;
    }

    /** Why an injector into {@code bootStrap} may keep its end from being reached, or null. */
    private static String diverts(String mixin, MethodModel method, Annotation injector) {
        String type = injector.className().stringValue();
        if (type.equals(LaunchMain.WRAP_METHOD)) return mixin + " wraps " + METHOD;
        if (!Configs.INJECTORS.contains(type) && !type.startsWith(EXTRAS)) {
            return mixin + " uses an injector Decaf does not model";
        }
        AnnotationValue cancellable = LaunchMain.element(injector, "cancellable");
        boolean cancels = cancellable != null
                && !(cancellable instanceof AnnotationValue.OfBoolean flag && !flag.booleanValue());
        return cancels || cancellableParameter(method) ? mixin + " may cancel " + METHOD : null;
    }

    private static boolean cancellableParameter(MethodModel method) {
        List<List<Annotation>> parameters = new ArrayList<>();
        method.findAttribute(Attributes.runtimeVisibleParameterAnnotations())
                .ifPresent(a -> parameters.addAll(a.parameterAnnotations()));
        method.findAttribute(Attributes.runtimeInvisibleParameterAnnotations())
                .ifPresent(a -> parameters.addAll(a.parameterAnnotations()));
        return parameters.stream().flatMap(List::stream).anyMatch(a -> a.className().equalsString(CANCELLABLE));
    }

    /** Whether the injector may put code where {@code TAIL} does, before the last {@code return}. */
    private static boolean atEnd(Annotation injector) {
        if (injector.className().equalsString(LaunchMain.CONSTANT)) return false;
        List<AnnotationValue> points = LaunchMain.values(LaunchMain.element(injector, "at"));
        if (points.isEmpty()) return true;
        for (AnnotationValue point : points) {
            if (!(point instanceof AnnotationValue.OfAnnotation at)) return true;
            String value = LaunchMain.text(LaunchMain.element(at.annotation(), "value"));
            if (value == null || !EARLIER.contains(value) || LaunchMain.element(at.annotation(), "by") != null
                    || LaunchMain.element(at.annotation(), "shift") != null) return true;
        }
        return false;
    }

    /** Why the hook is not one Decaf can run by itself, or null. */
    private static String problem(String mixin, ClassModel model, MethodModel method,
            List<Annotation> annotations, Selects selects) {
        Annotation inject = annotations.getFirst();
        if (annotations.size() != 1 || !inject.className().equalsString(LaunchMain.INJECT)
                || method.findAttribute(Attributes.runtimeVisibleParameterAnnotations()).isPresent()
                || method.findAttribute(Attributes.runtimeInvisibleParameterAnnotations()).isPresent()) {
            return "it is not a plain @Inject";
        }
        if (selects != Selects.EXACTLY || !LaunchMain.only(inject, Set.of("method", "at", "remap"))) {
            return "its @Inject has a modifier Decaf does not model";
        }
        List<AnnotationValue> at = LaunchMain.values(LaunchMain.element(inject, "at"));
        if (at.size() != 1 || !(at.getFirst() instanceof AnnotationValue.OfAnnotation point)
                || !LaunchMain.only(point.annotation(), Set.of("value", "remap"))
                || !"TAIL".equals(LaunchMain.text(LaunchMain.element(point.annotation(), "value")))) {
            return "it is not at TAIL alone";
        }
        if (model.flags().has(AccessFlag.INTERFACE) || !method.flags().has(AccessFlag.STATIC)
                || !method.methodType().equalsString(HANDLER) || method.code().isEmpty()) {
            return "its handler does not fit " + METHOD;
        }
        return handsOver(method.code().get(), mixin) ? null
                : "it does more than call a static method of the mod";
    }

    /** Whether the code is {@code X.m();} alone, over a mod's own class. */
    private static boolean handsOver(CodeModel code, String mixin) {
        if (!code.exceptionHandlers().isEmpty()) return false;
        List<Instruction> body = code.elementStream().filter(Instruction.class::isInstance)
                .map(Instruction.class::cast).toList();
        return body.size() == 2 && body.get(0) instanceof InvokeInstruction call
                && call.opcode() == Opcode.INVOKESTATIC && call.type().equalsString("()V")
                && LaunchMain.modClass(call.owner().asInternalName(), mixin)
                && body.get(1).opcode() == Opcode.RETURN;
    }
}
