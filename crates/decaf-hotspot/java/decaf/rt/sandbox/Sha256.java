package decaf.rt.sandbox;

import java.nio.charset.StandardCharsets;

/**
 * SHA-256 for the rewrite cache's file names.
 *
 * <p>The cache file name hashes the cache's version string. That string is built from CRC32/CRC32C
 * fingerprints, so the name detects accidental changes but is not collision resistant against
 * crafted inputs: the cache directory must be writable only by the trusted launcher user. {@code MessageDigest}
 * costs 15-33 ms in a fresh JVM (the JCA provider framework loads the security properties and the
 * provider classes), and the file name is needed before the first mod class is rewritten. This
 * implementation hashes the same bytes to the same digest without touching {@code java.security}, so
 * a first mod pays microseconds instead.
 *
 * <p>Change detection elsewhere in this package (the facts file, the transformer's own classes,
 * dependency fingerprints) does not need collision resistance and uses {@link java.util.zip.CRC32}.
 */
final class Sha256 {
    private static final int[] K = {
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    };
    private static final int[] INITIAL = {
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    };
    private static final char[] HEX = "0123456789abcdef".toCharArray();

    private final int[] state = INITIAL.clone();
    private final int[] words = new int[64];
    private final byte[] block = new byte[64];
    private int queued;
    private long length;

    /** The digest of {@code bytes} as 64 lowercase hex characters. */
    static String hex(byte[] bytes) {
        return new Sha256().update(bytes).hex();
    }

    /** The digest of {@code text} as UTF-8, as 64 lowercase hex characters. */
    static String hex(String text) {
        return hex(text.getBytes(StandardCharsets.UTF_8));
    }

    /** Reset this instance so a caller holding a lock can hash repeatedly without allocating. */
    private void reset() {
        System.arraycopy(INITIAL, 0, state, 0, INITIAL.length);
        queued = 0;
        length = 0;
    }

    /** Compute the 32-byte SHA-256 digest of {@code bytes} into {@code out} (allocation-free). */
    void digestInto(byte[] bytes, byte[] out) {
        reset();
        update(bytes);
        finishInto(out);
    }

    /** Compute a fresh 32-byte SHA-256 digest of {@code bytes} using this instance's scratch state. */
    byte[] digest(byte[] bytes) {
        var out = new byte[32];
        digestInto(bytes, out);
        return out;
    }

    Sha256 update(String text) {
        return update(text.getBytes(StandardCharsets.UTF_8));
    }

    String hex() {
        var digest = new byte[32];
        finishInto(digest);
        var out = new char[digest.length * 2];
        for (int i = 0; i < digest.length; i++) {
            out[i * 2] = HEX[(digest[i] >>> 4) & 0xF];
            out[i * 2 + 1] = HEX[digest[i] & 0xF];
        }
        return new String(out);
    }

    Sha256 update(byte[] bytes) {
        length += bytes.length;
        int at = 0;
        if (queued > 0) {
            int take = Math.min(64 - queued, bytes.length);
            System.arraycopy(bytes, 0, block, queued, take);
            queued += take;
            at = take;
            if (queued < 64) return this;
            compress(block, 0);
            queued = 0;
        }
        while (bytes.length - at >= 64) {
            compress(bytes, at);
            at += 64;
        }
        if (at < bytes.length) {
            queued = bytes.length - at;
            System.arraycopy(bytes, at, block, 0, queued);
        }
        return this;
    }

    private void finishInto(byte[] out) {
        long bits = length * 8;
        block[queued++] = (byte) 0x80;
        if (queued > 56) {
            while (queued < 64) block[queued++] = 0;
            compress(block, 0);
            queued = 0;
        }
        while (queued < 56) block[queued++] = 0;
        for (int i = 7; i >= 0; i--) block[queued++] = (byte) (bits >>> (i * 8));
        compress(block, 0);
        for (int i = 0; i < 8; i++) {
            out[i * 4] = (byte) (state[i] >>> 24);
            out[i * 4 + 1] = (byte) (state[i] >>> 16);
            out[i * 4 + 2] = (byte) (state[i] >>> 8);
            out[i * 4 + 3] = (byte) state[i];
        }
    }

    private void compress(byte[] bytes, int at) {
        int[] w = words;
        for (int i = 0; i < 16; i++) {
            int j = at + i * 4;
            w[i] = (bytes[j] & 0xFF) << 24 | (bytes[j + 1] & 0xFF) << 16
                    | (bytes[j + 2] & 0xFF) << 8 | (bytes[j + 3] & 0xFF);
        }
        for (int i = 16; i < 64; i++) {
            int a = w[i - 15], b = w[i - 2];
            int s0 = Integer.rotateRight(a, 7) ^ Integer.rotateRight(a, 18) ^ (a >>> 3);
            int s1 = Integer.rotateRight(b, 17) ^ Integer.rotateRight(b, 19) ^ (b >>> 10);
            w[i] = w[i - 16] + s0 + w[i - 7] + s1;
        }
        int a = state[0], b = state[1], c = state[2], d = state[3];
        int e = state[4], f = state[5], g = state[6], h = state[7];
        for (int i = 0; i < 64; i++) {
            int s1 = Integer.rotateRight(e, 6) ^ Integer.rotateRight(e, 11) ^ Integer.rotateRight(e, 25);
            int ch = (e & f) ^ (~e & g);
            int t1 = h + s1 + ch + K[i] + w[i];
            int s0 = Integer.rotateRight(a, 2) ^ Integer.rotateRight(a, 13) ^ Integer.rotateRight(a, 22);
            int maj = (a & b) ^ (a & c) ^ (b & c);
            int t2 = s0 + maj;
            h = g;
            g = f;
            f = e;
            e = d + t1;
            d = c;
            c = b;
            b = a;
            a = t1 + t2;
        }
        state[0] += a;
        state[1] += b;
        state[2] += c;
        state[3] += d;
        state[4] += e;
        state[5] += f;
        state[6] += g;
        state[7] += h;
    }
}
