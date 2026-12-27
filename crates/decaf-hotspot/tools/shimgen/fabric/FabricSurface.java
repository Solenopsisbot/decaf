package decaf.tools;

import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.jar.*;
import java.util.zip.*;
import net.fabricmc.loader.impl.lib.classtweaker.api.*;
import org.objectweb.asm.*;

/** Apply the distributed API's declared access/interface changes with that Loader's own reader. */
public final class FabricSurface {
    public static void main(String[] args) throws IOException {
        Path out = Path.of(args[0]);
        var tweaker = ClassTweaker.newInstance();
        var reader = ClassTweakerReader.create(tweaker);
        for (String row : Files.readAllLines(out.resolve("tweakers.tsv"))) {
            String[] p = row.split("\t");
            try (JarFile source = new JarFile(p[0]); var input = source.getInputStream(source.getJarEntry(p[2]))) {
                reader.read(input.readAllBytes(), "official");
            }
        }
        var targets = new HashSet<String>();
        for (String name : tweaker.getTargets()) targets.add(name.replace('.', '/') + ".class");
        try (var overlay = new JarOutputStream(Files.newOutputStream(out.resolve("fabric-surface.jar")))) {
            for (int i = 1; i < args.length; i++) {
                try (JarFile source = new JarFile(args[i])) {
                    for (String name : List.copyOf(targets)) {
                        var entry = source.getJarEntry(name);
                        if (entry == null) continue;
                        try (var in = source.getInputStream(entry)) {
                            ClassReader cr = new ClassReader(in);
                            ClassWriter cw = new ClassWriter(0);
                            cr.accept(tweaker.createClassVisitor(Opcodes.ASM9, cw, null), 0);
                            overlay.putNextEntry(new ZipEntry(name));
                            overlay.write(cw.toByteArray());
                            overlay.closeEntry();
                            targets.remove(name);
                        }
                    }
                }
            }
        }
    }
}
