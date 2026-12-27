package probe;

import com.google.common.io.CharSink;
import com.google.common.io.FileWriteMode;
import com.google.common.io.Files;
import java.io.File;
import java.io.FileWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;

/**
 * Guava's {@code Files.asCharSink(file, UTF_8).write(text)} from a mod (tests/mixin.rs,
 * {@code guava_char_sink_writes_the_file_model}), one entrypoint per route.
 */
public class SinkProbe {
    static void out(String s) {
        throw new AssertionError("OBSERVED " + s);
    }

    interface Io {
        void run() throws Exception;
    }

    static String thrown(Io io) {
        try {
            io.run();
            return "none";
        } catch (Exception e) {
            return e.getClass().getSimpleName() + ":" + e.getMessage();
        }
    }

    static String read(File file) throws Exception {
        return java.nio.file.Files.readString(file.toPath());
    }

    /** JourneyMap's PropertiesBase#save: make the folder, then write header and JSON. */
    public static void save() throws Exception {
        File file = new File("saves/w/serverconfig", "journeymap.server.global.config");
        if (!file.getParentFile().exists()) file.getParentFile().mkdirs();
        CharSink sink = Files.asCharSink(file, StandardCharsets.UTF_8);
        boolean lazy = !file.exists();
        sink.write("// header\n{\"name\": \"café\"}");
        String first = read(file);
        sink.write("{}");
        String second = read(file);
        Files.asCharSink(file, StandardCharsets.UTF_8, FileWriteMode.APPEND).write("+");
        out(lazy + "/" + first.equals("// header\n{\"name\": \"café\"}") + "/" + second + "/" + read(file)
                + "/" + file.length());
    }

    /** A method reference to each member reaches the same site; the sink is Guava's own. */
    public static void reference() throws Exception {
        java.util.function.Function<File, CharSink> make = f -> Files.asCharSink(f, StandardCharsets.UTF_8);
        File file = new File("ref.txt");
        CharSink sink = make.apply(file);
        interface Write { void to(CharSequence text) throws Exception; }
        Write write = sink::write;
        write.to("r");
        out(read(file) + "/" + sink + "/" + sink.getClass().getName());
    }

    /** A folder where the file should be: the sink fails exactly as the FileWriter it is. */
    public static void folder() throws Exception {
        File folder = new File("folder");
        folder.mkdirs();
        String sink = thrown(() -> Files.asCharSink(folder, StandardCharsets.UTF_8).write("x"));
        String writer = thrown(() -> new FileWriter(folder, StandardCharsets.UTF_8).close());
        out("same=" + sink.equals(writer));
    }

    /** Another charset is not the model's: counted, and its placeholder refuses. */
    public static void charset() throws Exception {
        Files.asCharSink(new File("latin.txt"), StandardCharsets.ISO_8859_1).write("x");
        out("charset=returned");
    }

    /** A File subclass names whatever its overrides say: counted. */
    public static void subclass() throws Exception {
        Files.asCharSink(new File("sub.txt") {
            @Override public String getPath() { return "other.txt"; }
        }, StandardCharsets.UTF_8).write("x");
        out("subclass=returned");
    }

    /** The other members of the same sink count: nothing is written, nothing opens. */
    public static void members() throws Exception {
        CharSink sink = Files.asCharSink(new File("lines.txt"), StandardCharsets.UTF_8);
        sink.writeLines(java.util.List.of("a"));
        out("members=returned");
    }

    public static void stream() throws Exception {
        Files.asCharSink(new File("stream.txt"), StandardCharsets.UTF_8).openStream().write("x");
        out("stream=returned");
    }

    /** A mod's CharSequence, whose toString Guava would run with the file truncated. */
    public static void sequence() throws Exception {
        boolean[] ran = {false};
        CharSequence text = new CharSequence() {
            public int length() { ran[0] = true; return 1; }
            public char charAt(int i) { ran[0] = true; return 'x'; }
            public CharSequence subSequence(int a, int b) { ran[0] = true; return this; }
            public String toString() { ran[0] = true; return "x"; }
        };
        Files.asCharSink(new File("seq.txt"), StandardCharsets.UTF_8).write(text);
        out("sequence=" + ran[0]);
    }

    /** Guava checks the text before it opens the file, so the old contents stay. */
    public static void nothing() throws Exception {
        File file = new File("null.txt");
        CharSink sink = Files.asCharSink(file, StandardCharsets.UTF_8);
        sink.write("kept");
        out(thrown(() -> sink.write(null)) + "/" + read(file));
    }

    /** A lone surrogate is the encoder's '?', which the model leaves to a count. */
    public static void surrogate() throws Exception {
        Files.asCharSink(new File("sur.txt"), StandardCharsets.UTF_8).write("\ud800");
        out("surrogate=returned");
    }

    /**
     * The file system is already unknown (a counted Guava write): the save counts each step it
     * could not deliver, and the mod goes on.
     */
    public static void unknown() throws Exception {
        Files.write(new byte[] {120}, new File("first.bin"));
        Files.asCharSink(new File("late.txt"), StandardCharsets.UTF_8).write("late");
        out("unknown=returned");
    }

    /** Reflection reaches Guava's own code: counted, never run. */
    public static void reflection() throws Exception {
        CharSink sink = Files.asCharSink(new File("reflect.txt"), StandardCharsets.UTF_8);
        CharSink.class.getMethod("write", CharSequence.class).invoke(sink, "x");
        out("reflection=returned");
    }
}
