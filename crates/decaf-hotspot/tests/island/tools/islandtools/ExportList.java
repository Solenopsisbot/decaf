package islandtools;

import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Set;
import java.util.TreeSet;

/**
 * Harness tool (tests/island/README.md): which Mixins the real launch applied to each island
 * class, read from Mixin's debug export ({@code -Dmixin.debug.export=true}).
 *
 *   java ExportList.java <export class dir> <island classes file> <selected-superset.tsv>
 *
 * Prints {@code <class>\t<mixin,mixin,...>} per island class, in the classes file's order. A Mixin
 * counts as applied when a member of the woven class carries its {@code @MixinMerged}, or when the
 * woven class implements it (an interface Mixin, such as an accessor, is added to its target's
 * interfaces; superset column 2 names every Mixin class of the pack). A class the export lacks was
 * woven with no Mixin. Mechanical on purpose: S2 found that a hand-made Mixin list can miss one
 * while every value still matches.
 */
public class ExportList {
    private static final String MERGED = "Lorg/spongepowered/asm/mixin/transformer/meta/MixinMerged;";

    public static void main(String[] a) throws Exception {
        Path export = Path.of(a[0]);
        Set<String> mixinClasses = new TreeSet<>();
        for (String line : Files.readAllLines(Path.of(a[2]))) {
            if (line.startsWith("#") || line.isBlank()) continue;
            mixinClasses.add(line.split("\t")[1]);
        }
        StringBuilder out = new StringBuilder();
        for (String binary : Files.readAllLines(Path.of(a[1]))) {
            if (binary.isBlank()) continue;
            Path file = export.resolve(binary.replace('.', '/') + ".class");
            out.append(line(binary, Files.exists(file) ? Files.readAllBytes(file) : null, mixinClasses)).append('\n');
        }
        System.out.print(out);
    }

    /** One output line for class {@code binary} woven as {@code woven} (null: not exported, no Mixin). */
    public static String line(String binary, byte[] woven, Set<String> mixinClasses) {
        Set<String> applied = new TreeSet<>();
        if (woven != null) {
            ClassModel model = ClassFile.of().parse(woven);
            for (var m : model.methods()) m.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(v -> merged(v, applied));
            for (var f : model.fields()) f.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(v -> merged(v, applied));
            for (var i : model.interfaces()) {
                String name = i.asInternalName().replace('/', '.');
                if (mixinClasses.contains(name)) applied.add(name);
            }
        }
        return binary + "\t" + String.join(",", applied);
    }

    private static void merged(RuntimeVisibleAnnotationsAttribute visible, Set<String> applied) {
        for (var annotation : visible.annotations()) {
            if (!annotation.className().equalsString(MERGED)) continue;
            for (var element : annotation.elements()) {
                if (element.name().equalsString("mixin") && element.value() instanceof AnnotationValue.OfString s) {
                    applied.add(s.stringValue());
                }
            }
        }
    }
}
