package decaf.realstart;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.MessageDigest;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.zip.DeflaterOutputStream;
import java.util.zip.InflaterInputStream;

/**
 * Atomic, cryptographically verified binary store for Mixin-woven class bytes.
 *
 * File format (all big-endian):
 *   [8 bytes]  magic: "DCFWVN01"
 *   [4 bytes]  version: 1
 *   [32 bytes] envDigest (SHA-256 of all launch inputs)
 *   [32 bytes] payloadSha256 (SHA-256 of compressed payload bytes)
 *   [4 bytes]  payloadLen (byte length of compressed payload)
 *   [payloadLen bytes] deflate-compressed stream containing:
 *     [4 bytes] entryCount
 *     for each entry:
 *       [2 bytes] className UTF-8 length + bytes
 *       [32 bytes] entryKey (SHA-256 of phase + active mixin plan + input class SHA-256)
 *       [32 bytes] outputSha256 (SHA-256 of woven bytes)
 *       [4 bytes] outputLen + woven bytes
 *
 * Any truncation, corruption, magic/version mismatch, stale envDigest, or
 * checksum mismatch causes the entire cache to be REFUSED (never used).
 */
public final class WovenCacheStore {
    static final byte[] MAGIC = "DCFWVN01".getBytes(StandardCharsets.US_ASCII);
    static final int VERSION = 1;
    public static final long MIN_FREE_DISK_BYTES = 4L * 1024L * 1024L * 1024L; // 4 GiB hard guard
    private static final int MAX_PAYLOAD_BYTES = 256 * 1024 * 1024; // 256 MiB sanity cap
    private static final int MAX_ENTRIES = 100_000;
    private static final int MAX_CLASS_BYTES = 16 * 1024 * 1024;

    public record Entry(byte[] entryKey, byte[] outputBytes) {}

    public enum LoadStatus {
        LOADED,
        ABSENT,
        REFUSED_MAGIC_OR_VERSION,
        REFUSED_STALE_ENV,
        REFUSED_CORRUPT_CHECKSUM,
        REFUSED_TRUNCATED_OR_INVALID
    }

    public record LoadResult(LoadStatus status, String reason, Map<String, Entry> entries) {}

    private final Path cacheFile;
    private final byte[] envDigest;
    private final ConcurrentHashMap<String, Entry> entries = new ConcurrentHashMap<>();
    private final LoadStatus loadStatus;
    private final String loadReason;
    private volatile boolean dirty = false;

    public WovenCacheStore(Path cacheFile, byte[] envDigest) {
        if (envDigest == null || envDigest.length != 32) {
            throw new IllegalArgumentException("envDigest must be 32 bytes");
        }
        this.cacheFile = cacheFile;
        this.envDigest = envDigest.clone();
        LoadResult res = loadFile(cacheFile, this.envDigest);
        this.loadStatus = res.status;
        this.loadReason = res.reason;
        if (res.status == LoadStatus.LOADED) {
            this.entries.putAll(res.entries);
        }
    }

    public LoadStatus loadStatus() { return loadStatus; }
    public String loadReason() { return loadReason; }
    public int size() { return entries.size(); }

    public byte[] lookup(String className, byte[] expectedEntryKey) {
        if (className == null || expectedEntryKey == null || expectedEntryKey.length != 32) return null;
        Entry e = entries.get(className);
        if (e == null) return null;
        if (!Arrays.equals(e.entryKey, expectedEntryKey)) return null;
        return e.outputBytes.clone();
    }

    public void put(String className, byte[] entryKey, byte[] outputBytes) {
        if (className == null || entryKey == null || entryKey.length != 32 || outputBytes == null) return;
        entries.put(className, new Entry(entryKey.clone(), outputBytes.clone()));
        dirty = true;
    }

    public boolean isDirty() { return dirty; }

    /**
     * Atomically writes the cache file if dirty (or if initial load was absent/refused and we have entries).
     * Refuses to write if the target filesystem has under minFreeBytes free space.
     */
    public boolean saveIfNeeded() throws IOException {
        return saveIfNeeded(MIN_FREE_DISK_BYTES);
    }

    public boolean saveIfNeeded(long minFreeBytes) throws IOException {
        if (!dirty || entries.isEmpty()) return false;
        Path parent = cacheFile.toAbsolutePath().normalize().getParent();
        if (parent != null) {
            Files.createDirectories(parent);
            if (minFreeBytes > 0) {
                long usable = Files.getFileStore(parent).getUsableSpace();
                if (usable < minFreeBytes) {
                    System.err.println("[realstart] refusing to write woven cache: usable disk "
                            + (usable / (1024 * 1024)) + " MiB < " + (minFreeBytes / (1024 * 1024)) + " MiB");
                    return false;
                }
            }
        }
        byte[] payload = serializePayload(entries);
        byte[] payloadHash = EnvKey.hashBytes(payload);

        Path tmp = cacheFile.resolveSibling(cacheFile.getFileName() + ".tmp." + ProcessHandle.current().pid());
        try {
            try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(Files.newOutputStream(tmp)))) {
                out.write(MAGIC);
                out.writeInt(VERSION);
                out.write(envDigest);
                out.write(payloadHash);
                out.writeInt(payload.length);
                out.write(payload);
                out.flush();
            }
            Files.move(tmp, cacheFile, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
            dirty = false;
            return true;
        } catch (AtomicMoveNotSupportedException e) {
            Files.move(tmp, cacheFile, StandardCopyOption.REPLACE_EXISTING);
            dirty = false;
            return true;
        } catch (Throwable t) {
            Files.deleteIfExists(tmp);
            throw t;
        }
    }

    public static byte[] computeEntryKey(String envPhase, List<String> orderedMixinPlan, byte[] inputClassBytes) {
        MessageDigest md = EnvKey.sha256();
        byte[] ph = (envPhase == null ? "" : envPhase).getBytes(StandardCharsets.UTF_8);
        md.update((byte) (ph.length >>> 8));
        md.update((byte) ph.length);
        md.update(ph);
        md.update((byte) (orderedMixinPlan.size() >>> 24));
        md.update((byte) (orderedMixinPlan.size() >>> 16));
        md.update((byte) (orderedMixinPlan.size() >>> 8));
        md.update((byte) orderedMixinPlan.size());
        for (String item : orderedMixinPlan) {
            byte[] b = item.getBytes(StandardCharsets.UTF_8);
            md.update((byte) (b.length >>> 8));
            md.update((byte) b.length);
            md.update(b);
        }
        md.update(EnvKey.hashBytes(inputClassBytes));
        return md.digest();
    }

    private static byte[] serializePayload(Map<String, Entry> map) throws IOException {
        TreeMap<String, Entry> sorted = new TreeMap<>(map);
        ByteArrayOutputStream baos = new ByteArrayOutputStream(1 << 20);
        try (DataOutputStream dos = new DataOutputStream(new DeflaterOutputStream(baos))) {
            dos.writeInt(sorted.size());
            for (Map.Entry<String, Entry> e : sorted.entrySet()) {
                byte[] nameBytes = e.getKey().getBytes(StandardCharsets.UTF_8);
                if (nameBytes.length > 65535) throw new IOException("class name too long");
                dos.writeShort(nameBytes.length);
                dos.write(nameBytes);
                Entry val = e.getValue();
                dos.write(val.entryKey);
                dos.write(EnvKey.hashBytes(val.outputBytes));
                dos.writeInt(val.outputBytes.length);
                dos.write(val.outputBytes);
            }
        }
        return baos.toByteArray();
    }

    public static LoadResult loadFile(Path file, byte[] expectedEnvDigest) {
        if (!Files.isRegularFile(file)) {
            return new LoadResult(LoadStatus.ABSENT, "cache file absent", Map.of());
        }
        try (DataInputStream in = new DataInputStream(new BufferedInputStream(Files.newInputStream(file)))) {
            byte[] magic = new byte[8];
            in.readFully(magic);
            if (!Arrays.equals(magic, MAGIC)) {
                return new LoadResult(LoadStatus.REFUSED_MAGIC_OR_VERSION, "bad magic", Map.of());
            }
            int version = in.readInt();
            if (version != VERSION) {
                return new LoadResult(LoadStatus.REFUSED_MAGIC_OR_VERSION, "unsupported version " + version, Map.of());
            }
            byte[] fileEnv = new byte[32];
            in.readFully(fileEnv);
            if (!Arrays.equals(fileEnv, expectedEnvDigest)) {
                return new LoadResult(LoadStatus.REFUSED_STALE_ENV, "environment digest mismatch (stale cache)", Map.of());
            }
            byte[] expectedPayloadHash = new byte[32];
            in.readFully(expectedPayloadHash);
            int payloadLen = in.readInt();
            if (payloadLen <= 0 || payloadLen > MAX_PAYLOAD_BYTES) {
                return new LoadResult(LoadStatus.REFUSED_TRUNCATED_OR_INVALID, "invalid payload length " + payloadLen, Map.of());
            }
            byte[] payload = new byte[payloadLen];
            in.readFully(payload);
            if (in.read() != -1) {
                return new LoadResult(LoadStatus.REFUSED_TRUNCATED_OR_INVALID, "trailing bytes after payload", Map.of());
            }
            byte[] actualPayloadHash = EnvKey.hashBytes(payload);
            if (!Arrays.equals(actualPayloadHash, expectedPayloadHash)) {
                return new LoadResult(LoadStatus.REFUSED_CORRUPT_CHECKSUM, "payload SHA-256 mismatch", Map.of());
            }
            Map<String, Entry> parsed = parsePayload(payload);
            return new LoadResult(LoadStatus.LOADED, "loaded " + parsed.size() + " entries", parsed);
        } catch (EOFException e) {
            return new LoadResult(LoadStatus.REFUSED_TRUNCATED_OR_INVALID, "truncated file: " + e.getMessage(), Map.of());
        } catch (IOException e) {
            return new LoadResult(LoadStatus.REFUSED_TRUNCATED_OR_INVALID, "corrupt payload: " + e.getMessage(), Map.of());
        }
    }

    private static Map<String, Entry> parsePayload(byte[] compressed) throws IOException {
        Map<String, Entry> out = new HashMap<>();
        try (DataInputStream dis = new DataInputStream(new InflaterInputStream(new ByteArrayInputStream(compressed)))) {
            int count = dis.readInt();
            if (count < 0 || count > MAX_ENTRIES) {
                throw new IOException("invalid entry count " + count);
            }
            for (int i = 0; i < count; i++) {
                int nameLen = dis.readUnsignedShort();
                byte[] nb = new byte[nameLen];
                dis.readFully(nb);
                String name = new String(nb, StandardCharsets.UTF_8);
                byte[] entryKey = new byte[32];
                dis.readFully(entryKey);
                byte[] outHash = new byte[32];
                dis.readFully(outHash);
                int outLen = dis.readInt();
                if (outLen < 0 || outLen > MAX_CLASS_BYTES) {
                    throw new IOException("invalid class length " + outLen + " for " + name);
                }
                byte[] outBytes = new byte[outLen];
                dis.readFully(outBytes);
                if (!Arrays.equals(EnvKey.hashBytes(outBytes), outHash)) {
                    throw new IOException("entry output SHA-256 mismatch for " + name);
                }
                out.put(name, new Entry(entryKey, outBytes));
            }
            if (dis.read() != -1) {
                throw new IOException("trailing bytes inside compressed payload");
            }
        }
        return out;
    }
}
