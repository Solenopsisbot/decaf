import java.nio.charset.StandardCharsets;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;

/**
 * wave-1220 P2: what the JDK's own zip file system answers about a jar's names, as one digest.
 * Opens the zip read-only (as Fabric Loader 0.20.1's {@code FileSystemUtil.getJarFileSystem}) and
 * walks it from {@code /}: every path in the walk's order (which is each folder's listing order,
 * recursively), with {@code D} for a folder, {@code F} for a regular file. Prints
 * {@code entries <n> sha256 <hex>} of those lines joined by newlines.
 *
 * <p>Run over the real 26.3 server game jar on the maintainer's machine (the jar never leaves it),
 * this printed the digest {@code builtin_roots.rs} pins; its unit test runs it over the name-only
 * zip the launcher builds from the committed index, which must print the same.
 */
public final class NameWalk {
    public static void main(String[] args) throws Exception {
        try (FileSystem fs = FileSystems.newFileSystem(Path.of(args[0]), Map.of("accessMode", "readOnly"));
             Stream<Path> walk = Files.walk(fs.getPath("/"))) {
            List<String> lines = walk
                    .map(p -> p + "\t" + (Files.isDirectory(p) ? "D" : Files.isRegularFile(p) ? "F" : "?"))
                    .toList();
            byte[] digest = MessageDigest.getInstance("SHA-256")
                    .digest(String.join("\n", lines).getBytes(StandardCharsets.UTF_8));
            System.out.println("entries " + lines.size() + " sha256 " + HexFormat.of().formatHex(digest));
        }
    }
}
