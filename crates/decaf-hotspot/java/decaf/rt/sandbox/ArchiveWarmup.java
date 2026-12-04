package decaf.rt.sandbox;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.jar.JarFile;
import java.util.zip.CRC32;
import java.util.zip.CRC32C;

/**
 * Loads the classes a first mod needs, so an application archive (CDS or AOT) can share them.
 *
 * <p>The rewrite cache's first mod in a fresh JVM is dominated by one-time JDK class loading: the
 * jar and manifest readers, the file and URL handlers a resource lookup walks, the cache payload's
 * CRC and file plumbing, and the log manager. {@code CacheTrainer} calls this while it trains an
 * archive; replaying that archive replaces those loads with a mapping of the archive.
 *
 * <p>Training only ever loads. Nothing is initialized that could install a handler, read a
 * configuration file or call a sandbox native, and no mod class is loaded.
 */
public final class ArchiveWarmup {
    private ArchiveWarmup() {}

    public static void load() throws IOException {
        // The policy tables are javac-compiled hash switches, so these calls only load the classes.
        Policy.direct("java/lang/System", "currentTimeMillis", "()J");
        Policy.direct("java/io/File", "exists", "()Z");
        Policy.canGateMethods("java/io/File");
        Audited.passes("java/io/File", "exists", "()Z");
        Sha256.hex("decaf");
        ClassInputs.digest(new byte[0]);
        var checksum = new CRC32();
        checksum.update(new byte[1]);
        checksum.getValue();
        new CRC32C().update(new byte[1]);

        Path artifact = artifact();
        if (artifact == null) return;
        if (Files.isRegularFile(artifact)) {
            try (var jar = new JarFile(artifact.toFile(), false)) {
                var manifest = jar.getManifest();
                if (manifest != null) manifest.getMainAttributes().size();
                for (var entries = jar.entries(); entries.hasMoreElements();) {
                    var entry = entries.nextElement();
                    entry.getName();
                    entry.getCrc();
                    entry.getSize();
                }
                jar.getEntry("decaf/rt/ModClassLoader.class");
            }
            // The resource lookup a class read performs: jar protocol, URLClassPath, ZipFile.
            try (var loader = new URLClassLoader(new URL[] {artifact.toUri().toURL()}, null)) {
                loader.getResource("decaf/rt/ModClassLoader.class");
                loader.getResource("decaf/absent/None.class");
            }
        }
        // The classfile API the cold path parses every class with.
        try (InputStream in = ArchiveWarmup.class.getResourceAsStream("ArchiveWarmup.class")) {
            if (in != null) java.lang.classfile.ClassFile.of().parse(in.readAllBytes());
        } catch (RuntimeException malformed) {
            // Warmup only.
        }
        // Logging classes, loaded and never initialized: no configuration file is read here.
        for (String name : new String[] {"java.util.logging.LogManager", "java.util.logging.Logger",
                "java.util.logging.ConsoleHandler", "java.util.logging.Formatter",
                "java.util.logging.StreamHandler", "java.util.logging.Handler",
                "java.util.logging.LogRecord", "java.io.PrintWriter", "java.io.StringWriter"}) {
            try {
                Class.forName(name, false, ClassLoader.getPlatformClassLoader());
            } catch (ClassNotFoundException absent) {
                // A profile without java.logging; the runtime path reports it the same way.
            }
        }
    }

    /** This package's own artifact: the runtime jar, or its directory on a classpath build. */
    private static Path artifact() {
        try {
            return Path.of(ArchiveWarmup.class.getProtectionDomain().getCodeSource().getLocation().toURI());
        } catch (Exception unavailable) {
            return null;
        }
    }
}