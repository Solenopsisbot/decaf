import java.lang.classfile.AccessFlags;
import java.lang.classfile.ClassFile;
import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Sets ACC_FINAL on a ShimGen'd shim class (the argument), as the full ShimGen keeps FINAL
 * and the two-argument one does not: `tests/placeholders.rs` needs a final shim class, which
 * a placeholder is allocated as itself.
 */
public class SetFinal {
    public static void main(String[] args) throws Exception {
        Path path = Path.of(args[0]);
        var files = ClassFile.of();
        byte[] out = files.transformClass(files.parse(Files.readAllBytes(path)), (builder, element) -> {
            if (element instanceof AccessFlags flags) builder.withFlags(flags.flagsMask() | ClassFile.ACC_FINAL);
            else builder.with(element);
        });
        Files.write(path, out);
    }
}
