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
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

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
 * <p>H7 adversarial round 2: the parent's library jars, given with {@code --lib <jar>}, join
 * the walk (a mod can extend {@code AbstractExecutionThreadService} as it extends
 * {@code Thread}), and a second table holds the JDK interface members an extendable JDK class
 * selects to a gated member ({@link #interfacePairs}).
 *
 * <p>Usage: {@code java -cp <runtime classes> decaf.rt.sandbox.GatedGen <out.java> --lib <jar>...}
 * writes the source; {@code ... GatedGen --check --lib <jar>...} exits 1 unless the committed
 * {@link GatedMembers} holds exactly the pairs this JDK and these jars produce: it lists the pairs
 * the table misses, and the hashes it holds that nothing produces any more (a stale table, as
 * {@code LibraryGen --check} also fails on); the test runs this. {@code --list} prints
 * the pairs and {@code --why <name+desc>} the classes that gate one. Regenerate on the JDK the
 * runtime ships with (25) and the library jars of {@code scripts/fetch_inputs.sh}: another
 * release has other members.
 */
public final class GatedGen {
    private record Type(String name, String superclass, List<String> interfaces, boolean extendable,
            List<String[]> concrete, List<String[]> declared, List<String> constructors) {}

    public static void main(String[] args) throws IOException {
        String mode = null, why = null;
        List<String> libs = new ArrayList<>();
        for (int i = 0; i < args.length; i++) {
            if (args[i].equals("--lib")) libs.add(args[++i]);
            else if (args[i].equals("--why")) { mode = "--why"; why = args[++i]; }
            else mode = args[i];
        }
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
        // H7 adversarial round 2: the parent's libraries, whose classes a mod can extend too.
        for (String lib : libs) {
            try (var zip = new ZipInputStream(Files.newInputStream(Path.of(lib)))) {
                for (ZipEntry e; (e = zip.getNextEntry()) != null; ) {
                    if (!e.getName().endsWith(".class") || e.getName().startsWith("META-INF/")
                            || e.getName().endsWith("module-info.class")) continue;
                    ClassModel model = ClassFile.of().parse(zip.readAllBytes());
                    String name = model.thisClass().asInternalName();
                    if (LibraryPolicy.library(name)) types.putIfAbsent(name, type(model, true));
                }
            }
        }
        TreeMap<String, TreeSet<String>> gated = new TreeMap<>();
        Map<String, Boolean> visited = new HashMap<>();
        for (Type type : types.values()) {
            if (!type.extendable) continue;
            // A library class no mod can build adds nothing: a mod subclass's super() call
            // refuses (netty's and Mixin's internals, whose constructors count or refuse).
            // (An extendable class has a public or protected constructor; an interface none.)
            if (LibraryPolicy.library(type.name) && !type.constructors.isEmpty() && !buildable(type)) continue;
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
        TreeMap<String, String> interfaces = interfacePairs(types);
        if ("--why".equals(mode)) {
            for (Type type : types.values()) {
                for (String[] method : type.concrete) {
                    if ((method[0] + method[1]).equals(why) && visited.containsKey(type.name) &&
                            Policy.direct(type.name, method[0], method[1]) != Policy.Action.PASS) {
                        System.out.println(type.name + " " + Policy.direct(type.name, method[0], method[1]));
                    }
                }
            }
            for (var entry : interfaces.entrySet()) {
                if (entry.getKey().endsWith("#" + why)) System.out.println(entry.getKey() + " selects " + entry.getValue());
            }
            return;
        }
        if ("--list".equals(mode)) {
            gated.forEach((name, descs) -> descs.forEach(desc -> System.out.println(name + desc)));
            interfaces.forEach((pair, reason) -> System.out.println("interface " + pair + " selects " + reason));
            return;
        }
        if ("--check".equals(mode)) {
            int missing = 0, stale = 0;
            for (var entry : gated.entrySet()) {
                for (String desc : entry.getValue()) {
                    if (!GatedMembers.gated(entry.getKey(), desc)) {
                        System.out.println("missing " + entry.getKey() + desc);
                        missing++;
                    }
                }
            }
            for (String pair : interfaces.keySet()) {
                int hash = pair.indexOf('#'), paren = pair.indexOf('(');
                if (!GatedMembers.interfaceSelects(pair.substring(0, hash), pair.substring(hash + 1, paren),
                        pair.substring(paren))) {
                    System.out.println("missing interface " + pair);
                    missing++;
                }
            }
            // The other direction: the committed table stores hashes only, so a stale entry is
            // named by its hash. Both tables are compared as sets, so a JDK update's header text
            // (java.runtime.version) alone never fails the check.
            stale += stale("", committed("HASHES"), hashes(gated));
            stale += stale("interface ", committed("INTERFACES"), interfaceHashes(interfaces));
            int pairs = gated.values().stream().mapToInt(TreeSet::size).sum();
            System.out.println(pairs + " gated pairs and " + interfaces.size() + " interface pairs on "
                    + System.getProperty("java.runtime.version") + " with " + libs.size() + " library jars, "
                    + missing + " missing, " + stale + " stale");
            System.exit(missing == 0 && stale == 0 ? 0 : 1);
        }
        Files.writeString(Path.of(mode), source(gated, interfaces, libs.size()));
    }

    /**
     * H7 adversarial round 2 (item 3): the JDK interface members Policy passes that an
     * extendable JDK class implementing the interface selects to a gated member. A call site
     * whose owner is the JDK interface links PASS ({@code Rewrite} decides JDK owners by the
     * symbolic owner), so {@code Future f = new RecursiveTask<>() {...}; f.get(300, ms)} blocked
     * for real while {@code task.get(300, ms)} counted. Those sites become SELECT. Keyed
     * {@code interface#name+desc}, valued with the class and member the JVM selects.
     */
    private static TreeMap<String, String> interfacePairs(Map<String, Type> types) {
        TreeMap<String, String> result = new TreeMap<>();
        for (Type type : types.values()) {
            // Only a class a mod can subclass and build yields a receiver no gated call made (a
            // JMX list whose constructors refuse never does). Rewrite refuses every constructor
            // call but PASS and INIT, so a COUNT constructor (Mixin's shaded libraries) is no
            // way in either.
            if (!type.extendable || !buildable(type)) continue;
            Set<String> seen = new HashSet<>();
            List<String> queue = new ArrayList<>();
            for (String t = type.name; t != null && types.containsKey(t); t = types.get(t).superclass) {
                queue.addAll(types.get(t).interfaces);
            }
            for (int i = 0; i < queue.size(); i++) {
                Type iface = types.get(queue.get(i));
                if (iface == null || !seen.add(iface.name)) continue;
                queue.addAll(iface.interfaces);
                if (!Policy.jdk(iface.name)) continue;
                for (String[] method : iface.declared) {
                    if (Policy.direct(iface.name, method[0], method[1]) != Policy.Action.PASS) continue;
                    String selected = select(types, type.name, method[0], method[1]);
                    if (selected != null && Policy.direct(selected, method[0], method[1]) != Policy.Action.PASS) {
                        result.putIfAbsent(iface.name + "#" + method[0] + method[1], type.name + " -> " + selected
                                + " " + Policy.direct(selected, method[0], method[1]));
                    }
                }
            }
        }
        return result;
    }

    /**
     * The declaring class of the method the JVM selects for {@code name desc} on an instance
     * of {@code owner} (JVMS 5.4.6), or null for an abstract one: the class chain first, then
     * the one non-abstract maximally specific superinterface method (any, if several).
     */
    private static String select(Map<String, Type> types, String owner, String name, String desc) {
        List<String> interfaces = new ArrayList<>();
        for (String t = owner; t != null && types.containsKey(t); t = types.get(t).superclass) {
            Type type = types.get(t);
            if (has(type.declared, name, desc)) return has(type.concrete, name, desc) ? t : null;
            interfaces.addAll(type.interfaces);
        }
        List<String> candidates = new ArrayList<>();
        Set<String> seen = new HashSet<>();
        for (int i = 0; i < interfaces.size(); i++) {
            Type iface = types.get(interfaces.get(i));
            if (iface == null || !seen.add(iface.name)) continue;
            if (has(iface.declared, name, desc)) candidates.add(iface.name);
            interfaces.addAll(iface.interfaces);
        }
        for (String candidate : candidates) {
            boolean shadowed = candidates.stream().anyMatch(other -> !other.equals(candidate)
                    && extendsInterface(types, other, candidate));
            if (!shadowed && has(types.get(candidate).concrete, name, desc)) return candidate;
        }
        return null;
    }

    private static boolean extendsInterface(Map<String, Type> types, String sub, String sup) {
        Type type = types.get(sub);
        if (type == null) return false;
        for (String parent : type.interfaces) {
            if (parent.equals(sup) || extendsInterface(types, parent, sup)) return true;
        }
        return false;
    }

    private static boolean has(List<String[]> methods, String name, String desc) {
        for (String[] m : methods) if (m[0].equals(name) && m[1].equals(desc)) return true;
        return false;
    }

    /**
     * Whether a mod can build an instance of class {@code type} or of a subclass: it has a
     * public or protected constructor that {@code Rewrite} lets run (every constructor call
     * but PASS and INIT refuses). An interface has none.
     */
    private static boolean buildable(Type type) {
        // The rewrite refuses their constructors as super(...) (Rewrite.refuseSuper).
        if (type.name.equals("java/net/ServerSocket") || type.name.equals("java/security/SecureRandom")
                || type.name.equals("java/net/DatagramSocket")) return false;
        return type.constructors.stream().anyMatch(desc -> {
            Policy.Action action = Policy.direct(type.name, "<init>", desc);
            return action == Policy.Action.PASS || action == Policy.Action.INIT;
        });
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
        List<String[]> declared = new ArrayList<>();
        List<String> constructors = new ArrayList<>();
        model.methods().forEach(m -> {
            var flags = m.flags();
            if (m.methodName().equalsString("<init>") && (flags.has(AccessFlag.PUBLIC) || flags.has(AccessFlag.PROTECTED))) {
                constructors.add(m.methodType().stringValue());
            }
            if (flags.has(AccessFlag.STATIC) || flags.has(AccessFlag.PRIVATE)
                    || m.methodName().stringValue().startsWith("<")) return;
            String[] member = { m.methodName().stringValue(), m.methodType().stringValue() };
            declared.add(member);
            if (!flags.has(AccessFlag.ABSTRACT)) concrete.add(member);
        });
        Optional<String> superclass = model.superclass().map(c -> c.asInternalName());
        return new Type(model.thisClass().asInternalName(), superclass.orElse(null),
                model.interfaces().stream().map(c -> c.asInternalName()).toList(), extendable, concrete, declared,
                constructors);
    }

    /**
     * The pairs as a sorted table of {@link GatedMembers#hash} values, packed two chars per int
     * into string constants (each well under the class file's 64 KiB constant limit). A string
     * switch over every pair compiled to 867 KB; this is about 60 KB and builds one int array
     * on first use. A hash collision only links an ordinary call as a SELECT site, which then
     * runs it directly: slower, never wrong. {@code --list} prints the pairs themselves.
     */
    /** The hashes {@link GatedMembers#gated} looks up, one per (name, descriptor) pair. */
    private static TreeSet<Integer> hashes(TreeMap<String, TreeSet<String>> gated) {
        TreeSet<Integer> hashes = new TreeSet<>();
        gated.forEach((name, descs) -> descs.forEach(desc -> hashes.add(GatedMembers.hash(name, desc))));
        return hashes;
    }

    /** The hashes {@link GatedMembers#interfaceSelects} looks up, one per {@code interface#name+desc}. */
    private static TreeSet<Integer> interfaceHashes(TreeMap<String, String> interfaces) {
        TreeSet<Integer> hashes = new TreeSet<>();
        for (String pair : interfaces.keySet()) {
            int hash = pair.indexOf('#'), paren = pair.indexOf('(');
            hashes.add(GatedMembers.hash(pair.substring(0, hash), pair.substring(hash + 1, paren), pair.substring(paren)));
        }
        return hashes;
    }

    /**
     * One table of the committed {@link GatedMembers} ({@code HASHES} or {@code INTERFACES}),
     * read from its private holder: the generator is the only reader, so the runtime class keeps
     * no accessor a mod could look for.
     */
    private static int[] committed(String table) {
        try {
            var field = Class.forName("decaf.rt.sandbox.GatedMembers$Table").getDeclaredField(table);
            field.setAccessible(true);
            return (int[]) field.get(null);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException("GatedMembers." + table, e);
        }
    }

    /** Prints and counts each committed hash that {@code produced} lacks. */
    private static int stale(String kind, int[] committed, TreeSet<Integer> produced) {
        int stale = 0;
        for (int hash : committed) {
            if (!produced.contains(hash)) {
                System.out.printf("stale %shash 0x%08x (in GatedMembers, produced by nothing)%n", kind, hash);
                stale++;
            }
        }
        return stale;
    }

    private static String source(TreeMap<String, TreeSet<String>> gated, TreeMap<String, String> interfaces, int libs) {
        TreeSet<Integer> hashes = hashes(gated);
        TreeSet<Integer> interfaceHashes = interfaceHashes(interfaces);
        int pairs = gated.values().stream().mapToInt(TreeSet::size).sum();
        var out = new StringBuilder();
        out.append("package decaf.rt.sandbox;\n\n");
        out.append("import java.util.Arrays;\n\n");
        out.append("/**\n");
        out.append(" * GENERATED by fixtures/GatedGen.java on ").append(System.getProperty("java.runtime.version"))
                .append(" with ").append(libs).append(" library jars: do not edit.\n");
        out.append(" * ").append(pairs).append(" pairs, ").append(gated.size()).append(" names, ")
                .append(hashes.size()).append(" distinct hashes; ").append(interfaces.size())
                .append(" interface members.\n");
        out.append(" *\n");
        out.append(" * <p>H7 adversarial rounds (docs/hotspot/mixin.md): the (name, descriptor) pairs of concrete\n");
        out.append(" * JDK and parent-library instance methods that a mod type can inherit and that\n");
        out.append(" * {@link Policy#direct} does not PASS. A call through a mod-declared abstract or interface\n");
        out.append(" * method with one of these pairs may select such a method, so {@link Rewrite} links it as a\n");
        out.append(" * SELECT site. {@link #interfaceSelects} holds the JDK interface members Policy passes that\n");
        out.append(" * an extendable JDK class selects to a gated member ({@code Future#get} on a\n");
        out.append(" * {@code ForkJoinTask}). Print both with\n");
        out.append(" * {@code java -cp <runtime classes> decaf.rt.sandbox.GatedGen --list --lib <jar>...}.\n");
        out.append(" */\n");
        out.append("final class GatedMembers {\n");
        out.append("    private GatedMembers() {}\n\n");
        out.append("    /** The generator and the lookup share this hash; both Strings cache theirs. */\n");
        out.append("    static int hash(String name, String desc) {\n");
        out.append("        return name.hashCode() * 31 + desc.hashCode();\n");
        out.append("    }\n\n");
        out.append("    static int hash(String owner, String name, String desc) {\n");
        out.append("        return owner.hashCode() * 961 + hash(name, desc);\n");
        out.append("    }\n\n");
        out.append("    static boolean gated(String name, String desc) {\n");
        out.append("        return Arrays.binarySearch(Table.HASHES, hash(name, desc)) >= 0;\n");
        out.append("    }\n\n");
        out.append("    /** Whether a call on the JDK interface {@code owner} may select a gated JDK member. */\n");
        out.append("    static boolean interfaceSelects(String owner, String name, String desc) {\n");
        out.append("        return Arrays.binarySearch(Table.INTERFACES, hash(owner, name, desc)) >= 0;\n");
        out.append("    }\n\n");
        out.append("    /** A holder: a class that never meets a candidate call never builds the table. */\n");
        out.append("    private static final class Table {\n");
        table(out, "HASHES", hashes);
        table(out, "INTERFACES", interfaceHashes);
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

    private static void table(StringBuilder out, String name, TreeSet<Integer> hashes) {
        out.append("        static final int[] ").append(name).append(" = unpack(").append(hashes.size());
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
        for (String c : chunks) out.append(",\n                \"").append(c).append('"');
        out.append(");\n");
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
