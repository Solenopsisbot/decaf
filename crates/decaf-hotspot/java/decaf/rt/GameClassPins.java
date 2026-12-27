package decaf.rt;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Enumeration;
import java.util.HexFormat;

/**
 * w1220 P5 stage 2: the bytes behind the game file-effect proofs' pinned classes.
 *
 * <p>The proofs may run JDK and bundled-library classes ({@code tools/game_file_effects.py},
 * {@code --jdk}). Those are not covered by the server hash, so each is pinned by the SHA-256 of
 * the class bytes the generator read. {@link #digests} answers, for each class, the digest of
 * the copy the game would load. Every copy that {@link Driver#loader} (or, before it exists,
 * the system loader) can see counts: the loader's own and every parent's, JDK modules included.
 * When the copies differ or none is found, the answer is "", and no pin matches it.
 * decaf-hotspot ({@code game_file_effects::pinned_digests}) calls this once, when the proofs
 * activate.
 */
public final class GameClassPins {
    private GameClassPins() {}

    public static String[] digests(String[] classes) throws IOException {
        ClassLoader loader = Driver.loader != null ? Driver.loader : ClassLoader.getSystemClassLoader();
        String[] out = new String[classes.length];
        for (int i = 0; i < classes.length; i++) {
            out[i] = digest(loader, classes[i]);
        }
        return out;
    }

    private static String digest(ClassLoader loader, String internalName) throws IOException {
        String found = null;
        Enumeration<URL> copies = loader.getResources(internalName + ".class");
        while (copies.hasMoreElements()) {
            String next = sha256(copies.nextElement());
            if (found != null && !found.equals(next)) return "";
            found = next;
        }
        return found == null ? "" : found;
    }

    private static String sha256(URL url) throws IOException {
        MessageDigest digest;
        try {
            digest = MessageDigest.getInstance("SHA-256");
        } catch (NoSuchAlgorithmException e) {
            throw new IOException(e);
        }
        try (InputStream in = url.openStream()) {
            byte[] buffer = new byte[8192];
            for (int n; (n = in.read(buffer)) > 0; ) digest.update(buffer, 0, n);
        }
        return HexFormat.of().formatHex(digest.digest());
    }
}
