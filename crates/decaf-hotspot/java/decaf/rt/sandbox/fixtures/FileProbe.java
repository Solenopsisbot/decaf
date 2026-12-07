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

    // ---- null receivers at boundary sites (entityculling's TRansition) ----------------------

    interface Startable {
        void start();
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
