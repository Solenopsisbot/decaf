package decaf.rt.sandbox;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;

/** Trusted cache. A manifest remembers which inputs must be revalidated on a new loader. */
public final class RewriteCache {
    private static final String FORMAT = "decaf-h6-class-cache-v4";
    private static final String JDK = System.getProperty("java.vendor") + "\n" +
            System.getProperty("java.runtime.version") + "\n" + System.getProperty("java.vm.version");
    // Refuse to cache surprising unbounded entries. A miss still uses the exact transformer.
    private static final int MAX_DEPENDENCIES = 16_384;
    private static final int MAX_CLASS_BYTES = 16 * 1024 * 1024;

    private final ClassInputs inputs;
    private final Path directory;
    private final String version;

    public RewriteCache(ClassInputs inputs, Path facts) throws IOException {
        this.inputs = inputs;
        String root = System.getProperty("decaf.rewrite.cache");
        directory = root == null ? Path.of(System.getProperty("user.home"), ".cache", "decaf", "hotspot", "rewrites")
                : root.isBlank() || root.equals("off") ? null : Path.of(root);
        // The full-surface facts header includes the matching shim jar fingerprint.
        version = directory == null ? "" : FORMAT + "\n" + JDK + "\n" + ClassInputs.digest(Files.readAllBytes(facts));
    }

    public boolean enabled() { return directory != null; }

    public String key(byte[] original) {
        return hash(version + "\n" + ClassInputs.digest(original));
    }

    public byte[] lookup(String base, byte[] original) {
        try (var index = new DataInputStream(new BufferedInputStream(
                Files.newInputStream(directory.resolve(base + ".idx"))))) {
            int count = index.readInt();
            if (count < 0 || count > MAX_DEPENDENCIES) return null;
            List<String> dependencies = new ArrayList<>(count);
            for (int i = 0; i < count; i++) dependencies.add(index.readUTF());
            String key = contentKey(base, dependencies);
            if (!key.equals(index.readUTF())) return null;
            int length = index.readInt();
            if (length == 0) return original;
            if (length < 0 || length > MAX_CLASS_BYTES) return null;
            String expected = index.readUTF();
            byte[] bytes = index.readNBytes(length);
            return bytes.length == length && ClassInputs.digest(bytes).equals(expected) ? bytes : null;
        } catch (IOException | UncheckedIOException e) {
            return null;
        }
    }

    public void store(String base, Set<String> dependencies, byte[] original, byte[] bytes) {
        if (dependencies.size() > MAX_DEPENDENCIES || bytes.length > MAX_CLASS_BYTES) return;
        var names = dependencies.stream().sorted().toList();
        try {
            String key = contentKey(base, names);
            Files.createDirectories(directory);
            boolean rewritten = bytes != original;
            publish(directory.resolve(base + ".idx"), file -> {
                try (var index = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(file)))) {
                    index.writeInt(names.size());
                    for (String name : names) index.writeUTF(name);
                    index.writeUTF(key);
                    index.writeInt(rewritten ? bytes.length : 0);
                    if (rewritten) {
                        index.writeUTF(ClassInputs.digest(bytes));
                        index.write(bytes);
                    }
                }
            });
        } catch (IOException | UncheckedIOException ignored) {
            // Cache errors do not affect class definition.
        }
    }

    private String contentKey(String base, List<String> names) {
        var key = new StringBuilder(base);
        for (String name : names) key.append('\n').append(name).append('=').append(inputs.hash(name));
        return hash(key.toString());
    }

    private static String hash(String text) {
        return ClassInputs.digest(text.getBytes(StandardCharsets.UTF_8));
    }

    @FunctionalInterface
    private interface Writer { void write(Path path) throws IOException; }

    private void publish(Path target, Writer writer) throws IOException {
        Path temp = Files.createTempFile(directory, "pending-", ".part");
        try {
            writer.write(temp);
            Files.move(temp, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        } finally {
            Files.deleteIfExists(temp);
        }
    }
}
