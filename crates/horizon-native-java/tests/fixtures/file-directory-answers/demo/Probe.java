// What JDK 25 and commons-io 2.20.0 answer for a directory, a missing file and unreadable text.
// `fixture_file_directory_answers.rs` runs each method in the model after `setup`; `../java-25.txt`
// is what a real Java 25 printed for it, each in a fresh game folder holding only `config/`.
package demo;

import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.nio.channels.FileChannel;
import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import org.apache.commons.io.FileUtils;
import org.apache.commons.io.IOUtils;

public final class Probe {
    interface Step {
        Object run() throws Exception;
    }

    /** The absolute game folder as {@code $G}, so a real run prints what the model does. */
    static String at(String text) {
        return text == null ? "null" : text.replace(new File("").getAbsolutePath(), "$G");
    }

    static String attempt(Step step) {
        try {
            return at(String.valueOf(step.run()));
        } catch (Exception error) {
            return error.getClass().getSimpleName() + "(" + at(error.getMessage()) + ")";
        }
    }

    public static void setup() throws IOException {
        new File("config/sub").mkdirs();
        new File("config/empty").mkdirs();
        Files.writeString(Path.of("config/a.txt"), "plain");
    }

    // Answered.

    public static String lengths() {
        return new File("config/a.txt").length() + "," + new File("config/none").length() + ","
            + new File("config/none/x").length();
    }

    public static String missingText() throws IOException {
        String out = "";
        String here = new File("").getAbsolutePath();
        for (String text : new String[] {"config/none", "./config/none", "config/./none",
                here + "/config/none"}) {
            out += attempt(() -> FileUtils.readFileToString(new File(text))) + ";"
                + attempt(() -> FileUtils.readFileToString(new File(text), StandardCharsets.UTF_8))
                + ";" + attempt(() -> FileUtils.readFileToString(new File(text), (Charset) null))
                + ";";
        }
        return out;
    }

    public static String knownText() throws IOException {
        File file = new File("./config/bom.txt");
        FileUtils.write(file, "﻿b", StandardCharsets.UTF_8);
        String bom = FileUtils.readFileToString(file, StandardCharsets.UTF_8);
        return (int) bom.charAt(0) + "," + bom.length() + ","
            + FileUtils.readFileToString(new File("config/a.txt"));
    }

    public static String nullStream() {
        return attempt(() -> IOUtils.toString((InputStream) null, StandardCharsets.UTF_8)) + ";"
            + attempt(() -> IOUtils.toString((InputStream) null, "UTF-8")) + ";"
            + attempt(() -> IOUtils.toString((InputStream) null, (Charset) null));
    }

    // Counted: the model does not give the JVM's answer.

    public static String lengthDirectory() {
        return new File("config").length() + "," + new File("config/empty").length();
    }

    public static String lengthDottedDirectory() {
        return String.valueOf(new File("config/.").length());
    }

    public static String filesSize() {
        return attempt(() -> Files.size(Path.of("config")));
    }

    public static String attributesSize() {
        return attempt(() -> Files.readAttributes(Path.of("config"), BasicFileAttributes.class)
            .size());
    }

    public static String namedSize() {
        return attempt(() -> Files.getAttribute(Path.of("config"), "size"));
    }

    public static String fileModified() {
        return String.valueOf(new File("config").lastModified() > 0);
    }

    public static String filesModified() {
        return attempt(() -> Files.getLastModifiedTime(Path.of("config")).toMillis() > 0);
    }

    public static String randomAccess() {
        return attempt(() -> new RandomAccessFile(new File("config"), "r").length());
    }

    public static String channelSize() {
        return attempt(() -> FileChannel.open(Path.of("config")).size());
    }

    public static String reader() {
        return attempt(() -> Files.newBufferedReader(Path.of("config")).readLine());
    }

    public static String dottedReader() {
        return attempt(() -> Files.newBufferedReader(Path.of("config/."),
            StandardCharsets.UTF_8).readLine());
    }

    public static String inputStream() {
        return attempt(() -> Files.newInputStream(Path.of("config")).read());
    }

    public static String noFollowMissing() {
        return attempt(() -> Path.of("./config/none").toRealPath(LinkOption.NOFOLLOW_LINKS))
            + ";" + attempt(() -> Path.of("config/sub/../none")
                .toRealPath(LinkOption.NOFOLLOW_LINKS))
            + ";" + attempt(() -> Path.of("./config/none").toRealPath());
    }

    public static String noFollowBelowFile() {
        return attempt(() -> Path.of("config/a.txt/.").toRealPath(LinkOption.NOFOLLOW_LINKS));
    }

    public static String noFollowExisting() {
        return attempt(() -> Path.of("./config/sub/.").toRealPath(LinkOption.NOFOLLOW_LINKS));
    }

    public static String textDirectory() {
        return attempt(() -> FileUtils.readFileToString(new File("config")));
    }

    public static String textBelowMissing() {
        return attempt(() -> FileUtils.readFileToString(new File("none/none")));
    }

    public static String textBelowFile() {
        return attempt(() -> FileUtils.readFileToString(new File("config/a.txt/x")));
    }

    public static String textMalformed() {
        return attempt(() -> {
            Files.write(Path.of("config/bad.txt"), new byte[] {'x', (byte) 0xED, (byte) 0xA0,
                (byte) 0x80, 'y'});
            return FileUtils.readFileToString(new File("config/bad.txt")).length();
        });
    }

    public static String textReplacement() {
        return attempt(() -> {
            FileUtils.write(new File("config/r.txt"), "a�b", StandardCharsets.UTF_8);
            return Files.size(Path.of("config/r.txt"));
        });
    }

    public static void main(String[] args) throws Exception {
        setup();
        System.out.print((String) Probe.class.getMethod(args[0]).invoke(null));
    }
}
