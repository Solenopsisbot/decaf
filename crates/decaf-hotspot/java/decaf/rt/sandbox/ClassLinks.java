package decaf.rt.sandbox;

import java.lang.classfile.AccessFlags;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassHierarchyResolver.ClassHierarchyInfo;
import java.lang.classfile.ClassModel;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.classfile.constantpool.Utf8Entry;
import java.lang.reflect.AccessFlag;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.function.Function;
import java.util.regex.Pattern;

/**
 * What the JVM asks a class's loader for because of its class file, read without loading it. All
 * names are internal, and the JDK's {@code java/} classes are left out.
 *
 * <ul>
 * <li>{@link #parents}: loading the class loads them (JVMS 5.3.5, steps 3 and 4).
 * <li>{@link #asked}: linking it verifies it (JVMS 5.4.1), and an assignment to another type loads
 *     both to compare them (4.10.1.2, {@code isJavaAssignable}). HotSpot loads the target, and the
 *     source only when the target is no interface. The JDK has the same verifier in Java
 *     ({@link ClassFile#verify}), and what it asks its resolver for is what HotSpot asks the
 *     loader for: equal for all 22,968 library classes compared on JDK 25.0.4.1
 *     (docs/hotspot/mixin.md, "What a load stands for"). It leaves bridge methods out and HotSpot does
 *     not, so they lose that flag first.
 * <li>{@link #described} and {@link #named}: nothing resolves them unless code reflects on the
 *     class. The first are in descriptors of members that Decaf's copy has too, so the JVM loads
 *     them here as well when that happens. The second it may not.
 * </ul>
 *
 * Linking resolves nothing else in HotSpot: a constant is resolved when its instruction runs.
 */
public record ClassLinks(List<String> parents, Set<String> asked, Set<String> described, Set<String> named) {
    /** A class in a descriptor or a signature. */
    private static final Pattern TYPE = Pattern.compile("L([^;<>()\\[.:\\s]+)[;<]");

    /**
     * {@code real}: the class file that Knot defines. {@code here}: the one Decaf defines.
     * {@code find}: a class file by name, of any class {@code real} compares, or null. Answers null
     * when the file does not verify here, or not by these rules.
     */
    public static ClassLinks read(byte[] real, byte[] here, Function<String, byte[]> find) {
        try {
            ClassFile files = ClassFile.of();
            ClassModel model = files.parse(real);
            // Before 50 HotSpot infers types instead (JVMS 4.10.2), and merges load classes too.
            if (model.majorVersion() < ClassFile.JAVA_6_VERSION) return null;
            List<String> parents = parents(model);
            Set<String> asked = asked(files, model, find);
            if (asked == null) return null;
            Set<String> described = new LinkedHashSet<>();
            ClassModel ours = files.parse(here);
            if (!parents(ours).equals(parents)) return null;
            Set<String> same = members(ours);
            Set<String> named = outsideCode(model);
            for (String member : members(model)) if (same.contains(member)) types(member, described);
            String self = model.thisClass().asInternalName();
            for (Set<String> names : List.of(asked, described, named)) {
                names.remove(self);
                names.removeAll(parents);
                names.removeIf(name -> name.startsWith("java/"));
            }
            named.removeAll(described);
            return new ClassLinks(parents.stream().filter(name -> !name.startsWith("java/")).toList(), asked,
                    described, named);
        } catch (RuntimeException unreadable) {
            return null;
        }
    }

    /**
     * A class of the server's game jar, whose file no launch has: {@code here} is its shim, and
     * {@code listed} its line of {@code data/server-26.3-links.txt} (asked for, a tab, named), which
     * is only there for a class whose shim has its supertypes. Null: not known.
     */
    static ClassLinks listed(byte[] here, String listed) {
        if (listed == null) return null;
        String[] cells = listed.split("\t", -1);
        if (cells.length != 2) return null;
        try {
            ClassModel shim = ClassFile.of().parse(here);
            Set<String> described = new LinkedHashSet<>();
            for (String member : members(shim)) types(member, described);
            described.remove(shim.thisClass().asInternalName());
            described.removeIf(name -> name.startsWith("java/"));
            return new ClassLinks(parents(shim).stream().filter(name -> !name.startsWith("java/")).toList(),
                    names(cells[0]), described, names(cells[1]));
        } catch (RuntimeException unreadable) {
            return null;
        }
    }

    private static Set<String> names(String cell) {
        return cell.isEmpty() ? Set.of() : Set.of(cell.split(","));
    }

    public static List<String> parents(ClassModel model) {
        List<String> parents = new ArrayList<>();
        model.superclass().ifPresent(parent -> parents.add(parent.asInternalName()));
        for (ClassEntry parent : model.interfaces()) parents.add(parent.asInternalName());
        return parents;
    }

    private static Set<String> asked(ClassFile files, ClassModel model, Function<String, byte[]> find) {
        Set<String> asked = new LinkedHashSet<>();
        ClassHierarchyResolver hierarchy = type -> {
            String name = type.descriptorString();
            name = name.substring(1, name.length() - 1);
            asked.add(name);
            byte[] file = find.apply(name);
            if (file == null) return null;
            ClassModel found = files.parse(file);
            return found.flags().has(AccessFlag.INTERFACE) ? ClassHierarchyInfo.ofInterface()
                    : ClassHierarchyInfo.ofClass(found.superclass().map(ClassEntry::asSymbol).orElse(null));
        };
        byte[] all = files.transformClass(model, ClassTransform.transformingMethods((method, element) -> {
            if (element instanceof AccessFlags flags) method.withFlags(flags.flagsMask() & ~ClassFile.ACC_BRIDGE);
            else method.with(element);
        }));
        return ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(hierarchy)).verify(all).isEmpty() ? asked : null;
    }

    /** Each member as its descriptor, with all that decides which reflective list holds it. */
    private static Set<String> members(ClassModel model) {
        Set<String> members = new LinkedHashSet<>();
        for (var field : model.fields()) {
            members.add("F " + field.flags().has(AccessFlag.PUBLIC) + " " + field.fieldName().stringValue() + " "
                    + field.fieldType().stringValue());
        }
        for (var method : model.methods()) {
            members.add("M " + method.flags().has(AccessFlag.PUBLIC) + " " + method.methodName().stringValue() + " "
                    + method.methodType().stringValue());
        }
        return members;
    }

    private static void types(String text, Set<String> into) {
        var types = TYPE.matcher(text.substring(text.lastIndexOf(' ') + 1));
        while (types.find()) into.add(types.group(1));
    }

    /** Every class the file names but in code: members, signatures, annotations, nested classes. */
    private static Set<String> outsideCode(ClassModel model) {
        ClassFile files = ClassFile.of(ClassFile.ConstantPoolSharingOption.NEW_POOL);
        ClassModel bare = files.parse(files.transformClass(model, ClassTransform.transformingMethods(
                MethodTransform.dropping(element -> element instanceof CodeModel))));
        Set<String> names = new LinkedHashSet<>();
        for (var entry : bare.constantPool()) {
            if (entry instanceof ClassEntry type) {
                String name = type.asInternalName();
                if (name.startsWith("[")) types(name, names);
                else names.add(name);
            } else if (entry instanceof Utf8Entry text) {
                String value = text.stringValue();
                // A member class of a parameterized one: its name is not spelled out.
                if (value.contains(">.") && value.endsWith(";")) throw new IllegalArgumentException(value);
                var types = TYPE.matcher(value);
                while (types.find()) names.add(types.group(1));
            }
        }
        return names;
    }
}
