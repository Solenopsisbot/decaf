import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.constantpool.ClassEntry;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.stream.Collectors;
import java.util.zip.ZipFile;

/**
 * Writes the types above every vanilla block for {@code vanilla_block_types.rs}: one line a type,
 * with its superclass and the interfaces its class file names, tab-separated. It reads class files
 * and loads none. Only names are written.
 *
 * <p>{@code java tools/VanillaBlockTypesExporter.java server-26.3.jar
 * crates/horizon-native-java/src/vanilla_block_order_26_3.tsv > .../vanilla_block_types_26_3.tsv}
 */
public final class VanillaBlockTypesExporter {
    private static final String PACKAGE = "net/minecraft/world/level/block/";

    public static void main(String[] args) throws IOException {
        var waiting = new ArrayDeque<String>(new TreeSet<>(Files.readAllLines(Path.of(args[1])).stream()
                .map(line -> PACKAGE + line.split("\t")[1])
                .toList()));
        var rows = new TreeMap<String, String>();
        try (var jar = new ZipFile(args[0])) {
            while (!waiting.isEmpty()) {
                String name = waiting.remove();
                if (rows.containsKey(name)) continue;
                var file = jar.getEntry(name + ".class");
                // The JDK's own types end the walk. The game's blocks reach no other library.
                if (file == null) {
                    if (!name.startsWith("java/")) throw new IOException("not in the jar: " + name);
                    continue;
                }
                var model = ClassFile.of().parse(jar.getInputStream(file).readAllBytes());
                String superclass = model.superclass().map(ClassEntry::asInternalName).orElseThrow();
                var interfaces = model.interfaces().stream().map(ClassEntry::asInternalName).toList();
                rows.put(name, superclass + "\t" + interfaces.stream().collect(Collectors.joining(",")));
                waiting.add(superclass);
                waiting.addAll(interfaces);
            }
        }
        rows.forEach((name, row) -> System.out.println(name + "\t" + row));
    }
}
