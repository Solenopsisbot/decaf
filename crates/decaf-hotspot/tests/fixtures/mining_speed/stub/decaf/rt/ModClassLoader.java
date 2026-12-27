package decaf.rt;

import java.io.IOException;
import java.net.URL;
import java.net.URLClassLoader;
import java.security.MessageDigest;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.Map;

/** One jar's classes as they are, with the digests the real loader keeps of the watched ones. */
public class ModClassLoader extends URLClassLoader {
    private final Map<String, String> digests = new HashMap<>();
    /** A class to report as changed by a Mixin. */
    String woven;

    ModClassLoader(URL jar) { super(new URL[] {jar}, ModClassLoader.class.getClassLoader()); }

    @Override protected Class<?> findClass(String name) throws ClassNotFoundException {
        if (MiningSpeeds.watched(name)) {
            try (var in = findResource(name.replace('.', '/') + ".class").openStream()) {
                digests.put(name, HexFormat.of().formatHex(
                        MessageDigest.getInstance("SHA-256").digest(in.readAllBytes())));
            } catch (IOException | java.security.NoSuchAlgorithmException e) {
                throw new ClassNotFoundException(name, e);
            }
        }
        return super.findClass(name);
    }

    public String sourceDigest(String name) { return name.equals(woven) ? null : digests.get(name); }
}
