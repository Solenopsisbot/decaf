package probe;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import org.apache.commons.io.FileUtils;

/**
 * commons-io's {@code FileUtils.readFileToString(File)} from a mod (tests/mixin.rs,
 * {@code commons_io_reads_a_known_file_from_the_model}). A route the model must not answer
 * reports what it read, so an answer there fails the test.
 */
public class ReadProbe {
    static final File TOGGLES = new File("config", "toggles.json");
    static final File KEPT = new File("config", "kept.toml");
    static final File PLAIN = new File("config", "plain.json");

    static void out(String s) {
        throw new AssertionError("OBSERVED " + s);
    }

    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    /** An earlier counted call setting the global epoch while sparing existing declared files. */
    public static void mark() throws Exception {
        Files.createTempFile(java.nio.file.Path.of("config"), "epoch", ".tmp");
    }

    /** Declared bytes: a byte order mark, CR LF, non-ASCII text, and an empty file. */
    public static void declared() throws Exception {
        String expected = "﻿{\r\n  \"café ☃ 😀\": true\r\n}";
        check(expected.equals(FileUtils.readFileToString(TOGGLES)), "first read");
        check(expected.equals(FileUtils.readFileToString(TOGGLES)), "second read");
        check(FileUtils.readFileToString(new File("config/empty.toml")).isEmpty(), "empty");
        check(expected.equals(FileUtils.readFileToString(new File("/horizon/game/config/toggles.json"))), "absolute");
        // The read closed its stream and changed nothing.
        check(expected.equals(Files.readString(TOGGLES.toPath())), "after");
        kept();
    }

    public static void kept() throws Exception {
        check("kept".equals(Files.readString(KEPT.toPath())), "another declared file");
        check("kept".equals(FileUtils.readFileToString(KEPT)), "another declared file, commons-io");
    }

    /** Bytes the mod wrote, malformed ones included: commons-io replaces them and doesn't throw. */
    public static void written() throws Exception {
        File file = new File("config/written.bin");
        try (var out = new FileOutputStream(file)) {
            out.write(new byte[] {'a', (byte) 0xff, 'b', (byte) 0xe2, (byte) 0x82});
        }
        check("a�b�".equals(FileUtils.readFileToString(file)), "malformed");
        Files.writeString(TOGGLES.toPath(), "new");
        check("new".equals(FileUtils.readFileToString(TOGGLES)), "rewritten");
    }

    public static void reference() throws Exception {
        interface Read { String from(File file) throws Exception; }
        Read read = FileUtils::readFileToString;
        check("kept".equals(read.from(KEPT)), "reference");
    }

    /** A known-missing file is the JDK's exception, which a mod catches to write its defaults. */
    public static void missing() throws Exception {
        File file = new File("config", "absent.json");
        String thrown = "none";
        try {
            FileUtils.readFileToString(file);
        } catch (java.io.IOException e) {
            thrown = e.getClass().getName() + ":" + e.getMessage();
        }
        Files.writeString(file.toPath(), "defaults");
        out(thrown + "/" + FileUtils.readFileToString(file));
    }

    public static void plain() throws Exception {
        out(FileUtils.readFileToString(PLAIN));
    }

    public static void folder() throws Exception {
        out(FileUtils.readFileToString(new File("config")));
    }

    /** Another stream holds the file. */
    public static void held() throws Exception {
        try (var out = new FileOutputStream(TOGGLES)) {
            out.write('x');
            out(FileUtils.readFileToString(TOGGLES));
        }
    }

    public static void subclass() throws Exception {
        out(FileUtils.readFileToString(new File("config/toggles.json") {
            @Override public String getPath() { return "config/kept.toml"; }
        }));
    }

    public static void nothing() throws Exception {
        out(FileUtils.readFileToString(null));
    }

    public static void charset() throws Exception {
        out(FileUtils.readFileToString(KEPT, StandardCharsets.UTF_8));
    }

    public static void reflection() throws Exception {
        out("" + FileUtils.class.getMethod("readFileToString", File.class).invoke(null, KEPT));
    }

    /** Commons IO's writes stay counted, so what they may have changed is no longer known. */
    public static void write() throws Exception {
        FileUtils.write(TOGGLES, "x", StandardCharsets.UTF_8);
    }

    public static void toggles() throws Exception {
        out(FileUtils.readFileToString(TOGGLES));
    }
}
