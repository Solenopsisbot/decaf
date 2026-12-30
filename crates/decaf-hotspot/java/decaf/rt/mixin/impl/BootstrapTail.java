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
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.StackInstruction;
import java.lang.classfile.instruction.StoreInstruction;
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
 *
 * <p>{@link #plan(String, String, String[], Configs, Map, Function)} answers the same for the end of
 * any other static {@code ()V} method or static initializer of a game class
 * (docs/hotspot/mixin.md, "Callbacks inside the game's bootstrap"). Such a handler may do more
 * than call one method, as long as it uses the mods' own classes alone.
 */
final class BootstrapTail {
    private BootstrapTail() {}

    private static final ClassFile CF = ClassFile.of();
    static final String TARGET = "net.minecraft.server.Bootstrap";
    private static final String METHOD = "bootStrap";
    private static final String INITIALIZER = "<clinit>";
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
     * {@code BlockStateBaseMixin}, then calls its platform hook, which is empty on Fabric. So it
     * leaves every target alone but that Mixin's ({@link #spares}). The hook loader tries the
     * NeoForge one first: {@code ""} is a class that must be absent.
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
        return plan(TARGET, METHOD, rows, configs, mappers, plugins);
    }

    /**
     * {@link #plan(String[], Configs, Map, Function)} for the end of {@code method}, a static
     * {@code ()V} method or the static initializer of {@code target}. The compiler gives an
     * initializer one {@code return} (JLS 8.7), and every one of 26.3's has one, so {@code RETURN}
     * is its end too.
     */
    static List<Weaving.LaunchHook> plan(String target, String method, String[] rows, Configs configs,
            Map<String, IReferenceMapper> mappers, Function<String, String> plugins) {
        boolean initializer = method.equals(INITIALIZER);
        boolean tail = target.equals(TARGET) && method.equals(METHOD);
        List<Member> members = new ArrayList<>();
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (cells[0].equals("*")) return LaunchMain.unknown("the Mixin selection is not certain");
            if (cells[0].equals("?")) {
                if (cells[1].equals(target)) {
                    return LaunchMain.unknown("which Mixins apply to " + target + " is not certain");
                }
                continue;
            }
            boolean early = cells[1].equals("early") && LaunchMain.names(cells[3], target);
            if (!LaunchMain.names(cells[2], target) && !early) continue;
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
                } else if (!plugin.isEmpty() && !spares(plugin, target)) {
                    all = LaunchMain.first(all, plugin + " may edit " + target + " as it applies " + mixin);
                }
            }
            if (!LaunchMain.quietInitializer(model)) {
                all = LaunchMain.first(all, mixin + " initializes " + target);
            }
            for (MethodModel handled : model.methods()) {
                List<Annotation> annotations = LaunchMain.annotations(handled);
                List<Annotation> injectors = annotations.stream().filter(LaunchMain::injector).toList();
                if (injectors.isEmpty()) {
                    // A Mixin's own initializer is added to the target's, not put in its place.
                    if (!initializer && LaunchMain.replaces(handled, annotations, method, DESCRIPTOR)) {
                        all = LaunchMain.first(all, mixin + " replaces " + method);
                    }
                    continue;
                }
                Selects selects = Selects.NO;
                boolean end = false;
                for (Annotation injector : injectors) {
                    Selects one = LaunchMain.selects(injector, mixin, target, method, DESCRIPTOR, declaring, mappers);
                    if (one == Selects.NO) continue;
                    all = LaunchMain.first(all, diverts(mixin, method, handled, injector));
                    if (!atEnd(injector)) continue;
                    end = true;
                    selects = one;
                    if (LaunchMain.element(injector, "order") != null) {
                        all = LaunchMain.first(all, mixin + " orders its injector");
                    }
                }
                if (!end) continue;
                String handler = handled.methodName().stringValue();
                String why = stop;
                if (why == null && !member.known()) why = "whether it applies is not certain";
                if (why == null && injectors.size() > 1) why = "it has several injectors";
                if (why == null && declaring.size() != 1) why = "several configs list its Mixin";
                if (why == null) why = problem(target, method, mixin, model, handled, annotations, selects);
                String name = target + "$bootstrap$" + (tail ? "" : (initializer ? "clinit" : method) + "$") + hooks.size();
                hooks.add(new Weaving.LaunchHook(owner == null ? "" : owner.getKey(), mixin, handler,
                        handled.methodType().stringValue(), name, why == null ? LaunchMain.carrier(name, model, handled) : null, why));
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

    /**
     * Whether {@code mixin} may apply to {@code target}, a name read from its annotations, by the rows
     * of {@code Weaving.pluginDecisions}. {@code considered} are the targets Mixin itself read for the
     * Mixin, after its refmap: those it asked the config's plugin about and those it kept.
     *
     * <p>Only Mixin's own decision about this Mixin and this target says that it does not apply. A
     * target Mixin never considered was misread here (a refmap gives it another name), and its
     * absence from the settled targets says nothing.
     */
    static Weaving.Applies applies(String[] rows, String mixin, String target, Set<String> considered) {
        boolean settled = false;
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (cells[0].equals("*") || cells[0].equals("?") && cells[1].equals(target)) return Weaving.Applies.MAY;
            if (!cells[0].equals(mixin)) continue;
            if (cells[1].equals("0") || LaunchMain.names(cells[2], target)
                    || cells[1].equals("early") && LaunchMain.names(cells[3], target)) return Weaving.Applies.MAY;
            settled = true;
        }
        if (!settled) return Weaving.Applies.MAY;
        return considered.contains(target) ? Weaving.Applies.NO : Weaving.Applies.MISREAD;
    }

    /**
     * The callbacks of every Mixin that applies, or may, to a game class no mod provides
     * ({@code Weaving.selectedCallbacks}). The targets are those of {@code rows}, so they are Mixin's
     * own. An injector's methods are read as written and as every refmap of its configs maps them;
     * one nobody can read is {@code *}. {@code unread} gets why a Mixin could not be listed.
     */
    static List<Weaving.SelectedCallback> selected(String[] rows, Configs configs,
            Map<String, IReferenceMapper> mappers, Set<String> methods, List<String> unread) {
        List<Weaving.SelectedCallback> out = new ArrayList<>();
        Map<String, Boolean> game = new java.util.HashMap<>();
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (cells[0].equals("*") || cells[0].equals("?")) continue;
            String mixin = cells[0];
            Set<String> targets = new java.util.LinkedHashSet<>();
            for (int at = 2; at < cells.length; at++) {
                for (String target : cells[at].split(",")) {
                    String name = target.replace('/', '.');
                    if (name.startsWith("net.minecraft.") && game.computeIfAbsent(name,
                            type -> Service.owners.owner(type) != Weaving.MOD)) targets.add(name);
                }
            }
            if (targets.isEmpty()) {
                // Mixin applies it nowhere, or to other classes. Without any target it may be anywhere.
                // A config may list a Mixin that no jar has: Mixin logs it and goes on without it.
                if (cells[1].equals("0") && cells[2].equals("-")
                        && Service.supplied(mixin.replace('.', '/')) != null) {
                    unread.add(mixin + " has no readable target");
                }
                continue;
            }
            ClassModel model;
            try {
                model = CF.parse(Service.classBytes(mixin));
            } catch (Exception | LinkageError unreadable) {
                unread.add(mixin + " cannot be read");
                continue;
            }
            Set<String> declaring = configs.declaring(mixin);
            var owner = configs.auditMixins.get(mixin);
            String mod = owner == null ? "" : owner.getKey();
            for (MethodModel handled : model.methods()) {
                for (Annotation injector : LaunchMain.annotations(handled)) {
                    if (!LaunchMain.injector(injector)) continue;
                    Set<String> selectors = selectors(injector, mixin, declaring, mappers);
                    boolean tail = atTail(injector);
                    boolean isStatic = handled.flags().has(AccessFlag.STATIC);
                    for (String target : targets) {
                        for (String selector : selectors) {
                            int at = selector.indexOf('(');
                            String name = at < 0 ? selector : selector.substring(0, at);
                            if (!name.equals(INITIALIZER) && !name.equals("*") && !(tail && isStatic)
                                    && !methods.contains(target + "." + name)) continue;
                            out.add(new Weaving.SelectedCallback(target, name, at < 0 ? "" : selector.substring(at),
                                    mod, mixin, handled.methodName().stringValue(),
                                    handled.methodType().stringValue(), tail, isStatic));
                        }
                    }
                }
            }
        }
        return out;
    }

    /** The methods an injector selects, each a name and maybe a descriptor, or {@code *}. */
    private static Set<String> selectors(Annotation injector, String mixin, Set<String> declaring,
            Map<String, IReferenceMapper> mappers) {
        Set<String> out = new java.util.LinkedHashSet<>();
        List<AnnotationValue> methods = LaunchMain.values(LaunchMain.element(injector, "method"));
        if (methods.isEmpty() || LaunchMain.element(injector, "target") != null) out.add("*");
        for (AnnotationValue value : methods) {
            String raw = LaunchMain.text(value);
            out.add(selector(raw));
            for (String path : declaring) {
                IReferenceMapper mapper = mappers.get(path);
                out.add(selector(raw == null || mapper == null ? null : mapper.remap(mixin.replace('.', '/'), raw)));
            }
            if (declaring.isEmpty()) out.add("*");
        }
        return out;
    }

    /** One selector as a method name with the descriptor it names, if any; {@code *} for one that is no plain name. */
    private static String selector(String text) {
        if (text == null) return "*";
        String plain = text.startsWith("L") && text.indexOf(';') > 0 ? text.substring(text.indexOf(';') + 1) : text;
        int at = plain.indexOf('(');
        String name = at < 0 ? plain : plain.substring(0, at);
        String descriptor = at < 0 ? "" : plain.substring(at);
        // How often it must match does not change what it names.
        if (name.endsWith("*") || name.endsWith("+")) name = name.substring(0, name.length() - 1);
        else if (name.endsWith("}") && name.indexOf('{') > 0) name = name.substring(0, name.indexOf('{'));
        String known = Configs.selectorName(name);
        return known.equals("*") ? "*" : known + descriptor;
    }

    /** Whether an injection point of the injector is a {@code TAIL}, or may be one. */
    private static boolean atTail(Annotation injector) {
        for (AnnotationValue point : LaunchMain.values(LaunchMain.element(injector, "at"))) {
            if (!(point instanceof AnnotationValue.OfAnnotation at)) return true;
            String value = LaunchMain.text(LaunchMain.element(at.annotation(), "value"));
            if (value == null || value.equals("TAIL")) return true;
        }
        return false;
    }

    /** Whether the plugin leaves {@code target}'s bytes alone when Mixin applies to it. */
    private static boolean spares(String plugin, String target) {
        var empty = List.of(Opcode.RETURN);
        if (!PluginMethods.always(plugin, "preApply", LaunchMain.APPLY, empty)) return false;
        if (PluginMethods.always(plugin, "postApply", LaunchMain.APPLY, empty)) return true;
        Map<String, String> read = SPARING.get(plugin);
        if (read == null || target.equals("net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase")) {
            return false;
        }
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

    /** Why an injector into {@code into} may keep its end from being reached, or null. */
    private static String diverts(String mixin, String into, MethodModel method, Annotation injector) {
        String type = injector.className().stringValue();
        if (type.equals(LaunchMain.WRAP_METHOD)) return mixin + " wraps " + into;
        if (!Configs.INJECTORS.contains(type) && !type.startsWith(EXTRAS)) {
            return mixin + " uses an injector Decaf does not model";
        }
        AnnotationValue cancellable = LaunchMain.element(injector, "cancellable");
        boolean cancels = cancellable != null
                && !(cancellable instanceof AnnotationValue.OfBoolean flag && !flag.booleanValue());
        return cancels || cancellableParameter(method) ? mixin + " may cancel " + into : null;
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
    private static String problem(String target, String into, String mixin, ClassModel model, MethodModel method,
            List<Annotation> annotations, Selects selects) {
        boolean tail = target.equals(TARGET) && into.equals(METHOD);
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
                || !(LaunchMain.element(point.annotation(), "value") instanceof AnnotationValue.OfString at0)
                || !at0.stringValue().equals("TAIL")
                        && !(into.equals(INITIALIZER) && at0.stringValue().equals("RETURN"))) {
            return "it is not at TAIL alone";
        }
        if (model.flags().has(AccessFlag.INTERFACE) || !method.flags().has(AccessFlag.STATIC)
                || !method.methodType().equalsString(HANDLER) || method.code().isEmpty()) {
            return "its handler does not fit " + into;
        }
        if (!tail) {
            return usesModsAlone(method.code().get(), mixin) ? null
                    : "it uses more than static members and new objects of the mods";
        }
        return handsOver(method.code().get(), mixin) ? null
                : "it does more than call a static method of the mod";
    }

    /**
     * Whether the code runs straight through and uses the mods' own classes alone: not the merged
     * class, the callback, the game, or what tells the calling class. It is then the same code in
     * a class of its own.
     */
    private static boolean usesModsAlone(CodeModel code, String mixin) {
        if (!code.exceptionHandlers().isEmpty()) return false;
        List<Instruction> body = code.elementStream().filter(Instruction.class::isInstance)
                .map(Instruction.class::cast).toList();
        for (int at = 0; at < body.size(); at++) {
            boolean own = switch (body.get(at)) {
                case InvokeInstruction call -> LaunchMain.modClass(call.owner().asInternalName(), mixin);
                case FieldInstruction field -> LaunchMain.modClass(field.owner().asInternalName(), mixin);
                case NewObjectInstruction made -> LaunchMain.modClass(made.className().asInternalName(), mixin);
                // Slot 0 holds the callback until something else is stored there.
                case LoadInstruction load -> load.slot() != 0;
                case StoreInstruction store -> true;
                case StackInstruction stack -> true;
                case ConstantInstruction constant -> constant.constantValue() instanceof String
                        || constant.constantValue() instanceof Number
                        || constant.opcode() == Opcode.ACONST_NULL;
                case ReturnInstruction last -> last.opcode() == Opcode.RETURN && at == body.size() - 1;
                default -> false;
            };
            if (!own) return false;
        }
        return !body.isEmpty() && body.getLast().opcode() == Opcode.RETURN;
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
