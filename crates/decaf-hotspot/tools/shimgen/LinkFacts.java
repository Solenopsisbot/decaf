package decaf.rt;

import decaf.rt.sandbox.ClassLinks;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.zip.ZipInputStream;

/**
 * Prints {@code data/server-26.3-links.txt}: what the JVM asks the loader for when it loads and
 * links a class of the server's game jar ({@link ClassLinks}). Names only.
 * {@code LinkFacts <server.jar> <shims.jar> <library.jar>...}: reads the files, loads nothing.
 */
public final class LinkFacts {
    private LinkFacts() {}

    public static void main(String[] args) throws IOException {
        Map<String, byte[]> game = new TreeMap<>();
        Map<String, byte[]> shims = new HashMap<>();
        Map<String, byte[]> libraries = new HashMap<>();
        try (InputStream in = Files.newInputStream(Path.of(args[0]))) {
            read(in, "META-INF/versions/", game, libraries);
        }
        for (int i = 1; i < args.length; i++) {
            try (InputStream in = Files.newInputStream(Path.of(args[i]))) {
                read(in, null, i == 1 ? shims : libraries, null);
            }
        }
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        int unknown = 0;
        // A name is written once, on its own line, and again by that line's number.
        List<String> names = new ArrayList<>(game.keySet());
        List<String> rows = new ArrayList<>();
        Map<String, Integer> numbers = new HashMap<>();
        for (String name : names) numbers.put(name, numbers.size());
        for (var each : game.entrySet()) {
            byte[] shim = shims.get(each.getKey());
            ClassLinks links = shim == null ? null : ClassLinks.read(each.getValue(), shim, name -> {
                byte[] file = game.getOrDefault(name, libraries.get(name));
                if (file != null) return file;
                try (InputStream in = platform.getResourceAsStream(name + ".class")) {
                    return in == null ? null : in.readAllBytes();
                } catch (IOException e) {
                    return null;
                }
            });
            if (links == null) unknown++;
            rows.add(links == null ? "" : "\t" + cell(links.asked(), names, numbers) + "\t"
                    + cell(links.named(), names, numbers));
        }
        System.err.println(game.size() + " classes, " + unknown + " not known");
        for (int i = 0; i < names.size(); i++) System.out.println(names.get(i) + (i < rows.size() ? rows.get(i) : ""));
    }

    private static String cell(Set<String> types, List<String> names, Map<String, Integer> numbers) {
        List<String> cell = new ArrayList<>();
        for (String type : new TreeSet<>(types)) {
            cell.add(Integer.toString(numbers.computeIfAbsent(type, name -> {
                names.add(name);
                return names.size() - 1;
            }), 36));
        }
        return String.join(",", cell);
    }

    /** {@code nested}: of a jar in this folder the classes too, and of any other jar into {@code rest}. */
    private static void read(InputStream in, String nested, Map<String, byte[]> into, Map<String, byte[]> rest)
            throws IOException {
        var zip = new ZipInputStream(in);
        for (var entry = zip.getNextEntry(); entry != null; entry = zip.getNextEntry()) {
            String name = entry.getName();
            if (nested != null && name.endsWith(".jar")) {
                read(new ByteArrayInputStream(zip.readAllBytes()), null, name.startsWith(nested) ? into : rest, null);
            } else if (nested == null && name.endsWith(".class") && !name.startsWith("META-INF/")) {
                into.put(name.substring(0, name.length() - 6), zip.readAllBytes());
            }
        }
    }
}
