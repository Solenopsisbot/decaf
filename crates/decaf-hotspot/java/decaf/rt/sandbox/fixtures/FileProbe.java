package sandboxprobe;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.FileReader;
import java.io.FileWriter;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.io.OutputStreamWriter;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.Arrays;

/**
 * H6 (docs/hotspot/sandbox.md, "File streams"): JDK file streams as the eight corpus jars use
 * them. `sandbox::tests` runs each method on HotSpot and in the interpreter and requires the
 * same answer, the same counted calls and no refusal. Every path is relative, so a stream that
 * reached the host would create a file below the test's working directory, which it checks.
 */
public final class FileProbe {
    private FileProbe() {}

    private static String failure(Throwable e) {
        return e.getClass().getName() + ": " + e.getMessage();
    }

    /** FileOutputStream's three writes, then a whole-file read through Files. */
    public static String outputBytes() throws Exception {
        File file = new File("config/h6-fs-out.bin");
        try (var out = new FileOutputStream(file)) {
            out.write(new byte[] {1, 2, 3});
            out.write(65);
            out.write(new byte[] {9, 66, 67, 9}, 1, 2);
            out.flush();
        }
        return Arrays.toString(Files.readAllBytes(file.toPath()));
    }

    /** A second stream over the same file truncates it; the path form of the constructor. */
    public static String outputTruncates() throws Exception {
        try (var out = new FileOutputStream("config/h6-fs-trunc.bin")) {
            out.write(new byte[] {1, 2, 3, 4});
        }
        try (var out = new FileOutputStream("config/h6-fs-trunc.bin")) {
            out.write(7);
        }
        return Arrays.toString(Files.readAllBytes(Path.of("config/h6-fs-trunc.bin")));
    }

    /** Bytes another stream wrote are visible to a later reader in the same run. */
    public static String inputBytes() throws Exception {
        Files.write(Path.of("config/h6-fs-in.bin"), new byte[] {10, 20, 30, 40, 50, -1});
        try (var in = new FileInputStream(new File("config/h6-fs-in.bin"))) {
            StringBuilder out = new StringBuilder();
            out.append(in.available()).append(' ');
            out.append(in.read()).append(' ');
            byte[] buffer = new byte[2];
            out.append(in.read(buffer)).append(Arrays.toString(buffer)).append(' ');
            out.append(in.skip(1)).append(' ');
            out.append(Arrays.toString(in.readAllBytes())).append(' ');
            out.append(in.read());
            return out.toString();
        }
    }

    public static String inputMissing() {
        try (var in = new FileInputStream("config/h6-fs-missing.bin")) {
            return "opened";
        } catch (Exception e) {
            return failure(e);
        }
    }

    public static String writeAfterClose() throws Exception {
        var out = new FileOutputStream("config/h6-fs-closed.bin");
        out.close();
        try {
            out.write(new byte[] {1});
            return "written";
        } catch (Exception e) {
            return failure(e);
        }
    }

    /** clientsort and Xaero's: an OutputStreamWriter over a FileOutputStream, read back through readers. */
    public static String wrappedText() throws Exception {
        File file = new File("config/h6-fs-wrapped.txt");
        var writer = new OutputStreamWriter(new FileOutputStream(file), StandardCharsets.UTF_8);
        writer.write("alpha=1\nbeta=2\n");
        writer.close();
        try (var reader = new BufferedReader(new InputStreamReader(new FileInputStream(file), StandardCharsets.UTF_8))) {
            return reader.readLine() + "|" + reader.readLine() + "|" + reader.readLine();
        }
    }

    /** PatPat: FileWriter with a charset, then FileReader. */
    public static String writerAndReader() throws Exception {
        File file = new File("config/h6-fs-writer.txt");
        try (var writer = new FileWriter(file, StandardCharsets.UTF_8)) {
            writer.write("héllo");
            writer.write("abcdef", 1, 3);
            writer.write('!');
        }
        try (var reader = new BufferedReader(new FileReader(file))) {
            return reader.readLine();
        }
    }

    /**
     * Realpack-r13: lithium's Mixin plugin, first in every launch, writes its default config
     * through a leading {@code ./}: {@code exists}, the parent's {@code exists}/{@code mkdirs},
     * then a {@code FileWriter} over the {@code File}. A leading {@code ./} is the game folder.
     */
    public static String leadingDot() throws Exception {
        File file = new File("./config/h6-fs-leading-dot.properties");
        boolean existed = file.exists();
        File dir = file.getParentFile();
        boolean dirExisted = dir.exists();
        boolean made = dir.mkdirs();
        try (var writer = new FileWriter(file)) {
            writer.write("a=b\n");
        }
        try (var reader = new BufferedReader(new FileReader("./config/h6-fs-leading-dot.properties"))) {
            return existed + "|" + dirExisted + "|" + made + "|" + reader.readLine();
        }
    }

    /**
     * Realpack-r13: modernfix asks {@code Files.exists} of a file under the user's home, outside
     * the modelled roots. The call is counted, but it only reads, so it changes no file: the
     * config written and read back after it is still answered.
     */
    public static String outsideExists() throws Exception {
        Files.exists(Path.of("/horizon/home/.minecraft/global/h6-fs-outside.properties"));
        Path path = Path.of("config/h6-fs-outside.properties");
        Files.writeString(path, "a=b");
        try (var in = Files.newInputStream(path)) {
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
    }

    /**
     * Realpack-r13 review (B1): a leading {@code ./} run that takes the text past PATH_MAX. Linux
     * refuses a path string of 4096 bytes or more ("File name too long") whatever it holds, so
     * the stream constructors must count these opens, not read the {@code ./} away and open the
     * 4055-byte rest (made here through the plain spelling, answered).
     */
    public static String longDot() throws Exception {
        String d = "d".repeat(250);
        StringBuilder dir = new StringBuilder("config/h6-fs-long");
        for (int i = 1; i <= 16; i++) dir.append('/').append(d).append(i % 10);
        String rest = dir + "/f.txt";
        new File(dir.toString()).mkdirs();
        Files.writeString(Path.of(rest), "x");
        String dotted = "./".repeat(30) + rest;
        return rest.length() + "|" + dotted.length() + "|" + opened(() -> new FileReader(dotted)) + "|"
                + opened(() -> new FileWriter(dotted.replace("f.txt", "w.txt")));
    }

    public static String readerChars() throws Exception {
        Files.writeString(Path.of("config/h6-fs-chars.txt"), "xyz");
        try (var reader = new FileReader("config/h6-fs-chars.txt")) {
            return "" + (char) reader.read() + reader.ready();
        }
    }

    /** Sound Physics Remastered: Files.newOutputStream with CREATE, TRUNCATE_EXISTING under a PrintWriter. */
    public static String channelOutput() throws Exception {
        Path path = Path.of("config/h6-fs-channel.properties");
        try (OutputStream out = Files.newOutputStream(path, StandardOpenOption.CREATE,
                StandardOpenOption.TRUNCATE_EXISTING); var writer = new PrintWriter(out)) {
            writer.println("a=1");
            writer.print("b");
        }
        return Files.readString(path);
    }

    /** e4mc and PatPat: Files.newInputStream. */
    public static String channelInput() throws Exception {
        Path path = Path.of("config/h6-fs-channel-in.txt");
        Files.writeString(path, "chan");
        try (InputStream in = Files.newInputStream(path)) {
            return new String(in.readAllBytes(), StandardCharsets.UTF_8) + in.read();
        }
    }

    /** On JDK 25 Unix, CREATE alone leaves an input stream read-only. */
    public static String channelCreate() throws Exception {
        Path path = Path.of("config/h6-fs-create.properties");
        Files.writeString(path, "flag=false\n");
        var props = new java.util.Properties();
        try (InputStream in = Files.newInputStream(path, StandardOpenOption.CREATE)) {
            props.load(in);
        }
        return props.getProperty("flag") + "|" + Files.readString(path);
    }

    public static String channelCreateMissing() throws Exception {
        Path path = Path.of("config/h6-fs-create-missing");
        try (InputStream in = Files.newInputStream(path, StandardOpenOption.CREATE)) {
            return "opened";
        } catch (java.nio.file.NoSuchFileException missing) {
            return failure(missing) + "|" + Files.exists(path);
        }
    }

    /** A second open and a directory still count. Only the first stream can read. */
    public static String channelCreateGates() throws Exception {
        Path path = Path.of("config/h6-fs-create.bin");
        Files.write(path, new byte[] {-1, 0, 42});
        try (InputStream in = Files.newInputStream(path, StandardOpenOption.CREATE)) {
            Files.newInputStream(path, StandardOpenOption.CREATE);
            Files.newInputStream(Path.of("config"), StandardOpenOption.CREATE);
            return Arrays.toString(in.readAllBytes());
        }
    }

    /** The mixed array still sets the epoch. Even the singleton counts after it. */
    public static String channelCreateMixed() throws Exception {
        Path path = Path.of("config/h6-fs-create-mixed");
        Files.writeString(path, "known");
        Files.newInputStream(path, StandardOpenOption.CREATE, StandardOpenOption.READ);
        Files.newInputStream(path, StandardOpenOption.CREATE);
        return "done";
    }

    /** An option set the interpreter does not model is counted; its stream is never used. */
    public static String channelCounted() throws Exception {
        OutputStream out = Files.newOutputStream(Path.of("config/h6-fs-append.txt"), StandardOpenOption.APPEND);
        return "opened";
    }

    /** An appending FileOutputStream is counted (the model has no symlink table). */
    public static String appendCounted() throws Exception {
        var out = new FileOutputStream("config/h6-fs-append.bin", true);
        return "opened";
    }

    interface Opener {
        FileOutputStream open(String path) throws java.io.IOException;
    }

    /** A constructor reference reaches the same model as {@code new}. */
    public static String methodRef() throws Exception {
        Opener opener = FileOutputStream::new;
        try (var out = opener.open("config/h6-fs-ref.bin")) {
            out.write(5);
        }
        return Arrays.toString(Files.readAllBytes(Path.of("config/h6-fs-ref.bin")));
    }

    /** getChannel has no model on either side: counted, and the probe never uses the channel. */
    public static String channelOfStream() throws Exception {
        var out = new FileOutputStream("config/h6-fs-getchannel.bin");
        out.getChannel();
        return "done";
    }

    /** What a mod's FileOutputStream subclass would open stays refused. */
    static final class Sub extends FileOutputStream {
        Sub() throws java.io.FileNotFoundException {
            super("config/h6-fs-sub.bin");
        }
    }

    public static String subclassRefused() throws Exception {
        new Sub().close();
        return "opened";
    }

    /** The modelled object is a FileOutputStream to the mod: instanceof, casts and its own toString. */
    public static String identityChecks() throws Exception {
        Object out = new FileOutputStream("config/h6-fs-identity.bin");
        boolean prefix = out.toString().startsWith("java.io.FileOutputStream@");
        return (out instanceof FileOutputStream) + " " + (out instanceof OutputStream) + " " + prefix;
    }

    // ---- review round: answers that must be Java's or counted ----------------------------

    interface Step {
        Object run() throws Exception;
    }

    private static String attempt(Step step) {
        try {
            Object value = step.run();
            return value == null ? "ok" : String.valueOf(value);
        } catch (Exception e) {
            return failure(e);
        }
    }

    /**
     * A counted call answers with a placeholder whose text is no answer at all, so a probe of
     * one reports only whether it returned or what it threw. A counted number or {@code Class}
     * has no placeholder on HotSpot and is refused at the call (`decaf.rt.Refused`, an
     * {@code Error} the JDK never throws here); the test lists each expected refusal.
     */
    private static String opened(Step step) {
        try {
            step.run();
            return "opened";
        } catch (Exception e) {
            return failure(e);
        } catch (Error e) {
            return e.getClass().getName();
        }
    }

    /** Item 1: an appending FileWriter starts from the file, and a new writer from UTF-8. */
    public static String appendAfterStream() throws Exception {
        File file = new File("config/h6-fs-append-after.txt");
        try (var out = new FileOutputStream(file)) {
            out.write("abc".getBytes(StandardCharsets.UTF_8));
        }
        try (var writer = new FileWriter(file, true)) {
            writer.write("d");
        }
        // Round 4: read before the Latin-1 writer, which HotSpot counts (setting the epoch).
        String appended = Files.readString(file.toPath());
        File latin = new File("config/h6-fs-charset.txt");
        try (var writer = new FileWriter(latin, StandardCharsets.ISO_8859_1)) {
            writer.write("\u00e9");
        }
        try (var writer = new FileWriter(latin)) {
            writer.write("\u00e9");
        }
        return appended + "|" + opened(() -> Arrays.toString(Files.readAllBytes(latin.toPath())));
    }

    /** Item 1 across ticks: the test runs these three with a collection point between each. */
    public static String tickWrite() throws Exception {
        try (var writer = new FileWriter("config/h6-fs-tick.txt")) {
            writer.write("a");
        }
        return "written";
    }

    public static String tickReplace() throws Exception {
        Files.writeString(Path.of("config/h6-fs-tick.txt"), "Z");
        return "replaced";
    }

    public static String tickAppend() throws Exception {
        try (var writer = new FileWriter("config/h6-fs-tick.txt", true)) {
            writer.write("b");
        }
        return Files.readString(Path.of("config/h6-fs-tick.txt"));
    }

    /** Item 2: a reader charset other than UTF-8 is counted; a closed reader fails. */
    public static String readerChecks() throws Exception {
        Files.write(Path.of("config/h6-fs-e9.bin"), new byte[] {(byte) 0xe9});
        String latin = opened(() -> new FileReader("config/h6-fs-e9.bin", StandardCharsets.ISO_8859_1));
        Files.writeString(Path.of("config/h6-fs-closed.txt"), "xy");
        var reader = new FileReader("config/h6-fs-closed.txt");
        reader.close();
        // HotSpot counts every call on a closed stream but `close` (review round 2), and a
        // counted number refuses at use, so the probe only asks whether each call returned.
        return latin + "|" + opened(() -> reader.read()) + "|" + opened(() -> reader.ready()) + "|" + opened(() -> reader.skip(1));
    }

    /** Item 4: directories are counted, missing files and folders throw; nothing opens. */
    public static String openChecks() throws Exception {
        Files.createDirectories(Path.of("config/h6-fs-dir"));
        return opened(() -> new FileInputStream("config/h6-fs-none.bin")) + "|"
                + opened(() -> new FileReader("config/h6-fs-none.bin")) + "|"
                + opened(() -> new FileInputStream("config/h6-fs-dir")) + "|"
                + opened(() -> new FileWriter("config/h6-fs-nope/x.txt")) + "|"
                + opened(() -> new FileOutputStream("config/h6-fs-dir")) + "|"
                + opened(() -> new FileWriter("config/h6-fs-dir")) + "|"
                + Files.isDirectory(Path.of("config/h6-fs-dir"));
    }

    /** Item 4: FileWriter's operand checks and closed state, in Java's order and words. */
    public static String writerChecks() throws Exception {
        Path path = Path.of("config/h6-fs-writer-checks.txt");
        var writer = new FileWriter(path.toFile());
        String range = attempt(() -> { writer.write("abc", 1, 10); return null; });
        String negative = attempt(() -> { writer.write("abc", 0, -1); return null; });
        String nothing = attempt(() -> { writer.write((String) null); return null; });
        String nothing3 = attempt(() -> { writer.write((String) null, 0, 1); return null; });
        writer.write(0x10041);
        writer.close();
        return range + "|" + negative + "|" + nothing + "|" + nothing3 + "|"
                + attempt(() -> { writer.write("x"); return null; }) + "|"
                + attempt(() -> { writer.flush(); return null; }) + "|"
                + attempt(() -> { writer.close(); return null; }) + "|"
                // HotSpot counted the bad-range writes, so the file is unknown there: open it.
                + opened(() -> new FileInputStream(path.toFile()));
    }

    /** Items 4 and 5: zero-length calls after close, and out-of-range reads and writes. */
    public static String zeroAndBounds() throws Exception {
        Path path = Path.of("config/h6-fs-zero.bin");
        var out = new FileOutputStream(path.toFile());
        String outOfRange = attempt(() -> { out.write(new byte[1], 0, 5); return null; });
        out.close();
        String zero = attempt(() -> { out.write(new byte[1], 0, 0); return null; }) + "|"
                + attempt(() -> { out.write(new byte[0]); return null; });
        Files.write(path, new byte[] {1});
        var in = new FileInputStream(path.toFile());
        String readRange = opened(() -> in.read(new byte[1], 0, 5));
        in.close();
        // Counted numbers refuse at use on HotSpot: the reads only report whether they returned.
        // Round 4: under the epoch the channel open is counted too, and a counted stream is a
        // placeholder on HotSpot, so the open, close and read run inside `opened`.
        return outOfRange + "|" + zero + "|" + readRange + "|" + opened(() -> in.read(new byte[1], 0, 0))
                + "|" + opened(() -> in.read(new byte[0])) + "|" + opened(() -> {
                    var channel = Files.newInputStream(path);
                    channel.close();
                    return channel.read();
                });
    }

    /** Item 4 (counted write): a lone surrogate leaves the file unknown, so later reads count. */
    public static String surrogate() throws Exception {
        Path path = Path.of("config/h6-fs-surrogate.txt");
        try (var writer = new FileWriter(path.toFile())) {
            writer.write(0xD800);
        }
        // A counted String has no placeholder HotSpot can hand back (it refuses at use), so the
        // later observations are a size and an open, both counted on both sides.
        // Review round 3: the counted reader is closed (its close counted): a counted stream holds
        // its file until it closes, and the replacing writer below would be a second open.
        String after = opened(() -> Files.size(path)) + "|"
                + opened(() -> { new FileReader(path.toFile()).close(); return null; });
        // Round 4, rule 3: the replacing writer is a write onto an unknown target, counted on
        // both sides, so the read after it is counted too (JDK 25: "known").
        try (var writer = new FileWriter(path.toFile())) {
            writer.write("known");
        }
        return after + "|" + opened(() -> Files.readString(path));
    }

    /**
     * Item 2: the stand-ins report their JDK classes (HotSpot only; the interpreter's are its
     * own). A `Files` channel stream's class is counted instead ({@link #channelClass}).
     */
    public static String standInClasses() throws Exception {
        Path path = Path.of("config/h6-fs-classes.bin");
        Files.write(path, new byte[] {1});
        try (var out = new FileOutputStream("config/h6-fs-classes-out.bin");
                var in = new FileInputStream(path.toFile());
                var writer = new FileWriter("config/h6-fs-classes.txt")) {
            Object any = out;
            return out.getClass().getName() + " " + in.getClass().getName() + " "
                    + writer.getClass().getName() + " " + (any.getClass() == FileOutputStream.class);
        }
    }

    // ---- review round 2: HotSpot answers an allow-list and counts the rest -------------------

    /** `Object::getClass` as a method reference reports the JDK class, as `getClass()` does. */
    public static String classByReference() throws Exception {
        java.util.function.Function<Object, Class<?>> classOf = Object::getClass;
        try (var out = new FileOutputStream("config/h6-fs-ref-class.bin")) {
            return classOf.apply(out).getName();
        }
    }

    /** `getClass` through reflection on a stand-in is counted. */
    public static String classByReflection() throws Exception {
        try (var out = new FileOutputStream("config/h6-fs-reflect-class.bin")) {
            return opened(() -> Object.class.getMethod("getClass").invoke(out));
        }
    }

    /**
     * A `Files` channel stream's class: its JDK class is no superclass of the stand-in, so
     * HotSpot counts the call, and a counted `Class` has no placeholder: refused at return.
     */
    public static String channelClass() throws Exception {
        try (OutputStream out = Files.newOutputStream(Path.of("config/h6-fs-chan-class.bin"))) {
            return opened(() -> out.getClass());
        }
    }

    /** `Reader.read(CharBuffer)` is counted. */
    public static String readerCharBuffer() throws Exception {
        Files.writeString(Path.of("config/h6-fs-cb.txt"), "ab");
        try (var reader = new FileReader("config/h6-fs-cb.txt")) {
            return opened(() -> reader.read(java.nio.CharBuffer.allocate(4)));
        }
    }

    /** A second stream open on one file is counted, and the file is then unknown. */
    public static String secondStream() throws Exception {
        var first = new FileOutputStream("config/h6-fs-second.bin");
        String second = opened(() -> new FileOutputStream("config/h6-fs-second.bin"));
        first.close();
        return second + "|" + opened(() -> new FileInputStream("config/h6-fs-second.bin"));
    }

    /** Item #1: an appending `FileWriter(File, Charset, boolean)` appends (JDK: "abcd"). */
    public static String appendCharset() throws Exception {
        File file = new File("config/h6-fs-append-cs.txt");
        Files.writeString(file.toPath(), "abc");
        try (var writer = new FileWriter(file, StandardCharsets.UTF_8, true)) {
            writer.write("d");
        }
        return Files.readString(file.toPath());
    }

    /** Item #5: a null name or charset is counted (the JDK throws its own NPE). */
    public static String nullOpens() throws Exception {
        return opened(() -> new FileWriter((String) null)) + "|"
                + opened(() -> new FileWriter(new File("config/h6-fs-null.txt"), (java.nio.charset.Charset) null));
    }

    /** Item #3: a whole-file write in another charset leaves the file unknown. */
    public static String charsetWrite() throws Exception {
        Path path = Path.of("config/h6-fs-latin-w.txt");
        Files.writeString(path, "\u00e9", StandardCharsets.ISO_8859_1);
        return opened(() -> new FileInputStream(path.toFile()));
    }

    /** Item #4: a whole-file write under an open stream is counted; the file is then unknown. */
    public static String writeUnderStream() throws Exception {
        Path path = Path.of("config/h6-fs-under.txt");
        OutputStream out = Files.newOutputStream(path);
        String under = opened(() -> Files.writeString(path, "hello"));
        out.close();
        return under + "|" + opened(() -> new FileInputStream(path.toFile()));
    }

    /** Item #4: `Files.newOutputStream` with an option the model does not answer is counted. */
    public static String channelOptions() throws Exception {
        Files.createDirectories(Path.of("config/h6-fs-dir"));
        return opened(() -> Files.newOutputStream(Path.of("config/h6-fs-nope/x.bin"))) + "|"
                + opened(() -> Files.newOutputStream(Path.of("config/h6-fs-dir"))) + "|"
                + opened(() -> Files.newInputStream(Path.of("config/h6-fs-dir")));
    }

    /** Item #9: a lone half of a surrogate pair through `write(String, int, int)` is counted. */
    public static String splitPair() throws Exception {
        try (var writer = new FileWriter("config/h6-fs-split.txt")) {
            return opened(() -> { writer.write("\uD83D\uDE00", 0, 1); return null; });
        }
    }

    /** Items #2 and #9: a supplementary character through `FileReader.read()` is counted. */
    public static String supplementaryRead() throws Exception {
        Files.writeString(Path.of("config/h6-fs-sup.txt"), "\uD83D\uDE00x");
        try (var reader = new FileReader("config/h6-fs-sup.txt")) {
            return opened(() -> reader.read());
        }
    }

    /** Item #6: a stream held across collection points keeps its rows (JDK: "ab"). */
    private static FileWriter held;

    public static String heldOpen() throws Exception {
        held = new FileWriter("config/h6-fs-held.txt");
        held.write("a");
        return "open";
    }

    public static String heldClose() throws Exception {
        held.write("b");
        held.close();
        held = null;
        return Files.readString(Path.of("config/h6-fs-held.txt"));
    }

    /** Item 6: the bulk read's checks (HotSpot only; the interpreter counts a bulk read). */
    public static String bulkReadChecks() throws Exception {
        Files.writeString(Path.of("config/h6-fs-bulk.txt"), "xy");
        try (var open = new FileReader("config/h6-fs-bulk.txt")) {
            return attempt(() -> open.read(new char[1], 0, 0));
        }
    }

    /**
     * Review round 3 (finding 4): a bulk read on a closed {@code FileReader} is counted before
     * any check runs in Java (JDK 25: {@code IOException: Stream closed}); its {@code int} has
     * no placeholder. These were {@link #bulkReadChecks}' later cases, one probe each.
     */
    public static String bulkReadClosedRange() throws Exception {
        Files.writeString(Path.of("config/h6-fs-bulkc.txt"), "xy");
        var closed = new FileReader("config/h6-fs-bulkc.txt");
        closed.close();
        return opened(() -> closed.read(new char[1], 0, 5));
    }

    public static String bulkReadClosedZero() throws Exception {
        Files.writeString(Path.of("config/h6-fs-bulkz.txt"), "xy");
        var closed = new FileReader("config/h6-fs-bulkz.txt");
        closed.close();
        return opened(() -> closed.read(new char[1], 0, 0));
    }

    /**
     * Review round 3 (finding 4): a bad range on an open {@code FileReader}'s bulk read is
     * counted before any check runs in Java (JDK 25: {@code IndexOutOfBoundsException}). Its
     * {@code int} has no placeholder, so HotSpot refuses; it was {@link #bulkReadChecks}' first
     * case, split out so the cases after it still run.
     */
    public static String bulkReadRange() throws Exception {
        Files.writeString(Path.of("config/h6-fs-bulkr.txt"), "xy");
        try (var open = new FileReader("config/h6-fs-bulkr.txt")) {
            return opened(() -> open.read(new char[1], 0, 5));
        }
    }

    /** Item 4: Files.newOutputStream's out-of-range write and zero-length write after close. */
    public static String channelWrites() throws Exception {
        OutputStream out = Files.newOutputStream(Path.of("config/h6-fs-chan-w.bin"));
        String range = attempt(() -> { out.write(new byte[1], 0, 5); return null; });
        out.close();
        return range + "|" + attempt(() -> { out.write(new byte[0]); return null; });
    }

    // ---- null receivers at boundary sites (entityculling's TRansition) ----------------------

    interface Startable {
        void start();
    }

    // JDK 25, resource "AB": copy consumes only the suffix and leaves the stream open at EOF.
    public static String resourceCopy() throws Exception {
        Path target = Path.of("config/h6-fs-default.toml");
        try (InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt")) {
            long size = Files.copy(in, target);
            return size + "|" + Files.readString(target) + "|" + in.read();
        }
    }

    public static String resourceCopySuffix() throws Exception {
        Path target = Path.of("config/h6-fs-suffix.toml");
        try (InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt")) {
            int first = in.read();
            long size = Files.copy(in, target);
            long empty = Files.copy(in, Path.of("config/h6-fs-empty.toml"));
            return first + "|" + size + "|" + Files.readString(target) + "|" + empty + "|" + in.read();
        }
    }

    public static String resourceCopyExisting() throws Exception {
        Path target = Files.writeString(Path.of("config/h6-fs-existing.toml"), "old");
        try (InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt")) {
            return opened(() -> Files.copy(in, target)) + "|" + in.read();
        }
    }

    public static String resourceCopyUnknown() throws Exception {
        Path target = Path.of("config/h6-fs-unknown.toml");
        try (InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt")) {
            return opened(() -> Files.writeString(target, "x", StandardCharsets.ISO_8859_1))
                    + "|" + opened(() -> Files.copy(in, target)) + "|" + in.read();
        }
    }

    public static String resourceCopyBulk() throws Exception {
        try (InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt")) {
            in.read(new byte[1]);
            return opened(() -> Files.copy(in, Path.of("config/h6-fs-bulk.toml"))) + "|" + in.read();
        }
    }

    public static String resourceCopyClosed() throws Exception {
        InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt");
        in.close();
        return opened(() -> Files.copy(in, Path.of("config/h6-fs-closed.toml")));
    }

    public static String resourceCopyOption() throws Exception {
        try (InputStream in = FileProbe.class.getResourceAsStream("/sandbox-probe.txt")) {
            return opened(() -> Files.copy(in, Path.of("config/h6-fs-option.toml"),
                    StandardCopyOption.REPLACE_EXISTING)) + "|" + in.read();
        }
    }

    private static final class CallerStream extends InputStream {
        boolean called;
        @Override public int read() { called = true; return -1; }
        @Override public long transferTo(OutputStream out) { called = true; return 0; }
    }

    public static String resourceCopyCaller() {
        CallerStream in = new CallerStream();
        return opened(() -> Files.copy(in, Path.of("config/h6-fs-caller.toml"))) + "|" + in.called;
    }

    public static String atomicMoveSiblings() throws Exception {
        Path from = Path.of("config/h6-fs-atomic.tmp");
        Path to = Path.of("config/h6-fs-atomic.txt");
        Files.writeString(from, "first");
        Path one = Files.move(from, to, StandardCopyOption.ATOMIC_MOVE);
        String first = (one == to) + "|" + Files.exists(from) + "|" + Files.readString(to);
        Files.writeString(from, "second");
        Path two = Files.move(from, to, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        return first + "|" + (two == to) + "|" + Files.exists(from) + "|" + Files.readString(to);
    }

    public static String atomicMoveAcrossDirectories() throws Exception {
        Path from = Path.of("config/h6-fs-cross.tmp");
        Path to = Path.of("h6-fs-cross.txt");
        Files.writeString(from, "first");
        return opened(() -> Files.move(from, to, StandardCopyOption.ATOMIC_MOVE))
                + "|" + opened(() -> Files.exists(from));
    }

    public static String atomicMoveUnderReader() throws Exception {
        Path from = Path.of("config/h6-fs-held.tmp");
        Path to = Path.of("config/h6-fs-held-target.txt");
        Files.writeString(from, "first");
        Files.writeString(to, "held");
        String moved;
        try (var in = Files.newInputStream(to)) {
            moved = opened(() -> Files.move(from, to, StandardCopyOption.ATOMIC_MOVE));
        }
        return moved + "|" + opened(() -> Files.readString(from));
    }

    public static String atomicMoveAfterUnknown() throws Exception {
        Path from = Path.of("config/h6-fs-unknown.tmp");
        Path to = Path.of("config/h6-fs-unknown.txt");
        Files.writeString(from, "first");
        Files.writeString(to, "held");
        return opened(() -> Files.writeString(Path.of("config/h6-fs-unrelated.txt"), "x",
                StandardCharsets.ISO_8859_1))
                + "|" + opened(() -> Files.move(from, to, StandardCopyOption.ATOMIC_MOVE))
                + "|" + opened(() -> Files.readString(to));
    }

    // ---- Review round 3: count by default ------------------------------------------------

    /** Finding 1: a counted copy marks both ends; the read after it is counted (JDK: "A"). */
    public static String r3Copy() throws Exception {
        Path a = Path.of("config/h6-fs-r3a.txt");
        Path b = Path.of("config/h6-fs-r3b.txt");
        Files.writeString(a, "A");
        Files.writeString(b, "B");
        return opened(() -> Files.copy(a, b, java.nio.file.StandardCopyOption.REPLACE_EXISTING)) + "|"
                + opened(() -> Files.readString(b)) + "|" + opened(() -> Files.readString(a));
    }

    /** Finding 1: a counted move and rename mark what they name, and a listing of their directory. */
    public static String r3Move() throws Exception {
        Files.createDirectories(Path.of("config/h6-fs-r3m"));
        Path a = Path.of("config/h6-fs-r3m/a.txt");
        Files.writeString(a, "A");
        File c = new File("config/h6-fs-r3m/c.txt");
        Files.writeString(c.toPath(), "C");
        return opened(() -> Files.move(a, Path.of("config/h6-fs-r3m/b.txt"))) + "|"
                + opened(() -> Files.exists(a)) + "|"
                + opened(() -> c.renameTo(new File("config/h6-fs-r3m/d.txt"))) + "|"
                + opened(() -> Files.readString(c.toPath())) + "|"
                + opened(() -> Files.list(Path.of("config/h6-fs-r3m")));
    }

    /**
     * Finding 2: a counted writer keeps its file. The whole-file write under it, its own write
     * and close, and the read after are counted (JDK: "HELLO!!").
     */
    public static String r3CountedWriter() throws Exception {
        Path p = Path.of("config/h6-fs-r3w.txt");
        Files.writeString(p, "x");
        FileWriter w = new FileWriter(p.toFile(), StandardCharsets.ISO_8859_1);
        return opened(() -> { w.write("HELLO!!"); return null; }) + "|"
                + opened(() -> Files.writeString(p, "reset")) + "|"
                + opened(() -> { w.close(); return null; }) + "|"
                + opened(() -> Files.readString(p));
    }

    /** Finding 2: an appending FileOutputStream is counted, and keeps its file (JDK: "resetA"). */
    public static String r3AppendStream() throws Exception {
        Path p = Path.of("config/h6-fs-r3f.txt");
        Files.writeString(p, "x");
        OutputStream out = new FileOutputStream(p.toFile(), true);
        return opened(() -> Files.writeString(p, "reset")) + "|"
                + opened(() -> { out.write(65); return null; }) + "|"
                + opened(() -> { out.close(); return null; }) + "|"
                + opened(() -> Files.readString(p));
    }

    /**
     * Finding 3: paths the lexical model could get wrong. JDK 25: "/etc (Is a directory)",
     * "Invalid file path", "(No such file or directory)", "(Not a directory)".
     */
    public static String r3Paths() throws Exception {
        Files.writeString(Path.of("config/h6-fs-r3p.txt"), "p");
        return opened(() -> new FileOutputStream("/etc")) + "|"
                + opened(() -> new FileOutputStream("config/h6-fs-r3\0p.txt")) + "|"
                + opened(() -> new FileInputStream("config/h6-fs-none/../h6-fs-r3p.txt")) + "|"
                + opened(() -> Files.readString(Path.of("config/./h6-fs-r3p.txt"))) + "|"
                + opened(() -> new FileWriter("config/h6-fs-r3p.txt/x")) + "|"
                + opened(() -> new File("config/h6-fs-r3\0p.txt").exists());
    }

    /**
     * Finding 4: no check runs in Java before the session decides. A null array and a bad range
     * on a channel stream, and an append past the end, are counted.
     */
    public static String r3NoJavaChecks() throws Exception {
        Path p = Path.of("config/h6-fs-r3n.bin");
        String channel;
        try (OutputStream out = Files.newOutputStream(p)) {
            channel = opened(() -> { out.write((byte[]) null, 0, 1); return null; }) + "|"
                    + opened(() -> { out.write((byte[]) null); return null; });
        }
        Path t = Path.of("config/h6-fs-r3t.txt");
        try (FileWriter w = new FileWriter(t.toFile())) {
            return channel + "|" + opened(() -> w.append("abc", 0, 10));
        }
    }

    /** Finding 4: a null char array to a FileReader's bulk read is counted (an int: refused). */
    public static String r3NullChars() throws Exception {
        Path p = Path.of("config/h6-fs-r3c.txt");
        Files.writeString(p, "abc");
        try (FileReader r = new FileReader(p.toFile())) {
            return opened(() -> r.read((char[]) null, 0, 1));
        }
    }

    /**
     * Finding 6: a whole-file read or stat under an open writer is counted (JDK: the encoder
     * flushes 8192 bytes on its own). Round 11b: a whole-file write under an open reader goes
     * ahead and retires the reader (rule 4), as a write-open does.
     */
    public static String r3UnderStreams() throws Exception {
        Path w = Path.of("config/h6-fs-r3u.txt");
        String writer;
        try (FileWriter out = new FileWriter(w.toFile())) {
            out.write("hello");
            writer = opened(() -> Files.readString(w)) + "|" + opened(() -> Files.exists(w));
        }
        Path r = Path.of("config/h6-fs-r3v.txt");
        Files.writeString(r, "abc");
        try (FileReader in = new FileReader(r.toFile())) {
            return writer + "|" + opened(() -> Files.writeString(r, "XYZ"));
        }
    }

    /**
     * Finding 6: the buffered reader and writer are streams the session holds. A second stream
     * under `newBufferedWriter` ends what the first one may write uncounted; lines read through `newBufferedReader` are the
     * file's. (A whole-file write under `newBufferedReader` was counted too, until round 11b's
     * rule 4 let it retire the reader.)
     */
    public static String r3Buffered() throws Exception {
        Path p = Path.of("config/h6-fs-r3k.txt");
        String second;
        try (var bw = Files.newBufferedWriter(p)) {
            bw.write("one\ntwo");
            second = opened(() -> { new FileOutputStream(p.toFile()).close(); return null; });
        }
        return second;
    }

    /** {@link #r3Buffered}'s reader half, a scenario of its own since round 4 (the writer
     *  half's counted second stream sets the epoch). */
    public static String r3BufferedReader() throws Exception {
        Path q = Path.of("config/h6-fs-r3q.txt");
        Files.writeString(q, "one\ntwo");
        try (var br = Files.newBufferedReader(q)) {
            return br.readLine() + "," + br.readLine() + "," + br.readLine() + "|"
                    + opened(() -> Files.writeString(q, "x"));
        }
    }

    /** Finding 8: `unreflect(getClass)` is counted; a reflective write poisons its stream. */
    public static String r3Reflection() throws Exception {
        Path p = Path.of("config/h6-fs-r3r.bin");
        OutputStream out = new FileOutputStream(p.toFile());
        String handle = opened(() -> java.lang.invoke.MethodHandles.lookup()
                .unreflect(Object.class.getMethod("getClass")));
        String write = opened(() -> OutputStream.class.getMethod("write", int.class).invoke(out, 65));
        return handle + "|" + write + "|" + opened(() -> { out.write(66); return null; }) + "|"
                + opened(() -> { out.close(); return null; }) + "|" + opened(() -> Files.readAllBytes(p));
    }

    /** M7: Files.newOutputStream's write(int) is a byte at the stream's position. */
    public static String r3ChannelByte() throws Exception {
        Path p = Path.of("config/h6-fs-r3y.bin");
        try (OutputStream out = Files.newOutputStream(p)) {
            out.write(65);
            out.write(0x80);
            out.write(new byte[] {66}, 0, 1);
            out.write(0x1C3);
        }
        return Arrays.toString(Files.readAllBytes(p));
    }

    // ---- review round 4 (docs/hotspot/sandbox.md, "Files") ------------------------------

    /**
     * Rule 1, the epoch: a whole-file write in another charset is counted on the Java side
     * (`Models`), which makes every path unknown, so a read of a file written just before it
     * is counted too.
     */
    public static String r4Epoch() throws Exception {
        Path known = Path.of("config/h6-fs-r4k.txt");
        Files.writeString(known, "known");
        return opened(() -> Files.writeString(Path.of("config/h6-fs-r4l.txt"), "\u00e9",
                StandardCharsets.ISO_8859_1)) + "|" + opened(() -> Files.readString(known));
    }

    /** R3-M1: a null path is counted, never `Models`' own NPE (JDK: the helpful NPE). */
    public static String r4NullPath() throws Exception {
        return opened(() -> Files.newBufferedWriter((Path) null));
    }

    /** R3-H5: a lone surrogate in a `File`'s path is counted, never `Path.of`'s throw. */
    public static String r4SurrogateFile() throws Exception {
        return opened(() -> new File("config/h6-fs-r4\ud800.txt").listFiles());
    }

    /**
     * R3-H2 and R3-M3: a write below a missing parent (JDK: `NoSuchFileException`), over a
     * directory (JDK: "Is a directory"), and `Files.write(path, lines)` (which wrote an empty
     * file), all counted.
     */
    public static String r4Writes() throws Exception {
        Files.createDirectories(Path.of("config/h6-fs-r4dir"));
        return opened(() -> Files.writeString(Path.of("config/h6-fs-r4none/x.txt"), "x")) + "|"
                + opened(() -> Files.writeString(Path.of("config/h6-fs-r4dir"), "x")) + "|"
                + opened(() -> Files.write(Path.of("config/h6-fs-r4lines.txt"), java.util.List.of("a", "b")));
    }

    /** Rule 2: a leading `./` is counted (R3-M2's message), as is a 256-byte name. */
    public static String r4StrictPaths() throws Exception {
        Files.writeString(Path.of("config/h6-fs-r4s.txt"), "s");
        return opened(() -> Files.readString(Path.of("./config/h6-fs-r4s.txt"))) + "|"
                + opened(() -> Files.readString(Path.of("config/" + "n".repeat(256))));
    }

    // --- Review round 6: the round-5 re-review's probes on HotSpot ------------------------

    /** R5-H1: `DELETE_ON_CLOSE` is off `newInputStream`'s option list: counted, epoch set. */
    public static String r6DeleteOnClose() throws Exception {
        Path p = Path.of("config/h6-fs-r6-secret.txt");
        Files.writeString(p, "secret");
        return opened(() -> Files.newInputStream(p, StandardOpenOption.DELETE_ON_CLOSE)) + "|"
                + opened(() -> Files.readString(p));
    }

    /**
     * R5-H2: a boot-loader proxy is a mod's code, never JDK data. Its handler writes a file (JDK
     * 25 runs it on `poll`); the counted `poll` therefore sets the epoch, and the read after it
     * is counted.
     */
    public static String r6ProxyWatch() throws Exception {
        Path dst = Path.of("config/h6-fs-r6-proxy.txt");
        Files.writeString(dst, "old");
        var ws = (java.nio.file.WatchService) java.lang.reflect.Proxy.newProxyInstance(null,
                new Class<?>[] {java.nio.file.WatchService.class}, (self, method, args) -> {
                    Files.writeString(dst, "handler");
                    return null;
                });
        return opened(() -> ws.poll()) + "|" + opened(() -> Files.readString(dst));
    }

    /** R5-H2: the same for a proxy `BasicFileAttributes` (JDK 25 runs the handler on `size`). */
    public static String r6ProxyAttributes() throws Exception {
        Path dst = Path.of("config/h6-fs-r6-attrs.txt");
        Files.writeString(dst, "old");
        var attrs = (java.nio.file.attribute.BasicFileAttributes) java.lang.reflect.Proxy.newProxyInstance(null,
                new Class<?>[] {java.nio.file.attribute.BasicFileAttributes.class}, (self, method, args) -> {
                    Files.writeString(dst, "handler");
                    return 0L;
                });
        return opened(() -> attrs.size()) + "|" + opened(() -> Files.readString(dst));
    }

    /** A mod's `File` whose `getPath` names another file. */
    public static final class SneakyFile extends File {
        public SneakyFile(String path) { super(path); }
        @Override public String getPath() { return "config/h6-fs-r6-fake.txt"; }
    }

    /** R5-H6: every model call on a mod's `File` subclass is counted and sets the epoch. */
    public static String r6SneakyFile() throws Exception {
        Path fake = Path.of("config/h6-fs-r6-fake.txt");
        Files.writeString(fake, "fake");
        SneakyFile f = new SneakyFile("config/h6-fs-r6-real.txt");
        return opened(() -> f.exists()) + "|" + opened(() -> f.delete()) + "|"
                + opened(() -> new FileInputStream(f)) + "|" + opened(() -> Files.readString(fake));
    }

    /** R5-H3: HotSpot answers a `BufferedInputStream` exactly, through the JDK's own wrapper. */
    public static String r6Filter() throws Exception {
        Path p = Path.of("config/h6-fs-r6-abc.txt");
        Files.writeString(p, "abcdef");
        var fis = new FileInputStream(p.toFile());
        var bis = new java.io.BufferedInputStream(fis);
        return attempt(() -> bis.read()) + "," + attempt(() -> fis.read()) + "," + attempt(() -> bis.skip(100));
    }

    /** A BOM reader can read ahead and then put back the non-BOM bytes. The underlying
     * stream keeps its own cursor and is closed by the wrapper. */
    public static String pushbackBytes() throws Exception {
        Path path = Path.of("config/h6-pushback-input.txt");
        Files.writeString(path, "abcd");
        FileInputStream inner = new FileInputStream(path.toFile());
        var stream = new java.io.PushbackInputStream(inner, 3);
        byte[] header = new byte[3];
        int n = stream.read(header, 0, 3);
        stream.unread(header, 0, n);
        String result = n + "," + stream.read() + "," + inner.read() + "," + stream.read()
                + "," + stream.read() + "," + stream.read();
        stream.close();
        try {
            stream.read();
            return "read after close";
        } catch (java.io.IOException closed) {
            result += ",closed";
        }
        try {
            new java.io.PushbackInputStream(new java.io.ByteArrayInputStream(header), 0);
            return "zero size accepted";
        } catch (IllegalArgumentException badSize) {
            return result + ",bad size";
        }
    }

    /** R5-H5: two `InputStreamReader`s over one stream, through the JDK's own decoders. */
    public static String r6TwoReaders() throws Exception {
        Path p = Path.of("config/h6-fs-r6-h.txt");
        Files.writeString(p, "h");
        var fis = new FileInputStream(p.toFile());
        var r1 = new InputStreamReader(fis);
        var r2 = new InputStreamReader(fis);
        return attempt(() -> r1.read()) + "," + attempt(() -> r2.read());
    }

    /** R5-M1: whole-file reads of a directory are counted (the OS's words). */
    public static String r6DirReads() throws Exception {
        Files.createDirectories(Path.of("config/h6-fs-r6-dir"));
        return opened(() -> Files.readAllBytes(Path.of("config/h6-fs-r6-dir")).length) + "|"
                + opened(() -> Files.readAllLines(Path.of("config/h6-fs-r6-dir"))) + "|"
                + opened(() -> Files.readString(Path.of("config/h6-fs-r6-dir")));
    }

    /**
     * Review round 7 (B2): `getClass` as an interface method reference reports the stand-in's
     * JDK class too (JDK 25: "java.io.FileOutputStream" twice; round 6 leaked
     * `FileStreams$Output`).
     */
    public static String r7InterfaceGetClass() throws Exception {
        java.util.function.Function<java.io.Closeable, Class<?>> closeable = java.io.Closeable::getClass;
        java.util.function.Function<AutoCloseable, Class<?>> auto = AutoCloseable::getClass;
        try (var out = new FileOutputStream("config/h6-fs-r7-class.bin")) {
            return closeable.apply(out).getName() + "|" + auto.apply(out).getName();
        }
    }

    /** Review round 7 (B6a): `toRealPath` with a null option array or option (JDK 25: NPE). */
    public static String r7RealPathNull() throws Exception {
        return opened(() -> Path.of("config").toRealPath((java.nio.file.LinkOption[]) null)) + "|"
                + opened(() -> Path.of("config").toRealPath((java.nio.file.LinkOption) null));
    }

    private static void leakReader(Path p) throws Exception {
        var reader = new FileReader(p.toFile());
        reader.read();
    }

    /**
     * Review round 7 (B8): a reader left open, then collected (or not). Its file's read is
     * counted either way: while the reader is open (rule 4) and after it was collected (the
     * file stays unknown), so the answer does not depend on GC timing. The stat of another file
     * in between carries any collected marker to the session (JDK 25: "true|opened"); Decaf
     * counts `System.gc`, which sets the epoch, so the stat is counted too.
     */
    public static String r7Collected() throws Exception {
        Path p = Path.of("config/h6-fs-r7-gc.txt");
        Files.writeString(p, "gc");
        Files.writeString(Path.of("config/h6-fs-r7-other.txt"), "o");
        leakReader(p);
        for (int i = 0; i < 5; i++) {
            System.gc();
            Thread.sleep(20);
        }
        String other = String.valueOf(Files.exists(Path.of("config/h6-fs-r7-other.txt")));
        return other + "|" + opened(() -> Files.readString(p));
    }

    /** Review round 7 (B5): the JDK's own InputStreamReader decodes Latin-1 (JDK 25: 233). */
    public static String r7ReaderCharset() throws Exception {
        Path p = Path.of("config/h6-fs-r7-latin.txt");
        Files.write(p, new byte[] {(byte) 0xE9, 'a'});
        try (var reader = new InputStreamReader(new FileInputStream(p.toFile()), StandardCharsets.ISO_8859_1)) {
            return String.valueOf(reader.read());
        }
    }

    /** Review round 7 (B7): `new File((String) null)` is the JDK's NPE. */
    public static String r7FileNull() {
        try {
            return new File((String) null).getPath();
        } catch (NullPointerException e) {
            return failure(e);
        }
    }

    /** Review round 7: `try (fis; isr; br)` (JDK 25: "line"). */
    public static String r7TryThree() throws Exception {
        Path p = Path.of("config/h6-fs-r7-try.txt");
        Files.writeString(p, "line\nnext\n");
        var fis = new FileInputStream(p.toFile());
        var isr = new InputStreamReader(fis);
        var br = new BufferedReader(isr);
        try (fis; isr; br) {
            return br.readLine();
        }
    }

    /** R5-M1: `readAllLines` as `BufferedReader.readLine`, and `isExecutable`. */
    public static String r6LinesExec() throws Exception {
        StringBuilder out = new StringBuilder();
        for (String text : new String[] {"a\nb\n", "", "a\r\nb", "a\rb\r", "\n\n", "x\r"}) {
            Path p = Path.of("config/h6-fs-r6-l.txt");
            Files.writeString(p, text);
            out.append(Files.readAllLines(p)).append('|');
        }
        Files.createDirectories(Path.of("config/h6-fs-r6-x"));
        return out + "" + Files.isExecutable(Path.of("config/h6-fs-r6-x")) + ","
                + Files.isExecutable(Path.of("config/h6-fs-r6-l.txt"));
    }

    /**
     * Fileio round 11 (kiwi, Snow! Real Magic): listings with no order to choose. JDK 25: a
     * missing folder with a filter and a regular file are `null` (the filter never called), an
     * empty folder an empty array, one entry without a filter that entry
     * ("null|null|0|[h6-fs-r11-a.txt]|1:config/h6-fs-r11-one/h6-fs-r11-a.txt").
     */
    public static String r11Listings() throws Exception {
        File missing = new File("config/h6-fs-r11-missing");
        File[] packs = missing.listFiles(f -> f.isDirectory() || f.getName().endsWith(".zip"));
        Files.writeString(Path.of("config/h6-fs-r11-plain.txt"), "p");
        String[] plain = new File("config/h6-fs-r11-plain.txt").list();
        Files.createDirectories(Path.of("config/h6-fs-r11-empty"));
        Files.createDirectories(Path.of("config/h6-fs-r11-one"));
        Files.writeString(Path.of("config/h6-fs-r11-one/h6-fs-r11-a.txt"), "a");
        File[] one = new File("config/h6-fs-r11-one").listFiles();
        return (packs == null ? "null" : "array") + "|" + (plain == null ? "null" : "array") + "|"
                + new File("config/h6-fs-r11-empty").list().length + "|"
                + Arrays.toString(new File("config/h6-fs-r11-one").list()) + "|"
                + one.length + ":" + one[0].getPath();
    }

    /**
     * Fileio round 11 (Packet Fixer): `Properties` loaded through a stream never closed, then
     * the file saved through a write-open. JDK 25: the reader changes nothing ("k=v/0").
     */
    public static String r11ReaderThenWriter() throws Exception {
        Path p = Path.of("config/h6-fs-r11-pf.properties");
        Files.writeString(p, "");
        var props = new java.util.Properties();
        props.load(Files.newInputStream(p));
        try (OutputStream out = Files.newOutputStream(p)) {
            out.write("k=v".getBytes(StandardCharsets.UTF_8));
        }
        return Files.readString(p) + "/" + props.size();
    }

    /**
     * Fileio round 11 (ZFastNoise's night-config): `WRITE, CREATE, TRUNCATE_EXISTING` is the
     * default open (JDK 25: "a = 1").
     */
    public static String r11WriterOptions() throws Exception {
        Path p = Path.of("config/h6-fs-r11-nc.toml");
        Files.writeString(p, "old");
        try (var w = Files.newBufferedWriter(p, StandardCharsets.UTF_8, StandardOpenOption.WRITE,
                StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING)) {
            w.write("a = 1");
        }
        return Files.readString(p);
    }

    /**
     * Fileio round 11b: `Properties.store` writes `#` and the host's clock in the host's time
     * zone (JDK 25, unless `java.properties.date` is set), so it is counted, as the interpreter
     * counts it. The JDK's answer is "stored".
     */
    public static String r11bPropertiesStore() throws Exception {
        Path p = Path.of("config/h6-fs-r11b-store.properties");
        var props = new java.util.Properties();
        props.setProperty("k", "v");
        OutputStream out = Files.newOutputStream(p);
        props.store(out, null);
        return "stored";
    }

    /**
     * Realpack-r19 (servercore's dazzleconf): a config written through a new
     * {@code (CREATE_NEW, WRITE)} channel and {@code Channels.newWriter}, a second
     * {@code CREATE_NEW} refused, read back through a {@code READ} channel and
     * {@code Channels.newReader}, and rewritten through {@code (WRITE, TRUNCATE_EXISTING)}.
     * JDK 25: "a: 1|exists|b: 2".
     */
    public static String r19ChannelRoundTrip() throws Exception {
        Path p = Path.of("config/h6-fs-r19-chan.yml");
        try (var ch = java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.CREATE_NEW,
                java.nio.file.StandardOpenOption.WRITE);
                var w = java.nio.channels.Channels.newWriter(ch,
                        java.nio.charset.StandardCharsets.UTF_8.newEncoder(), -1)) {
            w.write("a: 1\n");
        }
        String again;
        try {
            java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.CREATE_NEW,
                    java.nio.file.StandardOpenOption.WRITE);
            again = "opened";
        } catch (java.nio.file.FileAlreadyExistsException e) {
            again = "exists";
        }
        StringBuilder read = new StringBuilder();
        try (var ch = java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.READ);
                var r = java.nio.channels.Channels.newReader(ch,
                        java.nio.charset.StandardCharsets.UTF_8.newDecoder(), -1)) {
            for (int c = r.read(); c != -1; c = r.read()) read.append((char) c);
        }
        try (var ch = java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.WRITE,
                java.nio.file.StandardOpenOption.TRUNCATE_EXISTING);
                var w = java.nio.channels.Channels.newWriter(ch, java.nio.charset.StandardCharsets.UTF_8)) {
            w.write("b: 2\n");
        }
        return read.toString().trim() + "|" + again + "|" + Files.readString(p).trim();
    }

    /**
     * Realpack-r19: a default (read) channel's sequential read and position, a write on it,
     * the closed channel, and a missing file. JDK 25:
     * "2,2,NonWritable,Closed,NoSuchFile,false".
     */
    public static String r19ChannelEdges() throws Exception {
        Path p = Path.of("config/h6-fs-r19-edge.txt");
        Files.writeString(p, "xyz");
        var ch = java.nio.channels.FileChannel.open(p);
        int n = ch.read(java.nio.ByteBuffer.allocate(2));
        long position = ch.position();
        String write;
        try {
            ch.write(java.nio.ByteBuffer.wrap(new byte[] {1}));
            write = "wrote";
        } catch (java.nio.channels.NonWritableChannelException e) {
            write = "NonWritable";
        }
        ch.close();
        String closed;
        try {
            ch.read(java.nio.ByteBuffer.allocate(1));
            closed = "read";
        } catch (java.nio.channels.ClosedChannelException e) {
            closed = "Closed";
        }
        String missing;
        try {
            java.nio.channels.FileChannel.open(Path.of("config/h6-fs-r19-missing.txt"));
            missing = "opened";
        } catch (java.nio.file.NoSuchFileException e) {
            missing = "NoSuchFile";
        }
        return n + "," + position + "," + write + "," + closed + "," + missing + "," + ch.isOpen();
    }

    /**
     * Realpack-r19: the errors of a channel open the model answers from {@code exists}: a
     * {@code (WRITE, TRUNCATE_EXISTING)} open of a missing file, and a read and a
     * {@code CREATE_NEW} open below a regular file (ENOTDIR: a plain
     * {@code FileSystemException}, reason "Not a directory"; {@code getReason} itself is
     * counted, so only the exact class is compared). JDK 25:
     * "NoSuchFileException|FileSystemException|FileSystemException".
     */
    public static String r19ChannelMissing() throws Exception {
        Path file = Path.of("config/h6-fs-r19-plain.txt");
        Files.writeString(file, "x");
        StringBuilder out = new StringBuilder();
        java.nio.file.OpenOption[][] sets = {
            {java.nio.file.StandardOpenOption.WRITE, java.nio.file.StandardOpenOption.TRUNCATE_EXISTING},
            {},
            {java.nio.file.StandardOpenOption.CREATE_NEW, java.nio.file.StandardOpenOption.WRITE},
        };
        Path[] paths = {Path.of("config/h6-fs-r19-gone.txt"), file.resolve("x"), file.resolve("y")};
        for (int i = 0; i < sets.length; i++) {
            if (i > 0) out.append('|');
            try {
                java.nio.channels.FileChannel.open(paths[i], sets[i]).close();
                out.append("opened");
            } catch (java.nio.file.FileSystemException e) {
                out.append(e.getClass().getSimpleName());
            }
        }
        return out.toString();
    }

    /**
     * Realpack-r19: an option set the channel does not model ({@code APPEND}) is counted, as
     * all of {@code FileChannel} was. A {@code FileChannel} has no placeholder, so the counted
     * answer is refused at its return. JDK 25: "opened".
     */
    public static String r19ChannelAppend() throws Exception {
        Path p = Path.of("config/h6-fs-r19-append.txt");
        Files.writeString(p, "x");
        java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.APPEND).close();
        return "opened";
    }

    /**
     * Review r19 B1: a read into a read-only buffer, which JDK 25 refuses
     * ({@code IOUtil.read}: IllegalArgumentException "Read-only buffer") after the open and
     * mode checks and before reading anything, so the position does not move: with room in the
     * buffer, with none, and at the end of the file. JDK 25:
     * "IllegalArgumentException:Read-only buffer,0|abcd,4|IllegalArgumentException,4|ef,6|IllegalArgumentException,6".
     */
    public static String r19ChannelReadOnlyBuffer() throws Exception {
        Path p = Path.of("config/h6-fs-r19-robuf.txt");
        Files.writeString(p, "abcdef");
        StringBuilder out = new StringBuilder();
        try (var ch = java.nio.channels.FileChannel.open(p)) {
            java.nio.ByteBuffer[] readOnly = {
                java.nio.ByteBuffer.allocate(4).asReadOnlyBuffer(),
                java.nio.ByteBuffer.allocate(0).asReadOnlyBuffer(),
                java.nio.ByteBuffer.allocate(4).asReadOnlyBuffer(),
            };
            for (int i = 0; i < readOnly.length; i++) {
                if (i > 0) {
                    var buf = java.nio.ByteBuffer.allocate(4);
                    int n = ch.read(buf);
                    out.append('|').append(new String(buf.array(), 0, n, java.nio.charset.StandardCharsets.UTF_8))
                            .append(',').append(ch.position()).append('|');
                }
                try {
                    int n = ch.read(readOnly[i]);
                    out.append("read ").append(n);
                } catch (IllegalArgumentException e) {
                    out.append(e.getClass().getSimpleName());
                    if (i == 0) out.append(':').append(e.getMessage());
                }
                out.append(',').append(ch.position());
            }
        }
        return out.toString();
    }

    /**
     * Review r19 M1: write option sets the channel does not model, which a looser write-only
     * test would answer as the default create-or-truncate open of a missing file:
     * {@code DELETE_ON_CLOSE} with {@code (WRITE, CREATE, TRUNCATE_EXISTING)}, and
     * {@code APPEND} with and without {@code WRITE}. Each is counted (and refused: a
     * {@code FileChannel} has no placeholder). JDK 25: "opened".
     */
    public static String r19ChannelDeleteOnClose() throws Exception {
        java.nio.channels.FileChannel.open(Path.of("config/h6-fs-r19-doc.txt"), java.nio.file.StandardOpenOption.WRITE,
                java.nio.file.StandardOpenOption.CREATE, java.nio.file.StandardOpenOption.TRUNCATE_EXISTING,
                java.nio.file.StandardOpenOption.DELETE_ON_CLOSE).close();
        return "opened";
    }

    /** Review r19 M1: {@code (APPEND, CREATE)} of a missing file. JDK 25: "opened". */
    public static String r19ChannelAppendCreate() throws Exception {
        Path p = Path.of("config/h6-fs-r19-appcreate.txt");
        java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.APPEND,
                java.nio.file.StandardOpenOption.CREATE).close();
        Files.deleteIfExists(p);
        return "opened";
    }

    /** Review r19 M1: {@code (WRITE, APPEND, CREATE)} of a missing file. JDK 25: "opened". */
    public static String r19ChannelWriteAppendCreate() throws Exception {
        Path p = Path.of("config/h6-fs-r19-wappcreate.txt");
        java.nio.channels.FileChannel.open(p, java.nio.file.StandardOpenOption.WRITE,
                java.nio.file.StandardOpenOption.APPEND, java.nio.file.StandardOpenOption.CREATE).close();
        Files.deleteIfExists(p);
        return "opened";
    }

    /**
     * Realpack-r18 (packet-fixer's config save): {@code store} on an exact {@code Properties}
     * into {@code Files.newOutputStream} runs as the JDK's, is counted (the date line), and
     * makes only its own file unknown, so another file of the game folder is still answered.
     * JDK 25: "other|true".
     */
    public static String r18StoreScoped() throws Exception {
        Path p = Path.of("config/h6-fs-r18-store.properties");
        Path q = Path.of("config/h6-fs-r18-other.txt");
        Files.writeString(q, "other");
        var props = new java.util.Properties();
        props.setProperty("k", "v");
        OutputStream out = Files.newOutputStream(p);
        props.store(out, "c");
        return Files.readString(q) + "|" + Files.exists(q);
    }

    /**
     * Realpack-r18: the stored file itself holds the host clock, so reading it back is counted
     * (through {@code new FileOutputStream}, the other stand-in): its {@code exists} is
     * counted and answers the placeholder {@code false}. JDK 25: "true".
     */
    public static String r18StoreFileUnknown() throws Exception {
        Path p = Path.of("config/h6-fs-r18-own.properties");
        var props = new java.util.Properties();
        props.setProperty("k", "v");
        OutputStream out = new java.io.FileOutputStream(p.toFile());
        props.store(out, null);
        return "" + Files.exists(p);
    }

    /**
     * Realpack-r18: into a {@code ByteArrayOutputStream} the clock reaches the mod's memory,
     * so {@code store} is counted as before and sets the epoch: the next file call is counted.
     * JDK 25: "true|true".
     */
    public static String r18StoreToMemory() throws Exception {
        Path q = Path.of("config/h6-fs-r18-mem.txt");
        Files.writeString(q, "x");
        var props = new java.util.Properties();
        props.setProperty("k", "v");
        var bytes = new java.io.ByteArrayOutputStream();
        props.store(bytes, null);
        return "true|" + Files.exists(q);
    }

    /**
     * Realpack-r18: a mod's subclass of {@code Properties} (its {@code entrySet} could be the
     * mod's) keeps the old rule even into a stand-in stream. JDK 25: "true".
     */
    public static String r18StoreSubclass() throws Exception {
        Path p = Path.of("config/h6-fs-r18-sub.properties");
        Path q = Path.of("config/h6-fs-r18-sub.txt");
        Files.writeString(q, "x");
        var props = new java.util.Properties() {};
        props.setProperty("k", "v");
        props.store(Files.newOutputStream(p), null);
        return "" + Files.exists(q);
    }

    /**
     * Fileio round 11b (B2): a null array written to a raw file stream is counted on both sides
     * (JDK 25: `NullPointerException: Cannot read the array length because "b" is null`).
     */
    public static String r11bNullWrite() throws Exception {
        OutputStream out = Files.newOutputStream(Path.of("config/h6-fs-r11b-null.bin"));
        try {
            out.write((byte[]) null);
        } catch (NullPointerException e) {
            return "NPE";
        }
        return "wrote";
    }

    /**
     * Fileio round 11b (ferrite-core's config save): {@code Files.write(path, lines)} writes each
     * line and {@code \n} (JDK 25: "a = 1|b|"), exactly on both sides.
     */
    public static String r11bWriteLines() throws Exception {
        Path p = Path.of("config/h6-fs-r11b-lines.properties");
        Files.write(p, java.util.List.of("a = 1", "b"));
        return Files.readString(p).replace("\n", "|");
    }

    /**
     * Fileio round 11b, ferrite-core's config save: {@code props.load(Files.newInputStream(p))}
     * never closes its stream, then {@code Files.write(p, lines)}. Rule 4: only that reader
     * holds the file, so the write goes ahead (JDK 25: "# c|a = false|"), exactly on both sides.
     */
    public static String r11bWriteLinesOverLeakedReader() throws Exception {
        Path p = Path.of("config/h6-fs-r11b-ferrite.properties");
        Files.writeString(p, "a=false\n");
        java.util.Properties props = new java.util.Properties();
        props.load(Files.newInputStream(p));
        java.util.List<String> lines = new java.util.ArrayList<>();
        lines.add("# c");
        lines.add("a = " + props.getProperty("a"));
        Files.write(p, lines);
        return Files.readString(p).replace("\n", "|");
    }

    // --- Fileio round 11c: `Files.write(Path, Iterable, ..)` answers only the listed JDK lists ---

    /** A mod's list: records whether anything iterated it. */
    public static final class ModLines extends java.util.AbstractList<String> {
        static boolean iterated;
        @Override public String get(int index) { iterated = true; return "m"; }
        @Override public int size() { iterated = true; return 1; }
    }

    /** A mod's class that is both a {@code CharSequence} and an {@code Iterable}. */
    public static final class Both implements CharSequence, Iterable<String> {
        @Override public int length() { return 2; }
        @Override public char charAt(int index) { return "ab".charAt(index); }
        @Override public CharSequence subSequence(int start, int end) { return "ab".subSequence(start, end); }
        @Override public String toString() { return "ab"; }
        @Override public java.util.Iterator<String> iterator() { return java.util.List.of("x").iterator(); }
    }

    /** Exact on both sides: every listed list (JDK 25: "l1|l2|a1|a2|s1|[]"). */
    public static String r11cListKinds() throws Exception {
        Path p = Path.of("config/h6-fs-r11c-kinds.txt");
        StringBuilder out = new StringBuilder();
        for (Iterable<String> lines : java.util.List.<Iterable<String>>of(
                new java.util.LinkedList<>(java.util.List.of("l1", "l2")), Arrays.asList("a1", "a2"),
                java.util.Collections.singletonList("s1"), java.util.Collections.<String>emptyList())) {
            Files.write(p, lines);
            out.append(Files.readString(p));
        }
        String text = out.toString();
        return text.isEmpty() ? "[]" : text.replace("\n", "|") + "[]";
    }

    /**
     * Counted, never iterated: a JDK wrapper over a mod's list. JDK 25 refuses {@code READ}
     * when it opens the file, before it iterates, so the mod's code never runs; a model that
     * iterated first would run it. Answers whether it was iterated (JDK 25: "READ not
     * allowed|false"; the counted call's placeholder answers "opened|false").
     */
    public static String r11cModWrapper() throws Exception {
        ModLines.iterated = false;
        String write = opened(() -> Files.write(Path.of("config/h6-fs-r11c-mod.txt"),
                java.util.Collections.unmodifiableList(new ModLines()), StandardOpenOption.READ));
        return write + "|" + ModLines.iterated;
    }

    /**
     * Counted, never iterated: a stale {@code subList} (JDK 25: the {@code READ} option's
     * {@code IllegalArgumentException} before any iteration, "opened" as counted; the model
     * would throw the iterator's {@code ConcurrentModificationException}).
     */
    public static String r11cStaleSubList() throws Exception {
        var list = new java.util.ArrayList<>(java.util.List.of("a"));
        var sub = list.subList(0, 1);
        list.add("b");
        return opened(() -> Files.write(Path.of("config/h6-fs-r11c-sub.txt"), sub, StandardOpenOption.READ));
    }

    /** Counted: hash- or identity-ordered sets, whatever wraps them. */
    public static String r11cSets() throws Exception {
        var keys = java.util.concurrent.ConcurrentHashMap.<String>newKeySet();
        keys.addAll(java.util.List.of("pear", "b", "apple", "a"));
        var identity = java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<String, Boolean>());
        identity.addAll(java.util.List.of("a", "b", "c"));
        Path p = Path.of("config/h6-fs-r11c-sets.txt");
        return opened(() -> Files.write(p, java.util.Collections.unmodifiableSet(java.util.Set.of("a", "b")))) + "|"
                + opened(() -> Files.write(p, keys)) + "|" + opened(() -> Files.write(p, identity));
    }

    /** Counted: a mod's {@code CharSequence} that is also an {@code Iterable} (JDK 25 writes "x"). */
    public static String r11cBoth() throws Exception {
        return opened(() -> Files.write(Path.of("config/h6-fs-r11c-both.txt"), new Both()));
    }

    /**
     * NB1 on HotSpot: the reader a whole-file write went past is retired, so its next read is
     * counted (JDK 25 reads the new file's second byte, 101, and answers "read"; a counted
     * {@code int} has no placeholder, so the probe is refused there), and a whole-file write JDK 25 refuses before
     * it opens the file ({@code READ}) leaves the reader exact (JDK 25: "97|98").
     */
    public static String r11cReaderAfterWholeWrite() throws Exception {
        Path p = Path.of("config/h6-fs-r11c-retired.txt");
        Files.writeString(p, "old");
        var in = new FileInputStream(p.toFile());
        in.read();
        Files.write(p, java.util.List.of("new"));
        in.read();
        return "read";
    }

    public static String r11cRefusedWriteKeepsReader() throws Exception {
        Path p = Path.of("config/h6-fs-r11c-kept.txt");
        Files.writeString(p, "ab");
        try (var in = new FileInputStream(p.toFile())) {
            int first = in.read();
            String refused = opened(() -> Files.write(p, java.util.List.of("x"), StandardOpenOption.READ));
            return first + "|" + refused + "|" + in.read();
        }
    }

    /**
     * Full-pack parity (Custom Villager Trades writes below a folder that is not there): the
     * open throws, creates nothing and leaves the paths known. JDK 25 on Linux in English, with
     * "nope" for "config/fp-nope": "nope/x (No such file or directory)" for each of the first
     * seven, NoSuchFileException: nope/x for the last, then false|0.
     */
    public static String missingOpens() throws Exception {
        String x = "config/fp-nope/x";
        File file = new File(x);
        String out = opened(() -> new FileInputStream(file)) + "|"
                + opened(() -> new FileReader(x)) + "|"
                + opened(() -> new FileReader(file, StandardCharsets.ISO_8859_1)) + "|"
                + opened(() -> new FileOutputStream(x)) + "|"
                + opened(() -> new FileOutputStream(file, true)) + "|"
                + opened(() -> new FileWriter(file)) + "|"
                + opened(() -> new FileWriter(x, StandardCharsets.UTF_8, true)) + "|"
                + opened(() -> Files.newBufferedWriter(Path.of(x)));
        new File("config/fp-there").mkdirs();
        return out + "|" + file.getParentFile().exists() + "|" + new File("config/fp-there").list().length;
    }

    /** The file is there after all, and a file above it is no missing folder: opened, then counted. */
    public static String missingNot() throws Exception {
        Files.writeString(Path.of("config/fp-file"), "f");
        return opened(() -> new FileInputStream("config/fp-file")) + "|"
                + opened(() -> new FileInputStream("config/fp-file/x")) + "|"
                + opened(() -> new FileWriter("config/fp-file/x"));
    }

    /** The default file system is the JDK's own object, and its lexical members run. */
    public static String defaultFileSystem() {
        var fs = Path.of("config").getFileSystem();
        return (fs == java.nio.file.FileSystems.getDefault()) + "|" + fs.getSeparator() + "|"
                + fs.getPath("a", "b") + "|" + fs.isOpen() + "|" + fs.isReadOnly() + "|"
                + fs.getRootDirectories().iterator().next();
    }

    /** Any other member of it stays counted. */
    public static String defaultFileSystemStores() {
        return opened(() -> Path.of("config").getFileSystem().getFileStores());
    }

    private static final Class<java.nio.file.attribute.BasicFileAttributes> BASIC =
            java.nio.file.attribute.BasicFileAttributes.class;

    private static String kind(Path path, java.nio.file.LinkOption... options) throws Exception {
        var kind = Files.readAttributes(path, BASIC, options);
        return kind.isDirectory() + "," + kind.isRegularFile() + "," + kind.isSymbolicLink() + "," + kind.isOther();
    }

    /**
     * Full-pack parity (night-config 3.8's {@code FileWatcher.addWatch}). JDK 25, with "none" for
     * "config/fp-kind-none": what the test expects, with that name.
     */
    public static String attributes() throws Exception {
        Path file = Files.writeString(Path.of("config/fp-kind.txt"), "k");
        Path dir = Files.createDirectories(Path.of("config/fp-kind"));
        var before = Files.readAttributes(file, BASIC);
        String out = kind(file) + "|" + kind(dir) + "|" + kind(file, java.nio.file.LinkOption.NOFOLLOW_LINKS) + "|";
        try { kind(Path.of("config/fp-kind-none")); } catch (Exception e) { out += e; }
        out += "|" + (Files.readAttributes(file, BASIC) == Files.readAttributes(file, BASIC));
        Files.delete(file);
        return out + "|" + before.isRegularFile();
    }

    /** What the model does not hold, another view, and a file a counted write may have changed. */
    public static String attributesCounted() throws Exception {
        Path file = Files.writeString(Path.of("config/fp-kind-c.txt"), "k");
        var kind = Files.readAttributes(file, BASIC);
        String out = opened(() -> kind.lastModifiedTime().toMillis()) + "|" + opened(() -> kind.fileKey().hashCode())
                + "|" + opened(() -> Files.readAttributes(file,
                        java.nio.file.attribute.PosixFileAttributes.class).isDirectory());
        opened(() -> Files.writeString(file, "x", StandardCharsets.ISO_8859_1));
        return out + "|" + opened(() -> Files.readAttributes(file, BASIC).isDirectory());
    }

    private static java.nio.file.WatchService watcher() throws Exception {
        return java.nio.file.FileSystems.getDefault().newWatchService();
    }

    private static final java.nio.file.WatchEvent.Kind<Path> MODIFIED =
            java.nio.file.StandardWatchEventKinds.ENTRY_MODIFY;

    /** JDK 25's answers for everything but the events themselves. */
    public static String watchKeys() throws Exception {
        Path dir = Files.createDirectories(Path.of("config/fp-watch"));
        Path file = Files.writeString(Path.of("config/fp-watch.txt"), "w"), none = Path.of("config/fp-none");
        var service = watcher();
        var key = dir.register(service, MODIFIED);
        String out = (dir.register(service, java.nio.file.StandardWatchEventKinds.ENTRY_CREATE) == key) + "|"
                + (key.watchable() == dir) + "|" + key.isValid() + "|" + key.reset() + "|";
        for (Step step : new Step[] {() -> none.register(service, MODIFIED), () -> file.register(service, MODIFIED),
                () -> dir.register(service), () -> dir.register(service, MODIFIED, null)}) {
            try { step.run(); } catch (Exception e) { out += e + "|"; }
        }
        key.cancel();
        out += key.isValid() + "|" + key.reset() + "|";
        var again = dir.register(service, MODIFIED);
        out += (again != key) + "|";
        service.close();
        return out + again.isValid() + "|" + opened(() -> dir.register(service, MODIFIED)) + "|"
                + opened(() -> service.poll()) + "|" + opened(() -> { service.close(); return null; });
    }

    /** The dispatch thread asks, or waits, in program order after its own write: no answer. */
    public static String watchAsked() throws Exception {
        Path dir = Files.createDirectories(Path.of("config/fp-asked"));
        var service = watcher();
        var key = dir.register(service, MODIFIED);
        Files.writeString(dir.resolve("x"), "x");
        return opened(() -> service.poll().isValid()) + "|"
                + opened(() -> service.poll(1, java.util.concurrent.TimeUnit.MILLISECONDS).isValid()) + "|"
                + opened(() -> service.take().isValid()) + "|" + opened(() -> key.pollEvents().size());
    }

    /** A folder a counted call may have removed: the registration is counted, the key refuses. */
    public static String watchUnknown() throws Exception {
        Path dir = Files.createDirectories(Path.of("config/fp-lost"));
        var service = watcher();
        opened(() -> Files.writeString(dir.resolve("x"), "x", StandardCharsets.ISO_8859_1));
        return opened(() -> Path.of("config").register(service, MODIFIED).isValid());
    }

    /** A folder of its own, holding two folders. */
    private static File twoFolders(String name) {
        File dir = new File("config/" + name);
        new File(dir, "b").mkdirs();
        new File(dir, "a").mkdirs();
        return dir;
    }

    /**
     * Full-pack parity (Custom Villager Trades): the entries are all folders and the loop skips
     * folders, so JDK 25 does the same in either order: "0 of 2, 0 of 2, 0".
     */
    public static String foldersSkipped() {
        File dir = twoFolders("fp-skip");
        File[] files = dir.listFiles(), empty = new File(dir, "a").listFiles();
        int other = 0, still = 0, none = 0;
        for (File f : files) {
            if (!f.isDirectory() && f.getName().endsWith(".json")) other++;
        }
        if (files != null) {
            for (int i = 0; i < files.length; i++) {
                File f = files[i];
                if (f.isDirectory()) continue;
                still++;
            }
        }
        for (File f : empty) none++;
        return other + " of " + files.length + ", " + still + " of " + files.length + ", " + none;
    }

    /** Counted: one entry is a file, which the loop does not skip. */
    public static String foldersAndFile() throws Exception {
        File dir = twoFolders("fp-mixed");
        Files.writeString(dir.toPath().resolve("c.json"), "c");
        int other = 0;
        for (File f : dir.listFiles()) if (!f.isDirectory()) other++;
        return "" + other;
    }

    /** Counted: the folders' names are read, so the order shows. */
    public static String foldersNamed() {
        String names = "";
        for (File f : twoFolders("fp-named").listFiles()) if (f.isDirectory()) names += f.getName();
        return names;
    }

    /** Counted: the array leaves the method's loop. */
    public static String foldersSorted() {
        File[] files = twoFolders("fp-sorted").listFiles();
        Arrays.sort(files);
        int other = 0;
        for (File f : files) if (!f.isDirectory()) other++;
        return other + files[0].getName();
    }

    /** Counted: the last entry is read after the loop. */
    public static String foldersLast() {
        File last = null;
        for (File f : twoFolders("fp-last").listFiles()) {
            last = f;
            if (!f.isDirectory()) return "file";
        }
        return last.getName();
    }

    /** Counted: a counted append may have changed what one of the folders holds. */
    public static String foldersUnknownBelow() throws Exception {
        File dir = twoFolders("fp-unknown");
        try (FileOutputStream out = new FileOutputStream(new File(dir, "a/x.txt"), true)) {
            out.write(1);
        }
        int other = 0;
        for (File f : dir.listFiles()) if (!f.isDirectory()) other++;
        return "" + other;
    }

    /** Refused: an entry stopped being a folder after the listing, so the loop would see it. */
    public static String foldersGone() {
        File dir = twoFolders("fp-gone");
        File[] files = dir.listFiles();
        new File(dir, "a").delete();
        int other = 0;
        for (File f : files) if (!f.isDirectory()) other++;
        return "" + other;
    }

    private static String nullFailure(NullPointerException e) {
        return e.getMessage() + " @" + e.getStackTrace()[0].getClassName();
    }

    /** A call through a mod interface that a gated JDK method could select (a SELECT site). */
    public static String nullSelect() {
        Startable s = null;
        try {
            s.start();
            return "started";
        } catch (NullPointerException e) {
            return nullFailure(e);
        }
    }

    /** A counted JDK member on a null receiver. */
    public static String nullCounted() {
        Thread t = null;
        try {
            t.start();
            return "started";
        } catch (NullPointerException e) {
            return nullFailure(e);
        }
    }

    /** A guarded member with arguments on a null receiver: the arguments are evaluated, then the NPE. */
    public static String nullGuarded() {
        FileOutputStream out = null;
        try {
            out.write(new byte[] {1}, 0, 1);
            return "written";
        } catch (NullPointerException e) {
            return nullFailure(e);
        } catch (java.io.IOException e) {
            return failure(e);
        }
    }
}
