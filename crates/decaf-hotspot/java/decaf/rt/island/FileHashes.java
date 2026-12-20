package decaf.rt.island;

import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.FileTime;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HexFormat;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.TimeUnit;

/**
 * I2 round 3: SHA-256 of the launch's files (its class-path jars, Decaf's runtime jar and host
 * binary, the resolver class path), remembered across launches in the player's island cache
 * ({@code file-sha256.tsv}).
 *
 * <p>The launch key names every class-path jar by content. Hashing the 198-jar pack's 200
 * top-level jars (550 MB) on every start costs most of a second, and a closed island must cost
 * nothing (LaunchIsland's outcome cache). The launch key also feeds the entry cache, whose OPEN
 * verdicts must be exact, so a remembered hash follows the host's own rule for its file digests
 * ({@code src/file_digest.rs}, which explains the identity-reuse cases it guards against):
 * <ul>
 *   <li>a file of at most {@link #DIRECT_HASH_LIMIT} bytes is hashed in full every time and never
 *       remembered;</li>
 *   <li>a larger file's hash is reused only while its identity stamp (device, inode, size,
 *       modification, status-change and birth time) <em>and</em> a SHA-256 of its length and
 *       first and last {@link #KEY_SAMPLE} bytes both match. Both are read again after hashing:
 *       a file that changed meanwhile is not remembered.</li>
 * </ul>
 * Where the Unix attributes are not available nothing is remembered. Entries for files that no
 * longer exist (Fabric's per-launch nested-jar copies) are dropped when the memo is saved.
 */
final class FileHashes {
    /** As {@code file_digest::DIRECT_HASH_LIMIT}. */
    static final long DIRECT_HASH_LIMIT = 1 << 20;
    /** As {@code file_digest::KEY_SAMPLE}: a jar's tail holds its central directory. */
    static final int KEY_SAMPLE = 64 << 10;

    private final Path store;
    /** Real path to {sha, stamp, ends}. */
    private final Map<String, String[]> known = new TreeMap<>();
    private boolean dirty;

    private FileHashes(Path store) {
        this.store = store;
    }

    /** The memo in {@code cacheDir}, or an empty one when it is missing or unreadable. */
    static FileHashes open(Path cacheDir) {
        FileHashes hashes = new FileHashes(cacheDir.resolve("file-sha256.tsv"));
        try {
            for (String line : Files.readAllLines(hashes.store, StandardCharsets.UTF_8)) {
                String[] f = line.split("\t", 4);
                if (f.length == 4) hashes.known.put(f[3], new String[] {f[0], f[1], f[2]});
            }
        } catch (IOException e) {
            // No memo yet (or unreadable): every file is hashed, and save() writes a new one.
        }
        return hashes;
    }

    /** SHA-256 of {@code file} (lowercase hex), from the memo while the file is unchanged. */
    String sha256(Path file) throws IOException {
        Path real = file.toRealPath();
        String path = real.toString();
        String stamp = stamp(real);
        if (stamp == null || Files.size(real) <= DIRECT_HASH_LIMIT || path.contains("\n")) {
            return Hashes.sha256(real);
        }
        String ends = ends(real);
        String[] memo = known.get(path);
        if (memo != null && memo[1].equals(stamp) && memo[2].equals(ends)) return memo[0];
        String sha = Hashes.sha256(real);
        // A file that changed while it was read gets no memo: the next launch hashes it again.
        if (stamp.equals(stamp(real)) && ends.equals(ends(real))) {
            known.put(path, new String[] {sha, stamp, ends});
            dirty = true;
        }
        return sha;
    }

    /** Device, inode, size, mtime, ctime and birth time; null when the file system does not say. */
    private static String stamp(Path file) {
        try {
            Map<String, Object> a = Files.readAttributes(file,
                    "unix:dev,ino,size,lastModifiedTime,ctime,creationTime", LinkOption.NOFOLLOW_LINKS);
            Object dev = a.get("dev"), ino = a.get("ino"), size = a.get("size");
            Object mtime = a.get("lastModifiedTime"), ctime = a.get("ctime"), born = a.get("creationTime");
            if (dev == null || ino == null || size == null || mtime == null || ctime == null) return null;
            return dev + ":" + ino + ":" + size + ":" + nanos(mtime) + ":" + nanos(ctime) + ":"
                    + (born == null ? "-" : nanos(born));
        } catch (IOException | UnsupportedOperationException | IllegalArgumentException e) {
            return null;
        }
    }

    private static long nanos(Object time) {
        return ((FileTime) time).to(TimeUnit.NANOSECONDS);
    }

    /** SHA-256 of the length and the first and last {@link #KEY_SAMPLE} bytes, as file_digest's. */
    private static String ends(Path file) throws IOException {
        MessageDigest h;
        try {
            h = MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
        try (RandomAccessFile f = new RandomAccessFile(file.toFile(), "r")) {
            long len = f.length();
            byte[] le = new byte[8];
            for (int i = 0; i < 8; i++) le[i] = (byte) (len >>> (8 * i));
            h.update(le);
            byte[] part = new byte[KEY_SAMPLE];
            for (long start : new long[] {0, Math.max(0, len - KEY_SAMPLE)}) {
                f.seek(start);
                int n = 0, r;
                while (n < KEY_SAMPLE && (r = f.read(part, n, KEY_SAMPLE - n)) > 0) n += r;
                h.update(part, 0, n);
            }
        }
        return HexFormat.of().formatHex(h.digest());
    }

    /**
     * Write the memo back (temporary file, then a rename: never half a memo), without the entries
     * whose file is gone.
     */
    void save() {
        if (known.keySet().removeIf(p -> !Files.exists(Path.of(p)))) dirty = true;
        if (!dirty) return;
        StringBuilder text = new StringBuilder();
        known.forEach((path, v) -> text.append(v[0]).append('\t').append(v[1]).append('\t').append(v[2])
                .append('\t').append(path).append('\n'));
        try {
            CacheFiles.write(store, text.toString());
            dirty = false;
        } catch (IOException e) {
            // Only a lost memo: the next launch hashes again.
        }
    }

    /** Small atomic writes into the island cache. */
    static final class CacheFiles {
        private CacheFiles() {}

        static void write(Path target, String text) throws IOException {
            Files.createDirectories(target.getParent());
            Path tmp = Files.createTempFile(target.getParent(), target.getFileName().toString(), ".tmp");
            try {
                Files.writeString(tmp, text, StandardCharsets.UTF_8);
                try {
                    Files.move(tmp, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
                } catch (AtomicMoveNotSupportedException e) {
                    Files.move(tmp, target, StandardCopyOption.REPLACE_EXISTING);
                }
            } finally {
                Files.deleteIfExists(tmp);
            }
        }

        static String read(Path file) {
            try {
                return Files.readString(file, StandardCharsets.UTF_8);
            } catch (IOException e) {
                return null;
            }
        }
    }
}
