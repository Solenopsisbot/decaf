package decaf.rt.island;

import java.io.IOException;
import java.io.InputStream;
import java.util.function.Consumer;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/**
 * A mod jar's files as {@link Island.ModFiles} streams them (I2): every class file and every
 * text resource ({@code fabric.mod.json}, Mixin configs, {@code META-INF/services}, other
 * configuration), each named {@code where!entry}. Binary assets (images, sounds, archives, native
 * libraries, models) are skipped: no write to island state or reflective name lives in them.
 */
public final class PackFiles {
    private PackFiles() {}

    private static final Pattern BINARY = Pattern.compile(
            "(?i).*\\.(png|jpe?g|gif|ogg|wav|mp3|nbt|bin|dat|ttf|otf|so|dll|dylib|jnilib|zip|gz|xz|bz2|lzma|zst|webp|ico|icns|psd|blend|bbmodel|fsh|vsh|glsl|lang\\.bin)$");

    /**
     * Stream the jar read from {@code in}. {@code nested}: also open every {@code .jar} inside it,
     * at any depth (the harness, which names only the root jars); a launch passes false, since its
     * class path already holds every nested jar Fabric selected.
     */
    public static void read(String where, InputStream in, boolean nested, Consumer<Island.PackFile> out) throws IOException {
        ZipInputStream z = new ZipInputStream(in);
        for (ZipEntry e; (e = z.getNextEntry()) != null; ) {
            if (e.isDirectory()) continue;
            String name = e.getName();
            String path = where + "!" + name;
            if (name.endsWith(".jar")) {
                if (nested) read(path, new java.io.ByteArrayInputStream(z.readAllBytes()), true, out);
            } else if (name.endsWith(".class") || !BINARY.matcher(name).matches()) {
                out.accept(new Island.PackFile(path, z.readAllBytes()));
            }
        }
    }
}
