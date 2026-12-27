package decaf.rt;

import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;

/** Load the selected entrypoint types without initializing mod code, retaining this mod until close. */
public final class ParityLoader implements AutoCloseable {
    // A worker owns one immutable shim surface per artifact for its lifetime.
    // Index creation belongs to preconditioning, and mod classes and their
    // state always live in the fresh child. No mod or shim is initialized.
    private static final Map<String, URLClassLoader> SURFACES = new HashMap<>();
    private final ModClassLoader mod;

    public ParityLoader(String[] jars, String facts, String shimJar) throws Exception {
        URLClassLoader shims = SURFACES.get(shimJar);
        if (shims == null) {
            shims = new URLClassLoader(new URL[]{Path.of(shimJar).toUri().toURL()},
                                       ParityLoader.class.getClassLoader());
            SURFACES.put(shimJar, shims);
        }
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
        mod.close();
    }
}
