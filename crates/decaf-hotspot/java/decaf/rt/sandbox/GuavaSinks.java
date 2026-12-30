package decaf.rt.sandbox;

import java.io.File;
import java.io.IOException;
import java.io.Writer;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.Map;
import java.util.WeakHashMap;

// Nothing here names a Guava type: the runtime compiles and runs without Guava on its class
// path. Guava is reached reflectively, from the loader that defines the call site.

/**
 * Two members of Guava's {@code com.google.common.io} (a COUNT family), planned MODEL by
 * {@link LibraryPolicy}: {@code Files.asCharSink(File, Charset, FileWriteMode...)} and
 * {@code CharSink.write(CharSequence)} (docs/hotspot/sandbox.md, "Guava's file sink"). A config
 * library's save is {@code Files.asCharSink(file, UTF_8).write(json)} (JourneyMap's
 * {@code PropertiesBase#save}, which its first server tick reaches).
 *
 * <p>In Guava 33.6.0 {@code asCharSink} opens nothing: it null-checks its operands, copies the
 * modes and returns a sink. {@code write(text)} null-checks {@code text}, opens
 * {@code new OutputStreamWriter(new FileOutputStream(file, append), charset)}, appends the text
 * and closes the writer, the append's exception first and the close's suppressed. That writer
 * is {@code new FileWriter(file, charset, append)}, so {@link #write} runs the same steps on the
 * file model's {@link FileStreams.TextOutput}: the session answers each step, throws its
 * exception, or counts it as the {@code java/io/FileWriter} member it is and forgets the file.
 *
 * <p>The mod holds a real Guava sink, so {@code getClass}, {@code toString} and identity are
 * Guava's. It is built over a {@link SealedFile}, which no stream can open: were trusted code
 * ever to run the sink itself, it would throw instead of touching a host file. Every other
 * member of the sink ({@code openStream}, {@code writeLines}, {@code writeFrom}) counts, as does
 * a call with an operand this does not answer: a charset other than UTF-8, a {@code File}
 * subclass, a placeholder or a null, and a {@code CharSequence} other than a {@code String} (its
 * {@code toString} is the mod's code, which Guava runs with the file already truncated).
 */
final class GuavaSinks {
    private GuavaSinks() {}

    private static final String FILES = "com/google/common/io/Files";
    private static final String SINK = "com/google/common/io/CharSink";

    /** What a sink made by {@link #open} writes to. */
    private record Target(File file, boolean append) {}

    /** The sinks {@link #open} made. Guava's sinks keep identity {@code equals}. */
    private static final Map<Object, Target> SINKS = Collections.synchronizedMap(new WeakHashMap<>());

    static boolean modeled(String owner, String name, String desc) {
        return switch (owner) {
            case FILES -> name.equals("asCharSink") && desc.equals("(Ljava/io/File;Ljava/nio/charset/Charset;"
                    + "[Lcom/google/common/io/FileWriteMode;)Lcom/google/common/io/CharSink;");
            case SINK -> name.equals("write") && desc.equals("(Ljava/lang/CharSequence;)V");
            default -> false;
        };
    }

    /** A {@link #modeled} call from a site in {@code loader}; {@code result} is its return type. */
    static Object invoke(ClassLoader loader, String owner, String name, String desc, Class<?> result, Object[] args)
            throws Throwable {
        if (owner.equals(FILES)) {
            if (args[0] != null && args[0].getClass() == File.class && args[1] == StandardCharsets.UTF_8
                    && args[2] instanceof Object[] modes && known(modes)) {
                return open(loader, (File) args[0], modes);
            }
        } else {
            Target target = SINKS.get(args[0]);
            // Guava's checkNotNull, before it opens anything.
            if (target != null && args[1] == null) throw new NullPointerException();
            if (target != null && args[1] instanceof String text
                    && (target.file.isAbsolute() || SystemProperties.isGameCwd())) {
                write(target, text);
                return null;
            }
        }
        return Boundary.counted(owner, name, desc, result, Boundary.operandTier(owner, name, desc, args));
    }

    /** {@code FileWriteMode}'s one constant is {@code APPEND}; Guava rejects a null mode. */
    private static boolean known(Object[] modes) {
        for (Object mode : modes) {
            if (!(mode instanceof Enum<?> constant) || !constant.name().equals("APPEND")) return false;
        }
        return true;
    }

    private static Object open(ClassLoader loader, File file, Object[] modes) throws Throwable {
        Class<?> files = Class.forName("com.google.common.io.Files", true, loader);
        Method factory = files.getMethod("asCharSink", File.class, java.nio.charset.Charset.class, modes.getClass());
        Object sink;
        try {
            sink = factory.invoke(null, new SealedFile(file), StandardCharsets.UTF_8, modes);
        } catch (InvocationTargetException thrown) {
            throw thrown.getCause();
        }
        SINKS.put(sink, new Target(file, modes.length > 0));
        return sink;
    }

    private static void write(Target target, String text) throws IOException {
        try (Writer out = target.append
                ? new FileStreams.TextOutput(target.file, StandardCharsets.UTF_8, true)
                : new FileStreams.TextOutput(target.file, StandardCharsets.UTF_8)) {
            out.append(text);
        }
    }

    /**
     * The {@code File} inside a sink. Its path holds a NUL, which every JDK file operation
     * rejects before a system call ({@code FileOutputStream}: "Invalid file path"), and it
     * prints as the mod's file, the one thing Guava's {@code toString} reads.
     */
    private static final class SealedFile extends File {
        private static final long serialVersionUID = 1L;
        private final String shown;

        SealedFile(File file) {
            super("\0");
            shown = file.toString();
        }

        @Override public String toString() { return shown; }
    }
}
