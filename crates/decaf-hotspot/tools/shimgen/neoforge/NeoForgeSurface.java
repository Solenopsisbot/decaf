package decaf.tools;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import java.util.jar.*;
import java.util.zip.ZipEntry;
import net.neoforged.accesstransformer.api.AccessTransformerEngine;
import org.objectweb.asm.*;
import org.objectweb.asm.tree.ClassNode;

/** Apply FML's declared access transformers to the installed, binary-patched distribution. */
public final class NeoForgeSurface {
    public static void main(String[] args) throws IOException {
        Path out = Path.of(args[0]);
        var engine = AccessTransformerEngine.newEngine();
        for (String row : Files.readAllLines(out.resolve("neo-at.tsv"))) {
            String[] p = row.split("\t");
            try (var source = new JarFile(p[0]); var in = source.getInputStream(source.getJarEntry(p[1]))) {
                engine.loadAT(new InputStreamReader(in, StandardCharsets.UTF_8), p[0] + "!" + p[1]);
            }
        }
        var targets = new TreeSet<String>();
        for (Type t : engine.getTargets()) targets.add(t.getInternalName());
        try (var overlay = new JarOutputStream(Files.newOutputStream(out.resolve("neo-surface.jar")))) {
            for (int i = 1; i < args.length; i++) {
                try (var source = new JarFile(args[i])) {
                    for (String name : List.copyOf(targets)) {
                        var entry = source.getJarEntry(name + ".class");
                        if (entry == null) continue;
                        targets.remove(name);
                        try (var in = source.getInputStream(entry)) {
                            var cv = new ClassNode();
                            new ClassReader(in).accept(cv, 0);
                            engine.transform(cv, Type.getObjectType(name));
                            var cw = new ClassWriter(0);
                            cv.accept(cw);
                            overlay.putNextEntry(new ZipEntry(entry.getName()));
                            overlay.write(cw.toByteArray());
                            overlay.closeEntry();
                        }
                    }
                }
            }
        }
    }
}
