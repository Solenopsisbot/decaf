// Kept beside ModClassLoader, which extends it, so every compile of this package has it.
package net.fabricmc.loader.impl.mrj;

import java.security.SecureClassLoader;

/**
 * Knot's superclass under its own name, with Fabric Loader 0.20.1's Java 17 members: the public
 * constructor and the parallel registration. The mod loader extends it, so the JVM and a
 * hierarchy lookup (ASM's {@code ClassWriter} and {@code SimpleVerifier}) see Knot's
 * {@code extends AbstractSecureClassLoader extends SecureClassLoader}. It hides the shim of the
 * same name, which would be another class than the loader's superclass.
 */
public abstract class AbstractSecureClassLoader extends SecureClassLoader {
    public AbstractSecureClassLoader(String name, ClassLoader parent) {
        super(name, parent);
    }

    static {
        registerAsParallelCapable();
    }
}
