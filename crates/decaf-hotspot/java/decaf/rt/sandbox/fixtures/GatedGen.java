package decaf.rt.sandbox;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.module.ModuleFinder;
import java.lang.reflect.AccessFlag;
import java.net.URI;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.stream.Stream;

/**
 * H7 adversarial round (docs/hotspot/mixin.md, "Dispatch through a mod interface"): writes
 * {@code GatedMembers.java}, the (name, descriptor) pairs a call through a mod-declared
 * abstract or interface method could select on the JDK with a non-PASS {@link Policy} action.
 *
 * <p>Walks every class in the running JDK's {@code jrt:/} image without loading any. A JDK
 * type a mod can extend or implement is a public interface, or a public non-final class with
 * a public or protected constructor, neither sealed. For each such type it takes every
 * concrete, non-private instance method of the type and of all its supertypes (a public class
 * may inherit public methods from a package-private one) and asks {@code Policy.direct} about
 * the declaring class, which is the class {@code Boundary} asks about at run time.
 *
 * <p>Usage: {@code java -cp <runtime classes> decaf.rt.sandbox.GatedGen <out.java>} writes
 * the source; {@code ... GatedGen --check} exits 1 and lists the pairs the committed
 * {@link GatedMembers} misses on this JDK (the test runs this); {@code --list} prints the
 * pairs and {@code --why <name+desc>} the JDK classes that gate one. Regenerate on the JDK the
 * runtime ships with (25): another release has other members.
 */
public final class GatedGen {
    private record Type(String name, String superclass, List<String> interfaces, boolean extendable,
            List<String[]> concrete) {}

    public static void main(String[] args) throws IOException {
        // A mod (unnamed module) reaches only packages a system module exports to everyone.
        Set<String> exported = new HashSet<>();
        for (var module : ModuleFinder.ofSystem().findAll()) {
            module.descriptor().exports().stream().filter(e -> !e.isQualified())
                    .forEach(e -> exported.add(e.source().replace('.', '/')));
        }
        Map<String, Type> types = new HashMap<>();
        var jrt = FileSystems.getFileSystem(URI.create("jrt:/"));
        try (Stream<Path> files = Files.walk(jrt.getPath("/modules"))) {
            for (Path file : (Iterable<Path>) files::iterator) {
                if (!file.toString().endsWith(".class") || file.getFileName().toString().equals("module-info.class")) continue;
                ClassModel model = ClassFile.of().parse(Files.readAllBytes(file));
                String name = model.thisClass().asInternalName();
                if (!Policy.jdk(name)) continue;
                int slash = name.lastIndexOf('/');
                types.put(name, type(model, exported.contains(slash < 0 ? "" : name.substring(0, slash))));
            }
        }
        TreeMap<String, TreeSet<String>> gated = new TreeMap<>();
        Map<String, Boolean> visited = new HashMap<>();
        for (Type type : types.values()) {
            if (!type.extendable) continue;
            List<String> queue = new ArrayList<>(List.of(type.name));
            for (int i = 0; i < queue.size(); i++) {
                Type ancestor = types.get(queue.get(i));
                if (ancestor == null || visited.putIfAbsent(ancestor.name, true) != null) continue;
                if (ancestor.superclass != null) queue.add(ancestor.superclass);
                queue.addAll(ancestor.interfaces);
                for (String[] method : ancestor.concrete) {
                    if (Policy.direct(ancestor.name, method[0], method[1]) != Policy.Action.PASS) {
                        gated.computeIfAbsent(method[0], k -> new TreeSet<>()).add(method[1]);
                    }
                }
            }
        }
        if (args.length == 2 && args[0].equals("--why")) {
            for (Type type : types.values()) {
                for (String[] method : type.concrete) {
                    if ((method[0] + method[1]).equals(args[1]) && visited.containsKey(type.name) &&
                            Policy.direct(type.name, method[0], method[1]) != Policy.Action.PASS) {
                        System.out.println(type.name + " " + Policy.direct(type.name, method[0], method[1]));
                    }
                }
            }
            return;
        }
        if (args.length == 1 && args[0].equals("--list")) {
            gated.forEach((name, descs) -> descs.forEach(desc -> System.out.println(name + desc)));
            return;
        }
        if (args.length == 1 && args[0].equals("--check")) {
            int missing = 0;
            for (var entry : gated.entrySet()) {
                for (String desc : entry.getValue()) {
                    if (!GatedMembers.gated(entry.getKey(), desc)) {
                        System.out.println("missing " + entry.getKey() + desc);
                        missing++;
                    }
                }
            }
            int pairs = gated.values().stream().mapToInt(TreeSet::size).sum();
            System.out.println(pairs + " gated pairs on " + System.getProperty("java.runtime.version")
                    + ", " + missing + " missing");
            System.exit(missing == 0 ? 0 : 1);
        }
        Files.writeString(Path.of(args[0]), source(gated));
    }

    private static Type type(ClassModel model, boolean exported) {
        boolean isPublic = exported && model.flags().has(AccessFlag.PUBLIC);
        boolean isInterface = model.flags().has(AccessFlag.INTERFACE);
        boolean sealed = model.findAttribute(java.lang.classfile.Attributes.permittedSubclasses()).isPresent();
        boolean constructible = model.methods().stream().anyMatch(m -> m.methodName().equalsString("<init>") &&
                (m.flags().has(AccessFlag.PUBLIC) || m.flags().has(AccessFlag.PROTECTED)));
        boolean extendable = isPublic && !sealed && (isInterface ||
                !model.flags().has(AccessFlag.FINAL) && constructible);
        List<String[]> concrete = new ArrayList<>();
        model.methods().forEach(m -> {
            var flags = m.flags();
            if (flags.has(AccessFlag.STATIC) || flags.has(AccessFlag.PRIVATE) || flags.has(AccessFlag.ABSTRACT)
                    || m.methodName().stringValue().startsWith("<")) return;
            concrete.add(new String[] { m.methodName().stringValue(), m.methodType().stringValue() });
        });
        Optional<String> superclass = model.superclass().map(c -> c.asInternalName());
        return new Type(model.thisClass().asInternalName(), superclass.orElse(null),
                model.interfaces().stream().map(c -> c.asInternalName()).toList(), extendable, concrete);
    }

    /**
     * The pairs as a sorted table of {@link GatedMembers#hash} values, packed two chars per int
     * into string constants (each well under the class file's 64 KiB constant limit). A string
     * switch over every pair compiled to 867 KB; this is about 60 KB and builds one int array
     * on first use. A hash collision only links an ordinary call as a SELECT site, which then
     * runs it directly: slower, never wrong. {@code --list} prints the pairs themselves.
     */
    private static String source(TreeMap<String, TreeSet<String>> gated) {
        TreeSet<Integer> hashes = new TreeSet<>();
        gated.forEach((name, descs) -> descs.forEach(desc -> hashes.add(GatedMembers.hash(name, desc))));
        int pairs = gated.values().stream().mapToInt(TreeSet::size).sum();
        var out = new StringBuilder();
        out.append("package decaf.rt.sandbox;\n\n");
        out.append("import java.util.Arrays;\n\n");
        out.append("/**\n");
        out.append(" * GENERATED by fixtures/GatedGen.java on ").append(System.getProperty("java.runtime.version"))
                .append(": do not edit.\n");
        out.append(" * ").append(pairs).append(" pairs, ").append(gated.size()).append(" names, ")
                .append(hashes.size()).append(" distinct hashes.\n");
        out.append(" *\n");
        out.append(" * <p>H7 adversarial round (docs/hotspot/mixin.md): the (name, descriptor) pairs of concrete\n");
        out.append(" * JDK instance methods that a mod type can inherit and that {@link Policy#direct} does not\n");
        out.append(" * PASS. A call through a mod-declared abstract or interface method with one of these\n");
        out.append(" * pairs may select the JDK method, so {@link Rewrite} links it as a SELECT site. Print\n");
        out.append(" * the pairs with {@code java -cp <runtime classes> decaf.rt.sandbox.GatedGen --list}.\n");
        out.append(" */\n");
        out.append("final class GatedMembers {\n");
        out.append("    private GatedMembers() {}\n\n");
        out.append("    /** The generator and the lookup share this hash; both Strings cache theirs. */\n");
        out.append("    static int hash(String name, String desc) {\n");
        out.append("        return name.hashCode() * 31 + desc.hashCode();\n");
        out.append("    }\n\n");
        out.append("    static boolean gated(String name, String desc) {\n");
        out.append("        return Arrays.binarySearch(Table.HASHES, hash(name, desc)) >= 0;\n");
        out.append("    }\n\n");
        out.append("    /** A holder: a class that never meets a candidate call never builds the table. */\n");
        out.append("    private static final class Table {\n");
        out.append("        static final int[] HASHES = unpack(").append(hashes.size()).append(",\n");
        var chunk = new StringBuilder();
        int inChunk = 0;
        List<String> chunks = new ArrayList<>();
        for (int hash : hashes) {
            // 16 ints a line, joined with + (javac folds constant concatenation): readable diffs.
            if (inChunk > 0 && inChunk % 16 == 0) chunk.append("\" +\n                \"");
            chunk.append(literal((char) (hash >>> 16))).append(literal((char) hash));
            if (++inChunk == 4096) {
                chunks.add(chunk.toString());
                chunk.setLength(0);
                inChunk = 0;
            }
        }
        if (inChunk > 0) chunks.add(chunk.toString());
        for (int i = 0; i < chunks.size(); i++) {
            out.append("                \"").append(chunks.get(i)).append('"').append(i + 1 < chunks.size() ? ",\n" : ");\n");
        }
        out.append("\n");
        out.append("        private static int[] unpack(int size, String... parts) {\n");
        out.append("            int[] table = new int[size];\n");
        out.append("            int at = 0;\n");
        out.append("            for (String part : parts) {\n");
        out.append("                for (int i = 0; i < part.length(); i += 2) {\n");
        out.append("                    table[at++] = part.charAt(i) << 16 | part.charAt(i + 1);\n");
        out.append("                }\n");
        out.append("            }\n");
        out.append("            return table;\n");
        out.append("        }\n");
        out.append("    }\n");
        out.append("}\n");
        return out.toString();
    }

    /**
     * javac translates unicode escapes before it reads a literal, so a line break, quote or
     * backslash written as one would end or bend the string: those take their plain escapes.
     */
    private static String literal(char c) {
        return switch (c) {
            case '\n' -> "\\n";
            case '\r' -> "\\r";
            case '"' -> "\\\"";
            case '\\' -> "\\\\";
            default -> String.format("\\u%04x", (int) c);
        };
    }
}
