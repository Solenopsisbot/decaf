package decaf.tools;

import java.io.File;
import java.util.jar.JarFile;
import java.util.zip.ZipFile;

/** Train on the two generated artifacts using the same application loader as JNI FindClass. */
public final class CacheTrainer {
    public static void main(String[] inputs) throws Exception {
        ClassLoader loader = CacheTrainer.class.getClassLoader();
        for (String input : inputs) {
            try (JarFile jar = new JarFile(new File(input), true, ZipFile.OPEN_READ, JarFile.runtimeVersion())) {
                var classes = jar.versionedStream().map(e -> e.getName())
                    .filter(n -> n.endsWith(".class") && !n.equals("module-info.class")).toList();
                int loaded = 0;
                for (String path : classes) {
                    String name = path.substring(0, path.length() - 6).replace('/', '.');
                    try {
                        Class.forName(name, false, loader);
                        loaded++;
                    } catch (LinkageError e) {
                        // A shim can extend an optional external API absent from this pack.
                        System.err.println("Skipping " + name + ": " + e);
                    }
                }
                if (loaded == 0) throw new IllegalStateException("No classes loaded from " + input);
                System.out.printf("Loaded %d/%d classes from %s%n", loaded, classes.size(), input);
            }
        }
    }
}
