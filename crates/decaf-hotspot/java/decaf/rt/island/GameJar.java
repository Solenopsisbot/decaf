package decaf.rt.island;

import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * The player's own 26.3 server jar, located and SHA-256 pinned by the island declaration
 * (docs/hotspot/island.md, "The game jar"). Nothing of it is shipped or committed: the bytes are
 * read here, at launch, on the player's machine.
 *
 * <p>Two forms are accepted:
 * <ul>
 *   <li>the vanilla <b>bundler</b> ({@code server.jar} as Mojang distributes it), whose
 *       {@code META-INF/versions.list} names the inner jar; the inner jar is copied once to the
 *       island's cache directory (the player's machine only) and checked there;</li>
 *   <li>the <b>inner jar itself</b>, as the bundler extracts it to {@code versions/26.3/}.</li>
 * </ul>
 * Either way the bytes the island reads are those of a file whose SHA-256 was computed after it
 * was written: a jar swapped after the check is a different file, never read. Any other hash
 * means no island ({@link #open} returns the reason).
 */
public final class GameJar implements Closeable {
    private final ZipFile zip;
    /** The verified inner jar's SHA-256 (equal to the declaration's). */
    public final String sha256;
    /** The file the classes are read from. */
    public final Path path;

    private GameJar(ZipFile zip, String sha256, Path path) {
        this.zip = zip;
        this.sha256 = sha256;
        this.path = path;
    }

    /** A located jar or why there is none. */
    public record Located(GameJar jar, String failure) {}

    /**
     * Locate and verify the game jar at {@code given} for {@code set}. {@code cacheDir} receives
     * the inner jar copied out of a bundler (created if missing). Never throws for a wrong or
     * unreadable jar: that is a closed island, with the reason.
     */
    public static Located open(IslandSet set, Path given, Path cacheDir) {
        if (given == null) return new Located(null, "no game jar declared for the launch");
        if (!Files.isRegularFile(given)) return new Located(null, "game jar " + given + " is not a file");
        try {
            Path inner = given;
            try (ZipFile outer = new ZipFile(given.toFile())) {
                ZipEntry list = outer.getEntry("META-INF/versions.list");
                if (list != null) {
                    inner = extract(set, outer, list, cacheDir);
                    if (inner == null) {
                        return new Located(null, "bundler " + given + " lists no " + set.version + " jar with SHA-256 " + set.jarSha256);
                    }
                }
            }
            String sha = Hashes.sha256(inner);
            if (!sha.equals(set.jarSha256)) {
                return new Located(null, "game jar SHA-256 " + sha + " is not the pinned " + set.jarSha256);
            }
            return new Located(new GameJar(new ZipFile(inner.toFile()), sha, inner), null);
        } catch (IOException | RuntimeException e) {
            return new Located(null, "game jar " + given + " unreadable: " + e);
        }
    }

    /**
     * The bundler's inner jar for the declared version, copied to {@code cacheDir} (reused when a
     * copy with the pinned hash is already there), or null when the bundler does not list it with
     * the pinned hash. The caller hashes the returned file again.
     */
    private static Path extract(IslandSet set, ZipFile bundler, ZipEntry list, Path cacheDir) throws IOException {
        String listed;
        try (InputStream in = bundler.getInputStream(list)) {
            listed = new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
        boolean found = false;
        for (String line : listed.lines().toList()) {
            // <sha256> \t <version> \t <path under META-INF/versions/>
            String[] f = line.split("\t");
            if (f.length == 3 && f[1].equals(set.version) && f[0].equals(set.jarSha256)
                    && ("META-INF/versions/" + f[2]).equals(set.bundlerEntry)) {
                found = true;
            }
        }
        ZipEntry entry = bundler.getEntry(set.bundlerEntry);
        if (!found || entry == null) return null;
        if (cacheDir == null) throw new IOException("a bundler needs a cache directory for its inner jar");
        Files.createDirectories(cacheDir);
        Path target = cacheDir.resolve("server-" + set.jarSha256 + ".jar");
        if (Files.isRegularFile(target) && Hashes.sha256(target).equals(set.jarSha256)) return target;
        Path part = Files.createTempFile(cacheDir, "server-", ".part");
        try {
            try (InputStream in = bundler.getInputStream(entry)) {
                Files.copy(in, part, StandardCopyOption.REPLACE_EXISTING);
            }
            Files.move(part, target, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        } finally {
            Files.deleteIfExists(part);
        }
        return target;
    }

    /** The raw bytes of class {@code internal} (internal name), or null when the jar has none. */
    public byte[] classBytes(String internal) throws IOException {
        ZipEntry e = zip.getEntry(internal + ".class");
        if (e == null) return null;
        try (InputStream in = zip.getInputStream(e)) {
            return in.readAllBytes();
        }
    }

    /** Whether the jar has class {@code internal}. */
    public boolean has(String internal) {
        return zip.getEntry(internal + ".class") != null;
    }

    @Override
    public void close() throws IOException {
        zip.close();
    }
}
