package decaf.rt;

import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;

/** Load the selected entrypoint types without initializing mod code, retaining this mod until close. */
public final class ParityLoader implements AutoCloseable {
    private final URLClassLoader shims;
    private final ModClassLoader mod;

    public ParityLoader(String[] jars, String facts, String shimJar) throws Exception {
        shims = new URLClassLoader(new URL[]{Path.of(shimJar).toUri().toURL()},
                                  ParityLoader.class.getClassLoader());
        mod = new ModClassLoader(jars, facts, shims);
    }

    public String resolve(String name) {
        try {
            Class.forName(name, false, mod);
            return null;
        } catch (ClassNotFoundException | LinkageError e) {
            return e.toString();
        }
    }

    public void close() throws java.io.IOException {
        try { mod.close(); } finally { shims.close(); }
    }
}
