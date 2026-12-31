package decaf.rt.sandbox;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.StringWriter;
import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.nio.file.OpenOption;
import java.nio.file.Path;

// Nothing here names a Commons IO type: the runtime compiles and runs without it.

/**
 * The one member of commons-io's {@code FileUtils} (a COUNT family) that the file model answers:
 * {@code readFileToString(File)} (docs/hotspot/sandbox.md, "commons-io FileUtils#readFileToString").
 * Biomes O' Plenty reads {@code biome_toggles.json} with it.
 *
 * <p>In the pinned commons-io 2.20.0 it is {@code Files.newInputStream(file.toPath())}, decoded
 * by an {@code InputStreamReader} in {@code Charset.defaultCharset()} and closed. {@link #invoke}
 * runs those steps on the model, so the same bytes are known, unknown or missing as for a mod's
 * own {@code Files} call. Commons IO's own code never runs, and no host file is opened for the mod.
 * A step the model can't answer counts as the read-only {@code Files} member it is, and the
 * read then refuses: a {@code String} has no placeholder.
 *
 * <p>Everything else counts as it did, under its own name: the other members and overloads, a
 * {@code File} subclass, a null or a path the model can't hold, reflection, and a commons-io
 * that isn't the pinned one.
 */
final class CommonsFiles {
    private CommonsFiles() {}

    private static final String OWNER = "org/apache/commons/io/FileUtils";
    private static final String FILES = "java/nio/file/Files";
    private static final String EXISTS = "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z";
    private static final String READ = "(Ljava/nio/file/Path;)Ljava/lang/String;";
    private static final String OPEN = "(Ljava/nio/file/Path;[Ljava/nio/file/OpenOption;)Ljava/io/InputStream;";

    static boolean modeled(String owner, String name, String desc) {
        return owner.equals(OWNER) && name.equals("readFileToString")
                && desc.equals("(Ljava/io/File;)Ljava/lang/String;");
    }

    /** A {@link #modeled} call from a site in {@code loader}; {@code result} is its return type. */
    static Object invoke(ClassLoader loader, String owner, String name, String desc, Class<?> result, Object[] args)
            throws Throwable {
        // Only an exact `File`, whose `toPath` is the JDK's. The launch already requires a UTF-8
        // default charset (SystemProperties.checkHostCharset); any other is never assumed to be one.
        String[] paths = Models.plainPaths(args, 0, 1);
        if (paths == null || args[0].getClass() != File.class
                || !StandardCharsets.UTF_8.equals(Charset.defaultCharset())
                || !Boundary.pinnedCommonsIo(loader, "org.apache.commons.io.FileUtils")) {
            return Boundary.counted(owner, name, desc, result, Boundary.operandTier(owner, name, desc, args));
        }
        return read(((File) args[0]).toPath());
    }

    private static String read(Path path) throws Throwable {
        String text = Models.pathText(path);
        // The stream open counts a missing file. `readString` throws the JDK's
        // NoSuchFileException for one that is known to be missing, as `newBufferedReader` uses it
        // (Models), and counts the file when it isn't known.
        if (!Boolean.TRUE.equals(Boundary.model(FILES, "exists", EXISTS, new String[] {text, null, "0"}))
                && Boundary.model(FILES, "readString", READ, new String[] {text, null, "0"}) == null) {
            return (String) decaf.rt.Placeholders.forCall(String.class, FILES, "readString", READ);
        }
        InputStream in = (InputStream) FileStreams.openChannel("newInputStream", OPEN, path, new OpenOption[0]);
        if (in == null || decaf.rt.Placeholders.isPlaceholder(in)) {
            return (String) decaf.rt.Placeholders.forCall(String.class, FILES, "newInputStream", OPEN);
        }
        byte[] bytes;
        try (in) {
            bytes = in.readAllBytes();
        }
        // As commons-io decodes: a malformed sequence is replaced (Files.readString would throw),
        // and a byte order mark stays.
        StringWriter out = new StringWriter();
        new InputStreamReader(new ByteArrayInputStream(bytes), StandardCharsets.UTF_8).transferTo(out);
        return out.toString();
    }
}
