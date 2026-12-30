package decaf.rt.mixin.impl;

import decaf.rt.mixin.Weaving;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.FieldModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

import org.spongepowered.asm.mixin.refmap.IReferenceMapper;

/**
 * docs/hotspot/mixin.md, "Mods' code inside the game's bootstrap": what the selected Mixins merge
 * into the classes no mod provides. Decaf never weaves or runs those classes, so none of that code
 * runs, and the launch has to count what the game would have run of it.
 *
 * <p>Everything a Mixin adds is listed, whatever its annotation: an annotation this does not know
 * makes its method an injector or a plain method, never nothing. Left out is only what adds no code:
 * a {@code @Shadow}, an abstract method, an empty initializer, a field without a constant. The
 * handlers' own classes, and what the merged code calls, are not listed.
 */
final class MergedMembers {
    private MergedMembers() {}

    private static final ClassFile CF = ClassFile.of();
    private static final String MIXIN = "Lorg/spongepowered/asm/mixin/";
    private static final String SHADOW = MIXIN + "Shadow;";
    private static final String OVERWRITE = MIXIN + "Overwrite;";
    private static final String ACCESSOR = MIXIN + "gen/Accessor;";
    private static final String INVOKER = MIXIN + "gen/Invoker;";
    private static final String IMPLEMENTS = MIXIN + "Implements;";
    private static final String EXTRAS = "Lcom/llamalad7/mixinextras/injector/";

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
     * What each Mixin of {@code rows} merges into each of its targets that no mod provides. The targets
     * are those of the rows, so they are Mixin's own. {@code unread} gets why something could not be
     * listed.
     */
    static List<Weaving.MergedMember> list(String[] rows, Configs configs, Map<String, IReferenceMapper> mappers,
            String[] applicationCode, List<String> unread) {
        List<Weaving.MergedMember> out = new ArrayList<>();
        Map<String, Boolean> foreign = new HashMap<>();
        for (String row : rows) {
            String[] cells = row.split("\t", -1);
            if (cells[0].equals("*")) {
                unread.add("the Mixin selection is not certain");
                continue;
            }
            if (cells[0].equals("?")) {
                if (foreign(foreign, cells[1])) unread.add("which Mixins apply to " + cells[1] + " is not certain");
                continue;
            }
            String mixin = cells[0];
            Set<String> targets = new LinkedHashSet<>();
            for (int at = 2; at < cells.length; at++) {
                for (String target : cells[at].split(",")) {
                    String name = target.replace('/', '.');
                    if (foreign(foreign, name)) targets.add(name);
                }
            }
            if (targets.isEmpty()) {
                // Mixin applies it nowhere, or to classes of mods. Without any target it may be anywhere.
                // A config may list a Mixin that no jar has: Mixin logs it and goes on without it.
                if (cells[1].equals("0") && cells[2].equals("-")
                        && Service.supplied(mixin.replace('.', '/')) != null) {
                    unread.add(mixin + " has no readable target");
                }
                continue;
            }
            try {
                int before = out.size();
                byte[] own = Service.ofMod(mixin.replace('.', '/'));
                merge(out, CF.parse(own == null ? Service.classBytes(mixin) : own), mixin, targets, configs, mappers);
                if (own == null) {
                    // A shim's class file lacks members of the real one.
                    add(out, targets, "", mixin, "*", "", "unlisted");
                }
                if (out.size() == before && applicationCode.length > 0) {
                    var owner = configs.auditMixins.get(mixin);
                    String mod = owner == null ? "" : owner.getKey();
                    addApplicationCode(out, targets, mod, applicationCode[0]);
                }
            } catch (Exception | LinkageError unreadable) {
                unread.add(mixin + " cannot be read");
            }
        }
        return out;
    }

    /** Whether a Mixin into {@code target} goes into a class that Decaf does not weave and Knot does. */
    private static boolean foreign(Map<String, Boolean> known, String target) {
        return !target.isEmpty() && !target.equals("-") && known.computeIfAbsent(target,
                type -> Configs.knotTransforms(type) && Service.owners.owner(type) != Weaving.MOD);
    }

    private static void merge(List<Weaving.MergedMember> out, ClassModel model, String mixin, Set<String> targets,
            Configs configs, Map<String, IReferenceMapper> mappers) {
        Set<String> declaring = configs.declaring(mixin);
        var owner = configs.auditMixins.get(mixin);
        String mod = owner == null ? "" : owner.getKey();
        for (MethodModel method : model.methods()) {
            String name = method.methodName().stringValue();
            String descriptor = method.methodType().stringValue();
            List<Annotation> annotations = LaunchMain.annotations(method);
            List<Annotation> injectors = annotations.stream().filter(MergedMembers::injects).toList();
            if (injectors.isEmpty()) injectors = annotations.stream().filter(LaunchMain::injector).toList();
            for (Annotation injector : injectors) {
                String kind = simpleName(injector);
                for (String selector : selectors(injector, mixin, declaring, mappers)) {
                    int at = selector.indexOf('(');
                    String into = at < 0 ? selector : selector.substring(0, at);
                    String overload = at < 0 ? "" : selector.substring(at);
                    for (String target : targets) {
                        out.add(new Weaving.MergedMember(target, into, overload, mod, mixin, name, descriptor, kind));
                    }
                }
            }
            String kind = injectors.isEmpty() ? kind(model, method, name, annotations) : null;
            if (kind != null) add(out, targets, mod, mixin, name, descriptor, kind);
        }
        for (FieldModel field : model.fields()) {
            if (field.findAttribute(Attributes.constantValue()).isPresent() && !annotated(annotations(field), SHADOW)) {
                add(out, targets, mod, mixin, field.fieldName().stringValue(), field.fieldType().stringValue(), "field");
            }
        }
        // The target is given them, and its initialization runs theirs if they have code (JVMS 5.5).
        Set<String> interfaces = new LinkedHashSet<>();
        model.interfaces().forEach(type -> interfaces.add(type.asInternalName()));
        for (Annotation annotation : annotations(model)) {
            if (!annotation.className().equalsString(IMPLEMENTS)) continue;
            for (AnnotationValue value : LaunchMain.values(LaunchMain.element(annotation, "value"))) {
                if (value instanceof AnnotationValue.OfAnnotation one
                        && LaunchMain.element(one.annotation(), "iface") instanceof AnnotationValue.OfClass type) {
                    String text = type.className().stringValue();
                    interfaces.add(text.substring(1, text.length() - 1));
                }
            }
        }
        for (String type : interfaces) {
            String name = type.replace('/', '.');
            // B4 (inverted): only JDK/Knot-excluded interfaces are skipped; any other injected
            // interface (including net.minecraft.* interfaces) may carry defaults/Mixins or alter
            // bootstrap dispatch/instanceof.
            if (!Configs.knotTransforms(name)) continue;
            add(out, targets, mod, mixin, type, "", "interface");
        }
    }

    private static void add(List<Weaving.MergedMember> out, Set<String> targets, String mod, String mixin, String name,
            String descriptor, String kind) {
        for (String target : targets) {
            out.add(new Weaving.MergedMember(target, name, descriptor, mod, mixin, name, descriptor, kind));
        }
    }

    /** Code a plugin's preApply/postApply or a Mixin extension can add to a target without merged members. */
    private static void addApplicationCode(List<Weaving.MergedMember> out, Set<String> targets, String mod,
            String row) {
        String owner = "org.spongepowered.asm.mixin.transformer.ext.Extensions";
        String name = "preApply";
        String descriptor = "()V";
        int hash = row.indexOf('#');
        int lparen = hash >= 0 ? row.indexOf('(', hash + 1) : -1;
        if (hash > 0 && lparen > hash + 1) {
            owner = row.substring(0, hash).replace('/', '.');
            name = row.substring(hash + 1, lparen);
            descriptor = row.substring(lparen);
        }
        for (String target : targets) {
            out.add(new Weaving.MergedMember(target, "*", "", mod, owner, name, descriptor, "application code"));
        }
    }

    /** What a method without an injector adds to the target, or null for nothing. */
    private static String kind(ClassModel model, MethodModel method, String name, List<Annotation> annotations) {
        if (name.equals("<clinit>")) return onlyReturns(method, null) ? null : "static initializer";
        if (name.equals("<init>")) {
            String parent = model.superclass().map(type -> type.asInternalName()).orElse("");
            return onlyReturns(method, parent) ? null : "instance initializer";
        }
        if (annotated(annotations, ACCESSOR)) return "Accessor";
        if (annotated(annotations, INVOKER)) return "Invoker";
        if (annotated(annotations, SHADOW) || method.flags().has(AccessFlag.ABSTRACT)) return null;
        if (annotated(annotations, OVERWRITE)) return "Overwrite";
        return method.flags().has(AccessFlag.SYNTHETIC) && name.startsWith("lambda$") ? "lambda" : "method";
    }

    /**
     * Whether an initializer does nothing. Of a constructor Mixin takes what comes after the call of
     * the one of {@code parent}: the fields' initial values.
     */
    private static boolean onlyReturns(MethodModel method, String parent) {
        if (method.code().isEmpty()) return false;
        boolean after = parent == null;
        for (var element : method.code().get()) {
            if (!(element instanceof Instruction instruction)) continue;
            if (after) {
                if (instruction.opcode() != Opcode.RETURN) return false;
            } else {
                after = instruction instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKESPECIAL
                        && call.name().equalsString("<init>") && call.owner().asInternalName().equals(parent);
            }
        }
        return after;
    }

    /** Mixin's and MixinExtras's own injectors. The latter's {@code @Definition} names methods too, and is none. */
    private static boolean injects(Annotation annotation) {
        String type = annotation.className().stringValue();
        return Configs.INJECTORS.contains(type) || type.startsWith(EXTRAS);
    }

    private static boolean annotated(List<Annotation> annotations, String type) {
        return annotations.stream().anyMatch(annotation -> annotation.className().equalsString(type));
    }

    private static List<Annotation> annotations(java.lang.classfile.AttributedElement element) {
        List<Annotation> out = new ArrayList<>();
        element.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> out.addAll(a.annotations()));
        element.findAttribute(Attributes.runtimeInvisibleAnnotations()).ifPresent(a -> out.addAll(a.annotations()));
        return out;
    }

    private static String simpleName(Annotation annotation) {
        String type = annotation.className().stringValue();
        return type.substring(type.lastIndexOf('/') + 1, type.length() - 1);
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
}
