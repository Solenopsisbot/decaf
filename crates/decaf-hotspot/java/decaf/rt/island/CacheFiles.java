package decaf.rt.island;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;

/**
 * I2 round 3: small files in the player's island cache ({@link LaunchIsland}, "Caches").
 * Writes go to a temporary file and then a rename, so a reader sees a whole file or none.
 */
final class CacheFiles {
    private CacheFiles() {}

    static void write(Path target, String text) throws IOException {
        write(target, text.getBytes(StandardCharsets.UTF_8));
    }

    static void write(Path target, byte[] content) throws IOException {
        Files.createDirectories(target.getParent());
        Path tmp = Files.createTempFile(target.getParent(), target.getFileName().toString(), ".tmp");
        try {
            Files.write(tmp, content);
            try {
                Files.move(tmp, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            } catch (AtomicMoveNotSupportedException e) {
                Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING);
            }
        } finally {
            Files.deleteIfExists(tmp);
        }
        sweep(target.getParent());
    }

    /** How old a temporary file must be before it cannot be another server's write in progress. */
    private static final long ABANDONED_MS = 3_600_000;

    /** Deletes the temporary files writers that died left in {@code dir}. */
    private static void sweep(Path dir) {
        long before = System.currentTimeMillis() - ABANDONED_MS;
        try (var files = Files.newDirectoryStream(dir, "*.tmp")) {
            for (Path f : files) if (f.toFile().lastModified() < before) f.toFile().delete();
        } catch (IOException | java.nio.file.DirectoryIteratorException e) {
            // Tried again at the next write.
        }
    }

    /** The file's text, or null when it is missing or unreadable. */
    static String read(Path file) {
        try {
            return Files.readString(file, StandardCharsets.UTF_8);
        } catch (IOException e) {
            return null;
        }
    }
}
