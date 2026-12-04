import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipOutputStream;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.commons.ClassRemapper;
import org.objectweb.asm.commons.Remapper;

/**
 * H9 (docs/hotspot/scale.md): one replica of a mod jar whose classes are its own.
 *
 * <p>The pack-scale harness repeats the corpus's Fabric jars to reach 100 and 200 mods. A
 * byte-identical copy would not cost what a distinct mod costs on HotSpot: Fabric loads a
 * whole pack through one class loader, the first jar on the path wins for every class name,
 * so a copy's classes would never be loaded, rewritten or woven. This tool moves every class
 * the jar defines under {@code PREFIX} ({@code decaf_r3/com/example/Mod}), with ASM's
 * {@link ClassRemapper}: descriptors, signatures, stack map frames, annotations, constants
 * and string constants that name one of the jar's own classes (a {@code Class.forName}
 * argument, a Mixin {@code targets} string, an {@code @At} target descriptor).
 *
 * <p>Non-class entries are copied unchanged, except signature files, which a changed jar
 * would fail; {@code hotspot_pack_bench.py} rewrites the metadata, Mixin configs, refmaps and
 * service files afterwards with the same mapping. Nested jars stay shared libraries, as
 * they are in a real pack.
 *
 * <p>Usage: {@code java -cp asm.jar:asm-commons.jar:. Relocate JOBS}, where each line of the
 * file {@code JOBS} is {@code SOURCE<TAB>OUTPUT<TAB>PREFIX}.
 */
@SuppressWarnings("deprecation") // ASM 9.10's no-argument Remapper constructor
public final class Relocate {
    private static final Pattern DESCRIPTOR = Pattern.compile("L([^;\\s\"]+);");

    public static void main(String[] args) throws IOException {
        for (String line : Files.readAllLines(Path.of(args[0]))) {
            if (line.isBlank()) continue;
            String[] job = line.split("\t");
            relocate(Path.of(job[0]), Path.of(job[1]), job[2]);
        }
    }

    /** The internal name of a class entry, or null: {@code META-INF/versions/N/} is stripped. */
    static String className(String entry) {
        if (!entry.endsWith(".class") || entry.endsWith("module-info.class")) return null;
        String name = entry.substring(0, entry.length() - ".class".length());
        if (name.startsWith("META-INF/versions/")) {
            int slash = name.indexOf('/', "META-INF/versions/".length());
            return slash < 0 ? null : name.substring(slash + 1);
        }
        return name.startsWith("META-INF/") ? null : name;
    }

    static void relocate(Path source, Path output, String prefix) throws IOException {
        try (var zip = new ZipFile(source.toFile())) {
            Set<String> own = new HashSet<>();
            for (var entries = zip.entries(); entries.hasMoreElements();) {
                String name = className(entries.nextElement().getName());
                if (name != null) own.add(name);
            }
            Remapper remapper = new Remapper() {
                @Override
                public String map(String internalName) {
                    return own.contains(internalName) ? prefix + internalName : internalName;
                }

                @Override
                public Object mapValue(Object value) {
                    return value instanceof String text ? mapText(text, own, prefix) : super.mapValue(value);
                }
            };
            Set<String> names = new HashSet<>();
            try (var out = new ZipOutputStream(Files.newOutputStream(output))) {
                for (var entries = zip.entries(); entries.hasMoreElements();) {
                    ZipEntry entry = entries.nextElement();
                    String name = entry.getName();
                    String upper = name.toUpperCase(java.util.Locale.ROOT);
                    if (upper.startsWith("META-INF/") && (upper.endsWith(".SF") || upper.endsWith(".RSA")
                            || upper.endsWith(".DSA") || upper.endsWith(".EC"))) {
                        continue;
                    }
                    byte[] bytes;
                    try (InputStream in = zip.getInputStream(entry)) {
                        bytes = in.readAllBytes();
                    }
                    String cls = className(name);
                    if (cls != null) {
                        ClassReader reader = new ClassReader(bytes);
                        ClassWriter writer = new ClassWriter(0);
                        reader.accept(new ClassRemapper(writer, remapper), 0);
                        bytes = writer.toByteArray();
                        name = name.substring(0, name.length() - cls.length() - ".class".length())
                                + prefix + cls + ".class";
                    }
                    if (entry.isDirectory()) continue;
                    if (!names.add(name)) {
                        throw new IOException(source + ": duplicate entry " + name);
                    }
                    out.putNextEntry(new ZipEntry(name));
                    out.write(bytes);
                    out.closeEntry();
                }
            }
        }
    }

    /**
     * A string constant: an own class's internal or binary name maps whole, and every
     * {@code L<own>;} inside a descriptor-like string maps in place. Anything else is unchanged.
     */
    static String mapText(String text, Set<String> own, String prefix) {
        if (own.contains(text)) return prefix + text;
        String internal = text.replace('.', '/');
        if (!internal.equals(text) && own.contains(internal)) return (prefix + internal).replace('/', '.');
        if (text.indexOf('L') < 0 || text.indexOf(';') < 0) return text;
        Matcher m = DESCRIPTOR.matcher(text);
        StringBuilder sb = null;
        int last = 0;
        while (m.find()) {
            if (!own.contains(m.group(1))) continue;
            if (sb == null) sb = new StringBuilder();
            sb.append(text, last, m.start(1)).append(prefix).append(m.group(1));
            last = m.end(1);
        }
        if (sb == null) return text;
        return sb.append(text, last, text.length()).toString();
    }
}
